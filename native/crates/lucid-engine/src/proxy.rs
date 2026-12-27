// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Passing requests on.
//!
//! Each request gets its own task (`Delivery`) and has a connection to the engine to itself, a kept one or a new one
//! (`line.rs`). The reply holds a line to that task: read to its end, the connection is kept for the next request;
//! when the client leaves before, the task closes it. No request is sent twice.

use std::error::Error as _;
use std::io;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use http_body_util::{BodyExt as _, Either, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode, Version, server, service};
use hyper_util::rt::{TokioIo, TokioTimer};
use lucid_base::origin_guard::{ReqShape, is_allowed_request};
use lucid_base::port_guard::HealthVerdict;
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf, Ready};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Sleep, sleep, timeout};

use crate::engine::{Engine, EngineState, NOT_IT};
use crate::line::{Kept, Line};
use crate::link::{self, Stream};
use crate::log;
use crate::owners::{Group, Owner, OwnerTable, engine_path};
use crate::proof::CHALLENGE_HEADER;
use crate::reports::{self, Asked, Change, Plan, Reports};

/// How long a request whose client has left may still take to reach the engine whole. A client may send a request and
/// leave without waiting for the answer.
const LATE_WAIT: Duration = Duration::from_secs(30);
/// Such requests at one time.
const LATE_REQUESTS: usize = 64;
/// Connections past [`Limits::connections`] that still get an answer saying so.
const SPARE_CONNECTIONS: usize = 32;
/// How long the supervisor may take to see that the engine has ended, once a connection has failed. A system closes the
/// files of a process a moment before it reports the end.
const END_WAIT: Duration = Duration::from_secs(2);
/// After this time a request without an answer is worth a line in the log.
const LONG_WAIT: Duration = Duration::from_secs(30);
/// The header count the engine's server (Bun) reads as well.
const MAX_HEADERS: usize = 200;
/// The longest part of a path that goes into the log.
const LOGGED_PATH: usize = 200;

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
    /// How long a new connection may take for its first request head.
    pub first_head_wait: Duration,
    /// How long connecting to the engine may take.
    pub connect_wait: Duration,
    /// How long the engine may take to answer the front door's question at the start of a connection. After it the
    /// request is answered with 503 and nothing of it has gone out. The answer to the request itself has no limit.
    pub proof_wait: Duration,
    /// How long a request body may bring nothing before the request is ended with 408.
    pub body_wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 512,
            body: 128 * 1024 * 1024,
            header_bytes: 64 * 1024,
            header_wait: Duration::from_secs(75),
            first_head_wait: Duration::from_secs(10),
            connect_wait: Duration::from_secs(5),
            // A healthy engine paused for 3.7 s at most (a session of 400 MB on a machine with three times more to do
            // than it has processors).
            proof_wait: Duration::from_secs(30),
            body_wait: Duration::from_secs(180),
        }
    }
}

impl Limits {
    /// The default limits, with no more connections than a program that may open `files` files can serve.
    #[must_use]
    pub fn for_files(files: u64) -> Self {
        let default = Self::default();
        // Every connection has a second one to the engine.
        let fit = files.saturating_sub(FILES_BESIDE) / 2;
        Self {
            connections: usize::try_from(fit).map_or(default.connections, |n| {
                n.saturating_sub(SPARE_CONNECTIONS)
                    .clamp(1, default.connections)
            }),
            ..default
        }
    }

    /// How many files a program needs that serves this many connections.
    pub fn files(&self) -> u64 {
        let connections = u64::try_from(self.connections + SPARE_CONNECTIONS);
        connections.map_or(u64::MAX, |n| {
            n.saturating_mul(2).saturating_add(FILES_BESIDE)
        })
    }
}

/// Files for everything but open requests: the engine's pipes, the runtime, the data folder, connections at rest.
const FILES_BESIDE: u64 = 80;

/// The front door for one public port.
#[derive(Debug)]
pub struct FrontDoor {
    public_port: u16,
    engine: watch::Receiver<EngineState>,
    owners: OwnerTable,
    limits: Limits,
    late: Arc<Semaphore>,
    kept: Arc<Kept>,
    /// The group `reports`, for when the table gives it to this program.
    reports: Option<Arc<Reports>>,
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
            late: Arc::new(Semaphore::new(LATE_REQUESTS)),
            kept: Arc::default(),
            reports: None,
        }
    }

    /// Answers the routes of the group `reports` that [`Reports`] serves when the table gives the group to this
    /// program, and passes the rest of the group on. Without it the group is answered with 501.
    #[must_use]
    pub fn with_reports(mut self, reports: Arc<Reports>) -> Self {
        self.reports = Some(reports);
        self
    }

    /// Serves `listener`. Never returns.
    pub async fn serve(self, listener: TcpListener) {
        let door = Arc::new(self);
        let slots = Arc::new(Semaphore::new(door.limits.connections));
        let spare = Arc::new(Semaphore::new(SPARE_CONNECTIONS));
        let mut trouble = None;
        loop {
            let stream = match listener.accept().await {
                Ok((stream, _)) => stream,
                Err(e) => {
                    // Said once until it changes. Waiting lets files be closed when there are none left.
                    if trouble.replace(e.kind()) != Some(e.kind()) {
                        log(format_args!("could not accept a connection: {e}"));
                    }
                    sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            trouble = None;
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
                door.connection(stream, admission).await;
            });
        }
    }

    async fn connection(&self, stream: TcpStream, admission: Admission) {
        // Only a delay is lost without it.
        let _ = stream.set_nodelay(true);
        let stream = Arc::new(stream);
        let talk = Talk::default();
        let serving = server::conn::http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(self.limits.header_wait)
            .max_header_size(self.limits.header_bytes)
            .max_headers(MAX_HEADERS)
            .preserve_header_case(true)
            .auto_date_header(false)
            .serve_connection(
                TokioIo::new(ClientSide(Arc::clone(&stream))),
                service::service_fn(|request| {
                    // `start` runs here and not in the future: hyper drops the future unpolled when the client
                    // has already left, and a complete request must reach the engine all the same.
                    talk.begun.store(true, Ordering::Release);
                    let label = label(&request);
                    let started = match admission {
                        Admission::Served => self.start(request, &label, &talk),
                        Admission::Full => Err(Refusal::Full),
                    };
                    async move {
                        let result = match started {
                            Ok(Started::Passed(exchange)) => exchange.reply().await,
                            Ok(Started::Own(own)) => own.await.unwrap_or_else(|e| {
                                Err(Refusal::Broken(format!("the answer was not made: {e}")))
                            }),
                            Err(refusal) => Err(refusal),
                        };
                        Ok::<_, std::convert::Infallible>(result.unwrap_or_else(|refusal| {
                            refusal.log(&label);
                            refusal.response()
                        }))
                    }
                }),
            );
        tokio::select! {
            // An error here is the client's side of the connection: it left, or it does not speak HTTP.
            _ = serving => {}
            () = client_left(&stream, &talk) => {}
            () = nothing_asked(self.limits.first_head_wait, &talk) => {}
        }
    }

    /// Checks a request and sends it on its way, or starts this program's own answer.
    fn start(
        &self,
        request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        if !is_allowed_request(&shape(&request), self.public_port) {
            return Err(Refusal::Forbidden);
        }
        // Only `/path?query`. A full URL would name a second host beside the one just checked, and CONNECT asks for
        // a tunnel.
        if request.uri().authority().is_some()
            || !request.uri().path().starts_with('/')
            || request.method() == Method::CONNECT
        {
            return Err(Refusal::Target);
        }
        if request.body().size_hint().lower() > self.limits.body {
            return Err(Refusal::TooLarge(self.limits.body));
        }
        let target = request.uri().path_and_query().map_or("/", |t| t.as_str());
        let path = engine_path(target).ok_or(Refusal::Target)?;
        // Between the two engines only, however many slashes are in front.
        let first = path.trim_start_matches('/').split('/').next();
        if first == Some("internal") {
            return Err(Refusal::Forbidden);
        }
        let group = self.owners.group_of(request.method().as_str(), &path);
        if group.map(Group::owner) == Some(Owner::Rust) {
            let reports = self
                .reports
                .as_ref()
                .filter(|_| group.is_some_and(|g| g.name() == "reports"));
            let Some(reports) = reports else {
                return Err(Refusal::NotServed);
            };
            match reports.plan(asked(&request, &path)) {
                Plan::Answer(read) => {
                    let reports = Arc::clone(reports);
                    return Ok(Started::Own(tokio::spawn(async move {
                        let answer = tokio::task::spawn_blocking(move || reports.answer(read));
                        answer
                            .await
                            .map(data_reply)
                            .map_err(|e| Refusal::Broken(format!("the answer was not made: {e}")))
                    })));
                }
                Plan::Change(change) if small(&request) => {
                    return Ok(Started::Own(self.change(
                        Arc::clone(reports),
                        change,
                        request,
                        label,
                        talk,
                    )));
                }
                // A body that is large or of unknown length goes on unread.
                Plan::Pass | Plan::Change(_) => {}
            }
        }
        let sent = Arc::new(Sent::new(request.body()));
        *talk.request.lock().expect("lock poisoned") = Some(Arc::clone(&sent));
        let (parts, body) = request.into_parts();
        let body = Limited::new(
            body,
            usize::try_from(self.limits.body).unwrap_or(usize::MAX),
        );
        self.way(label)
            .send(parts, Either::Left(body), sent)
            .map(Started::Passed)
    }

    /// What sending a request on to the engine needs besides the request.
    fn way(&self, label: &Arc<str>) -> Way {
        Way {
            engine: self.engine.clone(),
            limits: self.limits,
            label: Arc::clone(label),
            late: Arc::clone(&self.late),
            kept: Arc::clone(&self.kept),
        }
    }

    /// Reads the body of a brief's archive, restore or delete and answers it, or sends it on to the engine with the
    /// body as read when it does not name a brief.
    fn change(
        &self,
        reports: Arc<Reports>,
        change: Change,
        request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Own {
        let sent = Arc::new(Sent::new(request.body()));
        *talk.request.lock().expect("lock poisoned") = Some(Arc::clone(&sent));
        let way = self.way(label);
        let (parts, body) = request.into_parts();
        tokio::spawn(async move {
            let limit = usize::try_from(reports::CHANGE_MAX).unwrap_or(usize::MAX);
            let read = timeout(way.limits.body_wait, Limited::new(body, limit).collect());
            let body = read
                .await
                .map_err(|_| Refusal::Stalled)?
                .map_err(|_| Refusal::ClientLeft)?
                .to_bytes();
            sent.body_read.store(true, Ordering::Release);
            let held = body.clone();
            let answer = tokio::task::spawn_blocking(move || reports.change(change, &held))
                .await
                .map_err(|e| Refusal::Broken(format!("the answer was not made: {e}")))?;
            if let Some(answer) = answer {
                return Ok(data_reply(answer));
            }
            way.send(parts, Either::Right(Full::new(body)), sent)?
                .reply()
                .await
        })
    }
}

/// What became of a request: it is on its way to the engine, or this program makes the answer.
enum Started {
    Passed(Exchange),
    Own(Own),
}

type Own = JoinHandle<Result<Response<Reply>, Refusal>>;

/// What sending a request on to the engine needs besides the request.
struct Way {
    engine: watch::Receiver<EngineState>,
    limits: Limits,
    label: Arc<str>,
    late: Arc<Semaphore>,
    kept: Arc<Kept>,
}

impl Way {
    /// Sends the request on its way to the engine, when it is up.
    fn send(
        self,
        mut parts: hyper::http::request::Parts,
        body: UploadBody,
        sent: Arc<Sent>,
    ) -> Result<Exchange, Refusal> {
        let mut state = self.engine;
        let engine = match &*state.borrow_and_update() {
            EngineState::Up(engine) => engine.clone(),
            EngineState::Down(reason) => return Err(Refusal::EngineDown(reason.clone())),
        };
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        let body = Upload {
            body,
            wait: self.limits.body_wait,
            pause: None,
            sent,
        };
        let (reply, answer) = oneshot::channel();
        let (line, left) = oneshot::channel();
        let delivery = Delivery {
            engine,
            state,
            connect_wait: self.limits.connect_wait,
            proof_wait: self.limits.proof_wait,
            body_limit: self.limits.body,
            label: self.label,
            late: self.late,
            kept: self.kept,
        };
        tokio::spawn(delivery.run(Request::from_parts(parts, body), reply, left));
        Ok(Exchange { answer, line })
    }
}

/// The parts of a request that decide what the group `reports` does with it.
fn asked<'a, B>(request: &'a Request<B>, path: &'a str) -> Asked<'a> {
    Asked {
        method: request.method().as_str(),
        path,
        query: request.uri().query(),
        token: request
            .headers()
            .get("x-lucid-token")
            .and_then(|v| v.to_str().ok()),
    }
}

/// A body whose length is told and small enough to read here.
fn small<B: Body>(request: &Request<B>) -> bool {
    request
        .body()
        .size_hint()
        .exact()
        .is_some_and(|n| n <= reports::CHANGE_MAX)
}

/// An answer of this program, with the headers of the engine's `json()`.
fn data_reply(body: Bytes) -> Response<Reply> {
    let mut response = Response::new(Either::Left(Full::new(body)));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A request on its way. Dropping it, or the reply it gives before its end, closes the connection to the engine.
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
        Ok(Response::from_parts(
            parts,
            Either::Right(Passed {
                body,
                line: Some(self.line),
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
    #[error("the upload stood still for too long")]
    Stalled,
}

impl Refusal {
    /// The engine being down is logged once, by its supervisor. Refused and departed clients can come in any
    /// number.
    fn log(&self, label: &str) {
        if !matches!(
            self,
            Self::Forbidden | Self::EngineDown(_) | Self::ClientLeft
        ) {
            log(format_args!("{label}: {self}"));
        }
    }

    fn response(&self) -> Response<Reply> {
        let (status, code) = match self {
            // Word for word what the engine answers.
            Self::Forbidden => {
                let text = "forbidden".to_owned();
                return closing(reply(
                    StatusCode::FORBIDDEN,
                    "text/plain;charset=utf-8",
                    text,
                ));
            }
            Self::Full => (StatusCode::SERVICE_UNAVAILABLE, "too_many_connections"),
            Self::Target => (StatusCode::BAD_REQUEST, "bad_target"),
            Self::TooLarge(_) => (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"),
            Self::NotServed => (StatusCode::NOT_IMPLEMENTED, "route_not_served"),
            Self::EngineDown(_) => (StatusCode::SERVICE_UNAVAILABLE, "engine_down"),
            Self::Unreachable(_) => (StatusCode::SERVICE_UNAVAILABLE, "engine_unreachable"),
            // Nobody reads this one.
            Self::ClientLeft => (StatusCode::BAD_REQUEST, "upload_broken_off"),
            Self::Stalled => (StatusCode::REQUEST_TIMEOUT, "upload_stalled"),
            Self::Broken(_) => (StatusCode::BAD_GATEWAY, "engine_no_answer"),
        };
        // The engine's error shape, with a `code` a program can read.
        let error = serde_json::json!({ "ok": false, "error": self.to_string(), "code": code });
        let response = reply(status, "application/json", error.to_string());
        if matches!(self, Self::Full | Self::Target | Self::Stalled) {
            closing(response)
        } else {
            response
        }
    }
}

/// The last answer on its connection.
fn closing(mut response: Response<Reply>) -> Response<Reply> {
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("close"));
    response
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

/// Removes the headers that speak about one connection only. `Transfer-Encoding` stays: it says how the body that
/// follows is written, and hyper reads it for that. Other headers that `Connection` names stay as well: what the guard
/// has read is what the engine gets.
fn drop_connection_headers(headers: &mut HeaderMap) {
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "te",
        "upgrade",
        // Answered by the front door when it reads the body.
        "expect",
        // The front door's own question to the engine.
        CHALLENGE_HEADER,
    ] {
        headers.remove(name);
    }
}

/// Method and path for the log, without the query and at a sensible length.
fn label<B>(request: &Request<B>) -> Arc<str> {
    let path = request.uri().path();
    let end = path.floor_char_boundary(LOGGED_PATH);
    let more = if end < path.len() { "..." } else { "" };
    format!("{} {}{more}", request.method(), &path[..end]).into()
}

/// What the watchers of a client's connection know about its requests.
#[derive(Debug, Default)]
struct Talk {
    begun: AtomicBool,
    /// The latest one that was passed on.
    request: Mutex<Option<Arc<Sent>>>,
}

/// Resolves when a connection has brought no request within `wait`.
async fn nothing_asked(wait: Duration, talk: &Talk) {
    sleep(wait).await;
    if talk.begun.load(Ordering::Acquire) {
        std::future::pending::<()>().await;
    }
}

/// Resolves when the client has closed its side and its request has been read to the end. hyper sees that itself unless
/// the client has sent more than the one request; it then holds the rest and does not look any further. A client that
/// closes only its sending half counts as gone, for hyper and for the engine as well.
async fn client_left(stream: &TcpStream, talk: &Talk) {
    loop {
        match stream.peek(&mut [0]).await {
            // Unread bytes. The end may lie behind them.
            Ok(n) if n > 0 => {
                let ready = stream.ready(Interest::READABLE).await;
                if ready.is_ok_and(Ready::is_read_closed) {
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
            _ => break,
        }
    }
    let read = || {
        let request = talk.request.lock().expect("lock poisoned");
        request
            .as_ref()
            .is_some_and(|r| r.body_read.load(Ordering::Acquire))
    };
    while !read() {
        sleep(Duration::from_millis(20)).await;
    }
}

/// The client's connection, shared with the one who watches for its end.
#[derive(Debug)]
struct ClientSide(Arc<TcpStream>);

impl ClientSide {
    fn poll_send(
        &self,
        cx: &mut Context<'_>,
        send: impl Fn(&TcpStream) -> io::Result<usize>,
    ) -> Poll<io::Result<usize>> {
        loop {
            ready!(self.0.poll_write_ready(cx))?;
            match send(&self.0) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                done => return Poll::Ready(done),
            }
        }
    }
}

impl AsyncRead for ClientSide {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            ready!(self.0.poll_read_ready(cx))?;
            match self.0.try_read_buf(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                done => return Poll::Ready(done.map(drop)),
            }
        }
    }
}

impl AsyncWrite for ClientSide {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll_send(cx, |s| s.try_write(buf))
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.poll_send(cx, |s| s.try_write_vectored(bufs))
    }

    fn is_write_vectored(&self) -> bool {
        true
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    /// The connection is closed when it is dropped, which follows at once.
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

type Answer = Result<Response<Incoming>, Refusal>;

/// Bringing one request to the engine and its reply back.
struct Delivery {
    engine: Engine,
    /// What the supervisor says next about the engine.
    state: watch::Receiver<EngineState>,
    connect_wait: Duration,
    proof_wait: Duration,
    body_limit: u64,
    label: Arc<str>,
    late: Arc<Semaphore>,
    kept: Arc<Kept>,
}

impl Delivery {
    /// `left` resolves when nobody waits for the reply or reads it any more, with a word when it was read to its end. The
    /// connection is then kept for another request or, once the request itself has gone out, closed.
    async fn run(
        self,
        request: Request<Upload>,
        reply: oneshot::Sender<Answer>,
        mut left: oneshot::Receiver<()>,
    ) {
        let sent = Arc::clone(&request.body().sent);
        let mut asked = pin!(self.ask(request));
        let mut line = None;
        let mut read = false;
        tokio::select! {
            answer = &mut asked => {
                let answer = answer.map(|(on, response)| {
                    line = Some(on);
                    response
                });
                // The receiver is gone when the client is. What went wrong is then told to the log only.
                if let Err(Err(refusal)) = reply.send(answer) {
                    refusal.log(&self.label);
                }
                let Some(line) = &mut line else {
                    return;
                };
                tokio::select! {
                    // The reply has been read to its end, or its body says why not.
                    () = line.drive() => return,
                    end = &mut left => read = end.is_ok(),
                }
            }
            _ = &mut left => {}
        }
        let mut whole = sent.whole.subscribe();
        if !*whole.borrow_and_update() {
            // An upload that broke off ends the exchange by itself.
            let rest = async {
                let whole = whole.wait_for(|w| *w);
                if let Some(line) = &mut line {
                    tokio::select! {
                        () = line.drive() => false,
                        _ = whole => true,
                    }
                } else {
                    tokio::select! {
                        answer = &mut asked => {
                            if let Err(refusal) = answer {
                                refusal.log(&self.label);
                            }
                            false
                        }
                        _ = whole => true,
                    }
                }
            };
            let went_out = match self.late.try_acquire() {
                Ok(_place) => timeout(LATE_WAIT, rest).await.ok(),
                Err(_) => None,
            };
            if went_out.is_none() {
                log(format_args!(
                    "{}: given up, the client has left and the engine did not take the request",
                    self.label
                ));
            }
            read &= went_out == Some(true);
        }
        if let Some(line) = line.filter(|_| read) {
            self.kept.keep(line).await;
        }
    }

    /// Sends the request once and gives the head of the reply, with the connection it came on. That may take as long as it
    /// needs: the engine can be busy with this very request and answer nobody else meanwhile.
    async fn ask(&self, request: Request<Upload>) -> Result<(Line, Response<Incoming>), Refusal> {
        let sent = Arc::clone(&request.body().sent);
        let mut request = request.map(Either::Right);
        let who = self.engine.identity();
        let mut kept = who.and_then(|who| self.kept.take(&who));
        let mut long = pin!(sleep(LONG_WAIT));
        let mut told = false;
        loop {
            let again = kept.is_some();
            let mut line = match kept.take() {
                Some(_) if !self.engine.runs().await => return Err(self.just_ended().await),
                Some(line) => line,
                None => self.open().await?,
            };
            let got = {
                let mut sending = pin!(line.send(request, &sent));
                tokio::select! {
                    got = &mut sending => got,
                    () = &mut long, if !told => {
                        told = true;
                        log(format_args!(
                            "{}: no answer for {} s, still waiting",
                            self.label,
                            LONG_WAIT.as_secs()
                        ));
                        sending.await
                    }
                }
            };
            let mut error = match got {
                Ok(response) => return Ok((line, response)),
                Err(error) => error,
            };
            match error.take_message() {
                // The engine had closed it before, and nothing of the request has gone out. A new one says more.
                Some(back) if again => {
                    sent.begun.store(false, Ordering::Release);
                    sent.whole.send_replace(false);
                    request = back;
                }
                _ => return Err(broken(&error.into_error(), self.body_limit)),
            }
        }
    }

    /// A new connection to the engine that has shown who it is.
    async fn open(&self) -> Result<Line, Refusal> {
        let stream = self.connect().await?;
        let line = Line::new(stream, self.engine.identity()).await;
        let mut line = line.map_err(|e| Refusal::Unreachable(e.to_string()))?;
        // The first thing on every connection, and nothing of a request before it.
        let Ok(said) = timeout(self.proof_wait, line.verdict()).await else {
            let wait = self.proof_wait.as_secs_f32();
            let why = format!("it did not say who it is within {wait} s");
            return Err(Refusal::Unreachable(why));
        };
        match said {
            Some(HealthVerdict::Ours) => Ok(line),
            Some(_) => Err(Refusal::EngineDown(NOT_IT.to_owned())),
            None => Err(self.just_ended().await),
        }
    }

    /// A connection that leads to the engine's process.
    async fn connect(&self) -> Result<Stream, Refusal> {
        let connecting = async {
            loop {
                match link::connect(&self.engine.place).await {
                    // An engine that has ended, which its supervisor says in a moment, or on macOS one whose queue is
                    // full.
                    Err(e)
                        if e.kind() == io::ErrorKind::ConnectionRefused
                            && self.engine.is_supervised() =>
                    {
                        sleep(Duration::from_millis(10)).await;
                    }
                    done => return done,
                }
            }
        };
        let connected = tokio::select! {
            connected = timeout(self.connect_wait, connecting) => connected,
            Some(ended) = self.next_state() => return Err(ended),
        };
        let (stream, listener) = match connected {
            Err(_) => {
                let wait = self.connect_wait.as_secs_f32();
                let why = format!("no connection within {wait} s");
                return Err(Refusal::Unreachable(why));
            }
            Ok(Err(e)) => {
                let ended = self.end_of_engine().await;
                return Err(ended.unwrap_or_else(|| Refusal::Unreachable(e.to_string())));
            }
            Ok(Ok(both)) => both,
        };
        if !self.engine.runs().await {
            return Err(self.just_ended().await);
        }
        if !self.engine.is(listener) {
            return Err(Refusal::EngineDown(NOT_IT.to_owned()));
        }
        Ok(stream)
    }

    /// What the supervisor says when the engine has just ended. `None` when it says nothing.
    async fn end_of_engine(&self) -> Option<Refusal> {
        timeout(END_WAIT, self.next_state()).await.ok()?
    }

    async fn just_ended(&self) -> Refusal {
        let ended = self.end_of_engine().await;
        ended.unwrap_or_else(|| Refusal::EngineDown("it has just ended".to_owned()))
    }

    /// What the supervisor says next about the engine, which is its end. `None` when it cannot say any more, or there is
    /// none.
    async fn next_state(&self) -> Option<Refusal> {
        if !self.engine.is_supervised() {
            return None;
        }
        let mut state = self.state.clone();
        state.changed().await.ok()?;
        let reason = match &*state.borrow() {
            EngineState::Down(reason) => reason.clone(),
            EngineState::Up(_) => "it has just ended".to_owned(),
        };
        Some(Refusal::EngineDown(reason))
    }
}

fn broken(e: &hyper::Error, limit: u64) -> Refusal {
    let mut cause = e.source();
    while let Some(c) = cause {
        if c.is::<LengthLimitError>() {
            return Refusal::TooLarge(limit);
        }
        if c.is::<Stalled>() {
            return Refusal::Stalled;
        }
        cause = c.source();
    }
    if e.is_user() {
        // The client's own error is the only other one an upload can end with.
        return Refusal::ClientLeft;
    }
    Refusal::Broken(e.to_string())
}

/// How far a request has come.
#[derive(Debug)]
pub(crate) struct Sent {
    /// It is its turn on the connection.
    pub(crate) begun: AtomicBool,
    /// Its body has been read from the client to the end.
    pub(crate) body_read: AtomicBool,
    /// It has gone out whole.
    pub(crate) whole: watch::Sender<bool>,
}

impl Sent {
    /// For a request with `body`, which has been read when it is empty.
    fn new(body: &impl Body) -> Self {
        Self {
            begun: AtomicBool::new(false),
            body_read: AtomicBool::new(body.is_end_stream()),
            whole: watch::Sender::new(false),
        }
    }
}

/// A request body on its way to the engine.
#[derive(Debug)]
pub(crate) struct Upload {
    body: UploadBody,
    /// [`Limits::body_wait`], and its clock while the client owes the next piece.
    wait: Duration,
    pause: Option<Pin<Box<Sleep>>>,
    sent: Arc<Sent>,
}

/// The client's body as it comes, or one read whole before.
type UploadBody = Either<Limited<Incoming>, Full<Bytes>>;

/// A body brought nothing for [`Limits::body_wait`].
#[derive(Debug, thiserror::Error)]
#[error("the upload stood still")]
struct Stalled;

impl Upload {
    fn note_end(&self) {
        if self.body.is_end_stream() {
            self.sent.body_read.store(true, Ordering::Release);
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
        let Poll::Ready(frame) = Pin::new(&mut self.body).poll_frame(cx) else {
            let wait = self.wait;
            let pause = self.pause.get_or_insert_with(|| Box::pin(sleep(wait)));
            ready!(pause.as_mut().poll(cx));
            return Poll::Ready(Some(Err(Box::new(Stalled))));
        };
        self.pause = None;
        if frame.is_none() {
            self.sent.body_read.store(true, Ordering::Release);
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

/// The body of a reply: the front door's own, or the engine's.
type Reply = Either<Full<Bytes>, Passed>;

/// The engine's reply body, piece by piece as it arrives. Dropping it before its end closes the connection to the engine.
#[derive(Debug)]
struct Passed {
    body: Incoming,
    line: Option<oneshot::Sender<()>>,
}

impl Passed {
    /// It has been read to its end.
    fn end(&mut self) {
        if let Some(line) = self.line.take() {
            let _ = line.send(());
        }
    }
}

/// One without any content is not read at all.
impl Drop for Passed {
    fn drop(&mut self) {
        if self.body.is_end_stream() {
            self.end();
        }
    }
}

impl Body for Passed {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<hyper::Result<Frame<Bytes>>>> {
        let frame = ready!(Pin::new(&mut self.body).poll_frame(cx));
        if frame.is_none() || self.body.is_end_stream() {
            self.end();
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}
