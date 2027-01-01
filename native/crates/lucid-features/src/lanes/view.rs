// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a lane tells the window: its status, its events and its view (`LaneStatus`, `LaneEvent`,
//! `LaneView` and `FleetStatusData` of `desktop/fleet_lanes.ts`).

use lucid_session::tool_code::ToolCode;
use lucid_workspace::write_claims::WaitView;
use serde::Serialize;
use serde_json::{Map, Number, Value, json};

use super::holder::LaneTurnRecord;
use crate::turn_progress::ProgressView;

/// Everything a lane's light can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum LaneStatus {
    /// Its agent is starting.
    Starting,
    /// A turn runs.
    Working,
    /// A question waits for a person.
    NeedsApproval,
    /// Idle, before its first turn or after a canceled one.
    AwaitingInput,
    /// Idle, after a finished turn.
    Done,
    /// Its turn or its agent failed.
    Error,
    /// A person stopped it.
    Stopped,
}

impl LaneStatus {
    /// The word the window gets.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Working => "working",
            Self::NeedsApproval => "needs-approval",
            Self::AwaitingInput => "awaiting-input",
            Self::Done => "done",
            Self::Error => "error",
            Self::Stopped => "stopped",
        }
    }

    /// The status a record names; `None` for any other word.
    pub fn parse(word: &str) -> Option<Self> {
        [
            Self::Starting,
            Self::Working,
            Self::NeedsApproval,
            Self::AwaitingInput,
            Self::Done,
            Self::Error,
            Self::Stopped,
        ]
        .into_iter()
        .find(|status| status.as_str() == word)
    }
}

/// How far an allow reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprovalScope {
    /// The waiting question only.
    Once,
    /// Also every later question of the same kind, for the lane's lifetime.
    Session,
}

/// What an answer to a lane's question did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Answered {
    /// omp was given it.
    Sent,
    /// Nothing was answered.
    Nothing,
    /// Nothing was answered: it named another question than the open one, which this is, or it
    /// allowed one too soon after it opened.
    Changed(PendingApproval),
}

/// How a tool call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolStatus {
    /// It runs.
    Open,
    /// It worked.
    Done,
    /// It failed or was refused.
    Failed,
}

impl ToolStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

/// One event of a lane, in the order they happened.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LaneEvent {
    /// A piece of the answer.
    Token(String),
    /// A piece of thinking.
    Thinking(String),
    /// A tool call began, or ended (`status` done or failed, with `elapsed_ms`).
    Tool {
        /// omp's id of the call.
        id: Option<String>,
        /// Its kind.
        name: String,
        /// Its title.
        detail: String,
        /// The code it writes.
        code: Option<ToolCode>,
        /// Its arguments, when it writes none.
        input: Option<String>,
        /// What the agent says it is for.
        intent: Option<String>,
        /// How it stands; `None` for a call without an id.
        status: Option<ToolStatus>,
        /// How long it ran, once it ended.
        elapsed_ms: Option<u64>,
    },
    /// One of the lane's writes waits for a file another worker is editing.
    Waiting(WaitView),
    /// A question waits for a person.
    Permission {
        /// The question's id, for an answer by its options.
        id: String,
        /// What it is about.
        summary: String,
        /// The kind of the tool.
        kind: String,
    },
    /// The tier policy of a remote lane decided a call on its own.
    Policy {
        /// `allowed` or `blocked`.
        verdict: &'static str,
        /// What it was about.
        summary: String,
        /// The rung of the exec ladder.
        tier: &'static str,
        /// Why.
        reason: String,
    },
    /// A question was allowed without a person.
    AutoApproved {
        /// What it was about.
        summary: String,
        /// `auto` or `session`.
        mode: &'static str,
    },
    /// The counts omp reported.
    Usage {
        /// Tokens in the context.
        used: Number,
        /// Size of the context window.
        size: Number,
        /// Cost so far.
        cost: Number,
    },
    /// The engine acted on the lane by itself.
    Health {
        /// `probe` or `recover`.
        action: &'static str,
        /// Why, in a sentence.
        reason: String,
        /// The run did not continue on its own.
        needs_user: bool,
    },
    /// The status changed.
    Status(LaneStatus),
    /// The turn is over, or the lane is gone.
    Done,
    /// The turn or the request failed.
    Error(String),
    /// A prompt found the lane busy and was staged; the queue's length after it.
    Staged(usize),
}

fn code_json(code: &ToolCode) -> Value {
    let mut out = Map::new();
    out.insert("path".into(), json!(code.path));
    for (key, value) in [
        ("content", &code.content),
        ("oldText", &code.old_text),
        ("newText", &code.new_text),
        ("patch", &code.patch),
    ] {
        if let Some(value) = value {
            out.insert(key.into(), json!(value));
        }
    }
    Value::Object(out)
}

impl LaneEvent {
    /// The event as the window's stream carries it, with the fields in the order the TypeScript
    /// engine writes them.
    #[expect(clippy::too_many_lines, reason = "one arm per kind of event")]
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        let mut put = |key: &str, value: Value| {
            out.insert(key.to_owned(), value);
        };
        match self {
            Self::Token(text) | Self::Thinking(text) => {
                let kind = if matches!(self, Self::Token(_)) {
                    "token"
                } else {
                    "thinking"
                };
                put("type", json!(kind));
                put("text", json!(text));
            }
            Self::Tool {
                id,
                name,
                detail,
                code,
                input,
                intent,
                status,
                elapsed_ms,
            } => {
                put("type", json!("tool"));
                let ended = elapsed_ms.is_some();
                if let Some(id) = id {
                    put("id", json!(id));
                    if let (false, Some(status)) = (ended, status) {
                        put("status", json!(status.as_str()));
                    }
                }
                put("name", json!(name));
                put("detail", json!(detail));
                if let Some(code) = code {
                    put("code", code_json(code));
                }
                if let Some(input) = input {
                    put("input", json!(input));
                }
                if let Some(intent) = intent {
                    put("intent", json!(intent));
                }
                if let (Some(ms), Some(status)) = (elapsed_ms, status) {
                    put("status", json!(status.as_str()));
                    put("elapsedMs", json!(ms));
                }
            }
            Self::Waiting(wait) => {
                put("type", json!("waiting"));
                put("wait", json!(wait));
            }
            Self::Permission { id, summary, kind } => {
                put("type", json!("permission"));
                put("id", json!(id));
                put("summary", json!(summary));
                put("kind", json!(kind));
            }
            Self::Policy {
                verdict,
                summary,
                tier,
                reason,
            } => {
                put("type", json!("policy"));
                put("verdict", json!(verdict));
                put("summary", json!(summary));
                put("tier", json!(tier));
                put("reason", json!(reason));
            }
            Self::AutoApproved { summary, mode } => {
                put("type", json!("auto-approved"));
                put("summary", json!(summary));
                put("mode", json!(mode));
            }
            Self::Usage { used, size, cost } => {
                put("type", json!("usage"));
                put("used", json!(used));
                put("size", json!(size));
                put("cost", json!(cost));
            }
            Self::Health {
                action,
                reason,
                needs_user,
            } => {
                put("type", json!("health"));
                put("action", json!(action));
                if *needs_user {
                    put("needsUser", json!(true));
                }
                put("reason", json!(reason));
            }
            Self::Status(status) => {
                put("type", json!("status"));
                put("status", json!(status.as_str()));
            }
            Self::Done => put("type", json!("done")),
            Self::Error(message) => {
                put("type", json!("error"));
                put("message", json!(message));
            }
            Self::Staged(queued) => {
                put("type", json!("staged"));
                put("queued", json!(queued));
            }
        }
        Value::Object(out)
    }
}

/// A staged prompt as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct QueuedView {
    /// The first 140 UTF-16 units of its text.
    pub text: String,
    /// How many images ride it.
    pub images: usize,
    /// How many staged files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<usize>,
}

/// The waiting question, as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PendingApproval {
    /// The question's id, new for every question; an answer sends it back.
    pub id: String,
    /// What it is about.
    pub summary: String,
    /// The kind of the tool.
    pub kind: String,
}

/// The lane's last measured context accounting.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct UsageView {
    /// Tokens in the context.
    pub used: Number,
    /// Size of the context window.
    pub size: Number,
    /// Cost so far.
    pub cost: Number,
}

/// One lane as the window shows it. Serializes to the TypeScript `LaneView`; `parked` is new and
/// What the stall ladder did about a lane, and when.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the TS shape")]
pub struct HealthMark {
    /// `probe` or `recover`.
    pub action: &'static str,
    /// Why, in a sentence.
    pub reason: String,
    /// Epoch ms.
    pub at: i64,
}

/// absent while the lane has its agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(clippy::struct_excessive_bools, reason = "the TS record")]
pub struct LaneView {
    /// The lane.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// Its model.
    pub model: String,
    /// Its light.
    pub status: LaneStatus,
    /// When it was created, epoch ms.
    pub created_at: i64,
    /// The last traffic or change of status, epoch ms.
    pub last_activity_at: i64,
    /// Completed turns.
    pub turns: u64,
    /// Where a held lane's processes run from: `install` until lane runtime copies exist here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_runtime: Option<&'static str>,
    /// Whether a last prompt is recorded.
    pub can_retry: bool,
    /// How often its agent was replaced in place.
    pub respawns: u64,
    /// Its omp session.
    pub session_id: Option<String>,
    /// The main session that was the hub when it was created.
    pub hub_session_id: Option<String>,
    /// The staged prompts.
    pub queued: Vec<QueuedView>,
    /// It allows without asking.
    pub auto_approve: bool,
    /// The kinds a person allowed for its lifetime.
    pub session_allow: Vec<String>,
    /// The main composer is attached to it.
    pub promoted: bool,
    /// Tool calls that wait for their result.
    pub open_calls: usize,
    /// What the stall ladder did last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_health: Option<HealthMark>,
    /// The repository it works on and where its commits go; absent until the host knows one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<Value>,
    /// Elapsed time, last signal, steps, liveness and estimate, while a turn runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<ProgressView>,
    /// Its last measured context accounting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageView>,
    /// The waiting question.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_approval: Option<PendingApproval>,
    /// The file one of its writes waits for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<WaitView>,
    /// It gave its agent back while idle; the next prompt starts one again with its session.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub parked: bool,
}

/// The pressure evidence behind the answer to "may one more lane start".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Resources {
    /// Latest CPU busy percent.
    pub cpu_pct: Option<u32>,
    /// Latest used memory percent.
    pub mem_pct: Option<u32>,
    /// The pressure line.
    pub pressure_pct: u32,
    /// How long pressure must hold before a lane is refused, in ms.
    pub sustain_ms: i64,
    /// Unbroken ms at or above the line.
    pub cpu_hot_ms: i64,
    /// Unbroken ms at or above the line.
    pub mem_hot_ms: i64,
}

/// What `/api/fleet/status` answers (`FleetStatusData`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FleetStatus {
    /// Every lane.
    pub lanes: Vec<LaneView>,
    /// The pressure evidence.
    pub resources: Resources,
    /// The main session's model.
    pub master_model: String,
    /// The main session that is the hub right now.
    pub hub: Option<String>,
}

/// An image riding a lane prompt.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct LaneImage {
    /// Base64.
    pub data: String,
    /// Its media type.
    pub mime_type: String,
}

impl std::fmt::Debug for LaneImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneImage")
            .field("mime_type", &self.mime_type)
            .field("bytes", &self.data.len())
            .finish()
    }
}

/// One staged prompt with its own images and the ids of its staged files.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct StagedPrompt {
    /// What the user typed.
    pub text: String,
    /// Its images.
    pub images: Vec<LaneImage>,
    /// The ids of its staged files.
    pub attachments: Vec<String>,
}

/// What a queue or lane call answers: done, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Staged {
    /// Staged; the queue's length now.
    Queued(usize),
    /// This stage id was accepted before; nothing was staged again.
    Duplicate(usize),
    /// Refused, in words.
    Refused(String),
}

/// One durable ledger line: a lane claimed, kept or let go of an omp session
/// (`LaneSessionRecord`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LaneSessionRecord {
    /// When, epoch ms.
    pub at: i64,
    /// The lane.
    pub lane_id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// The omp session.
    pub session_id: String,
    /// `spawn`, `respawn`, `promote`, `demote` or `reattach`.
    pub event: &'static str,
    /// The model in force, for a promote or demote.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The turn count carried across a promote.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The hub at spawn, respawn or reattach.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hub: Option<String>,
}

/// What a promote hands the composer.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Promoted {
    /// The lane.
    pub lane: LaneView,
    /// Its settled turns.
    pub transcript: Vec<LaneTurnRecord>,
    /// What the turn in flight has produced so far.
    pub live: Option<LiveTurn>,
}

/// What a lane's turn in flight has produced so far.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct LiveTurn {
    /// The answer so far.
    pub text: String,
    /// Its reasoning so far.
    pub thinking: Option<String>,
    /// Its tool calls so far, as replayable records.
    pub tools: Vec<Value>,
}

/// A lane as the checkout register reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaneSession {
    /// The lane.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its folder.
    pub cwd: String,
    /// Its last prompt, on one line, clipped at 200.
    pub task: String,
    /// A turn runs.
    pub running: bool,
}
