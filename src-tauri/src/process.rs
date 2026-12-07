use crate::config::{get_instances, AppPaths};
use crate::state::AppState;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn test_port_open(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

pub fn test_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

pub fn get_free_port(paths: &AppPaths) -> u16 {
    let used: Vec<u16> = get_instances(paths).into_iter().map(|i| i.port).collect();
    for p in 8889u16..8999u16 {
        if used.contains(&p) {
            continue;
        }
        if test_port_free(p) {
            return p;
        }
    }
    8889
}

#[derive(Debug, Clone)]
pub struct PortOwnerInfo {
    pub pid: u32,
    pub name: String,
    pub command_line: String,
}

/// Find the process currently listening on `port` via Win32 `GetExtendedTcpTable`.
#[cfg(windows)]
pub fn find_listening_pid(port: u16) -> Option<u32> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    let mut size: u32 = 0;
    let r = unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if r != ERROR_INSUFFICIENT_BUFFER && r != NO_ERROR {
        return None;
    }
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let r2 = unsafe {
        GetExtendedTcpTable(
            buf.as_mut_ptr() as *mut _,
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if r2 != NO_ERROR {
        return None;
    }

    let table = unsafe { &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID) };
    let count = table.dwNumEntries as usize;
    let rows_ptr = table.table.as_ptr();
    let rows = unsafe { std::slice::from_raw_parts(rows_ptr, count) };
    for row in rows {
        let local_port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        if local_port == port {
            return Some(row.dwOwningPid);
        }
    }
    None
}

#[cfg(not(windows))]
pub fn find_listening_pid(_port: u16) -> Option<u32> {
    None
}

#[cfg(windows)]
pub fn get_process_name(pid: u32) -> String {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return String::new();
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut found = String::new();
    if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
        loop {
            if entry.th32ProcessID == pid {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                found = String::from_utf16_lossy(&entry.szExeFile[..len]);
                break;
            }
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snap) };
    found
}

#[cfg(not(windows))]
pub fn get_process_name(_pid: u32) -> String {
    String::new()
}

pub fn inspect_port_owner(port: u16) -> Option<PortOwnerInfo> {
    let pid = find_listening_pid(port)?;
    let name = get_process_name(pid);
    // Optional command line lookup via wmic/cim only when port conflict happens
    let mut cmd_line = String::new();
    #[cfg(windows)]
    {
        if name.eq_ignore_ascii_case("node.exe") {
            let mut cmd = Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "(Get-CimInstance Win32_Process -Filter 'ProcessId={}' -ErrorAction SilentlyContinue).CommandLine",
                    pid
                ),
            ])
            .creation_flags(CREATE_NO_WINDOW);
            if let Ok(out) = cmd.output() {
                cmd_line = String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
        }
    }
    Some(PortOwnerInfo {
        pid,
        name,
        command_line: cmd_line,
    })
}

pub fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill.exe");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.spawn()
            .map_err(|e| format!("打开浏览器失败: {}", e))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn open_in_explorer(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开资源管理器失败: {}", e))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn open_in_notepad(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        Command::new("notepad.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开日志文件失败: {}", e))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        open_in_explorer(path)
    }
}

/// Spawn a child process without console window, streaming stdout & stderr simultaneously
/// to disk log files and emitting live `log-append` events to the frontend.
pub fn spawn_logged_child(
    program: &Path,
    args: &[String],
    working_dir: Option<&Path>,
    envs: &HashMap<String, String>,
    out_log: &Path,
    err_log: &Path,
    app: AppHandle,
    state: Arc<AppState>,
) -> Result<tokio::process::Child, String> {
    if let Some(p) = out_log.parent() {
        let _ = fs::create_dir_all(p);
    }
    let _ = fs::write(out_log, b"");
    let _ = fs::write(err_log, b"");

    let mut cmd = TokioCommand::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    if let Some(wd) = working_dir {
        if wd.is_dir() {
            cmd.current_dir(wd);
        }
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动子进程失败 ({}): {}", program.display(), e))?;

    if let Some(stdout) = child.stdout.take() {
        let out_path: PathBuf = out_log.to_path_buf();
        let app_clone = app.clone();
        let state_clone = state.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            let mut file = OpenOptions::new().create(true).append(true).open(&out_path).ok();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).to_string();
                        if let Some(ref mut f) = file {
                            let _ = f.write_all(line.as_bytes());
                            let _ = f.flush();
                        }
                        state_clone.emit_log(&app_clone, line, None);
                    }
                    Err(_) => break,
                }
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let err_path: PathBuf = err_log.to_path_buf();
        let app_clone = app;
        let state_clone = state;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let mut file = OpenOptions::new().create(true).append(true).open(&err_path).ok();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).to_string();
                        if let Some(ref mut f) = file {
                            let _ = f.write_all(line.as_bytes());
                            let _ = f.flush();
                        }
                        state_clone.emit_log(&app_clone, line, None);
                    }
                    Err(_) => break,
                }
            }
        });
    }

    Ok(child)
}

pub fn build_child_path(prepend_dir: &Path) -> String {
    let dir_s = prepend_dir.to_string_lossy().to_string();
    match std::env::var("PATH") {
        Ok(p) if !p.is_empty() => format!("{};{}", dir_s, p),
        _ => dir_s,
    }
}
