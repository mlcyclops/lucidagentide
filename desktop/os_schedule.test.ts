// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/os_schedule.test.ts - P-WAKE.1 (ADR-0483): OS task edge cases, cloud template files, the `lucid job`
// CLI and the managed jobs policy. The acceptance suite is desktop/job_wake.test.ts.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { armJob } from "./job_wake.ts";
import { applyWakeTask, cloudWakeTemplate, ScheduleRefusedError, wakeTaskPlan } from "./os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";
import { managedJobsPolicy } from "./managed_config.ts";
import { parseJobArgv, runJobCli } from "../harness/launcher/job_cli.ts";

const job = (cron: string): ScheduledJob => armJob(createJob({ name: "n", target: { name: "l", cwd: "/tmp" }, prompt: "p", cron, armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, 0, "job_x"));

describe("OS task shift", () => {
  test("a fire at :00 or :01 wakes in the previous hour", () => {
    const t = wakeTaskPlan({ platform: "linux", job: job("0,1 9 * * 1-5"), exe: "/usr/bin/lucid" }).unitText!;
    expect(t).toContain("OnCalendar=Mon,Tue,Wed,Thu,Fri *-*-* 08:58:00");
    expect(t).toContain("OnCalendar=Mon,Tue,Wed,Thu,Fri *-*-* 08:59:00");
  });
  test("midnight on every day wraps to 23:58", () => {
    expect(wakeTaskPlan({ platform: "linux", job: job("0 0 * * *"), exe: "/x" }).unitText).toContain("*-*-* 23:58:00");
  });
  test("midnight on restricted days is refused, never shifted to the wrong day", () => {
    expect(() => wakeTaskPlan({ platform: "darwin", job: job("0 0 * * 1"), exe: "/x" })).toThrow(ScheduleRefusedError);
  });
  test("more than 48 fires a day is refused", () => {
    expect(() => wakeTaskPlan({ platform: "darwin", job: job("*/15 * * * *"), exe: "/x" })).toThrow(ScheduleRefusedError);
  });
  test("launchd: a day-of-month OR weekday schedule keeps the OR rule as separate dicts", () => {
    const t = wakeTaskPlan({ platform: "darwin", job: job("30 4 1 * 1"), exe: "/x" }).unitText!;
    expect(t).toMatch(/<key>Day<\/key>\s*<integer>1<\/integer>\s*<key>Hour<\/key>\s*<integer>4<\/integer>\s*<key>Minute<\/key>\s*<integer>28<\/integer>/);
    expect(t).toMatch(/<key>Weekday<\/key>\s*<integer>1<\/integer>\s*<key>Hour<\/key>\s*<integer>4<\/integer>/);
  });
  test("Task Scheduler: weekly and monthly, several times a day refused", () => {
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3 * * 1,5"), exe: "C:\\l.exe" }).register).toContain("/SC WEEKLY /D MON,FRI /ST 02:58");
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3 15 6 *"), exe: "C:\\l.exe" }).register).toContain("/SC MONTHLY /D 15 /M JUN /ST 02:58");
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3 * * *"), exe: "C:\\l.exe" }).register).toContain(" /IT ");
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3 * * *"), exe: "C:\\l.exe", loggedOff: true }).note).toContain("password");
    expect(() => wakeTaskPlan({ platform: "win32", job: job("0 3,15 * * *"), exe: "C:\\l.exe" })).toThrow(ScheduleRefusedError);
  });
  test("the dev launcher (bun + lucid_acp.ts) rides before the subcommand", () => {
    const t = wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/bun", exeArgs: ["/r/harness/launcher/lucid_acp.ts"] }).unitText!;
    expect(t).toContain("ExecStart=/bun /r/harness/launcher/lucid_acp.ts job wake job_x --trigger os");
  });
  test("LUCID_JOB_OS_TASKS=0 runs nothing", () => {
    const plan = wakeTaskPlan({ platform: "darwin", job: job("0 3 * * *"), exe: "/x" });
    expect(applyWakeTask(plan, "register", { LUCID_JOB_OS_TASKS: "0" }).ok).toBe(false);
  });
});

test("shipped cloud template files are the generated templates", () => {
  const files = { azure: "azure-runbook.ps1", aws: "aws-ssm-document.json", gcp: "gcp-guest.sh" } as const;
  for (const [p, n] of Object.entries(files)) {
    expect(readFileSync(join(import.meta.dir, "..", "docs", "wake-templates", n), "utf8")).toBe(cloudWakeTemplate(p as keyof typeof files, { jobId: "REPLACE_JOB_ID", nonce: "REPLACE_NONCE" }));
  }
});

test("managed jobs policy: unset is today's behavior, junk fails closed", () => {
  expect(managedJobsPolicy(null)).toEqual({ enabled: true, allowExternalWake: true, allowLoggedOffWake: true, maxArmed: null });
  expect(managedJobsPolicy({ jobs: { enabled: false, allowExternalWake: "yes" as unknown as boolean, maxArmed: -1 } })).toEqual({ enabled: false, allowExternalWake: false, allowLoggedOffWake: true, maxArmed: 0 });
});

describe("lucid job wake", () => {
  test("argv", () => {
    expect(parseJobArgv(["wake", "job_x", "--trigger", "os", "--nonce", "N"])).toEqual({ id: "job_x", trigger: "os", nonce: "N" });
    expect(parseJobArgv(["wake"])).toBeNull();
    expect(parseJobArgv(["wake", "job_x", "--prompt", "rm"])).toBeNull();
  });
  test("refused wake exits 3; a started engine is stopped", async () => {
    let stopped = false;
    const calls: string[] = [];
    const code = await runJobCli(["wake", "job_x", "--nonce", "bad"], {}, {
      attach: async () => ({ engine: { port: 1, token: "t" }, stop: async () => { stopped = true; } }),
      fetch: (async (url: string, init?: RequestInit) => { calls.push(`${init?.method ?? "GET"} ${url}`); return Response.json({ ok: false, refused: "forged" }); }) as unknown as typeof fetch,
      out: () => {},
    });
    expect(code).toBe(3);
    expect(stopped).toBe(true);
    expect(calls).toEqual(["POST http://127.0.0.1:1/api/jobs/job_x/wake"]);
  });
  test("an accepted wake on an engine it started waits for the run, then stops it", async () => {
    let polls = 0, stopped = false;
    const code = await runJobCli(["wake", "job_x", "--nonce", "n"], {}, {
      attach: async () => ({ engine: { port: 1, token: "t" }, stop: async () => { stopped = true; } }),
      fetch: (async (url: string) => {
        if (url.endsWith("/wake")) return Response.json({ ok: true, data: { fireAt: 0 } });
        polls++;
        return Response.json({ ok: true, data: { running: polls < 3 ? ["job_x"] : [], jobs: [{ id: "job_x", maxMinutes: 30 }] } });
      }) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: () => {},
    });
    expect(code).toBe(0);
    expect(polls).toBe(3);
    expect(stopped).toBe(true);
  });
  test("no engine exits 1", async () => {
    expect(await runJobCli(["wake", "job_x"], {}, { attach: async () => null, out: () => {} })).toBe(1);
  });
});
