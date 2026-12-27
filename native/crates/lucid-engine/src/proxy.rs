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
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use http_body_util::{BodyExt as _, Either, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode, Version, client, server, service};
use hyper_util::rt::{TokioIo, TokioTimer};
use lucid_base::origin_guard::{ReqShape, is_allowed_request};
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf, Ready};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use crate::compare::Compare;
use crate::engine::{Engine, EngineState, NOT_IT};
use crate::incidents::{self, Incidents};
use crate::link::{self, Stream};
use crate::log;
use crate::owners::{Group, Owner, OwnerTable, engine_path};
use crate::usage::{self, Asked, Plan, Read, Usage};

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
/// The header count the engine's server (Bun) reads as well.
const MAX_HEADERS: usize = 200;
/// The longest part of a path that goes into the log.
const LOGGED_PATH: usize = 200;
/// The largest reply of the engine that is read whole, for a comparison.
const COMPARED_MAX: usize = 16 * 1024 * 1024;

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

/// Files for everything but connections: the engine's pipes, the runtime, the data folder.
const FILES_BESIDE: u64 = 64;

/// The front door for one public port.
#[derive(Debug)]
pub struct FrontDoor {
    public_port: u16,
    engine: watch::Receiver<EngineState>,
    owners: OwnerTable,
    limits: Limits,
    late: Arc<Semaphore>,
    /// The group `usage`, for when the table gives it to this program.
    usage: Option<Arc<Usage>>,
    /// The group `incidents`, for when the table gives it to this program.
    incidents: Option<Arc<Incidents>>,
    compare: Option<Arc<Compare>>,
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
            usage: None,
            incidents: None,
            compare: None,
        }
    }

    /// Answers the routes of the group `usage` with `usage` when the table gives the group to this program. Without
    /// it they are answered with 501.
    #[must_use]
    pub fn with_usage(mut self, usage: Arc<Usage>) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Answers the routes of the group `incidents` with `incidents` when the table gives the group to this program.
    /// Without it they are answered with 501.
    #[must_use]
    pub fn with_incidents(mut self, incidents: Arc<Incidents>) -> Self {
        self.incidents = Some(incidents);
        self
    }

    /// Runs this program beside the TypeScript engine on the groups that engine owns ([`crate::compare`]).
    #[must_use]
    pub fn with_compare(mut self, compare: Arc<Compare>) -> Self {
        self.compare = Some(compare);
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
                            Ok(Started::Own(answer)) => answer
                                .await
                                .unwrap_or_else(|e| Err(Refusal::Broken(e.to_string()))),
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

    /// Checks a request and sends it on its way.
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
        // Between the two engines only.
        if path == "/internal" || path.starts_with("/internal/") {
            return Err(Refusal::Forbidden);
        }
        let group = self.owners.group_of(request.method().as_str(), &path);
        let is_usage = group.is_some_and(|g| g.name() == "usage");
        if group.map(Group::owner) == Some(Owner::Rust)
            && group.is_some_and(|g| g.name() == "incidents")
        {
            let asked = asked(&request, &path);
            let plan = incidents::Incidents::plan(asked.method, asked.path, asked.query);
            let (Some(incidents), Some(plan)) = (self.incidents.as_ref(), plan) else {
                return Err(Refusal::NotServed);
            };
            if !incidents.opens(asked.token) {
                return Err(Refusal::Unauthorized);
            }
            return Ok(Started::Own(self.incidents(
                Arc::clone(incidents),
                plan,
                request,
            )));
        }
        if group.map(Group::owner) == Some(Owner::Rust) {
            let Some(usage) = self.usage.as_ref().filter(|_| is_usage) else {
                return Err(Refusal::NotServed);
            };
            match usage.plan(asked(&request, &path)) {
                Plan::Refuse => return Err(Refusal::Unauthorized),
                Plan::Answer(read) => {
                    return self.answer(usage, &request, read, label).map(Started::Own);
                }
                Plan::Record if small(&request) => {
                    return self
                        .record(Arc::clone(usage), request, label)
                        .map(Started::Own);
                }
                // Passed on. A report that is too large or of unknown length the engine refuses or takes, and no
                // reading is kept.
                Plan::Pass | Plan::Record => {}
            }
        } else if let Some(compare) = self.compare.as_ref().filter(|_| is_usage) {
            let second = compare.peek();
            match second.plan(asked(&request, &path)) {
                Plan::Record if small(&request) => {
                    return self
                        .record(Arc::new(second), request, label)
                        .map(Started::Own);
                }
                // Reads only, and none that starts work.
                Plan::Answer(read) if request.method() == Method::GET && read != Read::Recount => {
                    self.compare_later(Arc::clone(compare), &request, read, label);
                }
                _ => {}
            }
        }
        self.pass(request, label, talk).map(Started::Passed)
    }

    /// A way to the engine, when it is up.
    fn delivery(&self, label: &Arc<str>) -> Result<Delivery, Refusal> {
        let mut state = self.engine.clone();
        let engine = match &*state.borrow_and_update() {
            EngineState::Up(engine) => engine.clone(),
            EngineState::Down(reason) => return Err(Refusal::EngineDown(reason.clone())),
        };
        Ok(Delivery {
            engine,
            state,
            connect_wait: self.limits.connect_wait,
            body_limit: self.limits.body,
            label: Arc::clone(label),
            late: Arc::clone(&self.late),
        })
    }

    /// Sends a request on to the engine.
    fn pass(
        &self,
        request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Exchange, Refusal> {
        let delivery = self.delivery(label)?;
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        let sent = Arc::new(Sent::new(&body));
        *talk.request.lock().expect("lock poisoned") = Some(Arc::clone(&sent));
        let body = Upload {
            body: Limited::new(
                body,
                usize::try_from(self.limits.body).unwrap_or(usize::MAX),
            ),
            sent,
        };
        let (reply, answer) = oneshot::channel();
        let (line, left) = oneshot::channel();
        tokio::spawn(delivery.run(Request::from_parts(parts, body), reply, left));
        Ok(Exchange { answer, line })
    }

    /// This program's own answer to a read of the group `usage`.
    fn answer(
        &self,
        usage: &Arc<Usage>,
        request: &Request<Incoming>,
        read: Read,
        label: &Arc<str>,
    ) -> Result<Own, Refusal> {
        // Which session is open is known to the engine that runs it.
        let session = matches!(read, Read::Memory(_))
            .then(|| {
                Ok::<_, Refusal>((
                    self.delivery(label)?,
                    self.session_request(request.headers()),
                ))
            })
            .transpose()?;
        let usage = Arc::clone(usage);
        Ok(tokio::spawn(async move {
            let id = match session {
                Some((delivery, question)) => delivery.session_id(question).await?,
                None => None,
            };
            Ok(data_reply(usage.answer(read, id).await))
        }))
    }

    /// This program's answer to a request of the group `incidents`, once its body is in.
    fn incidents(
        &self,
        incidents: Arc<Incidents>,
        plan: incidents::Plan,
        request: Request<Incoming>,
    ) -> Own {
        let limit = self.limits.body;
        tokio::spawn(async move {
            let body = Limited::new(
                request.into_body(),
                usize::try_from(limit).unwrap_or(usize::MAX),
            )
            .collect()
            .await
            .map_err(|e| {
                if e.is::<LengthLimitError>() {
                    Refusal::TooLarge(limit)
                } else {
                    Refusal::ClientLeft
                }
            })?
            .to_bytes();
            let answer = tokio::task::spawn_blocking(move || incidents.answer(plan, &body))
                .await
                .map_err(|e| Refusal::Broken(e.to_string()))?;
            Ok(if answer.status == StatusCode::OK {
                data_reply(Bytes::from(answer.body))
            } else {
                // `Response.json` of the engine.
                reply(answer.status, "application/json;charset=utf-8", answer.body)
            })
        })
    }

    /// The request that asks the engine which session is open, with what the client sent to say who it is: to the
    /// engine it is a request of the app, as the one it stands for.
    fn session_request(&self, headers: &HeaderMap) -> Request<Full<Bytes>> {
        let mut request = Request::new(Full::new(Bytes::new()));
        *request.uri_mut() = "/api/session/busy".parse().expect("a path");
        let sent = request.headers_mut();
        let host = format!("127.0.0.1:{}", self.public_port);
        sent.insert(header::HOST, HeaderValue::try_from(host).expect("ASCII"));
        for name in ["x-lucid-token", "x-lucid-client"] {
            if let Some(value) = headers.get(name) {
                sent.insert(name, value.clone());
            }
        }
        request
    }

    /// Passes a report of rate-limit headers to the engine, which checks who sends it, and keeps the reading in `usage`
    /// when the engine took it. Both messages stay as they were.
    fn record(
        &self,
        usage: Arc<Usage>,
        request: Request<Incoming>,
        label: &Arc<str>,
    ) -> Result<Own, Refusal> {
        let arrival = usage.arrived();
        let delivery = self.delivery(label)?;
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        Ok(tokio::spawn(async move {
            let report_max = usize::try_from(usage::REPORT_MAX).unwrap_or(usize::MAX);
            let body = Limited::new(body, report_max)
                .collect()
                .await
                .map_err(|_| Refusal::ClientLeft)?
                .to_bytes();
            let request = Request::from_parts(parts, Full::new(body.clone()));
            let (mut parts, reply) = delivery.ask(request).await?.into_parts();
            if parts.status == StatusCode::OK && recorded(&reply) {
                usage.record(&body, arrival);
            }
            parts.version = Version::HTTP_11;
            drop_connection_headers(&mut parts.headers);
            Ok(Response::from_parts(parts, Either::Left(Full::new(reply))))
        }))
    }

    /// Asks the engine once more and compares its answer with this program's, after the request has gone on.
    fn compare_later(
        &self,
        compare: Arc<Compare>,
        request: &Request<Incoming>,
        read: Read,
        label: &Arc<str>,
    ) {
        let Ok(delivery) = self.delivery(label) else {
            return;
        };
        let mut again = Request::new(Full::new(Bytes::new()));
        *again.uri_mut() = request.uri().clone();
        *again.headers_mut() = request.headers().clone();
        drop_connection_headers(again.headers_mut());
        // So that a comparison can be told from the request it repeats.
        again
            .headers_mut()
            .insert("x-lucid-compare", HeaderValue::from_static("1"));
        // It has no body.
        for name in [header::CONTENT_LENGTH, header::TRANSFER_ENCODING] {
            again.headers_mut().remove(name);
        }
        let session = self.session_request(request.headers());
        let what = Arc::clone(label);
        tokio::spawn(async move {
            // The copies are made before the engine is asked, so both start from the same files.
            let Some((_turn, second)) = compare.second() else {
                return;
            };
            let owner = match delivery.ask(again).await {
                Ok(owner) => owner,
                Err(e) => return e.log(&what),
            };
            let id = match read {
                Read::Memory(_) => delivery.session_id(session).await.ok().flatten(),
                _ => None,
            };
            let other = second.answer(read, id).await;
            compare.answers(&what, owner.status().as_u16(), owner.body(), &other);
        });
    }
}

/// What became of a request: it is on its way to the engine, or this program is making the answer.
enum Started {
    Passed(Exchange),
    Own(Own),
}

type Own = JoinHandle<Result<Response<Reply>, Refusal>>;

/// The parts of a request that decide what the group `usage` does with it.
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

/// A body whose length is told and small enough to hold.
fn small<B: Body>(request: &Request<B>) -> bool {
    request
        .body()
        .size_hint()
        .exact()
        .is_some_and(|n| n <= usage::REPORT_MAX)
}

/// Whether the engine says that it kept the reading.
fn recorded(reply: &[u8]) -> bool {
    lucid_base::json::from_slice::<serde_json::Value>(reply)
        .is_ok_and(|v| v["data"]["recorded"] == true)
}

/// An answer of this program, with the headers of the engine's.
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
    #[error("no valid token")]
    Unauthorized,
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
    fn log(&self, label: &str) {
        if !matches!(
            self,
            Self::Forbidden | Self::Unauthorized | Self::EngineDown(_) | Self::ClientLeft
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
            // As the engine answers a request without a token: the connection stays.
            Self::Unauthorized => {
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
        let response = reply(status, "application/json", error.to_string());
        if matches!(self, Self::Full | Self::Target) {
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
    body_limit: u64,
    label: Arc<str>,
    late: Arc<Semaphore>,
}

impl Delivery {
    /// `left` resolves when nobody waits for the reply or reads it any more. The connection is then closed, once the
    /// request itself has gone out.
    async fn run(
        self,
        request: Request<Upload>,
        reply: oneshot::Sender<Answer>,
        left: oneshot::Receiver<()>,
    ) {
        let sent = Arc::clone(&request.body().sent);
        let exchange = self.exchange(request, reply);
        tokio::pin!(exchange);
        tokio::select! {
            () = &mut exchange => return,
            _ = left => {}
        }
        let mut whole = sent.whole.subscribe();
        if *whole.borrow_and_update() {
            return;
        }
        // An upload that broke off ends the exchange by itself.
        let rest = async {
            tokio::select! {
                () = &mut exchange => {}
                _ = whole.wait_for(|w| *w) => {}
            }
        };
        let in_time = match self.late.try_acquire() {
            Ok(_place) => timeout(LATE_WAIT, rest).await.is_ok(),
            Err(_) => false,
        };
        if !in_time {
            log(format_args!(
                "{}: given up, the client has left and the engine did not take the request",
                self.label
            ));
        }
    }

    async fn exchange(&self, request: Request<Upload>, reply: oneshot::Sender<Answer>) {
        let answer = |answer: Answer| {
            // The receiver is gone when the client is. What went wrong is then told to the log only.
            if let Err(Err(refusal)) = reply.send(answer) {
                refusal.log(&self.label);
            }
        };
        let stream = match self.connect().await {
            Ok(stream) => stream,
            Err(refusal) => return answer(Err(refusal)),
        };
        let sent = Arc::clone(&request.body().sent);
        let wire = TokioIo::new(Wire {
            stream,
            sent: Arc::clone(&sent),
        });
        let handshake = client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .handshake(wire);
        let (mut sender, connection) = match handshake.await {
            Ok(both) => both,
            Err(e) => return answer(Err(Refusal::Unreachable(e.to_string()))),
        };
        let ask = async move {
            sent.begun.store(true, Ordering::Release);
            let got = sender.send_request(request).await;
            answer(got.map_err(|e| broken(&e, self.body_limit)));
        };
        // The connection runs until the reply has been read to its end. Its errors reach the reply's body.
        let _ = tokio::join!(ask, connection);
    }

    /// A request of this program's own, with the whole reply.
    async fn ask(&self, request: Request<Full<Bytes>>) -> Result<Response<Bytes>, Refusal> {
        let stream = self.connect().await?;
        let (mut sender, connection) = client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .handshake(TokioIo::new(stream))
            .await
            .map_err(|e| Refusal::Unreachable(e.to_string()))?;
        let exchange = async move {
            let broken = |e: String| Refusal::Broken(e);
            let response = sender
                .send_request(request)
                .await
                .map_err(|e| broken(e.to_string()))?;
            let (parts, body) = response.into_parts();
            let body = Limited::new(body, COMPARED_MAX)
                .collect()
                .await
                .map_err(|e| broken(e.to_string()))?
                .to_bytes();
            Ok(Response::from_parts(parts, body))
        };
        let (reply, _) = tokio::join!(exchange, connection);
        reply
    }

    /// The session that is open, as the engine names it.
    async fn session_id(&self, question: Request<Full<Bytes>>) -> Result<Option<String>, Refusal> {
        let reply = self.ask(question).await?;
        let body = lucid_base::json::from_slice::<serde_json::Value>(reply.body());
        match body {
            Ok(body) if reply.status() == StatusCode::OK => {
                Ok(body["data"]["sessionId"].as_str().map(str::to_owned))
            }
            _ => Err(Refusal::Broken(format!(
                "it did not say which session is open (status {})",
                reply.status()
            ))),
        }
    }

    /// A connection that leads to the engine.
    async fn connect(&self) -> Result<Stream, Refusal> {
        let connecting = link::connect(&self.engine.place);
        let (stream, listener) = match timeout(self.connect_wait, connecting).await {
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
            let ended = self.end_of_engine().await;
            return Err(
                ended.unwrap_or_else(|| Refusal::EngineDown("it has just ended".to_owned()))
            );
        }
        if !self.engine.is(listener) {
            return Err(Refusal::EngineDown(NOT_IT.to_owned()));
        }
        Ok(stream)
    }

    /// What the supervisor says when the engine has just ended. `None` when it says nothing.
    async fn end_of_engine(&self) -> Option<Refusal> {
        if !self.engine.is_supervised() {
            return None;
        }
        let mut state = self.state.clone();
        timeout(END_WAIT, state.changed()).await.ok()?.ok()?;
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
        cause = c.source();
    }
    if e.is_user() {
        // Its own error is the only other one an upload can end with.
        return Refusal::ClientLeft;
    }
    Refusal::Broken(e.to_string())
}

/// How far a request has come.
#[derive(Debug)]
struct Sent {
    /// It is its turn on the connection.
    begun: AtomicBool,
    /// Its body has been read from the client to the end.
    body_read: AtomicBool,
    /// It has gone out whole.
    whole: watch::Sender<bool>,
}

impl Sent {
    fn new(body: &Incoming) -> Self {
        Self {
            begun: AtomicBool::new(false),
            body_read: AtomicBool::new(body.is_end_stream()),
            whole: watch::Sender::new(false),
        }
    }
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
        let frame = ready!(Pin::new(&mut self.body).poll_frame(cx));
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

/// The connection to the engine. It notes when the request has gone out whole.
struct Wire {
    stream: Stream,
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
        if self.sent.begun.load(Ordering::Acquire) && self.sent.body_read.load(Ordering::Acquire) {
            self.sent.whole.send_replace(true);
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
