// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/os_schedule.test.ts - P-WAKE.1 (ADR-0483): OS task edge cases, cloud template files, the `lucid job`
// CLI and the managed jobs policy. The acceptance suite is desktop/job_wake.test.ts.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { armJob, WAKE_LEAD_MS } from "./job_wake.ts";
import { applyWakeTask, cloudWakeTemplate, LEAD_MIN, ScheduleRefusedError, wakeTaskPlan } from "./os_schedule.ts";
import { ScheduleRefusedError as MaintainerRefusal } from "../harness/maintainer/os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";
import { jobAutoAllowed, managedFleetMaxLanes, managedJobsPolicy } from "./managed_config.ts";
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
  test("Task Scheduler: a task XML with weekly, monthly and several-a-day triggers, run without a shell", () => {
    const weekly = wakeTaskPlan({ platform: "win32", job: job("0 3 * * 1,5"), exe: "C:\\l.exe", now: new Date(2026, 11, 7, 12, 0).getTime(), systemRoot: "C:\\Windows" });
    // StartBoundary is the first such time at or after registration (12:00 today -> 02:58 tomorrow), never in the past.
    expect(weekly.unitText).toContain("<StartBoundary>2026-12-08T02:58:00</StartBoundary>");
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3 * * 1,5"), exe: "C:\\l.exe", now: new Date(2026, 11, 7, 1, 0).getTime() }).unitText).toContain("<StartBoundary>2026-12-07T02:58:00</StartBoundary>");
    expect(weekly.unitText).toContain("<DaysOfWeek><Monday/><Friday/></DaysOfWeek>");
    expect(weekly.unitText).toContain("<LogonType>InteractiveToken</LogonType>");
    expect(weekly.unitText).toContain("<WakeToRun>true</WakeToRun>");
    expect(weekly.argv!.register).toEqual(["C:\\Windows\\System32\\schtasks.exe", "/Create", "/F", "/TN", "LUCID Job job_x", "/XML", "{task.xml}"]);
    expect(weekly.register).not.toMatch(/\/RP|\/RU|cmd\.exe|powershell/i);
    const monthly = wakeTaskPlan({ platform: "win32", job: job("0 3 15 6 *"), exe: "C:\\l.exe" }).unitText!;
    expect(monthly).toContain("<DaysOfMonth><Day>15</Day></DaysOfMonth><Months><June/></Months>");
    expect(wakeTaskPlan({ platform: "win32", job: job("0 3,15 * * *"), exe: "C:\\l.exe" }).unitText!.match(/<CalendarTrigger>/g)!.length).toBe(2);
    // cron's day-of-month OR weekday: one trigger for each
    expect(wakeTaskPlan({ platform: "win32", job: job("30 4 1 * 1"), exe: "C:\\l.exe" }).unitText!.match(/<CalendarTrigger>/g)!.length).toBe(2);
    expect(() => wakeTaskPlan({ platform: "win32", job: job("0 3 * 6 1"), exe: "C:\\l.exe" })).toThrow(ScheduleRefusedError);
  });
  test("Task Scheduler: a path with spaces and & is carried literally; % and quotes are refused", () => {
    const t = wakeTaskPlan({ platform: "win32", job: job("0 3 * * *"), exe: "C:\\Users\\Tom & Jerry\\LUCID\\lucid.exe", exeArgs: ["C:\\Program Files\\a&b\\lucid_acp.ts"] }).unitText!;
    // conhost --headless hosts the console launcher with no window; the launcher path is always quoted.
    expect(t).toMatch(/<Command>.*\\System32\\conhost\.exe<\/Command>/);
    expect(t).toContain("<Arguments>--headless &quot;C:\\Users\\Tom &amp; Jerry\\LUCID\\lucid.exe&quot; &quot;C:\\Program Files\\a&amp;b\\lucid_acp.ts&quot; job wake job_x --trigger os</Arguments>");
    expect(() => wakeTaskPlan({ platform: "win32", job: job("0 3 * * *"), exe: "C:\\100%\\lucid.exe" })).toThrow(ScheduleRefusedError);
    expect(() => wakeTaskPlan({ platform: "win32", job: job("0 3 * * *"), exe: "C:\\x\\lucid.exe", exeArgs: ['a"b'] })).toThrow(ScheduleRefusedError);
  });
  test("systemd: % and $ in a path are escaped in ExecStart; a % or backslash path gets no cron line", () => {
    const p = wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/home/t & j/100% $HOME/lucid" });
    expect(p.unitText).toContain('ExecStart="/home/t & j/100%% $$HOME/lucid" job wake job_x --trigger os');
    expect(p.note).not.toContain("job wake job_x");
    expect(p.note).toContain("(none: the command path holds % or a backslash");
    const b = wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/home/a\\%b/lucid" });
    expect(b.note).not.toContain("job wake job_x");
  });
  test("crontab: a plain path is printed verbatim, one line per slot", () => {
    const p = wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/home/t & j/lucid" });
    expect(p.note).toContain("\n58 2 * * * '/home/t & j/lucid' job wake job_x --trigger os");
  });
  test("no OS task carries the wake nonce on its command line", () => {
    const j = job("0 3 * * *");
    for (const platform of ["darwin", "linux", "win32"] as const) {
      const p = wakeTaskPlan({ platform, job: j, exe: platform === "win32" ? "C:\\l.exe" : "/x" });
      expect(`${p.register}${p.unitText}${p.note}`).not.toContain(j.wakeNonce!);
      expect(`${p.register}${p.unitText}`).not.toContain("--nonce");
    }
  });
  test("the dev launcher (bun + lucid_acp.ts) rides before the subcommand", () => {
    const t = wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/bun", exeArgs: ["/r/harness/launcher/lucid_acp.ts"] }).unitText!;
    expect(t).toContain("ExecStart=/bun /r/harness/launcher/lucid_acp.ts job wake job_x --trigger os");
  });
  test("the OS task lead is WAKE_LEAD_MS", () => {
    expect(LEAD_MIN * 60_000).toBe(WAKE_LEAD_MS);
  });
  test("one ScheduleRefusedError, shared with the maintainer, carrying a reason", () => {
    expect(ScheduleRefusedError).toBe(MaintainerRefusal);
    try { wakeTaskPlan({ platform: "darwin", job: job("*/15 * * * *"), exe: "/x" }); throw new Error("no refusal"); }
    catch (e) { expect((e as ScheduleRefusedError).reason).toBe("cadence-inexpressible"); }
  });
  test("a detached engine survives the CLI: AbandonProcessGroup (launchd), KillMode=process (systemd)", () => {
    expect(wakeTaskPlan({ platform: "darwin", job: job("0 3 * * *"), exe: "/x" }).unitText).toMatch(/<key>AbandonProcessGroup<\/key>\s*<true\/>/);
    expect(wakeTaskPlan({ platform: "linux", job: job("0 3 * * *"), exe: "/x" }).unitText).toContain("KillMode=process");
  });
  test("launchd re-register retries bootstrap once after the asynchronous bootout", () => {
    expect(wakeTaskPlan({ platform: "darwin", job: job("0 3 * * *"), exe: "/x" }).register).toMatch(/launchctl bootstrap .* \|\| \{ sleep 1; launchctl bootstrap /);
  });
  test("LUCID_JOB_OS_TASKS=0 runs nothing", () => {
    const plan = wakeTaskPlan({ platform: "darwin", job: job("0 3 * * *"), exe: "/x" });
    expect(applyWakeTask(plan, "register", { LUCID_JOB_OS_TASKS: "0" }).ok).toBe(false);
  });
});

test("shipped cloud template files are the generated templates, with no secret in them", () => {
  const files = { azure: "azure-runbook.ps1", aws: "aws-ssm-document.json", gcp: "gcp-guest.sh" } as const;
  for (const [p, n] of Object.entries(files)) {
    const t = readFileSync(join(import.meta.dir, "..", "docs", "wake-templates", n), "utf8");
    expect(t).toBe(cloudWakeTemplate(p as keyof typeof files, { jobId: "REPLACE_JOB_ID" }));
    expect(t).not.toMatch(/nonce/i);
  }
  // The id lands in a shell or PowerShell line: one that could break out of it is refused, as for an OS task.
  for (const p of Object.keys(files) as (keyof typeof files)[]) expect(() => cloudWakeTemplate(p, { jobId: "x; rm -rf ~" })).toThrow(/not safe/);
});

test("managed jobs policy: unset is today's behavior except external wake (off), every junk value fails closed", () => {
  expect(managedJobsPolicy(null)).toEqual({ enabled: true, allowExternalWake: false, externalWakeForcedOff: false, maxAutoTier: null, maxArmed: null, lock: false });
  expect(managedJobsPolicy({ jobs: { allowExternalWake: true } })).toMatchObject({ allowExternalWake: true, externalWakeForcedOff: false });
  expect(managedJobsPolicy({ jobs: { allowExternalWake: false } })).toMatchObject({ allowExternalWake: false, externalWakeForcedOff: true });
  expect(managedJobsPolicy({ jobs: { enabled: false, allowExternalWake: "yes" as never, maxArmed: -1, maxAutoTier: "high" as never, lock: "false" as never } }))
    .toEqual({ enabled: false, allowExternalWake: false, externalWakeForcedOff: true, maxAutoTier: "T0", maxArmed: 0, lock: true });
  expect(managedJobsPolicy({ jobs: { maxArmed: "3" as never, lock: 0 as never } })).toMatchObject({ maxArmed: 0, lock: true });
  expect(managedJobsPolicy({ jobs: { maxArmed: 2.7, lock: false, maxAutoTier: "T2" } })).toMatchObject({ maxArmed: 2, lock: false, maxAutoTier: "T2" });
  expect(managedJobsPolicy({ jobs: "off" as never })).toEqual(managedJobsPolicy(null));
});

test("jobs.maxAutoTier: lane auto-approve only under no ceiling or T4; the lower of jobs and loop wins", () => {
  expect(jobAutoAllowed(null)).toBe(true);
  expect(jobAutoAllowed({ jobs: { maxAutoTier: "T4" } })).toBe(true);
  expect(jobAutoAllowed({ jobs: { maxAutoTier: "T3" } })).toBe(false);
  expect(jobAutoAllowed({ jobs: { maxAutoTier: "nope" as never } })).toBe(false);
  expect(jobAutoAllowed({ jobs: { maxAutoTier: "T4" }, security: { loop: { maxAutoTier: "T1" } } })).toBe(false);
  expect(jobAutoAllowed({ security: { loop: { maxAutoTier: "T2" } } })).toBe(false);
});

test("fleet.maxLanes: unset is no cap, junk fails closed to 0", () => {
  expect(managedFleetMaxLanes(null)).toBeNull();
  expect(managedFleetMaxLanes({ fleet: { maxLanes: 3 } })).toBe(3);
  expect(managedFleetMaxLanes({ fleet: { maxLanes: "3" as never } })).toBe(0);
  expect(managedFleetMaxLanes({ fleet: { maxLanes: -2 } })).toBe(0);
  expect(managedFleetMaxLanes({ fleet: { maxLanes: Number.NaN } })).toBe(0);
});

describe("lucid job wake", () => {
  type Poll = { running?: string[]; uiAttached?: boolean; jobs?: { id: string; maxMinutes?: number; lastOutcome?: string }[] };
  async function cli(poll: (n: number) => Poll, opts: { refused?: boolean; now?: () => number } = {}) {
    const r = { polls: 0, stopped: false, posted: [] as unknown[] };
    const code = await runJobCli(["wake", "job_x", "--trigger", "os"], {}, {
      engines: async function* () { yield { engine: { port: 1, token: "t" }, stop: async () => { r.stopped = true; } }; },
      nonce: (id) => (id === "job_x" ? "STORE_NONCE" : undefined),
      fetch: (async (url: string, init?: RequestInit) => {
        if (url.endsWith("/wake")) { r.posted.push(JSON.parse(String(init?.body))); return Response.json(opts.refused ? { ok: false, refused: "forged" } : { ok: true, data: { fireAt: 0 } }); }
        return Response.json({ ok: true, data: poll(++r.polls) });
      }) as unknown as typeof fetch,
      sleep: async () => {}, now: opts.now ?? (() => 0), out: () => {},
    });
    return { code, ...r };
  }
  test("argv: id and trigger only; a --nonce on argv is a usage error", () => {
    expect(parseJobArgv(["wake", "job_x", "--trigger", "os"])).toEqual({ id: "job_x", trigger: "os" });
    expect(parseJobArgv(["wake", "job_x", "--trigger", "os", "--nonce", "N"])).toBeNull();
    expect(parseJobArgv(["wake"])).toBeNull();
    expect(parseJobArgv(["wake", "job_x", "--prompt", "rm"])).toBeNull();
  });
  test("refused wake exits 3; a started engine is stopped; the nonce came from the store", async () => {
    const r = await cli(() => ({}), { refused: true });
    expect(r.code).toBe(3);
    expect(r.stopped).toBe(true);
    expect(r.polls).toBe(0);
    expect(r.posted).toEqual([{ trigger: "os", nonce: "STORE_NONCE" }]);
  });
  test("an accepted wake on an engine it started waits for the run, then stops it", async () => {
    const r = await cli((n) => ({ running: n < 3 ? ["job_x"] : [], jobs: [{ id: "job_x", maxMinutes: 30 }] }));
    expect(r.code).toBe(0);
    expect(r.polls).toBe(3);
    expect(r.stopped).toBe(true);
  });
  test("a run waiting for a busy lane keeps the engine up until it runs", async () => {
    const r = await cli((n) => ({ running: n === 4 ? ["job_x"] : [], jobs: [{ id: "job_x", maxMinutes: 30, lastOutcome: n < 4 ? "waiting" : "ok" }] }));
    expect(r.polls).toBe(5);
    expect(r.stopped).toBe(true);
  });
  test("a run waiting past maxMinutes stops the engine", async () => {
    let t = 0;
    const r = await cli(() => { t += 10 * 60_000; return { running: [], jobs: [{ id: "job_x", maxMinutes: 30, lastOutcome: "waiting" }] }; }, { now: () => t });
    expect(r.stopped).toBe(true);
    expect(r.polls).toBe(4); // 40 min > the 30 + 5 min cap after the fire
  });
  test("a window that attached to the engine keeps it running", async () => {
    const r = await cli((n) => ({ running: ["job_x"], uiAttached: n >= 2, jobs: [{ id: "job_x", maxMinutes: 30 }] }));
    expect(r.code).toBe(0);
    expect(r.polls).toBe(2);
    expect(r.stopped).toBe(false);
  });
  test("no engine exits 1", async () => {
    expect(await runJobCli(["wake", "job_x"], {}, { engines: async function* () {}, nonce: () => undefined, out: () => {} })).toBe(1);
  });
  // Review of #771, N4: the job store is shared, the arm key is per engine. With the Creator open and the Agent
  // closed, the Creator answers first for an Agent job; the wake must go on to the Agent's engine (started here).
  test("an engine that says the job is not its own passes the wake on; a started engine that takes it runs it", async () => {
    const asked: number[] = [];
    const stopped: number[] = [];
    let started = false;
    const outs: string[] = [];
    const code = await runJobCli(["wake", "job_x"], {}, {
      engines: async function* () {
        yield { engine: { port: 1, token: "creator" }, stop: null };
        yield { engine: { port: 2, token: "creator-5401" }, stop: null };
        started = true;
        yield { engine: { port: 3, token: "agent" }, stop: async () => { stopped.push(3); } };
      },
      nonce: () => "N",
      fetch: (async (url: string) => {
        const port = Number(/127\.0\.0\.1:(\d+)/.exec(url)![1]);
        if (url.endsWith("/wake")) {
          asked.push(port);
          if (port === 1) return Response.json({ ok: false, refused: "signed-elsewhere" });
          if (port === 2) return Response.json({ ok: false, refused: "external-wake-disabled" });
          return Response.json({ ok: true, data: { fireAt: 0 } });
        }
        return Response.json({ ok: true, data: { running: [], jobs: [{ id: "job_x", lastOutcome: "ok" }] } });
      }) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: (l) => outs.push(l),
    });
    expect(code).toBe(0);
    expect(asked).toEqual([1, 2, 3]);
    expect(started).toBe(true);
    expect(stopped).toEqual([3]);
    expect(outs[0]).toContain("\"ok\":true");
  });
  test("any other refusal ends the wake there: the next engine is never found or started", async () => {
    let started = false;
    const stopped: number[] = [];
    const code = await runJobCli(["wake", "job_x"], {}, {
      engines: async function* () {
        yield { engine: { port: 1, token: "a" }, stop: async () => { stopped.push(1); } };
        started = true;
        yield { engine: { port: 2, token: "b" }, stop: null };
      },
      nonce: () => "N",
      fetch: (async () => Response.json({ ok: false, refused: "edited" })) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: () => {},
    });
    expect(code).toBe(3);
    expect(started).toBe(false);
    expect(stopped).toEqual([1]);
  });
  test("every engine says not its own: exit 3 with the last refusal, and a started one is stopped", async () => {
    const stopped: number[] = [];
    const outs: string[] = [];
    const code = await runJobCli(["wake", "job_x"], {}, {
      engines: async function* () {
        yield { engine: { port: 1, token: "a" }, stop: null };
        yield { engine: { port: 2, token: "b" }, stop: async () => { stopped.push(2); } };
      },
      nonce: () => "N",
      fetch: (async () => Response.json({ ok: false, refused: "signed-elsewhere" })) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: (l) => outs.push(l),
    });
    expect(code).toBe(3);
    expect(stopped).toEqual([2]);
    expect(outs).toEqual([JSON.stringify({ ok: false, refused: "signed-elsewhere" })]);
  });
});
