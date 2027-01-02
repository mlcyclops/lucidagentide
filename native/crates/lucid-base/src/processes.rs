// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which processes run, asked of the system itself on Linux and macOS (`windows_processes` is the
//! Windows one), and whether one does ([`pid_alive`], [`has_ended`]). The TypeScript starts `ps` for both.
//! That takes some 0.4 s on a busy machine and fails where `ps` may not run.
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

/// Has this process ended: is it gone, or does only its number stay until its parent has asked how it
/// went? A process whose first thread ended while another runs has not. A question that cannot be answered
/// counts as no.
pub fn has_ended(pid: i64) -> bool {
    !pid_alive(pid) || i32::try_from(pid).is_ok_and(unwaited)
}

#[cfg(target_os = "linux")]
fn unwaited(pid: i32) -> bool {
    linux::own_numbers().is_ok()
        && std::fs::read(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| parse_stat(&stat).is_some_and(|s| s.ended()))
}

#[cfg(target_os = "macos")]
fn unwaited(pid: i32) -> bool {
    macos::is_zombie(pid)
}

/// Windows keeps no such processes, and [`pid_alive`] knows an ended one there.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn unwaited(_pid: i32) -> bool {
    false
}

/// The value the variable `name` had when the process `pid` was started. `None` without the variable, for a process
/// that has ended or is another user's, for the programs of macOS itself, and on Windows.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    expect(unused_variables, reason = "not asked there")
)]
pub fn started_with(pid: u32, name: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    let environment = {
        linux::own_numbers().ok()?;
        std::fs::read(format!("/proc/{pid}/environ")).ok()?
    };
    #[cfg(target_os = "macos")]
    let environment = macos::environment(pid)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let environment = Vec::new();
    variable(&environment, name)
}

/// The value of `name` among variables that a zero byte ends each.
fn variable(environment: &[u8], name: &str) -> Option<String> {
    let value = environment
        .split(|&b| b == 0)
        .find_map(|v| v.strip_prefix(name.as_bytes())?.strip_prefix(b"="))?;
    Some(String::from_utf8_lossy(value).into_owned())
}

/// What tells this start of the machine from every other one. Linux only.
pub fn boot_id() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(id.trim().to_owned()).filter(|id| !id.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// When this process started, in clock ticks since boot, as a list has it in `start_ticks`. Linux only.
pub fn own_start_ticks() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        linux::own_numbers().ok()?;
        start_ticks(std::process::id()).ok()
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// The name in `/proc/<pid>/stat`, the state, the parent and the start in clock ticks since boot.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
struct Stat<'a> {
    name: &'a [u8],
    state: u8,
    parent: u32,
    threads: u32,
    ticks: u64,
}

#[cfg(any(target_os = "linux", test))]
impl Stat<'_> {
    /// No thread of it runs. One whose first thread has ended shows as a zombie while others still run.
    fn ended(&self) -> bool {
        self.state == b'X' || (self.state == b'Z' && self.threads < 2)
    }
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
    // Fields 20 and 22.
    let threads = fields.nth(15)?.parse().ok()?;
    let ticks = fields.nth(1)?.parse().ok()?;
    Some(Stat {
        name,
        state,
        parent,
        threads,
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

/// The first of arguments that a zero byte ends each, `None` when it is empty.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn first_argument(raw: &[u8]) -> Option<String> {
    let first = raw.split(|&b| b == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf8_lossy(first).into_owned())
}

/// The arguments in a `KERN_PROCARGS2` answer, a zero byte between two, read as `ps` of macOS reads them:
/// the count, the program's path, padding, then that many strings. `None` when there are none to show.
#[cfg(any(target_os = "macos", test))]
fn mac_arguments(data: &[u8]) -> Option<&[u8]> {
    mac_parts(data).map(|(arguments, _)| arguments)
}

/// The arguments, and the environment that follows them. macOS leaves the environment of its own programs out.
#[cfg(any(target_os = "macos", test))]
fn mac_parts(data: &[u8]) -> Option<(&[u8], &[u8])> {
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
    Some((rest.get(..last)?, rest.get(last + 1..)?))
}

/// What asking macOS for the arguments of a process came to.
#[cfg(any(target_os = "macos", all(test, unix)))]
#[derive(Debug, PartialEq)]
enum Asked {
    /// So many bytes.
    Read(usize),
    /// This user may not.
    Refused,
    Ended,
}

/// Asks with `read` for the arguments of a process that has `ended` or not. Refused is only what the system
/// says when it refuses. Anything else is asked again for a moment, because a process on its way out may
/// give such answers too, and then it is an error: a process must not lose its name because memory was short.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn ask_arguments(
    mut read: impl FnMut() -> io::Result<usize>,
    ended: impl Fn() -> bool,
) -> io::Result<Asked> {
    let mut tries = 0;
    loop {
        let e = match read() {
            Ok(len) => return Ok(Asked::Read(len)),
            Err(_) if ended() => return Ok(Asked::Ended),
            Err(e) => e,
        };
        match e.raw_os_error() {
            Some(libc::EINVAL | libc::EPERM) => return Ok(Asked::Refused),
            _ if tries == 4 => return Err(e),
            _ => tries += 1,
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Arguments as `ps` of macOS prints them: joined by blanks, `strvis(VIS_TAB | VIS_NL | VIS_NOSLASH)` in the
/// C locale.
#[cfg(any(target_os = "macos", test))]
fn strvis(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    for &b in raw {
        match b {
            0 => out.push(' '),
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
/// The table, or an entry of it, could not be read, or `pid` runs and this user may not see it. That never
/// means "nothing is running".
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn list(pid: Option<u32>) -> io::Result<Vec<crate::leftover_reaper::ProcRow>> {
    #[cfg(target_os = "linux")]
    let rows = linux::list(pid)?;
    #[cfg(target_os = "macos")]
    let rows = macos::list(pid)?;
    match (pid, rows) {
        (Some(pid), Some(rows)) if rows.is_empty() && !has_ended(pid.into()) => {
            Err(io::ErrorKind::PermissionDenied.into())
        }
        (_, rows) => Ok(rows.unwrap_or_default()),
    }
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

    use super::{first_argument, parse_stat, procps_text};
    use crate::leftover_reaper::{ProcRow, is_holder, posix_row};

    /// The most of a file that is read: `ps` cuts its line at 128 KiB.
    const MAX: u64 = 128 * 1024;

    /// `/proc` can show the processes of another pid namespace. The numbers of this one mean other processes
    /// there, so nothing is read from it.
    pub(super) fn own_numbers() -> io::Result<()> {
        let own = std::fs::read_link("/proc/self")?;
        let own = own.to_str().and_then(|n| n.parse().ok());
        if own == Some(std::process::id()) {
            Ok(())
        } else {
            Err(io::Error::other(
                "/proc shows the processes of another pid namespace",
            ))
        }
    }

    /// `None` when `pid` is the number of a thread.
    pub(super) fn list(pid: Option<u32>) -> io::Result<Option<Vec<ProcRow>>> {
        own_numbers()?;
        let clock = Clock::read()?;
        let mut buf = Vec::new();
        let mut rows = Vec::new();
        if let Some(pid) = pid {
            // `/proc/<number>` answers for a thread too, which is no process.
            let line = format!("\nTgid:\t{pid}\n");
            if read(pid, "status", &mut buf)? == Read::Whole {
                if !buf.windows(line.len()).any(|w| w == line.as_bytes()) {
                    return Ok(None);
                }
                rows.extend(row(pid, &clock, &mut buf)?);
            }
            return Ok(Some(rows));
        }
        for entry in std::fs::read_dir("/proc")? {
            let name = entry?.file_name();
            if let Some(pid) = name.to_str().and_then(|n| n.parse().ok()) {
                rows.extend(row(pid, &clock, &mut buf)?);
            }
        }
        Ok(Some(rows))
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
        if stat.ended() {
            return Ok(None);
        }
        let (zombie, parent, ticks) = (stat.state == b'Z', stat.parent, stat.ticks);
        let name = procps_text(stat.name);
        let mut argv0 = None;
        let mut command = match read(pid, "cmdline", buf)? {
            Read::Gone => return Ok(None),
            Read::Whole if !buf.is_empty() => {
                argv0 = first_argument(buf);
                Some(procps_text(buf)).filter(|c| !c.is_empty())
            }
            // A kernel thread, or one that lets nobody read it.
            Read::Whole | Read::Refused => Some(format!("[{name}]")),
        }
        .unwrap_or_else(|| "-".to_owned());
        if zombie {
            command.push_str(" <defunct>");
        }
        let mut row = posix_row(pid, parent, &command, Some(clock.start(ticks)));
        row.argv0 = argv0;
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

    use super::{
        Asked, ask_arguments, first_argument, has_ended, mac_arguments, mac_parts, strvis,
    };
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

    pub(super) fn is_zombie(pid: i32) -> bool {
        table(Some(pid))
            .and_then(|record| field(&record, STATE))
            .is_ok_and(|state| state == [ZOMBIE])
    }

    /// The environment `pid` was started with.
    pub(super) fn environment(pid: u32) -> Option<Vec<u8>> {
        let mut buf = vec![0; most_arguments().ok()?];
        let mut mib = [
            libc::CTL_KERN,
            libc::KERN_PROCARGS2,
            libc::c_int::try_from(pid).ok()?,
        ];
        let len = sysctl(&mut mib, Some(&mut buf)).ok()?;
        mac_parts(buf.get(..len)?).map(|(_, environment)| environment.to_vec())
    }

    /// Always `Some`: the numbers of threads are not among those of processes here.
    pub(super) fn list(pid: Option<u32>) -> io::Result<Option<Vec<ProcRow>>> {
        let pid = match pid.map(libc::c_int::try_from) {
            Some(Err(_)) => return Ok(Some(Vec::new())),
            pid => pid.and_then(Result::ok),
        };
        let table = table(pid)?;
        let mut buf = vec![0; most_arguments()?];
        let mut rows = Vec::new();
        for record in table.as_chunks::<RECORD>().0 {
            rows.extend(row(record, &mut buf)?);
        }
        Ok(Some(rows))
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
        let mut argv0 = None;
        let command = if field::<1>(record, STATE)? == [ZOMBIE] {
            "<defunct>".to_owned()
        } else {
            let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, number];
            let read = || sysctl(&mut mib, Some(&mut *buf));
            let arguments = match ask_arguments(read, || has_ended(pid.into()))? {
                Asked::Read(len) => buf.get(..len).and_then(mac_arguments),
                Asked::Refused => None,
                Asked::Ended => return Ok(None),
            };
            if let Some(arguments) = arguments {
                argv0 = first_argument(arguments);
                strvis(arguments)
            } else {
                let name: [u8; 17] = field(record, NAME)?;
                let name = name.split(|&b| b == 0).next().unwrap_or_default();
                format!("({})", strvis(name))
            }
        };
        let mut row = posix_row(pid, parent, &command, started);
        row.argv0 = argv0;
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
    use super::{
        Stat, first_argument, mac_arguments, mac_parts, parse_stat, procps_text, strvis, variable,
    };

    #[test]
    fn a_name_with_blanks_and_brackets_does_not_move_the_fields() {
        let line = b"42 (a) Z (b) S 7 42 42 0 -1 4194304 1 0 0 0 0 0 0 0 20 0 1 0 218101431 19\n";
        let want = Stat {
            name: b"a) Z (b",
            state: b'S',
            parent: 7,
            threads: 1,
            ticks: 218_101_431,
        };
        assert_eq!(parse_stat(line), Some(want));
        assert_eq!(parse_stat(b"42 (cut) S 7 42"), None);
        assert_eq!(parse_stat(b"42 cut"), None);
    }

    /// Only the first thread of `Z` may have ended while others run.
    #[test]
    fn a_process_has_ended_when_no_thread_of_it_runs() {
        for (state, threads, ended) in [
            ("Z", 1, true),
            ("Z", 0, true),
            ("X", 0, true),
            ("Z", 2, false),
            ("S", 1, false),
        ] {
            let line = format!("42 (a) {state} 7 42 42 0 -1 4 1 0 0 0 0 0 0 0 20 0 {threads} 0 9");
            let stat = parse_stat(line.as_bytes()).expect("a line");
            assert_eq!(stat.ended(), ended, "{line}");
        }
    }

    #[test]
    fn the_first_argument_is_kept_as_it_was_given() {
        for (raw, first) in [
            (&b"/a b/\xc3\xa9/x\x0030\x00"[..], Some("/a b/\u{e9}/x")),
            (b"x", Some("x")),
            (b"\xff\x00", Some("\u{fffd}")),
            (b"\x0030\x00", None),
            (b"", None),
        ] {
            assert_eq!(first_argument(raw).as_deref(), first, "{raw:?}");
        }
    }

    /// What is no refusal is asked again, then it is an error, unless the process has ended by then.
    #[cfg(unix)]
    #[test]
    fn only_a_refusal_hides_the_arguments_of_a_mac_process() {
        use super::{Asked, ask_arguments};
        use std::io::Error;

        let failing = |code, ended| {
            let answer = ask_arguments(|| Err(Error::from_raw_os_error(code)), || ended);
            answer.map_err(|e| e.raw_os_error())
        };
        for code in [libc::EINVAL, libc::EPERM] {
            assert_eq!(failing(code, false), Ok(Asked::Refused), "{code}");
        }
        for code in [libc::ENOMEM, libc::EIO] {
            assert_eq!(failing(code, false), Err(Some(code)));
            assert_eq!(failing(code, true), Ok(Asked::Ended), "{code}");
        }
        let mut asked = 0;
        let answer = ask_arguments(
            || {
                asked += 1;
                if asked < 3 {
                    Err(Error::from_raw_os_error(libc::ENOMEM))
                } else {
                    Ok(9)
                }
            },
            || false,
        );
        assert_eq!(answer.expect("the third time"), Asked::Read(9));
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
        assert_eq!(mac_arguments(&data), Some(&b"sleep\0 a \0"[..]));
        // Nothing to show: no arguments, an answer cut inside the first one.
        for data in [
            procargs(0, b"/bin/sleep\0\0sleep\0"),
            procargs(1, b"/bin/sleep\0\0sle"),
            procargs(1, b"/bin/sleep"),
            vec![1, 0],
        ] {
            assert_eq!(mac_arguments(&data), None, "{data:?}");
        }
    }

    #[test]
    fn a_variable_is_found_by_its_whole_name() {
        let data = procargs(2, b"/bin/x\0\0x\0A=1\0AB=2\0A=3 4\0C=\0\0");
        let (arguments, environment) = mac_parts(&data).expect("both");
        // An argument that looks like a variable is none.
        assert_eq!(arguments, b"x\0A=1");
        let value = |name| variable(environment, name);
        assert_eq!(value("A").as_deref(), Some("3 4"));
        assert_eq!(value("C").as_deref(), Some(""));
        assert_eq!(value("B"), None);
        // Left out by the system.
        let data = procargs(1, b"/bin/x\0\0x\0");
        assert_eq!(mac_parts(&data), Some((&b"x"[..], &b""[..])));
    }

    #[test]
    fn mac_text_is_that_of_strvis_in_the_c_locale() {
        for (raw, shown) in [
            (&b"a b\\c \"d\""[..], "a b\\c \"d\""),
            (b"sleep\0 a \0", "sleep  a  "),
            (b"\t\n\r\x01\x7f", "\\011\\012^M^A^?"),
            (b"\xc3\xa9\xa0\x80\xff", "M-CM-)\\240M^@M^?"),
        ] {
            assert_eq!(strvis(raw), shown, "{raw:?}");
        }
    }
}
