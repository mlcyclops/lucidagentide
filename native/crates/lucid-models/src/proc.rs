// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Run a short system tool with a bound on time and on output.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Most bytes kept per stream; these tools print a few hundred.
const OUTPUT_CAP: u64 = 64 * 1024;

/// What a finished tool said.
pub(crate) struct Captured {
    pub(crate) success: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// None when the tool could not start, did not finish in `timeout`, or printed more than the cap:
/// every one of them means "no answer".
pub(crate) fn run_bounded(command: &mut Command, timeout: Duration) -> Option<Captured> {
    Tool::start(command, timeout)?.finish()
}

/// A tool that runs; [`finish`](Self::finish) waits for it.
pub(crate) struct Tool {
    child: Child,
    deadline: Instant,
    out: Receiver<Option<Vec<u8>>>,
    err: Receiver<Option<Vec<u8>>>,
}

impl Tool {
    /// None when it could not start.
    pub(crate) fn start(command: &mut Command, timeout: Duration) -> Option<Self> {
        let deadline = Instant::now() + timeout;
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        let out = drain(child.stdout.take()?);
        let err = drain(child.stderr.take()?);
        Some(Self {
            child,
            deadline,
            out,
            err,
        })
    }

    /// None as for [`run_bounded`]; a tool past its time is killed.
    pub(crate) fn finish(mut self) -> Option<Captured> {
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < self.deadline => {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(None) | Err(_) => break None,
            }
        };
        let Some(status) = status else {
            let _ = self.child.kill();
            let _ = self.child.wait();
            return None;
        };
        let left = || self.deadline.saturating_duration_since(Instant::now());
        Some(Captured {
            success: status.success(),
            stdout: self.out.recv_timeout(left()).ok()??,
            stderr: self.err.recv_timeout(left()).ok()??,
        })
    }
}

/// Read a pipe on its own thread. None on a read error or when the cap is passed.
fn drain(pipe: impl Read + Send + 'static) -> Receiver<Option<Vec<u8>>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe.take(OUTPUT_CAP + 1).read_to_end(&mut bytes).is_ok();
        let fits = u64::try_from(bytes.len()).is_ok_and(|n| n <= OUTPUT_CAP);
        let _ = tx.send((read && fits).then_some(bytes));
    });
    rx
}
