// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Runs a helper program with its output bounded in size and time: [`run_bounded`], and the
//! crate's own `run` under it, which `native_dialog` and `addon_seam` use.

use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// How often a running child is checked.
const POLL: Duration = Duration::from_millis(10);
/// What a late child of [`run_captured`] has to tidy up after it was asked to end.
const TERM_GRACE: Duration = Duration::from_secs(1);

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
    /// Capture stderr; otherwise it is discarded.
    pub(crate) stderr: bool,
    /// Give the child its own process group (unix) and kill all of it. The pipes are then read to
    /// their end before the child is reaped, and a timeout is an error.
    pub(crate) group: bool,
    /// A child that still runs at the timeout is ended with all it started, and its output is kept: its group (unix)
    /// is asked to end first and killed after this long; its job (Windows) is ended at once.
    pub(crate) term: Option<Duration>,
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
pub fn run_bounded(command: Command, timeout: Duration, max: u64) -> io::Result<Captured> {
    #[cfg(windows)]
    let command = {
        let mut command = command;
        // CREATE_NO_WINDOW.
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        command
    };
    let done = run(
        command,
        Limits {
            stdin: None,
            timeout,
            max: usize::try_from(max).unwrap_or(usize::MAX),
            grace: Duration::ZERO,
            hold: false,
            stderr: false,
            group: true,
            term: None,
        },
    )?;
    Ok(Captured {
        code: done.status.code(),
        stdout: done.stdout,
    })
}

/// What a child of [`run_captured`] left.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct Output {
    /// Exit code, `128 + signal` when a signal ended it; `None` when it was killed at the timeout.
    pub code: Option<i32>,
    /// Its output.
    pub stdout: Vec<u8>,
    /// Its messages.
    pub stderr: Vec<u8>,
    /// It was killed at the timeout.
    pub timed_out: bool,
}

/// Runs `command` with no stdin and both streams captured, as `runChild` of `browser_relay_host.ts`: a child that
/// still runs at `timeout` is ended with all it started, asked first on unix, and what it wrote is kept. The pipes
/// are read until they close,
/// but never longer than `timeout` or 500 ms past the child's end.
///
/// # Errors
///
/// The spawn or read failure, `FileTooLarge` past `max` bytes on a stream.
pub fn run_captured(mut command: Command, timeout: Duration, max: usize) -> io::Result<Output> {
    // CREATE_NO_WINDOW.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command.stdin(Stdio::null());
    let done = run(
        command,
        Limits {
            stdin: None,
            timeout,
            max,
            grace: Duration::from_millis(500),
            hold: true,
            stderr: true,
            group: false,
            term: Some(TERM_GRACE),
        },
    )?;
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&done.status);
    #[cfg(not(unix))]
    let signal: Option<i32> = None;
    let code = done.status.code().or_else(|| signal.map(|s| s + 128));
    Ok(Output {
        code: code.filter(|_| !done.timed_out),
        stdout: done.stdout,
        stderr: done.stderr,
        timed_out: done.timed_out,
    })
}

/// What a finished child of [`run_held`] left.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "a plain result record")]
pub struct Held {
    /// Exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    /// Its output.
    pub stdout: Vec<u8>,
    /// Its messages.
    pub stderr: Vec<u8>,
}

/// Runs `command`, which starts another program and waits for it, with no stdin. On Windows it runs in a job, so what
/// it started ends with it, also when this process is killed, and nothing leaves that job. It shares this program's
/// console.
///
/// # Errors
///
/// The spawn or read failure, `TimedOut` past `timeout`, `FileTooLarge` past `max` bytes on a stream. The child and on
/// unix its process group, on Windows its job, are killed in each case after the spawn.
pub fn run_held(command: Command, timeout: Duration, max: usize) -> io::Result<Held> {
    let limits = Limits {
        stdin: None,
        timeout,
        max,
        grace: Duration::ZERO,
        hold: false,
        stderr: true,
        group: true,
        term: None,
    };
    #[cfg(not(windows))]
    let done = run(command, limits)?;
    #[cfg(windows)]
    let done = in_job(command, limits)?;
    Ok(Held {
        code: done.status.code(),
        stdout: done.stdout,
        stderr: done.stderr,
    })
}

/// [`run`] in a job that ends with this call.
#[cfg(windows)]
fn in_job(mut command: Command, limits: Limits<'_>) -> io::Result<Finished> {
    use std::os::windows::io::AsHandle as _;
    use std::os::windows::process::CommandExt as _;

    use crate::owned_child::{Breakaway, SUSPENDED, hold_until_closed};

    let deadline = Instant::now()
        .checked_add(limits.timeout)
        .ok_or(io::ErrorKind::InvalidInput)?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(SUSPENDED);
    let mut child = command.spawn()?;
    let held = hold_until_closed(child.as_handle(), child.id(), Breakaway::Forbidden);
    let result = match &held {
        Ok(_) => {
            let pipes = (child.stdout.take(), child.stderr.take());
            watch(&mut child, pipes, deadline, limits, &|_| {})
        }
        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
    };
    if result.is_err() {
        kill(&mut child, limits);
        // Fails only when the child is already gone.
        let _ = child.wait();
    }
    result
}

/// Runs `command` to its end with its output captured. Blocks the calling thread.
///
/// # Errors
///
/// The spawn, read or wait failure, `InvalidInput` for a timeout past the clock (nothing is started),
/// `FileTooLarge` past `max` bytes on a stream, `TimedOut` past the timeout of a `group` run. The
/// child is killed on any error after the spawn.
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
        .stderr(if limits.stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    #[cfg(unix)]
    if limits.group || limits.term.is_some() {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let command = crate::open_files::give_back(&mut command);
    #[cfg(not(windows))]
    let mut child = command.spawn()?;
    // In a job, so that a late one can be ended with all it started.
    #[cfg(windows)]
    let (mut child, job) = match limits.term {
        Some(_) => crate::owned_child::spawn_in_job(command, crate::owned_child::NO_WINDOW)?,
        None => (command.spawn()?, None),
    };
    let pipes = (child.stdout.take(), child.stderr.take());
    #[cfg(unix)]
    let leader = child.id();
    let end_all = |for_good: bool| {
        #[cfg(unix)]
        crate::owned_child::signal_group(
            leader,
            if for_good {
                libc::SIGKILL
            } else {
                libc::SIGTERM
            },
        );
        #[cfg(windows)]
        {
            let _ = for_good;
            if let Some(job) = &job {
                job.terminate();
            }
        }
    };
    let result = watch(&mut child, pipes, deadline, limits, &end_all);
    if result.is_err() {
        kill(&mut child, limits);
        // Fails only when the child is already gone.
        let _ = child.wait();
    }
    result
}

/// Kills the child, and for a `group` run (unix) the group it leads, so no grandchild keeps running or
/// holds a pipe. A group is only signalled before its leader is reaped (see [`watch`]), so that pid
/// cannot have been reused.
fn kill(child: &mut Child, limits: Limits<'_>) {
    #[cfg(unix)]
    if limits.group || limits.term.is_some() {
        crate::owned_child::signal_group(child.id(), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = limits;
    // Fails only when the child is already gone.
    let _ = child.kill();
}

/// A child's text, decoded lossily as node does.
pub(crate) fn text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Reads `pipes` (stdout, stderr) and waits for `child`.
fn watch(
    child: &mut Child,
    (out, err): (
        Option<impl Read + Send + 'static>,
        Option<impl Read + Send + 'static>,
    ),
    deadline: Instant,
    limits: Limits<'_>,
    // Signals all that the child started: to end when it can, or for good.
    end_all: &dyn Fn(bool),
) -> io::Result<Finished> {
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
    pump(out, Stream::Out, tx.clone())?;
    pump(err, Stream::Err, tx)?;

    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut timed_out = false;
    // Both pipes reached end of file.
    let mut closed = false;
    // When a late run of `term`, asked to end, is killed for good.
    let mut last: Option<Instant> = None;
    // The exit status, and when to stop reading.
    let mut ended: Option<(ExitStatus, Instant)> = None;
    loop {
        let now = Instant::now();
        if ended.is_none() {
            // A group's leader stays unreaped until its pipes are closed, and so does a child that was asked to end,
            // whose group is still signalled.
            let mut status = if last.is_some() || (limits.group && !closed) {
                None
            } else {
                child.try_wait()?
            };
            if status.is_none() && now >= deadline {
                match (limits.term, last) {
                    // The caller of `watch` then kills the whole group.
                    _ if limits.group => return Err(io::ErrorKind::TimedOut.into()),
                    (Some(term), None) => {
                        end_all(false);
                        last = Some(now + term);
                    }
                    (Some(_), Some(at)) if !closed && now < at => {}
                    (term, _) => {
                        if term.is_some() {
                            end_all(true);
                        }
                        // Already gone is fine: the wait reaps it either way.
                        let _ = child.kill();
                        status = Some(child.wait()?);
                        timed_out = true;
                    }
                }
            }
            ended = status.map(|status| {
                let end = now + limits.grace;
                (status, if limits.hold { end.max(deadline) } else { end })
            });
        }
        let until = ended.map_or_else(|| last.unwrap_or(deadline), |(_, end)| end);
        let wait = until.saturating_duration_since(now).min(POLL);
        match rx.recv_timeout(wait) {
            Ok(read) => {
                // A read error fails the run: what came before it is not the whole output.
                let (stream, chunk) = read?;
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
            Err(RecvTimeoutError::Disconnected) => match &mut ended {
                Some((_, end)) => *end = now,
                // Nothing more to read: look for the exit at once, then once per poll.
                None if !closed => closed = true,
                None => std::thread::sleep(wait),
            },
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
/// of file, at a read error, which it passes on, or at the first chunk after the caller has gone.
// ponytail: a thread blocked on a silent pipe that a grandchild holds ends only when it closes;
// std has no portable read timeout on a pipe.
fn pump(
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    tx: SyncSender<io::Result<(Stream, Vec<u8>)>>,
) -> io::Result<()> {
    let Some(mut pipe) = pipe else { return Ok(()) };
    std::thread::Builder::new().spawn(move || {
        let mut chunk = [0; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let read = chunk.get(..n).unwrap_or_default().to_vec();
                    if tx.send(Ok((stream, read))).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    // Nobody listens any more: the run is over.
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    })?;
    Ok(())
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
    fn a_captured_run_keeps_what_was_written_before_a_kill() {
        let long = Duration::from_secs(10);
        let out = run_captured(sh("echo out; echo err >&2; kill -9 $$"), long, 64).expect("runs");
        assert_eq!(
            (out.code, out.stdout.as_slice(), out.stderr.as_slice()),
            (Some(137), &b"out\n"[..], &b"err\n"[..])
        );
        let started = Instant::now();
        let late = run_captured(
            sh("echo out; exec sleep 30"),
            Duration::from_millis(300),
            64,
        )
        .expect("runs");
        assert_eq!(
            (late.code, late.timed_out, late.stdout.as_slice()),
            (None, true, &b"out\n"[..])
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_captured_run_that_is_late_ends_with_all_it_started() {
        let folder = std::env::temp_dir().join(format!("lucid-late-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let (asked, left) = (folder.join("asked"), folder.join("left"));
        let _ = (std::fs::remove_file(&asked), std::fs::remove_file(&left));
        // The shell notes that it was asked to end; the program it started would write later.
        let script = format!(
            "trap \"echo x > '{}'; exit 1\" TERM; (sleep 1; echo x > '{}') & echo out; wait",
            asked.display(),
            left.display()
        );
        let late = run_captured(sh(&script), Duration::from_millis(300), 64).expect("runs");
        assert_eq!(
            (late.code, late.timed_out, late.stdout.as_slice()),
            (None, true, &b"out\n"[..])
        );
        std::thread::sleep(Duration::from_millis(1500));
        let found = (asked.exists(), left.exists());
        std::fs::remove_dir_all(&folder).expect("removed");
        assert_eq!(
            found,
            (true, false),
            "asked first, and nothing left running"
        );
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
    fn a_held_run_gives_both_streams_and_ends_what_it_started_at_the_timeout_or_the_limit() {
        let long = Duration::from_secs(10);
        let out = run_held(sh("echo out; echo err >&2; exit 3"), long, 16).expect("runs");
        assert_eq!(
            (out.code, out.stdout.as_slice(), out.stderr.as_slice()),
            (Some(3), &b"out\n"[..], &b"err\n"[..])
        );
        // The grandchild writes the file when it outlives the run.
        let left = std::env::temp_dir().join(format!("lucid-held-{}", std::process::id()));
        let script = format!("(sleep 1; echo x > '{}') & wait", left.display());
        let late = run_held(sh(&script), Duration::from_millis(200), 16).expect_err("late");
        assert_eq!(late.kind(), io::ErrorKind::TimedOut);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!left.exists());
        for stream in ["", " >&2"] {
            let script = format!("echo 12345678901234567890{stream}");
            let much = run_held(sh(&script), long, 16).expect_err("too much");
            assert_eq!(much.kind(), io::ErrorKind::FileTooLarge, "{stream}");
        }
    }

    /// Gives `left` once, then fails.
    struct Failing {
        left: &'static [u8],
    }

    impl Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left.is_empty() {
                return Err(io::Error::other("pipe broke"));
            }
            self.left.read(buf)
        }
    }

    #[test]
    fn a_read_error_after_some_bytes_fails_the_run() {
        for (group, on_stderr) in [(true, false), (false, false), (false, true)] {
            let mut child = sh("exec sleep 0.2").spawn().expect("spawn");
            let broken = Some(Failing { left: b"half" });
            let pipes = if on_stderr {
                (None, broken)
            } else {
                (broken, None)
            };
            let limits = Limits {
                stdin: None,
                timeout: Duration::from_secs(10),
                max: 1024,
                grace: Duration::from_secs(1),
                hold: false,
                stderr: true,
                group,
                term: None,
            };
            let until = Instant::now() + limits.timeout;
            let result = watch(&mut child, pipes, until, limits, &|_| {});
            child.wait().expect("wait");
            let err = result.err().expect("a shorter answer was returned");
            assert_eq!(
                err.to_string(),
                "pipe broke",
                "group {group}, stderr {on_stderr}"
            );
        }
    }

    #[test]
    fn output_past_the_cap_is_an_error() {
        let err = run_bounded(sh("exec yes"), Duration::from_secs(10), 1024).expect_err("too big");
        assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    }
}
