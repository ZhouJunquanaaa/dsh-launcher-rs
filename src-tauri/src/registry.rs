use crate::config::{get_instances, save_instance, AppPaths};
use crate::fs_utils::user_home_dir;
use crate::models::{
    InstanceConfig, RegistryInfo, RegistryPreset, RegistrySpeedResult, VersionRow,
};
use crate::node_env::{find_executables_in_path, find_node_installations};
use crate::process::get_free_port;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn registry_presets() -> Vec<RegistryPreset> {
    vec![
        RegistryPreset {
            name: "npm 官方".to_string(),
            url: "https://registry.npmjs.org/".to_string(),
        },
        RegistryPreset {
            name: "淘宝 npmmirror".to_string(),
            url: "https://registry.npmmirror.com/".to_string(),
        },
        RegistryPreset {
            name: "腾讯云".to_string(),
            url: "https://mirrors.cloud.tencent.com/npm/".to_string(),
        },
        RegistryPreset {
            name: "华为云".to_string(),
            url: "https://repo.huaweicloud.com/repository/npm/".to_string(),
        },
    ]
}

pub fn get_registry_label(url: &str) -> String {
    for p in registry_presets() {
        if p.url.eq_ignore_ascii_case(url) {
            return p.name;
        }
    }
    url.to_string()
}

pub fn resolve_registry_input(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with("http://") || text.starts_with("https://") {
        return Some(text.to_string());
    }
    for p in registry_presets() {
        if p.name == text {
            return Some(p.url);
        }
    }
    None
}

pub fn get_installed_versions(paths: &AppPaths) -> Vec<VersionRow> {
    let all_instances = get_instances(paths);
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&paths.versions_root) else {
        return rows;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let pkg = dir
            .join("node_modules")
            .join("@deepseek-ai")
            .join("dsh")
            .join("package.json");
        if !pkg.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&pkg) else {
            continue;
        };
        let Ok(vjson) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(ver) = vjson.get("version").and_then(|v| v.as_str()) else {
            continue;
        };
        let bin = dir
            .join("node_modules")
            .join("@deepseek-ai")
            .join("dsh")
            .join("lib")
            .join("bin.js");
        let ok = bin.is_file();
        let used_count = all_instances.iter().filter(|i| i.dsh_version == ver).count();
        rows.push(VersionRow {
            version: ver.to_string(),
            display: if ok {
                ver.to_string()
            } else {
                format!("{}（不完整）", ver)
            },
            state_label: if ok {
                "正常".to_string()
            } else {
                "不完整".to_string()
            },
            usage_label: if used_count > 0 {
                format!("{} 个实例", used_count)
            } else {
                "未使用".to_string()
            },
            source: r"versions\".to_string(),
            ok,
            used_count,
        });
    }
    rows.sort_by(|a, b| b.version.cmp(&a.version));
    rows
}

pub async fn fetch_registry_info(registry_url: &str) -> Result<RegistryInfo, String> {
    let base = registry_url.trim_end_matches('/');
    let url = format!("{}/@deepseek-ai%2Fdsh", base);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent("dsh-launcher-rs")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("请求 registry 失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("registry 返回状态码 {}", resp.status()));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析 registry JSON 失败: {}", e))?;

    let tags = body.get("dist-tags");
    let latest = tags
        .and_then(|t| t.get("latest"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let next = tags
        .and_then(|t| t.get("next"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let alpha = tags
        .and_then(|t| t.get("alpha"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut versions: Vec<String> = body
        .get("versions")
        .and_then(|v| v.as_object())
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    versions.sort_by(|a, b| b.cmp(a));

    Ok(RegistryInfo {
        latest,
        next,
        alpha,
        versions,
    })
}

pub async fn test_single_registry(name: String, url: String, timeout_secs: u64) -> RegistrySpeedResult {
    let base = url.trim_end_matches('/');
    let probe = format!("{}/@deepseek-ai%2Fdsh", base);
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent("dsh-launcher-rs")
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return RegistrySpeedResult {
                name,
                url,
                ms: None,
                error: Some(e.to_string()),
            };
        }
    };
    let start = Instant::now();
    match client.get(&probe).send().await {
        Ok(r) if r.status().is_success() => RegistrySpeedResult {
            name,
            url,
            ms: Some(start.elapsed().as_millis() as u64),
            error: None,
        },
        Ok(r) => RegistrySpeedResult {
            name,
            url,
            ms: None,
            error: Some(format!("HTTP {}", r.status())),
        },
        Err(e) => RegistrySpeedResult {
            name,
            url,
            ms: None,
            error: Some(e.to_string()),
        },
    }
}

pub async fn test_all_registries() -> Vec<RegistrySpeedResult> {
    let presets = registry_presets();
    let mut handles = Vec::new();
    for p in presets {
        handles.push(tokio::spawn(async move {
            test_single_registry(p.name, p.url, 6).await
        }));
    }
    let mut results = Vec::new();
    for h in handles {
        if let Ok(r) = h.await {
            results.push(r);
        }
    }
    results
}

/// Scan local machine for globally installed `@deepseek-ai/dsh` packages and import as instances.
pub fn import_local_dsh(paths: &AppPaths, cfg: &crate::models::AppConfig) -> Result<usize, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    // 1. NVM roots
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["NVM_HOME", "NVM_ROOT"] {
        if let Ok(v) = std::env::var(var) {
            let p = PathBuf::from(v);
            if p.is_dir() {
                roots.push(p);
            }
        }
    }
    for node_exe in find_executables_in_path(&["node.exe"]) {
        if let Some(dir) = node_exe.parent() {
            if let Some(leaf) = dir.file_name().and_then(|s| s.to_str()) {
                if leaf.eq_ignore_ascii_case(".nodejs") || leaf.eq_ignore_ascii_case(".shim") {
                    if let Some(parent) = dir.parent() {
                        roots.push(parent.to_path_buf());
                    }
                }
            }
        }
    }
    for root in roots {
        let installs = root.join("installs");
        if let Ok(entries) = fs::read_dir(&installs) {
            for e in entries.flatten() {
                let pkg = e
                    .path()
                    .join("node_modules")
                    .join("@deepseek-ai")
                    .join("dsh")
                    .join("package.json");
                if pkg.is_file() {
                    candidates.push(pkg);
                }
            }
        }
    }

    // 2. dsh in PATH
    for dsh_bin in find_executables_in_path(&["dsh.cmd", "dsh.exe", "dsh"]) {
        if let Some(base) = dsh_bin.parent() {
            let pkg = base
                .join("node_modules")
                .join("@deepseek-ai")
                .join("dsh")
                .join("package.json");
            if pkg.is_file() {
                candidates.push(pkg);
            }
        }
    }

    // 3. Discovered Node installations
    for n in find_node_installations(paths, cfg) {
        if let Some(node_dir) = Path::new(&n.path).parent() {
            let pkg = node_dir
                .join("node_modules")
                .join("@deepseek-ai")
                .join("dsh")
                .join("package.json");
            if pkg.is_file() {
                candidates.push(pkg);
            }
        }
    }

    let sanitize_re = Regex::new(r"[^\w\.\-]").unwrap();
    let mut seen_bins: HashSet<String> = HashSet::new();
    let mut added = 0usize;
    let cwd = user_home_dir().to_string_lossy().to_string();

    for pkg in candidates {
        let Ok(raw) = fs::read_to_string(&pkg) else {
            continue;
        };
        let Ok(vjson) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(ver) = vjson.get("version").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(pkg_dir) = pkg.parent() else {
            continue;
        };
        let bin = pkg_dir.join("lib").join("bin.js");
        if !bin.is_file() {
            continue;
        }
        let bin_str = bin.to_string_lossy().to_string();
        if !seen_bins.insert(bin_str.to_lowercase()) {
            continue;
        }

        let existing = get_instances(paths);
        if existing
            .iter()
            .any(|i| i.bin.as_deref().map(|b| b.eq_ignore_ascii_case(&bin_str)).unwrap_or(false))
        {
            continue;
        }

        let mut name = sanitize_re.replace_all(ver, "_").to_string();
        if existing.iter().any(|i| i.name.eq_ignore_ascii_case(&name)) {
            name = format!("{}-{}", name, added);
        }

        let port = get_free_port(paths);
        let inst = InstanceConfig {
            name,
            dsh_version: ver.to_string(),
            port,
            cwd: cwd.clone(),
            notes: "imported".to_string(),
            bin: Some(bin_str),
            source: None,
            node_path: None,
            home_mode: None,
            share_home: None,
            dir: String::new(),
        };
        save_instance(paths, &inst)?;
        added += 1;
    }

    Ok(added)
}
