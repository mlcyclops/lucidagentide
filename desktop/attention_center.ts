// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_center.ts - P-ATTN.1 (ADR-0781): the engine's "Needs you" inbox. dev.ts starts ONE center over the
// lane manager's synchronous views (FleetLaneManager.laneViews); every look runs attention.ts's rules, keeps the open
// items in memory and hands each event to the onAttention listeners. /api/attention (attention_routes.ts) reads it.
//
// One open item per lane: a newer event about a lane replaces its older one (the bell says what the lane needs NOW).
// Bounded: at most ATTENTION_MAX_ITEMS, oldest dropped first. A lane that leaves the fleet takes its item with it. Items
// end when the user acks them (the bell, an OS notification's click, or looking at the lane in a focused window).
// Memory only: an engine restart starts empty, and lanes it reattaches are a baseline, not news.

import { attentionTransitions, EMPTY_ATTENTION, publishAttention, type AttentionEvent, type AttentionLane, type AttentionSnapshot } from "./attention.ts";

export const ATTENTION_MAX_ITEMS = 50;
/** How often the engine looks at the fleet. */
export const ATTENTION_TICK_MS = 1500;

/** An open item: the event plus a per-engine sequence number (the notifier's "seen up to" mark). */
export interface AttentionItem extends AttentionEvent { seq: number }

export interface AttentionView {
  /** Newest first. */
  items: AttentionItem[];
  unread: number;
  /** Identifies this engine run: a notifier that sees it change knows the sequence restarted. */
  epoch: string;
}

export class AttentionCenter {
  readonly #now: () => number;
  readonly #max: number;
  readonly #startedAt: number;
  readonly #epoch: string;
  #snap: AttentionSnapshot = EMPTY_ATTENTION;
  #items: AttentionItem[] = []; // newest first
  #seq = 0;

  constructor(opts: { now?: () => number; max?: number } = {}) {
    this.#now = opts.now ?? Date.now;
    this.#max = opts.max ?? ATTENTION_MAX_ITEMS;
    this.#startedAt = this.#now();
    this.#epoch = `${this.#startedAt.toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
  }

  /** One look at the fleet: the events it raised (already in the inbox and published). */
  observe(lanes: readonly AttentionLane[]): AttentionEvent[] {
    const { events, next } = attentionTransitions(this.#snap, lanes, this.#now(), { baselineBefore: this.#startedAt });
    this.#snap = next;
    const present = new Set(lanes.map((l) => l.id));
    this.#items = this.#items.filter((i) => present.has(i.lane_id));
    for (const ev of events) {
      this.#items = this.#items.filter((i) => i.lane_id !== ev.lane_id);
      this.#items.unshift({ ...ev, seq: ++this.#seq });
    }
    if (this.#items.length > this.#max) this.#items.length = this.#max;
    publishAttention(events);
    return events;
  }

  /** End the open item of one lane, or every item when `laneId` is absent. Returns how many ended. */
  ack(laneId?: string): number {
    const before = this.#items.length;
    this.#items = laneId === undefined ? [] : this.#items.filter((i) => i.lane_id !== laneId);
    return before - this.#items.length;
  }

  view(): AttentionView {
    return { items: this.#items.map((i) => ({ ...i })), unread: this.#items.length, epoch: this.#epoch };
  }

  /** Look every `everyMs` (unref'd: the inbox never keeps the engine alive). Returns the stop. A throwing source
   *  skips that look only. */
  start(lanes: () => readonly AttentionLane[], everyMs = ATTENTION_TICK_MS): () => void {
    const timer = setInterval(() => { try { this.observe(lanes()); } catch { /* the next look tries again */ } }, everyMs);
    timer.unref?.();
    return () => clearInterval(timer);
  }
}
