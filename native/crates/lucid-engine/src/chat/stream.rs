// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A turn as the window reads it: a line of JSON for each event (`ndjsonStream` of `desktop/chat_stream.ts`).
//!
//! What came since the last write goes out in one piece, so a fast answer costs the window few reads. A window that goes
//! leaves the turn alone.

use std::convert::Infallible;
use std::io;
use std::mem;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::task::{Context, Poll};
use std::thread;
use std::time::{Duration, Instant};

use hyper::body::{Body, Bytes, Frame};
use lucid_session::turn_life::{Next, Window, to_json};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Silence after which a line goes out all the same: the window takes 45 s of it for a lost connection.
const IDLE: Duration = Duration::from_secs(15);
/// How often a quiet turn looks whether the window is still there.
const CHECK: Duration = Duration::from_secs(1);
/// The rest after a piece, in which the next one gathers. Without it a fast answer wakes everybody for each word.
const GATHER: Duration = Duration::from_millis(4);
/// From this size on a piece goes out while more events wait.
const PIECE: usize = 64 * 1024;
/// Pieces a slow window may be behind before its events wait in its mailbox.
const PIECES: usize = 4;

/// The body of the answer.
#[derive(Debug)]
pub struct Lines(mpsc::Receiver<Bytes>);

impl Lines {
    /// Only these events.
    pub(super) fn of(events: &[Value]) -> Self {
        let (to, from) = mpsc::channel(1);
        let mut out = Vec::new();
        for event in events {
            put(&mut out, event);
        }
        // There is room for one.
        let _ = to.try_send(Bytes::from(out));
        Self(from)
    }

    /// `head`, and then what `from` gets up to its `None`. A `from` whose senders go without one broke off, and the
    /// window hears that the stream failed. `left` runs when it ends, also because the window went.
    ///
    /// # Errors
    /// The system gives no thread.
    pub(crate) fn follow(
        head: &[Value],
        from: Receiver<Option<Value>>,
        left: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let (to, lines) = mpsc::channel(PIECES);
        let mut out = Vec::new();
        for event in head {
            put(&mut out, event);
        }
        let thread = thread::Builder::new().name("lane window".into());
        thread.spawn(move || {
            relay(&from, &to, out);
            left();
        })?;
        Ok(Self(lines))
    }

    /// `first`, and then what `window` sees until the turn is over.
    ///
    /// # Errors
    /// The system gives no thread.
    pub(super) fn watch(window: Window, first: &[Value]) -> io::Result<Self> {
        let (to, from) = mpsc::channel(PIECES);
        let mut out = Vec::new();
        for event in first {
            put(&mut out, event);
        }
        // Not one of the runtime's: a window watches for hours.
        let thread = thread::Builder::new().name("chat window".into());
        thread.spawn(move || carry(&window, &to, out))?;
        Ok(Self(from))
    }
}

/// Writes the events of `window` to `to` until one of the two is over.
fn carry(window: &Window, to: &mpsc::Sender<Bytes>, mut out: Vec<u8>) {
    let mut sent = Instant::now();
    loop {
        let wait = if out.is_empty() {
            CHECK
        } else {
            Duration::ZERO
        };
        let over = match window.next(wait) {
            Next::Event(event) => {
                put(&mut out, &to_json(&event));
                if out.len() < PIECE {
                    continue;
                }
                false
            }
            Next::Quiet if out.is_empty() => {
                if to.is_closed() {
                    return;
                }
                if sent.elapsed() < IDLE {
                    continue;
                }
                put(&mut out, &json!({ "type": "ping" }));
                false
            }
            Next::Quiet => false,
            // Without a `done` the window attaches again, and gets the whole text at once.
            Next::Over | Next::Behind => true,
        };
        if !out.is_empty() && to.blocking_send(mem::take(&mut out).into()).is_err() {
            return;
        }
        if over {
            return;
        }
        sent = Instant::now();
        thread::sleep(GATHER);
    }
}

/// Writes the events of `from` to `to` until one of the two is over.
fn relay(from: &Receiver<Option<Value>>, to: &mpsc::Sender<Bytes>, mut out: Vec<u8>) {
    let mut sent = Instant::now();
    loop {
        let wait = if out.is_empty() {
            CHECK
        } else {
            Duration::ZERO
        };
        let over = match from.recv_timeout(wait) {
            Ok(Some(event)) => {
                put(&mut out, &event);
                if out.len() < PIECE {
                    continue;
                }
                false
            }
            Ok(None) => true,
            Err(RecvTimeoutError::Timeout) if out.is_empty() => {
                if to.is_closed() {
                    return;
                }
                if sent.elapsed() < IDLE {
                    continue;
                }
                put(&mut out, &json!({ "type": "ping" }));
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => {
                let message = "The chat stream failed.";
                put(&mut out, &json!({ "type": "error", "message": message }));
                put(&mut out, &json!({ "type": "done" }));
                true
            }
        };
        if !out.is_empty() && to.blocking_send(mem::take(&mut out).into()).is_err() {
            return;
        }
        if over {
            return;
        }
        sent = Instant::now();
        thread::sleep(GATHER);
    }
}

fn put(out: &mut Vec<u8>, event: &Value) {
    // A value in memory: neither can fail.
    let _ = serde_json::to_writer(&mut *out, event);
    out.push(b'\n');
}

impl Body for Lines {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let piece = self.0.poll_recv(cx);
        piece.map(|piece| piece.map(|bytes| Ok(Frame::data(bytes))))
    }
}
