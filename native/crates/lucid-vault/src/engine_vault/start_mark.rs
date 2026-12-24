// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! When a process started, as a text that is equal only for the same process. Every engine writes and reads
//! the same text for the same process:
//!
//! - Linux: `<boot id>:<start in clock ticks since boot>`, from `/proc`.
//! - Windows: the creation time in 100 ns ticks since 1601, in decimal.
//! - macOS: what `ps -o lstart=` prints in the C locale and in UTC, so that two engines with different
//!   settings print the same.

use std::sync::OnceLock;

/// The start mark of this process.
pub(super) fn own_start_mark() -> Option<&'static str> {
    static OWN: OnceLock<Option<String>> = OnceLock::new();
    OWN.get_or_init(|| start_mark(i64::from(std::process::id())))
        .as_deref()
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(target_os = "linux")]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    // The program's name stands in brackets and may hold anything. The start is the 20th field after it.
    let stat = String::from_utf8_lossy(&stat);
    let ticks = stat.rsplit_once(") ")?.1.split(' ').nth(19)?;
    Some(format!("{}:{ticks}", boot.trim()))
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(windows)]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let pid = u32::try_from(pid).ok()?;
    // SAFETY: takes no pointers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: the system just gave us this open handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: an open handle and four writable FILETIMEs.
    let read = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (read != 0).then(|| ticks.to_string())
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(target_os = "macos")]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    let mut ps = std::process::Command::new("/bin/ps");
    ps.args(["-o", "lstart=", "-p", &pid.to_string()])
        .envs([("LC_ALL", "C"), ("TZ", "UTC")]);
    let out = lucid_base::child::run_bounded(ps, std::time::Duration::from_secs(2), 1024).ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.code == Some(0) && !text.is_empty()).then(|| text.to_owned())
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn start_mark(_: i64) -> Option<String> {
    None
}
