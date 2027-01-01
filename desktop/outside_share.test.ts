// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { ANSWER_MAX_BYTES, OutsideShare, shareActOf, shareStateOf, TAPS_MAX, type Tap } from "./outside_share.ts";

const on = { active: true, allowEdit: true, view: 2, edit: 1, promptWaiting: false };
const off = { ...on, active: false };
const shared = (): OutsideShare => { const s = new OutsideShare(); s.set(on); return s; };
/** What waits now, without waiting for more. */
const fetched = async (s: OutsideShare): Promise<Tap[]> => (await s.taps(undefined, 1)).map((t) => JSON.parse(t) as Tap);

test("the taps come in the order they were made, once, as they were then", async () => {
  const share = shared();
  const event = { type: "token" as const, text: "a" };
  share.tapUserTurn("ask", "Ann");
  share.tapEvent(event);
  event.text = "changed later";
  share.tapEvent({ type: "done" }, "lane-1");
  share.refreshOptions();
  share.tapUserTurn("mine");
  expect(await fetched(share)).toEqual([
    { kind: "turn", text: "ask", from: "Ann" },
    { kind: "event", event: { type: "token", text: "a" } },
    { kind: "event", event: { type: "done" }, lane: "lane-1" },
    { kind: "options" },
    { kind: "turn", text: "mine" },
  ]);
  expect(await fetched(share)).toEqual([]);
});

test("an open question is answered by the next tap", async () => {
  const share = shared();
  const open = share.taps();
  share.refreshOptions();
  share.tapUserTurn("t"); // before the answer goes: it goes with it
  expect(await open).toEqual(['{"kind":"options"}', '{"kind":"turn","text":"t"}']);
});

test("a newer question ends the one before, which takes nothing", async () => {
  const share = shared();
  const first = share.taps();
  const second = share.taps();
  expect(await first).toEqual([]);
  share.refreshOptions();
  expect(await second).toEqual(['{"kind":"options"}']);
  // Also when a tap has already woken the older one.
  const woken = share.taps();
  share.refreshOptions();
  const newer = share.taps();
  expect(await woken).toEqual([]);
  expect(await newer).toEqual(['{"kind":"options"}']);
});

test("a caller that hung up takes nothing", async () => {
  const share = shared();
  const caller = new AbortController();
  const open = share.taps(caller.signal);
  caller.abort();
  expect(await open).toEqual([]);
  share.refreshOptions();
  expect(await share.taps(caller.signal)).toEqual([]);
  expect(await fetched(share)).toEqual([{ kind: "options" }]);
});

test("without a share nothing is queued, and its end drops what waits and the watched lanes", async () => {
  const share = new OutsideShare();
  share.tapUserTurn("before");
  share.refreshOptions();
  expect(share.active).toBe(false);
  share.set(on);
  expect(await fetched(share)).toEqual([]);
  share.tapUserTurn("during");
  share.watch("lane-1");
  expect(share.laneWatched("lane-1")).toBe(true);
  expect(share.laneWatched("lane-2")).toBe(false);
  share.set({ ...off, promptWaiting: true });
  expect(share.laneWatched("lane-1")).toBe(false);
  expect(share.promptWaiting).toBe(false);
  expect(share.status()).toMatchObject({ allowEdit: false, participantCount: 0, participants: [] });
  share.set(on);
  expect(await fetched(share)).toEqual([]);
});

test("a question asked before the share ended takes nothing of the next one", async () => {
  const share = shared();
  const open = share.taps();
  share.set(off);
  share.set(on);
  share.tapUserTurn("of the new share");
  expect(await open).toEqual([]);
  expect(await fetched(share)).toEqual([{ kind: "turn", text: "of the new share" }]);
});

test("the lanes the state names are watched, until the share ends", () => {
  const share = new OutsideShare();
  const state = shareStateOf({ ...on, watched: ["lane-1"] })!;
  share.set(state);
  expect(share.laneWatched("lane-1")).toBe(true);
  share.watch("lane-2");
  share.set(state);
  expect([share.laneWatched("lane-1"), share.laneWatched("lane-2")]).toEqual([true, true]);
  share.set(off);
  expect(share.laneWatched("lane-1")).toBe(false);
  for (const watched of ["lane-1", [1], [""]]) expect(shareStateOf({ ...on, watched })).toBeNull();
});

test("it says who watches as the state told it", () => {
  const share = shared();
  expect(share.status().allowEdit).toBe(true);
  expect(share.status().participantCount).toBe(3);
  expect(share.status().participants).toEqual([{ access: "edit" }, { access: "view" }, { access: "view" }]);
});

test("beyond the bound the oldest taps go", async () => {
  const share = shared();
  for (let i = 0; i < TAPS_MAX + 2; i++) share.tapUserTurn(String(i));
  const got = await fetched(share);
  expect(got.length).toBe(TAPS_MAX);
  expect(got[0]).toEqual({ kind: "turn", text: "2" });
  expect(got.at(-1)).toEqual({ kind: "turn", text: String(TAPS_MAX + 1) });
});

test("one answer holds only so much, and the rest goes with the next", async () => {
  const share = shared();
  const half = "x".repeat(ANSWER_MAX_BYTES / 2 - 100);
  for (const from of ["a", "b", "c"]) share.tapUserTurn(half, from);
  share.tapUserTurn("y".repeat(ANSWER_MAX_BYTES), "d"); // larger than an answer: alone
  share.tapUserTurn("z", "e");
  const names = async (): Promise<unknown[]> => (await fetched(share)).map((t) => t.kind === "turn" && t.from);
  expect(await names()).toEqual(["a", "b"]);
  expect(await names()).toEqual(["c"]);
  expect(await names()).toEqual(["d"]);
  expect(await names()).toEqual(["e"]);
});

test("what is no state and no act is refused", () => {
  expect(shareStateOf(on)).toEqual(on);
  for (const bad of [{}, { ...on, active: 1 }, { ...on, allowEdit: undefined }, { ...on, view: -1 }, { ...on, edit: 1.5 }, { ...on, view: "2" }, { ...on, promptWaiting: null }]) expect(shareStateOf(bad)).toBeNull();
  const answer = { action: "fleet-answer", laneId: "l", askId: "", allow: false, guest: "Ann" };
  for (const good of [{ action: "interject", target: "master", text: "t" }, { action: "fleet-prompt", laneId: "l", text: "t" }, { action: "fleet-stop", laneId: "l" }, answer, { ...answer, scope: "session" }]) expect(shareActOf(good)).toEqual(good as never);
  for (const bad of [
    {}, { action: "other", laneId: "l" },
    { action: "interject", target: "", text: "t" }, { action: "interject", target: "master", text: " " }, { action: "interject", text: "t" },
    { action: "fleet-prompt", laneId: "l" }, { action: "fleet-prompt", laneId: 1, text: "t" }, { action: "fleet-stop", laneId: "" },
    { ...answer, askId: undefined }, { ...answer, allow: "yes" }, { ...answer, scope: "always" }, { ...answer, scope: null }, { ...answer, guest: undefined },
  ]) expect(shareActOf(bad)).toBeNull();
});
