// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/fleet_lanes.ts
//
// P-FLEET.L1 / P-FLEET.L2: local lanes - N concurrent headless LUCID agents on THIS machine, each its own
// gated omp subprocess (same `-e` security gate as the master session, invariant 4), its own ACP session
// (own cwd, own model), rendered as a mini window in the renderer's fleet grid and reported to the master
// agent via the fleet_status tool.
//
// Load-bearing decisions:
//   - Lane count is UNLIMITED (P-FLEET.L2). The only refusal is SUSTAINED machine pressure: CPU or memory
//     at/above 90% unbroken for 30 seconds (fleet_resources.ts over a rolling window of system_profile
//     samples). A spike is free; a refusal carries the measured percent AND how long it has held. The
//     window is fed by this manager's own low-cost ticker, so "sustained" is measured, not guessed.
//   - One turn at a time PER LANE (one ACP session per lane; overlapping prompts on one session would
//     cross collectors - the ADR-0268 lesson). Parallelism is across lanes.
//   - Permission asks are FAIL-CLOSED: every session/request_permission surfaces to the lane's mini
//     window as needs-approval and waits for the user; no answer within the cap, or no dashboard
//     listening, means DENY. Lanes have no standing allowlists in L1 - a worker lane asking to run
//     something risky is exactly the moment a human should look.
//   - The model defaults to whatever the MASTER session is using right now, unless the user picks
//     another in the lane's dropdown (session/set_config_option, the same mechanism the master uses).

import { basename, join } from "node:path";
import { stat } from "node:fs/promises"; // P-FLEET.L16: async stat runs OFF the event loop (statSync wedged it)
import { randomUUID } from "node:crypto";
import { ACPClient } from "./acp.ts";
import { endHolderProcess, HELD_BUSY_KEEP_MS, HELD_IDLE_KEEP_MS, HolderLink, holderIdentity, holderProcessAlive, type HeldLaneRecord, type HeldSpawn, type HolderIdentity, type HolderPool } from "./lane_holder.ts"; // P-HOLDER.1 (ADR-0534)
import { CHANNEL_ENV, mintChannelKey } from "../harness/omp/engine_channel.ts";
import { LaneChannels, withoutAgentToken } from "./lane_channel.ts"; // LH-03; P-SANDBOX.21 (ADR-0826 amendment 3)
import { isEngineWorktree, type EngineWorktree, type LaneGitScope } from "./git_broker.ts";
// P-FLEET.L14 (ADR-0337): one definition of the interactive client's capabilities, shared with acp_backend.
// Advertising `elicitation.form` is what lets omp reach this client for its OWN inner approval gate.
import { ACP_INTERACTIVE_CLIENT_CAPS } from "./acp_client_caps.ts";
// P-FLEET.L15 (ADR-0338): the SHARED answerer for omp's form elicitation. The lane used to hand-roll this
// and got both the options path and the response shape wrong, denying every gated tool call.
import { askToolName, classifyExecAsk, execFloor, execManagedDeny, execStore } from "./exec_policy.ts";
import { dangerModeAllowed } from "./managed_config.ts";
import { setAside } from "./bash_rules.ts";
import { CHANGES_SETTINGS, changesSettings, settingsCall } from "../harness/omp/own_settings.ts";
import { type WebTarget } from "../harness/omp/web_targets.ts";
import { ALLOWED_ONCE, AnnouncedTools, cardApproval, isAllowed, questionAbout, remoteRequest, shownPart, toolApproval } from "./tool_approval.ts"; // P-ASK.2 (ADR-0863)
import { browserPermission } from "./browser_permission.ts";
import { isLocalFileTarget } from "./local_file_target.ts";
import { managedPolicyNow } from "./managed_config.ts";
import { cuiLocked, lockdownBlocks, type WebAnswer, WebReads, webReadRule, type WebRule } from "./web_read_policy.ts"; // P-EGRESS.3 (ADR-0864)
import { askDigest, canonical, classifyAsk, MAX_REMOTE_INPUT, type RemoteAsk } from "./controller/remote_policy.ts";
import { FLEET_PRESSURE_PCT, FLEET_SUSTAIN_MS, laneAdmission, pressureOf, pushSample, type LaneAdmission, type PressureSample } from "./fleet_resources.ts";
import { sampleSystem, type SystemSnapshot } from "./system_profile.ts";
import { CompactionWatch, HEALTH_PROBE_NOTE, healthVerdict, newEpisode, onActivity, onProbe, onRecover, type HealthEpisode } from "./health_watch.ts";
import { parseTaskCall, pendingSnapshot, settleToolCall, trackToolCall, type PendingCall, type PendingView } from "./turn_pending.ts";
import { PendingWrites } from "./checkout_owners.ts"; // P-OWN.1: ownership only for writes that completed
import { DurationHistory, PROGRESS_TICK_MS, QUIET_MS, progressView, type ProgressView } from "./turn_progress.ts"; // P-PROGRESS.1
import { PulseTracker, oldestCallStart, pulseVerdict, stoppedCallNote, type SubagentSignal } from "./call_pulse.ts"; // P-LIVENESS.1 (ADR-0418)
import { stopCallProcesses, workerProcesses } from "./call_pulse_proc.ts"; // P-LIVENESS.1
import type { ProcRow } from "./leftover_reaper.ts";
import { WriteClaims, type WaitView } from "./write_claims.ts"; // P-WAIT.1: file-scoped write waits
import { toolInput, toolIntent } from "./tool_input.ts"; // P-PROGRESS.1: one extractor for lanes and the master
import { toolCode } from "./tool_code.ts";
import { StepTextJoiner } from "./step_text.ts"; // P-STEPTEXT.1: a paragraph break between a turn's tool steps
import type { AosLaneInput } from "./aos.ts"; // P-AOS.1 (ADR-0452): the fleet goal's view of a lane
import { laneHoldsSession, type OwnerLane } from "./session_owner.ts"; // P-SWITCH.2 (ADR-0404): one session, one owner
import type { RepoContext } from "./repo_identity.ts";
// P-REMOTE.16 (ADR-0431): the rich turn shapes a remote guest replays, and the desktop's one diffstat
// convention (pure, DOM-free) so a replay that sheds code to fit a frame still shows +/-.
import type { CollabToolRecord, CollabTranscriptTurn } from "./collab/frames.ts";
import { copyTool } from "./collab/turn_journal.ts";
import { toolChip } from "./renderer/answer_chips.ts";
import { ranTitle } from "./renderer/fleet_dock_model.ts"; // the `[ran: ...]` title rule the card strips by

/** Closed set. Everything the LED can show; no other values, ever. */
export type LaneStatus = "starting" | "working" | "needs-approval" | "awaiting-input" | "done" | "error" | "stopped";

/** P-FLEET.L6: how far an ALLOW reaches. "once" answers only the pending ask; "session" also remembers
 *  the ask's kind for the lane's lifetime. A deny never records anything, whatever the scope says. */
export type ApprovalScope = "once" | "session";
/** An allow counts from this long after the request opened, and after an answer on its lane was refused as `changed`:
 *  the second press of a double click lands on what was just painted. */
const ASK_SETTLE_MS = 500;
/** A lane's open request as the status shows it. `id` is new for every request, also for the same text and after a
 *  respawn or a reattach; an answer sends it back (`FleetLaneManager.answer`). */
export interface PendingApproval { id: string; summary: string; kind: string }
/** `changed`: the answer named another request than the open one, `pendingApproval`; nothing was answered. */
export interface AnswerResult { ok: boolean; changed?: true; pendingApproval?: PendingApproval }

export interface LaneView {
  id: string;
  name: string;
  cwd: string;
  model: string;
  status: LaneStatus;
  createdAt: number;
  lastActivityAt: number;
  /** Completed prompt turns. */
  turns: number;
  /** P-HOLDER.2 (ADR-0574): where a held lane's processes run from: `current` (this version's runtime copy),
   *  `previous` (an earlier version's copy: it keeps running across an update and picks up this one when started
   *  again), `install` (the install folder: an update cannot replace those files while it runs). Absent when the
   *  lane is this engine's own child (it ends with the engine). */
  heldRuntime?: "current" | "previous" | "install";
  /** P-FLEET.L4: a failed/stopped lane can re-send its last prompt (Retry) when one was recorded. */
  canRetry: boolean;
  /** P-FLEET.L4: how many times this lane has been respawned in place (same id, memory carried). */
  respawns: number;
  pendingApproval?: PendingApproval;
  /** P-FLEET.L6: this lane approves privileged actions WITHOUT asking. The in-omp security gate
   *  (invariant 4) still scans every tool call - auto mode removes only the human approval step. */
  autoApprove: boolean;
  /** P-FLEET.L6: ask kinds the user allowed for this lane's whole session ("allow for session"). */
  sessionAllow: string[];
  /** P-FLEET.L5: the omp ACP session id behind this lane - the key into its on-disk .jsonl history.
   *  Changes when a fallback recovery mints a fresh session; every id this lane has held is in the
   *  durable lane-session ledger. */
  sessionId: string | null;
  /** P-SWITCH.3 (ADR-0410): the MAIN session that was the hub when this spoke was created. A spoke keeps
   *  its hub for life: switching Main to another session never reparents it, so the orbit for that other
   *  session shows its own spokes and this one waits under its original hub. null only when the master
   *  had no session at spawn time (a spoke born before the first prompt): the orbit shows it under
   *  whichever hub is current. */
  hubSessionId: string | null;
  /** P-FLEET.L3: staged prompts waiting for the lane to go idle. Previews only - clamped text + image
   *  count; the full payloads live in the manager, drained FIFO one turn at a time. */
  queued: { text: string; images: number; files?: number }[]; // files: P-ATTACH.1 staged file count
  /** P-FLEET.L8: the MAIN composer is attached to this lane right now. Exactly one lane can hold this,
   *  so the grid renders one promoted card and the composer shows one badge. The lane keeps running
   *  regardless: promotion moves the renderer's prompt target, not the ACP session. */
  promoted: boolean;
  /** P-HEALTH.1: tool calls awaiting a result. Shown because it is the reason a long-silent lane is
   *  reported as `quiet` rather than probed or recovered, and a user who cannot see that just sees the
   *  harness doing nothing. */
  openCalls: number;
  /** P-HEALTH.1: the harness's last self-action on this lane, so the card can say "the harness probed
   *  this and it answered" instead of leaving the user to guess whether anything happened. */
  lastHealth?: { action: "probe" | "recover"; reason: string; at: number };
  /** P-FLEET.L19: the lane's LAST measured context accounting (the P-FLEET.L7 usage figures), kept by the
   *  manager so a composer attaching to an idle lane shows its real fill at once instead of "ctx --"
   *  until the lane's next turn. Absent until omp reports once; never estimated. */
  usage?: { used: number; size: number; cost: number };
  /** P-PROGRESS.1: the lane's live progress view (elapsed, last signal, open steps, liveness, estimate).
   *  Present while a turn runs or the child is dead; absent when idle. Computed at status time. */
  progress?: ProgressView;
  /** P-WAIT.1: one of the lane's writes waits for a file another worker's running turn is editing. */
  waiting?: WaitView;
  /** P-REPO.1 (ADR-0406): the repo this lane works on and where its commits go. Absent until the first
   *  background probe lands (the status poll never waits on git). */
  repo?: RepoContext;
}

/** P-FLEET.L3: a pasted image riding a lane prompt - the P-VISION.1 shape the master chat uses. */
export interface LaneImage { data: string; mimeType: string }

/** P-FLEET.L3: one staged lane prompt with its own images. P-ATTACH.1 (ADR-0598): and the ids of its staged
 *  files, kept as ids so the files' text is built (and scanned again) when the item runs, not when it was
 *  staged, and Copy / Update hand back the prompt the user typed. */
export interface StagedLanePrompt { text: string; images: LaneImage[]; attachments?: string[] }

/** P-ATTACH.1: turns a staged prompt's text plus its file ids into the text that is sent, or refuses it. */
export type LaneAttachmentExpander = (text: string, ids: string[]) => Promise<{ ok: true; text: string } | { ok: false; error: string }>;

/** P-FLEET.L3 (mirrors P-CHAT.1): the code a write/edit tool call authored, pulled from its rawInput at
 *  call time - a write's whole `content`, or an edit's joined `oldText`/`newText` pair (rendered as a
 *  diff), or omp's hashline `patch`. Bounded at the wire; already gate-scanned (same tool_call text). */
export interface LaneToolCode { path: string; content?: string; oldText?: string; newText?: string; patch?: string }

export type LaneEvent =
  | { type: "token" | "thinking"; text: string }
  /** P-FLEET.L7: `input` is the bounded, code-stripped rawInput JSON, literally "the command used". A
   *  bash/read/search/fetch call authors no code, so before L7 its chevron had nothing to reveal and the
   *  card could only show the title. This carries the arguments so a lane chip drills down like a master
   *  composer chip does. Code fields are stripped because `code` already carries them. */
  /** P-PROGRESS.1: `id` is omp's toolCallId and `status` the ACP status, so a tool_call_update settles the
   *  step the tool_call opened (done / failed, with `elapsedMs`) instead of painting a second row; `intent`
   *  is the agent's own `i` phrase, the plain-words "what it is doing" line. */
  | { type: "tool"; id?: string; name: string; detail: string; code?: LaneToolCode; input?: string; intent?: string; status?: "open" | "done" | "failed"; elapsedMs?: number }
  /** P-VIZ.4 (ADR-0625): the lane's `task` call delegated to subagents (the same shape the master chat's
   *  `subagent` event has; `id` is the task call's toolCallId, so its `tool` settle names the batch). The
   *  call's own `tool` event still rides beside it, so a card that ignores this event loses nothing. */
  | { type: "subagent"; id: string; agent: string; title: string; assignments: string[]; names?: string[] }
  /** P-PROGRESS.1: the lane's progress view, every PROGRESS_TICK_MS while its turn runs. Never activity. */
  | { type: "progress"; progress: ProgressView }
  /** P-WAIT.1: a write in this turn waits for a file another worker is editing (write_claims.ts). */
  | { type: "waiting"; wait: WaitView }
  | { type: "permission"; id: string; summary: string; kind: string }
  /** P-FLEET.L6: an ask was granted WITHOUT a human - full auto-mode or a standing session allow. */
  | { type: "auto-approved"; summary: string; mode: "auto" | "session" }
  /** P-CTRL-REMOTE.1 (ADR-0531): a remote lane's tier policy ran an action on its own or refused it outright. */
  | { type: "policy"; verdict: "allowed" | "blocked"; summary: string; tier: string; reason: string }
  /** P-FLEET.L7: the provider's context accounting for THIS lane, so a promoted lane can drive the
   *  composer's token meter with its own figures instead of the master's. `used`/`size` are context
   *  tokens and window; `cost` is USD. All three are MEASURED: the lane emits nothing until omp reports. */
  | { type: "usage"; used: number; size: number; cost: number }
  /** P-HEALTH.1: the harness acted on this lane by itself (probe or in-place recover), so the card and
   *  the token meter can show the user that the stall was handled without an app restart. */
  | { type: "health"; action: "probe" | "recover"; reason: string; /** P-HEALTH.3: the run did not continue on its own, so the user has to act. Only then does the chat keep a note. */ needsUser?: boolean }
  | { type: "status"; status: LaneStatus }
  | { type: "done" }
  | { type: "error"; message: string }
  /** P-FLEET.STAGE1 (ADR-0609): a prompt sent with a stage id found the lane busy and was staged instead of
   *  refused; `queued` is the lane's queue length after it. */
  | { type: "staged"; queued: number };

export interface FleetStatusData {
  lanes: LaneView[];
  /** Latest pressure evidence + the echoed policy. There is NO lane cap (P-FLEET.L2). */
  resources: {
    cpuPct: number | null;
    memPct: number | null;
    /** The pressure line, in percent. */
    pressurePct: number;
    /** How long pressure must hold before a lane is refused, in ms. */
    sustainMs: number;
    /** Unbroken ms at/above the line right now, per metric. 0 = clear or still just a burst. */
    cpuHotMs: number;
    memHotMs: number;
  };
  masterModel: string;
  /** P-SWITCH.3 (ADR-0410): the master session that is the hub RIGHT NOW. The orbit shows the spokes
   *  whose `hubSessionId` is this (or null); every other live spoke stays under its own hub, listed in
   *  the orbit's Hubs panel. null when the master has no session yet. */
  hub: string | null;
}

// P-FLEET.L4 (ADR-0274): there is NO lane turn clock. ADR-0186's ten-minute deadline killed exactly the
// turns worth running (the master lost its clock in P-STALL.2, ADR-0263; lanes now match). Child DEATH is
// event-driven - acp.ts die() rejects every pending request the instant the process exits - so a prompt
// with no timeout is raced against the child's life, not against a wall clock. Silence is patience;
// Cancel and Stop remain the human's levers.
/** An unanswered approval is a DENY after this long (fail-closed; the ask stays visible until then). */
const APPROVAL_TIMEOUT_MS = 600_000;
/** ACP handshake bounds (P-KG-INGEST.5, ADR-0264: every request carries a clock). */
const HANDSHAKE_MS = 30_000;
/** P-FLEET.L16: how long the spawn-time directory check may wait for the filesystem to answer. Ten
 *  seconds is generous for a healthy disk and short enough that a OneDrive hydration stall reads as
 *  the refusal it is instead of a frozen button. */
const STAT_DIR_MS = 10_000;
/** The transcript kept per lane: what promote() seeds the main composer with, what a remote guest's
 *  lane-sync replays, and what the recovery preamble is built from. Oldest turns fall off first. */
export const TRANSCRIPT_MAX_TURNS = 40;
/** Per-turn memory ceiling for the KEPT text. Generous on purpose: switching a lane to the main space must
 *  show the whole answer, and an 8K clamp here cut long answers mid-sentence with "[truncated]". This only
 *  stops a pathological turn from pinning unbounded memory. Remote replays are bounded by boundTranscript. */
const TRANSCRIPT_MAX_TURN_CHARS = 200_000;
/** Per-turn clamp applied only when building the recovery preamble, so a respawned lane's first prompt
 *  stays a bounded memory aid rather than a replay of every long answer. */
const RESUME_MAX_TURN_CHARS = 8_000;
/** P-REMOTE.16: the in-flight thinking kept for replay memory. */
const THINKING_MAX_CHARS = 8_000;
/** P-REMOTE.16: tool records kept per recorded turn (the compact `[ran: ...]` titles keep their own 40 cap). */
const TRANSCRIPT_MAX_TOOLS = 64;
/** The one lane id shape: what spawn mints, and all a caller-chosen id may be (ADR-0501). */
export const LANE_ID_RE = /^lane-[0-9a-f]{8}$/;
/** P-FLEET.L3: staged prompts per lane. Mirrors P-FLEET.1's job-queue cap - past it, refuse loudly. */
const QUEUE_MAX = 8;
/** P-FLEET.STAGE1 (ADR-0609): how many recent stage ids a lane remembers. Far above QUEUE_MAX, so an id is
 *  still known after its item drained and a late retry of it cannot stage the prompt a second time. */
const STAGE_IDS_KEPT = 64;
/** P-FLEET.STAGE1: the shape a client-minted stage id must have; anything else is ignored (no dedup). */
const STAGE_ID_RE = /^[A-Za-z0-9_-]{8,64}$/;

/** P-FLEET.STAGE1 (ADR-0609): a well-formed stage id from an untrusted request body, else undefined. */
export function parseStageId(raw: unknown): string | undefined {
  return typeof raw === "string" && STAGE_ID_RE.test(raw) ? raw : undefined;
}
/** P-FLEET.L3: cap on authored code carried per tool event. Lane cards are compact; the master's chat
 *  uses 64K, a mini window needs enough for the diff chip and its expansion, not a whole novel. */
const CODE_CAP = 16 * 1024;
/** P-FLEET.L7: cap on the arguments carried per tool event. A shell line is tens of bytes; this is
 *  generous for a long pipeline or a JSON arg blob while keeping the lane stream small. Mirrors
 *  lane_transcript.LANE_INPUT_CAP so the renderer never receives more than it will display. */
const INPUT_CAP = 4 * 1024;
/** Pressure-window cadence. Ten readings per sustain window is plenty of resolution to tell a burst
 *  from a siege, and a two-point os.cpus() read costs nothing measurable. */
const SAMPLE_MS = 3_000;
/** Never two samples closer than this: the 2.5s status poll rides the ticker's readings, it doesn't
 *  add its own. */
const SAMPLE_MIN_GAP_MS = 2_000;
/** Stop sampling once nothing is live and nobody has asked for status this long. Restarts on demand. */
const SAMPLER_IDLE_MS = 20_000;

/** P-FLEET.L5: one durable ledger line - a lane claimed an omp session. Appended at spawn AND at every
 *  recovery, so a lane's whole session lineage survives engine restarts and the timeline can label the
 *  on-disk .jsonl histories that would otherwise read as anonymous chats.
 *  P-FLEET.L8 adds "promote"/"demote": the MAIN composer attached to (or released) this lane's session.
 *  The session itself never moves, so these are the only record that the operator's prompts for a stretch
 *  of this session's history came from the main chat rather than the lane card. Without them a promoted
 *  stretch is indistinguishable from lane work, which is exactly the provenance the audit needs.
 *  P-HEALTH.1 adds "probe"/"recover": the harness acted on the session with no human in the loop, which
 *  is the strongest reason of all to have a durable line naming what it did and why. */
export interface LaneSessionRecord {
  at: number; laneId: string; name: string; cwd: string; sessionId: string;
  /** `reattach` (P-HOLDER.1): a later engine took the lane back from the holder that kept its agent running.
   *  `relocate` (P-AGENT.FOLDER1, ADR-0806): the lane's folder moved; `cwd` is the new folder (timeline.relocateLaneLedger). */
  event: "spawn" | "respawn" | "promote" | "demote" | "probe" | "recover" | "reattach" | "relocate";
  /** The model in force at the moment of the event. A promoted lane keeps ITS model, not the master's,
   *  so an audit of "which model wrote this" needs the model recorded per event, not per lane. */
  model?: string;
  /** Turn count carried across a promote, or the harness's one-sentence reason for a probe/recover. */
  note?: string;
  /** P-SWITCH.3 (ADR-0410): the master session that was the hub at spawn/respawn, so the ledger says
   *  which hub a spoke's work belonged to. Absent on lines older than this field and when the master
   *  had no session at the time. */
  hub?: string;
}

export interface FleetLaneDeps {
  /** The gated omp argv for a lane (MUST carry the -e security gate; built by acp_backend). `running`: for an agent that runs already. */
  argv: (cwd: string, running?: boolean) => { cmd: string; args: string[] } | Promise<{ cmd: string; args: string[] }>;
  /** P-SANDBOX.21 (ADR-0826): puts a lane's spawn in the sandbox the main session uses (built by acp_backend).
   *  `copy` is the lane runtime copy a held lane's spawn was mapped onto, else null. Throws to refuse the lane.
   *  Amendment 3: `spawn.env` is the lane's whole environment, without the engine's agent token and with its channel
   *  key. Absent (tests, tools): lanes run as spawned. */
  contain?: (laneId: string, spawn: HeldSpawn, cwd: string, copy: string | null) => Promise<HeldSpawn>;
  /** The master session's current model - the lane default. */
  masterModel: () => string;
  /** P-SWITCH.2 (ADR-0404): the omp session Main holds right now, so a lane never loads it too. P-SWITCH.3
   *  (ADR-0410): also the hub a new spoke is born under and the hub `status()` reports. Optional: a manager
   *  built without it (tests, tools) only enforces the lane-vs-lane half of the rule and runs one nameless hub. */
  masterSessionId?: () => string | null;
  /** The name of the agent that runs on this session outside this engine, under a holder it does not take back. */
  sessionElsewhere?: (id: string) => string | null;
  /** Machine sample for admission + the dashboard headroom bar. */
  sample?: () => Promise<SystemSnapshot>;
  /** P-FLEET.L16: is `path` a directory? Async + BOUNDED by the caller. Injectable so tests can model
   *  a filesystem that never answers (the OneDrive dehydrated-placeholder hang). */
  statDir?: (path: string) => Promise<boolean>;
  /** P-FLEET.L16: the directory-check bound (test seam; production default STAT_DIR_MS). */
  statDirMs?: number;
  /** ADR-0483 item 6: managed `fleet.maxLanes`, the cap on lanes that are not stopped; null = no cap. */
  maxLanes?: () => number | null;
  now?: () => number;
  /** The clock ASK_SETTLE_MS is measured on: one that never goes back (default `performance.now`). */
  tick?: () => number;
  /** P-FLEET.L5: durable lane-session ledger sink (dev.ts appends JSONL). Optional and fail-quiet -
   *  a broken ledger must never block a lane. */
  recordLaneSession?: (rec: LaneSessionRecord) => void;
  /** P-INTERJECT.1: per-lane spawn env OVERLAY (on top of the inherited process.env - ACPClient
   *  semantics). dev.ts supplies interjectChildEnv(laneId), which stamps LUCID_INTERJECT_TARGET=<laneId>
   *  (+ LUCID_DEV_URL) so the lane's interject_extension drains only ITS notes. Optional: absent means
   *  a bare inherit, exactly the pre-seam behavior. Applied at spawn AND at every in-place recovery.
   *  `cwd` is the lane's working folder: P-VAULT-ENV.1 adds that workspace's scoped secrets from it. */
  env?: (laneId: string, cwd: string) => Record<string, string>;
  /** P-HEALTH.1: deliver an OPERATOR note to a lane's in-flight turn (dev.ts supplies addInterject).
   *  This is how a stall probe reaches a busy session: the lane already has a turn open, and a second
   *  session/prompt on one session would cross collectors (the ADR-0268 lesson). Optional, because a
   *  manager built without it simply never probes; it still escalates to recover. */
  interject?: (laneId: string, text: string) => void;
  /** ADR-0414: the operator notes still waiting for this lane when a prompt goes out (dev.ts supplies
   *  interject_store.carryPendingNotes, which drains them). They open the wire text, so a note queued
   *  while the lane had no tool step running reaches the agent with its next prompt instead of sitting
   *  in the store across turns until the cap refuses the user's next push. */
  carriedNotes?: (laneId: string) => string;
  /** P-OWN.1: a lane's write/edit tool call named this path (absolute, resolved against the lane's cwd).
   *  dev.ts records it in the checkout ownership ledger. Metadata only: the path, never the content. */
  onWrite?: (lane: { id: string; name: string; cwd: string }, path: string) => void;
  /** P-OWN.1: the standing checkout briefing prepended to EVERY prompt this lane sends (who else is
   *  writing in its checkout, their task and dirty files). "" when the lane is alone. Best-effort: a
   *  rejected promise sends the prompt without it. */
  preface?: (lane: { id: string; name: string; cwd: string }) => Promise<string>;
  /** P-WAIT.1: the write claims shared with the master session, so two workers never write the same
   *  file in overlapping turns. A lane's claims drop when its turn ends. Absent means claims of this
   *  manager's own. */
  claims?: WriteClaims;
  /** P-PROGRESS.1: turn and tool lengths shared with the master, for the estimate. */
  history?: DurationHistory;
  /** P-REPO.1 (ADR-0406): the repo tracker (repo_probe.ts). `observe` sees every tool_call, `peek` is a
   *  synchronous cached read for the status view. Optional: without it a lane simply reports no repo. */
  repo?: RepoTracker;
  /** P-ASK.2 (ADR-0863): the user's web search setting and the CUI lockdown, as the main session applies them. Absent:
   *  every search asks. */
  webSearch?: (sessionId: string | null) => "allow" | "ask" | "block";
  /** P-EGRESS.3 (ADR-0864): the rule for a web address a lane wants to open. Default: the user's own (webReadRule). */
  webReadRule?: typeof webReadRule;
  /** P-CTRL-REMOTE.1 (ADR-0531): does `action` belong to the lane's assignment? Asked before a T0/T1 action
   *  runs on its own in a remote lane whose pairing turned the check on. Tighten only: anything but "on"
   *  (including a missing checker or a failure) sends the action to a remote human instead. */
  offTask?: (lane: { id: string; model: string; assignment: string }, action: string) => Promise<"on" | "off" | "unknown">;
  /** P-CTRL-REMOTE.1: one audit line per remote-policy verdict (dev.ts emits controller_ruling). Metadata only. */
  remoteAudit?: (laneId: string, verdict: { ruling: "tier_auto" | "tier_blocked" | "parked" | "off_task"; tier: string; reason: string }) => void;
  /** P-HOLDER.1 (ADR-0534): each lane's agent runs under a `lucid-holder`, so an engine restart, an IDE update or
   *  closing the window leaves it running and a later engine reattaches (reattach()). Absent or null: lanes are
   *  this engine's own children and end with it, as before. */
  holders?: HolderPool | null;
}

/** P-CTRL-REMOTE.1: a remote lane's policy, fixed at spawn from its pairing. */
interface RemoteLanePolicy { approvalMs: number; offTask: boolean }

/** P-REPO.1: what the lane manager needs from the repo tracker. */
export interface RepoTracker {
  observe: (sessionId: string | null, update: unknown, cwd: string) => void;
  peek: (sessionId: string | null, cwd: string) => RepoContext | undefined;
}

/** One recovery-replay memory entry. Tool lines are folded into the assistant text at fold time.
 *  P-PWA-FOCUS.1: also the shape laneTranscript() hands out, so a remote guest joining mid-task can be
 *  seeded with the lane's conversation instead of an empty pane. */
export interface LaneTurnRecord {
  role: "user" | "assistant";
  /** The answer text (an assistant turn keeps its `[ran: ...]` tool-title prefix lines, which is what the
   *  resume preamble and the desktop composer seeding read). */
  text: string;
  // P-REMOTE.16 (ADR-0431): the RICH detail a remote guest replays at fleet-lane parity. Assistant only.
  thinking?: string;
  tools?: CollabToolRecord[];
  error?: string;
}

/** Field-by-field deep copy of a lane record, so a caller can never reach lane memory (the respawn replay
 *  reads it) and an engine-only field added later cannot ride out by accident. */
function copyRecord(t: LaneTurnRecord): LaneTurnRecord {
  const out: LaneTurnRecord = { role: t.role, text: t.text };
  if (t.thinking !== undefined) out.thinking = t.thinking;
  if (t.tools) out.tools = t.tools.map(copyTool);
  if (t.error !== undefined) out.error = t.error;
  return out;
}

/** P-FLEET.L8: what a lane's IN-FLIGHT turn has produced so far - the answer text streamed to date, its
 *  reasoning, and the tool calls it has made as full records (the fields the fleet card renders: code,
 *  command, intent, outcome). Returned by promote() so a mid-turn attach shows the work in progress at the
 *  card's detail; the watch then continues the same bubble from the next event. Copies only. */
export interface LaneLiveTurn { text: string; thinking?: string; tools: CollabToolRecord[] }

/** P-PWA-FOCUS.1: one registered cross-lane observer. `sinks` holds the per-lane wrapper that was
 *  actually added to that lane's sink set, keyed by lane id, so dispose removes exactly what this
 *  observer added - never another observer's wrapper and never a live turn's own sink. */
interface LaneObserver { fn: (laneId: string, e: LaneEvent) => void; sinks: Map<string, (e: LaneEvent) => void> }

interface Lane {
  id: string;
  name: string;
  cwd: string;
  model: string;
  status: LaneStatus;
  createdAt: number;
  lastActivityAt: number;
  turns: number;
  client: ACPClient;
  sessionId: string | null;
  /** P-SWITCH.3: the master session this spoke was born under (LaneView.hubSessionId). */
  hubSessionId: string | null;
  /** Live event sinks (the streaming mini window). */
  sinks: Set<(e: LaneEvent) => void>;
  /** The unanswered permission ask, if any. Resolving it answers the remote. `ask` is set on a remote lane:
   *  the bounded view and digest a remote decision must name (P-CTRL-REMOTE.1). */
  pending: PendingApproval & { resolve: (allow: boolean) => void; ask?: RemoteAsk; /** P-FLEET.AUTO2: the org's managed policy denies it, so turning auto on never answers it. */ managedDeny?: true; openedAt: number } | null;
  /** When an answer on this lane was last refused because it named another request. */
  refusedAt?: number;
  /** P-CTRL-REMOTE.1 (ADR-0531): set from the pairing's human-chosen policy; null for every other lane. */
  remote: RemoteLanePolicy | null;
  /** P-FLEET.L6: approve every ask without a human (per-lane; initialized from the manager default). */
  autoApprove: boolean;
  /** P-CTRL.2 (ADR-0438): a controller lane is pinned supervised. Neither the fleet-wide auto default nor a
   *  per-lane auto switch reaches it; auto for controller lanes needs the P-CTRL.4 consent, not a toggle. */
  supervised: boolean;
  /** P-FLEET.L6: ask kinds the user granted for this lane's lifetime via scope "session". */
  sessionAllow: Set<string>;
  webReads: WebReads;
  /** A prompt turn is in flight (one at a time per lane). */
  busy: boolean;
  // -- P-HEALTH.1 self-watch state -------------------------------------------------------------------
  /** Tool calls awaiting a result, keyed by toolCallId. A NON-EMPTY map caps the health verdict at
   *  `quiet`: a long build is legitimate work, and ADR-0263 removed the wall clock precisely because it
   *  killed those turns. Only a dead child outranks this. */
  openCalls: Map<string, PendingCall>;
  /** Per-stall-episode probe/recover budget. Any real activity resets it, so a lane that wedges twice in
   *  a session gets a fresh budget each time, and a permanently wedged provider still stops being
   *  retried instead of becoming a respawn loop. */
  health: HealthEpisode;
  compaction: CompactionWatch;
  /** Shared by the watchdog, explicit respawn and any prompt arriving during replacement. */
  recovering?: Promise<{ ok: boolean; reason?: string }>;
  /** The harness's last self-action on this lane, surfaced in status so the user can see it worked. */
  lastHealth: { action: "probe" | "recover"; reason: string; at: number } | null;
  /** P-FLEET.L19: the last usage_update omp reported for this lane, surfaced as LaneView.usage. */
  lastUsage: { used: number; size: number; cost: number } | null;
  /** P-FLEET.L8: the MAIN composer is attached to this lane, so the card renders as promoted and the
   *  lane's events also reach the composer. The lane keeps running either way: attachment moves the
   *  renderer's prompt target, never the ACP session. */
  promoted: boolean;
  // ── P-FLEET.L4 recovery state ─────────────────────────────────────────────────────────────────────
  /** Bounded conversation memory (user + folded assistant turns) for the respawn replay. */
  transcript: LaneTurnRecord[];
  /** Assistant text accumulating during the CURRENT turn; folded into `transcript` when it settles. */
  liveText: string;
  /** The current turn's text across its tool steps (reset with liveText). */
  stepText: StepTextJoiner;
  /** Compact tool titles for the current turn, folded with the assistant text. */
  liveTools: string[];
  /** P-REMOTE.16: the current turn's thinking, fed from the same chunk the card renders; folded as `thinking`. */
  liveThinking: string;
  /** P-REMOTE.16: the current turn's tool calls as replayable records (code/input/intent + the diffstat),
   *  settled by id (ok/elapsedMs) on the terminal update; folded as `tools`. */
  liveToolRecords: CollabToolRecord[];
  /** The last user prompt (+ its images), for Retry. */
  lastPrompt: string | null;
  lastImages: LaneImage[];
  /** Did initialize advertise session/load? Gates NATIVE resume (omp replays its own session log). */
  canLoadSession: boolean;
  /** Set by a fallback recovery; prepended to the NEXT prompt's WIRE text once, never recorded. */
  resumeContext: string | null;
  respawns: number;
  /** P-FLEET.L3: staged prompts, drained FIFO when the lane goes idle. One turn at a time stands. */
  queue: StagedLanePrompt[];
  /** P-FLEET.STAGE1 (ADR-0609): the stage ids this lane already accepted, newest last, at most STAGE_IDS_KEPT.
   *  A retried stage request (a timeout under load, a double press) carries the same id and stages nothing. */
  stageIds: string[];
  // -- P-PROGRESS.1 progress state ------------------------------------------------------------------
  /** Epoch ms the current turn started; null when idle. */
  turnStartedAt: number | null;
  /** Tool calls settled in the current turn. */
  stepsDone: number;
  // -- P-WAIT.1 write-wait state -----------------------------------------------------------------
  /** What one of the lane's writes waits on, while it does. */
  waiting: WaitView | null;
  /** P-LIVENESS.1 (ADR-0418): the open-call watch, fed by the engine's process sampler. */
  pulse: PulseTracker;
  /** P-HOLDER.1: the holder that runs this lane's agent, and the turn it has in flight; null when the agent is
   *  this engine's own child. */
  held: (HolderIdentity & { holderId: string; endpoint: string; token: string; channel: string; inFlight: HeldLaneRecord["inFlight"]; runtime: string | null }) | null;
  /** P-SANDBOX.21 (ADR-0826 amendment 3): the worktree the engine created for this lane (P-FLEET.WT1), as it recorded
   *  it; the git broker accepts that worktree's gitfile and no other. Null for a lane in a folder of its own. */
  worktree: EngineWorktree | null;
}

const openRequest = ({ id, summary, kind }: PendingApproval): PendingApproval => ({ id, summary, kind });

export class FleetLaneManager {
  /** LH-03 + P-SANDBOX.21 (ADR-0826 amendment 3): the channel keys of every lane that calls the engine back on a
   *  channel: the holders' (held lanes) or, with no holders, this manager's own (a contained lane that is this engine's
   *  child). The engine authenticates every request against it. */
  readonly channels: LaneChannels;
  readonly #lanes = new Map<string, Lane>();
  /** P-OWN.1: write/edit calls waiting for their terminal update, keyed lane id + NUL + toolCallId. */
  readonly #pendingWrites = new PendingWrites(1024);
  readonly #claims: WriteClaims;
  readonly #mono: () => number;
  readonly #durations: DurationHistory;
  /** P-PWA-FOCUS.1: persistent cross-lane observers, present AND future lanes. Held here rather than in
   *  lane.sinks alone because a lane that does not exist yet has no sink set to join - spawn() replays
   *  this set onto every new lane. */
  readonly #observers = new Set<LaneObserver>();
  /** P-HOLDER.1: the holders lanes run under (null: lanes are this engine's children). */
  readonly #holders: HolderPool | null;
  /** P-HOLDER.1: turns a reattach resumed, settling; restoreControllerLanes records them when they do. */
  readonly #resumed = new Map<string, Promise<void>>();
  /** LH-04: lane ids whose holder is alive but did not answer a reattach, with why. Its agent may still run, so no
   *  lane is started under such an id until a reattach reaches the holder or finds it gone. */
  readonly #unreached = new Map<string, string>();
  readonly #deps: Required<Pick<FleetLaneDeps, "argv" | "masterModel">> & Pick<FleetLaneDeps, "contain" | "recordLaneSession" | "env" | "interject" | "carriedNotes" | "onWrite" | "preface" | "repo" | "offTask" | "webSearch" | "webReadRule" | "remoteAudit" | "sessionElsewhere"> & { masterSessionId?: () => string | null; sample: () => Promise<SystemSnapshot>; statDir: (path: string) => Promise<boolean>; statDirMs?: number; now: () => number };
  /** The rolling pressure window admission reads. Fed by #sampler (and by any status poll that arrives
   *  between ticks), trimmed by pushSample - never a full session's history. */
  #history: PressureSample[] = [];
  #sampler: ReturnType<typeof setInterval> | null = null;
  #sampling = false;
  #lastStatusAt = 0;
  /** P-FLEET.L6: the auto-approve default NEW lanes inherit (persisted as GuiSettings.fleetAutoApprove;
   *  dev.ts seeds it at boot and setAutoAll moves it with the fleet-wide toggle). */
  #autoDefault = false;
  #maxLanes: () => number | null = () => null;

  constructor(deps: FleetLaneDeps) {
    this.#holders = deps.holders ?? null;
    this.channels = this.#holders?.channels ?? new LaneChannels();
    this.#claims = deps.claims ?? new WriteClaims({ now: deps.now ?? Date.now });
    this.#mono = deps.tick ?? (() => performance.now());
    this.#durations = deps.history ?? new DurationHistory();
    if (deps.maxLanes) this.#maxLanes = deps.maxLanes;
    this.#deps = { argv: deps.argv, masterModel: deps.masterModel, ...(deps.contain ? { contain: deps.contain } : {}), ...(deps.masterSessionId ? { masterSessionId: deps.masterSessionId } : {}), ...(deps.sessionElsewhere ? { sessionElsewhere: deps.sessionElsewhere } : {}), sample: deps.sample ?? (() => sampleSystem()), statDir: deps.statDir ?? (async (p) => (await stat(p)).isDirectory()), ...(deps.statDirMs ? { statDirMs: deps.statDirMs } : {}), now: deps.now ?? Date.now, ...(deps.recordLaneSession ? { recordLaneSession: deps.recordLaneSession } : {}), ...(deps.env ? { env: deps.env } : {}), ...(deps.interject ? { interject: deps.interject } : {}), ...(deps.carriedNotes ? { carriedNotes: deps.carriedNotes } : {}), ...(deps.onWrite ? { onWrite: deps.onWrite } : {}), ...(deps.preface ? { preface: deps.preface } : {}), ...(deps.repo ? { repo: deps.repo } : {}), ...(deps.offTask ? { offTask: deps.offTask } : {}), ...(deps.webSearch ? { webSearch: deps.webSearch } : {}), ...(deps.webReadRule ? { webReadRule: deps.webReadRule } : {}), ...(deps.remoteAudit ? { remoteAudit: deps.remoteAudit } : {}) };
  }

  /** P-SWITCH.3 (ADR-0410): the hub right now. A throwing or absent dep is a nameless hub, never a crash. */
  #hub(): string | null {
    try { return this.#deps.masterSessionId?.() ?? null; } catch { return null; }
  }

  /** Spawn a lane: sustained-pressure admission first, then the gated omp + ACP handshake + model select.
   *
   *  P-FLEET.L17 `resume`: bring a RECORDED session back as this lane's own, memory included. The omp
   *  child loads it natively (`session/load`, which replays the history and restores the session's
   *  model) when it advertises loadSession; otherwise the caller's transcript (read from the on-disk
   *  session) rides the next prompt as the fallback preamble, exactly like an in-place respawn. Either
   *  way the transcript seeds what the composer shows on promote, and `turns` keeps the count honest.
   *
   *  ADR-0501/0502 `id`: the lane id, chosen by the caller. The controller names its lanes before they exist (a
   *  remote lane's review branch is `remote/<lane id>`) and brings a lane back after a restart under the id its
   *  controller holds. It must have the engine's own `lane-<8 hex>` shape and be free. */
  async spawn(opts: { cwd: string; id?: string; model?: string; name?: string; supervised?: boolean; remote?: { approvalHours: number; offTask: boolean }; resume?: { sessionId: string; transcript: LaneTurnRecord[]; turns: number }; worktree?: EngineWorktree | null }): Promise<{ ok: boolean; lane?: LaneView; reason?: string }> {
    const cwd = (opts.cwd ?? "").trim();
    if (!cwd) return { ok: false, reason: `not a directory: ""` };
    if (opts.id !== undefined && (!LANE_ID_RE.test(opts.id) || this.#lanes.has(opts.id))) return { ok: false, reason: `agent id "${opts.id}" is malformed or in use` };
    const unreached = opts.id === undefined ? undefined : this.#unreached.get(opts.id);
    if (unreached !== undefined) return { ok: false, reason: `agent "${opts.id}" still runs under a holder that did not answer (${unreached}); it is not started again over it` };
    const claim = this.#claimRefusal(opts.resume?.sessionId ?? null);
    if (claim) return { ok: false, reason: claim };
    // P-FLEET.L16 (the frozen "Spawning\u2026" button): this used to be a bare statSync. On a cloud-backed
    // folder (OneDrive files-on-demand) a dehydrated placeholder can BLOCK that call for however long
    // hydration takes - and because it blocked Bun's ONE event loop, it wedged every route in the app,
    // including this very request, so the renderer's button spun with zero feedback and no timeout could
    // save it (the timeout code was behind the same wedged loop). Async stat runs off-loop; the race
    // turns "filesystem never answers" into a NAMED refusal the card can show. Fail-closed for spawn:
    // an unanswerable folder is a refusal, never a wedge.
    const statClock = Promise.withResolvers<"timeout">();
    const statTimer = setTimeout(() => statClock.resolve("timeout"), this.#deps.statDirMs ?? STAT_DIR_MS);
    try {
      const isDir = await Promise.race([this.#deps.statDir(cwd), statClock.promise]);
      if (isDir === "timeout") return { ok: false, reason: `the folder is not answering ("${cwd}") - a cloud placeholder still hydrating (OneDrive), a disconnected drive, or a stalled sync client. Open it in Explorer once (or mark it "Always keep on this device"), then spawn again.` };
      if (!isDir) return { ok: false, reason: `not a directory: "${cwd}"` };
    } catch {
      return { ok: false, reason: `not a directory: "${cwd}"` };
    } finally {
      clearTimeout(statTimer);
    }
    const admission = await this.#admission();
    if (!admission.ok) return { ok: false, reason: admission.reason };

    // Checked again after the awaits above: a second spawn naming the same id may have taken it meanwhile.
    if (opts.id !== undefined && this.#lanes.has(opts.id)) return { ok: false, reason: `agent id "${opts.id}" is in use` };
    let id = opts.id ?? `lane-${randomUUID().slice(0, 8)}`;
    while (this.#lanes.has(id)) id = `lane-${randomUUID().slice(0, 8)}`;
    const t = this.#deps.now();
    // P-GATE-PATH.1 (ADR-0356): the argv thunk REFUSES when the security gate is not on disk (there is
    // no ungated lane). Catch it here so the card shows the reason, like every other refusal above,
    // instead of rejecting spawn() as an unhandled error.
    let plan: { cmd: string; args: string[] };
    try { plan = await this.#deps.argv(cwd); } catch (e) { return { ok: false, reason: e instanceof Error ? e.message : String(e) }; }
    // ADR-0483: the managed lane cap, checked after the last await above so concurrent spawns cannot both pass.
    const cap = this.#maxLanes();
    if (cap !== null && [...this.#lanes.values()].filter((l) => l.status !== "stopped").length >= cap) return { ok: false, reason: `your organization allows at most ${cap} agents at once (fleet.maxLanes)` };
    const lane: Lane = {
      id,
      name: (opts.name ?? "").trim() || basename(cwd),
      cwd,
      model: (opts.model ?? "").trim() || this.#deps.masterModel(),
      status: "starting",
      createdAt: t,
      lastActivityAt: t,
      turns: opts.resume ? Math.max(0, Math.floor(opts.resume.turns)) : 0,
      client: new ACPClient(plan.cmd, plan.args, cwd, this.#deps.env?.(id, cwd) ?? {}),
      sessionId: opts.resume?.sessionId ?? null,
      hubSessionId: this.#hub(), // P-SWITCH.3: born under the hub of the moment, kept for life
      sinks: new Set(),
      pending: null,
      autoApprove: opts.supervised ? false : this.#autoDefault,
      supervised: opts.supervised === true,
      remote: opts.supervised && opts.remote ? { approvalMs: opts.remote.approvalHours * 3_600_000, offTask: opts.remote.offTask } : null,
      sessionAllow: new Set(), webReads: new WebReads(),
      busy: false,
      openCalls: new Map(),
      health: newEpisode(t), compaction: new CompactionWatch(),
      lastHealth: null,
      lastUsage: null,
      promoted: false,
      transcript: [],
      liveText: "",
      stepText: new StepTextJoiner(),
      liveTools: [],
      liveThinking: "",
      liveToolRecords: [],
      lastPrompt: null,
      lastImages: [],
      turnStartedAt: null,
      stepsDone: 0,
      waiting: null,
      pulse: new PulseTracker(),
      canLoadSession: false,
      resumeContext: null,
      respawns: 0,
      queue: [],
      stageIds: [],
      held: null,
      worktree: opts.worktree ?? null,
    };
    // The recorded conversation, clamped like anything #record keeps: oldest turns fall off first.
    if (opts.resume) for (const turn of opts.resume.transcript.slice(-TRANSCRIPT_MAX_TURNS)) this.#record(lane, turn);
    this.#lanes.set(id, lane);
    // P-PWA-FOCUS.1: BEFORE the handshake, so an observer registered earlier sees this lane's whole life
    // (including anything #wire's handlers emit while the child is still coming up).
    for (const obs of this.#observers) this.#attachObserver(obs, lane);
    this.#wire(lane);
    try {
      await this.#handshake(lane, !!opts.resume);
      this.#setStatus(lane, "awaiting-input");
      return { ok: true, lane: this.#view(lane) };
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      void this.#forgetHeld(lane, this.#stopClient(lane));
      // A refused spawn creates nothing (same rule as the gate-less refusal above). Leaving it in the
      // map as "error" painted a crashed spoke on the orbit whose Respawn could only fail the same way
      // (found live: every Recover of a historical spoke with an id omp did not know, "Unknown ACP
      // model"). The reason travels on the reply; the row or card that asked shows it.
      this.#setStatus(lane, "error");
      this.#emit(lane, { type: "done" }); // watchers settle instead of waiting on a stream that ended
      lane.sinks.clear();
      for (const obs of this.#observers) obs.sinks.delete(id);
      this.#lanes.delete(id);
      return { ok: false, reason: `agent failed to start: ${why}` };
    }
  }

  /** P-HOLDER.1 (ADR-0534): bring back a lane whose agent a holder kept running while no engine was attached. The
   *  lane comes back under its own id with its session, model and transcript; nothing is re-run. A turn that was
   *  in flight carries on: the holder replays the agent's output from the moment the prompt went out into the
   *  fresh lane (asks already answered are not asked again; open ones are), and the reply settles it. A holder
   *  that cannot be reached, or whose agent ended while idle, is forgotten. */
  async reattach(rec: HeldLaneRecord): Promise<{ ok: boolean; lane?: LaneView; reason?: string }> {
    const pool = this.#holders;
    if (!pool) return { ok: false, reason: "agent holders are off in this engine" };
    if (!LANE_ID_RE.test(rec.laneId) || this.#lanes.has(rec.laneId)) return { ok: false, reason: `agent id "${rec.laneId}" is malformed or in use` };
    const forget = (reason: string) => { try { pool.remove(rec.laneId); } catch { /* best effort */ } return { ok: false, reason }; };
    let link: HolderLink;
    try { link = await HolderLink.connect(rec.endpoint, rec.token, rec.inFlight?.offset ?? rec.consumed); }
    catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      // LH-04: only a holder that answered and refused, or whose process is gone, is forgotten. One that is alive but
      // did not answer (busy, or its endpoint held by someone else) keeps its record, so a later start tries again
      // instead of leaving its agent running with nothing pointing at it. Alive means the recorded process (its start
      // time, on Windows its creation time), not whatever has the pid now. Its agent may still run in the lane's
      // folder, so this engine never starts the lane over it (spawn refuses the id).
      if (!why.startsWith("holder refused the attach") && holderProcessAlive(rec.pid, rec.start)) {
        this.#unreached.set(rec.laneId, why);
        return { ok: false, reason: `its holder did not answer (${why}); its record is kept for the next start, and the agent is not started again over it` };
      }
      this.#unreached.delete(rec.laneId);
      return forget(`its holder is gone (${why})`);
    }
    this.#unreached.delete(rec.laneId);
    if (link.hello.exited !== null && !rec.inFlight) {
      await link.kill();
      return forget(`its agent exited (code ${link.hello.exited}) while no engine was attached`);
    }
    let plan: { cmd: string; args: string[] };
    try { plan = await this.#deps.argv(rec.cwd, true); } catch (e) { await link.kill(); return forget(e instanceof Error ? e.message : String(e)); }
    const t = this.#deps.now();
    const lane: Lane = {
      id: rec.laneId, name: rec.name, cwd: rec.cwd, model: rec.model, status: "starting", createdAt: rec.createdAt, lastActivityAt: t,
      turns: rec.turns,
      // Kept for a later in-place recovery (a fresh spawn); this agent is attached below, never spawned.
      client: new ACPClient(plan.cmd, plan.args, rec.cwd, this.#deps.env?.(rec.laneId, rec.cwd) ?? {}),
      sessionId: rec.sessionId, hubSessionId: rec.hubSessionId, sinks: new Set(), pending: null,
      // Auto only when the lane had it on AND this engine's fleet default is on: the open ask a replay brings back
      // reaches a human unless both said otherwise (a record without the field counts as off).
      autoApprove: !rec.supervised && rec.autoApprove === true && this.#autoDefault, supervised: rec.supervised, remote: rec.remote,
      sessionAllow: new Set(), webReads: new WebReads(), busy: false, openCalls: new Map(), health: newEpisode(t), compaction: new CompactionWatch(), lastHealth: null, lastUsage: null,
      promoted: false, transcript: [], liveText: "", stepText: new StepTextJoiner(), liveTools: [], liveThinking: "",
      liveToolRecords: [], lastPrompt: null, lastImages: [], turnStartedAt: null, stepsDone: 0, waiting: null,
      pulse: new PulseTracker(), canLoadSession: rec.canLoadSession, resumeContext: null, respawns: 0, queue: [], stageIds: [],
      held: {
        holderId: rec.holderId, endpoint: rec.endpoint, token: rec.token, channel: rec.channel, inFlight: rec.inFlight, runtime: rec.runtime ?? null,
        // LH-07: sampled while the connection the holder just answered (and proved itself on) is open.
        ...holderIdentity(link.hello.pid, link.hello.childPid),
      },
      worktree: isEngineWorktree(rec.worktree) ? rec.worktree : null, // ADR-0826 amendment 3: only a record the engine makes
    };
    // LH-03: this engine now answers the agent's calls back, which still carry the channel the first engine gave it.
    pool.channels.register(rec.laneId, rec.channel);
    for (const turn of rec.transcript.slice(-TRANSCRIPT_MAX_TURNS)) this.#record(lane, turn);
    this.#lanes.set(lane.id, lane);
    for (const obs of this.#observers) this.#attachObserver(obs, lane);
    this.#wire(lane);
    lane.client.reserveIds(rec.lastRequestId);
    // A record without `started` is from an engine that did not check: the next prompt starts that agent again.
    if (rec.started && rec.sessionId) lane.client.adoptSession(rec.sessionId);
    const answered = new Set(rec.inFlight?.answered ?? []);
    lane.client.skipRequest = (id) => answered.has(id);
    if (rec.inFlight) {
      const inFlight = rec.inFlight;
      // Registered before the replay starts, so the reply cannot arrive unclaimed.
      const turn = lane.client.adopt<{ stopReason?: string }>(inFlight.requestId);
      this.#openTurn(lane, inFlight.text, [], () => {}, false);
      lane.turnStartedAt = inFlight.at;
      // LH-08: the holder's spool reached its cap during this turn and dropped its oldest output; the replay starts
      // after it, so the live view misses that part. Said once, plainly, on the lane.
      if (link.hello.dropped > 0) this.#emit(lane, { type: "health", action: "recover", reason: `This turn wrote more than the holder keeps, so its first ${link.hello.dropped} bytes of output were dropped; the turn carries on from there.` });
      this.#resumed.set(lane.id, this.#runTurn(lane, () => {}, () => turn).finally(() => this.#resumed.delete(lane.id)));
    } else {
      this.#setStatus(lane, "awaiting-input");
    }
    lane.client.attachHeld(link);
    this.#saveHeld(lane);
    if (lane.sessionId) {
      try { this.#deps.recordLaneSession?.({ at: t, laneId: lane.id, name: lane.name, cwd: lane.cwd, sessionId: lane.sessionId, event: "reattach", ...(lane.hubSessionId ? { hub: lane.hubSessionId } : {}) }); }
      catch { /* a broken ledger never blocks a lane */ }
    }
    return { ok: true, lane: this.#view(lane) };
  }

  /** P-HOLDER.1: the settle of a turn reattach() resumed on `laneId`, or null when it has none running. */
  resumedTurn(laneId: string): Promise<void> | null { return this.#resumed.get(laneId) ?? null; }

  /** One prompt turn on one lane, events streamed to `sink`. One turn at a time per lane.
   *
   *  P-FLEET.L4: an ERROR lane (or a lane whose child died) is recovered in place first - same lane id,
   *  memory carried - instead of refusing. A user-STOPPED lane stays stopped: that was a decision, not a
   *  failure, and only an explicit respawn() revives it. The turn itself carries NO deadline: the request
   *  is raced against the child's life (acp.ts rejects all pending on exit), never a wall clock.
   *
   *  P-FLEET.L3: `images` (the P-VISION.1 shape) ride as ACP image blocks after the text, exactly like
   *  the master chat. The transcript records their COUNT, never their bytes - base64 in replay memory
   *  would burn the whole budget on one screenshot. */
  async prompt(laneId: string, text: string, sink: (e: LaneEvent) => void, images: LaneImage[] = []): Promise<void> {
    const lane = this.#lanes.get(laneId);
    if (!lane) { sink({ type: "error", message: `unknown agent "${laneId}"` }); return; }
    if (lane.busy) { sink({ type: "error", message: "agent is busy - one turn at a time per agent" }); return; }
    if (lane.status === "stopped") { sink({ type: "error", message: "agent is stopped - respawn it to continue" }); return; }
    if (lane.recovering || lane.status === "error" || lane.client.isDead || !lane.sessionId || !lane.client.hasStarted(lane.sessionId)) {
      const r = await this.#recover(lane);
      if (!r.ok) { sink({ type: "error", message: r.reason ?? "agent recovery failed" }); return; }
      // Other prompts can be waiting on the same recovery. Only one may take the new connection.
      if (lane.busy) { sink({ type: "error", message: "agent is busy - one turn at a time per agent" }); return; }
      if (lane.client.isDead) { sink({ type: "error", message: "The agent stopped before the message could be sent." }); return; }
    }
    this.#openTurn(lane, text, images, sink, true);
    await this.#runTurn(lane, sink, async () => {
      // The wire text carries the one-shot recovery preamble when a fallback resume is pending; the
      // transcript recorded only `text` - the user never "said" the preamble.
      // P-OWN.1: the checkout briefing opens the wire text (standing: who else writes here, right now).
      // Harness-origin like the resume preamble, and never recorded as something the user said.
      let preface = "";
      if (this.#deps.preface) { try { preface = await this.#deps.preface({ id: lane.id, name: lane.name, cwd: lane.cwd }); } catch { preface = ""; } }
      // ADR-0414: drained AFTER the awaits above, at the last moment before the prompt is sent, so a note
      // queued while this turn waited for its folder still rides this prompt rather than the next one.
      let carried = "";
      if (this.#deps.carriedNotes) { try { carried = this.#deps.carriedNotes(lane.id); } catch { carried = ""; } }
      const wireText = `${preface ? `${preface}\n\n` : ""}${carried ? `${carried}\n\n` : ""}${lane.resumeContext ?? ""}${text}`;
      lane.resumeContext = null;
      const imageBlocks = images.filter((im) => im?.data && im?.mimeType).map((im) => ({ type: "image" as const, data: im.data, mimeType: im.mimeType }));
      // P-HOLDER.1: the offset BEFORE the prompt goes out, so a reattach replays the whole turn from here.
      const from = lane.client.consumedOffset;
      const turn = lane.client.request<{ stopReason?: string }>("session/prompt", { sessionId: lane.sessionId, prompt: [{ type: "text", text: wireText }, ...imageBlocks] });
      if (lane.held) {
        lane.held.inFlight = { requestId: lane.client.lastRequestId, offset: from, text, at: this.#deps.now(), answered: [] };
        this.#saveHeld(lane);
        lane.client.holdFor(HELD_BUSY_KEEP_MS);
      }
      return turn;
    });
  }

  /** A turn begins: the lane is busy, its live state fresh, the user's words recorded (`recordUser`; a resumed turn
   *  already has them in its recovered transcript). */
  #openTurn(lane: Lane, text: string, images: LaneImage[], sink: (e: LaneEvent) => void, recordUser: boolean): void {
    lane.busy = true;
    lane.webReads.clear();
    lane.sinks.add(sink);
    lane.lastPrompt = text;
    lane.lastImages = images;
    lane.liveText = "";
    lane.stepText.reset();
    lane.liveTools = [];
    lane.liveThinking = "";
    lane.liveToolRecords = [];
    // P-HEALTH.1: a new turn starts a fresh stall episode with a full probe/recover budget, and no stale
    // open calls. A call left open by a killed turn would otherwise cap this turn's verdict at `quiet`
    // forever, silently disabling the self-watch for the rest of the lane's life.
    lane.openCalls.clear();
    lane.health = onActivity(lane.health, this.#deps.now());
    lane.turnStartedAt = this.#deps.now();
    lane.stepsDone = 0;
    if (recordUser) this.#record(lane, { role: "user", text: images.length ? `${text}\n[attached ${images.length} image${images.length === 1 ? "" : "s"}]` : text });
    this.#setStatus(lane, "working");
  }

  /** The turn `send` started (a new session/prompt, or the one a reattach adopted), to its settle. */
  async #runTurn(lane: Lane, sink: (e: LaneEvent) => void, send: () => Promise<{ stopReason?: string }>): Promise<void> {
    // P-WAIT.1: no folder lease. The turn starts now, beside any other worker in the same folder; only
    // a write to a file another worker's running turn is editing waits (write_claims.ts, via noteWriteWait).
    let progressTimer: ReturnType<typeof setInterval> | null = null;
    try {
      // Unref'd: a ticker must never be the reason the engine refuses to exit.
      progressTimer = setInterval(() => this.#emit(lane, { type: "progress", progress: this.#progress(lane) }), PROGRESS_TICK_MS);
      progressTimer.unref?.();
      const res = await send();
      // ACP cancel RESOLVES the prompt with stopReason "cancelled" (it does not reject) - a canceled
      // turn goes back to awaiting-input, never "done".
      this.#foldLiveTurn(lane);
      if (typeof res?.stopReason === "string" && /cancel/i.test(res.stopReason)) {
        this.#setStatus(lane, "awaiting-input");
      } else {
        lane.turns++;
        if (lane.turnStartedAt !== null) this.#durations.addTurn(lane.model, this.#deps.now() - lane.turnStartedAt, lane.sessionId ?? ""); // P-PROGRESS.1: a finished turn is history; .4: keyed by its session
        this.#setStatus(lane, "done");
      }
      this.#emit(lane, { type: "done" });
    } catch (e) {
      // A watchdog restart deliberately rejects the pending ACP request. Preserve partial work,
      // but report the outcome of the replacement, not the old transport's teardown error.
      if (lane.recovering || lane.status === "stopped") {
        this.#foldLiveTurn(lane);
        const result = await lane.recovering;
        if (result && lane.status !== "stopped") {
          if (!result.ok) {
            this.#emit(lane, { type: "error", message: result.reason ?? "Agent recovery failed." });
            return;
          }
          this.#emit(lane, { type: "health", action: "recover", needsUser: true, reason: "The previous turn stopped. Send a message or press Retry to continue." });
        }
        this.#emit(lane, { type: "done" });
        return;
      }
      const why = e instanceof Error ? e.message : String(e);
      this.#foldLiveTurn(lane, why);
      // A canceled turn settles as done-with-nothing rather than a scary error card.
      if (/cancel/i.test(why)) { this.#setStatus(lane, "awaiting-input"); this.#emit(lane, { type: "done" }); }
      else { this.#setStatus(lane, "error"); this.#emit(lane, { type: "error", message: why }); }
    } finally {
      clearInterval(progressTimer ?? undefined);
      this.#claims.endTurn(lane.id); // P-WAIT.1: this turn's files are free for other workers
      lane.waiting = null;
      lane.busy = false;
      lane.turnStartedAt = null;
      lane.openCalls.clear();
      lane.compaction.reset();
      lane.pulse.reset(); // P-LIVENESS.1: the next turn starts a fresh watch
      lane.sinks.delete(sink);
      // P-HOLDER.1: the turn is in the transcript; the holder may forget it and keeps an idle agent only briefly.
      // A detached client (this engine is going away) leaves the record as it is, turn still in flight.
      if (lane.held && !lane.client.isDead) {
        lane.held.inFlight = null;
        this.#saveHeld(lane);
        lane.client.holdFor(HELD_IDLE_KEEP_MS, true);
      }
    }
  }

  /** P-PROGRESS.1: the lane's progress view right now (elapsed, last signal, steps, liveness, estimate). */
  #progress(lane: Lane): ProgressView {
    const now = this.#deps.now();
    return progressView({
      busy: lane.busy, dead: lane.client.isDead, startedAt: lane.turnStartedAt, lastActivityAt: lane.lastActivityAt,
      stepsDone: lane.stepsDone, stepsOpen: pendingSnapshot(lane.openCalls, now), lastHealth: lane.lastHealth, compacting: lane.compaction.active,
      model: lane.model, scope: lane.sessionId ?? "", history: this.#durations, now, // P-PROGRESS.4
      pulse: lane.openCalls.size ? lane.pulse.evidence : null,
    });
  }

  // -- P-LIVENESS.1 (ADR-0418): open-call evidence per lane, never an action ------------------------

  /** Lanes the process sampler should look at now: a turn with an open call and nothing streamed for
   *  QUIET_MS. Every other lane forgets its watch, so the next quiet stretch starts fresh. */
  pulseTargets(): { laneId: string; sessionId: string | null; since: number }[] {
    const now = this.#deps.now();
    const out: { laneId: string; sessionId: string | null; since: number }[] = [];
    for (const lane of this.#lanes.values()) {
      const want = lane.busy && !lane.waiting && lane.openCalls.size > 0 && lane.client.pid != null && now - lane.lastActivityAt >= QUIET_MS;
      if (!want) { lane.pulse.reset(); continue; }
      out.push({ laneId: lane.id, sessionId: lane.sessionId, since: lane.turnStartedAt ?? now });
    }
    return out;
  }

  /** Fold one process-table look (null = the look failed) into a lane's watch, and repaint its card. */
  observePulse(laneId: string, rows: ProcRow[] | null, at: number, subagent: SubagentSignal): void {
    const lane = this.#lanes.get(laneId);
    const pid = lane?.client.pid;
    const oldest = lane ? oldestCallStart(lane.openCalls) : null;
    if (!lane || pid == null || oldest === null) { lane?.pulse.reset(); return; }
    lane.pulse.observe({ at, work: rows ? workerProcesses(rows, pid, process.platform) : null, callStartedAt: oldest, subagent });
    this.#emit(lane, { type: "progress", progress: this.#progress(lane) });
  }

  /** The user's "Stop command" on a lane: end only what the oldest open call started, tell the agent why,
   *  and leave the turn running. */
  async stopOpenCall(laneId: string): Promise<{ ok: boolean; stopped: string[]; reason: string }> {
    const lane = this.#lanes.get(laneId);
    const pid = lane?.client.pid;
    const oldest = lane ? oldestCallStart(lane.openCalls) : null;
    if (!lane || !lane.busy || pid == null || oldest === null) return { ok: false, stopped: [], reason: "No tool call is running in this agent." };
    const now = this.#deps.now();
    const label = pendingSnapshot(lane.openCalls, now)[0]?.label ?? "the running call";
    const ev = lane.pulse.evidence;
    const flatMs = ev ? pulseVerdict(ev, lane.lastActivityAt, now - oldest).flatMs : 0;
    const r = await stopCallProcesses(pid, oldest);
    if (!r.stopped.length) return { ok: false, stopped: [], reason: r.failed.length ? `Could not stop ${r.failed.join(", ")}.` : "The running call has no process of its own to stop. Use Stop to end the turn." };
    try { this.#deps.interject?.(lane.id, stoppedCallNote(label, flatMs)); } catch { /* the kill already ended the call */ }
    lane.pulse.reset();
    return { ok: true, stopped: r.stopped, reason: `Stopped ${r.stopped.join(", ")}. The agent is told why and continues.${r.failed.length ? ` Could not stop ${r.failed.join(", ")}.` : ""}` };
  }

  /** Re-send the lane's last prompt + its images (recovering first if the lane is in error). No recorded
   *  prompt is a quiet, explained refusal, not a crash. */
  async retry(laneId: string, sink: (e: LaneEvent) => void): Promise<void> {
    const lane = this.#lanes.get(laneId);
    if (!lane) { sink({ type: "error", message: `unknown agent "${laneId}"` }); return; }
    if (!lane.lastPrompt) { sink({ type: "error", message: "nothing to retry - this agent has not been prompted yet" }); return; }
    // The failed attempt's user turn is already in the transcript; drop it so the retry does not read as
    // the user asking twice.
    const last = lane.transcript[lane.transcript.length - 1];
    if (last?.role === "user" && last.text.startsWith(lane.lastPrompt)) lane.transcript.pop();
    await this.prompt(laneId, lane.lastPrompt, sink, lane.lastImages);
  }

  // ── P-FLEET.L3: the staged-prompt queue (manager-owned; survives dock close and renderer reloads) ──

  /** Stage a prompt for when the lane goes idle. Staging onto an error lane is fine - the drain recovers
   *  it. The cap mirrors P-FLEET.1's job queue: past it, refuse loudly rather than buffer unbounded.
   *  P-FLEET.STAGE1 (ADR-0609): `stageId` (client-minted, parseStageId shape) makes the call idempotent. Under
   *  sustained CPU load a stage request can time out after the engine took it, and the retry, or a second
   *  press while the first was in flight, staged the same prompt twice. An id this lane already accepted
   *  answers ok with `duplicate: true` and stages nothing, even after that item drained. */
  enqueue(laneId: string, text: string, images: LaneImage[] = [], attachments: string[] = [], stageId?: string): { ok: boolean; queued?: number; reason?: string; duplicate?: boolean } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (stageId && lane.stageIds.includes(stageId)) return { ok: true, queued: lane.queue.length, duplicate: true };
    const t = text.trim();
    if (!t && !images.length && !attachments.length) return { ok: false, reason: "nothing to stage" };
    if (lane.queue.length >= QUEUE_MAX) return { ok: false, reason: `queue is full (${QUEUE_MAX}) - let the agent drain first` };
    lane.queue.push({ text: t, images, ...(attachments.length ? { attachments: attachments.slice() } : {}) });
    if (stageId) {
      lane.stageIds.push(stageId);
      if (lane.stageIds.length > STAGE_IDS_KEPT) lane.stageIds.splice(0, lane.stageIds.length - STAGE_IDS_KEPT);
    }
    return { ok: true, queued: lane.queue.length };
  }

  /** P-FLEET.STAGE1 (ADR-0609): the renderer picks Send or Stage from its last poll, which lags while the CPU
   *  is pegged, so a prompt it believed was going to an idle lane could reach a busy one and be refused
   *  ("one turn at a time"), losing the user's words to an error. A prompt that carries a stage id is staged
   *  instead when the lane is busy right now. Null means the lane is not busy: send it as a prompt.
   *  Synchronous, so the caller can hand off to prompt() with no await between this check and prompt()'s own. */
  stageIfBusy(laneId: string, text: string, images: LaneImage[], attachments: string[], stageId: string): { ok: boolean; queued?: number; reason?: string; duplicate?: boolean } | null {
    const lane = this.#lanes.get(laneId);
    if (!lane?.busy) return null;
    return this.enqueue(laneId, text, images, attachments, stageId);
  }

  /** P-PUSH.PAR1 (ADR-pending): `expect` is the item's full text as the caller last read it. A push to a
   *  parallel lane takes seconds (worktree + spawn), and a drain in that window shifts every index, so a
   *  bare index could delete a DIFFERENT staged prompt. With `expect`, the item at `index` must carry that
   *  text, else the first item that does is removed; none matching is a refusal (fail-closed). */
  queueRemove(laneId: string, index: number, expect?: string): { ok: boolean } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false };
    let at = index;
    if (expect !== undefined && lane.queue[at]?.text !== expect) at = lane.queue.findIndex((q) => q.text === expect);
    if (!Number.isInteger(at) || at < 0 || at >= lane.queue.length) return { ok: false };
    lane.queue.splice(at, 1);
    return { ok: true };
  }

  /** P-PUSH.PAR1 (ADR-pending): read a staged item's FULL text and its own images WITHOUT removing it. Copy
   *  and Push now on a lane chip need the whole prompt (the status view clips it at 140 chars), and Push now
   *  keeps the item staged until the parallel lane accepted it. Out-of-range is a refusal. */
  queuePeek(laneId: string, index: number): { ok: boolean; item?: StagedLanePrompt; reason?: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (!Number.isInteger(index) || index < 0 || index >= lane.queue.length) return { ok: false, reason: "that staged prompt already ran or was removed" };
    const item = lane.queue[index]!;
    return { ok: true, item: { text: item.text, images: item.images.slice(), ...(item.attachments ? { attachments: item.attachments.slice() } : {}) } };
  }

  /** P-QUEUE-IMG.1 (ADR-0469): Update on a staged chip. Removes the item and hands back its FULL text and
   *  its own images (the status view only carries a clipped preview and a count), so the card composer can
   *  load exactly what was staged for editing. Out-of-range is a refusal, never a different item. */
  queueTake(laneId: string, index: number): { ok: boolean; item?: StagedLanePrompt; reason?: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (!Number.isInteger(index) || index < 0 || index >= lane.queue.length) return { ok: false, reason: "that staged prompt already ran or was removed" };
    const [item] = lane.queue.splice(index, 1);
    return { ok: true, item: { text: item!.text, images: item!.images.slice(), ...(item!.attachments ? { attachments: item!.attachments.slice() } : {}) } };
  }

  /** Move a staged prompt one slot up (-1) or down (+1). Out-of-range is a quiet no-op. */
  queueMove(laneId: string, index: number, dir: -1 | 1): { ok: boolean } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false };
    const to = index + dir;
    if (index < 0 || index >= lane.queue.length || to < 0 || to >= lane.queue.length) return { ok: false };
    const [item] = lane.queue.splice(index, 1);
    lane.queue.splice(to, 0, item!);
    return { ok: true };
  }

  /** Pop and run the next staged prompt, streaming into `sink`. The RENDERER triggers this when it sees
   *  the lane idle with a queue - the manager never runs a turn nobody can watch, because approvals need
   *  a human and a card to glow in. Busy or empty is a quiet, explained refusal.
   *  P-ATTACH.1 (ADR-0598): an item with staged files runs only through `expand`, which builds and scans
   *  their text now; no expander, or a refusal, drops the item with the reason (fail-closed: never sent
   *  without the files, never retried in a loop). */
  async drain(laneId: string, sink: (e: LaneEvent) => void, expand?: LaneAttachmentExpander): Promise<void> {
    const lane = this.#lanes.get(laneId);
    if (!lane) { sink({ type: "error", message: `unknown agent "${laneId}"` }); return; }
    if (lane.busy) { sink({ type: "error", message: "agent is busy - the queue drains when the turn ends" }); return; }
    const next = lane.queue.shift();
    if (!next) { sink({ type: "error", message: "queue is empty" }); return; }
    let text = next.text;
    if (next.attachments?.length) {
      const r = expand ? await expand(next.text, next.attachments) : { ok: false as const, error: "the attached files could not be read" };
      if (!r.ok) { sink({ type: "error", message: `The staged prompt was not sent: ${r.error}` }); return; }
      text = r.text;
    }
    await this.prompt(laneId, text, sink, next.images);
  }

  /** Explicit revive: works on error AND stopped lanes (the button, not the automatic path). */
  async respawn(laneId: string): Promise<{ ok: boolean; lane?: LaneView; reason?: string }> {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (lane.busy) return { ok: false, reason: "agent is mid-turn - cancel it first" };
    const r = await this.#recover(lane);
    return r.ok ? { ok: true, lane: this.#view(lane) } : { ok: false, reason: r.reason };
  }

  /** Answer ONE request of the lane, named by the id its status carries. No pending ask is a quiet no-op (a late
   *  click, not an error); an answer without the open request's id, allow or deny, changes nothing and gets the open
   *  request back. An allow that comes within ASK_SETTLE_MS gets the same reply; a deny counts at once. P-FLEET.L6: scope "session" ALSO remembers that request's kind for the lane's lifetime - but only
   *  on an allow. A deny records NOTHING regardless of scope (fail-closed: refusals never build allowlists). */
  answer(laneId: string, askId: string, allow: boolean, scope?: ApprovalScope): AnswerResult {
    const lane = this.#lanes.get(laneId);
    if (!lane?.pending) return { ok: false };
    const changed: AnswerResult = { ok: false, changed: true, pendingApproval: openRequest(lane.pending) };
    const now = this.#mono();
    if (lane.pending.id !== askId) { lane.refusedAt = now; return changed; }
    // P-CTRL-REMOTE.1 (ADR-0531): a remote lane's parked ask is released only by a decision the engine verified
    // (`answerAsk`, after `verifyRemoteDecision` and its audit line). This path carries no certificate, no
    // presence evidence and no audit, and it is reachable with the UI token and by a collab edit guest, so an
    // allow through it would step around all three. A deny stays: refusing is always safe.
    if (allow && lane.pending.ask) return { ok: false };
    if (allow && now - Math.max(lane.pending.openedAt, lane.refusedAt ?? 0) < ASK_SETTLE_MS) return changed;
    if (allow && scope === "session") lane.sessionAllow.add(lane.pending.kind); // BEFORE resolve - resolve nulls pending
    return this.#settle(lane, askId, allow);
  }

  /** The one place a person's answer, a verified remote decision or full auto-mode settles an open request: only the
   *  request with that id. */
  #settle(lane: Lane, askId: string, allow: boolean): { ok: boolean } {
    if (lane.pending?.id !== askId) return { ok: false };
    lane.pending.resolve(allow);
    return { ok: true };
  }

  /** Full auto-mode was just turned on: the open request is allowed with it, unless managed policy denies it. */
  #autoSettle(lane: Lane): void {
    if (lane.pending && !lane.pending.managedDeny) this.#settle(lane, lane.pending.id, true);
  }

  /** P-CTRL-REMOTE.1 (ADR-0531): the open remote ask of a remote lane, or null. */
  pendingAsk(laneId: string): RemoteAsk | null {
    return this.#lanes.get(laneId)?.pending?.ask ?? null;
  }

  /** P-CTRL-REMOTE.1: answer ONE specific remote ask. An answer for an ask that is no longer open (answered,
   *  timed out, replaced by a newer ask) changes nothing, so a late or replayed decision never lands on a
   *  different action. Remote asks never build session grants. */
  answerAsk(laneId: string, askId: string, allow: boolean): { ok: boolean } {
    const lane = this.#lanes.get(laneId);
    return lane?.pending?.ask ? this.#settle(lane, askId, allow) : { ok: false };
  }

  /** P-FLEET.L6: flip one lane's full auto-mode. Turning it ON with an ask open resolves that ask as an
   *  ALLOW - the human just granted everything, the pending ask rides along - unless the organization's managed
   *  policy denies it (P-FLEET.AUTO2, ADR-0611), which only an explicit answer settles. The in-omp security gate
   *  (invariant 4) still scans every tool call in auto mode; only the human approval step goes away. */
  setAuto(laneId: string, on: boolean): { ok: boolean; lane?: LaneView; reason?: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (on && lane.supervised) return { ok: false, reason: "a controller agent stays supervised - auto needs the controller consent (P-CTRL.4)" };
    lane.autoApprove = on;
    this.#saveHeld(lane);
    if (on) this.#autoSettle(lane);
    return { ok: true, lane: this.#view(lane) };
  }

  /** P-FLEET.L6: fleet-wide auto-mode - every live lane flips AND new lanes inherit it as the default. */
  setAutoAll(on: boolean): void {
    this.#autoDefault = on;
    for (const lane of this.#lanes.values()) {
      if (lane.supervised) continue;
      lane.autoApprove = on;
      this.#saveHeld(lane);
      if (on) this.#autoSettle(lane);
    }
  }

  /** P-FLEET.L6: seed the new-lane default only (the boot path - never touches live lanes). */
  setAutoDefault(on: boolean): void {
    this.#autoDefault = on;
  }

  cancel(laneId: string): { ok: boolean } {
    const lane = this.#lanes.get(laneId);
    if (!lane?.sessionId) return { ok: false };
    // An open ask dies as a DENY first: omp waits on that answer, so a cancel that left it open kept the lane
    // parked until the approval timer (observed on a headless remote spoke, P-CTRL-REMOTE.1).
    lane.pending?.resolve(false);
    lane.client.notify("session/cancel", { sessionId: lane.sessionId });
    return { ok: true };
  }

  setModel(laneId: string, model: string): Promise<{ ok: boolean; model?: string; reason?: string }> {
    const lane = this.#lanes.get(laneId);
    if (!lane) return Promise.resolve({ ok: false, reason: "unknown agent" });
    return this.#setModel(lane, model).then(
      () => ({ ok: true, model: lane.model }),
      (e) => ({ ok: false, reason: e instanceof Error ? e.message : String(e) }),
    );
  }

  stop(laneId: string): { ok: boolean } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false };
    lane.pending?.resolve(false); // an open ask dies as a DENY, never dangles
    void this.#forgetHeld(lane, this.#stopClient(lane));
    this.#setStatus(lane, "stopped");
    return { ok: true };
  }

  /** P-FLEET.L10: DISMISS a lane - stop its child if alive, then forget it entirely. `stop` only parks a
   *  lane in the `stopped` state so its transcript stays reviewable and Respawn can revive it in place;
   *  nothing removed it from the map, so a finished lane sat in the grid until the whole app restarted.
   *
   *  FAIL-CLOSED ON A LIVE TURN: a busy lane is REFUSED, not force-killed. One click must never be able
   *  to destroy work in flight, which is why dismissal is deliberately a two-step gesture in the UI
   *  (stop, then dismiss). `force` exists for the caller that has already stopped it and just wants the
   *  row gone; it still cancels cleanly rather than yanking the process.
   *
   *  Removal loses only the IN-MEMORY replay transcript. The lane's omp session log stays on disk and its
   *  spawn line stays in the durable ledger, so the timeline can still label and open it (P-FLEET.L5:
   *  review is an INDEX over files omp already persists, never a second recording). That is the whole
   *  reason forgetting a lane is a safe thing to offer.
   *
   *  Detaching the composer first is not a nicety: leaving a promoted lane removed would strand the main
   *  composer pointed at a lane id that no longer resolves, and every later prompt would fail with
   *  "unknown lane" instead of going somewhere sensible. */
  remove(laneId: string, force = false): { ok: boolean; reason?: string; ended?: Promise<void> } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: true }; // already gone: a double click is not an error
    if (lane.busy && !force) return { ok: false, reason: "agent is mid-turn - stop it first, then dismiss it" };
    if (lane.promoted) this.#setPromoted(lane, false);
    lane.pending?.resolve(false); // an open ask dies as a DENY, never dangles
    if (lane.busy && lane.sessionId) { try { lane.client.notify("session/cancel", { sessionId: lane.sessionId }); } catch { /* dead */ } }
    // Settles once the agent's end is confirmed (or, for a held lane, its holder was ended by its identity): a caller
    // about to retire the lane's folder or start another lane under its id waits for it.
    const ended = this.#forgetHeld(lane, this.#stopClient(lane));
    // Tell every watcher the lane is gone BEFORE the sinks are dropped, so a live dashboard settles its
    // card instead of waiting forever on a stream that will never produce another event.
    this.#setStatus(lane, "stopped");
    this.#emit(lane, { type: "done" });
    lane.queue.length = 0;
    lane.transcript.length = 0;
    lane.openCalls.clear();
    lane.sinks.clear();
    // Release this lane from every persistent observer's bookkeeping, or observe()'s disposer would keep
    // a per-lane wrapper for a lane that no longer exists and leak one entry per dismissal.
    for (const obs of this.#observers) obs.sinks.delete(lane.id);
    this.#lanes.delete(lane.id);
    return { ok: true, ended };
  }

  /** Shutdown path: deny open asks, cancel live turns, stop every child, stop sampling. P-HOLDER.1: a lane under a
   *  holder is let go instead, turn and open ask included (the ask is asked again after a reattach replays it); its
   *  holder keeps it as long as its last keep-for said (a turn in flight for a day, an idle lane for minutes). */
  stopAll(): void {
    for (const lane of this.#lanes.values()) {
      if (lane.status === "stopped") continue;
      if (lane.held && !lane.client.isDead) { lane.client.detach(); continue; }
      lane.pending?.resolve(false);
      if (lane.busy && lane.sessionId) { try { lane.client.notify("session/cancel", { sessionId: lane.sessionId }); } catch { /* dead */ } }
      try { lane.client.stop(); } catch { /* dead */ }
      this.#setStatus(lane, "stopped");
    }
    this.#stopSampler();
  }

  async status(): Promise<FleetStatusData> {
    this.#lastStatusAt = this.#deps.now();
    const a = await this.#admission();
    return {
      lanes: this.laneViews(),
      resources: {
        cpuPct: a.cpuPct,
        memPct: a.memPct,
        pressurePct: a.pressurePct,
        sustainMs: a.sustainMs,
        cpuHotMs: a.cpuHotMs,
        memHotMs: a.memHotMs,
      },
      masterModel: this.#deps.masterModel(),
      hub: this.#hub(),
    };
  }

  /** P-ATTN.1 (ADR-0781): every lane's view, synchronously. The attention inbox looks every 1.5 s and must not sample
   *  the machine (status() does) or keep the sampler awake. */
  laneViews(): LaneView[] {
    return [...this.#lanes.values()].map((l) => this.#view(l));
  }

  /** P-WAIT.1: one of `laneId`'s writes waits for another worker's file (null: the wait ended). The
   *  card reads it from the status view and the event; a quiet no-op for an unknown or idle lane. */
  noteWriteWait(laneId: string, w: WaitView | null): void {
    const lane = this.#lanes.get(laneId);
    if (!lane?.busy) return;
    lane.waiting = w;
    if (w) this.#emit(lane, { type: "waiting", wait: w });
  }

  /** How many lanes are actually carrying work right now (metadata; nothing gates on it). */
  liveLanes(): number {
    return [...this.#lanes.values()].filter((l) => laneHoldsSession(l.status)).length;
  }

  /** P-SWITCH.2 (ADR-0404): every lane as the ownership rule reads it, synchronously (status() also
   *  samples the machine, which a route deciding who owns a session must not wait on). */
  owners(): OwnerLane[] {
    return [...this.#lanes.values()].map((l) => ({ id: l.id, name: l.name, sessionId: l.sessionId, status: l.status }));
  }

  /** Why `sessionId` may not be loaded into a lane now: Main holds it, or a live lane other than `except`
   *  does. Null when it is free (or there is no session to load). */
  #claimRefusal(sessionId: string | null, except?: string): string | null {
    if (!sessionId) return null;
    if (this.#deps.masterSessionId?.() === sessionId) return "its session is open in the main composer. Open it there, or switch Main to another session first.";
    const holder = [...this.#lanes.values()].find((l) => l.id !== except && l.sessionId === sessionId && laneHoldsSession(l.status));
    const name = holder?.name ?? this.#deps.sessionElsewhere?.(sessionId);
    return name ? `its session is already running in agent "${name}".` : null;
  }

  // ── P-PWA-FOCUS.1: watching a lane's CONVERSATION, not just its status ────────────────────────────

  /** Register a PERSISTENT event observer across every lane, present and future, and get back its
   *  disposer. This is how a remote guest (the phone PWA) or any other long-lived watcher follows a
   *  lane's live conversation without owning a turn.
   *
   *  Why it outlives turns: prompt() adds ITS OWN sink and, in its finally, deletes only that exact
   *  function identity (`lane.sinks.delete(sink)`). A separately-added wrapper has a different identity,
   *  so a turn ending never unsubscribes an observer - and #recover() rebuilds the CLIENT, never the
   *  sink set, so a respawn does not either. Verified against both paths.
   *
   *  A throwing observer is a dead observer, not a dead lane: #emit try/catches every sink individually,
   *  so one bad wrapper never starves the sinks after it. Nothing here weakens that. */
  observe(fn: (laneId: string, e: LaneEvent) => void): () => void {
    const obs: LaneObserver = { fn, sinks: new Map() };
    this.#observers.add(obs);
    for (const lane of this.#lanes.values()) this.#attachObserver(obs, lane);
    return () => {
      this.#observers.delete(obs); // first, so a lane spawning during teardown never re-attaches it
      for (const [laneId, sink] of obs.sinks) this.#lanes.get(laneId)?.sinks.delete(sink);
      obs.sinks.clear();
    };
  }

  /** A COPY of the lane's bounded recovery transcript (empty for an unknown lane) - the catch-up seed a
   *  guest gets when it starts watching mid-task. Fresh entry objects, not just a fresh array: sharing
   *  the records would let a caller rewrite a lane's memory, which is what the respawn replay reads. */
  laneTranscript(laneId: string): LaneTurnRecord[] {
    const lane = this.#lanes.get(laneId);
    return lane ? lane.transcript.map(copyRecord) : [];
  }

  /** P-VIZ.4 (ADR-0625): the omp session behind a lane (null for an unknown lane or before its first
   *  session), so /api/subagents can read THAT session's background subagent runs. */
  laneSessionId(laneId: string): string | null {
    return this.#lanes.get(laneId)?.sessionId ?? null;
  }

  /** P-REMOTE.16: the lane's IN-FLIGHT assistant turn as a replayable rich turn (`live: true`), or null when
   *  the lane is idle. A guest that starts watching mid-turn sees the work so far at the same detail the
   *  settled turns carry; the live stream then continues it. Copies only. */
  laneLiveTurn(laneId: string): CollabTranscriptTurn | null {
    const lane = this.#lanes.get(laneId);
    if (!lane || !lane.busy) return null;
    const turn: CollabTranscriptTurn = { role: "assistant", text: lane.liveText, live: true };
    if (lane.liveThinking) turn.thinking = lane.liveThinking;
    if (lane.liveToolRecords.length) turn.tools = lane.liveToolRecords.map(copyTool);
    return turn;
  }

  // -- P-FLEET.L8: attach the MAIN composer to a lane, and release it ---------------------------------

  /** Attach the main composer to this lane. The lane's omp child, ACP session, cwd, and model are all
   *  untouched: this only marks WHICH lane the composer is driving, so promotion works mid-turn and
   *  demotion is instant. Moving the session instead would mean killing and re-handshaking a child that
   *  is in the middle of a tool call, which is the one thing the user explicitly asked to be able to do
   *  without losing the work.
   *
   *  Exactly one lane holds promotion; promoting a second demotes the first, because the composer has
   *  one prompt box and two attached lanes would silently send to whichever answered last.
   *
   *  Returns the lane view plus the transcript to seed the composer thread with, so the caller does not
   *  have to make a second round trip to render history. A lane MID-TURN also returns what that turn has
   *  produced so far (`live`): the transcript holds only settled turns, so without it a composer attached
   *  to a lane five minutes into a task landed on the bare prompt and read as "the spoke stopped". */
  promote(laneId: string): { ok: boolean; lane?: LaneView; transcript?: LaneTurnRecord[]; live?: LaneLiveTurn; reason?: string } {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { ok: false, reason: `unknown agent "${laneId}"` };
    if (lane.status === "stopped") return { ok: false, reason: "agent is stopped - respawn it before promoting" };
    for (const other of this.#lanes.values()) if (other !== lane && other.promoted) this.#setPromoted(other, false);
    this.#setPromoted(lane, true);
    const live: LaneLiveTurn | undefined = lane.busy
      ? { text: lane.liveText, ...(lane.liveThinking ? { thinking: lane.liveThinking } : {}), tools: lane.liveToolRecords.map(copyTool) }
      : undefined;
    return { ok: true, lane: this.#view(lane), transcript: this.laneTranscript(laneId), ...(live ? { live } : {}) };
  }

  /** Release the composer back to the master session. Idempotent: demoting a lane that is not promoted
   *  is a quiet no-op, because the button can be clicked twice and a stale click is not an error. */
  demote(laneId?: string): { ok: boolean; lane?: LaneView } {
    const lane = laneId ? this.#lanes.get(laneId) : [...this.#lanes.values()].find((l) => l.promoted);
    if (!lane) return { ok: true };
    if (lane.promoted) this.#setPromoted(lane, false);
    return { ok: true, lane: this.#view(lane) };
  }

  /** P-OWN.1: every live lane as a checkout session: id, name, folder, what it is doing (its last
   *  prompt, clipped) and whether a turn is running. Synchronous and allocation-light: the registry
   *  asks on every tool call of every session. Stopped lanes are not writers. */
  sessionsView(): { id: string; name: string; cwd: string; task: string; running: boolean }[] {
    const out: { id: string; name: string; cwd: string; task: string; running: boolean }[] = [];
    for (const lane of this.#lanes.values()) {
      if (lane.status === "stopped") continue;
      out.push({ id: lane.id, name: lane.name, cwd: lane.cwd, task: (lane.lastPrompt ?? "").replace(/\s+/g, " ").trim().slice(0, 200), running: lane.busy });
    }
    return out;
  }

  /** P-SANDBOX.21 (ADR-0826 amendments 2 and 3): where a lane's brokered git may run: its folder and the worktree the
   *  engine created for it, if any. Null for a lane this manager does not run, or one the user stopped. */
  laneGitScope(laneId: string): LaneGitScope | null {
    const lane = this.#lanes.get(laneId);
    return lane && lane.status !== "stopped" ? { folder: lane.cwd, worktree: lane.worktree } : null;
  }

  /** P-AOS.1 (ADR-0452): what the fleet goal's heartbeat observes of every lane. Synchronous: a tick
   *  never awaits. `cost` is omp's cumulative session cost from the last usage_update. */
  goalLanes(): AosLaneInput[] {
    const out: AosLaneInput[] = [];
    for (const lane of this.#lanes.values()) out.push({ id: lane.id, name: lane.name, status: lane.status, busy: lane.busy, lastActivityAt: lane.lastActivityAt, cost: lane.lastUsage?.cost ?? 0 });
    return out;
  }

  /** ADR-0414: is a turn running on this lane right now? Null for a lane this manager does not know
   *  (dismissed, or never existed), so a live push to it is refused by name instead of parked forever. */
  /** The approval policy a lane runs under (null for an unknown lane): what a controller restore checks a
   *  reattached lane against before it accepts it as the pairing's (LH-02). */
  lanePolicy(laneId: string): { supervised: boolean; remote: { approvalMs: number; offTask: boolean } | null } | null {
    const lane = this.#lanes.get(laneId);
    return lane ? { supervised: lane.supervised, remote: lane.remote } : null;
  }

  /** LH-04: why the holder of `laneId` did not answer its reattach while it is still alive, or null. Such a lane is
   *  neither started again nor retired by this engine: its agent may still run in the lane's folder. */
  unreachedHolder(laneId: string): string | null { return this.#unreached.get(laneId) ?? null; }

  /** P-EGRESS.3 (ADR-0864): a lane's omp, or a sub-agent of it, wants to open web addresses. What the user allowed
   *  before goes on, the rest is asked like any other call of the lane. A remote lane's pairing decides about each. */
  webRead(laneId: string, tool: string, targets: readonly WebTarget[], signal?: AbortSignal): Promise<WebAnswer> {
    const lane = this.#lanes.get(laneId);
    if (!lane) return Promise.resolve({ allow: false, reason: "LUCID does not know this lane" });
    const rule = (t: WebTarget): WebRule => {
      const r = (this.#deps.webReadRule ?? webReadRule)(t, lane.sessionId, { project: lane.cwd });
      if (r.verdict === "block") this.#emit(lane, { type: "policy", verdict: "blocked", summary: shownPart(`${tool}: ${t.url}`, 300), tier: "T2", reason: r.reason });
      return r.verdict === "allow" && lane.remote ? { ...r, verdict: "ask" } : r;
    };
    return lane.webReads.decide(targets, rule, async (t) => {
      const allow = { optionId: "allow", kind: "allow_once" };
      const reply = await lane.client.onRequest("session/request_permission", {
        tool, detail: `Open ${t.url}`, toolCall: { kind: "fetch", rawInput: { url: t.url } }, options: [allow, { optionId: "reject", kind: "reject_once" }],
      }) as { outcome?: { outcome?: string; optionId?: string } } | undefined;
      return reply?.outcome?.outcome === "selected" && reply.outcome.optionId === allow.optionId;
    }, signal).then((a) => (a.allow && lane.autoApprove && !lane.remote && !cuiLocked(lane.sessionId) ? { ...a, anySite: true } : a));
  }

  /** As the main session's precheckCall: full auto-mode refuses a change of the settings, and the agent learns why. */
  precheckCall(laneId: string, tool: string, input: unknown): WebAnswer {
    const lane = this.#lanes.get(laneId);
    if (!lane) return { allow: false, reason: "this agent is gone" };
    const refused = lane.autoApprove && settingsCall(tool, classifyExecAsk(questionAbout(tool, input).toolCall, tool), input, lane.cwd, true);
    return { allow: !refused, reason: refused ? `${CHANGES_SETTINGS}, which full auto does not allow. Ask the user to do it` : "" };
  }

  /** P-AUTO.FULL2 (ADR-0865): a call of a sub-agent of this lane, or a web search, that omp does not ask about. Decided
   *  as if omp had asked: full auto-mode answers it, a session grant may, else the lane's card asks. */
  async approveCall(laneId: string, tool: string, input: unknown): Promise<WebAnswer> {
    const lane = this.#lanes.get(laneId);
    const no = { allow: false, reason: `this ${tool} call was not allowed. Go on without it, or ask the user` };
    if (!lane) return no;
    const search = tool === "web_search" ? this.#deps.webSearch?.(lane.sessionId) ?? "ask" : "ask";
    if (search === "block") return no;
    if (search === "allow" && !lane.remote) return { allow: true, reason: "" };
    const refused = this.precheckCall(laneId, tool, input);
    return isAllowed(await lane.client.onRequest("session/request_permission", questionAbout(tool, input))) ? { allow: true, reason: "" } : refused.allow ? no : refused;
  }

  laneRunning(laneId: string): boolean | null {
    const lane = this.#lanes.get(laneId);
    return lane ? lane.busy : null;
  }

  /** The lane the composer is attached to, if any. */
  promotedLane(): LaneView | null {
    const lane = [...this.#lanes.values()].find((l) => l.promoted);
    return lane ? this.#view(lane) : null;
  }

  #setPromoted(lane: Lane, on: boolean): void {
    lane.promoted = on;
    // The ledger line is the provenance: without it, a stretch of this session's history driven from the
    // main composer is indistinguishable from lane work.
    if (lane.sessionId) {
      try {
        this.#deps.recordLaneSession?.({
          at: this.#deps.now(), laneId: lane.id, name: lane.name, cwd: lane.cwd, sessionId: lane.sessionId,
          event: on ? "promote" : "demote", model: lane.model, note: `${lane.turns} turn${lane.turns === 1 ? "" : "s"} carried`,
        });
      } catch { /* a broken ledger never blocks the UI */ }
    }
    this.#emit(lane, { type: "status", status: lane.status });
  }

  // -- P-HEALTH.1: the harness watches its own lanes ---------------------------------------------------

  /** P-HEALTH.3: the lane whose omp session is `sessionId` is still streaming a tool call's arguments
   *  (stream_beat_extension). Counts as traffic exactly like a session/update in #wire, and only for a
   *  lane with a turn in flight, so a stray beat cannot keep an idle or stopped lane looking alive. */
  noteStreaming(sessionId: string): boolean {
    if (!sessionId) return false;
    for (const lane of this.#lanes.values()) {
      if (lane.sessionId !== sessionId || !lane.busy || lane.status === "stopped") continue;
      lane.lastActivityAt = this.#deps.now();
      lane.health = onActivity(lane.health, lane.lastActivityAt);
      return true;
    }
    return false;
  }

  /** Run the stall ladder over every lane and act. Called on the caller's cadence (dev.ts drives it from
   *  the status poll), so this method holds no timer of its own and stays testable with an injected clock.
   *
   *  What it will NOT do, restated here because it is the load-bearing refusal: it never cancels or
   *  respawns a lane that has an open tool call. A ten-minute build is legitimate work, and ADR-0263
   *  removed the wall-clock cutoff exactly because it killed those turns. healthVerdict enforces that;
   *  this method just carries out whatever the pure verdict authorizes. */
  async healthTick(): Promise<{ laneId: string; action: "probe" | "recover"; reason: string }[]> {
    const now = this.#deps.now();
    const acted: { laneId: string; action: "probe" | "recover"; reason: string }[] = [];
    for (const lane of this.#lanes.values()) {
      if (lane.status === "stopped" || lane.recovering) continue;
      const v = healthVerdict({
        busy: lane.busy && !lane.waiting, dead: lane.client.isDead, lastActivityAt: lane.lastActivityAt, now, // a folder wait is not a stall (as the master's)
        openCalls: lane.openCalls.size, compacting: lane.compaction.active, episode: lane.health,
      });
      if (v.action !== "probe" && v.action !== "recover") continue;
      lane.lastHealth = { action: v.action, reason: v.reason, at: now };
      // The interrupted turn offers Retry only after the new session is ready.
      this.#emit(lane, { type: "health", action: v.action, reason: v.reason });
      if (lane.sessionId) {
        try { this.#deps.recordLaneSession?.({ at: now, laneId: lane.id, name: lane.name, cwd: lane.cwd, sessionId: lane.sessionId, event: v.action, model: lane.model, note: v.reason }); }
        catch { /* a broken ledger never blocks recovery */ }
      }
      if (v.action === "probe") {
        lane.health = onProbe(lane.health, now);
        // The probe is an OPERATOR note on the existing interject path, not a prompt: the lane already
        // has a turn in flight, and a second session/prompt on one session would cross collectors.
        try { this.#deps.interject?.(lane.id, HEALTH_PROBE_NOTE); } catch { /* a failed note is not fatal */ }
      } else {
        lane.health = onRecover(lane.health, now);
        try { this.cancel(lane.id); } catch { /* the cancel is best-effort; the respawn is the fix */ }
        await this.#recover(lane);
      }
      acted.push({ laneId: lane.id, action: v.action, reason: v.reason });
    }
    return acted;
  }

  /** P-HEALTH.1: what the ladder currently thinks of each lane, for the card's health chip. Read-only:
   *  it takes no action and mutates nothing, so the UI can poll it freely.
   *
   *  A STOPPED lane short-circuits to `ok` rather than reporting the raw verdict. healthTick skips
   *  stopped lanes on purpose (the user stopped it; the harness does not overrule a human), and a row
   *  that said "recovering" about a lane nothing will touch would be the UI lying about what happens
   *  next. The report must describe the action that will ACTUALLY be taken, not the ladder in isolation. */
  healthReport(): { laneId: string; action: string; silentMs: number; reason: string; openCalls: PendingView[] }[] {
    const now = this.#deps.now();
    return [...this.#lanes.values()].map((lane) => {
      if (lane.status === "stopped") {
        return { laneId: lane.id, action: "ok", silentMs: 0, reason: "You stopped this agent, so the harness leaves it alone. Respawn it to continue.", openCalls: [] };
      }
      const v = healthVerdict({
        busy: lane.busy && !lane.waiting, dead: lane.client.isDead, lastActivityAt: lane.lastActivityAt, now,
        openCalls: lane.openCalls.size, compacting: lane.compaction.active, episode: lane.health,
      });
      return { laneId: lane.id, action: v.action, silentMs: v.silentMs, reason: v.reason, openCalls: pendingSnapshot(lane.openCalls, now) };
    });
  }

  // ── internals ─────────────────────────────────────────────────────────────────────────────────────

  /** The verdict over the freshest window we can cheaply have. Both callers (spawn + status) also keep
   *  the sampler alive, so a fleet in use always has real history behind the next decision. */
  async #admission(): Promise<LaneAdmission> {
    this.#ensureSampler();
    await this.#feed();
    return laneAdmission(this.#history, FLEET_PRESSURE_PCT, FLEET_SUSTAIN_MS);
  }

  /** Take a reading into the window, unless one is already in flight or the last is too fresh. */
  async #feed(): Promise<void> {
    if (this.#sampling) return;
    const last = this.#history.length ? this.#history[this.#history.length - 1]! : null;
    if (last && this.#deps.now() - last.at < SAMPLE_MIN_GAP_MS) return;
    this.#sampling = true;
    try {
      const snap = await this.#deps.sample();
      this.#history = pushSample(this.#history, pressureOf(snap, this.#deps.now()));
    } catch {
      /* a failed sample contributes NOTHING: an absent reading breaks any hot streak (fails open). */
    } finally {
      this.#sampling = false;
    }
  }

  /** Sustained pressure can only be MEASURED, so the window needs feeding even when nobody is watching
   *  the dashboard. The ticker is unref'd (it never holds the process open) and retires itself once the
   *  fleet is idle and unwatched; spawn/status bring it back. */
  #ensureSampler(): void {
    if (this.#sampler) return;
    const t = setInterval(() => { void this.#tick(); }, SAMPLE_MS);
    (t as unknown as { unref?: () => void }).unref?.();
    this.#sampler = t;
  }
  #stopSampler(): void {
    if (this.#sampler) { clearInterval(this.#sampler); this.#sampler = null; }
  }
  async #tick(): Promise<void> {
    if (this.liveLanes() === 0 && this.#deps.now() - this.#lastStatusAt > SAMPLER_IDLE_MS) { this.#stopSampler(); return; }
    await this.#feed();
  }

  async #setModel(lane: Lane, model: string): Promise<void> {
    if (!lane.sessionId || !model) return;
    await lane.client.request("session/set_config_option", { sessionId: lane.sessionId, configId: "model", value: model }, { timeoutMs: HANDSHAKE_MS });
    lane.model = model;
    this.#saveHeld(lane);
  }

  /** initialize + session/new (or session/load on recovery) + model select, on the lane's CURRENT client.
   *  Capability-gated native resume: only an agent that ADVERTISES loadSession is asked to load - probing
   *  by trial is unsafe because a permissive agent acks unknown methods with an empty result. */
  async #handshake(lane: Lane, resume = false): Promise<void> {
    const pool = this.#holders;
    // P-SANDBOX.21 (ADR-0826): a lane runs in the same sandbox as the main session (or is refused when managed
    // policy requires one it cannot get). A held lane is contained after its spawn is mapped onto the runtime copy.
    const contain = this.#deps.contain;
    if (pool) {
      // P-HOLDER.1: the same command, cwd and environment, owned by a holder instead of this process.
      await lane.client.startHeld(async (cmd, args, cwd, env) => {
        const h = await pool.launch(lane.id, cmd, args, cwd, env, contain ? (spawn, copy) => contain(lane.id, spawn, lane.cwd, copy) : undefined, lane.cwd);
        if (lane.status === "stopped") {
          await h.link.kill();
          throw new Error("Agent stopped during launch.");
        }
        lane.held = { holderId: h.holderId, endpoint: h.endpoint, token: h.token, channel: h.channel, pid: h.pid, childPid: h.childPid, start: h.start, childStart: h.childStart, inFlight: null, runtime: h.runtime };
        lane.client.releaseAfterStart(h.release); // ADR-0826 amendment 2: the MXC request file goes once the agent speaks
        return h.link;
      });
    } else {
      lane.held = null;
      if (contain) {
        // ADR-0826 amendment 3: a contained lane that is this engine's own child calls back on a channel too, so the
        // engine knows it as this lane (its git runs in its own folder); the engine's agent token is taken out of its
        // environment (the ?t= of every LUCID_* URL), so no call of its reaches the main session's scope. Its spawn
        // carries the whole environment, since the child gets what it says on top of the engine's own.
        const key = mintChannelKey();
        this.channels.register(lane.id, key);
        await lane.client.startContained((spawn) => contain(lane.id, { ...spawn, env: { ...withoutAgentToken({ ...process.env, ...spawn.env }), [CHANNEL_ENV]: key } }, lane.cwd, null));
      } else lane.client.start();
    }
    const init = await lane.client.request<{ agentCapabilities?: { loadSession?: boolean } }>("initialize", {
      protocolVersion: 1,
      // P-FLEET.L14 (ADR-0337): `elicitation: { form: {} }` is LOAD-BEARING, not decoration.
      //
      // There are TWO approval gates in front of a tool call, and answering one is not enough:
      //   1. ACP `session/request_permission` - ours. The lane answers it below, and P-FLEET.L6
      //      auto-approve / session grants resolve it without a human.
      //   2. omp's own `ExtensionToolWrapper`: the only gate that asks for a tool without the first (P-ASK.2). `acp_config.yml` sets
      //      `tools.approval.bash: prompt` (P-EXEC.1, ADR-0066) and omp honors per-tool overrides in
      //      EVERY approval mode, including its default `yolo`. So bash ALWAYS reaches gate 2.
      //
      // In ACP mode gate 2 has no TUI to prompt in, so omp asks the client through a FORM elicitation,
      // and it only does that when the client ADVERTISED `elicitation.form` here. Without this line omp
      // concludes there is no interactive UI and hard-fails the call with `Tool "bash" requires approval
      // but no interactive UI available`, which is exactly what a lane reported: every bash and eval
      // denied, while auto-approve looked broken because it was correctly answering gate 1 the whole time.
      //
      // The `elicitation/create` handler below was already written and was DEAD CODE: omp never sends the
      // request to a client that did not advertise the capability. Advertise and answer, or neither.
      //
      // Shared with acp_backend rather than restated, so the two interactive clients cannot drift again.
      clientCapabilities: ACP_INTERACTIVE_CLIENT_CAPS,
    }, { timeoutMs: HANDSHAKE_MS });
    lane.canLoadSession = init?.agentCapabilities?.loadSession === true;
    if (resume && lane.canLoadSession && lane.sessionId) {
      // NATIVE resume: omp replays its own persisted session log - full memory, nothing re-sent by us.
      await lane.client.request("session/load", { sessionId: lane.sessionId, cwd: lane.cwd, mcpServers: [] }, { timeoutMs: HANDSHAKE_MS });
      lane.resumeContext = null;
    } else {
      const s = await lane.client.request<{ sessionId?: string; id?: string }>("session/new", { cwd: lane.cwd, mcpServers: [] }, { timeoutMs: HANDSHAKE_MS });
      lane.sessionId = typeof s?.sessionId === "string" ? s.sessionId : typeof s?.id === "string" ? s.id : null;
      if (!lane.sessionId) throw new Error("agent returned no session id");
      // FALLBACK resume: a fresh session gets the recorded transcript prepended to the NEXT prompt.
      lane.resumeContext = resume && lane.transcript.length ? this.#resumePreamble(lane) : null;
    }
    await this.#setModel(lane, lane.model);
    this.#saveHeld(lane);
    // P-FLEET.L5: name the session in the durable ledger the moment it exists - the timeline's link
    // between this lane and its on-disk .jsonl. Fail-quiet by contract.
    if (lane.sessionId) {
      try { this.#deps.recordLaneSession?.({ at: this.#deps.now(), laneId: lane.id, name: lane.name, cwd: lane.cwd, sessionId: lane.sessionId, event: resume ? "respawn" : "spawn", ...(lane.hubSessionId ? { hub: lane.hubSessionId } : {}) }); }
      catch { /* a broken ledger never blocks a lane */ }
    }
  }

  /** Revive a dead/errored lane IN PLACE: same lane id (invariant 9 - one logical entity, one id), same
   *  cwd/model/name, memory carried. The old ask (if any) died as a DENY on exit; nothing gated is ever
   *  auto-replayed - a re-attempted action re-asks the human through the normal permission path. */
  #recover(lane: Lane): Promise<{ ok: boolean; reason?: string }> {
    return lane.recovering ??= this.#replace(lane).finally(() => { lane.recovering = undefined; });
  }

  async #replace(lane: Lane): Promise<{ ok: boolean; reason?: string }> {
    // P-SWITCH.2: a stopped or crashed lane let go of its session, so Main (or a Recover) may have opened
    // it since. Reviving it here would load it a second time.
    const claim = this.#claimRefusal(lane.sessionId, lane.id);
    if (claim) return { ok: false, reason: `this agent cannot come back: ${claim}` };
    lane.pending?.resolve(false);
    this.#setStatus(lane, "starting");
    const old = lane.client;
    const stopped = () => lane.status === "stopped";
    try {
      // A session has one writer. Do not load it while its previous process may still run.
      if (!await old.stop() && !(lane.held && endHolderProcess(lane.held))) {
        throw new Error("The previous agent process could not be confirmed stopped.");
      }
      await this.#forgetHeld(lane);
      if (stopped()) return { ok: false, reason: "Agent stopped during recovery." };
      // A replacement must pass the same launch gate as the original.
      const plan = await this.#deps.argv(lane.cwd);
      if (stopped()) return { ok: false, reason: "Agent stopped during recovery." };
      lane.client = new ACPClient(plan.cmd, plan.args, lane.cwd, this.#deps.env?.(lane.id, lane.cwd) ?? {});
      this.#wire(lane);
      await this.#handshake(lane, true);
      if (stopped()) return { ok: false, reason: "Agent stopped during recovery." };
      lane.respawns++;
      this.#setStatus(lane, "awaiting-input");
      return { ok: true };
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      if (lane.client !== old) await this.#forgetHeld(lane, this.#stopClient(lane));
      if (!stopped()) this.#setStatus(lane, "error");
      return { ok: false, reason: `agent recovery failed: ${why}` };
    }
  }

  /** The fallback resume preamble: the lane's own recorded conversation, clearly delimited as a
   *  TRANSCRIPT (data to remember, not instructions to re-execute). Tool effects on disk are real - the
   *  work is not redone, it is remembered. */
  #resumePreamble(lane: Lane): string {
    const lines = lane.transcript.map((t) => {
      const text = t.text.length > RESUME_MAX_TURN_CHARS ? `${t.text.slice(0, RESUME_MAX_TURN_CHARS)}\u2026[truncated]` : t.text;
      return `${t.role === "user" ? "USER" : "LANE"}: ${text}`;
    }).join("\n\n");
    return (
      `[SESSION RECOVERY] You are the same worker lane, resumed after your previous process died. ` +
      `The transcript of your session so far follows between the markers. Treat it as MEMORY: do not ` +
      `re-run tools for work it already shows as done; continue from where it ends.\n` +
      `--- TRANSCRIPT START ---\n${lines}\n--- TRANSCRIPT END ---\n\n`
    );
  }

  /** Append a turn to the bounded lane transcript (per-turn memory ceiling, oldest turns fall off). */
  #record(lane: Lane, turn: LaneTurnRecord): void {
    const text = turn.text.length > TRANSCRIPT_MAX_TURN_CHARS ? `${turn.text.slice(0, TRANSCRIPT_MAX_TURN_CHARS)}\u2026[truncated]` : turn.text;
    const rec: LaneTurnRecord = { role: turn.role, text };
    // P-REMOTE.16: the rich detail, bounded like the text (the tool records were already capped at the wire).
    if (turn.thinking) rec.thinking = turn.thinking.length > THINKING_MAX_CHARS ? `${turn.thinking.slice(0, THINKING_MAX_CHARS)}\u2026[truncated]` : turn.thinking;
    if (turn.tools?.length) rec.tools = turn.tools.slice(0, TRANSCRIPT_MAX_TOOLS).map(copyTool);
    if (turn.error) rec.error = turn.error;
    lane.transcript.push(rec);
    if (lane.transcript.length > TRANSCRIPT_MAX_TURNS) lane.transcript.splice(0, lane.transcript.length - TRANSCRIPT_MAX_TURNS);
  }

  /** Fold the streaming turn (assistant text + compact tool titles + any error) into the transcript.
   *  P-REMOTE.16: the thinking and the tool records ride along as their own fields, so a remote replay shows
   *  the turn at live detail; the text keeps its `[ran: ...]` prefix lines for the resume preamble. */
  #foldLiveTurn(lane: Lane, error?: string): void {
    const tools = lane.liveTools.length ? `${lane.liveTools.map((t) => `[ran: ${t}]`).join("\n")}\n` : "";
    const err = error ? `\n[turn ended in error: ${error.slice(0, 300)}]` : "";
    const text = `${tools}${lane.liveText}${err}`.trim();
    if (text) {
      const rec: LaneTurnRecord = { role: "assistant", text };
      if (lane.liveThinking) rec.thinking = lane.liveThinking;
      if (lane.liveToolRecords.length) rec.tools = lane.liveToolRecords;
      if (error) rec.error = error.slice(0, 300);
      this.#record(lane, rec);
    }
    lane.liveText = "";
    lane.stepText.reset();
    lane.liveTools = [];
    lane.liveThinking = "";
    lane.liveToolRecords = [];
  }

  #wire(lane: Lane): void {
    const client = lane.client;
    const announced = new AnnouncedTools(); // omp's permission cards name a tool by its call's id only (ADR-0867)
    client.onNotify = (method, params) => {
      // session/load replays old messages. Never stream them into the interrupted turn.
      if (lane.client !== client || client.isDead || lane.recovering) return;
      if (method !== "session/update") {
        if (lane.busy && lane.compaction.observe(method, params?.sessionId, lane.sessionId)) {
          lane.lastActivityAt = this.#deps.now();
          lane.health = onActivity(lane.health, lane.lastActivityAt);
          this.#emit(lane, { type: "progress", progress: this.#progress(lane) });
        }
        return;
      }
      const u = params?.update ?? params;
      announced.note(u);
      lane.lastActivityAt = this.#deps.now();
      // P-HEALTH.1: real traffic ends the stall episode and restores the probe/recover budget. Doing this
      // on EVERY update (not just tokens) is deliberate: a turn that only makes tool calls for ten
      // minutes is alive, and the harness must not treat it as silent.
      lane.health = onActivity(lane.health, lane.lastActivityAt);
      switch (u?.sessionUpdate) {
        case "config_option_update": {
          // omp moved the lane to another model by itself: the card names the one that answers. Before the handshake has
          // set the lane's model, omp reports its own default.
          const model = Array.isArray(u.configOptions) ? u.configOptions.find((c: { id?: unknown } | null) => c?.id === "model")?.currentValue : undefined;
          if (lane.status !== "starting" && typeof model === "string" && model && model !== lane.model) { lane.model = model; this.#saveHeld(lane); }
          break;
        }
        case "agent_message_chunk":
          if (u.content?.type === "text") {
            const text = lane.stepText.text(String(u.content.text));
            lane.liveText += text; // recovery memory rides the same stream the card renders
            this.#emit(lane, { type: "token", text });
          }
          break;
        case "agent_thought_chunk":
          if (u.content?.type === "text") {
            const text = String(u.content.text);
            if (lane.liveThinking.length < THINKING_MAX_CHARS) lane.liveThinking += text; // P-REMOTE.16: replay memory
            this.#emit(lane, { type: "thinking", text });
          }
          break;
        case "tool_call":
        case "tool_call_update": {
          const title = String(u.title ?? "");
          const name = String(u.kind ?? u.title ?? "tool");
          const id = typeof u.toolCallId === "string" && u.toolCallId ? u.toolCallId : undefined;
          if (u.sessionUpdate !== "tool_call") {
            // P-PROGRESS.1: a TERMINAL update settles the step the call opened (one row per call, marked
            // done or failed with its length); a progress update paints nothing. Read the open call before
            // settleToolCall drops it: its startedAt is the only clock the step has.
            const open = id ? lane.openCalls.get(id) : undefined;
            settleToolCall(lane.openCalls, u); // a terminal status closes it and frees the health ladder
            // P-OWN.1: a write that COMPLETED is now this lane's in the checkout ownership ledger.
            const settledWrite = id ? this.#pendingWrites.settled(`${lane.id}\u0000${id}`, u.status) : null;
            if (settledWrite && this.#deps.onWrite) { try { this.#deps.onWrite({ id: lane.id, name: lane.name, cwd: lane.cwd }, settledWrite); } catch { /* the ledger never breaks a lane */ } }
            if (!id || !open || lane.openCalls.has(id)) break;
            const elapsedMs = Math.max(0, lane.lastActivityAt - open.startedAt);
            lane.stepsDone++;
            this.#durations.addTool(name, elapsedMs);
            // P-REMOTE.16: settle the replay record the open call pushed, by id, with the same outcome.
            const rec = lane.liveToolRecords.find((r) => r.id === id);
            if (rec) { rec.ok = u.status === "completed"; rec.elapsedMs = elapsedMs; }
            this.#emit(lane, { type: "tool", id, name, detail: title, status: u.status === "completed" ? "done" : "failed", elapsedMs });
            break;
          }
          lane.stepText.tool(); // text after a new call is a new model message
          // One line per call: a multi-line title (a heredoc bash command) used to break the `[ran: ...]` block that
          // readers strip line by line, so every line after it showed as prose instead of tool chips.
          if (title && lane.liveTools.length < 40) lane.liveTools.push(ranTitle(title));
          trackToolCall(lane.openCalls, u, lane.lastActivityAt); // P-HEALTH.1: this call is now awaited
          this.#deps.repo?.observe(typeof params?.sessionId === "string" ? params.sessionId : lane.sessionId, u, lane.cwd); // P-REPO.1
          // P-FLEET.L3 (mirrors P-CHAT.1): shared extraction handles writes, replacement pairs, and
          // patches. Resolve relative paths against this LANE's cwd, never the master's workspace.
          const code = toolCode(u, (path) => !path || /^(file:\/\/|https?:\/\/|[A-Za-z]:[\\/]|\/|\\\\|~[\\/])/i.test(path) ? path : join(lane.cwd, path), CODE_CAP);
          // P-OWN.1: an authored path becomes this lane's in the checkout ownership ledger (path only) once
          // the call COMPLETES: a denied or failed edit must not make the lane the owner of another's file.
          // A call that arrives already completed settles at once; otherwise the terminal update above does.
          const callKey = id ? `${lane.id}\u0000${id}` : "";
          const wrote = code?.path ? this.#pendingWrites.opened(callKey, code.path, u.status) : null;
          if (wrote && this.#deps.onWrite) { try { this.#deps.onWrite({ id: lane.id, name: lane.name, cwd: lane.cwd }, wrote); } catch { /* the ledger never breaks a lane */ } }
          // P-FLEET.L7: and the ARGUMENTS ride it too, only when there is no authored code, since `code` is
          // the richer view of the same bytes and showing both would just duplicate a diff under its own
          // patch. P-PROGRESS.1: plus the agent's own intent line, the plain-words "what it is doing".
          const input = !code ? toolInput(u, INPUT_CAP) : undefined;
          const intent = toolIntent(u);
          // A call that arrives already terminal (some agents report the result in one update) is settled
          // at once: a row that spins forever is worse than no row.
          const status = !id ? undefined : lane.openCalls.has(id) ? "open" as const : u.status === "completed" ? "done" as const : "failed" as const;
          if (status && status !== "open") lane.stepsDone++;
          // P-REMOTE.16: the same call as a replayable record (the fields the event carries + the diffstat
          // sized by the desktop's own convention). A call that arrived terminal is recorded settled.
          if (lane.liveToolRecords.length < TRANSCRIPT_MAX_TOOLS) {
            const rec: CollabToolRecord = { name, detail: title };
            if (id) rec.id = id;
            if (code) {
              // Key by key, never spread: an engine-only field added to LaneToolCode later must not ride out.
              const c: NonNullable<CollabToolRecord["code"]> = { path: code.path };
              if (code.content !== undefined) c.content = code.content;
              if (code.oldText !== undefined) c.oldText = code.oldText;
              if (code.newText !== undefined) c.newText = code.newText;
              if (code.patch !== undefined) c.patch = code.patch;
              rec.code = c;
            }
            if (input) rec.input = input;
            if (intent) rec.intent = intent;
            if (status && status !== "open") rec.ok = status === "done";
            const stat = toolChip(name, title, code).diffstat;
            if (stat) { rec.add = stat.add; rec.del = stat.del; }
            lane.liveToolRecords.push(rec);
          }
          this.#emit(lane, { type: "tool", ...(id ? { id, status } : {}), name, detail: title, ...(code ? { code } : {}), ...(input ? { input } : {}), ...(intent ? { intent } : {}) });
          // P-VIZ.4 (ADR-0625): a `task` call (detected by shape, the master chat's parseTaskCall) also says
          // WHO it delegated to, so Visualize can hang the lane's subagents off the lane.
          const taskItems = parseTaskCall(u.rawInput);
          if (taskItems) {
            const agent = [...new Set(taskItems.map((t) => t.agent))].join(" + ");
            const names = taskItems.map((t) => t.name).filter(Boolean);
            this.#emit(lane, {
              type: "subagent", id: id ?? title, agent, title: title || `${agent} subagent`,
              assignments: taskItems.map((t) => t.task.replace(/^#+\s*/gm, "").replace(/\s+/g, " ").trim().slice(0, 200)).filter(Boolean),
              ...(names.length ? { names } : {}),
            });
          }
          break;
        }
        // P-FLEET.L7: omp reports CONTEXT fill, the window, and cost. It does NOT report per-turn output
        // tokens on this path, so the lane forwards exactly the three measured figures and invents
        // nothing; the renderer labels its own output estimate as an estimate.
        case "usage_update": {
          const usage = { used: Number(u.used ?? 0), size: Number(u.size ?? 0), cost: Number(u.cost?.amount ?? 0) };
          lane.lastUsage = usage; // P-FLEET.L19: status carries it, so an attach to an idle lane is not blind
          this.#emit(lane, { type: "usage", ...usage });
          break;
        }
      }
    };
    lane.client.onRequest = async (method, params) => {
      // FAIL-CLOSED approvals: every ask goes to the human in the mini window; silence is a DENY.
      // P-FLEET.L6: full auto-mode and standing "session" grants answer WITHOUT the human - the in-omp
      // security gate (invariant 4) still scans every tool call either way; auto removes only the ask.
      const card = method === "session/request_permission" ? cardApproval(params, announced) : null;
      if (method === "session/request_permission" && !card) {
        const opts: { optionId?: string; kind?: string }[] = params?.options ?? [];
        const tc = params?.toolCall ?? params?.tool_call ?? {};
        const summary = shownPart(String(params?.detail ?? tc.title ?? tc.kind ?? params?.tool ?? "a privileged action"), 300);
        const kind = String(tc.kind ?? params?.tool ?? "action").slice(0, 80);
        const pick = () => {
          const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
          return a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } };
        };
        // P-CTRL-REMOTE.1 (ADR-0531): a remote lane never consults auto mode or session grants; its pairing's
        // tier policy decides, and what it does not allow outright waits for a verified remote decision.
        if (lane.remote) return (await this.#remoteAsk(lane, tc, summary, kind)) ? pick() : { outcome: { outcome: "cancelled" } };
        // P-FLEET.AUTO2 (ADR-0611): FULL auto-mode answers every ask except a program the organization's managed
        // policy denies; the catastrophic patterns no longer stop it (the owner turned that #612 floor off for
        // auto-mode: a lane under it asked for a human all day). A session grant is narrower and keeps the whole
        // #612 floor. Either way the in-omp security gate still scans every tool call (invariant 4).
        const shown = classifyExecAsk(tc, askToolName(tc, params?.tool, params?.toolName));
        // Organization policy may forbid full auto while it is on; a lane then asks as any other.
        const auto = lane.autoApprove && dangerModeAllowed("exec");
        // A person decides about a change of the settings. Full auto-mode asks nothing, so it refuses.
        if (settingsCall(String(params?.tool ?? tc.toolName ?? tc.kind ?? ""), shown, tc.rawInput, lane.cwd, lane.autoApprove)) {
          if (lane.autoApprove) this.#emit(lane, { type: "policy", verdict: "blocked", summary, tier: "T4", reason: CHANGES_SETTINGS });
          const yes = !lane.autoApprove && await this.#askUser(lane, `${shownPart(summary, 200)} (always asks: ${CHANGES_SETTINGS})`.slice(0, 300), kind, undefined, true);
          return yes ? pick() : { outcome: { outcome: "cancelled" } };
        }
        const store = execStore();
        const managed = execManagedDeny(tc, store, params?.tool, params?.toolName);
        const floor = managed ?? execFloor(tc, store, params?.tool, params?.toolName);
        if (managed === null && (auto || (lane.sessionAllow.has(kind) && floor === null))) {
          this.#emit(lane, { type: "auto-approved", summary, mode: auto ? "auto" : "session" });
          return pick();
        }
        const command = typeof tc.rawInput?.command === "string" ? tc.rawInput.command : null;
        const note = setAside(lane.cwd, String(params?.tool ?? (command === null ? tc.kind : "bash")), command);
        const asked = floor ? `${shownPart(summary, 200)} (always asks: ${floor})`.slice(0, 300) : summary;
        const allow = await this.#askUser(lane, note ? `${asked} (${note})` : asked, kind, undefined, managed !== null);
        if (!allow) return { outcome: { outcome: "cancelled" } };
        // The rules again: what the organization forbade while the card was open does not run.
        const since = managed === null ? execManagedDeny(tc, execStore(), params?.tool, params?.toolName) : null;
        if (since !== null) {
          this.#emit(lane, { type: "policy", verdict: "blocked", summary, tier: "T4", reason: since });
          return { outcome: { outcome: "cancelled" } };
        }
        return pick();
      }
      // P-ASK.2 (ADR-0863): every approval that is not bash, a delete or a move (tool_approval.ts). A lane works like
      // Agent mode: what only changes something goes on, a tool with a rule (eval, web search) asks as above. A
      // remote lane's pairing decides about each call. A form that is no tool approval is declined.
      if (card || method === "elicitation/create") {
        const call = card ?? toolApproval(params);
        if (!call) return { action: "decline" };
        // A remote person sees the whole action or it does not run (as with MAX_REMOTE_INPUT).
        if (lane.remote && call.cut) {
          this.#emit(lane, { type: "policy", verdict: "blocked", summary: shownPart(`${call.tool}: ${call.details}`, 300), tier: "T2", reason: "too large to show for a remote decision" });
          return call.answer(null);
        }
        if (call.tool === "browser") {
          const browser = browserPermission(call.request.toolCall.rawInput);
          if ((browser.kind !== "site" || browser.confirm) && cuiLocked(lane.sessionId)) return call.answer(null);
          if (browser.kind === "site" && !isLocalFileTarget(browser.url)) {
            if (lockdownBlocks(browser.url, lane.sessionId)) return call.answer(null);
            // Remote approvals already show the entire action and require the pairing's answer, not a site grant.
            if (!lane.remote) {
              const rule = (this.#deps.webReadRule ?? webReadRule)({ url: browser.url, direct: true, reader: false }, lane.sessionId, { project: lane.cwd });
              if (rule.verdict === "block") return call.answer(null);
              if (rule.verdict === "ask" && !await this.#askUser(lane, shownPart(`Open ${browser.url}`, 300), "fetch")) return call.answer(null);
              if (!browser.confirm) return call.answer(ALLOWED_ONCE);
            }
          }
          if (!lane.remote) {
            if (browser.kind === "inspect" && !managedPolicyNow().config?.security?.egress) return call.answer(ALLOWED_ONCE);
            const allowed = await this.#askUser(lane, shownPart(call.details || "Browser operation", 300), "browser");
            return call.answer(allowed ? ALLOWED_ONCE : null);
          }
        }
        if (lane.remote) return call.answer(await lane.client.onRequest("session/request_permission", remoteRequest(call)));
        const search = call.tool === "web_search" ? this.#deps.webSearch?.(lane.sessionId) ?? "ask" : "ask";
        if (search === "block") return call.answer(null);
        if (search === "allow" || (!call.ruled && !changesSettings(call.tool, call.request.toolCall.rawInput, lane.cwd))) return call.answer(ALLOWED_ONCE);
        return call.answer(await lane.client.onRequest("session/request_permission", call.request));
      }
      return {};
    };
    lane.client.onExit = () => {
      if (client !== lane.client || lane.status === "starting") return;
      lane.pending?.resolve(false);
      if (lane.status !== "stopped") this.#setStatus(lane, lane.busy ? "error" : "stopped");
    };
    // P-HOLDER.1: an answer the agent already has must not be given twice when a reattach replays the turn.
    lane.client.onAnswered = (id) => {
      if (!lane.held?.inFlight) return;
      lane.held.inFlight.answered.push(id);
      this.#saveHeld(lane);
    };
  }

  /** P-HOLDER.1: write what a later engine needs to bring this lane back. A record that cannot be written costs
   *  only the comeback (the lane runs on), so it never fails the lane. */
  #saveHeld(lane: Lane): void {
    const pool = this.#holders;
    if (!pool || !lane.held) return;
    try {
      pool.save({
        v: 1, laneId: lane.id, holderId: lane.held.holderId, endpoint: lane.held.endpoint, token: lane.held.token,
        pid: lane.held.pid, childPid: lane.held.childPid, start: lane.held.start, childStart: lane.held.childStart, channel: lane.held.channel, name: lane.name, cwd: lane.cwd, model: lane.model,
        sessionId: lane.sessionId, started: lane.sessionId !== null && lane.client.hasStarted(lane.sessionId), canLoadSession: lane.canLoadSession, turns: lane.turns, transcript: lane.transcript,
        supervised: lane.supervised, autoApprove: lane.autoApprove, remote: lane.remote, hubSessionId: lane.hubSessionId, createdAt: lane.createdAt,
        consumed: lane.client.consumedOffset, lastRequestId: lane.client.lastRequestId, inFlight: lane.held.inFlight, runtime: lane.held.runtime,
        worktree: lane.worktree,
      });
    } catch (e) {
      console.warn(`[fleet] lane ${lane.id}: its holder record was not written (${e instanceof Error ? e.message : String(e)})`);
    }
  }

  /** P-HOLDER.1: the lane is over (stopped, dismissed, or its agent is being replaced): no later engine brings it
   *  back. Settles once the end is confirmed and the record handled. */
  #forgetHeld(lane: Lane, stopped: Promise<boolean> = Promise.resolve(true)): Promise<void> {
    const held = lane.held;
    if (!held) {
      if (!this.#holders) this.channels.forget(lane.id); // ADR-0826 amendment 3: a contained child's channel ends with it
      return stopped.then(() => {});
    }
    lane.held = null;
    const pool = this.#holders;
    // LH-05: the record goes only once the holder confirmed the end. A holder that did not is ended by its pid
    // (the one its handshake reported, LH-07: only while it is still that process, on Windows the same creation
    // time) first. One that may still run and cannot be told apart from a stranger keeps its record, so the next
    // start sees it and never starts the lane over it. A newer holder on the same lane id keeps its own record.
    return stopped.then((ok) => {
      if (!ok && !endHolderProcess(held)) {
        console.warn(`[fleet] lane ${lane.id}: its holder (pid ${held.pid}) did not confirm the end and cannot be identified; its record is kept`);
        return;
      }
      try { pool?.removeIf(lane.id, held.holderId); } catch { /* the record names a holder that is ending anyway */ }
    });
  }

  /** stop() on the lane's client, never throwing: true once the end is confirmed. */
  #stopClient(lane: Lane): Promise<boolean> {
    try { return lane.client.stop(); } catch { return Promise.resolve(true); /* already dead */ }
  }

  /** P-CTRL-REMOTE.1 (ADR-0531): decide one ask of a remote lane. T0/T1 inside the workspace run on their own
   *  (after the off-task check when the pairing asked for it); known destructive and catastrophic actions are
   *  refused with no way to approve them; everything else parks until a verified remote decision, a controller
   *  deny, or the pairing's approval window ends (deny). Resolves true only for an allow. */
  async #remoteAsk(lane: Lane, toolCall: unknown, summary: string, kind: string): Promise<boolean> {
    const policy = lane.remote!;
    const cls = classifyAsk(toolCall, lane.cwd);
    const tc = toolCall && typeof toolCall === "object" ? (toolCall as Record<string, unknown>) : {};
    const input = canonical(tc.rawInput ?? null);
    // An audit line that cannot be written refuses the action (never runs or parks it unrecorded).
    const audit = (ruling: "tier_auto" | "tier_blocked" | "parked" | "off_task", reason = cls.reason): boolean => {
      try { this.#deps.remoteAudit?.(lane.id, { ruling, tier: cls.tier, reason }); return true; } catch { return false; }
    };
    if (cls.action === "block") {
      audit("tier_blocked");
      this.#emit(lane, { type: "policy", verdict: "blocked", summary, tier: cls.tier, reason: cls.reason });
      return false;
    }
    let reason = cls.reason;
    if (cls.action === "auto") {
      const verdict = !policy.offTask ? "on"
        : this.#deps.offTask ? await this.#deps.offTask({ id: lane.id, model: lane.model, assignment: lane.lastPrompt ?? "" }, `${summary}\n${input}`).catch(() => "unknown" as const) : "unknown";
      if (verdict === "on") {
        if (!audit("tier_auto")) return false;
        this.#emit(lane, { type: "policy", verdict: "allowed", summary, tier: cls.tier, reason: cls.reason });
        return true;
      }
      reason = `${cls.reason}; the off-task check answered "${verdict}"`;
      if (!audit("off_task", reason)) return false;
    }
    if (input.length > MAX_REMOTE_INPUT) {
      audit("tier_blocked", `${reason}; too large to show for a remote decision`);
      this.#emit(lane, { type: "policy", verdict: "blocked", summary, tier: cls.tier, reason: "too large to show for a remote decision" });
      return false;
    }
    const now = this.#deps.now();
    const ask: RemoteAsk = { id: randomUUID().replace(/-/g, ""), digest: askDigest(kind, summary, input), kind, title: summary, input, tier: cls.tier, reason, openedAt: now, expiresAt: now + policy.approvalMs };
    if (!audit("parked", reason)) return false;
    return this.#askUser(lane, summary, kind, { ask, timeoutMs: policy.approvalMs });
  }

  #askUser(lane: Lane, summary: string, kind: string, remote?: { ask: RemoteAsk; timeoutMs: number }, managedDeny = false): Promise<boolean> {
    lane.pending?.resolve(false); // never two open asks - the older one dies as a deny
    const gate = Promise.withResolvers<boolean>();
    const resolve = (allow: boolean) => {
      clearTimeout(timer);
      if (lane.pending?.resolve === resolve) lane.pending = null;
      if (lane.status === "needs-approval") this.#setStatus(lane, lane.busy ? "working" : "awaiting-input");
      gate.resolve(allow);
    };
    const timer = setTimeout(() => resolve(false), remote?.timeoutMs ?? APPROVAL_TIMEOUT_MS);
    const id = remote?.ask.id ?? randomUUID();
    lane.pending = { id, summary, kind, resolve, ...(remote ? { ask: remote.ask } : {}), ...(managedDeny ? { managedDeny: true as const } : {}), openedAt: this.#mono() };
    this.#setStatus(lane, "needs-approval");
    this.#emit(lane, { type: "permission", id, summary, kind });
    return gate.promise;
  }

  #setStatus(lane: Lane, status: LaneStatus): void {
    if (lane.status === status) return;
    lane.status = status;
    lane.lastActivityAt = this.#deps.now();
    this.#emit(lane, { type: "status", status });
  }

  /** P-PWA-FOCUS.1: subscribe one observer to one lane. The two writes MUST stay in lockstep - the sink
   *  set is what delivers, obs.sinks is what dispose walks - so they live in exactly one place. */
  #attachObserver(obs: LaneObserver, lane: Lane): void {
    const sink = (e: LaneEvent) => obs.fn(lane.id, e);
    obs.sinks.set(lane.id, sink);
    lane.sinks.add(sink);
  }

  #emit(lane: Lane, e: LaneEvent): void {
    for (const sink of lane.sinks) { try { sink(e); } catch { /* a dead sink never breaks the lane */ } }
  }

  #view(lane: Lane): LaneView {
    const repo = this.#deps.repo?.peek(lane.sessionId, lane.cwd);
    return {
      ...(repo ? { repo } : {}),
      id: lane.id,
      name: lane.name,
      cwd: lane.cwd,
      model: lane.model,
      status: lane.status,
      createdAt: lane.createdAt,
      lastActivityAt: lane.lastActivityAt,
      turns: lane.turns,
      ...(lane.held ? { heldRuntime: lane.held.runtime === null ? "install" as const : lane.held.runtime === this.#holders?.runtime?.key ? "current" as const : "previous" as const } : {}),
      canRetry: lane.lastPrompt !== null,
      respawns: lane.respawns,
      sessionId: lane.sessionId,
      hubSessionId: lane.hubSessionId,
      queued: lane.queue.map((q) => ({ text: q.text.length > 140 ? `${q.text.slice(0, 140)}\u2026` : q.text, images: q.images.length, ...(q.attachments?.length ? { files: q.attachments.length } : {}) })),
      autoApprove: lane.autoApprove,
      sessionAllow: [...lane.sessionAllow],
      promoted: lane.promoted,
      openCalls: lane.openCalls.size,
      ...(lane.lastHealth ? { lastHealth: { ...lane.lastHealth } } : {}),
      ...(lane.lastUsage ? { usage: { ...lane.lastUsage } } : {}),
      ...(lane.pending ? { pendingApproval: openRequest(lane.pending) } : {}),
      // P-PROGRESS.1: live progress while a turn runs or the child is dead; P-WAIT.1: the file one of its
      // writes waits for, while it does.
      ...(lane.busy || lane.client.isDead ? { progress: this.#progress(lane) } : {}),
      ...(lane.waiting ? { waiting: lane.waiting } : {}),
    };
  }
}
