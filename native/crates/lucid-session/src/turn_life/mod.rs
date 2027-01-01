// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat around its turns: one omp, one session, one turn at a time (port of what
//! `desktop/acp_backend.ts` does around `session/prompt`, with `chat_stream.ts`, `turns_log.ts`,
//! `turn_recovery.ts`, `health_watch.ts`, `chat_gate.ts` and the operator half of
//! `interject_store.ts`).
//!
//! [`Chat::send`] starts a turn, or puts the text into the one that runs, and returns a [`Window`]
//! on it. The turn does not depend on any window: one may go, [`attach`](Chat::attach) again, and
//! first gets everything said so far.
//!
//! omp is started when it is needed and again when it is gone, with the same session in it. A turn
//! whose omp died is over and says so; nothing is sent again by itself, because a tool of it may
//! have run. The next prompt tells the agent what was cut off. Only a turn that LUCID itself
//! interrupted, because nothing moved for minutes and no tool ran, goes on by itself, twice at most.
//!
//! While no turn runs there is no thread and no clock here.

mod beside;
mod event;
mod last_session;
mod live;
mod notes;
mod open_turn;
mod run;
#[cfg(test)]
mod tests;
mod turns_log;
mod window;

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::health_watch::{
    CompactionWatch, HEALTH_DEFAULTS, HealthAction, HealthConfig, HealthEpisode, RecoverMarker,
    new_episode, on_activity,
};
use lucid_base::leftover_reaper::{
    ProcRow, ProcessOps as _, START_TOLERANCE_MS, StopFate, SystemProcesses, list_until,
    stop_processes,
};
use lucid_base::processes::pid_alive;
use lucid_models::acp::{AcpClient, Handlers, RequestOpts};
use lucid_models::acp_client_caps::acp_interactive_client_caps;
use lucid_models::omp_start::{Omp, Ready};
use serde_json::{Value, json};

pub use beside::{Say, Standing};
pub use event::{ChatEvent, to_json};
pub use last_session::{LastSession, is_session_id, read_last_session, write_last_session};
pub use live::{Health, Held, Keep, OpenCall, RESTART_MARKER, Resting};
pub use notes::{CARRIED_MARKER, Note, NoteRefused, Notes};
pub use window::{Next, Window};

use crate::agent_turn::{
    Command, Decision, Judge, Limits, Meaning, Question, Request, TurnEnd, TurnEvent, Turns,
    Verdict,
};
use crate::chat_gate::ChatGate;
use crate::turn_pending::{OpenCalls, pending_snapshot, settle_tool_call, track_tool_call};
use crate::turn_recovery::{LiveTurn, TurnStatus};
use live::{FirstPrompt, Prompted, Use};
use open_turn::{Call, Cut, OpenTurn, call_line};
use turns_log::{Said, TurnsLog};

/// The chat's own name among the targets of notes.
pub const MASTER: &str = "master";
const HANDSHAKE: Duration = Duration::from_secs(20);
const SESSION: Duration = Duration::from_secs(30);
const LOAD: Duration = Duration::from_mins(2);
const PENDING_SHOWN: usize = 6;
/// Bytes of a line of omp's stderr. A longer one is read in parts.
const LINE: usize = 64 * 1024;
/// How long the omp of a crashed engine may take to end by itself.
const ORPHAN_ENDS: Duration = Duration::from_secs(2);
const ORPHAN_STOPS: Duration = Duration::from_secs(10);
const NOT_STOPPED: &str = "The previous agent process could not be confirmed stopped, so LUCID will not start another one beside it. Quit and reopen LUCID.";
const SHUT: &str = "LUCID is closing.";

/// Every lock here guards a value that is whole between two statements.
fn locked<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the chat needs from the app around it.
pub trait App: Send + Sync {
    /// A new start of omp in its sandbox, for the chat. Asked for each time: settings, keys and the
    /// lock may have changed.
    ///
    /// # Errors
    /// Why omp may not or cannot start, for the person.
    fn launch(&self) -> Result<Ready, String>;

    /// The folder the session works in.
    fn folder(&self) -> PathBuf;

    /// `mcpServers` of `session/new` and `session/load`.
    fn mcp_servers(&self) -> Value {
        json!([])
    }

    /// `session` is open in `client`; `reply` has its models and modes. Nothing else uses the session meanwhile.
    fn session_opened(&self, _client: &AcpClient, _session: &str, _reply: &Value, _how: Opened) {}

    /// What omp says of `session` at any time: its commands, options or mode. Called on the thread that reads omp.
    fn session_update(&self, _session: &str, _update: &Value) {}

    /// The last word before a prompt: the model rule, and what goes before the text. Asked again
    /// before a turn goes on in a new omp; only the first prompt gets the preamble.
    ///
    /// # Errors
    /// Why this turn may not run, for the person.
    fn prepare(&self, client: &AcpClient, session: &str, ask: &Ask) -> Result<Prepared, String>;

    /// Words of somebody else than the user are about to go to omp, in the turn that runs.
    fn guest_spoke(&self) {}

    /// A turn has its session and is about to run. `say` shows events in it.
    fn began(&self, _session: &str, _say: Say) {}

    /// What the windows see beside a tool call, as omp announced it: events of their stream.
    fn beside(&self, _call: &Value) -> Vec<Value> {
        Vec::new()
    }

    /// Where the turn stands, as the window shows it. Asked every few seconds and after each call.
    fn progress(&self, _: &Standing<'_>) -> Option<Value> {
        None
    }

    /// The tool `name` ran for `took` in the turn.
    fn tool_ended(&self, _name: &str, _took: Duration) {}

    /// A call of the turn wrote the file `path`, as the agent named it. One that failed is not told.
    fn file_written(&self, _path: &str) {}

    /// A line omp wrote to stderr. Called on the thread that reads omp.
    fn wrote(&self, _session: Option<&str>, _line: &str, _say: &Say) {}

    /// The session did not start because a part that protects it is missing: what `error` says of that, alone.
    fn refusal(&self, _error: &str) -> Option<String> {
        None
    }

    /// The provider's refusal that omp gave as the answer of the last turn in `session`, when that began at
    /// `since` (epoch ms) or later: its HTTP status and its words.
    fn provider_refusal(&self, _session: &str, _since: u64) -> Option<(i64, String)> {
        None
    }

    /// Whether `error` says that the account's limit is used up.
    fn is_usage_limit(&self, _error: &str) -> bool {
        false
    }

    /// A turn is over and its windows know.
    fn ended(&self, _ended: &Ended<'_>) {}

    /// Another session is open than before or none, or a turn began or is over.
    fn changed(&self) {}

    /// omp was started again, or could not be.
    fn recovered(&self, _recovery: &Recovery) {}
}

/// How omp got the chat's session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "an app treats each in its own way")]
pub enum Opened {
    /// It is new.
    New,
    /// It is new to omp. The person sees the session before, which had no message yet or could not be opened again.
    InPlace,
    /// It was read from disk.
    Loaded,
}

/// What [`App::prepare`] adds to a prompt.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the app builds it")]
pub struct Prepared {
    /// Stands before the notes and the text, as it is.
    pub preamble: String,
    /// The model the session is on; empty when not known.
    pub model: String,
}

/// What a person asks.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Ask {
    /// What the agent gets.
    pub text: String,
    /// What the windows show, when it is something else.
    pub shown: Option<String>,
    /// What a turn that runs already gets as a note, when it is something else than what is shown.
    pub note: Option<String>,
    /// More blocks of `session/prompt`: images.
    pub blocks: Vec<Value>,
    /// The window's own id for this request, to find the turn when its reply was lost.
    pub request_id: Option<String>,
    /// Somebody else than the user asks, over the edit link of a shared session.
    pub guest: bool,
}

impl Ask {
    /// Only a text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// A turn that is over.
#[derive(Debug)]
#[non_exhaustive]
pub struct Ended<'a> {
    /// Its id.
    pub turn: &'a str,
    /// omp's session, when it came that far.
    pub session: Option<&'a str>,
    /// What was asked.
    pub ask: &'a Ask,
    /// The whole answer.
    pub answer: &'a str,
    /// Its model.
    pub model: &'a str,
    /// The last part of it that ran in omp, with its counts.
    pub last: Option<&'a TurnEnd>,
    /// What failed.
    pub error: Option<&'a str>,
}

/// What [`Chat::recover`] says while another start is under way.
pub const RECOVERING: &str = "A recovery is already in progress. Try again in a moment.";

/// What went wrong with omp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a report has a text for each")]
pub enum Trouble {
    /// It had ended. LUCID started it again, or could not.
    Ended,
    /// It was ended after an idle time, and the next one does not have the session any more.
    SessionLost,
    /// The turn makes no progress, and LUCID starts omp again no more.
    GaveUp,
}

/// omp had ended and was started again, or could not be.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Recovery {
    /// What went wrong.
    pub trouble: Trouble,
    /// Whether the chat goes on in its session.
    pub ok: bool,
    /// What failed.
    pub error: Option<String>,
}

/// The clocks. They run only during a turn.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "tests shorten one over the default"
)]
pub struct Clocks {
    /// The turn's own; its `slow` is how often a silent turn is looked at.
    pub turn: Limits,
    /// After how much silence a window is told, and again.
    pub slow: Duration,
    /// How often the windows hear where a turn stands.
    pub progress: Duration,
    /// When LUCID asks a silent turn, and when it starts omp again.
    pub health: HealthConfig,
}

impl Default for Clocks {
    fn default() -> Self {
        Self {
            turn: Limits {
                slow: Duration::from_secs(30),
                ..Limits::default()
            },
            slow: Duration::from_mins(2),
            progress: Duration::from_secs(5),
            health: HEALTH_DEFAULTS,
        }
    }
}

/// Where the chat keeps what must outlive this process.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Files {
    /// The turn that runs. One file for each engine.
    pub open_turn: PathBuf,
    /// The session it talks to. One file for each engine.
    pub last_session: PathBuf,
    /// What was said (`lucid-turns.jsonl`).
    pub turns: PathBuf,
    /// The event log (`lucid-events.ndjson`).
    pub events: PathBuf,
    /// What omp writes to stderr ([`lucid_models::acp::acp_log_path`]).
    pub omp_log: Option<PathBuf>,
    /// Keep thinking and steps in the session's own file (`session_steps`).
    pub steps: bool,
}

impl Files {
    /// The files of the engine on `port`, where the released app has them.
    pub fn of_engine(home: &Path, port: u16) -> Self {
        let dir = home.join(".omp");
        Self {
            open_turn: dir.join(format!("lucid-open-turn-{port}.jsonl")),
            last_session: dir.join(format!("lucid-last-session-{port}.json")),
            turns: dir.join("lucid-turns.jsonl"),
            events: dir.join("lucid-events.ndjson"),
            omp_log: Some(lucid_models::acp::acp_log_path(None, home)),
            steps: true,
        }
    }
}

/// What [`Chat::send`] did.
#[derive(Debug)]
#[expect(clippy::exhaustive_enums, reason = "the caller must handle each")]
pub enum Sent {
    /// A turn began.
    Started(Window),
    /// A turn runs and gets the text as a note.
    Added(Window),
    /// A turn runs and did not take the text. The person still has it.
    NotAdded(Window, NoteRefused),
}

/// The omp that runs.
#[derive(Clone)]
struct Live {
    omp: Omp,
    /// When it was started, epoch ms.
    started_at: f64,
    turns: Turns,
    /// Its messages count only while it is the current one.
    number: u64,
}

impl Live {
    fn client(&self) -> &AcpClient {
        self.omp.client()
    }
}

/// The latest turn.
struct Turn {
    live: Mutex<LiveTurn<ChatEvent>>,
    stopped: AtomicBool,
    /// Set while omp has the prompt.
    in_omp: Mutex<Option<Live>>,
    over: Mutex<bool>,
    ended: Condvar,
}

impl Turn {
    fn new(live: LiveTurn<ChatEvent>) -> Arc<Self> {
        Arc::new(Self {
            over: Mutex::new(!live.running()),
            live: Mutex::new(live),
            stopped: AtomicBool::new(false),
            in_omp: Mutex::new(None),
            ended: Condvar::new(),
        })
    }

    fn running(&self) -> bool {
        locked(&self.live).running()
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn tell(&self, event: ChatEvent) {
        let mut live = locked(&self.live);
        match &event {
            ChatEvent::Turn(TurnEvent::Token(text)) => live.text.push_str(text),
            ChatEvent::Turn(TurnEvent::QuestionGone(id)) => live.resolve_permission(id),
            _ => {}
        }
        live.emit(event);
    }

    fn wait_for_end(&self) {
        let over = locked(&self.over);
        let wait = self.ended.wait_while(over, |over| !*over);
        drop(wait.unwrap_or_else(PoisonError::into_inner));
    }

    fn attach(&self) -> Window {
        Self::attach_to(&mut locked(&self.live))
    }

    fn attach_to(live: &mut LiveTurn<ChatEvent>) -> Window {
        let mut window = Window::new();
        window.running = live.attach(window.observer()).running;
        window
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        // omp gets the prompt a moment after `in_omp` is set, and this is over a moment before it is
        // cleared. In both the turn has nothing to stop yet, or no more.
        loop {
            let Some(omp) = locked(&self.in_omp).clone() else {
                return;
            };
            if omp.turns.stop() || omp.client().is_dead() {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Whether an omp may start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Starts {
    #[default]
    Free,
    /// Not until a change of the folder is done.
    Held,
    /// Never again.
    Shut,
}

/// Why the next message begins a new conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gone {
    /// A change ended it.
    Left,
    /// omp could not open it again.
    Lost,
}

#[derive(Default)]
struct State {
    omp: Option<Live>,
    /// An omp whose end is not confirmed. Nothing starts beside it.
    leaving: Option<Omp>,
    /// The omp of an engine that crashed, and when it began.
    orphan: Option<(u32, f64)>,
    /// The next number of an omp.
    started: u64,
    session: Option<String>,
    turn: Option<Arc<Turn>>,
    /// What the agent was not told yet.
    cut: Option<Cut>,
    starts: Starts,
    /// The session had no prompt yet, so omp has not written it down and cannot open it again.
    fresh: bool,
    /// The next new session stands in for such a one, or for one that could not be opened again.
    in_place: bool,
    /// Where the last prompt went: the agent is told when the next goes to another process.
    prompted: Option<Prompted>,
    first_prompt: Option<FirstPrompt>,
    /// Why omp was let go, for the agent.
    why: &'static str,
    /// How the conversation ended, until the window was told.
    gone: Option<Gone>,
    /// What the window is told with the next turn.
    news: Option<&'static str>,
    /// The session of an omp that was ended after an idle time. The next one opens it before anything else.
    rested: Option<String>,
}

impl State {
    /// Forget the last turn once it is over. One that still writes its log stays, so the next
    /// prompt waits for it.
    fn forget_turn(&mut self) {
        self.turn.take_if(|t| *locked(&t.over));
    }

    /// A session without a prompt goes with its omp.
    fn forget_fresh(&mut self) {
        if std::mem::take(&mut self.fresh) {
            self.session = None;
            self.in_place = true;
        }
    }
}

/// What the thread that reads omp and the turn both know.
struct Pulse {
    /// The omp and the session that count; None while no turn runs.
    of: Option<(u64, String)>,
    /// When the turn began, on the chat's clock.
    began: f64,
    /// The last sign of life.
    active_at: f64,
    /// How often this silence was reported.
    told: f64,
    episode: HealthEpisode,
    compaction: CompactionWatch,
    calls: OpenCalls,
    /// The calls of this turn, also those omp may not have written down yet.
    made: Vec<Call>,
    /// The tools' own names by the ids of their calls.
    names: HashMap<String, String>,
    /// The files that open calls write, by the ids of the calls.
    writes: HashMap<String, String>,
    steps_done: u32,
    /// What LUCID did last about a silent turn, and when.
    acted: Option<(HealthAction, f64)>,
    acted_why: String,
    /// The start of the silence that LUCID gave up on, once that is reported.
    gave_up: Option<f64>,
    model: String,
    disk: OpenTurn,
}

impl Pulse {
    fn alive(&mut self, now: f64) {
        self.active_at = now;
        self.told = 0.0;
        self.episode = on_activity(&self.episode, now);
    }

    fn forget(&mut self) {
        self.of = None;
        self.compaction.reset();
        self.calls = OpenCalls::default();
        self.writes.clear();
    }
}

struct Inner {
    app: Box<dyn App>,
    judge: Arc<dyn Judge>,
    clocks: Clocks,
    files: Files,
    notes: Notes,
    gate: ChatGate,
    /// Zero of the chat's clock, which stands still while the machine sleeps.
    since: Instant,
    /// Held by whoever starts omp or changes its session.
    work: Mutex<()>,
    // Locks are taken in this order: `state`, a turn's `live`, `pulse`.
    state: Mutex<State>,
    pulse: Arc<Mutex<Pulse>>,
    mark: Mutex<RecoverMarker>,
    used: Mutex<Use>,
    log: Mutex<TurnsLog>,
}

/// One chat. Clones share it.
#[derive(Clone)]
pub struct Chat {
    inner: Arc<Inner>,
}

impl fmt::Debug for Chat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Chat")
            .field("session", &locked(&self.inner.state).session)
            .finish_non_exhaustive()
    }
}

/// Every omp gets the one judge.
struct Shared(Arc<dyn Judge>);

impl Judge for Shared {
    fn judge(&self, request: Request<'_>) -> Verdict {
        self.0.judge(request)
    }
    fn note(&self, question: &Question) -> Option<String> {
        self.0.note(question)
    }
    fn denied_now(&self, command: &Command) -> bool {
        self.0.denied_now(command)
    }
    fn remember(&self, question: &Question, meaning: Meaning) -> Result<(), String> {
        self.0.remember(question, meaning)
    }
    fn record(&self, decision: &Decision) {
        self.0.record(decision);
    }
}

fn ms(since: Instant) -> f64 {
    // Never 0, which means "never" to the health rules.
    since.elapsed().as_secs_f64().mul_add(1000.0, 1.0)
}

fn epoch_ms() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0.0, |d| (d.as_secs_f64() * 1000.0).floor())
}

/// End the omp of an engine that crashed. It ends by itself when it next writes, which may take half
/// a minute, and until then it may still work in the session. It is stopped only when its number and
/// the time it began are those the engine wrote down.
fn end_orphan(pid: u32, began: f64) -> Result<(), String> {
    let end = Instant::now() + ORPHAN_ENDS;
    while Instant::now() < end {
        if !pid_alive(pid.into()) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
    let platform = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    };
    let mut system = SystemProcesses::new();
    let until = system.now() + ORPHAN_STOPS;
    let rows = list_until(&mut system, NonZeroU32::new(pid), until);
    let rows = rows.map_err(|_| NOT_STOPPED.to_owned())?;
    let same = |r: &&ProcRow| {
        let at = r.started_at;
        r.pid == pid && at.is_some_and(|at| (at - began).abs() <= START_TOLERANCE_MS)
    };
    let ours: Vec<_> = rows.iter().filter(same).cloned().collect();
    let fates = stop_processes(&mut system, &ours, platform, None, until);
    if fates.iter().all(|(_, fate)| *fate == StopFate::Stopped) {
        Ok(())
    } else {
        Err(NOT_STOPPED.into())
    }
}

fn within(timeout: Duration) -> RequestOpts {
    RequestOpts {
        timeout: Some(timeout),
        signal: None,
    }
}

fn unavailable(error: &str) -> ChatEvent {
    // As `agent_turn` says it: shown in the window, and no part of the answer.
    ChatEvent::Turn(TurnEvent::Token(format!("\n[agent unavailable: {error}]")))
}

/// LUCID starts omp again, and the turn goes on.
fn recovering(reason: &str) -> ChatEvent {
    ChatEvent::Health {
        action: "recover",
        reason: reason.to_owned(),
        needs_user: false,
    }
}

/// LUCID does nothing more by itself.
fn left_to_user(reason: &str) -> ChatEvent {
    ChatEvent::Health {
        action: "recover",
        reason: reason.to_owned(),
        needs_user: true,
    }
}

impl Inner {
    fn now(&self) -> f64 {
        ms(self.since)
    }

    /// A message of omp number `number`, before the turn sees it.
    fn heard(&self, number: u64, method: &str, params: &Value) {
        let session = params["sessionId"].as_str().unwrap_or_default();
        let update = &params["update"];
        if method == "session/update"
            && let Some(
                "available_commands_update" | "config_option_update" | "current_mode_update",
            ) = update["sessionUpdate"].as_str()
        {
            self.app.session_update(session, update);
        }
        let mut pulse = locked(&self.pulse);
        if !matches!(&pulse.of, Some((n, s)) if *n == number && s == session) {
            return;
        }
        let now = self.now();
        if method != "session/update" {
            if pulse.compaction.observe(method, session, Some(session)) {
                pulse.alive(now);
            }
            return;
        }
        let id = update["toolCallId"].as_str().unwrap_or_default();
        match update["sessionUpdate"].as_str() {
            Some("tool_call") => {
                track_tool_call(&mut pulse.calls, update, now);
                if pulse.calls.contains(id) {
                    let line = call_line(update);
                    pulse.disk.call(id, &line);
                    pulse.made.push(Call {
                        id: id.to_owned(),
                        line,
                        ok: None,
                    });
                }
            }
            Some("tool_call_update") => {
                settle_tool_call(&mut pulse.calls, update);
                let open = !id.is_empty() && !pulse.calls.contains(id);
                let ended = |c: &&mut Call| open && c.id == id && c.ok.is_none();
                if let Some(call) = pulse.made.iter_mut().find(ended) {
                    call.ok = Some(update["status"] == "completed");
                    let ended = call.clone();
                    pulse.disk.settled(&ended);
                }
            }
            _ => {}
        }
    }

    fn handlers(self: &Arc<Self>, turns: &Turns, number: u64) -> Handlers {
        let mut handlers = turns.handlers();
        let turn = std::mem::replace(&mut handlers.on_notify, Box::new(|_, _| {}));
        // The client must not keep the chat that owns it.
        let chat: Weak<Self> = Arc::downgrade(self);
        handlers.on_notify = Box::new(move |method, params| {
            if let Some(chat) = chat.upgrade() {
                chat.heard(number, method, params);
            }
            turn(method, params);
        });
        let chat: Weak<Self> = Arc::downgrade(self);
        let half = Mutex::new(String::new());
        handlers.on_stderr = Box::new(move |chunk| {
            let Some(chat) = chat.upgrade() else { return };
            let mut half = locked(&half);
            for piece in chunk.split_inclusive('\n') {
                half.push_str(piece);
                if half.ends_with('\n') || half.len() > LINE {
                    let session = locked(&chat.state).session.clone();
                    let say = Say(Arc::downgrade(&chat));
                    chat.app.wrote(session.as_deref(), half.trim_end(), &say);
                    half.clear();
                }
            }
        });
        handlers
    }

    /// End an omp for good. True once its end is confirmed.
    fn let_go(&self, omp: Omp) -> bool {
        let gone = omp.client().stop();
        if !gone {
            locked(&self.state).leaving = Some(omp);
        }
        gone
    }

    /// The omp that runs, or a new one with the chat's session in it. One that dies while it opens
    /// the session gets one successor: no prompt was sent. The caller holds `work`.
    fn omp(self: &Arc<Self>) -> Result<Live, String> {
        self.used();
        let session = locked(&self.state).session.clone();
        let first = self.omp_once();
        if let (Ok(omp), Some(session)) = (&first, session)
            && omp.client().is_dead()
        {
            locked(&self.state).session = Some(session);
            return self.omp_once();
        }
        first
    }

    fn omp_once(self: &Arc<Self>) -> Result<Live, String> {
        let (dead, leaving, orphan) = {
            let mut state = locked(&self.state);
            match state.starts {
                Starts::Free => {}
                Starts::Held => return Err(live::HELD.into()),
                Starts::Shut => return Err(SHUT.into()),
            }
            match &state.omp {
                Some(omp) if !omp.client().is_dead() => return Ok(omp.clone()),
                _ => (state.omp.take(), state.leaving.take(), state.orphan),
            }
        };
        if let Some((pid, began)) = orphan {
            end_orphan(pid, began)?;
            locked(&self.state).orphan = None;
        }
        let again = dead.is_some();
        for old in leaving.into_iter().chain(dead.map(|live| live.omp)) {
            if !self.let_go(old) {
                self.report(Trouble::Ended, Err(NOT_STOPPED));
                return Err(NOT_STOPPED.into());
            }
        }
        let number = {
            let mut state = locked(&self.state);
            state.started += 1;
            state.started
        };
        let turns = Turns::new(Box::new(Shared(Arc::clone(&self.judge))), self.clocks.turn);
        let started_at = epoch_ms();
        let omp = match self.connect(self.handlers(&turns, number)) {
            Ok(omp) => omp,
            Err(error) => {
                if again {
                    self.report(Trouble::Ended, Err(&error));
                }
                return Err(error);
            }
        };
        let omp = Live {
            omp,
            started_at,
            turns,
            number,
        };
        let (session, rested) = {
            let mut state = locked(&self.state);
            if state.starts == Starts::Shut {
                drop(state);
                self.let_go(omp.omp);
                return Err(SHUT.into());
            }
            state.omp = Some(omp.clone());
            (state.session.take(), state.rested.take())
        };
        if let Some(session) = session {
            let loaded = self.load_into(&omp, &session);
            let loaded = loaded.as_ref().copied().map_err(String::as_str);
            if again {
                self.report(Trouble::Ended, loaded);
            } else if let Err(why) = loaded
                && rested.as_ref() == Some(&session)
                && !omp.client().is_dead()
            {
                if !why.to_ascii_lowercase().contains("session not found") {
                    // The conversation is still there: the next start tries again.
                    let mut state = locked(&self.state);
                    state.omp = None;
                    state.session = Some(session);
                    state.rested = rested;
                    drop(state);
                    self.let_go(omp.omp);
                    return Err(format!("The chat session could not be opened again: {why}"));
                }
                self.report(Trouble::SessionLost, loaded);
            }
            if loaded.is_err() {
                let mut state = locked(&self.state);
                state.gone = Some(Gone::Lost);
                // The next one keeps the mode: nothing may open wider by itself.
                state.in_place = true;
            }
        } else if again {
            self.report(Trouble::Ended, Ok(()));
        }
        Ok(omp)
    }

    /// Start omp and greet it. One that does not answer is ended.
    fn connect(&self, handlers: Handlers) -> Result<Omp, String> {
        let ready = self.app.launch()?;
        let omp = ready.connect(handlers, self.files.omp_log.clone());
        omp.client().start();
        let hello = json!({
            "protocolVersion": 1, "clientCapabilities": acp_interactive_client_caps(),
        });
        let greeted = omp
            .client()
            .request("initialize", Some(hello), within(HANDSHAKE))
            .wait();
        match greeted {
            Ok(_) => Ok(omp),
            Err(error) => {
                self.let_go(omp);
                Err(error.to_string())
            }
        }
    }

    fn report(&self, trouble: Trouble, result: Result<(), &str>) {
        self.app.recovered(&Recovery {
            trouble,
            ok: result.is_ok(),
            error: result.err().map(str::to_owned),
        });
    }

    fn session_params(&self) -> Value {
        json!({ "cwd": self.app.folder(), "mcpServers": self.app.mcp_servers() })
    }

    /// `session/load`. omp sends the whole conversation again before it answers. No turn runs then,
    /// so nothing of it reaches a window. After a failure the chat has no session.
    fn load_into(&self, omp: &Live, session: &str) -> Result<(), String> {
        let mut params = self.session_params();
        params["sessionId"] = json!(session);
        let reply = omp
            .client()
            .request("session/load", Some(params), within(LOAD))
            .wait()
            .map_err(|e| e.to_string())?;
        self.opened(omp, session, &reply, Opened::Loaded);
        Ok(())
    }

    fn opened(&self, omp: &Live, session: &str, reply: &Value, how: Opened) {
        {
            let mut state = locked(&self.state);
            state.session = Some(session.to_owned());
            state.fresh = how != Opened::Loaded;
        }
        write_last_session(
            &self.files.last_session,
            &LastSession {
                session: session.to_owned(),
                cwd: self.app.folder().to_string_lossy().into_owned(),
                at: epoch_ms(),
                handed_over: None,
            },
        );
        self.app.session_opened(omp.client(), session, reply, how);
        self.app.changed();
    }

    /// The chat's session, or a new one. The caller holds `work`.
    fn session(&self, omp: &Live) -> Result<String, String> {
        if let Some(session) = &locked(&self.state).session {
            return Ok(session.clone());
        }
        let params = self.session_params();
        let reply = omp
            .client()
            .request("session/new", Some(params), within(SESSION))
            .wait()
            .map_err(|e| e.to_string())?;
        let id = reply["sessionId"].as_str().or(reply["id"].as_str());
        let id = id.ok_or("the agent opened no session")?;
        let in_place = std::mem::take(&mut locked(&self.state).in_place);
        let how = if in_place {
            Opened::InPlace
        } else {
            Opened::New
        };
        self.opened(omp, id, &reply, how);
        Ok(id.to_owned())
    }
}

impl Drop for Inner {
    /// Nobody is left to talk to omp. [`Chat::shut_down`] says whether it ended.
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        let omp = state.omp.take().map(|live| live.omp);
        for omp in omp.into_iter().chain(state.leaving.take()) {
            omp.client().stop();
        }
    }
}

impl Chat {
    /// A chat on nothing yet. A turn that an engine before this one left in `files` is written to
    /// the log and can be attached to; its session is opened by [`load`](Self::load).
    pub fn new(app: Box<dyn App>, judge: Arc<dyn Judge>, clocks: Clocks, files: Files) -> Self {
        let since = Instant::now();
        let mut log = TurnsLog::new(files.turns.clone(), files.events.clone());
        let mut state = State::default();
        if let Some(left) = OpenTurn::read(&files.open_turn) {
            let whole = left.over;
            state.orphan = left.omp;
            state.cut = (!whole).then(|| left.cut());
            let head = left.head;
            if !log.has(&head.turn) {
                log.record(Said {
                    turn: &head.turn,
                    session: &head.session,
                    user: &head.prompt,
                    assistant: &left.text,
                });
            }
            let why = "LUCID's engine ended during this turn. The answer is shown as far as it came. Nothing was sent again.";
            let live = LiveTurn::new(
                &head.prompt,
                Some(&head.session),
                Box::new(Vec::new),
                head.request_id.as_deref(),
            );
            state.turn = Some(Turn::new(live.left_behind(
                head.turn,
                head.started_at,
                left.text,
                Vec::from_iter((!whole).then(|| left_to_user(why))),
            )));
        }
        Self {
            inner: Arc::new(Inner {
                app,
                judge,
                clocks,
                files,
                notes: Notes::default(),
                gate: ChatGate::new(),
                since,
                work: Mutex::new(()),
                state: Mutex::new(state),
                pulse: Arc::new(Mutex::new(Pulse {
                    of: None,
                    began: 1.0,
                    active_at: 1.0,
                    told: 0.0,
                    episode: new_episode(1.0),
                    compaction: CompactionWatch::new(move || ms(since)),
                    calls: OpenCalls::default(),
                    made: Vec::new(),
                    names: HashMap::new(),
                    writes: HashMap::new(),
                    steps_done: 0,
                    acted: None,
                    acted_why: String::new(),
                    gave_up: None,
                    model: String::new(),
                    disk: OpenTurn::default(),
                })),
                mark: Mutex::new(RecoverMarker::new()),
                used: Mutex::default(),
                log: Mutex::new(log),
            }),
        }
    }

    /// Start a turn with `ask`, or put its text into the one that runs.
    pub fn send(&self, ask: Ask) -> Sent {
        let inner = &self.inner;
        let mut state = locked(&inner.state);
        if let Some(turn) = &state.turn {
            // Under the lock its end needs, so the note is there before the end or not at all.
            let mut live = locked(&turn.live);
            if live.running() {
                let window = Turn::attach_to(&mut live);
                if !ask.blocks.is_empty() {
                    return Sent::NotAdded(window, NoteRefused::Images);
                }
                let text = ask.note.as_ref().or(ask.shown.as_ref());
                let text = text.unwrap_or(&ask.text);
                let note = Note {
                    text: text.clone(),
                    guest: ask.guest,
                };
                return match inner.notes.add(MASTER, note) {
                    Ok(_) => Sent::Added(window),
                    Err(why) => Sent::NotAdded(window, why),
                };
            }
        }
        let calls = Arc::clone(&inner.pulse);
        let since = inner.since;
        let turn = Turn::new(LiveTurn::new(
            ask.shown.as_ref().unwrap_or(&ask.text),
            state.session.as_deref(),
            Box::new(move || pending_snapshot(&locked(&calls).calls, ms(since), PENDING_SHOWN)),
            ask.request_id.as_deref(),
        ));
        let window = turn.attach();
        let before = state.turn.replace(Arc::clone(&turn));
        drop(state);
        locked(&inner.mark).clear();
        let chat = Arc::clone(inner);
        let runs = Arc::clone(&turn);
        let thread = thread::Builder::new().name("chat turn".into());
        let started = thread.spawn(move || {
            // The one before told its windows and may still be writing its log.
            if let Some(before) = before {
                before.wait_for_end();
            }
            chat.gate.begin();
            chat.run(&runs, &ask);
        });
        if let Err(error) = started {
            turn.tell(unavailable(&error.to_string()));
            drop(run::Ending {
                chat: inner,
                turn: &turn,
                done: false,
            });
        }
        Sent::Started(window)
    }

    fn turn(&self) -> Option<Arc<Turn>> {
        locked(&self.inner.state).turn.clone()
    }

    /// The latest turn with this id, or else this request id.
    fn find(&self, turn: Option<&str>, request: Option<&str>) -> Option<Arc<Turn>> {
        self.turn()
            .filter(|t| locked(&t.live).matches(turn, request))
    }

    /// The turn that runs or ran last; None when that is not the one named.
    pub fn status(&self, turn: Option<&str>, request: Option<&str>) -> Option<TurnStatus> {
        self.find(turn, request).map(|t| locked(&t.live).status())
    }

    /// Watch that turn, from everything it said so far. None when it is not the one named.
    pub fn attach(&self, turn: Option<&str>, request: Option<&str>) -> Option<Window> {
        self.find(turn, request).map(|t| t.attach())
    }

    /// Stop the turn named: nothing more is allowed, omp ends it or is ended, and it is not taken up
    /// again. False when it does not run.
    pub fn stop(&self, turn: Option<&str>, request: Option<&str>) -> bool {
        let Some(turn) = self.find(turn, request).filter(|t| t.running()) else {
            return false;
        };
        {
            let mut mark = locked(&self.inner.mark);
            turn.stopped.store(true, Ordering::SeqCst);
            mark.clear();
        }
        turn.stop();
        true
    }

    /// Give a person's answer to a question of the turn that runs, as
    /// [`Turns::answer`](crate::agent_turn::Turns::answer).
    pub fn answer(&self, id: &str, choice: Option<&str>) -> bool {
        let Some(turn) = self.turn() else {
            return false;
        };
        let Some(omp) = locked(&turn.in_omp).clone() else {
            return false;
        };
        let taken = omp.turns.answer(id, choice);
        if taken {
            // A person's time is not silence.
            locked(&self.inner.pulse).alive(self.inner.now());
            locked(&turn.live).resolve_permission(id);
        }
        taken
    }

    /// Put a note into the turn that runs. Returns how many wait.
    ///
    /// # Errors
    /// [`NoteRefused`], also when no turn runs.
    pub fn note(&self, note: impl Into<Note>) -> Result<usize, NoteRefused> {
        let note = note.into();
        note.check()?;
        let turn = self.turn().ok_or(NoteRefused::Idle)?;
        let live = locked(&turn.live);
        if !live.running() {
            return Err(NoteRefused::Idle);
        }
        self.inner.notes.add(MASTER, note)
    }

    /// The notes for the chat's omp, which reads them after a tool.
    pub fn hand_over_notes(&self) -> Vec<String> {
        let notes = self.inner.notes.drain(MASTER);
        self.inner.spoken(&notes);
        notes.into_iter().map(|note| note.text).collect()
    }

    /// The notes that wait.
    pub fn notes(&self) -> &Notes {
        &self.inner.notes
    }

    /// Lets background work wait while a turn runs.
    pub fn gate(&self) -> &ChatGate {
        &self.inner.gate
    }

    /// The agent still writes the arguments of a call in `session`: a sign of life omp's own stream
    /// does not carry. False when that session has no running turn.
    pub fn still_writing(&self, session: &str) -> bool {
        let mut pulse = locked(&self.inner.pulse);
        let ours = matches!(&pulse.of, Some((_, s)) if s == session);
        if ours {
            let now = self.inner.now();
            pulse.alive(now);
        }
        ours
    }

    /// The session the next prompt goes to; None: a new one.
    pub fn session(&self) -> Option<String> {
        locked(&self.inner.state).session.clone()
    }

    /// The last `limit` records of the log of turns, oldest first.
    pub fn recent_turns(&self, limit: usize) -> Vec<Value> {
        locked(&self.inner.log).recent(limit)
    }

    fn stop_and_wait(&self) {
        self.stop(None, None);
        if let Some(turn) = self.turn() {
            turn.wait_for_end();
        }
    }

    /// Leave the session omp has open: two open ones share what only one can have. The caller holds
    /// `work`.
    fn close_session(&self) {
        let (omp, session) = {
            let mut state = locked(&self.inner.state);
            (state.omp.clone(), state.session.take())
        };
        if let (Some(omp), Some(session)) = (omp, session) {
            let params = json!({ "sessionId": session });
            // A session that cannot be closed is only left.
            let _ = omp
                .client()
                .request("session/close", Some(params), within(SESSION))
                .wait();
        }
    }

    /// Go on with an old session. A running turn is stopped first.
    ///
    /// After a crash of the engine no omp runs yet, so this forgets the turn that was cut off
    /// also for the same session: a window that wants it attaches before the load.
    ///
    /// # Errors
    /// Why it could not be opened. The next prompt then starts a new one.
    pub fn load(&self, session: &str) -> Result<(), String> {
        if !is_session_id(session) {
            return Err("this is not a session id".into());
        }
        self.stop_and_wait();
        let inner = &self.inner;
        let _work = locked(&inner.work);
        let alive = {
            let state = locked(&inner.state);
            let alive = (state.omp.as_ref()).is_some_and(|omp| !omp.client().is_dead());
            if alive && state.session.as_deref() == Some(session) {
                return Ok(());
            }
            alive
        };
        // The last turn was of the other session.
        inner.choose_session();
        if alive {
            self.close_session();
            let omp = inner.omp()?;
            let loaded = inner.load_into(&omp, session);
            if !omp.client().is_dead() {
                return loaded;
            }
        }
        // A new omp opens it.
        locked(&inner.state).session = Some(session.to_owned());
        if let Err(error) = inner.omp() {
            locked(&inner.state).session = None;
            return Err(error);
        }
        if locked(&inner.state).session.is_none() {
            return Err("The previous chat session could not be loaded. A new session will start with your next message.".into());
        }
        Ok(())
    }

    /// Whether an omp or a session is being started or changed now.
    pub fn opening(&self) -> bool {
        matches!(self.inner.work.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// Does `work` with omp and the chat's session, which are opened first when there are none. A turn that runs goes on.
    ///
    /// # Errors
    /// Why there is no session.
    pub fn in_session<T>(&self, work: impl FnOnce(&AcpClient, &str) -> T) -> Result<T, String> {
        let (omp, session) = {
            let _work = locked(&self.inner.work);
            let omp = self.inner.omp()?;
            let session = self.inner.session(&omp)?;
            (omp, session)
        };
        Ok(work(omp.client(), &session))
    }

    /// Leave the session; the next prompt opens a new one. A running turn is stopped first.
    pub fn new_session(&self) {
        self.stop_and_wait();
        let _work = locked(&self.inner.work);
        self.inner.choose_session();
        self.close_session();
        self.inner.app.changed();
    }

    /// Start omp again because a person asked for it. A running turn goes on in the new one.
    ///
    /// # Errors
    /// Why it did not work, or that a new start is under way.
    pub fn recover(&self) -> Result<(), String> {
        let inner = &self.inner;
        if let Some(turn) = self.turn().filter(|t| t.running()) {
            let omp = locked(&turn.in_omp).clone().ok_or(RECOVERING)?;
            if locked(&inner.mark).is_set() {
                return Err(RECOVERING.into());
            }
            let reason = "Recovery was requested from the window, so the harness is canceling and respawning the agent process in place.";
            return if inner.interrupt(&turn, &omp, reason) {
                {
                    // Whoever asks gets the whole budget again.
                    let mut pulse = locked(&inner.pulse);
                    let now = inner.now();
                    pulse.acted = Some((HealthAction::Recover, now));
                    reason.clone_into(&mut pulse.acted_why);
                    pulse.episode = new_episode(now);
                }
                self.wait_for_next(omp.number);
                Ok(())
            } else {
                Err("The turn is being stopped.".into())
            };
        }
        let _work = locked(&inner.work);
        let (omp, had) = {
            let mut state = locked(&inner.state);
            state.forget_fresh();
            (state.omp.take(), state.session.clone())
        };
        if let Some(omp) = omp
            && !inner.let_go(omp.omp)
        {
            return Err(NOT_STOPPED.into());
        }
        inner.omp()?;
        if locked(&inner.state).session == had {
            Ok(())
        } else {
            Err("The chat session could not be resumed. The next message starts a new one.".into())
        }
    }

    /// Go on at the next need with `session`, which another program had open until now and has let go.
    pub fn take_over(&self, session: &str) {
        if !is_session_id(session) {
            return;
        }
        {
            let mut state = locked(&self.inner.state);
            state.session = Some(session.to_owned());
            // As after an idle time: a start that fails loses nothing.
            state.rested = Some(session.to_owned());
            state.why = "because another part of LUCID runs the chat now";
            // No omp of this program has this number.
            state.prompted = Some(Prompted {
                omp: 0,
                session: session.to_owned(),
            });
        }
        self.inner.app.changed();
    }

    /// The next new session stands in for one that another program had, in the mode and with the model it had there.
    pub fn stand_in(&self) {
        locked(&self.inner.state).in_place = true;
    }

    /// Show `text` with the next turn, once.
    pub fn tell_next(&self, text: &'static str) {
        locked(&self.inner.state).news = Some(text);
    }

    /// As [`shut_down`](Self::shut_down), and the session for another program to go on with. None when there is none omp
    /// could open again, or omp may still run.
    pub fn hand_over(&self) -> Option<String> {
        let gone = self.shut_down();
        let mut state = locked(&self.inner.state);
        state.forget_fresh();
        state.session.clone().filter(|_| gone)
    }

    /// Stop the turn, end omp, and start neither again. True once omp's end is confirmed.
    pub fn shut_down(&self) -> bool {
        locked(&self.inner.state).starts = Starts::Shut;
        self.stop_and_wait();
        let _work = locked(&self.inner.work);
        let old = {
            let mut state = locked(&self.inner.state);
            let omp = state.omp.take().map(|live| live.omp);
            [omp, state.leaving.take()]
        };
        let mut gone = true;
        for omp in old.into_iter().flatten() {
            gone &= self.inner.let_go(omp);
        }
        gone
    }
}
