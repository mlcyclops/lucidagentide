// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs a helper program with its time and output bounded: the one runner behind
//! `native_dialog` and `addon_seam`.

use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// How often a running child is checked.
const POLL: Duration = Duration::from_millis(10);

/// What [`run`] feeds a child and how it bounds it.
#[derive(Clone, Copy)]
pub(crate) struct Limits<'a> {
    /// Written to stdin, which is then closed; `None` gives the child no stdin.
    pub(crate) stdin: Option<&'a str>,
    /// When the child is killed.
    pub(crate) timeout: Duration,
    /// The most bytes a stream may carry.
    pub(crate) max: usize,
    /// How long after the child ends its pipes are still read.
    pub(crate) grace: Duration,
    /// Keep reading pipes that something else holds open until the timeout, when that is later.
    pub(crate) hold: bool,
}

#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

/// What a child left.
pub(crate) struct Finished {
    pub(crate) status: ExitStatus,
    /// The runner killed it at the timeout.
    pub(crate) timed_out: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// Runs `command` to its end with both output streams captured. Blocks the calling thread.
///
/// # Errors
///
/// The spawn or wait failure, `InvalidInput` for a timeout past the clock (nothing is started),
/// `FileTooLarge` past `max` bytes on a stream. The child is killed on any error after the spawn.
pub(crate) fn run(mut command: Command, limits: Limits<'_>) -> io::Result<Finished> {
    let deadline = Instant::now()
        .checked_add(limits.timeout)
        .ok_or(io::ErrorKind::InvalidInput)?;
    command
        .stdin(if limits.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let result = watch(&mut child, deadline, limits);
    if result.is_err() {
        // Both fail only when the child is already gone.
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

/// A child's text, decoded lossily as node does.
pub(crate) fn text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

fn watch(child: &mut Child, deadline: Instant, limits: Limits<'_>) -> io::Result<Finished> {
    if let (Some(mut stdin), Some(text)) = (child.stdin.take(), limits.stdin) {
        let text = text.to_owned();
        // A thread, so a child that never reads cannot block the deadline; killing it ends the write.
        std::thread::Builder::new().spawn(move || {
            // The child closing stdin early is its business: the exit code tells.
            let _ = stdin.write_all(text.as_bytes());
        })?;
    }
    // Bounded, so a fast writer waits for this loop instead of filling memory.
    let (tx, rx) = mpsc::sync_channel(16);
    pump(child.stdout.take(), Stream::Out, tx.clone())?;
    pump(child.stderr.take(), Stream::Err, tx)?;

    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut timed_out = false;
    // The exit status, and when to stop reading.
    let mut ended: Option<(ExitStatus, Instant)> = None;
    loop {
        let now = Instant::now();
        if ended.is_none() {
            let mut status = child.try_wait()?;
            if status.is_none() && now >= deadline {
                // Already gone is fine: the wait reaps it either way.
                let _ = child.kill();
                status = Some(child.wait()?);
                timed_out = true;
            }
            ended = status.map(|status| {
                let end = now + limits.grace;
                (status, if limits.hold { end.max(deadline) } else { end })
            });
        }
        let until = ended.map_or(deadline, |(_, end)| end);
        let wait = until.saturating_duration_since(now).min(POLL);
        match rx.recv_timeout(wait) {
            Ok((stream, chunk)) => {
                let bytes = match stream {
                    Stream::Out => &mut stdout,
                    Stream::Err => &mut stderr,
                };
                bytes.extend(chunk);
                if bytes.len() > limits.max {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Both pipes are closed: only the exit is left to wait for.
            Err(RecvTimeoutError::Disconnected) if ended.is_none() => std::thread::sleep(wait),
            Err(RecvTimeoutError::Disconnected) => {
                if let Some((_, end)) = &mut ended {
                    *end = now;
                }
            }
        }
        if let Some((status, end)) = ended
            && Instant::now() >= end
        {
            return Ok(Finished {
                status,
                timed_out,
                stdout,
                stderr,
            });
        }
    }
}

/// Reads a pipe on its own thread, so the caller can stop waiting for it. The thread ends at end
/// of file, or at the first chunk after the caller has gone.
// ponytail: a thread blocked on a silent pipe that a grandchild holds ends only when it closes;
// std has no portable read timeout on a pipe.
fn pump(
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    tx: SyncSender<(Stream, Vec<u8>)>,
) -> io::Result<()> {
    let Some(mut pipe) = pipe else { return Ok(()) };
    std::thread::Builder::new().spawn(move || {
        let mut chunk = [0; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let read = chunk.get(..n).unwrap_or_default().to_vec();
                    if tx.send((stream, read)).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    })?;
    Ok(())
}
