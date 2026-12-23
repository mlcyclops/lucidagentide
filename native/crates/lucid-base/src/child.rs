// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs a helper program with its output bounded in size and time.

use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What a finished child left.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct Captured {
    /// Exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    /// At most `max` bytes of stdout.
    pub stdout: Vec<u8>,
}

/// Runs `command` with no stdin and stderr discarded.
///
/// # Errors
///
/// The spawn or read failure, `TimedOut` past `timeout`, `FileTooLarge` past `max` bytes of stdout.
/// The child (on unix its whole process group) is killed in the last two cases.
pub fn run_bounded(mut command: Command, timeout: Duration, max: u64) -> io::Result<Captured> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let deadline = Instant::now() + timeout;
    let mut child = command.spawn()?;
    let result = collect(&mut child, deadline, max);
    if result.is_err() {
        kill_tree(&mut child);
    }
    result
}

fn collect(child: &mut Child, deadline: Instant, max: u64) -> io::Result<Captured> {
    let pipe = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no stdout pipe"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe.take(max + 1).read_to_end(&mut bytes);
        // The receiver is gone only after a timeout, when nobody wants the bytes.
        let _ = tx.send(read.map(|_| bytes));
    })?;
    let stdout = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    if u64::try_from(stdout.len()).map_or(true, |n| n > max) {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Captured {
                code: status.code(),
                stdout,
            });
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Kills the child, and on unix the group it leads, so no grandchild keeps the pipe open. Only
/// called before the child is reaped, so its pid cannot have been reused.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id()).ok().filter(|&p| p > 1) {
        // SAFETY: kill takes no pointers; a negative pid names the group this child leads.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    // Both fail only when the child is already gone.
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn captures_code_and_output() {
        let out = run_bounded(sh("echo hi; exit 3"), Duration::from_secs(10), 16).expect("runs");
        assert_eq!((out.code, out.stdout.as_slice()), (Some(3), &b"hi\n"[..]));
    }

    #[test]
    fn a_grandchild_holding_the_pipe_cannot_outlast_the_timeout() {
        let started = Instant::now();
        let err = run_bounded(sh("sleep 30 & wait"), Duration::from_millis(200), 16)
            .expect_err("times out");
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn output_past_the_cap_is_an_error() {
        let err = run_bounded(sh("exec yes"), Duration::from_secs(10), 1024).expect_err("too big");
        assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    }
}
