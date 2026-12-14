// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/os_schedule.win32.test.ts - P-WAKE.1 (ADR-0483): the Task Scheduler path run for real. On a Windows host
// (CI: the gate-windows job in .github/workflows/ci.yml runs every test on windows-latest) it registers a throwaway
// task from the task XML, reads it back with `schtasks /Query`, disables it, deletes it, and checks it is gone.
// Skipped elsewhere: no other OS has Task Scheduler.

import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { armJob } from "./job_wake.ts";
import { applyWakeTask, wakeTaskPlan, wakeTaskRemovalPlan } from "./os_schedule.ts";
import { createJob } from "./scheduled_jobs.ts";

test.skipIf(process.platform !== "win32")("Task Scheduler: register, query, disable, delete a throwaway task", () => {
  const id = `job_citest_${process.pid}`;
  const job = armJob(createJob({ name: "ci", target: { name: "l", cwd: "C:\\" }, prompt: "p", cron: "30 4 1 1 *", armed: false, autoApprove: false, maxMinutes: 5, missed: "skip", once: false }, Date.now(), id));
  // A harmless System32 exe as the launcher: the task never fires (04:28 on 1 January) and is deleted below.
  const exe = `${process.env.SystemRoot || "C:\\Windows"}\\System32\\whoami.exe`;
  const plan = wakeTaskPlan({ platform: "win32", job, exe });
  const control = wakeTaskRemovalPlan({ platform: "win32", jobId: id });
  const query = () => spawnSync(control.argv!.query![0]!, control.argv!.query!.slice(1), { encoding: "utf8", timeout: 10_000, windowsHide: true });
  try {
    const reg = applyWakeTask(plan, "register", {});
    expect(reg).toEqual({ ok: true, output: expect.any(String) });
    const q = query();
    expect(q.status).toBe(0);
    expect(q.stdout).toContain(`LUCID Job ${id}`);
    expect(q.stdout).toContain("conhost.exe");
    expect(applyWakeTask(control, "disable", {}).ok).toBe(true);
    expect(query().stdout).toMatch(/Disabled/i);
    expect(applyWakeTask(control, "remove", {}).ok).toBe(true);
    expect(query().status).not.toBe(0);
  } finally {
    applyWakeTask(control, "remove", {});
  }
}, 60_000);
