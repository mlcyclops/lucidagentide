// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows process table, read from the system itself. `leftover_reaper.ts` asks PowerShell for the same facts;
//! that starts a program which takes a second on a quiet machine and has taken more than 15 on a busy one.

use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetProcessIoCounters, GetProcessTimes, IO_COUNTERS, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

/// One process. What this user may not ask about another one's process is `None`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Process {
    /// Process id.
    pub pid: u32,
    /// Parent process id.
    pub parent: u32,
    /// Image name.
    pub name: String,
    /// Full image path.
    pub exe: Option<String>,
    /// Creation time, epoch ms.
    pub started_at: Option<f64>,
    /// CPU time so far, ms.
    pub cpu_ms: Option<f64>,
    /// Bytes read, written and otherwise moved so far.
    pub io_bytes: Option<f64>,
}

/// Every process, or only `pid`.
///
/// # Errors
/// The table could not be read whole. That never means "nothing is running".
pub fn list(pid: Option<u32>) -> io::Result<Vec<Process>> {
    let mut rows = snapshot()?;
    let taken_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs_f64()
        * 1000.0;
    if let Some(pid) = pid {
        rows.retain(|r| r.pid == pid);
    }
    for row in &mut rows {
        add_facts(row, taken_at);
    }
    Ok(rows)
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the caller just got this open handle from the system and nobody else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    std::ffi::OsString::from_wide(&wide[..end])
        .to_string_lossy()
        .into_owned()
}

fn snapshot() -> io::Result<Vec<Process>> {
    // SAFETY: the call takes no pointers.
    let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).map_err(io::Error::other)?,
        ..PROCESSENTRY32W::default()
    };
    let mut rows = Vec::new();
    // SAFETY: the handle is open, and `entry` is writable and carries its size.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) };
    while more != 0 {
        rows.push(Process {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            name: text(&entry.szExeFile),
            exe: None,
            started_at: None,
            cpu_ms: None,
            io_bytes: None,
        });
        // SAFETY: as for the first one.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) };
    }
    let end = io::Error::last_os_error();
    if end.raw_os_error().map(i32::cast_unsigned) == Some(ERROR_NO_MORE_FILES) {
        Ok(rows)
    } else {
        Err(end)
    }
}

/// 100 ns steps, as ms.
fn ms(t: FILETIME) -> f64 {
    (f64::from(t.dwHighDateTime) * 4_294_967_296.0 + f64::from(t.dwLowDateTime)) / 10_000.0
}

fn add_facts(row: &mut Process, taken_at: f64) {
    // SAFETY: the call takes no pointers.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.pid) };
    let Ok(process) = owned(opened) else {
        return;
    };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the handle is open and the four times are writable.
    let read = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    // FILETIME counts from 1601. Whole ms, as the original has it.
    let started_at = (ms(created) - 11_644_473_600_000.0).floor();
    // One that started after the table was read only has the number of the process in it.
    if read == 0 || started_at > taken_at {
        return;
    }
    row.started_at = Some(started_at);
    row.cpu_ms = Some((ms(kernel) + ms(user)).floor());

    let mut io = IO_COUNTERS::default();
    // SAFETY: the handle is open and `io` is writable.
    if unsafe { GetProcessIoCounters(process.as_raw_handle(), &raw mut io) } != 0 {
        let count = [
            io.ReadTransferCount,
            io.WriteTransferCount,
            io.OtherTransferCount,
        ];
        row.io_bytes = Some(count.into_iter().map(from_u64).sum());
    }

    // The longest path Windows has.
    let mut path = vec![0_u16; 32_768];
    let mut len = 32_768_u32;
    // SAFETY: the handle is open, `path` has room for `len` characters, and `len` is writable.
    let read = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &raw mut len)
    };
    if read != 0 {
        row.exe = Some(text(&path));
    }
}

/// Exact up to 2^53, as in the original.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a count for display, as the original's JS number"
)]
fn from_u64(n: u64) -> f64 {
    n as f64
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use super::*;

    #[test]
    fn this_process_and_its_child_are_listed_with_their_facts() {
        let mut child = Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .expect("ping starts");
        let began = Instant::now();
        let rows = list(None);
        let took = began.elapsed();
        let one = list(Some(child.id()));
        child.kill().expect("it runs");
        child.wait().expect("it ends");
        println!(
            "{} processes in {took:?}",
            rows.as_ref().map_or(0, Vec::len)
        );

        let rows = rows.expect("the table");
        let find = |pid| rows.iter().find(|r| r.pid == pid).expect("it is listed");
        let own = find(std::process::id());
        let exe = std::env::current_exe().expect("a path");
        assert!(
            own.exe
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(&exe.to_string_lossy())),
            "{own:?}"
        );
        let ping = find(child.id());
        assert_eq!(ping.parent, std::process::id());
        assert!(ping.name.eq_ignore_ascii_case("ping.exe"), "{ping:?}");
        assert!(ping.started_at >= own.started_at, "{own:?} {ping:?}");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_secs_f64()
            * 1000.0;
        let age = now - ping.started_at.expect("a start time");
        assert!((0.0..60_000.0).contains(&age), "{age} ms");
        assert!(own.cpu_ms.is_some() && own.io_bytes.is_some(), "{own:?}");

        let one = one.expect("the table");
        assert_eq!(one.len(), 1, "only the one that was asked for");
        assert_eq!(one[0].started_at, ping.started_at);
    }

    #[test]
    fn a_number_nobody_has_gives_an_empty_answer() {
        // Windows gives out multiples of four.
        assert_eq!(list(Some(3)).expect("the table"), []);
    }
}
