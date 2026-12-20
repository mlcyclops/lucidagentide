// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention_notifier.test.ts - P-ATTN.1 (ADR-0781): the Electron main's "Needs you" notifier, with Electron's
// Notification mocked at the module boundary (mock.module("electron")). Pinned: the first reply is a baseline, only newer
// items notify, settings and the viewed lane in a focused window are honored, the sound switch maps to `silent`, a new
// engine epoch counts as new, and a click restores and focuses the window and asks the renderer to open that lane.

import { beforeEach, describe, expect, it, mock } from "bun:test";

interface Shown { opts: { title: string; body: string; silent: boolean }; handlers: Map<string, () => void>; shown: boolean }
const shown: Shown[] = [];
let supported = true;
class FakeNotification {
  static isSupported(): boolean { return supported; }
  readonly rec: Shown;
  constructor(opts: Shown["opts"]) { this.rec = { opts, handlers: new Map(), shown: false }; shown.push(this.rec); }
  on(ev: string, fn: () => void): this { this.rec.handlers.set(ev, fn); return this; }
  show(): void { this.rec.shown = true; }
}
mock.module("electron", () => ({ Notification: FakeNotification }));
// Dynamic on purpose: the notifier must load AFTER the electron mock is registered (a static import is hoisted above it).
const { ATTENTION_OPEN_CHANNEL, createAttentionNotifier } = await import("./attention_notifier.ts");

function fakeWindow(focused = false) {
  const calls: string[] = [];
  const sent: unknown[][] = [];
  const w = {
    focused, minimized: true,
    isDestroyed: () => false,
    isFocused: () => w.focused,
    isMinimized: () => w.minimized,
    restore: () => { calls.push("restore"); w.minimized = false; },
    show: () => { calls.push("show"); },
    focus: () => { calls.push("focus"); },
    webContents: { send: (...a: unknown[]) => { sent.push(a); } },
  };
  return { w, calls, sent };
}

interface FeedRow { seq: number; lane_id: string; lane_name: string; kind: string; at: number; notify: boolean }
const item = (seq: number, kind: string, lane = `lane-0000000${seq}`, notify = true): FeedRow =>
  ({ seq, lane_id: lane, lane_name: `Agent ${seq}`, kind, at: 1000 + seq, notify });
const feed = (items: FeedRow[], extra: Record<string, unknown> = {}) =>
  ({ items, unread: items.length, epoch: "e1", viewing: null, prefs: { enabled: true, sound: false, kinds: { "needs-approval": true, "needs-input": true, stuck: true, done: true } }, ...extra });

beforeEach(() => { shown.length = 0; supported = true; });

describe("attention notifier", () => {
  it("takes the first reply as a baseline and notifies only newer items, once", () => {
    const { w } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    expect(n.tick(feed([item(1, "needs-approval")]))).toEqual([]);
    expect(shown).toHaveLength(0);
    expect(n.tick(feed([item(2, "needs-input"), item(1, "needs-approval")]))).toEqual(["lane-00000002"]);
    expect(shown.map((s) => s.opts.title)).toEqual(['Agent "Agent 2" is waiting on you']);
    expect(shown[0]!.shown).toBe(true);
    expect(n.tick(feed([item(2, "needs-input")]))).toEqual([]);
    expect(shown).toHaveLength(1);
  });

  it("honors the settings, unread-only events, and the sound switch", () => {
    const { w } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    n.tick(feed([]));
    n.tick(feed([item(1, "failed", "lane-00000001", false), item(2, "needs-input", "lane-00000002", false), item(3, "done")], { prefs: { kinds: { done: false } } }));
    expect(shown).toHaveLength(0);
    n.tick(feed([item(4, "stuck")], { prefs: { enabled: false } }));
    expect(shown).toHaveLength(0);
    n.tick(feed([item(5, "needs-approval")], { prefs: { sound: true } }));
    n.tick(feed([item(6, "done")], { prefs: { sound: false } }));
    expect(shown.map((s) => [s.opts.title, s.opts.silent])).toEqual([['Agent "Agent 5" needs your approval', false], ['Agent "Agent 6" finished its turn', true]]);
  });

  it("skips the lane the user is viewing only while the window is focused", () => {
    const { w } = fakeWindow(true);
    const n = createAttentionNotifier(() => w);
    n.tick(feed([]));
    expect(n.tick(feed([item(1, "needs-approval", "lane-0000000a")], { viewing: "lane-0000000a" }))).toEqual([]);
    w.focused = false;
    expect(n.tick(feed([item(2, "needs-approval", "lane-0000000a")], { viewing: "lane-0000000a" }))).toEqual(["lane-0000000a"]);
  });

  it("counts every item of a new engine epoch as new", () => {
    const { w } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    n.tick(feed([item(7, "done")]));
    expect(n.tick(feed([item(1, "needs-approval")], { epoch: "e2" }))).toEqual(["lane-00000001"]);
  });

  it("shows nothing where the OS has no notifications", () => {
    supported = false;
    const { w } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    n.tick(feed([]));
    expect(n.tick(feed([item(1, "needs-approval")]))).toEqual([]);
    expect(shown).toHaveLength(0);
  });

  it("a click restores and focuses the window and opens that lane in the renderer", () => {
    const { w, calls, sent } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    n.tick(feed([]));
    n.tick(feed([item(3, "stuck", "lane-0000000c")]));
    shown[0]!.handlers.get("click")!();
    expect(calls).toEqual(["restore", "show", "focus"]);
    expect(sent).toEqual([[ATTENTION_OPEN_CHANNEL, "lane-0000000c"]]);
  });

  it("ignores a reply that is not an attention feed, and malformed items", () => {
    const { w } = fakeWindow();
    const n = createAttentionNotifier(() => w);
    expect(n.tick(null)).toEqual([]);
    expect(n.tick({ items: "no" })).toEqual([]);
    n.tick(feed([]));
    expect(n.tick(feed([{ ...item(1, "needs-approval"), kind: "toString" }, { ...item(2, "done"), seq: "2" as unknown as number }]))).toEqual([]);
  });
});
