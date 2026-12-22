// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `agents` family of `bridge.ts`: built agents (Agent Builder), remote agents, goals, automations, slash
//! commands, the judgment setting, eval reports and the Agent folder change.
//!
//! As in `post` (`bridge.ts`), a refusal that carries `data` is returned as that data and a refusal without `data`
//! is `Ok(None)`; neither the HTTP status nor `ok` is checked. Only [`Client::agent_folder_change`] surfaces the
//! engine's refusal words.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, CancellationToken, ChatEvent, Client, StreamOptions};

/// The human's answer at an approval checkpoint (`agentRunApprove`'s `approve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a yes or no answer has no third case"
)]
pub enum Approval {
    /// Continue the run.
    Approve,
    /// End it for good.
    Deny,
}

/// Whether a remote agent or an automation is on (the `enabled` of the toggle routes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "on or off has no third case")]
pub enum Switch {
    /// Enabled.
    On,
    /// Disabled.
    Off,
}

/// An Agent Builder spec (`AgentSpec`, `harness/agent/spec.ts`), opaque to the client: it is a document the caller
/// loads, edits and saves back, and the engine validates it fail-closed. Kept as JSON so that a round trip through
/// the client drops no field.
pub type AgentSpec = Value;

/// JavaScript's `encodeURIComponent`, for the query strings `bridge.ts` builds.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            // Writing to a `String` cannot fail.
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// How a folder change treats the files (`FolderMode`, `desktop/agent_folder.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum FolderMode {
    /// Use the other folder; nothing on disk moves.
    Point,
    /// Copy everything; the old folder stays.
    Copy,
    /// Move everything.
    Move,
    /// A mode this client does not know. The engine refuses it when sent.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// The body of `POST /api/agents/folder` (`FolderChangeRequest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FolderChangeRequest {
    /// The folder the Agent uses now.
    pub from: String,
    /// The folder it should use.
    pub to: String,
    /// Point, copy or move.
    pub mode: FolderMode,
    /// Repoint the paths named in the Agent's own instructions.
    pub rewrite: bool,
}

impl FolderChangeRequest {
    /// A change that also repoints paths, as the engine does unless told not to.
    pub fn new(from: impl Into<String>, to: impl Into<String>, mode: FolderMode) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            mode,
            rewrite: true,
        }
    }
}

/// What a folder change did (`AgentFolderView`, `FolderChangeView` in `desktop/agent_folder.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentFolderView {
    /// The folder the Agent uses now.
    pub path: String,
    /// The mode that ran.
    pub mode: FolderMode,
    /// Agent files whose paths were repointed, relative to `path`.
    pub files: Vec<String>,
    /// Agent files that still name the old folder because they could not be rewritten.
    pub unchanged: Vec<String>,
    /// `repaired` or `dropped`, when git worktrees were involved.
    pub worktrees: Option<String>,
    /// Move only: the old folder is gone.
    pub removed_old: bool,
    /// Move only: what could not be deleted from the old folder.
    pub leftover: Option<String>,
    /// Main's folder followed.
    pub main_moved: bool,
    /// Scheduled jobs that followed.
    pub jobs_moved: u64,
    /// Chat sessions that followed.
    pub sessions_moved: u64,
}

/// The progress of one running folder change (`FolderProgress`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FolderProgress {
    /// The old folder.
    pub from: String,
    /// The new folder.
    pub to: String,
    /// The mode.
    pub mode: FolderMode,
    /// `waiting`, `moving`, `counting`, `copying`, `verifying`, `saving`, `repointing` or `removing`.
    pub phase: String,
    /// Files done.
    pub files: u64,
    /// Bytes done.
    pub bytes: u64,
    /// Files to do.
    pub total_files: u64,
    /// Bytes to do.
    pub total_bytes: u64,
    /// The change can still be stopped.
    pub cancellable: bool,
}

/// The answer to `agentFolderCancel`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct FolderCancelReply {
    /// A running change was stopped.
    pub cancelled: bool,
}

/// One tool use of a settled turn.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct EvalTool {
    /// The tool's name, or the coarse ACP class when the name is unknown.
    pub name: String,
    /// The file it touched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Lines added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add: Option<u64>,
    /// Lines removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub del: Option<u64>,
    /// The coarse ACP class.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// What the call did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Whether it passed; `None` means not observed, never "passed".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
}

impl EvalTool {
    /// A use of `name` with nothing else observed.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// One failed tool use of a settled turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct EvalFailure {
    /// The tool.
    pub tool: String,
    /// Why it failed.
    pub reason: String,
    /// The command it ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
}

impl EvalFailure {
    /// A failure of `tool` for `reason`.
    pub fn new(tool: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            tool: tool.into(),
            reason: reason.into(),
            cmd: None,
        }
    }
}

/// A settled chat turn's observed telemetry (`EvalReportTurn`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EvalReportTurn {
    /// The run.
    pub run_id: String,
    /// The model.
    pub model: String,
    /// Context tokens.
    pub ctx_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Total tokens.
    pub total_tokens: u64,
    /// Cost in US dollars.
    pub cost_usd: f64,
    /// Tool uses.
    pub tools: Vec<EvalTool>,
    /// Failed tool uses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failures: Option<Vec<EvalFailure>>,
    /// Subagents spawned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagents: Option<u64>,
    /// When the turn ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

impl EvalReportTurn {
    /// A turn of `run_id` on `model`; set the observed fields.
    pub fn new(run_id: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            model: model.into(),
            ..Self::default()
        }
    }
}

/// A saved evaluation brief (`EvalReportResult`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct EvalReportResult {
    /// `brief`.
    pub kind: String,
    /// The report id.
    pub id: String,
    /// Where it was saved, `None` when saving failed.
    pub rel: Option<String>,
    /// The title.
    pub title: String,
}

/// One row of the saved-agent list (`SpecFileSummary`, `harness/agent/file_store.ts`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SpecFileSummary {
    /// The spec id.
    pub spec_id: String,
    /// Name.
    pub name: String,
    /// Agent mode.
    pub mode: String,
    /// Self-edit policy.
    pub self_edit: String,
    /// Epoch milliseconds.
    pub updated_at: f64,
    /// The stored trust label.
    pub trust_label: Option<String>,
    /// Why it has that label.
    pub trust_reason: Option<String>,
}

/// The answer to `agentSave`: saved, or the validation errors.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct AgentSaveReply {
    /// The spec was written.
    pub saved: Option<bool>,
    /// Its id.
    pub spec_id: Option<String>,
    /// Why it was refused.
    pub errors: Option<Vec<String>>,
}

/// The answer to `agentDelete`, `userCommandDelete` and similar.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct DeleteReply {
    /// Something was deleted.
    pub deleted: bool,
}

/// A written export bundle (`agentExport`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct AgentExportReply {
    /// The bundle's directory.
    pub dir: String,
    /// The deploy target.
    pub target: String,
    /// SHA-256 content digest.
    pub digest: String,
    /// Files written.
    pub files: u64,
}

/// The answer to `agentShare`: the portable file, or `error`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentShareReply {
    /// Where the file was written.
    pub path: Option<String>,
    /// Its name.
    pub file_name: Option<String>,
    /// Its content.
    pub json: Option<String>,
    /// The setup guide.
    pub setup: Option<String>,
    /// The spec digest.
    pub digest: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// The answer to `agentImport` and `agentTemplateUse`: the gated spec, or `error`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentImportReply {
    /// The imported spec.
    pub spec: Option<AgentSpec>,
    /// Its trust label.
    pub trust_label: Option<String>,
    /// It may run without approval.
    pub can_run: Option<bool>,
    /// Why it has that label.
    pub reason: Option<String>,
    /// Scanner findings.
    pub findings: Option<u64>,
    /// The setup guide.
    pub setup: Option<String>,
    /// Translation notes.
    pub notes: Option<Vec<String>>,
    /// Why it failed.
    pub error: Option<String>,
}

/// The answer to `agentTrust`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentTrustReply {
    /// The new label.
    pub trust_label: Option<String>,
    /// Why approval was refused.
    pub error: Option<String>,
}

/// The answer to `agentN8nExport`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct N8nExportReply {
    /// Where the workflow was written.
    pub path: Option<String>,
    /// Its name.
    pub file_name: Option<String>,
    /// Its content.
    pub json: Option<String>,
    /// The push connector is installed.
    pub push_available: Option<bool>,
    /// The connector's note.
    pub push_note: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// The answer to `agentN8nPush`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct N8nPushReply {
    /// The push worked.
    pub ok: Option<bool>,
    /// What the connector said.
    pub detail: Option<String>,
    /// The workflow's URL, or empty.
    pub url: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// A run halted at an approval checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PausedRun {
    /// The handle for `agentRunApprove`.
    pub run_id: String,
    /// The approval node.
    pub node_id: String,
    /// Its label.
    pub label: String,
    /// Output before the checkpoint.
    pub output_so_far: String,
}

/// A built-agent run reply (`AgentRunReply`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentRunReply {
    /// Final text.
    pub output: String,
    /// Error text, or empty.
    pub error: String,
    /// The run was refused.
    pub blocked: bool,
    /// Why.
    pub reason: String,
    /// Set when halted at a checkpoint.
    pub paused: Option<PausedRun>,
    /// The run's trace id.
    pub run_id: Option<String>,
}

/// One run in a trace list (`TraceSummary`, `harness/agent/trace.ts`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TraceSummary {
    /// The run.
    pub run_id: String,
    /// The agent.
    pub spec_id: String,
    /// Its name at run time.
    pub name: String,
    /// `running`, `awaiting-approval`, `completed`, `denied`, `blocked` or `error`.
    pub status: String,
    /// Epoch milliseconds.
    pub started_at: f64,
    /// Epoch milliseconds.
    pub finished_at: Option<f64>,
    /// Number of steps.
    pub steps: u64,
}

/// One step of a run trace (`RunStepRecord`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct RunStepRecord {
    /// `segment`, `subagent`, `approval`, `branch` or `secrets`.
    pub kind: String,
    /// Sequence within the run.
    pub index: u64,
    /// The canvas nodes covered.
    pub node_ids: Vec<String>,
    /// Summary.
    pub label: String,
    /// Epoch milliseconds.
    pub started_at: f64,
    /// Epoch milliseconds.
    pub finished_at: f64,
    /// The step passed.
    pub ok: bool,
    /// Output snippet, deny reason or error.
    pub detail: String,
}

/// One full run trace (`AgentRunTrace`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AgentRunTrace {
    /// The run.
    pub run_id: String,
    /// The agent.
    pub spec_id: String,
    /// Its name at run time.
    pub name: String,
    /// The model.
    pub model: String,
    /// The task, truncated.
    pub prompt: String,
    /// Spec id chain for sub-agent runs.
    pub lineage: Vec<String>,
    /// Epoch milliseconds.
    pub started_at: f64,
    /// Epoch milliseconds.
    pub finished_at: Option<f64>,
    /// As [`TraceSummary::status`].
    pub status: String,
    /// The steps.
    pub steps: Vec<RunStepRecord>,
    /// Final output, truncated.
    pub final_output: Option<String>,
}

/// A tool discovered on an MCP server (`McpCatalogTool`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct McpCatalogTool {
    /// The omp runtime name, `mcp__<server>_<tool>`.
    pub name: String,
    /// Description.
    pub desc: String,
    /// The server.
    pub server: String,
}

/// How probing one MCP server went.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct McpProbeStatus {
    /// The server.
    pub server: String,
    /// It answered.
    pub ok: bool,
    /// Tools found.
    pub count: u64,
    /// Why not, or empty.
    pub error: String,
}

/// The answer to `agentMcpTools`; empty when the engine sends no data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct McpTools {
    /// Discovered tools.
    pub tools: Vec<McpCatalogTool>,
    /// Per-server status.
    pub servers: Vec<McpProbeStatus>,
}

/// One saved revision of an agent (`SpecRevisionSummary`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SpecRevisionSummary {
    /// Epoch milliseconds; the handle for restore.
    pub updated_at: f64,
    /// Name then.
    pub name: String,
    /// Node count.
    pub nodes: u64,
    /// Edge count.
    pub edges: u64,
}

/// The answer to `agentHistoryRestore`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AgentRestoreReply {
    /// The restored spec.
    pub spec: Option<AgentSpec>,
    /// Why it failed.
    pub error: Option<String>,
}

/// One starter template (`AgentTemplateInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct AgentTemplateInfo {
    /// The template file, the handle for `agentTemplateUse`.
    pub file: String,
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Step count.
    pub steps: u64,
    /// Tools it uses.
    pub tools: Vec<String>,
}

/// Which judge answers typed judgments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum JudgmentMode {
    /// None.
    None,
    /// Automatic.
    Auto,
    /// Typesafe.
    Typesafe,
    /// An LLM.
    Llm,
    /// A mode this client does not know.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// A banned local judge.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JudgeBan {
    /// The model.
    pub label: String,
    /// Failures counted.
    pub failures: u64,
    /// The last error.
    pub last_error: String,
    /// Epoch milliseconds.
    pub last_at: f64,
}

/// The judgment setting (`JudgmentView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct JudgmentView {
    /// The user's choice.
    pub stored: JudgmentMode,
    /// What omp is told.
    pub effective: JudgmentMode,
    /// A lock made the two differ.
    pub clamped: bool,
    /// A lock is in force.
    pub locked: bool,
    /// Jev can answer in the running child.
    pub configured: bool,
    /// Judge candidates for the next spawn.
    pub chain: Vec<String>,
    /// Banned local judges.
    pub bans: Vec<JudgeBan>,
}

/// One past After-Action Report (`PastReport`, `desktop/goal_memory.ts`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PastReport {
    /// Path, the handle for `pastReport`.
    pub rel: String,
    /// Id.
    pub id: String,
    /// The goal.
    pub goal: String,
    /// The outcome badge.
    pub outcome: String,
    /// Epoch milliseconds.
    pub updated_at: f64,
}

/// One report's text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PastReportBody {
    /// Path.
    pub rel: String,
    /// Markdown.
    pub markdown: String,
}

/// A remote ACP agent connection (`RemoteAgentStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RemoteAgentStatus {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// `acp`, `hermes` or `openclaw`.
    pub kind: String,
    /// The command.
    pub command: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Remote URL.
    pub remote_url: Option<String>,
    /// `deny` or `allow`.
    pub permission_policy: String,
    /// Attached to new sessions.
    pub enabled: bool,
}

/// The body of `remoteAgentUpsert`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RemoteAgentEntry {
    /// The connection to change; `None` adds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Name.
    pub name: String,
    /// `acp` (the engine's default), `hermes` or `openclaw`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The command.
    pub command: String,
    /// Arguments, split on whitespace by the engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    /// Working directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Remote URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// `allow`; anything else is `deny`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_policy: Option<String>,
    /// Enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl RemoteAgentEntry {
    /// A new connection running `command`.
    pub fn new(name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            ..Self::default()
        }
    }
}

/// The highest tier a command type may auto-run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum RiskTier {
    /// Tier 0.
    T0,
    /// Tier 1.
    T1,
    /// Tier 2.
    T2,
    /// Tier 3.
    T3,
    /// Tier 4.
    T4,
}

/// The per-command-type speed and risk dial (`GoalDial`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct GoalDial {
    /// Shell commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<RiskTier>,
    /// Edits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<RiskTier>,
    /// Deletes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete: Option<RiskTier>,
    /// Web fetches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_fetch: Option<RiskTier>,
    /// Web searches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_search: Option<RiskTier>,
    /// Subagents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent: Option<RiskTier>,
}

/// The body of `runGoal` (`GoalOpts`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GoalOpts {
    /// The goal.
    pub goal: String,
    /// When it is met.
    pub condition: String,
    /// The check command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Iteration cap.
    pub max_iters: u32,
    /// A loop memory file to resume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// Spend cap in US dollars.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    /// Acceptance criteria.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub criteria: Option<String>,
    /// The risk dial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dial: Option<GoalDial>,
}

impl GoalOpts {
    /// A loop toward `goal` until `condition`, at most `max_iters` times (0 lets the engine pick 6).
    pub fn new(goal: impl Into<String>, condition: impl Into<String>, max_iters: u32) -> Self {
        Self {
            goal: goal.into(),
            condition: condition.into(),
            max_iters,
            ..Self::default()
        }
    }
}

/// A stopped loop that can be resumed (`ResumableLoop`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResumableLoop {
    /// The memory file.
    pub rel: String,
    /// The goal.
    pub goal: String,
    /// The condition.
    pub condition: String,
    /// The check command.
    pub command: Option<String>,
    /// Iterations run.
    pub iterations: u64,
    /// Epoch milliseconds, possibly fractional.
    pub updated_at: f64,
}

/// One past loop run (`LoopRunRecord`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LoopRunRecord {
    /// Epoch milliseconds.
    pub ts: f64,
    /// Id.
    pub id: String,
    /// The goal.
    pub goal: String,
    /// `met`, `stopped`, `cancelled` or `error`.
    pub outcome: String,
    /// Why.
    pub outcome_reason: String,
    /// Iterations run.
    pub iterations: u64,
    /// Iteration cap.
    pub max_iters: u64,
    /// Duration.
    pub duration_ms: f64,
    /// Tool calls.
    pub tools: u64,
    /// Tool calls by type.
    pub tools_by_type: HashMap<String, u64>,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
    /// Line counts were observed.
    pub has_loc: bool,
    /// Errors.
    pub errors: u64,
    /// Websites visited.
    pub websites: u64,
    /// Spend.
    pub spend_usd: f64,
    /// Spend was observed.
    pub has_spend: bool,
    /// The check command.
    pub command: Option<String>,
}

/// A reason loops stop, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LoopBlocker {
    /// The reason.
    pub reason: String,
    /// Runs it stopped.
    pub count: u64,
}

/// Aggregates over past runs (`RunStats`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunStats {
    /// Runs.
    pub runs: u64,
    /// Runs that met their condition.
    pub succeeded: u64,
    /// Share that succeeded.
    pub success_rate: f64,
    /// Mean iterations of successful runs.
    pub avg_iters_to_succeed: f64,
    /// Mean duration.
    pub avg_duration_ms: f64,
    /// Tool calls.
    pub total_tools: u64,
    /// Tool calls by type.
    pub tools_by_type: HashMap<String, u64>,
    /// Lines added.
    pub total_added: u64,
    /// Lines removed.
    pub total_removed: u64,
    /// Errors.
    pub total_errors: u64,
    /// Spend.
    pub total_spend_usd: f64,
    /// Most common stop reasons.
    pub top_blockers: Vec<LoopBlocker>,
}

/// The cross-run evaluation view (`LoopRunStats`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LoopRunStats {
    /// Aggregates.
    pub stats: RunStats,
    /// In words.
    pub summary: String,
    /// The latest runs.
    pub recent: Vec<LoopRunRecord>,
}

/// The git scopes a loop can run in (`LoopScopes`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LoopScopes {
    /// The current branch.
    pub current: String,
    /// Branches.
    pub branches: Vec<String>,
    /// Worktree paths.
    pub worktrees: Vec<String>,
}

/// The body of `preflightAudit` (`PreflightSpec`).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PreflightSpec {
    /// The goal.
    pub goal: String,
    /// The check command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Branch or worktree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Spend cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_usd: Option<f64>,
    /// Iteration cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_iters: Option<u32>,
    /// The checker model is cheap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checker_is_cheap: Option<bool>,
    /// What done means.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_definition: Option<String>,
    /// Out of scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_goals: Option<String>,
    /// Risks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risks: Option<String>,
    /// Notes on the last audit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
}

impl PreflightSpec {
    /// An audit of `goal`; set what else is known.
    pub fn new(goal: impl Into<String>) -> Self {
        Self {
            goal: goal.into(),
            ..Self::default()
        }
    }
}

/// One readiness rubric line (`ReadinessCheck`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ReadinessCheck {
    /// Key.
    pub key: String,
    /// Label.
    pub label: String,
    /// Passed.
    pub ok: bool,
    /// Weight in the score.
    pub weight: f64,
    /// How to fix it.
    pub nudge: Option<String>,
}

/// The readiness score (`ReadinessReport`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ReadinessReport {
    /// `L0` to `L3`.
    pub level: String,
    /// Score.
    pub score: f64,
    /// Rubric lines.
    pub checks: Vec<ReadinessCheck>,
    /// In words.
    pub summary: String,
}

/// How much of the run history bears on a goal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PriorRuns {
    /// Past runs.
    pub total: u64,
    /// Relevant ones.
    pub relevant: u64,
}

/// The Pre-Flight Audit's answer (`PreflightResult`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PreflightResult {
    /// The improved goal.
    pub matured_goal: String,
    /// Acceptance criteria.
    pub criteria: String,
    /// The design report.
    pub report_md: String,
    /// Where it was saved.
    pub report_path: String,
    /// Readiness.
    pub readiness: ReadinessReport,
    /// History.
    pub prior: PriorRuns,
}

/// When an automation runs (`Cadence`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Cadence {
    /// Every N minutes.
    Interval {
        /// Minutes.
        #[serde(rename = "everyMin")]
        every_min: u32,
    },
    /// Once a day.
    Daily {
        /// Local `HH:MM`.
        hhmm: String,
    },
    /// A cadence this client does not know. The engine refuses it when sent.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// A scheduled automation (`Automation`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Automation {
    /// Id.
    pub id: String,
    /// The goal, or an agent run's label.
    pub goal: String,
    /// The condition.
    pub condition: String,
    /// The check command.
    pub command: Option<String>,
    /// Iteration cap.
    pub max_iters: u64,
    /// When it runs.
    pub cadence: Cadence,
    /// Armed.
    pub enabled: bool,
    /// Epoch milliseconds.
    pub created_at: f64,
    /// Epoch milliseconds.
    pub last_run_at: Option<f64>,
    /// The last outcome.
    pub last_result: Option<String>,
    /// `goal` (also when absent) or `agent`.
    pub kind: Option<String>,
    /// The built agent to run.
    pub agent_spec_id: Option<String>,
    /// Its task.
    pub agent_prompt: Option<String>,
    /// Its model.
    pub agent_model: Option<String>,
}

/// The body of `automationCreate` (`AutomationSpec`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AutomationSpec {
    /// The goal, or an agent run's label.
    pub goal: String,
    /// The condition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The check command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Iteration cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_iters: Option<u32>,
    /// When it runs.
    pub cadence: Cadence,
    /// `goal` or `agent`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The built agent to run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_spec_id: Option<String>,
    /// Its task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_prompt: Option<String>,
    /// Its model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_model: Option<String>,
}

impl AutomationSpec {
    /// An automation for `goal` on `cadence`.
    pub fn new(goal: impl Into<String>, cadence: Cadence) -> Self {
        Self {
            goal: goal.into(),
            condition: None,
            command: None,
            max_iters: None,
            cadence,
            kind: None,
            agent_spec_id: None,
            agent_prompt: None,
            agent_model: None,
        }
    }
}

/// An omp slash command (`OmpCommand`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct OmpCommand {
    /// Name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Argument hint.
    pub hint: Option<String>,
}

/// A user-authored slash command (`UserCommand`, `harness/commands/spec.ts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UserCommand {
    /// The token without `/`.
    pub name: String,
    /// Autocomplete hint.
    pub description: String,
    /// The template.
    pub body: String,
    /// `send` or `skill`.
    pub mode: String,
    /// Format version.
    pub spec_version: u32,
    /// Epoch milliseconds.
    pub created_at: f64,
    /// Epoch milliseconds.
    pub updated_at: f64,
}

impl UserCommand {
    /// A version 1 command created at `now_ms`.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        body: impl Into<String>,
        mode: impl Into<String>,
        now_ms: f64,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            body: body.into(),
            mode: mode.into(),
            spec_version: 1,
            created_at: now_ms,
            updated_at: now_ms,
        }
    }
}

/// The answer to `userCommandCreate`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct UserCommandReply {
    /// It was saved.
    pub ok: bool,
    /// The stored command.
    pub command: Option<UserCommand>,
    /// Validation errors.
    pub errors: Option<Vec<String>>,
    /// A security check refused it.
    pub blocked: Option<bool>,
    /// Why.
    pub reason: Option<String>,
}

impl Client {
    /// `getData(path)?.<key>`: one field of the envelope's `data`.
    async fn get_field<T: DeserializeOwned>(
        &self,
        path: &str,
        key: &str,
    ) -> Result<Option<T>, ApiError> {
        let data: Option<Value> = self.get_data(path).await?;
        match data.and_then(|mut d| d.get_mut(key).map(Value::take)) {
            Some(v) if !v.is_null() => serde_json::from_value(v)
                .map(Some)
                .map_err(ApiError::Decode),
            _ => Ok(None),
        }
    }

    /// Point, copy or move an Agent's folder. Can take minutes for a large folder.
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn agent_folder_change(
        &self,
        req: &FolderChangeRequest,
    ) -> Result<AgentFolderView, ApiError> {
        self.post_reply("/api/agents/folder", req).await
    }

    /// Every running folder change.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_folder_progress(&self) -> Result<Option<Vec<FolderProgress>>, ApiError> {
        self.get_data("/api/agents/folder/progress").await
    }

    /// Stop the change of `from` while its copy is being made or checked.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_folder_cancel(
        &self,
        from: &str,
    ) -> Result<Option<FolderCancelReply>, ApiError> {
        self.post_data("/api/agents/folder/cancel", &json!({ "from": from }))
            .await
    }

    /// Save an evaluation brief of one turn.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn eval_report(
        &self,
        turn: &EvalReportTurn,
    ) -> Result<Option<EvalReportResult>, ApiError> {
        self.post_data("/api/eval/report", turn).await
    }

    /// Save the cross-run evaluation rollup.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn eval_rollup(&self) -> Result<Option<EvalReportResult>, ApiError> {
        self.post_data("/api/eval/rollup", &json!({})).await
    }

    /// The saved agents.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_list(&self) -> Result<Vec<SpecFileSummary>, ApiError> {
        Ok(self
            .get_field("/api/agent", "specs")
            .await?
            .unwrap_or_default())
    }

    /// One saved agent.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_load(&self, id: &str) -> Result<Option<AgentSpec>, ApiError> {
        self.get_field(&format!("/api/agent?id={}", encode(id)), "spec")
            .await
    }

    /// Validate and save an agent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_save(&self, spec: &AgentSpec) -> Result<Option<AgentSaveReply>, ApiError> {
        self.post_data("/api/agent", &json!({ "spec": spec })).await
    }

    /// Delete an agent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_delete(&self, id: &str) -> Result<Option<DeleteReply>, ApiError> {
        self.post_data("/api/agent/delete", &json!({ "id": id }))
            .await
    }

    /// Compile and export an agent for `target`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_export(
        &self,
        spec: &AgentSpec,
        target: &str,
    ) -> Result<Option<AgentExportReply>, ApiError> {
        self.post_data(
            "/api/agent/export",
            &json!({ "spec": spec, "target": target }),
        )
        .await
    }

    /// Write a portable share of an agent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_share(&self, spec: &AgentSpec) -> Result<Option<AgentShareReply>, ApiError> {
        self.post_data("/api/agent/share", &json!({ "spec": spec }))
            .await
    }

    /// Import a portable agent or n8n workflow through the quarantine gate.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_import(&self, raw: &str) -> Result<Option<AgentImportReply>, ApiError> {
        self.post_data("/api/agent/import", &json!({ "raw": raw }))
            .await
    }

    /// Approve an imported agent after review.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_trust(&self, id: &str) -> Result<Option<AgentTrustReply>, ApiError> {
        self.post_data("/api/agent/trust", &json!({ "id": id }))
            .await
    }

    /// Export an agent as an n8n workflow.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_n8n_export(
        &self,
        spec: &AgentSpec,
    ) -> Result<Option<N8nExportReply>, ApiError> {
        self.post_data("/api/agent/n8n-export", &json!({ "spec": spec }))
            .await
    }

    /// Push an agent to a hosted n8n.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_n8n_push(&self, spec: &AgentSpec) -> Result<Option<N8nPushReply>, ApiError> {
        self.post_data("/api/agent/n8n-push", &json!({ "spec": spec }))
            .await
    }

    /// Run a built agent once. An empty `model` lets the engine pick.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_run(
        &self,
        spec: &AgentSpec,
        prompt: &str,
        model: &str,
    ) -> Result<Option<AgentRunReply>, ApiError> {
        self.post_data(
            "/api/agent/run",
            &json!({ "spec": spec, "prompt": prompt, "model": model }),
        )
        .await
    }

    /// Resolve a run parked at an approval checkpoint.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_run_approve(
        &self,
        run_id: &str,
        approval: Approval,
    ) -> Result<Option<AgentRunReply>, ApiError> {
        self.post_data(
            "/api/agent/run/approve",
            &json!({ "runId": run_id, "approve": approval == Approval::Approve }),
        )
        .await
    }

    /// The run traces of one agent (all agents when `spec_id` is empty).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_traces(&self, spec_id: &str) -> Result<Vec<TraceSummary>, ApiError> {
        Ok(self
            .get_field(
                &format!("/api/agent/traces?spec={}", encode(spec_id)),
                "traces",
            )
            .await?
            .unwrap_or_default())
    }

    /// One run trace.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_trace(&self, run_id: &str) -> Result<Option<AgentRunTrace>, ApiError> {
        self.get_field(&format!("/api/agent/trace?id={}", encode(run_id)), "trace")
            .await
    }

    /// Tools of the enabled MCP servers.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_mcp_tools(&self) -> Result<McpTools, ApiError> {
        Ok(self.get_data("/api/agent/tools").await?.unwrap_or_default())
    }

    /// An agent's saved revisions.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_history(&self, id: &str) -> Result<Vec<SpecRevisionSummary>, ApiError> {
        Ok(self
            .get_field(
                &format!("/api/agent/history?id={}", encode(id)),
                "revisions",
            )
            .await?
            .unwrap_or_default())
    }

    /// Save an old revision as the current spec.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_history_restore(
        &self,
        id: &str,
        ts: f64,
    ) -> Result<Option<AgentRestoreReply>, ApiError> {
        self.post_data("/api/agent/history/restore", &json!({ "id": id, "ts": ts }))
            .await
    }

    /// The starter templates.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn agent_templates(&self) -> Result<Vec<AgentTemplateInfo>, ApiError> {
        Ok(self
            .get_field("/api/agent/templates", "templates")
            .await?
            .unwrap_or_default())
    }

    /// Create an agent from a template, through the import gate.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agent_template_use(
        &self,
        file: &str,
    ) -> Result<Option<AgentImportReply>, ApiError> {
        self.post_data("/api/agent/template-use", &json!({ "file": file }))
            .await
    }

    /// The judgment setting.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn judgment(&self) -> Result<Option<JudgmentView>, ApiError> {
        self.get_data("/api/judgment").await
    }

    /// Choose the judge; the engine restarts omp when that changes the chain.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_judgment(&self, mode: JudgmentMode) -> Result<Option<JudgmentView>, ApiError> {
        self.post_data("/api/judgment", &json!({ "mode": mode }))
            .await
    }

    /// Forget every local judge failure.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn judgment_reset_bans(&self) -> Result<Option<JudgmentView>, ApiError> {
        self.post_data("/api/judgment/bans/reset", &json!({})).await
    }

    /// Past After-Action Reports of the workspace.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn past_reports(&self) -> Result<Option<Vec<PastReport>>, ApiError> {
        self.get_data("/api/goal/reports").await
    }

    /// One past report.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn past_report(&self, rel: &str) -> Result<Option<PastReportBody>, ApiError> {
        self.get_data(&format!("/api/goal/reports?rel={}", encode(rel)))
            .await
    }

    /// The remote agent connections.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn remote_agent_list(&self) -> Result<Option<Vec<RemoteAgentStatus>>, ApiError> {
        self.get_data("/api/agents").await
    }

    /// Add or change a remote agent connection.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn remote_agent_upsert(
        &self,
        entry: &RemoteAgentEntry,
    ) -> Result<Option<RemoteAgentStatus>, ApiError> {
        self.post_data("/api/agents", entry).await
    }

    /// Remove a remote agent connection. The engine sends no data.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn remote_agent_remove(&self, id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/agents/remove", &json!({ "id": id }))
            .await
    }

    /// Enable or disable a remote agent connection. The engine sends no data.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn remote_agent_toggle(
        &self,
        id: &str,
        switch: Switch,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/agents/toggle",
            &json!({ "id": id, "enabled": switch == Switch::On }),
        )
        .await
    }

    /// Run a goal loop and stream its events. `stop` ends the read; [`Client::cancel_goal`] stops the loop.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn run_goal(
        &self,
        opts: &GoalOpts,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        let body = serde_json::to_value(opts).map_err(ApiError::Decode)?;
        self.stream_ndjson("/api/goal", &body, on_event, stop, &StreamOptions::new())
            .await
    }

    /// Stopped loops that can be resumed.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn resumable_loops(&self) -> Result<Option<Vec<ResumableLoop>>, ApiError> {
        self.get_data("/api/goal/resumable").await
    }

    /// Cross-run statistics.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn loop_run_stats(&self) -> Result<Option<LoopRunStats>, ApiError> {
        self.get_data("/api/goal/stats").await
    }

    /// Branches and worktrees a loop can be scoped to.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn loop_scopes(&self) -> Result<Option<LoopScopes>, ApiError> {
        self.get_data("/api/goal/scopes").await
    }

    /// The Pre-Flight Audit of a goal.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn preflight_audit(
        &self,
        spec: &PreflightSpec,
    ) -> Result<Option<PreflightResult>, ApiError> {
        self.post_data("/api/goal/preflight", spec).await
    }

    /// The scheduled automations.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn automations(&self) -> Result<Option<Vec<Automation>>, ApiError> {
        self.get_data("/api/automations").await
    }

    /// Create a disarmed automation.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn automation_create(
        &self,
        spec: &AutomationSpec,
    ) -> Result<Option<Automation>, ApiError> {
        self.post_data("/api/automations", spec).await
    }

    /// Arm or disarm an automation.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn automation_enable(
        &self,
        id: &str,
        switch: Switch,
    ) -> Result<Option<Automation>, ApiError> {
        self.post_data(
            "/api/automations/enable",
            &json!({ "id": id, "enabled": switch == Switch::On }),
        )
        .await
    }

    /// Delete an automation. The engine answers `{ deleted: true }` even when `ok` is false.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn automation_delete(&self, id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/automations/delete", &json!({ "id": id }))
            .await
    }

    /// Run an automation now and stream its events.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn automation_run(
        &self,
        id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/automations/run",
            &json!({ "id": id }),
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// Stop the running goal loop.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn cancel_goal(&self) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/goal/cancel", &json!({})).await
    }

    /// omp's slash commands.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn commands(&self) -> Result<Vec<OmpCommand>, ApiError> {
        Ok(self.get_data("/api/commands").await?.unwrap_or_default())
    }

    /// The user's slash commands.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn user_commands(&self) -> Result<Vec<UserCommand>, ApiError> {
        Ok(self.get_data("/api/usercommand").await?.unwrap_or_default())
    }

    /// Validate, scan and save a slash command.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn user_command_create(
        &self,
        command: &UserCommand,
    ) -> Result<Option<UserCommandReply>, ApiError> {
        self.post_data("/api/usercommand", &json!({ "command": command }))
            .await
    }

    /// Delete a slash command.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn user_command_delete(&self, name: &str) -> Result<Option<DeleteReply>, ApiError> {
        self.post_data("/api/usercommand/delete", &json!({ "name": name }))
            .await
    }
}
