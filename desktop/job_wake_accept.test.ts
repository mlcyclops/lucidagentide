// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake_accept.test.ts - P-WAKE.1 (ADR-0483) acceptance tests from the owner review of PR #771
// (emertins, 2026-12-07). Seams named here are listed in the PR's test contract; each test fails on the
// pre-review head. Covers: disable/remove from the job id alone, a refused re-register tears the old task
// down, jobs.enabled false never registers, scheduler disarms reach the OS task, a missing snapshot counts as
// edited, jobs.enabled false refuses Run now, a failed register leaves no files, no WakeSystem in a user
// timer, schtasks by absolute path with windowsHide.

import { describe, expect, test } from "bun:test";
import { lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { JobScheduler, type JobSchedulerDeps } from "./job_scheduler.ts";
import { armJob } from "./job_wake.ts";
import { syncJobOsTask } from "./job_os_task.ts";
import { applyWakeTask, wakeTaskPlan, wakeTaskRemovalPlan, type WakeTaskAction, type WakeTaskPlan } from "./os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";

/** Entries of a dir, or [] when it does not exist: one read, no exists check before it (CodeQL js/file-system-race). */
function listOrEmpty(dir: string): string[] {
  try { return readdirSync(dir); } catch (e) { if ((e as NodeJS.ErrnoException).code === "ENOENT") return []; throw e; }
}

const T0 = new Date(2026, 11, 6, 12, 0).getTime();
const AT_0300 = new Date(2026, 11, 7, 3, 0).getTime();
const spec = { name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "go", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once" as const, once: false };
const armed = (over: Partial<typeof spec> = {}, id = "job_acc"): ScheduledJob => armJob(createJob({ ...spec, ...over }, T0, id));
const PLATFORMS = ["darwin", "linux", "win32"] as const;

function rig(store: ScheduledJob[], over: Partial<JobSchedulerDeps> = {}) {
  const prompts: string[] = [];
  const disarmed: string[] = [];
  const sched = new JobScheduler({
    lanes: async () => [{ id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input", autoApprove: false }],
    laneBusy: () => false,
    prompt: async (id) => { prompts.push(id); },
    recover: async () => ({ ok: false, reason: "unused" }),
    ledgerLookup: () => null,
    setAuto: () => {},
    cancel: () => {},
    audit: () => {},
    osDisarm: (job: ScheduledJob) => { disarmed.push(job.id); },
    exists: () => true,
    now: () => AT_0300,
    load: () => store.map((j) => ({ ...j })),
    save: (js) => { store.splice(0, store.length, ...js); },
    ...over,
  } as JobSchedulerDeps);
  return { sched, prompts, disarmed };
}

function osDeps(over: { enabled?: boolean; allowExternalWake?: boolean; platform?: "darwin" | "linux" | "win32" } = {}) {
  const calls: { action: WakeTaskAction; plan: WakeTaskPlan }[] = [];
  return {
    calls,
    deps: {
      platform: over.platform ?? "darwin",
      policy: () => ({ enabled: over.enabled ?? true, allowExternalWake: over.allowExternalWake ?? true }),
      launcher: () => ({ exe: "/opt/lucid/bin/lucid", exeArgs: [] }),
      apply: (plan: WakeTaskPlan, action: WakeTaskAction) => { calls.push({ action, plan }); return { ok: true, output: "" }; },
    },
  };
}

describe("disable and remove need only the job id (review: un-expressible cron left the task behind)", () => {
  for (const platform of PLATFORMS) {
    test(`${platform}: a removal plan exists for a job whose cron the OS cannot express`, () => {
      const job = { ...armed(), cron: "*/15 * * * *" };
      expect(() => wakeTaskPlan({ platform, job, exe: "/opt/lucid/bin/lucid" })).toThrow();
      const plan = wakeTaskRemovalPlan({ platform, jobId: job.id });
      expect(plan.disable).toContain(job.id);
      expect(plan.remove).toContain(job.id);
    });
  }
  test("syncJobOsTask disable and remove run for an un-expressible cron", () => {
    const job = { ...armed(), cron: "*/15 * * * *" };
    for (const action of ["disable", "remove"] as const) {
      const r = osDeps();
      const out = syncJobOsTask(job, action, r.deps);
      expect(r.calls.map((c) => c.action)).toEqual([action]);
      expect(r.calls[0]!.plan.remove).toContain(job.id);
      expect(out.registered).toBe(false);
    }
  });
  test("a refused re-register removes the existing task instead of leaving it on the old times", () => {
    const r = osDeps();
    const out = syncJobOsTask({ ...armed(), cron: "*/15 * * * *" }, "register", r.deps);
    expect(out.registered).toBe(false);
    expect(r.calls.map((c) => c.action)).toEqual(["remove"]);
  });
});

describe("managed jobs.enabled: false", () => {
  test("register is never applied and the job says why", () => {
    const r = osDeps({ enabled: false, allowExternalWake: true });
    const out = syncJobOsTask(armed(), "register", r.deps);
    expect(out.registered).toBe(false);
    expect(r.calls.filter((c) => c.action === "register")).toEqual([]);
    expect(out.reason ?? "").toMatch(/enabled|off/i);
  });
  test("Run now (a manual fire) runs nothing", async () => {
    const store = [armed()];
    const r = rig(store, { enabled: () => false });
    await r.sched.fire(store[0]!, AT_0300, AT_0300, true);
    expect(r.prompts).toEqual([]);
  });
});

describe("every scheduler disarm reaches the OS task (review: one-time and suspend left tasks firing)", () => {
  test("a one-time job, after its run", async () => {
    const store = [armed({ once: true })];
    const r = rig(store);
    await r.sched.tick(AT_0300);
    expect(r.prompts).toEqual(["lane-1"]);
    expect(store[0]!.armed).toBe(false);
    expect(r.disarmed).toEqual(["job_acc"]);
  });
  test("the folder-gone suspend", async () => {
    const store = [armed()];
    const r = rig(store, { exists: () => false });
    await r.sched.tick(AT_0300);
    expect(store[0]!.armed).toBe(false);
    expect(r.disarmed).toEqual(["job_acc"]);
  });
  test("the changed-outside-LUCID suspend", async () => {
    const store = [{ ...armed(), prompt: "edited in the file" }];
    const r = rig(store);
    await r.sched.tick(AT_0300);
    expect(store[0]!.armed).toBe(false);
    expect(r.disarmed).toEqual(["job_acc"]);
  });
});

describe("the tick fails closed like the wake", () => {
  test("an armed job with its snapshot deleted is treated as edited: suspended, nothing runs", async () => {
    const store = [{ ...armed(), armedSnapshot: undefined }];
    const r = rig(store);
    await r.sched.tick(AT_0300);
    expect(r.prompts).toEqual([]);
    expect(store[0]!.armed).toBe(false);
    expect(store[0]!.suspended).toBeTruthy();
  });
});

describe("OS task files and commands", () => {
  test("a linux user timer carries no WakeSystem (needs the system manager)", () => {
    const plan = wakeTaskPlan({ platform: "linux", job: armed(), exe: "/opt/lucid/bin/lucid" });
    expect(plan.unitText ?? "").not.toContain("WakeSystem");
  });
  test("schtasks is named by absolute System32 path, never resolved from PATH", () => {
    const plan = wakeTaskPlan({ platform: "win32", job: armed(), exe: "C:\\LUCID\\bin\\lucid.exe" });
    for (const a of ["register", "disable", "remove"] as const) {
      const cmd = plan.argv![a][0]!;
      expect(cmd).not.toBe("schtasks");
      expect(cmd).toMatch(/System32[\\/]schtasks\.exe$/i);
    }
  });
  test("applyWakeTask runs schtasks with windowsHide and a short timeout", () => {
    const plan = wakeTaskPlan({ platform: "win32", job: armed(), exe: "C:\\LUCID\\bin\\lucid.exe" });
    const seen: { cmd: string; opts: { windowsHide?: boolean; timeout?: number } }[] = [];
    const r = applyWakeTask(plan, "disable", {}, { run: (cmd, _args, opts) => { seen.push({ cmd, opts }); return { status: 0, stdout: "", stderr: "" }; } });
    expect(r.ok).toBe(true);
    expect(seen).toHaveLength(1);
    expect(seen[0]!.opts.windowsHide).toBe(true);
    expect(seen[0]!.opts.timeout ?? Infinity).toBeLessThanOrEqual(10_000);
  });
  test.skipIf(process.platform === "win32")("darwin: register replaces a planted plist symlink, never writes through it", () => {
    const home = mkdtempSync(join(tmpdir(), "lucid-wake-acc-"));
    try {
      const real = wakeTaskPlan({ platform: "darwin", job: armed(), exe: "/opt/lucid/bin/lucid" });
      const plan: WakeTaskPlan = { ...real, unitPath: real.unitPath!.replace("~", home) };
      const victim = join(home, "victim.txt");
      writeFileSync(victim, "keep");
      mkdirSync(join(plan.unitPath!, ".."), { recursive: true });
      symlinkSync(victim, plan.unitPath!);
      const r = applyWakeTask(plan, "register", {}, { run: () => ({ status: 0, stdout: "", stderr: "" }) });
      expect(r.ok).toBe(true);
      expect(readFileSync(victim, "utf8")).toBe("keep");
      expect(lstatSync(plan.unitPath!).isSymbolicLink()).toBe(false);
      expect(readFileSync(plan.unitPath!, "utf8")).toBe(plan.unitText!);
    } finally { rmSync(home, { recursive: true, force: true }); }
  });
  for (const platform of ["darwin", "linux"] as const) {
    test(`${platform}: a failed register leaves no unit files behind`, () => {
      const home = mkdtempSync(join(tmpdir(), "lucid-wake-acc-"));
      try {
        // Hermetic even on old code: unit paths point into the temp home and the command cannot succeed.
        const real = wakeTaskPlan({ platform, job: armed(), exe: "/opt/lucid/bin/lucid" });
        const plan: WakeTaskPlan = { ...real, register: "exit 1", unitPath: real.unitPath!.replace("~", home), unitText: real.unitText!.replaceAll("~/", `${home}/`) };
        const r = applyWakeTask(plan, "register", {}, { run: () => ({ status: 1, stdout: "", stderr: "bootstrap failed" }) });
        expect(r.ok).toBe(false);
        const dir = platform === "darwin" ? join(home, "Library", "LaunchAgents") : join(home, ".config", "systemd", "user");
        expect(listOrEmpty(dir)).toEqual([]);
      } finally { rmSync(home, { recursive: true, force: true }); }
    });
  }
});
