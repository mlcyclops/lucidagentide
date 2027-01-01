// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/attention.test.ts - P-ATTN.1 (ADR-0781): the "Needs you" rules. Each test walks one lane through the looks the
// engine takes and pins what the user hears: which entries notify, which only mark the bell (a failed or canceled
// turn), which say nothing (an answered approval, a Stop), and that a lane staying in a state never repeats.

import { describe, expect, it } from "bun:test";
import {
  attentionTransitions, EMPTY_ATTENTION, parseAttentionPrefs, serializeAttentionPrefs, wantsOsNotification, DEFAULT_ATTENTION_PREFS,
  type AttentionEvent, type AttentionLane, type AttentionSnapshot,
} from "./attention.ts";

const T0 = 1_000_000;
const lane = (status: string, extra: Partial<AttentionLane> = {}): AttentionLane => ({ id: "lane-0000000a", name: "Intake API", status, turns: 0, createdAt: T0, ...extra });
const stuck = (extra: Partial<AttentionLane> = {}): AttentionLane => lane("working", { progress: { liveness: { state: "stuck" } }, ...extra });

/** Walk one lane through `looks`; the events of each look, as `kind:notify` strings. */
function walk(looks: AttentionLane[], start: AttentionSnapshot = EMPTY_ATTENTION): string[][] {
  let snap = start;
  return looks.map((l, i) => {
    const { events, next } = attentionTransitions(snap, [l], T0 + i * 1000);
    snap = next;
    return events.map((e) => `${e.kind}:${e.notify}`);
  });
}

describe("attentionTransitions", () => {
  it("a lane nobody prompted is not waiting on the user", () => {
    expect(walk([lane("starting"), lane("awaiting-input")])).toEqual([[], []]);
    expect(walk([lane("awaiting-input")])).toEqual([[]]);
    expect(walk([lane("stopped"), lane("awaiting-input")])).toEqual([[], []]);
  });

  it("a lane that comes up and waits for a prompt notifies needs-input once", () => {
    expect(walk([lane("starting"), lane("awaiting-input", { turns: 1 }), lane("awaiting-input", { turns: 1 })])).toEqual([[], ["needs-input:true"], []]);
    // first seen already waiting (spawned between two looks): read as coming from starting
    expect(walk([lane("awaiting-input", { turns: 1 })])).toEqual([["needs-input:true"]]);
  });

  it("an approval ask notifies once; answering it says nothing", () => {
    expect(walk([lane("working"), lane("needs-approval"), lane("needs-approval"), lane("working"), lane("needs-approval"), lane("awaiting-input")]))
      .toEqual([[], ["needs-approval:true"], [], [], ["needs-approval:true"], []]);
  });

  it("a finished turn notifies done, again only when another turn finishes", () => {
    expect(walk([lane("working"), lane("done", { turns: 1 }), lane("done", { turns: 1 }), lane("done", { turns: 2 })]))
      .toEqual([[], ["done:true"], [], ["done:true"]]);
  });

  it("a failed turn is an unread mark only, never an OS notification", () => {
    expect(walk([lane("working"), lane("error"), lane("error")])).toEqual([[], ["failed:false"], []]);
  });

  it("a canceled turn lands in awaiting-input as an unread mark only, seen running or not", () => {
    expect(walk([lane("working"), lane("awaiting-input")])).toEqual([[], ["needs-input:false"]]);
    expect(walk([stuck(), lane("awaiting-input")])).toEqual([["stuck:true"], ["needs-input:false"]]);
    // the whole turn ran and was canceled between two looks: done, then awaiting-input
    expect(walk([lane("done", { turns: 1 }), lane("awaiting-input", { turns: 1 })])).toEqual([["done:true"], ["needs-input:false"]]);
  });

  it("a lane that comes back from an error or a respawn and waits notifies", () => {
    expect(walk([lane("error"), lane("starting"), lane("awaiting-input", { turns: 1 })])).toEqual([["failed:false"], [], ["needs-input:true"]]);
    expect(walk([lane("stopped"), lane("awaiting-input", { turns: 1 })])).toEqual([[], ["needs-input:true"]]);
  });

  it("likely stuck notifies once per stall, and a new stall counts again", () => {
    expect(walk([lane("working"), stuck(), stuck(), lane("working"), stuck(), lane("done", { turns: 1 })]))
      .toEqual([[], ["stuck:true"], [], [], ["stuck:true"], ["done:true"]]);
    expect(walk([lane("working"), lane("working", { stuck: true })])).toEqual([[], ["stuck:true"]]); // a guest's verdict flag
  });

  it("a Stop and plain work say nothing", () => {
    expect(walk([lane("starting"), lane("working"), lane("stopped")])).toEqual([[], [], []]);
  });

  it("a lane created before the baseline is recorded silently, then followed like any other", () => {
    let snap = EMPTY_ATTENTION;
    const looks = [lane("awaiting-input", { createdAt: T0 - 5 }), lane("working", { createdAt: T0 - 5 }), lane("needs-approval", { createdAt: T0 - 5 })];
    const kinds = looks.map((l) => { const r = attentionTransitions(snap, [l], T0, { baselineBefore: T0 }); snap = r.next; return r.events.map((e) => e.kind); });
    expect(kinds).toEqual([[], [], ["needs-approval"]]);
    // a lane born after the baseline is news
    expect(attentionTransitions(EMPTY_ATTENTION, [lane("awaiting-input", { createdAt: T0 + 1, turns: 1 })], T0 + 2, { baselineBefore: T0 }).events).toHaveLength(1);
  });

  it("carries the lane's id, name and the look's time; a removed lane leaves the snapshot", () => {
    const a = lane("needs-approval");
    const b = lane("done", { id: "lane-0000000b", name: "Checkout", turns: 1 });
    const { events, next } = attentionTransitions(EMPTY_ATTENTION, [a, b], 42);
    expect(events).toEqual<AttentionEvent[]>([
      { lane_id: "lane-0000000a", lane_name: "Intake API", kind: "needs-approval", at: 42, notify: true },
      { lane_id: "lane-0000000b", lane_name: "Checkout", kind: "done", at: 42, notify: true },
    ]);
    const after = attentionTransitions(next, [b], 43).next;
    expect([...after.lanes.keys()]).toEqual(["lane-0000000b"]);
    // the removed lane coming back counts as new
    expect(attentionTransitions(after, [a], 44).events.map((e) => e.kind)).toEqual(["needs-approval"]);
  });
});

describe("wantsOsNotification", () => {
  const ev = (kind: AttentionEvent["kind"], notify = true): AttentionEvent => ({ lane_id: "lane-0000000a", lane_name: "Intake API", kind, at: T0, notify });
  const away = { focused: false, viewingLaneId: null };

  it("follows the master switch and the per-kind switches", () => {
    expect(wantsOsNotification(ev("done"), DEFAULT_ATTENTION_PREFS, away)).toBe(true);
    expect(wantsOsNotification(ev("done"), { ...DEFAULT_ATTENTION_PREFS, enabled: false }, away)).toBe(false);
    const noDone = { ...DEFAULT_ATTENTION_PREFS, kinds: { ...DEFAULT_ATTENTION_PREFS.kinds, done: false } };
    expect(wantsOsNotification(ev("done"), noDone, away)).toBe(false);
    expect(wantsOsNotification(ev("stuck"), noDone, away)).toBe(true);
  });

  it("never notifies an unread-only event", () => {
    expect(wantsOsNotification(ev("failed", false), DEFAULT_ATTENTION_PREFS, away)).toBe(false);
    expect(wantsOsNotification(ev("needs-input", false), DEFAULT_ATTENTION_PREFS, away)).toBe(false);
  });

  it("skips the lane the user is looking at, only while the window is focused", () => {
    expect(wantsOsNotification(ev("needs-approval"), DEFAULT_ATTENTION_PREFS, { focused: true, viewingLaneId: "lane-0000000a" })).toBe(false);
    expect(wantsOsNotification(ev("needs-approval"), DEFAULT_ATTENTION_PREFS, { focused: false, viewingLaneId: "lane-0000000a" })).toBe(true);
    expect(wantsOsNotification(ev("needs-approval"), DEFAULT_ATTENTION_PREFS, { focused: true, viewingLaneId: "lane-0000000b" })).toBe(true);
  });
});

describe("parseAttentionPrefs", () => {
  it("defaults anything missing or malformed, and round-trips", () => {
    expect(parseAttentionPrefs(null)).toEqual(DEFAULT_ATTENTION_PREFS);
    expect(parseAttentionPrefs("{not json")).toEqual(DEFAULT_ATTENTION_PREFS);
    expect(parseAttentionPrefs("[]")).toEqual(DEFAULT_ATTENTION_PREFS);
    const p = parseAttentionPrefs(JSON.stringify({ enabled: false, sound: "yes", kinds: { done: false, stuck: 1 } }));
    expect(p).toEqual({ enabled: false, sound: false, kinds: { "needs-approval": true, "needs-input": true, stuck: true, done: false } });
    expect(parseAttentionPrefs(serializeAttentionPrefs(p))).toEqual(p);
    expect(parseAttentionPrefs({ sound: true })).toEqual({ ...DEFAULT_ATTENTION_PREFS, sound: true }); // the /api/attention object
  });
});
