// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Connections to the engine, and the ones kept for the next request.
//!
//! A connection is asked once who is at its other end, before the first request on it. After a request it is kept when
//! the request has gone out whole and the reply was read to its end; any other one is closed. The engine closes none that
//! rests (`idleTimeout: 0` on a socket file, `desktop/dev.ts`), and one that has closed all the same gives a request back
//! that it has not begun to send.

use std::fmt;
use std::io;
use std::pin::{Pin, pin};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use http_body_util::{Either, Full};
use hyper::body::{Bytes, Incoming};
use hyper::client::conn::TrySendError;
use hyper::client::conn::http1::{self, SendRequest};
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::HealthVerdict;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::timeout;

use crate::health::{self, Identity};
use crate::link::Stream;
use crate::proxy::{Sent, Upload};

/// Connections at rest (`FILES_BESIDE` in [`crate::proxy`] counts them).
const KEPT: usize = 16;

/// The front door's question has no body.
type Out = Either<Full<Bytes>, Upload>;
type Moving = Pin<Box<http1::Connection<TokioIo<Wire>, Out>>>;

/// One connection to the engine. It moves only while somebody waits for something on it.
pub(crate) struct Line {
    who: Option<Arc<Identity>>,
    sender: SendRequest<Out>,
    /// `None` once it has ended.
    connection: Option<Moving>,
    /// The request on it.
    now: Arc<Mutex<Option<Arc<Sent>>>>,
}

impl fmt::Debug for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Line").finish_non_exhaustive()
    }
}

/// Waits for `what` while the connection moves.
async fn during<T>(connection: &mut Option<Moving>, what: impl Future<Output = T>) -> T {
    let mut what = pin!(what);
    if let Some(moving) = connection {
        tokio::select! {
            done = &mut what => return done,
            // Its errors reach whoever waits.
            _ = moving => {}
        }
        *connection = None;
    }
    what.await
}

impl Line {
    /// One that nothing has been sent on.
    pub(crate) async fn new(stream: Stream, who: Option<Arc<Identity>>) -> hyper::Result<Self> {
        let now = Arc::default();
        let wire = TokioIo::new(Wire {
            stream,
            now: Arc::clone(&now),
        });
        let (sender, connection) = http1::Builder::new()
            .preserve_header_case(true)
            .handshake(wire)
            .await?;
        Ok(Self {
            who,
            sender,
            connection: Some(Box::pin(connection)),
            now,
        })
    }

    /// Asks who is at the other end. `None` when the connection ends without an answer.
    pub(crate) async fn verdict(&mut self) -> Option<HealthVerdict> {
        let Some(who) = &self.who else {
            return Some(HealthVerdict::Ours);
        };
        let asked = async {
            let verdict =
                health::verdict(&mut self.sender, Either::Left(Full::default()), who).await;
            self.sender.ready().await.ok()?;
            verdict
        };
        during(&mut self.connection, asked).await
    }

    /// Sends a request and waits for the head of the reply. The error holds the request when nothing of it has gone out.
    pub(crate) async fn send(
        &mut self,
        request: Request<Out>,
        sent: &Arc<Sent>,
    ) -> Result<Response<Incoming>, Box<TrySendError<Request<Out>>>> {
        *self.now.lock().expect("lock poisoned") = Some(Arc::clone(sent));
        sent.begun.store(true, Ordering::Release);
        let sending = self.sender.try_send_request(request);
        during(&mut self.connection, sending)
            .await
            .map_err(Box::new)
    }

    /// Moves the connection until it ends.
    pub(crate) async fn drive(&mut self) {
        if let Some(moving) = &mut self.connection {
            // Its errors reach the reply's body.
            let _ = moving.await;
            self.connection = None;
        }
    }
}

/// The connections at rest.
#[derive(Debug, Default)]
pub(crate) struct Kept(Mutex<Vec<Line>>);

impl Kept {
    /// One that leads to the engine `who`.
    pub(crate) fn take(&self, who: &Arc<Identity>) -> Option<Line> {
        let mut lines = self.0.lock().expect("lock poisoned");
        // The others lead to an engine that has ended.
        lines.retain(|line| line.who.as_ref().is_some_and(|w| Arc::ptr_eq(w, who)));
        lines.pop()
    }

    /// Keeps a connection whose request and reply are through, if it takes another one.
    pub(crate) async fn keep(&self, mut line: Line) {
        /// The end of the reply was read already.
        const MOMENT: Duration = Duration::from_millis(100);
        // One to an engine that somebody else started may be closed by it at any moment.
        if line.who.is_none() {
            return;
        }
        let free = timeout(MOMENT, line.sender.ready());
        let free = during(&mut line.connection, free).await;
        if !matches!(free, Ok(Ok(()))) || line.connection.is_none() {
            return;
        }
        *line.now.lock().expect("lock poisoned") = None;
        let mut lines = self.0.lock().expect("lock poisoned");
        if lines.len() < KEPT {
            lines.push(line);
        }
    }
}

/// The bytes of the connection. It notes when a request has gone out whole.
struct Wire {
    stream: Stream,
    now: Arc<Mutex<Option<Arc<Sent>>>>,
}

impl AsyncRead for Wire {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Wire {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(Pin::new(&mut self.stream).poll_flush(cx))?;
        // hyper flushes the socket once its own buffer is empty.
        if let Some(sent) = &*self.now.lock().expect("lock poisoned")
            && sent.begun.load(Ordering::Acquire)
            && sent.body_read.load(Ordering::Acquire)
        {
            sent.whole.send_replace(true);
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
