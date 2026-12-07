use crate::fs_utils::{safe_delete_tree, test_dir_writable};
use crate::models::{AppUpdateInfo, UpdateDownloadUrl};
use serde_json::Value;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use uuid::Uuid;

pub fn current_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

pub fn parse_ver_tuple(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let main = clean.split('-').next().unwrap_or(clean);
    let mut parts = main.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    parse_ver_tuple(latest) > parse_ver_tuple(current)
}

pub async fn check_github_release(repo: &str) -> Result<AppUpdateInfo, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("dsh-launcher-rs")
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("检查更新网络请求失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回状态码 {}", resp.status()));
    }

    let release: Value = resp
        .json()
        .await
        .map_err(|e| format!("解析发布信息失败: {}", e))?;

    let current = current_app_version();
    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let latest_clean = tag.trim_start_matches('v').to_string();
    let has_update = !tag.is_empty() && is_newer_version(&tag, &current);
    let release_notes = release
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let html_url = release
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut preferred_zips = Vec::new();
    let mut other_zips = Vec::new();
    if let Some(assets) = release.get("assets").and_then(|a| a.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dl = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let lower = name.to_lowercase();
            if !dl.is_empty() && lower.ends_with(".zip") {
                let item = UpdateDownloadUrl {
                    label: name.to_string(),
                    url: dl.to_string(),
                };
                if lower.contains("update") {
                    preferred_zips.push(item);
                } else {
                    other_zips.push(item);
                }
            }
        }
    }
    preferred_zips.extend(other_zips);
    let download_urls = preferred_zips;

    Ok(AppUpdateInfo {
        current_version: current,
        latest_version: if latest_clean.is_empty() {
            tag
        } else {
            latest_clean
        },
        has_update,
        release_notes,
        html_url,
        download_urls,
    })
}

/// Apply a zip update containing `dsh-launcher-rs.exe` by atomically renaming the running exe to `.old`.
pub async fn download_and_apply_update(
    download_urls: &[UpdateDownloadUrl],
    install_root: &Path,
) -> Result<String, String> {
    if !test_dir_writable(install_root) {
        return Err(format!(
            "安装目录没有写入权限，无法执行热更新：{}",
            install_root.display()
        ));
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("dsh-launcher-rs")
        .build()
        .map_err(|e| e.to_string())?;

    let mut bytes: Option<Vec<u8>> = None;
    let mut last_err = String::from("没有可用的更新包地址");
    for entry in download_urls {
        if !entry.url.to_lowercase().ends_with(".zip") {
            continue;
        }
        match client.get(&entry.url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) => {
                    bytes = Some(b.to_vec());
                    break;
                }
                Err(e) => last_err = e.to_string(),
            },
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = e.to_string(),
        }
    }

    let zip_bytes = bytes.ok_or_else(|| format!("热更新下载失败: {}", last_err))?;
    let stage = std::env::temp_dir().join(format!("dsh-rs-update-{}", Uuid::new_v4().simple()));
    let extract_dir = stage.join("extract");
    fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

    let zip_path = stage.join("update.zip");
    fs::write(&zip_path, &zip_bytes).map_err(|e| e.to_string())?;

    let result = (|| -> Result<String, String> {
        let file = File::open(&zip_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            let out_path = extract_dir.join(rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            } else {
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut out_file = File::create(&out_path).map_err(|e| e.to_string())?;
                io::copy(&mut entry, &mut out_file).map_err(|e| e.to_string())?;
            }
        }

        // Locate new dsh-launcher-rs.exe
        let new_exe = find_file_recursive(&extract_dir, "dsh-launcher-rs.exe")
            .ok_or_else(|| "更新包中未找到 dsh-launcher-rs.exe".to_string())?;

        let cur_exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let old_exe = PathBuf::from(format!("{}.old", cur_exe.to_string_lossy()));
        let _ = fs::remove_file(&old_exe);
        fs::rename(&cur_exe, &old_exe)
            .map_err(|e| format!("无法暂存当前可执行文件: {}", e))?;

        if let Err(e) = fs::copy(&new_exe, &cur_exe) {
            let _ = fs::rename(&old_exe, &cur_exe);
            return Err(format!("写入新版可执行文件失败（已回滚）: {}", e));
        }

        Ok("热更新已应用，准备重启".to_string())
    })();

    let _ = safe_delete_tree(&stage);
    result
}

fn find_file_recursive(dir: &Path, filename: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_file() {
            if let Some(n) = p.file_name().and_then(|s| s.to_str()) {
                if n.eq_ignore_ascii_case(filename) {
                    return Some(p);
                }
            }
        } else if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, filename) {
                return Some(found);
            }
        }
    }
    None
}

pub fn cleanup_old_exe() {
    if let Ok(cur) = std::env::current_exe() {
        let old = PathBuf::from(format!("{}.old", cur.to_string_lossy()));
        if old.is_file() {
            let _ = fs::remove_file(old);
        }
    }
}

pub fn restart_self_detached() -> Result<(), String> {
    let cur = std::env::current_exe().map_err(|e| e.to_string())?;
    let pid = std::process::id();
    Command::new(&cur)
        .args(["--wait-pid", &pid.to_string()])
        .spawn()
        .map_err(|e| format!("重启自身失败: {}", e))?;
    Ok(())
}
