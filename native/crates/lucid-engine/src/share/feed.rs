// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The NDJSON stream of a joined share: the group's thread writes the lines, the front door sends them on.

use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use hyper::body::{Body, Bytes, Frame};
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The reading end, on its way to the front door. It is taken once.
#[derive(Debug, Clone)]
pub struct Feed(Arc<Mutex<Option<UnboundedReceiver<Bytes>>>>);

/// Equal when it is the same stream.
impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Feed {}

/// The writing end.
#[derive(Debug)]
pub(super) struct Lines(UnboundedSender<Bytes>);

impl Lines {
    /// Whether the window has let go of the stream.
    pub(super) fn closed(&self) -> bool {
        self.0.is_closed()
    }
    /// One line of the stream. A window that went takes none.
    pub(super) fn emit(&self, event: &Value) {
        let mut line = event.to_string();
        line.push('\n');
        let _ = self.0.send(line.into());
    }
}

/// A new stream.
pub(super) fn feed() -> (Lines, Feed) {
    let (to, from) = unbounded_channel();
    (Lines(to), Feed(Arc::new(Mutex::new(Some(from)))))
}

impl Feed {
    /// The body of the answer; `None` when it was taken before.
    pub(crate) fn body(&self) -> Option<FeedBody> {
        let from = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        from.map(FeedBody)
    }
}

/// The body of the answer.
#[derive(Debug)]
pub struct FeedBody(UnboundedReceiver<Bytes>);

impl Body for FeedBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let line = self.0.poll_recv(cx);
        line.map(|line| line.map(|bytes| Ok(Frame::data(bytes))))
    }
}
