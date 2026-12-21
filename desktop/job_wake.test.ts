// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake.test.ts - P-WAKE.1 (ADR-0483) acceptance tests from the ADR: wake refusals, the in-process gate on
// the lane path, the OS task and cloud plans.

import { describe, expect, test } from "bun:test";
import { armJob, armSnapshot, cloudWakeTemplate, mintWakeNonce, WAKE_LEAD_MS, wakeJob, wakeTaskPlan, wakeVerdict, type WakeRefusal } from "./job_wake.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";
import { JobScheduler } from "./job_scheduler.ts";
import { ScannerClient } from "../harness/security/scanner_client.ts";
import { scanAndDecide } from "../harness/security/gate.ts";

const T0 = new Date(2026, 11, 6, 12, 0).getTime();
const AT_0258 = new Date(2026, 11, 7, 2, 58).getTime(); // 2 min before the 03:00 fire
const NOON = new Date(2026, 11, 7, 12, 0).getTime(); // far from any 03:00 fire

function baseJob(): ScheduledJob {
  return createJob({ name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "run the tests", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, T0, "job_wake1");
}
function armed(): ScheduledJob { return armJob(baseJob()); }

describe("arming", () => {
  test("arm mints a nonce and snapshot; re-arm mints a new nonce", () => {
    const a = armed();
    expect(a.armed).toBe(true);
    expect(typeof a.wakeNonce).toBe("string");
    expect(a.wakeNonce!.length).toBeGreaterThanOrEqual(22);
    expect(a.armedSnapshot).toBe(armSnapshot(a));
    const b = armJob({ ...a, armed: false }, T0 + 1);
    expect(b.wakeNonce).not.toBe(a.wakeNonce);
  });
  test("nonces are unique", () => {
    const s = new Set(Array.from({ length: 200 }, () => mintWakeNonce()));
    expect(s.size).toBe(200);
  });
});

describe("wakeVerdict refusals", () => {
  const ok = (j: ScheduledJob) => ({ nonce: j.wakeNonce, now: AT_0258, running: [] as string[] });
  test("armed job with the right nonce in the window is allowed, fireAt is the 03:00 fire", () => {
    const j = armed();
    const v = wakeVerdict(j, ok(j));
    expect(v).toEqual({ ok: true, fireAt: new Date(2026, 11, 7, 3, 0).getTime() });
  });
  const cases: [string, (j: ScheduledJob) => [ScheduledJob | undefined, Parameters<typeof wakeVerdict>[1]], WakeRefusal][] = [
    ["unknown id", (j) => [undefined, ok(j)], "unknown"],
    ["disarmed", (j) => [{ ...j, armed: false }, ok(j)], "disarmed"],
    ["suspended", (j) => [{ ...j, suspended: "folder gone" }, ok(j)], "suspended"],
    ["armed then prompt edited", (j) => [{ ...j, prompt: "rm -rf everything" }, ok(j)], "edited"],
    ["armed then cron edited", (j) => [{ ...j, cron: "*/5 * * * *" }, ok(j)], "edited"],
    ["armed then autoApprove widened", (j) => [{ ...j, autoApprove: true }, ok(j)], "edited"],
    ["stale trigger", (j) => [j, { ...ok(j), now: NOON }], "stale"],
    ["forged nonce", (j) => [j, { ...ok(j), nonce: mintWakeNonce() }], "forged"],
    ["missing nonce", (j) => [j, { ...ok(j), nonce: undefined }], "forged"],
    ["empty nonce", (j) => [j, { ...ok(j), nonce: "" }], "forged"],
    ["already running", (j) => [j, { ...ok(j), running: [j.id] }], "already-running"],
    ["managed allowExternalWake false", (j) => [j, { ...ok(j), allowExternalWake: false }], "external-wake-disabled"],
  ];
  for (const [name, mk, reason] of cases) {
    test(`refuses: ${name}`, () => {
      const [job, req] = mk(armed());
      expect(wakeVerdict(job, req)).toEqual({ ok: false, reason });
    });
  }
  test("a forged nonce on a disarmed job does not leak that the nonce was wrong first", () => {
    const j = armed();
    expect(wakeVerdict({ ...j, armed: false }, { nonce: "x", now: AT_0258, running: [] })).toEqual({ ok: false, reason: "disarmed" });
  });
});

describe("wakeJob runs nothing on refusal", () => {
  async function run(jobs: ScheduledJob[], id: string, req: Partial<Parameters<typeof wakeJob>[1]>, running: string[] = []) {
    const fired: string[] = [];
    const audits: { jobId: string; outcome: string }[] = [];
    const r = await wakeJob(id, { now: AT_0258, trigger: "os", ...req }, {
      load: () => jobs, running: () => running,
      fire: async (job) => { fired.push(job.id); },
      audit: (e) => { audits.push(e); },
    });
    return { r, fired, audits };
  }
  test("armed job is fired once and audited woken", async () => {
    const j = armed();
    const { r, fired, audits } = await run([j], j.id, { nonce: j.wakeNonce });
    expect(r.ok).toBe(true);
    expect(fired).toEqual([j.id]);
    expect(audits.map((a) => a.outcome)).toEqual(["woken"]);
  });
  const refusals: [string, (j: ScheduledJob) => { jobs: ScheduledJob[]; id: string; nonce?: string; now?: number; running?: string[] }, WakeRefusal][] = [
    ["unknown", (j) => ({ jobs: [j], id: "job_nope", nonce: j.wakeNonce }), "unknown"],
    ["disarmed", (j) => ({ jobs: [{ ...j, armed: false }], id: j.id, nonce: j.wakeNonce }), "disarmed"],
    ["edited", (j) => ({ jobs: [{ ...j, prompt: "other" }], id: j.id, nonce: j.wakeNonce }), "edited"],
    ["stale", (j) => ({ jobs: [j], id: j.id, nonce: j.wakeNonce, now: NOON }), "stale"],
    ["forged", (j) => ({ jobs: [j], id: j.id, nonce: "AAAAAAAAAAAAAAAAAAAAAAAA" }), "forged"],
    ["already-running", (j) => ({ jobs: [j], id: j.id, nonce: j.wakeNonce, running: [j.id] }), "already-running"],
  ];
  for (const [name, mk, reason] of refusals) {
    test(`refusal ${name}: fire not called, one audit row`, async () => {
      const c = mk(armed());
      const { r, fired, audits } = await run(c.jobs, c.id, { nonce: c.nonce, ...(c.now ? { now: c.now } : {}) }, c.running ?? []);
      expect(r).toEqual({ ok: false, reason });
      expect(fired).toEqual([]);
      expect(audits).toHaveLength(1);
      expect(audits[0]!.outcome).toBe(reason);
    });
  }
});

describe("the gate verdict on a woken job's prompt (the lane path itself: job_wake_claims.test.ts)", () => {
  test("a woken run with the scanner sidecar dead blocks: the model is never reached", async () => {
    const client = new ScannerClient({ timeoutMs: 1000 }); // never started: the sidecar is dead
    let j = armed();
    let store = [j];
    let modelCalls = 0;
    const audits: string[] = [];
    const sched = new JobScheduler({
      lanes: async () => [{ id: "L1", name: "lane-a", cwd: "/tmp", model: "m", status: "idle", autoApprove: false }],
      laneBusy: () => false,
      // The lane's turn: the pre hook gate runs in-process before any model/tool call, as fleet.prompt does.
      prompt: async (_lane, text, sink) => {
        const d = await scanAndDecide(client, text);
        if (d.block) { sink({ type: "error", message: d.reason }); return; }
        modelCalls++;
      },
      recover: async () => ({ ok: false, reason: "unused" }),
      ledgerLookup: () => null,
      setAuto: () => {}, cancel: () => {},
      audit: (e) => { audits.push(String(e.outcome)); },
      now: () => AT_0258, exists: () => true,
      load: () => store, save: (s) => { store = s; },
    });
    const r = await wakeJob(j.id, { nonce: j.wakeNonce, now: AT_0258, trigger: "os" }, {
      load: () => store, running: () => sched.running(),
      fire: (job, fireAt, now) => sched.fire(job, fireAt, now),
      audit: () => {},
    });
    expect(r.ok).toBe(true);
    expect(modelCalls).toBe(0);
    j = store[0]!;
    expect(j.lastOutcome).toBe("error");
    expect(j.history[0]!.note ?? "").toContain("fail-closed");
    expect(audits).toContain("error");
  });
});

describe("OS task plans (golden)", () => {
  const exe = "/Applications/LUCID.app/Contents/MacOS/lucid";
  test("launchd: plist fires 02:58 and calls lucid job wake with no nonce on argv", () => {
    const j = armed();
    const p = wakeTaskPlan({ platform: "darwin", job: j, exe });
    expect(p.unitPath).toBe(`~/Library/LaunchAgents/com.techlead187.lucid.job.${j.id}.plist`);
    const t = p.unitText!;
    for (const a of [exe, "job", "wake", j.id, "--trigger", "os"]) expect(t).toContain(`<string>${a}</string>`);
    expect(t).not.toContain("--nonce");
    expect(t).not.toContain(j.wakeNonce!);
    expect(t).toMatch(/<key>Hour<\/key>\s*<integer>2<\/integer>/);
    expect(t).toMatch(/<key>Minute<\/key>\s*<integer>58<\/integer>/);
    expect(t).not.toContain(j.prompt);
    expect(p.register).toContain("launchctl bootstrap gui/");
    expect(p.remove).toContain("launchctl bootout gui/");
    expect(p.disable).toContain("launchctl");
  });
  test("systemd: user service + timer, OnCalendar 02:58, ExecStart is lucid job wake", () => {
    const j = armed();
    const p = wakeTaskPlan({ platform: "linux", job: j, exe: "/usr/bin/lucid" });
    const t = p.unitText!;
    expect(t).toContain(`lucid-job-${j.id}.service`);
    expect(t).toContain(`lucid-job-${j.id}.timer`);
    expect(t).toContain(`ExecStart=/usr/bin/lucid job wake ${j.id} --trigger os`);
    expect(t).not.toContain("--nonce");
    expect(t).not.toContain(j.wakeNonce!);
    expect(`${p.register}\n${p.disable}\n${p.remove}`).not.toContain(j.wakeNonce!);
    expect(t).toContain("02:58");
    expect(t).not.toContain("omp");
    expect(p.register).toContain(`systemctl --user enable --now lucid-job-${j.id}.timer`);
    expect(p.disable).toContain(`systemctl --user disable`);
    expect(p.remove).toContain(`lucid-job-${j.id}`);
  });
  test("Task Scheduler: schtasks /XML under the user, 02:58, calls lucid job wake", () => {
    const j = armed();
    const p = wakeTaskPlan({ platform: "win32", job: j, exe: "C:\\Program Files\\LUCID\\lucid.exe" });
    expect(p.register).toContain("System32\\schtasks.exe /Create");
    expect(p.register).toContain(`"LUCID Job ${j.id}"`);
    expect(p.register).toContain("/XML");
    expect(p.register).not.toContain("/TR");
    const t = p.unitText!;
    expect(t).toContain("C:\\Program Files\\LUCID\\lucid.exe");
    expect(t).toContain(`job wake ${j.id} --trigger os`);
    expect(t).toContain("T02:58:00");
    for (const s of [t, p.register, p.disable, p.remove]) { expect(s).not.toContain("--nonce"); expect(s).not.toContain(j.wakeNonce!); }
    expect(Object.values(p.argv!).flat().join(" ")).not.toContain(j.wakeNonce!);
    expect(p.register).not.toMatch(/\/RU\s+SYSTEM/i);
    expect(p.disable).toContain("/Change");
    expect(p.disable).toContain("/DISABLE");
    expect(p.remove).toContain("System32\\schtasks.exe /Delete");
  });
  test("a job without a nonce has no plan", () => {
    expect(() => wakeTaskPlan({ platform: "darwin", job: baseJob(), exe })).toThrow();
  });
  test("WAKE_LEAD_MS is two minutes", () => { expect(WAKE_LEAD_MS).toBe(120_000); });
});

describe("cloud templates call the same command", () => {
  for (const provider of ["azure", "aws", "gcp"] as const) {
    test(provider, () => {
      const t = cloudWakeTemplate(provider, { jobId: "job_wake1" });
      expect(t).toContain(`job wake job_wake1 --trigger ${provider}`);
      expect(t).not.toContain("--nonce");
      expect(t).not.toMatch(/\bomp\b/);
      expect(t).not.toMatch(/(secret|password|access[_-]?key)\s*[:=]/i);
    });
  }
});

// Replay, nonce and claim cases. Cases already pinned by job_wake_claims.test.ts and os_schedule.test.ts
// (tick-first double fire, edited/re-armed/disarmed/policy drops, CLI waiting/uiAttached, managed junk values) are not repeated.
describe("a claimed wake and the tick", () => {
  const AT_0300 = new Date(2026, 11, 7, 3, 0).getTime();
  function rig(store: ScheduledJob[]) {
    const prompts: string[] = [];
    const audits: string[] = [];
    const settled = Promise.withResolvers<void>();
    const lane = { id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input" as const, autoApprove: false };
    const sched = new JobScheduler({
      lanes: async () => [lane], laneBusy: () => false,
      prompt: async (id) => { prompts.push(id); settled.resolve(); },
      recover: async () => ({ ok: true, lane }), ledgerLookup: () => null, setAuto: () => {}, cancel: () => {},
      audit: (e) => { audits.push(`${e.outcome}: ${e.note ?? ""}`); if (e.outcome === "cancelled") settled.resolve(); },
      exists: () => true, now: () => AT_0300,
      load: () => store.map((j) => ({ ...j })), save: (js) => { store.splice(0, store.length, ...js); },
    });
    return { sched, prompts, audits, settled: settled.promise };
  }
  test("wake first, then the tick in the same minute: the job fires once", async () => {
    const store = [armed()];
    const r = rig(store);
    await r.sched.wake(store[0]!, AT_0300, AT_0300);
    await r.sched.tick(AT_0300); // the claimed job is skipped by the tick
    await r.settled;
    await r.sched.tick(AT_0300); // after the run, lastFireAt makes it not due again
    expect(r.prompts).toEqual(["lane-1"]);
  });
  const drops: [string, (s: ScheduledJob[]) => void, string][] = [
    ["suspended while waiting", (s) => { s[0] = { ...s[0]!, suspended: "folder gone" }; }, "suspended"],
    ["deleted while waiting", (s) => { s.splice(0, 1); }, "deleted"],
  ];
  for (const [name, change, note] of drops) {
    test(`claimed wake, job ${name}: nothing runs and the drop is audited`, async () => {
      const store = [armed()];
      const r = rig(store);
      await r.sched.wake(store[0]!, AT_0300, AT_0300);
      change(store);
      await r.settled;
      expect(r.prompts).toEqual([]);
      expect(r.audits.some((a) => a.startsWith("cancelled") && a.includes(note))).toBe(true);
    });
  }
});

describe("engine shutdown route (P-WAKE.1)", () => {
  test("only an engine the wake spawned, asked by the wake, with no window attached, stops", async () => {
    const { shutdownRefusal } = await import("./job_wake.ts");
    expect(shutdownRefusal({ client: "job-wake", attached: false, wakeSpawned: true })).toBeNull();
    expect(shutdownRefusal({ client: "job-wake", attached: false, wakeSpawned: false })?.status).toBe(403);
    expect(shutdownRefusal({ client: null, attached: false, wakeSpawned: true })?.status).toBe(403);
    expect(shutdownRefusal({ client: "job-wake", attached: true, wakeSpawned: true })?.status).toBe(409);
  });
});
