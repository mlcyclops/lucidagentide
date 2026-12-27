// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Short model answers: one question, one text, in a session that is thrown away (port of `complete`
//! and `warmSpare` in `desktop/acp_backend.ts`).
//!
//! A second omp process, beside the chat's, stays open and answers one question after the other.
//! There is no fallback to the chat's process: when this one does not start, the answer is none.
//!
//! Calls block. Ask from a thread that may wait: the total limit is three minutes from the
//! question's turn, whatever the host or omp is at. The process ends with the
//! [`ShortAnswers`](crate::short_answers::ShortAnswers) that owns it.
//!
//! The life of the process: one thread at a time starts one, after the one before was confirmed
//! ended, and every question that needs it waits for that start within its own limits. A restart
//! begins a new round, and a start of an earlier round never runs.

mod launch;
mod models;
mod program;
mod queue;
mod sandbox;
mod start_folder;

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use crate::acp::{AbortSignal, AcpClient, AcpError, AcpSpawn, Halves, Handlers, RequestOpts};

pub use launch::{ConfigOverlays, FoundOmp, Launch, LaunchError, Redact, TellWorkspace, find_omp};
pub use models::{Lockdown, Managed, ManagedConfig, ModelFacts, ModelRule};
pub use sandbox::{Carries, Isolation, Sandbox};

use models::NoneAllowed;
use queue::Queue;
use start_folder::StartFolder;

/// An answer longer than this ends the question.
const ANSWER_MAX: usize = 16 * 1024 * 1024;
/// How long text or thinking may take to come, unless the question says otherwise.
const IDLE: Duration = Duration::from_secs(60);

/// Every lock here guards a value that is whole between two statements, so a panic elsewhere never
/// keeps the process from being ended.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How often a wait looks whether it is still wanted.
const POLL: Duration = Duration::from_millis(20);

/// What the engine around this knows. Asked anew each time, because settings change.
///
/// [`launch`](Self::launch) and [`sandbox`](Self::sandbox) are called on a thread of their own, one
/// start at a time; a question that is given up does not wait for them. Everything else is called
/// on the asking thread.
pub trait Host: Send + Sync {
    /// The folder sessions work in.
    fn workspace(&self) -> String;
    /// Which models may answer.
    ///
    /// # Errors
    /// The reason it is not known, as the user reads it: that of [`ManagedConfig::read`], or why
    /// the configuration could not be got at all. Every question is refused with it.
    fn models(&self) -> Result<ModelRule, String>;
    /// The MCP servers of a session that is not text only, as `session/new` takes them.
    fn mcp_servers(&self) -> Vec<Value>;
    /// Write the settings files and say how to start the process. Called before every start. Two
    /// steps of the original's start belong to the host:
    ///
    /// - Before every start, leave each provider one active account (`enforceOneActiveAccounts`,
    ///   the first step of `ompConfigArgs`).
    /// - Move or rename the workspace only inside [`ShortAnswers::without_process`] (`folderHold`):
    ///   it ends the process, and no start happens until the move is over.
    ///
    /// What it says holds until the process ends. Call [`ShortAnswers::restart`] after a change to
    /// a key, the names to hide, the lock or the sandbox.
    ///
    /// It has to return, and so does [`sandbox`](Self::sandbox): one start runs at a time, so
    /// while a call has not, no question gets a process.
    ///
    /// # Errors
    /// The reason nothing may be started.
    fn launch(&self) -> Result<Launch, String>;
    /// In which sandbox `start` runs: the same as the chat's, which also needs the
    /// [`workspace`](Self::workspace), where `start` itself does not begin. Asked before every start; there is
    /// no default.
    ///
    /// # Errors
    /// The reason it cannot be said. Nothing is started then.
    fn sandbox(&self, start: &AcpSpawn) -> Result<Sandbox, String>;
    /// A question was refused by the model rule: record it as a blocked egress.
    fn refused(&self, reason: &str);
}

/// The time limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "tests shorten one over the default"
)]
pub struct Limits {
    /// For the process to answer its first request.
    pub handshake: Duration,
    /// For opening a session and for setting its model.
    pub session: Duration,
    /// For a whole question once it has its turn.
    pub total: Duration,
    /// How long a prepared session stays usable.
    pub spare: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(20),
            session: Duration::from_secs(30),
            total: Duration::from_secs(180),
            spare: Duration::from_mins(10),
        }
    }
}

/// A picture that goes along with a question.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the two fields of the ACP block")]
pub struct Image {
    /// Base64.
    pub data: String,
    /// `image/png`.
    pub mime_type: String,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}, {} bytes)", self.mime_type, self.data.len())
    }
}

/// One question.
#[derive(Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "built over the default")]
pub struct Question {
    /// What the model is told to be.
    pub system: String,
    /// What it is asked.
    pub user: String,
    /// The model; None: omp's own, or the chat's under a lock.
    pub model: Option<String>,
    /// The model when omp refuses the first.
    pub fallback: Option<String>,
    /// Give up when neither text nor thinking came for this long. [`Limits::total`] ends an answer
    /// that only thinks.
    pub idle: Option<Duration>,
    /// Open the session without MCP servers.
    pub text_only: bool,
    /// Pictures after the text.
    pub images: Vec<Image>,
    /// Give up when this fires.
    pub signal: Option<AbortSignal>,
}

impl fmt::Debug for Question {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Question")
            .field("model", &self.model)
            .field("text_only", &self.text_only)
            .finish_non_exhaustive()
    }
}

/// Where a question is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress {
    /// Behind another question.
    Queued,
    /// Opening its session.
    Starting,
    /// The model it runs on; None: omp's own.
    Model(Option<String>),
    /// The first text came.
    Writing,
}

/// How a question ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// The model finished.
    Done,
    /// The caller gave up.
    Canceled,
    /// The total limit passed.
    TimedOut,
    /// Neither text nor thinking came for the idle time.
    Stalled,
    /// The answer passed 16 MiB.
    TooLong,
    /// The process ended.
    Died(String),
    /// omp refused the session or the prompt, or did not answer in time.
    Failed(String),
    /// No allowed model.
    Refused(String),
    /// The process did not start.
    NotStarted(String),
}

/// The answer. `text` is what came before the end, whatever the end was; empty: none.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain result")]
pub struct Answer {
    /// The text.
    pub text: String,
    /// How it ended.
    pub end: End,
}

impl Answer {
    fn none(end: End) -> Self {
        Self {
            text: String::new(),
            end,
        }
    }
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answer")
            .field("text", &self.text.len())
            .field("end", &self.end)
            .finish()
    }
}

/// Collects the pieces of the session that is asked.
struct Sink {
    session: String,
    text: String,
    /// The first half of an emoji the text ends in, shown there as U+FFFD.
    half: Option<u16>,
    last_sign: Instant,
    too_long: bool,
}

impl Sink {
    fn piece(&mut self, text: &str, halves: Option<Halves>) {
        if text.is_empty() || self.too_long {
            return;
        }
        let joined = self
            .half
            .take()
            .zip(halves.and_then(|h| h.first))
            .and_then(|(last, first)| Halves::join(last, first));
        let rest = match (joined, text.strip_prefix('\u{fffd}')) {
            (Some(emoji), Some(rest)) => {
                self.text.pop();
                self.text.push(emoji);
                rest
            }
            _ => text,
        };
        if self.text.len() + rest.len() > ANSWER_MAX {
            self.too_long = true;
            return;
        }
        self.text.push_str(rest);
        self.half = halves
            .and_then(|h| h.last)
            .filter(|_| rest.ends_with('\u{fffd}'));
    }
}

/// The process and what listens to it.
#[derive(Clone)]
struct Side {
    client: AcpClient,
    sink: Arc<Mutex<Option<Sink>>>,
    /// Where it started. Removed once the end of the process is confirmed, else with the last user.
    folder: Arc<Mutex<Option<StartFolder>>>,
}

impl Side {
    /// Whether this is the same process.
    fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.sink, &other.sink)
    }

    fn new(spawn: AcpSpawn, folder: StartFolder, log: Option<PathBuf>) -> Self {
        let sink = Arc::new(Mutex::new(None::<Sink>));
        let halves = Arc::new(Mutex::new(None));
        let (heard, found) = (Arc::clone(&sink), Arc::clone(&halves));
        let handlers = Handlers {
            on_halves: Box::new(move |halves| *locked(&found) = Some(halves)),
            on_notify: Box::new(move |method, params| {
                let halves = locked(&halves).take();
                if method != "session/update" {
                    return;
                }
                let update = &params["update"];
                let kind = update["sessionUpdate"].as_str();
                let mut heard = locked(&heard);
                // A session that was given up may still send.
                let Some(sink) = heard
                    .as_mut()
                    .filter(|sink| params["sessionId"].as_str() == Some(&sink.session))
                else {
                    return;
                };
                if kind == Some("agent_thought_chunk") {
                    sink.last_sign = Instant::now();
                } else if kind == Some("agent_message_chunk")
                    && update["content"]["type"] == "text"
                    && let Some(text) = update["content"]["text"].as_str()
                {
                    sink.last_sign = Instant::now();
                    sink.piece(text, halves);
                }
            }),
            ..Handlers::default()
        };
        Self {
            client: AcpClient::new(spawn, handlers, log),
            sink,
            folder: Arc::new(Mutex::new(Some(folder))),
        }
    }

    /// End the process; true once that is confirmed, and then its folder is gone, whoever else still has this.
    fn stop(&self) -> bool {
        if !self.client.stop() {
            return false;
        }
        // Removed under the lock: a second caller returns only after it is gone.
        let mut folder = locked(&self.folder);
        drop(folder.take());
        true
    }

    fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
        mut go_on: impl FnMut() -> bool,
    ) -> Result<Value, AcpError> {
        if !go_on() {
            return Err(AcpError::Canceled {
                method: method.to_owned(),
            });
        }
        let opts = RequestOpts {
            timeout,
            signal: None,
        };
        self.client
            .request(method, Some(params), opts)
            .wait_while(go_on)
    }

    /// Open a session; None when omp names none.
    fn open(
        &self,
        cwd: &str,
        servers: &[Value],
        timeout: Duration,
        go_on: impl FnMut() -> bool,
    ) -> Result<Option<Session<'_>>, AcpError> {
        let params = json!({ "cwd": cwd, "mcpServers": servers });
        let opened = self.call("session/new", params, Some(timeout), go_on)?;
        let id = opened
            .get("sessionId")
            .filter(|id| !id.is_null())
            .or_else(|| opened.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        Ok(id.map(|id| Session::new(self, id.to_owned())))
    }
}

/// An open session, closed when dropped, also by a panic.
struct Session<'a> {
    side: &'a Side,
    /// Empty once it was handed on.
    id: String,
    /// A turn may still run in it.
    cancel: bool,
}

impl<'a> Session<'a> {
    fn new(side: &'a Side, id: String) -> Self {
        Self {
            side,
            id,
            cancel: false,
        }
    }

    fn set_model(
        &self,
        model: &str,
        timeout: Duration,
        go_on: impl FnMut() -> bool,
    ) -> Result<(), AcpError> {
        let params = json!({ "sessionId": self.id, "configId": "model", "value": model });
        self.side
            .call("session/set_config_option", params, Some(timeout), go_on)
            .map(drop)
    }

    /// Keep it open.
    fn keep(mut self) -> String {
        std::mem::take(&mut self.id)
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if self.id.is_empty() {
            return;
        }
        let params = json!({ "sessionId": self.id });
        // Else omp keeps writing into a session nobody reads.
        if self.cancel || std::thread::panicking() {
            self.side
                .client
                .notify("session/cancel", Some(params.clone()));
        }
        // Nobody waits for this reply.
        drop(
            self.side
                .client
                .request("session/close", Some(params), RequestOpts::default()),
        );
    }
}

/// A session opened ahead of its question, with its model set. Used once.
struct Spare {
    side: Side,
    session: String,
    model: Option<String>,
    cwd: String,
    /// By the wall clock: a night in standby counts.
    opened: SystemTime,
}

/// The limits of the question that has its turn.
struct Clock<'a> {
    until: Instant,
    signal: Option<&'a AbortSignal>,
}

impl<'a> Clock<'a> {
    /// From now on.
    fn new(total: Duration, signal: Option<&'a AbortSignal>) -> Self {
        let now = Instant::now();
        Self {
            // A total past the end of the clock is as good as a day.
            until: now
                .checked_add(total)
                .unwrap_or(now + Duration::from_hours(24)),
            signal,
        }
    }

    fn canceled(&self) -> bool {
        self.signal.is_some_and(AbortSignal::aborted)
    }

    /// Why the question has to end now.
    fn over(&self) -> Option<End> {
        if self.canceled() {
            Some(End::Canceled)
        } else {
            (Instant::now() >= self.until).then_some(End::TimedOut)
        }
    }

    fn runs(&self) -> bool {
        self.over().is_none()
    }

    fn end_of(&self, error: &AcpError) -> End {
        match error {
            AcpError::Canceled { .. } => self.over().unwrap_or(End::Stalled),
            AcpError::Dead(reason) => End::Died(reason.clone()),
            other => End::Failed(other.to_string()),
        }
    }
}

/// The process and the start under way. Never locked while anything is waited for.
#[derive(Default)]
struct Current {
    closed: bool,
    /// [`ShortAnswers::without_process`] is at work.
    held: bool,
    /// Raised by every restart. What began in an earlier round starts no process.
    round: u64,
    /// The process, until its end is confirmed.
    side: Option<Side>,
    /// `side` answered its first request, and no later one ran out of time.
    usable: bool,
    /// Never two.
    start: Option<Arc<Starting>>,
}

impl Current {
    /// Whether a start of `round` is no longer wanted.
    fn outdated(&self, round: u64) -> bool {
        self.closed || self.round != round
    }
}

/// A start under way, for those waiting for it.
struct Starting {
    round: u64,
    /// Set once, at the end. Err: why there is no process.
    result: Mutex<Option<Result<(), String>>>,
    done: Condvar,
}

impl Starting {
    /// None when the clock ran out first; the start goes on.
    fn wait(&self, clock: &Clock<'_>) -> Option<Result<(), String>> {
        let mut result = locked(&self.result);
        while result.is_none() {
            if !clock.runs() {
                return None;
            }
            result = self
                .done
                .wait_timeout(result, POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        result.clone()
    }
}

/// Answers questions on an omp process of its own, started with the first.
pub struct ShortAnswers(Arc<Inner>);

/// Shared with the threads that start and end the process.
struct Inner {
    host: Box<dyn Host>,
    limits: Limits,
    log: Option<PathBuf>,
    queue: Queue,
    current: Mutex<Current>,
    spare: Mutex<Option<Spare>>,
    warming: AtomicBool,
}

impl fmt::Debug for ShortAnswers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShortAnswers")
            .field("limits", &self.0.limits)
            .finish_non_exhaustive()
    }
}

impl ShortAnswers {
    /// Nothing is started yet. `log` takes the process's stderr ([`crate::acp::acp_log_path`]).
    pub fn new(host: Box<dyn Host>, limits: Limits, log: Option<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            host,
            limits,
            log,
            queue: Queue::default(),
            current: Mutex::default(),
            spare: Mutex::default(),
            warming: AtomicBool::new(false),
        }))
    }

    /// Ask, and wait for the answer. `progress` is called on this thread, and while it runs no
    /// limit and no signal is looked at and the next question waits: hand on what it says (through
    /// a channel) and return. A question asked from inside it waits for itself.
    pub fn ask(&self, question: &Question, progress: impl FnMut(Progress)) -> Answer {
        self.0.ask(question, progress)
    }

    /// Open a session for `model` ahead of the next text-only question, unless a fitting one is
    /// there. Best effort: a failure only means the question opens its own. Returns at once while
    /// another call is at it.
    pub fn warm(&self, model: Option<&str>) {
        self.0.warm(model);
    }

    /// End the process; the next question starts a new one, with the settings and keys of then. A
    /// running question ends, also one whose process is still being started: that start never runs.
    /// True once the end is confirmed: until then nothing else may use the workspace, and no new
    /// process is started.
    pub fn restart(&self) -> bool {
        self.0.restart()
    }

    /// End the process and run `work`, for moving or renaming the workspace. No process starts
    /// until `work` is over, also after a panic: a question asked meanwhile ends with
    /// [`End::NotStarted`]. None, and `work` does not run, when the end is not confirmed or another
    /// call is at work.
    ///
    /// A call of [`Host::launch`] or [`Host::sandbox`] that is already running is not waited for:
    /// it can still be at work while `work` runs.
    pub fn without_process<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        if std::mem::replace(&mut locked(&self.0.current).held, true) {
            return None;
        }
        let _held = Held(&self.0);
        self.restart().then(work)
    }

    /// End the process for good. As [`restart`](Self::restart), and nothing is started again.
    pub fn close(&self) -> bool {
        locked(&self.0.current).closed = true;
        self.restart()
    }
}

impl Drop for ShortAnswers {
    fn drop(&mut self) {
        self.close();
        // A thread that is still in the host keeps the rest alive, not the folder.
        locked(&self.0.spare).take();
        locked(&self.0.current).side.take();
    }
}

/// Lets processes start again, also after a panic.
struct Held<'a>(&'a Inner);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        locked(&self.0.current).held = false;
    }
}

impl Inner {
    fn ask(self: &Arc<Self>, question: &Question, mut progress: impl FnMut(Progress)) -> Answer {
        let signal = question.signal.as_ref();
        let place = self.queue.enter();
        if !place.has_turn() {
            progress(Progress::Queued);
        }
        if !place.wait(|| !signal.is_some_and(AbortSignal::aborted)) {
            return Answer::none(End::Canceled);
        }
        let clock = Clock::new(self.limits.total, signal);
        if clock.canceled() {
            return Answer::none(End::Canceled);
        }
        self.answer(question, &clock, &mut progress)
            .unwrap_or_else(Answer::none)
    }

    /// Err: it ended before the prompt was sent.
    fn answer(
        self: &Arc<Self>,
        question: &Question,
        clock: &Clock<'_>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Answer, End> {
        let round = self.round();
        let rule = self.rule()?;
        let model = self.allowed(&rule, question.model.as_deref())?;
        // Under a lock this may be the same model again; then omp is asked twice, as in TS.
        let fallback = question
            .fallback
            .as_deref()
            .filter(|f| Some(*f) != question.model.as_deref())
            .and_then(|f| rule.choose(Some(f)).ok().flatten());
        let side = self.side(round, clock)?;
        let mut session = if let Some(id) = self.take_spare(&side, model.as_deref(), question) {
            progress(Progress::Model(model));
            Session::new(&side, id)
        } else {
            progress(Progress::Starting);
            let servers = if question.text_only {
                Vec::new()
            } else {
                self.host.mcp_servers()
            };
            let session = side
                .open(
                    &self.host.workspace(),
                    &servers,
                    self.limits.session,
                    || clock.runs(),
                )
                .map_err(|e| self.failed(&side, &e, clock))?
                .ok_or_else(|| End::Failed("omp opened a session without an id".into()))?;
            let on = self.pin_model(&session, &rule, [model, fallback], clock)?;
            progress(Progress::Model(on));
            session
        };
        Ok(prompt(&mut session, question, clock, progress))
    }

    /// Put the session on the first model omp takes. Ok(None): omp's own, never under a restriction.
    fn pin_model(
        self: &Arc<Self>,
        session: &Session<'_>,
        rule: &ModelRule,
        [model, fallback]: [Option<String>; 2],
        clock: &Clock<'_>,
    ) -> Result<Option<String>, End> {
        let Some(model) = model else { return Ok(None) };
        for wanted in std::iter::once(model).chain(fallback) {
            match session.set_model(&wanted, self.limits.session, || clock.runs()) {
                Ok(()) => return Ok(Some(wanted)),
                Err(AcpError::Agent(_)) => {}
                Err(error) => return Err(self.failed(session.side, &error, clock)),
            }
        }
        if rule.restricts() {
            return Err(End::Refused("omp refused the allowed model".into()));
        }
        Ok(None)
    }

    fn rule(&self) -> Result<ModelRule, End> {
        self.host.models().map_err(|reason| self.refuse(&reason))
    }

    fn allowed(&self, rule: &ModelRule, asked: Option<&str>) -> Result<Option<String>, End> {
        rule.choose(asked)
            .map_err(|NoneAllowed(reason)| self.refuse(reason))
    }

    fn refuse(&self, reason: &str) -> End {
        self.host.refused(reason);
        End::Refused(reason.to_owned())
    }

    /// The round of now. Read it before the first setting a restart is about: what was read
    /// before a restart is never used by a process started after it.
    fn round(&self) -> u64 {
        locked(&self.current).round
    }

    /// The running process of `round`, started now if there is none.
    fn side(self: &Arc<Self>, round: u64, clock: &Clock<'_>) -> Result<Side, End> {
        let not_started = |reason: &str| Err(End::NotStarted(reason.to_owned()));
        let mut waited = false;
        loop {
            let start = {
                let mut current = locked(&self.current);
                if current.closed {
                    return not_started("closed");
                }
                if round != current.round {
                    return not_started("restarted meanwhile");
                }
                if current.held {
                    return not_started("the workspace is being moved");
                }
                if let Some(side) = current.side.as_ref().filter(|side| {
                    // One that ended right after its start says why in the next request.
                    current.usable && (waited || !side.client.is_dead())
                }) {
                    return Ok(side.clone());
                }
                match &current.start {
                    Some(start) => Arc::clone(start),
                    None => self.begin(&mut current).map_err(End::NotStarted)?,
                }
            };
            match start.wait(clock) {
                None => return Err(clock.over().unwrap_or(End::TimedOut)),
                // Else it began before a restart, and this question after it.
                Some(result) if start.round == round => {
                    result.map_err(End::NotStarted)?;
                    waited = true;
                }
                Some(_) => {}
            }
        }
    }

    /// Start a process on a thread of its own, so that no question waits longer than it wants to.
    fn begin(self: &Arc<Self>, current: &mut Current) -> Result<Arc<Starting>, String> {
        let start = Arc::new(Starting {
            round: current.round,
            result: Mutex::new(None),
            done: Condvar::new(),
        });
        let (inner, mine) = (Arc::clone(self), Arc::clone(&start));
        thread::Builder::new()
            .name("short-answers-start".into())
            .spawn(move || inner.run_start(&mine))
            .map_err(|e| format!("no thread to start the agent: {e}"))?;
        current.start = Some(Arc::clone(&start));
        Ok(start)
    }

    fn run_start(&self, start: &Starting) {
        let started = catch_unwind(AssertUnwindSafe(|| self.start_process(start.round)));
        let result = started.unwrap_or_else(|_| {
            let side = locked(&self.current).side.clone();
            if let Some(side) = side {
                self.end(&side);
            }
            Err("the start panicked".into())
        });
        {
            let mut current = locked(&self.current);
            current.usable = result.is_ok() && current.round == start.round;
            current.start = None;
        }
        *locked(&start.result) = Some(result);
        start.done.notify_all();
    }

    fn start_process(&self, round: u64) -> Result<(), String> {
        // A connection can end before its process does.
        let before = locked(&self.current).side.clone();
        if before.is_some_and(|before| !self.end(&before)) {
            return Err("the process before could not be confirmed ended".into());
        }
        let (spawn, folder, release) = self.contained(round)?;
        let side = Side::new(spawn, folder, self.log.clone());
        side.client.release_after_start(release);
        let outdated = {
            let mut current = locked(&self.current);
            let outdated = current.outdated(round);
            if !outdated {
                current.side = Some(side.clone());
            }
            outdated
        };
        if outdated {
            // Never started, this only runs the release.
            side.client.stop();
            return Err("restarted meanwhile".into());
        }
        // Ended by `close` or `restart` since, it starts nothing.
        side.client.start();
        let capabilities = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } },
        });
        let handshake = Some(self.limits.handshake);
        side.call("initialize", capabilities, handshake, || true)
            .map(drop)
            .map_err(|error| {
                // Not confirmed: the next start tries again before it starts another.
                self.end(&side);
                error.to_string()
            })
    }

    /// The start, in the sandbox the host names, and what to run once it started.
    fn contained(&self, round: u64) -> Result<(AcpSpawn, StartFolder, sandbox::Release), String> {
        let launch = self.host.launch()?;
        // Given up meanwhile: make no folder and ask for no sandbox.
        if locked(&self.current).outdated(round) {
            return Err("restarted meanwhile".into());
        }
        let start = launch.spawn().map_err(|e| e.to_string())?;
        let answer = self.host.sandbox(&start.spawn)?;
        let (spawn, release) = sandbox::contain(start.spawn, answer).map_err(|e| e.to_string())?;
        Ok((spawn, start.folder, release))
    }

    /// End this process. Once that is confirmed nothing here keeps it or its folder.
    fn end(&self, side: &Side) -> bool {
        if !side.stop() {
            return false;
        }
        let spare = locked(&self.spare).take_if(|spare| spare.side.is(side));
        let ended = locked(&self.current).side.take_if(|s| s.is(side));
        drop((spare, ended));
        true
    }

    /// No question gets this process again: the next start ends it first.
    fn give_up(&self, side: &Side) {
        let mut current = locked(&self.current);
        if current.side.as_ref().is_some_and(|s| s.is(side)) {
            current.usable = false;
        }
    }

    /// Whether the process was given up on and may still have a question on it.
    fn given_up(&self) -> bool {
        let current = locked(&self.current);
        current.start.is_none()
            && !current.usable
            && current.side.as_ref().is_some_and(|s| !s.client.is_dead())
    }

    /// How a question ends whose request got no result. A process that did not answer in time is
    /// replaced before the next question.
    fn failed(self: &Arc<Self>, side: &Side, error: &AcpError, clock: &Clock<'_>) -> End {
        if matches!(error, AcpError::TimedOut { .. }) {
            self.give_up(side);
            // Ended now, on another thread because that can take seconds. Without one the next
            // start ends it.
            let (inner, side) = (Arc::clone(self), side.clone());
            let _ = thread::Builder::new().spawn(move || inner.end(&side));
        }
        clock.end_of(error)
    }

    fn warm(self: &Arc<Self>, model: Option<&str>) {
        if self.warming.swap(true, Ordering::SeqCst) {
            return;
        }
        let _warming = Reset(&self.warming);
        let round = self.round();
        let Ok(rule) = self.host.models() else {
            return;
        };
        let Ok(model) = rule.choose(model) else {
            return;
        };
        let cwd = self.host.workspace();
        let old = {
            let mut spare = locked(&self.spare);
            if spare
                .as_ref()
                .is_some_and(|s| self.fits(s, model.as_deref(), &cwd))
            {
                return;
            }
            spare.take()
        };
        if let Some(old) = old {
            drop(Session::new(&old.side, old.session));
        }
        // A start ends the process given up on, and with it a question that is on it. Only the
        // next question does that, which has its turn then.
        if self.given_up() {
            return;
        }
        let clock = Clock::new(self.limits.total, None);
        let Ok(side) = self.side(round, &clock) else {
            return;
        };
        let limit = self.limits.session;
        // A question may be on the same process: a time-out here only gives the process up.
        let failed = |error: AcpError| {
            if matches!(error, AcpError::TimedOut { .. }) {
                self.give_up(&side);
            }
        };
        let session = match side.open(&cwd, &[], limit, || clock.runs()) {
            Ok(Some(session)) => session,
            Ok(None) => return,
            Err(error) => return failed(error),
        };
        if let Some(model) = &model
            && let Err(error) = session.set_model(model, limit, || clock.runs())
        {
            return failed(error);
        }
        *locked(&self.spare) = Some(Spare {
            session: session.keep(),
            side: side.clone(),
            model,
            cwd,
            opened: SystemTime::now(),
        });
        // Ended before it was put there: nobody else takes it away.
        locked(&self.spare).take_if(|s| s.side.client.is_dead());
    }

    fn fits(&self, spare: &Spare, model: Option<&str>, cwd: &str) -> bool {
        !spare.side.client.is_dead()
            && spare.model.as_deref() == model
            && spare.cwd == cwd
            // A clock set back says nothing about the age.
            && spare.opened.elapsed().is_ok_and(|age| age < self.limits.spare)
    }

    fn take_spare(&self, side: &Side, model: Option<&str>, question: &Question) -> Option<String> {
        if !question.text_only {
            return None;
        }
        let cwd = self.host.workspace();
        locked(&self.spare)
            .take_if(|s| s.side.is(side) && self.fits(s, model, &cwd))
            .map(|s| s.session)
    }

    fn restart(&self) -> bool {
        let side = {
            let mut current = locked(&self.current);
            current.round += 1;
            current.usable = false;
            current.side.clone()
        };
        side.is_none_or(|side| self.end(&side))
    }
}

/// Clears the flag, also after a panic.
struct Reset<'a>(&'a AtomicBool);

impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn prompt_blocks(question: &Question) -> Vec<Value> {
    let text = format!("{}\n\n{}", question.system, question.user);
    let images = question
        .images
        .iter()
        .filter(|i| !i.data.is_empty() && !i.mime_type.is_empty())
        .map(|i| json!({ "type": "image", "data": i.data, "mimeType": i.mime_type }));
    std::iter::once(json!({ "type": "text", "text": text }))
        .chain(images)
        .collect()
}

/// Send the prompt and collect the answer until it ends one way or another.
fn prompt(
    session: &mut Session<'_>,
    question: &Question,
    clock: &Clock<'_>,
    progress: &mut dyn FnMut(Progress),
) -> Answer {
    let side = session.side;
    let idle = question.idle.unwrap_or(IDLE);
    *locked(&side.sink) = Some(Sink {
        session: session.id.clone(),
        text: String::new(),
        half: None,
        last_sign: Instant::now(),
        too_long: false,
    });
    let _listening = Listening(side);
    let mut writing = false;
    let params = json!({ "sessionId": session.id, "prompt": prompt_blocks(question) });
    let reply = side.call("session/prompt", params, None, || {
        let (first, ended) = match locked(&side.sink).as_ref() {
            Some(sink) => (
                !writing && !sink.text.is_empty(),
                sink.too_long || sink.last_sign.elapsed() >= idle,
            ),
            None => (false, true),
        };
        if first {
            writing = true;
            progress(Progress::Writing);
        }
        !ended && clock.runs()
    });
    let sink = locked(&side.sink).take();
    let (text, too_long) = sink.map_or_else(Default::default, |s| (s.text, s.too_long));
    if !writing && !text.is_empty() {
        progress(Progress::Writing);
    }
    let end = match reply {
        _ if too_long => End::TooLong,
        Ok(_) => End::Done,
        Err(error) => clock.end_of(&error),
    };
    // As in TS, a stalled turn is only closed.
    session.cancel = matches!(end, End::Canceled | End::TimedOut | End::TooLong);
    Answer { text, end }
}

/// Stops collecting, also after a panic.
struct Listening<'a>(&'a Side);

impl Drop for Listening<'_> {
    fn drop(&mut self) {
        locked(&self.0.sink).take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread that ends a timed-out process can still have it when the engine is dropped.
    #[test]
    fn the_start_folder_goes_when_the_process_ends_not_with_the_last_holder() {
        let base = std::env::temp_dir().join(format!("lucid-side-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("base");
        let folder = StartFolder::new(&base.join("own")).expect("made");
        let path = folder.path().to_owned();
        let spawn = AcpSpawn::new("never-started", Vec::new(), path.clone());
        let side = Side::new(spawn, folder, None);
        let other = side.clone();
        assert!(side.stop());
        assert!(!path.exists(), "{path:?}");
        drop(other);
        std::fs::remove_dir_all(&base).expect("clean up");
    }
}
