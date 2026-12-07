use crate::config::{get_instance_home, get_instances, read_config, AppPaths};
use crate::models::{
    AppConfig, AppUpdateInfo, InstallStatePayload, InstanceView, LogEventPayload, NodeEntry,
};
use crate::node_env::{find_node_installations, get_instance_node_label};
use crate::registry::get_installed_versions;
use chrono::Local;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone)]
pub struct RunningInstance {
    pub pid: u32,
    pub port: u16,
    pub ready: bool,
    pub exited: bool,
    pub exit_code: Option<i32>,
    pub url: String,
    pub out_log: String,
    pub err_log: String,
    pub home: String,
}

pub struct AppState {
    pub paths: AppPaths,
    pub config: Mutex<AppConfig>,
    pub nodes: Mutex<Vec<NodeEntry>>,
    pub running: Mutex<HashMap<String, RunningInstance>>,
    pub installing_version: Mutex<Option<String>>,
    pub migrating_plugins: Mutex<bool>,
    pub active_log_path: Mutex<String>,
    pub pending_restart_version: Mutex<Option<String>>,
    pub latest_update: Mutex<Option<AppUpdateInfo>>,
    pub skip_close_prompt: Mutex<bool>,
}

impl AppState {
    pub fn new() -> Self {
        let paths = AppPaths::resolve();
        let cfg = read_config(&paths);
        let nodes = find_node_installations(&paths, &cfg);
        Self {
            paths,
            config: Mutex::new(cfg),
            nodes: Mutex::new(nodes),
            running: Mutex::new(HashMap::new()),
            installing_version: Mutex::new(None),
            migrating_plugins: Mutex::new(false),
            active_log_path: Mutex::new(String::new()),
            pending_restart_version: Mutex::new(None),
            latest_update: Mutex::new(None),
            skip_close_prompt: Mutex::new(false),
        }
    }

    pub fn current_paths(&self) -> AppPaths {
        let mut p = self.paths.clone();
        let ver_dir = self.config.lock().unwrap().versions_dir.clone();
        p.apply_versions_dir(&ver_dir);
        p
    }

    pub fn build_instance_views(&self) -> Vec<InstanceView> {
        let paths = self.current_paths();
        let cfg = self.config.lock().unwrap().clone();
        let nodes = self.nodes.lock().unwrap().clone();
        let running = self.running.lock().unwrap().clone();
        let instances = get_instances(&paths);

        instances
            .into_iter()
            .map(|inst| {
                let home_mode = inst.effective_home_mode();
                let mode_label = match home_mode.as_str() {
                    "hybrid" => "桌面数据/独立插件",
                    "shared" => "共享配置",
                    "workspaces" => "共享工作区",
                    "desktop" => "完整桌面端",
                    _ => "独立配置",
                }
                .to_string();

                let version_label = if inst.source.is_some() {
                    format!("源码 {}", inst.dsh_version)
                } else {
                    inst.dsh_version.clone()
                };

                let home = get_instance_home(&self.paths, &inst)
                    .to_string_lossy()
                    .to_string();
                let node_label = get_instance_node_label(&cfg, &nodes, &inst);

                let (status, status_label, url) = match running.get(&inst.name) {
                    Some(r) if r.exited => ("exited".to_string(), "已退出".to_string(), r.url.clone()),
                    Some(r) if r.ready => ("running".to_string(), "运行中".to_string(), r.url.clone()),
                    Some(r) => ("starting".to_string(), "启动中".to_string(), r.url.clone()),
                    None => ("stopped".to_string(), "已停止".to_string(), String::new()),
                };

                InstanceView {
                    name: inst.name,
                    dsh_version: inst.dsh_version,
                    version_label,
                    home_mode,
                    mode_label,
                    node_label,
                    node_path: inst.node_path.unwrap_or_default(),
                    port: inst.port,
                    status,
                    status_label,
                    url,
                    home,
                    cwd: inst.cwd,
                    source: inst.source,
                    dir: inst.dir,
                }
            })
            .collect()
    }

    pub fn running_count(&self) -> usize {
        self.running
            .lock()
            .unwrap()
            .values()
            .filter(|r| !r.exited)
            .count()
    }

    pub fn active_running_names(&self) -> Vec<String> {
        self.running
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, r)| !r.exited)
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn write_crash(&self, where_tag: &str, err: &str) {
        let log_file = self.paths.logs_root.join("crash.log");
        let _ = fs::create_dir_all(&self.paths.logs_root);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file) {
            let line = format!(
                "{}  [{}]  {}\n\n",
                Local::now().format("%Y-%m-%d %H:%M:%S"),
                where_tag,
                err
            );
            let _ = f.write_all(line.as_bytes());
        }
    }

    pub fn emit_log(&self, app: &AppHandle, text: impl Into<String>, log_path: Option<String>) {
        if let Some(ref lp) = log_path {
            *self.active_log_path.lock().unwrap() = lp.clone();
        }
        let payload = LogEventPayload {
            text: text.into(),
            log_path,
        };
        let _ = app.emit("log-append", payload);
    }

    pub fn emit_clear_log(&self, app: &AppHandle, log_path: Option<String>) {
        if let Some(ref lp) = log_path {
            *self.active_log_path.lock().unwrap() = lp.clone();
        }
        let _ = app.emit("log-clear", log_path.unwrap_or_default());
    }

    pub fn emit_instances(&self, app: &AppHandle) {
        let views = self.build_instance_views();
        let _ = app.emit("instances-changed", views);
    }

    pub fn emit_versions(&self, app: &AppHandle) {
        let paths = self.current_paths();
        let rows = get_installed_versions(&paths);
        let _ = app.emit("versions-changed", rows);
    }

    pub fn emit_install_state(&self, app: &AppHandle, busy: bool, text: impl Into<String>) {
        let _ = app.emit(
            "install-state",
            InstallStatePayload {
                busy,
                text: text.into(),
            },
        );
    }
}
