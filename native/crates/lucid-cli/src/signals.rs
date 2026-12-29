// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The signals of a start (`onTerm` in `runTui` of `harness/launcher/lucid_acp.ts`), with the rules of
//! [`crate::delegate`] for the child of a mode that is passed on.
//!
//! While omp runs, SIGTERM and SIGHUP are passed on to it, so that it never outlives this program. SIGINT
//! is passed on only when stdin is not a terminal: at a terminal Ctrl-C reaches omp by itself, and omp
//! decides what it means. A signal that was set to be ignored when this program started (`nohup`) stays
//! ignored, here and in omp. Before omp exists each of the three ends the start, with exit code 130
//! (SIGINT), 143 (SIGTERM) or 129 (SIGHUP).

use std::io::{self, IsTerminal};
use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use tokio::runtime::Runtime;
use tokio::signal::unix::{SignalKind, signal};

/// A signal that came before omp was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three signals watched")]
pub enum Caught {
    /// SIGINT.
    Int,
    /// SIGTERM.
    Term,
    /// SIGHUP.
    Hup,
}

impl Caught {
    /// The exit code of a start this signal ended: 128 plus the signal's number.
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::Int => 130,
            Self::Term => 143,
            Self::Hup => 129,
        }
    }
}

/// How a start ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a child ran or it did not")]
pub enum Ended {
    /// The child ran and this is its exit code, or 128 plus the signal that ended it.
    Code(i32),
    /// A signal came before the child existed, and nothing was started.
    Before(Caught),
}

/// True when this program was started with `signal` set to be ignored (`nohup`, a background job of a
/// script).
fn ignored(signal: libc::c_int) -> bool {
    let mut now = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: without a new action sigaction changes nothing, and `now` is room for the one in force.
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), now.as_mut_ptr()) };
    // SAFETY: all zero bytes are a valid sigaction, and a call that returned 0 filled it in.
    let now = unsafe { now.assume_init() };
    read == 0 && now.sa_sigaction == libc::SIG_IGN
}

type Listener = Option<tokio::signal::unix::Signal>;

/// The next arrival of a signal this program listens for; never, for one it leaves alone.
async fn arrival(listener: &mut Listener) {
    match listener {
        Some(listener) => {
            listener.recv().await;
        }
        None => std::future::pending().await,
    }
}

/// The three signals, watched from [`Watch::new`] on. One that was ignored at the start is not watched.
#[derive(Debug)]
pub struct Watch {
    int: Listener,
    term: Listener,
    hup: Listener,
    /// Nobody but this program hands the child a SIGINT: stdin is not a terminal.
    pass_int: bool,
}

impl Watch {
    /// Starts watching on `runtime`. From here on none of the three ends this program by itself.
    ///
    /// # Errors
    /// A signal cannot be watched.
    pub fn new(runtime: &Runtime) -> io::Result<Self> {
        let _entered = runtime.enter();
        let listen = |kind: SignalKind| {
            (!ignored(kind.as_raw_value()))
                .then(|| signal(kind))
                .transpose()
        };
        Ok(Self {
            int: listen(SignalKind::interrupt())?,
            term: listen(SignalKind::terminate())?,
            hup: listen(SignalKind::hangup())?,
            pass_int: !io::stdin().is_terminal(),
        })
    }

    /// A signal that has come since [`Watch::new`], if any.
    fn early(&mut self, runtime: &Runtime) -> Option<Caught> {
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = arrival(&mut self.int) => Some(Caught::Int),
                () = arrival(&mut self.term) => Some(Caught::Term),
                () = arrival(&mut self.hup) => Some(Caught::Hup),
                // Long enough for the runtime to read what the system has already delivered.
                () = tokio::time::sleep(Duration::from_millis(1)) => None,
            }
        })
    }

    /// Starts `cmd` unless a signal came first, passes the signals on to it and waits for its end.
    /// Whatever else runs on `runtime` (the egress proxy) runs while this waits.
    ///
    /// # Errors
    /// The child could not be started or waited for.
    pub fn run(&mut self, runtime: &Runtime, cmd: Command) -> io::Result<Ended> {
        if let Some(caught) = self.early(runtime) {
            return Ok(Ended::Before(caught));
        }
        runtime.block_on(async {
            let mut child = tokio::process::Command::from(cmd).spawn()?;
            loop {
                tokio::select! {
                    status = child.wait() => return Ok(ended(status?)),
                    () = arrival(&mut self.term) => pass(&child, Signal::TERM),
                    () = arrival(&mut self.hup) => pass(&child, Signal::HUP),
                    () = arrival(&mut self.int) => {
                        if self.pass_int {
                            pass(&child, Signal::INT);
                        }
                    }
                }
            }
        })
    }
}

/// Starts `cmd` with no signal watched and waits for its end, while `runtime` runs what else is on it.
///
/// # Errors
/// The child could not be started or waited for.
pub fn run_unwatched(runtime: &Runtime, cmd: Command) -> io::Result<Ended> {
    runtime.block_on(async {
        let mut child = tokio::process::Command::from(cmd).spawn()?;
        Ok(ended(child.wait().await?))
    })
}

fn ended(status: std::process::ExitStatus) -> Ended {
    let by_signal = status.signal().map(|s| 128 + s);
    Ended::Code(status.code().or(by_signal).unwrap_or(1))
}

fn pass(child: &tokio::process::Child, sig: Signal) {
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(Pid::from_raw);
    if let Some(pid) = pid {
        // It ended in between: its exit code is read on the next turn.
        let _ = kill_process(pid, sig);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
    }

    #[test]
    fn the_exit_codes_before_the_child_exists_are_130_143_and_129() {
        assert_eq!(Caught::Int.exit_code(), 130);
        assert_eq!(Caught::Term.exit_code(), 143);
        assert_eq!(Caught::Hup.exit_code(), 129);
    }

    // One test for everything that signals this test program: its tests share the process.
    #[test]
    fn a_signal_before_the_child_starts_nothing_and_later_ones_reach_the_child() {
        let rt = runtime();
        let mut watch = Watch::new(&rt).expect("watch");
        let me = Pid::from_raw(i32::try_from(std::process::id()).expect("pid")).expect("pid");

        // Nothing came: the child runs and its exit code comes back.
        let mut sh = Command::new("/bin/sh");
        sh.args(["-c", "exit 7"]);
        assert_eq!(watch.run(&rt, sh).expect("run"), Ended::Code(7));

        // SIGHUP before the child: nothing is started.
        // The system gives it to any thread of this program, on a busy machine a while later: wait for it.
        let mut hup = rt
            .block_on(async { tokio::signal::unix::signal(SignalKind::hangup()) })
            .expect("hangup");
        kill_process(me, Signal::HUP).expect("signal");
        rt.block_on(hup.recv());
        let marker = std::env::temp_dir().join(format!("lucid-cli-early-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut touch = Command::new("/bin/sh");
        touch.args(["-c", &format!("echo started > '{}'", marker.display())]);
        assert_eq!(
            watch.run(&rt, touch).expect("run"),
            Ended::Before(Caught::Hup)
        );
        assert!(!marker.exists(), "the child was not started");

        // SIGTERM while the child runs is passed on. At a terminal SIGINT is not: the terminal sends it.
        let script = "trap 'exit 42' TERM; trap 'exit 44' INT; kill -INT $PPID; sleep 0.2; kill -TERM $PPID; while :; do sleep 0.05; done";
        let waiting = || {
            let mut wait = Command::new("/bin/sh");
            wait.args(["-c", script]);
            wait
        };
        watch.pass_int = false;
        assert_eq!(watch.run(&rt, waiting()).expect("run"), Ended::Code(42));
        // Without a terminal nobody else sends it, and it is passed on.
        watch.pass_int = true;
        assert_eq!(watch.run(&rt, waiting()).expect("run"), Ended::Code(44));

        // A child a signal ended: 128 plus the signal.
        let mut dies = Command::new("/bin/sh");
        dies.args(["-c", "kill -KILL $$"]);
        assert_eq!(watch.run(&rt, dies).expect("run"), Ended::Code(137));
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let rt = runtime();
        let cmd = Command::new("/nonexistent/lucid-cli/omp");
        assert!(run_unwatched(&rt, cmd).is_err());
    }
}
