// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/rust_lanes.ts - the fleet lanes are in the Rust engine (the group "fleet"): their omp processes, turns and
// cards are there. This engine still shows and counts them (attention, guests of a share, the rules for one shared
// checkout) and still takes the calls their agents make. So this one stands where the FleetLaneManager stands for what
// is left: the Rust engine tells it how the lanes are (FLEET_STATE in internal_routes.ts), and it asks the Rust engine
// for the rest (lucid-engine `fleet::ASK_PATH`).

import type { AnswerResult, ApprovalScope, FleetStatusData, LaneEvent, LaneHealth, LaneView } from "./fleet_lanes.ts";
import type { OwnerLane } from "./session_owner.ts";
import type { CollabTranscriptTurn } from "./collab/frames.ts";
import type { LaneGitScope } from "./git_broker.ts";
import type { WaitView } from "./write_claims.ts";
import type { WebAnswer } from "./web_read_policy.ts";
import type { WebTarget } from "../harness/omp/web_targets.ts";

/** One question of the Rust engine. `waits` leaves no time limit, for an answer a person gives. Rejects when the Rust
 *  engine does not answer it. */
export type LanesAsk = (body: Record<string, unknown>, waits?: { signal?: AbortSignal }) => Promise<unknown>;

export interface LaneSessionRow { id: string; name: string; cwd: string; task: string; running: boolean }

export class RustLanes {
  #lanes: LaneView[] = [];
  #sessions: LaneSessionRow[] = [];
  #told = false;
  readonly #observers = new Set<(laneId: string, e: LaneEvent) => void>();

  constructor(private readonly ask: LanesAsk, private readonly loaded: () => void = () => {}) {}

  /** How the lanes are, and what happened in them since the last call. False: this is no state. */
  take({ lanes, sessions, events }: Record<string, unknown>): boolean {
    if (!Array.isArray(lanes) || !Array.isArray(sessions)) return false;
    this.#lanes = lanes as LaneView[];
    this.#sessions = sessions as LaneSessionRow[];
    for (const [laneId, e] of Array.isArray(events) ? (events as [string, LaneEvent][]) : []) {
      for (const fn of this.#observers) fn(laneId, e);
    }
    if (!this.#told) { this.#told = true; this.loaded(); }
    return true;
  }

  /** The rows as they are now, for a rule that must not decide on an old one. Keeps the last when asking fails. */
  async refresh(): Promise<void> {
    const state = await this.ask({ op: "state" }).catch(() => null);
    if (state && typeof state === "object") this.take(state as Record<string, unknown>);
  }

  laneViews(): LaneView[] { return this.#lanes.map((l) => ({ ...l })); }
  owners(): OwnerLane[] { return this.#lanes.map(({ id, name, sessionId, status }) => ({ id, name, sessionId, status })); }
  sessionsView(): LaneSessionRow[] { return this.#sessions.map((s) => ({ ...s })); }
  promotedLane(): LaneView | null { return this.#lanes.find((l) => l.promoted) ?? null; }
  laneRunning(laneId: string): boolean | null { return this.#sessions.find((s) => s.id === laneId)?.running ?? null; }
  laneSessionId(laneId: string): string | null { return this.#lanes.find((l) => l.id === laneId)?.sessionId ?? null; }

  observe(fn: (laneId: string, e: LaneEvent) => void): () => void {
    this.#observers.add(fn);
    return () => { this.#observers.delete(fn); };
  }

  async status(): Promise<FleetStatusData> { return await this.ask({ op: "status" }) as FleetStatusData; }

  /** The lane's settled turns, and the one that runs. */
  async transcript(laneId: string): Promise<{ turns: CollabTranscriptTurn[]; live: CollabTranscriptTurn | null }> {
    const said = await this.ask({ op: "transcript", laneId }) as { turns: CollabTranscriptTurn[]; live: { text: string; thinking: string | null; tools: CollabTranscriptTurn["tools"] } | null };
    const { live } = said;
    if (!live) return { turns: said.turns, live: null };
    const turn: CollabTranscriptTurn = { role: "assistant", text: live.text, live: true };
    if (live.thinking) turn.thinking = live.thinking;
    if (live.tools?.length) turn.tools = live.tools;
    return { turns: said.turns, live: turn };
  }

  /** The fleet goal, which is the Rust engine's with the lanes (`fleet-goal` switches with `fleet`). */
  async goal(): Promise<unknown> { return await this.ask({ op: "goal" }); }
  async gitScope(laneId: string): Promise<LaneGitScope | null> { return await this.ask({ op: "gitScope", laneId }) as LaneGitScope | null; }
  async healthReport(): Promise<LaneHealth[]> { return await this.ask({ op: "healthReport" }) as LaneHealth[]; }
  async healthTick(): Promise<{ laneId: string; action: "probe" | "recover"; reason: string }[]> {
    return await this.ask({ op: "healthTick" }) as { laneId: string; action: "probe" | "recover"; reason: string }[];
  }

  async answer(laneId: string, askId: string, allow: boolean, scope?: ApprovalScope): Promise<AnswerResult> {
    return await this.ask({ op: "answer", laneId, askId, allow, scope }) as AnswerResult;
  }

  // What nobody waits for says why when it does not reach the lanes.
  #tell(body: Record<string, unknown>): void {
    void this.ask(body).catch((e) => console.warn(`[fleet] the lanes did not hear of "${String(body.op)}":`, e));
  }
  guestPrompt(laneId: string, text: string): void { this.#tell({ op: "guestPrompt", laneId, text }); }
  stop(laneId: string): void { this.#tell({ op: "stop", laneId }); }
  setAutoDefault(on: boolean): void { this.#tell({ op: "autoDefault", on }); }
  setAutoAll(on: boolean): void { this.#tell({ op: "autoAll", on }); }
  noteWriteWait(laneId: string, wait: WaitView | null): void { this.#tell({ op: "writeWait", laneId, wait }); }
  async noteStreaming(sessionId: string): Promise<boolean> {
    return await this.ask({ op: "streaming", sessionId }).catch(() => false) === true;
  }
  async stopOpenCall(laneId: string): Promise<{ ok: boolean; stopped: string[]; reason: string }> {
    return await this.ask({ op: "stopCall", laneId }) as { ok: boolean; stopped: string[]; reason: string };
  }

  /** What the lanes did not decide is not allowed. */
  async #decided(body: Record<string, unknown>, signal?: AbortSignal): Promise<WebAnswer> {
    try {
      return await this.ask(body, { signal }) as WebAnswer;
    } catch {
      return { allow: false, reason: "the engine that runs this agent did not answer. Go on without this call, or tell the user" };
    }
  }
  webRead(laneId: string, tool: string, targets: readonly WebTarget[], signal?: AbortSignal): Promise<WebAnswer> {
    return this.#decided({ op: "webRead", laneId, tool, targets }, signal);
  }
  precheckCall(laneId: string, tool: string, input: unknown): Promise<WebAnswer> {
    return this.#decided({ op: "precheck", laneId, tool, input });
  }
  approveCall(laneId: string, tool: string, input: unknown, signal?: AbortSignal): Promise<WebAnswer> {
    return this.#decided({ op: "approve", laneId, tool, input }, signal);
  }
}
