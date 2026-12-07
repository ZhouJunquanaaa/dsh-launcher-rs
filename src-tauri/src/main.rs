#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::{Duration, Instant};

#[cfg(windows)]
fn wait_for_pid_exit(pid: u32, max_wait: Duration) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if !handle.is_null() {
        let ms = max_wait.as_millis().min(u32::MAX as u128) as u32;
        unsafe {
            WaitForSingleObject(handle, ms);
            CloseHandle(handle);
        }
    } else {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(300) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(not(windows))]
fn wait_for_pid_exit(_pid: u32, _max_wait: Duration) {
    std::thread::sleep(Duration::from_millis(400));
}

#[cfg(windows)]
fn is_redirection_guard_enforced() -> bool {
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessMitigationPolicy(
            h_process: *mut std::ffi::c_void,
            mitigation_policy: i32,
            lp_buffer: *mut std::ffi::c_void,
            dw_length: usize,
        ) -> i32;
    }
    // ProcessRedirectionTrustPolicy = 16, bit 0 = EnforceRedirectionTrust
    let mut flags: u32 = 0;
    let ok = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            16,
            (&mut flags as *mut u32).cast(),
            std::mem::size_of::<u32>(),
        )
    };
    ok != 0 && (flags & 1) != 0
}

#[cfg(not(windows))]
fn is_redirection_guard_enforced() -> bool {
    false
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a.eq_ignore_ascii_case("--smoke-test") || a.eq_ignore_ascii_case("-smoketest")) {
        dsh_launcher_rs_lib::commands::run_smoke_test();
        return;
    }

    if args.iter().any(|a| a.eq_ignore_ascii_case("--import") || a.eq_ignore_ascii_case("-import")) {
        dsh_launcher_rs_lib::commands::run_headless_import();
        return;
    }

    // If launched by a parent with Windows RedirectionGuard (e.g. Inno Setup 6.4+),
    // child Node.js processes would fail traversing NTFS junctions. Relaunch cleanly via explorer.exe.
    if is_redirection_guard_enforced() && !args.iter().any(|a| a == "--no-relaunch") {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new("explorer.exe").arg(&exe).spawn();
            return;
        }
    }

    if let Some(pos) = args.iter().position(|a| a == "--wait-pid") {
        if let Some(pid_str) = args.get(pos + 1) {
            if let Ok(pid) = pid_str.parse::<u32>() {
                wait_for_pid_exit(pid, Duration::from_secs(8));
            }
        }
    }

    dsh_launcher_rs_lib::run();
}
