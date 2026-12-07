use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileAttributesW, GetFinalPathNameByHandleW, SetFileAttributesW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
};

#[cfg(windows)]
fn to_wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Normalize paths on Windows to handle long paths (>240 chars) safely.
pub fn normalize_long_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        return path.to_path_buf();
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let abs_str = abs.to_string_lossy();
    if abs_str.len() < 240 {
        return abs;
    }
    if let Some(rest) = abs_str.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{}", rest))
    } else {
        PathBuf::from(format!(r"\\?\{}", abs_str))
    }
}

pub fn strip_extended_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

pub fn is_reparse_point(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let np = normalize_long_path(path);
        let wide = to_wide_null(&np);
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return false;
        }
        (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        fs::symlink_metadata(path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    }
}

/// Resolve NTFS junctions / symlinks to real canonical path without `\\?\` prefix.
pub fn resolve_real_path(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        let np = normalize_long_path(path);
        let wide = to_wide_null(&np);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            let mut buf = vec![0u16; 1024];
            let len = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, 0) };
            let resolved = if len > 0 && (len as usize) < buf.len() {
                Some(String::from_utf16_lossy(&buf[..len as usize]))
            } else if len as usize >= buf.len() {
                let mut big = vec![0u16; len as usize + 2];
                let len2 = unsafe {
                    GetFinalPathNameByHandleW(handle, big.as_mut_ptr(), big.len() as u32, 0)
                };
                if len2 > 0 && (len2 as usize) < big.len() {
                    Some(String::from_utf16_lossy(&big[..len2 as usize]))
                } else {
                    None
                }
            } else {
                None
            };
            unsafe { CloseHandle(handle) };
            if let Some(raw) = resolved {
                return strip_extended_prefix(&raw);
            }
        }
    }
    fs::canonicalize(path)
        .map(|p| strip_extended_prefix(&p.to_string_lossy()))
        .unwrap_or_else(|_| strip_extended_prefix(&path.to_string_lossy()))
}

pub fn write_utf8_no_bom(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
        }
    }
    fs::write(path, text.as_bytes()).map_err(|e| format!("写入文件失败 ({}): {}", path.display(), e))
}

#[cfg(windows)]
fn clear_readonly(path: &Path, is_dir: bool) {
    let wide = to_wide_null(path);
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return;
    }
    let mask = FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
    if (attrs & mask) != 0 {
        let target = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        unsafe {
            SetFileAttributesW(wide.as_ptr(), target);
        }
    }
}

#[cfg(not(windows))]
fn clear_readonly(_path: &Path, _is_dir: bool) {}

/// Unlink an NTFS junction or symlink directory ONLY (never touches target contents).
pub fn unlink_directory_junction(link: &Path) {
    if !link.exists() && !is_reparse_point(link) {
        return;
    }
    if is_reparse_point(link) {
        if fs::remove_dir(link).is_err() {
            let _ = junction::delete(link);
            let _ = fs::remove_dir(link);
        }
    }
}

/// Copy a directory recursively (skipping reparse points), without overwriting existing files in dest.
pub fn copy_dir_merge(src: &Path, dst: &Path) {
    if !src.exists() || is_reparse_point(src) {
        return;
    }
    let _ = fs::create_dir_all(dst);
    let entries = match fs::read_dir(src) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name();
        let target = dst.join(name);
        if is_reparse_point(&p) {
            continue;
        }
        if p.is_dir() {
            copy_dir_merge(&p, &target);
        } else if !target.exists() {
            let _ = fs::copy(&p, &target);
        }
    }
}

/// Link `link` -> `target` via NTFS Directory Junction.
/// Preserves existing data in `link` by merging into `target` before replacing with a junction.
pub fn link_shared_directory(link: &Path, target: &Path, seed_from: Option<&Path>) {
    let _ = fs::create_dir_all(target);
    if let Some(seed) = seed_from {
        if seed.exists() {
            let is_empty = fs::read_dir(target)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if is_empty {
                copy_dir_merge(seed, target);
            }
        }
    }

    let norm_target = resolve_real_path(target)
        .trim_end_matches('\\')
        .to_lowercase();

    if link.exists() || is_reparse_point(link) {
        if is_reparse_point(link) {
            let cur_target = junction::get_target(link)
                .map(|p| strip_extended_prefix(&p.to_string_lossy()))
                .unwrap_or_else(|_| resolve_real_path(link))
                .trim_end_matches('\\')
                .to_lowercase();
            if cur_target == norm_target && !norm_target.is_empty() {
                return;
            }
            unlink_directory_junction(link);
        } else {
            copy_dir_merge(link, target);
            let _ = safe_delete_tree(link);
        }
    }

    if !link.exists() && !is_reparse_point(link) {
        if let Some(parent) = link.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = junction::create(target, link);
    }
}

/// Safely delete a file or directory tree.
/// CRITICAL: Never recurses into NTFS junctions / symlinks (only unlinks the junction itself).
pub fn safe_delete_tree(path: &Path) -> Result<(), String> {
    let np = normalize_long_path(path);
    if !np.exists() && !is_reparse_point(&np) {
        return Ok(());
    }
    if is_reparse_point(&np) {
        // Junction / symlink directory or file: remove the link entry itself without recursing into target
        if fs::remove_dir(&np).is_err() && fs::remove_file(&np).is_err() {
            let _ = junction::delete(&np);
            let _ = fs::remove_dir(&np);
        }
        return Ok(());
    }
    if np.is_file() {
        clear_readonly(&np, false);
        fs::remove_file(&np).map_err(|e| e.to_string())?;
        return Ok(());
    }
    clear_readonly(&np, true);
    let entries = fs::read_dir(&np).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let child = normalize_long_path(&entry.path());
        if is_reparse_point(&child) {
            if fs::remove_dir(&child).is_err() && fs::remove_file(&child).is_err() {
                let _ = junction::delete(&child);
                let _ = fs::remove_dir(&child);
            }
        } else if child.is_dir() {
            safe_delete_tree(&child)?;
        } else {
            clear_readonly(&child, false);
            fs::remove_file(&child).map_err(|e| e.to_string())?;
        }
    }
    fs::remove_dir(&np).map_err(|e| e.to_string())
}

pub fn delete_paths_with_retry(paths: &[PathBuf]) -> Vec<String> {
    let mut failed = Vec::new();
    for raw in paths {
        if raw.as_os_str().is_empty() {
            continue;
        }
        let mut ok = false;
        for attempt in 0..2 {
            if safe_delete_tree(raw).is_ok() {
                ok = true;
                break;
            }
            if attempt == 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        let np = normalize_long_path(raw);
        if !ok && (np.exists() || is_reparse_point(&np)) {
            failed.push(raw.to_string_lossy().to_string());
        }
    }
    failed
}

/// Compute total size of directories (skipping junctions/reparse points).
pub fn get_dirs_size(paths: &[PathBuf]) -> u64 {
    let mut total: u64 = 0;
    let mut stack: Vec<PathBuf> = Vec::new();
    for p in paths {
        if p.as_os_str().is_empty() {
            continue;
        }
        let np = normalize_long_path(p);
        if np.is_dir() && !is_reparse_point(&np) {
            stack.push(np);
        }
    }
    while let Some(cur) = stack.pop() {
        let entries = match fs::read_dir(&cur) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let child = normalize_long_path(&entry.path());
            if is_reparse_point(&child) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    stack.push(child);
                } else {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

fn drive_prefix(path: &Path) -> Option<String> {
    let s = strip_extended_prefix(&path.to_string_lossy());
    if s.len() >= 2 && s.as_bytes()[1] == b':' {
        Some(s[..2].to_ascii_lowercase())
    } else {
        None
    }
}

/// Instantly stage a directory into `.trash/` on the same drive for background cleanup.
pub fn move_to_trash(path: &Path, trash_root: &Path) -> Option<PathBuf> {
    if !path.exists() && !is_reparse_point(path) {
        return None;
    }
    let abs_src = fs::canonicalize(path)
        .map(|p| PathBuf::from(strip_extended_prefix(&p.to_string_lossy())))
        .unwrap_or_else(|_| path.to_path_buf());
    let same_drive = drive_prefix(&abs_src).is_some()
        && drive_prefix(&abs_src) == drive_prefix(trash_root);

    if same_drive {
        if fs::create_dir_all(trash_root).is_ok() {
            #[cfg(windows)]
            {
                let wide = to_wide_null(trash_root);
                let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
                if attrs != INVALID_FILE_ATTRIBUTES {
                    unsafe {
                        SetFileAttributesW(wide.as_ptr(), attrs | FILE_ATTRIBUTE_HIDDEN);
                    }
                }
            }
            let leaf = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "item".to_string());
            let id = &Uuid::new_v4().simple().to_string()[..8];
            let dest = trash_root.join(format!("{}-{}", id, leaf));
            if fs::rename(path, &dest).is_ok() {
                return Some(dest);
            }
        }
    }
    Some(path.to_path_buf())
}

pub fn test_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".write-test-{}", Uuid::new_v4().simple()));
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn user_home_dir() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
}

pub fn desktop_dsh_home() -> PathBuf {
    user_home_dir().join(".dsh")
}
