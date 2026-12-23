// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Passing requests on.
//!
//! Each request gets its own task (`deliver`) and its own connection to the engine. The reply holds a line to
//! that task; when the reply is dropped, because it was read to its end or because the client left, the task
//! closes the connection. A shared pool of connections would be faster, but the engine closes idle ones, and a
//! request sent into a closing connection can only be given up or sent twice.

use std::error::Error as _;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use http_body_util::{Either, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode, Version, client, server, service};
use hyper_util::rt::{TokioIo, TokioTimer};
use lucid_base::origin_guard::{ReqShape, is_allowed_request};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, oneshot, watch};
use tokio::time::{sleep, timeout};

use crate::engine::EngineState;
use crate::log;
use crate::owners::{Owner, OwnerTable};

/// How long a request whose client left may still take to reach the engine. A client may send a request and
/// leave without waiting for the answer, and that request must arrive as it does without the front door.
const LEAVE_GRACE: Duration = Duration::from_millis(300);
/// Connections past [`Limits::connections`] that still get an answer saying so. Past these they are closed.
const SPARE_CONNECTIONS: usize = 32;
/// The header count the engine's server (Bun) reads as well.
const MAX_HEADERS: usize = 200;

/// The front door's own limits. None of them bounds how long the engine may take or be silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Client connections at once. One more is answered with 503.
    pub connections: usize,
    /// Bytes in a request body, answered with 413 past it. The default is the engine's own limit
    /// (`ENGINE_MAX_BODY` in `dev.ts`). Reply bodies have no limit; neither is ever held in memory whole.
    pub body: u64,
    /// Bytes in the request line and headers, answered with 431 past it. The engine takes 16 KiB.
    pub header_bytes: usize,
    /// How long a connection may take to send its next request head, idle time included. Longer than the
    /// engine's 60 s, so that the front door is never the first to give up.
    pub header_wait: Duration,
    /// How long connecting to the engine may take.
    pub connect_wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 512,
            body: 128 * 1024 * 1024,
            header_bytes: 64 * 1024,
            header_wait: Duration::from_secs(75),
            connect_wait: Duration::from_secs(5),
        }
    }
}

/// The front door for one public port.
#[derive(Debug)]
pub struct FrontDoor {
    public_port: u16,
    engine: watch::Receiver<EngineState>,
    owners: OwnerTable,
    limits: Limits,
}

impl FrontDoor {
    /// `public_port` is the port clients name in `Host` and `Origin`.
    pub fn new(
        public_port: u16,
        engine: watch::Receiver<EngineState>,
        owners: OwnerTable,
        limits: Limits,
    ) -> Self {
        Self {
            public_port,
            engine,
            owners,
            limits,
        }
    }

    /// Serves `listener`. Never returns.
    pub async fn serve(self, listener: TcpListener) {
        let door = Arc::new(self);
        let slots = Arc::new(Semaphore::new(door.limits.connections));
        let spare = Arc::new(Semaphore::new(SPARE_CONNECTIONS));
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(e) => {
                    // Out of file handles, or a client gone before it was accepted. Waiting lets handles free up.
                    log(format_args!("could not accept a connection: {e}"));
                    sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let (slot, admission) = if let Ok(slot) = Arc::clone(&slots).try_acquire_owned() {
                (slot, Admission::Served)
            } else if let Ok(slot) = Arc::clone(&spare).try_acquire_owned() {
                (slot, Admission::Full)
            } else {
                continue;
            };
            let door = Arc::clone(&door);
            tokio::spawn(async move {
                let _slot = slot;
                if let Err(e) = door.connection(stream, admission).await {
                    log(format_args!("could not set up a connection: {e}"));
                }
            });
        }
    }

    async fn connection(&self, stream: TcpStream, admission: Admission) -> io::Result<()> {
        stream.set_nodelay(true)?;
        let serving = server::conn::http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(self.limits.header_wait)
            .max_header_size(self.limits.header_bytes)
            .max_headers(MAX_HEADERS)
            .preserve_header_case(true)
            .auto_date_header(false)
            .serve_connection(
                TokioIo::new(stream),
                service::service_fn(|request| {
                    // `start` runs here and not in the future: hyper drops the future unpolled when the client
                    // has already left, and a complete request must reach the engine all the same.
                    let (method, path) =
                        (request.method().clone(), request.uri().path().to_owned());
                    let started = match admission {
                        Admission::Served => self.start(request),
                        Admission::Full => Err(Refusal::Full),
                    };
                    async move {
                        let result = match started {
                            Ok(exchange) => exchange.reply().await,
                            Err(refusal) => Err(refusal),
                        };
                        Ok::<_, std::convert::Infallible>(result.unwrap_or_else(|refusal| {
                            if refusal.is_logged() {
                                log(format_args!("{method} {path}: {refusal}"));
                            }
                            refusal.response()
                        }))
                    }
                }),
            );
        // An error here is the client's side of the connection: it left, or it does not speak HTTP.
        let _ = serving.await;
        Ok(())
    }

    /// Checks a request and sends it on its way.
    fn start(&self, request: Request<Incoming>) -> Result<Exchange, Refusal> {
        if !is_allowed_request(&shape(&request), self.public_port) {
            return Err(Refusal::Forbidden);
        }
        // Only `/path?query`. A full URL would name a second host beside the one just checked.
        if request.uri().authority().is_some() || !request.uri().path().starts_with('/') {
            return Err(Refusal::Target);
        }
        if request.body().size_hint().lower() > self.limits.body {
            return Err(Refusal::TooLarge(self.limits.body));
        }
        match self.owners.owner_of(request.uri().path()) {
            Owner::Typescript => {}
            Owner::Rust => return Err(Refusal::NotServed),
        }
        let engine = match &*self.engine.borrow() {
            EngineState::Up(engine) => *engine,
            EngineState::Down(reason) => return Err(Refusal::EngineDown(reason.clone())),
        };

        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        let body = Upload {
            body: Limited::new(
                body,
                usize::try_from(self.limits.body).unwrap_or(usize::MAX),
            ),
            sent: Arc::new(Sent::default()),
        };
        let (reply, answer) = oneshot::channel();
        let (line, left) = oneshot::channel();
        tokio::spawn(deliver(
            engine,
            self.limits,
            Request::from_parts(parts, body),
            reply,
            left,
        ));
        Ok(Exchange { answer, line })
    }
}

/// A request on its way. Dropping it, or the reply it gives, closes the connection to the engine.
#[derive(Debug)]
struct Exchange {
    answer: oneshot::Receiver<Result<Response<Incoming>, Refusal>>,
    line: oneshot::Sender<()>,
}

impl Exchange {
    async fn reply(self) -> Result<Response<Reply>, Refusal> {
        let (mut parts, body) = self
            .answer
            .await
            .map_err(|_| Refusal::Broken("the request was given up".to_owned()))??
            .into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        // hyper frames the reply again for this client, which may speak HTTP/1.0.
        parts.headers.remove(header::TRANSFER_ENCODING);
        Ok(Response::from_parts(
            parts,
            Either::Right(Passed {
                body,
                _line: self.line,
            }),
        ))
    }
}

/// Whether a connection came within [`Limits::connections`].
#[derive(Debug, Clone, Copy)]
enum Admission {
    Served,
    Full,
}

/// Why the front door answered a request itself.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    #[error("too many open connections to the LUCID engine")]
    Full,
    #[error("forbidden")]
    Forbidden,
    #[error("the request target must be a path")]
    Target,
    #[error("the request body is larger than {0} bytes")]
    TooLarge(u64),
    #[error("the owner table gives this route to the Rust engine, which does not serve it yet")]
    NotServed,
    #[error("the TypeScript engine is not running: {0}")]
    EngineDown(String),
    #[error("the TypeScript engine cannot be reached: {0}")]
    Unreachable(String),
    #[error(
        "the TypeScript engine did not answer; the request may have reached it and was not sent again: {0}"
    )]
    Broken(String),
    #[error("the client broke off its upload")]
    ClientLeft,
}

impl Refusal {
    /// The engine being down is logged once, by its supervisor. Refused and departed clients can come in any
    /// number.
    fn is_logged(&self) -> bool {
        !matches!(
            self,
            Self::Forbidden | Self::EngineDown(_) | Self::ClientLeft
        )
    }

    fn response(&self) -> Response<Reply> {
        let (status, code) = match self {
            // Word for word what the engine answers.
            Self::Forbidden => {
                return reply(
                    StatusCode::FORBIDDEN,
                    "text/plain;charset=utf-8",
                    "forbidden".to_owned(),
                );
            }
            Self::Full => (StatusCode::SERVICE_UNAVAILABLE, "too_many_connections"),
            Self::Target => (StatusCode::BAD_REQUEST, "bad_target"),
            Self::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"),
            Self::NotServed => (StatusCode::NOT_IMPLEMENTED, "route_not_served"),
            Self::EngineDown(_) => (StatusCode::SERVICE_UNAVAILABLE, "engine_down"),
            Self::Unreachable(_) => (StatusCode::SERVICE_UNAVAILABLE, "engine_unreachable"),
            // Nobody reads this one.
            Self::ClientLeft => (StatusCode::BAD_REQUEST, "upload_broken_off"),
            Self::Broken(_) => (StatusCode::BAD_GATEWAY, "engine_no_answer"),
        };
        // The engine's error shape, with a `code` a program can read.
        let error = serde_json::json!({ "ok": false, "error": self.to_string(), "code": code });
        let mut response = reply(status, "application/json", error.to_string());
        if matches!(self, Self::Full) {
            response
                .headers_mut()
                .insert(header::CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }
}

fn reply(status: StatusCode, content_type: &'static str, body: String) -> Response<Reply> {
    let mut response = Response::new(Either::Left(Full::new(Bytes::from(body))));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

/// What the guard reads of a request.
fn shape<B>(request: &Request<B>) -> ReqShape {
    // Several values for one name are joined, as `Headers.get` does; for Host and Origin that never matches.
    let get = |name: HeaderName| {
        let values: Vec<_> = request
            .headers()
            .get_all(name)
            .iter()
            .map(|v| String::from_utf8_lossy(v.as_bytes()))
            .collect();
        (!values.is_empty()).then(|| values.join(", "))
    };
    ReqShape {
        method: request.method().as_str().to_owned(),
        host: get(header::HOST),
        origin: get(header::ORIGIN),
        content_type: get(header::CONTENT_TYPE),
    }
}

/// Removes the headers that speak about one connection only. `Transfer-Encoding` stays: it says how the body
/// that follows is written, and hyper reads it for that.
fn drop_connection_headers(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|name| name.trim().parse().ok())
        .filter(|name| name != header::TRANSFER_ENCODING && name != header::CONTENT_LENGTH)
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "te",
        "upgrade",
        // Answered by the front door when it reads the body.
        "expect",
    ] {
        headers.remove(name);
    }
}

/// Brings one request to the engine and its reply back. `left` resolves when nobody waits for the reply or reads
/// it any more; the connection is then closed, after the request itself has gone out.
async fn deliver(
    engine: SocketAddr,
    limits: Limits,
    request: Request<Upload>,
    reply: oneshot::Sender<Result<Response<Incoming>, Refusal>>,
    left: oneshot::Receiver<()>,
) {
    let sent = Arc::clone(&request.body().sent);
    let exchange = async {
        let stream = match timeout(limits.connect_wait, TcpStream::connect(engine)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => return drop(reply.send(Err(Refusal::Unreachable(e.to_string())))),
            Err(_) => {
                let late = format!(
                    "no connection within {} s",
                    limits.connect_wait.as_secs_f32()
                );
                return drop(reply.send(Err(Refusal::Unreachable(late))));
            }
        };
        // Only a delay is lost without it.
        let _ = stream.set_nodelay(true);
        let wire = TokioIo::new(Wire {
            stream,
            sent: Arc::clone(&request.body().sent),
        });
        let handshake = client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .handshake(wire);
        let (mut sender, connection) = match handshake.await {
            Ok(both) => both,
            Err(e) => return drop(reply.send(Err(Refusal::Unreachable(e.to_string())))),
        };
        let ask = async move {
            let answer = sender.send_request(request).await;
            // The receiver is gone when the client is; `left` says so as well.
            let _ = reply.send(answer.map_err(|e| broken(&e, limits.body)));
        };
        // The connection runs until the reply has been read to its end. Its errors reach the reply's body.
        let _ = tokio::join!(ask, connection);
    };
    tokio::select! {
        () = exchange => {}
        () = async {
            let _ = left.await;
            let _ = timeout(LEAVE_GRACE, sent.whole.notified()).await;
        } => {}
    }
}

fn broken(e: &hyper::Error, limit: u64) -> Refusal {
    let mut cause = e.source();
    while let Some(c) = cause {
        if c.is::<LengthLimitError>() {
            return Refusal::TooLarge(limit);
        }
        cause = c.source();
    }
    if e.is_user() {
        // Its own error is the only other one an upload can end with.
        return Refusal::ClientLeft;
    }
    Refusal::Broken(e.to_string())
}

/// Whether a request has gone out whole.
#[derive(Debug, Default)]
struct Sent {
    body_ended: AtomicBool,
    whole: Notify,
}

/// A request body on its way to the engine.
#[derive(Debug)]
struct Upload {
    body: Limited<Incoming>,
    sent: Arc<Sent>,
}

impl Upload {
    fn note_end(&self) {
        if self.body.is_end_stream() {
            self.sent.body_ended.store(true, Ordering::Release);
        }
    }
}

type AnyError = Box<dyn std::error::Error + Send + Sync>;

impl Body for Upload {
    type Data = Bytes;
    type Error = AnyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, AnyError>>> {
        let frame = ready!(Pin::new(&mut self.body).poll_frame(cx));
        if frame.is_none() {
            self.sent.body_ended.store(true, Ordering::Release);
        }
        self.note_end();
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        // Asked before the first byte goes out, so a request without a body is noted here.
        self.note_end();
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// The connection to the engine. It notes when the request has gone out whole.
#[derive(Debug)]
struct Wire {
    stream: TcpStream,
    sent: Arc<Sent>,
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
        if self.sent.body_ended.load(Ordering::Acquire) {
            self.sent.whole.notify_one();
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The body of a reply: the front door's own, or the engine's.
type Reply = Either<Full<Bytes>, Passed>;

/// The engine's reply body, piece by piece as it arrives. Dropping it closes the connection to the engine.
#[derive(Debug)]
struct Passed {
    body: Incoming,
    _line: oneshot::Sender<()>,
}

impl Body for Passed {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<hyper::Result<Frame<Bytes>>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}
