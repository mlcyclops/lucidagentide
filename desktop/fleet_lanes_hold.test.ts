// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WTSETUP.1 (ADR-0787): while a lane's worktree setup holds it, its prompts are staged, never run (the agent must
// not start editing or testing before `bun install` is done), the queue does not drain, and the release lets the
// staged prompt drain like any other. Against a real lane over the faithful fake ACP agent, like fleet_lanes.test.ts.

import { afterEach, expect, test } from "bun:test";
import { join } from "node:path";
import { FleetLaneManager, type LaneEvent } from "./fleet_lanes.ts";
import { JobScheduler, STAGED_NOTE, type JobSchedulerDeps } from "./job_scheduler.ts";
import { createJob, normalizeJobSpec, type ScheduledJob } from "./scheduled_jobs.ts";
import type { SystemSnapshot } from "./system_profile.ts";

const FAKE = join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const TIMEOUT = 20_000;
const healthy: SystemSnapshot = { cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };

let live: FleetLaneManager | null = null;
afterEach(() => { live?.stopAll(); live = null; });

test("a held lane stages its first prompt, refuses to drain, and drains it once released", async () => {
  live = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy });
  const r = await live.spawn({ cwd: import.meta.dir });
  const id = r.lane!.id;
  live.setHold(id, "the worktree setup is running");

  const first: LaneEvent[] = [];
  await live.prompt(id, "run the tests", (e) => first.push(e));
  expect(first).toEqual([{ type: "staged", queued: 1 }]);
  let lane = (await live.status()).lanes[0]!;
  expect(lane).toMatchObject({ held: "the worktree setup is running", turns: 0, status: "awaiting-input" });
  expect(lane.queued.map((q) => q.text)).toEqual(["run the tests"]);
  // A stage request (the card's Send with a stage id) is staged too, with its files kept as ids.
  expect(live.stageIfBusy(id, "and lint", [], [], "stage-1")).toMatchObject({ ok: true, queued: 2 });

  const refused: LaneEvent[] = [];
  await live.drain(id, (e) => refused.push(e));
  expect(refused).toEqual([{ type: "error", message: "staged prompts wait: the worktree setup is running" }]);
  expect((await live.status()).lanes[0]!.queued.length).toBe(2);

  // P-HOLDDRAIN.1 (ADR-0795): the release itself runs the first staged prompt, in the engine; the rest stay staged.
  const ran: LaneEvent[] = [];
  const done = Promise.withResolvers<void>();
  const off = live.observe((laneId, e) => { if (laneId !== id) return; ran.push(e); if (e.type === "done") done.resolve(); });
  live.setHold(id, null);
  lane = (await live.status()).lanes[0]!;
  expect(lane.held).toBeUndefined();
  await done.promise;
  off();
  expect(ran.flatMap((e) => (e.type === "token" ? [e.text] : [])).join("")).toContain("run the tests");
  expect((await live.status()).lanes[0]!).toMatchObject({ turns: 1 });
  expect((await live.status()).lanes[0]!.queued.map((q) => q.text)).toEqual(["and lint"]);
  // Released: a prompt runs at once, not staged.
  expect(live.stageIfBusy(id, "now", [], [], "stage-2")).toBeNull();
}, TIMEOUT);

// #885: a scheduled job firing on a held lane recorded a false "ok" (the prompt was only staged). With the engine's
// wiring (laneBusy = running or held) it waits without consuming the fire; if a hold lands between that check and
// the prompt, the staged prompt is recorded as waiting, never ok.
test("a scheduled job on a held lane waits for it, and never records a staged prompt as ok", async () => {
  const fleet = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy });
  live = fleet;
  const r = await fleet.spawn({ cwd: import.meta.dir });
  const id = r.lane!.id;
  fleet.setHold(id, "the worktree setup is running");
  const FIRE = new Date(2026, 9, 8, 2, 0).getTime();
  const spec = normalizeJobSpec({ name: "nightly", prompt: "run the nightly", target: { name: r.lane!.name, cwd: import.meta.dir, laneId: id }, cron: "0 2 * * *", armed: true });
  if (!spec.ok) throw new Error(spec.reason);
  let jobs: ScheduledJob[] = [createJob(spec.spec, FIRE - 3_600_000, "j1")];
  const audit: string[] = [];
  const deps: JobSchedulerDeps = {
    lanes: async () => (await fleet.status()).lanes.map((l) => ({ id: l.id, name: l.name, cwd: l.cwd, model: l.model, status: l.status, autoApprove: l.autoApprove })),
    laneBusy: (laneId) => fleet.laneRunning(laneId) || fleet.laneHeld(laneId),
    prompt: (laneId, text, sink) => fleet.prompt(laneId, text, sink),
    recover: async () => ({ ok: false, reason: "unused" }),
    ledgerLookup: () => null,
    setAuto: (laneId, on) => { fleet.setAuto(laneId, on); },
    cancel: () => {},
    audit: (e) => { audit.push(e.outcome); },
    now: () => FIRE + 5_000,
    exists: () => true,
    load: () => jobs,
    save: (j) => { jobs = j; },
  };
  await new JobScheduler(deps).tick();
  expect(jobs[0]!.lastOutcome).toBe("waiting");
  expect(jobs[0]!.lastFireAt).toBeUndefined(); // the fire is still owed
  expect((await fleet.status()).lanes[0]!.queued).toEqual([]);
  expect(audit).toEqual([]);

  // The race: the hold check passes, then the lane is held before the prompt reaches it.
  await new JobScheduler({ ...deps, laneBusy: () => false }).tick();
  expect(jobs[0]!.lastOutcome).toBe("waiting");
  expect(jobs[0]!.history[0]).toMatchObject({ outcome: "waiting", note: STAGED_NOTE });
  expect(audit).toEqual(["started", "waiting"]);
  expect((await fleet.status()).lanes[0]!.queued.map((q) => q.text)).toEqual(["run the nightly"]);
}, TIMEOUT);
