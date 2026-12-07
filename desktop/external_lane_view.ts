// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/external_lane_view.ts - P-XCLI.1 (ADR-0791): what GET /api/xagents reports about one outside-agent lane.
// Shared by the engine (external_lanes.ts) and the renderer (renderer/outside_agents.ts, renderer/terminal_panel.ts):
// types and one label only, so the renderer never pulls the engine's process and git modules into its build.

import type { ExternalAgentCaps, ExternalAgentId } from "./external_agents.ts";

/** The words on every outside-agent card and on the tab of a terminal running one (ADR-0791, ADR-0801). The demos
 *  and the ADRs quote it. */
export const OUTSIDE_LABEL = "Outside the Lucid gate";

/** `terminal`: the agent's CLI runs in a Terminal panel tab (P-TERM.2, ADR-0801); `ended`: that program ended, and
 *  the worktree waits for Stop. */
export type XLaneStatus = "starting" | "ready" | "working" | "needs-approval" | "error" | "stopped" | "terminal" | "ended";
export type XStepStatus = "open" | "done" | "failed" | "refused";

export interface XStep { id: string; title: string; status: XStepStatus }
export interface XPlanEntry { content: string; status: string }
export interface XTurn { prompt: string; text: string; thinking: string; steps: XStep[]; plan: XPlanEntry[]; stopReason?: string; error?: string }
export interface XAskOption { optionId: string; name: string; kind: string }
export interface XAsk { id: number; title: string; options: XAskOption[] }

export interface XLaneView {
  id: string;
  agentId: ExternalAgentId;
  label: string;
  /** Always true: the card labels this lane "Outside the Lucid gate". */
  outsideGate: true;
  status: XLaneStatus;
  /** How LUCID talks to it: over ACP (the card's chat), or not at all because its CLI runs in a terminal tab. */
  mode: "acp" | "terminal";
  /** The terminal tab its CLI runs in; empty when none. */
  terminalId: string;
  /** The agent's cwd (the picked folder's place inside the worktree). */
  cwd: string;
  worktree: string;
  branch: string;
  caps: ExternalAgentCaps;
  turns: XTurn[];
  /** The approval ask waiting for the user, oldest first; null when none. */
  ask: XAsk | null;
  error: string;
  /** The process is gone and the worktree is closed: the card offers Dismiss. */
  closed: boolean;
  /** What closing did with the work (the branch it is on, or why the worktree stayed). */
  note: string;
}
