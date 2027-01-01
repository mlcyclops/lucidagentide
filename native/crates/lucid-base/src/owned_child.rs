// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A long-running child whose helpers the operating system itself keeps track of, so nobody has to
//! guess from parent pids and clocks which processes came from it.
//!
//! - **Linux and macOS:** the child leads a process group of its own and everything it starts is in that
//!   group, also after the parent in between has exited. The child is never reaped before this value is
//!   dropped, so its pid, which is the group's id, cannot be given to another process while we ask.
//! - **Windows:** the child is started suspended, put into a job object, then resumed, so it cannot start
//!   anything outside the job. Held lanes leave it on purpose, to outlive the engine
//!   (`CREATE_BREAKAWAY_FROM_JOB`).
//!
//! Membership says who started a process. It does not say that ending it is right: a browser that a
//! sign-in opened is a member too. [`crate::leftover_reaper`] has those rules. On Windows a process the
//! job does not hold is not ended for a running engine.

use std::collections::HashSet;
use std::io;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

use crate::leftover_reaper::ProcRow;

#[cfg(windows)]
pub use windows::{Job, KillJob, NO_WINDOW, SUSPENDED, hold_until_closed, spawn_in_job};

/// Whether what runs in a job that ends with this program may start a process outside it
/// (`CREATE_BREAKAWAY_FROM_JOB`). Only Windows has such jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "it may or it may not")]
pub enum Breakaway {
    /// It may, and that process lives on.
    Allowed,
    /// Windows refuses such a start.
    Forbidden,
}

/// A child process and the group or job it was started in.
#[derive(Debug)]
pub struct OwnedChild {
    child: Child,
    #[cfg(windows)]
    job: Option<windows::Job>,
}

/// How a child ended: its exit code, `None` when a signal ended it.
pub type ExitCode = Option<i32>;

impl OwnedChild {
    /// Starts `command` in a group (unix) or job (Windows) of its own, on Windows without a console
    /// window. [`Self::members`] answers from that group or job, and is `None` when there is none to ask.
    ///
    /// # Errors
    ///
    /// The program could not be started.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            std::os::unix::process::CommandExt::process_group(command, 0);
            command.spawn().map(|child| Self { child })
        }
        #[cfg(windows)]
        {
            windows::spawn_in_job(command, windows::NO_WINDOW)
                .map(|(child, job)| Self { child, job })
        }
    }

    /// Its process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Its stdin, once, when that was piped.
    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    /// Its stdout, once, when that was piped.
    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    /// Its stderr, once, when that was piped.
    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// Kills the child alone, by its handle.
    ///
    /// # Errors
    ///
    /// The system refused.
    pub fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }

    /// Ends the child and all in its group or job: what it started, and what that started.
    ///
    /// # Errors
    ///
    /// The system refused to end the child.
    pub fn kill_all(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        // The child is not reaped before this value is dropped, so the group of this id is its own.
        signal_group(self.child.id(), libc::SIGKILL);
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        self.child.kill()
    }

    /// Whether it has ended, without giving its pid back to the system.
    ///
    /// # Errors
    ///
    /// The system could not say.
    pub fn try_exit(&mut self) -> io::Result<Option<ExitCode>> {
        #[cfg(unix)]
        {
            unix::peek_exit(self.child.id())
        }
        #[cfg(windows)]
        {
            Ok(self.child.try_wait()?.map(|s| s.code()))
        }
    }

    /// Which processes of `rows`, a listing just taken, are in the child's group or job, itself
    /// included. `None` when the system cannot tell.
    pub fn members(&self, rows: &[ProcRow]) -> Option<HashSet<u32>> {
        #[cfg(unix)]
        {
            Some(unix::group_members(self.child.id(), rows))
        }
        #[cfg(windows)]
        {
            let pids = self.job.as_ref()?.pids()?;
            Some(
                rows.iter()
                    .map(|r| r.pid)
                    .filter(|p| pids.contains(p))
                    .collect(),
            )
        }
    }
}

/// Sends `signal` to the group that the child `leader` leads. Only for a child that is not reaped yet: after that
/// its id can be another's.
#[cfg(unix)]
pub(crate) fn signal_group(leader: u32, signal: libc::c_int) {
    // 0 and 1 would name this process's own group and every process.
    if let Some(leader) = i32::try_from(leader).ok().filter(|&p| p > 1) {
        // SAFETY: kill takes no pointers; a negative pid names a group.
        unsafe { libc::kill(-leader, signal) };
    }
}

#[cfg(unix)]
impl Drop for OwnedChild {
    /// Gives the pid back once the child has ended; a child that still runs is left running.
    fn drop(&mut self) {
        // Nobody is left to tell about a failure, and an unreaped child only costs a table entry.
        let _ = self.child.try_wait();
    }
}

#[cfg(unix)]
mod unix {
    use super::{ExitCode, HashSet, ProcRow, io};

    /// `waitid` with `WNOWAIT`: reads the end of our child `pid` and leaves it unreaped.
    pub(super) fn peek_exit(pid: u32) -> io::Result<Option<ExitCode>> {
        // SAFETY: a zeroed siginfo_t is a valid value of this plain C struct.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        // SAFETY: `info` is a live, writable siginfo_t.
        if unsafe { libc::waitid(libc::P_PID, pid, &raw mut info, flags) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: waitid succeeded, so it filled the child fields or left them zero.
        if unsafe { info.si_pid() } == 0 {
            return Ok(None);
        }
        // SAFETY: as above.
        let status = unsafe { info.si_status() };
        Ok(Some((info.si_code == libc::CLD_EXITED).then_some(status)))
    }

    pub(super) fn group_members(group: u32, rows: &[ProcRow]) -> HashSet<u32> {
        rows.iter()
            .map(|r| r.pid)
            .filter(|&pid| {
                i32::try_from(pid).is_ok_and(|p| {
                    // SAFETY: getpgid takes no pointers. 0 would mean this process, so it is refused.
                    p > 0 && u32::try_from(unsafe { libc::getpgid(p) }) == Ok(group)
                })
            })
            .collect()
    }
}

#[cfg(windows)]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "Win32 takes the size of a small struct as u32"
)]
mod windows {
    use std::io;
    use std::mem::size_of;
    use std::os::windows::io::{
        AsHandle as _, AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle,
    };
    use std::os::windows::process::CommandExt as _;
    use std::process::{Child, Command};
    use std::ptr;

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    };

    use super::Breakaway;

    /// A job object that lets members leave on request and ends nobody when it is closed.
    #[derive(Debug)]
    pub struct Job(OwnedHandle);

    fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the caller just got this open handle from the system and nobody else owns it.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    impl Job {
        fn holding(process: BorrowedHandle<'_>, limits: u32) -> io::Result<Self> {
            // SAFETY: both arguments may be null: no attributes, no name.
            let job = owned(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = limits;
            // SAFETY: `info` is the struct this class takes, with its size.
            let set = unsafe {
                SetInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if set == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: both handles are open.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(job))
        }

        /// Ends every process in the job. One that has left it stays.
        pub fn terminate(&self) {
            // SAFETY: the handle is open. Fails only without the right, which its creator has.
            unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
        }

        /// The pids in the job, or `None` when the list is refused or longer than the room for it.
        pub fn pids(&self) -> Option<Vec<u32>> {
            // JOBOBJECT_BASIC_PROCESS_ID_LIST: two u32 counts, then one usize per process.
            let head = 8 / size_of::<usize>();
            let mut buf = vec![0_usize; head + 4096];
            // SAFETY: `buf` is writable for the size given and aligned for the struct.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.0.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    buf.as_mut_ptr().cast(),
                    size_of_val(buf.as_slice()) as u32,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return None;
            }
            // The list is zero-filled past its end, and 0 is no member's pid.
            let ids = buf.get(head..)?.iter().filter(|&&id| id != 0);
            ids.map(|&id| u32::try_from(id).ok()).collect()
        }
    }

    /// Lets the suspended child run: std keeps no handle to its only thread.
    fn resume(pid: u32) -> io::Result<()> {
        // SAFETY: takes no pointers.
        let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        // SAFETY: `entry` is writable and carries its size.
        let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &raw mut entry) };
        while more != 0 {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: takes no pointers.
                let thread =
                    owned(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
                // SAFETY: the handle is open and allows resuming.
                if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            // SAFETY: as for Thread32First.
            more = unsafe { Thread32Next(snapshot.as_raw_handle(), &raw mut entry) };
        }
        Err(io::ErrorKind::NotFound.into())
    }

    /// The creation flag of a child that [`hold_until_closed`] takes.
    pub const SUSPENDED: u32 = CREATE_SUSPENDED;

    /// A job that ends every process in it when its handle closes, which the system does also when this
    /// process is killed.
    #[derive(Debug)]
    pub struct KillJob(#[expect(dead_code, reason = "held for its drop")] Job);

    /// Puts the process `pid`, started with [`SUSPENDED`] and open as `process`, into a [`KillJob`] and lets
    /// it run. What it starts is in the job too, but for what asks to leave it where `breakaway` allows that.
    ///
    /// # Errors
    ///
    /// It cannot be put in the job or resumed. The caller ends it: it must not run outside the job.
    pub fn hold_until_closed(
        process: BorrowedHandle<'_>,
        pid: u32,
        breakaway: Breakaway,
    ) -> io::Result<KillJob> {
        let leaving = match breakaway {
            Breakaway::Allowed => JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            Breakaway::Forbidden => 0,
        };
        let job = Job::holding(process, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | leaving)?;
        resume(pid)?;
        Ok(KillJob(job))
    }

    /// The creation flag of a child without a console window.
    pub const NO_WINDOW: u32 = CREATE_NO_WINDOW;

    /// Starts `command` with the creation `flags` in a [`Job`], which knows what the child started also
    /// when the processes in between are gone. Without one when the system refuses it.
    ///
    /// # Errors
    ///
    /// The program could not be started.
    pub fn spawn_in_job(command: &mut Command, flags: u32) -> io::Result<(Child, Option<Job>)> {
        command.creation_flags(flags | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        let job = Job::holding(child.as_handle(), JOB_OBJECT_LIMIT_BREAKAWAY_OK).ok();
        if let Err(e) = resume(child.id()) {
            // It never ran, so nothing is lost; the error says why.
            let _ = child.kill();
            return Err(e);
        }
        Ok((child, job))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::leftover_reaper::{ProcessOps as _, SystemProcesses};

    fn rows() -> Vec<ProcRow> {
        SystemProcesses::new()
            .list(None, Duration::from_secs(10))
            .expect("listed")
    }

    #[test]
    fn a_helper_stays_a_member_after_its_parents_and_the_child_are_gone() {
        let mut sh = Command::new("sh");
        sh.args(["-c", "sh -c 'sleep 30 >/dev/null 2>&1 & echo $!'; exit 7"])
            .stdout(Stdio::piped());
        let mut child = OwnedChild::spawn(&mut sh).expect("spawn");
        let mut line = String::new();
        BufReader::new(child.take_stdout().expect("stdout"))
            .read_line(&mut line)
            .expect("pid line");
        let helper: u32 = line.trim().parse().expect("pid");
        let started = Instant::now();
        while child.try_exit().expect("waitid").is_none() {
            assert!(started.elapsed() < Duration::from_secs(10), "never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Asking twice gives the same answer: the child is not reaped by it.
        assert_eq!(child.try_exit().expect("waitid"), Some(Some(7)));
        let rows = rows();
        let row = rows.iter().find(|r| r.pid == helper).expect("helper runs");
        assert_ne!(row.ppid, child.id(), "the helper lost its parent");
        let members = child.members(&rows).expect("a group");
        assert!(members.contains(&helper), "{members:?}");
        assert!(!members.contains(&std::process::id()), "{members:?}");
        let mut kill = Command::new("kill");
        assert!(kill.arg(line.trim()).status().expect("kill").success());
    }

    #[test]
    fn a_signal_is_no_exit_code() {
        let mut child = OwnedChild::spawn(Command::new("sleep").arg("30")).expect("spawn");
        assert_eq!(child.try_exit().expect("waitid"), None);
        child.kill().expect("kill");
        let started = Instant::now();
        loop {
            if let Some(code) = child.try_exit().expect("waitid") {
                assert_eq!(code, None);
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// What a Windows run has to show; `PORTING.md` lists it.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::leftover_reaper::{ProcessOps as _, Signal, SystemProcesses};

    fn until<T>(mut look: impl FnMut() -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = look() {
                return found;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "never came");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// `cmd` starts a `ping` that runs for half a minute, then ends with `exit 7`.
    #[test]
    fn a_helper_stays_a_member_and_is_ended_only_as_the_process_it_was() {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start /B ping -n 30 127.0.0.1 >NUL & exit 7"]);
        cmd.stdout(Stdio::null());
        let mut child = OwnedChild::spawn(&mut cmd).expect("spawn");
        assert_eq!(until(|| child.try_exit().expect("exit")), Some(7));
        let mut ops = SystemProcesses::new();
        let mut helper = || {
            let rows = ops.list(None, Duration::from_secs(20)).expect("list");
            let members = child.members(&rows).expect("a job");
            assert!(!members.contains(&std::process::id()), "{members:?}");
            let ping = |r: &ProcRow| members.contains(&r.pid) && r.name.starts_with("PING");
            rows.into_iter().find(|r| ping(r))
        };
        let row = until(&mut helper);
        let mut other = row.clone();
        other.started_at = row.started_at.map(|s| s - 1000.0);
        let mut end = SystemProcesses::new();
        end.signal(&other, Signal::Kill);
        std::thread::sleep(Duration::from_millis(500));
        assert!(helper().is_some(), "a stranger was ended");
        end.signal(&row, Signal::Kill);
        until(|| helper().is_none().then_some(()));
    }

    #[test]
    fn closing_a_kill_job_ends_the_child_and_what_it_started() {
        use std::os::windows::io::AsHandle as _;
        use std::os::windows::process::CommandExt as _;

        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "ping -n 30 127.0.0.1 >NUL"]);
        cmd.stdout(Stdio::null()).creation_flags(SUSPENDED);
        let mut child = cmd.spawn().expect("spawn");
        let job =
            hold_until_closed(child.as_handle(), child.id(), Breakaway::Forbidden).expect("held");
        let mut ops = SystemProcesses::new();
        let me = child.id();
        let ping = until(|| {
            let rows = ops.list(None, Duration::from_secs(20)).expect("list");
            rows.into_iter()
                .find(|r| r.ppid == me && r.name.starts_with("PING"))
        });
        drop(job);
        until(|| child.try_wait().expect("wait"));
        until(|| {
            let rows = ops.list(None, Duration::from_secs(20)).expect("list");
            (!rows.iter().any(|r| r.pid == ping.pid)).then_some(())
        });
    }

    /// This test starts itself in a job, and there it starts a `ping` that asks to leave the job.
    #[test]
    fn a_process_leaves_a_kill_job_only_where_that_is_allowed() {
        use std::io::{BufRead as _, BufReader};
        use std::os::windows::io::AsHandle as _;
        use std::os::windows::process::CommandExt as _;

        const INSIDE: &str = "BREAKAWAY_TEST";
        const NAME: &str =
            "owned_child::windows_tests::a_process_leaves_a_kill_job_only_where_that_is_allowed";
        if std::env::var_os(INSIDE).is_some() {
            let mut ping = Command::new("ping");
            ping.args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null());
            // CREATE_BREAKAWAY_FROM_JOB.
            let left = ping.creation_flags(0x0100_0000).spawn();
            println!("left={}", left.map_or(0, |child| child.id()));
            return;
        }
        for breakaway in [Breakaway::Allowed, Breakaway::Forbidden] {
            let mut cmd = Command::new(std::env::current_exe().expect("this program"));
            cmd.args(["--exact", NAME, "--nocapture"]).env(INSIDE, "1");
            cmd.stdout(Stdio::piped()).creation_flags(SUSPENDED);
            let mut child = cmd.spawn().expect("spawn");
            let job = hold_until_closed(child.as_handle(), child.id(), breakaway).expect("held");
            // Up to its line only: the `ping` may hold the pipe open.
            let said = BufReader::new(child.stdout.take().expect("stdout")).lines();
            let pid = said.map_while(Result::ok).find_map(|line| {
                let (_, pid) = line.split_once("left=")?;
                pid.trim().parse::<u32>().ok()
            });
            let pid = pid.expect("it ran");
            drop(job);
            child.wait().expect("wait");
            if breakaway == Breakaway::Forbidden {
                assert_eq!(pid, 0, "it left");
                continue;
            }
            let mut ops = SystemProcesses::new();
            let rows = ops.list(None, Duration::from_secs(20)).expect("list");
            let ping = rows.iter().find(|r| r.pid == pid).expect("it lives on");
            ops.signal(ping, Signal::Kill);
        }
    }
}
