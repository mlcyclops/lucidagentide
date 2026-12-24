// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Windows process table, read from the system itself. `leftover_reaper.ts` asks PowerShell for the same facts;
//! that starts a program which takes a second on a quiet machine and has taken more than 15 on a busy one.

use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::Foundation::{
    FILETIME, RtlNtStatusToDosError, STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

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

/// Every process, or only `pid`. All but the path is from one moment, so a process that is ending has its start time too.
///
/// # Errors
/// The table could not be read. That never means "nothing is running".
pub fn list(pid: Option<u32>) -> io::Result<Vec<Process>> {
    let mut rows = Vec::new();
    for (entry, name) in entries(&snapshot()?)? {
        // The system keeps these as pointers.
        let (Ok(own), Ok(parent)) = (
            u32::try_from(entry.UniqueProcessId.addr()),
            u32::try_from(entry.Reserved2.addr()),
        ) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if pid.is_some_and(|pid| pid != own) {
            continue;
        }
        // `Reserved1` holds, after 24 other bytes, the three times: created, user, kernel. In `Reserved7` are three
        // counts of operations and then their bytes: read, written, other.
        let time = |n: usize| {
            let at = 24 + 8 * n;
            let bytes = entry.Reserved1.get(at..at + 8)?;
            i64::from_ne_bytes(bytes.try_into().ok()?).try_into().ok()
        };
        let (Some(created), Some(user), Some(kernel)) = (time(0), time(1), time(2)) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let moved = entry.Reserved7[3..].iter();
        let moved = moved.filter_map(|&n| u64::try_from(n).ok());
        rows.push(Process {
            pid: own,
            parent,
            name,
            exe: path(own, created),
            // The two that are always there, the idle one and the system itself, have none.
            started_at: (created > 0).then(|| (ms(created) - SINCE_1601).floor()),
            cpu_ms: Some((ms(user) + ms(kernel)).floor()),
            io_bytes: Some(moved.map(from_u64).sum()),
        });
    }
    Ok(rows)
}

/// The system counts time in steps of 100 ns.
fn ms(time: u64) -> f64 {
    from_u64(time) / 10_000.0
}

/// From 1601, where the system starts to count, to 1970, in ms.
const SINCE_1601: f64 = 11_644_473_600_000.0;

/// The table as the system writes it, in words so that its entries are aligned.
fn snapshot() -> io::Result<Vec<u64>> {
    let mut words = 32 * 1024;
    loop {
        let mut table = vec![0_u64; words];
        let size = u32::try_from(words * 8).map_err(io::Error::other)?;
        let mut needed = 0_u32;
        // SAFETY: `table` is writable for `size` bytes, and `needed` is writable.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                table.as_mut_ptr().cast(),
                size,
                &raw mut needed,
            )
        };
        if status >= 0 {
            return Ok(table);
        }
        if status != STATUS_INFO_LENGTH_MISMATCH {
            // SAFETY: the call takes no pointers.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code.cast_signed()));
        }
        // With room for processes that start meanwhile.
        words = usize::try_from(needed.max(size)).map_err(io::Error::other)? / 8 + 8 * 1024;
    }
}

/// The entries of a table, each with its name.
fn entries(table: &[u64]) -> io::Result<Vec<(SYSTEM_PROCESS_INFORMATION, String)>> {
    let first = table.as_ptr().addr();
    let mut all = Vec::new();
    let mut at = 0;
    loop {
        let rest = table.get(at / 8..).unwrap_or_default();
        if at % 8 != 0 || size_of_val(rest) < size_of::<SYSTEM_PROCESS_INFORMATION>() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: `rest` is aligned for the entry and long enough, checked above, and every pattern of bits is one of
        // this plain struct.
        let entry = unsafe { rest.as_ptr().cast::<SYSTEM_PROCESS_INFORMATION>().read() };
        // The names are in the table as well. The idle process has none.
        let name = &entry.ImageName;
        let from = name.Buffer.addr().wrapping_sub(first);
        let letter = |n: usize| {
            let at = from.checked_add(2 * n)?;
            let word = table.get(at / 8)?.to_ne_bytes();
            let (letters, _) = word.as_chunks::<2>();
            Some(u16::from_ne_bytes(*letters.get(at % 8 / 2)?))
        };
        let name: Option<Vec<u16>> = (0..usize::from(name.Length) / 2).map(letter).collect();
        all.push((entry, text(&name.unwrap_or_default())));
        match entry.NextEntryOffset {
            0 => return Ok(all),
            next => at += usize::try_from(next).map_err(io::Error::other)?,
        }
    }
}

fn text(wide: &[u16]) -> String {
    std::ffi::OsString::from_wide(wide)
        .to_string_lossy()
        .into_owned()
}

/// The program file of the process that has this number and was created then. `None` when it has ended since, or is not
/// this user's to ask.
fn path(pid: u32, created: u64) -> Option<String> {
    // SAFETY: the call takes no pointers.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    // SAFETY: the system just gave us this open handle and nobody else owns it.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let [mut since, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the handle is open and the four times are writable.
    let read = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut since,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let since = u64::from(since.dwHighDateTime) << 32 | u64::from(since.dwLowDateTime);
    if read == 0 || since != created {
        return None;
    }
    // The longest path Windows has.
    let mut path = vec![0_u16; 32_768];
    let mut len = 32_768_u32;
    // SAFETY: the handle is open, `path` has room for `len` characters, and `len` is writable.
    let read = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &raw mut len)
    };
    let path = path.get(..usize::try_from(len).ok()?)?;
    (read != 0).then(|| text(path))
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
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

    /// A stop tells by its start time whether a number still is the process it was.
    #[test]
    fn a_process_that_ends_keeps_its_start_time_until_it_is_gone() {
        for _ in 0..20 {
            let mut child = Command::new("cmd")
                .args(["/C", "ping -n 30 127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("it starts");
            let started = list(Some(child.id())).expect("the table");
            let [started] = started.as_slice() else {
                panic!("one process: {started:?}");
            };
            assert!(started.started_at.is_some(), "{started:?}");
            child.kill().expect("it runs");
            let began = Instant::now();
            loop {
                let now = list(Some(child.id())).expect("the table");
                let Some(now) = now.first() else { break };
                assert_eq!(now.started_at, started.started_at);
                // Its handle is open here, so nobody else gets the number.
                assert!(began.elapsed() < Duration::from_secs(20), "{now:?}");
            }
            child.wait().expect("it has ended");
        }
    }

    #[test]
    fn a_number_nobody_has_gives_an_empty_answer() {
        // Windows gives out multiples of four.
        assert_eq!(list(Some(3)).expect("the table"), []);
    }
}
