// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Passing requests on.
//!
//! Each request gets its own task (`Delivery`) and has a connection to the engine to itself, a kept one or a new one
//! (`line.rs`). The reply holds a line to that task: read to its end, the connection is kept for the next request;
//! when the client leaves before, the task closes it. No request is sent twice.
//!
//! While the group `voice` is this program's, a request that needs its server or its files waits here until they are
//! there ([`crate::voice`]).

use std::error::Error as _;
use std::io;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll, ready};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http_body_util::{BodyExt as _, Either, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::http::request::Parts as RequestParts;
use hyper::{Method, Request, Response, StatusCode, Version, server, service};
use hyper_util::rt::{TokioIo, TokioTimer};
use lucid_base::origin_guard::{ReqShape, is_allowed_request, token_valid};
use lucid_base::port_guard::HealthVerdict;
use lucid_features::lanes::channel::{
    CHANNEL_MAC_HEADER, CHANNEL_NONCE_HEADER, CHANNEL_PROOF_HEADER, CHANNEL_TIME_HEADER,
    ChannelHeaders,
};
use lucid_settings::owner::{self, MAX_BODY, ROUTE, TOKEN_HEADER};
use tokio::io::{AsyncRead, AsyncWrite, Interest, ReadBuf, Ready};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Sleep, sleep, timeout};

use crate::bundled::{self, Bundled};
use crate::chat::routes::{self, ChatGroup};
use crate::chat::stream::Lines;
use crate::compare::Compare;
use crate::engine::{Engine, EngineState, NOT_IT, OVERDUE};
use crate::file_body::{Pieces, Slice};
use crate::fleet::goal::FleetGoalGroup;
use crate::fleet::{self, FleetGroup};
use crate::history::{self, History};
use crate::incidents::{self, Incidents};
use crate::internal::InternalCalls;
use crate::jobs::{self, JobsGroup};
use crate::line::{Kept, Line};
use crate::link::{self, Stream};
use crate::local::{self, Feed, Local, Outcome};
use crate::log;
use crate::owner_switch::{Guard, Guards};
use crate::owners::{Group, Owner, OwnerTable, engine_path};
use crate::personal::{DOOR_PATH, DOOR_REQUEST_MAX, Personal};
use crate::plugins::Plugins;
use crate::proof::CHALLENGE_HEADER;
use crate::reports::{self, Reports};
use crate::settings::{self, SettingsGroup};
use crate::skills::{self, Skills};
use crate::usage::{self, Asked, Plan, Read, Usage};
use crate::voice::{self, Action, InUse, Prepare, Voice};

/// Where the TypeScript engine says that LUCID ends: this program, which would start it again, ends too.
pub const END_PATH: &str = "/internal/engine/end";

/// Tells the TypeScript engine, beside the internal token, that the agent of the chat sent a request (`AGENT_HEADER` of
/// `desktop/internal_routes.ts`).
const AGENT: &str = "x-lucid-agent";

/// How long a request whose client has left may still take to reach the engine whole. A client may send a request and
/// leave without waiting for the answer.
const LATE_WAIT: Duration = Duration::from_secs(30);
/// Such requests at one time.
const LATE_REQUESTS: usize = 64;
/// Connections past [`Limits::connections`] that still get an answer saying so.
const SPARE_CONNECTIONS: usize = 32;
/// How long a closing connection is read on Windows for what its client still sends.
#[cfg(windows)]
const LINGER: Duration = Duration::from_secs(2);
/// How long the supervisor may take to see that the engine has ended, once a connection has failed. A system closes the
/// files of a process a moment before it reports the end.
const END_WAIT: Duration = Duration::from_secs(2);
/// After this time a request without an answer is worth a line in the log.
const LONG_WAIT: Duration = Duration::from_secs(30);
/// The header count the engine's server (Bun) reads as well.
const MAX_HEADERS: usize = 200;
/// The longest part of a path that goes into the log.
const LOGGED_PATH: usize = 200;
/// The largest reply of the engine that is read whole, for a comparison.
const COMPARED_MAX: usize = 16 * 1024 * 1024;
/// The largest body of a probe of the Creator providers that is read to see what it probes.
const PROBE_MAX: u64 = 4 * 1024;
/// How long the engine may take to say whether a chat turn runs.
const TURN_WAIT: Duration = Duration::from_secs(30);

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
    owners: watch::Receiver<OwnerTable>,
    limits: Limits,
    late: Arc<Semaphore>,
    /// The group `reports`, for when the table gives it to this program.
    reports: Option<Arc<Reports>>,
    /// The group `usage`, for when the table gives it to this program.
    usage: Option<Arc<Usage>>,
    /// The group `incidents`, for when the table gives it to this program.
    incidents: Option<Arc<Incidents>>,
    /// The group `voice`, for when the table gives it to this program.
    voice: Option<Arc<Voice>>,
    /// The group `skills`, for when the table gives it to this program.
    skills: Option<Arc<Skills>>,
    /// The group `history`, for when the table gives it to this program.
    history: Option<Arc<History>>,
    /// The group `plugins`, whose running programs live as long as the front door.
    plugins: Option<Arc<Plugins>>,
    /// The group `chat`, for when the table gives it to this program.
    chat: Option<Arc<ChatGroup>>,
    /// The group `settings`, for when the table gives it to this program.
    settings: Option<Arc<SettingsGroup>>,
    /// The groups that answer on their own, for when the table gives them to this program.
    locals: Vec<Arc<dyn Local>>,
    /// When a window last called, in milliseconds.
    ui_seen: Arc<AtomicI64>,
    /// The token of the calls the TypeScript engine makes to this program besides the settings and `personal`.
    back: Box<str>,
    /// Told when the TypeScript engine says that LUCID ends.
    end: Arc<Notify>,
    /// The group `jobs`, which the TypeScript engine asks to move jobs.
    jobs_back: Option<Arc<JobsGroup>>,
    /// The groups `fleet` and `fleet-goal`, which the TypeScript engine asks about its lanes and their goal.
    fleet_back: Option<(Arc<FleetGroup>, Arc<FleetGoalGroup>)>,
    /// The group `personal`, whose door the TypeScript engine comes in by.
    personal: Option<Arc<Personal>>,
    /// Opens the routes of `locals`.
    ui_token: String,
    compare: Option<Arc<Compare>>,
    /// The group `bundled`, for when the table gives it to this program.
    bundled: Option<Arc<Bundled>>,
    /// Marks what this program passes on for a group of its own.
    internal: Option<InternalCalls>,
    /// What the requests answered here hold, so that their group does not go meanwhile.
    guards: Guards,
    kept: Arc<Kept>,
}

impl FrontDoor {
    /// `public_port` is the port clients name in `Host` and `Origin`.
    pub fn new(
        public_port: u16,
        engine: watch::Receiver<EngineState>,
        owners: watch::Receiver<OwnerTable>,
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
            voice: None,
            skills: None,
            history: None,
            plugins: None,
            settings: None,
            chat: None,
            locals: Vec::new(),
            ui_seen: Arc::default(),
            back: Box::default(),
            end: Arc::default(),
            jobs_back: None,
            fleet_back: None,
            personal: None,
            ui_token: String::new(),
            compare: None,
            bundled: None,
            internal: None,
            guards: Guards::default(),
            kept: Arc::default(),
            reports: None,
        }
    }

    /// Marks with `calls` the requests of a group of this program that the table lends to the TypeScript engine
    /// ([`OwnerTable::is_lent`]). Without it that engine refuses them.
    #[must_use]
    pub fn with_internal(mut self, calls: InternalCalls) -> Self {
        self.internal = Some(calls);
        self
    }

    /// Has the requests of the groups answered here take their guards from `guards`, so that the switch those are from
    /// waits for them. Without it each request still asks whether the group is this program's.
    #[must_use]
    pub fn with_guards(mut self, guards: Guards) -> Self {
        self.guards = guards;
        self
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

    /// Answers the routes of the group `reports` with `reports` when the table gives the group to this program, and
    /// passes the lent ones on. Without it they are answered with 501. `reports` asks the engine of this door.
    #[must_use]
    pub fn with_reports(mut self, reports: Arc<Reports>) -> Self {
        self.reports = Some(reports);
        self
    }

    /// Answers the Whisper routes of the group `voice` with `voice` when the table gives the group to this program.
    /// Without it they are answered with 501.
    #[must_use]
    pub fn with_voice(mut self, voice: Arc<Voice>) -> Self {
        self.voice = Some(voice);
        self
    }

    /// Answers the routes of the group `skills` with `skills` when the table gives the group to this program. Without
    /// it they are answered with 501. `skills` asks the engine of this door whether a chat turn runs.
    #[must_use]
    pub fn with_skills(mut self, skills: Arc<Skills>) -> Self {
        let way = self.way();
        let host = format!("127.0.0.1:{}", self.public_port);
        let token: Arc<str> = skills.ui_token().into();
        skills.ask_with(Box::new(move || {
            Box::pin(chat_status(way.clone(), host.clone(), Arc::clone(&token)))
        }));
        self.skills = Some(skills);
        self
    }

    /// Runs the plugins and answers the routes of the group `plugins` while the table gives the group to this
    /// program. Call it after [`Self::with_locals`], which replaces the list of groups.
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<Plugins>) -> Self {
        self.plugins = Some(Arc::clone(&plugins));
        self.locals.push(plugins);
        self
    }

    /// Answers the routes of the group `history` with `history` when the table gives the group to this program.
    /// Without it they are answered with 501.
    #[must_use]
    pub fn with_history(mut self, history: Arc<History>) -> Self {
        self.history = Some(history);
        self
    }

    /// Answers the routes of the group `settings` with `settings` when the table gives the group to this program.
    /// Without it they are answered with 501.
    #[must_use]
    pub fn with_settings(mut self, settings: Arc<SettingsGroup>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Answers the routes of the group `chat` with `chat` when the table gives the group to this program. Without it they
    /// are answered with 501.
    #[must_use]
    pub fn with_chat(mut self, chat: Arc<ChatGroup>) -> Self {
        self.chat = Some(chat);
        self
    }

    /// When a window last called, in milliseconds since 1970; 0 for never.
    #[must_use]
    pub fn ui_seen(&self) -> Arc<AtomicI64> {
        Arc::clone(&self.ui_seen)
    }

    /// Notes a window's call (`isUiHeartbeat`: its token, and not `lucid job wake` asking) and drops what only this
    /// program says: who the agent is.
    fn note_caller(&self, path: &str, headers: &mut HeaderMap) {
        let wake = headers
            .get("x-lucid-client")
            .is_some_and(|c| c == "job-wake");
        if path.starts_with("/api/") && !wake && token_valid(ui_token(headers), &self.ui_token) {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
            self.ui_seen.store(now, Ordering::Relaxed);
        }
        headers.remove(AGENT);
    }

    /// Takes the calls the TypeScript engine, which holds `token`, makes back: at [`END_PATH`] that LUCID ends,
    /// which `end` is then told.
    #[must_use]
    pub fn with_calls_back(mut self, token: &str, end: Arc<Notify>) -> Self {
        self.back = token.into();
        self.end = end;
        self
    }

    /// Lets the TypeScript engine move the jobs of `jobs`, once [`Self::with_calls_back`] has its token.
    #[must_use]
    pub fn with_jobs_back(mut self, jobs: Arc<JobsGroup>) -> Self {
        self.jobs_back = Some(jobs);
        self
    }

    /// Takes the TypeScript engine's questions about the lanes of `fleet` and the goal over them.
    #[must_use]
    pub fn with_fleet_back(mut self, fleet: Arc<FleetGroup>, goal: Arc<FleetGoalGroup>) -> Self {
        self.fleet_back = Some((fleet, goal));
        self
    }

    /// Answers the routes of each of `groups` when the table gives that group to this program, to requests with
    /// `ui_token`.
    #[must_use]
    pub fn with_locals(mut self, ui_token: String, groups: Vec<Arc<dyn Local>>) -> Self {
        self.ui_token = ui_token;
        self.locals = groups;
        self
    }

    /// Opens the door of `personal` to the TypeScript engine while the table gives the group to this program. Its
    /// routes are answered as those of any group of [`Self::with_locals`].
    #[must_use]
    pub fn with_personal(mut self, personal: Arc<Personal>) -> Self {
        self.personal = Some(personal);
        self
    }

    /// Answers the routes of the group `bundled` with `bundled` when the table gives the group to this program.
    /// Without it they are answered with 501.
    #[must_use]
    pub fn with_bundled(mut self, bundled: Arc<Bundled>) -> Self {
        self.bundled = Some(bundled);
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
        if let Some(skills) = door.skills.clone() {
            door.once_up(move || skills.engine_is_up());
        }
        if let Some(history) = door.history.clone() {
            let owners = door.owners.clone();
            let ours = move || owners.borrow().is_ours("history");
            door.once_up(move || {
                history.engine_is_up();
                tokio::spawn(history.keep_archiving(ours));
            });
        }
        if let Some(plugins) = door.plugins.clone() {
            tokio::spawn(plugins.run(door.owners.clone(), door.engine.clone()));
        }
        if let Some(reports) = door.reports.clone() {
            reports.ask_with(door.ask_engine(reports.ui_token()));
            door.once_up(move || reports.engine_is_up());
        }
        for asker in door.locals.iter().filter_map(|local| local.asker()) {
            asker.fill(door.ask_engine(&door.ui_token));
        }
        if let Some(chat) = &door.chat {
            chat.asker().fill(door.ask_engine(chat.ui_token()));
        }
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

    /// Runs `then` when the engine has come up.
    fn once_up(&self, then: impl FnOnce() + Send + 'static) {
        let mut engine = self.engine.clone();
        tokio::spawn(async move {
            let up = engine.wait_for(|s| matches!(s, EngineState::Up(_)));
            if up.await.is_ok() {
                then();
            }
        });
    }

    /// The way in which a group asks the engine: as the app does, with `token`, the UI token the group asks for,
    /// and marked as a request of this program, so that a route the table lends is answered. A route of the group
    /// `settings`, `history` or `fleet` is answered here while that is this program's. That takes no
    /// [guard](Self::guard): the asker may hold one, and a second one behind a change of owner that waits for the
    /// first would wait for ever.
    fn ask_engine(&self, token: &str) -> reports::AskEngine {
        let way = self.way();
        let host = format!("127.0.0.1:{}", self.public_port);
        let internal = self.internal.clone();
        let token: Arc<str> = token.into();
        let (settings, owners) = (self.settings.clone(), self.owners.clone());
        let history = self.history.clone();
        // Weak: the group holds an asker made here.
        let fleet = self.locals.iter().find(|local| local.group() == "fleet");
        let fleet = fleet.map(Arc::downgrade);
        Box::new(move |method, path, body| {
            let here = |group: &str| {
                let owners = owners.borrow();
                let asked = owners.group_of(method.as_str(), path);
                asked.is_some_and(|g| g.name() == group && g.owner() == Owner::Rust)
                    && !owners.is_lent(method.as_str(), path)
            };
            if let Some(history) = history.clone().filter(|_| here("history")) {
                return Box::pin(async move {
                    let plan = History::plan(method.as_str(), path, None);
                    let plan = plan.ok_or(Refusal::NotServed)?;
                    let answer =
                        tokio::task::spawn_blocking(move || history.answer(plan, None, &body));
                    match answer.await.map_err(|e| Refusal::Broken(e.to_string()))? {
                        skills::Answer::Json(body) => Ok((StatusCode::OK, body.into())),
                        skills::Answer::Status(status, body) => Ok((status, body.into())),
                        skills::Answer::NotFound => Err(Refusal::NotServed),
                        skills::Answer::Unasked(why) => Err(Refusal::Silent(why)),
                    }
                });
            }
            if let Some(settings) = settings.clone().filter(|_| here("settings")) {
                return Box::pin(async move {
                    let answer = tokio::task::spawn_blocking(move || {
                        settings.answer_inside(method.as_str(), path, &body)
                    });
                    let answer = answer.await.map_err(|e| Refusal::Broken(e.to_string()))?;
                    answer.ok_or(Refusal::NotServed)
                });
            }
            // The lanes are this program's: the TypeScript engine has none to name.
            if let Some(fleet) = fleet
                .as_ref()
                .and_then(Weak::upgrade)
                .filter(|_| here("fleet"))
            {
                return Box::pin(async move {
                    let answer = tokio::task::spawn_blocking(move || {
                        fleet.answer(&local::Asked::new(method.as_str(), path, None), &body)
                    });
                    match answer.await.map_err(|e| Refusal::Broken(e.to_string()))? {
                        local::Outcome::Data(body) => Ok((StatusCode::OK, body)),
                        _ => Err(Refusal::NotServed),
                    }
                });
            }
            let way = way.clone();
            let not_sent = |e: String| Refusal::Unreachable(e);
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, &*host)
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-lucid-token", &*token)
                .body(Full::new(body))
                .map_err(|e| not_sent(e.to_string()))
                .and_then(|mut request| {
                    if let Some(calls) = &internal {
                        calls
                            .mark(request.headers_mut())
                            .map_err(|e| not_sent(e.to_string()))?;
                    }
                    Ok(request)
                });
            Box::pin(async move {
                let answer = way.delivery(path.into())?.ask_whole(request?).await?;
                Ok((answer.status(), answer.into_body()))
            })
        })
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
        // hyper and its socket are gone, so this is the only owner.
        #[cfg(windows)]
        if talk.begun.load(Ordering::Acquire)
            && let Some(stream) = Arc::into_inner(stream)
        {
            linger(stream).await;
        }
    }

    /// Who owns the group of a request by the owners that count now (they may change before the next request), the
    /// name of the group when this program has a part for it, and whether this program owns it and the table lends the
    /// request to the TypeScript engine.
    fn owner_now(&self, method: &str, path: &str) -> (Option<Owner>, Option<&'static str>, bool) {
        let owners = self.owners.borrow();
        let group = owners.group_of(method, path);
        let known = |g: &Group| {
            [
                "usage",
                "bundled",
                "voice",
                "reports",
                "incidents",
                "skills",
                "history",
                "settings",
                "chat",
            ]
            .into_iter()
            .chain(self.locals.iter().map(|l| l.group()))
            .find(|n| *n == g.name())
        };
        let owner = group.map(Group::owner);
        let lent = owner == Some(Owner::Rust) && owners.is_lent(method, path);
        (owner, group.and_then(known), lent)
    }

    /// Whether any request of this kind goes further.
    fn acceptable(&self, request: &Request<Incoming>) -> Result<(), Refusal> {
        if !is_allowed_request(&shape(request), self.public_port) {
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
        Ok(())
    }

    /// Checks a request and sends it on its way.
    fn start(
        &self,
        mut request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        self.acceptable(&request)?;
        let target = request.uri().path_and_query().map_or("/", |t| t.as_str());
        let path = engine_path(target).ok_or(Refusal::Target)?;
        // Between the two engines only, however many slashes are in front.
        let first = path.trim_start_matches('/').split('/').next();
        if first == Some("internal") {
            return self.start_change(request, &path);
        }
        self.note_caller(&path, request.headers_mut());
        if let Some(chat) = self.chat_of_agent(&request) {
            if let Some(plan) = ChatGroup::plan_of_agent(request.method().as_str(), &path) {
                return Ok(self.answer_chat(chat, plan, request));
            }
            let calls = self.internal.as_ref().ok_or(Refusal::NotServed)?;
            let headers = request.headers_mut();
            calls.mark(headers).map_err(|_| Refusal::NotServed)?;
            headers.insert(AGENT, HeaderValue::from_static("chat"));
        }
        let (owner, name, lent) = self.owner_now(request.method().as_str(), &path);
        // The TypeScript engine answers it for this program only.
        if let Some(calls) = self.internal.as_ref().filter(|_| lent) {
            calls
                .mark(request.headers_mut())
                .map_err(|_| Refusal::NotServed)?;
        }
        if owner == Some(Owner::Rust) {
            if let Some(own) = self.locals.iter().find(|l| Some(l.group()) == name) {
                return self.start_group(Arc::clone(own), request, path, label, talk);
            }
            match name {
                Some("incidents") => return self.start_incidents(request, &path),
                Some("chat") => return self.start_chat(request, &path),
                Some("skills") => return self.start_skills(request, &path),
                Some("history") => return self.start_history(request, &path),
                Some("settings") if lent && self.internal.is_some() => {
                    return self.pass_on(request, &path, label, talk);
                }
                Some("settings") => return self.start_settings(request, &path),
                _ => {}
            }
        }
        if owner == Some(Owner::Rust) && name == Some("reports") {
            let Some(reports) = self.reports.as_ref() else {
                return Err(Refusal::NotServed);
            };
            let plan = reports.plan(asked_reports(&request, &path));
            // A lent request goes on as any other one.
            if plan != reports::Plan::Pass {
                return self.start_reports(reports, plan, request, label);
            }
        }
        let (is_usage, is_bundled, is_voice) = (
            name == Some("usage"),
            name == Some("bundled"),
            name == Some("voice"),
        );
        if owner == Some(Owner::Rust) && is_voice {
            let Some(voice) = self.voice.as_ref() else {
                return Err(Refusal::NotServed);
            };
            match voice.plan(asked(&request, &path)) {
                voice::Plan::Refuse => return Err(Refusal::Unauthorized),
                voice::Plan::Answer(action) => {
                    return Ok(Started::Own(self.answer_voice(voice, request, action)));
                }
                voice::Plan::Pass => {}
            }
        } else if owner == Some(Owner::Rust) && name != Some("reports") {
            if let Some(files) = self.bundled.as_ref().filter(|_| is_bundled) {
                return Ok(Started::Own(answer_bundled(
                    Arc::clone(files),
                    &request,
                    path,
                )));
            }
            let Some(usage) = self.usage.as_ref().filter(|_| is_usage) else {
                return Err(Refusal::NotServed);
            };
            match usage.plan(asked(&request, &path)) {
                Plan::Refuse => return Err(Refusal::Unauthorized),
                Plan::Answer(read) => {
                    return self.answer(usage, &request, read, label).map(Started::Own);
                }
                Plan::Record if small(&request, usage::REPORT_MAX) => {
                    let answer = self.record(Arc::clone(usage), request, label, Some("usage"));
                    return Ok(Started::Own(answer));
                }
                // Passed on. A report that is too large or of unknown length the engine refuses or takes, and no
                // reading is kept.
                Plan::Pass | Plan::Record => {}
            }
        } else if let Some(compare) = self.compare.as_ref().filter(|_| is_usage) {
            let second = compare.peek();
            match second.plan(asked(&request, &path)) {
                Plan::Record if small(&request, usage::REPORT_MAX) => {
                    let answer = self.record(Arc::new(second), request, label, None);
                    return Ok(Started::Own(answer));
                }
                // Reads only, and none that starts work.
                Plan::Answer(read) if request.method() == Method::GET && read != Read::Recount => {
                    self.compare_later(Arc::clone(compare), &request, read, label);
                }
                _ => {}
            }
        }
        self.pass_folder_change(request, &path, label, talk)
    }

    /// Passes on what no group took. A change of an agent's folder can move the chat's: the process of the short questions works in that one,
    /// and Windows will not rename a folder then: it is ended, and none starts, until the TypeScript engine is through
    /// (`holdForFolderChange` does the same for its own).
    fn pass_folder_change(
        &self,
        request: Request<Incoming>,
        path: &str,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        let moves = request.method() == Method::POST && path == "/api/agents/folder";
        let side = moves
            .then(|| self.locals.iter().find_map(|l| l.works_in_folder()))
            .flatten();
        let Some(side) = side else {
            return self.pass_on(request, path, label, talk);
        };
        let delivery = self.delivery(label)?;
        let request = self.outgoing(request, talk);
        Ok(Started::Own(tokio::spawn(async move {
            let _held = side.hold().await;
            delivery.send(request).reply().await
        })))
    }

    /// Passes a request on, once it has what it needs of the group `voice` where that is this program's.
    fn pass_on(
        &self,
        request: Request<Incoming>,
        path: &str,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        match self.to_prepare(&request, path) {
            Some((voice, what)) => self.prepared(voice, what, request, label, talk),
            None => self.pass(request, label, talk).map(Started::Passed),
        }
    }

    /// The group `voice` and what a request needs of it, while the group is this program's.
    fn to_prepare(&self, request: &Request<Incoming>, path: &str) -> Option<(Arc<Voice>, Prepare)> {
        let voice = self.voice.as_ref()?;
        if !voice::owned(&self.owners.borrow()) {
            return None;
        }
        Some((Arc::clone(voice), voice.prepare(asked(request, path))?))
    }

    /// Passes a request on that needs something of the group `voice` which the engine does not bring while the group
    /// is this program's.
    fn prepared(
        &self,
        voice: Arc<Voice>,
        what: Prepare,
        request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        if what == Prepare::Probe {
            // One that is large or of unknown length goes on unread: the engine refuses or takes it.
            return if small(&request, PROBE_MAX) {
                Ok(Started::Own(self.probe(voice, request, label)))
            } else {
                self.pass(request, label, talk).map(Started::Passed)
            };
        }
        // Nothing is brought for a request that cannot go on.
        self.delivery(label)?;
        let mut delivery = self.delivery_later(label);
        let look = (what == Prepare::Share).then(|| self.share_look(request.headers(), label));
        let request = self.outgoing(request, talk);
        Ok(Started::Own(tokio::spawn(async move {
            let clip = match what {
                Prepare::Clip => Some(voice.server_for_clip().await),
                Prepare::Whistle => {
                    voice.fetch_whistle().await;
                    None
                }
                Prepare::Probe | Prepare::Share => None,
            };
            let mut response = delivery()?.send(request).reply().await?;
            if let Some(look) = look {
                voice.follow_share(look);
            }
            if let Either::Right(Either::Left(passed)) = response.body_mut() {
                passed.clip = clip;
            }
            Ok(response)
        })))
    }

    /// A probe of the Creator providers, whose body says whether Whistle is one of them.
    fn probe(&self, voice: Arc<Voice>, request: Request<Incoming>, label: &Arc<str>) -> Own {
        let delivery = self.delivery_later(label);
        let wait = self.limits.body_wait;
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        tokio::spawn(async move {
            let body = read_small(body, PROBE_MAX, wait).await?;
            if voice::probes_whistle(&body) {
                voice.fetch_whistle().await;
            }
            ask_engine(delivery, parts, body).await
        })
    }

    /// The question whether guests may drive the share, asked of the engine each time with the token in `headers`. The
    /// engine counts no window for it.
    fn share_look(
        &self,
        headers: &HeaderMap,
        label: &Arc<str>,
    ) -> impl FnMut() -> Pin<Box<dyn Future<Output = Option<bool>> + Send>> + Send + use<> {
        let mut delivery = self.delivery_later(label);
        let port = self.public_port;
        let mut headers = app_request(port, "/api/collab/status", headers)
            .into_parts()
            .0
            .headers;
        // What the engine does not take for a window that is attached (`isUiHeartbeat` in `desktop/job_wake.ts`).
        headers.insert("x-lucid-client", HeaderValue::from_static("job-wake"));
        move || {
            let way = delivery();
            let question = app_request(port, "/api/collab/status", &headers);
            Box::pin(async move {
                let reply = way.ok()?.ask_whole(question).await.ok()?;
                voice::guests_drive(reply.status(), reply.body())
            })
        }
    }

    /// This program's answer to a route of the group `reports`. A body it is made from is read within the limit first.
    fn answer_report(
        &self,
        reports: Arc<Reports>,
        job: reports::Job,
        request: Request<Incoming>,
    ) -> Own {
        let limit = self.limits.body;
        let guard = self.guard("reports");
        let upload = job.reads_body().then(|| {
            let body = request.into_body();
            Upload {
                sent: Arc::new(Sent::new(&body)),
                body: Limited::new(body, usize::try_from(limit).unwrap_or(usize::MAX)),
                wait: self.limits.body_wait,
                pause: None,
            }
        });
        tokio::spawn(async move {
            let body = match upload {
                Some(upload) => upload
                    .collect()
                    .await
                    .map_err(|e| upload_refusal(&*e, limit))?
                    .to_bytes(),
                None => Bytes::new(),
            };
            // This task is not given up, so the guard is held to the end of the work.
            let _at_work = guard.await?;
            match reports.run(job, body).await {
                Ok(reports::Answer::Json(body)) => Ok(data_reply(body)),
                Ok(reports::Answer::Refused(refusal)) => Err(refusal),
                Err(broken) => Err(Refusal::Broken(broken)),
            }
        })
    }

    /// A way to the engine, when it is up.
    fn delivery(&self, label: &Arc<str>) -> Result<Delivery, Refusal> {
        self.delivery_later(label)()
    }

    /// A way to the engine that is looked up when the answer is called, for a request that may not need the engine or
    /// not yet.
    fn delivery_later(
        &self,
        label: &Arc<str>,
    ) -> impl FnMut() -> Result<Delivery, Refusal> + Send + use<> {
        let way = self.way();
        let label = Arc::clone(label);
        move || way.clone().delivery(Arc::clone(&label))
    }

    /// What a way to the engine is made of, on its own.
    fn way(&self) -> Way {
        Way {
            engine: self.engine.clone(),
            limits: self.limits,
            late: Arc::clone(&self.late),
            kept: Arc::clone(&self.kept),
        }
    }

    /// The guard for a request of `group`, which this program answers: to await once the body of the request is in and
    /// before anything is done, and to hold until the work is done, inside `spawn_blocking` as well, also when the client
    /// has gone. Meanwhile no change of owner is made: the group does not go, and what the request records in the
    /// TypeScript engine gets there. While a change is being made it waits, at most as long as a request waits for an
    /// engine that does not answer, and never past the moment the engine's start is overdue. Then, or when the group is no
    /// longer this program's, it gives the refusal of a change.
    ///
    /// The group `voice` takes none: a download or a start of its server can take longer than a change waits, so it
    /// needs an end of its own that stops them.
    fn guard(
        &self,
        group: &'static str,
    ) -> impl Future<Output = Result<Guard, Refusal>> + Send + use<> {
        let (guards, served) = (self.guards.clone(), self.owners.clone());
        let wait = self.limits.proof_wait;
        let mut engine = self.engine.clone();
        async move {
            let overdue = async {
                let late = |s: &EngineState| matches!(s, EngineState::Down(why) if why == OVERDUE);
                // With nobody left to say it, the wait for the guard stays as it is.
                if engine.wait_for(late).await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            let guard = tokio::select! {
                // A guard that is free is taken, whatever the engine does.
                biased;
                guard = guards.take(&served, group, wait) => guard,
                () = overdue => None,
            };
            guard.ok_or(Refusal::Changing)
        }
    }

    /// Sends a request on to the engine.
    fn pass(
        &self,
        request: Request<Incoming>,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Exchange, Refusal> {
        let delivery = self.delivery(label)?;
        Ok(delivery.send(self.outgoing(request, talk)))
    }

    /// A request as it goes to the engine: without the headers of the client's connection, its body watched.
    fn outgoing(&self, request: Request<Incoming>, talk: &Talk) -> Request<Upload> {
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
            wait: self.limits.body_wait,
            pause: None,
            sent,
        };
        Request::from_parts(parts, body)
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
                    app_request(self.public_port, "/api/session/busy", request.headers()),
                ))
            })
            .transpose()?;
        let usage = Arc::clone(usage);
        let guard = self.guard("usage");
        Ok(tokio::spawn(async move {
            let id = match session {
                Some((delivery, question)) => delivery.session_id(question).await?,
                None => None,
            };
            let _at_work = guard.await?;
            Ok(data_reply(usage.answer(read, id).await))
        }))
    }

    /// A request of a group that answers on its own: checked for the UI token, then answered here, or passed on when
    /// it is a lent route.
    fn start_group(
        &self,
        group: Arc<dyn Local>,
        request: Request<Incoming>,
        path: String,
        label: &Arc<str>,
        talk: &Talk,
    ) -> Result<Started, Refusal> {
        let asked = local::Asked::new(request.method().as_str(), &path, request.uri().query());
        if group.engine_token(&asked) {
            return self.pass_on(request, &path, label, talk);
        }
        let in_query = group
            .query_token(&asked)
            .then(|| asked.param("t"))
            .flatten();
        let from_ui = token_valid(ui_token(request.headers()), &self.ui_token)
            || token_valid(in_query.as_deref(), &self.ui_token);
        if !from_ui && !group.agent_route(&asked) {
            return Err(Refusal::Unauthorized);
        }
        if group.takes(&asked) {
            let sender = if from_ui { Caller::Ui } else { Caller::Agent };
            self.start_local(group, request, path, label, sender)
                .map(Started::Own)
        } else {
            self.pass_on(request, &path, label, talk)
        }
    }

    fn start_local(
        &self,
        group: Arc<dyn Local>,
        request: Request<Incoming>,
        path: String,
        label: &Arc<str>,
        caller: Caller,
    ) -> Result<Own, Refusal> {
        if group.needs_workspace()
            && let EngineState::Down(reason) = &*self.engine.borrow()
        {
            return Err(Refusal::EngineDown(reason.clone()));
        }
        let name = group.group();
        // Only a group with state files makes a change of its owner wait: nothing else of it is left to another engine.
        let held = self
            .owners
            .borrow()
            .groups()
            .any(|g| g.name() == name && g.has_files())
            .then_some(name)
            .or_else(|| group.writes());
        let guard = held.map(|held| self.guard(held));
        let delivery = self.delivery_later(label);
        let cap = group.body_max(&local::Asked::new(
            request.method().as_str(),
            &path,
            request.uri().query(),
        ));
        let (door, wait) = (self.limits.body, self.limits.body_wait);
        let limit = cap.as_ref().map_or(door, |(max, _)| door.min(*max));
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        // A declared length past the group's limit is answered before a byte is read.
        let declared_over = cap
            .as_ref()
            .is_some_and(|(max, _)| body.size_hint().lower() > *max);
        let upload = Upload {
            sent: Arc::new(Sent::new(&body)),
            body: Limited::new(body, usize::try_from(limit).unwrap_or(usize::MAX)),
            wait,
            pause: None,
        };
        Ok(tokio::spawn(async move {
            let collected = if declared_over {
                None
            } else {
                match upload.collect().await {
                    Ok(body) => Some(body.to_bytes()),
                    Err(e) if cap.is_some() && e.is::<LengthLimitError>() => None,
                    Err(e) => return Err(upload_refusal(&*e, limit)),
                }
            };
            let Some(body) = collected else {
                let over = cap.map(|(_, over)| over);
                return match over {
                    Some(over) => outcome_reply(over, delivery, parts, Bytes::new()).await,
                    None => Err(Refusal::TooLarge(limit)),
                };
            };
            let at_work = match guard {
                Some(guard) => Some(guard.await?),
                None => None,
            };
            let method = parts.method.clone();
            let query = parts.uri.query().map(str::to_owned);
            let sent = body.clone();
            let range = parts
                .headers
                .get(header::RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let agent = (caller == Caller::Agent).then(|| parts.headers.clone());
            // This task is not given up, so the guard is held to the end of the work.
            let answered = tokio::task::spawn_blocking(move || {
                let _at_work = at_work;
                let mut asked = local::Asked::new(method.as_str(), &path, query.as_deref());
                asked.range = range.as_deref();
                match (agent, group.lines(&asked, &body)) {
                    (Some(headers), _) => Ok(group.answer_agent(&asked, &headers, &body)),
                    (None, Some(lines)) => Err(lines),
                    (None, None) => Ok(group.answer(&asked, &body)),
                }
            })
            .await
            .map_err(|e| Refusal::Broken(e.to_string()))?;
            match answered {
                Ok(outcome) => outcome_reply(outcome, delivery, parts, sent).await,
                Err(lines) => Ok(lines_reply(lines)),
            }
        }))
    }

    /// A request of the group `incidents`, which this program answers.
    fn start_incidents(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let asked = asked(&request, path);
        let plan = incidents::Incidents::plan(asked.method, asked.path, asked.query);
        let (Some(incidents), Some(plan)) = (self.incidents.as_ref(), plan) else {
            return Err(Refusal::NotServed);
        };
        if !incidents.opens(asked.token) {
            return Err(Refusal::Unauthorized);
        }
        let incidents = Arc::clone(incidents);
        Ok(Started::Own(self.answer_whole(
            request,
            "incidents",
            move |body| {
                let answer = incidents.answer(plan, body);
                if answer.status == StatusCode::OK {
                    data_reply(Bytes::from(answer.body))
                } else {
                    // `Response.json` of the engine.
                    reply(answer.status, "application/json;charset=utf-8", answer.body)
                }
            },
        )))
    }

    /// A request of the group `chat`, which this program answers. A stream holds no guard once it runs.
    fn start_chat(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let asked = asked(&request, path);
        let plan = ChatGroup::plan(asked.method, asked.path, asked.query);
        let (Some(chat), Some(plan)) = (self.chat.as_ref(), plan) else {
            return Err(Refusal::NotServed);
        };
        if !chat.opens(asked.token) {
            return Err(Refusal::Unauthorized);
        }
        Ok(self.answer_chat(chat, plan, request))
    }

    /// The chat of this program, when its agent sent `request`.
    fn chat_of_agent(&self, request: &Request<Incoming>) -> Option<&Arc<ChatGroup>> {
        let chat = self.chat.as_ref()?;
        (chat.is_agent(request.uri().query()) && self.owners.borrow().is_ours("chat"))
            .then_some(chat)
    }

    fn answer_chat(
        &self,
        chat: &Arc<ChatGroup>,
        plan: routes::Plan,
        request: Request<Incoming>,
    ) -> Started {
        let chat = Arc::clone(chat);
        Started::Own(self.answer_whole(
            request,
            "chat",
            move |body| match chat.answer(plan, body) {
                routes::Answer::Json(body) => data_reply(Bytes::from(body)),
                // `Response.json` of the engine.
                routes::Answer::Status(status, body) => {
                    reply(status, "application/json;charset=utf-8", body)
                }
                routes::Answer::Stream(lines) => lines_reply(lines),
            },
        ))
    }

    /// A request of the group `skills`, which this program answers.
    fn start_skills(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let asked = asked(&request, path);
        let plan = Skills::plan(asked.method, asked.path);
        let (Some(skills), Some(plan)) = (self.skills.as_ref(), plan) else {
            return Err(Refusal::NotServed);
        };
        if !skills.opens(asked.token) {
            return Err(Refusal::Unauthorized);
        }
        // As a request that is passed on to an engine that is starting.
        if plan.needs_workspace()
            && !skills.engine_came_up()
            && let EngineState::Down(reason) = &*self.engine.borrow()
        {
            return Err(Refusal::EngineDown(reason.clone()));
        }
        let skills = Arc::clone(skills);
        let engine = self.engine.clone();
        Ok(Started::Own(self.answer_whole(
            request,
            "skills",
            move |body| group_reply(skills.answer(plan, body), &engine),
        )))
    }

    /// A request of the group `history`, which this program answers.
    fn start_history(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let asked = asked(&request, path);
        let plan = History::plan(asked.method, asked.path, asked.query);
        let (Some(history), Some(plan)) = (self.history.as_ref(), plan) else {
            return Err(Refusal::NotServed);
        };
        if !history.opens(asked.token) {
            return Err(Refusal::Unauthorized);
        }
        // As a request that is passed on to an engine that is starting.
        if plan.needs_workspace()
            && !history.engine_came_up()
            && let EngineState::Down(reason) = &*self.engine.borrow()
        {
            return Err(Refusal::EngineDown(reason.clone()));
        }
        let query = asked.query.map(str::to_owned);
        let history: Arc<history::History> = Arc::clone(history);
        let engine = self.engine.clone();
        Ok(Started::Own(self.answer_whole(
            request,
            "history",
            move |body| group_reply(history.answer(plan, query.as_deref(), body), &engine),
        )))
    }

    /// A request of the group `reports`, which this program answers as `plan` says.
    fn start_reports(
        &self,
        reports: &Arc<Reports>,
        plan: reports::Plan,
        request: Request<Incoming>,
        label: &Arc<str>,
    ) -> Result<Started, Refusal> {
        let own = match plan {
            reports::Plan::Answer(job) => {
                // As a request that is passed on to an engine that is starting.
                if job.needs_workspace()
                    && !reports.engine_came_up()
                    && let EngineState::Down(reason) = &*self.engine.borrow()
                {
                    return Err(Refusal::EngineDown(reason.clone()));
                }
                self.answer_report(Arc::clone(reports), job, request)
            }
            reports::Plan::Change(change) => {
                if request.body().size_hint().lower() > reports::CHANGE_MAX {
                    return Err(Refusal::TooLarge(reports::CHANGE_MAX));
                }
                self.change(Arc::clone(reports), change, request, label)
            }
            reports::Plan::Refuse => {
                own_words(request.method(), StatusCode::FORBIDDEN, "forbidden")
            }
            reports::Plan::NotAllowed => own_words(
                request.method(),
                StatusCode::METHOD_NOT_ALLOWED,
                "method not allowed",
            ),
            reports::Plan::Pass => return Err(Refusal::NotServed),
        };
        Ok(Started::Own(own))
    }

    /// Another program wants settings changed: the engine behind this door, which has the token for that. It can want
    /// that while it starts or ends for a change of owners, so this waits for no guard: an engine that would own the
    /// settings next starts only after it has ended. No other path under `/internal/` opens here.
    fn start_change(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        if path.starts_with(DOOR_PATH) {
            return self.start_door(request, path);
        }
        if path == END_PATH {
            self.called_back(&request)?;
            self.end.notify_one();
            let answer = r#"{"ok":true}"#.into();
            let answer = reply(StatusCode::OK, "application/json", answer);
            return Ok(Started::Own(tokio::spawn(async move { Ok(answer) })));
        }
        if path == jobs::RETARGET_PATH {
            return self.start_retarget(request);
        }
        if path == fleet::ASK_PATH {
            return self.start_lanes_ask(request);
        }
        if path != ROUTE || !self.owners.borrow().is_ours("settings") {
            return Err(Refusal::Forbidden);
        }
        let settings = self.settings.as_ref().ok_or(Refusal::Forbidden)?;
        let token = joined(request.headers(), TOKEN_HEADER);
        if !settings.takes(token.as_deref()) {
            return Err(Refusal::Forbidden);
        }
        let (settings, shape, port) = (Arc::clone(settings), shape(&request), self.public_port);
        let body = request.into_body();
        let upload = Upload {
            sent: Arc::new(Sent::new(&body)),
            body: Limited::new(body, MAX_BODY),
            wait: self.limits.body_wait,
            pause: None,
        };
        Ok(Started::Own(tokio::spawn(async move {
            let limit = u64::try_from(MAX_BODY).unwrap_or(u64::MAX);
            let body = upload.collect().await;
            let body = body.map_err(|e| upload_refusal(&*e, limit))?.to_bytes();
            let answer = tokio::task::spawn_blocking(move || {
                settings.sent(&owner::Request {
                    shape: &shape,
                    port,
                    token: token.as_deref(),
                    body: &body,
                })
            });
            let answer = answer.await.map_err(|e| Refusal::Broken(e.to_string()))?;
            // Without one the sender tries again.
            let answer = answer.ok_or(Refusal::Changing)?;
            let status =
                StatusCode::from_u16(answer.status).map_err(|e| Refusal::Broken(e.to_string()))?;
            Ok(reply(status, "application/json", answer.body))
        })))
    }

    /// The TypeScript engine at the door of the group `personal`. Whether it is that engine, its signature says; a
    /// request without one learns nothing.
    /// The TypeScript engine moves jobs with the folder it changes, with the token only the two engines know. As for
    /// the settings this waits for no guard: the list's own hold refuses while its owner changes.
    /// That the request is a `POST` with the token the two engines were given.
    fn called_back(&self, request: &Request<Incoming>) -> Result<(), Refusal> {
        let given = joined(request.headers(), crate::internal::HEADER);
        let asked = request.method() == Method::POST && request.uri().query().is_none();
        let known = !self.back.is_empty() && token_valid(given.as_deref(), &self.back);
        if asked && known {
            Ok(())
        } else {
            Err(Refusal::Forbidden)
        }
    }

    fn start_retarget(&self, request: Request<Incoming>) -> Result<Started, Refusal> {
        self.called_back(&request)?;
        let jobs = self.jobs_back.as_ref().ok_or(Refusal::Forbidden)?;
        if !self.owners.borrow().is_ours("jobs") {
            return Err(Refusal::Forbidden);
        }
        let jobs = Arc::clone(jobs);
        Ok(
            self.answer_back(request, move |body| match jobs.retarget(body) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => serde_json::json!({ "ok": false, "error": error }),
            }),
        )
    }

    /// The TypeScript engine asks the lanes while this program has them. An answer may wait for a person.
    fn start_lanes_ask(&self, request: Request<Incoming>) -> Result<Started, Refusal> {
        self.called_back(&request)?;
        let (fleet, goal) = self.fleet_back.as_ref().ok_or(Refusal::Forbidden)?;
        if !self.owners.borrow().is_ours("fleet") {
            return Err(Refusal::Forbidden);
        }
        let (fleet, goal) = (Arc::clone(fleet), Arc::clone(goal));
        Ok(self.answer_back(request, move |body| {
            let asked: Result<serde_json::Value, _> =
                serde_json::from_slice(body).map_err(|e| e.to_string());
            match asked.and_then(|asked| match asked["op"].as_str() {
                Some("goal") => Ok(goal.snapshot()),
                _ => fleet.asked(&asked),
            }) {
                Ok(data) => serde_json::json!({ "ok": true, "data": data }),
                Err(error) => serde_json::json!({ "ok": false, "error": error }),
            }
        }))
    }

    /// Reads the body of the TypeScript engine's `request` and answers with what `done` makes of it, on a thread
    /// that may block.
    fn answer_back(
        &self,
        request: Request<Incoming>,
        done: impl FnOnce(&[u8]) -> serde_json::Value + Send + 'static,
    ) -> Started {
        let body = request.into_body();
        let upload = Upload {
            sent: Arc::new(Sent::new(&body)),
            body: Limited::new(body, MAX_BODY),
            wait: self.limits.body_wait,
            pause: None,
        };
        Started::Own(tokio::spawn(async move {
            let limit = u64::try_from(MAX_BODY).unwrap_or(u64::MAX);
            let body = upload.collect().await;
            let body = body.map_err(|e| upload_refusal(&*e, limit))?.to_bytes();
            let answer = tokio::task::spawn_blocking(move || done(&body));
            let answer = answer.await.map_err(|e| Refusal::Broken(e.to_string()))?;
            Ok(reply(
                StatusCode::OK,
                "application/json",
                answer.to_string(),
            ))
        }))
    }

    fn start_door(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let personal = self
            .personal
            .as_ref()
            .filter(|_| self.owners.borrow().is_ours("personal"))
            .ok_or(Refusal::Forbidden)?;
        if request.method() != Method::POST || request.uri().query().is_some() {
            return Err(Refusal::Forbidden);
        }
        let personal = Arc::clone(personal);
        let header = |name| joined(request.headers(), name);
        let nonce = header(CHANNEL_NONCE_HEADER);
        let time = header(CHANNEL_TIME_HEADER);
        let mac = header(CHANNEL_MAC_HEADER);
        let guard = self.guard("personal");
        let wait = self.limits.body_wait;
        let path = path.to_owned();
        let body = request.into_body();
        let upload = Upload {
            sent: Arc::new(Sent::new(&body)),
            body: Limited::new(body, DOOR_REQUEST_MAX),
            wait,
            pause: None,
        };
        Ok(Started::Own(tokio::spawn(async move {
            let limit = u64::try_from(DOOR_REQUEST_MAX).unwrap_or(u64::MAX);
            let body = upload.collect().await;
            let body = body.map_err(|e| upload_refusal(&*e, limit))?.to_bytes();
            let _at_work = guard.await?;
            let answer = tokio::task::spawn_blocking(move || {
                let headers = ChannelHeaders {
                    nonce: nonce.as_deref(),
                    time: time.as_deref(),
                    mac: mac.as_deref(),
                };
                personal.door(headers, &path, &body)
            });
            let answer = answer.await.map_err(|e| Refusal::Broken(e.to_string()))?;
            let answer = answer.ok_or(Refusal::Forbidden)?;
            let proof =
                HeaderValue::from_str(&answer.proof).map_err(|e| Refusal::Broken(e.to_string()))?;
            let mut response = reply(answer.status, "application/json", answer.body);
            response.headers_mut().insert(CHANNEL_PROOF_HEADER, proof);
            Ok(response)
        })))
    }

    fn start_settings(&self, request: Request<Incoming>, path: &str) -> Result<Started, Refusal> {
        let asked = asked(&request, path);
        let route = SettingsGroup::route(asked.method, asked.path);
        let (Some(settings), Some(route)) = (self.settings.as_ref(), route) else {
            return Err(Refusal::NotServed);
        };
        if !settings.opens(asked.token) {
            return Err(Refusal::Unauthorized);
        }
        let settings = Arc::clone(settings);
        let method = request.method().clone();
        let path = path.to_owned();
        let header = |name: &str| {
            let value = request.headers().get(name)?.to_str().ok()?;
            Some(value.to_owned())
        };
        let nonce = header("x-lucid-vault-nonce");
        let proof = header("x-lucid-vault-auth");
        let answer = move |body: &[u8]| {
            settings.answer(
                route,
                &settings::Asked {
                    method: method.as_str(),
                    path: &path,
                    vault_nonce: nonce.as_deref(),
                    vault_auth: proof.as_deref(),
                    body,
                },
            )
        };
        Ok(Started::Own(self.answer_whole(
            request,
            "settings",
            move |body| match answer(body) {
                settings::Answer::Json(body) => data_reply(Bytes::from(body)),
                settings::Answer::Vault(status, body, proof) => {
                    let mut response = data_reply(Bytes::from(body));
                    *response.status_mut() = status;
                    if let Some(proof) = proof.and_then(|p| HeaderValue::try_from(p).ok()) {
                        let name = HeaderName::from_static("x-lucid-vault-mac");
                        response.headers_mut().insert(name, proof);
                    }
                    response
                }
                // `Response.json` of the engine.
                settings::Answer::Status(status, body) => {
                    reply(status, "application/json;charset=utf-8", body)
                }
            },
        )))
    }

    /// Reads a request's body within the limit, then makes this program's answer to it on a thread that may block,
    /// holding the [guard](Self::guard) of `group`.
    fn answer_whole(
        &self,
        request: Request<Incoming>,
        group: &'static str,
        answer: impl FnOnce(&[u8]) -> Response<Reply> + Send + 'static,
    ) -> Own {
        let limit = self.limits.body;
        let body = request.into_body();
        let upload = Upload {
            sent: Arc::new(Sent::new(&body)),
            body: Limited::new(body, usize::try_from(limit).unwrap_or(usize::MAX)),
            wait: self.limits.body_wait,
            pause: None,
        };
        let guard = self.guard(group);
        tokio::spawn(async move {
            let body = upload
                .collect()
                .await
                .map_err(|e| upload_refusal(&*e, limit))?
                .to_bytes();
            let at_work = guard.await?;
            tokio::task::spawn_blocking(move || {
                let _at_work = at_work;
                answer(&body)
            })
            .await
            .map_err(|e| Refusal::Broken(e.to_string()))
        })
    }

    /// This program's own answer to a Whisper route of the group `voice`.
    fn answer_voice(&self, voice: &Arc<Voice>, request: Request<Incoming>, action: Action) -> Own {
        let voice = Arc::clone(voice);
        let (limit, wait) = (self.limits.body, self.limits.body_wait);
        tokio::spawn(async move {
            let body = if action.has_body() {
                let body = request.into_body();
                let upload = Upload {
                    sent: Arc::new(Sent::new(&body)),
                    body: Limited::new(body, usize::try_from(limit).unwrap_or(usize::MAX)),
                    wait,
                    pause: None,
                };
                upload
                    .collect()
                    .await
                    .map_err(|e| upload_refusal(&*e, limit))?
                    .to_bytes()
            } else {
                Bytes::new()
            };
            Ok(data_reply(voice.answer(action, body).await))
        })
    }

    /// Passes a report of rate-limit headers to the engine, which checks who sends it, and keeps the reading in `usage`
    /// when the engine took it. Both messages stay as they were. `group` is the one `usage` writes the files of; the
    /// copies for a comparison are nobody's.
    fn record(
        &self,
        usage: Arc<Usage>,
        request: Request<Incoming>,
        label: &Arc<str>,
        group: Option<&'static str>,
    ) -> Own {
        let guard = group.map(|group| self.guard(group));
        let arrival = usage.arrived();
        // Looked up once the guard is had: a change can have brought another engine meanwhile.
        let mut delivery = self.delivery_later(label);
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        tokio::spawn(async move {
            let report_max = usize::try_from(usage::REPORT_MAX).unwrap_or(usize::MAX);
            let body = Limited::new(body, report_max)
                .collect()
                .await
                .map_err(|_| Refusal::ClientLeft)?
                .to_bytes();
            let _at_work = match guard {
                Some(guard) => Some(guard.await?),
                None => None,
            };
            let request = Request::from_parts(parts, Full::new(body.clone()));
            let (mut parts, reply) = delivery()?.ask_whole(request).await?.into_parts();
            if parts.status == StatusCode::OK && recorded(&reply) {
                usage.record(&body, arrival);
            }
            parts.version = Version::HTTP_11;
            drop_connection_headers(&mut parts.headers);
            Ok(Response::from_parts(parts, Either::Left(Full::new(reply))))
        })
    }

    /// Reads the body of a brief's archive, restore or delete and answers it, or sends it on to the engine with the
    /// body as read when it does not name a brief. Only then does the engine have to be up.
    fn change(
        &self,
        reports: Arc<Reports>,
        change: reports::Change,
        request: Request<Incoming>,
        label: &Arc<str>,
    ) -> Own {
        let delivery = self.delivery_later(label);
        let guard = self.guard("reports");
        let wait = self.limits.body_wait;
        let (mut parts, body) = request.into_parts();
        parts.version = Version::HTTP_11;
        drop_connection_headers(&mut parts.headers);
        tokio::spawn(async move {
            let body = read_small(body, reports::CHANGE_MAX, wait).await?;
            let at_work = guard.await?;
            let held = body.clone();
            let answer = tokio::task::spawn_blocking(move || {
                let _at_work = at_work;
                reports.change(change, &held)
            })
            .await
            .map_err(|e| Refusal::Broken(format!("the answer was not made: {e}")))?;
            if let Some(answer) = answer {
                return Ok(data_reply(answer));
            }
            ask_engine(delivery, parts, body).await
        })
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
        let session = app_request(self.public_port, "/api/session/busy", request.headers());
        let what = Arc::clone(label);
        tokio::spawn(async move {
            // The copies are made before the engine is asked, so both start from the same files.
            let Some((_turn, second)) = compare.second() else {
                return;
            };
            let owner = match delivery.ask_whole(again).await {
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

/// A `GET` of this program's own, with what the client sent to say who it is: to the engine it is a request of the
/// app, as the one it stands for.
fn app_request(public_port: u16, path: &'static str, headers: &HeaderMap) -> Request<Full<Bytes>> {
    let mut request = Request::new(Full::new(Bytes::new()));
    *request.uri_mut() = path.parse().expect("a path");
    let sent = request.headers_mut();
    let host = format!("127.0.0.1:{public_port}");
    sent.insert(header::HOST, HeaderValue::try_from(host).expect("ASCII"));
    for name in ["x-lucid-token", "x-lucid-client"] {
        if let Some(value) = headers.get(name) {
            sent.insert(name, value.clone());
        }
    }
    request
}

/// A body of at most `max` bytes, read whole, to see what it asks for.
async fn read_small(body: Incoming, max: u64, wait: Duration) -> Result<Bytes, Refusal> {
    let limited = Limited::new(body, usize::try_from(max).unwrap_or(usize::MAX));
    let read = timeout(wait, limited.collect())
        .await
        .map_err(|_| Refusal::Stalled)?;
    Ok(read.map_err(|e| upload_refusal(&*e, max))?.to_bytes())
}

/// The reply a group's `outcome` makes; one that passes asks the engine with `parts` and `sent`.
async fn outcome_reply(
    outcome: Outcome,
    delivery: impl FnMut() -> Result<Delivery, Refusal>,
    parts: RequestParts,
    sent: Bytes,
) -> Result<Response<Reply>, Refusal> {
    match outcome {
        Outcome::Data(body) => Ok(data_reply(body)),
        Outcome::Unstored(status, body) => {
            let mut response = data_reply(body);
            *response.status_mut() = status;
            Ok(response)
        }
        // `Response.json` of the engine.
        Outcome::Status(status, body) => Ok(reply(status, "application/json;charset=utf-8", body)),
        Outcome::Words(status, text) => {
            Ok(reply(status, "text/plain;charset=utf-8", text.to_owned()))
        }
        Outcome::Pass => ask_engine(delivery, parts, sent).await,
        Outcome::Raw {
            status,
            headers,
            body,
        } => raw_reply(status, headers, body).await,
        Outcome::Stream(feed) => {
            let mut response = data_reply(Bytes::new());
            *response.body_mut() = Either::Right(Either::Right(Either::Right(Either::Right(feed))));
            let kind = HeaderValue::from_static("application/x-ndjson; charset=utf-8");
            response.headers_mut().insert(header::CONTENT_TYPE, kind);
            Ok(response)
        }
        Outcome::File {
            status,
            headers,
            body,
        } => Ok(file_reply(status, headers, body)),
    }
}

/// The reply of [`Outcome::File`].
fn file_reply(
    status: StatusCode,
    headers: Vec<(HeaderName, String)>,
    body: Bytes,
) -> Response<Reply> {
    let mut response = Response::new(Either::Left(Full::new(body)));
    *response.status_mut() = status;
    for (name, value) in headers {
        let Ok(value) = HeaderValue::try_from(value) else {
            log::log(format_args!("a reply's header {name} has no valid value"));
            return reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                "application/json;charset=utf-8",
                r#"{"ok":false,"error":"internal error"}"#.to_owned(),
            );
        };
        response.headers_mut().insert(name, value);
    }
    response
}

/// A reply of [`Outcome::Raw`]. A file that cannot be opened any more is not found.
async fn raw_reply(
    status: StatusCode,
    headers: Vec<(&'static str, String)>,
    body: Option<Slice>,
) -> Result<Response<Reply>, Refusal> {
    let opened = match body {
        Some(slice) => Pieces::open(slice).await.map(Some),
        None => Ok(None),
    };
    let (status, headers, body) = match opened {
        Ok(Some(pieces)) => (
            status,
            headers,
            Either::Right(Either::Right(Either::Right(Either::Left(pieces)))),
        ),
        Ok(None) => (status, headers, Either::Left(Full::default())),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Vec::new(),
            Either::Left(Full::default()),
        ),
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    for (name, value) in headers {
        let value = HeaderValue::from_str(&value).map_err(|e| Refusal::Broken(e.to_string()))?;
        response.headers_mut().insert(name, value);
    }
    Ok(response)
}

/// Sends a request on to the engine with its body as read, and gives the reply.
async fn ask_engine(
    mut delivery: impl FnMut() -> Result<Delivery, Refusal>,
    parts: RequestParts,
    body: Bytes,
) -> Result<Response<Reply>, Refusal> {
    let request = Request::from_parts(parts, Full::new(body));
    let (mut parts, reply) = delivery()?.ask_whole(request).await?.into_parts();
    parts.version = Version::HTTP_11;
    drop_connection_headers(&mut parts.headers);
    Ok(Response::from_parts(parts, Either::Left(Full::new(reply))))
}

/// The parts of a request that decide what the group `reports` does with it.
fn asked_reports<'a, B>(request: &'a Request<B>, path: &'a str) -> reports::Asked<'a> {
    let Asked {
        method,
        path,
        query,
        token,
    } = asked(request, path);
    reports::Asked {
        method,
        path,
        query,
        token,
    }
}

/// The engine's refusal of a request of the group `reports`, in plain words: 403 without the token, and 405 for
/// another method on the route that only reads. To `HEAD` its server names no kind of content.
fn own_words(method: &Method, status: StatusCode, words: &'static str) -> Own {
    let mut response = reply(status, "text/plain;charset=utf-8", words.to_owned());
    if method == Method::HEAD {
        response.headers_mut().remove(header::CONTENT_TYPE);
    }
    if status == StatusCode::METHOD_NOT_ALLOWED {
        response
            .headers_mut()
            .insert(header::ALLOW, HeaderValue::from_static("GET"));
    }
    tokio::spawn(async { Ok(response) })
}

/// This program's own answer to a request of the group `bundled`. The body of the request is not read.
fn answer_bundled<B>(files: Arc<Bundled>, request: &Request<B>, path: String) -> Own {
    let query = request.uri().query().map(str::to_owned);
    let token = joined(request.headers(), "x-lucid-token");
    tokio::spawn(async move {
        let asked = bundled::Asked {
            path: &path,
            query: query.as_deref(),
            token: token.as_deref(),
        };
        let answer = files.answer(asked).await.ok_or(Refusal::NotServed)?;
        Ok(answer.map(Either::Left))
    })
}

/// The parts of a request that decide what the group `usage` does with it.
fn asked<'a, B>(request: &'a Request<B>, path: &'a str) -> Asked<'a> {
    Asked {
        method: request.method().as_str(),
        path,
        query: request.uri().query(),
        token: ui_token(request.headers()),
    }
}

/// `x-lucid-token`. None of two counts: the engine joins them, which is no token.
fn ui_token(headers: &HeaderMap) -> Option<&str> {
    let mut sent = headers.get_all("x-lucid-token").iter();
    let first = sent.next().filter(|_| sent.next().is_none())?;
    first.to_str().ok()
}

/// Whether the length of the body is told and at most `max`, small enough to hold.
fn small<B: Body>(request: &Request<B>, max: u64) -> bool {
    request.body().size_hint().exact().is_some_and(|n| n <= max)
}

/// Whether the engine says that it kept the reading.
fn recorded(reply: &[u8]) -> bool {
    lucid_base::json::from_slice::<serde_json::Value>(reply)
        .is_ok_and(|v| v["data"]["recorded"] == true)
}

/// The answer of a group's handler, as the TypeScript engine writes it.
fn group_reply(answer: skills::Answer, engine: &watch::Receiver<EngineState>) -> Response<Reply> {
    match answer {
        skills::Answer::Json(body) => data_reply(Bytes::from(body)),
        // `Response.json` of the engine.
        skills::Answer::Status(status, body) => {
            reply(status, "application/json;charset=utf-8", body)
        }
        skills::Answer::NotFound => reply(
            StatusCode::NOT_FOUND,
            "text/plain;charset=utf-8",
            "not found".to_owned(),
        ),
        skills::Answer::Unasked(why) => match &*engine.borrow() {
            EngineState::Up(_) => Refusal::Silent(why),
            EngineState::Down(reason) => Refusal::EngineDown(reason.clone()),
        }
        .response(),
    }
}

/// A stream of events, as `ndjsonStream` of the engine answers.
fn lines_reply(lines: Lines) -> Response<Reply> {
    let mut response = data_reply(Bytes::new());
    *response.body_mut() = Either::Right(Either::Right(Either::Left(lines)));
    let kind = HeaderValue::from_static("application/x-ndjson; charset=utf-8");
    response.headers_mut().insert(header::CONTENT_TYPE, kind);
    response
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

/// What a [`Delivery`] is made of.
#[derive(Debug, Clone)]
struct Way {
    engine: watch::Receiver<EngineState>,
    limits: Limits,
    late: Arc<Semaphore>,
    kept: Arc<Kept>,
}

impl Way {
    /// To the engine as it is now, when it is up.
    fn delivery(mut self, label: Arc<str>) -> Result<Delivery, Refusal> {
        let engine = match &*self.engine.borrow_and_update() {
            EngineState::Up(engine) => engine.clone(),
            EngineState::Down(reason) => return Err(Refusal::EngineDown(reason.clone())),
        };
        Ok(Delivery {
            engine,
            state: self.engine,
            connect_wait: self.limits.connect_wait,
            proof_wait: self.limits.proof_wait,
            body_limit: self.limits.body,
            label,
            late: self.late,
            kept: self.kept,
        })
    }
}

/// Who a request of a group comes from: the window with the UI token, or one the group itself still has to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    Ui,
    Agent,
}

/// `GET /api/chat/status` as the app asks it, with the UI token: the status and body of the answer, `None` without
/// one.
async fn chat_status(way: Way, host: String, token: Arc<str>) -> Option<(StatusCode, Bytes)> {
    const LABEL: &str = "GET /api/chat/status";
    let request = Request::get("/api/chat/status")
        .header(header::HOST, host)
        .header("x-lucid-token", &*token)
        .body(Full::new(Bytes::new()))
        .ok()?;
    let ask = async { way.delivery(LABEL.into())?.ask_whole(request).await };
    match timeout(TURN_WAIT, ask).await {
        Ok(Ok(answer)) => Some((answer.status(), answer.into_body())),
        Ok(Err(refusal)) => {
            refusal.log(LABEL);
            None
        }
        Err(_) => {
            log(format_args!("{LABEL}: no answer in time"));
            None
        }
    }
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
            Either::Right(Either::Left(Passed {
                body,
                line: Some(self.line),
                clip: None,
            })),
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
pub(crate) enum Refusal {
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
    /// The engine runs, and what this program needed of it did not come.
    #[error("the TypeScript engine runs but gave no answer, so nothing was done: {0}")]
    Silent(String),
    #[error("a group changes its owner, so nothing was done; try again in a moment")]
    Changing,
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
            Self::Forbidden
                | Self::Unauthorized
                | Self::EngineDown(_)
                | Self::Changing
                | Self::ClientLeft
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
            // A client does what it does while the engine is away.
            Self::EngineDown(_) | Self::Silent(_) | Self::Changing => {
                (StatusCode::SERVICE_UNAVAILABLE, "engine_down")
            }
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
    // For Host and Origin a joined value never matches.
    let get = |name: HeaderName| joined(request.headers(), name);
    ReqShape {
        method: request.method().as_str().to_owned(),
        host: get(header::HOST),
        origin: get(header::ORIGIN),
        content_type: get(header::CONTENT_TYPE),
    }
}

/// The values of a header, joined as `Headers.get` does.
fn joined(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<String> {
    let values: Vec<_> = headers
        .get_all(name)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()))
        .collect();
    (!values.is_empty()).then(|| values.join(", "))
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

/// Windows resets a connection that is closed with bytes unread, and the client then loses an answer that it has not
/// read yet, a 413 to a body still on its way for one. So say that nothing more comes and read until the client closes.
#[cfg(windows)]
async fn linger(mut stream: TcpStream) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let _ = timeout(LINGER, async {
        stream.shutdown().await?;
        let mut rest = [0; 4096];
        while stream.read(&mut rest).await? > 0 {}
        io::Result::Ok(())
    })
    .await;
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
    /// Sets a task on its way with the request.
    fn send(self, request: Request<Upload>) -> Exchange {
        let (reply, answer) = oneshot::channel();
        let (line, left) = oneshot::channel();
        tokio::spawn(self.run(request, reply, left));
        Exchange { answer, line }
    }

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

    /// A request of this program's own, with the whole reply, on a new connection to the engine that has shown who it
    /// is.
    async fn ask_whole(&self, request: Request<Full<Bytes>>) -> Result<Response<Bytes>, Refusal> {
        let sent = Arc::new(Sent::new(request.body()));
        let mut line = self.open().await?;
        let response = line
            .send(request.map(Either::Left), &sent)
            .await
            .map_err(|e| broken(&e.into_error(), self.body_limit))?;
        let (parts, body) = response.into_parts();
        let mut collect = pin!(Limited::new(body, COMPARED_MAX).collect());
        let body = tokio::select! {
            body = &mut collect => body,
            () = line.drive() => collect.await,
        };
        let body = body.map_err(|e| Refusal::Broken(e.to_string()))?.to_bytes();
        Ok(Response::from_parts(parts, body))
    }

    /// The session that is open, as the engine names it.
    async fn session_id(&self, question: Request<Full<Bytes>>) -> Result<Option<String>, Refusal> {
        let reply = self.ask_whole(question).await?;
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

/// Why reading an upload here ended, as [`broken`] says it for one passed on.
fn upload_refusal(e: &(dyn std::error::Error + 'static), limit: u64) -> Refusal {
    if e.is::<LengthLimitError>() {
        Refusal::TooLarge(limit)
    } else if e.is::<Stalled>() {
        Refusal::Stalled
    } else {
        Refusal::ClientLeft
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
    body: Limited<Incoming>,
    /// [`Limits::body_wait`], and its clock while the client owes the next piece.
    wait: Duration,
    pause: Option<Pin<Box<Sleep>>>,
    sent: Arc<Sent>,
}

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
type Reply = Either<Full<Bytes>, Either<Passed, Either<Lines, Either<Pieces, Feed>>>>;

/// The engine's reply body, piece by piece as it arrives. Dropping it before its end closes the connection to the engine.
#[derive(Debug)]
struct Passed {
    body: Incoming,
    line: Option<oneshot::Sender<()>>,
    /// The clip this reply answers, in use until the reply is through.
    clip: Option<InUse>,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A change of owner holds the guards over a start that hangs: whoever waits for one is told once that start is
    /// overdue, and not as long after its own arrival.
    #[tokio::test(start_paused = true)]
    async fn a_request_gives_up_its_wait_when_the_engine_is_overdue() {
        let starting = EngineState::Down("it is starting".to_owned());
        let (state, engine) = watch::channel(starting);
        let (_owners, served) = watch::channel(OwnerTable::embedded());
        let guards = Guards::default();
        let _change = guards.hold(Duration::from_secs(1)).await.expect("free");
        let door = FrontDoor::new(1, engine, served, Limits::default()).with_guards(guards);
        let waiting = door.guard("usage");
        tokio::pin!(waiting);
        let early = timeout(Duration::from_secs(5), &mut waiting).await;
        assert!(early.is_err(), "it waits");
        state.send_replace(EngineState::Down("it does not answer yet".to_owned()));
        let began = tokio::time::Instant::now();
        assert!(matches!(waiting.await, Err(Refusal::Changing)));
        assert_eq!(began.elapsed(), Duration::ZERO);
        // One that comes later does not wait at all.
        let began = tokio::time::Instant::now();
        assert!(matches!(door.guard("usage").await, Err(Refusal::Changing)));
        assert_eq!(began.elapsed(), Duration::ZERO);
    }
}
