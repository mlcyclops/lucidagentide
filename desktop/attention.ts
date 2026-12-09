// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention.ts - P-ATTN.1 (ADR-0781): when a fleet lane starts needing the user. SHARED CONTRACT: the engine
// inbox (attention_center.ts), the desktop notifier (attention_notifier.ts), the header bell (renderer/attention_bell.ts)
// and the later remote PWA web push all read the event shape, the rules and the listener hook from here.
//
// PURE and DOM-free. The state names are fleet_status.ts's (LANE_ATTENTION, displayStatus, newlyStuck); this file only
// maps an ENTRY into one of them to an event. The rules (after Orca's agent status notifications):
//   - entering needs-approval notifies "needs-approval";
//   - becoming likely stuck notifies "stuck" (newlyStuck: a lane that recovers and stalls again counts again);
//   - entering awaiting-input notifies "needs-input" (a lane that came up, or came back, and waits for a prompt);
//   - a running turn that settles as done notifies "done", also when a whole turn ran between two looks (turns grew);
//   - a FAILED turn (error) or a CANCELED one (in this fleet a cancel lands a running lane in awaiting-input) raises
//     no OS notification: the event carries notify:false, so it is only an unread mark in the bell;
//   - an answered approval going back to awaiting-input, and a user's Stop, raise nothing;
//   - a lane that stays in a state never repeats.

import type { UiPrefKey } from "./renderer/ui_pref_keys.ts";
import { displayStatus, LANE_ATTENTION, newlyStuck } from "./collab/fleet_status.ts";

export type AttentionKind = "needs-input" | "needs-approval" | "stuck" | "done" | "failed";
/** The kinds the user can switch OS notifications for ("failed" never notifies, so it has no switch). */
export type NotifyKind = Exclude<AttentionKind, "failed">;
export const NOTIFY_KINDS: readonly NotifyKind[] = ["needs-approval", "needs-input", "stuck", "done"];

/** One lane entering a state the user should hear about. `notify` false: an unread mark only, never an OS notification. */
export interface AttentionEvent {
  lane_id: string;
  lane_name: string;
  kind: AttentionKind;
  /** Epoch ms of the look that saw the entry. */
  at: number;
  notify: boolean;
}

/** What a look at one lane needs: a LaneView fits. `turns` counts finished turns; `createdAt` dates the lane. */
export interface AttentionLane {
  id: string;
  name: string;
  status: string;
  turns?: number;
  createdAt?: number;
  progress?: { liveness?: { state?: string } } | null;
  stuck?: boolean;
}

/** What the previous look saw: each lane's DISPLAY status and finished turns, and the likely-stuck set. */
export interface AttentionSnapshot {
  lanes: ReadonlyMap<string, { status: string; turns: number }>;
  stuck: ReadonlySet<string>;
}
export const EMPTY_ATTENTION: AttentionSnapshot = { lanes: new Map(), stuck: new Set() };

/** The kind a human-blocking state (LANE_ATTENTION) raises when a lane enters it; likely-stuck comes from newlyStuck. */
const ENTRY_KIND: Readonly<Record<string, AttentionKind>> = { "needs-approval": "needs-approval", "awaiting-input": "needs-input" };
/** States a lane COMES UP from (spawn, recovery, respawn, reattach): only from one of these is awaiting-input news. From
 *  any other state a lane reaches awaiting-input through a canceled turn (fleet_lanes.ts #runTurn), seen or not. */
const CAME_UP: Readonly<Record<string, true>> = { starting: true, error: true, stopped: true };

/**
 * The events between two looks at the fleet, and the snapshot to keep for the next look. A lane missing from `prev`
 * is new and is read as coming from `starting`, except one created before `opts.baselineBefore` (a lane an engine
 * restart reattached): that one is only recorded, so a restart does not announce every lane again.
 */
export function attentionTransitions(prev: AttentionSnapshot, lanes: readonly AttentionLane[], at: number, opts: { baselineBefore?: number } = {}): { events: AttentionEvent[]; next: AttentionSnapshot } {
  const { now: stuckNow, fresh } = newlyStuck(prev.stuck, lanes);
  const freshStuck = new Set(fresh.map((l) => l.id));
  const next = new Map<string, { status: string; turns: number }>();
  const events: AttentionEvent[] = [];
  for (const lane of lanes) {
    const status = displayStatus(lane);
    const turns = lane.turns ?? 0;
    next.set(lane.id, { status, turns });
    const before = prev.lanes.get(lane.id);
    if (!before && opts.baselineBefore !== undefined && (lane.createdAt ?? at) < opts.baselineBefore) continue;
    const was = before?.status ?? "starting";
    const kind = entryKind(was, status, turns > (before?.turns ?? 0), freshStuck.has(lane.id));
    if (!kind) continue;
    // a failure and a canceled turn are unread marks only
    const notify = kind === "failed" ? false : kind !== "needs-input" || CAME_UP[was] === true;
    events.push({ lane_id: lane.id, lane_name: lane.name, kind, at, notify });
  }
  // stuckNow also holds a baseline lane's stall, so the next look does not announce it
  return { events, next: { lanes: next, stuck: stuckNow } };
}

function entryKind(was: string, now: string, turnFinished: boolean, freshStuck: boolean): AttentionKind | null {
  if (freshStuck) return "stuck";
  if (now === was) return now === "done" && turnFinished ? "done" : null;
  if (LANE_ATTENTION[now] === true) {
    if (now === "awaiting-input" && was === "needs-approval") return null; // the user just answered
    return ENTRY_KIND[now] ?? null; // likely-stuck has no entry here: newlyStuck raises it, once per stall
  }
  if (now === "done") return "done";
  if (now === "error") return "failed";
  return null;
}

// ── the engine-side listener hook ──────────────────────────────────────────────────────────────────────────

type AttentionListener = (event: AttentionEvent) => void;
const listeners = new Set<AttentionListener>();

/** Hear every attention event the engine raises (the remote PWA's web push attaches here). Returns the disposer. A
 *  throwing listener never stops the others or the inbox. */
export function onAttention(fn: AttentionListener): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

/** Hand events to every listener (attention_center.ts calls this once per look). */
export function publishAttention(events: readonly AttentionEvent[]): void {
  for (const ev of events) for (const fn of [...listeners]) { try { fn(ev); } catch { /* a broken listener is its own problem */ } }
}

// ── the user's notification settings ───────────────────────────────────────────────────────────────────────

/** Kept in the engine settings as a renderer preference (ui_pref_keys.ts), so the desktop notifier can read it too. */
export const ATTENTION_PREFS_KEY = "lucid.attention.v1" satisfies UiPrefKey;

export interface AttentionPrefs {
  /** OS notifications at all. The bell lists open items either way. */
  enabled: boolean;
  /** The OS notification sound. */
  sound: boolean;
  /** P-PWAPUSH.1 (ADR-0793): Web Push to the phones paired through LUCID Remote (phone_push.ts). A phone only
   *  gets one after it asked (Notify me), so this is on by default; `enabled` and `kinds` still apply. */
  phone: boolean;
  kinds: Record<NotifyKind, boolean>;
}
export const DEFAULT_ATTENTION_PREFS: AttentionPrefs = {
  enabled: true,
  sound: false,
  phone: true,
  kinds: { "needs-approval": true, "needs-input": true, stuck: true, done: true },
};

/** The stored JSON (or the object /api/attention carries), read leniently: any missing or malformed field keeps its
 *  default. */
export function parseAttentionPrefs(raw: unknown): AttentionPrefs {
  const d = DEFAULT_ATTENTION_PREFS;
  let o: unknown = raw;
  if (typeof raw === "string") { try { o = JSON.parse(raw); } catch { o = null; } }
  if (!o || typeof o !== "object" || Array.isArray(o)) return { ...d, kinds: { ...d.kinds } };
  const rec = o as Record<string, unknown>;
  const bool = (v: unknown, dflt: boolean): boolean => (typeof v === "boolean" ? v : dflt);
  const k = rec.kinds && typeof rec.kinds === "object" && !Array.isArray(rec.kinds) ? (rec.kinds as Record<string, unknown>) : {};
  const kinds = { ...d.kinds };
  for (const kind of NOTIFY_KINDS) kinds[kind] = bool(k[kind], d.kinds[kind]);
  return { enabled: bool(rec.enabled, d.enabled), sound: bool(rec.sound, d.sound), phone: bool(rec.phone, d.phone), kinds };
}

export const serializeAttentionPrefs = (p: AttentionPrefs): string => JSON.stringify({ enabled: p.enabled, sound: p.sound, phone: p.phone, kinds: p.kinds });

/** Whether an event becomes an OS notification: the event allows it, the user's settings allow it, and it is not about
 *  the lane the user is looking at in a focused window. */
export function wantsOsNotification(ev: AttentionEvent, prefs: AttentionPrefs, ctx: { focused: boolean; viewingLaneId: string | null }): boolean {
  if (!ev.notify || ev.kind === "failed" || !prefs.enabled || !prefs.kinds[ev.kind]) return false;
  return !(ctx.focused && ctx.viewingLaneId === ev.lane_id);
}

/** P-PWAPUSH.1 (ADR-0793): whether an event becomes a phone push. The same event and per-kind rules as the OS
 *  notification, behind the master switch AND the Phone push switch. The engine cannot see which lane a desktop
 *  window shows, so there is no viewed-lane exception here. */
export function wantsPhonePush(ev: AttentionEvent, prefs: AttentionPrefs): boolean {
  return ev.notify && ev.kind !== "failed" && prefs.enabled && prefs.phone && prefs.kinds[ev.kind];
}

// ── wording, shared by the OS notification and the bell ───────────────────────────────────────────────────

export const ATTENTION_KIND_LABEL: Readonly<Record<AttentionKind, string>> = {
  "needs-approval": "Needs approval",
  "needs-input": "Waiting on you",
  stuck: "Likely stuck",
  done: "Finished",
  failed: "Failed",
};

/** The OS notification's title and body for an event. */
export function attentionText(ev: AttentionEvent): { title: string; body: string } {
  // "An agent": the engine hid the name (ADR-0804 notificationAgentName), so the title names no one.
  const who = ev.lane_name === "An agent" ? "An agent" : `Agent "${ev.lane_name}"`;
  switch (ev.kind) {
    case "needs-approval": return { title: `${who} needs your approval`, body: "Open it to allow or deny the request." };
    case "needs-input": return { title: `${who} is waiting on you`, body: "Open it to send the next prompt." };
    case "stuck": return { title: `${who} is likely stuck`, body: "A running tool call shows no activity. Open it to stop the turn or restart the agent." };
    case "done": return { title: `${who} finished its turn`, body: "Open it to review the result." };
    case "failed": return { title: `${who} stopped with an error`, body: "Open it to see what went wrong." };
  }
}

/** "now", "5m", "2h", "3d": how long ago an item was raised. */
export function attentionAge(at: number, now: number): string {
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 45) return "now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.round(m / 60);
  return h < 24 ? `${h}h` : `${Math.round(h / 24)}d`;
}
