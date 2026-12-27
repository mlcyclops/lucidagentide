// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The signals of a session (`onTerm` in `runTui` of `harness/launcher/lucid_acp.ts`).
//!
//! While omp runs, SIGTERM and SIGHUP are passed on to it, so that it never outlives this program, and
//! SIGINT is left alone: the terminal sends it to omp too, and omp decides what Ctrl-C means. Before omp
//! exists each of the three ends the start, with exit code 130 (SIGINT), 143 (SIGTERM) or 129 (SIGHUP).

use std::io;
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
    /// The child ran and this is its exit code; 0 when a signal ended it, as the TypeScript reports it.
    Code(i32),
    /// A signal came before the child existed, and nothing was started.
    Before(Caught),
}

/// The three signals, watched from [`Watch::new`] on.
#[derive(Debug)]
pub struct Watch {
    int: tokio::signal::unix::Signal,
    term: tokio::signal::unix::Signal,
    hup: tokio::signal::unix::Signal,
}

impl Watch {
    /// Starts watching on `runtime`. From here on none of the three ends this program by itself.
    ///
    /// # Errors
    /// A signal cannot be watched.
    pub fn new(runtime: &Runtime) -> io::Result<Self> {
        let _entered = runtime.enter();
        Ok(Self {
            int: signal(SignalKind::interrupt())?,
            term: signal(SignalKind::terminate())?,
            hup: signal(SignalKind::hangup())?,
        })
    }

    /// A signal that has come since [`Watch::new`], if any.
    fn early(&mut self, runtime: &Runtime) -> Option<Caught> {
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = self.int.recv() => Some(Caught::Int),
                _ = self.term.recv() => Some(Caught::Term),
                _ = self.hup.recv() => Some(Caught::Hup),
                // Long enough for the runtime to read what the system has already delivered.
                () = tokio::time::sleep(Duration::from_millis(1)) => None,
            }
        })
    }

    /// Starts `cmd` unless a signal came first, passes SIGTERM and SIGHUP on to it and waits for its end.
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
                    _ = self.term.recv() => pass(&child, Signal::TERM),
                    _ = self.hup.recv() => pass(&child, Signal::HUP),
                    _ = self.int.recv() => {}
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
    Ended::Code(status.code().unwrap_or(0))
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
        kill_process(me, Signal::HUP).expect("signal");
        let marker = std::env::temp_dir().join(format!("lucid-cli-early-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut touch = Command::new("/bin/sh");
        touch.args(["-c", &format!("echo started > '{}'", marker.display())]);
        assert_eq!(
            watch.run(&rt, touch).expect("run"),
            Ended::Before(Caught::Hup)
        );
        assert!(!marker.exists(), "the child was not started");

        // SIGTERM while the child runs is passed on; SIGINT is not.
        let mut wait = Command::new("/bin/sh");
        wait.args([
            "-c",
            "trap 'exit 42' TERM; trap 'exit 44' INT; kill -INT $PPID; sleep 0.2; kill -TERM $PPID; while :; do sleep 0.05; done",
        ]);
        assert_eq!(watch.run(&rt, wait).expect("run"), Ended::Code(42));

        // A child a signal ended reports 0, as the TypeScript does.
        let mut dies = Command::new("/bin/sh");
        dies.args(["-c", "kill -KILL $$"]);
        assert_eq!(watch.run(&rt, dies).expect("run"), Ended::Code(0));
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let rt = runtime();
        let cmd = Command::new("/nonexistent/lucid-cli/omp");
        assert!(run_unwatched(&rt, cmd).is_err());
    }
}
