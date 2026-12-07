// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_notifier.ts - P-ATTN.1 (ADR-0781): the OS notifications for the "Needs you" inbox, in the Electron
// main process. main.ts polls the engine's /api/attention (the token main minted) and hands each reply to tick().
//
//   - Only items NEWER than the last reply seen notify; the first reply is a baseline (a relaunch never replays the
//     inbox), and a new engine epoch means the sequence restarted, so everything in it is new.
//   - attention.ts wantsOsNotification decides: the event allows it (failed and canceled turns do not), the user's
//     settings allow it, and it is not the lane the user is looking at in a focused window.
//   - The settings' sound switch is the notification's own OS sound (`silent` otherwise).
//   - A click restores and focuses the window and sends ATTENTION_OPEN_CHANNEL with the lane id: the renderer opens
//     that lane and acks its item. Shown notifications are held until clicked or closed, or Electron may collect them
//     and the click is lost.

import { Notification } from "electron";
import { attentionText, parseAttentionPrefs, wantsOsNotification, type AttentionEvent } from "./attention.ts";

/** main -> renderer: open this lane (preload onAttentionOpen). */
export const ATTENTION_OPEN_CHANNEL = "lucid:attentionOpen";
/** How often main asks the engine. */
export const ATTENTION_POLL_MS = 2000;

/** The slice of a BrowserWindow the notifier drives. */
export interface AttentionWindow {
  isDestroyed(): boolean;
  isFocused(): boolean;
  isMinimized(): boolean;
  restore(): void;
  show(): void;
  focus(): void;
  webContents: { send(channel: string, ...args: unknown[]): void };
}

interface FeedItem extends AttentionEvent { seq: number }
const KINDS: Readonly<Record<string, true>> = { "needs-input": true, "needs-approval": true, stuck: true, done: true, failed: true };

/** The /api/attention `data` the notifier reads, or null when it is not one. Items with a bad shape are dropped. */
function readFeed(raw: unknown): { items: FeedItem[]; epoch: string; viewing: string | null; prefs: unknown } | null {
  if (!raw || typeof raw !== "object") return null;
  const d = raw as Record<string, unknown>;
  if (!Array.isArray(d.items) || typeof d.epoch !== "string") return null;
  const items: FeedItem[] = [];
  for (const it of d.items) {
    if (!it || typeof it !== "object") continue;
    const i = it as Record<string, unknown>;
    if (typeof i.seq !== "number" || typeof i.lane_id !== "string" || typeof i.lane_name !== "string" || typeof i.kind !== "string" || KINDS[i.kind] !== true || typeof i.at !== "number" || typeof i.notify !== "boolean") continue;
    items.push({ seq: i.seq, lane_id: i.lane_id, lane_name: i.lane_name, kind: i.kind as AttentionEvent["kind"], at: i.at, notify: i.notify });
  }
  return { items, epoch: d.epoch, viewing: typeof d.viewing === "string" ? d.viewing : null, prefs: d.prefs };
}

export interface AttentionNotifier {
  /** Read one /api/attention reply (its `data`); returns the lane ids it raised an OS notification for. */
  tick(feed: unknown): string[];
}

export function createAttentionNotifier(window: () => AttentionWindow | null): AttentionNotifier {
  let epoch: string | null = null;
  let seen = 0;
  const held = new Set<Notification>();
  const open = (laneId: string): void => {
    const w = window();
    if (!w || w.isDestroyed()) return;
    if (w.isMinimized()) w.restore();
    w.show();
    w.focus();
    w.webContents.send(ATTENTION_OPEN_CHANNEL, laneId);
  };
  return {
    tick(raw) {
      const feed = readFeed(raw);
      if (!feed) return [];
      const top = feed.items.reduce((m, i) => Math.max(m, i.seq), 0);
      if (epoch === null) { epoch = feed.epoch; seen = top; return []; } // baseline: nothing from before main looked
      if (feed.epoch !== epoch) { epoch = feed.epoch; seen = 0; } // the engine restarted: its items are all new
      const fresh = feed.items.filter((i) => i.seq > seen).sort((a, b) => a.seq - b.seq);
      seen = Math.max(seen, top);
      if (!fresh.length || !Notification.isSupported()) return [];
      const prefs = parseAttentionPrefs(feed.prefs);
      const w = window();
      const focused = !!w && !w.isDestroyed() && w.isFocused();
      const shown: string[] = [];
      for (const ev of fresh) {
        if (!wantsOsNotification(ev, prefs, { focused, viewingLaneId: feed.viewing })) continue;
        const { title, body } = attentionText(ev);
        const n = new Notification({ title, body, silent: !prefs.sound });
        held.add(n);
        n.on("click", () => { held.delete(n); open(ev.lane_id); });
        n.on("close", () => { held.delete(n); });
        n.show();
        shown.push(ev.lane_id);
      }
      return shown;
    },
  };
}
