// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One turn of the chat on an omp that already runs: the text and thinking as they come, the tool
//! calls, the questions a person answers, Stop, and the end with its counts (port of a part of
//! `prompt`, `askUser`, `askExec`, `resolvePermission` and `cancel` in `desktop/acp_backend.ts`).
//!
//! Make a [`Turns`], give its [`handlers`](Turns::handlers) to the start of omp
//! ([`lucid_models::omp_start`]), then [`run`](Turns::run) one turn after the other. `run` blocks and reports events on its own thread;
//! [`answer`](Turns::answer) and [`stop`](Turns::stop) are called from any.
//!
//! A tool runs only when a person chose an option that allows it, or the [`Judge`] did, while its
//! turn runs. Every other end of a question refuses: no answer in time, Stop, the end of the turn,
//! an answer nobody offered. State and reply change under one lock, so after Stop no approval
//! leaves.
//!
//! A person sees what would run as omp sent it: the tool, every argument, the folder. What omp does
//! not say is said so, and a request that shows nothing is refused.
//!
//! The clocks run on a thread of their own, so a window that hangs keeps no question open and no
//! omp alive.

mod asked;
mod browser;
mod dial;
mod event;
mod inbox;
mod own_settings;
mod places;
mod question;
mod rule;
mod text;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasher as _, RandomState};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::step_text::StepTextJoiner;
use lucid_models::acp::{
    AcpClient, AcpError, Halves, Handlers, Pending, PieceJoiner, RequestOpts, Responder,
};
use lucid_models::omp_start::Omp;
use serde_json::{Value, json};

pub use dial::{GoalStop, StopRule};
pub use event::{TurnEvent, Usage};
pub use own_settings::{CHANGES_SETTINGS, MAY_CHANGE_SETTINGS};
pub use question::{Argument, Choice, Command, Folder, Meaning, Question, Site};
pub use rule::{CONFINED, NOBODY, Network, Policy, Rules, WebRule, WebTarget};
pub use text::Text;

use crate::turn_pending::{
    OpenCalls, PendingView, pending_snapshot, settle_tool_call, track_tool_call,
};
use crate::util::{js_string, slice_utf16};
use asked::{Announced, Asked};
use inbox::{Inbox, Item};

/// Open calls named in one [`TurnEvent::Slow`].
const PENDING_SHOWN: usize = 6;
/// UTF-16 units of an error in [`TurnEvent::NoResponse`].
const REASON_SHOWN: usize = 200;
/// A clock set further than this does not end.
const FOREVER: Duration = Duration::from_hours(24 * 365);
/// The clocks of a turn look no more often than this for a limit that is shorter.
const SHORTEST_SLEEP: Duration = Duration::from_millis(20);

/// Every lock here guards a value that is whole between two statements.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What omp wants to do, for the rule. Whichever way omp asked, the fields mean the same.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Request<'a> {
    /// omp's session.
    pub session: &'a str,
    /// The exact name of the tool; None when omp does not say it, or says two.
    pub tool: Option<&'a str>,
    /// Every name omp gives the tool, also when they differ.
    pub names: &'a [String],
    /// omp's kind of the tool.
    pub kind: Option<&'a str>,
    /// Whether omp announced this call before it asked. Not so for a call another tool makes.
    pub announced: bool,
    /// The arguments; None when omp does not give them.
    pub arguments: Option<&'a Value>,
    /// The title of the call. THE AGENT MAY HAVE WRITTEN IT: never decide by it.
    pub agents_title: Option<&'a str>,
    /// omp's own description of the call. It quotes the arguments.
    pub description: Option<&'a str>,
    /// omp asks whether its plan may start, which is no call of a tool.
    pub plan: bool,
    /// Set when omp tells the call in its own words only: a form, or a card with no title or kind of the call.
    pub worded: Option<Words>,
    /// The tool call as the permission request carries it, with nothing filled in from its announcement: for a
    /// rule that classifies the request itself, by its own kind and every path it names. None for a form.
    pub call: Option<&'a Value>,
}

/// Whether the words omp asks with are all there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "whole or not")]
pub enum Words {
    /// Nothing is left out.
    Whole,
    /// omp left a part out.
    Cut,
}

impl<'a> Request<'a> {
    /// A request of `session` about which omp said nothing more.
    pub fn new(session: &'a str) -> Self {
        Self {
            session,
            tool: None,
            names: &[],
            kind: None,
            announced: false,
            arguments: None,
            agents_title: None,
            description: None,
            plan: false,
            worded: None,
            call: None,
        }
    }
}

/// What a person allowed until the end of the turn, in the folder and with the variables of the call it was given for:
/// the same command does something else with others.
struct Grant {
    place: [Option<Value>; 2],
    of: Granted,
}

enum Granted {
    /// Commands that start only these programs and reach no further than this rank.
    Programs(HashSet<String>, u8),
    /// This very call again: its programs cannot be told.
    Call(Option<Value>),
    /// Whatever else this agent does in the debugger's session and starts no program, as an expression or a breakpoint.
    DebugSession(Option<String>),
}

/// Whether a call of the debugger starts a program under it; `None` for a call of another tool.
fn starts_debugging(tool: Option<&str>, arguments: Option<&Value>) -> Option<bool> {
    let action = || {
        arguments
            .and_then(|a| a["action"].as_str())
            .unwrap_or_default()
    };
    (tool == Some("debug")).then(|| {
        ["launch", "attach"]
            .iter()
            .any(|start| action().eq_ignore_ascii_case(start))
    })
}

/// Whether text is run as a program by a debugger: its `shell`, `!`, `|`, `pipe`, `platform shell`, `python` and
/// other commands that run one or start the debuggee again, and a call that starts one from inside it. Over-asks for a
/// variable so named. As `DEBUGGER_RUNS` of `desktop/exec_policy.ts`.
fn runs_a_program(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let command = lower
        .split(|c: char| c.is_whitespace() || c == ';' || c == '(')
        .any(|word| {
            if let Some(rest) = word.strip_prefix(['!', '|']) {
                return !rest.starts_with('=');
            }
            let end = word.find(|c| !part(c)).unwrap_or(word.len());
            let (name, rest) = word.split_at(end);
            !rest.starts_with(['.', '[', ']'])
                && (matches!(
                    name,
                    "pi" | "make"
                        | "guile"
                        | "gu"
                        | "platform"
                        | "script"
                        | "source"
                        | "eval"
                        | "run"
                        | "r"
                ) || ["she", "pip", "py", "start"]
                    .iter()
                    .any(|start| name.starts_with(start))
                    || word.starts_with("interpreter-exec"))
        });
    // `$_shell("…")` and its kin, anywhere in an expression.
    let inside = lower.match_indices("$_").any(|(at, mark)| {
        let rest = lower.get(at + mark.len()..).unwrap_or_default();
        rest.split(|c| !part(c))
            .next()
            .is_some_and(|name| name.contains("shell"))
    });
    command
        || inside
        || lower.split(|c| !part(c)).any(|name| {
            matches!(
                name,
                "system" | "popen" | "subprocess" | "__import__" | "child_process"
            ) || ["execl", "execv", "posix_spawn", "spawn"]
                .iter()
                .any(|start| name.starts_with(start))
        })
}

/// Whether a call in a debugger's session may start a program: it is then asked about, whatever was allowed of the
/// session. A request of the adapter's own can do anything.
fn debugger_starts(arguments: Option<&Value>) -> bool {
    let Some(arguments) = arguments else {
        return false;
    };
    arguments["action"]
        .as_str()
        .is_some_and(|action| action.eq_ignore_ascii_case("custom_request"))
        || ["expression", "condition", "hit_condition"]
            .iter()
            .any(|key| arguments[*key].as_str().is_some_and(runs_a_program))
}

impl Grant {
    fn place(arguments: Option<&Value>) -> [Option<&Value>; 2] {
        ["cwd", "env"].map(|key| arguments?.get(key))
    }

    fn of(command: &Command, arguments: Option<&Value>) -> Self {
        Self {
            place: Self::place(arguments).map(Option::<&Value>::cloned),
            of: if command.programs.is_empty() {
                Granted::Call(arguments.cloned())
            } else {
                let programs = command.programs.iter().cloned().collect();
                Granted::Programs(programs, command.reach)
            },
        }
    }

    fn covers(&self, command: &Command, asked: &Asked) -> bool {
        let arguments = asked.arguments.as_ref();
        if let Granted::DebugSession(agent) = &self.of {
            return *agent == asked.agent
                && starts_debugging(asked.tool.as_deref(), arguments) == Some(false)
                && !debugger_starts(arguments);
        }
        if Self::place(arguments) != self.place.each_ref().map(Option::as_ref) {
            return false;
        }
        match &self.of {
            Granted::DebugSession(_) => true,
            Granted::Programs(programs, reach) => {
                !command.programs.is_empty()
                    && command.reach <= *reach
                    && command.programs.iter().all(|p| programs.contains(p))
            }
            Granted::Call(call) => call.is_some() && call.as_ref() == arguments,
        }
    }
}

/// What the rule says about a request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new verdict must be handled")]
pub enum Verdict {
    /// Allow this call without a question.
    Allow {
        /// Why, for the log. Without a reason a person is asked.
        reason: String,
    },
    /// Ask a person, with omp's own options.
    Ask,
    /// Ask a person about a command.
    AskCommand(Command),
    /// Ask a person about a site.
    AskSite {
        /// The site.
        site: Site,
        /// The call does more than visit it: once the site is allowed, ask about the call too.
        confirm: bool,
    },
    /// Ask a person about a folder for good.
    AskFolder(Folder),
    /// Refuse without a question.
    Refuse {
        /// Why, for the log.
        reason: String,
    },
}

/// How a request was decided.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Decided {
    /// By the rule, for this reason: allowed or refused.
    Rule(String),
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
    /// Refused: the person's answer counts for longer, and could not be saved, for this reason.
    NotSaved(String),
    /// Refused: nothing that can be shown and answered, for this reason.
    NotUnderstood(String),
    /// Not allowed: omp was gone before it could be told.
    NotDelivered,
}

/// One decision, for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Decision {
    /// Whether omp was told that the tool may run.
    pub allowed: bool,
    /// How.
    pub how: Decided,
    /// What it was about, as a person would see it; None when that could not be shown.
    pub question: Option<Question>,
}

/// Decides what needs no person, and keeps what a person decided for good. Only a request of the turn
/// that runs gets here.
pub trait Judge: Send + Sync {
    /// What to do about `request`. Called on the thread that reads omp, so it must not wait.
    fn judge(&self, request: Request<'_>) -> Verdict;
    /// Whether the organization's policy denies a program of `command` as it stands now.
    fn denied_now(&self, _command: &Command) -> bool {
        false
    }
    /// Keep the answer `meaning` to `question`, which counts for longer than the turn. Called on the
    /// thread of the answer, before omp hears of it.
    ///
    /// # Errors
    /// It was not kept, for this reason. The call is refused then.
    fn remember(&self, question: &Question, meaning: Meaning) -> Result<(), String>;
    /// Record a decision.
    fn record(&self, decision: &Decision);
    /// The request [`Self::judge`] just said to ask about waits as `question`. Called on the same thread, before
    /// anyone can answer it.
    fn parked(&self, _question: &Question) {}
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

/// Who waits for the decision about a call.
enum Reply {
    Omp(Responder),
    Caller(Caller),
}

/// The caller of [`Turns::decide`]. It hears once, and no when nobody answers it.
struct Caller {
    /// No id a request of omp can have.
    id: Value,
    done: Option<Box<dyn FnOnce(bool) + Send>>,
}

impl Drop for Caller {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            done(false);
        }
    }
}

impl Reply {
    fn id(&self) -> &Value {
        match self {
            Self::Omp(responder) => responder.id(),
            Self::Caller(caller) => &caller.id,
        }
    }

    /// False: nobody heard it.
    fn respond(self, outcome: Value) -> bool {
        match self {
            Self::Omp(responder) => responder.respond(outcome),
            Self::Caller(mut caller) => {
                let allowed = outcome["outcome"]["optionId"] == ALLOW;
                if let Some(done) = caller.done.take() {
                    done(allowed);
                }
                true
            }
        }
    }
}

/// The options of a call omp does not ask about itself.
const ALLOW: &str = "allow";
const REJECT: &str = "reject";

/// The id of [`Turns::decide`] as a request has one.
fn call_id(id: &str) -> Value {
    json!({ "call": id })
}

/// A question that waits.
struct Parked {
    question: Question,
    asked: Asked,
    reply: Reply,
    /// Once this one is allowed, the call itself is asked about.
    confirm: bool,
    until: Instant,
}

/// The turn that runs.
struct Live {
    client: AcpClient,
    session: String,
    workspace: String,
    inbox: Arc<Inbox>,
    /// When Stop came.
    stopped: Option<Instant>,
    /// omp's reply is in: nothing more belongs to this turn.
    over: bool,
    /// Nobody waits for the reply, and it still has to come before another turn.
    abandoned: bool,
    /// Since when nothing happened.
    quiet_since: Instant,
    parked: Vec<Parked>,
    /// What was allowed until the end of the turn.
    grants: Vec<Grant>,
    calls: OpenCalls,
    /// The open calls as omp announced them, by their ids.
    announced: HashMap<String, Announced>,
    started: Instant,
    steps: StepTextJoiner,
    text_halves: PieceJoiner,
    thought_halves: PieceJoiner,
}

impl Live {
    /// What the answer `meaning` to `asked` covers of the rest of the turn.
    fn allowed(&mut self, asked: &Asked, command: Option<&Command>, meaning: Meaning) {
        let debugging = starts_debugging(asked.tool.as_deref(), asked.arguments.as_ref());
        // A new program under the debugger is a new session: what was allowed of the last one does not cover it.
        if meaning != Meaning::Refuse && debugging == Some(true) {
            self.grants
                .retain(|g| !matches!(g.of, Granted::DebugSession(_)));
        }
        if let (Meaning::Turn, Some(command)) = (meaning, command)
            && !command.always_ask
        {
            self.grants
                .push(Grant::of(command, asked.arguments.as_ref()));
            if debugging == Some(true)
                || (debugging == Some(false) && !debugger_starts(asked.arguments.as_ref()))
            {
                self.grants.push(Grant {
                    place: [None, None],
                    of: Granted::DebugSession(asked.agent.clone()),
                });
            }
        }
    }

    fn send(&mut self, event: TurnEvent) {
        self.quiet_since = Instant::now();
        self.inbox.push(Item::Event(event));
    }

    /// Take the questions `which` names out of the turn, and tell the window.
    fn withdraw(&mut self, which: impl Fn(&Parked) -> bool) -> Vec<Parked> {
        let (gone, waiting): (Vec<_>, _) = std::mem::take(&mut self.parked)
            .into_iter()
            .partition(which);
        self.parked = waiting;
        for parked in &gone {
            self.send(TurnEvent::QuestionGone(parked.question.id.clone()));
        }
        gone
    }

    /// Ask omp to end the turn. The open questions still have to be refused.
    fn stop(&mut self) -> Vec<Parked> {
        self.stopped.get_or_insert_with(Instant::now);
        let params = json!({ "sessionId": self.session });
        self.client.notify("session/cancel", Some(params));
        self.withdraw(|_| true)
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
        self.steps.tool();
        let now = self.now();
        track_tool_call(&mut self.calls, update, now);
        if let Some(id) = update["toolCallId"].as_str()
            && self.calls.contains(id)
        {
            self.announced
                .insert(id.to_owned(), Announced::read(update));
        }
        let workspace = &self.workspace;
        let Some(step) = event::tool_step(update, &|p| workspace_path(workspace, p)) else {
            return;
        };
        let TurnEvent::Tool {
            id, name, tasks, ..
        } = &step
        else {
            return;
        };
        let handed_over = !tasks.is_empty();
        // Arrived finished: no update will end it.
        let ended = id
            .clone()
            .filter(|id| !handed_over && !self.calls.contains(id))
            .map(|id| TurnEvent::ToolEnded {
                id,
                name: if update["kind"].is_null() {
                    "tool".into()
                } else {
                    name.clone()
                },
                ok: update["status"] == "completed",
                elapsed: Duration::ZERO,
                window: None,
            });
        self.send(step);
        if let Some(ended) = ended {
            self.send(ended);
        }
        if !handed_over {
            self.send(TurnEvent::Called(Box::new(update.clone())));
        }
    }

    fn call_update(&mut self, update: &Value) {
        if let Some(id) = update["toolCallId"].as_str().filter(|id| !id.is_empty()) {
            let since = self.calls.get(id).map(|call| call.started_at);
            settle_tool_call(&mut self.calls, update);
            if let Some(since) = since
                && !self.calls.contains(id)
            {
                self.announced.remove(id);
                self.send(TurnEvent::ToolEnded {
                    id: id.to_owned(),
                    name: event::ended_name(update),
                    ok: update["status"] == "completed",
                    elapsed: Duration::try_from_secs_f64((self.now() - since) / 1000.0)
                        .unwrap_or_default(),
                    window: event::window(update),
                });
            }
        }
        if let Some(failed) = event::tool_failed(update) {
            self.send(failed);
        } else if let Some(images) = event::images(update) {
            self.send(images);
        }
    }

    fn allowed_for_turn(&self, command: &Command, asked: &Asked) -> bool {
        !command.always_ask && self.grants.iter().any(|g| g.covers(command, asked))
    }

    fn take(&mut self, id: &str) -> Option<Parked> {
        let at = self.parked.iter().position(|p| p.question.id == id)?;
        Some(self.parked.remove(at))
    }
}

/// `absWorkspacePath`: a relative path belongs to the workspace.
pub fn workspace_path(workspace: &str, path: &str) -> String {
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

/// An id no other question has, of this engine or of one before it.
fn next_id() -> String {
    static ENGINE: LazyLock<u64> = LazyLock::new(|| {
        // Seeded by the system for each process.
        RandomState::new().hash_one((std::process::id(), std::time::SystemTime::now()))
    });
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("perm_{:016x}_{number}", *ENGINE)
}

impl Inner {
    /// Whether the organization denies the command of `question` now, and did not when it was asked.
    fn forbidden_now(&self, question: &Question) -> bool {
        question.command.as_ref().is_some_and(|c| {
            !c.reason.ends_with("denied by your organization's policy") && self.judge.denied_now(c)
        })
    }

    /// Refuse questions that were taken out of the turn.
    fn refuse(&self, gone: Vec<Parked>, how: &Decided) {
        for parked in gone {
            let refusal = parked.asked.refuse(&parked.question);
            parked.reply.respond(refusal);
            self.judge.record(&Decision {
                allowed: false,
                how: how.clone(),
                question: Some(parked.question),
            });
        }
    }

    /// The running turn, when a message of `session` belongs to it, or why it does not.
    fn open<'a>(live: &'a mut Option<Live>, session: &str) -> Result<&'a mut Live, Decided> {
        match live {
            Some(live) if live.session == session && !live.over => {
                if live.stopped.is_some() {
                    Err(Decided::Stopped)
                } else {
                    Ok(live)
                }
            }
            _ => Err(Decided::NoTurn),
        }
    }

    /// What the rule says, made safe to act on.
    fn verdict(&self, session: &str, asked: &Asked) -> Verdict {
        match self.judge.judge(Request {
            session,
            tool: asked.tool.as_deref(),
            names: &asked.names,
            kind: asked.kind.as_deref(),
            announced: asked.announced,
            arguments: asked.arguments.as_ref(),
            agents_title: asked.title.as_deref(),
            description: asked.description.as_deref(),
            plan: asked.is_plan(),
            call: asked.call.as_ref(),
            worded: asked.worded.then(|| {
                if asked.description.as_deref().is_some_and(asked::is_elided) {
                    Words::Cut
                } else {
                    Words::Whole
                }
            }),
        }) {
            Verdict::Allow { reason } if text::is_blank(&reason) => Verdict::Ask,
            // A program without a name cannot be allowed by name.
            Verdict::AskCommand(command)
                if command.program.as_deref().is_some_and(text::is_blank) =>
            {
                Verdict::AskCommand(Command {
                    program: None,
                    always_ask: true,
                    ..command
                })
            }
            other => other,
        }
    }

    /// omp asks whether something may run.
    fn request(&self, method: &str, params: &Value, responder: Responder) {
        match asked::refusal(method) {
            Some(refusal) => {
                let reply = Reply::Omp(responder);
                self.settle((method, params), reply, refusal, Inner::verdict);
            }
            None => {
                responder.fail("this client does not handle that request");
            }
        }
    }

    /// Answer a request as `rule` says, or put it to a person.
    fn settle(
        &self,
        (method, params): (&str, &Value),
        reply: Reply,
        refusal: Value,
        rule: impl FnOnce(&Self, &str, &Asked) -> Verdict,
    ) {
        let session = params["sessionId"].as_str().unwrap_or_default();
        let mut twins = Vec::new();
        let asked = match Self::open(&mut locked(&self.live), session) {
            Ok(live) => {
                // omp could not tell which of them an answer is for.
                twins = live.withdraw(|p| p.reply.id() == reply.id());
                if twins.is_empty() {
                    Asked::read(method, params, &live.announced).map_err(Decided::NotUnderstood)
                } else {
                    Err(Decided::NotUnderstood("two requests with one id".into()))
                }
            }
            Err(how) => Err(how),
        };
        let asked = match asked {
            Ok(asked) => asked,
            Err(how) => {
                reply.respond(refusal);
                self.refuse(twins, &how);
                let shown = Asked::read(method, params, &HashMap::new()).ok();
                self.judge.record(&Decision {
                    allowed: false,
                    how,
                    question: shown.map(|asked| asked.question(&Verdict::Ask)),
                });
                return;
            }
        };
        let verdict = rule(self, session, &asked);
        let mut question = asked.question(&verdict);
        let once = asked.allow_once();
        // An answer that allows has to reach omp as one, or be missing for a reason the card shows.
        let answerable = (question.hides_a_part_of_a_command()
            || (question.choices.iter()).any(|c| c.meaning != Meaning::Refuse))
            && (!question.has_own_choices() || once.is_some());

        let mut slot = locked(&self.live);
        let (outcome, how) = match (Self::open(&mut slot, session), verdict, once) {
            (Err(how), ..) => (Err(refusal), how),
            (_, Verdict::Refuse { reason }, _) => (Err(refusal), Decided::Rule(reason)),
            (_, Verdict::Allow { reason }, Some(once)) => (Ok(once), Decided::Rule(reason)),
            (Ok(live), Verdict::AskCommand(command), Some(once))
                if live.allowed_for_turn(&command, &asked) =>
            {
                (Ok(once), Decided::Turn)
            }
            (
                Ok(live),
                verdict @ (Verdict::Ask
                | Verdict::AskCommand(_)
                | Verdict::AskSite { .. }
                | Verdict::AskFolder(_)),
                _,
            ) if answerable => {
                question.id = next_id();
                self.judge.parked(&question);
                live.send(TurnEvent::Question(Box::new(question.clone())));
                live.parked.push(Parked {
                    question,
                    asked,
                    reply,
                    confirm: matches!(verdict, Verdict::AskSite { confirm: true, .. }),
                    until: Instant::now() + self.limits.answer,
                });
                return;
            }
            _ => {
                let why = "omp offers no way to allow this call only".to_owned();
                (Err(refusal), Decided::NotUnderstood(why))
            }
        };
        let allows = outcome.is_ok();
        let sent = reply.respond(outcome.unwrap_or_else(|refusal| refusal));
        drop(slot);
        let how = if allows && !sent {
            Decided::NotDelivered
        } else {
            how
        };
        self.judge.record(&Decision {
            allowed: allows && sent,
            how,
            question: Some(question),
        });
    }

    /// omp withdrew a request it sent.
    fn taken_back(&self, request: &Value) {
        let gone = locked(&self.live)
            .as_mut()
            .map(|live| live.withdraw(|p| p.reply.id() == request));
        self.refuse(gone.unwrap_or_default(), &Decided::TakenBack);
    }

    /// Refuse the questions nobody answered in time. Then how long the clocks may sleep; None: Stop
    /// came too long ago.
    fn tick(&self) -> Option<Duration> {
        let Limits { answer, stop, .. } = self.limits;
        // A question or a Stop that comes while the clocks sleep is due a whole limit later, so a
        // sleep no longer than the shorter limit misses none.
        let mut sleep = answer.min(stop).max(SHORTEST_SLEEP);
        let now = Instant::now();
        let (late, overdue) = {
            let mut live = locked(&self.live);
            let Some(live) = live.as_mut() else {
                return Some(sleep);
            };
            let late = live.withdraw(|p| p.until <= now);
            let stops = live.stopped.map(|at| at + stop);
            for due in live.parked.iter().map(|p| p.until).chain(stops) {
                sleep = sleep.min(due.saturating_duration_since(now));
            }
            (late, stops.is_some_and(|at| at <= now))
        };
        self.refuse(late, &Decided::NoAnswer);
        (!overdue).then_some(sleep)
    }
}

/// Waits for the reply to a prompt and keeps the clocks. It calls no window, so none can hold it up.
struct Watch {
    inner: Arc<Inner>,
    client: AcpClient,
    inbox: Arc<Inbox>,
    done: bool,
}

impl Watch {
    fn run(mut self, reply: Pending) {
        let mut ending = false;
        let reply = reply.wait_looking(|| {
            if !ending && let Some(sleep) = self.inner.tick() {
                return sleep;
            }
            if !ending {
                ending = true;
                // It ends the wait for the reply too; the caller finds a dead client.
                self.client.stop();
            }
            FOREVER
        });
        let open = self.close();
        self.inner.refuse(open, &Decided::NoTurn);
        self.done = true;
        self.finish(reply);
    }

    /// Nothing more belongs to the turn. The questions that were still open have to be refused.
    fn close(&self) -> Vec<Parked> {
        let mut live = locked(&self.inner.live);
        let Some(live) = live.as_mut() else {
            return Vec::new();
        };
        live.over = true;
        live.withdraw(|_| true)
    }

    /// The last item: the reader hands on what came before a reply first.
    fn finish(&self, reply: Result<Value, AcpError>) {
        self.inbox.push(Item::Reply(reply));
        let mut slot = locked(&self.inner.live);
        if slot.as_ref().is_some_and(|live| live.abandoned) {
            *slot = None;
        }
    }
}

impl Drop for Watch {
    /// It panicked or never ran: without clocks omp must not go on.
    fn drop(&mut self) {
        if !self.done {
            self.client.stop();
            // An unanswered question refuses itself.
            drop(self.close());
            self.finish(Err(AcpError::Dead("the turn lost its clock".into())));
        }
    }
}

/// Ends the turn that runs, also after a panic of the window.
struct Running<'a>(&'a Inner);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut slot = locked(&self.0.live);
        let Some(live) = slot.as_mut() else { return };
        if live.over {
            *slot = None;
            return;
        }
        // What omp still sends must not land in another turn, so this one lasts until its reply.
        live.abandoned = true;
        let open = live.stop();
        drop(slot);
        self.0.refuse(open, &Decided::NoTurn);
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
        let limits = Limits {
            answer: limits.answer.min(FOREVER),
            slow: limits.slow.clamp(Duration::from_millis(1), FOREVER),
            stop: limits.stop.min(FOREVER),
        };
        Self {
            inner: Arc::new(Inner {
                judge,
                limits,
                live: Mutex::new(None),
            }),
        }
    }

    /// What the client of this omp has to be made with. An `on_exit` or `on_answered` put in by the
    /// caller must not call these turns: it may run while they send.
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
                            && !live.over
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
    /// [`TurnEvent::Done`]; once it breaks it hears nothing more, and the turn goes on. An observer
    /// that is slow gets several pieces of text as one.
    ///
    /// # Errors
    /// [`AlreadyRunning`], and nothing was sent. After a panic of `observer` the turn runs until
    /// omp ended it, or was ended.
    pub fn run(
        &self,
        omp: &Omp,
        prompt: Prompt,
        observer: impl FnMut(&TurnEvent) -> ControlFlow<()>,
    ) -> Result<TurnEnd, AlreadyRunning> {
        let params = json!({ "sessionId": prompt.session, "prompt": prompt.blocks });
        let prompted = |client: &AcpClient| {
            client.request("session/prompt", Some(params), RequestOpts::default())
        };
        self.run_sent(omp, prompt, prompted, observer)
    }

    /// As [`run`](Self::run), for a turn whose `session/prompt` the caller sends itself, or one an
    /// earlier engine sent and a lane holder kept ([`AcpClient::adopt`]). `prompted` gives the reply to
    /// wait for. It is called once, when the turn is there to hear what omp says, and must not call
    /// these turns. The blocks of `prompt` are not sent here.
    ///
    /// # Errors
    /// [`AlreadyRunning`], and `prompted` was not called.
    pub fn run_sent(
        &self,
        omp: &Omp,
        prompt: Prompt,
        prompted: impl FnOnce(&AcpClient) -> Pending,
        mut observer: impl FnMut(&TurnEvent) -> ControlFlow<()>,
    ) -> Result<TurnEnd, AlreadyRunning> {
        let inbox = Arc::new(Inbox::default());
        let sent = Instant::now();
        let reply = {
            let mut live = locked(&self.inner.live);
            if live.is_some() {
                return Err(AlreadyRunning);
            }
            *live = Some(Live {
                client: omp.client().clone(),
                session: prompt.session.clone(),
                workspace: prompt.workspace,
                inbox: Arc::clone(&inbox),
                stopped: None,
                over: false,
                abandoned: false,
                quiet_since: sent,
                parked: Vec::new(),
                grants: Vec::new(),
                calls: OpenCalls::default(),
                announced: HashMap::new(),
                started: sent,
                steps: StepTextJoiner::new(),
                text_halves: PieceJoiner::default(),
                thought_halves: PieceJoiner::default(),
            });
            // Under the lock, so that Stop comes before this turn is there or after its prompt.
            prompted(omp.client())
        };
        let running = Running(&self.inner);
        let watch = Watch {
            inner: Arc::clone(&self.inner),
            client: omp.client().clone(),
            inbox: Arc::clone(&inbox),
            done: false,
        };
        // Without a thread the watch is dropped, which ends omp and the turn.
        let _ = thread::Builder::new().spawn(move || watch.run(reply));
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
        let slow = self.inner.limits.slow;
        let reply = loop {
            // Reported once per `slow`, counted from the last event.
            let due = self.quiet().map(|quiet| {
                let rounds = quiet.as_nanos() / slow.as_nanos() + 1;
                let due = slow.saturating_mul(u32::try_from(rounds).unwrap_or(u32::MAX));
                (due, due.saturating_sub(quiet))
            });
            match inbox.next(due.map_or(slow, |(_, wait)| wait)) {
                Some(Item::Reply(reply)) => break reply,
                Some(Item::Event(event)) => {
                    tally.add(&event);
                    tell(event);
                }
                None => {
                    if let (Some((due, _)), Some(quiet)) = (due, self.quiet())
                        && quiet >= due
                    {
                        tell(self.slow(quiet));
                    }
                }
            }
        };
        let halves = self.last_halves();
        drop(running);
        for event in halves {
            tally.add(&event);
            tell(event);
        }
        Ok(tally.end(reply, &mut tell))
    }

    /// How long nothing happened. None while a person thinks, which is no silence, and after Stop.
    fn quiet(&self) -> Option<Duration> {
        let live = locked(&self.inner.live);
        live.as_ref()
            .filter(|live| live.parked.is_empty() && live.stopped.is_none())
            .map(|live| live.quiet_since.elapsed())
    }

    fn slow(&self, waited: Duration) -> TurnEvent {
        TurnEvent::Slow {
            waited,
            pending: self.open_calls().into_iter().map(|p| p.label).collect(),
        }
    }

    /// The calls the turn waits for, the longest running first.
    #[must_use]
    pub fn open_calls(&self) -> Vec<PendingView> {
        let live = locked(&self.inner.live);
        live.as_ref()
            .map(|live| pending_snapshot(&live.calls, live.now(), PENDING_SHOWN))
            .unwrap_or_default()
    }

    /// The questions that wait, for a window that comes later or wants the rest of a text that is
    /// shown in part.
    pub fn waiting(&self) -> Vec<Question> {
        let live = locked(&self.inner.live);
        live.iter()
            .flat_map(|live| &live.parked)
            .map(|p| p.question.clone())
            .collect()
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

    /// Decide about a call that omp does not ask about itself, such as one of a sub-agent: as if omp had asked, in the
    /// turn of `session`. `agent` names the sub-agent, if it is one's. `done` hears once whether it may run, on any thread and under the lock of these turns, so it
    /// must not wait or call them. `id`: [`take_back`](Self::take_back) names the call by it.
    pub fn decide(
        &self,
        session: &str,
        id: &str,
        agent: Option<&str>,
        call: (&str, &Value),
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        self.ask(session, id, agent, call, done, Inner::verdict);
    }

    /// Words of a guest join the turn: what a person allowed of a debugger for the turn does not carry to them.
    pub fn guest_spoke(&self) {
        if let Some(live) = locked(&self.inner.live).as_mut() {
            live.grants
                .retain(|g| !matches!(g.of, Granted::DebugSession(_)));
        }
    }

    /// As [`decide`](Self::decide), when the rule was asked before and a person has to answer about `site`.
    pub fn ask_site(
        &self,
        session: &str,
        id: &str,
        tool: &str,
        site: Site,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        let arguments = json!({ "url": site.address });
        self.ask(session, id, None, (tool, &arguments), done, |_, _, _| {
            Verdict::AskSite {
                site,
                confirm: false,
            }
        });
    }

    fn ask(
        &self,
        session: &str,
        id: &str,
        agent: Option<&str>,
        (tool, arguments): (&str, &Value),
        done: impl FnOnce(bool) + Send + 'static,
        rule: impl FnOnce(&Inner, &str, &Asked) -> Verdict,
    ) {
        let params = json!({
            "sessionId": session,
            "lucidAgent": agent,
            "toolCall": { "name": tool, "rawInput": arguments },
            "options": [
                { "optionId": ALLOW, "kind": "allow_once" },
                { "optionId": REJECT, "kind": "reject_once" },
            ],
        });
        let reply = Reply::Caller(Caller {
            id: call_id(id),
            done: Some(Box::new(done)),
        });
        let method = "session/request_permission";
        let refusal = asked::refusal(method).unwrap_or_default();
        self.inner.settle((method, &params), reply, refusal, rule);
    }

    /// The call `id` of [`decide`](Self::decide) was given up: its question is gone, and it hears no.
    pub fn take_back(&self, id: &str) {
        self.inner.taken_back(&call_id(id));
    }

    /// Give a person's answer to the question `id`; None refuses. False, and nothing is allowed,
    /// when that question does not wait (any more), does not offer `choice`, or omp is gone.
    ///
    /// An answer that counts for longer than the turn is saved first; when that fails the call is
    /// refused and the window hears of it. May wait for a file.
    pub fn answer(&self, id: &str, choice: Option<&str>) -> bool {
        self.answer_then(id, choice, || {})
    }

    /// [`Self::answer`], calling `last` when no other question waits, before omp can hear the answer: what it says then
    /// comes before anything omp says next.
    pub fn answer_then(&self, id: &str, choice: Option<&str>, last: impl FnOnce()) -> bool {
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
        // From here on nobody else can answer it.
        let Some(parked) = live.take(id) else {
            return false;
        };
        // The rules again: what the organization forbade while the card was open does not run.
        let choice = choice.filter(|_| !self.inner.forbidden_now(&parked.question));
        let meaning = choice.as_ref().map_or(Meaning::Refuse, |c| c.meaning);
        let mut saved = Ok(());
        // A yes that is asked once more leaves its question waiting.
        let done = live.parked.is_empty() && !(parked.confirm && meaning != Meaning::Refuse);
        if meaning.stands() || done {
            let turn = Arc::clone(&live.inbox);
            drop(slot);
            if meaning.stands() {
                saved = self.inner.judge.remember(&parked.question, meaning);
            }
            if done {
                last();
            }
            slot = locked(&self.inner.live);
            // The turn may be over by now, or stopped.
            let same = slot.as_ref().filter(|l| Arc::ptr_eq(&l.inbox, &turn));
            let how = match same {
                Some(live) if live.stopped.is_some() => Some(Decided::Stopped),
                Some(live) if !live.over => None,
                _ => Some(Decided::NoTurn),
            };
            if let Some(how) = how {
                drop(slot);
                self.inner.refuse(vec![parked], &how);
                return false;
            }
        }
        let Some(live) = slot.as_mut() else {
            return false;
        };
        if let Err(why) = saved {
            live.send(TurnEvent::NotSaved);
            drop(slot);
            self.inner.refuse(vec![parked], &Decided::NotSaved(why));
            return true;
        }
        let person = Decided::Person(choice.as_ref().map(|c| c.id.clone()).unwrap_or_default());
        if parked.confirm && meaning != Meaning::Refuse {
            let mut question = parked.asked.question(&Verdict::Ask);
            question.id = next_id();
            live.send(TurnEvent::Question(Box::new(question.clone())));
            let about = parked.question;
            live.parked.push(Parked {
                question,
                confirm: false,
                until: Instant::now() + self.inner.limits.answer,
                ..parked
            });
            drop(slot);
            self.inner.judge.record(&Decision {
                allowed: true,
                how: person,
                question: Some(about),
            });
            return true;
        }
        let Parked {
            question,
            asked,
            reply,
            ..
        } = parked;
        let sent = reply.respond(match &choice {
            Some(choice) => asked.reply(&question, choice),
            None => asked.refuse(&question),
        });
        if sent {
            live.quiet_since = Instant::now();
        } else {
            live.send(TurnEvent::QuestionGone(question.id.clone()));
        }
        if sent {
            live.allowed(&asked, question.command.as_ref(), meaning);
        }
        drop(slot);
        self.inner.judge.record(&Decision {
            allowed: sent && meaning != Meaning::Refuse,
            how: if sent { person } else { Decided::NotDelivered },
            question: Some(question),
        });
        sent
    }

    /// Stop the turn: omp ends it, every open question is refused, and so is every later one. The
    /// turn is over once `run` returns. False when none runs.
    pub fn stop(&self) -> bool {
        let refused = {
            let mut live = locked(&self.inner.live);
            let Some(live) = live.as_mut().filter(|live| !live.over) else {
                return false;
            };
            live.stop()
        };
        self.inner.refuse(refused, &Decided::Stopped);
        true
    }
}
