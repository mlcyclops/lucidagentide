// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/bridge.ts
//
// The single seam between the UI and the outside world. Dashboards, chat, and
// session config all go over the dev server's HTTP API - which is backed by a
// REAL `omp acp` session (desktop/acp_backend.ts), so prompts produce genuine
// model replies in both the browser build and Electron. The only thing that is
// native-only is window controls + crisp text zoom, exposed by the Electron
// preload as `window.lucid`; in a plain browser those fall back to CSS zoom.

import type { LeftOutView } from "./left_out.ts"; // P-GATE.2 (ADR-0853)
import { companion, frameAddress, type Companion } from "./companion.ts";
import type { ChatLink } from "../chat_link.ts";
import type { AgentSpec } from "../../harness/agent/spec.ts"; // P-AGENT.2b: Agent Builder spec type
import type { SpecFileSummary } from "../../harness/agent/file_store.ts"; // P-AGENT.2b: spec list summary
import type { UserCommand } from "../../harness/commands/spec.ts"; // P-CMD.1: user-authored slash commands
import type { AgentRunTrace, TraceSummary } from "../../harness/agent/trace.ts"; // P-AGENT.13: run traces
import { newStageId, STAGE_ATTEMPT_MS } from "./queue_model.ts"; // P-FLEET.STAGE1 (ADR-0609): idempotent, timed staging
import type { LaneReviewResult, ReviewNote } from "../lane_review_model.ts"; // P-DIFFNOTE.1 (ADR-0782): Review changes
import { isSystemStatus, type SystemStatusView } from "./system_guard.ts"; // P-SYSRES.1: resource guard view (types owned there - layering rule)
import { isCreatorResources, type CreatorResourcesView } from "./creator_monitor.ts"; // CREATOR-0 (ADR-0283): odometer view types live there
import { isCreatorStudio, type CreatorStudioView } from "./creator_studio.ts"; // CREATOR-0 (ADR-0282): Studio view types live there
import { isEditorAlignData, isEditorSession, type EditorAlignData, type EditorSession } from "./creator_editor.ts"; // CREATOR-2 (ADR-0286): editor session view type lives there
import { isPipelineRunView, type PipelineRunView } from "./creator_pipeline.ts"; // CREATOR-3 (ADR-0287): the render run view + its fail-closed shape gate
import { isMixerTracksPayload, isRenderMixReport, type MixerTracksPayload, type RenderMixResult } from "./creator_mixer.ts"; // CREATOR-5 (ADR-0289): mixer view types live there
import type { TimelineDoc } from "../../harness/creator/timeline.ts"; // CREATOR-2: the pure timeline document, edited in the renderer
// P-RECOVER.1 (ADR-0385): the recovery/incident view shapes + their fail-closed gates live in the pure supervisor module.
import {
  incidentList, isIncidentId, isIncidentView, probeFrom, recoveryStateFrom,
  type EngineProbe, type EngineRestartView, type IncidentOutcome, type IncidentView, type RecoveryRecoverView, type RecoveryResumeView, type RecoveryStateView,
} from "./recovery_supervisor.ts";
export type { EngineProbe, EngineRestartView, IncidentOutcome, IncidentView, RecoveryRecoverView, RecoveryResumeView, RecoveryStateView };
import type { MixGraph } from "../../harness/creator/mix.ts"; // CREATOR-5: the pure mix graph, edited in the renderer
// Creator free stack: the Video and CAD panes own their view types and shape gates (layering rule).
import { isOpenfilmJob, type AvatarEngine, type AvatarJobStatusView, type AvatarTemplatesView, type HyperframesFormat, type HyperframesQuality, type OpenfilmFormat, type OpenfilmJobView } from "./creator_video.ts";
import { isCadInspect, isCadModelResult, type CadInspectView, type CadModelResultView, type CadOutput } from "./creator_cad.ts";
import { isDriftCall, isDriftStatus, type DriftCallView, type DriftStatusView } from "./creator_drift_view.ts"; // CREATOR-DRIFT
// Design suite: the pane owns its wire types and gates; the document model is the pure engine's.
import {
  isDesignExportResult, isDesignOpsPull, isDesignStateAck, isVisionJobStatus,
  type DesignExportKind, type DesignExportResult, type DesignOpsPull, type DesignStateAck, type VisionJobStatus, type VisionOp,
} from "./design_api.ts";
import type { DesignDoc } from "../../harness/creator/design/types.ts";
import type { AgentManifest } from "../../harness/creator/design/agent_view.ts";
import type { CuiVerdictView } from "./creator_studio.ts";
// P-SECRET-INTAKE.1 (ADR-0476): the secret dialog's wire types and store-answer gate (pure, shared with the engine).
import { isSecretStoredView, type SecretCallResult, type SecretManagerAnswer, type SecretManagerOutcome, type SecretRequestView } from "../secret_intake_view.ts";

/** One Creator free-stack call: the payload on success, the server's own words on refusal, and the CUI
 *  verdict when the lockdown is what refused it. */
export interface CreatorCall<T> {
  ok: boolean; error?: string; data?: T; cui?: CuiVerdictView;
  /** The route wants the user's explicit approval first (CadQuery run); resend with `approved: true`. */
  needsApproval?: boolean;
}
/** POST /api/creator/avatar/render */
export interface CreatorAvatarRenderInput {
  endpointId: string; engine: AvatarEngine; templatePath: string; text: string; voice: string;
  tuning?: Record<string, number | string>;
  compose?: { title?: string; subtitle?: string; captionText?: string };
}

/** CREATOR-0 (ADR-0279): what `GET /api/build-info` returns. `creatorBuild` is the ONLY thing that may
 *  reveal a Creator surface - never a persisted setting, never a role. */
export interface BuildInfoView {
  flavor: "agent" | "creator";
  creatorBuild: boolean;
  appId: string;
  productName: string;
  displayName: string;
  version: string;
  defaultPort: number;
  port: number;
  authProtocol: string;
  dataRoot: string;
  /** P-CRASHDUMP.1: the real crash dump folder. Absent from an older engine. */
  crashDumpDir?: string;
  settingsFile: string;
  personalDir: string;
  vaultScope: string;
  features: { creatorMode: boolean; integrationRegistry: boolean; localMonitoring: boolean; cpuGpuOdometer: boolean; creatorLibrary: boolean };
  /** P-MODEL.6: the engine's `process.platform`. Absent from an older engine, which reads as unknown. */
  platform?: string;
  /** P-PORTGUARD.4 (ADR-0458): the busy port this launch moved off, and what held it. Absent or null when
   *  the instance runs on its own port. */
  portRolledFrom?: number | null;
  portRollHolder?: string;
  /** P-CAPS.1 (ADR-0829): the build capabilities (desktop/build_capabilities.ts names) this build carries.
   *  Absent (an older engine) or empty means none: an entry whose capability is not listed is hidden. */
  capabilities?: string[];
}

/** CREATOR-IMG (ADR-0291): one model a live probe found on the configured image server. */
export interface CreatorModelView { id: string; kind: string; node: string }
/** CREATOR-IMG: a stored image artifact with the provenance that produced it. */
export interface CreatorArtifactView {
  id: string; kind: string; file: string; mime: string; bytes: number; sha256: string;
  createdAt: number; width: number; height: number; source: string; prompt: string; model: string;
  sidecars: string[];
}
/** CREATOR-IMG: raw RGBA on the wire, straight out of a canvas `getImageData()`. */
export interface WireFrameView { width: number; height: number; rgbaB64: string }
/** CREATOR-IMG: a generation request - the prompt pair, the model, the size, and named input images. */
export interface CreatorGenerateInput {
  prompt: string; negative?: string; model?: string; width?: number; height?: number; seed?: number;
  inputs?: { role: string; dataUrl: string }[];
}

/** CREATOR-0: one library mutation. `add` imports a picked file; `remix`/`reprompt` do the same and record
 *  lineage from `id`; `update` edits title/prompt/tags/rating/review; `remove` drops the track. */
export interface CreatorLibraryOp {
  op: "add" | "update" | "remix" | "reprompt" | "remove";
  id?: string;
  sourcePath?: string;
  title?: string;
  origin?: string;
  prompt?: string;
  lyrics?: string;
  tags?: string[];
  rating?: number | null;
  review?: string;
}

/** P-AGENT.12: an MCP-discovered catalog entry (name is the omp runtime name: mcp__<server>_<tool>). */
export interface McpCatalogTool {
  name: string;
  desc: string;
  server: string;
}

/** P-AGENT.17: one revision snapshot of a saved agent (written on every save, pruned to the newest 20). */
export interface SpecRevisionSummary {
  updated_at: number;
  name: string;
  nodes: number;
  edges: number;
}

/** P-AGENT.17: one curated starter template (an in-repo .lucid-agent.json, digest-checked before listing). */
export interface AgentTemplateInfo {
  file: string;
  name: string;
  description: string;
  steps: number;
  tools: string[];
}
import type { LocalModelDef, LocalProviderDef } from "../local_providers.ts"; // P-LOCAL.3/.6: self-hosted/custom LLM providers
import type { ModelEndpointListing, ModelEndpointReview } from "../model_endpoints.ts"; // the Private AI Platform's LLM handoff mailbox
import type { ResultWindow, ResultWindowSetting } from "../result_window.ts"; // P-CTX.2b (ADR-0579): pure, types only
import type { PerCallModelSetting, PerCallModelView } from "../per_call_model.ts"; // P-MODEL.11 (ADR-0602): types only
/** P-CTX.2b (ADR-0579): the stored tool-result window choice and what it resolves to for the chat model. */
export interface ResultWindowView { setting: ResultWindowSetting; model: string; contextTokens: number | null; window: ResultWindow | null }
import type { AskExtrasView, AskReplyView, AskTurnView } from "./ask_lucid_panel.ts"; // P-ASKLUCID.1 (ADR-0581): types only
import { pathFileName, type ImageModelsView } from "./ask_image_card.ts"; // P-ASKLUCID.9 (ADR-0600): pure
import type { BuddyReply, BuddySurface } from "../agent_buddy_service.ts";
import type { TalkReply, TalkRequest } from "../agent_talk_service.ts"; // P-WORLDS.TALK1 (ADR-0708)
import type { KgDraft, KgwCommitView, KgwReply, KgwTargets } from "../kgw_draft.ts"; // KG4 (ADR-0710): types only
import type { FolderChangeRequest, FolderChangeView, FolderProgress } from "../agent_folder.ts"; // P-AGENT.FOLDER1 (ADR-0806): types only
/** The engine's answer to a folder change: the result plus what of LUCID's state followed (Main, jobs, chats). */
export type AgentFolderView = FolderChangeView;
import type { KgwAsset, KgwAssetKind } from "../kgw_assets.ts"; // KG5/KG7: types only
// KG11 (ADR-0716): the groom wire shapes, defined once in the engine module and re-exported here (imported, never
// mirrored, so they cannot drift).
import type { KgwGroomCommitView, KgwGroomProposals, KgwGroomStart, KgwGroomStatusView } from "../kgw_groom.ts";
export type { KgwGroomCommitView, KgwGroomDepth, KgwGroomFact, KgwGroomLink, KgwGroomPage, KgwGroomProposals, KgwGroomSource, KgwGroomStart, KgwGroomStatusView } from "../kgw_groom.ts";
import type { SystemLevel } from "../system_profile.ts"; // KG5: types only
/** KG5: GET /api/kgw/system, the /api/system verdict without the process list. */
export interface KgwSystemView { level: SystemLevel; cpuBusyPct: number | null; memFreeMB: number }
/** P-ASKLUCID.9 (ADR-0600): POST /api/image/edit's answer. `path` is the saved file under ~/.omp/ask-lucid/images. */
export type ImageEditView = { ok: true; path: string; mimeType: string; model: string; provider: string } | { ok: false; error: string };
import type { NativePickResult } from "../native_dialog.ts"; // P-FS.2 (ADR-0265): backend-opened OS folder dialog
import type { AuthView, RenewReply, TokenRecord } from "../market_token.ts"; // P-MARKET.AUTH2 (ADR-0684): types only
import type { DeviceStatus } from "../kg_device_unlock.ts"; // P-KGBIO.1 (ADR-0454): Windows Hello / Touch ID unlock
import type { RestoredTurn } from "../session_steps.ts"; // P-RESUME.1 (ADR-0171): restored agent activity
import type { SessionLive } from "../session_owner.ts"; // P-SWITCH.2 (ADR-0404): where a listed session is live
export type { RestoredTurn };
import type { ProcessView } from "../process_view.ts"; // P-INTERJECT.1: the unified Processes list rows (canonical shape - imported, never mirrored, so it cannot drift)
export type { ProcessView };
import type { InterjectRefusal } from "../interject_store.ts"; // ADR-0414: the engine's refusal codes (imported, never mirrored)
/** ADR-0414: what POST /api/interject answered. "unreachable" is the renderer's own code: no answer at all. */
export type InterjectResult = { ok: true; pending: number } | { ok: false; code: InterjectRefusal | "unreachable"; reason: string };
import type { SkillRoot } from "../skills_gov.ts"; // P-SKILL.4 (ADR-0097): skill source roots
import type { TrustLabel } from "../../harness/contracts.ts"; // invariant #7: closed-set trust labels

export interface BlockRecord { id: string; tool: string; severity: string; findings: string; reason: string; at: string; status: "quarantined" | "approved" | "dismissed"; reviewer?: string }

/** P-AGENT.4-live/.11a: a built-agent run reply. `paused` = halted at an approval checkpoint (ENFORCED by
 *  the SegmentedRun machine server-side); resume with agentRunApprove. */
export interface AgentRunReply {
  output: string;
  error: string;
  blocked: boolean;
  reason: string;
  paused?: { runId: string; nodeId: string; label: string; outputSoFar: string } | null;
  runId?: string; // P-AGENT.13: the run's stable trace id
}
export interface SecuritySnapshot {
  findings: any[]; unicode: any[]; approvals: any[]; quarantine: any[];
  promotion: any[]; exports: any[]; runs: any[];
  // P-SECACK.1 (ADR-0170): GUI-owned review-acks - which DB-backed rows a human already reviewed
  // (releases NOTHING; view-state only) + the findings-seen watermark.
  acks?: { artifacts: Record<string, { at: string; reviewer?: string }>; findingsSeen?: number | null };
  // GUI-owned LIVE gate blocks (ADR-0019 C) - present even when the DuckDB views are empty.
  live?: { quarantined: BlockRecord[]; approved: BlockRecord[]; dismissed: BlockRecord[]; total: number };
  // P-SANDBOX.5 (ADR-0169): the live runtime-sandbox posture + refused subprocess reach-outs. Mirrors
  // desktop/sandbox_status.ts (SandboxStatus) - the client-side shape, kept in sync by hand like the rest
  // of this snapshot. Absent until the first omp spawn resolves a state.
  sandbox?: SandboxStatusView;
}
export interface SandboxStateView {
  backend: "bwrap" | "seatbelt" | "appcontainer" | "mxc" | "noop" | null;
  /** P-MXC.1 (ADR-0441): MXC's isolation tier when backend is `mxc`. */
  tier?: "base-container" | "appcontainer-bfs" | "appcontainer-dacl";
  isolated: boolean; disclosed: boolean; platform: string;
  execBlocked: string | null; proxied: boolean; at: string;
  /** P-SANDBOX.WIN1 (ADR-0658): why Windows exec fell back to the passthrough, headline first. */
  fallback?: { kind: string; detail: string }[];
}
export interface SandboxBlockView { host: string; channel: string; type: string; reason: string; at: string }
// P-SANDBOX.8: one user-approved standing directory grant (AppContainer ACE), listed with Revoke.
// ADR-0827: `unconfirmed` rows came from the old list in ~/.omp; listed and revocable, never launched.
export interface SandboxGrantView { path: string; mode: "rx" | "rw"; grantedAt: string; reason: string; unconfirmed?: boolean }
// P-SANDBOX.12 (ADR-0390): what the panel's sandbox switch may offer (see desktop/sandbox_control.ts).
export interface SandboxControlView {
  available: boolean; userOff: boolean; policyLocked: boolean; registered: boolean; foldersLocked?: boolean;
  /** P-MXC.1 (ADR-0441): the MXC executor on this host and the elevated steps it still needs. */
  mxc?: { staged: boolean; tier?: string; prepNeeded: string[]; loopbackNeeded: boolean; source?: string; reason?: string; bootTask?: boolean };
}
// P-SANDBOX.13 (ADR-0391): a folder LUCID itself grants the contained agent (listed read-only in the panel).
export interface RuntimeFolderView { path: string; mode: "rx" | "rw"; why: string }
export interface SandboxStatusView { state: SandboxStateView | null; egressBlocks: SandboxBlockView[]; grants?: SandboxGrantView[]; control?: SandboxControlView; runtimeFolders?: RuntimeFolderView[] }
export interface MemorySnapshot {
  session: null | {
    path: string; model: string; turns: number; window: number;
    current: number; peak: number; prompts: number[];
    cache: { read: number; write: number; fresh: number; hit: number }; cost: number; started: string;
  };
  compaction: Record<string, string> | null;
  budgets: { label: string; used: number; status: string; resetsAt: number | null }[] | null;
  harness: null | {
    counts: { working: number; archive: number; entities: number; facts: number };
    layers: { layer: string; rows: string; detail: string }[];
    facts: { entity: string; statement: string; trust_label: string }[];
    gate: { promoted: number; blocked: number };
  };
  aiLoc: AiLocSummary | null; // P-LOC.2 (ADR-0031): AI-authored lines per model/repo/identity
}

import type { AiLocSummary } from "../../tools/memory_data.ts";

// P10.3: a live rate-limit reading probed from an API-key provider's response headers.
export interface ProbedLimit { provider: string; label: string; used: number; remaining: number; limit: number; resetsAt: number | null }

// P-MCP.1 (ADR-0020): a configured MCP server's masked status (token never crosses the wire).
export interface McpServerStatus { id: string; name: string; transport: "http" | "sse"; url: string; enabled: boolean; hasToken: boolean; tokenLast4?: string }
// P-AGENTFW.2 (ADR-0149): a configured remote ACP agent connection (command/args, never a secret).
export interface RemoteAgentStatus { id: string; name: string; kind: string; command: string; args: string[]; remoteUrl?: string; permissionPolicy: "deny" | "allow"; enabled: boolean }

// ADR-0009 Phase D: read-only developer Logs view (gated on Developer mode).
export interface TurnView { id: string; sessionId: string; seq: number; role: string; sanitized: string; rawSha256: string; trust: string; at: string }
export interface DevView {
  enabled: boolean;
  snapshot: { telemetry: any[]; runs: any[]; exports: any[] } | null;
  blocks: { quarantined: BlockRecord[]; approved: BlockRecord[]; total: number };
  // ADR-0009 Phase B (issue #12): captured prompt/response transcripts (sanitized; raw by sha).
  turns: TurnView[];
  // P-ASKSAGE.1 (ADR-0059): recent AskSage tool-loop call diagnostics (developer mode only).
  asksage?: Array<Record<string, unknown>>;
  // P-GATE-DIAG.1 (ADR-0066/0062): recent exec/egress gate-decision diagnostics (developer mode only) —
  // shows WHY a tool was auto-denied vs prompted (askActive / listener / goalActive / autoRunning).
  gate?: Array<Record<string, unknown>>;
  // P-ENT.2 (ADR-0069): the unified security-event stream (OCSF-ready) + per-sink delivery status.
  audit?: {
    events: { id: string; ts: string; category: string; type: string; severity: string; decision: string; tool?: string; reason?: string; tier?: string; host: string }[];
    sinks: { name: string; type: string; delivered: number; failed: number; lastError?: string }[];
  };
  // P-NETDIAG.1: live loopback / OAuth-callback watcher (developer mode only). Mirrors NetDiagView in
  // desktop/netdiag.ts - the renderer keeps its own copy of the shape (same pattern as DevView itself).
  netdiag?: NetDiagView | null;
}
export interface NetSocketView { proto: string; local: string; foreign: string; state: string; pid: string; proc: string; port: number; loopback: boolean; }
export interface NetEventView { at: number; kind: "listener" | "open" | "close" | "probe"; text: string; port?: number; proc?: string; candidate?: boolean; }
export interface NetDiagView {
  watching: boolean; platform: string; supported: boolean;
  ports: number[]; probes: { port: number; state: "open" | "closed" | "timeout" }[];
  listeners: NetSocketView[]; connections: NetSocketView[];
  dns: string[]; events: NetEventView[]; startedAt: number | null;
}
// P10.2 cross-model usage & cost ledger
export interface ModelUsage {
  model: string; provider: string; source: "subscription" | "local";
  sessions: number; turns: number;
  tokens: { input: number; output: number; cacheRead: number; cacheWrite: number; total: number };
  cost: { input: number; output: number; cacheRead: number; cacheWrite: number; total: number };
  savings: number; cacheHitRate: number;
}
export interface UsageLedger {
  models: ModelUsage[];
  totals: { sessions: number; turns: number; tokens: number; cost: number; savings: number; cacheHitRate: number };
  bySource: { subscription: { cost: number; tokens: number }; local: { cost: number; tokens: number } };
  files: number; truncated: boolean; generatedAt: string;
}
// ADR-0030 P-CODE.1: git workspace diffstat this month (repo activity, not AI authorship).
export interface CodeActivity {
  workspaces: { name: string; path: string; added: number; deleted: number; files: number; spend: number }[];
  totals: { added: number; deleted: number; files: number };
  month: string; daysInMonth: number;
  /** P-PERF.IDLE1: when git last counted (ISO); null before the first count. */
  countedAt: string | null;
}
export interface ConfigOption {
  id: string; name: string; category: string; type: string;
  currentValue: string; options: { value: string; name: string }[];
}

// P-FLEET.L1: the fleet grid's view shapes (renderer mirrors of desktop/fleet_lanes.ts - kept in parity
// at this one boundary, like ChatEvent).
import type { ProgressView } from "../turn_progress.ts"; // P-PROGRESS.1 (DOM-free, types only)
import type { SeedRecord, SeedTool } from "./fleet_dock_model.ts"; // P-FLEET.DOCK1: a lane transcript record (types only, owned there)
import type { NetView } from "./net_status.ts"; // P-NETSTAT.1 (ADR-0423): the network indicator's view (owned there)
import type { UsageMeterView } from "../usage_meter.ts"; // P-USAGE.1 (ADR-0790): the usage meter's view (owned there)
import type { ExternalWakeView, JobsData, JobTargetView, JobView } from "./jobs_view.ts"; // P-SCHED.1 (ADR-0443): scheduled lane jobs (owned there)
export type { NetView };
import type { WaitView } from "../write_claims.ts"; // P-WAIT.1 (types only)
import type { AosControl, AosSnapshot } from "../aos.ts"; // P-AOS.1 (ADR-0452): the fleet goal (types only, owned there)
import type { RecallView, RemoteActionView, RemoteApprovalsView, RemoteHubView, RemoteStatusView } from "./remote_spokes_model.ts"; // P-IDE-SPOKES.1 (ADR-0506): owned there
export type { AosControl, AosSnapshot };
/** P-AOS.1: a fleet-goal change: the new snapshot, or the engine's refusal in words. */
export type FleetGoalReply = { ok: true; data: AosSnapshot } | { ok: false; error: string };
// P-FLEET-BOARDS.1 (ADR-0601): the engine's boards (types only, owned by desktop/fleet_boards.ts).
import type { Board as BoardView, BoardLayout, Boards as BoardsView } from "../fleet_boards.ts";
export type { BoardLayout, BoardView, BoardsView };
export type { ProgressView, WaitView };
export type LaneStatus = "starting" | "working" | "needs-approval" | "awaiting-input" | "done" | "error" | "stopped";
/** Approval scope: "once" answers only the pending ask; "session" also allows every same-kind ask for
 *  the rest of the lane's session (mirrors desktop/fleet_lanes.ts). */
export type ApprovalScope = "once" | "session";
/** A lane's open request; `id` names it in the answer (mirrors desktop/fleet_lanes.ts). */
export interface PendingApproval { id: string; summary: string; kind: string }
/** `changed`: the answer named another request than the open one, `pendingApproval`; nothing was answered. */
export interface LaneAnswerView { ok: boolean; changed?: true; pendingApproval?: PendingApproval }
export interface LaneView {
  id: string; name: string; cwd: string; model: string; status: LaneStatus;
  createdAt: number; lastActivityAt: number; turns: number;
  /** P-HOLDER.2 (ADR-0574): a held lane runs from this version's runtime copy, an earlier version's, or the install
   *  folder; absent for a lane that is the engine's own child. */
  heldRuntime?: "current" | "previous" | "install";
  /** P-FLEET.L4: Retry is offered only when a last prompt exists; respawns counts in-place revivals. */
  canRetry: boolean; respawns: number;
  /** P-FLEET.L5: the omp session id behind this lane - the key into its on-disk history. */
  sessionId: string | null;
  /** P-SWITCH.3 (ADR-0410): the master session this spoke was born under, kept for life. The orbit shows
   *  a spoke under its own hub only; null (no master session at spawn) rides whichever hub is current. */
  hubSessionId: string | null;
  pendingApproval?: PendingApproval;
  /** Full auto-mode: every ask is approved automatically (the security gate still scans every call). */
  autoApprove: boolean;
  /** Ask kinds the user allowed for the rest of this lane's session ("allow for session"). */
  sessionAllow: string[];
  /** P-FLEET.L3: staged-prompt previews (clamped text + image count), drained FIFO when idle. */
  queued: { text: string; images: number; files?: number }[]; // files: P-ATTACH.1 staged file count
  /** P-FLEET.L8: the MAIN composer is attached to this lane right now (exactly one lane can be). */
  promoted: boolean;
  /** P-HEALTH.1: tool calls awaiting a result - the reason a long-silent lane is `quiet` and not probed. */
  openCalls: number;
  /** P-HEALTH.1: the harness's last self-action on this lane, so the card can show it was handled. */
  lastHealth?: { action: "probe" | "recover"; reason: string; at: number };
  /** P-FLEET.L19: the lane's last MEASURED context fill, window and cost; absent until omp reports once. */
  usage?: { used: number; size: number; cost: number };
  /** P-PROGRESS.1: live progress (elapsed, last signal, open steps, liveness, estimate) while a turn runs
   *  or the child is dead; absent when idle. */
  progress?: ProgressView;
  /** P-WAIT.1: one of this lane's writes waits for a file another worker's running turn is editing. */
  waiting?: WaitView;
  /** P-REPO.1 (ADR-0406): the repo this lane works on and where its commits go; absent until probed. */
  repo?: RepoContext;
}
// P-REPO.1 (ADR-0406): repo identity + the spoke picker's lists. Shapes owned by the engine modules.
import type { RepoContext, RepoView } from "../repo_identity.ts";
import type { GithubRepoList, LocalRepoChoice, RemoteRepoChoice } from "../repo_probe.ts";
export type { GithubRepoList, LocalRepoChoice, RemoteRepoChoice, RepoContext, RepoView };
// P-FLEET.L5 (ADR-0274): the reviewable timeline - one row per session on this machine, every workspace,
// lanes labeled through the durable lane-session ledger.
export type TimelineKind = "chat" | "lane" | "ingest";
export interface TimelineEntry {
  sessionId: string; kind: TimelineKind; title: string; cwd: string; wsName: string;
  model: string; turns: number; updatedAt: number;
  laneId?: string; laneName?: string; laneEvents?: number;
  /** Present only when true: a throwaway from the repo's own echo/demo self-test scripts. */
  selfTest?: true;
}
/** `total` = pageable rows; `selfTest` = how many throwaways the engine held back (or marked). */
export interface TimelinePage { entries: TimelineEntry[]; total: number; selfTest: number }
/** P-FLEET.L3: a pasted image on a lane prompt - the P-VISION.1 shape the master chat uses. */
export interface LaneImage { data: string; mimeType: string }
/** P-QUEUE-IMG.1: a staged lane prompt read back whole. P-ATTACH.1 (ADR-0598): with its staged file ids. */
export interface StagedLanePromptView { text: string; images: LaneImage[]; attachments?: string[] }
import type { AttachPolicyView, StageResult } from "../attach_kinds.ts"; // P-ATTACH.1 (ADR-0598): types only
import type { AttachDescribeResult } from "./attach_ui.ts"; // P-ATTACH.1 (ADR-0598): types only
import type { McpCatalogEntry } from "./mcp_catalog.ts"; // P-SETUX.1 (ADR-0616): types only
import type { InstalledWorld } from "./viz_world_api.ts"; // P-WORLDS.1 (ADR-0648): the frozen world contract, types only
/** P-FLEET.L3 (mirrors P-CHAT.1): a write's content, an edit's before/after pair, or a hashline patch. */
export interface LaneToolCode { path: string; content?: string; oldText?: string; newText?: string; patch?: string }
export type LaneEvent =
  | { type: "token" | "thinking"; text: string }
  /** P-FLEET.L7: `input` is the bounded, code-stripped rawInput - the command a code-less tool ran.
   *  P-PROGRESS.1: `id`/`status`/`elapsedMs` let a tool_call_update settle the step its tool_call opened
   *  (one row per call, marked done or failed with its duration); `intent` is the agent's own `i` phrase. */
  | { type: "tool"; id?: string; name: string; detail: string; code?: LaneToolCode; input?: string; intent?: string; status?: "open" | "done" | "failed"; elapsedMs?: number }
  /** P-VIZ.4 (ADR-0625): the lane's `task` call delegated to subagents (mirrors the chat `subagent` event).
   *  The call's own `tool` event rides beside it, so the grid card ignores this one. */
  | { type: "subagent"; id: string; agent: string; title: string; assignments: string[]; names?: string[] }
  /** P-PROGRESS.1: the lane's progress view, every few seconds while its turn runs. */
  | { type: "progress"; progress: ProgressView }
  /** P-WAIT.1: a write in the lane's turn waits for a file another worker is editing. */
  | { type: "waiting"; wait: WaitView }
  | { type: "permission"; id: string; summary: string; kind: string }
  | { type: "auto-approved"; summary: string; mode: "auto" | "session" }
  /** P-FLEET.L7: this lane's OWN measured context fill, window, and cost. */
  | { type: "usage"; used: number; size: number; cost: number }
  /** P-HEALTH.1: the harness probed or recovered this lane by itself. */
  | { type: "permission-resolved"; id: string } // only beside the Rust app (LUCID_COMPANION): answered, in whichever window
  | { type: "health"; action: "probe" | "recover"; reason: string; /** P-HEALTH.3: the run did not continue on its own, so the user has to act. Only then does the chat keep a note. */ needsUser?: boolean }
  | { type: "status"; status: LaneStatus }
  | { type: "done" }
  | { type: "error"; message: string }
  /** P-FLEET.STAGE1 (ADR-0609): a prompt sent with a stage id found the lane busy and was staged instead. */
  | { type: "staged"; queued: number }
  /** P-FLEET.L8: only on /api/fleet/watch - the lane's bounded history, so a composer attaching mid-turn
   *  renders the conversation instead of an empty pane. Never emitted on a prompt stream. */
  | { type: "watch-seed"; turns: SeedRecord[] };
export interface FleetStatusView {
  lanes: LaneView[];
  /** P-FLEET.L2: sustained-pressure evidence. No lane cap - the fleet is unlimited; only CPU or memory
   *  held at/above `pressurePct` for `sustainMs` refuses a new lane. `*HotMs` = unbroken ms above the
   *  line right now (0 = clear, or still just a burst). */
  resources: {
    cpuPct: number | null;
    memPct: number | null;
    pressurePct: number;
    sustainMs: number;
    cpuHotMs: number;
    memHotMs: number;
  };
  masterModel: string;
  /** P-SWITCH.3 (ADR-0410): the master session that is the hub right now; null before the first session. */
  hub: string | null;
  /** P-PERSIST.1 (ADR-0796): present (true) while the engine is still bringing back its previous run's lanes, so a lane
   *  missing from `lanes` may still come back. */
  restoring?: boolean;
}
// P-ACCT.1 (ADR-0375): the account list per provider. AccountView is single-sourced from the pure
// policy module (never a secret in it - keys are last4-masked server-side).
import type { AccountView, SwitchOffer } from "../account_policy.ts";
export type { AccountView, SwitchOffer } from "../account_policy.ts";
export type AccountsSnapshot = Record<string, AccountView[]>;
/** P-JEV.1 (ADR-0374): mirrors judgment_policy.ResolvedJudgmentProvider. `stored` is the user's choice;
 *  `effective` is what omp is told (lockdown pins "llm"); `clamped` says they differ because of the lock. */
export interface JudgmentView {
  stored: "none" | "auto" | "typesafe" | "llm";
  effective: "none" | "auto" | "typesafe" | "llm";
  clamped: boolean;
  locked: boolean;
  /** P-JEV.2 (ADR-0377): can Jev answer a judgment in the running child (effective mode + a saved key).
   *  Gates the per-turn "Jev not consulted" note. */
  configured: boolean;
  /** P-JEV.5 (ADR-0416): the judge candidates omp is told at the next spawn, in order (`provider/model`).
   *  Empty = no judge model (omp still asks the session's own chat model for the effort pick under
   *  Thinking: Auto). */
  chain: string[];
  /** P-JEV.5: local models no longer asked after failing more than once, until reset. */
  bans: { label: string; failures: number; lastError: string; lastAt: number }[];
}
// P-VOICE.1 (ADR-0115): voice config + the voice lists behind the pickers.
export interface VoiceSettingsView {
  sttProvider: "elevenlabs" | "whisper" | "whistle";
  sttUrl: string;
  /** P-VOICE.6: base URL of the self-hosted dots.tts service (SSH forward / proxy of the DGX's :8084). */
  dotsTtsUrl?: string;
  /** P-VOICE.6: speak a short model-written digest instead of the verbatim reply (slow-engine mode). */
  ttsDigest?: boolean;
  ttsProvider: "elevenlabs" | "openai-tts" | "local-tts" | "dots-tts";
  /** The voice chosen for `ttsProvider` — the store remembers one per engine (P-VOICE.2, ADR-0247). */
  ttsVoice: string;
  ttsVoiceFavorites: string[];
  /** P-VOICE.2 (ADR-0247): read every assistant reply aloud as it streams. Opt-in; off by default. */
  ttsAutoSpeak: boolean;
  /** P-VOICE.3: hands-free turn-taking - the reply ends, the mic opens, a silence sends. Needs ttsAutoSpeak. */
  ttsConversation: boolean;
  /** P-VOICE.8 (ADR-0400): the user set these flags themselves; the LUCID Agent stage never turns them on.
   *  Sent as true with every user click on a read-aloud control; the engine never clears it. */
  ttsReadAloudChosen?: boolean;
}
// P-VOICE.2 (ADR-0247): what /api/voices returns for ONE engine — the list plus the picker's context.
export interface VoiceListView {
  provider: "elevenlabs" | "openai-tts" | "local-tts";
  /** Every engine with LIVE readiness \u2014 `ready:false` carries the specific reason it cannot speak. */
  engines: TtsEngineView[];
  voices: ElevenVoiceView[];
  favorites: string[];
  selected: string;
  autoSpeak: boolean;
  conversation: boolean;
  note?: string;
}
/** P-VOICE.7: one imported portable endpoint (the lucid-voice-endpoint contract, post-validation). */
export interface VoiceEndpointView {
  id: string; label: string; url: string; model?: string;
  transport?: { kind: string; command?: string; note?: string };
  exportedAt?: number; source?: string;
}
export interface VoiceEndpointListView {
  endpoints: VoiceEndpointView[];
  active: string;
  handoffDir: string;
  imported: number;
  rejects: { file: string; reason: string }[];
}

export interface TtsEngineView {
  id: "elevenlabs" | "openai-tts" | "local-tts" | "dots-tts";
  label: string;
  blurb: string;
  cloud: boolean;
  keyEnv: string | null;
  liveList: boolean;
  ready: boolean;
  /** Empty when ready; otherwise what the user has to do about it. */
  reason: string;
}
// P-STT.2b: managed on-device Whisper status for the no-code Voice card.
// P-STT.6 (ADR-0267): `offered` = installable through the picker (tiny/base/small; medium/large are
// remove-only), `reason` explains a grayed-out (non-runnable) tier, `diskMB` = real installed size.
export interface WhisperTierView {
  tier: string; label: string; runnable: boolean; installed: boolean;
  offered: boolean; reason: string; approxMB: number; diskMB: number | null;
}
export interface WhisperStatusView {
  capable: boolean; recommended: string | null; summary: string;
  /** The tier used when nothing is picked (tiny); the picker preselects it when no server runs. */
  defaultTier?: string | null;
  binAvailable: boolean; binHint: string;
  running: boolean; port: number; activeTier: string | null; serveUrl: string | null;
  tiers: WhisperTierView[];
  install: { active: boolean; tier: string | null; fraction: number; phase: "idle" | "downloading" | "starting" | "done" | "error"; reason?: string };
}
export interface WhisperActionView { ok: boolean; tier?: string; reason?: string }
// The omp Chrome browser relay host (desktop/browser_relay_host.ts RelayHostStatus / RelayInstallResult, mirrored:
// that module spawns processes, so the DOM-typed renderer does not import it).
export interface BrowserRelayStatusView {
  supported: boolean; platform: string; hostName: string;
  registered: boolean; manifestPath: string | null;
  /** The argv the host launcher runs before `browser-relay native-host`, and whether it is LUCID's gated launcher. */
  launcherTarget: string[] | null; launcherGated: boolean | null;
  allowedExtensionIds: string[];
  extensionDir: string; extensionId: string; extensionIdAllowed: boolean; extensionInstalled: boolean;
  /** Live relay endpoints (`http://127.0.0.1:<OS-assigned port>`). */
  endpoints: string[];
  policy: { mode: "off" | "user" | "auto"; extensionDir: string | null; managed: boolean };
  state: "unsupported" | "unregistered" | "needs-repair" | "ready";
  problems: string[];
}
export interface BrowserRelayInstallView {
  ok: boolean; how: "omp" | "host-only" | null; message: string; detail?: string;
  extensionDir: string; extensionId: string; status: BrowserRelayStatusView;
}
export interface ElevenVoiceView { voiceId: string; name: string; category?: string; description?: string; labels?: Record<string, string> }
// P-REPORT.1 (ADR-0116): a unified Reports-list row - a loop AAR or a saved Engineering Update brief.
export interface ReportEntry { kind: "aar" | "brief"; id: string; title: string; outcome: string; role: string; updatedAt: number; rel: string }
// P-REPORT.9 (ADR-0162): a candidate repo for cross-repo aggregation, and the per-repo selection sent back.
export interface ReportRepo { path: string; name: string; isGit: boolean; remoteUrl: string; host: string; isGitHub: boolean; lastActive: number }
export interface ReportRepoSelection { path: string; fetch?: boolean; prs?: boolean }
// P-CHAT.C (ADR-0190): a settled chat turn's OBSERVED telemetry, POSTed to /api/eval/report to build a
// Model-Evaluation brief (server maps it to evals.ts's RunRecord). All fields are what the renderer saw.
export interface EvalReportTurn {
  runId: string; model: string;
  ctxTokens: number; outputTokens: number; totalTokens: number; costUsd: number;
  // P-EVAL.4 (ADR-0318): per-tool detail the report groups by. `name` is the REAL tool name when the
  // tool_meta extension reported one (omp's ACP update cannot carry it), otherwise it degrades to the
  // coarse ACP class. `kind` is ALWAYS that coarse class, so the server can group by name and fall back
  // to kind without guessing which one it received. `ok` is present only when genuinely observed: absent
  // means "not known", never "passed", because the report renders measured vs unmeasured from exactly
  // this distinction.
  tools: { name: string; path?: string; add?: number; del?: number; kind?: string; detail?: string; ok?: boolean }[];
  failures?: { tool: string; reason: string; cmd?: string }[];
  subagents?: number; when?: string;
}
export interface EvalReportResult { kind: string; id: string; rel: string | null; title: string }
export interface ModeOption { id: string; name: string; description?: string }
/** `fullAuto` (P-AUTO.FULL2): may it be chosen here, was its risk accepted before, and do prompts from an edit link follow it. */
export interface ModeState { available: ModeOption[]; current: string; ui?: UiModeId; permissionMode?: "auto" | "ask"; fullAuto?: FullAutoState }
export interface FullAutoState { allowed: boolean; accepted: boolean; guests: boolean }
export type UiModeId = "agent" | "auto" | "creator" | "ask" | "plan";
export interface OmpCommand { name: string; description?: string; hint?: string }
export interface SessionInfo { id: string; title: string; model: string; updatedAt: number; turns: number; kind?: "chat" | "kg-ingest"; live?: SessionLive; spoke?: string; archived?: true; imported?: true; damaged?: true; unreadable?: true }
/** P-SESSXFER.1 (ADR-0682): mirrors desktop/session_transfer.ts and session_transfer_routes.ts. */
export interface HistoryTransferInfo { project: string; sessions: number; lanes: { id: string; name: string; sessions: number }[] }
export type HistoryExportScope = { kind: "project" } | { kind: "lane"; laneId: string } | { kind: "sessions"; ids: string[] };
export interface HistoryExportView {
  ok: boolean; error?: string; stage: string; file?: string; filename?: string; payloadSha256?: string; exported: number; blocked: number;
  report: { id: string; title: string; status: "exported" | "blocked" | "skipped" | "left_out"; reason?: string }[];
}
export interface HistoryImportView {
  ok: boolean; error?: string; stage: string; imported: string[]; skipped: string[]; conflicts: string[];
  blocked: { id: string; reason: string }[]; failed: { id: string; reason: string }[]; project?: string; marking?: string; createdAt?: string;
}
// P-KG-INGEST.1b (ADR-0076): chats, with throwaway extraction sessions split into a collapsible group.
// P-SESS-SEARCH.1 (ADR-0515): `hiddenSpokes` = spoke sessions held back while the Spokes toggle is off.
// P-SESS-ARCHIVE.1 (ADR-0517): `archived` = this workspace's archived chats (the Archived group's count).
export interface SessionList { sessions: SessionInfo[]; ingest: SessionInfo[]; hiddenSpokes?: number; archived?: number }
/** P-SESS-ARCHIVE.1 (ADR-0517): mirrors desktop/sessions.ts ArchivePolicy / ArchiveRun. */
export interface ArchivePolicyView { auto: boolean; days: number; spokeDays: number }
export interface ArchiveRunView { candidates: number; archived: number; skipped: number; at: number }
export interface ArchivePolicyState { policy: ArchivePolicyView; wouldArchive: number; lastRun: ArchiveRunView | null }
/** P-SESS-SEARCH.1: a sidebar search across every session of the workspace (mirrors desktop/sessions.ts). */
export interface SessionSearch { hits: (SessionInfo & { snippet?: string })[]; total: number; hiddenSpokes: number }
// P-SKILL.1 (ADR-0045): per-file result of a gated skill import (mirrors desktop/skills_import.ts).
export interface SkillImportResult { ok: boolean; name: string; written?: boolean; path?: string; blocked?: boolean; reason?: string; trustLabel?: string; findings?: number }

// P-SKILL.4 (ADR-0097): the directory row for a DISCOVERED skill + the per-action results (mirror
// desktop/skills_data.ts; the renderer composes the bundled corpus into the same SkillView shape).
export interface SkillScanView { trust: TrustLabel; findings: number; at: string }
export interface SkillView { name: string; description: string; source: string; root: SkillRoot; trust: TrustLabel; invocation: string; removable: boolean; scanned?: SkillScanView | null }
export interface SkillResourceView { dir: string; files: string[] }
export interface SkillInspectView { ok: boolean; name: string; root?: SkillRoot; trust?: TrustLabel; body?: string; resources?: SkillResourceView[]; provenance?: string; reason?: string }
export interface SkillRescanView { ok: boolean; name: string; found: boolean; trust?: TrustLabel; findings?: number; blocked?: boolean; reason?: string }
export interface SkillRemoveView { ok: boolean; name: string; removed?: boolean; root?: SkillRoot; reason?: string }

// P-SKILL.5 (ADR-0101): Skill Studio — a model-drafted skill candidate + the analyze result.
export interface SkillCandidateView { name: string; description: string; body: string; rationale?: string }
export interface SkillStudioAnalyzeView { window: "today" | "week"; model: string; candidates: SkillCandidateView[] }

// P-MEET.1: the Meetings panel's payloads. The engine module is the single definition (it does the
// normalization), so these are aliases rather than a second, drifting copy of the same shapes.
export type { MeetingRow, MeetingsView, UpcomingEvent } from "../meetings_hub.ts";
export type { MeetingDetail as MeetingDetailView, TodoRow as MeetingTodoView } from "../meetings_hub.ts";
import type { MeetingsView, MeetingDetail as MeetingDetailView, TodoRow as MeetingTodoView } from "../meetings_hub.ts";

// P-KB.2b (ADR-0099/0100): the compiled knowledge base + the page-graph view.
export interface KbBlockedView { stage: "source" | "page"; slug?: string; reason: string; trustLabel: string; findings: number }
export interface KbIngestResultView { documentId: string; status: "compiled" | "quarantined"; pagesCompiled: number; pagesQuarantined: number; links: number; pageIds: string[]; blocked: KbBlockedView[] }
export interface KbRetrievedItemView { store: "vector" | "compiled"; citation: string; title: string; text: string; score: number; trustLabel: string }
export interface KbRetrieveResultView { mode: "vector" | "compiled" | "hybrid"; items: KbRetrievedItemView[]; wrapped: string }
export interface KbPageView { page_id: string; kind: string; slug: string; title: string; body_md: string; trust_label: string; classification: string; created_at: string; updated_at: string }
export type KbPageMetadataView = Omit<KbPageView, "body_md">;
export interface KbLinkView { link_id: string; from_page_id: string; to_page_id: string; relation: string }
export interface KbGraphView { kgId: string; pages: KbPageMetadataView[]; links: KbLinkView[]; totalPages: number; totalLinks: number }
// P-KGPACK.2 (ADR-0205): the named-KG picker. `activeId` is the KG a no-arg store lookup resolves to; a
// mutation returns the refreshed list plus an optional `error` (validation failures don't null the list).
export interface KgListItemView { kg_id: string; name: string; read_only: boolean; source_kind: string }
export interface KgListView { kgs: KgListItemView[]; activeId: string | null; error?: string }
// P-KGPACK.3 (ADR-0205): seed a named KG from a folder (chat export or Obsidian markdown). All fields past
// `ok` are present only on success; `error` carries the friendly failure message.
export interface KbBatchResultView {
  ok: boolean; error?: string;
  kgId?: string; kgName?: string; kind?: "chat" | "obsidian"; vendor?: string | null;
  documents?: number; totalDocuments?: number; available?: number; skipped?: number;
  pagesCompiled?: number; pagesQuarantined?: number; documentsQuarantined?: number; errored?: number; links?: number; cancelled?: boolean;
}
// P-KGPACK.6 (ADR-0205): the batch seed is a BACKGROUND job. `kbIngestBatch` now returns a start (jobId or
// error); the renderer polls `kbIngestStatus` and can `kbIngestCancel`.
export interface KbIngestStartView { ok: boolean; jobId?: string; kgId?: string; kgName?: string; error?: string }
export interface KbIngestJobView {
  jobId: string; state: "running" | "done" | "failed" | "cancelled"; kgId: string; kgName: string;
  documents: number; totalDocuments: number; pagesCompiled: number; pagesQuarantined: number; documentsQuarantined: number; errored: number;
  // the finished job's counts (desktop/kb_ingest_job.ts KbIngestJobResult): no ok or error, a failure is `state`
  startedAt: number; updatedAt: number; result?: Omit<KbBatchResultView, "ok" | "error">; error?: string;
}
// P-KGPACK.4 (ADR-0205): .lkgpack pack author (export) + gated import.
export interface KbPackExportView { ok: boolean; error?: string; path?: string; signed?: boolean; pages?: number }
export interface KbPackImportView {
  ok: boolean; error?: string; stage?: string;
  kgId?: string; kgName?: string; signed?: boolean; keyId?: string; pages?: number; findings?: number;
  /** P-PACKSCAN.1 (ADR-0368): the diagnostic file for a FAILED import, so the refusal can name one
   *  file the user sends for support instead of asking them to reproduce a stage name from memory. */
  logPath?: string;
}
// P-PLUGINS.2 (ADR-0462): installed `.lplugin` plugins and their runtime (desktop/plugins/*). Every
// running kind is opened at `url` (http://localhost:<port>/, the plugin's own loopback origin).
export type PluginKind = "web" | "server" | "daemon" | "world";
export type PluginState = "installed" | "running" | "starting" | "error";
export type PluginGate = "manifest" | "hash" | "signature" | "authenticode" | "scan" | "download" | "private";
export interface InstalledPluginView {
  id: string; name: string; version: string; kind: PluginKind;
  tier: "premium" | "free"; section: "civilian" | "government";
  state: PluginState; url?: string; error?: string;
  /** The manifest's license id, e.g. "LUCID-Premium-Plugin-1.0"; the text comes from pluginsLicense. */
  license: string;
  /** The plugin registers agent tools (MCP) while it runs. */
  hasMcp: boolean;
  /** ADR-0505: installed from the store, or privately from a file the user picked. */
  source: "catalog" | "private";
  /** Signed by a publisher key baked into this build. */
  signed: boolean;
}
/** ADR-0541: an optional add-on this build ships (desktop/addons/index.json). Offered, never installed by setup. */
export interface OfferedAddonView { id: string; version: string }
export interface PluginsListView { plugins: InstalledPluginView[]; offered: OfferedAddonView[] }
export type PluginInstallView =
  | { ok: true; id: string; version: string; signed?: boolean }
  | { ok: false; gate: PluginGate; reason: string; logPath?: string };
/** P-PLUGINS.7 (ADR-0505): what a picked `.lplugin.zip` is, before anything installs. `sha256` names the
 *  reviewed bytes; `replaces` is the installed private version it would replace. */
export type PluginFileInspectView =
  | {
    ok: true; id: string; name: string; version: string; publisher: string; kind: PluginKind;
    permissions: string[]; hasMcp: boolean; signed: boolean; keyId?: string; sha256: string; replaces: string | null;
  }
  | { ok: false; gate: PluginGate; reason: string; logPath?: string };
export type PluginStartView = { ok: true; url: string } | { ok: false; error: string };
export type PluginActionView = { ok: true } | { ok: false; error: string };
export interface PluginLicenseView { ok: boolean; id?: string; version?: string; text?: string; error?: string }
/** P-WORLDS.HEAL1: one purchase the engine's install ledger records, against the disk (desktop/plugins/restore.ts
 *  HealthItem). `backup`: the engine still has a verified-at-install backup to restore it from. */
export interface PluginHealthItem {
  id: string; name: string; kind: PluginKind; version: string; status: "ok" | "missing" | "broken";
  problem?: string; backup: boolean; restoreProblem?: string;
}
/** One reinstall the engine made from a backup since it started (shown once: "Repaired N worlds after an update"). */
export interface PluginRepairView { id: string; name: string; kind: PluginKind; version: string; at: string }
export interface PluginHealthView { items: PluginHealthItem[]; needsRestore: string[]; repairs: PluginRepairView[] }
/** ADR-0542: what the first start of a release after a dev build removed (data kept) and which dev settings it ignores. */
export interface ReleaseCleanupView { from: string; to: string; at: string; removed: { id: string; name: string; version: string }[]; envIgnored: string[] }
// P-PROV.1 (ADR-0210): extra per-provider config env (Azure resource/version, Vertex project/location/ADC,
// Gemini-Enterprise project). Non-secret fields echo `value` to pre-fill; secret fields report `last4`.
// `options` (ADR-0504): a closed choice rendered as a select, the first option being the unset default.
export interface ProviderFieldAuth { env: string; label: string; placeholder?: string; secret?: boolean; options?: { value: string; label: string }[]; set: boolean; value?: string; last4?: string }
export interface ProviderAuth {
  id: string; name: string; env: string; oauthId: string; canOauth: boolean;
  /** P-PROV.3: a device-code broker for the same account (OpenAI `openai-codex-device`); the card offers it
   *  as "Connect with a device code" beside the redirect sign-in. */
  deviceOauthId?: string;
  /** Issue #722: the sign-in needs the user's explicit account-risk acceptance first (Antigravity CLI). The
   *  card shows the engine's warning and starts the login only through `oauthLoginAccepted`. */
  riskGated?: true;
  /** P-ULTRA.1 (ADR-0808): the gated card's own words (button, acceptance box, paste step), from the engine
   *  (desktop/auth_status.ts SignInCopy). Present exactly when riskGated is. */
  signInCopy?: SignInCopy;
  oauthActive: boolean; oauthIdentity?: string; keySet: boolean; keyLast4?: string;
  fields?: ProviderFieldAuth[];
  /** Why the LAST OAuth attempt died after the browser said "success" (server-side broker exited
   *  without persisting a credential). Present only while the provider is NOT connected. */
  oauthError?: { message: string; at: number };
  /** P-AUTH.RELOGIN1 (ADR-0640): a sign-in that used to work and is gone (expired = omp disabled it after a
   *  failed refresh; missing = LUCID saw it signed in and it vanished). Never set on a deliberate sign-out. */
  relogin?: { reason: "expired" | "missing"; detail?: string };
  /** P-AUTH.RELOGIN1: the model the user was on when this sign-in was lost. */
  restoreModel?: string;
}
/** Issue #722 (mirrors desktop/auth_status.ts LoginWarning): the account-risk warning a risk-gated sign-in asks
 *  the user to accept. `source: "fallback"` = omp's own text could not be read, so LUCID's fixed copy is shown. */
export interface OauthLoginWarning { required: boolean; warning: string; source: "omp" | "fallback" | "none" | "lucid" }
/** P-ULTRA.1: mirror of desktop/auth_status.ts SignInCopy (plain text; the renderer escapes it). */
export interface SignInCopy { button: string; title: string; accept: string; proceed: string; starting: string; paste: string; waiting: string }
/** P-VAULT-KEYS.1 (ADR-0472): where saved keys live (mirrors desktop/engine_vault.ts VaultStatus). */
export interface KeyVaultStatus { custody: "dpapi" | "keychain" | "libsecret" | "plaintext-file"; state: "ok" | "unavailable" | "unreadable"; detail?: string }
/** `upgradedFrom` (P-AUTH.RELOGIN1): the version the previous engine start ran, when it differs. */
export interface AuthStatus { gateway: ProviderAuth[]; majors: ProviderAuth[]; others: ProviderAuth[]; vault?: KeyVaultStatus; upgradedFrom?: string }
export interface HeadroomStatus {
  installed: boolean; version: string | null; running: boolean; enabled: boolean;
  port: number; url: string; installHint: string;
}
// P-TRIV.3 (ADR-0176): the executive Trivia Wire's intel news line (mirrors desktop/intel_news.ts).
// Titles are scan-gated server-side and rendered as escaped TEXT only - never markdown, never prompts.
// The item type lives in trivia_news.ts so non-DOM scripts can use it without importing this file.
import type { IntelNewsItemView } from "./trivia_news.ts";
export type { IntelNewsItemView };
export interface IntelNewsView { items: IntelNewsItemView[]; fetchedAt: number; stale: boolean }
// P-TRIV.4 (ADR-0191): opt-in re-seed context sources + the generated-pack result the Recycle action gets back.
import type { TriviaQuestion } from "./trivia.ts";
export interface TriviaSeedSources { sessions: boolean; kg: boolean; codegraph: boolean }
export interface TriviaSeedView { ok: boolean; questions: TriviaQuestion[]; count: number; usedSources: string[]; model: string; blocked?: boolean; reason?: string }
export type PersonalScopeView = "work" | "personal" | "cui" | "combined";
/** P-KGBIO.1 (ADR-0454): device-unlock status from main (kg_device_unlock.ts). */
export type KgDeviceStatus = DeviceStatus;
/** `code` is a DeviceUnlockCode; "cancelled" is the user's choice, never an error toast. */
export type KgDeviceReply = { ok: true } | { ok: false; code: string; error: string };
const KG_DEVICE_DESKTOP_ONLY: KgDeviceReply = { ok: false, code: "unsupported", error: "Device unlock needs the LUCID desktop app." };
export interface PersonalStatus {
  enabled: boolean; aiExtract: boolean; configured: boolean; unlocked: boolean;
  scope: PersonalScopeView; counts: { work: number; personal: number; cui: number } | null;
  // P9.5a hard CUI isolation: the CUI store is a separate file with its own passphrase.
  cuiConfigured: boolean; cuiUnlocked: boolean; legacyCuiInMain: number;
}
export interface ExportSummary {
  ok: boolean; error?: string; dest?: string;
  entities?: number; facts?: number; files?: number; bytes?: number;
  scopes?: string[]; includedCui?: boolean; payloadSha256?: string; manifestSha256?: string;
}
export interface ExportEvent {
  id: string; kind: "vault" | "cui-archive"; scopes: string[];
  entity_count: number; fact_count: number; file_count: number;
  payload_sha256: string; manifest_sha256?: string; dest?: string; included_cui: boolean; at: string;
}
export interface GraphNode { id: string; name: string; kind: string; trust: string; count: number }
export interface GraphEdge { from: string; to: string; relation: string }
export interface GraphFact { id: string; entity_id: string; statement: string; scope: string; trust: string; confidence: number; session?: string; at: string }
export interface PersonalGraphData { nodes: GraphNode[]; edges: GraphEdge[]; facts: GraphFact[] }
/** P-KG-CODE.1: the workspace code graph (file → import edges) + ingest status. Nodes/edges reuse the graph shapes. */
export interface CodeGraphView { level: "file" | "symbol"; ingested: boolean; root: string; fileCount: number; symbolCount: number; edgeCount: number; updatedAt: number; nodes: GraphNode[]; edges: GraphEdge[] }
export interface PersonalImportResult { ok: boolean; error?: string; vendor?: "openai" | "anthropic" | "gemini" | "grok"; conversations?: number; messages?: number; learned?: number; blocked?: number; skipped?: number; extractor?: "heuristic" | "model"; cancelled?: boolean }
// P-KG-INGEST.1 (ADR-0076): the background import job - start returns a jobId; status is polled for a live countdown.
/** Options for the native folder dialog (P-KG-INGEST.5, ADR-0264). */
export interface PickFolderOpts { title?: string; defaultPath?: string; buttonLabel?: string }
export interface PersonalImportStart { ok: boolean; jobId?: string; error?: string }
export interface PersonalImportJob {
  jobId: string; state: "running" | "done" | "failed" | "cancelled"; vendor?: string;
  messages: number; totalMessages: number; conversations: number; totalConversations: number;
  learned: number; blocked: number; startedAt: number; updatedAt: number;
  cancelRequestedAt?: number; // P-KG-INGEST.5: Stop pressed, run unwinding
  result?: PersonalImportResult; error?: string;
}
export interface PersonalImportEstimate { ok: boolean; error?: string; vendor?: "openai" | "anthropic" | "gemini" | "grok"; conversations?: number; userMessages?: number; userChars?: number }
// P-IDE.5 (ADR-0036): gated read/write for the in-app editor.
export interface EditorReadResult { ok: boolean; error?: string; path?: string; content?: string; mtime?: number; sha256?: string }
export interface EditorSaveResult { ok: boolean; error?: string; blocked?: boolean; conflict?: boolean; reason?: string; path?: string; mtime?: number; sha256?: string; currentSha?: string }
export interface FsList {
  path: string; parent: string | null; home: string; isGit: boolean;
  dirs: { name: string; path: string; isGit: boolean }[];
}
export interface WorkspaceInfo {
  current: string; name: string; isGit: boolean;
  recent: { path: string; name: string; isGit: boolean }[];
  cloned?: boolean; error?: string;
}
// P-WSSETUP: the workspace-initialization offer. Mirrors desktop/workspace_setup.ts, plus the
// server-side `asked` flag (this folder was already offered setup, never re-ask).
export type WorkspacePurpose = "app" | "docs" | "analysis" | "other";
export interface WorkspaceProfile {
  path: string; isGit: boolean; isEmpty: boolean; hasAgentsFramework: boolean; hasCode: boolean;
  stack: string[]; fileCount: number; asked: boolean;
}
export interface AgentsInitResult { ok: boolean; created: string[]; skipped: string[]; error?: string }

// The LUCID session event union now lives in a DOM-free module (chat_events.ts) so node-side code that only
// needs the shape doesn't drag bridge.ts (a DOM file) into the non-DOM root typecheck. Re-exported here so
// every existing `import { type ChatEvent } from "./bridge.ts"` keeps working unchanged.
import type { ChatEvent } from "./chat_events.ts";
import type { TurnStatus } from "./chat_events.ts";
import { streamNdjson as streamNdjsonCore } from "./ndjson_stream.ts"; // reader + drop classification + P-REATTACH.1 recovery
export type { ChatEvent };
/** P-GOAL.13 (ADR-0067): the per-command-type Speed↔Risk dial - each type's max auto-run tier (T0-T3). */
export type GoalDial = Partial<Record<"shell" | "edit" | "delete" | "web-fetch" | "web-search" | "subagent", "T0" | "T1" | "T2" | "T3" | "T4">>;
export interface GoalOpts { goal: string; condition: string; command?: string; maxIters: number; resume?: string; budgetUsd?: number; criteria?: string; dial?: GoalDial }
// P-GOAL.4: a stopped loop that can be resumed from its on-disk memory file.
export interface ResumableLoop { rel: string; goal: string; condition: string; command?: string; iterations: number; updatedAt: number }
// P-GOAL.10 (ADR-0055): the cross-run evaluation surface (mirrors desktop/loop_runlog.ts).
export interface LoopRunRecord {
  ts: number; id: string; goal: string; outcome: "met" | "stopped" | "cancelled" | "error"; outcomeReason: string;
  iterations: number; maxIters: number; durationMs: number; tools: number; toolsByType: Record<string, number>;
  added: number; removed: number; hasLoc: boolean; errors: number; websites: number;
  spendUsd: number; hasSpend: boolean; command?: string;
}
export interface RunStats {
  runs: number; succeeded: number; successRate: number; avgItersToSucceed: number; avgDurationMs: number;
  totalTools: number; toolsByType: Record<string, number>; totalAdded: number; totalRemoved: number;
  totalErrors: number; totalSpendUsd: number; topBlockers: { reason: string; count: number }[];
}
export interface LoopRunStats { stats: RunStats; summary: string; recent: LoopRunRecord[] }
// P-GOAL.12 (ADR-0057): the Pre-Flight Audit (mirrors desktop/loop_preflight.ts).
export interface PreflightSpec {
  goal: string; command?: string; scope?: string; budgetUsd?: number; maxIters?: number; checkerIsCheap?: boolean;
  doneDefinition?: string; nonGoals?: string; risks?: string; feedback?: string;
}
export interface ReadinessCheck { key: string; label: string; ok: boolean; weight: number; nudge?: string }
export interface ReadinessReport { level: "L0" | "L1" | "L2" | "L3"; score: number; checks: ReadinessCheck[]; summary: string }
export interface PreflightResult { maturedGoal: string; criteria: string; reportMd: string; reportPath: string; readiness: ReadinessReport; prior: { total: number; relevant: number } }
export interface LoopScopes { current: string; branches: string[]; worktrees: string[] }
// P-GOAL.5: a scheduled automation - a saved /goal spec the in-process scheduler runs on a cadence.
export type Cadence = { kind: "interval"; everyMin: number } | { kind: "daily"; hhmm: string };
export interface Automation {
  id: string; goal: string; condition: string; command?: string; maxIters: number;
  cadence: Cadence; enabled: boolean; createdAt: number; lastRunAt?: number; lastResult?: string;
  kind?: "goal" | "agent"; agentSpecId?: string; agentPrompt?: string; agentModel?: string; // P-AGENT.14
  fullAuto?: boolean; // P-AUTO.FULL2: the user put this schedule in full auto
}
export interface AutomationSpec {
  goal: string; condition?: string; command?: string; maxIters?: number; cadence: Cadence;
  kind?: "goal" | "agent"; agentSpecId?: string; agentPrompt?: string; agentModel?: string; // P-AGENT.14
  fullAuto?: boolean; acceptRisk?: boolean; // P-AUTO.FULL2
}
// P-GOAL.6: the /goal checker-model picker state.
export interface ModelOption { value: string; name?: string; description?: string }
export interface CheckerModelInfo { selected: string; recommended: string; recommendedWhy: string; current: string; options: ModelOption[] }

export interface Attribution {
  identity: string; source: "email" | "workstation"; email: string; workstation: string; decided: boolean;
  // Enterprise-managed policy view (ADR-0030): drives the prompt + "Managed by …" UI.
  managed: boolean; orgName: string; requireEmail: boolean; allowSkip: boolean; allowedDomains: string[];
}
// ADR-0088 (P-ROLE.1): the onboarding roles (renderer-side mirror of settings_store's UserRole).
// P-AVATAR.1 (ADR-0251): + "lucid-agent", the one behavioral role (immersive stage).
export type UserRole = "developer" | "security" | "manager" | "executive" | "lucid-agent";
export interface ProfileSettings {
  username: string;
  email: string;
  // Effective code-activity attribution identity (ADR-0030): email if set, else workstation hostname.
  attribution?: Attribution;
  // ADR-0088/0089: cosmetic onboarding state. `role` shapes default surfacing; `tourSeen` guards the
  // first-run walkthrough replay. Both default safely (role→"developer", tourSeen→false) when absent.
  role?: UserRole;
  tourSeen?: boolean;
  // P-GOVCUI.1: the first-run Government/CUI answer. `null` = not asked yet (drives the gov onboarding step);
  // true = on the CUI (gov gateway) path; false = standard use. Cosmetic onboarding state, never gates.
  govconCui?: boolean | null;
  // P-THEME.1: the chosen app theme id, or "" when never chosen (then the OS light/dark preference
  // decides). An opaque string on purpose: theme.ts's THEMES registry is the only place ids are defined.
  theme?: string;
  // P-WHATSNEW.1 (ADR-0686): the version whose What's new notes were seen; null = never recorded.
  whatsNewSeen?: string | null;
}
export interface ManagedPolicy {
  managed: boolean; orgName: string;
  attribution: { requireEmail?: boolean; allowSkip?: boolean; allowedEmailDomains?: string[] } | null;
  asksageOnly: boolean;
  /** ADR-0068 (P-ENT.1): which controls the managed policy locks (UI disables them + "Managed by <org>"). */
  locks?: { exec: boolean; egress: boolean; loop: boolean; models: boolean };
  /** ADR-0616 (P-SETUX.1): org-authorized MCP servers for Settings "Quick connect", normalized server side
   *  (normalizeOrgCatalog, `source: "org"`). */
  mcpCatalog: McpCatalogEntry[];
  /** The policy lists its own servers: show `mcpCatalog` only, also when it is empty. False: MCP_COMMUNITY_CATALOG. */
  mcpListed?: boolean;
  /** ADR-0844: the policy source that cannot be read; the strictest settings are then in force. */
  damaged?: string | null;
  /** Why it cannot be read, as a clause ("it is not valid JSON"). */
  reason?: string;
  /** ADR-0844: the LUCID_MANAGED_CONFIG file that is not used, because an administrator's policy exists. */
  ignoredVariablePath?: string | null;
}
// P-COLLAB.3 (ADR-0192): the live-share surface. `CollabParticipantView` mirrors the host's roster entry;
// `CollabShareStatus` is what the Share panel polls; `CollabRelay` is the authorized relay (null = none).
export interface CollabParticipantView { peerId: number; name: string; role: "host" | "guest"; access: "view" | "edit" }
/** `source` "lucid" (P-SHARE.RELAY1, ADR-0700): the first-party hosted relay, run by TechLead 187 LLC on Google Cloud. */
export interface CollabRelay { wsBase: string; httpBase: string; label: string; source: "lucid" | "self-hosted" | "public" | "embedded"; pwaBase?: string; gated?: boolean }
/** P-COLLAB.7: the embedded-relay ("be the relay") status the toggle polls. `managed.locked` disables the
 *  control (+ "Managed by <org>"); `managed.allowServe:false` means the org forbids hosting a relay. */
/** P-COLLAB.14: a bindable address the "be the relay" toggle can offer (loopback / LAN / VPN). */
export interface CollabBindAddress { address: string; family: "IPv4" | "IPv6"; kind: "loopback" | "lan" | "vpn" | "other"; label: string }
export interface CollabRelayServeStatus {
  running: boolean;
  hostname?: string;
  port?: number;
  wsBase?: string;
  rooms?: number;
  /** This machine's bindable addresses (loopback first). Each is still bind-authorized fail-closed on serve. */
  addresses?: CollabBindAddress[];
  managed: { locked: boolean; allowServe: boolean; org: string | null };
}
/** P-COLLAB.10: the shared session's identity, as a joining guest receives it. */
export interface CollabSessionHeaderView { sessionId: string; title: string; model: string; hostName: string; startedAt: number }
/** P-COLLAB.10: the frames the guest stream (`/api/collab/join`) pushes to the Join panel. */
export type CollabGuestFrame =
  | { kind: "welcome"; header: CollabSessionHeaderView; transcript: { role: string; text: string }[]; participants: CollabParticipantView[]; readOnly: boolean }
  | { kind: "event"; event: ChatEvent }
  | { kind: "state"; participants: CollabParticipantView[]; model: string; contextPct: number | null }
  | { kind: "error"; message: string }
  | { kind: "notice"; message: string; redialing: boolean }
  | { kind: "end"; reason: string };

export interface CollabShareStatus {
  active: boolean;
  roomId?: string;
  fullLink?: string;
  viewLink?: string;
  browserLink?: string;
  /** P-COLLAB.19 (ADR-0241): the always-VIEW-ONLY browser/phone link - on an edit share, hand this to guests
   *  who should only watch (browserLink is the edit-capable twin). */
  browserViewLink?: string;
  relayLabel?: string;
  relaySource?: string;
  startedAt?: number;
  /** P-COLLAB.13: true when the share allows a full-link guest to drive the host. */
  allowEdit?: boolean;
  participantCount: number;
  participants: CollabParticipantView[];
  relay?: CollabRelay | null;
  /** P-COLLAB.22: why hosting policy withholds `relay` (managed allowedRelays / allowServe / allowedBinds). */
  relayRefused?: string;
  /** P-COLLAB.22: why the relay check ended the last engine share (until the next start). */
  shareEnded?: string;
  /** P-COLLAB.22, page only: whether the hosted LUCID relay passes the hosting check, asked when `relayRefused` is set. */
  hostedAllowed?: boolean;
  /** P-COLLAB.17: true when THIS share is running over a direct WebRTC connection (relay used only to signal). */
  direct?: boolean;
}

/** P-COLLAB.17 (ADR-0202): the "prefer direct P2P" preference + STUN/TURN servers (stun:/turn: URLs). */
export interface CollabP2PConfig { preferDirect: boolean; iceUrls: string[]; turnUsername?: string; turnCredential?: string }

/** P-BROWSER.1 (wave 2): the agent-controlled visible browser window's live status (mirrors
 *  desktop/browser_control.ts BrowserStatus - the shared cross-agent contract shape). */
export interface BrowserStatusView { active: boolean; title: string; url: string; startedAt: number | null; shots: number }

export interface LucidBridge {
  isElectron: boolean;
  security(): Promise<SecuritySnapshot | null>;
  /** P-SCHED.1 (ADR-0443): scheduled lane jobs (UI token only). */
  jobsList(): Promise<JobsData | null>;
  jobsTargets(): Promise<{ targets: JobTargetView[] } | null>;
  jobsCreate(spec: unknown): Promise<JobView | null>;
  jobsUpdate(id: string, patch: Record<string, unknown>): Promise<JobView | null>;
  jobsDelete(id: string): Promise<{ deleted: boolean } | null>;
  jobsRun(id: string): Promise<{ started: boolean } | null>;
  /** P-WAKE.1 (ADR-0483): the "Run armed jobs while LUCID is closed" switch (off by default). */
  jobsExternalWake(enabled: boolean): Promise<ExternalWakeView | null>;
  /** P-AGENT.FOLDER1 (ADR-0806): a right-rail Agent points at, copies to or moves to another folder (UI token only). */
  agentFolderChange(req: FolderChangeRequest): Promise<KgwReply<AgentFolderView>>;
  /** P-AGENT.FOLDER1: every folder change running in the engine, for the module's progress line. Null = no answer. */
  agentFolderProgress(): Promise<FolderProgress[] | null>;
  /** P-AGENT.FOLDER1: stop the change of `from` while its copy is still being made or checked. */
  agentFolderCancel(from: string): Promise<{ cancelled: boolean } | null>;
  /** Release one quarantined call - the audited fail-closed override (ADR-0019 C). */
  securityApprove(id: string): Promise<BlockRecord | null>;
  /** P-SANDBOX.8: revoke one standing directory grant (helper --revoke-acl + store removal). */
  sandboxGrantRevoke(path: string): Promise<{ revoked: boolean; detail: string } | null>;
  sandboxMode(mode: "off" | "auto" | "unregister"): Promise<{ changed: boolean; detail: string; control?: SandboxControlView } | null>;
  /** P-MXC.1 (ADR-0441): run the MXC host prep (one administrator prompt); the agent restarts on success. */
  mxcPrepare(): Promise<{ changed: boolean; detail: string } | null>;
  sandboxGrantAdd(mode: "rx" | "rw"): Promise<{ added: boolean; cancelled?: boolean; path?: string; detail: string } | null>;
  securityDismiss(id: string): Promise<BlockRecord | null>;
  /** Bulk-acknowledge every active gate block. Releases NOTHING: each call stays blocked, audit kept. */
  securityDismissAll(): Promise<{ dismissed: number } | null>;
  /** P-SECACK.1 (ADR-0170): mark DB-backed security rows reviewed (GUI ack ledger; releases nothing). */
  securityAck(input: { ids?: string[]; findings?: boolean }): Promise<{ acked: number; findingsSeen: number | null } | null>;
  /** P-BRIEF.3 (ADR-0072) / P-REPORT.1 (ADR-0116): the Engineering Update, optionally tailored to a role and
   *  persisted (save) so the Reports panel lists it. P-REPORT.9 (ADR-0162): `repos` adds a Cross-repo activity
   *  annex (fetched read-only); that path POSTs. P-REPORTS.FIT1 (ADR-0701): the brief is about the selected
   *  repos (none: the current workspace) over `sinceDays`, 7, 14 or 30 days. */
  engineeringBrief(role?: string, save?: boolean, repos?: ReportRepoSelection[], sinceDays?: number): Promise<{ brief: string; scriptText: string; counts: Record<string, number>; role: string; savedRel: string | null } | null>;
  /** P-REPORT.9: the candidate repos for a report (workspace ∪ recents ∪ report-only tracked) + gh-auth state. */
  reportRepos(): Promise<{ repos: ReportRepo[]; ghAuth: boolean } | null>;
  /** P-REPORT.9: add a report-target repo by local path or clone URL (does NOT change the active workspace). */
  addReportRepo(input: { path?: string; url?: string }): Promise<{ repos: ReportRepo[]; ghAuth: boolean; error?: string } | null>;
  /** P-REPORT.1: the unified Reports list (loop AARs + saved briefs) and reading one. `archived` = the archive view. */
  reports(archived?: boolean): Promise<ReportEntry[] | null>;
  report(kind: string, rel: string, archived?: boolean): Promise<{ kind: string; rel: string; markdown: string } | null>;
  /** P-REPORT.2 (ADR-0117): two-stage lifecycle - archive (soft), restore, and permanent delete (archive only). */
  reportArchive(kind: string, rel: string): Promise<{ archived: boolean } | null>;
  reportRestore(kind: string, rel: string): Promise<{ restored: boolean } | null>;
  reportDelete(kind: string, rel: string): Promise<{ deleted: boolean } | null>;
  /** P-REPORT.3 (ADR-0117): push a report into the KG as one trusted node, in the chosen compartment. */
  reportToKg(kind: string, rel: string, scope: string, archived?: boolean): Promise<{ ok: boolean; error?: string } | null>;
  /** P-CHAT.C (ADR-0190): build + save a Model-Evaluation brief from a settled turn's observed telemetry. */
  evalReport(turn: EvalReportTurn): Promise<EvalReportResult | null>;
  /** P-EVAL.3 Part B (ADR-0187): build + save the cross-run Model-Evaluation rollup from persisted metrics + latency. */
  evalRollup(): Promise<EvalReportResult | null>;
  /** P-EXEC.3: "TLDR" - plain-language explanation of a command via a cheap keyed model. */
  explainCommand(command: string): Promise<{ ok: boolean; text?: string; model?: string; error?: string } | null>;
  /** P-REPORT.6: the Security control crosswalk as an eMASS-aligned POA&M CSV. */
  engineeringBriefPoam(): Promise<{ csv: string; rows: number; filename: string } | null>;
  /** P-REPORT.8: the Security control crosswalk as a STIG Viewer .ckl checklist. */
  engineeringBriefCkl(): Promise<{ ckl: string; rows: number; filename: string } | null>;
  /** P-KG-CODE.1 / P-KG-SYM.1: the workspace code graph at `level` (file imports | symbol AST). `codeGraph` reads
   *  the stored graph; `codeGraphIngest` (re-)builds it. */
  codeGraph(level: "file" | "symbol"): Promise<CodeGraphView | null>;
  codeGraphIngest(level: "file" | "symbol"): Promise<CodeGraphView | null>;
  /** P-KG-SYM.1: read / set whether the agent gets the read-only codegraph_query tool (set restarts the backend). */
  codeGraphAgent(): Promise<{ enabled: boolean } | null>;
  /** P-CTX.2b (ADR-0579): read / store the tool-result window choice (applies at the next agent start). */
  resultWindow(): Promise<ResultWindowView | null>;
  setResultWindow(setting: ResultWindowSetting): Promise<ResultWindowView | null>;
  /** P-ASKLUCID.1 (ADR-0581): one question to Ask Lucid with the recent turns of the side conversation.
   *  P-ASKLUCID.SPEED1: `onPhase` streams where the answer is (reading, scanning, asking + model, queued, starting,
   *  writing) while it is made. */
  askLucid(text: string, history: AskTurnView[], extras?: AskExtrasView, onPhase?: (phase: string, model?: string) => void): Promise<AskReplyView | null>;
  /** P-ASKLUCID.SPEED1: open a warm side-completion session for the next question (best effort). */
  askLucidWarm(): Promise<unknown>;
  /** P-BUDDY.1 (ADR-0667): a buddy's short read of what its agent is doing, with up to 3 next-step ideas. Null = no answer. */
  buddySuggest(req: { surface: BuddySurface; laneId?: string; purpose?: "app" | "docs" | "analysis" | "other" | null }): Promise<BuddyReply | null>;
  /** P-WORLDS.TALK1 (ADR-0708): ask the agent the user clicked in Agent World about its work. An unreachable engine
   *  comes back as a refusal (`ok: false`), never null. */
  agentTalk(req: TalkRequest): Promise<TalkReply>;
  /** P-ASKLUCID.9 (ADR-0600): the image models the engine's keys make usable, best first (or why none may be). */
  imageModels(): Promise<ImageModelsView | null>;
  /** P-ASKLUCID.9: edit one image the user attached, after they confirmed the card. Null = no answer. */
  imageEdit(req: { modelId: string; prompt: string; image: { data: string; mimeType: string } }): Promise<ImageEditView | null>;
  /** P-ASKLUCID.9: save an edited image somewhere the user picks (Electron: the OS dialog, main copies the
   *  managed file; browser: a download). `{ ok: true }` with no path = the browser took the download. Null = canceled. */
  saveEditedImageAs(path: string): Promise<{ ok: true; path?: string } | { ok: false; error: string } | null>;
  /** P-AGENT.2b: Agent Builder spec persistence (workspace .omp/agents/). Save validates fail-closed server-side. */
  agentList(): Promise<SpecFileSummary[]>;
  agentLoad(id: string): Promise<AgentSpec | null>;
  agentSave(spec: AgentSpec): Promise<{ saved?: boolean; spec_id?: string; errors?: string[] } | null>;
  agentDelete(id: string): Promise<{ deleted: boolean } | null>;
  agentExport(spec: AgentSpec, target: string): Promise<{ dir: string; target: string; digest: string; files: number } | null>;
  /** P-AGENT.9: portable share/import (.lucid-agent.json, credential NAMES only) + the human approval step. */
  agentShare(spec: AgentSpec): Promise<{ path?: string; fileName?: string; json?: string; setup?: string; digest?: string; error?: string } | null>;
  agentImport(raw: string): Promise<{ spec?: AgentSpec; trustLabel?: string; canRun?: boolean; reason?: string; findings?: number; setup?: string; notes?: string[]; error?: string } | null>;
  agentTrust(id: string): Promise<{ trustLabel?: string; error?: string } | null>;
  /** P-AGENT.10: n8n interop — export a workflow scaffold; push via the enterprise add-on connector. */
  agentN8nExport(spec: AgentSpec): Promise<{ path?: string; fileName?: string; json?: string; pushAvailable?: boolean; pushNote?: string; error?: string } | null>;
  agentN8nPush(spec: AgentSpec): Promise<{ ok?: boolean; detail?: string; url?: string; error?: string } | null>;
  agentRun(spec: AgentSpec, prompt: string, model: string): Promise<AgentRunReply | null>;
  /** P-AGENT.11a: resolve a run parked at an approval checkpoint (deny is terminal). */
  agentRunApprove(runId: string, approve: boolean): Promise<AgentRunReply | null>;
  /** P-AGENT.13: run traces — summaries per spec, and one full trace by run id. */
  agentTraces(specId: string): Promise<TraceSummary[]>;
  agentTrace(runId: string): Promise<AgentRunTrace | null>;
  /** P-AGENT.12: tools discovered from enabled MCP servers (omp runtime names) + per-server probe status. */
  agentMcpTools(): Promise<{ tools: McpCatalogTool[]; servers: { server: string; ok: boolean; count: number; error: string }[] }>;
  /** P-AGENT.17: revision history (snapshots per save) + restore; the starter-template gallery. */
  agentHistory(id: string): Promise<SpecRevisionSummary[]>;
  agentHistoryRestore(id: string, ts: number): Promise<{ spec?: AgentSpec; error?: string } | null>;
  agentTemplates(): Promise<AgentTemplateInfo[]>;
  agentTemplateUse(file: string): Promise<{ spec?: AgentSpec; trustLabel?: string; reason?: string; setup?: string; notes?: string[]; error?: string } | null>;
  /** P-LOCAL.3 (ADR-0135): Local Providers (self-hosted/custom OpenAI-compatible LLMs). Declarations only —
   *  the API key is stored via credStore into the OS-encrypted vault, never through these. */
  localProvidersList(): Promise<LocalProviderDef[]>;
  localProviderUpsert(provider: LocalProviderDef): Promise<{ saved?: boolean; id?: string; errors?: string[] } | null>;
  localProviderDelete(id: string): Promise<{ deleted: boolean } | null>;
  localProviderEnable(id: string, enabled: boolean): Promise<{ ok: boolean } | null>;
  /** Reachability/TLS probe of a base URL's /models endpoint (no key sent). */
  localProviderTest(baseUrl: string): Promise<{ reachable: boolean; status?: number; authed?: boolean; error?: string } | null>;
  /** P-LOCAL.6: ask the endpoint what it actually serves (`GET <baseUrl>/models`). Pass `id` for a SAVED
   *  provider, which authenticates from the vault-injected env; pass `baseUrl` for the add form, which
   *  probes unauthenticated and reports `authRequired` when the endpoint needs a key. A key is NEVER
   *  sent through this call: ADR-0135 keeps provider secrets off the engine's HTTP surface. */
  localProviderDiscover(input: { baseUrl?: string; id?: string }): Promise<{
    reachable: boolean; status?: number; authRequired?: boolean;
    models?: LocalModelDef[]; dropped?: number; error?: string;
  } | null>;
  /** The lucid-model-endpoint files the Private AI Platform left in ~/.omp/model_endpoints, validated
   *  fail-closed, the files that were skipped and why, and the engine's review of what Add would do. */
  modelEndpoints(): Promise<ModelEndpointListing | null>;
  /** Add (or update) the provider an endpoint file describes. The ENGINE builds it from the file; this
   *  sends only the id and, once the user confirmed, the origin AND vault entry ("" for none) they saw.
   *  `status: "confirm"` means nothing was saved: the review lists why, and names the origin and vault
   *  entry the engine now sees (a file rewritten since the row was drawn asks again). */
  modelEndpointAdd(id: string, confirm?: { origin: string; vaultRef: string }): Promise<{
    status?: "saved" | "updated" | "added" | "confirm"; review?: ModelEndpointReview;
    provider?: { id: string; name: string; vaultRef: string | null }; errors?: string[];
  } | null>;
  /** Restart the desktop app so a spawned omp picks up new local providers (Electron only; no-op in browser). */
  relaunch(): Promise<void>;
  /** P-FIGMA.1 (ADR-0154): import a Figma file's frames as a design board → returns the local HTML path to
   *  preview. The PAT (if passed) is used server-side + should already be stored in the vault by the caller. */
  figmaImport(fileUrl: string, pat?: string): Promise<{ path?: string; fileName?: string; frames?: number; hasDesign?: boolean; error?: string } | null>;
  /** P-FIGMA.2 (ADR-0154): read the workspace DESIGN.md (content) so it can be popped out in the IDE. */
  designDoc(): Promise<{ exists: boolean; path?: string; name?: string; content?: string } | null>;
  setCodeGraphAgent(enabled: boolean): Promise<{ enabled: boolean } | null>;
  /** P-APPEAR.1: the personalized chat background (image data URL + display mode + opacity). */
  chatBackground(): Promise<{ image: string; mode: "off" | "ambient" | "flashlight"; opacity: number } | null>;
  setChatBackground(patch: { image?: string; mode?: "off" | "ambient" | "flashlight"; opacity?: number }): Promise<{ image: string; mode: "off" | "ambient" | "flashlight"; opacity: number } | null>;
  /** P-TRIV.4 (ADR-0191): AI re-seed the Trivia Wire - generate a per-role pack on the selected model from the opt-in sources. */
  triviaReseed(opts: { model: string; role: string; sources: TriviaSeedSources }): Promise<TriviaSeedView | null>;
  /** P-BRIEF.4 (ADR-0113): synthesize the podcast to WAV audio (base64) via a TTS provider. */
  engineeringBriefAudio(provider: "openai-tts" | "local-tts" | "elevenlabs", voiceId?: string): Promise<{ note: string; audioB64: string | null; mime: string } | null>;
  // P-VOICE.1 (ADR-0115): voice config (STT engine + TTS voice/favorites), the ElevenLabs voice list,
  // mic transcription, and read-aloud TTS.
  voiceSettings(): Promise<VoiceSettingsView | null>;
  setVoiceSettings(patch: Partial<VoiceSettingsView>): Promise<VoiceSettingsView | null>;
  /** P-JEV.1 (ADR-0374): the judgment backend (omp `providers.judgmentProvider`), stored vs effective. */
  judgment(): Promise<JudgmentView | null>;
  setJudgment(mode: JudgmentView["stored"]): Promise<JudgmentView | null>;
  /** P-JEV.5 (ADR-0416): forget every local-judge failure; the engine restarts the child when a ban was live. */
  judgmentResetBans(): Promise<JudgmentView | null>;
  /** P-MODEL.11 (ADR-0602): may a subagent call pick its model; stored vs effective after the clamps. */
  perCallModel(): Promise<PerCallModelView | null>;
  setPerCallModel(setting: PerCallModelSetting): Promise<PerCallModelView | null>;
  // P-ACCT.1 (ADR-0375): named multi-account per provider. Every mutation returns the refreshed
  // snapshot (providerId -> accounts) so the UI repaints from the server's truth, never a client guess.
  accounts(): Promise<AccountsSnapshot | null>;
  /** Add a named API-key account (OAuth accounts are added via the normal Connect flow). */
  accountAdd(providerId: string, name: string, key: string): Promise<AccountsSnapshot | null>;
  accountRename(providerId: string, accountId: string, name: string): Promise<AccountsSnapshot | null>;
  accountRemove(providerId: string, accountId: string): Promise<AccountsSnapshot | null>;
  /** Make this account the one omp uses; the server parks/unparks OAuth rows, swaps the env key, and restarts omp. */
  accountSwitch(providerId: string, accountId: string): Promise<AccountsSnapshot | null>;
  /** P-ACCT.2 (ADR-0831): after a turn the engine flagged as a usage limit, the provider's other account to offer
   *  the user; null when it has none. Read-only: nothing switches until the user clicks. */
  accountAfterLimit(providerId: string): Promise<SwitchOffer | null>;
  /** Voices for `provider`, or for the engine currently selected in settings when omitted. */
  voices(provider?: string): Promise<VoiceListView | null>;
  transcribe(audioB64: string, mime: string, language?: string): Promise<{ text: string; note: string } | null>;
  /** P-VOICE.6: compress a settled reply into a short spoken digest (empty digest = speak verbatim). */
  voiceDigest(text: string): Promise<{ digest: string } | null>;
  /** P-VOICE.7: list imported endpoints (auto-scans the handoff mailbox first). */
  voiceEndpoints(): Promise<VoiceEndpointListView | null>;
  /** P-VOICE.7: manual-upload fallback - the raw text of an exported .json. */
  voiceEndpointImport(json: string): Promise<{ endpoints: VoiceEndpointView[]; active: string; imported?: string } | null>;
  voiceEndpointActivate(id: string): Promise<{ endpoints: VoiceEndpointView[]; active: string; url?: string } | null>;
  voiceEndpointRemove(id: string): Promise<{ endpoints: VoiceEndpointView[]; active: string } | null>;
  // P-STT.2b: managed on-device Whisper - hardware-gated install / start / stop / status (no-code).
  whisperStatus(): Promise<WhisperStatusView | null>;
  whisperInstall(tier?: string): Promise<WhisperActionView | null>;
  whisperStart(tier?: string): Promise<WhisperActionView | null>;
  whisperStop(): Promise<{ ok: boolean } | null>;
  /** P-STT.6 (ADR-0267): delete a downloaded model's weights (never the running tier - stop first). */
  whisperRemove(tier: string): Promise<WhisperActionView | null>;
  /** The omp Chrome browser relay host: what is registered and whose omp it runs (null: the engine did not answer). */
  browserRelayStatus(): Promise<BrowserRelayStatusView | null>;
  /** Install or repair the host. The refusal (policy off, no omp, a failed install) comes back as `error`. */
  browserRelayInstall(opts?: { loadIntoChrome?: boolean }): Promise<KgwReply<BrowserRelayInstallView>>;
  speak(text: string, voiceId?: string, provider?: string): Promise<{ audioB64: string | null; mime: string; note: string } | null>;
  /** P-GOAL.14 (ADR-0112): list past After-Action Reports, and read one by its workspace-relative path. */
  pastReports(): Promise<{ rel: string; id: string; goal: string; outcome: string; updatedAt: number }[] | null>;
  pastReport(rel: string): Promise<{ rel: string; markdown: string } | null>;
  memory(): Promise<MemorySnapshot | null>;
  budget(): Promise<{ label: string; used: number; status: string; resetsAt: number | null }[] | null>;
  // P10.3: live API-key rate-limit probe (opt-in). `rateLimits()` returns probed limits ([] when off);
  // `setRateLimitProbe` flips the opt-in.
  rateLimits(force?: boolean): Promise<{ enabled: boolean; limits: ProbedLimit[] } | null>;
  setRateLimitProbe(enabled: boolean): Promise<unknown>;
  /** P-USAGE.1 (ADR-0790): per-provider usage from captured rate-limit headers (no extra provider call). */
  usageLimits(): Promise<UsageMeterView | null>;
  // ADR-0009 Phase D: developer Logs view + its opt-in toggle.
  dev(): Promise<DevView | null>;
  setDeveloperMode(enabled: boolean): Promise<unknown>;
  // P-MCP.1 (ADR-0020): MCP server registry (masked - never the raw token).
  mcpList(): Promise<McpServerStatus[] | null>;
  mcpUpsert(e: { id?: string; name: string; transport?: "http" | "sse"; url: string; token?: string; enabled?: boolean }): Promise<McpServerStatus | null>;
  mcpRemove(id: string): Promise<unknown>;
  mcpToggle(id: string, enabled: boolean): Promise<unknown>;
  // P-AGENTFW.2 (ADR-0149): remote ACP agent (hermes/openclaw) connections proxied through the firewall.
  remoteAgentList(): Promise<RemoteAgentStatus[] | null>;
  remoteAgentUpsert(e: { id?: string; name: string; kind?: string; command: string; args?: string; cwd?: string; remoteUrl?: string; permissionPolicy?: string; enabled?: boolean }): Promise<RemoteAgentStatus | null>;
  remoteAgentRemove(id: string): Promise<unknown>;
  remoteAgentToggle(id: string, enabled: boolean): Promise<unknown>;
  usage(): Promise<UsageLedger | null>;
  /** P-PERF.IDLE1: the remembered counts (no git); `count` asks the engine to recount with git. */
  codeActivity(count?: boolean): Promise<CodeActivity | null>;
  // P-COLLAB.3 (ADR-0192): live session sharing (view-only host). `status` is the poll; `start` mints the
  // room + view/full links + stands up the host (fails closed if no relay); `stop` ends it; `setRelay`
  // configures the authorized relay (self-hosted default, public opt-in).
  collabStatus(): Promise<CollabShareStatus | null>;
  /** `allowEdit` shares an EDIT link so a full-link guest can drive the host (P-COLLAB.13). `favModels`
   *  (P-REMOTE.11b, ADR-0238): the host's favorite model values - the backend offers edit guests just these
   *  plus the current model (favorites live in renderer localStorage; the backend cannot read them). */
  collabStart(opts?: { allowEdit?: boolean; favModels?: string[] }): Promise<{ ok: boolean; status?: CollabShareStatus; error?: string }>;
  collabStop(): Promise<CollabShareStatus | null>;
  collabSetRelay(patch: { url?: string; publicOptIn?: boolean }): Promise<KgwReply<{ relay: CollabRelay | null }>>;
  // P-COLLAB.13: guest-write. The HOST polls collabGuestInbox and runs a pending guest prompt through its own
  // composer; the connected GUEST drives the host via collabGuestSendPrompt / collabGuestAbort.
  collabGuestInbox(): Promise<{ prompt: { text: string; from: string; images?: string[] } | null; abort: boolean; model: { value: string; from: string } | null; workspace: { path: string; from: string } | null } | null>;
  collabGuestSendPrompt(text: string, images?: string[]): Promise<{ ok: boolean; error?: string }>;
  collabGuestAbort(): Promise<unknown>;
  // P-COLLAB.14 (ADR-0228): the connected GUEST switches the host's model / already-used folder (EDIT only).
  collabGuestSetModel(value: string): Promise<{ ok: boolean; error?: string }>;
  collabGuestSetWorkspace(id: string): Promise<{ ok: boolean; error?: string }>;
  // P-COLLAB.7: host the embedded relay on this device ("be the relay"), governance-gated + fail-closed.
  collabRelayServeStatus(): Promise<CollabRelayServeStatus | null>;
  collabRelayServe(patch: { enabled: boolean; host?: string; port?: number }): Promise<{ ok: boolean; status?: CollabRelayServeStatus; error?: string }>;
  // P-COLLAB.10: JOIN a shared session read-only. `collabJoin` streams guest frames until the share ends or
  // `collabLeave` is called; a synchronous parse/policy failure surfaces as an `{kind:"error"}` frame.
  collabJoin(link: string, onFrame: (f: CollabGuestFrame) => void): Promise<void>;
  collabLeave(): Promise<unknown>;
  // P-COLLAB.17: the "prefer direct P2P (WebRTC)" preference + STUN/TURN config (the renderer owns the P2P
  // host/guest). `collabAuthorizeConnect` re-checks the managed relay policy before a renderer-side P2P join.
  collabP2PConfig(): Promise<{ config: CollabP2PConfig; guestName: string; managed: { locked: boolean } } | null>;
  collabSetP2P(patch: Partial<CollabP2PConfig>): Promise<{ config: CollabP2PConfig } | null>;
  /** P-REMOTE.2c: push a fresh Firebase ID token to the backend so the host socket can authenticate to a
   *  GATED hosted relay. Empty idToken clears the backend cache (→ anonymous connect). */
  collabPushToken(idToken: string, expiresAt: number): Promise<{ present: boolean } | null>;
  /** P-PREVIEW-PWA.1 (ADR-0237): broadcast a scaled-down Preview-panel snapshot to RELAY guests (the backend
   *  CollabHost re-broadcasts it as a preview event). No-op when not relay-sharing; direct-P2P uses teeEvent. */
  collabBroadcastPreview(image: string, label?: string): Promise<{ sent: boolean } | null>;
  collabAuthorizeConnect(endpoint: string): Promise<{ ok: boolean; error?: string }>;
  /** P-COLLAB.22: may this device host through `wsBase`? The engine's hosting relay check (allowedRelays, or
   *  allowServe + allowedBinds for its own embedded relay). */
  collabAuthorizeHost(wsBase: string): Promise<{ ok: boolean; error?: string; unreachable?: boolean }>;
  // P-COLLAB.18: report a direct-P2P share/join lifecycle event to the backend audit trail (fire-and-forget;
  // the backend maps the closed action set to a validated EventName + whitelists the metadata).
  collabAudit(action: "share_started" | "share_stopped" | "guest_joined" | "guest_left", meta: { transport?: string; access?: string; roomId?: string; guest?: string; reason?: "relay_not_approved" | "relay_unreachable" }): void;
  /** `share` (P-PREVIEW-PWA.3, ADR-0240): roster COUNTS for a renderer-hosted direct-P2P share, so the
   *  backend can build the trusted agent-awareness preamble (a relay share is computed backend-side).
   *  P-ATTACH.1 (ADR-0598): `attachments` are staged file ids (attachmentStage); the engine appends their
   *  fenced, scanned text to what the model sees, or refuses the send with an error event. */
  sendPrompt(text: string, onEvent: (e: ChatEvent) => void, images?: { data: string; mimeType: string }[], from?: string, share?: { view: number; edit: number }, attachments?: string[]): Promise<void>;
  chatStatus(): Promise<TurnStatus | null>;
  attachChat(turnId: string | undefined, onEvent: (e: ChatEvent) => void): Promise<void>;
  detachChat(): void;
  // P-GOAL.1 (ADR-0046): run a /goal loop - streams the same events plus goal-iter/check/done/stop.
  runGoal(opts: GoalOpts, onEvent: (e: ChatEvent) => void): Promise<void>;
  resumableLoops(): Promise<ResumableLoop[] | null>; // P-GOAL.4: loops that stopped without meeting their condition
  loopRunStats(): Promise<LoopRunStats | null>; // P-GOAL.10 (ADR-0055): cross-run evaluation stats + recent runs
  loopScopes(): Promise<LoopScopes | null>;     // P-GOAL.12 (ADR-0057): branches/worktrees for the Pre-Flight scope picker
  preflightAudit(spec: PreflightSpec): Promise<PreflightResult | null>; // P-GOAL.12: readiness + matured goal + design report
  // P-GOAL.5 (ADR-0047): scheduled automations - CRUD + arm/disarm + run-now (run-now streams goal events).
  automations(): Promise<Automation[] | null>;
  automationCreate(spec: AutomationSpec): Promise<Automation | null>;
  automationEnable(id: string, enabled: boolean): Promise<Automation | null>;
  automationFullAuto(id: string, on: boolean, acceptRisk: boolean): Promise<Automation | null>;
  automationDelete(id: string): Promise<unknown>;
  automationRun(id: string, onEvent: (e: ChatEvent) => void): Promise<void>;
  // P-GOAL.6 (ADR-0048): the loop's checker-model picker (auto recommendation + override).
  checkerModel(): Promise<CheckerModelInfo | null>;
  setCheckerModel(value: string): Promise<CheckerModelInfo | null>;
  config(): Promise<ConfigOption[]>;
  /** Respawn omp + re-read its model list (after connecting a provider via OAuth or key). */
  refreshConfig(): Promise<ConfigOption[]>;
  setConfig(configId: string, value: string): Promise<ConfigOption[]>;
  // P-MODELDEF: the user's explicitly-chosen model ("" if never chosen). getChosenModel reads it;
  // setChosenModel persists it on a genuine user pick, so it survives across launches.
  chosenModel(): Promise<string>;
  setChosenModel(value: string): Promise<string | null>;
  // P-MODEL.2: the model the composer LAST ran on (backend-written from omp's reported active model).
  // Distinct from chosenModel: a user who switches models in the composer without ever opening the
  // picker has no chosenModel, and the boot default must still land on what they were last using.
  lastModel(): Promise<string>;
  // P-ACP.2 (ADR-0027): ACP session modes (Plan / Agent), switched via session/set_mode.
  modes(): Promise<ModeState | null>;
  setMode(modeId: string): Promise<ModeState | null>;
  // P-ACP.3: the composer's Plan/Ask/Agent + answering a forwarded permission request.
  // CREATOR-0: `creator` is offered only in a Creator build; the backend folds it to `agent` elsewhere.
  setUiMode(uiMode: UiModeId, acceptRisk?: boolean): Promise<ModeState | null>;
  setGuestFullAuto(on: boolean): Promise<FullAutoState | null>;
  respondPermission(id: string, optionId: string | null): Promise<unknown>;
  // P-ACP.4: Stop the in-flight turn (interrupt reply + tool calls).
  cancelChat(): Promise<unknown>;
  cancelGoal(): Promise<unknown>; // P-GOAL.2: stop a running /goal loop
  // P-FLEET.L1/L2: local lanes - concurrent headless LUCID agents in the fleet grid dashboard.
  fleetStatus(): Promise<FleetStatusView | null>;
  /** P-AOS.1 (ADR-0452): the standing fleet goal, its heartbeat and the lanes as AOS-1 agents. */
  fleetGoal(): Promise<AosSnapshot | null>;
  fleetGoalSet(input: { title: string; criteria: string[]; maxUsd: number; maxHours: number }): Promise<FleetGoalReply | null>;
  fleetGoalCriterion(id: string, met: boolean): Promise<FleetGoalReply | null>;
  fleetGoalControl(action: AosControl): Promise<FleetGoalReply | null>;
  /** P-AOS.2 (ADR-0453): tasks under the goal. A check line starting with "$ " is a command the spoke runs. */
  fleetTaskAdd(input: { title: string; prompt: string; outputContract: string; checks: string[]; assignee: string; dependsOn: string[] }): Promise<FleetGoalReply | null>;
  fleetTaskCheck(taskId: string, checkId: string, passed: boolean): Promise<FleetGoalReply | null>;
  fleetTaskCancel(taskId: string): Promise<FleetGoalReply | null>;
  /** P-FLEET-BOARDS.1 (ADR-0601): the engine's boards. Every change resolves to the whole new Boards, or null
   *  when the engine refused it or could not be reached. Agent keys: a lane id, or `rs:<node>:<task>`. */
  fleetBoards(): Promise<BoardsView | null>;
  fleetBoardCreate(name: string): Promise<BoardsView | null>;
  fleetBoardRename(id: string, name: string): Promise<BoardsView | null>;
  /** Only the board goes; its agents keep running. */
  fleetBoardRemove(id: string): Promise<BoardsView | null>;
  fleetBoardMove(id: string, to: number): Promise<BoardsView | null>;
  /** Drops apply before adds; a board holds at most 200 agents. */
  fleetBoardAgents(id: string, change: { add?: string[]; drop?: string[] }): Promise<BoardsView | null>;
  /** `id` "all" is Everything. A focus not on the board is dropped, and leaving it out clears the focus. */
  fleetBoardLayout(id: string, layout: BoardLayout, focus?: string): Promise<BoardsView | null>;
  /** Forget every agent key not in `live`, from every board and focus. */
  fleetBoardsPrune(live: string[]): Promise<BoardsView | null>;
  /** P-REPO.1 (ADR-0406): the repo Main works on and where its commits go. */
  repoContext(): Promise<RepoContext | null>;
  /** P-REPO.1: local folders a spoke can start in (workspace, lanes, recents, checkouts beside them). */
  repoChoices(): Promise<LocalRepoChoice[] | null>;
  /** P-REPO.1: the user's GitHub repos (gh sign-in or a saved GitHub token), cached 5 minutes. */
  repoGithub(refresh?: boolean): Promise<GithubRepoList | null>;
  /** `repoUrl` (P-FLEET.L2) clones a GitHub/GitLab/Azure DevOps remote into `cwd` (or the shared
   *  workspaces root when cwd is blank) and runs the lane there; an existing clone is reused. `pat` is a
   *  freshly-typed token used ONLY to spawn that git process - it is redacted from errors and never
   *  persisted by the server (the encrypted copy is written separately through the OS vault). */
  /** P-FLEET.WT1: `worktree` runs the lane in its own git worktree on a new branch (the user accepted the merge risk). */
  /** P-PUSH.PAR1 (ADR-pending): `code: "no-repo"` marks a worktree refusal because the folder is not a git
   *  repo with a commit, so the composer's Push now can fall back to steering the running turn. */
  fleetSpawn(opts: { cwd: string; model?: string; name?: string; repoUrl?: string; pat?: string; patHost?: string; sessionId?: string; worktree?: boolean }): Promise<{ ok: boolean; lane?: LaneView; reason?: string; code?: "no-repo"; worktree?: { path: string; branch: string } } | null>;
  /** P-FLEET.L3: `images` ride as ACP image blocks after the text, exactly like the master chat.
   *  P-ATTACH.1 (ADR-0598): `attachments` are staged file ids, as for sendPrompt. */
  fleetPrompt(laneId: string, text: string, onEvent: (e: LaneEvent) => void, images?: LaneImage[], attachments?: string[], stageId?: string): Promise<void>;
  /** P-FLEET.L3: the staged-prompt queue - manager-owned; drain streams the next item like a prompt.
   *  P-ATTACH.1: staged file ids stay with the item; their text is built and scanned when it drains.
   *  P-FLEET.STAGE1 (ADR-0609): every request carries a stage id (the caller's, else one minted here) and is
   *  retried on a timeout with that same id, so a slow engine never hangs the composer and never stages twice.
   *  Null after the last attempt: the engine did not answer. */
  fleetQueueAdd(laneId: string, text: string, images?: LaneImage[], attachments?: string[], stageId?: string): Promise<{ ok: boolean; queued?: number; reason?: string; duplicate?: boolean } | null>;
  /** P-DIFFNOTE.1 (ADR-0782): what a lane changed against its base, as files of hunks. Null = no answer. */
  fleetReview(laneId: string): Promise<LaneReviewResult | null>;
  /** P-DIFFNOTE.1: the review's line notes, composed and scanned by the engine into ONE prompt and staged on the lane
   *  (the fleetQueueAdd path, same stage id retries). Null after the last attempt: the engine did not answer. */
  fleetReviewSend(laneId: string, notes: ReviewNote[], stageId: string): Promise<{ ok: boolean; queued?: number; reason?: string; duplicate?: boolean; notes?: number } | null>;
  /** P-PUSH.PAR1 (ADR-pending): `expect` (the item's full text) makes a late remove fail closed instead of
   *  deleting whichever prompt slid into `index` meanwhile. */
  fleetQueueRemove(laneId: string, index: number, expect?: string): Promise<{ ok: boolean } | null>;
  /** P-PUSH.PAR1 (ADR-pending): a staged item's full text + its own images (and file ids), left in the queue. */
  fleetQueuePeek(laneId: string, index: number): Promise<{ ok: boolean; item?: StagedLanePromptView; reason?: string } | null>;
  /** P-QUEUE-IMG.1 (ADR-0469): remove a staged item and return its full text + its own images (and file ids). */
  fleetQueueTake(laneId: string, index: number): Promise<{ ok: boolean; item?: StagedLanePromptView; reason?: string } | null>;
  /** P-ATTACH.1 (ADR-0598): copy one file into the managed folder, extract and scan its text. Null = no answer. */
  attachmentStage(f: { name: string; dataBase64: string; mimeType?: string; sourcePath?: string }): Promise<StageResult | null>;
  /** P-ATTACH.1: drop a staged file (a chip removed before send). */
  attachmentRemove(id: string): Promise<boolean>;
  /** P-ATTACH.1 (ADR-0598): already-staged files by id, so a queued lane prompt brought back with Update keeps
   *  its files without uploading them again. `missing`: ids whose copy expired or never existed. Null = no answer. */
  attachmentDescribe(ids: string[]): Promise<AttachDescribeResult | null>;
  /** P-ATTACH.1: the managed attachment policy (on/off, files per message, bytes per file, retention). */
  attachmentPolicy(): Promise<AttachPolicyView | null>;
  /** P-ATTACH.1: where a dropped or picked File lives on disk (Electron); null in a plain browser. */
  pathForFile(file: File): string | null;
  fleetQueueMove(laneId: string, index: number, dir: -1 | 1): Promise<{ ok: boolean } | null>;
  fleetDrain(laneId: string, onEvent: (e: LaneEvent) => void): Promise<void>;
  // P-FLEET.L5: the reviewable timeline (list + open-a-point). Transcript reads are tail-limited.
  // `includeSelfTest` opts the repo's own echo/demo throwaways back in; they are hidden by default.
  // `kind` narrows the listing to one kind before paging (the orbit reads lane rows only).
  timelineList(limit?: number, offset?: number, includeSelfTest?: boolean, kind?: TimelineKind): Promise<TimelinePage | null>;
  timelineSession(id: string, limit?: number): Promise<{ messages: { role: string; text: string; turn?: number }[]; total: number; userTotal: number } | null>;
  /** P-FLEET.L4: re-send the lane's last prompt, streaming like fleetPrompt (recovers an error lane first). */
  fleetRetry(laneId: string, onEvent: (e: LaneEvent) => void): Promise<void>;
  /** P-FLEET.L4: revive an error/stopped lane in place - same id, transcript memory carried. */
  fleetRespawn(laneId: string): Promise<{ ok: boolean; lane?: LaneView; reason?: string } | null>;
  /** Answer the request `askId` names, never another one. */
  fleetAnswer(laneId: string, askId: string, allow: boolean, scope?: ApprovalScope): Promise<LaneAnswerView | null>;
  /** P-IDE-SPOKES.1 (ADR-0506): the remote-spokes hub plugin's spokes, scopes and actions, through the engine.
   *  Recall and parked actions come back scanned; recalled text is shown as text and enters a prompt only as the
   *  delimited `context`. Every action is re-gated by the hub certificate's scopes engine-side. */
  remoteSpokes(): Promise<RemoteHubView | null>;
  /** `since` (P-RS-SESSION.1, ADR-0573): only the entries after that journal seq. */
  remoteSpokeRecall(node: string, task?: string, since?: number): Promise<RecallView | null>;
  /** P-RS-SESSION.1: the spoke's own task list, read now (not the hub's 15 s summary). */
  remoteSpokeStatus(node: string): Promise<RemoteStatusView | null>;
  remoteSpokeApprovals(node: string): Promise<RemoteApprovalsView | null>;
  /** `password`: a `password` hub's presence password, on an allow only (ADR-0507); sent once, never kept. */
  remoteSpokeDecide(input: { node: string; task: string; ask: string; digest: string; allow: boolean; password?: string }): Promise<RemoteActionView | null>;
  /** submit {node, text, name?, model?}; followup {node, task, text}; cancel and close {node, task}. `model`
   *  (ADR-0511): one the spoke reports, "provider/id"; absent, the spoke engine's default. */
  remoteSpokeAct(op: "submit" | "followup" | "cancel" | "close", input: { node: string; task?: string; text?: string; name?: string; model?: string }): Promise<RemoteActionView | null>;
  /** Full auto-mode. laneId omitted = ALL lanes + persisted default for new ones. The server refuses
   *  on=true unless the risk was accepted before or acceptRisk is true (which persists the acceptance). */
  fleetAuto(opts: { laneId?: string; on: boolean; acceptRisk?: boolean }): Promise<{ ok: boolean } | null>;
  fleetCancel(laneId: string): Promise<{ ok: boolean } | null>;
  fleetStop(laneId: string): Promise<{ ok: boolean } | null>;
  /** P-FLEET.L10: DISMISS a lane - stop parks it (reviewable, respawnable), this forgets it so the card
   *  leaves the grid. Refused while a turn is in flight unless `force`, so one click cannot destroy work.
   *  The lane's on-disk session log and ledger line survive, so it stays reviewable on the timeline. */
  fleetRemove(laneId: string, force?: boolean): Promise<{ ok: boolean; reason?: string } | null>;
  fleetSetModel(laneId: string, model: string): Promise<{ ok: boolean; model?: string; reason?: string } | null>;
  // -- P-FLEET.L8: promote a lane into the MAIN composer, and pull it back --------------------------
  /** Attach the main composer to this lane. The lane's omp child, session, cwd, and model are untouched,
   *  so this works MID-TURN. Returns the lane plus its bounded transcript to seed the thread with. */
  fleetPromote(laneId: string): Promise<{ ok: boolean; lane?: LaneView; transcript?: SeedRecord[]; live?: { text: string; thinking?: string; tools: SeedTool[] }; reason?: string } | null>;
  /** Release the composer back to the master session. Idempotent; laneId omitted demotes whichever lane
   *  currently holds it. */
  fleetDemote(laneId?: string): Promise<{ ok: boolean; lane?: LaneView } | null>;
  fleetPromoted(): Promise<{ lane: LaneView | null } | null>;
  /** FOLLOW a lane's live events WITHOUT owning a turn. Resolves when the stream ends; call the returned
   *  aborter to leave. This is what lets a promote join a turn that is already running. */
  fleetWatch(laneId: string, onEvent: (e: LaneEvent) => void): { done: Promise<void>; stop: () => void };
  /** The lane's bounded transcript (every settled turn, whoever started it, and the prompt of the running one).
   *  P-FLEET.DOCK1: the records are rich (thinking, tool calls, error), which the grid card's backfill renders. */
  fleetTranscript(laneId: string): Promise<{ turns: SeedRecord[] } | null>;
  // -- P-HEALTH.1: the harness's self-watch ---------------------------------------------------------
  /** Read-only: where the stall ladder stands for the master session and every lane. Takes no action. */
  health(): Promise<{
    master: { action: string; silentMs: number; reason: string; pending: { label: string; elapsedMs: number }[]; last: { action: string; reason: string; at: number } | null };
    lanes: { laneId: string; action: string; silentMs: number; reason: string; openCalls: { label: string; elapsedMs: number }[] }[];
  } | null>;
  /** Force one ladder step now instead of waiting for the next tick. */
  healthTick(): Promise<{ master: { action: string; reason: string } | null; lanes: { laneId: string; action: string; reason: string }[] } | null>;
  /** P-NETSTAT.1 (ADR-0423): the engine's latency probe of the provider host `model` routes to. null when
   *  the engine itself did not answer (which the indicator reports as "Connecting to the LUCID engine"). */
  netStatus(model: string): Promise<NetView | null>;
  commands(): Promise<OmpCommand[]>;
  /** The engine's own on/off choices for native skills. Only beside the Rust app (LUCID_COMPANION). */
  nativeSkillOverrides(): Promise<Record<string, boolean>>;
  skills(): Promise<SkillView[] | null>;
  /** P-GATE.2 (ADR-0853): program code for omp that LUCID does not use, and the note when it is new. */
  leftOut(): Promise<LeftOutView | null>;
  leftOutTold(): Promise<unknown>;
  // P-SKILL.4 (ADR-0097): the directory's per-skill management menu (all confined, all additive).
  skillInspect(name: string): Promise<SkillInspectView | null>;
  skillRescan(name: string): Promise<SkillRescanView | null>;
  skillRemove(name: string): Promise<SkillRemoveView | null>;
  // P-SKILL.5 (ADR-0101): analyze recent work → candidate skills; draft = codify one through the gate.
  skillStudioAnalyze(window: "today" | "week"): Promise<SkillStudioAnalyzeView | null>;
  skillStudioDraft(candidate: SkillCandidateView): Promise<SkillImportResult | null>;
  // P-KB.2b (ADR-0099/0100): compiled-KB ingest / retrieve / page-graph.
  kbIngest(doc: { sourcePath: string; title: string; text: string }): Promise<KbIngestResultView | null>;
  kbRetrieve(query: string, mode: "vector" | "compiled" | "hybrid"): Promise<KbRetrieveResultView | null>;
  kbGraph(kgId?: string): Promise<KbGraphView | null>;
  kbPage(kgId: string, pageId: string): Promise<KbPageView | null>;
  // P-KGPACK.2 (ADR-0205): the named-KG picker. list = all KGs + active; create/rename/activate return the
  // refreshed list (with an optional `error` on validation failure). A no-arg kbGraph reads the active
  // KG; explicit graph/detail reads stay bound to their requested KG even if the picker changes.
  kbList(): Promise<KgListView | null>;
  // P-KGUI.3 (ADR-0336): page count per KG, for the Personalization stat tiles. Its own call rather than a
  // field on kbList, because each KG is a separate DuckDB file: this costs one open per KG the first time,
  // so the card paints from kbList and fills these in afterwards. An ABSENT key means "not known", which
  // the tiles render as a dash; a fabricated 0 would read as "this graph is empty".
  kbCounts(): Promise<Record<string, number> | null>;
  kbCreate(name: string): Promise<KgListView | null>;
  kbRename(kgId: string, name: string): Promise<KgListView | null>;
  kbActivate(kgId: string): Promise<KgListView | null>;
  // P-KGPACK.3 (ADR-0205): seed a KG from a folder. `name` creates + names a new KG at ingest; otherwise
  // `kgId` (or the active KG) receives the documents. Gated fail-closed server-side.
  kbIngestBatch(input: { path: string; name?: string; kgId?: string }): Promise<KbIngestStartView | null>;
  kbIngestStatus(jobId?: string): Promise<KbIngestJobView | null>;
  kbIngestCancel(jobId?: string): Promise<{ ok: boolean } | null>;
  // P-KGPACK.4 (ADR-0205): export a KG as a .lkgpack; import one (integrity + origin verified, re-scanned
  // fail-closed, installed read-only + untrusted).
  kbPackExport(input: { kgId: string; dest: string; author?: string; version?: string; role?: string; description?: string }): Promise<KbPackExportView | null>;
  kbPackImport(input: { path: string }): Promise<KbPackImportView | null>;
  // P-KGMARKET.4 (ADR-0206): download a signed .lkgpack.zip URL and install it through the gate (read-only).
  kbPackInstallFromUrl(url: string): Promise<KbPackImportView | null>;
  // KG4 (ADR-0710): the crafting table. targets = every KG with its page count (null = not known) and the active id;
  // draft = new idea pages for the goal (typed, plus staged attachment ids), nothing stored; refine = the draft
  // reshaped by the user's instruction; commit = the clean pages stored untrusted (slug -> page_id). A missing kgId
  // means the active KG; a read-only KG is refused. A refusal carries the engine's reason.
  kgwTargets(): Promise<KgwTargets | null>;
  kgwDraft(input: { kgId?: string; goal: string; attachments?: string[] }): Promise<KgwReply<KgDraft>>;
  kgwRefine(input: { kgId?: string; draft: KgDraft; instruction: string }): Promise<KgwReply<KgDraft>>;
  kgwCommit(input: { kgId?: string; draft: KgDraft }): Promise<KgwReply<KgwCommitView>>;
  // KG5/KG7: the Knowledge World's images and music. Upload sends the raw file bytes (typed by the engine from the
  // bytes alone); assets lists them newest first ([] when the engine does not answer); assetUrl is an <img>/<audio>
  // src carrying the UI token; music composes a track with ElevenLabs and stores it. A refusal carries the reason.
  kgwAssetUpload(file: Blob, kind: KgwAssetKind, name: string, origin?: "upload" | "painted"): Promise<KgwReply<KgwAsset>>;
  kgwAssets(kind?: KgwAssetKind): Promise<KgwAsset[]>;
  kgwAssetUrl(id: string): string;
  kgwAssetRemove(id: string): Promise<KgwReply<{ removed: boolean }>>;
  kgwMusic(input: { prompt: string; seconds: number; instrumental: boolean }): Promise<KgwReply<KgwAsset>>;
  // KG8: a chat export (.zip or .json) uploaded from the browser build; the reply is the saved path for kbIngestBatch.
  kgwChatFile(file: Blob, name: string): Promise<KgwReply<{ path: string }>>;
  // KG5: the /api/system load verdict alone, for cheap polling. Null when the engine does not answer.
  kgwSystem(): Promise<KgwSystemView | null>;
  // KG11 (ADR-0716): grooming while a lure or rod is forged. start = one background pass (refused with the engine's
  // reason: unknown or read-only target, no source, a web page under CUI lockdown, a groom already running); status and
  // result are null for an unknown or expired job; commit stores only the accepted proposal ids; active = the running
  // job, else the newest finished one that still has finds to review (it survives a world reopen).
  kgwGroomStart(req: KgwGroomStart): Promise<{ jobId: string } | { error: string }>;
  kgwGroomStatus(jobId: string): Promise<KgwGroomStatusView | null>;
  kgwGroomCancel(jobId: string): Promise<{ ok: boolean }>;
  kgwGroomResult(jobId: string): Promise<KgwGroomProposals | null>;
  kgwGroomCommit(req: { jobId: string; accept: string[] }): Promise<KgwGroomCommitView | { error: string }>;
  kgwGroomActive(): Promise<KgwGroomStatusView | null>;
  // P-PLUGINS.2 (ADR-0462): install (every gate fail-closed), run, stop and remove `.lplugin` plugins.
  pluginsList(): Promise<PluginsListView | null>;
  pluginsInstallFromUrl(url: string, expectId: string): Promise<PluginInstallView | null>;
  // P-PLUGINS.7 (ADR-0505): a private install from a picked file, in two explicit steps.
  pluginsInspectFile(path: string): Promise<PluginFileInspectView | null>;
  pluginsInstallFile(input: { path: string; sha256: string; acceptUnsigned: boolean }): Promise<PluginInstallView | null>;
  /** ADR-0541: install an add-on this build offers; the engine refuses any id its add-ons index does not name. */
  pluginsInstallOffered(id: string): Promise<PluginInstallView | null>;
  pluginsStart(id: string): Promise<PluginStartView | null>;
  pluginsStop(id: string): Promise<PluginActionView | null>;
  /** keepData defaults to true: the plugin's data dir survives unless the user asks to delete it. */
  pluginsUninstall(id: string, keepData?: boolean): Promise<PluginActionView | null>;
  pluginsLicense(id: string): Promise<PluginLicenseView | null>;
  /** P-WORLDS.HEAL1: every recorded purchase against the disk (waits for the engine's startup self-heal). */
  pluginsHealth(): Promise<PluginHealthView | null>;
  /** P-WORLDS.HEAL1: the engine restores one id (or, with none, every recorded one) from its backup, through every
   *  install gate, then answers the health report. */
  pluginsRestore(id?: string): Promise<PluginHealthView | null>;
  /** P-MARKET.AUTH2 (ADR-0684): the engine custody of the store sign-in (market_auth.engineCustody). Null / false
   *  when the engine does not answer or refuses. The refresh token goes in with marketAuthPut and never comes back. */
  marketAuthGet(): Promise<{ view: AuthView | null } | null>;
  marketAuthPut(record: TokenRecord): Promise<boolean>;
  marketAuthClear(): Promise<boolean>;
  marketAuthRenew(o: { apiKey: string; skewMs: number }): Promise<RenewReply | null>;
  /** P-MARKET.AUTH2: the world receipts held by the engine (`{ [worldId]: at }`), null when it does not answer. */
  marketReceipts(): Promise<Record<string, number> | null>;
  marketReceiptsPut(patch: { set?: Record<string, number>; drop?: string[] }): Promise<boolean>;
  /** ADR-0648 (Lucid Agent Worlds): the installed worlds (empty when the engine does not answer). */
  worldsList(): Promise<InstalledWorld[]>;
  /** Install a SIGNED world package file the user picked (an export from another machine). */
  worldImport(bytes: ArrayBuffer, filename: string): Promise<{ ok: boolean; world?: InstalledWorld; error?: string }>;
  /** A download link for an installed world's original signed package (an attachment). It carries the UI token
   *  as `?t=` (like previewServeUrl), because a download link cannot set a header. */
  worldExportUrl(id: string): string;
  worldUninstall(id: string): Promise<boolean>;
  /** P-WORLDS.UPDATE1 (ADR-0685): the world updates already announced ("<id>@<version>", engine settings); null when
   *  the engine did not answer. */
  worldUpdateNotices(): Promise<string[] | null>;
  /** Replace the announced keys (the engine sanitizes and bounds them). */
  setWorldUpdateNotices(keys: string[]): Promise<string[] | null>;
  /** P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698): the renderer preferences the engine keeps (key -> stored
   *  string, ui_pref_keys.ts); null when the engine did not answer. */
  uiPrefs(): Promise<Record<string, string> | null>;
  /** Set one kept preference (`value` null removes it); the preferences now kept, or null when refused. */
  setUiPref(key: string, value: string | null): Promise<Record<string, string> | null>;
  /** ADR-0542: the last dev-to-release cleanup the user has not seen yet (null when none), and marking it seen. */
  releaseCleanup(): Promise<ReleaseCleanupView | null>;
  releaseCleanupAck(): Promise<boolean | null>;
  // P-CMD.1 (ADR-0146): user-authored "/" slash commands (workspace .omp/commands/). Create validates +
  // scans fail-closed server-side. `list` = stored commands; `create` returns the persisted command or errors.
  userCommands(): Promise<UserCommand[]>;
  userCommandCreate(command: UserCommand): Promise<{ ok: boolean; command?: UserCommand; errors?: string[]; blocked?: boolean; reason?: string } | null>;
  userCommandDelete(name: string): Promise<{ deleted: boolean } | null>;
  // P-SKILL.1 (ADR-0045): import dropped .md skill files - each is scanned at the gate; clean ones are
  // written under .omp/skills/, flagged ones are held for Security-panel review.
  skillImport(files: { name: string; content: string }[]): Promise<{ results: SkillImportResult[] } | null>;
  // P-IDE.2: set/clear the active bundled skill (its trusted prompt rides the user-turn preamble).
  setActiveSkill(name: string, prompt: string): Promise<{ active: string } | null>;
  clearActiveSkill(): Promise<{ active: string } | null>;
  // P-IDE.3: record a skill activation as telemetry (metadata only).
  skillActivated(command: string, name: string, source: "bundled" | "project" | "task"): Promise<unknown>;
  sessions(spokes?: boolean): Promise<SessionList | null>;
  /** P-SESS-SEARCH.1: title, model, spoke name, and conversation text; `spokes` shows spoke sessions. */
  searchSessions(q: string, spokes: boolean): Promise<SessionSearch | null>;
  // P-PERF.4: tail-first transcript page - `limit` returns only the last N messages (+ the true total).
  // P-RESUME.1 (ADR-0171): user messages carry their `turn` ordinal; `steps` is the restored agent
  // activity (thinking/tool/failure groups) recorded in the lucid-steps sidecar, keyed by that ordinal.
  sessionMessages(id: string, limit?: number): Promise<{ messages: { role: string; text: string; turn?: number }[]; total: number; userTotal?: number; steps?: RestoredTurn[] } | null>;
  /** P-SWITCH.1 (ADR-0403): what would stop if Main switched sessions now (null = nothing), and the
   *  session Main holds. Null when the engine did not answer. */
  sessionBusy(): Promise<{ busy: string | null; sessionId: string | null } | null>;
  /** Load `id` into Main. While Main is busy the engine refuses (`busy` carries its reason) unless `force`,
   *  the user's explicit "stop it and switch". */
  resumeSession(id: string, opts?: { force?: boolean }): Promise<SessionSwitchResult>;
  deleteSession(id: string): Promise<{ ok: boolean; error?: string }>;
  clearIngestSessions(): Promise<{ ok: boolean; cleared: number } | null>; // P-KG-INGEST.2: bulk-delete ingest throwaways
  // P-SESS-ARCHIVE.1 (ADR-0517): archive / restore, the Archived group, the auto-archive rule.
  archiveSession(id: string): Promise<{ ok: boolean; error?: string } | null>;
  restoreSession(id: string): Promise<{ ok: boolean; restored: boolean; error?: string } | null>;
  archivedSessions(): Promise<{ sessions: SessionInfo[] } | null>;
  archivePolicy(set?: ArchivePolicyView): Promise<ArchivePolicyState | null>;
  archiveNow(): Promise<ArchiveRunView | null>;
  // P-SESSXFER.1 (ADR-0682): offline history export/import (UI token only). Null = the engine did not answer.
  historyTransferInfo(): Promise<HistoryTransferInfo | null>;
  exportHistory(scope: HistoryExportScope, marking: string, includeImages: boolean): Promise<HistoryExportView | null>;
  importHistory(file: string): Promise<HistoryImportView | null>;
  /** Same refusal rule as resumeSession. */
  newSession(opts?: { force?: boolean }): Promise<SessionSwitchResult>;
  setZoom(factor: number): void;
  // settings + provider auth
  getSettings(): Promise<ProfileSettings | null>;
  saveUsername(username: string): Promise<ProfileSettings | null>;
  // Corporate email = attribution identity (ADR-0030). Save email (and/or username) together.
  saveProfile(p: { username?: string; email?: string }): Promise<ProfileSettings | null>;
  // User skips the email prompt → attribute by workstation hostname instead (recorded, traceable).
  skipEmail(): Promise<ProfileSettings | null>;
  // ADR-0088/0089 (P-ROLE.1/.1b): persist the onboarding role + the first-run-tour replay guard.
  saveRole(role: UserRole): Promise<ProfileSettings | null>;
  setTourSeen(seen: boolean): Promise<ProfileSettings | null>;
  // P-WHATSNEW.1 (ADR-0686): record the version whose What's new notes were seen (engine settings, durable).
  setWhatsNewSeen(version: string): Promise<ProfileSettings | null>;
  // P-GOVCUI.1: persist the first-run Government/CUI answer (so the gov onboarding step asks exactly once).
  setGovconCui(govconCui: boolean): Promise<ProfileSettings | null>;
  // P-THEME.1: persist the chosen app theme id ("" clears it back to following the OS preference).
  setTheme(theme: string): Promise<ProfileSettings | null>;
  // Enterprise-managed policy (read-only; placed by admins via GPO/MDM).
  managed(): Promise<ManagedPolicy | null>;
  // P-IDE.1c: China-origin model data-sovereignty acknowledgment gate.
  chinaAck(): Promise<{ acknowledged: boolean } | null>;
  setChinaAck(acknowledge: boolean): Promise<{ acknowledged: boolean } | null>;
  // Third-party / non-U.S. / custom "More providers" acknowledgment gate (mirrors chinaAck).
  thirdPartyAck(): Promise<{ acknowledged: boolean } | null>;
  setThirdPartyAck(acknowledge: boolean): Promise<{ acknowledged: boolean } | null>;
  // ADR-0219: per chat-session CUI vs Search mode (defaults to the ACTIVE session when no id is given).
  sessionMode(id?: string): Promise<{ id: string; mode: "cui" | "search" } | null>;
  setSessionMode(mode: "cui" | "search", id?: string): Promise<{ id: string; mode: "cui" | "search" } | null>;
  // ADR-0221: BYO-embeddings config for semantic knowledge search.
  embeddingsConfig(): Promise<{ config: EmbeddingsConfigView | null; active: boolean } | null>;
  /** `confirm` in the answer: nothing is saved until the same call says yes to that host and key. */
  setEmbeddingsConfig(config: EmbeddingsConfigView | null, yes?: { origin: string; vaultRef: string } | null): Promise<{ config: EmbeddingsConfigView | null; active: boolean; error?: string; confirm?: { origin: string; vaultRef: string } } | null>;
  embeddingsTest(input: { baseUrl: string; model: string; authKind: string; headerName?: string; secret?: string }): Promise<{ ok: boolean; dim?: number; error?: string } | null>;
  embeddingsReindex(): Promise<{ ok: boolean; kgs?: number; pages?: number; stored?: number; error?: string } | null>;
  // P-MEET.1: the Meetings panel's view of the loopback Lucid Meeting Hub (reads, plus marking an action item
  // done). The engine holds the pairing bearer; the renderer only ever sees rows. `meetingsPair` is the one call that
  // returns a secret, and ONLY so the renderer can hand it to the OS vault (credStore is main-only).
  meetings(query?: { limit?: number; offset?: number; q?: string }): Promise<MeetingsView | null>;
  meetingDetail(file: string): Promise<{ ok: boolean; locked: boolean; meeting: MeetingDetailView | null; error: string | null } | null>;
  meetingTodoMark(id: string, done: boolean): Promise<{ ok: boolean; todo: MeetingTodoView | null; error: string | null } | null>;
  meetingsPair(code: string): Promise<{ ok: boolean; error: string | null; token: string; vaultRef: string } | null>;
  auth(): Promise<AuthStatus | null>;
  /** P-GUIDE.1/.2: guide id (provider id or "choosing") -> absolute path of the bundled advisor guide
   *  (served into the Preview panel by path). Missing files are omitted server-side. */
  guides(): Promise<Record<string, string> | null>;
  arcadeGames(): Promise<Record<string, string> | null>;
  saveKey(env: string, key: string): Promise<AuthStatus | null>;
  /** P-PROV.3: `code` is set for show-the-code brokers (the one-time code the user types on the provider's
   *  page); `url` is empty when a device broker printed a URL outside its allowlist. */
  oauthLogin(oauthId: string, promptAnswer?: string): Promise<{ started: boolean; url: string; output: string; code?: string } | null>;
  /** Issue #722: the exact warning a risk-gated sign-in (Antigravity CLI) asks the user to accept, from omp. */
  oauthLoginWarning(oauthId: string): Promise<OauthLoginWarning | null>;
  /** Issue #722: start a risk-gated sign-in AFTER the user ticked "I accept the risk". The engine refuses the
   *  request without that flag; the reason comes back in `error`. */
  oauthLoginAccepted(oauthId: string): Promise<KgwReply<{ started: boolean; url: string; output: string; code?: string }>>;
  oauthLogout(oauthId: string): Promise<AuthStatus | null>;
  /** Sign out of ALL OAuth providers at once (clears orphaned/unreachable logins too). Returns refreshed status. */
  oauthLogoutAll(): Promise<AuthStatus | null>;
  /** Device-authorization flow: forward a code the user copied from the provider's page to the broker's stdin. */
  oauthCode(oauthId: string, code: string): Promise<{ sent: boolean; reason?: string } | null>;
  /** P-AUTH.RELOGIN1 (ADR-0640): forget the model a lost sign-in displaced (restored, or the user kept another). */
  reloginRestored(oauthId: string): Promise<boolean | null>;
  // AskSage gov gateway (ADR-0007)
  asksage(): Promise<{ configured: boolean; base: string; only: boolean; limit: number; datasets: string[]; queryModel: string; persona: string } | null>;
  saveAsksage(opts: { baseUrl?: string; only?: boolean; limit?: number; datasets?: string[]; queryModel?: string; persona?: string }): Promise<{ configured: boolean; base: string; only: boolean; limit: number; datasets: string[]; queryModel: string; persona: string } | null>;
  asksageTokens(): Promise<{ used: number; remaining: number | null; limit: number } | null>;
  asksageDatasets(): Promise<string[] | null>;
  asksagePersonas(): Promise<{ id: string; description: string }[] | null>;
  applyPersona(id: string | null): Promise<{ applied?: boolean; cleared?: boolean; scan?: { ok: boolean; reason?: string; findings: number } } | null>;
  // headroom token-compression proxy (opt-in, on-device)
  headroom(): Promise<HeadroomStatus | null>;
  setHeadroom(enabled: boolean): Promise<HeadroomStatus | null>;
  // P-TRIV.3 (ADR-0176): executive Trivia Wire intel news
  intelNews(): Promise<IntelNewsView | null>;
  // personalization knowledge graph (opt-in, encrypted - ADR-0010/0012)
  personal(): Promise<PersonalStatus | null>;
  personalEnable(enabled: boolean): Promise<PersonalStatus | null>;
  personalAiExtract(enabled: boolean): Promise<PersonalStatus | null>;
  personalSetup(passphrase: string): Promise<{ ok: boolean; error?: string } | null>;
  personalUnlock(passphrase: string): Promise<{ ok: boolean; error?: string } | null>;
  personalLock(): Promise<PersonalStatus | null>;
  // P-KGPASS.1 (ADR-0455): change the main or CUI store's passphrase (the store must be unlocked)
  personalChangePassphrase(which: "main" | "cui", current: string, next: string): Promise<{ ok: boolean; error?: string } | null>;
  // P-KGBIO.1 (ADR-0454): device unlock (desktop app only; null / unsupported in a plain browser)
  kgDeviceStatus(): Promise<KgDeviceStatus | null>;
  kgDeviceEnroll(passphrase: string, opts?: { autoUnlock?: boolean; companion?: boolean }): Promise<KgDeviceReply>;
  kgDeviceUnlock(): Promise<KgDeviceReply>;
  kgDeviceAuto(on: boolean): Promise<boolean>;
  kgDeviceForget(): Promise<boolean>;
  onKgDeviceUnlocked(cb: (r: KgDeviceReply & { label?: string | null }) => void): void;
  personalScope(scope: PersonalScopeView): Promise<PersonalStatus | null>;
  // P9.5a: the isolated CUI store's own setup / unlock / lock
  personalCuiSetup(passphrase: string): Promise<{ ok: boolean; error?: string } | null>;
  personalCuiUnlock(passphrase: string): Promise<{ ok: boolean; error?: string } | null>;
  personalCuiLock(): Promise<PersonalStatus | null>;
  // P9.5b: audited migration of legacy cui out of the main store + records destruction
  personalCuiMigrate(): Promise<{ ok: boolean; error?: string; moved?: number; entities?: number } | null>;
  personalCuiDestroy(): Promise<{ ok: boolean; error?: string; destroyed?: boolean; facts?: number } | null>;
  personalGraph(scope?: PersonalScopeView): Promise<PersonalGraphData | null>;
  personalForget(factId: string): Promise<{ ok: boolean } | null>;
  // P-KG-REL.1 (ADR-0075): user-authored relationship between two existing, visible nodes.
  personalRelate(from: string, to: string, relation?: string): Promise<{ ok: boolean; error?: string; id?: string } | null>;
  personalUnrelate(from: string, to: string, relation?: string): Promise<{ ok: boolean; error?: string; removed?: number } | null>; // P-KG-REL.3
  // P9.7: import a ChatGPT / Claude / Gemini data export (folder, .json, or .zip) into the active
  // compartment, through the fail-closed gate. `model` runs the richer LLM extractor (capped).
  // P-KG-INGEST.1: starts a BACKGROUND import job (returns a jobId); poll status + cancel below.
  personalImport(path: string, model?: boolean): Promise<PersonalImportStart | null>;
  personalImportStatus(jobId?: string): Promise<PersonalImportJob | null>;
  personalImportCancel(jobId?: string): Promise<{ ok: boolean } | null>;
  // P-IMP.2: read-only pre-import estimate (counts) for the AI-mode token/time warning.
  personalImportEstimate(path: string): Promise<PersonalImportEstimate | null>;
  // P-IDE.5: in-app editor - read a workspace file, and save the buffer THROUGH the scanner gate.
  chatFileLink(href: string, laneId?: string): Promise<ChatLink | null>;
  chatMediaUrl(href: string, link: Extract<ChatLink, { media: string }>, laneId?: string): string;
  editorRead(path: string): Promise<EditorReadResult | null>;
  editorSave(opts: { path: string; content: string; baseSha?: string; overwrite?: boolean }): Promise<EditorSaveResult | null>;
  // P9.4: audited Obsidian vault export + NARA-aligned CUI archive
  personalExportVault(opts: { scopes?: string[]; dest?: string; reviewer?: string }): Promise<ExportSummary | null>;
  personalCuiArchive(opts: { dest?: string; reviewer?: string }): Promise<ExportSummary | null>;
  personalExports(): Promise<ExportEvent[] | null>;
  // workspace (folder the agent works in; local or cloned remote)
  workspace(): Promise<WorkspaceInfo | null>;
  setWorkspace(path: string): Promise<WorkspaceInfo | null>;
  cloneWorkspace(url: string, pat?: string): Promise<WorkspaceInfo | null>; // pat: the general Settings git token (ADR-0216), sent as patSaved (P-FLEET.L21)
  /** Remove one folder from the recents list (does NOT change the active workspace, so no respawn). */
  removeRecentWorkspace(path: string): Promise<WorkspaceInfo | null>;
  // P-WSSETUP: the workspace-initialization offer - profile the current folder, scaffold the
  // .agents framework, or record a dismissal so the popup never re-asks for this folder.
  workspaceSetupProfile(): Promise<WorkspaceProfile | null>;
  agentsInit(purpose: WorkspacePurpose, scan: boolean): Promise<AgentsInitResult | null>;
  workspaceSetupDismiss(): Promise<{ asked: boolean } | null>;
  /** Native OS folder dialog in Electron (null in a plain browser). `title`/`buttonLabel` let each
   *  caller label its own dialog, so every folder pick is the real Explorer/Finder window. */
  pickFolder(opts?: PickFolderOpts): Promise<string | null>;
  /** P-FS.2 (ADR-0265): native OS folder dialog via the LOCAL backend when the GUI runs in a plain
   *  browser (LucidAgentIDE.bat / lucid.exe + default browser). The server runs on the same machine
   *  (loopback bind), so it opens the real Explorer / Finder / zenity dialog itself. `supported:false`
   *  (or null: request failed) = fall back to the in-app browser; `supported:true, path:null` = the
   *  user CANCELED, never re-prompt. */
  pickFolderNative(opts?: PickFolderOpts): Promise<NativePickResult | null>;
  // P-NETWL.1 (ADR-0106): native FILE picker + OS-encrypted credential vault. All Electron-only; in a plain
  // browser pickFile/credList resolve null/[] and credStore reports the vault as unavailable (fail-closed).
  pickFile(opts?: { title?: string; filters?: { name: string; extensions: string[] }[] }): Promise<string | null>;
  credStore(input: { ref?: string; kind: string; secret: string; label?: string; host?: string; expiresAt?: number; rotationIntervalDays?: number }): Promise<CredMetaView | { error: string }>;
  credStoreFile(input: { kind: string; label?: string; expiresAt?: number; rotationIntervalDays?: number }): Promise<CredMetaView | { error: string } | null>;
  // P-KEYS.2 (ADR-0107): rotate a stored secret in place (same ref) by paste or file.
  credRotate(input: { ref: string; secret: string; expiresAt?: number }): Promise<CredMetaView | { error: string }>;
  credRotateFile(input: { ref: string }): Promise<CredMetaView | { error: string } | null>;
  credList(): Promise<CredMetaView[]>;
  // security review CRED-DELETE-ENGINE-DOWN: an { error } means the credential was NOT removed.
  credDelete(ref: string): Promise<{ deleted: boolean } | { error: string }>;
  credEncryptionAvailable(): Promise<boolean>;
  // P-SECRET-INTAKE.1 (ADR-0476): the agent-triggered secret dialog (UI token). A value goes IN only; every
  // answer is metadata (ref, kind, label, env name, last-4).
  secretPending(): Promise<SecretRequestView[]>;
  /** `confirmReplace`: the user confirmed replacing the entry already saved under the request's ref. */
  secretSubmit(id: string, value: string, confirmReplace: boolean): Promise<SecretCallResult>;
  /** The engine reads the picked file itself (Electron's native picker returns a path). */
  secretSubmitFile(id: string, path: string, confirmReplace: boolean): Promise<SecretCallResult>;
  secretCancel(id: string): Promise<boolean>;
  /** Open the user-only text file in the OS editor; the path is for the dialog only. */
  secretFallback(id: string, confirmReplace: boolean): Promise<{ ok: true; path: string } | { ok: false; error: string }>;
  /** Wait until the text file was saved, read, wiped and deleted. */
  secretFallbackWait(id: string): Promise<SecretCallResult>;
  secretManagerInfo(): Promise<{ enterprise: boolean; note: string } | null>;
  secretManagerRecord(input: { answer: SecretManagerAnswer; name?: string; config?: Record<string, string> }): Promise<SecretManagerOutcome | null>;
  /** P-VAULT-DEST.1 (ADR-0478): one engine vault route (/api/vault/destinations*, /push, /pull, /list); GET
   *  when `body` is undefined. Answers the route's own `{ ok, data }` / `{ ok: false, error }`; `T` is the
   *  route's documented data shape. Responses carry metadata only, never a secret value. */
  vaultDest<T>(path: string, body?: unknown): Promise<{ ok: boolean; data?: T; error?: string }>;
  // P-NETWL.2 (ADR-0106): curated network-whitelist CRUD (persisted server-side; non-secret).
  whitelistList(): Promise<WhitelistEntryView[]>;
  whitelistUpsert(entry: Partial<WhitelistEntryView>): Promise<WhitelistEntryView | null>;
  whitelistRemove(id: string): Promise<void>;
  // P-NETWL.5 (ADR-0108): the egress posture (allow-all + web-search toggles; managedLocked when enterprise-forced).
  whitelistPosture(): Promise<EgressPostureView>;
  setWhitelistPosture(patch: { allowAll?: boolean; allowWebSearch?: boolean }): Promise<EgressPostureView | null>;
  // P-PREVIEW.1 (ADR-0096): capture the preview region (window capturePage, cropped) → PNG data URL.
  // Electron-only; resolves null in a plain browser (no capturePage).
  capturePreview(rect: { x: number; y: number; width: number; height: number }): Promise<string | null>;
  // P-PREVIEW.3b (ADR-0096): may this remote URL load in the preview iframe? True only if the egress
  // allow-list (honoring the managed ceiling) already approves the site; else it stays gated.
  previewEgressAllows(url: string): Promise<boolean>;
  // P-IMG.1 (ADR-0208): stage a chat image into the preview panel — writes a self-contained wrapper HTML and
  // returns its path (for onPreviewAvailable), or null if the image failed the strict gate.
  previewImage(dataUrl: string): Promise<{ path: string } | null>;
  // P-PREVIEW.4 (ADR-0096): a local file's content for the iframe's srcdoc (file:// can't load from an http
  // origin). Returns the HTML, or null if the path isn't a readable local previewable file.
  previewFile(path: string): Promise<string | null>;
  // P-PREVIEW-PWA.4 (ADR-0335): true when `path` would actually render. The /serve route answers a failed
  // preview with HTTP 200 and a human-readable HTML body, so the client cannot tell a rendered app from a
  // rendered failure; this is that missing signal, and it costs one `stat` (no read, no asset inlining).
  previewProbe(path: string): Promise<boolean>;
  // P-PREVIEW-CURTAIN.1 (ADR-0621): the same probe with its detail (kind, size, HTTP status) for the loading
  // curtain. `remote` asks the engine to reach a LOOPBACK URL (a dev server). Fail-closed: no answer reads
  // as { resolves: false }.
  previewProbeInfo(path: string, remote?: boolean): Promise<{ resolves: boolean; kind?: string; bytes?: number; status?: number; error?: string }>;
  // P-PREVIEW.4b (ADR-0096): the same-origin URL that SERVES a local file as a document with its own
  // per-frame CSP, for the iframe's `src`. Carries the transport token as a query param (an iframe src GET
  // can't set a header). Used instead of srcdoc so the previewed app's inline scripts actually run.
  previewServeUrl(path: string): string;
  // P-PREVIEW.3a-shot (ADR-0096): cache a PNG of the just-rendered preview desktop-side so the agent's
  // preview_screenshot tool can fetch it (capturePage is Electron-only + in the main process, unreachable
  // from omp). No-op if the store rejects it. The agent SEEING the shot needs the packaged/Electron app.
  cachePreviewShot(png: string): Promise<void>;
  // P-PREVIEW.6b (ADR-0153): the DOM-inspect relay. The renderer polls for the agent's next queued inspect
  // command, runs it on the sandboxed iframe (via the postMessage bridge), and posts the result back.
  previewInspectNext(): Promise<{ id?: string; command?: { selector?: string; what?: string }; none?: boolean } | null>;
  previewInspectResult(id: string, result: unknown): Promise<void>;
  // P-PREVIEW.7 (ADR-0179): Electron-app detection + USER-initiated external launch
  previewElectronDetect(path: string): Promise<{ electron: boolean; reasons: string[]; appDir: string; launchable: boolean; via: string | null } | null>;
  previewElectronLaunch(path: string): Promise<{ launched: boolean; via?: string; appDir?: string; reason?: string } | null>;
  // ── P-BROWSER.1 (wave 2): the agent-controlled visible browser window (BrowserFeature section) ──
  // Status feeds the floating browser pill; the pill's own Close button closes it.
  browserStatus(): Promise<BrowserStatusView | null>;
  // Latest capture as a data:image/png;base64 URL (null before the first shot) - the pill's auto
  // send-to-phone fetches it here rather than re-driving a capture.
  browserShot(): Promise<string | null>;
  browserClose(): Promise<void>;
  // Same close POST; the stop-the-turn half happens renderer-side (the pill calls stopTurn itself).
  browserStop(): Promise<void>;
  // P-TASK.5 (ADR-0180): live subagent activity behind the current session's delegation. P-VIZ.4 (ADR-0625):
  // with a lane id, that lane's session's runs instead.
  subagents(laneId?: string): Promise<{ runs: { name: string; done: boolean; lastAt: number; startedAt?: number; endedAt?: number; assignment: string; model: string | null; tools: number; steps: { kind: string; tool?: string; label: string }[] }[] } | null>;
  // P-SYSRES.1 (ADR-0182): system resource profile + guard verdict (types live in system_guard.ts)
  systemStatus(fresh?: boolean): Promise<SystemStatusView | null>;
  // CREATOR-0 (ADR-0279): this build's identity + which Creator surfaces exist. Null in an old backend.
  buildInfo(): Promise<BuildInfoView | null>;
  // CREATOR-0 (ADR-0283): normalized CPU/GPU/memory telemetry for the odometer rail (Creator build only).
  creatorResources(fresh?: boolean): Promise<CreatorResourcesView | null>;
  // CREATOR-0 (ADR-0282/0281): the integration registry + the local track library, in one payload.
  creatorStudio(): Promise<CreatorStudioView | null>;
  // CREATOR-0: mutate the library (import, review, remix, re-prompt, remove) and get the fresh view back.
  creatorLibrary(op: CreatorLibraryOp): Promise<{ ok: boolean; error?: string; view: CreatorStudioView | null }>;
  // CREATOR-0: playable bytes for one track (base64 + mime, like the TTS path).
  creatorTrackAudio(id: string): Promise<{ audioB64: string; mime: string; title: string } | null>;
  // CREATOR-0: save or remove one endpoint declaration. Refused server-side when it is not well formed.
  creatorEndpoint(input: { endpoint?: Record<string, unknown>; remove?: string }): Promise<{ ok: boolean; error?: string }>;
  // CREATOR-0: save or remove a remote monitoring target (a DGX Spark, a GPU VM).
  creatorTarget(input: { target?: Record<string, unknown>; remove?: string }): Promise<{ ok: boolean; error?: string }>;
  // CREATOR-1 (ADR-0292): probe one provider (or all) and get the refreshed registry + job list back.
  creatorProbe(providerId?: string): Promise<{ ok: boolean; error?: string; registry: CreatorStudioView | null }>;
  // CREATOR-1: request a stop. The job settles only when its runner confirms.
  creatorCancelJob(id: string): Promise<{ ok: boolean; error?: string }>;
  // CREATOR-IMG (ADR-0291): the model dropdown - a LIVE probe of the configured image server.
  creatorModels(): Promise<{ models: CreatorModelView[]; endpoint: string; note: string } | null>;
  // CREATOR-IMG: generate through the user's own workflow template, mixing prompt + named input images.
  creatorGenerateImage(input: CreatorGenerateInput): Promise<{ ok: boolean; error?: string; produced?: CreatorArtifactView[] }>;
  // CREATOR-IMG: the artifact grid, and one artifact's bytes as a data URL (inline display + preview).
  creatorArtifacts(): Promise<CreatorArtifactView[] | null>;
  creatorArtifactData(id: string): Promise<{ artifact: CreatorArtifactView; dataUrl: string } | null>;
  // CREATOR-IMG: store a renderer-encoded PNG (a meme, a markup export) with its provenance.
  creatorStoreArtifact(input: { kind: string; dataUrl: string; width: number; height: number; source: string; prompt?: string; model?: string }): Promise<{ ok: boolean; error?: string; artifact?: CreatorArtifactView }>;
  // CREATOR-IMG: the provider-free builders - a sprite sheet PNG plus sidecars, and an animated GIF.
  creatorBuildSheet(input: { frames: WireFrameView[]; name?: string; columns?: number; durationMs?: number }): Promise<{ ok: boolean; error?: string; artifact?: CreatorArtifactView; css?: string; manifest?: string }>;
  creatorBuildGif(input: { frames: WireFrameView[]; delayMs?: number | number[]; loop?: number }): Promise<{ ok: boolean; error?: string; artifact?: CreatorArtifactView }>;
  // CREATOR-2 (ADR-0286): open ONE track as an editable timeline (document + audio + waveform + the
  // alignment provenance note), and save the rendered edit back as a new library track. Everything
  // between those two calls happens in the renderer against the pure core - the server never sees a
  // half-finished edit.
  creatorEditorOpen(opts: { trackId: string; text?: string; buckets?: number }): Promise<{ ok: boolean; error?: string; session?: EditorSession } | null>;
  creatorEditorSave(opts: { trackId: string; doc: TimelineDoc; title: string; prompt?: string }): Promise<{ ok: boolean; error?: string; trackId?: string } | null>;
  // CREATOR-WHISTLE (ADR-0432): measure word timing in-process. The renderer posts a trackId only; the
  // 17 MB model never crosses to the sandbox. A refusal is the route's own named reason.
  creatorEditorAlign(opts: { trackId: string; text?: string; language?: string }): Promise<{ ok: boolean; error?: string; data?: EditorAlignData }>;
  // CREATOR-5 (ADR-0289): the mixer touches the server exactly twice - once to LIST which library tracks
  // can play together (plus the format the mix will run at, which the pane never guesses), once to
  // RENDER. Every level, pan, fade, and ramp in between is applied in the renderer against the same pure
  // core the render uses, so a control move is instant and no half-built graph ever crosses the wire.
  creatorMixerTracks(): Promise<MixerTracksPayload | null>;
  creatorMixerRender(opts: { graph: MixGraph; title: string; prompt?: string; primaryTrackId: string; applyHeadroom?: boolean }): Promise<RenderMixResult | null>;
  // CREATOR-3 (ADR-0287): a video or 3D render. Fail-closed at the boundary as well as at the server: a run
  // payload this build cannot read becomes a named refusal rather than a half-painted report, because the
  // pane's whole job is to say what was PROVEN and a malformed run proves nothing.
  creatorRender(opts: { kind: string; prompt: string; model?: string; negative?: string; seed?: number; width?: number; height?: number; workflow?: string; maxArtifacts?: number }):
    Promise<{ ok: boolean; error?: string; run?: PipelineRunView } | null>;
  // Creator free stack (dgx-avatar, HyperFrames, dgx-cad). Every call returns `{ ok, error }`; a CUI lockdown
  // refusal arrives as ok:false with an error starting "CUI lockdown:" plus the verdict in `cui`.
  creatorAvatarTemplates(endpointId: string, engine: AvatarEngine): Promise<CreatorCall<AvatarTemplatesView>>;
  creatorAvatarRender(input: CreatorAvatarRenderInput): Promise<CreatorCall<{ jobId: string; remoteJobId: string }>>;
  creatorAvatarJob(jobId: string): Promise<CreatorCall<AvatarJobStatusView>>;
  creatorHyperframesRender(input: { projectDir: string; format?: HyperframesFormat; quality?: HyperframesQuality }): Promise<CreatorCall<{ jobId: string }>>;
  // CREATOR-OPENFILM (ADR-0457): look / render a local film.html project; both settle through creatorOpenfilmJob.
  creatorOpenfilmLook(input: { projectDir: string; endpointId?: string; at?: number; range?: [number, number]; count?: number }): Promise<CreatorCall<{ jobId: string; note: string }>>;
  creatorOpenfilmRender(input: { projectDir: string; endpointId?: string; format?: OpenfilmFormat; fps?: number; fourK?: boolean; blur?: boolean }): Promise<CreatorCall<{ jobId: string; note: string }>>;
  creatorOpenfilmJob(jobId: string): Promise<CreatorCall<OpenfilmJobView>>;
  // CREATOR-DRIFT: CutWire Drift over its own localhost agent protocol. `since` narrows the activity feed
  // to entries newer than that seq; the token never crosses this bridge.
  creatorDriftStatus(since?: number): Promise<CreatorCall<DriftStatusView>>;
  creatorDriftCall(tool: string, args?: Record<string, unknown>): Promise<CreatorCall<DriftCallView>>;
  creatorDriftLibrary(input: { path: string; prompt?: string; label?: string }): Promise<CreatorCall<{ artifact: CreatorArtifactView; path: string }>>;
  creatorCadInspect(endpointId: string, name: string, bytes: ArrayBuffer): Promise<CreatorCall<CadInspectView>>;
  /** Without `approved` the route answers needsApproval; the pane shows the script and resends on Approve. */
  creatorCadModel(input: { endpointId: string; script: string; outputs: CadOutput[]; approved?: true }): Promise<CreatorCall<{ jobId?: string; result: CadModelResultView }>>;
  /** Artifact bytes (auth header required, so never a plain href). */
  creatorCadArtifact(endpointId: string, id: string): Promise<CreatorCall<{ blob: Blob; name: string }>>;
  creatorImportMailbox(): Promise<CreatorCall<{ imported: string[]; rejected: { file: string; reason: string }[] }>>;
  // Design suite: the pane pushes its document (no pixels) + agent manifest, pulls queued agent ops, and
  // stores exports. Vision ops reach dgx-vision through the engine's CUI gate; decompose/upscale are jobs.
  designPushState(input: { doc: DesignDoc; manifest: AgentManifest; thumbB64?: string }): Promise<CreatorCall<DesignStateAck>>;
  designPullOps(since: number): Promise<CreatorCall<DesignOpsPull>>;
  designAckOps(input: { seq: number; applied: number; errors: string[] }): Promise<CreatorCall<unknown>>;
  designExport(input: { kind: DesignExportKind; name: string; dataB64: string } | { kind: "hyperframes"; name: string; files: { path: string; dataB64: string }[] }): Promise<CreatorCall<DesignExportResult>>;
  visionCall(op: VisionOp, body: Record<string, unknown>): Promise<CreatorCall<unknown>>;
  visionJob(jobId: string): Promise<CreatorCall<VisionJobStatus>>;
  listDir(path?: string): Promise<FsList | null>; // in-app folder browser (works everywhere)
  revealPath(path: string): Promise<boolean>; // open a folder in the OS file manager (Electron only; false in browser)
  mutePreview(on: boolean): void; // P-PREVIEW.MUTE1: silence plugin and site frames in the Preview panel (Electron only)
  canRevealPath(): boolean; // whether the native shell can reveal a folder (Electron only)
  showInFolder(path: string): Promise<boolean>; // P-FSREVEAL.1: reveal a FILE highlighted in its parent folder (Electron only; false in browser)
  canShowInFolder(): boolean; // whether the native shell can reveal a file in its folder (Electron only)
  openExternal(url: string): Promise<boolean>; // open an http(s) URL in the OS browser (OAuth); false in browser → caller falls back to window.open
  /** P-RS-WINDOW.1 (ADR-0543): the Remote Spokes admin window at a minted panel URL. False when main refuses it,
   *  null outside Electron (the caller then opens a named browser tab). */
  openRemoteSpokesAdmin(url: string): Promise<boolean | null>;
  // P-INTERJECT.1/.2 (wave 2): mid-turn operator interjection - queue a note the running turn's agent
  // reads at its next tool boundary (target "master" or a laneId; the server enforces trim, the 4000-char
  // limit, and the 8-note-per-target cap). ADR-0414: `live` marks the user's own push, which the engine
  // refuses as `idle` when the turn is not running. Never rejects: a refusal resolves with the engine's
  // typed code + reason, and a transport failure with code "unreachable", so the caller can say which.
  interject(target: string, text: string, opts?: { live?: boolean; guest?: boolean }): Promise<InterjectResult>;
  /** P-LIVENESS.1 (ADR-0418): end only the processes the open call of `target` ("master" or a laneId)
   *  started; the agent gets a note and the turn continues. Null on transport failure. */
  stopCall(target: string): Promise<{ ok: boolean; stopped: string[]; reason: string } | null>;
  // -- P-RECOVER.1 (ADR-0385): self-recovery + incident reports ---------------------------------------
  /** The previous engine's master session, the current one, and the UNSEEN incidents. Null = unreachable. */
  recoveryState(): Promise<RecoveryStateView | null>;
  /** VERIFIED resume of `sessionId` (session/load must succeed). Null = no answer. */
  recoveryResume(sessionId: string): Promise<RecoveryResumeView | null>;
  /** In-place recovery of the master agent child (cancel, drop, respawn, reload the same session). */
  recoveryRecover(): Promise<RecoveryRecoverView | null>;
  /** One look at the engine for the recovery supervisor: never throws, bounded by a timeout. */
  engineProbe(): Promise<EngineProbe>;
  /** Every incident, newest first (malformed rows dropped). */
  incidents(): Promise<IncidentView[]>;
  /** The full redacted report markdown, or null. */
  incidentReport(id: string): Promise<string | null>;
  incidentSeen(id: string): Promise<boolean>;
  /** Settle an incident; `note` (<=300 chars) becomes one timeline event, redacted by the store. */
  incidentUpdate(id: string, outcome: IncidentOutcome, note?: string): Promise<IncidentView | null>;
  /** Electron main restarts the engine (refused while it answers, rate-limited). Null outside Electron. */
  restartEngine(): Promise<EngineRestartView | null>;
}

/** Non-secret metadata about a vault credential (P-NETWL.1, ADR-0106). No plaintext ever crosses this line;
 *  `last4` (P-KEYS.1, ADR-0107) is at most the last 4 chars, to identify a key without revealing it. */
export interface CredMetaView { ref: string; kind: string; label?: string; last4?: string; createdAt?: number; rotatedAt?: number; expiresAt?: number; rotationIntervalDays?: number }
// ADR-0221: BYO-embeddings config (non-secret; the key lives in the vault behind vaultRef).
export interface EmbeddingsConfigView { enabled: boolean; baseUrl: string; model: string; dim: number; authKind: "none" | "bearer" | "apikey"; headerName?: string; vaultRef?: string }

/** The egress posture (P-NETWL.5, ADR-0108): the two pre-checked toggles, whether an enterprise policy locks them, and
 *  `unreadable`: the network store files that could not be read, by path (while there is one, every site asks). */
export interface EgressPostureView { allowAll: boolean; allowWebSearch: boolean; managedLocked: boolean; unreadable: string[] }

/** A curated network-whitelist entry (P-NETWL.2, ADR-0106). Non-secret: `auth` holds only an opaque
 *  `vaultRef` into the credential vault, never the secret itself. Mirrors network_whitelist.ts WhitelistEntry. */
export interface WhitelistEntryView {
  id: string;
  kind: "domain" | "ip";
  pattern: string;
  zone: "internal" | "external";
  scope: "always" | "project" | "loop";
  project?: string | null;
  callBudget?: number | null;
  auth?: { kind: string; vaultRef: string; username?: string; header?: string; note?: string } | null;
  addedAt?: number;
}

/** Native shell injected by the Electron preload (window controls + crisp zoom). */
interface NativeShell {
  isElectron?: boolean;
  /** P-SANDBOX.15 (ADR-0396): the per-launch UI token from main over IPC ("" when refused). */
  token?(): string;
  setZoom?(factor: number): void;
  pickFolder?(opts?: PickFolderOpts): Promise<string | null>;
  capturePreview?(rect: { x: number; y: number; width: number; height: number }): Promise<string | null>;
  openExternal?(url: string): Promise<boolean>;
  openRemoteSpokesAdmin?(url: string): Promise<boolean>;
  revealPath?(path: string): Promise<boolean>;
  mutePreview?(on: boolean): Promise<void>;
  showInFolder?(path: string): Promise<boolean>; // P-FSREVEAL.1: reveal a file highlighted in its parent folder
  relaunch?(): Promise<void>; // P-LOCAL.3 polish: restart the app to apply local-provider changes
  restartEngine?(): Promise<EngineRestartView>; // P-RECOVER.1 (ADR-0385): main restarts an unreachable engine
  // P-VIZ.GPU1 (ADR-0651): read-only GPU facts (feature status, PCI ids, GL strings); gpu_probe.ts validates them.
  gpuInfo?(): Promise<unknown>;
  win?: { minimize(): void; toggleMaximize(): void; close(): void };
  // P-NETWL.1 (ADR-0106): native file picker + OS-encrypted credential vault (Electron-only).
  pickFile?(opts?: { title?: string; filters?: { name: string; extensions: string[] }[] }): Promise<string | null>;
  // P-ATTACH.1 (ADR-0598): the on-disk path of a dropped or picked File (webUtils.getPathForFile); "" when none.
  pathForFile?(file: File): string;
  // P-VAULT-UI.1 (ADR-0475): native save dialog; path, null on cancel, or { error }.
  saveTextFile?(opts: { title?: string; defaultName?: string; filters?: { name: string; extensions: string[] }[]; text: string }): Promise<string | { error: string } | null>;
  // P-ASKLUCID.9 (ADR-0600): copy an Ask Lucid edited image (main checks it is inside the managed folder).
  saveEditedImageAs?(path: string): Promise<string | { error: string } | null>;
  credStore?(input: { ref?: string; kind: string; secret: string; label?: string; host?: string; expiresAt?: number; rotationIntervalDays?: number }): Promise<CredMetaView | { error: string }>;
  credStoreFile?(input: { kind: string; label?: string; expiresAt?: number; rotationIntervalDays?: number }): Promise<CredMetaView | { error: string } | null>;
  credRotate?(input: { ref: string; secret: string; expiresAt?: number }): Promise<CredMetaView | { error: string }>;
  credRotateFile?(input: { ref: string }): Promise<CredMetaView | { error: string } | null>;
  credList?(): Promise<CredMetaView[]>;
  credDelete?(ref: string): Promise<{ deleted: boolean } | { error: string }>;
  credEncryptionAvailable?(): Promise<boolean>;
  // P-KGBIO.1 (ADR-0454): Windows Hello / Touch ID unlock of the knowledge graph (main holds the key path).
  kgDeviceStatus?(): Promise<KgDeviceStatus | null>;
  kgDeviceEnroll?(input: { passphrase: string; autoUnlock?: boolean; companion?: boolean }): Promise<KgDeviceReply>;
  kgDeviceUnlock?(): Promise<KgDeviceReply>;
  kgDeviceAuto?(on: boolean): Promise<boolean>;
  kgDeviceForget?(): Promise<boolean>;
  onKgDeviceUnlocked?(cb: (r: KgDeviceReply & { label?: string | null }) => void): void;
  // P-ATTN.1 (ADR-0781): a "Needs you" OS notification was clicked (main already focused the window).
  onAttentionOpen?(cb: (laneId: string) => void): void;
  /** Only in the Rust app's web view: this window is the second one beside it (companion.ts). */
  companion?: Companion;
}
declare global { interface Window { lucid?: NativeShell } }
const shell: NativeShell | undefined = typeof window !== "undefined" ? window.lucid : undefined;

// ADR-0024: the per-launch capability token. We echo it on every /api call so the server can tell the real
// renderer from a forged request. Read once at load; absent in a stray page (then calls are rejected,
// fail-closed). P-SANDBOX.15 (ADR-0396): under Electron it comes from the preload (main, over IPC), and a
// same-origin child frame (trainer.html) reads its parent's; only a standalone browser dev run still finds
// it in a <meta> tag the engine injects.
function readToken(): string {
  if (typeof document === "undefined") return "";
  try { const t = window.lucid?.token?.(); if (t) return t; } catch { /* no preload */ }
  try { if (window.parent !== window) { const t = (window.parent as Window).lucid?.token?.(); if (t) return t; } } catch { /* cross-origin parent */ }
  return (document.querySelector('meta[name="lucid-token"]') as HTMLMetaElement | null)?.content ?? "";
}
const TOKEN = readToken();
export const authHeaders = (extra?: Record<string, string>): Record<string, string> =>
  ({ ...(TOKEN ? { "x-lucid-token": TOKEN } : {}), ...extra });

/** Persist native skill governance; unlike fail-soft reads, a failed save must block the caller. */
export async function saveNativeSkillOverrides(overrides: Record<string, boolean>): Promise<void> {
  const response = await fetch("/api/skills", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ overrides }) });
  const result = await response.json() as { ok?: boolean; error?: string } | null;
  if (!response.ok || !result?.ok) throw new Error(result?.error || "Could not save native skill settings");
}

async function getData(path: string): Promise<any> {
  try { return (await (await fetch(path, { cache: "no-store", headers: authHeaders() })).json())?.data ?? null; } catch { return null; }
}
async function post(path: string, body: unknown): Promise<any> {
  try {
    const r = await (await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) })).json();
    if (r?.ok === true && typeof r.savedNote === "string") showSavedNote(r.savedNote);
    return r?.data ?? null;
  } catch { return null; }
}
let showSavedNote: (note: string) => void = () => {};
/** What the engine says beside the answer to a saved change: the running agent does not have it yet. */
export function onSavedNote(show: (note: string) => void): void { showSavedNote = show; }
/** KG4 (ADR-0710): a POST whose refusal reason must reach the user (post() keeps only `data`): the data on
 *  `{ ok: true, data }`, else the engine's `error`, else a generic "no answer". */
async function postReply<T>(path: string, body: unknown): Promise<KgwReply<T>> {
  const noAnswer: KgwReply<T> = { ok: false, error: "The engine did not answer. Try again in a moment." };
  try {
    const r = await (await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) })).json() as { ok?: unknown; data?: unknown; error?: unknown } | null;
    if (r?.ok === true && r.data != null) return { ok: true, data: r.data as T };
    return typeof r?.error === "string" && r.error ? { ok: false, error: r.error } : noAnswer;
  } catch { return noAnswer; }
}
/** KG5/KG8: a raw-bytes POST (the /api/worlds/import convention: a JSON content type, because the origin guard admits
 *  only that on a POST, and the route reads the body as bytes), answered like postReply. */
async function postBytesReply<T>(path: string, body: Blob, headers: Record<string, string>): Promise<KgwReply<T>> {
  const noAnswer: KgwReply<T> = { ok: false, error: "The engine did not answer. Try again in a moment." };
  try {
    const r = await (await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json", ...headers }), body })).json() as { ok?: unknown; data?: unknown; error?: unknown } | null;
    if (r?.ok === true && r.data != null) return { ok: true, data: r.data as T };
    return typeof r?.error === "string" && r.error ? { ok: false, error: r.error } : noAnswer;
  } catch { return noAnswer; }
}
/** KG5/KG7: unwrap `{ asset }` from an asset route's reply. */
function assetOf(r: KgwReply<{ asset: KgwAsset }>): KgwReply<KgwAsset> {
  return r.ok ? { ok: true, data: r.data.asset } : r;
}
/** P-WORLDS.UPDATE1: `{ announced: string[] }` from /api/worlds/update-notices, or null when the engine did not answer. */
function announcedOf(d: unknown): string[] | null {
  const a = d && typeof d === "object" && "announced" in d ? d.announced : null;
  return Array.isArray(a) ? a.filter((k): k is string => typeof k === "string") : null;
}
/** P-VIZ.PREFS1: `{ prefs: { [key]: string } }` from /api/ui/prefs (string values only), or null when the engine did
 *  not answer or refused. */
function prefsOf(d: unknown): Record<string, string> | null {
  const p = d && typeof d === "object" && "prefs" in d ? d.prefs : null;
  if (!p || typeof p !== "object" || Array.isArray(p)) return null;
  return Object.fromEntries(Object.entries(p).filter((e): e is [string, string] => typeof e[1] === "string"));
}
/** P-ASKLUCID.SPEED1: one Ask Lucid question as NDJSON: `phase` lines go to `onPhase`, the `reply` line is the
 *  answer. A refusal before the stream (a bad question, a refused file) arrives as plain JSON and is returned as
 *  is. Null when the engine cannot be reached or the stream ends without a reply. */
async function askLucidStream(body: Record<string, unknown>, onPhase: (phase: string, model?: string) => void): Promise<AskReplyView | null> {
  try {
    const res = await fetch("/api/ask-lucid", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ ...body, stream: true }) });
    if (!res.body || (res.headers.get("content-type") ?? "").includes("application/json")) return (await res.json())?.data ?? null;
    const reader = res.body.getReader();
    const dec = new TextDecoder();
    let buf = "";
    let reply: AskReplyView | null = null;
    const line = (s: string): void => {
      if (!s.trim()) return;
      let e: { type?: unknown; phase?: unknown; model?: unknown; data?: unknown };
      try { e = JSON.parse(s); } catch { return; }
      if (e.type === "phase" && typeof e.phase === "string") onPhase(e.phase, typeof e.model === "string" ? e.model : undefined);
      else if (e.type === "reply" && e.data && typeof e.data === "object") reply = e.data as AskReplyView; // the engine's own AskReply
    };
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buf += dec.decode(value, { stream: true });
      let nl: number;
      while ((nl = buf.indexOf("\n")) >= 0) { line(buf.slice(0, nl)); buf = buf.slice(nl + 1); }
    }
    line(buf);
    return reply;
  } catch { return null; }
}
/** P-SWITCH.1 (ADR-0403): the outcome of asking Main to open or start a session. `busy` (with `sessionId`,
 *  the session Main kept) and `heldBy` come only from the engine's 409 refusal; any other failure is a
 *  bare `ok: false`, which is NOT a completed switch (#460 case 4: the engine may still hold anything). */
export interface SessionSwitchResult { ok: boolean; busy?: string; sessionId?: string; heldBy?: { laneId: string; name: string } }
async function postSessionSwitch(path: string, body: unknown): Promise<SessionSwitchResult> {
  try {
    const r = await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    if (r.status === 409) {
      const j = await r.json().catch(() => null);
      // P-SWITCH.2 (ADR-0404): a live spoke holds the session; the caller attaches to it instead.
      if (typeof j?.heldBy?.laneId === "string") return { ok: false, heldBy: { laneId: j.heldBy.laneId, name: String(j.heldBy.name ?? "") } };
      return { ok: false, busy: typeof j?.busy === "string" && j.busy ? j.busy : "Main is busy", sessionId: typeof j?.sessionId === "string" && j.sessionId ? j.sessionId : undefined };
    }
    return { ok: r.ok };
  } catch { return { ok: false }; }
}
// P-RECOVER.1 (ADR-0385): recovery calls run exactly when the engine may be wedged, so each one is bounded;
// a hung request must end as "no answer", never as a supervisor that waits forever.
async function postTimed(path: string, body: unknown, ms: number): Promise<unknown> {
  try { return (await (await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body), signal: AbortSignal.timeout(ms) })).json())?.data ?? null; } catch { return null; }
}
async function getTimed(path: string, ms: number): Promise<unknown> {
  try { return (await (await fetch(path, { cache: "no-store", headers: authHeaders(), signal: AbortSignal.timeout(ms) })).json())?.data ?? null; } catch { return null; }
}
const PROBE_TIMEOUT_MS = 5_000;
/** P-SECRET-INTAKE.1 (ADR-0476): one store call of the secret dialog. Keeps the engine's refusal words and
 *  code (empty / refused / not-found / file / fallback) so the dialog can offer the text-file fallback. */
async function secretStore(path: string, body: unknown): Promise<SecretCallResult> {
  try {
    const res = await fetch(path, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    const j: unknown = await res.json();
    const data = j && typeof j === "object" && "data" in j ? j.data : null;
    if (j && typeof j === "object" && "ok" in j && j.ok === true && isSecretStoredView(data)) {
      return { ok: true, ref: data.ref, kind: data.kind, label: data.label, envName: data.envName, last4: data.last4 };
    }
    const error = j && typeof j === "object" && "error" in j && typeof j.error === "string" ? j.error : `the engine answered ${res.status}`;
    const code = j && typeof j === "object" && "code" in j && typeof j.code === "string" ? j.code : "refused";
    return { ok: false, error, code };
  } catch {
    return { ok: false, error: "the LUCID engine could not be reached", code: "unreachable" };
  }
}

/** Creator free stack: read the route's `{ ok, data, error }`, keep the server's refusal words (and the CUI
 *  verdict when the lockdown refused), and refuse a payload the pane cannot read instead of painting half. */
async function creatorCall<T>(path: string, init: { method?: string; body?: BodyInit; type?: string }, gate: (d: unknown) => d is T, unreachable: string): Promise<CreatorCall<T>> {
  try {
    const res = await fetch(path, { cache: "no-store", method: init.method ?? "GET", body: init.body, headers: authHeaders(init.type ? { "content-type": init.type } : {}) });
    const body = await res.json() as { ok?: unknown; error?: unknown; data?: unknown };
    const error = typeof body.error === "string" ? body.error : undefined;
    const data = body.data;
    const cuiRaw = data && typeof data === "object" && "cui" in data ? data.cui : undefined;
    const cui = cuiRaw && typeof cuiRaw === "object" && "allowed" in cuiRaw && "reason" in cuiRaw && "posture" in cuiRaw
      ? { posture: String(cuiRaw.posture), allowed: cuiRaw.allowed === true, reason: String(cuiRaw.reason) }
      : undefined;
    const needsApproval = !!data && typeof data === "object" && "needsApproval" in data && data.needsApproval === true;
    if (body.ok !== true) return { ok: false, error: error ?? unreachable, cui, ...(needsApproval ? { needsApproval } : {}) };
    return gate(data) ? { ok: true, data } : { ok: false, error: "The engine answered with a payload this build cannot read." };
  } catch { return { ok: false, error: unreachable }; }
}
const jsonInit = (body: unknown) => ({ method: "POST", body: JSON.stringify(body), type: "application/json" });
const hasString = (d: unknown, key: string): boolean => !!d && typeof d === "object" && typeof Reflect.get(d, key) === "string";
/** One recovery probe read: `reached` = the engine answered at all (any HTTP status). */
async function probeRead(path: string): Promise<{ reached: boolean; ok: boolean; data: unknown }> {
  try {
    const r = await fetch(path, { cache: "no-store", headers: authHeaders(), signal: AbortSignal.timeout(PROBE_TIMEOUT_MS) });
    if (!r.ok) return { reached: true, ok: false, data: null };
    return { reached: true, ok: true, data: (await r.json())?.data ?? null };
  } catch { return { reached: false, ok: false, data: null }; }
}

// Mock config only as a last resort if the backend can't be reached (no omp).
//
// P-MODEL.2: this list is what the picker shows during a cold boot, BEFORE the live config lands, so it
// is the "default model" the user actually sees and reports. It went stale at Opus 4.8 / Sonnet 4.6 /
// Haiku 4.5, which is precisely the "why does it keep defaulting to Claude 4.8 Opus" complaint: the real
// resolver (startup_model.ts) was already picking correctly, but this placeholder was painted first and
// often outlived the wait. It is deliberately a SHORT, current, ANTHROPIC-only list: the fallback exists
// for the offline case, and a long speculative catalog here would show models the user may not have.
// Keep the head in sync with model_families.DEFAULT_MODEL_PREFERENCE when a new flagship ships.
const FALLBACK_CONFIG: ConfigOption[] = [
  { id: "model", name: "Model", category: "model", type: "select", currentValue: "anthropic/claude-opus-5-6", options: [
    { value: "anthropic/claude-opus-5-6", name: "Claude Opus 5.6" }, { value: "anthropic/claude-opus-5-5", name: "Claude Opus 5.5" }, { value: "anthropic/claude-sonnet-5-6", name: "Claude Sonnet 5.6" }, { value: "anthropic/claude-haiku-4-5", name: "Claude Haiku 4.5" },
  ] },
  { id: "mode", name: "Mode", category: "mode", type: "select", currentValue: "default", options: [{ value: "default", name: "Default" }, { value: "plan", name: "Plan" }] },
  { id: "thinking", name: "Thinking", category: "thought_level", type: "select", currentValue: "high", options: [
    { value: "off", name: "Off" }, { value: "auto", name: "Auto" }, { value: "low", name: "Low" }, { value: "medium", name: "Medium" }, { value: "high", name: "High" }, { value: "xhigh", name: "X-High" },
  ] },
];

// Generic NDJSON event stream (used by /api/chat, /api/goal, and the fleet lanes). The reader,
// end-classification, and P-REATTACH.1 recovery loop live in ndjson_stream.ts (extracted so a real
// Bun.serve exercises them in tests); this wrapper only injects the auth headers every request needs.
function streamNdjson(path: string, body: unknown, onEvent: (e: ChatEvent) => void, signal?: AbortSignal, opts?: { tail?: boolean; reattach?: string; reattachBody?: () => unknown; onRecovery?: (state: "reconnecting" | "failed", message: string) => void }): Promise<void> {
  return streamNdjsonCore(path, body, onEvent, signal, { ...opts, headers: () => authHeaders({}) });
}
// Stop must always recover the UI: aborting this controller ends the client read immediately, so the
// turn's finally runs even when omp is wedged. cancelChat() aborts it AND posts the server cancel.
let chatAbort: AbortController | null = null;
let chatRequestId: string | undefined;
let chatIdentity: { turnId?: string; requestId?: string } | null = null;
// P-TURN-RECOVERY-BRIDGE: a detached reader never cancels the engine or clears its successor.
function readChat(path: string, body: unknown, onEvent: (e: ChatEvent) => void, initialTurnId?: string): Promise<void> {
  chatAbort?.abort();
  const controller = new AbortController();
  chatAbort = controller;
  let turnId = initialTurnId;
  const requestId = chatRequestId;
  chatIdentity = turnId ? { turnId } : { requestId };
  return streamNdjson(path, body, (event) => {
    if (event.type === "turn-snapshot") {
      turnId = event.snapshot.turnId;
      if (chatAbort === controller) chatIdentity = { turnId };
    }
    onEvent(event);
  }, controller.signal, { reattach: "/api/chat/attach", reattachBody: () => turnId ? { turnId } : { requestId }, onRecovery: (state, message) => onEvent({ type: "connection", state, message }) })
    .finally(() => { if (chatAbort === controller) chatAbort = null; });
}
const streamChat = (text: string, onEvent: (e: ChatEvent) => void, images?: { data: string; mimeType: string }[], from?: string, share?: { view: number; edit: number }, attachments?: string[]) => {
  chatRequestId = crypto.randomUUID();
  return readChat("/api/chat", { text, requestId: chatRequestId, ...(images?.length ? { images } : {}), ...(from ? { from } : {}), ...(share ? { share } : {}), ...(attachments?.length ? { attachments } : {}) }, onEvent);
};

// P-COLLAB.10: JOIN a shared session. /api/collab/join returns EITHER a JSON error envelope (malformed link /
// policy refusal) OR an NDJSON stream of guest frames — so we peek the content-type and surface an error as a
// frame. `collabLeave`/close aborts the client read so the Join panel settles even if the host is wedged.
let collabJoinAbort: AbortController | null = null;
const streamCollabJoin = async (link: string, onFrame: (f: CollabGuestFrame) => void): Promise<void> => {
  collabJoinAbort?.abort();
  collabJoinAbort = new AbortController();
  let res: Response;
  try {
    res = await fetch("/api/collab/join", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ link }), signal: collabJoinAbort.signal });
  } catch (e) {
    if (!collabJoinAbort?.signal.aborted) onFrame({ kind: "error", message: String((e as Error)?.message ?? "backend unreachable") });
    return;
  }
  const ctype = res.headers.get("content-type") ?? "";
  if (!res.ok || !res.body || ctype.includes("application/json")) {
    let msg = `couldn't join (backend ${res.status})`;
    try { const j = await res.json(); if (j?.error) msg = String(j.error); } catch { /* keep default */ }
    onFrame({ kind: "error", message: msg });
    return;
  }
  const reader = res.body.getReader();
  const dec = new TextDecoder();
  let buf = "";
  const flush = (line: string) => { const s = line.trim(); if (!s) return; try { const f = JSON.parse(s); if (f && f.type === "ping") return; if (f && f.kind) onFrame(f as CollabGuestFrame); } catch { /* skip */ } };
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buf += dec.decode(value, { stream: true });
      let nl: number;
      while ((nl = buf.indexOf("\n")) >= 0) { flush(buf.slice(0, nl)); buf = buf.slice(nl + 1); }
    }
    flush(buf);
  } catch { /* leave aborted the read - the panel's own state settles */ }
  finally { collabJoinAbort = null; }
};

export const bridge: LucidBridge = {
  isElectron: !!shell?.isElectron,
  security: () => getData("/api/security"),
  securityApprove: (id) => post("/api/security/approve", { id }),
  sandboxGrantRevoke: (path) => post("/api/security/sandbox-grant/revoke", { path }),
  sandboxMode: (mode) => post("/api/security/sandbox/mode", { mode }),
  mxcPrepare: () => post("/api/security/mxc/prepare", {}),
  jobsList: () => getData("/api/jobs"),
  jobsTargets: () => getData("/api/jobs/targets"),
  jobsCreate: (spec) => post("/api/jobs", spec),
  jobsUpdate: (id, patch) => post("/api/jobs/update", { id, patch }),
  jobsDelete: (id) => post("/api/jobs/delete", { id }),
  jobsRun: (id) => post("/api/jobs/run", { id }),
  jobsExternalWake: (enabled) => post("/api/jobs/external-wake", { enabled }),
  agentFolderChange: (req) => postReply("/api/agents/folder", req),
  agentFolderProgress: () => getData("/api/agents/folder/progress"),
  agentFolderCancel: (from) => post("/api/agents/folder/cancel", { from }),
  sandboxGrantAdd: (mode) => post("/api/security/sandbox-grant/add", { mode }),
  securityDismiss: (id) => post("/api/security/dismiss", { id }),
  securityDismissAll: () => post("/api/security/dismiss-all", {}),
  securityAck: (input) => post("/api/security/ack", input),
  engineeringBrief: (role, save, repos, sinceDays) => ((repos && repos.length) || sinceDays
    ? post("/api/brief", { role, save, repos: repos ?? [], sinceDays }) // P-REPORT.9 / P-REPORTS.FIT1: selection + period
    : getData(`/api/brief${role || save ? "?" : ""}${role ? `role=${encodeURIComponent(role)}` : ""}${save ? `${role ? "&" : ""}save=1` : ""}`)),
  reportRepos: () => getData("/api/report/repos"),
  addReportRepo: (input) => post("/api/report/repos/add", input),
  reports: (archived) => getData(`/api/reports${archived ? "?archived=1" : ""}`),
  report: (kind, rel, archived) => getData(`/api/report?kind=${encodeURIComponent(kind)}&rel=${encodeURIComponent(rel)}${archived ? "&archived=1" : ""}`),
  evalReport: (turn) => post("/api/eval/report", turn), // P-CHAT.C (ADR-0190)
  evalRollup: () => post("/api/eval/rollup", {}), // P-EVAL.3 Part B (ADR-0187)
  triviaReseed: (opts) => post("/api/trivia/reseed", opts), // P-TRIV.4 (ADR-0191)
  reportArchive: (kind, rel) => post("/api/report/archive", { kind, rel }),
  reportRestore: (kind, rel) => post("/api/report/restore", { kind, rel }),
  reportDelete: (kind, rel) => post("/api/report/delete", { kind, rel }),
  reportToKg: (kind, rel, scope, archived) => post("/api/report/to-kg", { kind, rel, scope, archived }),
  explainCommand: (command) => post("/api/explain", { command }),
  engineeringBriefPoam: () => getData("/api/brief/poam"),
  engineeringBriefCkl: () => getData("/api/brief/ckl"),
  codeGraph: (level) => getData(`/api/codegraph?level=${level}`),
  codeGraphIngest: (level) => post("/api/codegraph", { level }),
  codeGraphAgent: () => getData("/api/codegraph/agent"),
  resultWindow: () => getData("/api/result-window"), // P-CTX.2b (ADR-0579)
  setResultWindow: (setting) => post("/api/result-window", { setting }),
  askLucid: (text, history, extras, onPhase) => (onPhase ? askLucidStream({ text, history, ...(extras ?? {}) }, onPhase) : post("/api/ask-lucid", { text, history, ...(extras ?? {}) })), // P-ASKLUCID.1 (ADR-0581)
  askLucidWarm: () => post("/api/ask-lucid/warm", {}), // P-ASKLUCID.SPEED1
  buddySuggest: (req) => post("/api/buddy/suggest", req), // P-BUDDY.1 (ADR-0667)
  agentTalk: async (req) => ((await post("/api/agent-talk", req)) as TalkReply | null) ?? { ok: false, error: "The engine did not answer. Try again in a moment.", actions: [], actionsDropped: 0, withheld: false }, // P-WORLDS.TALK1 (ADR-0708)
  imageModels: () => getData("/api/image/models"), // P-ASKLUCID.9 (ADR-0600)
  imageEdit: (req) => post("/api/image/edit", req), // P-ASKLUCID.9
  saveEditedImageAs: async (path) => {
    // P-ASKLUCID.9: Electron copies the managed file in main; a browser downloads the bytes the engine serves
    // (UI token, same containment) as a file.
    if (shell?.saveEditedImageAs) {
      const r = await shell.saveEditedImageAs(path).catch(() => ({ error: "The desktop app did not answer." }));
      if (r === null) return null;
      return typeof r === "string" ? { ok: true, path: r } : { ok: false, error: r.error };
    }
    try {
      const res = await fetch(`/api/image/edited?path=${encodeURIComponent(path)}`, { cache: "no-store", headers: authHeaders() });
      if (!res.ok) return { ok: false, error: (await res.text().catch(() => "")).slice(0, 200) || "The image could not be read." };
      const url = URL.createObjectURL(await res.blob());
      const a = document.createElement("a");
      a.href = url;
      a.download = pathFileName(path);
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
      return { ok: true };
    } catch {
      return { ok: false, error: "The image could not be downloaded." };
    }
  },
  agentList: async () => (await getData("/api/agent"))?.specs ?? [], // P-AGENT.2b
  agentLoad: async (id) => (await getData(`/api/agent?id=${encodeURIComponent(id)}`))?.spec ?? null, // P-AGENT.2b
  agentSave: (spec) => post("/api/agent", { spec }), // P-AGENT.2b (server validates fail-closed)
  agentDelete: (id) => post("/api/agent/delete", { id }), // P-AGENT.2b
  agentExport: (spec, target) => post("/api/agent/export", { spec, target }), // P-AGENT.6
  agentShare: (spec) => post("/api/agent/share", { spec }), // P-AGENT.9
  agentImport: (raw) => post("/api/agent/import", { raw }), // P-AGENT.9
  agentTrust: (id) => post("/api/agent/trust", { id }), // P-AGENT.9
  agentN8nExport: (spec) => post("/api/agent/n8n-export", { spec }), // P-AGENT.10
  agentN8nPush: (spec) => post("/api/agent/n8n-push", { spec }), // P-AGENT.10
  agentRun: (spec, prompt, model) => post("/api/agent/run", { spec, prompt, model }), // P-AGENT.4-live/.11a
  agentRunApprove: (runId, approve) => post("/api/agent/run/approve", { runId, approve }), // P-AGENT.11a
  agentTraces: async (specId) => (await getData(`/api/agent/traces?spec=${encodeURIComponent(specId)}`))?.traces ?? [], // P-AGENT.13
  agentTrace: async (runId) => (await getData(`/api/agent/trace?id=${encodeURIComponent(runId)}`))?.trace ?? null, // P-AGENT.13
  agentMcpTools: async () => (await getData("/api/agent/tools")) ?? { tools: [], servers: [] }, // P-AGENT.12 (fail-soft: static catalog only)
  agentHistory: async (id) => (await getData(`/api/agent/history?id=${encodeURIComponent(id)}`))?.revisions ?? [], // P-AGENT.17
  agentHistoryRestore: (id, ts) => post("/api/agent/history/restore", { id, ts }), // P-AGENT.17
  agentTemplates: async () => (await getData("/api/agent/templates"))?.templates ?? [], // P-AGENT.17
  agentTemplateUse: (file) => post("/api/agent/template-use", { file }), // P-AGENT.17 (standard gated import path)
  // P-LOCAL.3. Rejects when the engine cannot be read, so callers never mistake "unknown" for "no local
  // providers" (ADR-0498: that would misread a custom local model as cloud and auto-select it).
  localProvidersList: async () => {
    const d = await getData("/api/local-providers");
    if (!d) throw new Error("local providers unavailable");
    return d.providers ?? [];
  },
  localProviderUpsert: (provider) => post("/api/local-providers", { provider }), // P-LOCAL.3 (server validates fail-closed)
  localProviderDelete: (id) => post("/api/local-providers/delete", { id }), // P-LOCAL.3
  localProviderEnable: (id, enabled) => post("/api/local-providers/enable", { id, enabled }), // P-LOCAL.3
  localProviderTest: (baseUrl) => post("/api/local-providers/test", { baseUrl }), // P-LOCAL.3 polish
  localProviderDiscover: (input) => post("/api/local-providers/discover", input), // P-LOCAL.6 (no key in the body)
  modelEndpoints: () => getData("/api/model-endpoints"), // the Private AI Platform's handoff mailbox
  modelEndpointAdd: (id, confirm) => post("/api/model-endpoints/add", { id, ...(confirm ? { confirmOrigin: confirm.origin, confirmVaultRef: confirm.vaultRef } : {}) }), // engine builds the provider
  relaunch: () => (shell?.relaunch ? shell.relaunch() : Promise.resolve()), // P-LOCAL.3 polish (Electron only)
  figmaImport: (fileUrl, pat) => post("/api/figma/import", { fileUrl, ...(pat ? { pat } : {}) }), // P-FIGMA.1
  designDoc: () => getData("/api/design"), // P-FIGMA.2
  setCodeGraphAgent: (enabled) => post("/api/codegraph/agent", { enabled }),
  chatBackground: () => getData("/api/chat-bg"),
  setChatBackground: (patch) => post("/api/chat-bg", patch),
  engineeringBriefAudio: (provider, voiceId) => post("/api/brief/audio", { provider, voiceId }),
  voiceSettings: () => getData("/api/voice-settings"),
  setVoiceSettings: (patch) => post("/api/voice-settings", patch),
  judgment: () => getData("/api/judgment"), // P-JEV.1 (ADR-0374)
  setJudgment: (mode) => post("/api/judgment", { mode }), // P-JEV.1: server clamps + restarts omp when the pin changes
  judgmentResetBans: () => post("/api/judgment/bans/reset", {}), // P-JEV.5
  perCallModel: () => getData("/api/per-call-model"), // P-MODEL.11 (ADR-0602)
  setPerCallModel: (setting) => post("/api/per-call-model", { setting }), // P-MODEL.11: server clamps + restarts omp when it changes
  // P-ACCT.1 (ADR-0375): named provider accounts. Mutations answer with the refreshed snapshot.
  accounts: () => getData("/api/accounts"),
  accountAdd: (providerId, name, key) => post("/api/accounts/add", { providerId, name, key }),
  accountRename: (providerId, accountId, name) => post("/api/accounts/rename", { providerId, accountId, name }),
  accountRemove: (providerId, accountId) => post("/api/accounts/remove", { providerId, accountId }),
  accountSwitch: (providerId, accountId) => post("/api/accounts/switch", { providerId, accountId }),
  accountAfterLimit: (providerId) => post("/api/accounts/after-limit", { providerId }),
  voices: (provider) => getData(provider ? `/api/voices?provider=${encodeURIComponent(provider)}` : "/api/voices"),
  transcribe: (audioB64, mime, language) => post("/api/transcribe", { audioB64, mime, language }),
  voiceDigest: (text) => post("/api/voice/digest", { text }), // P-VOICE.6: slow-engine spoken digest
  // P-VOICE.7: portable voice endpoints (Private AI Platform handoff + manual upload fallback)
  voiceEndpoints: () => getData("/api/voice/endpoints"),
  voiceEndpointImport: (json) => post("/api/voice/endpoints/import", { json }),
  voiceEndpointActivate: (id) => post("/api/voice/endpoints/activate", { id }),
  voiceEndpointRemove: (id) => post("/api/voice/endpoints/remove", { id }),
  whisperStatus: () => getData("/api/whisper/status"),
  whisperInstall: (tier) => post("/api/whisper/install", { tier }),
  whisperStart: (tier) => post("/api/whisper/start", { tier }),
  whisperStop: () => post("/api/whisper/stop", {}),
  whisperRemove: (tier) => post("/api/whisper/remove", { tier }), // P-STT.6 (ADR-0267)
  browserRelayStatus: () => getData("/api/browser-relay/status"),
  browserRelayInstall: (opts) => postReply("/api/browser-relay/install", { loadIntoChrome: opts?.loadIntoChrome === true }),
  speak: (text, voiceId, provider) => post("/api/tts/speak", { text, voiceId, provider }),
  pastReports: () => getData("/api/goal/reports"),
  pastReport: (rel) => getData(`/api/goal/reports?rel=${encodeURIComponent(rel)}`),
  memory: () => getData("/api/memory"),
  budget: () => getData("/api/budget"),
  rateLimits: (force) => getData(`/api/ratelimits${force ? "?force=1" : ""}`),
  setRateLimitProbe: (enabled) => post("/api/ratelimits", { enabled }),
  usageLimits: () => getData("/api/usage/limits"),
  dev: () => getData("/api/dev"),
  setDeveloperMode: (enabled) => post("/api/dev", { enabled }),
  mcpList: () => getData("/api/mcp"),
  mcpUpsert: (e) => post("/api/mcp", e),
  mcpRemove: (id) => post("/api/mcp/remove", { id }),
  mcpToggle: (id, enabled) => post("/api/mcp/toggle", { id, enabled }),
  remoteAgentList: () => getData("/api/agents"),
  remoteAgentUpsert: (e) => post("/api/agents", e),
  remoteAgentRemove: (id) => post("/api/agents/remove", { id }),
  remoteAgentToggle: (id, enabled) => post("/api/agents/toggle", { id, enabled }),
  usage: () => getData("/api/usage"),
  codeActivity: (count) => getData(count ? "/api/code-activity?count=1" : "/api/code-activity"),
  sendPrompt: streamChat,
  chatStatus: async () => {
    const response = await fetch("/api/chat/status", { cache: "no-store", headers: authHeaders(), signal: AbortSignal.timeout(10_000) });
    if (!response.ok) throw new Error(`Turn status unavailable (HTTP ${response.status})`);
    const payload = await response.json();
    const status = payload?.data;
    if (status === null) return null;
    if (!status || typeof status.turnId !== "string" || typeof status.running !== "boolean" || typeof status.startedAt !== "number" || !(status.sessionId === null || typeof status.sessionId === "string")) throw new Error("Turn status response was invalid");
    return status as TurnStatus;
  },
  attachChat: (turnId, onEvent) => {
    if (!turnId && !chatRequestId) return Promise.reject(new Error("The original request identity is unavailable"));
    return readChat("/api/chat/attach", turnId ? { turnId } : { requestId: chatRequestId }, onEvent, turnId);
  },
  detachChat: () => { const controller = chatAbort; chatAbort = null; chatIdentity = null; controller?.abort(); },
  runGoal: (opts, onEvent) => streamNdjson("/api/goal", opts, onEvent),
  resumableLoops: () => getData("/api/goal/resumable"),
  loopRunStats: () => getData("/api/goal/stats"),
  loopScopes: () => getData("/api/goal/scopes"),
  preflightAudit: (spec) => post("/api/goal/preflight", spec),
  automations: () => getData("/api/automations"),
  automationCreate: (spec) => post("/api/automations", spec),
  automationEnable: (id, enabled) => post("/api/automations/enable", { id, enabled }),
  automationFullAuto: (id, on, acceptRisk) => post("/api/automations/full-auto", { id, on, acceptRisk }),
  automationDelete: (id) => post("/api/automations/delete", { id }),
  automationRun: (id, onEvent) => streamNdjson("/api/automations/run", { id }, onEvent),
  checkerModel: () => getData("/api/checker-model"),
  setCheckerModel: (value) => post("/api/checker-model", { value }),
  config: async () => (await getData("/api/config")) ?? FALLBACK_CONFIG,
  refreshConfig: async () => (await post("/api/config/refresh", {})) ?? FALLBACK_CONFIG,
  setConfig: async (id, value) => {
    const r = await postReply<ConfigOption[]>("/api/setConfig", { configId: id, value });
    if (!r.ok) throw new Error(r.error); // the picker says so
    return r.data;
  },
  chosenModel: async () => (await getData("/api/model/chosen")) ?? "",
  setChosenModel: (value) => post("/api/model/chosen", { value }),
  lastModel: async () => (await getData("/api/model/last")) ?? "", // P-MODEL.2
  modes: () => getData("/api/modes"),
  setMode: (modeId) => post("/api/modes", { modeId }),
  setGuestFullAuto: (on) => post("/api/collab/guest-auto", { on }),
  setUiMode: (uiMode, acceptRisk) => post("/api/uimode", { uiMode, ...(acceptRisk ? { acceptRisk } : {}) }),
  respondPermission: (id, optionId) => post("/api/chat/permission", { id, optionId }),
  cancelChat: async () => {
    chatAbort?.abort();
    const response = await fetch("/api/chat/cancel", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(chatIdentity ?? {}), signal: AbortSignal.timeout(10_000) });
    if (!response.ok) throw new Error(`Stop was not confirmed (HTTP ${response.status})`);
    return (await response.json())?.data;
  },
  cancelGoal: () => post("/api/goal/cancel", {}),
  // P-FLEET.L1: the fleet grid's lane API. The prompt stream reuses the chat NDJSON reader.
  fleetStatus: () => getData("/api/fleet/status"),
  fleetGoal: () => getData("/api/fleet/goal"), // P-AOS.1 (ADR-0452)
  fleetGoalSet: (input) => post("/api/fleet/goal", input),
  fleetGoalCriterion: (id, met) => post("/api/fleet/goal/criterion", { id, met }),
  fleetGoalControl: (action) => post("/api/fleet/goal/control", { action }),
  fleetTaskAdd: (input) => post("/api/fleet/goal/task", input), // P-AOS.2 (ADR-0453)
  fleetTaskCheck: (taskId, checkId, passed) => post("/api/fleet/goal/task/check", { taskId, checkId, passed }),
  fleetTaskCancel: (taskId) => post("/api/fleet/goal/task/cancel", { taskId }),
  fleetBoards: () => getData("/api/fleet/boards"), // P-FLEET-BOARDS.1 (ADR-0601)
  fleetBoardCreate: (name) => post("/api/fleet/boards/create", { name }),
  fleetBoardRename: (id, name) => post("/api/fleet/boards/rename", { id, name }),
  fleetBoardRemove: (id) => post("/api/fleet/boards/remove", { id }),
  fleetBoardMove: (id, to) => post("/api/fleet/boards/move", { id, to }),
  fleetBoardAgents: (id, change) => post("/api/fleet/boards/agents", { id, ...change }),
  fleetBoardLayout: (id, layout, focus) => post("/api/fleet/boards/layout", { id, layout, ...(focus !== undefined ? { focus } : {}) }),
  fleetBoardsPrune: (live) => post("/api/fleet/boards/prune", { live }),
  repoContext: () => getData("/api/repo/context"), // P-REPO.1 (ADR-0406)
  repoChoices: () => getData("/api/repo/choices"),
  repoGithub: (refresh) => getData(`/api/repo/github${refresh ? "?refresh=1" : ""}`),
  fleetSpawn: async (opts) => {
    const r = await post("/api/fleet/spawn", opts);
    if (r?.ok) window.dispatchEvent(new Event("lucid:lane-spawned")); // P-GATE.2 (ADR-0853): app.ts checkLeftOut
    return r;
  },
  timelineList: (limit = 100, offset = 0, includeSelfTest = false, kind) => getData(`/api/timeline?limit=${limit}&offset=${offset}${includeSelfTest ? "&selfTest=1" : ""}${kind ? `&kind=${kind}` : ""}`), // P-FLEET.L5
  timelineSession: (id, limit = 40) => post("/api/timeline/session", { id, limit }), // P-FLEET.L5
  fleetPrompt: (laneId, text, onEvent, images, attachments, stageId) => {
    // The lane stream carries LaneEvent lines; the reader's own fallback events (token/done) are
    // structurally valid LaneEvents too, so the sink types unify at this one boundary. Named cast per
    // house rule: structurally-compatible tagged unions the reader's ChatEvent signature can't express.
    const sink = onEvent as (e: ChatEvent) => void;
    return streamNdjson("/api/fleet/prompt", { laneId, text, ...(images?.length ? { images } : {}), ...(attachments?.length ? { attachments } : {}), ...(stageId ? { stageId } : {}) }, sink);
  },
  fleetQueueAdd: async (laneId, text, images, attachments, stageId) => {
    const body = { laneId, text, ...(images?.length ? { images } : {}), ...(attachments?.length ? { attachments } : {}), stageId: stageId ?? newStageId() };
    for (const ms of STAGE_ATTEMPT_MS) {
      const r = await postTimed("/api/fleet/queue", body, ms) as { ok: boolean; queued?: number; reason?: string; duplicate?: boolean } | null;
      if (r) return r;
    }
    return null;
  },
  fleetReview: (laneId) => getData(`/api/fleet/review?laneId=${encodeURIComponent(laneId)}`), // P-DIFFNOTE.1 (ADR-0782)
  fleetReviewSend: async (laneId, notes, stageId) => {
    for (const ms of STAGE_ATTEMPT_MS) {
      const r = await postTimed("/api/fleet/review/send", { laneId, notes, stageId }, ms) as { ok: boolean; queued?: number; reason?: string; duplicate?: boolean; notes?: number } | null;
      if (r) return r;
    }
    return null;
  },
  // P-ATTACH.1 (ADR-0598): staging, removal and the policy; the path comes from the preload (Electron only).
  attachmentStage: (f) => post("/api/attachments", f),
  attachmentRemove: async (id) => (await post("/api/attachments/remove", { id }))?.removed === true,
  attachmentDescribe: (ids) => post("/api/attachments/describe", { ids }),
  attachmentPolicy: () => getData("/api/attachments/policy"),
  pathForFile: (file) => { try { return shell?.pathForFile?.(file) || null; } catch { return null; } },
  fleetQueueRemove: (laneId, index, expect) => post("/api/fleet/queue/remove", { laneId, index, ...(expect !== undefined ? { expect } : {}) }),
  fleetQueuePeek: (laneId, index) => post("/api/fleet/queue/peek", { laneId, index }), // P-PUSH.PAR1
  fleetQueueTake: (laneId, index) => post("/api/fleet/queue/take", { laneId, index }),
  fleetQueueMove: (laneId, index, dir) => post("/api/fleet/queue/move", { laneId, index, dir }),
  fleetDrain: (laneId, onEvent) => {
    const sink = onEvent as (e: ChatEvent) => void; // same tagged-union unification as fleetPrompt
    return streamNdjson("/api/fleet/drain", { laneId }, sink);
  },
  fleetRetry: (laneId, onEvent) => {
    const sink = onEvent as (e: ChatEvent) => void; // same tagged-union unification as fleetPrompt
    return streamNdjson("/api/fleet/retry", { laneId }, sink);
  },
  fleetRespawn: (laneId) => post("/api/fleet/respawn", { laneId }),
  fleetAnswer: (laneId, askId, allow, scope) => post("/api/fleet/answer", { laneId, askId, allow, ...(scope ? { scope } : {}) }),
  remoteSpokes: () => getData("/api/remote-spokes"), // P-IDE-SPOKES.1 (ADR-0506)
  remoteSpokeRecall: (node, task, since) => post("/api/remote-spokes/recall", { node, ...(task ? { task } : {}), ...(since !== undefined ? { since } : {}) }),
  remoteSpokeStatus: (node) => getData(`/api/remote-spokes/status?node=${encodeURIComponent(node)}`),
  remoteSpokeApprovals: (node) => getData(`/api/remote-spokes/approvals?node=${encodeURIComponent(node)}`),
  remoteSpokeDecide: (input) => post("/api/remote-spokes/decide", input),
  remoteSpokeAct: (op, input) => post(`/api/remote-spokes/${op}`, input),
  fleetAuto: (opts) => post("/api/fleet/auto", opts),
  fleetCancel: (laneId) => post("/api/fleet/cancel", { laneId }),
  fleetStop: (laneId) => post("/api/fleet/stop", { laneId }),
  fleetRemove: (laneId, force) => post("/api/fleet/remove", { laneId, ...(force ? { force: true } : {}) }),
  fleetSetModel: (laneId, model) => post("/api/fleet/model", { laneId, model }),
  // P-FLEET.L8: promote/demote is a pure ATTACH: no process churn, so it is safe mid-turn.
  fleetPromote: (laneId) => post("/api/fleet/promote", { laneId }),
  fleetDemote: (laneId) => post("/api/fleet/demote", laneId ? { laneId } : {}),
  fleetPromoted: () => getData("/api/fleet/promoted"),
  fleetWatch: (laneId, onEvent) => {
    // A watcher owns NO turn, so it gets its own AbortController rather than sharing the chat one:
    // aborting the chat stream must never silently unsubscribe the composer from the lane it is
    // attached to, and leaving a lane must never abort a running turn.
    const ac = new AbortController();
    const sink = onEvent as (e: ChatEvent) => void; // same tagged-union unification as fleetPrompt
    // `tail`: a lane WATCH is a live tail the server closes on release with no terminal `done` - a clean
    // close is its normal end, so it must not synthesize the dropped-turn notice into every lane.
    const done = streamNdjson("/api/fleet/watch", { laneId }, sink, ac.signal, { tail: true });
    return { done, stop: () => ac.abort() };
  },
  fleetTranscript: (laneId) => getData(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`),
  // P-HEALTH.1. NOT `/api/health`: that path is the ADR-0305 port-guard nonce probe, deliberately
  // unauthenticated and registered first, so it would shadow this and leak session telemetry ungated.
  health: () => getData("/api/session-health"),
  healthTick: () => post("/api/session-health/tick", {}),
  // Bounded above the engine's own 4s probe timeout, so a dead engine reads as null, never a hang.
  netStatus: (model) => getTimed(`/api/net-status?model=${encodeURIComponent(model)}`, 8_000) as Promise<NetView | null>,
  commands: async () => (await getData("/api/commands")) ?? [],
  nativeSkillOverrides: async () => {
    const r = await (await fetch("/api/skills/overrides", { cache: "no-store", headers: authHeaders() })).json() as { data?: Record<string, boolean> };
    if (!r.data) throw new Error("The engine did not give its skill choices.");
    return r.data;
  },
  skills: () => getData("/api/skills"),
  leftOut: () => getData("/api/left-out"),
  leftOutTold: () => post("/api/left-out", {}),
  userCommands: async () => (await getData("/api/usercommand")) ?? [], // P-CMD.1
  userCommandCreate: (command) => post("/api/usercommand", { command }), // P-CMD.1 (server validates + scans fail-closed)
  userCommandDelete: (name) => post("/api/usercommand/delete", { name }), // P-CMD.1
  skillImport: (files) => post("/api/skills/import", { files }),
  skillInspect: (name) => post("/api/skills/inspect", { name }),
  skillRescan: (name) => post("/api/skills/rescan", { name }),
  skillRemove: (name) => post("/api/skills/remove", { name }),
  skillStudioAnalyze: (window) => post("/api/skill-studio/analyze", { window }),
  skillStudioDraft: (candidate) => post("/api/skill-studio/draft", { candidate }),
  kbIngest: (doc) => post("/api/kb/ingest", doc),
  kbRetrieve: (query, mode) => post("/api/kb/retrieve", { query, mode }),
  kbGraph: (kgId) => getData(kgId === undefined ? "/api/kb/graph" : `/api/kb/graph?kgId=${encodeURIComponent(kgId)}`),
  kbPage: (kgId, pageId) => getData(`/api/kb/page?kgId=${encodeURIComponent(kgId)}&pageId=${encodeURIComponent(pageId)}`),
  kbList: () => getData("/api/kb/list"),
  // P-KGUI.3 (ADR-0336): only finite numbers survive. A malformed entry is DROPPED rather than coerced, so a
  // bad payload leaves a dash on the tile instead of painting "NaN" or a misleading 0.
  kbCounts: async () => {
    const d = await getData("/api/kb/counts");
    const raw = (d as { pages?: unknown } | null)?.pages;
    if (!raw || typeof raw !== "object") return null;
    const out: Record<string, number> = {};
    for (const [id, n] of Object.entries(raw)) if (typeof n === "number" && Number.isFinite(n)) out[id] = n;
    return out;
  },
  kbCreate: (name) => post("/api/kb/create", { name }),
  kbRename: (kgId, name) => post("/api/kb/rename", { kgId, name }),
  kbActivate: (kgId) => post("/api/kb/activate", { kgId }),
  kbIngestBatch: (input) => post("/api/kb/ingest-batch", input),
  kbIngestStatus: (jobId) => getData(`/api/kb/ingest-batch/status${jobId ? `?jobId=${encodeURIComponent(jobId)}` : ""}`),
  kbIngestCancel: (jobId) => post("/api/kb/ingest-batch/cancel", { jobId }),
  kbPackExport: (input) => post("/api/kb/pack/export", input),
  kbPackImport: (input) => post("/api/kb/pack/import", input),
  kbPackInstallFromUrl: (url) => post("/api/kb/pack/install-from-url", { url }),
  kgwTargets: () => getData("/api/kgw/targets"), // KG4 (ADR-0710)
  kgwDraft: (input) => postReply<KgDraft>("/api/kgw/draft", input),
  kgwRefine: (input) => postReply<KgDraft>("/api/kgw/draft/refine", input),
  kgwCommit: (input) => postReply<KgwCommitView>("/api/kgw/draft/commit", input),
  kgwAssetUpload: async (file, kind, name, origin) => assetOf(await postBytesReply<{ asset: KgwAsset }>("/api/kgw/asset", file, { "x-kgw-kind": kind, "x-lucid-filename": encodeURIComponent(name), ...(origin ? { "x-kgw-origin": origin } : {}) })), // KG5/KG7
  kgwAssets: async (kind) => {
    const d: unknown = await getData(`/api/kgw/assets${kind ? `?kind=${encodeURIComponent(kind)}` : ""}`);
    return d && typeof d === "object" && "assets" in d && Array.isArray(d.assets) ? (d.assets as KgwAsset[]) : [];
  },
  kgwAssetUrl: (id) => frameAddress(`/api/kgw/asset?id=${encodeURIComponent(id)}`, TOKEN),
  kgwAssetRemove: (id) => postReply<{ removed: boolean }>("/api/kgw/asset/remove", { id }),
  kgwMusic: async (input) => assetOf(await postReply<{ asset: KgwAsset }>("/api/kgw/music", input)), // KG7
  kgwChatFile: (file, name) => postBytesReply<{ path: string }>("/api/kgw/chat-file", file, { "x-lucid-filename": encodeURIComponent(name) }), // KG8
  kgwSystem: () => getData("/api/kgw/system"), // KG5
  kgwGroomStart: async (req) => { // KG11 (ADR-0716)
    const r = await postReply<{ jobId: string }>("/api/kgw/groom", req);
    return r.ok ? { jobId: r.data.jobId } : { error: r.error };
  },
  kgwGroomStatus: (jobId) => getData(`/api/kgw/groom/status?job=${encodeURIComponent(jobId)}`),
  kgwGroomCancel: async (jobId) => {
    const d: unknown = await post("/api/kgw/groom/cancel", { jobId });
    return { ok: !!d && typeof d === "object" && "ok" in d && d.ok === true };
  },
  kgwGroomResult: (jobId) => getData(`/api/kgw/groom/result?job=${encodeURIComponent(jobId)}`),
  kgwGroomCommit: async (req) => {
    const r = await postReply<KgwGroomCommitView>("/api/kgw/groom/commit", req);
    return r.ok ? r.data : { error: r.error };
  },
  kgwGroomActive: () => getData("/api/kgw/groom/active"),
  pluginsList: () => getData("/api/plugins"),
  pluginsInstallFromUrl: (url, expectId) => post("/api/plugins/install-from-url", { url, expectId }),
  pluginsInspectFile: (path) => post("/api/plugins/inspect-file", { path }),
  pluginsInstallFile: (input) => post("/api/plugins/install-file", input),
  pluginsInstallOffered: (id) => post("/api/plugins/install-offered", { id }),
  pluginsStart: (id) => post("/api/plugins/start", { id }),
  pluginsStop: (id) => post("/api/plugins/stop", { id }),
  pluginsUninstall: (id, keepData = true) => post("/api/plugins/uninstall", { id, keepData }),
  pluginsLicense: (id) => getData(`/api/plugins/license?id=${encodeURIComponent(id)}`),
  pluginsHealth: () => getData("/api/plugins/health"),
  pluginsRestore: (id) => post("/api/plugins/restore", id ? { id } : {}),
  marketAuthGet: async () => {
    const d: unknown = await getData("/api/market/auth");
    return d && typeof d === "object" && "view" in d ? (d as { view: AuthView | null }) : null;
  },
  marketAuthPut: async (record) => (await post("/api/market/auth", { record })) !== null,
  marketAuthClear: async () => (await post("/api/market/auth/clear", {})) !== null,
  marketAuthRenew: async (o) => {
    const d: unknown = await post("/api/market/auth/renew", o);
    return d && typeof d === "object" && "status" in d ? (d as RenewReply) : null;
  },
  marketReceipts: async () => {
    const d: unknown = await getData("/api/market/receipts");
    return d && typeof d === "object" && "receipts" in d && d.receipts && typeof d.receipts === "object" ? (d.receipts as Record<string, number>) : null;
  },
  marketReceiptsPut: async (patch) => (await post("/api/market/receipts", patch)) !== null,
  worldsList: async () => {
    const d: unknown = await getData("/api/worlds");
    return d && typeof d === "object" && "worlds" in d && Array.isArray(d.worlds) ? (d.worlds as InstalledWorld[]) : [];
  },
  worldImport: async (bytes, filename) => {
    try {
      // The raw package bytes ride a JSON content type on purpose: the origin guard admits only application/json
      // POSTs, and the route reads the body as bytes (the creatorCadInspect convention).
      const res = await fetch("/api/worlds/import", { method: "POST", headers: authHeaders({ "content-type": "application/json", "x-lucid-filename": encodeURIComponent(filename) }), body: bytes });
      const j = await res.json() as { ok?: unknown; data?: { world?: InstalledWorld }; error?: unknown };
      if (j.ok === true && j.data?.world) return { ok: true, world: j.data.world };
      return { ok: false, error: typeof j.error === "string" ? j.error : `the engine answered ${res.status}` };
    } catch { return { ok: false, error: "the LUCID engine could not be reached" }; }
  },
  worldExportUrl: (id) => frameAddress(`/api/worlds/export?id=${encodeURIComponent(id)}`, TOKEN),
  worldUninstall: async (id) => ((await post("/api/worlds/uninstall", { id })) as { ok?: unknown } | null)?.ok === true,
  worldUpdateNotices: async () => announcedOf(await getData("/api/worlds/update-notices")),
  setWorldUpdateNotices: async (keys) => announcedOf(await post("/api/worlds/update-notices", { announced: keys })),
  uiPrefs: async () => prefsOf(await getData("/api/ui/prefs")), // P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698)
  setUiPref: async (key, value) => prefsOf(await post("/api/ui/prefs", { key, value })),
  releaseCleanup: () => getData("/api/release-cleanup"),
  releaseCleanupAck: () => post("/api/release-cleanup/ack", {}),
  setActiveSkill: (name, prompt) => post("/api/skill", { name, prompt }),
  clearActiveSkill: () => post("/api/skill", { clear: true }),
  skillActivated: (command, name, source) => post("/api/skill/activated", { command, name, source }),
  searchSessions: (q, spokes) => getData(`/api/sessions/search?q=${encodeURIComponent(q)}${spokes ? "&spokes=1" : ""}`),
  sessions: async (spokes = false) => {
    try {
      const r = await fetch(`/api/sessions${spokes ? "?spokes=1" : ""}`, { cache: "no-store", headers: authHeaders() });
      if (r.status === 404) return null; // server predates the sessions route → out of date
      const data = (await r.json())?.data;
      // Tolerate an older server that returned a bare array (pre-1b): wrap it as { sessions, ingest }.
      if (Array.isArray(data)) return { sessions: data, ingest: [] };
      return data ?? { sessions: [], ingest: [] };
    } catch { return null; }
  },
  sessionMessages: async (id, limit = 0) => {
    const data: { messages: { role: string; text: string }[]; total: number } | { role: string; text: string }[] | null =
      await getData(`/api/session?id=${encodeURIComponent(id)}&limit=${limit}`);
    if (!data) return null;
    // Tolerate an older server that returned the bare array (pre-P-PERF.4): wrap it as a full page.
    return Array.isArray(data) ? { messages: data, total: data.length } : data;
  },
  sessionBusy: () => getData("/api/session/busy"),
  resumeSession: (id, opts) => postSessionSwitch("/api/session/load", { id, force: opts?.force === true }),
  deleteSession: async (id) => (await post("/api/session/delete", { id })) ?? { ok: false, error: "no response" },
  clearIngestSessions: () => post("/api/sessions/ingest/clear", {}),
  archiveSession: (id) => post("/api/session/archive", { id }), // P-SESS-ARCHIVE.1
  restoreSession: (id) => post("/api/session/restore", { id }),
  archivedSessions: () => getData("/api/sessions/archived"),
  archivePolicy: (set) => (set ? post("/api/sessions/archive-policy", set) : getData("/api/sessions/archive-policy")),
  archiveNow: () => post("/api/sessions/archive-now", {}),
  historyTransferInfo: () => getData("/api/sessions/transfer"), // P-SESSXFER.1
  exportHistory: (scope, marking, includeImages) => post("/api/sessions/export", { scope, marking, includeImages }),
  importHistory: (file) => post("/api/sessions/import", { file }),
  newSession: (opts) => postSessionSwitch("/api/newSession", { force: opts?.force === true }),
  // P-COLLAB.3 (ADR-0192): live session sharing.
  collabStatus: () => getData("/api/collab/status"),
  collabStart: async (opts) => {
    try {
      const r = await fetch("/api/collab/start", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ allowEdit: !!opts?.allowEdit, favModels: opts?.favModels ?? [] }) });
      const j = await r.json();
      return j?.ok ? { ok: true, status: j.data as CollabShareStatus } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabStop: () => post("/api/collab/stop", {}),
  collabGuestInbox: () => getData("/api/collab/guest-inbox"),
  collabGuestSendPrompt: async (text, images) => {
    try {
      const r = await fetch("/api/collab/guest-prompt", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ text, ...(images?.length ? { images } : {}) }) });
      const j = await r.json();
      return j?.ok ? { ok: true } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabGuestAbort: () => post("/api/collab/guest-abort", {}),
  collabGuestSetModel: async (value) => {
    try {
      const r = await fetch("/api/collab/guest-model", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ value }) });
      const j = await r.json();
      return j?.ok ? { ok: true } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabGuestSetWorkspace: async (id) => {
    try {
      const r = await fetch("/api/collab/guest-workspace", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ id }) });
      const j = await r.json();
      return j?.ok ? { ok: true } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabSetRelay: (patch) => postReply("/api/collab/relay", patch),
  collabRelayServeStatus: () => getData("/api/collab/relay/status"),
  collabRelayServe: async (patch) => {
    try {
      const r = await fetch("/api/collab/relay/serve", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(patch) });
      const j = await r.json();
      return j?.ok ? { ok: true, status: j.data as CollabRelayServeStatus } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabJoin: (link, onFrame) => streamCollabJoin(link, onFrame),
  collabLeave: () => { collabJoinAbort?.abort(); return post("/api/collab/leave", {}); },
  collabP2PConfig: () => getData("/api/collab/p2p"),
  collabSetP2P: (patch) => post("/api/collab/p2p", patch),
  collabPushToken: (idToken, expiresAt) => post("/api/collab/token", { idToken, expiresAt }),
  collabBroadcastPreview: (image, label) => post("/api/collab/preview", { image, ...(label ? { label } : {}) }),
  collabAuthorizeConnect: async (endpoint) => {
    try {
      const r = await fetch("/api/collab/authorize-connect", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ endpoint }) });
      const j = await r.json();
      return j?.ok ? { ok: true } : { ok: false, error: String(j?.error ?? `backend error ${r.status}`) };
    } catch (e) { return { ok: false, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabAuthorizeHost: async (wsBase) => {
    try {
      const r = await fetch("/api/collab/authorize-host", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ wsBase }), signal: AbortSignal.timeout(5_000) });
      // Only an answer from the engine is a refusal; a failed request is `unreachable` (the caller asks again).
      if (!r.ok) return { ok: false, unreachable: true, error: `backend error ${r.status}` };
      const j = await r.json();
      return j?.ok ? { ok: true } : { ok: false, error: String(j?.error ?? "this relay is not approved") };
    } catch (e) { return { ok: false, unreachable: true, error: String((e as Error)?.message ?? "backend unreachable") }; }
  },
  collabAudit: (action, meta) => {
    // fire-and-forget; a failed audit write must never affect the share
    void fetch("/api/collab/audit", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ action, meta }) }).catch(() => {});
  },
  getSettings: () => getData("/api/settings"),
  saveUsername: (username) => post("/api/settings", { username }),
  saveProfile: (p) => post("/api/settings", p),
  skipEmail: () => post("/api/settings", { skip: true }),
  saveRole: (role) => post("/api/settings", { role }),
  setTourSeen: (seen) => post("/api/settings", { tourSeen: seen }),
  setWhatsNewSeen: (version) => post("/api/settings", { whatsNewSeen: version }),
  setGovconCui: (govconCui) => post("/api/settings", { govconCui }),
  setTheme: (theme) => post("/api/settings", { theme }), // P-THEME.1
  managed: () => getData("/api/managed"),
  chinaAck: () => getData("/api/china-ack"),
  setChinaAck: (acknowledge) => post("/api/china-ack", { acknowledge }),
  thirdPartyAck: () => getData("/api/thirdparty-ack"),
  setThirdPartyAck: (acknowledge) => post("/api/thirdparty-ack", { acknowledge }),
  sessionMode: (id) => getData(id ? `/api/session-mode?id=${encodeURIComponent(id)}` : "/api/session-mode"), // ADR-0219
  setSessionMode: (mode, id) => post("/api/session-mode", { mode, ...(id ? { id } : {}) }),
  embeddingsConfig: () => getData("/api/embeddings-config"), // ADR-0221
  setEmbeddingsConfig: (config, yes) => post("/api/embeddings-config", { config, ...(yes ? { confirmOrigin: yes.origin, confirmVaultRef: yes.vaultRef } : {}) }),
  embeddingsTest: (input) => post("/api/embeddings/test", input),
  embeddingsReindex: () => post("/api/embeddings/reindex", {}),
  // P-MEET.1
  meetings: (query) => {
    const p = new URLSearchParams();
    if (query?.limit !== undefined) p.set("limit", String(query.limit));
    if (query?.offset !== undefined) p.set("offset", String(query.offset));
    if (query?.q) p.set("q", query.q);
    const qs = p.toString();
    return getData(qs ? `/api/meetings?${qs}` : "/api/meetings");
  },
  meetingDetail: (file) => getData(`/api/meetings/detail?file=${encodeURIComponent(file)}`),
  meetingTodoMark: (id, done) => post("/api/meetings/todo", { id, done }),
  meetingsPair: (code) => post("/api/meetings/pair", { code }),
  auth: () => getData("/api/auth"),
  guides: () => getData("/api/guides"), // P-GUIDE.1: absolute paths of bundled advisor guides
  arcadeGames: () => getData("/api/arcade/games"),

  saveKey: (env, key) => post("/api/auth/key", { env, key }),
  oauthLogin: (oauthId, promptAnswer?: string) => post("/api/auth/oauth", { oauthId, promptAnswer }),
  oauthLoginWarning: (oauthId) => getData(`/api/auth/login-warning?oauthId=${encodeURIComponent(oauthId)}`),
  oauthLoginAccepted: (oauthId) => postReply("/api/auth/oauth", { oauthId, acceptRisk: true }),
  oauthLogout: (oauthId) => post("/api/auth/logout", { oauthId }),
  oauthLogoutAll: () => post("/api/auth/logout-all", {}),
  oauthCode: (oauthId, code) => post("/api/auth/oauth-code", { oauthId, code }),
  reloginRestored: (oauthId) => post("/api/auth/relogin-restored", { oauthId }),
  asksage: () => getData("/api/asksage"),
  saveAsksage: (opts) => post("/api/asksage", opts),
  asksageTokens: () => getData("/api/asksage/tokens"),
  asksageDatasets: () => getData("/api/asksage/datasets"),
  asksagePersonas: () => getData("/api/asksage/personas"),
  applyPersona: (id) => post("/api/asksage/persona", id ? { id } : { clear: true }),
  headroom: () => getData("/api/headroom"),
  setHeadroom: (enabled) => post("/api/headroom", { enabled }),
  intelNews: () => getData("/api/intel-news"),
  personal: () => getData("/api/personal"),
  personalEnable: (enabled) => post("/api/personal/enable", { enabled }),
  personalAiExtract: (enabled) => post("/api/personal/ai-extract", { enabled }),
  personalSetup: (passphrase) => post("/api/personal/setup", { passphrase }),
  personalUnlock: (passphrase) => post("/api/personal/unlock", { passphrase }),
  personalLock: () => post("/api/personal/lock", {}),
  personalChangePassphrase: (which, current, next) => post("/api/personal/passphrase", { which, current, next }),
  kgDeviceStatus: () => (shell?.kgDeviceStatus ? shell.kgDeviceStatus().catch(() => null) : Promise.resolve(null)),
  kgDeviceEnroll: (passphrase, opts) => (shell?.kgDeviceEnroll ? shell.kgDeviceEnroll({ passphrase, ...opts }) : Promise.resolve(KG_DEVICE_DESKTOP_ONLY)),
  kgDeviceUnlock: () => (shell?.kgDeviceUnlock ? shell.kgDeviceUnlock() : Promise.resolve(KG_DEVICE_DESKTOP_ONLY)),
  kgDeviceAuto: (on) => (shell?.kgDeviceAuto ? shell.kgDeviceAuto(on) : Promise.resolve(false)),
  kgDeviceForget: () => (shell?.kgDeviceForget ? shell.kgDeviceForget() : Promise.resolve(false)),
  onKgDeviceUnlocked: (cb) => { shell?.onKgDeviceUnlocked?.(cb); },
  personalScope: (scope) => post("/api/personal/scope", { scope }),
  personalCuiSetup: (passphrase) => post("/api/personal/cui/setup", { passphrase }),
  personalCuiUnlock: (passphrase) => post("/api/personal/cui/unlock", { passphrase }),
  personalCuiLock: () => post("/api/personal/cui/lock", {}),
  personalCuiMigrate: () => post("/api/personal/cui/migrate", {}),
  personalCuiDestroy: () => post("/api/personal/cui/destroy", {}),
  personalGraph: (scope) => getData(`/api/personal/graph${scope ? `?scope=${encodeURIComponent(scope)}` : ""}`),
  personalForget: (factId) => post("/api/personal/forget", { factId }),
  personalRelate: (from, to, relation) => post("/api/personal/relate", { from, to, relation }),
  personalUnrelate: (from, to, relation) => post("/api/personal/unrelate", { from, to, relation }),
  personalImport: (path, model) => post("/api/personal/import", { path, model: !!model }),
  personalImportStatus: (jobId) => getData(`/api/personal/import/status${jobId ? `?jobId=${encodeURIComponent(jobId)}` : ""}`),
  personalImportCancel: (jobId) => post("/api/personal/import/cancel", { jobId }),
  personalImportEstimate: (path) => post("/api/personal/import/estimate", { path }),
  chatFileLink: (href, laneId) => post("/api/chat/file-link", { href, laneId }),
  chatMediaUrl: (href, link, laneId) => {
    const params = new URLSearchParams({ href, path: link.path, t: TOKEN });
    if (laneId !== undefined) params.set("laneId", laneId);
    if (link.outside) params.set("outside", "yes");
    return "/api/chat/media?" + params;
  },
  editorRead: (path) => post("/api/editor/file", { path }),
  editorSave: (opts) => post("/api/editor/save", opts),
  personalExportVault: (opts) => post("/api/personal/vault", opts),
  personalCuiArchive: (opts) => post("/api/personal/cui-archive", opts),
  personalExports: () => getData("/api/personal/exports"),
  workspace: () => getData("/api/workspace"),
  setWorkspace: (path) => post("/api/workspace", { path }),
  cloneWorkspace: (url, pat) => post("/api/workspace/clone", { url, ...(pat ? { pat, patSaved: true } : {}) }),
  removeRecentWorkspace: (path) => post("/api/workspace/recent-remove", { path }),
  workspaceSetupProfile: () => getData("/api/workspace/setup-profile"), // P-WSSETUP
  agentsInit: (purpose, scan) => post("/api/workspace/agents-init", { purpose, scan }), // P-WSSETUP
  workspaceSetupDismiss: () => post("/api/workspace/setup-dismiss", {}), // P-WSSETUP
  pickFolder: (opts) => (shell?.pickFolder ? shell.pickFolder(opts) : Promise.resolve(null)),
  pickFolderNative: (opts) => post("/api/fs/pickfolder", opts ?? {}), // P-FS.2 (ADR-0265)
  pickFile: (opts) => (shell?.pickFile ? shell.pickFile(opts) : Promise.resolve(null)), // P-NETWL.1
  credStore: (input) => (shell?.credStore ? shell.credStore(input) : Promise.resolve({ error: "os-encryption-unavailable" })), // P-NETWL.1 (fail-closed in browser)
  credStoreFile: (input) => (shell?.credStoreFile ? shell.credStoreFile(input) : Promise.resolve({ error: "os-encryption-unavailable" })), // P-NETWL.2
  credRotate: (input) => (shell?.credRotate ? shell.credRotate(input) : Promise.resolve({ error: "os-encryption-unavailable" })), // P-KEYS.2
  credRotateFile: (input) => (shell?.credRotateFile ? shell.credRotateFile(input) : Promise.resolve({ error: "os-encryption-unavailable" })), // P-KEYS.2
  credList: () => (shell?.credList ? shell.credList() : Promise.resolve([])), // P-NETWL.1
  credDelete: (ref) => (shell?.credDelete ? shell.credDelete(ref) : Promise.resolve({ error: "os-encryption-unavailable" })), // P-NETWL.1 (fail-closed in browser)
  credEncryptionAvailable: () => (shell?.credEncryptionAvailable ? shell.credEncryptionAvailable() : Promise.resolve(false)), // P-NETWL.1
  // P-SECRET-INTAKE.1 (ADR-0476): the agent-triggered secret dialog.
  secretPending: async () => {
    const d: unknown = await getData("/api/secret/pending");
    const list = d && typeof d === "object" && "requests" in d && Array.isArray(d.requests) ? d.requests : [];
    return list.filter((r): r is SecretRequestView => !!r && typeof r === "object" && typeof Reflect.get(r, "id") === "string" && typeof Reflect.get(r, "name") === "string");
  },
  secretSubmit: (id, value, confirmReplace) => secretStore("/api/secret/submit", { id, value, confirmReplace }),
  secretSubmitFile: (id, path, confirmReplace) => secretStore("/api/secret/submit-file", { id, path, confirmReplace }),
  secretCancel: async (id) => {
    const d: unknown = await post("/api/secret/cancel", { id });
    return !!d && typeof d === "object" && "cancelled" in d && d.cancelled === true;
  },
  secretFallback: async (id, confirmReplace) => {
    try {
      const res = await fetch("/api/secret/fallback", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ id, confirmReplace }) });
      const j: unknown = await res.json();
      const data = j && typeof j === "object" && "data" in j ? j.data : null;
      const path = data && typeof data === "object" && "path" in data && typeof data.path === "string" ? data.path : "";
      if (path) return { ok: true, path };
      const error = j && typeof j === "object" && "error" in j && typeof j.error === "string" ? j.error : "the text file could not be prepared";
      return { ok: false, error };
    } catch { return { ok: false, error: "the LUCID engine could not be reached" }; }
  },
  secretFallbackWait: (id) => secretStore("/api/secret/fallback/wait", { id }),
  secretManagerInfo: async () => {
    const d: unknown = await getData("/api/secret/manager");
    if (!d || typeof d !== "object" || !("enterprise" in d)) return null;
    return { enterprise: d.enterprise === true, note: "note" in d && typeof d.note === "string" ? d.note : "" };
  },
  secretManagerRecord: async (input) => {
    const d: unknown = await post("/api/secret/manager", input);
    if (!d || typeof d !== "object" || !("detail" in d) || typeof d.detail !== "string") return null;
    return { saved: "saved" in d && d.saved === true, recorded: "recorded" in d && d.recorded === true, enterprise: "enterprise" in d && d.enterprise === true, detail: d.detail };
  },
  vaultDest: async <T>(path: string, body?: unknown): Promise<{ ok: boolean; data?: T; error?: string }> => { // P-VAULT-DEST.1 (ADR-0478)
    try {
      const res = await fetch(path, body === undefined
        ? { cache: "no-store", headers: authHeaders() }
        : { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
      const j: unknown = await res.json().catch(() => null);
      // The engine's own vault route envelope; the caller names the documented data shape it reads.
      if (j && typeof j === "object" && "ok" in j) { const envelope = j as { ok: boolean; data?: T; error?: string }; return envelope; }
      return { ok: false, error: `the engine answered HTTP ${res.status}` };
    } catch { return { ok: false, error: "the engine did not answer" }; }
  },
  whitelistList: async () => (await getData("/api/whitelist")) ?? [], // P-NETWL.2
  whitelistUpsert: (entry) => post("/api/whitelist", entry), // P-NETWL.2
  whitelistRemove: async (id) => { await post("/api/whitelist/remove", { id }); }, // P-NETWL.2
  whitelistPosture: async () => (await getData("/api/whitelist/posture")) ?? { allowAll: true, allowWebSearch: true, managedLocked: false, unreadable: [] }, // P-NETWL.5
  setWhitelistPosture: (patch) => post("/api/whitelist/posture", patch), // P-NETWL.5
  capturePreview: (rect) => (shell?.capturePreview ? shell.capturePreview(rect) : Promise.resolve(null)), // P-PREVIEW.1
  previewEgressAllows: async (url) => { const d = await getData(`/api/preview/egress-check?url=${encodeURIComponent(url)}`); return !!(d as { allow?: boolean } | null)?.allow; }, // P-PREVIEW.3b
  previewFile: async (path) => { const d = await getData(`/api/preview/file?path=${encodeURIComponent(path)}`); const h = (d as { html?: unknown } | null)?.html; return typeof h === "string" ? h : null; }, // P-PREVIEW.4
  // P-PREVIEW-PWA.4 (ADR-0335): does the target resolve, without reading it? One `stat` server-side. Needed
  // because /api/preview/serve reports a FAILURE with HTTP 200 and an HTML body, so a rendered error page is
  // indistinguishable from a rendered app on this side of the wire. Fail-closed: any doubt reads as false.
  previewProbe: async (path) => {
    const d = await getData(`/api/preview/probe?path=${encodeURIComponent(path)}`);
    const r = d as { resolves?: unknown } | null;
    return r?.resolves === true;
  },
  previewProbeInfo: async (path, remote) => { // P-PREVIEW-CURTAIN.1 (ADR-0621)
    const d = await getData(`/api/preview/probe?path=${encodeURIComponent(path)}${remote ? "&remote=1" : ""}`);
    const r = (d ?? {}) as { resolves?: unknown; kind?: unknown; bytes?: unknown; status?: unknown; error?: unknown };
    return {
      resolves: r.resolves === true,
      ...(typeof r.kind === "string" ? { kind: r.kind } : {}),
      ...(typeof r.bytes === "number" ? { bytes: r.bytes } : {}),
      ...(typeof r.status === "number" ? { status: r.status } : {}),
      ...(typeof r.error === "string" ? { error: r.error } : d ? {} : { error: "the engine did not answer" }),
    };
  },
  // P-PREVIEW.4b. The `v` nonce makes every deliberate load a FRESH navigation: assigning an iframe src
  // its current value does not renavigate in Chromium, so without it a re-open (or a re-edit of the same
  // file) kept showing the previously served document forever, no matter what was on disk. The server
  // ignores `v`; the response is already no-store, the nonce only defeats the same-URL no-op.
  previewServeUrl: (path) => {
    const address = `/api/preview/serve?path=${encodeURIComponent(path)}`, stamp = `&v=${Date.now().toString(36)}`;
    return companion() ? frameAddress(address + stamp, TOKEN) : frameAddress(address, TOKEN) + stamp;
  },
  previewImage: (dataUrl) => post("/api/preview/image", { dataUrl }) as Promise<{ path: string } | null>, // P-IMG.1 (ADR-0208)
  cachePreviewShot: async (png) => { await post("/api/preview/shot-cache", { png }); }, // P-PREVIEW.3a-shot
  previewInspectNext: () => getData("/api/preview/inspect/next"), // P-PREVIEW.6b
  previewInspectResult: async (id, result) => { await post("/api/preview/inspect/result", { id, result }); }, // P-PREVIEW.6b
  previewElectronDetect: (path) => getData(`/api/preview/electron-detect?path=${encodeURIComponent(path)}`), // P-PREVIEW.7
  previewElectronLaunch: (path) => post("/api/preview/electron-launch", { path }), // P-PREVIEW.7
  // ── P-BROWSER.1 (wave 2): the agent-controlled visible browser window (BrowserFeature section) ──
  browserStatus: async () => { // fail-open null: a malformed/missing status just hides the pill
    const v: unknown = await getData("/api/browser/status");
    if (!v || typeof v !== "object" || !("active" in v)) return null;
    const s = v as Partial<BrowserStatusView>; // safe view: presence-checked object; fields re-defaulted below
    return { active: s.active === true, title: typeof s.title === "string" ? s.title : "", url: typeof s.url === "string" ? s.url : "", startedAt: typeof s.startedAt === "number" ? s.startedAt : null, shots: typeof s.shots === "number" ? s.shots : 0 };
  },
  browserShot: async () => { const d: unknown = await getData("/api/browser/shot"); return d && typeof d === "object" && "png" in d && typeof d.png === "string" ? d.png : null; },
  browserClose: async () => { await post("/api/browser/close", {}); },
  browserStop: async () => { await post("/api/browser/close", {}); }, // the turn-stop half is renderer-side
  subagents: (laneId) => getData(laneId ? `/api/subagents?laneId=${encodeURIComponent(laneId)}` : "/api/subagents"), // P-TASK.5; P-VIZ.4: a lane's runs
  systemStatus: async (fresh) => { // P-SYSRES.1: fail-open - malformed/missing reads as null (never blocks)
    const v: unknown = await getData(`/api/system${fresh ? "?fresh=1" : ""}`).catch(() => null);
    return isSystemStatus(v) ? v : null;
  },
  // CREATOR-0 (ADR-0279): identity + feature reveal. A null (old backend, failed call) means NO Creator
  // surface renders - absent, never a grayed hint.
  buildInfo: async () => {
    const v: unknown = await getData("/api/build-info").catch(() => null);
    const o = v as BuildInfoView | null;
    return o && typeof o.creatorBuild === "boolean" && !!o.features ? o : null;
  },
  creatorResources: async (fresh) => {
    const v: unknown = await getData(`/api/creator/resources${fresh ? "?fresh=1" : ""}`).catch(() => null);
    return isCreatorResources(v) ? v : null;
  },
  creatorStudio: async () => {
    const v: unknown = await getData("/api/creator/registry").catch(() => null);
    return isCreatorStudio(v) ? v : null;
  },
  creatorLibrary: async (op) => {
    try {
      const res = await fetch("/api/creator/library", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(op) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: unknown };
      return { ok: !!body.ok, error: body.error, view: isCreatorStudio(body.data) ? body.data : null };
    } catch { return { ok: false, error: "The Creator library did not answer.", view: null }; }
  },
  creatorTrackAudio: async (id) => {
    const v = await getData(`/api/creator/track?id=${encodeURIComponent(id)}`).catch(() => null) as { audioB64?: unknown; mime?: unknown; title?: unknown } | null;
    return v && typeof v.audioB64 === "string" && typeof v.mime === "string"
      ? { audioB64: v.audioB64, mime: v.mime, title: typeof v.title === "string" ? v.title : "" }
      : null;
  },
  creatorEndpoint: async (input) => {
    try {
      const res = await fetch("/api/creator/endpoint", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string };
      return { ok: !!body.ok, error: body.error };
    } catch { return { ok: false, error: "The Creator registry did not answer." }; }
  },
  creatorTarget: async (input) => {
    try {
      const res = await fetch("/api/creator/target", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string };
      return { ok: !!body.ok, error: body.error };
    } catch { return { ok: false, error: "The Creator monitor did not answer." }; }
  },
  // CREATOR-1 (ADR-0292): capability probes + job control.
  creatorProbe: async (providerId) => {
    try {
      const res = await fetch("/api/creator/probe", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(providerId ? { providerId } : {}) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { registry?: unknown } };
      const registry = body.data?.registry;
      return { ok: !!body.ok, error: body.error, registry: isCreatorStudio(registry) ? registry : null };
    } catch { return { ok: false, error: "The probe service did not answer.", registry: null }; }
  },
  creatorCancelJob: async (id) => {
    try {
      const res = await fetch("/api/creator/jobs", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ cancel: id }) });
      const body = await res.json() as { ok?: boolean; error?: string };
      return { ok: !!body.ok, error: body.error };
    } catch { return { ok: false, error: "The job service did not answer." }; }
  },
  // CREATOR-IMG (ADR-0291): image generation, artifacts, and the provider-free builders.
  creatorModels: async () => {
    const v = await getData("/api/creator/models").catch(() => null) as { models?: unknown; endpoint?: unknown; note?: unknown } | null;
    return v && Array.isArray(v.models)
      ? { models: v.models as CreatorModelView[], endpoint: typeof v.endpoint === "string" ? v.endpoint : "", note: typeof v.note === "string" ? v.note : "" }
      : null;
  },
  creatorGenerateImage: async (input) => {
    try {
      const res = await fetch("/api/creator/image", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { produced?: CreatorArtifactView[] } };
      return { ok: !!body.ok, error: body.error, produced: body.data?.produced };
    } catch { return { ok: false, error: "The image service did not answer." }; }
  },
  creatorArtifacts: async () => {
    const v = await getData("/api/creator/artifacts").catch(() => null) as { artifacts?: unknown } | null;
    return v && Array.isArray(v.artifacts) ? v.artifacts as CreatorArtifactView[] : null;
  },
  creatorArtifactData: async (id) => {
    const v = await getData(`/api/creator/artifacts?id=${encodeURIComponent(id)}`).catch(() => null) as { artifact?: unknown; dataUrl?: unknown } | null;
    return v && typeof v.dataUrl === "string" && v.artifact ? { artifact: v.artifact as CreatorArtifactView, dataUrl: v.dataUrl } : null;
  },
  creatorStoreArtifact: async (input) => {
    try {
      const res = await fetch("/api/creator/artifact", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { artifact?: CreatorArtifactView } };
      return { ok: !!body.ok, error: body.error, artifact: body.data?.artifact };
    } catch { return { ok: false, error: "The image service did not answer." }; }
  },
  creatorBuildSheet: async (input) => {
    try {
      const res = await fetch("/api/creator/sheet", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { artifact?: CreatorArtifactView; css?: string; manifest?: string } };
      return { ok: !!body.ok, error: body.error, artifact: body.data?.artifact, css: body.data?.css, manifest: body.data?.manifest };
    } catch { return { ok: false, error: "The image service did not answer." }; }
  },
  creatorBuildGif: async (input) => {
    try {
      const res = await fetch("/api/creator/gif", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(input) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { artifact?: CreatorArtifactView } };
      return { ok: !!body.ok, error: body.error, artifact: body.data?.artifact };
    } catch { return { ok: false, error: "The image service did not answer." }; }
  },
  // CREATOR-2 (ADR-0286): the session payload carries audio bytes + peaks, so it is returned TOP-LEVEL
  // (never mirrored under `data` as well - that would double a multi-MB body). The shape gate keeps a
  // malformed answer from opening a half-document.
  creatorEditorOpen: async (opts) => {
    try {
      const res = await fetch("/api/creator/editor/open", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(opts) });
      const body = await res.json() as { ok?: boolean; error?: string; session?: unknown };
      if (!body.ok) return { ok: false, error: body.error };
      return isEditorSession(body.session)
        ? { ok: true, session: body.session }
        : { ok: false, error: "The editor answered with a session this build cannot read." };
    } catch { return { ok: false, error: "The audio editor did not answer." }; }
  },
  creatorEditorSave: async (opts) => {
    try {
      const res = await fetch("/api/creator/editor/save", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(opts) });
      const body = await res.json() as { ok?: boolean; error?: string; trackId?: string };
      return { ok: !!body.ok, error: body.error, trackId: body.trackId };
    } catch { return { ok: false, error: "The audio editor did not answer." }; }
  },
  // CREATOR-WHISTLE (ADR-0432): the measured alignment. Same fail-closed gate as open: a payload this
  // build cannot read is a named refusal, and the pane keeps its derived document.
  creatorEditorAlign: async (opts) => {
    try {
      const res = await fetch("/api/creator/align", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(opts) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: unknown };
      if (!body.ok) return { ok: false, error: body.error ?? "Whistle refused without a reason." };
      return isEditorAlignData(body.data)
        ? { ok: true, data: body.data }
        : { ok: false, error: "Whistle answered with an alignment this build cannot read." };
    } catch { return { ok: false, error: "The alignment route did not answer." }; }
  },
  // CREATOR-5 (ADR-0289): both gates are fail-closed. A tracks payload this build cannot read paints
  // NOTHING (null), rather than a mixer sitting on a format nobody reported; a report missing its own
  // measurements becomes a named refusal, rather than blanks where a peak and a clip count belong.
  creatorMixerTracks: async () => {
    const v: unknown = await getData("/api/creator/mixer/tracks").catch(() => null);
    return isMixerTracksPayload(v) ? v : null;
  },
  creatorMixerRender: async (opts) => {
    try {
      const res = await fetch("/api/creator/mixer/render", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(opts) });
      const body = await res.json() as { ok?: boolean; error?: string };
      if (!body.ok) return { ok: false, error: body.error ?? "The mixer refused the render and did not say why." };
      return isRenderMixReport(body) ? body : { ok: false, error: "The mixer answered with a report this build cannot read." };
    } catch { return { ok: false, error: "The mixer did not answer." }; }
  },
  creatorRender: async (opts) => {
    try {
      const res = await fetch("/api/creator/render", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(opts) });
      const body = await res.json() as { ok?: boolean; error?: string; data?: { run?: unknown } };
      // A refusal that never reached the pipeline (no endpoint, no template) carries no run object at all,
      // so the error stands on its own; a run that came back malformed is refused rather than painted.
      if (!isPipelineRunView(body.data?.run)) return { ok: false, error: body.error ?? "The render service answered with a run this build cannot read." };
      return { ok: !!body.ok, error: body.error, run: body.data.run };
    } catch { return { ok: false, error: "The render service did not answer." }; }
  },
  // Creator free stack: dgx-avatar, HyperFrames, dgx-cad, and the Private AI Platform endpoint mailbox.
  creatorAvatarTemplates: (endpointId, engine) =>
    creatorCall(`/api/creator/avatar/templates?endpointId=${encodeURIComponent(endpointId)}&engine=${encodeURIComponent(engine)}`, {},
      (d): d is AvatarTemplatesView => !!d && typeof d === "object" && "templates" in d && Array.isArray(d.templates) && "folders" in d && Array.isArray(d.folders),
      "The avatar endpoint did not answer."),
  creatorAvatarRender: (input) =>
    creatorCall("/api/creator/avatar/render", jsonInit(input),
      (d): d is { jobId: string; remoteJobId: string } => hasString(d, "jobId") && hasString(d, "remoteJobId"),
      "The avatar service did not answer."),
  creatorAvatarJob: (jobId) =>
    creatorCall(`/api/creator/avatar/job?jobId=${encodeURIComponent(jobId)}`, {},
      (d): d is AvatarJobStatusView => hasString(d, "state") && hasString(d, "stage") && hasString(d, "message"),
      "The avatar service did not answer."),
  creatorHyperframesRender: (input) =>
    creatorCall("/api/creator/hyperframes/render", jsonInit(input), (d): d is { jobId: string } => hasString(d, "jobId"), "The HyperFrames renderer did not answer."),
  creatorOpenfilmLook: (input) =>
    creatorCall("/api/creator/openfilm/look", jsonInit(input), (d): d is { jobId: string; note: string } => hasString(d, "jobId") && hasString(d, "note"), "The OpenFilm runner did not answer."),
  creatorOpenfilmRender: (input) =>
    creatorCall("/api/creator/openfilm/render", jsonInit(input), (d): d is { jobId: string; note: string } => hasString(d, "jobId") && hasString(d, "note"), "The OpenFilm runner did not answer."),
  creatorOpenfilmJob: (jobId) =>
    creatorCall(`/api/creator/openfilm/job?jobId=${encodeURIComponent(jobId)}`, {}, isOpenfilmJob, "The OpenFilm runner did not answer."),
  // CREATOR-DRIFT: the Drift status, one tool call through the engine's CUI gate, and the library import.
  creatorDriftStatus: (since) =>
    creatorCall(`/api/creator/drift/status${since !== undefined ? `?since=${encodeURIComponent(String(since))}` : ""}`, {}, isDriftStatus, "The engine did not answer about Drift."),
  creatorDriftCall: (tool, args) =>
    creatorCall("/api/creator/drift/call", jsonInit({ tool, args: args ?? {} }), isDriftCall,
      "Drift did not answer. In Drift: Settings -> Agent access -> On, then Refresh."),
  creatorDriftLibrary: (input) =>
    creatorCall("/api/creator/drift/library", jsonInit(input),
      (d): d is { artifact: CreatorArtifactView; path: string } => !!d && typeof d === "object" && "artifact" in d && !!d.artifact && typeof d.artifact === "object" && hasString(d.artifact, "id") && hasString(d, "path"),
      "The library import did not answer."),
  creatorCadInspect: (endpointId, name, bytes) =>
    creatorCall(`/api/creator/cad/inspect?endpointId=${encodeURIComponent(endpointId)}&name=${encodeURIComponent(name)}`,
      // The raw file bytes ride a JSON content-type on purpose: the engine's origin guard admits only
      // application/json POSTs, and the inspect route reads the body as bytes (no base64 doubling of 200 MB).
      { method: "POST", body: bytes, type: "application/json" }, isCadInspect, "The CAD service did not answer."),
  creatorCadModel: (input) =>
    creatorCall("/api/creator/cad/model", jsonInit(input),
      (d): d is { jobId?: string; result: CadModelResultView } => !!d && typeof d === "object" && "result" in d && isCadModelResult(d.result),
      "The CAD service did not answer."),
  creatorCadArtifact: async (endpointId, id) => {
    try {
      const res = await fetch(`/api/creator/cad/artifact?endpointId=${encodeURIComponent(endpointId)}&id=${encodeURIComponent(id)}`, { cache: "no-store", headers: authHeaders() });
      // A refusal is the usual JSON envelope; bytes are anything else.
      if ((res.headers.get("content-type") ?? "").includes("application/json")) {
        const body = await res.json() as { error?: unknown };
        return { ok: false, error: typeof body.error === "string" ? body.error : "The CAD artifact was refused." };
      }
      if (!res.ok) return { ok: false, error: `The CAD artifact could not be fetched (HTTP ${res.status}).` };
      const disp = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(res.headers.get("content-disposition") ?? "");
      return { ok: true, data: { blob: await res.blob(), name: disp ? decodeURIComponent(disp[1]!) : `${id}.bin` } };
    } catch { return { ok: false, error: "The CAD service did not answer." }; }
  },
  creatorImportMailbox: () =>
    creatorCall("/api/creator/endpoint/import-mailbox", jsonInit({}),
      (d): d is { imported: string[]; rejected: { file: string; reason: string }[] } =>
        !!d && typeof d === "object" && "imported" in d && Array.isArray(d.imported) && "rejected" in d && Array.isArray(d.rejected),
      "The endpoint mailbox did not answer."),
  designPushState: (input) =>
    creatorCall("/api/creator/design/state", jsonInit(input), isDesignStateAck, "The Design state route did not answer."),
  designPullOps: (since) =>
    creatorCall(`/api/creator/design/ops?since=${encodeURIComponent(String(Math.max(0, Math.floor(since))))}`, {}, isDesignOpsPull, "The Design ops route did not answer."),
  designAckOps: (input) =>
    creatorCall("/api/creator/design/ops/ack", jsonInit(input), (d): d is unknown => true, "The Design ops route did not answer."),
  designExport: (input) =>
    creatorCall("/api/creator/design/export", jsonInit(input), isDesignExportResult, "The Design export route did not answer."),
  visionCall: (op, body) =>
    creatorCall(`/api/creator/vision/${op}`, jsonInit(body), (d): d is unknown => d !== undefined && d !== null, "The DGX vision route did not answer."),
  visionJob: (jobId) =>
    creatorCall(`/api/creator/vision/job?jobId=${encodeURIComponent(jobId)}`, {}, isVisionJobStatus, "The DGX vision route did not answer."),
  // P-INTERJECT.1/.2 (wave 2, TurnControls section): mid-turn interjects.
  // ADR-0414: NOT `post()`, which keeps only `data` and so turned every refusal into the same null.
  interject: async (target, text, opts) => {
    try {
      const r = await fetch("/api/interject", { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify({ target, text, ...(opts?.live ? { live: true } : {}), ...(opts?.guest ? { guest: true } : {}) }) });
      const j = await r.json() as { ok?: unknown; code?: unknown; error?: unknown; data?: { pending?: unknown } };
      if (j?.ok === true) return { ok: true, pending: Number(j.data?.pending) || 0 };
      const reason = typeof j?.error === "string" && j.error ? j.error : "the engine refused the note";
      return { ok: false, code: typeof j?.code === "string" ? (j.code as InterjectRefusal) : "unreachable", reason };
    } catch {
      return { ok: false, code: "unreachable", reason: "LUCID could not reach its engine" };
    }
  },
  stopCall: (target) => post("/api/liveness/stop-call", { target }), // P-LIVENESS.1 (ADR-0418)
  listDir: (path) => getData(`/api/fs/list${path ? `?path=${encodeURIComponent(path)}` : ""}`),
  revealPath: (path) => (shell?.revealPath ? shell.revealPath(path) : Promise.resolve(false)),
  canRevealPath: () => !!shell?.revealPath,
  mutePreview: (on) => { void shell?.mutePreview?.(on); },
  openExternal: (url) => (shell?.openExternal ? shell.openExternal(url) : Promise.resolve(false)),
  openRemoteSpokesAdmin: (url) => (shell?.openRemoteSpokesAdmin ? shell.openRemoteSpokesAdmin(url) : Promise.resolve(null)),
  showInFolder: (path) => (shell?.showInFolder ? shell.showInFolder(path) : Promise.resolve(false)), // P-FSREVEAL.1 (ADR-0212)
  canShowInFolder: () => !!shell?.showInFolder,
  // P-RECOVER.1 (ADR-0385): every answer is shape-checked here, so app.ts only ever sees the contract types.
  recoveryState: async () => recoveryStateFrom(await getTimed("/api/recovery/state", 10_000)),
  recoveryResume: async (sessionId) => {
    const d = await postTimed("/api/recovery/resume", { sessionId }, 60_000);
    if (!d || typeof d !== "object" || !("ok" in d) || typeof d.ok !== "boolean") return null;
    const sid = "sessionId" in d && typeof d.sessionId === "string" ? d.sessionId : undefined;
    const error = "error" in d && typeof d.error === "string" ? d.error : undefined;
    const incidentId = "incidentId" in d && isIncidentId(d.incidentId) ? d.incidentId : undefined;
    return { ok: d.ok, ...(sid ? { sessionId: sid } : {}), ...(error ? { error } : {}), ...(incidentId ? { incidentId } : {}) };
  },
  recoveryRecover: async () => {
    const d = await postTimed("/api/recovery/recover", {}, 90_000);
    if (!d || typeof d !== "object" || !("ok" in d) || typeof d.ok !== "boolean") return null;
    const incidentId = "incidentId" in d && isIncidentId(d.incidentId) ? d.incidentId : undefined;
    return {
      ok: d.ok,
      sessionId: "sessionId" in d && typeof d.sessionId === "string" ? d.sessionId : null,
      reason: "reason" in d && typeof d.reason === "string" ? d.reason : "",
      ...(incidentId ? { incidentId } : {}),
    };
  },
  engineProbe: async () => {
    const [health, status] = await Promise.all([probeRead("/api/session-health"), probeRead("/api/chat/status")]);
    return probeFrom(health, status);
  },
  incidents: async () => incidentList(await getTimed("/api/incidents", 10_000)),
  incidentReport: async (id) => {
    if (!isIncidentId(id)) return null;
    const d = await getTimed(`/api/incidents/report?id=${encodeURIComponent(id)}`, 10_000);
    return d && typeof d === "object" && "markdown" in d && typeof d.markdown === "string" ? d.markdown : null;
  },
  incidentSeen: async (id) => {
    if (!isIncidentId(id)) return false;
    const d = await postTimed("/api/incidents/seen", { id }, 10_000);
    return !!d && typeof d === "object" && "ok" in d && d.ok === true;
  },
  incidentUpdate: async (id, outcome, note) => {
    if (!isIncidentId(id)) return null;
    const d = await postTimed("/api/incidents/update", { id, outcome, ...(note ? { note: note.slice(0, 300) } : {}) }, 10_000);
    return isIncidentView(d) ? d : null;
  },
  restartEngine: async () => {
    if (!shell?.restartEngine) return null;
    // Main waits for the new engine's nonce health; bound the wait so a stuck restart still ends.
    const expired = Promise.withResolvers<null>();
    const timer = setTimeout(() => expired.resolve(null), 120_000);
    const answer = await Promise.race([shell.restartEngine().catch(() => null), expired.promise]);
    clearTimeout(timer);
    if (!answer || typeof answer.ok !== "boolean") return null;
    return { ok: answer.ok, reason: typeof answer.reason === "string" ? answer.reason : "", ...(isIncidentId(answer.incidentId) ? { incidentId: answer.incidentId } : {}) };
  },
  setZoom: (f) => {
    if (shell?.setZoom) { shell.setZoom(f); return; } // Electron: crisp native zoom
    // Browser: zoom #app and counter-scale its height so it still fills the viewport
    // exactly (so the layout reflows and the chat keeps its own scroll).
    const app = document.getElementById("app");
    if (app) { (app.style as any).zoom = String(f); app.style.height = `calc(100vh / ${f})`; }
    // the full-screen views mounted on <body> outside #app (the Knowledge World) read the same factor
    document.documentElement.style.setProperty("--ui-zoom", String(f));
  },
};
