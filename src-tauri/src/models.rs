use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_cfg_version")]
    pub version: u32,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_registry")]
    pub registry: String,
    #[serde(default)]
    pub node_path: String,
    #[serde(default)]
    pub versions_dir: String,
}

fn default_cfg_version() -> u32 {
    2
}
fn default_theme() -> String {
    "light".to_string()
}
fn default_registry() -> String {
    "https://registry.npmjs.org/".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 2,
            theme: default_theme(),
            registry: default_registry(),
            node_path: String::new(),
            versions_dir: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceConfig {
    pub name: String,
    pub dsh_version: String,
    pub port: u16,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_home: Option<bool>,
    #[serde(skip)]
    pub dir: String,
}

impl InstanceConfig {
    pub fn effective_home_mode(&self) -> String {
        if let Some(ref m) = self.home_mode {
            if !m.is_empty() {
                return m.clone();
            }
        }
        if self.share_home.unwrap_or(false) {
            return "shared".to_string();
        }
        "own".to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceView {
    pub name: String,
    pub dsh_version: String,
    pub version_label: String,
    pub home_mode: String,
    pub mode_label: String,
    pub node_label: String,
    pub node_path: String,
    pub port: u16,
    pub status: String,       // "stopped" | "starting" | "running" | "exited"
    pub status_label: String, // "已停止" | "启动中" | "运行中" | "已退出"
    pub url: String,
    pub home: String,
    pub cwd: String,
    pub source: Option<String>,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRow {
    pub version: String,
    pub display: String,
    pub state_label: String,
    pub usage_label: String,
    pub source: String,
    pub ok: bool,
    pub used_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryPreset {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryInfo {
    pub latest: String,
    pub next: String,
    pub alpha: String,
    pub versions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrySpeedResult {
    pub name: String,
    pub url: String,
    pub ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeEntry {
    pub version: String,
    pub sort_key: (u64, u64, u64),
    pub path: String,
    pub source: String,
    pub is_default: bool,
    pub is_active: bool,
    pub display: String,
    pub source_label: String,
    pub active_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginItem {
    pub name: String,
    pub spec: String,
    pub kind: String, // "External" | "Builtin"
    pub in_bundles: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSourceOption {
    pub key: String,
    pub label: String,
    pub home_path: String,
    pub version: String,
    pub plugins: Vec<PluginItem>,
    pub is_desktop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTargetOption {
    pub key: String,
    pub label: String,
    pub home_path: String,
    pub version: String,
    pub plugins: Vec<PluginItem>,
    pub supported_builtins: Option<Vec<String>>,
    pub is_source: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMigrationContext {
    pub sources: Vec<PluginSourceOption>,
    pub targets: Vec<PluginTargetOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMigrationRequest {
    pub source_key: String,
    pub target_key: String,
    pub plugins: Vec<PluginItem>,
    pub match_target_version: bool,
    pub sync_patch_config: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionUsageInfo {
    pub version: String,
    pub version_dir: String,
    pub version_size: u64,
    pub version_size_label: String,
    pub npm_instances: Vec<String>,
    pub npm_size: u64,
    pub npm_size_label: String,
    pub source_instances: Vec<SourceInstanceBrief>,
    pub source_size: u64,
    pub source_size_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInstanceBrief {
    pub name: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceRequest {
    pub name: String,
    pub dsh_version: String,
    pub port: u16,
    pub cwd: String,
    pub node_path: String,
    pub home_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartConflictCheck {
    pub conflicting_instances: Vec<String>,
    pub home_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortCheckResult {
    pub valid: bool,
    pub conflict_instance: Option<String>,
    pub port_free: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_notes: String,
    pub html_url: String,
    pub download_urls: Vec<UpdateDownloadUrl>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadUrl {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBootstrap {
    pub app_version: String,
    pub install_root: String,
    pub data_root: String,
    pub versions_root: String,
    pub versions_in_app_dir: bool,
    pub config: AppConfig,
    pub registry_presets: Vec<RegistryPreset>,
    pub instances: Vec<InstanceView>,
    pub versions: Vec<VersionRow>,
    pub nodes: Vec<NodeEntry>,
    pub free_port: u16,
    pub default_cwd: String,
    pub active_log_path: String,
    pub installing_version: Option<String>,
    pub migrating_plugins: bool,
    pub pending_restart_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEventPayload {
    pub text: String,
    pub log_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatePayload {
    pub busy: bool,
    pub text: String,
}

pub fn core_profile_bundles() -> HashSet<&'static str> {
    HashSet::from([
        "@deepseek-ai/dsh-base",
        "@deepseek-ai/dsh-web-app",
        "@deepseek-ai/dsh-desktop-app",
        "@deepseek-ai/dsh-cli",
    ])
}
