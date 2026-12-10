// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_center.ts - P-ATTN.1 (ADR-0781): the engine's "Needs you" inbox. dev.ts starts ONE center over the
// lane manager's synchronous views (FleetLaneManager.laneViews); every look runs attention.ts's rules, keeps the open
// items in memory and hands each event to the onAttention listeners. /api/attention (attention_routes.ts) reads it.
//
// One open item per lane: a newer event about a lane replaces its older one (the bell says what the lane needs NOW).
// Bounded: at most ATTENTION_MAX_ITEMS, oldest dropped first. A lane that leaves the fleet takes its item with it. Items
// end when the user acks them (the bell, an OS notification's click, or looking at the lane in a focused window).
// Lanes an engine restart reattaches are a baseline, not news.
//
// P-PERSIST.1 (ADR-0796): with a `file` (dev.ts: ATTENTION_FILE under the data root) the open items, the sequence and
// the epoch are saved on every change (an ack included), atomically, and read back on start, so the bell still shows
// what needed the user before a restart. Keeping the epoch and the sequence means a notifier that outlived the engine
// does not notify the restored items again. Restored items wait for the fleet to come back (fleetLoaded): only then
// are the items of lanes that did not come back dropped. A missing, unreadable or malformed file starts empty. The
// file holds lane ids and names, kinds and times only.

import { mkdirSync, readFileSync } from "node:fs";
import { dirname } from "node:path";
import { attentionTransitions, EMPTY_ATTENTION, publishAttention, type AttentionEvent, type AttentionKind, type AttentionLane, type AttentionSnapshot } from "./attention.ts";
import { writeAtomic } from "./atomic_file.ts";

export const ATTENTION_MAX_ITEMS = 50;
/** The saved inbox's name under the engine data root. */
export const ATTENTION_FILE = "attention-inbox.json";
const FILE_VERSION = 1;
/** A file larger than this is not read (the bounded inbox is a few KB). */
const MAX_FILE_BYTES = 256 * 1024;
const NAME_MAX = 200;
const KINDS: Readonly<Record<AttentionKind, true>> = { "needs-input": true, "needs-approval": true, stuck: true, done: true, failed: true };
/** How often the engine looks at the fleet. */
export const ATTENTION_TICK_MS = 1500;

/** An open item: the event plus a per-engine sequence number (the notifier's "seen up to" mark). */
export interface AttentionItem extends AttentionEvent { seq: number }

export interface AttentionView {
  /** Newest first. */
  items: AttentionItem[];
  unread: number;
  /** Identifies this inbox's sequence: a notifier that sees it change knows the sequence restarted. A saved inbox keeps
   *  it across engine restarts (its sequence continues). */
  epoch: string;
}

/** A saved inbox as read back: newest first, bounded, at most one item per lane. */
export interface SavedInbox { epoch: string; seq: number; items: AttentionItem[] }

/** PURE: a saved inbox's JSON text, read leniently. Null (start empty) for anything that is not a version-1 inbox; a
 *  malformed item alone is skipped. Never throws. */
export function parseAttentionInbox(text: string, max = ATTENTION_MAX_ITEMS): SavedInbox | null {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return null; }
  if (!raw || typeof raw !== "object" || !("v" in raw) || raw.v !== FILE_VERSION || !("epoch" in raw) || !("items" in raw)) return null;
  const { epoch, items: list } = raw;
  if (typeof epoch !== "string" || !/^[0-9a-z-]{1,40}$/.test(epoch) || !Array.isArray(list)) return null;
  const valid: AttentionItem[] = [];
  for (const x of list) {
    if (!x || typeof x !== "object") continue;
    const i = x as Record<string, unknown>;
    if (typeof i.lane_id !== "string" || !i.lane_id || i.lane_id.length > NAME_MAX) continue;
    if (typeof i.lane_name !== "string" || typeof i.kind !== "string" || !Object.hasOwn(KINDS, i.kind)) continue;
    if (typeof i.at !== "number" || !Number.isFinite(i.at) || typeof i.notify !== "boolean") continue;
    if (typeof i.seq !== "number" || !Number.isSafeInteger(i.seq) || i.seq < 1) continue;
    valid.push({ lane_id: i.lane_id, lane_name: i.lane_name.slice(0, NAME_MAX), kind: i.kind as AttentionKind, at: i.at, notify: i.notify, seq: i.seq });
  }
  valid.sort((a, b) => b.seq - a.seq);
  const lanes = new Set<string>();
  const items: AttentionItem[] = [];
  for (const i of valid) {
    if (items.length >= max) break;
    if (lanes.has(i.lane_id)) continue; // one item per lane: its newest
    lanes.add(i.lane_id);
    items.push(i);
  }
  const top = items[0]?.seq ?? 0;
  const stored = "seq" in raw ? raw.seq : undefined;
  const seq = typeof stored === "number" && Number.isSafeInteger(stored) && stored > top ? stored : top;
  return { epoch, seq, items };
}

/** Read the saved inbox at `file`: null when it is missing, too large or unreadable. Never throws. */
export function loadAttentionInbox(file: string, max = ATTENTION_MAX_ITEMS): SavedInbox | null {
  try {
    const buf = readFileSync(file);
    return buf.length > MAX_FILE_BYTES ? null : parseAttentionInbox(buf.toString("utf8"), max);
  } catch {
    return null;
  }
}

export class AttentionCenter {
  readonly #now: () => number;
  readonly #max: number;
  readonly #startedAt: number;
  readonly #epoch: string;
  readonly #file: string | null;
  #snap: AttentionSnapshot = EMPTY_ATTENTION;
  #items: AttentionItem[] = []; // newest first
  #seq = 0;
  /** Restored items wait for the fleet to come back before a missing lane drops them. */
  #awaitingFleet = false;

  constructor(opts: { now?: () => number; max?: number; file?: string } = {}) {
    this.#now = opts.now ?? Date.now;
    this.#max = opts.max ?? ATTENTION_MAX_ITEMS;
    this.#startedAt = this.#now();
    this.#file = opts.file ?? null;
    const saved = this.#file ? loadAttentionInbox(this.#file, this.#max) : null;
    this.#epoch = saved?.epoch ?? `${this.#startedAt.toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    if (saved) {
      this.#items = saved.items;
      this.#seq = saved.seq;
      this.#awaitingFleet = saved.items.length > 0;
    }
  }

  /** One look at the fleet: the events it raised (already in the inbox and published). */
  observe(lanes: readonly AttentionLane[]): AttentionEvent[] {
    const { events, next } = attentionTransitions(this.#snap, lanes, this.#now(), { baselineBefore: this.#startedAt });
    this.#snap = next;
    const before = this.#items;
    if (!this.#awaitingFleet) this.#dropMissing(lanes);
    for (const ev of events) {
      this.#items = this.#items.filter((i) => i.lane_id !== ev.lane_id);
      this.#items.unshift({ ...ev, seq: ++this.#seq });
    }
    if (this.#items.length > this.#max) this.#items.length = this.#max;
    if (this.#items !== before) this.#save();
    publishAttention(events);
    return events;
  }

  /** The engine finished bringing back the lanes of its previous run: restored items of lanes that did not come back
   *  are dropped now, and from here on a lane that leaves takes its item along. */
  fleetLoaded(lanes: readonly { id: string }[]): void {
    this.#awaitingFleet = false;
    const before = this.#items;
    this.#dropMissing(lanes);
    if (this.#items !== before) this.#save();
  }

  /** End the open item of one lane, or every item when `laneId` is absent. Returns how many ended. */
  ack(laneId?: string): number {
    const before = this.#items.length;
    this.#items = laneId === undefined ? [] : this.#items.filter((i) => i.lane_id !== laneId);
    const ended = before - this.#items.length;
    if (ended) this.#save();
    return ended;
  }

  /** Replace the list only when a lane is missing, so an unchanged look writes nothing. */
  #dropMissing(lanes: readonly { id: string }[]): void {
    const present = new Set(lanes.map((l) => l.id));
    if (this.#items.some((i) => !present.has(i.lane_id))) this.#items = this.#items.filter((i) => present.has(i.lane_id));
  }

  #save(): void {
    if (!this.#file) return;
    try {
      mkdirSync(dirname(this.#file), { recursive: true });
      writeAtomic(this.#file, `${JSON.stringify({ v: FILE_VERSION, epoch: this.#epoch, seq: this.#seq, items: this.#items })}\n`);
    } catch { /* the inbox keeps working in memory; the next change writes again */ }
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
