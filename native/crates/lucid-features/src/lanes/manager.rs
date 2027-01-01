// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes themselves (`FleetLaneManager` of `desktop/fleet_lanes.ts`): open, prompt, watch,
//! stop, close, promote and demote, and come back after the engine was gone.
//!
//! A lane is one omp session of its own. Its omp is started by [`lucid_models::omp_start`], its
//! turns run on [`lucid_session::agent_turn::Turns`], and what may run without a person is decided
//! by the [`Judge`] the host gives for it. With a [`HolderPool`] the omp is a child of a
//! `lucid-holder`, so it outlives this process and the next engine takes the lane back
//! ([`LaneManager::restore`]).
//!
//! # What a lane costs
//!
//! | lane | processes | threads here |
//! | --- | --- | --- |
//! | parked | none | none |
//! | idle | its holder and its omp | one: the link's reader, asleep in `read` |
//! | in a turn | the same | two more: the caller of `prompt`, and the turn's clock |
//!
//! An idle lane gives its omp back after [`LaneConfig::park_after`] and is parked: its record stays
//! on disk, and the next prompt starts an omp again with the same session. One more thread, for all
//! lanes together, sleeps until the next lane is due to be parked, and ends when none is.
//!
//! # Locks
//!
//! `Lane::state` guards one lane; the list of lanes has its own lock. Neither is held across a call
//! to omp, to the host, or to a sink. `Lane::records` is held from the picture of a lane to its
//! write, so that the files on disk get the pictures in their order; it is taken before
//! `Lane::state`, never after.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "the switches and the allow or refuse of the routes, as the TypeScript carries them"
)]

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lucid_base::health_watch::{
    CompactionWatch, HealthAction, HealthEpisode, new_episode, on_activity,
};
use lucid_models::acp::{AcpClient, AcpError, HeldIo, Pending, RequestOpts, Trim};
use lucid_models::acp_client_caps::acp_interactive_client_caps;
use lucid_models::omp_start::{Omp, Ready, remove_held_folder};
use lucid_policy::managed_config::{DangerKind, RiskTier, danger_mode_allowed, managed_policy_now};
use lucid_relay_client::answer_chips::{ChipCode, ToolOutcome, tool_chip};
use lucid_relay_client::linediff::DiffStat;
use lucid_session::agent_turn::{
    CHANGES_SETTINGS, Command, Decision, Judge, Limits, MAY_CHANGE_SETTINGS, Meaning, Prompt,
    Question, Request, TurnEvent, Turns, Verdict,
};
use lucid_session::session_owner::{OwnerLane, lane_holds_session};
use lucid_session::tool_code::ToolCode;
use lucid_workspace::fleet_resources::{PressureSample, lane_admission, push_sample};
use lucid_workspace::write_claims::{WaitView, WriteClaims};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::channel::{CHANNEL_ENV, LaneChannels, mint_channel_key, without_agent_token};
use super::holder::{
    HELD_BUSY_KEEP, HELD_IDLE_KEEP, HeldLaneRecord, HeldSpawn, HolderIdentity, HolderLink,
    HolderPool, InFlight, LaneTurnRecord, RemotePolicy, SystemProbe, end_holder_process,
    holder_identity, holder_process_alive,
};
use super::remote_policy::OffTask;
use super::view::{
    Answered, ApprovalScope, FleetStatus, HealthMark, LaneEvent, LaneImage, LaneSession,
    LaneSessionRecord, LaneStatus, LaneView, LiveTurn, PendingApproval, Promoted, QueuedView,
    Resources, Staged, StagedPrompt, ToolStatus, UsageView,
};
use crate::aos::AosLaneInput;
use crate::call_pulse::PulseTracker;
use crate::turn_progress::{DurationHistory, LastHealth, ProgressInput, progress_view};

/// A question nobody answered is refused after this long.
const APPROVAL_TIMEOUT: Duration = Duration::from_mins(10);
/// An allow counts from this long after its question opened, and after an answer on the lane named
/// another one: the second press of a double click lands on what was just painted.
const ASK_SETTLE: Duration = Duration::from_millis(500);
/// The bound of each request of the handshake.
const HANDSHAKE: Duration = Duration::from_secs(30);
/// How long the check of the folder may wait for the filesystem.
const STAT_DIR: Duration = Duration::from_secs(10);
/// The turns kept per lane.
pub const TRANSCRIPT_MAX_TURNS: usize = 40;
const TRANSCRIPT_MAX_TURN_CHARS: usize = 200_000;
const RESUME_MAX_TURN_CHARS: usize = 8_000;
const THINKING_MAX_CHARS: usize = 8_000;
const TRANSCRIPT_MAX_TOOLS: usize = 64;
const RAN_TITLES_MAX: usize = 40;
const RAN_TITLE_CHARS: usize = 160;
const QUEUE_MAX: usize = 8;
const STAGE_IDS_KEPT: usize = 64;
/// Writes that wait for their call to end, per lane.
const WRITES_KEPT: usize = 256;

mod health;
mod remote;

pub use health::{HealthActed, LaneHealth, OpenCallView, PulseTarget, StoppedCommand};

const BUSY: &str = "agent is busy - one turn at a time per agent";

/// Each guarded value is whole between two statements.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The first `max` UTF-16 units of `text`, as `slice(0, max)`.
fn head16(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

fn clipped(text: &str, max: usize) -> String {
    let head = head16(text, max);
    if head.len() < text.len() {
        format!("{head}\u{2026}[truncated]")
    } else {
        text.to_owned()
    }
}

/// `text.replace(/\s+/g, " ").trim()`.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Anything omp says of the lane's session is a sign of life; its compaction notices hold the ladder off.
fn heard(state: &mut State, method: &str, params: &Value, now: i64) {
    let Some(session) = params["sessionId"].as_str() else {
        return;
    };
    if state.session_id.as_deref() != Some(session) {
        return;
    }
    if method == "session/update" {
        state.last_activity_at = now;
        state.episode = on_activity(&state.episode, ms_f64(now));
    } else {
        let owner = state.session_id.clone();
        state.compaction.observe(method, session, owner.as_deref());
    }
}

fn says_cancel(text: &str) -> bool {
    text.to_ascii_lowercase().contains("cancel")
}

/// Epoch milliseconds as the number the TypeScript shapes carry.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "milliseconds since 1970 are far below 2^53"
)]
fn ms_f64(ms: i64) -> f64 {
    ms as f64
}

/// Whether `id` is a lane id: `lane-` and eight lowercase hex digits.
pub fn is_lane_id(id: &str) -> bool {
    id.strip_prefix("lane-").is_some_and(|hex| {
        hex.len() == 8
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// A well-formed stage id from a request body: 8 to 64 letters, digits, `_` or `-`.
pub fn parse_stage_id(raw: &Value) -> Option<&str> {
    raw.as_str().filter(|id| {
        (8..=64).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

/// A lane, as the host is asked about it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaneRef {
    /// The lane.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
}

/// What the engine gives the lanes. One object, so that a lane and the chat are told the same.
pub trait LaneHost: Send + Sync {
    /// The start of omp for this lane, complete and in its sandbox
    /// ([`lucid_models::omp_start::Launch`]). A new one for every start. `running`: the lane's omp
    /// runs already, under the holder an earlier engine started it in; what only a new start waits
    /// for (a key store that is not ready) must not refuse it.
    ///
    /// # Errors
    /// Why nothing may start, in words for the card.
    fn ready(&self, lane: &LaneRef, running: bool) -> Result<Ready, String>;
    /// Who decides what this lane's tools may do without a person.
    fn judge(&self, lane: &LaneRef) -> Box<dyn Judge>;
    /// The main session's model, the default of a new lane.
    fn master_model(&self) -> String;
    /// Keep the line of a verdict the tier policy of a remote lane came to. `Err`: it is not recorded, and the
    /// call is refused. Without a controller nothing of a remote lane is allowed.
    ///
    /// # Errors
    /// Why the line was not kept.
    fn remote_verdict(
        &self,
        _lane_id: &str,
        _ruling: &str,
        _tier: RiskTier,
        _reason: &str,
    ) -> Result<(), String> {
        Err(remote::NOT_CONNECTED.into())
    }
    /// Whether `action` belongs to what the lane was told to do, as a model sees it. Asks a model: may block.
    fn off_task(&self, _model: &str, _assignment: &str, _action: &str) -> OffTask {
        OffTask::Unknown
    }
    /// The omp session the main chat holds, so that no lane loads it too.
    fn master_session_id(&self) -> Option<String> {
        None
    }
    /// The managed cap on lanes that are not stopped.
    fn max_lanes(&self) -> Option<usize> {
        None
    }
    /// Append a line to the durable ledger of lane sessions. Must not fail the lane.
    fn record_lane_session(&self, _record: &LaneSessionRecord) {}
    /// Hand the running turn of a lane an operator note. Without it a silent lane is not asked, and is restarted as the
    /// ladder says.
    fn interject(&self, _lane_id: &str, _note: &str) {}
    /// The operator notes still waiting for this lane; they open its next prompt.
    fn carried_notes(&self, _lane_id: &str) -> String {
        String::new()
    }
    /// The standing checkout briefing that opens every prompt of this lane; empty when it is alone.
    fn preface(&self, _lane: &LaneRef) -> String {
        String::new()
    }
    /// A write of this lane to `path` completed.
    fn on_write(&self, _lane: &LaneRef, _path: &str) {}
    /// A tool call of a lane, as omp sent it, for the tracker of the repository it works on.
    fn observe_call(&self, _session_id: Option<&str>, _call: &Value, _cwd: &str) {}
    /// What that tracker has cached for a lane. Read for every view, so it must not wait.
    fn repo(&self, _session_id: Option<&str>, _cwd: &str) -> Option<Value> {
        None
    }
    /// A reading of the machine, when one is to be had now.
    fn pressure(&self) -> Option<PressureSample> {
        None
    }
    /// Now, epoch ms.
    fn now(&self) -> i64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }
    /// A line for the engine's log. Never a prompt, a token or a key.
    fn log(&self, _line: &str) {}
    /// Where omp's stderr of a lane is appended.
    fn acp_log(&self) -> Option<PathBuf> {
        None
    }
}

/// What the lanes share with the chat, and how they rest.
#[derive(Debug)]
#[non_exhaustive]
pub struct LaneConfig {
    /// The holders lanes run under; `None`: lanes are this process's children and end with it.
    pub holders: Option<HolderPool>,
    /// The write claims of every session of this engine.
    pub claims: Arc<WriteClaims>,
    /// The turn and tool lengths of every session of this engine.
    pub history: Arc<Mutex<DurationHistory>>,
    /// How long a lane may idle before it gives its omp back; `None`: never.
    pub park_after: Option<Duration>,
    /// How long a question is open before an allow counts. A refusal counts at once.
    pub ask_settle: Duration,
}

impl LaneConfig {
    /// Claims and history shared with whoever else holds them; lanes park after a quarter of an
    /// hour, which is as long as a holder keeps an idle lane without an engine.
    pub fn new(
        holders: Option<HolderPool>,
        claims: Arc<WriteClaims>,
        history: Arc<Mutex<DurationHistory>>,
    ) -> Self {
        Self {
            holders,
            claims,
            history,
            park_after: Some(HELD_IDLE_KEEP),
            ask_settle: ASK_SETTLE,
        }
    }
}

/// What to open a lane with.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SpawnOptions {
    /// Its folder.
    pub cwd: String,
    /// Its id, when the caller names it.
    pub id: Option<String>,
    /// Its model; the main session's when empty.
    pub model: Option<String>,
    /// Its name; the folder's when empty.
    pub name: Option<String>,
    /// A controller lane, pinned supervised.
    pub supervised: bool,
    /// The policy of a remote pairing's lane; only with `supervised`.
    pub remote: Option<RemotePolicy>,
    /// A recorded session to bring back as this lane's own.
    pub resume: Option<Resume>,
    /// The worktree the engine created for it, as it recorded it.
    pub worktree: Option<Value>,
}

impl SpawnOptions {
    /// A lane in `cwd`, everything else by default.
    pub fn in_folder(cwd: impl Into<String>) -> Self {
        Self {
            cwd: cwd.into(),
            ..Self::default()
        }
    }
}

/// A recorded session to bring back.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct Resume {
    /// The omp session.
    pub session_id: String,
    /// Its conversation, read from disk.
    pub transcript: Vec<LaneTurnRecord>,
    /// Its turn count.
    pub turns: u64,
}

/// Where a lane's events go.
pub type Sink = Arc<dyn Fn(&LaneEvent) + Send + Sync>;
/// Where every lane's events go.
pub type Observer = Arc<dyn Fn(&str, &LaneEvent) + Send + Sync>;
/// Turns a staged prompt's text and its file ids into the text that is sent, or refuses it.
pub type Expander<'a> = &'a dyn Fn(&str, &[String]) -> Result<String, String>;

/// A lane that gave its omp back, as it lies on disk beside the holder records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParkedRecord {
    v: u8,
    lane_id: String,
    name: String,
    cwd: String,
    model: String,
    session_id: Option<String>,
    can_load_session: bool,
    turns: u64,
    transcript: Vec<LaneTurnRecord>,
    supervised: bool,
    auto_approve: bool,
    remote: Option<RemotePolicy>,
    hub_session_id: Option<String>,
    created_at: i64,
    status: String,
    worktree: Option<Value>,
}

/// The lane's own switches, as its judge reads them.
#[derive(Default)]
struct Flags {
    auto: AtomicBool,
    remote: AtomicBool,
    /// What the remote policy made of requests whose questions wait, by question id.
    judged: Mutex<HashMap<String, remote::Judged>>,
    /// The request last judged, until [`Judge::parked`] names its question.
    judging: Mutex<Option<remote::Judged>>,
    session_allow: Mutex<Vec<Grant>>,
    /// Where an allow without a person is told.
    told: OnceLock<(Weak<Inner>, Weak<Lane>)>,
}

/// The host's judge, and over it the lane's auto mode and its session grants. Neither reaches a
/// request the judge refuses or always asks about.
struct LaneJudge {
    inner: Box<dyn Judge>,
    flags: Arc<Flags>,
}

impl LaneJudge {
    /// A remote lane asks its pairing's policy. What the host's rules refuse stays refused.
    fn remote(&self, request: Request<'_>, verdict: Verdict) -> Verdict {
        if let Verdict::Refuse { .. } = verdict {
            return verdict;
        }
        let told = self.flags.told.get();
        if request.plan {
            return Verdict::Refuse {
                reason: "a remote agent starts no plan".into(),
            };
        }
        let found = told.and_then(|(inner, lane)| Some((inner.upgrade()?, lane.upgrade()?)));
        let policy = found.as_ref().and_then(|(_, lane)| lane.state().remote);
        let (Some((inner, lane)), Some(policy)) = (found, policy) else {
            return Verdict::Refuse {
                reason: remote::NOT_CONNECTED.into(),
            };
        };
        let (verdict, judged) = remote::judge(&inner, &lane, &policy, &request);
        *locked(&self.flags.judging) = judged;
        verdict
    }
}

/// What a grant for the lane's lifetime covers: one tool, as omp names it, and one kind of call.
#[derive(PartialEq, Eq)]
struct Grant {
    tool: Option<String>,
    kind: String,
}

impl Grant {
    fn of(tool: Option<&str>, kind: Option<&str>) -> Self {
        Self {
            tool: tool.map(str::to_owned),
            kind: head16(kind.or(tool).unwrap_or("action"), 80).to_owned(),
        }
    }

    /// The tool, or the kind when omp names none: what a card and the view call it.
    fn name(&self) -> &str {
        self.tool.as_deref().unwrap_or(&self.kind)
    }
}

/// Whether an `elicitation/create` is omp's approval of one tool call, as `toolApproval` of
/// `desktop/tool_approval.ts` reads it: the tool's name on the first line and an option that
/// approves this call. A lane answers no other form.
fn approves_a_tool(params: &Value) -> bool {
    let first = params["message"]
        .as_str()
        .and_then(|message| message.strip_prefix("Allow tool: "))
        .map(|rest| rest.split_once('\n').map_or(rest, |(first, _)| first));
    let named = first.is_some_and(|name| {
        !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || c == '\u{feff}')
    });
    let options = params["requestedSchema"]["properties"]["value"]["enum"].as_array();
    named
        && options.is_some_and(|options| {
            options
                .iter()
                .any(|o| matches!(o.as_str(), Some("Approve" | "Approve Once")))
        })
}

/// `text` in at most `max` UTF-16 units. One that is cut says so and by how much: what is left out
/// may be the part that matters to the person who answers.
fn shown_part(text: &str, max: usize) -> String {
    let units = |text: &str| text.encode_utf16().count();
    let length = units(text);
    if length <= max {
        return text.to_owned();
    }
    let mark = |left: usize| format!(" \u{2026} ({left} more characters, not shown here)");
    let head = head16(text, max.saturating_sub(units(&mark(length))));
    format!("{head}{}", mark(length - units(head)))
}

/// What a request runs, for the line that tells of it: the command or the code, else omp's own
/// words, else the arguments. The title stands only when omp gives nothing else.
fn told_of(request: &Request<'_>) -> String {
    let argument = |key| request.arguments?.get(key)?.as_str();
    let text = argument("command")
        .or_else(|| argument("code"))
        .or(request.description)
        .map(str::to_owned)
        .or_else(|| request.arguments.map(Value::to_string));
    let text = text.as_deref().or(request.agents_title);
    let text = text.or(request.kind).or(request.tool);
    shown_part(text.unwrap_or("a privileged action"), 300)
}

impl Judge for LaneJudge {
    fn parked(&self, question: &Question) {
        if let Some(judged) = locked(&self.flags.judging).take() {
            locked(&self.flags.judged).insert(question.id.clone(), judged);
        }
        self.inner.parked(question);
    }

    fn judge(&self, request: Request<'_>) -> Verdict {
        let verdict = self.inner.judge(request);
        if self.flags.remote.load(Ordering::SeqCst) {
            return self.remote(request, verdict);
        }
        let switched = self.flags.auto.load(Ordering::SeqCst);
        // Organization policy may forbid auto mode while it is on; a lane then asks as any other.
        let auto =
            switched && danger_mode_allowed(DangerKind::Exec, managed_policy_now().policy.config());
        let (always, settings) = match &verdict {
            Verdict::Allow { .. } | Verdict::Refuse { .. } => return verdict,
            // A plan starts when a person says so.
            Verdict::Ask => (request.plan, false),
            Verdict::AskCommand(command) => (
                // A command that only names a settings file is not held up in auto mode.
                command.always_ask && !(auto && command.reason == MAY_CHANGE_SETTINGS),
                command.reason == CHANGES_SETTINGS,
            ),
            Verdict::AskSite { confirm, .. } => (*confirm, false),
            Verdict::AskFolder(_) => (true, false),
        };
        // Auto mode asks nothing, and a change of the settings is a person's: it is refused then.
        if settings && switched {
            return Verdict::Refuse {
                reason: format!(
                    "{CHANGES_SETTINGS}, which full auto does not allow. Ask the user to do it"
                ),
            };
        }
        if always {
            return verdict;
        }
        let asked = Grant::of(request.tool, request.kind);
        let mode = if auto {
            "auto"
        } else if locked(&self.flags.session_allow).contains(&asked) {
            "session"
        } else {
            return verdict;
        };
        if let Some((inner, lane)) = self.flags.told.get()
            && let (Some(inner), Some(lane)) = (inner.upgrade(), lane.upgrade())
        {
            let summary = told_of(&request);
            inner.emit(&lane, &LaneEvent::AutoApproved { summary, mode });
        }
        Verdict::Allow {
            reason: format!("the agent's {mode} grant"),
        }
    }

    fn denied_now(&self, command: &Command) -> bool {
        self.inner.denied_now(command)
    }

    fn remember(&self, question: &Question, meaning: Meaning) -> Result<(), String> {
        self.inner.remember(question, meaning)
    }

    fn record(&self, decision: &Decision) {
        self.inner.record(decision);
    }
}

/// The holder a lane's omp runs under.
struct Held {
    identity: HolderIdentity,
    holder_id: String,
    endpoint: String,
    token: String,
    channel: String,
    in_flight: Option<InFlight>,
    /// The folder the omp was started in; removed when the lane's omp has ended.
    start_folder: Option<PathBuf>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one fact about the lane"
)]
struct State {
    /// The ask of a remote lane that waits for a decision.
    remote_ask: Option<remote::Parked>,
    name: String,
    model: String,
    status: LaneStatus,
    created_at: i64,
    last_activity_at: i64,
    turns: u64,
    omp: Option<Omp>,
    /// Which omp the lane speaks to; an event of an earlier one is dropped.
    generation: u64,
    session_id: Option<String>,
    hub_session_id: Option<String>,
    sinks: Vec<(u64, Sink)>,
    supervised: bool,
    remote: Option<RemotePolicy>,
    busy: bool,
    promoted: bool,
    transcript: Vec<LaneTurnRecord>,
    live_text: String,
    live_tools: Vec<String>,
    live_thinking: String,
    live_tool_records: Vec<Value>,
    open_calls: usize,
    /// Calls of this turn that ended.
    steps_done: u32,
    /// Writes named by an open call: the call's id and the path.
    writes: Vec<(String, String)>,
    last_prompt: Option<String>,
    last_images: Vec<LaneImage>,
    can_load_session: bool,
    resume_context: Option<String>,
    respawns: u64,
    queue: Vec<StagedPrompt>,
    stage_ids: Vec<String>,
    turn_started_at: Option<i64>,
    waiting: Option<WaitView>,
    /// The record's `started` for the omp an earlier engine opened; written back as it was.
    started: Option<bool>,
    /// That omp was taken back without `started`: the next prompt starts it again.
    unchecked: bool,
    /// The question the lane shows as open, and since when.
    open_ask: Option<(String, Instant)>,
    /// When an answer was last refused because it named another question.
    refused_at: Option<Instant>,
    last_usage: Option<UsageView>,
    held: Option<Held>,
    worktree: Option<Value>,
    recovering: bool,
    last_recovery: Result<(), String>,
    /// The stall episode of the turn: how often it was asked and restarted.
    episode: HealthEpisode,
    /// The compaction omp says it is in, which holds the ladder off.
    compaction: CompactionWatch,
    /// What the ladder did last: how, why and when.
    last_health: Option<(HealthAction, String, i64)>,
    /// The ladder ended the omp of the turn that runs.
    restarted: bool,
    /// The watch over the oldest open call.
    pulse: PulseTracker,
    /// Changes whenever the lane is used; a park that was planned for another value is void.
    idle_mark: u64,
    parked: bool,
    /// The omp the lane gave back is still ending.
    parking: bool,
    /// This engine let go of the lane's omp and leaves it to the next one.
    detached: bool,
}

struct Lane {
    id: String,
    cwd: String,
    turns: Turns,
    flags: Arc<Flags>,
    state: Mutex<State>,
    /// A recovery ended, or the omp of a parked lane did.
    recovered: Condvar,
    /// Held while a request is sent whose id is read back.
    sending: Mutex<()>,
    /// Held while one of the lane's records is written or removed.
    records: Mutex<()>,
}

impl Lane {
    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    fn reference(&self) -> LaneRef {
        LaneRef {
            id: self.id.clone(),
            name: self.state().name.clone(),
            cwd: self.cwd.clone(),
        }
    }
}

/// How a turn's prompt gets to omp.
enum TurnSend {
    /// A new `session/prompt`.
    New {
        text: String,
        images: Vec<LaneImage>,
    },
    /// The one an earlier engine sent; the holder replays what omp said since.
    Adopt { request_id: u64, link: HolderLink },
}

enum StartError {
    /// The host refused the start: its own words.
    Refused(String),
    /// The start failed.
    Failed(String),
}

impl StartError {
    fn into_text(self) -> String {
        match self {
            Self::Refused(why) | Self::Failed(why) => why,
        }
    }
}

#[derive(Default)]
struct Parking {
    due: Vec<(Instant, Weak<Lane>, u64)>,
    running: bool,
}

struct Inner {
    host: Arc<dyn LaneHost>,
    holders: Option<HolderPool>,
    channels: Arc<LaneChannels>,
    claims: Arc<WriteClaims>,
    history: Arc<Mutex<DurationHistory>>,
    park_after: Option<Duration>,
    ask_settle: Duration,
    lanes: Mutex<Vec<Arc<Lane>>>,
    observers: Mutex<Vec<(u64, Observer)>>,
    unreached: Mutex<HashMap<String, String>>,
    resumed: Mutex<HashMap<String, JoinHandle<()>>>,
    auto_default: AtomicBool,
    pressure: Mutex<Vec<PressureSample>>,
    next: AtomicU64,
    parking: Mutex<Parking>,
    parking_due: Condvar,
}

/// The lanes of one engine. Clones share them.
#[derive(Clone)]
pub struct LaneManager {
    inner: Arc<Inner>,
}

impl fmt::Debug for LaneManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaneManager")
            .field("lanes", &locked(&self.inner.lanes).len())
            .field("held", &self.inner.holders.is_some())
            .finish_non_exhaustive()
    }
}

/// What a call about one lane answers: its view, or why not.
pub type LaneResult = Result<LaneView, String>;

impl Inner {
    fn lane(&self, id: &str) -> Option<Arc<Lane>> {
        locked(&self.lanes)
            .iter()
            .find(|lane| lane.id == id)
            .cloned()
    }

    fn all(&self) -> Vec<Arc<Lane>> {
        locked(&self.lanes).clone()
    }

    fn hub(&self) -> Option<String> {
        self.host.master_session_id()
    }

    /// Tell the lane's sinks and every observer. A sink that panics is a dead sink, not a dead lane.
    fn emit(&self, lane: &Lane, event: &LaneEvent) {
        let sinks: Vec<Sink> = lane
            .state()
            .sinks
            .iter()
            .map(|(_, sink)| Arc::clone(sink))
            .collect();
        for sink in sinks {
            let _ = catch_unwind(AssertUnwindSafe(|| sink(event)));
        }
        let observers: Vec<Observer> = locked(&self.observers)
            .iter()
            .map(|(_, observer)| Arc::clone(observer))
            .collect();
        for observer in observers {
            let _ = catch_unwind(AssertUnwindSafe(|| observer(&lane.id, event)));
        }
    }

    fn set_status(&self, lane: &Lane, status: LaneStatus) {
        {
            let mut state = lane.state();
            if state.status == status {
                return;
            }
            state.status = status;
            state.last_activity_at = self.host.now();
        }
        self.emit(lane, &LaneEvent::Status(status));
    }

    fn ledger(&self, lane: &Lane, event: &'static str, promoted: bool) {
        let record = {
            let state = lane.state();
            let Some(session_id) = state.session_id.clone() else {
                return;
            };
            let carried = format!(
                "{} turn{} carried",
                state.turns,
                if state.turns == 1 { "" } else { "s" }
            );
            LaneSessionRecord {
                at: self.host.now(),
                lane_id: lane.id.clone(),
                name: state.name.clone(),
                cwd: lane.cwd.clone(),
                session_id,
                event,
                model: promoted.then(|| state.model.clone()),
                note: promoted.then_some(carried),
                hub: if promoted {
                    None
                } else {
                    state.hub_session_id.clone()
                },
            }
        };
        // A broken ledger never blocks a lane.
        let _ = catch_unwind(AssertUnwindSafe(|| self.host.record_lane_session(&record)));
    }

    /// Why `session_id` may not be loaded into a lane now.
    fn claim_refusal(&self, session_id: Option<&str>, except: Option<&str>) -> Option<String> {
        let session_id = session_id?;
        if self.host.master_session_id().as_deref() == Some(session_id) {
            return Some("its session is open in the main composer. Open it there, or switch Main to another session first.".into());
        }
        self.all().into_iter().find_map(|lane| {
            let state = lane.state();
            let holds = Some(lane.id.as_str()) != except
                && state.session_id.as_deref() == Some(session_id)
                && lane_holds_session(state.status.as_str());
            holds.then(|| {
                format!(
                    "its session is already running in agent \"{}\".",
                    state.name
                )
            })
        })
    }

    fn admission(&self) -> lucid_workspace::fleet_resources::LaneAdmission {
        let mut history = locked(&self.pressure);
        if let Some(sample) = self.host.pressure()
            && history.last().is_none_or(|last| sample.at > last.at)
        {
            push_sample(&mut history, sample);
        }
        lane_admission(&history)
    }

    // ── Records ────────────────────────────────────────────────────────────────────────────────

    /// Write what a later engine needs to bring this lane back. A record that cannot be written
    /// costs only the comeback, so it never fails the lane.
    fn save_held(&self, lane: &Lane) {
        let Some(pool) = &self.holders else { return };
        let _order = locked(&lane.records);
        let record = {
            let state = lane.state();
            let (Some(held), Some(omp)) = (&state.held, &state.omp) else {
                return;
            };
            let client = omp.client();
            HeldLaneRecord {
                v: 1,
                lane_id: lane.id.clone(),
                holder_id: held.holder_id.clone(),
                endpoint: held.endpoint.clone(),
                token: held.token.clone(),
                pid: held.identity.pid,
                child_pid: held.identity.child_pid,
                start: held.identity.start.clone(),
                child_start: held.identity.child_start.clone(),
                channel: held.channel.clone(),
                name: state.name.clone(),
                cwd: lane.cwd.clone(),
                model: state.model.clone(),
                session_id: state.session_id.clone(),
                started: state.started,
                can_load_session: state.can_load_session,
                turns: state.turns,
                transcript: state.transcript.clone(),
                supervised: state.supervised,
                auto_approve: lane.flags.auto.load(Ordering::SeqCst),
                remote: state.remote,
                hub_session_id: state.hub_session_id.clone(),
                created_at: state.created_at,
                consumed: client.consumed_offset(),
                last_request_id: client.last_request_id(),
                in_flight: held.in_flight.clone(),
                runtime: None,
                worktree: state.worktree.clone(),
                start_folder: held
                    .start_folder
                    .as_ref()
                    .map(|f| f.to_string_lossy().into_owned()),
            }
        };
        if let Err(error) = pool.save(&record) {
            self.host.log(&format!(
                "[fleet] lane {}: its holder record was not written ({error})",
                lane.id
            ));
        }
    }

    /// The lane's omp is over: no later engine brings it back from its holder. `confirmed` says
    /// whether its end was. A holder that did not confirm is ended by its identity; one that may
    /// still run and cannot be told apart from a stranger keeps its record.
    fn forget_held(&self, lane: &Lane, confirmed: bool) {
        let held = lane.state().held.take();
        self.forget(lane, held, confirmed);
    }

    /// [`forget_held`](Self::forget_held) for a holder that was taken out of the lane already.
    fn forget(&self, lane: &Lane, held: Option<Held>, confirmed: bool) {
        let Some(held) = held else {
            if self.holders.is_none() {
                self.channels.forget(&lane.id);
            }
            return;
        };
        if !confirmed && !end_holder_process(&held.identity, &SystemProbe) {
            self.host.log(&format!(
                "[fleet] lane {}: its holder (pid {}) did not confirm the end and cannot be identified; its record is kept",
                lane.id, held.identity.pid
            ));
            return;
        }
        if let Some(pool) = &self.holders {
            let _order = locked(&lane.records);
            pool.remove_if(&lane.id, &held.holder_id);
        }
        if let Some(folder) = &held.start_folder {
            remove_held_folder(folder);
        }
    }

    fn parked_path(&self, lane_id: &str) -> Option<PathBuf> {
        Some(
            self.holders
                .as_ref()?
                .dir()
                .join(format!("{lane_id}.parked.json")),
        )
    }

    /// Write what brings a parked lane back. A lane that is not parked any more has no such record.
    fn write_parked(&self, lane: &Lane) {
        let Some(path) = self.parked_path(&lane.id) else {
            return;
        };
        let _order = locked(&lane.records);
        let record = {
            let state = lane.state();
            if !state.parked {
                return;
            }
            ParkedRecord {
                v: 1,
                lane_id: lane.id.clone(),
                name: state.name.clone(),
                cwd: lane.cwd.clone(),
                model: state.model.clone(),
                session_id: state.session_id.clone(),
                can_load_session: state.can_load_session,
                turns: state.turns,
                transcript: state.transcript.clone(),
                supervised: state.supervised,
                auto_approve: lane.flags.auto.load(Ordering::SeqCst),
                remote: state.remote,
                hub_session_id: state.hub_session_id.clone(),
                created_at: state.created_at,
                status: state.status.as_str().to_owned(),
                worktree: state.worktree.clone(),
            }
        };
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let written = serde_json::to_vec(&record)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                super::channel::write_private(&path, std::path::Path::new(&tmp), &text)
            });
        if let Err(error) = written {
            self.host.log(&format!(
                "[fleet] lane {}: its parked record was not written ({error})",
                lane.id
            ));
        }
    }

    fn remove_parked(&self, lane: &Lane) {
        if let Some(path) = self.parked_path(&lane.id) {
            let _order = locked(&lane.records);
            let _ = std::fs::remove_file(path); // no record is fine
        }
    }

    // ── The lane's omp ─────────────────────────────────────────────────────────────────────────

    fn new_lane(self: &Arc<Self>, id: String, cwd: String, state: State, auto: bool) -> Arc<Lane> {
        let flags = Arc::new(Flags::default());
        flags.auto.store(auto, Ordering::SeqCst);
        flags.remote.store(state.remote.is_some(), Ordering::SeqCst);
        let reference = LaneRef {
            id: id.clone(),
            name: state.name.clone(),
            cwd: cwd.clone(),
        };
        let judge = LaneJudge {
            inner: self.host.judge(&reference),
            flags: Arc::clone(&flags),
        };
        // A remote ask waits as long as its pairing says.
        let wait = state
            .remote
            .and_then(|policy| Duration::try_from_secs_f64(policy.approval_ms / 1000.0).ok());
        let limits = Limits {
            answer: wait.unwrap_or(APPROVAL_TIMEOUT),
            ..Limits::default()
        };
        let lane = Arc::new(Lane {
            id,
            cwd,
            turns: Turns::new(Box::new(judge), limits),
            flags,
            state: Mutex::new(state),
            recovered: Condvar::new(),
            sending: Mutex::new(()),
            records: Mutex::new(()),
        });
        let _ = lane
            .flags
            .told
            .set((Arc::downgrade(self), Arc::downgrade(&lane)));
        lane
    }

    /// The client of a new omp for `lane`, not started, as its current one.
    fn connect(
        self: &Arc<Self>,
        lane: &Arc<Lane>,
        answered: Vec<Value>,
    ) -> Result<(Omp, Option<PathBuf>), StartError> {
        // Only a reattach connects a lane that has its holder already.
        let running = lane.state().held.is_some();
        // A lane that is this engine's own child calls back on a channel of its own, as a held one
        // does, and has no agent token.
        let key = if self.holders.is_some() {
            None
        } else {
            let key = mint_channel_key().map_err(|e| StartError::Failed(e.to_string()))?;
            let taken = self.channels.register(&lane.id, &key);
            taken.map_err(StartError::Failed)?;
            Some(key)
        };
        let mut ready = self.host.ready(&lane.reference(), running).map_err(|why| {
            if key.is_some() {
                self.channels.forget(&lane.id);
            }
            StartError::Refused(why)
        })?;
        if let Some(key) = key {
            ready.map_env(|env| {
                let mut env = without_agent_token(env);
                env.retain(|(name, _)| name != CHANNEL_ENV);
                env.push((CHANNEL_ENV.to_owned(), key));
                env
            });
        }
        let generation = {
            let mut state = lane.state();
            state.generation += 1;
            state.generation
        };
        let mut handlers = lane.turns.handlers();
        let (turns_notify, weak) = (handlers.on_notify, Arc::downgrade(lane));
        let host = Arc::clone(&self.host);
        handlers.on_notify = Box::new(move |method, params| {
            if let Some(lane) = weak.upgrade() {
                heard(&mut lane.state(), method, params, host.now());
            }
            turns_notify(method, params);
        });
        let (inner, weak) = (Arc::downgrade(self), Arc::downgrade(lane));
        handlers.on_exit = Box::new(move |_| {
            if let (Some(inner), Some(lane)) = (inner.upgrade(), weak.upgrade()) {
                inner.exited(&lane, generation);
            }
        });
        let (inner, weak) = (Arc::downgrade(self), Arc::downgrade(lane));
        handlers.on_answered = Box::new(move |id| {
            if let (Some(inner), Some(lane)) = (inner.upgrade(), weak.upgrade()) {
                inner.answered(&lane, generation, id);
            }
        });
        let turns_requests = handlers.on_request;
        handlers.on_request = Box::new(move |method, params, responder| {
            if method == "elicitation/create" && !approves_a_tool(params) {
                responder.respond(json!({ "action": "decline" }));
            } else {
                turns_requests(method, params, responder);
            }
        });
        // An answer omp already has must not be given twice when a reattach replays the turn.
        handlers.skip_request = Box::new(move |id| answered.contains(id));
        let log = self.host.acp_log();
        let (omp, folder) = if self.holders.is_some() && lane.state().held.is_none() {
            let (omp, folder) = ready
                .connect_held(handlers, log)
                .map_err(|e| StartError::Failed(e.to_string()))?;
            (omp, Some(folder))
        } else {
            (ready.connect(handlers, log), None)
        };
        lane.state().omp = Some(omp.clone());
        Ok((omp, folder))
    }

    /// Start an omp for `lane` and open (or load) its session on it.
    fn start_agent(self: &Arc<Self>, lane: &Arc<Lane>, resume: bool) -> Result<(), StartError> {
        {
            let mut state = lane.state();
            (state.started, state.unchecked) = (None, false);
        }
        let (omp, folder) = self.connect(lane, Vec::new())?;
        let client = omp.client();
        if let Some(pool) = &self.holders {
            let launched = client.start_held(|spawn, env| -> Result<Arc<dyn HeldIo>, String> {
                let plan = HeldSpawn {
                    cmd: spawn.cmd.clone(),
                    args: spawn.args.clone(),
                    env,
                };
                let holder = pool.launch(&lane.id, plan, &spawn.cwd)?;
                let mut state = lane.state();
                if state.status == LaneStatus::Stopped {
                    drop(state);
                    holder.link.kill();
                    return Err("Agent stopped during launch.".into());
                }
                state.held = Some(Held {
                    identity: holder.identity,
                    holder_id: holder.holder_id,
                    endpoint: holder.endpoint,
                    token: holder.token,
                    channel: holder.channel,
                    in_flight: None,
                    start_folder: folder.clone(),
                });
                Ok(Arc::new(holder.link))
            });
            if let Err(why) = launched {
                // No omp will use the folder it was to start in.
                if let Some(folder) = &folder {
                    remove_held_folder(folder);
                }
                return Err(StartError::Failed(why));
            }
        } else {
            client.start();
        }
        Self::handshake(lane, client, resume).map_err(|e| StartError::Failed(e.to_string()))?;
        self.save_held(lane);
        self.ledger(lane, if resume { "respawn" } else { "spawn" }, false);
        Ok(())
    }

    /// `initialize`, then `session/new` (or `session/load` for a session that is brought back and
    /// an omp that says it can), then the model.
    fn handshake(lane: &Lane, client: &AcpClient, resume: bool) -> Result<(), AcpError> {
        let call = |method: &str, params: Value| {
            let opts = RequestOpts {
                timeout: Some(HANDSHAKE),
                signal: None,
            };
            client.request(method, Some(params), opts).wait()
        };
        let init = call(
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": acp_interactive_client_caps() }),
        )?;
        let can_load = init["agentCapabilities"]["loadSession"] == true;
        let known = {
            let mut state = lane.state();
            state.can_load_session = can_load;
            state.session_id.clone()
        };
        if let Some(session_id) = known.filter(|_| resume && can_load) {
            // omp replays its own session log: full memory, nothing sent again from here.
            call(
                "session/load",
                json!({ "sessionId": session_id, "cwd": lane.cwd, "mcpServers": [] }),
            )?;
            lane.state().resume_context = None;
        } else {
            let opened = call("session/new", json!({ "cwd": lane.cwd, "mcpServers": [] }))?;
            let id = opened["sessionId"]
                .as_str()
                .or_else(|| opened["id"].as_str());
            let Some(id) = id else {
                return Err(AcpError::Dead("agent returned no session id".into()));
            };
            let mut state = lane.state();
            state.session_id = Some(id.to_owned());
            // A new session gets the recorded conversation before the next prompt.
            state.resume_context = (resume && !state.transcript.is_empty())
                .then(|| resume_preamble(&state.transcript));
        }
        let (session_id, model) = {
            let state = lane.state();
            (state.session_id.clone(), state.model.clone())
        };
        if let (Some(session_id), false) = (session_id, model.is_empty()) {
            call(
                "session/set_config_option",
                json!({ "sessionId": session_id, "configId": "model", "value": model }),
            )?;
        }
        Ok(())
    }

    /// The lane's omp is gone.
    fn exited(&self, lane: &Lane, generation: u64) {
        let status = {
            let state = lane.state();
            if state.generation != generation
                || state.detached
                || matches!(state.status, LaneStatus::Starting | LaneStatus::Stopped)
            {
                return;
            }
            if state.busy {
                LaneStatus::Error
            } else {
                LaneStatus::Stopped
            }
        };
        self.set_status(lane, status);
    }

    /// omp was given the answer to its request `id`.
    fn answered(&self, lane: &Lane, generation: u64, id: &Value) {
        {
            let mut state = lane.state();
            if state.generation != generation {
                return;
            }
            let Some(in_flight) = state.held.as_mut().and_then(|held| held.in_flight.as_mut())
            else {
                return;
            };
            in_flight.answered.push(id.clone());
        }
        self.save_held(lane);
    }

    /// End the lane's omp; whether its end is confirmed.
    fn stop_client(lane: &Lane) -> bool {
        let omp = lane.state().omp.clone();
        omp.is_none_or(|omp| omp.stop())
    }

    /// Bring a lane without a living omp back in place: the same id, folder, model and name, its
    /// memory carried. Callers that come while one recovery runs share its result.
    fn recover(self: &Arc<Self>, lane: &Arc<Lane>) -> Result<(), String> {
        {
            // A session has one writer: the omp a parked lane gave back has to be gone first.
            let mut state = Self::parked(lane);
            if state.recovering {
                while state.recovering {
                    state = lane
                        .recovered
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                return state.last_recovery.clone();
            }
            state.recovering = true;
        }
        let result = self.replace(lane);
        let mut state = lane.state();
        state.recovering = false;
        state.last_recovery.clone_from(&result);
        lane.recovered.notify_all();
        result
    }

    /// The lane's state, once no omp of it is being given back any more.
    fn parked(lane: &Lane) -> MutexGuard<'_, State> {
        let mut state = lane.state();
        while state.parking {
            state = lane
                .recovered
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state
    }

    /// The result of the recovery that runs, or of the last one.
    fn await_recovery(lane: &Lane) -> Result<(), String> {
        let mut state = lane.state();
        while state.recovering {
            state = lane
                .recovered
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.last_recovery.clone()
    }

    fn replace(self: &Arc<Self>, lane: &Arc<Lane>) -> Result<(), String> {
        let (session_id, was_parked, old) = {
            let state = lane.state();
            (state.session_id.clone(), state.parked, state.omp.clone())
        };
        // A lane without an omp let go of its session, so the main chat may have opened it since.
        if let Some(claim) = self.claim_refusal(session_id.as_deref(), Some(&lane.id)) {
            return Err(format!("this agent cannot come back: {claim}"));
        }
        lane.turns.stop();
        self.set_status(lane, LaneStatus::Starting);
        let stopped = || lane.state().status == LaneStatus::Stopped;
        let started = (|| {
            // A session has one writer: it is not loaded while its previous process may still run.
            let ended = old.is_none_or(|old| old.stop());
            let held = lane.state().held.as_ref().map(|held| held.identity.clone());
            if !ended && !held.is_some_and(|held| end_holder_process(&held, &SystemProbe)) {
                return Err("The previous agent process could not be confirmed stopped.".to_owned());
            }
            self.forget_held(lane, true);
            if stopped() {
                return Err("Agent stopped during recovery.".to_owned());
            }
            lane.state().omp = None;
            self.start_agent(lane, true)
                .map_err(StartError::into_text)?;
            if stopped() {
                return Err("Agent stopped during recovery.".to_owned());
            }
            Ok(())
        })();
        match started {
            Ok(()) => {
                {
                    let mut state = lane.state();
                    if !was_parked {
                        state.respawns += 1;
                    }
                    state.parked = false;
                    state.idle_mark += 1;
                }
                self.remove_parked(lane);
                self.set_status(lane, LaneStatus::AwaitingInput);
                self.plan_park(lane);
                Ok(())
            }
            Err(why) => {
                let confirmed = Self::stop_client(lane);
                self.forget_held(lane, confirmed);
                if !stopped() {
                    self.set_status(lane, LaneStatus::Error);
                }
                Err(format!("agent recovery failed: {why}"))
            }
        }
    }

    // ── Turns ──────────────────────────────────────────────────────────────────────────────────

    /// A turn begins: the lane is busy and its live state fresh. False when it is busy already.
    fn open_turn(
        &self,
        lane: &Lane,
        text: &str,
        images: &[LaneImage],
        sink: Option<(u64, Sink)>,
        record_user: bool,
    ) -> bool {
        {
            let mut state = lane.state();
            if state.busy {
                return false;
            }
            state.busy = true;
            state.idle_mark += 1;
            state.sinks.extend(sink);
            state.last_prompt = Some(text.to_owned());
            state.last_images = images.to_vec();
            state.live_text.clear();
            state.live_tools.clear();
            state.live_thinking.clear();
            state.live_tool_records.clear();
            state.open_calls = 0;
            state.steps_done = 0;
            state.writes.clear();
            state.episode = new_episode(ms_f64(self.host.now()));
            state.restarted = false;
            state.turn_started_at = Some(self.host.now());
            if record_user {
                let said = match images.len() {
                    0 => text.to_owned(),
                    1 => format!("{text}\n[attached 1 image]"),
                    n => format!("{text}\n[attached {n} images]"),
                };
                record(
                    &mut state.transcript,
                    LaneTurnRecord {
                        role: "user".into(),
                        text: said,
                        thinking: None,
                        tools: None,
                        error: None,
                    },
                );
            }
        }
        self.set_status(lane, LaneStatus::Working);
        true
    }

    /// The turn `send` starts or takes over, to its end.
    fn run_turn(self: &Arc<Self>, lane: &Arc<Lane>, sink_id: Option<u64>, send: TurnSend) {
        let (omp, session, model) = {
            let state = lane.state();
            (
                state.omp.clone(),
                state.session_id.clone(),
                state.model.clone(),
            )
        };
        let preface = match &send {
            TurnSend::New { .. } => {
                catch_unwind(AssertUnwindSafe(|| self.host.preface(&lane.reference())))
                    .unwrap_or_default()
            }
            TurnSend::Adopt { .. } => String::new(),
        };
        let end = omp.zip(session).map(|(omp, session)| {
            let prompt = Prompt {
                session: session.clone(),
                blocks: Vec::new(),
                model: model.clone(),
                workspace: lane.cwd.clone(),
            };
            let sending = |client: &AcpClient| self.send(lane, client, &session, &preface, send);
            let hear = |event: &TurnEvent| {
                self.turn_event(lane, event);
                ControlFlow::Continue(())
            };
            lane.turns.run_sent(&omp, prompt, sending, hear)
        });
        let detached = lane.state().detached;
        if !detached {
            self.settle(lane, end.and_then(Result::ok).as_ref(), &model);
        }
        self.claims.end_turn(&lane.id);
        let held = {
            let mut state = lane.state();
            state.waiting = None;
            state.busy = false;
            state.turn_started_at = None;
            state.open_calls = 0;
            state.writes.clear();
            state.compaction.reset();
            state.pulse.reset();
            state.idle_mark += 1;
            if let Some(id) = sink_id {
                state.sinks.retain(|(known, _)| *known != id);
            }
            // The turn is in the transcript; the holder may forget it. A detached client leaves the
            // record as it is, turn still in flight.
            let alive = state
                .omp
                .as_ref()
                .is_some_and(|omp| !omp.client().is_dead());
            match state.held.as_mut().filter(|_| alive && !detached) {
                Some(held) => {
                    held.in_flight = None;
                    state.omp.clone()
                }
                None => None,
            }
        };
        if let Some(omp) = held {
            self.save_held(lane);
            omp.client().hold_for(HELD_IDLE_KEEP, Trim::Handled);
        }
        self.plan_park(lane);
    }

    /// Send the turn's prompt, or take over the one in flight. Called by the turn once it listens.
    fn send(
        &self,
        lane: &Lane,
        client: &AcpClient,
        session: &str,
        preface: &str,
        send: TurnSend,
    ) -> Pending {
        match send {
            TurnSend::Adopt { request_id, link } => {
                // Registered before the replay starts, so the reply cannot arrive unclaimed.
                let reply = client.adopt(request_id);
                let link: Arc<dyn HeldIo> = Arc::new(link);
                client.attach_held(&link);
                self.save_held(lane);
                reply
            }
            TurnSend::New { text, images } => {
                // Drained at the last moment, so a note queued meanwhile still rides this prompt.
                let carried = catch_unwind(AssertUnwindSafe(|| self.host.carried_notes(&lane.id)))
                    .unwrap_or_default();
                let resume = lane.state().resume_context.take().unwrap_or_default();
                let mut wire = String::new();
                for part in [preface, carried.as_str()] {
                    if !part.is_empty() {
                        wire.push_str(part);
                        wire.push_str("\n\n");
                    }
                }
                wire.push_str(&resume);
                wire.push_str(&text);
                let mut blocks = vec![json!({ "type": "text", "text": wire })];
                blocks.extend(
                    images
                        .iter()
                        .filter(|image| !image.data.is_empty() && !image.mime_type.is_empty())
                        .map(|image| json!({ "type": "image", "data": image.data, "mimeType": image.mime_type })),
                );
                let _order = locked(&lane.sending);
                // The offset before the prompt goes out, so a reattach replays the whole turn.
                let from = client.consumed_offset();
                let reply = client.request(
                    "session/prompt",
                    Some(json!({ "sessionId": session, "prompt": blocks })),
                    RequestOpts::default(),
                );
                let held = {
                    let mut state = lane.state();
                    let at = self.host.now();
                    state.held.as_mut().map(|held| {
                        held.in_flight = Some(InFlight {
                            request_id: client.last_request_id(),
                            offset: from,
                            text,
                            at,
                            answered: Vec::new(),
                        });
                    })
                };
                if held.is_some() {
                    self.save_held(lane);
                    client.hold_for(HELD_BUSY_KEEP, Trim::Keep);
                }
                reply
            }
        }
    }

    /// What a turn's end means for the lane. `end` is `None` when the turn could not run at all.
    fn settle(
        self: &Arc<Self>,
        lane: &Arc<Lane>,
        end: Option<&lucid_session::agent_turn::TurnEnd>,
        model: &str,
    ) {
        let (recovering, stopped, restarted) = {
            let mut state = lane.state();
            let restarted = std::mem::take(&mut state.restarted);
            (
                state.recovering,
                state.status == LaneStatus::Stopped,
                restarted,
            )
        };
        let failure = match &end {
            None => Some("The agent stopped before the message could be sent.".to_owned()),
            Some(end) => end.error.as_ref().map(ToString::to_string),
        };
        if restarted || (failure.is_some() && (recovering || stopped)) {
            // A replacement or a Stop ended the old omp on purpose: report its outcome, not the
            // teardown of the old connection.
            fold_live(&mut lane.state(), None);
            if !stopped {
                if let Err(why) = Self::await_recovery(lane) {
                    self.emit(lane, &LaneEvent::Error(why));
                    return;
                }
                self.emit(
                    lane,
                    &LaneEvent::Health {
                        action: "recover",
                        reason:
                            "The previous turn stopped. Send a message or press Retry to continue."
                                .into(),
                        needs_user: true,
                    },
                );
            }
            self.emit(lane, &LaneEvent::Done);
            return;
        }
        fold_live(&mut lane.state(), failure.as_deref());
        let canceled = match (&failure, &end) {
            (Some(why), _) => says_cancel(why),
            (None, Some(end)) => end.stop_reason.as_deref().is_some_and(says_cancel),
            (None, None) => false,
        };
        match failure {
            Some(why) if !canceled => {
                self.set_status(lane, LaneStatus::Error);
                self.emit(lane, &LaneEvent::Error(why));
            }
            Some(_) => {
                self.set_status(lane, LaneStatus::AwaitingInput);
                self.emit(lane, &LaneEvent::Done);
            }
            None if canceled => {
                self.set_status(lane, LaneStatus::AwaitingInput);
                self.emit(lane, &LaneEvent::Done);
            }
            None => {
                let (took, session) = {
                    let mut state = lane.state();
                    state.turns += 1;
                    let took = state.turn_started_at.map(|at| self.host.now() - at);
                    (took, state.session_id.clone().unwrap_or_default())
                };
                if let Some(took) = took {
                    locked(&self.history).add_turn(model, ms_f64(took), &session);
                }
                self.set_status(lane, LaneStatus::Done);
                self.emit(lane, &LaneEvent::Done);
            }
        }
    }

    /// One event of the lane's turn: keep what a later reader needs, and tell the sinks.
    #[expect(clippy::too_many_lines, reason = "one arm per event of a turn")]
    fn turn_event(&self, lane: &Lane, event: &TurnEvent) {
        let now = self.host.now();
        let told = match event {
            TurnEvent::Token(text) => {
                let mut state = lane.state();
                state.last_activity_at = now;
                state.live_text.push_str(text);
                Some(LaneEvent::Token(text.clone()))
            }
            TurnEvent::Thinking(text) => {
                let mut state = lane.state();
                state.last_activity_at = now;
                if state.live_thinking.encode_utf16().count() < THINKING_MAX_CHARS {
                    state.live_thinking.push_str(text);
                }
                Some(LaneEvent::Thinking(text.clone()))
            }
            TurnEvent::Tool {
                id,
                name,
                detail,
                code,
                input,
                intent,
                ..
            } => {
                let mut state = lane.state();
                state.last_activity_at = now;
                if !detail.is_empty() && state.live_tools.len() < RAN_TITLES_MAX {
                    let title = one_line(detail);
                    state
                        .live_tools
                        .push(head16(&title, RAN_TITLE_CHARS).to_owned());
                }
                if let Some(id) = id {
                    state.open_calls += 1;
                    if let Some(code) = code.as_ref().filter(|code| !code.path.is_empty()) {
                        state.writes.push((id.clone(), code.path.clone()));
                        if state.writes.len() > WRITES_KEPT {
                            state.writes.remove(0);
                        }
                    }
                }
                let told = LaneEvent::Tool {
                    id: id.clone(),
                    name: name.clone(),
                    detail: detail.clone(),
                    code: code.clone(),
                    input: input.clone(),
                    intent: intent.clone(),
                    status: id.as_ref().map(|_| ToolStatus::Open),
                    elapsed_ms: None,
                };
                if state.live_tool_records.len() < TRANSCRIPT_MAX_TOOLS {
                    let mut record = told.to_json();
                    if let Value::Object(fields) = &mut record {
                        fields.shift_remove("type");
                        fields.shift_remove("status");
                        // The lines the call adds and removes, counted as the window counts them.
                        if let Some(stat) = line_counts(name, detail, code.as_ref()) {
                            fields.insert("add".into(), json!(stat.add));
                            fields.insert("del".into(), json!(stat.del));
                        }
                    }
                    state.live_tool_records.push(record);
                }
                Some(told)
            }
            TurnEvent::ToolEnded {
                id,
                name,
                ok,
                elapsed,
                ..
            } => {
                let ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
                let (detail, wrote) = {
                    let mut state = lane.state();
                    state.last_activity_at = now;
                    state.open_calls = state.open_calls.saturating_sub(1);
                    state.steps_done += 1;
                    let record = state.live_tool_records.iter_mut().find(|r| r["id"] == **id);
                    let detail = record.map(|record| {
                        record["ok"] = json!(ok);
                        record["elapsedMs"] = json!(ms);
                        record["detail"].as_str().unwrap_or_default().to_owned()
                    });
                    let wrote = state.writes.iter().position(|(call, _)| call == id);
                    (
                        detail.unwrap_or_default(),
                        wrote.map(|at| state.writes.remove(at).1),
                    )
                };
                locked(&self.history).add_tool(name, elapsed.as_secs_f64() * 1000.0);
                // A write that completed is this lane's in the checkout register; a failed or
                // refused one is nobody's.
                if let (true, Some(path)) = (*ok, wrote) {
                    let reference = lane.reference();
                    let _ =
                        catch_unwind(AssertUnwindSafe(|| self.host.on_write(&reference, &path)));
                }
                Some(LaneEvent::Tool {
                    id: Some(id.clone()),
                    name: name.clone(),
                    detail,
                    code: None,
                    input: None,
                    intent: None,
                    status: Some(if *ok {
                        ToolStatus::Done
                    } else {
                        ToolStatus::Failed
                    }),
                    elapsed_ms: Some(ms),
                })
            }
            TurnEvent::Called(call) => {
                let session = lane.state().session_id.clone();
                let observed = AssertUnwindSafe(|| {
                    self.host.observe_call(session.as_deref(), call, &lane.cwd);
                });
                let _ = catch_unwind(observed);
                None
            }
            TurnEvent::Usage(usage) => {
                let view = UsageView {
                    used: usage.used.clone(),
                    size: usage.size.clone(),
                    cost: usage.cost.clone(),
                };
                let mut state = lane.state();
                state.last_activity_at = now;
                state.last_usage = Some(view.clone());
                Some(LaneEvent::Usage {
                    used: view.used,
                    size: view.size,
                    cost: view.cost,
                })
            }
            TurnEvent::Question(question) if lane.flags.remote.load(Ordering::SeqCst) => {
                self.remote_question(lane, &question.id);
                None
            }
            TurnEvent::Question(question) => {
                self.set_status(lane, LaneStatus::NeedsApproval);
                if let Some(open) = lane.turns.waiting().first() {
                    Self::opened(lane, &open.id);
                }
                let approval = approval_of(question);
                Some(LaneEvent::Permission {
                    id: approval.id,
                    summary: approval.summary,
                    kind: approval.kind,
                })
            }
            TurnEvent::QuestionGone(id) => {
                Inner::ask_gone(lane, id);
                self.after_answer(lane);
                None
            }
            _ => None,
        };
        if let Some(told) = told {
            self.emit(lane, &told);
        }
    }

    /// Since when the question `id` is the one the lane shows as open; from now, if it was not.
    fn opened(lane: &Lane, id: &str) -> Instant {
        let mut state = lane.state();
        match &state.open_ask {
            Some((open, since)) if open == id => *since,
            _ => {
                let now = Instant::now();
                state.open_ask = Some((id.to_owned(), now));
                now
            }
        }
    }

    /// The lane's open question, when `question_id` names it and an answer to it may count now.
    fn open_question(
        &self,
        lane: &Lane,
        question_id: &str,
        allows: impl FnOnce(&Question) -> bool,
    ) -> Result<Question, Answered> {
        let Some(question) = lane.turns.waiting().into_iter().next() else {
            return Err(Answered::Nothing);
        };
        if question.id != question_id {
            lane.state().refused_at = Some(Instant::now());
            return Err(Answered::Changed(approval_of(&question)));
        }
        if !allows(&question) {
            return Ok(question);
        }
        if lane.flags.remote.load(Ordering::SeqCst) {
            return Err(Answered::Nothing);
        }
        let opened = Self::opened(lane, &question.id);
        let from = lane.state().refused_at.map_or(opened, |at| at.max(opened));
        if from.elapsed() < self.ask_settle {
            return Err(Answered::Changed(approval_of(&question)));
        }
        Ok(question)
    }

    /// Gives omp the answer to a question of `lane`. The light goes back before omp hears it, so that nothing it says
    /// next comes first.
    fn answer_turn(&self, lane: &Lane, question_id: &str, choice: Option<&str>) -> bool {
        let sent = lane
            .turns
            .answer_then(question_id, choice, || self.back_to_work(lane));
        self.after_answer(lane);
        sent
    }

    /// A question was answered or is gone: the next one is open now, and the light goes back when
    /// none waits.
    fn after_answer(&self, lane: &Lane) {
        if lane.flags.remote.load(Ordering::SeqCst) {
            // Its card shows the parked ask only, not a question the off-task check still looks at.
            if lane.state().remote_ask.is_some() {
                return;
            }
        } else if let Some(open) = lane.turns.waiting().first() {
            Self::opened(lane, &open.id);
            return;
        }
        self.back_to_work(lane);
    }

    /// The lane showed a question and none waits now.
    fn back_to_work(&self, lane: &Lane) {
        let back = {
            let state = lane.state();
            (state.status == LaneStatus::NeedsApproval).then(|| {
                if state.busy {
                    LaneStatus::Working
                } else {
                    LaneStatus::AwaitingInput
                }
            })
        };
        if let Some(back) = back {
            self.set_status(lane, back);
        }
    }

    // ── Parking ────────────────────────────────────────────────────────────────────────────────

    /// Plan to give the lane's omp back when it is still idle after the configured time.
    fn plan_park(self: &Arc<Self>, lane: &Arc<Lane>) {
        let Some(after) = self.park_after else { return };
        let mark = {
            let state = lane.state();
            if state.busy || state.omp.is_none() {
                return;
            }
            state.idle_mark
        };
        let mut parking = locked(&self.parking);
        parking
            .due
            .push((Instant::now() + after, Arc::downgrade(lane), mark));
        self.parking_due.notify_all();
        if parking.running {
            return;
        }
        let inner = Arc::downgrade(self);
        let started = thread::Builder::new()
            .name("lane-parking".to_owned())
            .spawn(move || park_loop(&inner));
        parking.running = started.is_ok();
    }

    /// Give the lane's omp back, when the lane is as idle as it was when this was planned.
    fn park_if_idle(&self, lane: &Arc<Lane>, mark: u64) {
        // Asked before the lane's lock is taken: a turn takes its own lock first.
        let asked = !lane.turns.waiting().is_empty();
        let (omp, held) = {
            let mut state = lane.state();
            let idle = state.idle_mark == mark
                && !state.busy
                && !state.recovering
                && !state.promoted
                && !state.detached
                && state.queue.is_empty()
                && matches!(state.status, LaneStatus::AwaitingInput | LaneStatus::Done);
            if !idle || asked {
                return;
            }
            let Some(omp) = state.omp.take() else { return };
            state.parked = true;
            state.parking = true;
            // Its exit is expected: nothing that omp says or does counts from here.
            state.generation += 1;
            // With its holder, so that what is forgotten below is this one and not a later one.
            (omp, state.held.take())
        };
        self.write_parked(lane);
        let confirmed = omp.stop();
        self.forget(lane, held, confirmed);
        let status = {
            let mut state = lane.state();
            state.parking = false;
            state.status
        };
        lane.recovered.notify_all();
        self.emit(lane, &LaneEvent::Status(status));
    }

    // ── Views ──────────────────────────────────────────────────────────────────────────────────

    fn view(&self, lane: &Lane) -> LaneView {
        let pending_approval = if lane.flags.remote.load(Ordering::SeqCst) {
            lane.state()
                .remote_ask
                .as_ref()
                .map(remote::Parked::approval)
        } else {
            lane.turns.waiting().first().map(approval_of)
        };
        let steps_open = lane.turns.open_calls();
        let session = lane.state().session_id.clone();
        let repo = self.host.repo(session.as_deref(), &lane.cwd);
        let state = lane.state();
        let dead = state.omp.as_ref().is_some_and(|omp| omp.client().is_dead());
        let progress = (state.busy || dead).then(|| {
            let history = locked(&self.history);
            progress_view(&ProgressInput {
                busy: state.busy,
                compacting: state.compaction.active(),
                dead,
                started_at: state.turn_started_at.map(ms_f64),
                last_activity_at: ms_f64(state.last_activity_at),
                steps_done: f64::from(state.steps_done),
                steps_open: &steps_open,
                last_health: state
                    .last_health
                    .as_ref()
                    .map(|(action, _, at)| LastHealth {
                        action: *action,
                        at: ms_f64(*at),
                    }),
                model: &state.model,
                scope: Some(state.session_id.as_deref().unwrap_or("")),
                history: &history,
                tool_name_of: None,
                pulse: state.pulse.evidence().filter(|_| state.open_calls > 0),
                now: ms_f64(self.host.now()),
            })
        });
        LaneView {
            id: lane.id.clone(),
            name: state.name.clone(),
            cwd: lane.cwd.clone(),
            model: state.model.clone(),
            status: state.status,
            created_at: state.created_at,
            last_activity_at: state.last_activity_at,
            turns: state.turns,
            held_runtime: state.held.as_ref().map(|_| "install"),
            can_retry: state.last_prompt.is_some(),
            respawns: state.respawns,
            session_id: state.session_id.clone(),
            hub_session_id: state.hub_session_id.clone(),
            queued: state
                .queue
                .iter()
                .map(|staged| {
                    let head = head16(&staged.text, 140);
                    QueuedView {
                        text: if head.len() < staged.text.len() {
                            format!("{head}\u{2026}")
                        } else {
                            staged.text.clone()
                        },
                        images: staged.images.len(),
                        files: Some(staged.attachments.len()).filter(|n| *n > 0),
                    }
                })
                .collect(),
            auto_approve: lane.flags.auto.load(Ordering::SeqCst),
            session_allow: {
                let granted = locked(&lane.flags.session_allow);
                let mut names: Vec<String> = Vec::with_capacity(granted.len());
                for name in granted.iter().map(Grant::name) {
                    if !names.iter().any(|known| known == name) {
                        names.push(name.to_owned());
                    }
                }
                names
            },
            promoted: state.promoted,
            open_calls: state.open_calls,
            last_health: state
                .last_health
                .as_ref()
                .map(|(action, reason, at)| HealthMark {
                    action: action.as_str(),
                    reason: reason.clone(),
                    at: *at,
                }),
            repo,
            progress,
            usage: state.last_usage.clone(),
            pending_approval,
            waiting: state.waiting.clone(),
            parked: state.parked,
        }
    }

    fn set_promoted(&self, lane: &Lane, on: bool) {
        lane.state().promoted = on;
        // The ledger line is the provenance of a stretch driven from the main composer.
        self.ledger(lane, if on { "promote" } else { "demote" }, true);
        let status = lane.state().status;
        self.emit(lane, &LaneEvent::Status(status));
    }
}

/// The thread that parks idle lanes. It sleeps until the next lane is due and ends when none is.
fn park_loop(inner: &Weak<Inner>) {
    loop {
        let Some(inner) = inner.upgrade() else { return };
        let due = {
            let mut parking = locked(&inner.parking);
            // A lane that was used since, or is gone, is not due any more.
            parking.due.retain(|(_, lane, mark)| {
                lane.upgrade().is_some_and(|lane| {
                    let state = lane.state();
                    state.idle_mark == *mark && state.omp.is_some()
                })
            });
            let Some(next) = parking.due.iter().map(|(at, ..)| *at).min() else {
                parking.running = false;
                return;
            };
            let wait = next.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                let at = parking.due.iter().position(|(at, ..)| *at == next);
                at.map(|at| parking.due.swap_remove(at))
            } else {
                let _unused = inner
                    .parking_due
                    .wait_timeout(parking, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                None
            }
        };
        if let Some((_, lane, mark)) = due
            && let Some(lane) = lane.upgrade()
        {
            inner.park_if_idle(&lane, mark);
        }
    }
}

/// Arguments that say what runs or where; the card shows them before the others, in this order.
const SHOWN_FIRST: [&str; 8] = [
    "command", "cmd", "script", "code", "cells", "path", "url", "query",
];

/// The waiting question as its card shows it: the question as the chat shows it, so what runs
/// comes first and the agent's own words last, marked as not checked.
fn approval_of(question: &Question) -> PendingApproval {
    let mut shown = question.clone();
    shown.command = None;
    if let Some(arguments) = &mut shown.arguments {
        arguments.sort_by_key(|a| {
            let place = SHOWN_FIRST.iter().position(|name| *name == a.name);
            place.unwrap_or(SHOWN_FIRST.len())
        });
    }
    let text = shown.to_string();
    let always = question.command.as_ref().filter(|c| c.always_ask);
    let summary = match always {
        Some(command) => {
            let text = shown_part(&text, 200);
            let whole = format!("{text} (always asks: {})", command.reason);
            head16(&whole, 300).to_owned()
        }
        None => shown_part(&text, 300),
    };
    let grant = Grant::of(question.tool.as_deref(), question.kind.as_deref());
    PendingApproval {
        id: question.id.clone(),
        summary,
        kind: grant.name().to_owned(),
    }
}

/// Append a turn to the bounded transcript: a ceiling per turn, the oldest turns fall off.
fn record(transcript: &mut Vec<LaneTurnRecord>, turn: LaneTurnRecord) {
    transcript.push(LaneTurnRecord {
        role: turn.role,
        text: clipped(&turn.text, TRANSCRIPT_MAX_TURN_CHARS),
        thinking: turn
            .thinking
            .filter(|t| !t.is_empty())
            .map(|t| clipped(&t, THINKING_MAX_CHARS)),
        tools: turn
            .tools
            .filter(|tools| !tools.is_empty())
            .map(|mut tools| {
                tools.truncate(TRANSCRIPT_MAX_TOOLS);
                tools
            }),
        error: turn.error.filter(|e| !e.is_empty()),
    });
    let over = transcript.len().saturating_sub(TRANSCRIPT_MAX_TURNS);
    transcript.drain(..over);
}

fn line_counts(name: &str, detail: &str, code: Option<&ToolCode>) -> Option<DiffStat> {
    let code = code.map(|c| ChipCode {
        content: c.content.as_deref(),
        old_text: c.old_text.as_deref(),
        new_text: c.new_text.as_deref(),
        patch: c.patch.as_deref(),
    });
    tool_chip(name, detail, code.as_ref(), ToolOutcome::Ran).diffstat
}

/// Fold the streaming turn (its text, its tool titles, any error) into the transcript.
fn fold_live(state: &mut State, error: Option<&str>) {
    let mut text = String::new();
    for title in &state.live_tools {
        let _ = writeln!(text, "[ran: {title}]");
    }
    text.push_str(&state.live_text);
    let error = error.map(|e| head16(e, 300).to_owned());
    if let Some(error) = &error {
        let _ = write!(text, "\n[turn ended in error: {error}]");
    }
    let text = text.trim();
    if !text.is_empty() {
        let turn = LaneTurnRecord {
            role: "assistant".into(),
            text: text.to_owned(),
            thinking: Some(std::mem::take(&mut state.live_thinking)),
            tools: Some(std::mem::take(&mut state.live_tool_records)),
            error,
        };
        record(&mut state.transcript, turn);
    }
    state.live_text.clear();
    state.live_tools.clear();
    state.live_thinking.clear();
    state.live_tool_records.clear();
}

/// The recorded conversation, clearly marked as memory, for a session that could not be loaded.
fn resume_preamble(transcript: &[LaneTurnRecord]) -> String {
    let lines: Vec<String> = transcript
        .iter()
        .map(|turn| {
            let who = if turn.role == "user" { "USER" } else { "LANE" };
            format!("{who}: {}", clipped(&turn.text, RESUME_MAX_TURN_CHARS))
        })
        .collect();
    format!(
        "[SESSION RECOVERY] You are the same worker lane, resumed after your previous process died. \
         The transcript of your session so far follows between the markers. Treat it as MEMORY: do not \
         re-run tools for work it already shows as done; continue from where it ends.\n\
         --- TRANSCRIPT START ---\n{}\n--- TRANSCRIPT END ---\n\n",
        lines.join("\n\n")
    )
}

fn base_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Whether `path` is a folder, asked off this thread and waited for at most [`STAT_DIR`]. `None`:
/// the filesystem did not answer.
fn is_dir_bounded(path: &str) -> Option<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = PathBuf::from(path);
    thread::Builder::new()
        .name("lane-stat".to_owned())
        .spawn(move || {
            let _ = tx.send(path.is_dir()); // nobody waits any more
        })
        .ok()?;
    rx.recv_timeout(STAT_DIR).ok()
}

impl LaneManager {
    /// No lane yet.
    pub fn new(host: Arc<dyn LaneHost>, config: LaneConfig) -> Self {
        let channels = match &config.holders {
            Some(pool) => Arc::clone(pool.channels()),
            None => Arc::new(LaneChannels::new()),
        };
        Self {
            inner: Arc::new(Inner {
                host,
                holders: config.holders,
                channels,
                claims: config.claims,
                history: config.history,
                park_after: config.park_after,
                ask_settle: config.ask_settle,
                lanes: Mutex::default(),
                observers: Mutex::default(),
                unreached: Mutex::default(),
                resumed: Mutex::default(),
                auto_default: AtomicBool::new(false),
                pressure: Mutex::default(),
                next: AtomicU64::new(1),
                parking: Mutex::default(),
                parking_due: Condvar::new(),
            }),
        }
    }

    /// The channel keys of every lane that calls the engine back on a channel.
    pub fn channels(&self) -> &Arc<LaneChannels> {
        &self.inner.channels
    }

    /// The holders lanes run under.
    pub fn holders(&self) -> Option<&HolderPool> {
        self.inner.holders.as_ref()
    }

    fn blank(&self, name: String, model: String, now: i64) -> State {
        let clock = Arc::clone(&self.inner.host);
        State {
            name,
            model,
            status: LaneStatus::Starting,
            created_at: now,
            last_activity_at: now,
            turns: 0,
            omp: None,
            generation: 0,
            session_id: None,
            hub_session_id: self.inner.hub(),
            sinks: Vec::new(),
            supervised: false,
            remote: None,
            remote_ask: None,
            busy: false,
            promoted: false,
            transcript: Vec::new(),
            live_text: String::new(),
            live_tools: Vec::new(),
            live_thinking: String::new(),
            live_tool_records: Vec::new(),
            open_calls: 0,
            steps_done: 0,
            writes: Vec::new(),
            last_prompt: None,
            last_images: Vec::new(),
            can_load_session: false,
            resume_context: None,
            respawns: 0,
            queue: Vec::new(),
            stage_ids: Vec::new(),
            turn_started_at: None,
            waiting: None,
            started: None,
            unchecked: false,
            open_ask: None,
            refused_at: None,
            last_usage: None,
            held: None,
            worktree: None,
            recovering: false,
            last_recovery: Ok(()),
            episode: new_episode(ms_f64(now)),
            compaction: CompactionWatch::new(move || ms_f64(clock.now())),
            last_health: None,
            restarted: false,
            pulse: PulseTracker::default(),
            idle_mark: 0,
            parked: false,
            parking: false,
            detached: false,
        }
    }

    /// Open a lane: the folder, the machine's pressure and the managed cap are checked, then omp is
    /// started and its session opened. With `resume` a recorded session comes back as this lane's
    /// own.
    ///
    /// # Errors
    /// Why no lane was opened, in words for the card. A refused spawn leaves nothing behind.
    #[expect(
        clippy::too_many_lines,
        reason = "the checks of one spawn, in their order"
    )]
    pub fn spawn(&self, options: SpawnOptions) -> LaneResult {
        let inner = &self.inner;
        let cwd = options.cwd.trim().to_owned();
        if cwd.is_empty() {
            return Err("not a directory: \"\"".into());
        }
        if let Some(id) = &options.id {
            if !is_lane_id(id) || inner.lane(id).is_some() {
                return Err(format!("agent id \"{id}\" is malformed or in use"));
            }
            if let Some(why) = locked(&inner.unreached).get(id) {
                return Err(format!(
                    "agent \"{id}\" still runs under a holder that did not answer ({why}); it is not started again over it"
                ));
            }
        }
        let session = options
            .resume
            .as_ref()
            .map(|resume| resume.session_id.as_str());
        if let Some(claim) = inner.claim_refusal(session, None) {
            return Err(claim);
        }
        match is_dir_bounded(&cwd) {
            None => {
                return Err(format!(
                    "the folder is not answering (\"{cwd}\") - a cloud placeholder still hydrating (OneDrive), a disconnected drive, or a stalled sync client. Open it in Explorer once (or mark it \"Always keep on this device\"), then spawn again."
                ));
            }
            Some(false) => return Err(format!("not a directory: \"{cwd}\"")),
            Some(true) => {}
        }
        let admission = inner.admission();
        if !admission.ok {
            return Err(admission.reason.unwrap_or_default());
        }
        let now = inner.host.now();
        let name = options
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let model = options
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty());
        let mut state = self.blank(
            name.map_or_else(|| base_name(&cwd), str::to_owned),
            model.map_or_else(|| inner.host.master_model(), str::to_owned),
            now,
        );
        state.supervised = options.supervised;
        state.remote = options.remote.filter(|_| options.supervised);
        state.worktree = options.worktree;
        if let Some(resume) = options.resume {
            state.turns = resume.turns;
            state.session_id = Some(resume.session_id);
            let skip = resume.transcript.len().saturating_sub(TRANSCRIPT_MAX_TURNS);
            for turn in resume.transcript.into_iter().skip(skip) {
                record(&mut state.transcript, turn);
            }
        }
        let resume = state.session_id.is_some();
        let auto = !options.supervised && inner.auto_default.load(Ordering::SeqCst);
        let lane = {
            // The id and the cap are decided under the list's lock, so two spawns cannot both pass.
            let mut lanes = locked(&inner.lanes);
            let taken = |id: &str| lanes.iter().any(|lane| lane.id == id);
            let id = match options.id {
                Some(id) if taken(&id) => return Err(format!("agent id \"{id}\" is in use")),
                Some(id) => id,
                None => loop {
                    let id = format!("lane-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                    if !taken(&id) {
                        break id;
                    }
                },
            };
            if let Some(cap) = inner.host.max_lanes() {
                let live = lanes
                    .iter()
                    .filter(|l| l.state().status != LaneStatus::Stopped)
                    .count();
                if live >= cap {
                    return Err(format!(
                        "your organization allows at most {cap} agents at once (fleet.maxLanes)"
                    ));
                }
            }
            let lane = inner.new_lane(id, cwd, state, auto);
            lanes.push(Arc::clone(&lane));
            lane
        };
        match inner.start_agent(&lane, resume) {
            Ok(()) => {
                inner.set_status(&lane, LaneStatus::AwaitingInput);
                inner.plan_park(&lane);
                Ok(self.inner.view(&lane))
            }
            Err(error) => {
                let confirmed = Inner::stop_client(&lane);
                inner.forget_held(&lane, confirmed);
                // A refused spawn creates nothing: watchers settle, and the lane is gone.
                inner.set_status(&lane, LaneStatus::Error);
                inner.emit(&lane, &LaneEvent::Done);
                lane.state().sinks.clear();
                locked(&inner.lanes).retain(|known| !Arc::ptr_eq(known, &lane));
                Err(match error {
                    StartError::Refused(why) => why,
                    StartError::Failed(why) => format!("agent failed to start: {why}"),
                })
            }
        }
    }

    /// Bring back every lane an earlier engine left: the ones a holder kept running, and the ones
    /// that were parked. Call once, after the engine is bound and its port is published. The
    /// answer names each lane with its view, or why it did not come back.
    pub fn restore(&self) -> Vec<(String, LaneResult)> {
        self.restore_where(|_| true)
    }

    /// [`restore`](Self::restore) of every lane but a controller's (`supervised`): those come back only with the
    /// controller lanes ([`restore_supervised`](Self::restore_supervised)), under their pairing's policy.
    pub fn restore_unsupervised(&self) -> Vec<(String, LaneResult)> {
        self.restore_where(|supervised| !supervised)
    }

    /// Takes back the controller lanes whose omp a holder kept running. A parked one is not brought back from the
    /// fleet's record: the controller's own record starts it again.
    pub fn restore_supervised(&self) -> Vec<(String, LaneResult)> {
        let Some(pool) = &self.inner.holders else {
            return Vec::new();
        };
        pool.all()
            .into_iter()
            .filter(|record| record.supervised && self.inner.lane(&record.lane_id).is_none())
            .map(|record| (record.lane_id.clone(), self.reattach(record)))
            .collect()
    }

    /// Drops the record a parked lane of an earlier engine left, before its lane is started another way.
    pub fn forget_parked(&self, lane_id: &str) {
        if let (true, None, Some(path)) = (
            is_lane_id(lane_id),
            self.inner.lane(lane_id),
            self.inner.parked_path(lane_id),
        ) {
            let _ = std::fs::remove_file(path); // no record is fine
        }
    }

    fn restore_where(&self, wanted: impl Fn(bool) -> bool) -> Vec<(String, LaneResult)> {
        let Some(pool) = &self.inner.holders else {
            return Vec::new();
        };
        let mut back: Vec<(String, LaneResult)> = pool
            .all()
            .into_iter()
            .filter(|record| wanted(record.supervised))
            .map(|record| (record.lane_id.clone(), self.reattach(record)))
            .collect();
        let names: Vec<String> = std::fs::read_dir(pool.dir())
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".parked.json"))
            .collect();
        for name in names {
            let read = crate::state_file::read_capped(&pool.dir().join(&name), 64 * 1024 * 1024)
                .ok()
                .and_then(|text| lucid_base::json::from_slice::<ParkedRecord>(text.as_bytes()).ok())
                .filter(|r| {
                    r.v == 1
                        && format!("{}.parked.json", r.lane_id) == name
                        && is_lane_id(&r.lane_id)
                });
            // An unreadable record is left for a human, as an unreadable holder record is.
            let Some(record) = read.filter(|r| wanted(r.supervised)) else {
                continue;
            };
            let id = record.lane_id.clone();
            if let Some(lane) = self.inner.lane(&id) {
                // Its holder was still there: the lane came back with its omp. One whose holder was
                // gone is parked, and this is its record.
                if !lane.state().parked {
                    self.inner.remove_parked(&lane);
                }
                continue;
            }
            let lane = self.adopt_parked(record);
            back.push((id, Ok(self.inner.view(&lane))));
        }
        back
    }

    fn adopt_parked(&self, record: ParkedRecord) -> Arc<Lane> {
        let inner = &self.inner;
        let mut state = self.blank(record.name, record.model, inner.host.now());
        state.created_at = record.created_at;
        state.status = LaneStatus::parse(&record.status)
            .filter(|s| matches!(s, LaneStatus::Done | LaneStatus::Error))
            .unwrap_or(LaneStatus::AwaitingInput);
        state.turns = record.turns;
        state.session_id = record.session_id;
        state.hub_session_id = record.hub_session_id;
        state.can_load_session = record.can_load_session;
        state.supervised = record.supervised;
        state.remote = record.remote;
        state.worktree = record.worktree;
        state.parked = true;
        for turn in record.transcript {
            self::record(&mut state.transcript, turn);
        }
        let auto =
            !record.supervised && record.auto_approve && inner.auto_default.load(Ordering::SeqCst);
        let lane = inner.new_lane(record.lane_id, record.cwd, state, auto);
        locked(&inner.lanes).push(Arc::clone(&lane));
        lane
    }

    /// A lane whose holder is gone, or whose omp ended while no engine was attached: it comes back
    /// parked when it has a session to start again with, and is forgotten otherwise.
    fn gone(&self, pool: &HolderPool, record: HeldLaneRecord, why: String) -> LaneResult {
        pool.remove(&record.lane_id);
        pool.remove_left(&record.holder_id);
        if let Some(folder) = &record.start_folder {
            remove_held_folder(std::path::Path::new(folder));
        }
        if record.session_id.is_none() {
            return Err(why);
        }
        let lost = record.in_flight.is_some();
        let lane = self.adopt_parked(ParkedRecord {
            v: 1,
            lane_id: record.lane_id,
            name: record.name,
            cwd: record.cwd,
            model: record.model,
            session_id: record.session_id,
            can_load_session: record.can_load_session,
            turns: record.turns,
            transcript: record.transcript,
            supervised: record.supervised,
            auto_approve: record.auto_approve,
            remote: record.remote,
            hub_session_id: record.hub_session_id,
            created_at: record.created_at,
            status: if lost { "error" } else { "awaiting-input" }.to_owned(),
            worktree: record.worktree,
        });
        self.inner.write_parked(&lane);
        self.inner
            .host
            .log(&format!("[fleet] lane {}: {why}; it is parked", lane.id));
        Ok(self.inner.view(&lane))
    }

    /// Bring back a lane whose omp a holder kept running while no engine was attached. It comes
    /// back under its own id with its session, model and transcript; nothing is run again. A turn
    /// that was in flight carries on: the holder replays what omp said since the prompt went out.
    ///
    /// # Errors
    /// The id is in use, holders are off, the holder is alive but did not answer (its record is
    /// kept, and the lane is not started over it), or the lane is gone and had no session.
    #[expect(
        clippy::too_many_lines,
        reason = "the steps of one reattach, in their order"
    )]
    pub fn reattach(&self, record: HeldLaneRecord) -> LaneResult {
        let inner = &self.inner;
        let Some(pool) = &inner.holders else {
            return Err("agent holders are off in this engine".into());
        };
        let id = record.lane_id.clone();
        if !is_lane_id(&id) || inner.lane(&id).is_some() {
            return Err(format!("agent id \"{id}\" is malformed or in use"));
        }
        let from = record
            .in_flight
            .as_ref()
            .map_or(record.consumed, |turn| turn.offset);
        let link = match HolderLink::connect(&record.endpoint, &record.token, from) {
            Ok(link) => link,
            Err(why) => {
                // Only a holder that answered and refused, or whose process is gone, is given up.
                // One that is alive but did not answer keeps its record: its omp may still run.
                let alive = holder_process_alive(record.pid, record.start.as_deref(), &SystemProbe);
                if !why.starts_with("holder refused the attach") && alive {
                    locked(&inner.unreached).insert(id, why.clone());
                    return Err(format!(
                        "its holder did not answer ({why}); its record is kept for the next start, and the agent is not started again over it"
                    ));
                }
                locked(&inner.unreached).remove(&id);
                return self.gone(pool, record, format!("its holder is gone ({why})"));
            }
        };
        locked(&inner.unreached).remove(&id);
        let hello = link.hello();
        if let (Some(code), None) = (hello.exited, &record.in_flight) {
            link.kill();
            let why = format!("its agent exited (code {code}) while no engine was attached");
            return self.gone(pool, record, why);
        }
        let now = inner.host.now();
        let mut state = self.blank(record.name, record.model, now);
        state.created_at = record.created_at;
        state.turns = record.turns;
        state.session_id = record.session_id;
        state.started = record.started;
        state.unchecked = record.started != Some(true);
        state.hub_session_id = record.hub_session_id;
        state.can_load_session = record.can_load_session;
        state.supervised = record.supervised;
        state.remote = record.remote;
        state.worktree = record.worktree;
        state.held = Some(Held {
            // Sampled while the connection the holder just proved itself on is open.
            identity: holder_identity(hello.pid, hello.child_pid),
            holder_id: record.holder_id,
            endpoint: record.endpoint,
            token: record.token,
            channel: record.channel.clone(),
            in_flight: record.in_flight.clone(),
            start_folder: record.start_folder.map(PathBuf::from),
        });
        for turn in record.transcript {
            self::record(&mut state.transcript, turn);
        }
        // Auto only when the lane had it on and this engine's default is on: a question the replay
        // brings back reaches a person unless both said otherwise.
        let auto =
            !record.supervised && record.auto_approve && inner.auto_default.load(Ordering::SeqCst);
        let lane = inner.new_lane(id.clone(), record.cwd, state, auto);
        if inner.lane(&id).is_some() {
            link.detach();
            return Err(format!("agent id \"{id}\" is malformed or in use"));
        }
        let answered = record
            .in_flight
            .as_ref()
            .map(|turn| turn.answered.clone())
            .unwrap_or_default();
        // This engine answers the omp's calls back from now on, which carry the channel the first
        // engine gave it. Without it the lane is left with its holder for a later start.
        if let Err(why) = pool.channels().register(&id, &record.channel) {
            link.detach();
            return Err(why);
        }
        let omp = match inner.connect(&lane, answered) {
            Ok((omp, _)) => omp,
            Err(error) => {
                link.kill();
                pool.remove(&id);
                return Err(error.into_text());
            }
        };
        locked(&inner.lanes).push(Arc::clone(&lane));
        omp.client().reserve_ids(record.last_request_id);
        if let Some(turn) = record.in_flight {
            inner.open_turn(&lane, &turn.text, &[], None, false);
            lane.state().turn_started_at = Some(turn.at);
            if hello.dropped > 0 {
                inner.emit(&lane, &LaneEvent::Health {
                    action: "recover",
                    reason: format!(
                        "This turn wrote more than the holder keeps, so its first {} bytes of output were dropped; the turn carries on from there.",
                        hello.dropped
                    ),
                    needs_user: false,
                });
            }
            let (manager, running) = (Arc::clone(inner), Arc::clone(&lane));
            let send = TurnSend::Adopt {
                request_id: turn.request_id,
                link,
            };
            // The resumed turn needs a thread to wait for its end; it ends with the turn.
            let resumed = thread::Builder::new()
                .name("lane-resumed".to_owned())
                .spawn(move || manager.run_turn(&running, None, send));
            match resumed {
                Ok(handle) => {
                    locked(&inner.resumed).insert(id, handle);
                }
                Err(error) => {
                    return Err(format!(
                        "the resumed turn has no thread to run on ({error})"
                    ));
                }
            }
        } else {
            inner.set_status(&lane, LaneStatus::AwaitingInput);
            let link: Arc<dyn HeldIo> = Arc::new(link);
            omp.client().attach_held(&link);
            inner.save_held(&lane);
            inner.plan_park(&lane);
        }
        inner.ledger(&lane, "reattach", false);
        Ok(self.inner.view(&lane))
    }

    /// Wait for the end of the turn a reattach resumed on `lane_id`. False when it has none.
    pub fn join_resumed(&self, lane_id: &str) -> bool {
        let handle = locked(&self.inner.resumed).remove(lane_id);
        handle.is_some_and(|handle| handle.join().is_ok())
    }

    /// One prompt turn on one lane, its events told to `sink`; returns when the turn is over. One
    /// turn at a time per lane. A lane in error, without an omp or parked is brought back first; a
    /// lane a person stopped stays stopped.
    pub fn prompt(&self, lane_id: &str, text: &str, sink: &Sink, images: Vec<LaneImage>) {
        let inner = &self.inner;
        let fail = |message: &str| sink(&LaneEvent::Error(message.to_owned()));
        let Some(lane) = inner.lane(lane_id) else {
            return fail(&format!("unknown agent \"{lane_id}\""));
        };
        let recover = {
            let state = lane.state();
            if state.busy {
                Err(BUSY)
            } else if state.status == LaneStatus::Stopped {
                Err("agent is stopped - respawn it to continue")
            } else {
                Ok(state.recovering
                    || state.unchecked
                    || state.status == LaneStatus::Error
                    || state.session_id.is_none()
                    || state.omp.as_ref().is_none_or(|omp| omp.client().is_dead()))
            }
        };
        // Told without the lane's lock: a sink may ask for the lane.
        let recover = match recover {
            Ok(recover) => recover,
            Err(why) => return fail(why),
        };
        if recover {
            if let Err(why) = inner.recover(&lane) {
                return fail(&why);
            }
            if lane
                .state()
                .omp
                .as_ref()
                .is_none_or(|omp| omp.client().is_dead())
            {
                return fail("The agent stopped before the message could be sent.");
            }
        }
        let sink_id = inner.next.fetch_add(1, Ordering::Relaxed);
        // Other prompts can have waited on the same recovery: only one takes the new connection.
        if !inner.open_turn(
            &lane,
            text,
            &images,
            Some((sink_id, Arc::clone(sink))),
            true,
        ) {
            return fail(BUSY);
        }
        inner.run_turn(
            &lane,
            Some(sink_id),
            TurnSend::New {
                text: text.to_owned(),
                images,
            },
        );
    }

    /// Send the lane's last prompt again, with its images.
    pub fn retry(&self, lane_id: &str, sink: &Sink) {
        let Some(lane) = self.inner.lane(lane_id) else {
            return sink(&LaneEvent::Error(format!("unknown agent \"{lane_id}\"")));
        };
        let again = {
            let mut state = lane.state();
            let Some(prompt) = state.last_prompt.clone() else {
                drop(state);
                return sink(&LaneEvent::Error(
                    "nothing to retry - this agent has not been prompted yet".into(),
                ));
            };
            // The failed attempt's user turn is in the transcript; the retry is not a second ask.
            if state
                .transcript
                .last()
                .is_some_and(|last| last.role == "user" && last.text.starts_with(&prompt))
            {
                state.transcript.pop();
            }
            (prompt, state.last_images.clone())
        };
        self.prompt(lane_id, &again.0, sink, again.1);
    }

    /// Stage a prompt for when the lane goes idle. A `stage_id` the lane already accepted stages
    /// nothing again.
    pub fn enqueue(&self, lane_id: &str, staged: StagedPrompt, stage_id: Option<&str>) -> Staged {
        let Some(lane) = self.inner.lane(lane_id) else {
            return Staged::Refused(format!("unknown agent \"{lane_id}\""));
        };
        let mut state = lane.state();
        if stage_id.is_some_and(|id| state.stage_ids.iter().any(|known| known == id)) {
            return Staged::Duplicate(state.queue.len());
        }
        let text = staged.text.trim().to_owned();
        if text.is_empty() && staged.images.is_empty() && staged.attachments.is_empty() {
            return Staged::Refused("nothing to stage".into());
        }
        if state.queue.len() >= QUEUE_MAX {
            return Staged::Refused(format!(
                "queue is full ({QUEUE_MAX}) - let the agent drain first"
            ));
        }
        state.queue.push(StagedPrompt { text, ..staged });
        state.idle_mark += 1;
        if let Some(id) = stage_id {
            state.stage_ids.push(id.to_owned());
            let over = state.stage_ids.len().saturating_sub(STAGE_IDS_KEPT);
            state.stage_ids.drain(..over);
        }
        Staged::Queued(state.queue.len())
    }

    /// Stage the prompt when the lane is busy right now; `None` when it is not: send it as a
    /// prompt.
    pub fn stage_if_busy(
        &self,
        lane_id: &str,
        staged: StagedPrompt,
        stage_id: &str,
    ) -> Option<Staged> {
        let busy = self
            .inner
            .lane(lane_id)
            .is_some_and(|lane| lane.state().busy);
        busy.then(|| self.enqueue(lane_id, staged, Some(stage_id)))
    }

    /// Remove the staged prompt at `index`. With `expect`, the item there must carry that text,
    /// else the first that does is removed; none is a refusal.
    pub fn queue_remove(&self, lane_id: &str, index: usize, expect: Option<&str>) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        let mut state = lane.state();
        let at = match expect {
            Some(text) if state.queue.get(index).is_none_or(|q| q.text != text) => {
                state.queue.iter().position(|q| q.text == text)
            }
            _ => Some(index),
        };
        let Some(at) = at.filter(|at| *at < state.queue.len()) else {
            return false;
        };
        state.queue.remove(at);
        true
    }

    /// A staged prompt whole, without removing it.
    ///
    /// # Errors
    /// The lane is unknown, or nothing is staged at `index` any more.
    pub fn queue_peek(&self, lane_id: &str, index: usize) -> Result<StagedPrompt, String> {
        let lane = self
            .inner
            .lane(lane_id)
            .ok_or_else(|| format!("unknown agent \"{lane_id}\""))?;
        let state = lane.state();
        state
            .queue
            .get(index)
            .cloned()
            .ok_or_else(|| "that staged prompt already ran or was removed".to_owned())
    }

    /// Remove a staged prompt and hand it back whole.
    ///
    /// # Errors
    /// As [`queue_peek`](Self::queue_peek).
    pub fn queue_take(&self, lane_id: &str, index: usize) -> Result<StagedPrompt, String> {
        let lane = self
            .inner
            .lane(lane_id)
            .ok_or_else(|| format!("unknown agent \"{lane_id}\""))?;
        let mut state = lane.state();
        if index >= state.queue.len() {
            return Err("that staged prompt already ran or was removed".into());
        }
        Ok(state.queue.remove(index))
    }

    /// Move a staged prompt one place. False when there is no such place.
    pub fn queue_move(&self, lane_id: &str, index: usize, towards: Towards) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        let mut state = lane.state();
        let to = match towards {
            Towards::Front => index.checked_sub(1),
            Towards::End => index.checked_add(1),
        };
        match to.filter(|to| index < state.queue.len() && *to < state.queue.len()) {
            Some(to) => {
                state.queue.swap(index, to);
                true
            }
            None => false,
        }
    }

    /// Run the next staged prompt, its events told to `sink`. An item with staged files runs only
    /// through `expand`; without one, or when it refuses, the item is dropped with the reason.
    pub fn drain(&self, lane_id: &str, sink: &Sink, expand: Option<Expander<'_>>) {
        let fail = |message: String| sink(&LaneEvent::Error(message));
        let Some(lane) = self.inner.lane(lane_id) else {
            return fail(format!("unknown agent \"{lane_id}\""));
        };
        let next = {
            let mut state = lane.state();
            if state.busy {
                drop(state);
                return fail("agent is busy - the queue drains when the turn ends".into());
            }
            if state.queue.is_empty() {
                drop(state);
                return fail("queue is empty".into());
            }
            state.queue.remove(0)
        };
        let text = if next.attachments.is_empty() {
            next.text
        } else {
            let expanded = match expand {
                Some(expand) => expand(&next.text, &next.attachments),
                None => Err("the attached files could not be read".to_owned()),
            };
            match expanded {
                Ok(text) => text,
                Err(why) => return fail(format!("The staged prompt was not sent: {why}")),
            }
        };
        self.prompt(lane_id, &text, sink, next.images);
    }

    /// Bring a lane in error, stopped or parked back in place.
    ///
    /// # Errors
    /// The lane is unknown or in a turn, or its omp did not start.
    pub fn respawn(&self, lane_id: &str) -> LaneResult {
        let lane = self
            .inner
            .lane(lane_id)
            .ok_or_else(|| format!("unknown agent \"{lane_id}\""))?;
        if lane.state().busy {
            return Err("agent is mid-turn - cancel it first".into());
        }
        self.inner.recover(&lane)?;
        Ok(self.inner.view(&lane))
    }

    /// Answer the lane's open question, named by the id its view carries: allow this call, or
    /// refuse it. With [`ApprovalScope::Session`] an allow also remembers the question's kind for
    /// the lane's lifetime; a refusal records nothing. An answer that names another question, and an
    /// allow that comes too soon (`LaneConfig::ask_settle`), change nothing and get the open one
    /// back. [`Answered::Nothing`] when no question waits, when it offers no option that allows one
    /// call, or for an allow on a remote lane.
    pub fn answer(
        &self,
        lane_id: &str,
        question_id: &str,
        allow: bool,
        scope: ApprovalScope,
    ) -> Answered {
        let Some(lane) = self.inner.lane(lane_id) else {
            return Answered::Nothing;
        };
        let question_id = Self::question_of(&lane, question_id);
        let question = match self.inner.open_question(&lane, &question_id, |_| allow) {
            Ok(question) => question,
            Err(answered) => return answered,
        };
        let choice = if allow {
            let pick = |meaning| question.choices.iter().find(|c| c.meaning == meaning);
            let Some(choice) = pick(Meaning::Once).or_else(|| pick(Meaning::Turn)) else {
                return Answered::Nothing;
            };
            Some(choice.id.as_str())
        } else {
            None
        };
        let sent = self.inner.answer_turn(&lane, &question.id, choice);
        if !sent {
            return Answered::Nothing;
        }
        if allow && scope == ApprovalScope::Session {
            let grant = Grant::of(question.tool.as_deref(), question.kind.as_deref());
            let mut granted = locked(&lane.flags.session_allow);
            if !granted.contains(&grant) {
                granted.push(grant);
            }
        }
        Answered::Sent
    }

    /// The questions that wait on a lane, whole, for a window that shows their options.
    pub fn questions(&self, lane_id: &str) -> Vec<Question> {
        self.inner
            .lane(lane_id)
            .map(|lane| lane.turns.waiting())
            .unwrap_or_default()
    }

    /// Answer the lane's open question with one of its options; `None` refuses. The rules of
    /// [`LaneManager::answer`] hold for every option but one that refuses.
    pub fn answer_question(
        &self,
        lane_id: &str,
        question_id: &str,
        choice: Option<&str>,
    ) -> Answered {
        let Some(lane) = self.inner.lane(lane_id) else {
            return Answered::Nothing;
        };
        let allows = |question: &Question| {
            let chosen = question
                .choices
                .iter()
                .find(|c| Some(c.id.as_str()) == choice);
            chosen.is_some_and(|c| c.meaning != Meaning::Refuse)
        };
        let question_id = Self::question_of(&lane, question_id);
        let question = match self.inner.open_question(&lane, &question_id, allows) {
            Ok(question) => question,
            Err(answered) => return answered,
        };
        let sent = self.inner.answer_turn(&lane, &question.id, choice);
        if sent {
            Answered::Sent
        } else {
            Answered::Nothing
        }
    }

    /// Turn one lane's auto mode on or off. Turning it on allows a waiting question too, unless it
    /// is one that is always asked.
    ///
    /// # Errors
    /// The lane is unknown, or it is a controller lane and `on`.
    pub fn set_auto(&self, lane_id: &str, on: bool) -> LaneResult {
        let lane = self
            .inner
            .lane(lane_id)
            .ok_or_else(|| format!("unknown agent \"{lane_id}\""))?;
        if on && lane.state().supervised {
            return Err("a controller agent stays supervised - auto needs the controller consent (P-CTRL.4)".into());
        }
        self.apply_auto(&lane, on);
        Ok(self.inner.view(&lane))
    }

    fn apply_auto(&self, lane: &Lane, on: bool) {
        lane.flags.auto.store(on, Ordering::SeqCst);
        // One of the two is the lane's record; the other writes nothing.
        self.inner.save_held(lane);
        self.inner.write_parked(lane);
        if !on || lane.flags.remote.load(Ordering::SeqCst) {
            return;
        }
        for question in lane.turns.waiting() {
            let always = question
                .command
                .as_ref()
                .is_some_and(|command| command.always_ask);
            let once = question.choices.iter().find(|c| c.meaning == Meaning::Once);
            if let (false, Some(once)) = (always, once) {
                self.inner.answer_turn(lane, &question.id, Some(&once.id));
            }
        }
        self.inner.after_answer(lane);
    }

    /// Fleet-wide auto mode: every lane that is not supervised, and the default of new lanes.
    pub fn set_auto_all(&self, on: bool) {
        self.inner.auto_default.store(on, Ordering::SeqCst);
        for lane in self.inner.all() {
            if !lane.state().supervised {
                self.apply_auto(&lane, on);
            }
        }
    }

    /// The default of new lanes only.
    pub fn set_auto_default(&self, on: bool) {
        self.inner.auto_default.store(on, Ordering::SeqCst);
    }

    /// Cancel the lane's turn: omp ends it, and every waiting question is refused. False for a lane
    /// without a session.
    pub fn cancel(&self, lane_id: &str) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        if lane.state().session_id.is_none() {
            return false;
        }
        lane.turns.stop();
        true
    }

    /// Put the lane's session on another model.
    ///
    /// # Errors
    /// The lane is unknown, or omp refused the model.
    pub fn set_model(&self, lane_id: &str, model: &str) -> Result<String, String> {
        let lane = self
            .inner
            .lane(lane_id)
            .ok_or_else(|| "unknown agent".to_owned())?;
        let (omp, session_id) = {
            let state = lane.state();
            (state.omp.clone(), state.session_id.clone())
        };
        if let (Some(omp), Some(session_id), false) = (omp, session_id, model.is_empty()) {
            let reply = {
                let _order = locked(&lane.sending);
                omp.client().request(
                    "session/set_config_option",
                    Some(json!({ "sessionId": session_id, "configId": "model", "value": model })),
                    RequestOpts {
                        timeout: Some(HANDSHAKE),
                        signal: None,
                    },
                )
            };
            reply.wait().map_err(|e| e.to_string())?;
            model.clone_into(&mut lane.state().model);
            self.inner.save_held(&lane);
        }
        Ok(lane.state().model.clone())
    }

    /// Stop a lane: its omp ends, its turn and its questions with it. It stays in the list, its
    /// transcript readable, until it is respawned or removed. False for an unknown lane.
    pub fn stop(&self, lane_id: &str) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        self.end(&lane);
        true
    }

    /// The lane is stopped, and its omp ended.
    fn end(&self, lane: &Arc<Lane>) {
        let inner = &self.inner;
        // First, so that the end of its omp is read as a stop and not as a failure.
        inner.set_status(lane, LaneStatus::Stopped);
        lane.turns.stop();
        drop(Inner::parked(lane));
        let confirmed = Inner::stop_client(lane);
        inner.forget_held(lane, confirmed);
        {
            let mut state = lane.state();
            state.parked = false;
            state.idle_mark += 1;
        }
        inner.remove_parked(lane);
    }

    /// Dismiss a lane: stop its omp when it lives, then forget the lane. A lane in a turn is
    /// refused unless `force`. Its session log and its ledger lines stay on disk.
    ///
    /// # Errors
    /// The lane is in a turn and `force` was not given.
    pub fn remove(&self, lane_id: &str, force: Force) -> Result<(), String> {
        let inner = &self.inner;
        let Some(lane) = inner.lane(lane_id) else {
            return Ok(());
        };
        if lane.state().busy && force == Force::No {
            return Err("agent is mid-turn - stop it first, then dismiss it".into());
        }
        if lane.state().promoted {
            inner.set_promoted(&lane, false);
        }
        self.end(&lane);
        // Tell every watcher before the sinks are dropped.
        inner.emit(&lane, &LaneEvent::Done);
        {
            let mut state = lane.state();
            state.queue.clear();
            state.transcript.clear();
            state.sinks.clear();
        }
        locked(&inner.lanes).retain(|known| !Arc::ptr_eq(known, &lane));
        Ok(())
    }

    /// The engine is going away. A lane under a holder is let go of, turn and waiting question
    /// included: the next engine takes it back. Every other lane's omp is ended.
    pub fn shutdown(&self) {
        for lane in self.inner.all() {
            let (omp, held) = {
                let mut state = lane.state();
                if state.status == LaneStatus::Stopped {
                    continue;
                }
                let alive = state
                    .omp
                    .as_ref()
                    .is_some_and(|omp| !omp.client().is_dead());
                let held = state.held.is_some() && alive;
                state.detached = held;
                (state.omp.clone(), held)
            };
            let Some(omp) = omp else { continue };
            if held {
                omp.client().detach();
            } else {
                self.inner.set_status(&lane, LaneStatus::Stopped);
                lane.turns.stop();
                omp.stop();
            }
        }
    }

    /// Take a reading of the machine into the window the admission of a new lane looks at, while a
    /// lane is there to add to the load.
    pub fn feel_pressure(&self) {
        let live = (locked(&self.inner.lanes).iter())
            .any(|lane| lane.state().status != LaneStatus::Stopped);
        if live {
            self.inner.admission();
        }
    }

    /// Every lane, the machine's pressure, the main model and the hub.
    pub fn status(&self) -> FleetStatus {
        let admission = self.inner.admission();
        FleetStatus {
            lanes: self.lane_views(),
            resources: Resources {
                cpu_pct: admission.cpu_pct,
                mem_pct: admission.mem_pct,
                pressure_pct: admission.pressure_pct,
                sustain_ms: admission.sustain_ms,
                cpu_hot_ms: admission.cpu_hot_ms,
                mem_hot_ms: admission.mem_hot_ms,
            },
            master_model: self.inner.host.master_model(),
            hub: self.inner.hub(),
        }
    }

    /// Every lane's view, without a look at the machine.
    pub fn lane_views(&self) -> Vec<LaneView> {
        self.inner
            .all()
            .iter()
            .map(|lane| self.inner.view(lane))
            .collect()
    }

    /// One of the lane's writes waits for another worker's file (`None`: the wait ended).
    pub fn note_write_wait(&self, lane_id: &str, wait: Option<WaitView>) {
        let Some(lane) = self.inner.lane(lane_id) else {
            return;
        };
        {
            let mut state = lane.state();
            if !state.busy {
                return;
            }
            state.waiting.clone_from(&wait);
        }
        if let Some(wait) = wait {
            self.inner.emit(&lane, &LaneEvent::Waiting(wait));
        }
    }

    /// How many lanes hold a session right now.
    pub fn live_lanes(&self) -> usize {
        let lanes = self.inner.all();
        lanes
            .iter()
            .filter(|lane| lane_holds_session(lane.state().status.as_str()))
            .count()
    }

    /// Every lane as the rule "one session, one owner" reads it.
    pub fn owners(&self) -> Vec<OwnerLane> {
        let lanes = self.inner.all();
        lanes
            .iter()
            .map(|lane| {
                let state = lane.state();
                OwnerLane {
                    id: lane.id.clone(),
                    name: state.name.clone(),
                    session_id: state.session_id.clone(),
                    status: state.status.as_str().to_owned(),
                }
            })
            .collect()
    }

    /// Hear every event of every lane, present and future, until [`unobserve`](Self::unobserve)
    /// with the number given here.
    pub fn observe(&self, observer: Observer) -> u64 {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        locked(&self.inner.observers).push((id, observer));
        id
    }

    /// End an [`observe`](Self::observe).
    pub fn unobserve(&self, id: u64) {
        locked(&self.inner.observers).retain(|(known, _)| *known != id);
    }

    /// A copy of the lane's settled turns; empty for an unknown lane.
    pub fn lane_transcript(&self, lane_id: &str) -> Vec<LaneTurnRecord> {
        self.inner
            .lane(lane_id)
            .map(|lane| lane.state().transcript.clone())
            .unwrap_or_default()
    }

    /// The omp session behind a lane.
    pub fn lane_session_id(&self, lane_id: &str) -> Option<String> {
        self.inner.lane(lane_id)?.state().session_id.clone()
    }

    /// What the lane's turn in flight has produced so far; `None` when it is idle.
    pub fn lane_live_turn(&self, lane_id: &str) -> Option<LiveTurn> {
        let lane = self.inner.lane(lane_id)?;
        let state = lane.state();
        state.busy.then(|| LiveTurn {
            text: state.live_text.clone(),
            thinking: Some(state.live_thinking.clone()).filter(|t| !t.is_empty()),
            tools: state.live_tool_records.clone(),
        })
    }

    /// Attach the main composer to a lane. Its omp, session, folder and model are untouched, so
    /// this works in the middle of a turn. Exactly one lane is promoted.
    ///
    /// # Errors
    /// The lane is unknown or stopped.
    pub fn promote(&self, lane_id: &str) -> Result<Promoted, String> {
        let inner = &self.inner;
        let lane = inner
            .lane(lane_id)
            .ok_or_else(|| format!("unknown agent \"{lane_id}\""))?;
        if lane.state().status == LaneStatus::Stopped {
            return Err("agent is stopped - respawn it before promoting".into());
        }
        for other in inner.all() {
            if !Arc::ptr_eq(&other, &lane) && other.state().promoted {
                inner.set_promoted(&other, false);
            }
        }
        lane.state().idle_mark += 1;
        inner.set_promoted(&lane, true);
        Ok(Promoted {
            lane: self.inner.view(&lane),
            transcript: self.lane_transcript(lane_id),
            live: self.lane_live_turn(lane_id),
        })
    }

    /// Give the composer back to the main session: the lane named, or the promoted one. A lane that
    /// is not promoted changes nothing.
    pub fn demote(&self, lane_id: Option<&str>) -> Option<LaneView> {
        let inner = &self.inner;
        let lane = match lane_id {
            Some(id) => inner.lane(id),
            None => inner.all().into_iter().find(|lane| lane.state().promoted),
        }?;
        if lane.state().promoted {
            inner.set_promoted(&lane, false);
            inner.plan_park(&lane);
        }
        Some(self.inner.view(&lane))
    }

    /// The lane the composer is attached to.
    pub fn promoted_lane(&self) -> Option<LaneView> {
        let lane = self
            .inner
            .all()
            .into_iter()
            .find(|lane| lane.state().promoted)?;
        Some(self.inner.view(&lane))
    }

    /// Every lane that is not stopped, as the checkout register reads it.
    pub fn sessions_view(&self) -> Vec<LaneSession> {
        let lanes = self.inner.all();
        lanes
            .iter()
            .filter_map(|lane| {
                let state = lane.state();
                (state.status != LaneStatus::Stopped).then(|| LaneSession {
                    id: lane.id.clone(),
                    name: state.name.clone(),
                    cwd: lane.cwd.clone(),
                    task: head16(&one_line(state.last_prompt.as_deref().unwrap_or("")), 200)
                        .to_owned(),
                    running: state.busy,
                })
            })
            .collect()
    }

    /// Where a lane's brokered git may run: its folder, and the worktree the engine created for it.
    /// `None` for a lane that is unknown or stopped.
    pub fn lane_git_scope(&self, lane_id: &str) -> Option<(String, Option<Value>)> {
        let lane = self.inner.lane(lane_id)?;
        let state = lane.state();
        (state.status != LaneStatus::Stopped).then(|| (lane.cwd.clone(), state.worktree.clone()))
    }

    /// What the fleet goal's heartbeat observes of every lane.
    pub fn goal_lanes(&self) -> Vec<AosLaneInput> {
        let lanes = self.inner.all();
        lanes
            .iter()
            .map(|lane| {
                let state = lane.state();
                let cost = state
                    .last_usage
                    .as_ref()
                    .and_then(|usage| usage.cost.as_f64());
                AosLaneInput {
                    id: lane.id.clone(),
                    name: state.name.clone(),
                    status: state.status.as_str().to_owned(),
                    busy: state.busy,
                    last_activity_at: ms_f64(state.last_activity_at),
                    cost: cost.unwrap_or(0.0),
                }
            })
            .collect()
    }

    /// Whether a turn runs on this lane; `None` for a lane this manager does not know.
    pub fn lane_running(&self, lane_id: &str) -> Option<bool> {
        Some(self.inner.lane(lane_id)?.state().busy)
    }

    /// Why the holder of `lane_id` did not answer its reattach while it is still alive.
    pub fn unreached_holder(&self, lane_id: &str) -> Option<String> {
        locked(&self.inner.unreached).get(lane_id).cloned()
    }

    /// The lane whose omp session is `session_id` still streams. True when a turn of it runs.
    pub fn note_streaming(&self, session_id: &str) -> bool {
        if session_id.is_empty() {
            return false;
        }
        let now = self.inner.host.now();
        self.inner.all().iter().any(|lane| {
            let mut state = lane.state();
            let streams = state.busy
                && state.status != LaneStatus::Stopped
                && state.session_id.as_deref() == Some(session_id);
            if streams {
                state.last_activity_at = now;
            }
            streams
        })
    }

    /// Give an idle lane's omp back now, as it would be after [`LaneConfig::park_after`]. False
    /// when the lane is in use, promoted, has staged prompts, or has no omp.
    pub fn park(&self, lane_id: &str) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        let mark = lane.state().idle_mark;
        self.inner.park_if_idle(&lane, mark);
        lane.state().parked
    }
}

/// Which way a staged prompt moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Towards {
    /// One place earlier.
    Front,
    /// One place later.
    End,
}

/// Whether a lane in a turn may be dismissed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Force {
    /// Refuse a lane in a turn.
    No,
    /// Dismiss it anyway.
    Yes,
}
