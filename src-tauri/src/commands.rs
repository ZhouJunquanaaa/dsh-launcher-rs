use crate::config::{
    enable_hybrid_desktop_mode, enable_workspace_sharing, get_bin_path, get_instance_bin,
    get_instance_dir, get_instance_home, get_instances, prepare_instance_home, save_config,
    save_instance, seed_home, sync_desktop_model_config,
};
use crate::fs_utils::{
    delete_paths_with_retry, format_size, get_dirs_size, move_to_trash, resolve_real_path,
    test_dir_writable, unlink_directory_junction, user_home_dir,
};
use crate::models::{
    AppBootstrap, AppUpdateInfo, CreateInstanceRequest, InstanceConfig, InstanceView, NodeEntry,
    PluginMigrationContext, PluginMigrationRequest, PortCheckResult, RegistryInfo,
    RegistrySpeedResult, SourceInstanceBrief, StartConflictCheck, VersionRow, VersionUsageInfo,
};
use crate::node_env::{
    find_node_installations, get_default_node_entry, get_node_entry_by_path, get_node_exe_info,
    get_node_path, get_npm_path,
};
use crate::plugins::{
    build_migration_context, merge_migrated_plugins_config, resolve_plugin_target_spec,
    resolve_source_home_by_key,
};
use crate::process::{
    build_child_path, get_free_port, inspect_port_owner, kill_process_tree, open_in_explorer,
    open_in_notepad, open_url_in_browser, spawn_logged_child, test_port_free, test_port_open,
};
use crate::registry::{
    fetch_registry_info, get_installed_versions, get_registry_label, import_local_dsh,
    registry_presets, resolve_registry_input, test_all_registries, test_single_registry,
};
use crate::state::{AppState, RunningInstance};
use crate::updater::{
    check_github_release, current_app_version, download_and_apply_update, restart_self_detached,
};
use chrono::Local;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

const UPDATE_REPO: &str = "ZhouJunquanaaa/dsh-launcher-rs";

#[tauri::command]
pub fn get_bootstrap(state: State<'_, Arc<AppState>>) -> AppBootstrap {
    let paths = state.current_paths();
    let cfg = state.config.lock().unwrap().clone();
    let nodes = state.nodes.lock().unwrap().clone();
    let instances = state.build_instance_views();
    let versions = get_installed_versions(&paths);
    let free_port = get_free_port(&paths);
    let default_cwd = user_home_dir().to_string_lossy().to_string();
    let active_log_path = state.active_log_path.lock().unwrap().clone();
    let installing_version = state.installing_version.lock().unwrap().clone();
    let migrating_plugins = *state.migrating_plugins.lock().unwrap();
    let pending_restart_version = state.pending_restart_version.lock().unwrap().clone();

    AppBootstrap {
        app_version: current_app_version(),
        install_root: paths.app_base_dir().to_string_lossy().to_string(),
        data_root: paths.data_root.to_string_lossy().to_string(),
        versions_root: paths.versions_root.to_string_lossy().to_string(),
        versions_in_app_dir: paths.is_versions_in_app_dir(),
        config: cfg,
        registry_presets: registry_presets(),
        instances,
        versions,
        nodes,
        free_port,
        default_cwd,
        active_log_path,
        installing_version,
        migrating_plugins,
        pending_restart_version,
    }
}

#[tauri::command]
pub fn get_instances_list(state: State<'_, Arc<AppState>>) -> Vec<InstanceView> {
    state.build_instance_views()
}

#[tauri::command]
pub fn get_versions_list(state: State<'_, Arc<AppState>>) -> Vec<VersionRow> {
    let paths = state.current_paths();
    get_installed_versions(&paths)
}

#[tauri::command]
pub fn get_free_port_cmd(state: State<'_, Arc<AppState>>) -> u16 {
    get_free_port(&state.paths)
}

#[tauri::command]
pub fn set_theme(theme: String, state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let clean = if theme == "dark" { "dark" } else { "light" }.to_string();
    let mut cfg = state.config.lock().unwrap();
    cfg.theme = clean.clone();
    save_config(&state.paths, &cfg)?;
    Ok(clean)
}

#[tauri::command]
pub fn set_registry(
    input: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    let url = resolve_registry_input(&input)
        .ok_or_else(|| "请输入有效的 http(s):// 下载源地址或选择内置源。".to_string())?;
    let changed = {
        let mut cfg = state.config.lock().unwrap();
        if cfg.registry != url {
            cfg.registry = url.clone();
            save_config(&state.paths, &cfg)?;
            true
        } else {
            false
        }
    };
    if changed {
        state.emit_log(&app, format!("下载源切换为 {}\n", url), None);
    }
    Ok(url)
}

#[tauri::command]
pub async fn fetch_registry_versions(
    state: State<'_, Arc<AppState>>,
) -> Result<RegistryInfo, String> {
    let url = state.config.lock().unwrap().registry.clone();
    fetch_registry_info(&url).await
}

#[tauri::command]
pub async fn test_registry_speed(
    input: String,
    state: State<'_, Arc<AppState>>,
) -> Result<RegistrySpeedResult, String> {
    let url = resolve_registry_input(&input)
        .unwrap_or_else(|| state.config.lock().unwrap().registry.clone());
    let name = get_registry_label(&url);
    Ok(test_single_registry(name, url, 10).await)
}

#[tauri::command]
pub async fn test_all_registries_speed(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<RegistrySpeedResult>, String> {
    let results = test_all_registries().await;
    let summary: Vec<String> = results
        .iter()
        .map(|r| match r.ms {
            Some(ms) => format!("{}：{} ms", r.name, ms),
            None => format!("{}：失败", r.name),
        })
        .collect();
    state.emit_log(&app, format!("下载源测速：{}\n", summary.join("   |   ")), None);
    Ok(results)
}

#[tauri::command]
pub fn scan_nodes(
    log_result: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Vec<NodeEntry> {
    let cfg = state.config.lock().unwrap().clone();
    let found = find_node_installations(&state.paths, &cfg);
    *state.nodes.lock().unwrap() = found.clone();
    state.emit_instances(&app);

    if log_result {
        if found.is_empty() {
            state.emit_log(
                &app,
                "未在本机搜索到 Node.js，可点击「浏览」手动指定 node.exe。\n",
                None,
            );
        } else {
            let vers: Vec<String> = found.iter().map(|n| n.version.clone()).collect();
            state.emit_log(
                &app,
                format!("自动搜索到 {} 个 Node 版本：{}\n", found.len(), vers.join("、")),
                None,
            );
        }
    }
    found
}

#[tauri::command]
pub fn set_default_node(
    node_path: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<NodeEntry>, String> {
    if node_path.trim().is_empty() {
        return Err("Node 路径不能为空。".to_string());
    }
    let real = resolve_real_path(Path::new(&node_path));
    if !Path::new(&real).is_file() {
        return Err(format!("所选 Node 文件不存在：{}", real));
    }
    let changed = {
        let mut cfg = state.config.lock().unwrap();
        if cfg.node_path != real {
            cfg.node_path = real.clone();
            save_config(&state.paths, &cfg)?;
            true
        } else {
            false
        }
    };
    let cfg = state.config.lock().unwrap().clone();
    let found = find_node_installations(&state.paths, &cfg);
    *state.nodes.lock().unwrap() = found.clone();
    if changed {
        let ver = get_node_entry_by_path(&found, &real)
            .map(|n| format!("{}  ", n.version))
            .unwrap_or_default();
        state.emit_log(&app, format!("默认 Node 切换为 {}{}\n", ver, real), None);
    }
    state.emit_instances(&app);
    Ok(found)
}

#[tauri::command]
pub async fn browse_node_exe() -> Result<Option<String>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_title("选择 node.exe")
        .add_filter("Node.js (node.exe)", &["exe"])
        .pick_file()
        .await;
    let Some(file) = picked else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    let info = tokio::task::spawn_blocking(move || {
        let ok = get_node_exe_info(&path, true).is_some();
        let real = resolve_real_path(&path);
        (ok, real)
    })
    .await
    .map_err(|e| e.to_string())?;

    if !info.0 {
        return Err(format!("所选文件无法识别为有效的 Node.js：\n{}", info.1));
    }
    Ok(Some(info.1))
}

#[tauri::command]
pub async fn browse_directory(title: Option<String>) -> Result<Option<String>, String> {
    let t = title.unwrap_or_else(|| "选择目录".to_string());
    let picked = rfd::AsyncFileDialog::new().set_title(&t).pick_folder().await;
    Ok(picked.map(|f| f.path().to_string_lossy().to_string()))
}

#[tauri::command]
pub fn check_start_conflict(
    name: String,
    state: State<'_, Arc<AppState>>,
) -> Result<StartConflictCheck, String> {
    let instances = get_instances(&state.paths);
    let inst = instances
        .iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("找不到实例：{}", name))?;
    let target_home = get_instance_home(&state.paths, inst)
        .to_string_lossy()
        .to_string();
    let target_low = target_home.trim_end_matches('\\').to_lowercase();

    let running = state.running.lock().unwrap();
    let mut conflicts = Vec::new();
    for (rname, r) in running.iter() {
        if r.exited || rname == &name {
            continue;
        }
        if r.home.trim_end_matches('\\').to_lowercase() == target_low {
            conflicts.push(rname.clone());
        }
    }

    Ok(StartConflictCheck {
        conflicting_instances: conflicts,
        home_path: target_home,
    })
}

#[tauri::command]
pub async fn start_instance(
    name: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    {
        let running = state.running.lock().unwrap();
        if let Some(r) = running.get(&name) {
            if !r.exited {
                return Err("该实例已在运行。".to_string());
            }
        }
    }

    let paths = state.current_paths();
    let inst = get_instances(&paths)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("找不到实例：{}", name))?;

    let (arg_list, work_dir) = if let Some(ref src_dir) = inst.source {
        let src = PathBuf::from(src_dir);
        let entry = src.join("apps").join("cli").join("src").join("bin.ts");
        if !entry.is_file() {
            return Err(format!("源码目录缺少 apps\\cli\\src\\bin.ts：\n{}", src_dir));
        }
        if !src.join("node_modules").exists() {
            return Err(
                "源码目录还没有依赖，请先执行：\npnpm install\npnpm run build".to_string(),
            );
        }
        (
            vec![
                "--import".to_string(),
                "tsx/esm".to_string(),
                entry.to_string_lossy().to_string(),
                "web".to_string(),
                "--port".to_string(),
                inst.port.to_string(),
                "--no-open".to_string(),
            ],
            src,
        )
    } else {
        let Some(bin) = get_instance_bin(&paths, &inst) else {
            let expected = get_bin_path(&paths, &inst.dsh_version);
            return Err(format!(
                "版本 {} 的 dsh 没有装好（缺少 lib\\bin.js）。\n\n期望路径：\n{}\n\n请在「版本管理」重新安装该版本；如果列表显示「不完整」，先删掉再装。",
                inst.dsh_version,
                expected.display()
            ));
        };
        let wd = if !inst.cwd.trim().is_empty() && Path::new(&inst.cwd).is_dir() {
            PathBuf::from(&inst.cwd)
        } else {
            user_home_dir()
        };
        (
            vec![
                bin.to_string_lossy().to_string(),
                "web".to_string(),
                "--port".to_string(),
                inst.port.to_string(),
                "--no-open".to_string(),
            ],
            wd,
        )
    };

    // Prepare home directory & junctions
    let home_path = prepare_instance_home(&state.paths, &inst);
    if !home_path.exists() {
        let _ = fs::create_dir_all(&home_path);
        seed_home(&home_path);
    }

    let (node_exe, node_ver_text) = {
        let cfg = state.config.lock().unwrap().clone();
        let nodes = state.nodes.lock().unwrap().clone();
        let exe = get_node_path(&cfg, &nodes, Some(&inst))?;
        let ver = get_node_entry_by_path(&nodes, &exe)
            .map(|e| e.version)
            .unwrap_or_default();
        (exe, ver)
    };

    let port = inst.port;
    if !test_port_free(port) {
        let ver_match = inst.dsh_version.clone();
        let owner = tokio::task::spawn_blocking(move || inspect_port_owner(port))
            .await
            .ok()
            .flatten();
        if let Some(ref ow) = owner {
            let is_ours = !ow.command_line.is_empty() && ow.command_line.contains(&ver_match);
            if is_ours {
                let pid_to_kill = ow.pid;
                let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid_to_kill)).await;
                tokio::time::sleep(Duration::from_millis(900)).await;
            }
        }
        if !test_port_free(port) {
            let detail = owner
                .map(|o| format!("PID {}  {}", o.pid, o.name))
                .unwrap_or_else(|| "未知进程".to_string());
            return Err(format!(
                "端口 {} 已被占用（{}）。\n\n请结束该进程，或用「修改端口」给这个实例换一个端口。",
                port, detail
            ));
        }
    }

    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = state.paths.logs_root.join(format!("{}-{}", inst.name, stamp));
    let out_log = PathBuf::from(format!("{}.out.log", base.to_string_lossy()));
    let err_log = PathBuf::from(format!("{}.err.log", base.to_string_lossy()));

    let node_path_buf = PathBuf::from(&node_exe);
    let node_dir = node_path_buf.parent().unwrap_or_else(|| Path::new("."));
    let mut envs = HashMap::new();
    envs.insert("DSH_HOME".to_string(), home_path.to_string_lossy().to_string());
    envs.insert("DSH_LAUNCHER_INSTANCE".to_string(), inst.name.clone());
    envs.insert("PATH".to_string(), build_child_path(node_dir));

    let out_log_str = out_log.to_string_lossy().to_string();
    let err_log_str = err_log.to_string_lossy().to_string();

    state.emit_clear_log(&app, Some(out_log_str.clone()));
    state.emit_log(
        &app,
        format!(
            "启动 {}  ({})\nNode     = {}{}\nDSH_HOME = {}\n端口     = {}\n\n",
            inst.name,
            inst.dsh_version,
            if node_ver_text.is_empty() {
                String::new()
            } else {
                format!("{}  ", node_ver_text)
            },
            node_exe,
            home_path.display(),
            port
        ),
        Some(out_log_str.clone()),
    );

    let mut child = spawn_logged_child(
        &node_path_buf,
        &arg_list,
        Some(&work_dir),
        &envs,
        &out_log,
        &err_log,
        app.clone(),
        state.inner().clone(),
    )?;

    let pid = child.id().unwrap_or(0);
    {
        let mut running = state.running.lock().unwrap();
        running.insert(
            inst.name.clone(),
            RunningInstance {
                pid,
                port,
                ready: false,
                exited: false,
                exit_code: None,
                url: String::new(),
                out_log: out_log_str.clone(),
                err_log: err_log_str,
                home: home_path.to_string_lossy().to_string(),
            },
        );
    }
    state.emit_instances(&app);

    // Spawn lifecycle monitor: detects port readiness, token URL, auto-opens browser, and handles exit.
    let inst_name = inst.name.clone();
    let state_arc = state.inner().clone();
    let app_clone = app.clone();
    let out_log_monitor = out_log.clone();

    tokio::spawn(async move {
        let token_re = Regex::new(r"http://127\.0\.0\.1:\d+/\?token=[A-Za-z0-9_\-]+").unwrap();
        let mut ready_at: Option<Instant> = None;
        let mut opened = false;

        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let code = status.code().unwrap_or(-1);
                    let was_removed = {
                        let mut running = state_arc.running.lock().unwrap();
                        if let Some(r) = running.get(&inst_name) {
                            if r.pid == pid {
                                running.remove(&inst_name);
                                false
                            } else {
                                true
                            }
                        } else {
                            true
                        }
                    };
                    if !was_removed {
                        state_arc.emit_log(
                            &app_clone,
                            format!("\n[{}] 进程已退出，退出码 {}\n", inst_name, code),
                            None,
                        );
                        state_arc.emit_instances(&app_clone);
                    }
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }

            // Still running: check if removed (stopped externally)
            let still_tracked = {
                let running = state_arc.running.lock().unwrap();
                running.get(&inst_name).map(|r| r.pid == pid).unwrap_or(false)
            };
            if !still_tracked {
                break;
            }

            if ready_at.is_none() {
                let is_open = tokio::task::spawn_blocking(move || test_port_open(port))
                    .await
                    .unwrap_or(false);
                if is_open {
                    ready_at = Some(Instant::now());
                    {
                        let mut running = state_arc.running.lock().unwrap();
                        if let Some(r) = running.get_mut(&inst_name) {
                            if r.pid == pid {
                                r.ready = true;
                            }
                        }
                    }
                    state_arc.emit_log(
                        &app_clone,
                        format!("\n[{}] 端口已监听，等待 token ...\n", inst_name),
                        None,
                    );
                    state_arc.emit_instances(&app_clone);
                }
            }

            if let Some(ra) = ready_at {
                if !opened {
                    let log_text = fs::read_to_string(&out_log_monitor).unwrap_or_default();
                    let found_url = token_re.find(&log_text).map(|m| m.as_str().to_string());
                    let timed_out = ra.elapsed() > Duration::from_secs(15);
                    if found_url.is_some() || timed_out {
                        let url =
                            found_url.unwrap_or_else(|| format!("http://127.0.0.1:{}/", port));
                        opened = true;
                        {
                            let mut running = state_arc.running.lock().unwrap();
                            if let Some(r) = running.get_mut(&inst_name) {
                                if r.pid == pid {
                                    r.url = url.clone();
                                }
                            }
                        }
                        state_arc.emit_log(
                            &app_clone,
                            format!("\n[{}] 服务就绪：{}\n", inst_name, url),
                            None,
                        );
                        state_arc.emit_instances(&app_clone);
                        let _ = open_url_in_browser(&url);
                    }
                }
            }

            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn stop_instance(
    name: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let removed = {
        let mut running = state.running.lock().unwrap();
        running.remove(&name)
    };
    if let Some(r) = removed {
        let pid = r.pid;
        let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
        state.emit_log(&app, format!("\n已停止 {}\n", name), None);
        state.emit_instances(&app);
    }
    Ok(())
}

#[tauri::command]
pub fn open_instance_web(name: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let target = {
        let running = state.running.lock().unwrap();
        let Some(r) = running.get(&name) else {
            return Err("该实例尚未运行。".to_string());
        };
        if !r.ready || r.exited {
            return Err("该实例尚未就绪。".to_string());
        }
        if !r.url.is_empty() {
            r.url.clone()
        } else {
            format!("http://127.0.0.1:{}/", r.port)
        }
    };
    open_url_in_browser(&target)
}

#[tauri::command]
pub fn create_instance(
    req: CreateInstanceRequest,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<InstanceView, String> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err("名称不能为空。".to_string());
    }
    if name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("实例名称不能包含 Windows 非法路径字符。".to_string());
    }
    let existing = get_instances(&state.paths);
    if existing.iter().any(|i| i.name.eq_ignore_ascii_case(&name)) {
        return Err("实例名称已存在，请换一个名称。".to_string());
    }
    if req.dsh_version.trim().is_empty() {
        return Err("请先在「版本管理」安装至少一个 dsh 版本。".to_string());
    }
    if req.port == 0 {
        return Err("端口无效，请输入 1-65535 之间的数字。".to_string());
    }

    let paths = state.current_paths();
    let bin = get_bin_path(&paths, &req.dsh_version)
        .to_string_lossy()
        .to_string();
    let mode = if req.home_mode.is_empty() {
        "hybrid".to_string()
    } else {
        req.home_mode.clone()
    };
    let cwd = if req.cwd.trim().is_empty() {
        user_home_dir().to_string_lossy().to_string()
    } else {
        req.cwd.trim().to_string()
    };

    let inst = InstanceConfig {
        name: name.clone(),
        dsh_version: req.dsh_version.trim().to_string(),
        port: req.port,
        cwd,
        notes: String::new(),
        bin: Some(bin),
        source: None,
        node_path: if req.node_path.trim().is_empty() {
            None
        } else {
            Some(resolve_real_path(Path::new(&req.node_path)))
        },
        home_mode: Some(mode.clone()),
        share_home: None,
        dir: String::new(),
    };

    let created_dir = save_instance(&state.paths, &inst)?;
    let home_path = created_dir.join("home");
    match mode.as_str() {
        "hybrid" => enable_hybrid_desktop_mode(&home_path, false),
        "workspaces" => {
            if !home_path.exists() {
                let _ = fs::create_dir_all(&home_path);
                seed_home(&home_path);
            }
            enable_workspace_sharing(&state.paths, &home_path);
        }
        "desktop" => {}
        _ => {
            if !home_path.exists() {
                let _ = fs::create_dir_all(&home_path);
                seed_home(&home_path);
            }
        }
    }

    state.emit_log(
        &app,
        format!("已创建实例 {}（dsh {}，端口 {}）\n", name, inst.dsh_version, inst.port),
        None,
    );
    state.emit_instances(&app);
    state.emit_versions(&app);

    state
        .build_instance_views()
        .into_iter()
        .find(|v| v.name == name)
        .ok_or_else(|| "创建实例后读取失败".to_string())
}

#[tauri::command]
pub fn add_source_instance(
    dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<InstanceView, String> {
    let src_dir = PathBuf::from(dir.trim());
    let entry = src_dir.join("apps").join("cli").join("src").join("bin.ts");
    if !entry.is_file() {
        return Err("该目录不是 deepseek-harness 仓库（缺少 apps\\cli\\src\\bin.ts）。".to_string());
    }

    let pkg_path = src_dir.join("apps").join("cli").join("package.json");
    let ver = fs::read_to_string(&pkg_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| "source".to_string());

    let leaf = src_dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "dsh".to_string());
    let base_name = format!("src-{}", leaf);
    let existing = get_instances(&state.paths);
    let mut name = base_name.clone();
    let mut idx = 1usize;
    while existing.iter().any(|i| i.name.eq_ignore_ascii_case(&name)) {
        idx += 1;
        name = format!("{}-{}", base_name, idx);
    }

    let inst = InstanceConfig {
        name: name.clone(),
        dsh_version: ver,
        port: get_free_port(&state.paths),
        cwd: dir.trim().to_string(),
        notes: "source".to_string(),
        bin: None,
        source: Some(dir.trim().to_string()),
        node_path: None,
        home_mode: None,
        share_home: None,
        dir: String::new(),
    };
    let created = save_instance(&state.paths, &inst)?;
    let home_path = created.join("home");
    if !home_path.exists() {
        let _ = fs::create_dir_all(&home_path);
        seed_home(&home_path);
    }

    state.emit_log(&app, format!("已添加源码实例 {} -> {}\n", name, dir), None);
    state.emit_instances(&app);
    state
        .build_instance_views()
        .into_iter()
        .find(|v| v.name == name)
        .ok_or_else(|| "读取源码实例失败".to_string())
}

#[tauri::command]
pub async fn remove_instance(
    name: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    // Stop if running
    let removed = {
        let mut running = state.running.lock().unwrap();
        running.remove(&name)
    };
    if let Some(r) = removed {
        let pid = r.pid;
        let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
    }

    let inst_dir = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == name)
        .map(|i| PathBuf::from(i.dir))
        .unwrap_or_else(|| get_instance_dir(&state.paths, &name));

    let staged = move_to_trash(&inst_dir, &state.paths.trash_root);
    state.emit_instances(&app);
    state.emit_versions(&app);

    if let Some(target) = staged {
        state.emit_log(
            &app,
            format!("已移除实例 {}（后台清理目录中...）\n", name),
            None,
        );
        spawn_background_delete(
            format!("实例 {}", name),
            vec![target],
            false,
            app,
            state.inner().clone(),
        );
    }
    Ok(())
}

#[tauri::command]
pub fn check_port(
    name: String,
    port: u16,
    state: State<'_, Arc<AppState>>,
) -> PortCheckResult {
    if port == 0 {
        return PortCheckResult {
            valid: false,
            conflict_instance: None,
            port_free: false,
        };
    }
    let conflict = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name != name && i.port == port)
        .map(|i| i.name);
    let free = test_port_free(port);
    PortCheckResult {
        valid: true,
        conflict_instance: conflict,
        port_free: free,
    }
}

#[tauri::command]
pub fn edit_instance_port(
    name: String,
    port: u16,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    if port == 0 {
        return Err("端口无效，请输入 1-65535 之间的数字。".to_string());
    }
    let instances = get_instances(&state.paths);
    let mut inst = instances
        .iter()
        .find(|i| i.name == name)
        .cloned()
        .ok_or_else(|| format!("找不到实例：{}", name))?;

    if inst.port != port {
        if let Some(other) = instances.iter().find(|i| i.name != name && i.port == port) {
            return Err(format!("端口 {} 已被实例「{}」占用。", port, other.name));
        }
    }

    inst.port = port;
    save_instance(&state.paths, &inst)?;
    state.emit_log(&app, format!("实例 {} 端口改为 {}\n", name, port), None);
    state.emit_instances(&app);

    let is_running = state
        .running
        .lock()
        .unwrap()
        .get(&name)
        .map(|r| !r.exited)
        .unwrap_or(false);
    Ok(is_running)
}

#[tauri::command]
pub fn set_instance_node(
    name: String,
    node_path: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    let mut inst = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("找不到实例：{}", name))?;

    let clean = if node_path.trim().is_empty() {
        String::new()
    } else {
        resolve_real_path(Path::new(&node_path))
    };
    let current = inst.node_path.clone().unwrap_or_default();
    if clean == current {
        return Ok(false);
    }

    inst.node_path = if clean.is_empty() {
        None
    } else {
        Some(clean.clone())
    };
    save_instance(&state.paths, &inst)?;

    // Refresh node list so custom node appears
    let cfg = state.config.lock().unwrap().clone();
    let found = find_node_installations(&state.paths, &cfg);
    *state.nodes.lock().unwrap() = found.clone();

    if clean.is_empty() {
        state.emit_log(&app, format!("实例 {} Node 改为跟随全局默认\n", name), None);
    } else {
        let ver = get_node_entry_by_path(&found, &clean)
            .map(|e| format!("{}  ", e.version))
            .unwrap_or_default();
        state.emit_log(
            &app,
            format!("实例 {} Node 改为 {}{}\n", name, ver, clean),
            None,
        );
    }
    state.emit_instances(&app);

    let is_running = state
        .running
        .lock()
        .unwrap()
        .get(&name)
        .map(|r| !r.exited)
        .unwrap_or(false);
    Ok(is_running)
}

#[tauri::command]
pub fn set_instance_home_mode(
    name: String,
    mode: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    let mut inst = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("找不到实例：{}", name))?;

    if inst.effective_home_mode() == mode {
        return Ok(false);
    }

    inst.home_mode = Some(mode.clone());
    inst.share_home = None;
    save_instance(&state.paths, &inst)?;

    let home_path = get_instance_home(&state.paths, &inst);
    match mode.as_str() {
        "hybrid" => enable_hybrid_desktop_mode(&home_path, false),
        "workspaces" => {
            let _ = fs::create_dir_all(&home_path);
            enable_workspace_sharing(&state.paths, &home_path);
        }
        "own" => {
            unlink_directory_junction(&home_path.join("storages"));
            unlink_directory_junction(&home_path.join("sessions"));
            unlink_directory_junction(&home_path.join("attachments"));
        }
        _ => {}
    }

    state.emit_log(&app, format!("实例 {} 配置来源改为 {}\n", name, mode), None);
    state.emit_instances(&app);

    let is_running = state
        .running
        .lock()
        .unwrap()
        .get(&name)
        .map(|r| !r.exited)
        .unwrap_or(false);
    Ok(is_running)
}

#[tauri::command]
pub fn sync_desktop_models(
    name: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<bool, String> {
    let inst = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("找不到实例：{}", name))?;

    if inst.effective_home_mode() == "desktop" {
        return Err("该实例已直接使用完整桌面端配置（~/.dsh），无需手动同步。".to_string());
    }

    let home_path = get_instance_home(&state.paths, &inst);
    let _ = fs::create_dir_all(&home_path);
    let ok = sync_desktop_model_config(&home_path, true);
    if !ok {
        return Err("未找到桌面端配置目录 ~/.dsh。".to_string());
    }

    state.emit_log(
        &app,
        format!("已从桌面端同步模型配置与凭证到实例 {}\n", name),
        None,
    );

    let is_running = state
        .running
        .lock()
        .unwrap()
        .get(&name)
        .map(|r| !r.exited)
        .unwrap_or(false);
    Ok(is_running)
}

#[tauri::command]
pub fn open_instance_folder(name: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let dir = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == name)
        .map(|i| PathBuf::from(i.dir))
        .unwrap_or_else(|| get_instance_dir(&state.paths, &name));
    if !dir.exists() {
        return Err(format!("目录不存在：{}", dir.display()));
    }
    open_in_explorer(&dir)
}

#[tauri::command]
pub fn open_data_root(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let paths = state.current_paths();
    let _ = fs::create_dir_all(&paths.data_root);
    open_in_explorer(&paths.data_root)
}

#[tauri::command]
pub fn open_versions_root(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let paths = state.current_paths();
    let _ = fs::create_dir_all(&paths.versions_root);
    open_in_explorer(&paths.versions_root)
}

#[tauri::command]
pub fn set_versions_dir(
    dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    let base_paths = state.paths.clone();
    let new_setting = match dir.trim() {
        "__app__" => base_paths.app_versions_dir().to_string_lossy().to_string(),
        "" | "__default__" => String::new(),
        other => other.to_string(),
    };

    let resolved_dir = if new_setting.is_empty() {
        base_paths.data_root.join("versions")
    } else {
        PathBuf::from(&new_setting)
    };

    fs::create_dir_all(&resolved_dir)
        .map_err(|e| format!("无法创建版本目录 ({}): {}", resolved_dir.display(), e))?;
    if !test_dir_writable(&resolved_dir) {
        return Err(format!(
            "所选目录没有写入权限，请选择其他目录：{}",
            resolved_dir.display()
        ));
    }

    {
        let mut cfg = state.config.lock().unwrap();
        cfg.versions_dir = new_setting;
        save_config(&state.paths, &cfg)?;
    }

    let updated = state.current_paths();
    let ver_str = updated.versions_root.to_string_lossy().to_string();
    let in_app = updated.is_versions_in_app_dir();

    state.emit_log(&app, format!("dsh 版本存放目录已切换为：{}\n", ver_str), None);
    state.emit_versions(&app);
    state.emit_instances(&app);

    Ok(serde_json::json!({
        "versionsRoot": ver_str,
        "versionsInAppDir": in_app
    }))
}

#[tauri::command]
pub fn open_log_file(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let cur = state.active_log_path.lock().unwrap().clone();
    if !cur.is_empty() && Path::new(&cur).is_file() {
        return open_in_notepad(Path::new(&cur));
    }
    let _ = fs::create_dir_all(&state.paths.logs_root);
    open_in_explorer(&state.paths.logs_root)
}

#[tauri::command]
pub fn import_local_instances(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<usize, String> {
    let cfg = state.config.lock().unwrap().clone();
    let count = import_local_dsh(&state.paths, &cfg)?;
    if count > 0 {
        state.emit_log(&app, format!("已导入 {} 个本机实例。\n", count), None);
        state.emit_instances(&app);
    }
    Ok(count)
}

#[tauri::command]
pub async fn install_version(
    version: String,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let clean_ver = version
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if clean_ver.is_empty() {
        return Err("请选择要安装的版本。".to_string());
    }

    {
        let mut installing = state.installing_version.lock().unwrap();
        if installing.is_some() {
            return Err("已有安装任务在进行，请等待完成。".to_string());
        }
        *installing = Some(clean_ver.clone());
    }

    let (npm_path, registry) = {
        let cfg = state.config.lock().unwrap().clone();
        let nodes = state.nodes.lock().unwrap().clone();
        match get_npm_path(&cfg, &nodes) {
            Ok(p) => (p, cfg.registry),
            Err(e) => {
                *state.installing_version.lock().unwrap() = None;
                return Err(e);
            }
        }
    };

    let paths = state.current_paths();
    let target = paths.versions_root.join(&clean_ver);
    if let Err(e) = fs::create_dir_all(&target) {
        *state.installing_version.lock().unwrap() = None;
        return Err(format!("创建版本目录失败: {}", e));
    }

    let out_log = state
        .paths
        .logs_root
        .join(format!("install-{}.out.log", clean_ver));
    let err_log = state
        .paths
        .logs_root
        .join(format!("install-{}.err.log", clean_ver));
    let out_log_str = out_log.to_string_lossy().to_string();

    let npm_dir = npm_path.parent().unwrap_or_else(|| Path::new("."));
    let mut envs = HashMap::new();
    envs.insert("PATH".to_string(), build_child_path(npm_dir));

    let spec = format!("@deepseek-ai/dsh@{}", clean_ver);
    let args = vec![
        "i".to_string(),
        "-g".to_string(),
        spec,
        "--prefix".to_string(),
        target.to_string_lossy().to_string(),
        "--registry".to_string(),
        registry,
        "--no-audit".to_string(),
        "--no-fund".to_string(),
    ];

    state.emit_clear_log(&app, Some(out_log_str.clone()));
    state.emit_log(
        &app,
        format!("npm install @deepseek-ai/dsh@{} -> {}\n", clean_ver, target.display()),
        Some(out_log_str),
    );
    state.emit_install_state(&app, true, format!("正在安装 {} ...", clean_ver));

    let child_res = spawn_logged_child(
        &npm_path,
        &args,
        Some(&target),
        &envs,
        &out_log,
        &err_log,
        app.clone(),
        state.inner().clone(),
    );

    let mut child = match child_res {
        Ok(c) => c,
        Err(e) => {
            *state.installing_version.lock().unwrap() = None;
            state.emit_install_state(&app, false, format!("安装启动失败：{}", e));
            return Err(e);
        }
    };

    let state_arc = state.inner().clone();
    let app_clone = app.clone();
    tokio::spawn(async move {
        let code = match child.wait().await {
            Ok(s) => s.code().unwrap_or(-1),
            Err(_) => -1,
        };
        *state_arc.installing_version.lock().unwrap() = None;
        if code == 0 {
            state_arc.emit_install_state(&app_clone, false, format!("已安装 {}", clean_ver));
            state_arc.emit_log(&app_clone, format!("\n安装完成：{}\n", clean_ver), None);
        } else {
            state_arc.emit_install_state(
                &app_clone,
                false,
                format!("安装失败（退出码 {}），详见日志", code),
            );
            state_arc.emit_log(&app_clone, format!("\n安装失败，退出码 {}\n", code), None);
        }
        state_arc.emit_versions(&app_clone);
    });

    Ok(())
}

#[tauri::command]
pub async fn get_version_usage(
    version: String,
    state: State<'_, Arc<AppState>>,
) -> Result<VersionUsageInfo, String> {
    let paths = state.current_paths();
    tokio::task::spawn_blocking(move || {
        let all = get_instances(&paths);
        let version_dir = paths.versions_root.join(&version);
        let mut npm_instances = Vec::new();
        let mut npm_home_paths = Vec::new();
        let mut source_instances = Vec::new();
        let mut source_paths = Vec::new();

        for inst in all.into_iter().filter(|i| i.dsh_version == version) {
            let mode = inst.effective_home_mode();
            let own_home = matches!(mode.as_str(), "own" | "workspaces" | "hybrid");
            if let Some(ref src) = inst.source {
                source_instances.push(SourceInstanceBrief {
                    name: inst.name.clone(),
                    source: src.clone(),
                });
                source_paths.push(PathBuf::from(src));
                if own_home {
                    source_paths.push(get_instance_home(&paths, &inst));
                }
            } else {
                npm_instances.push(inst.name.clone());
                if own_home {
                    npm_home_paths.push(get_instance_home(&paths, &inst));
                }
            }
        }

        let version_size = get_dirs_size(&[version_dir.clone()]);
        let npm_size = get_dirs_size(&npm_home_paths);
        let source_size = get_dirs_size(&source_paths);

        VersionUsageInfo {
            version,
            version_dir: version_dir.to_string_lossy().to_string(),
            version_size,
            version_size_label: format_size(version_size),
            npm_instances,
            npm_size,
            npm_size_label: format_size(npm_size),
            source_instances,
            source_size,
            source_size_label: format_size(source_size),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn remove_version(
    version: String,
    delete_instances: bool,
    delete_sources: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let all = get_instances(&state.paths);
    let matched: Vec<InstanceConfig> = all
        .into_iter()
        .filter(|i| i.dsh_version == version)
        .collect();

    // Stop any running instances using this version
    for inst in &matched {
        let removed = state.running.lock().unwrap().remove(&inst.name);
        if let Some(r) = removed {
            let pid = r.pid;
            let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
        }
    }

    let mut to_delete = Vec::new();
    let mut removed_labels = Vec::new();

    let paths = state.current_paths();
    let version_dir = paths.versions_root.join(&version);
    if let Some(staged) = move_to_trash(&version_dir, &state.paths.trash_root) {
        to_delete.push(staged);
        removed_labels.push(format!("versions\\{}", version));
    }

    if delete_instances {
        for inst in matched.iter().filter(|i| i.source.is_none()) {
            let dir = PathBuf::from(&inst.dir);
            if let Some(staged) = move_to_trash(&dir, &state.paths.trash_root) {
                to_delete.push(staged);
            }
            removed_labels.push(format!("实例 {}", inst.name));
        }
    }

    if delete_sources {
        for inst in matched.iter().filter(|i| i.source.is_some()) {
            if let Some(ref src) = inst.source {
                if let Some(staged) = move_to_trash(Path::new(src), &state.paths.trash_root) {
                    to_delete.push(staged);
                    removed_labels.push(format!("source {}", src));
                }
            }
            let dir = PathBuf::from(&inst.dir);
            if let Some(staged) = move_to_trash(&dir, &state.paths.trash_root) {
                to_delete.push(staged);
            }
            removed_labels.push(format!("实例 {}", inst.name));
        }
    }

    state.emit_instances(&app);
    state.emit_versions(&app);

    let mut msg = format!("\n已移除版本 {}（后台清理磁盘文件中...）\n", version);
    for item in &removed_labels {
        msg.push_str(&format!("  - {}\n", item));
    }
    state.emit_log(&app, msg, None);

    spawn_background_delete(
        format!("版本 {}", version),
        to_delete,
        false,
        app,
        state.inner().clone(),
    );
    Ok(())
}

#[tauri::command]
pub fn get_plugin_migration_context(state: State<'_, Arc<AppState>>) -> PluginMigrationContext {
    let paths = state.current_paths();
    build_migration_context(&paths)
}

#[tauri::command]
pub async fn start_plugin_migration(
    req: PluginMigrationRequest,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<serde_json::Value, String> {
    {
        let mut migrating = state.migrating_plugins.lock().unwrap();
        if *migrating {
            return Err("已有插件迁移任务正在进行，请等待完成。".to_string());
        }
        *migrating = true;
    }

    let result = start_plugin_migration_inner(req, app.clone(), state.inner().clone()).await;
    if result.is_err() {
        *state.migrating_plugins.lock().unwrap() = false;
    }
    result
}

async fn start_plugin_migration_inner(
    req: PluginMigrationRequest,
    app: AppHandle,
    state: Arc<AppState>,
) -> Result<serde_json::Value, String> {
    let (source_home, source_is_desktop) =
        resolve_source_home_by_key(&state.paths, &req.source_key)
            .ok_or_else(|| "找不到指定的源实例。".to_string())?;

    let target_inst = get_instances(&state.paths)
        .into_iter()
        .find(|i| i.name == req.target_key)
        .ok_or_else(|| "找不到指定的目标实例。".to_string())?;

    let target_home = prepare_instance_home(&state.paths, &target_inst);
    let src_norm = source_home.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let dst_norm = target_home.to_string_lossy().trim_end_matches('\\').to_lowercase();
    if src_norm == dst_norm {
        return Err("源实例和目标实例使用同一个 DSH_HOME，无需迁移。".to_string());
    }

    if req.plugins.is_empty() {
        return Err("请至少勾选一个要迁移的插件。".to_string());
    }

    let external_plugins: Vec<_> = req
        .plugins
        .iter()
        .filter(|p| p.kind == "External")
        .cloned()
        .collect();
    let builtin_names: Vec<String> = req
        .plugins
        .iter()
        .filter(|p| p.kind == "Builtin")
        .map(|p| p.name.clone())
        .collect();

    // Fast path: only official built-in plugins selected (<10ms, zero subprocess)
    if external_plugins.is_empty() {
        let mut msg = format!(
            "\n开始同步 DSH 官方内置插件：{} -> {} (dsh {})\n",
            req.source_key, target_inst.name, target_inst.dsh_version
        );
        for bn in &builtin_names {
            msg.push_str(&format!("  • [官方内置] {}\n", bn));
        }
        state.emit_log(&app, msg, None);

        merge_migrated_plugins_config(
            &source_home,
            &target_home,
            &[],
            &builtin_names,
            req.sync_patch_config,
            source_is_desktop,
        )?;

        state.emit_log(
            &app,
            format!(
                "已同步开启 {} 个 DSH 官方内置插件 -> {}\n",
                builtin_names.len(),
                target_inst.name
            ),
            None,
        );
        if state.installing_version.lock().unwrap().is_none() {
            state.emit_install_state(
                &app,
                false,
                format!("已同步 {} 个官方插件到 {}", builtin_names.len(), target_inst.name),
            );
        }
        *state.migrating_plugins.lock().unwrap() = false;

        let target_running = state
            .running
            .lock()
            .unwrap()
            .get(&target_inst.name)
            .map(|r| !r.exited)
            .unwrap_or(false);
        return Ok(serde_json::json!({
            "instant": true,
            "builtinCount": builtin_names.len(),
            "targetName": target_inst.name,
            "targetRunning": target_running
        }));
    }

    // External plugins path: verify target entry exists
    let (base_args, work_dir) = if let Some(ref src_dir) = target_inst.source {
        let src = PathBuf::from(src_dir);
        let entry = src.join("apps").join("cli").join("src").join("bin.ts");
        if !entry.is_file() {
            return Err("目标源码实例缺少 apps\\cli\\src\\bin.ts。".to_string());
        }
        (
            vec![
                "--import".to_string(),
                "tsx/esm".to_string(),
                entry.to_string_lossy().to_string(),
            ],
            src,
        )
    } else {
        let paths = state.current_paths();
        let Some(bin) = get_instance_bin(&paths, &target_inst) else {
            return Err(format!(
                "目标实例的 dsh 版本（{}）尚未安装完整。",
                target_inst.dsh_version
            ));
        };
        (vec![bin.to_string_lossy().to_string()], target_home.clone())
    };

    let (node_exe, registry) = {
        let cfg = state.config.lock().unwrap().clone();
        let nodes = state.nodes.lock().unwrap().clone();
        let exe = get_node_path(&cfg, &nodes, Some(&target_inst))?;
        (exe, cfg.registry)
    };

    state.emit_log(
        &app,
        format!(
            "\n开始迁移插件：{} -> {} (dsh {})\n",
            req.source_key, target_inst.name, target_inst.dsh_version
        ),
        None,
    );

    let mut specs = Vec::new();
    let mut external_names = Vec::new();
    for pl in &external_plugins {
        let resolved = resolve_plugin_target_spec(
            &pl.name,
            &pl.spec,
            &target_inst.dsh_version,
            req.match_target_version,
            &registry,
        )
        .await;
        state.emit_log(&app, format!("  • [外部插件] {}\n", resolved), None);
        specs.push(resolved);
        external_names.push(pl.name.clone());
    }
    for bn in &builtin_names {
        state.emit_log(
            &app,
            format!("  • [官方内置] {}（安装完成后自动开启）\n", bn),
            None,
        );
    }

    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let base = state
        .paths
        .logs_root
        .join(format!("migrate-plugins-{}-{}", target_inst.name, stamp));
    let out_log = PathBuf::from(format!("{}.out.log", base.to_string_lossy()));
    let err_log = PathBuf::from(format!("{}.err.log", base.to_string_lossy()));
    let out_log_str = out_log.to_string_lossy().to_string();

    let mut args = base_args;
    args.extend([
        "plugin".to_string(),
        "--profile".to_string(),
        "web".to_string(),
        "add".to_string(),
        "--registry".to_string(),
        registry.clone(),
    ]);
    args.extend(specs);

    let node_path_buf = PathBuf::from(&node_exe);
    let node_dir = node_path_buf.parent().unwrap_or_else(|| Path::new("."));
    let mut envs = HashMap::new();
    envs.insert(
        "DSH_HOME".to_string(),
        target_home.to_string_lossy().to_string(),
    );
    envs.insert("PATH".to_string(), build_child_path(node_dir));
    envs.insert("npm_config_registry".to_string(), registry);

    state.emit_install_state(
        &app,
        true,
        format!("正在迁移插件到 {} ...", target_inst.name),
    );
    *state.active_log_path.lock().unwrap() = out_log_str;

    let mut child = spawn_logged_child(
        &node_path_buf,
        &args,
        Some(&work_dir),
        &envs,
        &out_log,
        &err_log,
        app.clone(),
        state.clone(),
    )?;

    let target_name = target_inst.name.clone();
    let sync_patch = req.sync_patch_config;
    tokio::spawn(async move {
        let code = match child.wait().await {
            Ok(s) => s.code().unwrap_or(-1),
            Err(_) => -1,
        };
        *state.migrating_plugins.lock().unwrap() = false;

        if code == 0 {
            let _ = merge_migrated_plugins_config(
                &source_home,
                &target_home,
                &external_names,
                &builtin_names,
                sync_patch,
                source_is_desktop,
            );
            state.emit_log(
                &app,
                format!("\n插件迁移完成 -> {}\n", target_name),
                None,
            );
            state.emit_install_state(&app, false, format!("已完成插件迁移 -> {}", target_name));
            let target_running = state
                .running
                .lock()
                .unwrap()
                .get(&target_name)
                .map(|r| !r.exited)
                .unwrap_or(false);
            let _ = app.emit(
                "plugin-migration-done",
                serde_json::json!({
                    "ok": true,
                    "targetName": target_name,
                    "targetRunning": target_running
                }),
            );
        } else {
            state.emit_log(
                &app,
                format!("\n插件迁移失败（退出码 {}），详见日志。\n", code),
                None,
            );
            state.emit_install_state(&app, false, format!("插件迁移失败（退出码 {}）", code));
            let _ = app.emit(
                "plugin-migration-done",
                serde_json::json!({
                    "ok": false,
                    "targetName": target_name,
                    "exitCode": code
                }),
            );
        }
    });

    Ok(serde_json::json!({
        "instant": false,
        "targetName": target_inst.name
    }))
}

#[tauri::command]
pub async fn check_app_update(
    silent: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<AppUpdateInfo, String> {
    if !silent {
        state.emit_log(&app, "正在检查 APP 更新...\n", None);
    }
    match check_github_release(UPDATE_REPO).await {
        Ok(info) => {
            *state.latest_update.lock().unwrap() = Some(info.clone());
            if info.has_update {
                state.emit_log(
                    &app,
                    format!(
                        "发现 APP 新版本 v{}（当前 v{}）。\n",
                        info.latest_version, info.current_version
                    ),
                    None,
                );
            } else if !silent {
                state.emit_log(
                    &app,
                    format!("APP 已是最新版本 v{}\n", info.current_version),
                    None,
                );
            }
            Ok(info)
        }
        Err(e) => {
            if !silent {
                state.emit_log(&app, format!("检查 APP 更新失败：{}\n", e), None);
            }
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn apply_app_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    let info = state
        .latest_update
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "尚未获取到新版本信息，请先检查更新。".to_string())?;

    if info.download_urls.is_empty() {
        if !info.html_url.is_empty() {
            let _ = open_url_in_browser(&info.html_url);
            return Ok("已为您在浏览器打开发布页面。".to_string());
        }
        return Err("该版本暂无可用的 Rust 热更新包。".to_string());
    }

    state.emit_log(&app, "正在下载热更新包并校验...\n", None);
    let msg = download_and_apply_update(&info.download_urls, &state.paths.install_root).await?;
    *state.pending_restart_version.lock().unwrap() = Some(info.latest_version.clone());
    state.emit_log(&app, format!("{}\n", msg), None);
    Ok(info.latest_version)
}

#[tauri::command]
pub async fn restart_app(
    stop_running: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    if stop_running {
        let names = state.active_running_names();
        for n in names {
            let removed = state.running.lock().unwrap().remove(&n);
            if let Some(r) = removed {
                let pid = r.pid;
                let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
            }
        }
    }
    *state.skip_close_prompt.lock().unwrap() = true;
    restart_self_detached()?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn get_running_count(state: State<'_, Arc<AppState>>) -> usize {
    state.running_count()
}

#[tauri::command]
pub async fn confirm_app_exit(
    stop_running: bool,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    if stop_running {
        let names = state.active_running_names();
        for n in names {
            let removed = state.running.lock().unwrap().remove(&n);
            if let Some(r) = removed {
                let pid = r.pid;
                let _ = tokio::task::spawn_blocking(move || kill_process_tree(pid)).await;
            }
        }
    }
    *state.skip_close_prompt.lock().unwrap() = true;
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.destroy();
    }
    app.exit(0);
    Ok(())
}

pub fn spawn_background_delete(
    label: String,
    paths: Vec<PathBuf>,
    silent: bool,
    app: AppHandle,
    state: Arc<AppState>,
) {
    if paths.is_empty() {
        return;
    }
    if !silent && state.installing_version.lock().unwrap().is_none() {
        state.emit_install_state(&app, true, format!("后台清理 {} 中...", label));
    }
    tokio::spawn(async move {
        let started = Instant::now();
        let failed = tokio::task::spawn_blocking(move || delete_paths_with_retry(&paths))
            .await
            .unwrap_or_default();
        if silent {
            return;
        }
        let secs = started.elapsed().as_secs_f64();
        if failed.is_empty() {
            state.emit_log(
                &app,
                format!("后台清理完成：{}（耗时 {:.1} 秒）\n", label, secs),
                None,
            );
            if state.installing_version.lock().unwrap().is_none() {
                state.emit_install_state(&app, false, format!("已清理 {}", label));
            }
        } else {
            let mut msg = format!("后台清理部分失败（{}），以下路径可能正被占用：\n", label);
            for fp in &failed {
                msg.push_str(&format!("  ! {}\n", fp));
            }
            state.emit_log(&app, msg, None);
            if state.installing_version.lock().unwrap().is_none() {
                state.emit_install_state(&app, false, "部分文件被占用，稍后会自动重试清理");
            }
        }
        state.emit_versions(&app);
        state.emit_instances(&app);
    });
}

pub fn startup_trash_cleanup(app: AppHandle, state: Arc<AppState>) {
    let trash = state.paths.trash_root.clone();
    if !trash.is_dir() {
        return;
    }
    let leftovers: Vec<PathBuf> = fs::read_dir(&trash)
        .ok()
        .map(|it| it.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    if !leftovers.is_empty() {
        spawn_background_delete("残留临时目录".to_string(), leftovers, true, app, state);
    }
}

pub fn run_smoke_test() {
    let state = AppState::new();
    let paths = state.current_paths();
    let cfg = state.config.lock().unwrap().clone();
    let nodes = state.nodes.lock().unwrap().clone();
    let instances = get_instances(&paths);
    let versions = get_installed_versions(&paths);
    println!("SMOKE OK");
    println!("install_root={}", paths.app_base_dir().display());
    println!("data_root={}", paths.data_root.display());
    println!("versions_root={}", paths.versions_root.display());
    println!("versions_in_app_dir={}", paths.is_versions_in_app_dir());
    println!("default_cwd={}", user_home_dir().display());
    println!("instances={}", instances.len());
    println!("versions={}", versions.len());
    println!("nodes={}", nodes.len());
    for n in &nodes {
        println!(
            "node={}|{}|{}|{}",
            n.version, n.source, n.is_default, n.path
        );
    }
    if let Some(def) = get_default_node_entry(&cfg, &nodes) {
        println!("default_node={}|{}", def.version, def.path);
    } else {
        println!("default_node=none");
    }
}

pub fn run_headless_import() {
    let state = AppState::new();
    let cfg = state.config.lock().unwrap().clone();
    match import_local_dsh(&state.paths, &cfg) {
        Ok(n) => {
            println!("imported={}", n);
            println!("instances={}", get_instances(&state.paths).len());
        }
        Err(e) => {
            eprintln!("import error: {}", e);
            std::process::exit(1);
        }
    }
}
