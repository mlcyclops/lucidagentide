// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which processes run, asked of the system itself on Linux and macOS ([`crate::windows_processes`] is the
//! Windows one), and whether one does ([`pid_alive`]). The TypeScript starts `ps` for both. That takes some
//! 0.4 s on a busy machine and fails where `ps` may not run.
//!
//! The rows are what `LC_ALL=C TZ=UTC0 ps -e -o pid=,ppid=,lstart=,args=` gives, so what one engine writes
//! down about a process still matches what the other one lists. `ps` comes from `procps-ng` on Linux and
//! from `adv_cmds` on macOS.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::io;

/// Does a process with this number exist, someone else's included? Only "no such process" says no:
/// a question that is refused or cannot be answered counts as yes. A zombie still exists. On unix this is
/// `kill(pid, 0)`, so 0 and negative numbers ask about a group, as in Node.
pub fn pid_alive(pid: i64) -> bool {
    // No system has a process with a number beyond this.
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    alive(pid)
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: kill takes no pointers, and signal 0 sends nothing.
    let answered = unsafe { libc::kill(pid, 0) };
    answered == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// As libuv asks it, which Node's `process.kill(pid, 0)` runs on Windows.
#[cfg(windows)]
fn alive(pid: i32) -> bool {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let Ok(pid) = u32::try_from(pid) else {
        return false;
    };
    // 0 is this process to libuv.
    if pid == 0 {
        return true;
    }
    // SAFETY: the call takes no pointers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        // What Windows says for a number no process has.
        let error = std::io::Error::last_os_error().raw_os_error();
        return error.map(i32::cast_unsigned) != Some(ERROR_INVALID_PARAMETER);
    }
    // SAFETY: the system just gave us this open handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut code = 0;
    // SAFETY: the handle is open and `code` is writable.
    let asked = unsafe { GetExitCodeProcess(handle.as_raw_handle(), &raw mut code) };
    // An ended process whose handle someone holds keeps its number; it does not run.
    asked == 0 || code == STILL_ACTIVE.cast_unsigned()
}

#[cfg(not(any(unix, windows)))]
fn alive(_pid: i32) -> bool {
    true
}

/// The name in `/proc/<pid>/stat`, the state, the parent and the start in clock ticks since boot.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct Stat<'a> {
    name: &'a [u8],
    state: u8,
    parent: u32,
    ticks: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &[u8]) -> Option<Stat<'_>> {
    // The name in field 2 may hold blanks and brackets: it runs from the first '(' to the last ')'.
    let open = stat.iter().position(|&b| b == b'(')?;
    let close = stat.iter().rposition(|&b| b == b')')?;
    let name = stat.get(open + 1..close)?;
    let fields = str::from_utf8(stat.get(close + 1..)?).ok()?;
    let mut fields = fields.split_ascii_whitespace();
    let state = fields.next()?.bytes().next()?;
    let parent = fields.next()?.parse().ok()?;
    // Field 22.
    let ticks = fields.nth(17)?.parse().ok()?;
    Some(Stat {
        name,
        state,
        parent,
        ticks,
    })
}

/// The bytes of a command line as `ps` of `procps-ng` prints them with `LC_ALL=C`: the arguments joined by
/// blanks, a line break as a blank, every other byte that is not printable ASCII as `?`.
#[cfg(any(target_os = "linux", test))]
fn procps_text(raw: &[u8]) -> String {
    let end = raw.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let shown = |&b: &u8| match b {
        0 | b'\n' => ' ',
        b' '..=b'~' => char::from(b),
        _ => '?',
    };
    raw.iter().take(end).map(shown).collect()
}

/// The arguments in a `KERN_PROCARGS2` answer, joined by blanks, read as `ps` of macOS reads them: the
/// count, the program's path, padding, then that many strings. `None` when there are none to show.
#[cfg(any(target_os = "macos", test))]
fn joined_arguments(data: &[u8]) -> Option<Vec<u8>> {
    let (count, rest) = data.split_first_chunk::<4>()?;
    let count = i32::from_ne_bytes(*count);
    let path_end = rest.iter().position(|&b| b == 0)?;
    let rest = rest.get(path_end..)?;
    let start = rest.iter().position(|&b| b != 0)?;
    let rest = rest.get(start..)?;
    let mut ends = (0..).zip(rest).filter(|&(_, &b)| b == 0);
    let mut last = None;
    for _ in 0..count {
        let Some((at, _)) = ends.next() else {
            break;
        };
        last = Some(at);
    }
    let last: usize = last.filter(|&at| at > 0)?;
    let mut joined = rest.get(..last)?.to_vec();
    for b in &mut joined {
        if *b == 0 {
            *b = b' ';
        }
    }
    Some(joined)
}

/// `strvis(VIS_TAB | VIS_NL | VIS_NOSLASH)` in the C locale, as `ps` of macOS prints a command line.
#[cfg(any(target_os = "macos", test))]
fn strvis(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw.iter().take_while(|&&b| b != 0) {
        match b {
            b' '..=b'~' => out.push(char::from(b)),
            b'\t' => out.push_str("\\011"),
            b'\n' => out.push_str("\\012"),
            0xa0 => out.push_str("\\240"),
            _ => {
                if b >= 0x80 {
                    out.push('M');
                }
                let low = b & 0x7f;
                match low {
                    0x7f => out.push_str("^?"),
                    0..b' ' => {
                        out.push('^');
                        out.push(char::from(low + b'@'));
                    }
                    _ => {
                        out.push('-');
                        out.push(char::from(low));
                    }
                }
            }
        }
    }
    out
}

/// Every process, or only `pid`.
///
/// # Errors
///
/// The table, or an entry of it, could not be read. That never means "nothing is running".
#[cfg(target_os = "linux")]
pub(crate) fn list(pid: Option<u32>) -> io::Result<Vec<crate::leftover_reaper::ProcRow>> {
    linux::list(pid)
}

/// Every process, or only `pid`.
///
/// # Errors
///
/// The table could not be read. That never means "nothing is running".
#[cfg(target_os = "macos")]
pub(crate) fn list(pid: Option<u32>) -> io::Result<Vec<crate::leftover_reaper::ProcRow>> {
    macos::list(pid)
}

/// The start of `pid` in clock ticks since boot.
#[cfg(target_os = "linux")]
pub(crate) fn start_ticks(pid: u32) -> io::Result<u64> {
    let stat = std::fs::read(format!("/proc/{pid}/stat"))?;
    let ticks = parse_stat(&stat).map(|s| s.ticks);
    ticks.ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::File;
    use std::io::{self, Read as _};
    use std::time::Duration;

    use super::{parse_stat, procps_text};
    use crate::leftover_reaper::{ProcRow, is_holder, posix_row};

    /// The most of a file that is read: `ps` cuts its line at 128 KiB.
    const MAX: u64 = 128 * 1024;

    pub(super) fn list(pid: Option<u32>) -> io::Result<Vec<ProcRow>> {
        let clock = Clock::read()?;
        let mut buf = Vec::new();
        let mut rows = Vec::new();
        if let Some(pid) = pid {
            // `/proc/<number>` answers for a thread too, which is no process.
            let line = format!("\nTgid:\t{pid}\n");
            if read(pid, "status", &mut buf)? == Read::Whole
                && buf.windows(line.len()).any(|w| w == line.as_bytes())
            {
                rows.extend(row(pid, &clock, &mut buf)?);
            }
            return Ok(rows);
        }
        for entry in std::fs::read_dir("/proc")? {
            let name = entry?.file_name();
            if let Some(pid) = name.to_str().and_then(|n| n.parse().ok()) {
                rows.extend(row(pid, &clock, &mut buf)?);
            }
        }
        Ok(rows)
    }

    /// What `ps` adds to the ticks of a process to get the moment it started.
    struct Clock {
        boot: u64,
        per_second: u64,
    }

    impl Clock {
        fn read() -> io::Result<Self> {
            let stat = std::fs::read_to_string("/proc/stat")?;
            let boot = stat.lines().find_map(|l| l.strip_prefix("btime "));
            // SAFETY: the call takes no pointers.
            let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
            let per_second = u64::try_from(per_second).ok().filter(|&n| n > 0);
            boot.and_then(|b| b.trim().parse().ok())
                .zip(per_second)
                .map(|(boot, per_second)| Self { boot, per_second })
                .ok_or_else(|| io::ErrorKind::InvalidData.into())
        }

        /// Epoch ms, whole seconds as `lstart` has them.
        fn start(&self, ticks: u64) -> f64 {
            Duration::from_secs(self.boot + ticks / self.per_second).as_secs_f64() * 1000.0
        }
    }

    #[derive(PartialEq)]
    enum Read {
        Whole,
        /// The process ended.
        Gone,
        /// This user may not.
        Refused,
    }

    /// Fills `buf` with `/proc/<pid>/<file>`. Any other failure is an error: a process must not drop out of
    /// the list because this one ran out of files or memory.
    fn read(pid: u32, file: &str, buf: &mut Vec<u8>) -> io::Result<Read> {
        buf.clear();
        let read =
            File::open(format!("/proc/{pid}/{file}")).and_then(|f| f.take(MAX).read_to_end(buf));
        match read {
            Ok(_) => Ok(Read::Whole),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Read::Gone),
            Err(e) if e.raw_os_error() == Some(libc::ESRCH) => Ok(Read::Gone),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(Read::Refused),
            Err(e) => Err(e),
        }
    }

    /// The row of `pid`, `None` when it ended or (`hidepid`) is not to be seen.
    fn row(pid: u32, clock: &Clock, buf: &mut Vec<u8>) -> io::Result<Option<ProcRow>> {
        if read(pid, "stat", buf)? != Read::Whole {
            return Ok(None);
        }
        let stat = parse_stat(buf).ok_or(io::ErrorKind::InvalidData)?;
        // A process whose first thread has ended shows as a zombie while others still run.
        let zombie = stat.state == b'Z';
        let threads = || std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, Iterator::count);
        if stat.state == b'X' || (zombie && threads() < 2) {
            return Ok(None);
        }
        let (parent, ticks) = (stat.parent, stat.ticks);
        let name = procps_text(stat.name);
        let mut command = match read(pid, "cmdline", buf)? {
            Read::Gone => return Ok(None),
            Read::Whole if !buf.is_empty() => Some(procps_text(buf)).filter(|c| !c.is_empty()),
            // A kernel thread, or one that lets nobody read it.
            Read::Whole | Read::Refused => Some(format!("[{name}]")),
        }
        .unwrap_or_else(|| "-".to_owned());
        if zombie {
            command.push_str(" <defunct>");
        }
        let mut row = posix_row(pid, parent, &command, Some(clock.start(ticks)));
        row.start_ticks = Some(ticks);
        row.holder = std::fs::read_link(format!("/proc/{pid}/exe"))
            .is_ok_and(|f| is_holder(&f.to_string_lossy()));
        Ok(Some(row))
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::io;
    use std::time::Duration;

    use super::{joined_arguments, pid_alive, strvis};
    use crate::leftover_reaper::{ProcRow, is_holder, posix_row};

    /// `struct kinfo_proc` of `<sys/sysctl.h>`, the same on both 64-bit Macs: its size, and where the
    /// fields `ps` reads are. `libc` does not have it.
    const RECORD: usize = 648;
    /// `kp_proc.p_un.__p_starttime.tv_sec`.
    const STARTED: usize = 0;
    /// `kp_proc.p_stat`.
    const STATE: usize = 36;
    /// `kp_proc.p_pid`.
    const PID: usize = 40;
    /// `kp_proc.p_comm`, 17 bytes.
    const NAME: usize = 243;
    /// `kp_eproc.e_ppid`.
    const PARENT: usize = 560;
    /// `p_stat` of a zombie.
    const ZOMBIE: u8 = 5;

    /// One `sysctl` read into `buf`; how many bytes it gave.
    fn sysctl(mib: &mut [libc::c_int], buf: Option<&mut [u8]>) -> io::Result<usize> {
        let (at, mut len) = match buf {
            Some(buf) => (buf.as_mut_ptr(), buf.len()),
            None => (std::ptr::null_mut(), 0),
        };
        let parts = libc::c_uint::try_from(mib.len()).map_err(io::Error::other)?;
        // SAFETY: `mib` has `parts` entries, `at` is null or writable for `len` bytes, and `len` is writable.
        let done = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                parts,
                at.cast(),
                &raw mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if done == 0 {
            Ok(len)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// The `kinfo_proc` records of all processes, or of `pid`.
    fn table(pid: Option<libc::c_int>) -> io::Result<Vec<u8>> {
        let mut mib = vec![libc::CTL_KERN, libc::KERN_PROC];
        match pid {
            Some(pid) => mib.extend([libc::KERN_PROC_PID, pid]),
            None => mib.push(libc::KERN_PROC_ALL),
        }
        // It grows between asking for the size and reading.
        let mut tries = 0;
        loop {
            let size = sysctl(&mut mib, None)?;
            let mut buf = vec![0; size + size / 8 + 16 * RECORD];
            match sysctl(&mut mib, Some(&mut buf)) {
                Ok(len) if len % RECORD == 0 => {
                    buf.truncate(len);
                    return Ok(buf);
                }
                Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
                Err(e) if e.raw_os_error() == Some(libc::ENOMEM) && tries < 16 => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// The most the kernel gives for the arguments of one process.
    fn most_arguments() -> io::Result<usize> {
        let mut most: libc::c_int = 0;
        let mut len = size_of::<libc::c_int>();
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        // SAFETY: `mib` has two entries, and `most` is writable for `len` bytes.
        let done = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                2,
                (&raw mut most).cast(),
                &raw mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if done != 0 {
            return Err(io::Error::last_os_error());
        }
        usize::try_from(most).map_err(io::Error::other)
    }

    fn field<const N: usize>(record: &[u8], at: usize) -> io::Result<[u8; N]> {
        let bytes = record.get(at..).and_then(|r| r.first_chunk());
        bytes
            .copied()
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    pub(super) fn list(pid: Option<u32>) -> io::Result<Vec<ProcRow>> {
        let pid = match pid.map(libc::c_int::try_from) {
            Some(Err(_)) => return Ok(Vec::new()),
            pid => pid.and_then(Result::ok),
        };
        let table = table(pid)?;
        let mut buf = vec![0; most_arguments()?];
        let mut rows = Vec::new();
        for record in table.as_chunks::<RECORD>().0 {
            rows.extend(row(record, &mut buf)?);
        }
        Ok(rows)
    }

    /// The row of one record; `None` for the kernel's own entry, which `ps` leaves out, and for a process
    /// that ended while it was read.
    fn row(record: &[u8], buf: &mut [u8]) -> io::Result<Option<ProcRow>> {
        let number = i32::from_ne_bytes(field(record, PID)?);
        let Some(pid) = u32::try_from(number).ok().filter(|&p| p > 0) else {
            return Ok(None);
        };
        let parent = u32::try_from(i32::from_ne_bytes(field(record, PARENT)?)).unwrap_or(0);
        let started = i64::from_ne_bytes(field(record, STARTED)?);
        let started = u64::try_from(started)
            .ok()
            .map(|s| Duration::from_secs(s).as_secs_f64() * 1000.0);
        let command = if field::<1>(record, STATE)? == [ZOMBIE] {
            "<defunct>".to_owned()
        } else {
            let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, number];
            let arguments = sysctl(&mut mib, Some(buf))
                .ok()
                .and_then(|len| joined_arguments(buf.get(..len)?));
            match arguments {
                Some(arguments) => strvis(&arguments),
                // Another user's process, or one that is gone by now.
                None if !pid_alive(pid.into()) => return Ok(None),
                None => {
                    let name: [u8; 17] = field(record, NAME)?;
                    let name = name.split(|&b| b == 0).next().unwrap_or_default();
                    format!("({})", strvis(name))
                }
            }
        };
        let mut row = posix_row(pid, parent, &command, started);
        let mut path = [0_u8; 4096];
        // SAFETY: `path` is writable for the 4096 bytes given, the most this call takes.
        let len = unsafe { libc::proc_pidpath(number, path.as_mut_ptr().cast(), 4096) };
        let file = usize::try_from(len).ok().and_then(|len| path.get(..len));
        row.holder = file.is_some_and(|f| is_holder(&String::from_utf8_lossy(f)));
        Ok(Some(row))
    }
}

#[cfg(test)]
mod tests {
    use super::{Stat, joined_arguments, parse_stat, procps_text, strvis};

    #[test]
    fn a_name_with_blanks_and_brackets_does_not_move_the_fields() {
        let line = b"42 (a) Z (b) S 7 42 42 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 218101431 19\n";
        let want = Stat {
            name: b"a) Z (b",
            state: b'S',
            parent: 7,
            ticks: 218_101_431,
        };
        assert_eq!(parse_stat(line), Some(want));
        assert_eq!(parse_stat(b"42 (cut) S 7 42"), None);
        assert_eq!(parse_stat(b"42 cut"), None);
    }

    #[test]
    fn linux_text_is_that_of_procps_in_the_c_locale() {
        for (raw, shown) in [
            (&b"sleep\x0030\x00"[..], "sleep 30"),
            (b"x  \xc3\xa9  y\nz\tt \x0030\x00", "x  ??  y z?t  30"),
            (b"\x0030\x00", " 30"),
            (b"a\r\x01\x7f\x00\x00\x00", "a???"),
            (b"\x00", ""),
        ] {
            assert_eq!(procps_text(raw), shown, "{raw:?}");
        }
    }

    /// What the kernel gives: the count, the path, padding, the arguments, the environment.
    fn procargs(count: i32, rest: &[u8]) -> Vec<u8> {
        [&count.to_ne_bytes()[..], rest].concat()
    }

    #[test]
    fn mac_arguments_end_before_the_environment() {
        let data = procargs(3, b"/bin/sleep\0\0\0\0sleep\0 a \0\0HOME=/x\0");
        assert_eq!(joined_arguments(&data).as_deref(), Some(&b"sleep  a  "[..]));
        // Nothing to show: no arguments, an answer cut inside the first one.
        for data in [
            procargs(0, b"/bin/sleep\0\0sleep\0"),
            procargs(1, b"/bin/sleep\0\0sle"),
            procargs(1, b"/bin/sleep"),
            vec![1, 0],
        ] {
            assert_eq!(joined_arguments(&data), None, "{data:?}");
        }
    }

    #[test]
    fn mac_text_is_that_of_strvis_in_the_c_locale() {
        for (raw, shown) in [
            (&b"a b\\c \"d\""[..], "a b\\c \"d\""),
            (b"\t\n\r\x01\x7f", "\\011\\012^M^A^?"),
            (b"\xc3\xa9\xa0\x80\xff", "M-CM-)\\240M^@M^?"),
        ] {
            assert_eq!(strvis(raw), shown, "{raw:?}");
        }
    }
}
