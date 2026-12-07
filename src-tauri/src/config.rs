use crate::fs_utils::{
    copy_dir_merge, desktop_dsh_home, is_reparse_point, link_shared_directory, resolve_real_path,
    safe_delete_tree, test_dir_writable, unlink_directory_junction, write_utf8_no_bom,
};
use crate::models::{AppConfig, InstanceConfig};
use chrono::Local;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub install_root: PathBuf,
    pub data_root: PathBuf,
    pub settings_path: PathBuf,
    pub versions_root: PathBuf,
    pub instances_root: PathBuf,
    pub logs_root: PathBuf,
    pub trash_root: PathBuf,
    pub shared_home: PathBuf,
    pub shared_workspaces: PathBuf,
    pub shared_sessions: PathBuf,
}

impl AppPaths {
    /// Resolve independent data directory for dsh-launcher-rs (never touches old PowerShell launcher data).
    /// Prefers storing data & installed dsh versions inside the program directory to save C: drive space.
    pub fn resolve() -> Self {
        let install_root = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let data_file = install_root.join("data-dir.txt");
        let data_root = if let Ok(env_dir) = std::env::var("DSH_LAUNCHER_RS_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                PathBuf::from(trimmed)
            } else {
                default_independent_data_root(&install_root)
            }
        } else if let Ok(raw) = fs::read_to_string(&data_file) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                PathBuf::from(trimmed)
            } else {
                default_independent_data_root(&install_root)
            }
        } else {
            default_independent_data_root(&install_root)
        };

        let settings_path = data_root.join("settings.json");
        let default_versions = data_root.join("versions");

        let mut paths = Self {
            settings_path,
            versions_root: default_versions,
            instances_root: data_root.join("instances"),
            logs_root: data_root.join("logs"),
            trash_root: data_root.join(".trash"),
            shared_home: data_root.join("shared-home"),
            shared_workspaces: data_root.join("shared-workspaces"),
            shared_sessions: data_root.join("shared-sessions"),
            install_root,
            data_root,
        };

        let cfg = read_config(&paths);
        paths.apply_versions_dir(&cfg.versions_dir);

        let _ = fs::create_dir_all(&paths.versions_root);
        let _ = fs::create_dir_all(&paths.instances_root);
        let _ = fs::create_dir_all(&paths.logs_root);
        paths
    }

    pub fn app_base_dir(&self) -> PathBuf {
        cargo_workspace_root(&self.install_root).unwrap_or_else(|| self.install_root.clone())
    }

    pub fn app_versions_dir(&self) -> PathBuf {
        self.app_base_dir().join("versions")
    }

    pub fn apply_versions_dir(&mut self, configured: &str) {
        let trimmed = configured.trim();
        if trimmed.is_empty() {
            self.versions_root = self.data_root.join("versions");
        } else {
            self.versions_root = PathBuf::from(trimmed);
        }
    }

    pub fn is_versions_in_app_dir(&self) -> bool {
        let app_base = self
            .app_base_dir()
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase();
        let ver_dir = self
            .versions_root
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase();
        ver_dir == app_base || ver_dir.starts_with(&format!("{}\\", app_base))
    }
}

/// Detect if exe is running from `<workspace>/target/(debug|release)` during local builds.
fn cargo_workspace_root(exe_dir: &Path) -> Option<PathBuf> {
    let leaf = exe_dir.file_name()?.to_str()?;
    if !leaf.eq_ignore_ascii_case("release") && !leaf.eq_ignore_ascii_case("debug") {
        return None;
    }
    let parent = exe_dir.parent()?;
    if !parent.file_name()?.to_str()?.eq_ignore_ascii_case("target") {
        return None;
    }
    let ws = parent.parent()?;
    if ws.join("Cargo.toml").is_file() {
        return Some(ws.to_path_buf());
    }
    None
}

fn default_independent_data_root(install_root: &Path) -> PathBuf {
    // 1. If running directly from cargo target/(debug|release), store data in `<workspace>/data` (gitignored).
    if let Some(ws) = cargo_workspace_root(install_root) {
        return ws.join("data");
    }
    // 2. Portable / user-chosen install directory: store data right inside `<install_root>/data` to save C: drive space.
    if test_dir_writable(install_root) {
        return install_root.join("data");
    }
    // 3. Fallback when installed in a read-only location (e.g. Program Files without data-dir.txt).
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        if !local_app_data.trim().is_empty() {
            return PathBuf::from(local_app_data).join("dsh-launcher-rs");
        }
    }
    install_root.join("data")
}

pub fn read_config(paths: &AppPaths) -> AppConfig {
    let Ok(raw) = fs::read_to_string(&paths.settings_path) else {
        return AppConfig::default();
    };
    let mut cfg: AppConfig = serde_json::from_str(&raw).unwrap_or_default();
    if cfg.theme != "light" && cfg.theme != "dark" {
        cfg.theme = "light".to_string();
    }
    if cfg.registry.trim().is_empty() {
        cfg.registry = "https://registry.npmjs.org/".to_string();
    }
    cfg
}

pub fn save_config(paths: &AppPaths, cfg: &AppConfig) -> Result<(), String> {
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    write_utf8_no_bom(&paths.settings_path, &text)
}

pub fn get_instance_dir(paths: &AppPaths, name: &str) -> PathBuf {
    paths.instances_root.join(name)
}

pub fn get_instances(paths: &AppPaths) -> Vec<InstanceConfig> {
    let mut list = Vec::new();
    let Ok(entries) = fs::read_dir(&paths.instances_root) else {
        return list;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let file = dir.join("instance.json");
        if !file.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&file) {
            if let Ok(mut inst) = serde_json::from_str::<InstanceConfig>(&raw) {
                inst.dir = dir.to_string_lossy().to_string();
                list.push(inst);
            }
        }
    }
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

pub fn get_instance_home(paths: &AppPaths, inst: &InstanceConfig) -> PathBuf {
    match inst.effective_home_mode().as_str() {
        "desktop" => desktop_dsh_home(),
        "shared" => {
            let _ = fs::create_dir_all(&paths.shared_home);
            paths.shared_home.clone()
        }
        _ => {
            if !inst.dir.is_empty() {
                PathBuf::from(&inst.dir).join("home")
            } else {
                get_instance_dir(paths, &inst.name).join("home")
            }
        }
    }
}

pub fn save_instance(paths: &AppPaths, inst: &InstanceConfig) -> Result<PathBuf, String> {
    let dir = if !inst.dir.is_empty() {
        PathBuf::from(&inst.dir)
    } else {
        get_instance_dir(paths, &inst.name)
    };
    fs::create_dir_all(&dir).map_err(|e| format!("创建实例目录失败: {}", e))?;

    let mut clean = inst.clone();
    let mode = inst.effective_home_mode();
    clean.home_mode = if mode == "own" { None } else { Some(mode) };
    clean.share_home = None;
    if clean.node_path.as_deref().unwrap_or("").is_empty() {
        clean.node_path = None;
    }
    if clean.bin.as_deref().unwrap_or("").is_empty() {
        clean.bin = None;
    }
    if clean.source.as_deref().unwrap_or("").is_empty() {
        clean.source = None;
    }

    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    write_utf8_no_bom(&dir.join("instance.json"), &json)?;
    Ok(dir)
}

pub fn get_bin_path(paths: &AppPaths, version: &str) -> PathBuf {
    paths
        .versions_root
        .join(version)
        .join("node_modules")
        .join("@deepseek-ai")
        .join("dsh")
        .join("lib")
        .join("bin.js")
}

pub fn get_instance_bin(paths: &AppPaths, inst: &InstanceConfig) -> Option<PathBuf> {
    if let Some(ref b) = inst.bin {
        let p = PathBuf::from(b);
        if p.is_file() {
            return Some(p);
        }
    }
    let derived = get_bin_path(paths, &inst.dsh_version);
    if derived.is_file() {
        return Some(derived);
    }
    None
}

pub fn seed_home(home_path: &Path) {
    let desktop = desktop_dsh_home();
    if !desktop.exists() {
        return;
    }
    for f in ["settings.yaml", ".credentials.yaml", ".env"] {
        let src = desktop.join(f);
        let dst = home_path.join(f);
        if src.is_file() && !dst.exists() {
            let _ = fs::copy(&src, &dst);
        }
    }
}

pub fn seed_settings_file(home_path: &Path) {
    let target = home_path.join("settings.yaml");
    if target.exists() {
        return;
    }
    let src = desktop_dsh_home().join("settings.yaml");
    if src.is_file() {
        let _ = fs::copy(&src, &target);
    }
}

#[derive(Debug, Clone)]
pub struct YamlEntry {
    pub id: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedYamlEntries {
    pub header: Vec<String>,
    pub entries: Vec<YamlEntry>,
}

/// Split top-level `- ` list entries from `cordis.patch.yml` preserving exact formatting & comments.
pub fn split_yaml_top_level_entries(content: &str) -> ParsedYamlEntries {
    let id_re = Regex::new(r#"^- id:\s*['"]?([A-Za-z0-9_\-/]+)['"]?"#).unwrap();
    let mut header: Vec<String> = Vec::new();
    let mut entries: Vec<YamlEntry> = Vec::new();
    let mut cur_lines: Option<Vec<String>> = None;
    let mut cur_id = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r').to_string();
        if line.starts_with("- ") {
            if let Some(lines) = cur_lines.take() {
                entries.push(YamlEntry {
                    id: std::mem::take(&mut cur_id),
                    lines,
                });
            }
            cur_id = id_re
                .captures(&line)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            cur_lines = Some(vec![line]);
        } else if let Some(ref mut lines) = cur_lines {
            lines.push(line);
        } else if line.trim() != "[]" {
            header.push(line);
        }
    }

    if let Some(lines) = cur_lines {
        entries.push(YamlEntry { id: cur_id, lines });
    }

    ParsedYamlEntries { header, entries }
}

/// Sync desktop `~/.dsh` model provider configs & credentials into an instance home.
/// When `force == false`, runs ONLY once per instance (protected by `.models-seeded` marker),
/// so user edits/deletions inside the instance always persist across restarts.
pub fn sync_desktop_model_config(home_path: &Path, force: bool) -> bool {
    let desktop_home = desktop_dsh_home();
    if !desktop_home.exists() {
        return false;
    }

    let marker = home_path.join(".models-seeded");
    let profile_web_dir = home_path.join("profiles").join("web");
    let inst_patch = profile_web_dir.join("cordis.patch.yml");
    let llm_marker_re = Regex::new(r#"(?m)^- id:\s*['"]?llm-"#).unwrap();

    if !force {
        if marker.is_file() {
            return false;
        }
        if let Ok(existing_raw) = fs::read_to_string(&inst_patch) {
            if llm_marker_re.is_match(&existing_raw) {
                let _ = write_utf8_no_bom(&marker, &Local::now().to_rfc3339());
                return false;
            }
        }
    }

    // 1. Sync credentials & .env
    for f in [".credentials.yaml", ".env"] {
        let src = desktop_home.join(f);
        let dst = home_path.join(f);
        if src.is_file() && (force || !dst.is_file()) {
            let _ = fs::copy(&src, &dst);
        }
    }

    // 2. Sync model entries from desktop cordis.patch.yml
    let mut desktop_patch = desktop_home
        .join("profiles")
        .join("desktop")
        .join("cordis.patch.yml");
    if !desktop_patch.is_file() {
        desktop_patch = desktop_home
            .join("profiles")
            .join("web")
            .join("cordis.patch.yml");
    }

    if !desktop_patch.is_file() {
        seed_settings_file(home_path);
        let _ = write_utf8_no_bom(&marker, &Local::now().to_rfc3339());
        return true;
    }

    let Ok(src_raw) = fs::read_to_string(&desktop_patch) else {
        return false;
    };
    let src_parsed = split_yaml_top_level_entries(&src_raw);
    let model_re =
        Regex::new(r"^(llm-|agent-default-model$|subagent-model-selection-settings$)").unwrap();
    let model_entries: Vec<YamlEntry> = src_parsed
        .entries
        .into_iter()
        .filter(|e| !e.id.is_empty() && model_re.is_match(&e.id))
        .collect();

    if model_entries.is_empty() {
        seed_settings_file(home_path);
        let _ = write_utf8_no_bom(&marker, &Local::now().to_rfc3339());
        return true;
    }

    let model_ids: HashSet<String> = model_entries.iter().map(|e| e.id.clone()).collect();
    let _ = fs::create_dir_all(&profile_web_dir);

    let (kept_header, kept_entries) = if let Ok(dst_raw) = fs::read_to_string(&inst_patch) {
        let dst_parsed = split_yaml_top_level_entries(&dst_raw);
        let kept: Vec<YamlEntry> = dst_parsed
            .entries
            .into_iter()
            .filter(|e| e.id.is_empty() || !model_ids.contains(&e.id))
            .collect();
        (dst_parsed.header, kept)
    } else {
        (src_parsed.header, Vec::new())
    };

    let mut out_lines: Vec<String> = Vec::new();
    out_lines.extend(kept_header);
    for e in kept_entries {
        out_lines.extend(e.lines);
    }
    for m in model_entries {
        out_lines.extend(m.lines);
    }
    let content = format!("{}\n", out_lines.join("\n"));
    let _ = write_utf8_no_bom(&inst_patch, &content);
    let _ = write_utf8_no_bom(&marker, &Local::now().to_rfc3339());

    // Remove pending unimported settings.yaml so it doesn't clobber freshly synced models
    let pending_settings = home_path.join("settings.yaml");
    if pending_settings.is_file() {
        let _ = fs::remove_file(&pending_settings);
    }
    true
}

pub fn enable_hybrid_desktop_mode(home_path: &Path, force_sync_models: bool) {
    let _ = fs::create_dir_all(home_path);
    let desktop_home = desktop_dsh_home();
    let _ = fs::create_dir_all(&desktop_home);

    link_shared_directory(&home_path.join("storages"), &desktop_home.join("storages"), None);
    link_shared_directory(&home_path.join("sessions"), &desktop_home.join("sessions"), None);
    link_shared_directory(
        &home_path.join("attachments"),
        &desktop_home.join("attachments"),
        None,
    );

    let _ = sync_desktop_model_config(home_path, force_sync_models);
}

pub fn merge_workspace_file(source: &Path, target: &Path) {
    if !source.is_file() {
        return;
    }
    if !target.is_file() {
        let _ = fs::copy(source, target);
        return;
    }
    let merged = (|| -> Option<String> {
        let mut base: Value = serde_json::from_str(&fs::read_to_string(target).ok()?).ok()?;
        let extra: Value = serde_json::from_str(&fs::read_to_string(source).ok()?).ok()?;

        let extra_ws = extra
            .get("tables")?
            .get("workspaces")?
            .as_object()?
            .clone();

        for (k, v) in extra_ws {
            let exists = base
                .get("tables")
                .and_then(|t| t.get("workspaces"))
                .and_then(|w| w.as_object())
                .map(|m| m.contains_key(&k))
                .unwrap_or(false);
            if exists {
                continue;
            }
            if let Some(ws_map) = base
                .get_mut("tables")
                .and_then(|t| t.get_mut("workspaces"))
                .and_then(|w| w.as_object_mut())
            {
                ws_map.insert(k.clone(), v);
            }
            if let Some(ids) = base
                .get_mut("global")
                .and_then(|g| g.get_mut("workspaceIds"))
                .and_then(|arr| arr.as_array_mut())
            {
                let has_id = ids.iter().any(|x| x.as_str() == Some(k.as_str()));
                if !has_id {
                    ids.push(Value::String(k));
                }
            }
        }
        serde_json::to_string_pretty(&base).ok()
    })();

    if let Some(text) = merged {
        let _ = write_utf8_no_bom(target, &text);
    } else {
        let _ = fs::copy(source, target);
    }
}

pub fn enable_workspace_sharing(paths: &AppPaths, home_path: &Path) {
    let desktop_home = desktop_dsh_home();
    let shared = &paths.shared_workspaces;
    let _ = fs::create_dir_all(shared);

    let shared_workspace = shared.join("workspace.json");
    if !shared_workspace.is_file() {
        let desktop_ws = desktop_home.join("storages").join("workspace.json");
        if desktop_ws.is_file() {
            let _ = fs::copy(&desktop_ws, &shared_workspace);
        }
    }

    let link = home_path.join("storages");
    let norm_shared = resolve_real_path(shared)
        .trim_end_matches('\\')
        .to_lowercase();
    let mut already_linked = false;

    if link.exists() || is_reparse_point(&link) {
        if is_reparse_point(&link) {
            let cur = resolve_real_path(&link)
                .trim_end_matches('\\')
                .to_lowercase();
            if cur == norm_shared && !norm_shared.is_empty() {
                already_linked = true;
            } else {
                unlink_directory_junction(&link);
            }
        }
    }

    if !already_linked {
        if link.exists() {
            let old_ws = link.join("workspace.json");
            if old_ws.is_file() {
                merge_workspace_file(&old_ws, &shared_workspace);
            }
            if let Ok(entries) = fs::read_dir(&link) {
                for entry in entries.flatten() {
                    if entry.file_name() == "workspace.json" {
                        continue;
                    }
                    let src = entry.path();
                    let dst = shared.join(entry.file_name());
                    if src.is_dir() {
                        copy_dir_merge(&src, &dst);
                    } else if !dst.exists() {
                        let _ = fs::copy(&src, &dst);
                    }
                }
            }
            let _ = safe_delete_tree(&link);
        }
        if !link.exists() && !is_reparse_point(&link) {
            let _ = junction::create(shared, &link);
        }
    }

    link_shared_directory(
        &home_path.join("sessions"),
        &paths.shared_sessions,
        Some(&desktop_home.join("sessions")),
    );
    unlink_directory_junction(&home_path.join("attachments"));
}

pub fn prepare_instance_home(paths: &AppPaths, inst: &InstanceConfig) -> PathBuf {
    let home_path = get_instance_home(paths, inst);
    match inst.effective_home_mode().as_str() {
        "hybrid" => enable_hybrid_desktop_mode(&home_path, false),
        "workspaces" => {
            let _ = fs::create_dir_all(&home_path);
            seed_settings_file(&home_path);
            enable_workspace_sharing(paths, &home_path);
        }
        "own" => {
            let _ = fs::create_dir_all(&home_path);
            seed_settings_file(&home_path);
        }
        _ => {
            let _ = fs::create_dir_all(&home_path);
        }
    }
    home_path
}
