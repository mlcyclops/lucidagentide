// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `fleet` route family of `bridge.ts`. See `PORTING.md` for the methods it covers.
//!
//! Every type `bridge.ts` exports for this family is typed under its TS name. Nested payloads the client only
//! forwards, and the anonymous reply shapes, stay [`serde_json::Value`].

use std::fmt::Write as _;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{ApiError, ChatEvent, Client, StreamOptions};

/// Per-attempt timeouts of a queued stage (`STAGE_ATTEMPT_MS` in `queue_model.ts`).
pub const STAGE_ATTEMPT_MS: [u64; 3] = [10_000, 20_000, 30_000];

/// The bound of the incident calls (`getTimed`/`postTimed` with 10 s).
const INCIDENT_TIMEOUT: Duration = Duration::from_secs(10);
/// The bound of each engine probe read (`PROBE_TIMEOUT_MS`).
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// The ack of `/api/fleet/queue` (`fleetQueueAdd`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct QueueAck {
    /// Whether the engine accepted the item.
    pub ok: bool,
    /// Queue depth after the add.
    pub queued: Option<u64>,
    /// Refusal reason when `ok` is false.
    pub reason: Option<String>,
    /// True when the stage id was already queued.
    pub duplicate: Option<bool>,
}

/// The ack of `/api/fleet/review/send` (`fleetReviewSend`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReviewAck {
    /// Whether the engine accepted the notes.
    pub ok: bool,
    /// Queue depth after the send.
    pub queued: Option<u64>,
    /// Refusal reason when `ok` is false.
    pub reason: Option<String>,
    /// True when the stage id was already sent.
    pub duplicate: Option<bool>,
    /// Number of notes sent.
    pub notes: Option<u64>,
}

/// Declares a wire struct: the derives, `camelCase` names and `non_exhaustive` every reply type shares.
macro_rules! wire {
    ($($(#[$m:meta])* pub struct $name:ident { $($(#[$f:meta])* pub $field:ident: $ty:ty,)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Deserialize)]
        #[serde(rename_all = "camelCase")]
        #[non_exhaustive]
        pub struct $name { $($(#[$f])* pub $field: $ty,)* }
    )*};
}

/// A lane's status (`LaneStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LaneStatus {
    /// The child is starting.
    Starting,
    /// A turn is running.
    Working,
    /// An ask waits for the user.
    NeedsApproval,
    /// The agent waits for a prompt.
    AwaitingInput,
    /// The turn finished.
    Done,
    /// The lane failed.
    Error,
    /// The lane was stopped.
    Stopped,
    /// A status this client does not know.
    #[serde(other)]
    Unknown,
}

/// How far a permission answer reaches (`ApprovalScope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ApprovalScope {
    /// Only the pending ask.
    Once,
    /// Every same-kind ask for the rest of the lane's session.
    Session,
}

/// A fleet-goal control action (`AosControl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AosControl {
    /// Pause the heartbeat.
    Pause,
    /// Resume it.
    Resume,
    /// Cancel the goal.
    Cancel,
    /// Dismiss a finished goal.
    Dismiss,
}

/// The answer to a fleet-goal change (`FleetGoalReply`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "GoalWire")]
#[non_exhaustive]
pub enum FleetGoalReply {
    /// The change applied; the new snapshot.
    Ok(Box<AosSnapshot>),
    /// The engine refused, in words.
    Refused(String),
}

#[derive(Deserialize)]
struct GoalWire {
    ok: bool,
    data: Option<Box<AosSnapshot>>,
    error: Option<String>,
}

impl TryFrom<GoalWire> for FleetGoalReply {
    type Error = &'static str;

    fn try_from(w: GoalWire) -> Result<Self, Self::Error> {
        match (w.ok, w.data, w.error) {
            (true, Some(d), _) => Ok(Self::Ok(d)),
            (false, _, Some(e)) => Ok(Self::Refused(e)),
            _ => Err("a goal reply needs data when ok and error when not"),
        }
    }
}

/// A board's layout (`BoardLayout`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BoardLayout {
    /// Side by side.
    Side,
    /// A grid of four.
    Grid4,
    /// One agent in focus.
    Focus,
    /// Free placement.
    Free,
    /// A layout this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The `change` of `fleetBoardAgents`; absent lists are not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BoardAgentsChange {
    /// Agent keys to add.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add: Option<Vec<String>>,
    /// Agent keys to drop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop: Option<Vec<String>>,
}

/// What a timeline row is (`TimelineKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TimelineKind {
    /// A chat session.
    Chat,
    /// A lane session.
    Lane,
    /// A knowledge ingest.
    Ingest,
    /// A kind this client does not know.
    #[serde(other)]
    Unknown,
}

impl TimelineKind {
    fn query(self) -> Option<&'static str> {
        match self {
            Self::Chat => Some("chat"),
            Self::Lane => Some("lane"),
            Self::Ingest => Some("ingest"),
            Self::Unknown => None,
        }
    }
}

/// A pasted image on a lane prompt (`LaneImage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneImage {
    /// Base64 bytes.
    pub data: String,
    /// MIME type.
    pub mime_type: String,
}

wire! {
    /// The fleet goal as the engine sees it (`AosSnapshot`, owned by `desktop/aos.ts`).
    pub struct AosSnapshot {
        /// The standing goal, or null. Opaque to this client.
        pub goal: Option<Value>,
        /// The heartbeat. Opaque to this client.
        pub heartbeat: Value,
        /// The observed agents. Opaque to this client.
        pub agents: Vec<Value>,
        /// Dollars charged to the goal.
        pub spent_usd: f64,
        /// Seconds since the goal started.
        pub elapsed_s: f64,
    }

    /// One Fleet board (`BoardView`).
    pub struct BoardView {
        /// Board id (`b1`, ...).
        pub id: String,
        /// Display name.
        pub name: String,
        /// Agent keys on the board.
        pub agents: Vec<String>,
        /// Layout.
        pub layout: BoardLayout,
        /// The focused agent.
        pub focus: Option<String>,
    }

    /// The stored view of the virtual "Everything" board.
    pub struct EverythingView {
        /// Layout.
        pub layout: BoardLayout,
        /// The focused agent.
        pub focus: Option<String>,
    }

    /// The engine's boards (`BoardsView`).
    pub struct BoardsView {
        /// File format version.
        pub v: u64,
        /// The next board id number.
        pub next: u64,
        /// The boards in order.
        pub boards: Vec<BoardView>,
        /// The "Everything" board.
        pub everything: EverythingView,
    }

    /// The live progress of a running turn (`ProgressView`, `desktop/turn_progress.ts`).
    pub struct ProgressView {
        /// Time since the turn started.
        pub elapsed_ms: f64,
        /// Time since the last streamed event.
        pub last_signal_ms: f64,
        /// Tool calls settled.
        pub steps_done: u64,
        /// Tool calls still awaited. Opaque to this client.
        pub steps_open: Vec<Value>,
        /// Liveness verdict. Opaque to this client.
        pub liveness: Value,
        /// Time estimate. Opaque to this client.
        pub estimate: Value,
    }

    /// Who holds a file another worker waits for.
    pub struct Claimant {
        /// Worker id.
        pub id: String,
        /// Worker name.
        pub name: String,
    }

    /// A write waiting for another worker's file (`WaitView`).
    pub struct WaitView {
        /// The holder.
        pub on: Claimant,
        /// The file's base name.
        pub file: String,
    }

    /// The ask a lane is waiting on.
    pub struct PendingApproval {
        /// Names the request in the answer; an older engine sends none.
        pub id: Option<String>,
        /// What it wants to do.
        pub summary: String,
        /// The ask kind.
        pub kind: String,
    }

    /// The preview of a staged prompt.
    pub struct QueuedPreview {
        /// Clamped text.
        pub text: String,
        /// Image count.
        pub images: u64,
        /// Staged file count.
        pub files: Option<u64>,
    }

    /// The harness's last self-action on a lane.
    pub struct LastHealth {
        /// `probe` or `recover`.
        pub action: String,
        /// Why.
        pub reason: String,
        /// When, epoch ms.
        pub at: f64,
    }

    /// A lane's last measured context fill and cost.
    pub struct LaneUsage {
        /// Context used.
        pub used: f64,
        /// Context window.
        pub size: f64,
        /// Session cost in dollars.
        pub cost: f64,
    }

    /// One fleet lane (`LaneView`).
    pub struct LaneView {
        /// Lane id.
        pub id: String,
        /// Display name.
        pub name: String,
        /// Working folder.
        pub cwd: String,
        /// Model.
        pub model: String,
        /// Status.
        pub status: LaneStatus,
        /// Creation time, epoch ms.
        pub created_at: f64,
        /// Last activity, epoch ms.
        pub last_activity_at: f64,
        /// Turns run.
        pub turns: u64,
        /// `current`, `previous` or `install` for a held lane.
        pub held_runtime: Option<String>,
        /// Retry is offered.
        pub can_retry: bool,
        /// In-place revivals.
        pub respawns: u64,
        /// The omp session id.
        pub session_id: Option<String>,
        /// The master session the lane was born under.
        pub hub_session_id: Option<String>,
        /// The ask waiting for the user.
        pub pending_approval: Option<PendingApproval>,
        /// Every ask is approved automatically.
        pub auto_approve: bool,
        /// Ask kinds allowed for the session.
        pub session_allow: Vec<String>,
        /// Staged prompts.
        pub queued: Vec<QueuedPreview>,
        /// The main composer is attached.
        pub promoted: bool,
        /// Tool calls awaiting a result.
        pub open_calls: u64,
        /// The last self-action.
        pub last_health: Option<LastHealth>,
        /// Context fill and cost.
        pub usage: Option<LaneUsage>,
        /// Live progress.
        pub progress: Option<ProgressView>,
        /// A write waiting for another worker.
        pub waiting: Option<WaitView>,
        /// The repo the lane works on (`RepoContext`, not a type of this family). Opaque here.
        pub repo: Option<Value>,
    }

    /// The machine's sustained-pressure evidence.
    pub struct FleetResources {
        /// CPU busy percent.
        pub cpu_pct: Option<f64>,
        /// Memory used percent.
        pub mem_pct: Option<f64>,
        /// The line that counts as pressure.
        pub pressure_pct: f64,
        /// How long above the line refuses a lane.
        pub sustain_ms: f64,
        /// Unbroken ms of CPU above the line.
        pub cpu_hot_ms: f64,
        /// Unbroken ms of memory above the line.
        pub mem_hot_ms: f64,
    }

    /// `GET /api/fleet/status` (`FleetStatusView`).
    pub struct FleetStatusView {
        /// The lanes.
        pub lanes: Vec<LaneView>,
        /// Pressure evidence.
        pub resources: FleetResources,
        /// The master's model.
        pub master_model: String,
        /// The hub session.
        pub hub: Option<String>,
        /// Lanes of the previous run are still coming back.
        pub restoring: Option<bool>,
    }

    /// `GET /api/fleet/promoted`.
    pub struct PromotedReply {
        /// The promoted lane.
        pub lane: Option<LaneView>,
    }

    /// One session on this machine (`TimelineEntry`).
    pub struct TimelineEntry {
        /// Session id.
        pub session_id: String,
        /// Kind.
        pub kind: TimelineKind,
        /// Title.
        pub title: String,
        /// Working folder.
        pub cwd: String,
        /// Workspace name.
        pub ws_name: String,
        /// Model.
        pub model: String,
        /// Turns.
        pub turns: u64,
        /// Last update, epoch ms.
        pub updated_at: f64,
        /// Lane id of a lane session.
        pub lane_id: Option<String>,
        /// Lane name.
        pub lane_name: Option<String>,
        /// Lane event count.
        pub lane_events: Option<u64>,
        /// A throwaway from the repo's self tests.
        #[serde(default)]
        pub self_test: bool,
    }

    /// `GET /api/timeline` (`TimelinePage`).
    pub struct TimelinePage {
        /// The rows of this page.
        pub entries: Vec<TimelineEntry>,
        /// Pageable rows.
        pub total: u64,
        /// Throwaways held back or marked.
        pub self_test: u64,
    }

    /// A staged lane prompt read back whole (`StagedLanePromptView`).
    pub struct StagedLanePromptView {
        /// The text.
        pub text: String,
        /// The images.
        pub images: Vec<LaneImage>,
        /// Staged file ids.
        pub attachments: Option<Vec<String>>,
    }

    /// The answer of `fleetQueuePeek` and `fleetQueueTake`.
    pub struct QueueItemReply {
        /// Whether the item was read.
        pub ok: bool,
        /// The item.
        pub item: Option<StagedLanePromptView>,
        /// Why not.
        pub reason: Option<String>,
    }

    /// The code a lane's tool call writes (`LaneToolCode`).
    pub struct LaneToolCode {
        /// The file.
        pub path: String,
        /// A write's content.
        pub content: Option<String>,
        /// An edit's old text.
        pub old_text: Option<String>,
        /// An edit's new text.
        pub new_text: Option<String>,
        /// A hashline patch.
        pub patch: Option<String>,
    }

    /// The answer of `stopCall`.
    pub struct StopCallReply {
        /// Whether the call was stopped.
        pub ok: bool,
        /// What was ended.
        pub stopped: Vec<String>,
        /// Why, or why not.
        pub reason: String,
    }

    /// One incident (`IncidentView`).
    pub struct IncidentView {
        /// Incident id.
        pub id: String,
        /// Kind.
        pub kind: IncidentKind,
        /// Outcome.
        pub outcome: IncidentOutcome,
        /// Creation time, epoch ms.
        pub created_at: f64,
        /// Prefilled issue title.
        pub issue_title: String,
        /// Prefilled issue body.
        pub issue_body: String,
        /// New-issue URL.
        pub issue_url: String,
        /// Path of the report.
        pub report_path: String,
        /// The user has seen it.
        pub seen: bool,
    }
}

/// One line of a lane stream (`LaneEvent`).
///
/// The stream methods deliver [`ChatEvent`], as the bridge's shared reader does; decode a
/// [`ChatEvent::Other`] value into this type.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LaneEvent {
    /// Assistant text.
    Token {
        /// The text.
        text: String,
    },
    /// Reasoning text.
    Thinking {
        /// The text.
        text: String,
    },
    /// A tool call opened or settled.
    #[serde(rename_all = "camelCase")]
    Tool {
        /// Call id.
        id: Option<String>,
        /// Tool name.
        name: String,
        /// What it does.
        detail: String,
        /// Code preview.
        code: Option<LaneToolCode>,
        /// Bounded arguments.
        input: Option<String>,
        /// The agent's intent phrase.
        intent: Option<String>,
        /// `open`, `done` or `failed`.
        status: Option<String>,
        /// Duration.
        elapsed_ms: Option<f64>,
    },
    /// A `task` call delegated to subagents.
    Subagent {
        /// Call id.
        id: String,
        /// Agent type.
        agent: String,
        /// Title.
        title: String,
        /// Assignments.
        assignments: Vec<String>,
        /// Subagent names.
        names: Option<Vec<String>>,
    },
    /// Live progress.
    Progress {
        /// The view.
        progress: ProgressView,
    },
    /// A write waits for another worker.
    Waiting {
        /// The view.
        wait: WaitView,
    },
    /// An ask.
    Permission {
        /// What it wants.
        summary: String,
        /// The ask kind.
        kind: String,
    },
    /// An ask approved automatically.
    AutoApproved {
        /// What ran.
        summary: String,
        /// `auto` or `session`.
        mode: String,
    },
    /// Measured context fill and cost.
    Usage(LaneUsage),
    /// The harness probed or recovered the lane.
    #[serde(rename_all = "camelCase")]
    Health {
        /// `probe` or `recover`.
        action: String,
        /// Why.
        reason: String,
        /// The user has to act.
        needs_user: Option<bool>,
    },
    /// Status change.
    Status {
        /// The new status.
        status: LaneStatus,
    },
    /// The turn ended.
    Done,
    /// The turn failed.
    Error {
        /// Why.
        message: String,
    },
    /// The prompt was staged because the lane was busy.
    Staged {
        /// Queue depth.
        queued: u64,
    },
    /// The lane's history, first on a watch.
    WatchSeed {
        /// The turns (`SeedRecord`). Opaque to this client.
        turns: Vec<Value>,
    },
    /// An event this client does not know.
    #[serde(other)]
    Unknown,
}

/// The direction of `fleetQueueMove`, sent as -1 or 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueueMove {
    /// Toward the front of the queue (-1).
    Up,
    /// Toward the back (1).
    Down,
}

impl QueueMove {
    fn dir(self) -> i8 {
        match self {
            Self::Up => -1,
            Self::Down => 1,
        }
    }
}

/// One probe read (`probeRead`): whether the engine answered, with a 2xx, and the envelope's `data`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ProbeRead {
    /// The engine answered with any status.
    pub reached: bool,
    /// The status was 2xx.
    #[serde(default)]
    pub ok: bool,
    /// The `data` of the body.
    #[serde(default)]
    pub data: Value,
}

/// One look at the engine (`EngineProbe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EngineProbe {
    /// Either read got an answer.
    pub engine_reachable: bool,
    /// Whether a turn runs; `None` when the status could not be read.
    pub turn_running: Option<bool>,
    /// The master agent is dead.
    pub master_dead: bool,
    /// Automatic recovery is used up.
    pub exhausted: bool,
}

/// Maps the two probe reads onto an [`EngineProbe`] (`probeFrom` in `recovery_supervisor.ts`).
pub fn probe_from(health: &ProbeRead, status: &ProbeRead) -> EngineProbe {
    let master = health.data.get("master");
    let flag = |k: &str| master.and_then(|m| m.get(k)) == Some(&Value::Bool(true));
    let turn_running = if !(status.reached && status.ok) {
        None
    } else if status.data.is_null() {
        // No turn has ever run on this engine.
        Some(false)
    } else {
        status.data.get("running").and_then(Value::as_bool)
    };
    EngineProbe {
        engine_reachable: health.reached || status.reached,
        turn_running,
        master_dead: flag("dead"),
        exhausted: flag("exhausted"),
    }
}

/// Why an incident was filed. A closed set: a row with any other value is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum IncidentKind {
    /// The engine did not shut down cleanly.
    UncleanShutdown,
    /// Processes were left over.
    LeftoverProcesses,
    /// A session could not be recovered.
    SessionUnrecoverable,
    /// The engine was unreachable.
    EngineUnreachable,
    /// The agent child failed.
    AgentChildFailed,
    /// Recovery attempts ran out.
    RecoveryExhausted,
}

/// How an incident ended (`IncidentOutcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum IncidentOutcome {
    /// Recovered.
    Recovered,
    /// Not recovered.
    NotRecovered,
    /// Still open.
    Pending,
}

/// The master session of the previous engine process.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PreviousSession {
    /// Session id.
    pub session_id: String,
    /// Folder; empty when unknown.
    pub cwd: String,
    /// When, epoch ms; 0 when unknown.
    pub at: f64,
}

/// `GET /api/recovery/state` (`RecoveryStateView`), shape-checked as `recoveryStateFrom` does.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RecoveryStateView {
    /// The previous session.
    pub previous: Option<PreviousSession>,
    /// The current session.
    pub current_session_id: Option<String>,
    /// Unseen incidents; malformed rows dropped.
    pub incidents: Vec<IncidentView>,
}

/// The answer of `recoveryResume` (`RecoveryResumeView`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecoveryResumeView {
    /// The session was loaded.
    pub ok: bool,
    /// The loaded session.
    pub session_id: Option<String>,
    /// Why not.
    pub error: Option<String>,
    /// The incident filed for it.
    pub incident_id: Option<String>,
}

/// The answer of `recoveryRecover` (`RecoveryRecoverView`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecoveryRecoverView {
    /// Recovery worked.
    pub ok: bool,
    /// The reloaded session.
    pub session_id: Option<String>,
    /// Why, or why not.
    pub reason: String,
    /// The incident filed for it.
    pub incident_id: Option<String>,
}

/// Whether `id` has the incident store's shape (`isIncidentId`): digits, `T`, `Z`, `-`, four base36 characters,
/// at most 40 long. Anything else never goes back to the engine.
pub fn is_incident_id(id: &str) -> bool {
    id.len() <= 40
        && id.rsplit_once('-').is_some_and(|(time, tail)| {
            !time.is_empty()
                && time
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'T' | b'Z'))
                && tail.len() == 4
                && tail
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        })
}

/// One incident off the wire, `None` unless the whole shape holds (`isIncidentView`).
fn incident_from(v: Value) -> Option<IncidentView> {
    IncidentView::deserialize(v)
        .ok()
        .filter(|i| is_incident_id(&i.id))
}

fn incident_list(v: Option<Value>) -> Vec<IncidentView> {
    let Some(Value::Array(rows)) = v else {
        return Vec::new();
    };
    rows.into_iter().filter_map(incident_from).collect()
}

fn text_at(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn incident_id_at(v: &Value) -> Option<String> {
    text_at(v, "incidentId").filter(|i| is_incident_id(i))
}

fn recovery_state_from(mut v: Value) -> Option<RecoveryStateView> {
    if !v.is_object() {
        return None;
    }
    let previous = v.get("previous").and_then(|p| {
        Some(PreviousSession {
            session_id: text_at(p, "sessionId").filter(|s| !s.is_empty())?,
            cwd: text_at(p, "cwd").unwrap_or_default(),
            at: p.get("at").and_then(Value::as_f64).unwrap_or(0.0),
        })
    });
    Some(RecoveryStateView {
        previous,
        current_session_id: text_at(&v, "currentSessionId").filter(|s| !s.is_empty()),
        incidents: incident_list(v.get_mut("incidents").map(Value::take)),
    })
}

/// The optional extras of a lane prompt.
#[derive(Debug, Clone, Copy, Default)]
pub struct Payload<'a> {
    /// Images, sent only when non-empty.
    pub images: &'a [LaneImage],
    /// Staged attachment ids, sent only when non-empty.
    pub attachments: &'a [String],
    /// Stage id for dedupe.
    pub stage_id: Option<&'a str>,
}

/// A yes/no argument. Spelled out so the signatures carry no bare `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Flag {
    /// Set the flag.
    Yes,
    /// Clear it.
    No,
}

impl Flag {
    fn is_yes(self) -> bool {
        self == Self::Yes
    }
}

/// The result of `interject` (`InterjectResult`). Never an error: every failure is a refusal value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterjectResult {
    /// The note was queued; `pending` notes are waiting.
    Accepted {
        /// Notes waiting for the target.
        pending: u64,
    },
    /// The engine refused, or could not be reached.
    Refused {
        /// Engine refusal code, or `unreachable`.
        code: String,
        /// Human-readable reason.
        reason: String,
    },
}

impl Client {
    /// `fleetStatus`: `GET /api/fleet/status`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_status(&self) -> Result<Option<FleetStatusView>, ApiError> {
        self.get_data("/api/fleet/status").await
    }

    /// `fleetGoal`: `GET /api/fleet/goal`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_goal(&self) -> Result<Option<AosSnapshot>, ApiError> {
        self.get_data("/api/fleet/goal").await
    }

    /// `fleetGoalSet`: `POST /api/fleet/goal` with the goal input.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_set(&self, input: &Value) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data("/api/fleet/goal", input).await
    }

    /// `fleetGoalCriterion`: mark one criterion met or unmet.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_criterion(
        &self,
        id: &str,
        met: Flag,
    ) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data(
            "/api/fleet/goal/criterion",
            &json!({ "id": id, "met": met.is_yes() }),
        )
        .await
    }

    /// `fleetGoalControl`: `POST /api/fleet/goal/control` with `{ action }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_control(
        &self,
        action: AosControl,
    ) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data("/api/fleet/goal/control", &json!({ "action": action }))
            .await
    }

    /// `fleetTaskAdd`: `POST /api/fleet/goal/task` with the task input.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_add(&self, input: &Value) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data("/api/fleet/goal/task", input).await
    }

    /// `fleetTaskCheck`: record a check result on a task.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_check(
        &self,
        task_id: &str,
        check_id: &str,
        passed: Flag,
    ) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data(
            "/api/fleet/goal/task/check",
            &json!({ "taskId": task_id, "checkId": check_id, "passed": passed.is_yes() }),
        )
        .await
    }

    /// `fleetTaskCancel`: cancel one task.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_cancel(
        &self,
        task_id: &str,
    ) -> Result<Option<FleetGoalReply>, ApiError> {
        self.post_data("/api/fleet/goal/task/cancel", &json!({ "taskId": task_id }))
            .await
    }

    /// `fleetBoards`: `GET /api/fleet/boards`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_boards(&self) -> Result<Option<BoardsView>, ApiError> {
        self.get_data("/api/fleet/boards").await
    }

    /// `fleetBoardCreate`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_create(&self, name: &str) -> Result<Option<BoardsView>, ApiError> {
        self.post_data("/api/fleet/boards/create", &json!({ "name": name }))
            .await
    }

    /// `fleetBoardRename`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_rename(
        &self,
        id: &str,
        name: &str,
    ) -> Result<Option<BoardsView>, ApiError> {
        self.post_data(
            "/api/fleet/boards/rename",
            &json!({ "id": id, "name": name }),
        )
        .await
    }

    /// `fleetBoardRemove`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_remove(&self, id: &str) -> Result<Option<BoardsView>, ApiError> {
        self.post_data("/api/fleet/boards/remove", &json!({ "id": id }))
            .await
    }

    /// `fleetBoardMove`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_move(
        &self,
        id: &str,
        to: u64,
    ) -> Result<Option<BoardsView>, ApiError> {
        self.post_data("/api/fleet/boards/move", &json!({ "id": id, "to": to }))
            .await
    }

    /// `fleetBoardAgents`: `{ id, add?, drop? }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_agents(
        &self,
        id: &str,
        change: &BoardAgentsChange,
    ) -> Result<Option<BoardsView>, ApiError> {
        let mut body = json!({ "id": id });
        if let Some(add) = &change.add {
            body["add"] = json!(add);
        }
        if let Some(drop) = &change.drop {
            body["drop"] = json!(drop);
        }
        self.post_data("/api/fleet/boards/agents", &body).await
    }

    /// `fleetBoardLayout`; `focus` is sent only when given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_layout(
        &self,
        id: &str,
        layout: BoardLayout,
        focus: Option<&str>,
    ) -> Result<Option<BoardsView>, ApiError> {
        let mut body = json!({ "id": id, "layout": layout });
        if let Some(f) = focus {
            body["focus"] = json!(f);
        }
        self.post_data("/api/fleet/boards/layout", &body).await
    }

    /// `fleetBoardsPrune`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_boards_prune(
        &self,
        live: &[String],
    ) -> Result<Option<BoardsView>, ApiError> {
        self.post_data("/api/fleet/boards/prune", &json!({ "live": live }))
            .await
    }

    /// `fleetSpawn`: `POST /api/fleet/spawn` with the spawn options as sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_spawn(&self, opts: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/spawn", opts).await
    }

    /// `timelineList`: `GET /api/timeline` with `limit`, `offset`, optional `selfTest=1` and `kind`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn timeline_list(
        &self,
        limit: u64,
        offset: u64,
        include_self_test: Flag,
        kind: Option<TimelineKind>,
    ) -> Result<Option<TimelinePage>, ApiError> {
        let mut path = format!("/api/timeline?limit={limit}&offset={offset}");
        if include_self_test.is_yes() {
            path.push_str("&selfTest=1");
        }
        if let Some(k) = kind.and_then(TimelineKind::query) {
            path.push_str("&kind=");
            path.push_str(k);
        }
        self.get_data(&path).await
    }

    /// `timelineSession`: `POST /api/timeline/session` with `{ id, limit }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn timeline_session(&self, id: &str, limit: u64) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/timeline/session",
            &json!({ "id": id, "limit": limit }),
        )
        .await
    }

    /// `fleetPrompt`: stream a lane turn. `images` and `attachments` are sent only when non-empty.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_prompt(
        &self,
        lane_id: &str,
        text: &str,
        payload: Payload<'_>,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        // The bridge drops an empty stage id on a prompt, but keeps it on a queue add.
        let stage_id = payload.stage_id.filter(|s| !s.is_empty());
        let body = lane_body(
            lane_id,
            text,
            Payload {
                stage_id,
                ..payload
            },
        )?;
        self.stream_ndjson(
            "/api/fleet/prompt",
            &body,
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetQueueAdd`: queue a stage, retrying each [`STAGE_ATTEMPT_MS`] attempt.
    /// A failed or timed-out attempt is retried with the same stage id, so the engine can dedupe; one is made
    /// when `payload` has none. `Ok(None)` when every attempt failed (the bridge's `null`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Decode`] when the body cannot be serialized. Attempt errors are swallowed as in the bridge.
    pub async fn fleet_queue_add(
        &self,
        lane_id: &str,
        text: &str,
        payload: Payload<'_>,
    ) -> Result<Option<QueueAck>, ApiError> {
        let id = payload.stage_id.map_or_else(new_stage_id, str::to_owned);
        let stage_id = Some(id.as_str());
        let body = lane_body(
            lane_id,
            text,
            Payload {
                stage_id,
                ..payload
            },
        )?;
        Ok(self.timed_attempts("/api/fleet/queue", &body).await)
    }

    /// `fleetReview`: `GET /api/fleet/review?laneId=`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_review(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.get_data(&format!("/api/fleet/review?laneId={}", encode(lane_id)))
            .await
    }

    /// `fleetReviewSend`: send review notes, retried like [`Client::fleet_queue_add`].
    ///
    /// # Errors
    ///
    /// Never; see [`Client::fleet_queue_add`].
    pub async fn fleet_review_send(
        &self,
        lane_id: &str,
        notes: &Value,
        stage_id: Option<&str>,
    ) -> Result<Option<ReviewAck>, ApiError> {
        let id = stage_id.map_or_else(new_stage_id, str::to_owned);
        let body = json!({ "laneId": lane_id, "notes": notes, "stageId": id });
        Ok(self.timed_attempts("/api/fleet/review/send", &body).await)
    }

    /// `fleetQueueRemove`; `expect` is sent only when given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_remove(
        &self,
        lane_id: &str,
        index: u64,
        expect: Option<&Value>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id, "index": index });
        if let (Some(e), Some(dst)) = (expect, body.as_object_mut()) {
            dst.insert("expect".to_owned(), e.clone());
        }
        self.post_data("/api/fleet/queue/remove", &body).await
    }

    /// `fleetQueuePeek`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_peek(
        &self,
        lane_id: &str,
        index: u64,
    ) -> Result<Option<QueueItemReply>, ApiError> {
        self.post_data(
            "/api/fleet/queue/peek",
            &json!({ "laneId": lane_id, "index": index }),
        )
        .await
    }

    /// `fleetQueueTake`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_take(
        &self,
        lane_id: &str,
        index: u64,
    ) -> Result<Option<QueueItemReply>, ApiError> {
        self.post_data(
            "/api/fleet/queue/take",
            &json!({ "laneId": lane_id, "index": index }),
        )
        .await
    }

    /// `fleetQueueMove`; `dir` is sent as -1 or 1.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_move(
        &self,
        lane_id: &str,
        index: u64,
        dir: QueueMove,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/queue/move",
            &json!({ "laneId": lane_id, "index": index, "dir": dir.dir() }),
        )
        .await
    }

    /// `fleetDrain`: stream a drain of the lane queue.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_drain(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/drain",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetRetry`: stream a retry of the lane's failed turn.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_retry(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/retry",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetRespawn`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_respawn(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/respawn", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetAnswer`: answers the request `ask_id` names ([`PendingApproval::id`]). The id and `scope` are sent
    /// only when given. When another request is open, the reply has `changed` and that request as
    /// `pendingApproval`, and nothing was answered.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_answer(
        &self,
        lane_id: &str,
        ask_id: Option<&str>,
        allow: Flag,
        scope: Option<ApprovalScope>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id, "allow": allow.is_yes() });
        if let Some(id) = ask_id {
            body["askId"] = json!(id);
        }
        if let Some(s) = scope {
            body["scope"] = json!(s);
        }
        self.post_data("/api/fleet/answer", &body).await
    }

    /// `fleetAuto`: the auto-approve options are sent as given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_auto(&self, opts: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/auto", opts).await
    }

    /// `fleetCancel`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_cancel(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/cancel", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetStop`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_stop(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/stop", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetRemove`; `force: true` is sent only when `force` is set.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_remove(
        &self,
        lane_id: &str,
        force: Flag,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id });
        if force.is_yes() {
            body["force"] = json!(true);
        }
        self.post_data("/api/fleet/remove", &body).await
    }

    /// `fleetSetModel`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_set_model(
        &self,
        lane_id: &str,
        model: &str,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/model",
            &json!({ "laneId": lane_id, "model": model }),
        )
        .await
    }

    /// `fleetPromote`: a pure attach, safe mid-turn.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_promote(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/promote", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetDemote`: `laneId` is sent only when given (`{}` demotes the main session).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_demote(&self, lane_id: Option<&str>) -> Result<Option<Value>, ApiError> {
        let body = lane_id.map_or_else(|| json!({}), |l| json!({ "laneId": l }));
        self.post_data("/api/fleet/demote", &body).await
    }

    /// `fleetPromoted`: `GET /api/fleet/promoted`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_promoted(&self) -> Result<Option<PromotedReply>, ApiError> {
        self.get_data("/api/fleet/promoted").await
    }

    /// `fleetWatch`: a live tail of a lane. The server closes it on release with no terminal `done`,
    /// so the tail option is set. Stop it with `stop`; a watcher never aborts a running turn.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_watch(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/watch",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new().tail(),
        )
        .await
    }

    /// `fleetTranscript`: `GET /api/fleet/transcript?laneId=`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_transcript(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.get_data(&format!("/api/fleet/transcript?laneId={}", encode(lane_id)))
            .await
    }

    /// `subagents`: `GET /api/subagents`, scoped to a lane when `lane_id` is given.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn subagents(&self, lane_id: Option<&str>) -> Result<Option<Value>, ApiError> {
        match lane_id {
            Some(l) => {
                self.get_data(&format!("/api/subagents?laneId={}", encode(l)))
                    .await
            }
            None => self.get_data("/api/subagents").await,
        }
    }

    /// `interject`: `POST /api/interject`. Never fails; refusals come back as [`InterjectResult::Refused`].
    pub async fn interject(&self, target: &str, text: &str, live: Flag) -> InterjectResult {
        let mut body = json!({ "target": target, "text": text });
        if live.is_yes() {
            body["live"] = json!(true);
        }
        let Ok(res) = self.post("/api/interject", &body) else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(res) = res.send().await else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(bytes) = res.bytes().await else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(j) = lucid_base::json::from_slice::<Value>(&bytes) else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        if j.get("ok") == Some(&json!(true)) {
            let pending = j
                .pointer("/data/pending")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            return InterjectResult::Accepted { pending };
        }
        let reason = j
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("the engine refused the note");
        let code = j
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("unreachable");
        refused(code, reason)
    }

    /// `incidents`: `GET /api/incidents`, 10 s bound. Malformed rows are dropped.
    ///
    /// # Errors
    ///
    /// As [`Client::get_checked`].
    pub async fn incidents(&self) -> Result<Vec<IncidentView>, ApiError> {
        Ok(incident_list(
            self.get_checked("/api/incidents", INCIDENT_TIMEOUT).await?,
        ))
    }

    /// `incidentReport`: the incident's markdown; `None` for an id of the wrong shape (not sent) or a 404.
    ///
    /// # Errors
    ///
    /// As [`Client::get_checked`].
    pub async fn incident_report(&self, id: &str) -> Result<Option<String>, ApiError> {
        if !is_incident_id(id) {
            return Ok(None);
        }
        let path = format!("/api/incidents/report?id={}", encode(id));
        match self.get_checked::<Value>(&path, INCIDENT_TIMEOUT).await {
            Ok(d) => Ok(d.and_then(|v| text_at(&v, "markdown"))),
            Err(ApiError::Status { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `incidentSeen`: `true` when the engine acknowledged. A malformed id is not sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn incident_seen(&self, id: &str) -> Result<bool, ApiError> {
        if !is_incident_id(id) {
            return Ok(false);
        }
        let d: Option<Value> = self
            .post_checked(
                "/api/incidents/seen",
                &json!({ "id": id }),
                INCIDENT_TIMEOUT,
            )
            .await?;
        Ok(d.and_then(|v| v.get("ok").and_then(Value::as_bool)) == Some(true))
    }

    /// `incidentUpdate`: `note` is cut to 300 UTF-16 units as the bridge's `slice` does (never splitting a
    /// character). A malformed id is not sent; a malformed answer is `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn incident_update(
        &self,
        id: &str,
        outcome: IncidentOutcome,
        note: Option<&str>,
    ) -> Result<Option<IncidentView>, ApiError> {
        if !is_incident_id(id) {
            return Ok(None);
        }
        let mut body = json!({ "id": id, "outcome": outcome });
        if let Some(n) = note.filter(|n| !n.is_empty()) {
            let mut units = 0;
            let cut: String = n
                .chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= 300
                })
                .collect();
            body["note"] = json!(cut);
        }
        let d: Option<Value> = self
            .post_checked("/api/incidents/update", &body, INCIDENT_TIMEOUT)
            .await?;
        Ok(d.and_then(incident_from))
    }

    /// `recoveryState`: 10 s bound.
    ///
    /// # Errors
    ///
    /// As [`Client::get_checked`].
    pub async fn recovery_state(&self) -> Result<Option<RecoveryStateView>, ApiError> {
        let d: Option<Value> = self
            .get_checked("/api/recovery/state", Duration::from_secs(10))
            .await?;
        Ok(d.and_then(recovery_state_from))
    }

    /// `recoveryResume`: 60 s bound. `None` when the answer has no boolean `ok`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn recovery_resume(
        &self,
        session_id: &str,
    ) -> Result<Option<RecoveryResumeView>, ApiError> {
        let d: Option<Value> = self
            .post_checked(
                "/api/recovery/resume",
                &json!({ "sessionId": session_id }),
                Duration::from_secs(60),
            )
            .await?;
        Ok(d.and_then(|v| {
            Some(RecoveryResumeView {
                ok: v.get("ok")?.as_bool()?,
                session_id: text_at(&v, "sessionId").filter(|s| !s.is_empty()),
                error: text_at(&v, "error").filter(|s| !s.is_empty()),
                incident_id: incident_id_at(&v),
            })
        }))
    }

    /// `recoveryRecover`: 90 s bound. `None` when the answer has no boolean `ok`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn recovery_recover(&self) -> Result<Option<RecoveryRecoverView>, ApiError> {
        let d: Option<Value> = self
            .post_checked("/api/recovery/recover", &json!({}), Duration::from_secs(90))
            .await?;
        Ok(d.and_then(|v| {
            Some(RecoveryRecoverView {
                ok: v.get("ok")?.as_bool()?,
                session_id: text_at(&v, "sessionId"),
                reason: text_at(&v, "reason").unwrap_or_default(),
                incident_id: incident_id_at(&v),
            })
        }))
    }

    /// `stopCall`: end the processes of `target`'s open call (`master` or a lane id).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn stop_call(&self, target: &str) -> Result<Option<StopCallReply>, ApiError> {
        self.post_data("/api/liveness/stop-call", &json!({ "target": target }))
            .await
    }

    /// `engineProbe`: one look at the engine, two reads of 5 s at most. Never fails.
    pub async fn engine_probe(&self) -> EngineProbe {
        let (health, status) = tokio::join!(
            self.probe_read("/api/session-health"),
            self.probe_read("/api/chat/status")
        );
        probe_from(&health, &status)
    }

    /// `probeRead`: a lost connection or a 2xx body that is not JSON counts as not reached.
    async fn probe_read(&self, path: &str) -> ProbeRead {
        let Ok(res) = self.get(path).timeout(PROBE_TIMEOUT).send().await else {
            return ProbeRead::default();
        };
        if !res.status().is_success() {
            return ProbeRead {
                reached: true,
                ..ProbeRead::default()
            };
        }
        let Ok(bytes) = res.bytes().await else {
            return ProbeRead::default();
        };
        let Ok(mut body) = lucid_base::json::from_slice::<Value>(&bytes) else {
            return ProbeRead::default();
        };
        ProbeRead {
            reached: true,
            ok: true,
            data: body.get_mut("data").map(Value::take).unwrap_or_default(),
        }
    }

    /// Posts a lane stage with the bridge's retry ladder. Any attempt failure moves to the next rung.
    async fn timed_attempts<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Option<T> {
        for ms in STAGE_ATTEMPT_MS {
            if let Ok(Some(r)) = self
                .post_checked(path, body, Duration::from_millis(ms))
                .await
            {
                return Some(r);
            }
        }
        None
    }
}

fn lane_body(lane_id: &str, text: &str, payload: Payload<'_>) -> Result<Value, ApiError> {
    let mut body = json!({ "laneId": lane_id, "text": text });
    if !payload.images.is_empty() {
        body["images"] = serde_json::to_value(payload.images).map_err(ApiError::Decode)?;
    }
    if !payload.attachments.is_empty() {
        body["attachments"] = json!(payload.attachments);
    }
    if let Some(s) = payload.stage_id {
        body["stageId"] = json!(s);
    }
    Ok(body)
}

fn refused(code: &str, reason: &str) -> InterjectResult {
    InterjectResult::Refused {
        code: code.to_owned(),
        reason: reason.to_owned(),
    }
}

/// A 32-hex-digit stage id (`newStageId`).
fn new_stage_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Percent-encodes everything outside the RFC 3986 unreserved set (`encodeURIComponent`).
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
