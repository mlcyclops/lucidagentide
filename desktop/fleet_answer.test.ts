// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// An answer to a lane's approval names the request it was given for (FleetLaneManager.answer), against the same real
// subprocess as fleet_lanes.test.ts.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { join } from "node:path";
import { FleetLaneManager, type LaneEvent, type PendingApproval } from "./fleet_lanes.ts";
import type { SystemSnapshot } from "./system_profile.ts";

const FAKE = join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const TIMEOUT = 20_000;
const healthy: SystemSnapshot = { cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };
const ask = (kind: string, title: string): string => `[ask ${JSON.stringify({ kind, title, rawInput: { command: title } })}]`;

let fleet: FleetLaneManager;
let id = "";
/** The engine's clock for the 500 ms, moved by hand. */
let clock = 0;
/** The time of day, which a person or a time server can set back. */
let wall = 1_000_000;

beforeEach(async () => {
  process.env.FAKE_ACP_MODE = "permission";
  fleet = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy, now: () => wall, tick: () => clock });
  id = (await fleet.spawn({ cwd: import.meta.dir })).lane!.id;
});
afterEach(() => { fleet.stopAll(); delete process.env.FAKE_ACP_MODE; });

const lane = async () => (await fleet.status()).lanes[0]!;

/** Sends a prompt whose agent asks once, and waits until the request is open and has been for `seen` ms. */
async function park(prompt: string, seen = 600): Promise<{ open: PendingApproval; events: LaneEvent[]; reply: () => Promise<string> }> {
  const events: LaneEvent[] = [];
  const asked = Promise.withResolvers<void>();
  const turn = fleet.prompt(id, prompt, (e) => { events.push(e); if (e.type === "permission") asked.resolve(); });
  await asked.promise;
  clock += seen;
  return { open: (await lane()).pendingApproval!, events, reply: async () => { await turn; return events.flatMap((e) => (e.type === "token" ? [e.text] : [])).join(""); } };
}

test("the status and the permission event carry the same id, new for each request, also with the same text", async () => {
  const one = await park(ask("execute", "bun test"));
  expect(one.open.id).toBeTruthy();
  expect(one.events.find((e) => e.type === "permission")).toEqual({ type: "permission", ...one.open });
  expect(fleet.answer(id, one.open.id, false)).toEqual({ ok: true });
  await one.reply();
  const two = await park(ask("execute", "bun test"));
  expect(two.open).toEqual({ ...one.open, id: two.open.id });
  expect(two.open.id).not.toBe(one.open.id);
}, TIMEOUT);

test("an answer to the first request that arrives late, twice or without an id does nothing to the second", async () => {
  const one = await park(ask("execute", "bun test"));
  expect(fleet.answer(id, one.open.id, true).ok).toBe(true);
  expect(fleet.answer(id, one.open.id, true)).toEqual({ ok: false }); // nothing is open
  await one.reply();
  const two = await park(ask("edit", "write b.ts"));
  const refused = { ok: false, changed: true as const, pendingApproval: two.open };
  for (const named of [one.open.id, "", id, two.open.id.toUpperCase()]) {
    expect(fleet.answer(id, named, true)).toEqual(refused);
    expect(fleet.answer(id, named, true, "session")).toEqual(refused);
    expect(fleet.answer(id, named, false)).toEqual(refused);
  }
  const now = await lane();
  expect(now.pendingApproval).toEqual(two.open); // still open, and nothing was remembered
  expect(now.status).toBe("needs-approval");
  expect(now.sessionAllow).toEqual([]);
  clock += 600;
  expect(fleet.answer(id, two.open.id, true, "session")).toEqual({ ok: true });
  expect((await lane()).sessionAllow).toEqual(["edit"]); // the kind of the request that was named
  expect(await two.reply()).toContain('"selected"');
}, TIMEOUT);

test("a lane that was started again asks with a new id; the old one answers nothing", async () => {
  // The agent's own ask, not one from the prompt: a lane that is started again is sent its earlier prompts too.
  const one = await park("start");
  fleet.stop(id);
  await one.reply();
  expect((await fleet.respawn(id)).ok).toBe(true);
  const two = await park(ask("execute", "bun test"));
  expect(two.open.id).not.toBe(one.open.id);
  expect(fleet.answer(id, one.open.id, true)).toMatchObject({ ok: false, changed: true });
  expect(fleet.answer(id, two.open.id, false).ok).toBe(true);
  expect(await two.reply()).toContain("cancelled");
}, TIMEOUT);

test("turning full auto on settles the open request; its id then answers no later one", async () => {
  const one = await park(ask("execute", "bun test"));
  fleet.setAutoAll(true);
  expect(await one.reply()).toContain('"selected"');
  fleet.setAutoAll(false);
  const two = await park(ask("execute", "bun test"));
  expect(fleet.answer(id, one.open.id, true)).toMatchObject({ ok: false, changed: true });
  expect((await lane()).pendingApproval).toEqual(two.open);
}, TIMEOUT);

test("an allow counts 500 ms after the request opened and 500 ms after a `changed` refusal; a deny at once", async () => {
  const one = await park(ask("execute", "bun test"), 150);
  const refused = { ok: false, changed: true as const, pendingApproval: one.open };
  expect(fleet.answer(id, one.open.id, true)).toEqual(refused); // open for 150 ms
  expect(fleet.answer(id, one.open.id, true, "session")).toEqual(refused);
  expect((await lane()).sessionAllow).toEqual([]);
  clock += 600;
  expect(fleet.answer(id, "stale", true)).toEqual(refused);
  clock += 150;
  expect(fleet.answer(id, one.open.id, true)).toEqual(refused); // 150 ms after the refusal
  expect(fleet.answer(id, one.open.id, true, "session")).toEqual(refused);
  clock += 450; // 600 ms after it
  expect(fleet.answer(id, one.open.id, true)).toEqual({ ok: true });
  expect(await one.reply()).toContain('"selected"');
  const two = await park(ask("execute", "bun test"), 0);
  expect(fleet.answer(id, two.open.id, false)).toEqual({ ok: true });
  expect(await two.reply()).toContain("cancelled");
}, TIMEOUT);

test("the 500 ms do not follow the time of day: an allow counts with the clock set back an hour", async () => {
  const one = await park(ask("execute", "bun test"), 0);
  wall -= 3_600_000;
  clock += 600;
  expect(fleet.answer(id, one.open.id, true)).toEqual({ ok: true });
  expect(await one.reply()).toContain('"selected"');
}, TIMEOUT);
