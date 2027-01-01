// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/chat_events.ts — the LUCID session event union, in a DOM-free module.
//
// `ChatEvent` used to live in bridge.ts, but bridge.ts is a DOM file (it touches window/document/fetch).
// Node-side code that only needs the event SHAPE (the collab frames in desktop/collab, reached by the
// harness demos) was dragging bridge.ts — and thus the DOM — into the root, non-DOM typecheck. Splitting
// the pure type out keeps that program DOM-free while bridge.ts re-exports `ChatEvent` unchanged, so every
// existing importer is untouched. Its only non-primitive members come from DOM-free harness modules.

import type { AgentSpec } from "../../harness/agent/spec.ts"; // P-AGENT.2b: Agent Builder spec type
import type { UserCommand } from "../../harness/commands/spec.ts"; // P-CMD.1: user-authored slash commands
import type { JudgmentReport } from "../../harness/judgment/trace.ts"; // P-JEV.2 (ADR-0377): the judgment trace (DOM-free)
import type { ProcessView } from "../process_view.ts"; // P-PWA-FLEET.1: pure process rows (DOM-free)
import type { SecretRequestView } from "../secret_intake_view.ts"; // P-SECRET-INTAKE.1 (ADR-0476): pure (DOM-free)
import type { TurnSnapshot } from "../turn_recovery.ts";
import type { ProgressView } from "../turn_progress.ts"; // P-PROGRESS.1: pure progress + liveness view
import type { WaitView } from "../write_claims.ts"; // P-WAIT.1: the same-file write wait view
import type { ResultSpill } from "../result_window.ts"; // P-CTX.2b (ADR-0579): pure, types only
export type { TurnStatus, TurnSnapshot } from "../turn_recovery.ts";
export type { ProgressView, Liveness, LivenessState, TurnEstimate, OpenStep } from "../turn_progress.ts";
export type { WaitView } from "../write_claims.ts";

/** P-PWA-FLEET.1: one fleet lane's status as mirrored to phone guests. `cwd` carries only the folder
 *  BASENAME (the frames.ts "no file paths" invariant - a full path never crosses the wire). */
export interface FleetLaneStatus {
  id: string;
  name: string;
  status: string;
  cwd: string;
  turns: number;
  lastActivityAt: number;
  /** `id` names the request in the answer; an older host sends none. */
  pendingApproval?: { id?: string; summary: string; kind: string };
  /** P-STUCK-SHOW.3 (ADR-0521): the lane's open call is marked likely stuck (ADR-0418); fleet_status
   *  displayStatus shows it as `likely-stuck`. Display only. */
  stuck?: true;
}

export type ChatEvent =
  | { type: "turn-snapshot"; snapshot: TurnSnapshot }
  | { type: "connection"; state: "reconnecting" | "failed"; message: string }
  | { type: "token"; text: string }
  | { type: "thinking"; text: string }
  // P-EVAL.4 (ADR-0318): `id` is omp's toolCallId; `name` is only omp's COARSE ACP kind ("other" for
  // every custom and MCP tool), because the ACP tool_call update structurally carries no tool name.
  // P-PROGRESS.1: `input` is the bounded, code-stripped arguments ("the command used", desktop/tool_input.ts)
  // and `intent` the agent's own `i` phrase, so the live step can say what the call is doing and open on it.
  | { type: "tool"; id?: string; name: string; detail: string; code?: { path: string; content?: string; oldText?: string; newText?: string; patch?: string }; input?: string; intent?: string } // P-CHAT.1: inline code/diff preview
  // P-EVAL.4 (ADR-0318): the real tool name (and later its pass/fail) for a call already streamed as
  // `tool`, self-reported from inside omp where the hook API does have it. Display + report metadata.
  // P-PROGRESS.1: `elapsedMs` rides the settling report (ok defined), so the step can show how long it took.
  // P-CTX.2b (ADR-0579): `window` reports stored and shown bytes when omp cut the result for the model.
  | { type: "tool-meta"; id: string; name: string; ok?: boolean; elapsedMs?: number; window?: ResultSpill }
  // P-PROGRESS.1: the worker's progress view, every PROGRESS_TICK_MS while a turn runs (and once on every
  // tool call settle). Goes through onEvent directly, like `slow`: telling the user never counts as activity.
  | { type: "progress"; progress: ProgressView }
  // P-WAIT.1: a write in this turn waits for a file another worker's running turn is editing
  // (write_claims.ts). Emitted when the wait begins or its holder changes; the next real event ends it.
  | { type: "waiting"; wait: WaitView }
  // P-JEV.2 (ADR-0377): one typed judgment (Jev / chat model) the omp child answered during this turn,
  // self-reported by the judgment extension with the question, the answers and which backend answered.
  | { type: "judgment"; report: JudgmentReport }
  | { type: "tool-image"; images: { dataUrl: string; mimeType: string }[]; tool?: string; title?: string } // P-IMG.1 (ADR-0208): a tool result produced image(s) → render inline + download + push-to-preview
  | { type: "preview-snapshot"; image: string; label?: string } // P-PREVIEW-PWA.1 (ADR-0237): a scaled-down capture of the host's Preview panel, broadcast to phone guests only (never fed to the local desktop transcript)
  | { type: "subagent"; id: string; agent: string; title: string; assignments: string[]; names?: string[] } // names = per-task names from the delegation rawInput, each a run's transcript stem (absent when all auto-generated)
  | { type: "block"; tool: string; reason: string; severity: string; findings: string; id?: string; quarantined?: boolean; command?: string; detail?: string }
  | { type: "permission"; id: string; tool: string; detail: string; options: { optionId: string; name: string; kind?: string }[]; url?: string; egress?: boolean; localFile?: boolean; exec?: boolean; program?: string; reason?: string; note?: string; danger?: boolean }
  | { type: "preview-available"; path: string } // P-PREVIEW.2 (ADR-0096): the agent wrote a previewable file
  | { type: "preview-activity"; label: string } // P-PREVIEW.6a (ADR-0153): the agent is reviewing/testing the live preview
  | { type: "design-available"; path: string } // P-FIGMA.2 (ADR-0154): the agent wrote/updated DESIGN.md
  | { type: "agent-builder-open"; spec: AgentSpec } // P-AGENT.8.2 (ADR-0134): open the Agent Builder pre-populated
  | { type: "slash-command-created"; command: UserCommand } // P-CMD.1 (ADR-0146): the agent created a user "/" command
  | { type: "secret-request"; request: SecretRequestView } // P-SECRET-INTAKE.1 (ADR-0476): the agent asks the user for a secret (names only)
  | { type: "usage"; used: number; size: number; cost: number }
  // P-STALL.1 (ADR-0186) / P-STALL.2 (ADR-0263): the provider is silent - the UI shows "still waiting";
  // `pending` names the open tool calls / spawned subagent tasks the turn is waiting on (longest first).
  | { type: "slow"; waitedMs: number; pending?: { label: string; elapsedMs: number }[] }
  // P-GOAL.1/3 (ADR-0046): /goal loop events (kept in parity with desktop/acp_backend.ts).
  | { type: "goal-memory"; path: string }
  | { type: "goal-iter"; n: number; max: number }
  | { type: "goal-check"; n: number; done: boolean; reason: string }
  | { type: "goal-done"; iters: number; reason: string }
  | { type: "goal-stop"; reason: string }
  // P-GOAL.9 (ADR-0054): the loop's last task - an After-Action Report (metrics + portable graphs).
  | { type: "goal-report"; path: string; summary: string; markdown: string }
  // P-NORESP.1: the model returned NOTHING (no token, thinking, or tool) without erroring — a silent
  // failure, typically an overloaded/oversubscribed gov model. `model` is the id that produced nothing.
  // P-ACCT.2 (ADR-0831): `usageLimit` - the engine classified the FULL error as a provider usage limit.
  | { type: "no-response"; model: string; stopReason?: string; reason?: string; usageLimit?: boolean }
  | { type: "error"; message: string } // P-GATE.2 (ADR-0853): the session did not start; the message says why and how to repair it
  // `returned`: the engine took nothing of the message just sent, so it goes back into the message box
  | { type: "note"; text: string; returned?: boolean } // what the engine has to say about this turn's session: a new agent process, a lost conversation, a model it could not set again
  | { type: "done"; text?: string; model?: string; usageLimit?: boolean } // text = the authoritative full assistant reply (reconciles lossy streaming); model/usageLimit = P-ACCT.2 (ADR-0831), the model the turn ran on and whether it died of a usage limit after output
  // P-PWA-FLEET.1: fleet + process mirroring for phone guests. Broadcast-only: these are tapped straight
  // into the collab share by the engine's fleet-status broadcaster, never emitted into the local chat
  // stream, so the desktop renderer never receives them.
  | { type: "fleet-status"; lanes: FleetLaneStatus[] }
  | { type: "process-list"; processes: ProcessView[] }
  // P-PWA-FOCUS.1: a fleet lane's turn failed. Broadcast-only, like the two above. Deliberately NOT the
  // `block` variant: `block` means the SECURITY GATE refused something, and a phone showing a lane crash in
  // the gate's clothing would teach the user to misread the one signal that must never be ambiguous. A lane
  // error is an ordinary failure, so it gets its own name and its own (red, but distinct) chip.
  | { type: "lane-error"; message: string }
  // P-HEALTH.1: the harness acted on this session BY ITSELF - it probed a silent turn with the canned
  // status ask, or canceled and resumed a wedged one in place. Surfaced so a self-heal is visible work
  // rather than an unexplained gap, and so the token meter can count what the harness spent.
  | { type: "permission-resolved"; id: string } // only beside the Rust app (LUCID_COMPANION): answered, in whichever window
  | { type: "health"; action: "probe" | "recover"; reason: string; /** P-HEALTH.3: the run did not continue on its own, so the user has to act. Only then does the chat keep a note. */ needsUser?: boolean };
