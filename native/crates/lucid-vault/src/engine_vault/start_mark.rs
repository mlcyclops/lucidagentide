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
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let ticks = stat_field(&stat(pid)?, 19)?.to_owned();
    Some(format!("{}:{ticks}", boot.trim()))
}

#[cfg(target_os = "linux")]
fn stat(pid: i64) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    Some(String::from_utf8_lossy(&stat).into_owned())
}

/// The field number `at` after the program's name, which stands in brackets and may hold anything.
#[cfg(target_os = "linux")]
fn stat_field(stat: &str, at: usize) -> Option<&str> {
    stat.rsplit_once(") ")?.1.split(' ').nth(at)
}

/// The process ended, and its number stays only until its parent has asked how. Read on Linux; elsewhere the
/// answer is no.
pub(super) fn has_ended(pid: i64) -> bool {
    #[cfg(target_os = "linux")]
    {
        stat(pid).is_some_and(|stat| ended(&stat))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// State `Z` with no thread but the first: one whose first thread ended shows the same state and runs on.
#[cfg(target_os = "linux")]
fn ended(stat: &str) -> bool {
    let threads = stat_field(stat, 17).and_then(|n| n.parse::<u32>().ok());
    stat_field(stat, 0) == Some("Z") && threads.is_some_and(|n| n < 2)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::ended;

    #[test]
    fn a_process_has_ended_when_no_thread_of_it_runs() {
        let stat = |state: &str, threads: u32| {
            format!("42 (a) Z (b) {state} 7 42 42 0 -1 4 0 0 0 0 0 0 0 0 20 0 {threads} 0 99 0")
        };
        assert!(ended(&stat("Z", 1)));
        assert!(!ended(&stat("Z", 2)));
        assert!(!ended(&stat("S", 1)));
        assert!(!ended("42 (cut) Z 7"));
    }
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
