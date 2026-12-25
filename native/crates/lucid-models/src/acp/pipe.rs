// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Child pipes that never block a thread past the client's death, and bounded line splitting.
//!
//! A process the agent started can keep a pipe open after the agent is gone, so a blocking read or
//! write could outlive it forever. On unix the pipe ends are non-blocking, a reader sleeps until there
//! is something to read or the connection ends ([`Ended`]), and the loops stop once `dead` answers
//! true. std offers no such mode for a Windows pipe: there a thread ends
//! when the last holder closes its end.

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::thread;
use std::time::Duration;

/// The longest message accepted from an agent (stricter than the original); images ride in one line.
pub(crate) const MAX_LINE: usize = 64 * 1024 * 1024;
const POLL_MAX: Duration = Duration::from_millis(20);

#[cfg(unix)]
pub(crate) fn pipe_file(pipe: impl Into<std::os::fd::OwnedFd>) -> io::Result<File> {
    use std::os::fd::OwnedFd;
    // std's only safe non-blocking switch for a descriptor it did not open; it works on a pipe.
    let end = std::os::unix::net::UnixStream::from(pipe.into());
    end.set_nonblocking(true)?;
    Ok(File::from(OwnedFd::from(end)))
}

#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the unix half")]
pub(crate) fn pipe_file(pipe: impl Into<std::os::windows::io::OwnedHandle>) -> io::Result<File> {
    Ok(File::from(pipe.into()))
}

/// Kept while a connection lives. Dropping it wakes the readers that hold its [`Ended`].
#[derive(Debug)]
pub(crate) struct Alive(
    #[cfg(unix)]
    #[expect(dead_code, reason = "closing it is the signal")]
    std::os::unix::net::UnixStream,
);

/// Tells a reader that its connection ended.
#[derive(Debug, Clone)]
pub(crate) struct Ended(#[cfg(unix)] std::sync::Arc<std::os::unix::net::UnixStream>);

#[cfg(unix)]
pub(crate) fn life() -> io::Result<(Alive, Ended)> {
    let (alive, ended) = std::os::unix::net::UnixStream::pair()?;
    Ok((Alive(alive), Ended(ended.into())))
}

#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "same signature as the unix half")]
pub(crate) fn life() -> io::Result<(Alive, Ended)> {
    Ok((Alive(), Ended()))
}

/// Sleep until `pipe` has something, was closed, or the connection ended.
#[cfg(unix)]
fn sleep_until_readable(pipe: &File, ended: &Ended, backoff: &mut Backoff) {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut ends = [
        PollFd::new(pipe, PollFlags::IN),
        PollFd::new(&*ended.0, PollFlags::IN),
    ];
    if poll(&mut ends, None).is_err_and(|e| e != rustix::io::Errno::INTR) {
        backoff.wait();
    }
}

/// A read blocks there, so nobody gets here.
#[cfg(windows)]
fn sleep_until_readable(_pipe: &File, _ended: &Ended, backoff: &mut Backoff) {
    backoff.wait();
}

/// Sleeps longer the longer nothing happens.
struct Backoff(Duration);

impl Backoff {
    const START: Self = Self(Duration::from_millis(1));

    fn wait(&mut self) {
        thread::sleep(self.0);
        self.0 = (self.0 * 2).min(POLL_MAX);
    }
}

/// Hand every chunk to `sink` until end of file, an error, `sink` saying stop, or `dead` once the
/// pipe is drained.
pub(crate) fn pump(
    mut pipe: File,
    ended: &Ended,
    dead: impl Fn() -> bool,
    mut sink: impl FnMut(&[u8]) -> bool,
) {
    let mut chunk = vec![0_u8; 16 * 1024];
    let mut backoff = Backoff::START;
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                backoff = Backoff::START;
                if !sink(&chunk[..n]) {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && !dead() => {
                sleep_until_readable(&pipe, ended, &mut backoff);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Write all of `bytes`; false when the pipe broke or `dead` answered first.
pub(crate) fn write_all(pipe: &mut File, mut bytes: &[u8], dead: impl Fn() -> bool) -> bool {
    let mut backoff = Backoff::START;
    while !bytes.is_empty() {
        match pipe.write(bytes) {
            Ok(0) => return false,
            Ok(n) => {
                backoff = Backoff::START;
                bytes = &bytes[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && !dead() => backoff.wait(),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// Newline-delimited messages out of a byte stream. A character split between two chunks stays
/// whole, since a line is decoded only once complete.
#[derive(Default)]
pub(crate) struct Lines {
    bytes: Vec<u8>,
    /// Bytes already searched for a newline.
    searched: usize,
}

/// A line grew past [`MAX_LINE`].
#[derive(Debug)]
pub(crate) struct TooLong;

impl Lines {
    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
    }

    /// The bytes of the unfinished line.
    pub(crate) fn pending(&self) -> usize {
        self.bytes.len()
    }

    /// The next complete line, without its newline.
    pub(crate) fn next(&mut self) -> Result<Option<String>, TooLong> {
        let Some(at) = self.bytes[self.searched..].iter().position(|&b| b == b'\n') else {
            self.searched = self.bytes.len();
            return if self.searched > MAX_LINE {
                Err(TooLong)
            } else {
                Ok(None)
            };
        };
        let end = self.searched + at;
        if end > MAX_LINE {
            return Err(TooLong);
        }
        let line = String::from_utf8_lossy(&self.bytes[..end]).into_owned();
        self.bytes.drain(..=end);
        self.searched = 0;
        Ok(Some(line))
    }
}

/// Decode a stream chunk by chunk, holding back a character that is still incomplete.
#[derive(Default)]
pub(crate) struct Utf8Stream {
    held: Vec<u8>,
}

impl Utf8Stream {
    pub(crate) fn push(&mut self, chunk: &[u8]) -> String {
        self.held.extend_from_slice(chunk);
        // Only an unfinished tail is held back; invalid bytes are replaced.
        let tail = (1..=self.held.len().min(3))
            .find(|&n| {
                std::str::from_utf8(&self.held[self.held.len() - n..])
                    .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none())
            })
            .unwrap_or(0);
        let complete = self.held.len() - tail;
        let text = String::from_utf8_lossy(&self.held[..complete]).into_owned();
        self.held.drain(..complete);
        text
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    fn wakes(thread: &std::path::Path) -> u64 {
        let status = std::fs::read_to_string(thread.join("status")).expect("the thread lives");
        let line = status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"));
        line.expect("a count").trim().parse().expect("a number")
    }

    #[test]
    fn a_reader_sleeps_while_nothing_comes_and_ends_with_its_connection() {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("a pipe");
        let pipe = pipe_file(std::os::fd::OwnedFd::from(ours)).expect("a pipe");
        let (alive, ended) = life().expect("a pair");
        let dead = Arc::new(AtomicBool::new(false));
        let (tell, told) = mpsc::channel();
        let is_dead = Arc::clone(&dead);
        let reader = thread::spawn(move || {
            let me = std::fs::read_link("/proc/thread-self").expect("proc");
            tell.send(me).expect("asked");
            pump(pipe, &ended, || is_dead.load(Ordering::SeqCst), |_| true);
        });
        let thread = std::path::Path::new("/proc").join(told.recv().expect("its thread"));
        thread::sleep(Duration::from_millis(100));
        let before = wakes(&thread);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(wakes(&thread), before, "it looked although nothing came");
        // Somebody still holds the other end.
        dead.store(true, Ordering::SeqCst);
        drop(alive);
        reader.join().expect("it ends");
        drop(theirs);
    }
}
