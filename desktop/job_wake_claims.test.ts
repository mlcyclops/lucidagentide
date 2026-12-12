// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake_claims.test.ts - P-WAKE.1 (ADR-0483): the tick and a wake never fire one job twice,
// a claimed wake re-checks policy and the job at fire time, the managed auto-approve ceiling holds for a job run,
// and the managed lane cap refuses a spawn. The acceptance suite is desktop/job_wake.test.ts.

import { afterEach, describe, expect, test } from "bun:test";
import { join } from "node:path";
import { FleetLaneManager } from "./fleet_lanes.ts";
import { JobScheduler, type JobSchedulerDeps, type SchedulerLaneView } from "./job_scheduler.ts";
import { armJob, wakeJob } from "./job_wake.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";

const T0 = new Date(2026, 11, 6, 12, 0).getTime();
const AT_0300 = new Date(2026, 11, 7, 3, 0).getTime();

const armed = (): ScheduledJob => armJob(createJob({ name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "go", cron: "0 3 * * *", armed: false, autoApprove: true, maxMinutes: 30, missed: "run-once", once: false }, T0, "job_fix1"));

function rig(store: ScheduledJob[], over: Partial<JobSchedulerDeps> = {}) {
  const prompts: string[] = [];
  const autos: boolean[] = [];
  const audits: string[] = [];
  // Resolves on the first prompt or the first cancelled audit: what a claimed wake's timer ends in.
  const settled = Promise.withResolvers<void>();
  let laneAuto = false;
  const lane = (): SchedulerLaneView => ({ id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input", autoApprove: laneAuto });
  const sched = new JobScheduler({
    lanes: async () => [],
    laneBusy: () => false,
    prompt: async (id) => { prompts.push(id); settled.resolve(); },
    recover: async () => ({ ok: true, lane: lane() }),
    ledgerLookup: () => null,
    setAuto: (_id, on) => { laneAuto = on; autos.push(on); },
    cancel: () => {},
    audit: (e) => { audits.push(`${e.outcome}${e.note ? `: ${e.note}` : ""}`); if (e.outcome === "cancelled") settled.resolve(); },
    exists: () => true,
    now: () => AT_0300,
    load: () => store.map((j) => ({ ...j })),
    save: (js) => { store.splice(0, store.length, ...js); },
    ...over,
  });
  return { sched, prompts, autos, audits, settled: settled.promise };
}

describe("tick and wake never double fire", () => {
  test("a wake that arrives while the tick is recovering the lane is already-running, and the job fires once", async () => {
    const store = [armed()];
    const gate = Promise.withResolvers<void>();
    const entered = Promise.withResolvers<void>();
    const r = rig(store, { recover: async () => { entered.resolve(); await gate.promise; return { ok: true, lane: { id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input", autoApprove: false } }; } });
    const tick = r.sched.tick(AT_0300); // due now; parks in the slow recover()
    await entered.promise;
    const w = await wakeJob(store[0]!.id, { nonce: store[0]!.wakeNonce, now: AT_0300, trigger: "os" }, {
      load: () => store, running: () => r.sched.running(), fire: (j, at, n) => r.sched.wake(j, at, n), audit: () => {},
    });
    expect(w).toEqual({ ok: false, reason: "already-running" });
    gate.resolve();
    await tick;
    expect(r.prompts).toEqual(["lane-1"]);
  });
  test("a second direct fire while the first is in its first await is a no-op", async () => {
    const store = [armed()];
    const r = rig(store);
    const a = r.sched.fire(store[0]!, AT_0300, AT_0300);
    const b = r.sched.fire(store[0]!, AT_0300, AT_0300);
    await Promise.all([a, b]);
    expect(r.prompts.length).toBe(1);
  });
});

describe("a claimed wake re-checks at fire time", () => {
  const cases: [string, (store: ScheduledJob[]) => Partial<JobSchedulerDeps>, string][] = [
    ["managed external wake turned off", () => ({ wakeAllowed: () => false }), "managed policy"],
    ["managed jobs turned off", () => ({ enabled: () => false }), "managed policy"],
    ["the job was edited", (s) => { s[0] = { ...s[0]!, prompt: "something else" }; return {}; }, "changed"],
    ["the job was re-armed (new nonce)", (s) => { s[0] = armJob(s[0]!); return {}; }, "changed"],
    ["the job was disarmed", (s) => { s[0] = { ...s[0]!, armed: false }; return {}; }, "disarmed"],
  ];
  for (const [name, change, note] of cases) {
    test(`${name}: nothing runs and the drop is audited`, async () => {
      const store = [armed()];
      const job = store[0]!;
      const over: Partial<JobSchedulerDeps> = {};
      const r = rig(store, { wakeAllowed: () => over.wakeAllowed?.() ?? true, enabled: () => over.enabled?.() ?? true });
      await r.sched.wake(job, AT_0300, AT_0300); // claimed; its timer runs on the next macrotask
      Object.assign(over, change(store));
      await r.settled;
      expect(r.prompts).toEqual([]);
      expect(r.audits.some((a) => a.startsWith("cancelled") && a.includes(note))).toBe(true);
      await Promise.resolve();
      expect(r.sched.running()).toEqual([]);
    });
  }
  test("unchanged: the claimed wake fires", async () => {
    const store = [armed()];
    const r = rig(store, { wakeAllowed: () => true });
    await r.sched.wake(store[0]!, AT_0300, AT_0300);
    await r.settled;
    expect(r.prompts).toEqual(["lane-1"]);
  });
});

describe("managed auto-approve ceiling on a job run", () => {
  test("autoAllowed false: an autoApprove job never turns its lane's auto-approve on", async () => {
    const store = [armed()];
    const r = rig(store, { autoAllowed: () => false });
    await r.sched.fire(store[0]!, AT_0300, AT_0300);
    expect(r.prompts).toEqual(["lane-1"]);
    expect(r.autos).not.toContain(true);
  });
  test("autoAllowed true: the job's autoApprove applies for the run and is restored after", async () => {
    const store = [armed()];
    const r = rig(store, { autoAllowed: () => true });
    await r.sched.fire(store[0]!, AT_0300, AT_0300);
    expect(r.autos).toEqual([true, false]);
  });
});

describe("managed fleet.maxLanes", () => {
  const FAKE = join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
  let live: FleetLaneManager | null = null;
  afterEach(() => { live?.stopAll(); live = null; });
  test("the cap refuses the next spawn by name; 0 (the fail-closed value) refuses every spawn", async () => {
    let cap: number | null = 1;
    live = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => ({ cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 }), maxLanes: () => cap });
    expect((await live.spawn({ cwd: import.meta.dir })).ok).toBe(true);
    const second = await live.spawn({ cwd: import.meta.dir });
    expect(second.ok).toBe(false);
    expect(second.reason).toContain("fleet.maxLanes");
    cap = 0;
    expect((await live.spawn({ cwd: import.meta.dir })).ok).toBe(false);
  }, 20_000);
});

describe("the lane path is gated (invariants 3/4)", () => {
  const FAKE = join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
  const GATE = "/repo/harness/omp/security_extension.ts";
  let live: FleetLaneManager | null = null;
  afterEach(() => { live?.stopAll(); live = null; });
  test("a woken job reaches a lane only through the manager's gated argv; with no gate on disk no lane starts and nothing runs", async () => {
    // The manager's argv thunk is the one dev.ts wires (acp_backend fleetLaneArgv): it throws when the gate is not on
    // disk and otherwise carries `-e <gate>`. The scheduler under test has no gate of its own; it must go through it.
    let gateOnDisk = false;
    const spawned: string[][] = [];
    live = new FleetLaneManager({
      argv: () => { if (!gateOnDisk) throw new Error("the LUCID security gate is not on disk; no ungated lane"); const a = { cmd: "bun", args: [FAKE, "-e", GATE] }; spawned.push(a.args); return a; },
      masterModel: () => "m",
      sample: async () => ({ cpuModel: "t", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 }),
    });
    const fleet = live;
    const view = (l: { id: string; name: string; cwd: string; model: string; status: string; autoApprove: boolean }): SchedulerLaneView => ({ id: l.id, name: l.name, cwd: l.cwd, model: l.model, status: l.status, autoApprove: l.autoApprove });
    let store = [armJob(createJob({ name: "nightly", target: { name: "lane-g", cwd: import.meta.dir }, prompt: "go", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 1, missed: "run-once", once: false }, T0, "job_gate"))];
    const sched = new JobScheduler({
      lanes: async () => (await fleet.status()).lanes.map(view),
      laneBusy: (id) => fleet.laneRunning(id),
      prompt: (id, text, sink) => fleet.prompt(id, text, sink),
      recover: async (hit) => { const r = await fleet.spawn({ cwd: hit.cwd, name: hit.name }); return r.ok && r.lane ? { ok: true, lane: view(r.lane) } : { ok: false, reason: r.reason }; },
      ledgerLookup: () => null, setAuto: () => {}, cancel: (id) => { fleet.cancel(id); }, audit: () => {},
      exists: () => true, now: () => AT_0300,
      load: () => store.map((j) => ({ ...j })), save: (s) => { store = s; },
    });
    const job = store[0]!;
    const r = await wakeJob(job.id, { nonce: job.wakeNonce, now: AT_0300, trigger: "os" }, { load: () => store, running: () => sched.running(), fire: (j, at, now) => sched.fire(j, at, now), audit: () => {} });
    expect(r.ok).toBe(true);
    expect(spawned).toEqual([]);
    expect((await fleet.status()).lanes).toEqual([]);
    expect(store[0]!.lastOutcome).toBe("error");
    expect(store[0]!.history[0]!.note).toContain("security gate is not on disk");
    // With the gate on disk the same job's lane starts from the gated argv, never another command.
    gateOnDisk = true;
    await sched.fire(store[0]!, AT_0300, AT_0300, true);
    expect(spawned).toHaveLength(1);
    expect(spawned[0]!.slice(-2)).toEqual(["-e", GATE]);
  }, 20_000);
});
