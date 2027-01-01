// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/outside_chat.ts - the main chat runs in the Rust engine, and this engine has to know which session is open,
// and to have that chat do something: start its agent again after a change of the settings, leave a folder alone that
// is about to move, take a note. The Rust engine keeps one question open for that (CHAT_SYNC in internal_routes.ts):
// it says how the chat stands now, and gets what is wanted of it. It asks again at once when either side changes.

import { randomUUID } from "node:crypto";
import type { SecuritySeverity } from "./audit_export.ts";
import type { LoopDial, RiskTier } from "./exec_policy.ts";
import type { LoopBlock } from "./loop_report.ts";

/** How long one question stays open. */
export const SYNC_WAIT_MS = 20_000;
/** What may wait for a chat that has not asked yet, and how long one note is (interject_store.ts). */
const WAITING_MAX = 64;
const NOTE_MAX = 4_000;
/** An engine that has not asked for this long is not there. */
const LOST_MS = 2 * SYNC_WAIT_MS;

/** What the turn of a running goal goes by. `own`: the message is the goal's, not the user's. `guestDial` is the dial from
 *  the moment on that words from an edit link reach the agent. `id` stays the same over all rounds. */
export interface GoalThere { id: string; own: boolean; unattended: boolean; fullAuto: boolean; dial: LoopDial; guestDial: LoopDial }
/** A call that the rules of a goal kept from running: for its report and, except for a used up budget, the audit. */
export interface GoalBlock { why: LoopBlock["reason"]; tool: string; tier: RiskTier; severity: SecuritySeverity; reason: string; sessionId?: string }

/** The chat of the Rust engine. `startedAt` is set while a turn runs, `fullAuto` when the user chose full auto for the
 *  chat, `guestGoal` names the goal that words from an edit link took full auto away from. */
export interface ChatState { sessionId: string | null; startedAt: number | null; task: string; model: string; fullAuto: boolean; guestGoal: string | null }

export type Want =
  | { kind: "restart" } // a new agent and a new session
  | { kind: "keep" } // a new agent, the same session
  | { kind: "new" } // a new session
  | { kind: "hold" } // no agent at all, until "free"
  | { kind: "free" }
  | { kind: "note"; text: string; guest: boolean };
interface Waiting { n: number; want: Want; done: (ok: boolean) => void }
/** `from` names this process: the numbers begin again with the next one. */
export interface Wanted { from: string; wants: (Want & { n: number })[] }

const NOTHING_OPEN: ChatState = { sessionId: null, startedAt: null, task: "", model: "", fullAuto: false, guestGoal: null };

/** A state as the Rust engine sends it, or null. */
export function chatStateOf(v: unknown): ChatState | null {
  const { sessionId, startedAt, task, model, fullAuto, guestGoal } = (typeof v === "object" && v !== null ? v : {}) as Record<string, unknown>;
  if ((sessionId !== null && typeof sessionId !== "string") || (startedAt !== null && typeof startedAt !== "number")) return null;
  if (typeof task !== "string" || typeof model !== "string" || typeof fullAuto !== "boolean" || (guestGoal !== null && typeof guestGoal !== "string")) return null;
  return { sessionId, startedAt, task, model, fullAuto, guestGoal };
}

/** Where the window asks for the chat, and its token: a turn this engine wants takes the same door. */
export interface Door { url: string; token: string }

/** The events of a turn, a line of JSON each, until the door closes it. */
async function readEvents(body: ReadableStream<Uint8Array>, onEvent: (e: { type: string }) => void): Promise<void> {
  const text = new TextDecoder();
  let rest = "";
  for await (const piece of body) {
    const lines = (rest + text.decode(piece, { stream: true })).split("\n");
    rest = lines.pop() ?? "";
    for (const line of lines) {
      const event = line ? JSON.parse(line) as { type: string } : null;
      if (event && event.type !== "ping") onEvent(event);
    }
  }
}

export class OutsideChat {
  private readonly from = randomUUID();
  private now = NOTHING_OPEN;
  private waiting: Waiting[] = [];
  private count = 0;
  private wake: (() => void) | null = null;
  /** When the last question came or was answered. */
  private seenAt = -Infinity;
  /** Asked for before the first question: an agent may live there since before this engine was started. */
  private missed: Want | null = null;

  /** `changed` runs with each state the Rust engine tells. */
  constructor(private readonly changed: (now: ChatState, before: ChatState) => void = () => {}, private readonly lostMs = LOST_MS, private readonly door?: () => Door) {}

  get state(): ChatState { return this.now; }
  /** Whether a Rust engine has a chat that can do something. */
  private get there(): boolean { return this.wake !== null || Date.now() - this.seenAt < this.lostMs; }

  /** One question: `done` are the wants that were carried out, with how it went. It ends the one before it. */
  async next(state: ChatState, done: readonly { n: number; ok: boolean }[], waitMs = SYNC_WAIT_MS): Promise<Wanted> {
    this.wake?.();
    const before = this.now;
    this.now = state;
    for (const { n, ok } of done) this.waiting.find((w) => w.n === n)?.done(ok);
    this.waiting = this.waiting.filter((w) => !done.some((d) => d.n === w.n));
    this.seenAt = Date.now();
    // One without a session starts its agent only now.
    if (this.missed && state.sessionId) void this.want(this.missed);
    this.missed = null;
    this.changed(state, before);
    if (!this.waiting.length) {
      const { promise, resolve } = Promise.withResolvers<void>();
      this.wake = resolve;
      const timer = setTimeout(resolve, waitMs);
      await promise;
      clearTimeout(timer);
      if (this.wake === resolve) this.wake = null;
      this.seenAt = Date.now();
    }
    return { from: this.from, wants: this.waiting.map(({ n, want }) => ({ n, ...want })) };
  }

  /** Has the chat do `want`; true once it did, or when there is no chat it could concern. Its agent starts only after
   *  this engine prepared it, so one that begins to ask later knows the change already. A note waits for a chat. */
  async want(want: Want): Promise<boolean> {
    if (!this.there && want.kind !== "note") {
      const again = want.kind === "restart" || (want.kind === "keep" && !this.missed);
      if (again && this.seenAt === -Infinity) this.missed = want;
      return true;
    }
    if (this.waiting.length >= WAITING_MAX || (want.kind === "note" && want.text.length > NOTE_MAX)) return false;
    const { promise, resolve } = Promise.withResolvers<boolean>();
    const n = ++this.count;
    this.waiting.push({ n, want, done: resolve });
    this.wake?.();
    const watch = setInterval(() => { if (!this.there && want.kind !== "note") resolve(false); }, 1_000);
    watch.unref?.();
    try { return await promise; } finally {
      clearInterval(watch);
      this.waiting = this.waiting.filter((w) => w.n !== n);
    }
  }

  /** Until the agent there is the one that was asked for, so that no message goes to the one before it. Not for ever. */
  async settled(maxMs = 5_000): Promise<void> {
    const open = (): boolean => this.missed !== null || this.waiting.some((w) => w.want.kind === "restart" || w.want.kind === "keep");
    for (const end = Date.now() + maxMs; open() && Date.now() < end;) await Bun.sleep(20);
  }

  /** Whether a turn runs there now, asked and not remembered. */
  async running(): Promise<boolean> {
    const answer = await this.send("/api/chat/status");
    const { data } = await answer.json() as { data?: { running?: unknown } | null };
    return data?.running === true;
  }

  /** Whether full auto is on there, asked and not remembered. Not known: it is not. */
  async askFullAuto(): Promise<void> {
    this.now = { ...this.now, fullAuto: false };
    const { data } = await (await this.send("/api/modes")).json() as { data?: { ui?: unknown } | null };
    this.now = { ...this.now, fullAuto: data?.ui === "auto" };
  }

  /** What the agent there offers (omp's `configOptions`) and what of it is chosen, as known now: no agent starts for it. */
  async options(): Promise<unknown[]> {
    const { data } = await (await this.send("/api/config")).json() as { data?: unknown };
    return Array.isArray(data) ? data : [];
  }

  /** Runs one turn there, as a message of the window would. Resolves when it is over. */
  async prompt(text: string, requestId: string, onEvent: (e: { type: string }) => void): Promise<void> {
    const answer = await this.send("/api/chat", { text, requestId });
    if (!answer.ok || !answer.body) throw new Error(`the chat did not take the turn (${answer.status})`);
    await readEvents(answer.body, onEvent);
  }

  /** Shows the turn that runs there, from what it said so far to its end. */
  async watch(onEvent: (e: { type: string }) => void): Promise<void> {
    const answer = await this.send("/api/chat/attach", {});
    if (answer.ok && answer.body) await readEvents(answer.body, onEvent);
  }

  /** Stops the turn of that request, or any. */
  async cancel(requestId?: string): Promise<void> { await this.send("/api/chat/cancel", { requestId }); }

  private send(path: string, body?: object): Promise<Response> {
    const door = this.door?.();
    if (!door) throw new Error("there is no way to the chat");
    const headers = { "x-lucid-token": door.token, "content-type": "application/json" };
    return fetch(door.url + path, { headers, ...(body ? { method: "POST", body: JSON.stringify(body) } : {}) });
  }
}
