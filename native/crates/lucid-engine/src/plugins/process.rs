// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A plugin's process and everything it starts: a process group on Linux and macOS, a job that ends with this
//! program on Windows.

use std::io;
use std::path::PathBuf;
use std::process::{ChildStderr, ChildStdout, Command, Stdio};

use lucid_base::leftover_reaper::ProcRow;
#[cfg(unix)]
use lucid_base::owned_child::OwnedChild;

/// What to start.
#[derive(Debug)]
pub(super) struct Launch {
    /// The program, an absolute path.
    pub(super) program: PathBuf,
    /// Its arguments.
    pub(super) args: Vec<String>,
    /// Its working folder.
    pub(super) cwd: PathBuf,
    /// Its whole environment.
    pub(super) env: Vec<(String, String)>,
}

/// A running plugin and what it started. Dropping it ends them all.
#[derive(Debug)]
pub(super) struct Tree {
    pid: u32,
    ended: bool,
    #[cfg(unix)]
    child: OwnedChild,
    #[cfg(windows)]
    child: std::process::Child,
    #[cfg(windows)]
    job: Option<lucid_base::owned_child::KillJob>,
}

/// The two output pipes of a started plugin.
#[derive(Debug)]
pub(super) struct Output {
    /// Its standard output.
    pub(super) stdout: Option<ChildStdout>,
    /// Its standard error.
    pub(super) stderr: Option<ChildStderr>,
}

fn command(launch: &Launch) -> Command {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Node's name of a signal.
#[cfg(unix)]
fn signal_name(number: i32) -> String {
    use rustix::process::Signal;
    let known = [
        (Signal::HUP, "SIGHUP"),
        (Signal::INT, "SIGINT"),
        (Signal::QUIT, "SIGQUIT"),
        (Signal::ILL, "SIGILL"),
        (Signal::TRAP, "SIGTRAP"),
        (Signal::ABORT, "SIGABRT"),
        (Signal::BUS, "SIGBUS"),
        (Signal::FPE, "SIGFPE"),
        (Signal::KILL, "SIGKILL"),
        (Signal::USR1, "SIGUSR1"),
        (Signal::SEGV, "SIGSEGV"),
        (Signal::USR2, "SIGUSR2"),
        (Signal::PIPE, "SIGPIPE"),
        (Signal::ALARM, "SIGALRM"),
        (Signal::TERM, "SIGTERM"),
    ];
    known
        .iter()
        .find(|(signal, _)| signal.as_raw() == number)
        .map_or_else(
            || format!("signal {number}"),
            |(_, name)| (*name).to_owned(),
        )
}

impl Tree {
    /// Starts `launch`.
    ///
    /// # Errors
    ///
    /// The program could not be started, or on Windows could not be held in its job: it then does not run.
    pub(super) fn spawn(launch: &Launch) -> io::Result<(Self, Output)> {
        let mut command = command(launch);
        let _one = super::sockets_and_programs();
        #[cfg(unix)]
        {
            let mut child = OwnedChild::spawn(&mut command)?;
            let output = Output {
                stdout: child.take_stdout(),
                stderr: child.take_stderr(),
            };
            let tree = Self {
                pid: child.id(),
                ended: false,
                child,
            };
            Ok((tree, output))
        }
        #[cfg(windows)]
        {
            use lucid_base::owned_child::{Breakaway, NO_WINDOW, SUSPENDED, hold_until_closed};
            use std::os::windows::io::AsHandle as _;
            use std::os::windows::process::CommandExt as _;

            // As Node, which starts no script of the command shell without being asked for one.
            let script = launch
                .program
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"));
            if script {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "a batch file is not a program",
                ));
            }
            command.creation_flags(SUSPENDED | NO_WINDOW);
            let mut child = command.spawn()?;
            let job = match hold_until_closed(child.as_handle(), child.id(), Breakaway::Forbidden) {
                Ok(job) => job,
                Err(e) => {
                    // It never ran; the error says why.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e);
                }
            };
            let output = Output {
                stdout: child.stdout.take(),
                stderr: child.stderr.take(),
            };
            let tree = Self {
                pid: child.id(),
                ended: false,
                child,
                job: Some(job),
            };
            Ok((tree, output))
        }
    }

    /// The plugin's own process id.
    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    /// How the plugin's own process ended, once it has: its exit code, or the signal. What it started may
    /// still run.
    pub(super) fn try_exit(&mut self) -> Option<String> {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
            let pid = i32::try_from(self.child.id())
                .ok()
                .and_then(Pid::from_raw)?;
            // Without reaping it: the pid, which is the group's id, stays taken until the drop.
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            let status = match waitid(WaitId::Pid(pid), options) {
                Ok(status) => status?,
                Err(e) => return Some(format!("unknown: {e}")),
            };
            Some(match (status.exit_status(), status.terminating_signal()) {
                (Some(code), _) => code.to_string(),
                (None, Some(signal)) => signal_name(signal),
                (None, None) => "unknown".to_owned(),
            })
        }
        #[cfg(windows)]
        {
            match self.child.try_wait() {
                Ok(status) => {
                    let code = status?.code();
                    Some(code.map_or_else(|| "unknown".to_owned(), |c| c.to_string()))
                }
                Err(e) => Some(format!("unknown: {e}")),
            }
        }
    }

    #[cfg(unix)]
    fn signal_group(&mut self, signal: rustix::process::Signal) {
        use rustix::process::{Pid, kill_process_group};
        let group = i32::try_from(self.pid).ok().and_then(Pid::from_raw);
        // The child is not reaped before the drop, so the group's id is nobody else's. A group that is already
        // empty, and one that holds only the ended child, are no failure.
        if let Some(group) = group {
            let _ = kill_process_group(group, signal);
        }
    }

    /// Asks the whole tree to end: SIGTERM on Linux and macOS; Windows has nothing like it and ends it at once.
    pub(super) fn terminate(&mut self) {
        #[cfg(unix)]
        {
            if !self.ended {
                self.signal_group(rustix::process::Signal::TERM);
            }
        }
        #[cfg(windows)]
        self.kill();
    }

    /// Ends the whole tree now.
    pub(super) fn kill(&mut self) {
        if self.ended {
            return;
        }
        #[cfg(unix)]
        {
            self.signal_group(rustix::process::Signal::KILL);
            // Also the child itself, should it have left its group. It may have ended.
            let _ = self.child.kill();
        }
        #[cfg(windows)]
        {
            // Closing the job ends every process in it.
            self.job = None;
            let _ = self.child.kill();
        }
    }

    /// Whether nothing of the group but the plugin's own process is among `rows`, a listing just taken. Windows
    /// ends the whole job at once, so nothing is left to wait for there.
    #[cfg_attr(
        windows,
        expect(clippy::unused_self, reason = "the job is ended whole")
    )]
    pub(super) fn alone(&self, rows: &[ProcRow]) -> bool {
        #[cfg(unix)]
        {
            let members = self.child.members(rows);
            members.is_some_and(|m| m.iter().all(|pid| *pid == self.pid))
        }
        #[cfg(windows)]
        {
            let _ = rows;
            true
        }
    }

    /// Ends what is left of the tree, once the plugin's own process has ended. Nothing is signalled after this.
    pub(super) fn finish(&mut self) {
        self.kill();
        self.ended = true;
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.kill();
    }
}
