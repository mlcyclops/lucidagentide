// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One turn of the chat on an omp that already runs: the text and thinking as they come, the tool
//! calls, the questions a person answers, Stop, and the end with its counts (port of a part of
//! `prompt`, `askUser`, `askExec`, `resolvePermission` and `cancel` in `desktop/acp_backend.ts`).
//!
//! Make a [`Turns`], give its [`handlers`](Turns::handlers) to the client, then [`run`](Turns::run)
//! one turn after the other. `run` blocks and reports events on its own thread;
//! [`answer`](Turns::answer) and [`stop`](Turns::stop) are called from any.
//!
//! A tool runs only when a person chose an option that allows it, or the [`Judge`] did, while its
//! turn runs. Every other end of a question refuses: no answer in time, Stop, the end of the turn,
//! an answer nobody offered. State and reply change under one lock, so after Stop no approval
//! leaves.

mod event;
mod question;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::step_text::StepTextJoiner;
use lucid_models::acp::{
    AcpClient, AcpError, Halves, Handlers, PieceJoiner, RequestOpts, Responder,
};
use serde_json::{Value, json};

pub use event::{TurnEvent, Usage};
pub use question::{Choice, Command, Meaning, Question};

use crate::turn_pending::{OpenCalls, pending_snapshot, settle_tool_call, track_tool_call};
use crate::util::{js_string, slice_utf16};
use question::Asked;

/// Open calls named in one [`TurnEvent::Slow`].
const PENDING_SHOWN: usize = 6;
/// UTF-16 units of an error in [`TurnEvent::NoResponse`].
const REASON_SHOWN: usize = 200;

/// Every lock here guards a value that is whole between two statements.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What omp wants to do.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Request<'a> {
    /// A tool call, as omp describes it.
    Tool(&'a Value),
    /// A tool omp asks about by a form: only its words.
    Form(&'a str),
}

/// What the rule says about a request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new verdict must be handled")]
pub enum Verdict {
    /// Allow this call without a question.
    Allow,
    /// Ask a person, with omp's own options.
    Ask,
    /// Ask a person about a command.
    AskCommand(Command),
    /// Refuse without a question.
    Refuse,
}

/// How a request was decided.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decided {
    /// By the rule: allowed or refused.
    Rule,
    /// Allowed earlier in this turn.
    Turn,
    /// By a person, with this option.
    Person(String),
    /// Refused: nobody answered in time.
    NoAnswer,
    /// Refused: Stop.
    Stopped,
    /// Refused: the turn ended, or none ran.
    NoTurn,
    /// Refused: omp took the question back.
    TakenBack,
    /// Refused: nothing that can be answered.
    NotUnderstood,
}

/// One decision, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Decision {
    /// Whether the tool may run.
    pub allowed: bool,
    /// How.
    pub how: Decided,
    /// What was asked.
    pub detail: String,
}

/// Decides what needs no person, and keeps what a person decided for good. Called on the thread that
/// reads omp, so it must not wait.
pub trait Judge: Send + Sync {
    /// What to do about `request`.
    fn judge(&self, request: Request<'_>) -> Verdict;
    /// A person chose [`Meaning::Program`] or [`Meaning::Everything`] for `command`.
    fn remember(&self, command: &Command, meaning: Meaning);
    /// Record a decision.
    fn record(&self, decision: &Decision);
}

/// The clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "tests shorten one over the default"
)]
pub struct Limits {
    /// How long a question waits for a person.
    pub answer: Duration,
    /// After how much silence [`TurnEvent::Slow`] is reported, and again.
    pub slow: Duration,
    /// How long omp may take to end a turn after Stop. Then its process is ended.
    pub stop: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            answer: Duration::from_mins(5),
            slow: Duration::from_mins(2),
            stop: Duration::from_secs(30),
        }
    }
}

/// What a turn is made of.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Prompt {
    /// omp's session.
    pub session: String,
    /// The blocks of `session/prompt`.
    pub blocks: Vec<Value>,
    /// The model the session is on, for the end; empty: not known.
    pub model: String,
    /// The folder a relative path of a tool belongs to.
    pub workspace: String,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TurnEnd {
    /// The whole answer.
    pub text: String,
    /// omp's reason.
    pub stop_reason: Option<String>,
    /// What failed: [`AcpError::Agent`] when omp said so itself, else the connection.
    pub error: Option<AcpError>,
    /// Whether there was output and nothing failed.
    pub ok: bool,
    /// The last counts.
    pub usage: Option<Usage>,
    /// From the prompt to the first text or thinking.
    pub first_output: Option<Duration>,
    /// From the prompt to the end.
    pub took: Duration,
}

/// A turn runs already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AlreadyRunning;

impl fmt::Display for AlreadyRunning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A chat turn is already running")
    }
}

impl std::error::Error for AlreadyRunning {}

/// What [`Turns::run`] wakes up for when nothing comes.
#[derive(Debug, Clone, Copy)]
enum Wake {
    Question,
    Silence,
    Stop,
}

enum Item {
    Event(TurnEvent),
    Reply(Result<Value, AcpError>),
}

/// A question that waits.
struct Parked {
    question: Question,
    asked: Asked,
    responder: Responder,
    until: Instant,
}

/// The turn that runs.
struct Live {
    client: AcpClient,
    session: String,
    workspace: String,
    items: Sender<Item>,
    /// When Stop came.
    stopped: Option<Instant>,
    parked: Vec<Parked>,
    /// Programs allowed until the end of the turn.
    programs: HashSet<String>,
    /// Commands without a program are allowed until the end of the turn.
    compounds: bool,
    calls: OpenCalls,
    /// Kind and title of each call as omp announced it, by its id.
    announced: HashMap<String, [Value; 2]>,
    started: Instant,
    steps: StepTextJoiner,
    text_halves: PieceJoiner,
    thought_halves: PieceJoiner,
}

impl Live {
    fn send(&self, event: TurnEvent) {
        // The turn ends only after this was read, or nobody wants it.
        let _ = self.items.send(Item::Event(event));
    }

    /// Milliseconds of this turn, the clock of the open calls.
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    fn update(&mut self, update: &Value, halves: Option<Halves>) {
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        let text = (update["content"]["type"] == "text")
            .then(|| update["content"]["text"].as_str())
            .flatten();
        match (kind, text) {
            ("agent_message_chunk", Some(text)) => {
                let text = self.text_halves.push(text, halves);
                let text = self.steps.text(&text);
                self.send(TurnEvent::Token(text));
            }
            ("agent_thought_chunk", Some(text)) => {
                let text = self.thought_halves.push(text, halves);
                self.send(TurnEvent::Thinking(text));
            }
            ("tool_call", _) => self.call(update),
            ("tool_call_update", _) => self.call_update(update),
            ("usage_update", _) => self.send(TurnEvent::Usage(event::usage(update))),
            _ => {}
        }
    }

    fn call(&mut self, update: &Value) {
        if let Some(id) = update["toolCallId"].as_str() {
            let known = [update["kind"].clone(), update["title"].clone()];
            self.announced.insert(id.to_owned(), known);
        }
        self.steps.tool();
        let now = self.now();
        track_tool_call(&mut self.calls, update, now);
        let workspace = &self.workspace;
        let Some(step) = event::tool_step(update, &|p| resolve(workspace, p)) else {
            return;
        };
        let TurnEvent::Tool { id, name, .. } = &step else {
            return;
        };
        // Arrived finished: no update will end it.
        let ended =
            id.clone()
                .filter(|id| !self.calls.contains(id))
                .map(|id| TurnEvent::ToolEnded {
                    id,
                    name: if update["kind"].is_null() {
                        "tool".into()
                    } else {
                        name.clone()
                    },
                    ok: update["status"] == "completed",
                    elapsed: Duration::ZERO,
                });
        self.send(step);
        if let Some(ended) = ended {
            self.send(ended);
        }
    }

    fn call_update(&mut self, update: &Value) {
        if let Some(id) = update["toolCallId"].as_str().filter(|id| !id.is_empty()) {
            let since = self.calls.get(id).map(|call| call.started_at);
            settle_tool_call(&mut self.calls, update);
            if let Some(since) = since
                && !self.calls.contains(id)
            {
                self.send(TurnEvent::ToolEnded {
                    id: id.to_owned(),
                    name: event::ended_name(update),
                    ok: update["status"] == "completed",
                    elapsed: Duration::try_from_secs_f64((self.now() - since) / 1000.0)
                        .unwrap_or_default(),
                });
            }
        }
        if let Some(failed) = event::tool_failed(update) {
            self.send(failed);
        }
    }

    fn allowed_for_turn(&self, command: &Command) -> bool {
        !command.always_ask
            && match &command.program {
                Some(program) => self.programs.contains(program),
                None => self.compounds,
            }
    }

    fn take(&mut self, id: &str) -> Option<Parked> {
        let at = self.parked.iter().position(|p| p.question.id == id)?;
        Some(self.parked.remove(at))
    }
}

/// `absWorkspacePath`: a relative path belongs to the workspace.
fn resolve(workspace: &str, path: &str) -> String {
    let b = path.as_bytes();
    let starts = |p: &str| b.len() >= p.len() && b[..p.len()].eq_ignore_ascii_case(p.as_bytes());
    let drive =
        b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    let home = b.len() > 1 && b[0] == b'~' && matches!(b[1], b'/' | b'\\');
    let absolute = ["file://", "http://", "https://", "/", r"\\"]
        .iter()
        .any(|p| starts(p));
    if path.is_empty() || absolute || drive || home {
        return path.to_owned();
    }
    lucid_base::repo_root::join_path(&[workspace, path])
}

struct Inner {
    judge: Box<dyn Judge>,
    limits: Limits,
    /// Questions so far, for their ids.
    asked: Mutex<u64>,
    live: Mutex<Option<Live>>,
}

/// Runs the turns of one omp, one at a time. Clones share them.
#[derive(Clone)]
pub struct Turns {
    inner: Arc<Inner>,
}

impl fmt::Debug for Turns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Turns")
            .field("limits", &self.inner.limits)
            .field("running", &locked(&self.inner.live).is_some())
            .finish_non_exhaustive()
    }
}

impl Inner {
    /// Refuse a question that was taken out of the turn.
    fn refuse(&self, parked: Parked, how: Decided) {
        let reply = parked.asked.refuse(&parked.question);
        parked.responder.respond(reply);
        self.judge.record(&Decision {
            allowed: false,
            how,
            detail: parked.question.detail,
        });
    }

    fn request(&self, method: &str, params: &Value, responder: Responder) {
        let refusal = if method == "elicitation/create" {
            question::declined()
        } else {
            question::cancelled()
        };
        let Some(mut asked) = Asked::read(method, params) else {
            if matches!(method, "session/request_permission" | "elicitation/create") {
                responder.respond(refusal);
                self.judge.record(&Decision {
                    allowed: false,
                    how: Decided::NotUnderstood,
                    detail: method.to_owned(),
                });
            } else {
                responder.fail("this client does not handle that request");
            }
            return;
        };
        if let Some(live) = locked(&self.live).as_ref() {
            asked.describe(&live.announced);
        }
        let verdict = self.judge.judge(match &asked {
            Asked::Permission { tool_call, .. } => Request::Tool(tool_call),
            Asked::Form { message, .. } => Request::Form(message),
        });
        let verdict = match verdict {
            // A program without a name cannot be allowed by name.
            Verdict::AskCommand(command)
                if command
                    .program
                    .as_ref()
                    .is_some_and(|p| p.trim().is_empty()) =>
            {
                Verdict::AskCommand(Command {
                    program: None,
                    always_ask: true,
                    ..command
                })
            }
            other => other,
        };
        let command = match &verdict {
            Verdict::AskCommand(command) => Some(command.clone()),
            _ => None,
        };
        let mut question = asked.question(String::new(), command);
        let detail = question.detail.clone();
        let mut live = locked(&self.live);
        let of_this_turn = live
            .as_mut()
            .filter(|live| params["sessionId"].as_str() == Some(&live.session));
        let (reply, allowed, how) = match (of_this_turn, verdict) {
            (None, _) => (refusal, false, Decided::NoTurn),
            (Some(live), _) if live.stopped.is_some() => (refusal, false, Decided::Stopped),
            (_, Verdict::Refuse) => (refusal, false, Decided::Rule),
            (_, Verdict::Allow) => (asked.allow_once(), true, Decided::Rule),
            (Some(live), Verdict::AskCommand(command)) if live.allowed_for_turn(&command) => {
                (asked.allow_once(), true, Decided::Turn)
            }
            (Some(live), Verdict::Ask | Verdict::AskCommand(_)) => {
                let mut number = locked(&self.asked);
                *number += 1;
                question.id = format!("perm_{number}");
                live.send(TurnEvent::Question(question.clone()));
                live.parked.push(Parked {
                    question,
                    asked,
                    responder,
                    until: Instant::now() + self.limits.answer,
                });
                return;
            }
        };
        responder.respond(reply);
        drop(live);
        self.judge.record(&Decision {
            allowed,
            how,
            detail,
        });
    }

    /// omp withdrew a request it sent.
    fn taken_back(&self, request: &Value) {
        let parked = {
            let mut live = locked(&self.live);
            let Some(live) = live.as_mut() else { return };
            let Some(at) = live.parked.iter().position(|p| p.responder.id() == request) else {
                return;
            };
            let parked = live.parked.remove(at);
            live.send(TurnEvent::QuestionGone(parked.question.id.clone()));
            parked
        };
        self.refuse(parked, Decided::TakenBack);
    }

    /// Refuse the questions nobody answered in time.
    fn expire(&self) {
        let now = Instant::now();
        let late: Vec<Parked> = {
            let mut live = locked(&self.live);
            let Some(live) = live.as_mut() else { return };
            let (late, waiting) = std::mem::take(&mut live.parked)
                .into_iter()
                .partition(|p| p.until <= now);
            live.parked = waiting;
            late
        };
        for parked in late {
            self.refuse(parked, Decided::NoAnswer);
        }
    }
}

/// Ends the turn that runs, also after a panic: nothing waits on it any more.
struct Running<'a> {
    inner: &'a Inner,
    over: &'a AtomicBool,
    /// omp may still work on it.
    replied: bool,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        let Some(live) = locked(&self.inner.live).take() else {
            return;
        };
        if !self.replied {
            let params = json!({ "sessionId": live.session });
            live.client.notify("session/cancel", Some(params));
        }
        for parked in live.parked {
            self.inner.refuse(parked, Decided::NoTurn);
        }
    }
}

/// What the running turn adds up.
struct Tally {
    model: String,
    text: String,
    output: bool,
    usage: Option<Usage>,
    sent: Instant,
    first_output: Option<Duration>,
}

impl Tally {
    fn add(&mut self, event: &TurnEvent) {
        match event {
            TurnEvent::Token(text) => {
                self.text.push_str(text);
                self.output = true;
            }
            TurnEvent::Thinking(_) | TurnEvent::Tool { .. } => self.output = true,
            TurnEvent::Usage(usage) => self.usage = Some(usage.clone()),
            _ => {}
        }
        if matches!(event, TurnEvent::Token(_) | TurnEvent::Thinking(_)) {
            self.first_output.get_or_insert_with(|| self.sent.elapsed());
        }
    }

    /// The last events, and the end.
    fn end(self, reply: Result<Value, AcpError>, tell: &mut dyn FnMut(TurnEvent)) -> TurnEnd {
        let (stop_reason, error) = match reply {
            Ok(result) => {
                let reason = Some(&result["stopReason"]).filter(|r| !r.is_null());
                (reason.map(js_string).filter(|r| !r.is_empty()), None)
            }
            Err(error) => (None, Some(error)),
        };
        let said = error.as_ref().map(ToString::to_string);
        if !self.output {
            tell(TurnEvent::NoResponse {
                model: self.model.clone(),
                stop_reason: stop_reason.clone(),
                reason: said
                    .as_deref()
                    .map(|e| slice_utf16(e, REASON_SHOWN).to_owned()),
            });
        } else if let Some(error) = &said {
            // Said in the window, and no part of the answer.
            tell(TurnEvent::Token(format!("\n[agent unavailable: {error}]")));
        }
        tell(TurnEvent::Done {
            text: self.text.clone(),
            model: self.model,
        });
        TurnEnd {
            ok: self.output && error.is_none(),
            text: self.text,
            stop_reason,
            error,
            usage: self.usage,
            first_output: self.first_output,
            took: self.sent.elapsed(),
        }
    }
}

impl Turns {
    /// No turn runs yet.
    pub fn new(judge: Box<dyn Judge>, limits: Limits) -> Self {
        Self {
            inner: Arc::new(Inner {
                judge,
                limits,
                asked: Mutex::new(0),
                live: Mutex::new(None),
            }),
        }
    }

    /// What the client of this omp has to be made with.
    pub fn handlers(&self) -> Handlers {
        let halves = Arc::new(Mutex::new(None));
        let found = Arc::clone(&halves);
        let (updates, requests) = (Arc::clone(&self.inner), Arc::clone(&self.inner));
        Handlers {
            on_halves: Box::new(move |halves| *locked(&found) = Some(halves)),
            on_notify: Box::new(move |method, params| {
                let halves = locked(&halves).take();
                match method {
                    "session/update" => {
                        if let Some(live) = locked(&updates.live).as_mut()
                            && params["sessionId"].as_str() == Some(&live.session)
                        {
                            live.update(&params["update"], halves);
                        }
                    }
                    "$/cancel_request" => updates.taken_back(&params["requestId"]),
                    _ => {}
                }
            }),
            on_request: Box::new(move |method, params, responder| {
                requests.request(method, params, responder);
            }),
            ..Handlers::default()
        }
    }

    /// Run one turn and wait for its end. `observer` hears every event on this thread, the last one
    /// [`TurnEvent::Done`]; once it breaks it hears nothing more, and the turn goes on.
    ///
    /// # Errors
    /// [`AlreadyRunning`], and nothing was sent.
    pub fn run(
        &self,
        client: &AcpClient,
        prompt: Prompt,
        mut observer: impl FnMut(&TurnEvent) -> ControlFlow<()>,
    ) -> Result<TurnEnd, AlreadyRunning> {
        let (items, inbox) = mpsc::channel();
        let sent = Instant::now();
        let params = json!({ "sessionId": prompt.session, "prompt": prompt.blocks });
        let reply = {
            let mut live = locked(&self.inner.live);
            if live.is_some() {
                return Err(AlreadyRunning);
            }
            *live = Some(Live {
                client: client.clone(),
                session: prompt.session.clone(),
                workspace: prompt.workspace,
                items: items.clone(),
                stopped: None,
                parked: Vec::new(),
                programs: HashSet::new(),
                compounds: false,
                calls: OpenCalls::default(),
                announced: HashMap::new(),
                started: sent,
                steps: StepTextJoiner::new(),
                text_halves: PieceJoiner::default(),
                thought_halves: PieceJoiner::default(),
            });
            // Under the lock, so that Stop comes before this turn is there or after its prompt.
            client.request("session/prompt", Some(params), RequestOpts::default())
        };
        let over = AtomicBool::new(false);
        let mut tally = Tally {
            model: prompt.model,
            text: String::new(),
            output: false,
            usage: None,
            sent,
            first_output: None,
        };
        let mut watching = true;
        let mut tell = |event: TurnEvent| {
            if watching && observer(&event).is_break() {
                watching = false;
            }
        };
        let end = thread::scope(|scope| {
            let mut running = Running {
                inner: &self.inner,
                over: &over,
                replied: false,
            };
            scope.spawn(|| {
                let reply = reply.wait_while(|| !over.load(Ordering::SeqCst));
                // The reader hands on what came before a reply first, so this is the last item.
                let _ = items.send(Item::Reply(reply));
            });
            let mut last = Instant::now();
            let reply = loop {
                let (wait, why) = self.next_wake(last);
                match inbox.recv_timeout(wait) {
                    Ok(Item::Reply(reply)) => break reply,
                    Ok(Item::Event(event)) => {
                        last = Instant::now();
                        tally.add(&event);
                        tell(event);
                    }
                    Err(RecvTimeoutError::Timeout) => match why {
                        Wake::Question => {
                            self.inner.expire();
                            last = Instant::now();
                        }
                        Wake::Silence => tell(self.slow(last)),
                        // It ends the wait for the reply too; the caller finds a dead client.
                        Wake::Stop => {
                            client.stop();
                        }
                    },
                    Err(RecvTimeoutError::Disconnected) => {
                        unreachable!("this scope holds a sender")
                    }
                }
            };
            running.replied = true;
            let halves = self.last_halves();
            drop(running);
            for event in halves {
                tally.add(&event);
                tell(event);
            }
            tally.end(reply, &mut tell)
        });
        Ok(end)
    }

    /// How long to wait for the next event, and what is due then. A person who thinks is no
    /// silence.
    fn next_wake(&self, last: Instant) -> (Duration, Wake) {
        let live = locked(&self.inner.live);
        if let Some(stopped) = live.as_ref().and_then(|live| live.stopped) {
            let left = self.inner.limits.stop.saturating_sub(stopped.elapsed());
            return (left, Wake::Stop);
        }
        let question = live
            .iter()
            .flat_map(|live| &live.parked)
            .map(|p| p.until)
            .min();
        if let Some(until) = question {
            return (
                until.saturating_duration_since(Instant::now()),
                Wake::Question,
            );
        }
        let slow = self.inner.limits.slow;
        // Reported once per `slow`, counted from the last event.
        let waited = last.elapsed();
        let rounds = waited.as_nanos() / slow.as_nanos().max(1) + 1;
        let next = slow.saturating_mul(u32::try_from(rounds).unwrap_or(u32::MAX));
        (next.saturating_sub(waited), Wake::Silence)
    }

    fn slow(&self, last: Instant) -> TurnEvent {
        let live = locked(&self.inner.live);
        let pending = live.as_ref().map(|live| {
            pending_snapshot(&live.calls, live.now(), PENDING_SHOWN)
                .into_iter()
                .map(|p| p.label)
                .collect()
        });
        TurnEvent::Slow {
            waited: last.elapsed(),
            pending: pending.unwrap_or_default(),
        }
    }

    /// A text that ended in half an emoji shows U+FFFD for it.
    fn last_halves(&self) -> Vec<TurnEvent> {
        let mut live = locked(&self.inner.live);
        let Some(live) = live.as_mut() else {
            return Vec::new();
        };
        let thought = live.thought_halves.finish().map(TurnEvent::Thinking);
        let text = live.text_halves.finish().map(TurnEvent::Token);
        thought.into_iter().chain(text).collect()
    }

    /// Give a person's answer to the question `id`; None refuses. False, and nothing happens, when
    /// that question does not wait (any more) or does not offer `choice`.
    pub fn answer(&self, id: &str, choice: Option<&str>) -> bool {
        let mut slot = locked(&self.inner.live);
        let Some(live) = slot.as_mut() else {
            return false;
        };
        // Out of time, even if nobody has said so yet.
        let waits = |p: &&Parked| p.question.id == id && p.until > Instant::now();
        let Some(asked) = live.parked.iter().find(waits) else {
            return false;
        };
        let choice = match choice.filter(|c| !c.is_empty()) {
            None => None,
            Some(wanted) => match asked.question.choices.iter().find(|c| c.id == wanted) {
                Some(choice) => Some(choice.clone()),
                None => return false,
            },
        };
        let Some(parked) = live.take(id) else {
            return false;
        };
        let Parked {
            question,
            asked,
            responder,
            ..
        } = parked;
        let command = question.command.as_ref();
        let meaning = choice.as_ref().map_or(Meaning::Refuse, |c| c.meaning);
        if let (Meaning::Turn, Some(command)) = (meaning, command) {
            match &command.program {
                Some(program) => {
                    live.programs.insert(program.clone());
                }
                None => live.compounds = true,
            }
        }
        responder.respond(match &choice {
            Some(choice) => asked.reply(&question, choice),
            None => asked.refuse(&question),
        });
        drop(slot);
        if let (Meaning::Program | Meaning::Everything, Some(command)) = (meaning, command) {
            self.inner.judge.remember(command, meaning);
        }
        self.inner.judge.record(&Decision {
            allowed: meaning != Meaning::Refuse,
            how: Decided::Person(choice.map(|c| c.id).unwrap_or_default()),
            detail: question.detail,
        });
        true
    }

    /// Stop the turn: omp ends it, every open question is refused, and so is every later one. The
    /// turn is over once `run` returns. False when none runs.
    pub fn stop(&self) -> bool {
        let refused = {
            let mut live = locked(&self.inner.live);
            let Some(live) = live.as_mut() else {
                return false;
            };
            live.stopped.get_or_insert_with(Instant::now);
            let params = json!({ "sessionId": live.session });
            live.client.notify("session/cancel", Some(params));
            std::mem::take(&mut live.parked)
        };
        for parked in refused {
            self.inner.refuse(parked, Decided::Stopped);
        }
        true
    }
}
