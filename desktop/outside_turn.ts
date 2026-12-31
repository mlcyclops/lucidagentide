// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/outside_turn.ts - the main chat runs in the Rust engine, and this engine has something to show in its turn:
// what the agent's tools and extensions told it. The Rust engine asks for that again and again while a turn runs
// (CHAT_EVENTS in internal_routes.ts).

/** How long one question waits for the first event. */
export const EVENTS_WAIT_MS = 20_000;

/** The arguments of a call are still being written: a sign of life, nothing to show. */
export interface Beat { type: "beat" }

export class OutsideTurn<E> {
  private session = "";
  private events: (E | Beat)[] = [];
  private wake: (() => void) | null = null;
  private askedAt = -Infinity;

  /** What came since the last question, or the next thing to come; [] when nothing did in `waitMs`. A new question ends
   *  the one before it. */
  async next(session: string, waitMs = EVENTS_WAIT_MS): Promise<(E | Beat)[]> {
    this.wake?.();
    if (session !== this.session) this.events = [];
    this.session = session;
    if (!this.events.length) {
      const { promise, resolve } = Promise.withResolvers<void>();
      this.wake = resolve;
      const timer = setTimeout(resolve, waitMs);
      await promise;
      clearTimeout(timer);
      if (this.wake !== resolve) return []; // another question took over
      this.wake = null;
    }
    this.askedAt = Date.now();
    return this.events.splice(0);
  }

  /** The session whose turn is asked about now, or null. */
  get running(): string | null {
    return this.wake || Date.now() - this.askedAt < EVENTS_WAIT_MS ? this.session : null;
  }

  /** False when no turn asks. */
  push(event: E | Beat): boolean {
    if (this.running === null) return false;
    this.events.push(event);
    this.wake?.();
    return true;
  }
}
