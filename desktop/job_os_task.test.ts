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
  const r = reconcileJobOsTasks(jobs, { migrate, arm: armJob, sync: (j, a) => { calls.push([j.id, a]); return { platform: "darwin", registered: a === "register" }; } });
  return { ...r, calls };
}

describe("engine start", () => {
  test("migration: a job armed before P-WAKE.1 is stamped (nonce + snapshot) and its task registered, once", () => {
    const legacy = base("job_old", { armed: true });
    const r = run([legacy, base("job_off")], true);
    expect(r.changed).toEqual(["job_old"]);
    expect(r.calls).toEqual([["job_old", "register"]]);
    const j = r.jobs[0]!;
    expect(j.wakeNonce).toBeTruthy();
    expect(j.armedSnapshot).toBe(armSnapshot(j));
    expect(j.osTask?.registered).toBe(true);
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
