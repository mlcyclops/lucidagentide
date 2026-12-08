// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_os_task.test.ts - P-WAKE.1 (ADR-0483): the engine-start migration and reconcile of OS tasks against the
// store, and what a wake says about a job armed before P-WAKE.1.

import { describe, expect, test } from "bun:test";
import { armJob, armSnapshot, wakeVerdict } from "./job_wake.ts";
import { reconcileJobOsTasks, syncJobOsTask } from "./job_os_task.ts";
import type { WakeTaskAction } from "./os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";

const base = (id: string, over: Partial<ScheduledJob> = {}): ScheduledJob => ({ ...createJob({ name: id, target: { name: "l", cwd: "/tmp" }, prompt: "p", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, 0, id), ...over });

function run(jobs: ScheduledJob[], migrate: boolean) {
  const calls: [string, WakeTaskAction][] = [];
  const r = reconcileJobOsTasks(jobs, { migrate, platform: "darwin", arm: armJob, sync: (j, a) => { calls.push([j.id, a]); return { platform: "darwin", registered: a === "register" }; } });
  return { ...r, calls };
}

describe("engine start", () => {
  test("migration: a job armed before P-WAKE.1 is stamped (nonce + snapshot), no OS task until the user re-arms", () => {
    const legacy = base("job_old", { armed: true });
    const r = run([legacy, base("job_off")], true);
    expect(r.changed).toEqual(["job_old"]);
    expect(r.calls).toEqual([]);
    const j = r.jobs[0]!;
    expect(j.wakeNonce).toBeTruthy();
    expect(j.armedSnapshot).toBe(armSnapshot(j));
    expect(j.osTask).toEqual({ platform: "darwin", registered: false, reason: "re-arm to run while LUCID is closed" });
    // After the migration ran, the same shape is an edit, not a legacy job: nothing re-stamps it.
    expect(run([legacy], false).changed).toEqual([]);
  });
  test("reconcile: a disarmed or suspended job whose task still says registered is disabled", () => {
    const r = run([base("job_d", { osTask: { platform: "darwin", registered: true } }), base("job_s", { armed: true, suspended: "folder gone", osTask: { platform: "darwin", registered: true } }), armJob(base("job_ok"))], false);
    expect(r.calls).toEqual([["job_d", "disable"], ["job_s", "disable"]]);
    expect(r.jobs.map((j) => j.osTask?.registered)).toEqual([false, false, undefined]);
  });
});

test("a wake for an armed job with no nonce is refused `unarmed-legacy`, not `forged`", () => {
  const legacy = base("job_old", { armed: true });
  expect(wakeVerdict(legacy, { nonce: "x", now: 0, running: [] })).toEqual({ ok: false, reason: "unarmed-legacy" });
  const armed = armJob(base("job_new"));
  expect(wakeVerdict(armed, { nonce: "x", now: 0, running: [] })).toEqual({ ok: false, reason: "forged" });
});

test("a refused register names LUCID must stay open exactly once", () => {
  const job = { ...armJob(base("job_q")), cron: "*/15 * * * *" };
  const out = syncJobOsTask(job, "register", { platform: "darwin", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/x", exeArgs: [] }), apply: () => ({ ok: true, output: "" }) });
  expect(out.reason?.match(/must stay open/g)).toHaveLength(1);
  const failed = syncJobOsTask(armJob(base("job_r")), "register", { platform: "darwin", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/x", exeArgs: [] }), apply: () => ({ ok: false, output: "bootstrap failed: 5" }) });
  expect(failed.reason).toBe("bootstrap failed: 5; LUCID must stay open for this job");
});

describe("the store records the wake migration itself", () => {
  test("a legacy store migrates; once saved it never migrates again, and no side file can reset it", async () => {
    const { mkdtempSync, rmSync, writeFileSync, readdirSync } = await import("node:fs");
    const { tmpdir } = await import("node:os");
    const { join } = await import("node:path");
    const { loadJobs, saveJobs, wakeMigrationDue } = await import("./scheduled_jobs.ts");
    const dir = mkdtempSync(join(tmpdir(), "lucid-jobs-"));
    const prev = process.env.LUCID_SCHEDULED_JOBS_FILE;
    process.env.LUCID_SCHEDULED_JOBS_FILE = join(dir, "jobs.json");
    try {
      expect(wakeMigrationDue()).toBe(true); // no store yet
      writeFileSync(join(dir, "jobs.json"), JSON.stringify({ jobs: [base("job_old", { armed: true })] }), { mode: 0o600 });
      expect(wakeMigrationDue()).toBe(true);
      saveJobs(loadJobs());
      expect(wakeMigrationDue()).toBe(false);
      for (const f of readdirSync(dir)) if (f !== "jobs.json") rmSync(join(dir, f)); // deleting any side marker changes nothing
      expect(wakeMigrationDue()).toBe(false);
      // A tampered job (nonce and snapshot stripped) in a migrated store is not re-stamped: the wake stays refused.
      const tampered = loadJobs()[0]!;
      expect(run([tampered], wakeMigrationDue()).changed).toEqual([]);
      expect(wakeVerdict(tampered, { nonce: "x", now: 0, running: [] })).toEqual({ ok: false, reason: "unarmed-legacy" });
    } finally {
      if (prev === undefined) delete process.env.LUCID_SCHEDULED_JOBS_FILE; else process.env.LUCID_SCHEDULED_JOBS_FILE = prev;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
