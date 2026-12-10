// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-HOLDDRAIN.1 (ADR-0795): when a worktree setup releases a lane's hold, the ENGINE runs the first prompt staged
// while it waited, with no card or panel polling: once, after any turn running at release, never beside a card's own
// drain. Against a real lane over the faithful fake ACP agent, like fleet_lanes_hold.test.ts.

import { afterEach, expect, test } from "bun:test";
import { join } from "node:path";
import { FleetLaneManager, type FleetLaneDeps, type LaneEvent } from "./fleet_lanes.ts";
import type { SystemSnapshot } from "./system_profile.ts";

const FAKE = join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const TIMEOUT = 20_000;
const healthy: SystemSnapshot = { cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };
const HOLD = "the worktree setup is running";

let live: FleetLaneManager | null = null;
afterEach(() => { live?.stopAll(); live = null; });

async function heldLane(extra: Pick<FleetLaneDeps, "expandAttachments"> = {}): Promise<{ m: FleetLaneManager; id: string }> {
  const m = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy, ...extra });
  live = m;
  const r = await m.spawn({ cwd: import.meta.dir });
  expect(r.ok).toBe(true);
  return { m, id: r.lane!.id };
}

/** Resolves on the lane's next `done`, seen by a watcher (no card stream is open). */
function nextDone(m: FleetLaneManager, id: string): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  const off = m.observe((laneId, e) => { if (laneId === id && e.type === "done") { off(); resolve(); } });
  return promise;
}

const userTurns = (m: FleetLaneManager, id: string): string[] => m.laneTranscript(id).filter((t) => t.role === "user").map((t) => t.text);
const queued = (m: FleetLaneManager, id: string): string[] => m.laneViews().find((l) => l.id === id)!.queued.map((q) => q.text);

/** A real turn after the release: any second drain the engine might start has had every chance to run first. */
async function promptNow(m: FleetLaneManager, id: string, text: string): Promise<LaneEvent[]> {
  const ev: LaneEvent[] = [];
  await m.prompt(id, text, (e) => ev.push(e));
  return ev;
}

test("a released hold runs its first staged prompt in the engine exactly once, with no card draining", async () => {
  const { m, id } = await heldLane();
  m.setHold(id, HOLD);
  expect(m.stageIfBusy(id, "run the tests", [], [], "stage-1")).toMatchObject({ ok: true, queued: 1 });
  expect(m.stageIfBusy(id, "and lint", [], [], "stage-2")).toMatchObject({ ok: true, queued: 2 });

  const done = nextDone(m, id);
  m.setHold(id, null);
  await done;
  expect(userTurns(m, id)).toEqual(["run the tests"]);
  expect(queued(m, id)).toEqual(["and lint"]); // one at a time: the rest drain like any staged prompt
  // Stage ids survive the engine's drain: a retried stage request still stages nothing.
  expect(m.enqueue(id, "run the tests", [], [], "stage-1")).toMatchObject({ ok: true, duplicate: true });

  const ev = await promptNow(m, id, "next");
  expect(ev.some((e) => e.type === "error")).toBe(false);
  expect(userTurns(m, id)).toEqual(["run the tests", "next"]);
  expect(queued(m, id)).toEqual(["and lint"]);
  expect(m.laneViews().find((l) => l.id === id)!.turns).toBe(2);
}, TIMEOUT);

test("a card's drain racing the release drain does not send the prompt twice", async () => {
  const { m, id } = await heldLane();
  m.setHold(id, HOLD);
  m.enqueue(id, "only once");
  const done = nextDone(m, id);
  m.setHold(id, null);
  const card: LaneEvent[] = [];
  await m.drain(id, (e) => card.push(e));
  expect(card).toEqual([{ type: "error", message: "agent is busy - the queue drains when the turn ends" }]);
  await done;
  await promptNow(m, id, "after");
  expect(userTurns(m, id)).toEqual(["only once", "after"]);
}, TIMEOUT);

test("while the engine builds a released prompt's files, a card's drain is refused and a card send is staged", async () => {
  const gate = Promise.withResolvers<void>();
  const asked: string[][] = [];
  const { m, id } = await heldLane({
    expandAttachments: async (text, ids) => { asked.push(ids); await gate.promise; return { ok: true, text: `${text}\n[files ${ids.join(",")}]` }; },
  });
  m.setHold(id, HOLD);
  expect(m.stageIfBusy(id, "read these", [], ["file-1"], "stage-a")).toMatchObject({ ok: true, queued: 1 });

  const done = nextDone(m, id);
  m.setHold(id, null);
  expect(asked).toEqual([["file-1"]]);
  const card: LaneEvent[] = [];
  await m.drain(id, (e) => card.push(e));
  expect(card).toEqual([{ type: "error", message: "agent is busy - the queue drains when the turn ends" }]);
  expect(m.stageIfBusy(id, "typed meanwhile", [], [], "stage-b")).toMatchObject({ ok: true, queued: 1 });

  gate.resolve();
  await done;
  expect(asked.length).toBe(1);
  expect(userTurns(m, id)).toEqual(["read these\n[files file-1]"]);
  expect(queued(m, id)).toEqual(["typed meanwhile"]);
}, TIMEOUT);

test("a lane busy at release keeps its staged prompt until the running turn ends, then runs it", async () => {
  const { m, id } = await heldLane();
  const first = promptNow(m, id, "first [slow 1s]");
  expect(m.laneViews().find((l) => l.id === id)!.status).toBe("working");
  m.setHold(id, HOLD);
  const staged: LaneEvent[] = [];
  await m.prompt(id, "after setup", (e) => staged.push(e));
  expect(staged).toEqual([{ type: "staged", queued: 1 }]);

  m.setHold(id, null);
  expect(queued(m, id)).toEqual(["after setup"]); // never while the lane is busy
  expect(userTurns(m, id)).toEqual(["first [slow 1s]"]);

  const second = Promise.withResolvers<void>();
  let dones = 0;
  const off = m.observe((laneId, e) => { if (laneId === id && e.type === "done" && ++dones === 2) { off(); second.resolve(); } });
  await first;
  await second.promise;
  expect(userTurns(m, id)).toEqual(["first [slow 1s]", "after setup"]);
  expect(queued(m, id)).toEqual([]);
}, TIMEOUT);

test("a released first prompt with files stays staged for the card when the engine has no expander", async () => {
  const { m, id } = await heldLane();
  m.setHold(id, HOLD);
  m.enqueue(id, "read these", [], ["file-1"]);
  m.setHold(id, null);
  expect(m.laneViews().find((l) => l.id === id)!.status).not.toBe("working");
  await promptNow(m, id, "meanwhile");
  expect(userTurns(m, id)).toEqual(["meanwhile"]);
  expect(queued(m, id)).toEqual(["read these"]);
}, TIMEOUT);
