// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/outside_turn.ts - the main chat runs in the Rust engine, and this engine has something to show in its turn:
// what the agent's tools and extensions told it, and the calls they want decided. The Rust engine asks for that again
// and again while a turn runs (CHAT_EVENTS in internal_routes.ts).

import { randomUUID } from "node:crypto";
import type { WebTarget } from "../harness/omp/web_targets.ts";
import type { WebAnswer } from "./web_read_policy.ts";

/** How long one question waits for the first event. */
export const EVENTS_WAIT_MS = 20_000;

const NOBODY: WebAnswer = { allow: false, reason: "the turn that could answer is over. Go on without it, or ask the user" };

/** A call omp does not ask about itself: web addresses the agent opens without its browser, or a call of a sub-agent. */
export type OutsideCall = { tool: string } & ({ targets: readonly WebTarget[] } | { input: unknown; agent?: string }); // `agent`: the sub-agent that asks
/** The Rust engine decides about one, and answers with CHAT_ANSWER; or its agent gave it up. */
type Decide = ({ type: "decide"; id: string } & OutsideCall) | { type: "decide-gone"; id: string };

/** The arguments of a call are still being written: a sign of life, nothing to show. */
export interface Beat { type: "beat" }

/** What came, and the number the next question names when it has that. */
export interface Batch<T> { n: number; events: T[] }
/** So often one is handed out that no question names. */
const MOST_TRIES = 3;

export class OutsideTurn<E> {
  private session = "";
  private events: (E | Beat | Decide)[] = [];
  /** What the question before got, if it was still there to get it. */
  private sent: Batch<E | Beat | Decide> & { tries: number } = { n: 0, events: [], tries: 0 };
  private readonly asked = new Map<string, (answer: WebAnswer) => void>();
  private wake: (() => void) | null = null;
  private askedAt = -Infinity;

  /** What came since the last question, or the next thing to come; nothing when nothing did in `waitMs`. A new question
   *  ends the one before it. `got`: the batch that arrived last; a later one went to a question nobody waited for any
   *  more, and comes again. */
  async next(session: string, got: number, waitMs = EVENTS_WAIT_MS): Promise<Batch<E | Beat | Decide>> {
    this.wake?.();
    this.wake = null;
    const again = this.sent.n !== got && this.sent.tries < MOST_TRIES ? this.sent.events : [];
    let tries = 1;
    if (session !== this.session) {
      this.events = [];
      for (const id of [...this.asked.keys()]) this.answer(id, NOBODY);
    } else if (again.length) {
      this.events.unshift(...again);
      tries += this.sent.tries;
    }
    this.sent = { n: this.sent.n, events: [], tries: 0 };
    this.session = session;
    if (!this.events.length) {
      const { promise, resolve } = Promise.withResolvers<void>();
      this.wake = resolve;
      const timer = setTimeout(resolve, waitMs);
      await promise;
      clearTimeout(timer);
      if (this.wake !== resolve) return { n: got, events: [] }; // another question took over
      this.wake = null;
    }
    this.askedAt = Date.now();
    if (this.events.length) this.sent = { n: this.sent.n + 1, events: this.events.splice(0), tries };
    return { n: this.sent.n, events: this.sent.events };
  }

  /** The session whose turn is asked about now, or null. */
  get running(): string | null {
    return this.wake || Date.now() - this.askedAt < EVENTS_WAIT_MS ? this.session : null;
  }

  /** False when no turn asks. */
  push(event: E | Beat | Decide): boolean {
    if (this.running === null) return false;
    this.events.push(event);
    this.wake?.();
    return true;
  }

  /** What the Rust engine decides about `call`. No when no turn asks any more, or `signal` gives the call up. */
  async decide(call: OutsideCall, signal?: AbortSignal): Promise<WebAnswer> {
    const id = randomUUID();
    if (signal?.aborted || !this.push({ type: "decide", id, ...call })) return NOBODY;
    const { promise, resolve } = Promise.withResolvers<WebAnswer>();
    this.asked.set(id, resolve);
    const gone = (): void => { this.push({ type: "decide-gone", id }); this.answer(id, NOBODY); };
    signal?.addEventListener("abort", gone, { once: true });
    const watch = setInterval(() => { if (this.running === null) this.answer(id, NOBODY); }, 1000);
    try { return await promise; } finally {
      clearInterval(watch);
      signal?.removeEventListener("abort", gone);
    }
  }

  /** The answer to the call `id`. False when it does not wait (any more). */
  answer(id: string, answer: WebAnswer): boolean {
    const resolve = this.asked.get(id);
    this.asked.delete(id);
    resolve?.(answer);
    return resolve !== undefined;
  }
}
