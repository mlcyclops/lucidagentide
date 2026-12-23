// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Short model answers: one question, one text, in a session that is thrown away (port of `complete`
//! and `warmSpare` in `desktop/acp_backend.ts`).
//!
//! A second omp process, beside the chat's, stays open and answers one question after the other.
//! There is no fallback to the chat's process: when this one does not start, the answer is none.
//!
//! Calls block. Ask from a thread that may wait: the total limit is three minutes from the
//! question's turn. The process ends with the
//! [`ShortAnswers`](crate::short_answers::ShortAnswers) that owns it.

mod launch;
mod models;
mod program;
mod queue;
mod sandbox;
mod start_folder;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use crate::acp::{AbortSignal, AcpClient, AcpError, AcpSpawn, Halves, Handlers, RequestOpts};

pub use launch::{
    ConfigOverlays, FoundOmp, Launch, LaunchError, Redact, Start, TellWorkspace, find_omp,
};
pub use models::{Lockdown, Managed, ModelFacts, ModelRule};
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

/// What the engine around this knows. Asked anew each time, because settings change.
pub trait Host: Send + Sync {
    /// The folder sessions work in.
    fn workspace(&self) -> String;
    /// Which models may answer. None, when it is not known or the managed configuration cannot be
    /// read, refuses every question.
    fn models(&self) -> Option<ModelRule>;
    /// The MCP servers of a session that is not text only, as `session/new` takes them.
    fn mcp_servers(&self) -> Vec<Value>;
    /// Write the settings files and say how to start the process. Called before every start.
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
    /// Tells this process from the one before.
    number: u64,
    /// Where it started. Goes with the last user of the process.
    _folder: Arc<StartFolder>,
}

impl Side {
    fn new(number: u64, spawn: AcpSpawn, folder: StartFolder, log: Option<PathBuf>) -> Self {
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
            number,
            _folder: Arc::new(folder),
        }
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

    fn set_model(&self, model: &str, timeout: Duration, go_on: impl FnMut() -> bool) -> bool {
        let params = json!({ "sessionId": self.id, "configId": "model", "value": model });
        self.side
            .call("session/set_config_option", params, Some(timeout), go_on)
            .is_ok()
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

impl Clock<'_> {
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

#[derive(Default)]
struct Current {
    closed: bool,
    client: Option<AcpClient>,
}

/// Answers questions on an omp process of its own, started with the first.
pub struct ShortAnswers {
    host: Box<dyn Host>,
    limits: Limits,
    log: Option<PathBuf>,
    queue: Queue,
    /// The process. Held while one starts, so there is never a second.
    side: Mutex<Option<Side>>,
    /// The same process, for whoever ends it while it starts.
    current: Mutex<Current>,
    spare: Mutex<Option<Spare>>,
    warming: AtomicBool,
}

impl fmt::Debug for ShortAnswers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShortAnswers")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl ShortAnswers {
    /// Nothing is started yet. `log` takes the process's stderr ([`crate::acp::acp_log_path`]).
    pub fn new(host: Box<dyn Host>, limits: Limits, log: Option<PathBuf>) -> Self {
        Self {
            host,
            limits,
            log,
            queue: Queue::default(),
            side: Mutex::default(),
            current: Mutex::default(),
            spare: Mutex::default(),
            warming: AtomicBool::new(false),
        }
    }

    /// Ask, and wait for the answer. `progress` is called on this thread.
    pub fn ask(&self, question: &Question, mut progress: impl FnMut(Progress)) -> Answer {
        let signal = question.signal.as_ref();
        let place = self.queue.enter();
        if !place.has_turn() {
            progress(Progress::Queued);
        }
        if !place.wait(|| !signal.is_some_and(AbortSignal::aborted)) {
            return Answer::none(End::Canceled);
        }
        let now = Instant::now();
        let clock = Clock {
            // A total past the end of the clock is as good as a day.
            until: now
                .checked_add(self.limits.total)
                .unwrap_or(now + Duration::from_hours(24)),
            signal,
        };
        if clock.canceled() {
            return Answer::none(End::Canceled);
        }
        self.answer(question, &clock, &mut progress)
            .unwrap_or_else(Answer::none)
    }

    /// Err: it ended before the prompt was sent.
    fn answer(
        &self,
        question: &Question,
        clock: &Clock<'_>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Answer, End> {
        let rule = self.rule()?;
        let model = self.allowed(&rule, question.model.as_deref())?;
        // Under a lock this may be the same model again; then omp is asked twice, as in TS.
        let fallback = question
            .fallback
            .as_deref()
            .filter(|f| Some(*f) != question.model.as_deref())
            .and_then(|f| rule.choose(Some(f)).ok().flatten());
        let side = self.side()?;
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
                .map_err(|e| clock.end_of(&e))?
                .ok_or_else(|| End::Failed("omp opened a session without an id".into()))?;
            let on = self.pin_model(&session, &rule, [model, fallback], clock)?;
            progress(Progress::Model(on));
            session
        };
        Ok(prompt(&mut session, question, clock, progress))
    }

    /// Put the session on the first model omp takes. Ok(None): omp's own, never under a restriction.
    fn pin_model(
        &self,
        session: &Session<'_>,
        rule: &ModelRule,
        [model, fallback]: [Option<String>; 2],
        clock: &Clock<'_>,
    ) -> Result<Option<String>, End> {
        let Some(model) = model else { return Ok(None) };
        for wanted in std::iter::once(model).chain(fallback) {
            if session.set_model(&wanted, self.limits.session, || clock.runs()) {
                return Ok(Some(wanted));
            }
        }
        if rule.restricts() {
            return Err(End::Refused("omp refused the allowed model".into()));
        }
        Ok(None)
    }

    fn rule(&self) -> Result<ModelRule, End> {
        self.host
            .models()
            .ok_or_else(|| self.refuse("which models are allowed is not known"))
    }

    fn allowed(&self, rule: &ModelRule, asked: Option<&str>) -> Result<Option<String>, End> {
        rule.choose(asked)
            .map_err(|NoneAllowed(reason)| self.refuse(reason))
    }

    fn refuse(&self, reason: &str) -> End {
        self.host.refused(reason);
        End::Refused(reason.to_owned())
    }

    /// The running process, started now if there is none.
    fn side(&self) -> Result<Side, End> {
        let mut slot = locked(&self.side);
        if let Some(side) = slot.as_ref() {
            if !side.client.is_dead() {
                return Ok(side.clone());
            }
            // A connection can end before its process does.
            if !side.client.stop() {
                return Err(End::NotStarted(
                    "the process before could not be confirmed ended".into(),
                ));
            }
        }
        let number = slot.take().map_or(0, |side| side.number + 1);
        let (spawn, folder, release) = self.contained().map_err(End::NotStarted)?;
        let side = Side::new(number, spawn, folder, self.log.clone());
        side.client.release_after_start(release);
        {
            let mut current = locked(&self.current);
            if current.closed {
                // Never started, this only runs the release.
                side.client.stop();
                return Err(End::NotStarted("closed".into()));
            }
            current.client = Some(side.client.clone());
        }
        let side = slot.insert(side);
        // Ended by `close` or `restart` meanwhile, it starts nothing.
        side.client.start();
        let capabilities = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } },
        });
        match side.call(
            "initialize",
            capabilities,
            Some(self.limits.handshake),
            || true,
        ) {
            Ok(_) => Ok(side.clone()),
            Err(error) => {
                // Not confirmed: the next question asks again before it starts another.
                side.client.stop();
                Err(End::NotStarted(error.to_string()))
            }
        }
    }

    /// The start, in the sandbox the host names, and what to run once it started.
    fn contained(&self) -> Result<(AcpSpawn, StartFolder, sandbox::Release), String> {
        let start = self.host.launch()?.spawn().map_err(|e| e.to_string())?;
        let answer = self.host.sandbox(&start.spawn)?;
        let (spawn, release) = sandbox::contain(start.spawn, answer).map_err(|e| e.to_string())?;
        Ok((spawn, start.folder, release))
    }

    /// Open a session for `model` ahead of the next text-only question, unless a fitting one is
    /// there. Best effort: a failure only means the question opens its own. Returns at once while
    /// another call is at it.
    pub fn warm(&self, model: Option<&str>) {
        if self.warming.swap(true, Ordering::SeqCst) {
            return;
        }
        let _warming = Reset(&self.warming);
        let Some(rule) = self.host.models() else {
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
        let Ok(side) = self.side() else { return };
        let Ok(Some(session)) = side.open(&cwd, &[], self.limits.session, || true) else {
            return;
        };
        if let Some(model) = &model
            && !session.set_model(model, self.limits.session, || true)
        {
            return;
        }
        *locked(&self.spare) = Some(Spare {
            session: session.keep(),
            side: side.clone(),
            model,
            cwd,
            opened: SystemTime::now(),
        });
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
            .take_if(|s| s.side.number == side.number && self.fits(s, model, &cwd))
            .map(|s| s.session)
    }

    /// End the process; the next question starts a new one, with the settings and keys of then. A
    /// running question ends. True once the end is confirmed: until then nothing else may use the
    /// workspace, and no new process is started.
    pub fn restart(&self) -> bool {
        let client = locked(&self.current).client.clone();
        client.is_none_or(|client| client.stop())
    }

    /// End the process for good. As [`restart`](Self::restart), and nothing is started again.
    pub fn close(&self) -> bool {
        locked(&self.current).closed = true;
        self.restart()
    }
}

impl Drop for ShortAnswers {
    fn drop(&mut self) {
        self.close();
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
