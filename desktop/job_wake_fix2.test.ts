// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake_fix2.test.ts - P-WAKE.1 (ADR-0483) review round 2: the tick suspends an armed job edited outside
// the routes, a throw inside a claimed wake's timer never leaves the job running, a window counts as attached
// only from an authenticated API call and only for a while, a control character never reaches an OS task, and
// the cloud templates keep the LUCID user's HOME (so the CLI finds the nonce store).

import { describe, expect, test } from "bun:test";
import { JobScheduler, type JobSchedulerDeps } from "./job_scheduler.ts";
import { armJob, isUiHeartbeat, UI_ATTACH_TTL_MS, uiAttachedAt } from "./job_wake.ts";
import { cloudWakeTemplate, ScheduleRefusedError, wakeTaskPlan } from "./os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";

const T0 = new Date(2026, 11, 6, 12, 0).getTime();
const AT_0300 = new Date(2026, 11, 7, 3, 0).getTime();
const armed = (): ScheduledJob => armJob(createJob({ name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "go", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, T0, "job_fix2"), T0);

function rig(store: ScheduledJob[], over: Partial<JobSchedulerDeps> = {}) {
  const prompts: string[] = [];
  const audits: string[] = [];
  const sched = new JobScheduler({
    lanes: async () => [{ id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input", autoApprove: false }],
    laneBusy: () => false,
    prompt: async (id) => { prompts.push(id); },
    recover: async () => ({ ok: false, reason: "unused" }),
    ledgerLookup: () => null,
    setAuto: () => {},
    cancel: () => {},
    audit: (e) => { audits.push(`${e.outcome}${e.note ? `: ${e.note}` : ""}`); },
    exists: () => true,
    now: () => AT_0300,
    load: () => store.map((j) => ({ ...j })),
    save: (js) => { store.splice(0, store.length, ...js); },
    ...over,
  });
  return { sched, prompts, audits };
}

describe("the tick refuses an armed job edited outside the routes", () => {
  test("a prompt changed in the store: suspended, disarmed, audited, nothing runs", async () => {
    const store = [{ ...armed(), prompt: "rm -rf everything" }];
    const r = rig(store);
    await r.sched.tick(AT_0300);
    expect(r.prompts).toEqual([]);
    expect(store[0]!.armed).toBe(false);
    expect(store[0]!.suspended).toContain("changed outside LUCID");
    expect(r.audits.some((a) => a.startsWith("suspended") && a.includes("changed outside LUCID"))).toBe(true);
  });
  test("an unedited armed job still fires on the tick", async () => {
    const store = [armed()];
    const r = rig(store);
    await r.sched.tick(AT_0300);
    expect(r.prompts).toEqual(["lane-1"]);
    expect(store[0]!.suspended).toBeUndefined();
  });
});

describe("a claimed wake always releases its claim", () => {
  for (const [name, over] of [
    ["load throws", (threw: () => void) => ({ load: () => { threw(); throw new Error("store unreadable"); } })],
    ["audit throws", (threw: () => void) => ({ wakeAllowed: () => false, audit: () => { threw(); throw new Error("audit sink down"); } })],
  ] as [string, (threw: () => void) => Partial<JobSchedulerDeps>][]) {
    test(`${name}: the job is not left running`, async () => {
      const store = [armed()];
      const thrown = Promise.withResolvers<void>();
      const r = rig(store, over(() => thrown.resolve()));
      await r.sched.wake(store[0]!, AT_0300, AT_0300);
      expect(r.sched.running()).toEqual(["job_fix2"]);
      await thrown.promise; // the timer ran and threw inside; the release is a microtask after it
      await Promise.resolve();
      await Promise.resolve();
      expect(r.sched.running()).toEqual([]);
      expect(r.prompts).toEqual([]);
    });
  }
});

describe("a window is attached only through an authenticated API call, and only for a while", () => {
  test("a bare GET /app.js (no token) or any non-API path never counts", () => {
    expect(isUiHeartbeat("/app.js", false, null)).toBe(false);
    expect(isUiHeartbeat("/app.js", true, null)).toBe(false);
    expect(isUiHeartbeat("/api/jobs", false, null)).toBe(false);
  });
  test("the wake CLI's own token calls never count; the app's do", () => {
    expect(isUiHeartbeat("/api/jobs", true, "job-wake")).toBe(false);
    expect(isUiHeartbeat("/api/jobs/job_x/wake", true, "job-wake")).toBe(false);
    expect(isUiHeartbeat("/api/jobs", true, null)).toBe(true);
  });
  test("it expires without a heartbeat", () => {
    expect(uiAttachedAt(0, T0)).toBe(false);
    expect(uiAttachedAt(T0, T0 + 60_000)).toBe(true);
    expect(uiAttachedAt(T0, T0 + UI_ATTACH_TTL_MS + 1)).toBe(false);
  });
});

describe("no control character reaches an OS task", () => {
  for (const platform of ["darwin", "linux", "win32"] as const) {
    for (const bad of ["/opt/lucid\n[Service]", "/opt/lu\x00cid", "/opt/\tlucid"]) {
      test(`${platform}: exe ${JSON.stringify(bad)} is refused`, () => {
        expect(() => wakeTaskPlan({ platform, job: armed(), exe: bad })).toThrow(ScheduleRefusedError);
      });
    }
    test(`${platform}: a control character in exeArgs is refused`, () => {
      expect(() => wakeTaskPlan({ platform, job: armed(), exe: "/opt/lucid", exeArgs: ["--x\ny"] })).toThrow(ScheduleRefusedError);
    });
  }
});

test("cloud templates run as the LUCID user with that user's HOME (sudo -H)", () => {
  for (const p of ["aws", "gcp"] as const) {
    const t = cloudWakeTemplate(p, { jobId: "job_x" });
    expect(t).toMatch(/sudo -H -u \\?"\$LUCID_USER\\?"/);
  }
});
