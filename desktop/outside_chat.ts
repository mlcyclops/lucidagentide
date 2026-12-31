// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/outside_chat.ts - the main chat runs in the Rust engine, and this engine has to know which session is open,
// and to have that chat do something: start its agent again after a change of the settings, leave a folder alone that
// is about to move, take a note. The Rust engine keeps one question open for that (CHAT_SYNC in internal_routes.ts):
// it says how the chat stands now, and gets what is wanted of it. It asks again at once when either side changes.

import { randomUUID } from "node:crypto";

/** How long one question stays open. */
export const SYNC_WAIT_MS = 20_000;
/** What may wait for a chat that has not asked yet, and how long one note is (interject_store.ts). */
const WAITING_MAX = 64;
const NOTE_MAX = 4_000;
/** An engine that has not asked for this long is not there. */
const LOST_MS = 2 * SYNC_WAIT_MS;

/** The chat of the Rust engine. `startedAt` is set while a turn runs. */
export interface ChatState { sessionId: string | null; startedAt: number | null; task: string; model: string }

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

const NOTHING_OPEN: ChatState = { sessionId: null, startedAt: null, task: "", model: "" };

/** A state as the Rust engine sends it, or null. */
export function chatStateOf(v: unknown): ChatState | null {
  const { sessionId, startedAt, task, model } = (typeof v === "object" && v !== null ? v : {}) as Record<string, unknown>;
  if ((sessionId !== null && typeof sessionId !== "string") || (startedAt !== null && typeof startedAt !== "number")) return null;
  return typeof task === "string" && typeof model === "string" ? { sessionId, startedAt, task, model } : null;
}

export class OutsideChat {
  private readonly from = randomUUID();
  private now = NOTHING_OPEN;
  private waiting: Waiting[] = [];
  private count = 0;
  private wake: (() => void) | null = null;
  /** When the last question came or was answered. */
  private seenAt = -Infinity;

  /** `opened` runs when another session is open than before. */
  constructor(private readonly opened: () => void = () => {}, private readonly lostMs = LOST_MS) {}

  get state(): ChatState { return this.now; }
  /** Whether a Rust engine has a chat that can do something. */
  private get there(): boolean { return this.wake !== null || Date.now() - this.seenAt < this.lostMs; }

  /** One question: `done` are the wants that were carried out, with how it went. It ends the one before it. */
  async next(state: ChatState, done: readonly { n: number; ok: boolean }[], waitMs = SYNC_WAIT_MS): Promise<Wanted> {
    this.wake?.();
    const before = this.now.sessionId;
    this.now = state;
    for (const { n, ok } of done) this.waiting.find((w) => w.n === n)?.done(ok);
    this.waiting = this.waiting.filter((w) => !done.some((d) => d.n === w.n));
    this.seenAt = Date.now();
    if (state.sessionId !== before) this.opened();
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
    if (!this.there && want.kind !== "note") return true;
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
}
