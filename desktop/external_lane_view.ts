// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/external_lane_view.ts - P-XCLI.1 (ADR-0791): what GET /api/xagents reports about one outside-agent lane.
// Types only, shared by the engine (external_lanes.ts) and the renderer (renderer/outside_agents.ts), so the renderer
// never pulls the engine's process and git modules into its build.

import type { ExternalAgentCaps, ExternalAgentId } from "./external_agents.ts";

export type XLaneStatus = "starting" | "ready" | "working" | "needs-approval" | "error" | "stopped";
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
