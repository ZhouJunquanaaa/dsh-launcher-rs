use crate::config::{get_instances, AppPaths};
use crate::fs_utils::resolve_real_path;
use crate::models::{AppConfig, InstanceConfig, NodeEntry};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn parse_semver_key(text: &str) -> (u64, u64, u64) {
    let re = Regex::new(r"(\d+)\.(\d+)\.(\d+)").unwrap();
    if let Some(cap) = re.captures(text) {
        let a = cap.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let b = cap.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let c = cap.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        return (a, b, c);
    }
    (0, 0, 0)
}

#[cfg(windows)]
fn read_pe_string(block: &[u8], sub_block: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::VerQueryValueW;
    let wide: Vec<u16> = sub_block.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let ok = unsafe { VerQueryValueW(block.as_ptr() as *const _, wide.as_ptr(), &mut ptr, &mut len) };
    if ok == 0 || ptr.is_null() || len == 0 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let trimmed = slice
        .iter()
        .take_while(|&&c| c != 0)
        .copied()
        .collect::<Vec<u16>>();
    let s = String::from_utf16_lossy(&trimmed).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(windows)]
fn read_node_pe_version(exe_path: &Path) -> Option<(String, (u64, u64, u64))> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let wide: Vec<u16> = exe_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut handle: u32 = 0;
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok = unsafe {
        GetFileVersionInfoW(wide.as_ptr(), handle, size, buf.as_mut_ptr() as *mut _)
    };
    if ok == 0 {
        return None;
    }

    // Try reading translation table, fall back to 040904B0
    let mut lang_codes: Vec<String> = Vec::new();
    let trans_q: Vec<u16> = r"\VarFileInfo\Translation"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len: u32 = 0;
    let tok = unsafe { VerQueryValueW(buf.as_ptr() as *const _, trans_q.as_ptr(), &mut ptr, &mut len) };
    if tok != 0 && !ptr.is_null() && len >= 4 {
        let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
        lang_codes.push(format!("{:04x}{:04x}", pair[0], pair[1]));
    }
    lang_codes.push("040904b0".to_string());
    lang_codes.push("040904e4".to_string());

    let ver_re = Regex::new(r"(\d+\.\d+\.\d+)").unwrap();
    for lc in lang_codes {
        let product = read_pe_string(&buf, &format!(r"\StringFileInfo\{}\ProductName", lc))
            .unwrap_or_default();
        let desc = read_pe_string(&buf, &format!(r"\StringFileInfo\{}\FileDescription", lc))
            .unwrap_or_default();
        let is_node = product.to_lowercase().contains("node.js")
            || desc.to_lowercase().contains("node.js");
        if !is_node {
            continue;
        }
        let raw_ver = read_pe_string(&buf, &format!(r"\StringFileInfo\{}\ProductVersion", lc))
            .or_else(|| read_pe_string(&buf, &format!(r"\StringFileInfo\{}\FileVersion", lc)))
            .unwrap_or_default();
        if let Some(cap) = ver_re.captures(&raw_ver) {
            let v = format!("v{}", &cap[1]);
            let key = parse_semver_key(&v);
            return Some((v, key));
        }
    }
    None
}

#[cfg(not(windows))]
fn read_node_pe_version(_exe_path: &Path) -> Option<(String, (u64, u64, u64))> {
    None
}

pub fn get_node_exe_info(exe_path: &Path, allow_exec_fallback: bool) -> Option<(String, (u64, u64, u64))> {
    if !exe_path.is_file() {
        return None;
    }
    if let Some(pe) = read_node_pe_version(exe_path) {
        return Some(pe);
    }
    if !allow_exec_fallback {
        return None;
    }
    let mut cmd = Command::new(exe_path);
    cmd.arg("-v");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let re = Regex::new(r"^v?(\d+\.\d+\.\d+)").unwrap();
    if let Some(cap) = re.captures(&stdout) {
        let v = format!("v{}", &cap[1]);
        let key = parse_semver_key(&v);
        return Some((v, key));
    }
    None
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn unique_existing_dirs(candidates: Vec<Option<PathBuf>>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in candidates.into_iter().flatten() {
        if !p.is_dir() {
            continue;
        }
        let k = p.to_string_lossy().to_lowercase();
        if seen.insert(k) {
            out.push(p);
        }
    }
    out
}

pub fn find_executables_in_path(names: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let Ok(path_var) = std::env::var("PATH") else {
        return out;
    };
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                let k = p.to_string_lossy().to_lowercase();
                if seen.insert(k) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Scan all 9 common Node.js installation sources on Windows, deduplicated by real path.
pub fn find_node_installations(paths: &AppPaths, cfg: &AppConfig) -> Vec<NodeEntry> {
    struct Candidate {
        path: PathBuf,
        source: &'static str,
        allow_exec: bool,
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    let mut default_hints: HashSet<String> = HashSet::new();

    let mut add_candidate = |p: PathBuf, source: &'static str, allow_exec: bool| {
        if p.is_file() {
            candidates.push(Candidate {
                path: p,
                source,
                allow_exec,
            });
        }
    };

    let mut add_default_hint = |p: PathBuf| {
        if p.is_file() {
            let real = resolve_real_path(&p).to_lowercase();
            if !real.is_empty() {
                default_hints.insert(real);
            }
        }
    };

    let appdata = env_path("APPDATA");
    let localappdata = env_path("LOCALAPPDATA");
    let userprofile = env_path("USERPROFILE");

    // 1. fnm
    let fnm_roots = unique_existing_dirs(vec![
        env_path("FNM_DIR"),
        appdata.as_ref().map(|d| d.join("fnm")),
        localappdata.as_ref().map(|d| d.join("fnm")),
        userprofile.as_ref().map(|d| d.join(".fnm")),
    ]);
    for root in fnm_roots {
        add_default_hint(root.join("aliases").join("default").join("node.exe"));
        let nv = root.join("node-versions");
        if let Ok(entries) = fs::read_dir(&nv) {
            for e in entries.flatten() {
                let d = e.path();
                if !d.is_dir() {
                    continue;
                }
                let exe1 = d.join("installation").join("node.exe");
                let exe2 = d.join("node.exe");
                if exe1.is_file() {
                    add_candidate(exe1, "fnm", false);
                } else if exe2.is_file() {
                    add_candidate(exe2, "fnm", false);
                }
            }
        }
    }

    // 2. nvm / nvm-windows
    if let Some(sym) = env_path("NVM_SYMLINK") {
        add_default_hint(sym.join("node.exe"));
    }
    let nvm_roots = unique_existing_dirs(vec![
        env_path("NVM_HOME"),
        env_path("NVM_ROOT"),
        appdata.as_ref().map(|d| d.join("nvm")),
        localappdata.as_ref().map(|d| d.join("nvm")),
        userprofile.as_ref().map(|d| d.join(".nvm")),
        Some(PathBuf::from(r"C:\nvm")),
        Some(PathBuf::from(r"D:\nvm")),
        Some(PathBuf::from(r"D:\APPS\nvm")),
    ]);
    let nvm_ver_re = Regex::new(r"^v?\d+\.").unwrap();
    for root in nvm_roots {
        if let Ok(entries) = fs::read_dir(&root) {
            for e in entries.flatten() {
                let d = e.path();
                if !d.is_dir() {
                    continue;
                }
                let name = e.file_name().to_string_lossy().to_string();
                if name == "installs" {
                    if let Ok(subs) = fs::read_dir(&d) {
                        for s in subs.flatten() {
                            add_candidate(s.path().join("node.exe"), "nvm", false);
                        }
                    }
                } else if nvm_ver_re.is_match(&name) {
                    add_candidate(d.join("node.exe"), "nvm", false);
                }
            }
        }
    }

    // 3. Volta
    let volta_roots = unique_existing_dirs(vec![
        env_path("VOLTA_HOME"),
        localappdata.as_ref().map(|d| d.join("Volta")),
    ]);
    for root in volta_roots {
        let img = root.join("tools").join("image").join("node");
        if let Ok(entries) = fs::read_dir(&img) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    add_candidate(e.path().join("node.exe"), "Volta", false);
                }
            }
        }
    }

    // 4. nvs
    let nvs_roots = unique_existing_dirs(vec![
        env_path("NVS_HOME"),
        localappdata.as_ref().map(|d| d.join("nvs")),
    ]);
    for root in nvs_roots {
        let node_dir = root.join("node");
        if let Ok(entries) = fs::read_dir(&node_dir) {
            for e in entries.flatten() {
                let vd = e.path();
                if !vd.is_dir() {
                    continue;
                }
                add_candidate(vd.join("node.exe"), "nvs", false);
                if let Ok(archs) = fs::read_dir(&vd) {
                    for a in archs.flatten() {
                        if a.path().is_dir() {
                            add_candidate(a.path().join("node.exe"), "nvs", false);
                        }
                    }
                }
            }
        }
    }

    // 5. mise
    let mise_roots = unique_existing_dirs(vec![
        env_path("MISE_DATA_DIR"),
        localappdata.as_ref().map(|d| d.join("mise")),
        userprofile.as_ref().map(|d| d.join(".local").join("share").join("mise")),
    ]);
    for root in mise_roots {
        let inst_dir = root.join("installs").join("node");
        if let Ok(entries) = fs::read_dir(&inst_dir) {
            for e in entries.flatten() {
                let d = e.path();
                if d.is_dir() {
                    add_candidate(d.join("node.exe"), "mise", false);
                    add_candidate(d.join("bin").join("node.exe"), "mise", false);
                }
            }
        }
    }

    // 6. Scoop
    let scoop_roots = unique_existing_dirs(vec![
        env_path("SCOOP"),
        userprofile.as_ref().map(|d| d.join("scoop")),
    ]);
    for root in scoop_roots {
        let apps = root.join("apps");
        if let Ok(entries) = fs::read_dir(&apps) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if !name.starts_with("nodejs") || !e.path().is_dir() {
                    continue;
                }
                add_default_hint(e.path().join("current").join("node.exe"));
                if let Ok(vers) = fs::read_dir(e.path()) {
                    for v in vers.flatten() {
                        if v.file_name().to_string_lossy() == "current" {
                            continue;
                        }
                        if v.path().is_dir() {
                            add_candidate(v.path().join("node.exe"), "Scoop", false);
                        }
                    }
                }
            }
        }
    }

    // 7. System default installation directories
    for sys_dir in [
        env_path("ProgramFiles"),
        env_path("ProgramFiles(x86)"),
        localappdata.as_ref().map(|d| d.join("Programs")),
    ]
    .into_iter()
    .flatten()
    {
        add_candidate(sys_dir.join("nodejs").join("node.exe"), "系统", false);
    }

    // 8. PATH (skip Volta/Scoop/mise shims and fnm_multishells)
    let mut first_path_marked = false;
    for p in find_executables_in_path(&["node.exe"]) {
        let low = p.to_string_lossy().to_lowercase();
        if low.contains(r"\shims\")
            || low.contains(r"\fnm_multishells\")
            || low.ends_with(r"\volta\bin\node.exe")
        {
            continue;
        }
        if !first_path_marked {
            add_default_hint(p.clone());
            first_path_marked = true;
        }
        add_candidate(p, "PATH", true);
    }

    // 9. Saved custom paths
    if !cfg.node_path.trim().is_empty() {
        add_candidate(PathBuf::from(&cfg.node_path), "自定义", true);
    }
    for inst in get_instances(paths) {
        if let Some(ref np) = inst.node_path {
            if !np.trim().is_empty() {
                add_candidate(PathBuf::from(np), "自定义", true);
            }
        }
    }

    // Deduplicate & inspect version
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut results: Vec<NodeEntry> = Vec::new();
    for item in candidates {
        let real_path = resolve_real_path(&item.path);
        if real_path.is_empty() {
            continue;
        }
        let key = real_path.to_lowercase();
        if seen.contains_key(&key) {
            continue;
        }
        let Some((ver, sort_key)) = get_node_exe_info(Path::new(&real_path), item.allow_exec) else {
            continue;
        };
        seen.insert(key.clone(), true);
        let is_default = default_hints.contains(&key);
        let tag = if is_default {
            format!("{} · 默认", item.source)
        } else {
            item.source.to_string()
        };
        let source_label = if is_default {
            format!("{} · 系统默认", item.source)
        } else {
            item.source.to_string()
        };
        results.push(NodeEntry {
            display: format!("{}  ({})", ver, tag),
            version: ver,
            sort_key,
            path: real_path,
            source: item.source.to_string(),
            is_default,
            is_active: false,
            source_label,
            active_label: "可用".to_string(),
        });
    }

    results.sort_by(|a, b| {
        b.sort_key
            .cmp(&a.sort_key)
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });

    // Mark active global default
    let active_key = resolve_default_node_key(cfg, &results);
    if let Some(ref ak) = active_key {
        for n in &mut results {
            if n.path.to_lowercase() == *ak {
                n.is_active = true;
                n.active_label = "★ 全局默认".to_string();
            }
        }
    }

    results
}

fn resolve_default_node_key(cfg: &AppConfig, nodes: &[NodeEntry]) -> Option<String> {
    if !cfg.node_path.trim().is_empty() {
        let p = Path::new(&cfg.node_path);
        if p.is_file() {
            return Some(resolve_real_path(p).to_lowercase());
        }
    }
    if let Some(def) = nodes.iter().find(|n| n.is_default) {
        return Some(def.path.to_lowercase());
    }
    nodes.first().map(|n| n.path.to_lowercase())
}

pub fn get_node_entry_by_path(nodes: &[NodeEntry], path: &str) -> Option<NodeEntry> {
    if path.trim().is_empty() {
        return None;
    }
    let real = resolve_real_path(Path::new(path));
    let key = real.to_lowercase();
    if let Some(found) = nodes.iter().find(|n| n.path.to_lowercase() == key) {
        return Some(found.clone());
    }
    let p = Path::new(&real);
    if p.is_file() {
        let (ver, sort_key) = get_node_exe_info(p, true)
            .unwrap_or_else(|| ("自定义".to_string(), (0, 0, 0)));
        return Some(NodeEntry {
            display: format!("{}  (自定义)", ver),
            version: ver,
            sort_key,
            path: real,
            source: "自定义".to_string(),
            is_default: false,
            is_active: false,
            source_label: "自定义".to_string(),
            active_label: "可用".to_string(),
        });
    }
    None
}

pub fn get_default_node_entry(cfg: &AppConfig, nodes: &[NodeEntry]) -> Option<NodeEntry> {
    if !cfg.node_path.trim().is_empty() {
        let p = Path::new(&cfg.node_path);
        if p.is_file() {
            if let Some(entry) = get_node_entry_by_path(nodes, &cfg.node_path) {
                return Some(entry);
            }
        }
    }
    if let Some(def) = nodes.iter().find(|n| n.is_default) {
        return Some(def.clone());
    }
    if let Some(first) = nodes.first() {
        return Some(first.clone());
    }
    for p in find_executables_in_path(&["node.exe"]) {
        if let Some(entry) = get_node_entry_by_path(nodes, &p.to_string_lossy()) {
            return Some(entry);
        }
    }
    None
}

pub fn get_node_path(
    cfg: &AppConfig,
    nodes: &[NodeEntry],
    inst: Option<&InstanceConfig>,
) -> Result<String, String> {
    if let Some(i) = inst {
        if let Some(ref custom) = i.node_path {
            if !custom.trim().is_empty() {
                if Path::new(custom).is_file() {
                    return Ok(custom.clone());
                }
                return Err(format!(
                    "实例指定的 Node 不存在：{}\n请右键该实例重新选择 Node 版本。",
                    custom
                ));
            }
        }
    }
    if let Some(entry) = get_default_node_entry(cfg, nodes) {
        if Path::new(&entry.path).is_file() {
            return Ok(entry.path);
        }
    }
    Err("未找到可用的 node.exe。请安装 Node.js，或在「环境设置」点击「重新扫描」或「浏览」选择。".to_string())
}

pub fn get_instance_node_label(
    cfg: &AppConfig,
    nodes: &[NodeEntry],
    inst: &InstanceConfig,
) -> String {
    if let Some(ref custom) = inst.node_path {
        if !custom.trim().is_empty() {
            if !Path::new(custom).is_file() {
                return "路径失效".to_string();
            }
            if let Some(entry) = get_node_entry_by_path(nodes, custom) {
                return entry.version;
            }
            return "自定义".to_string();
        }
    }
    if let Some(def) = get_default_node_entry(cfg, nodes) {
        return format!("{} (默认)", def.version);
    }
    "未找到".to_string()
}

pub fn get_npm_path(cfg: &AppConfig, nodes: &[NodeEntry]) -> Result<PathBuf, String> {
    if let Some(def) = get_default_node_entry(cfg, nodes) {
        if let Some(node_dir) = Path::new(&def.path).parent() {
            for name in ["npm.cmd", "npm.exe", "npm"] {
                let candidate = node_dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    if let Some(found) = find_executables_in_path(&["npm.cmd", "npm.exe", "npm"]).into_iter().next()
    {
        return Ok(found);
    }
    Err("找不到 npm，请确认已安装 Node.js 或在「环境设置」中选择可用的 Node。".to_string())
}
