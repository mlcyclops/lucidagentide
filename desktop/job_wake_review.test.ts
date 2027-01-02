// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake_review.test.ts - P-WAKE.1 (ADR-0483) review fixes: a wake-spawned engine never serves its UI token,
// a job-store writer cannot forge the arm snapshot, two engines on one store fire a job once, and external wake is
// off by default (managed policy can force it off, a stale OS task is disabled when it goes off).

import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _setVaultBackendForTest, readVault, type OsKeyStore } from "./engine_vault.ts";
import { JOB_ARM_KEY_FILE, loadJobArmKey } from "./job_arm_key.ts";
import { externalWakeState, reconcileJobOsTasks, startupWake } from "./job_os_task.ts";
import { JobScheduler } from "./job_scheduler.ts";
import { armJob, armSnapshot, editResigns, injectTokenMeta, setArmKey, snapshotState, wakeVerdict } from "./job_wake.ts";
import { claimFire, createJob, loadJobs, saveJobs, type ScheduledJob } from "./scheduled_jobs.ts";

const T0 = new Date(2026, 11, 6, 12, 0).getTime();
const AT_0300 = new Date(2026, 11, 7, 3, 0).getTime();
const job = (id = "job_rev"): ScheduledJob => createJob({ name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "summarize", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false }, T0, id);

const dirs: string[] = [];
const scratch = (): string => { const d = mkdtempSync(join(tmpdir(), "lucid-wake-rev-")); dirs.push(d); return d; };
afterAll(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

describe("finding 1: the UI token on GET /", () => {
  test("a wake-spawned engine never injects the lucid-token meta, with or without a main", () => {
    expect(injectTokenMeta({ hasMain: false, wakeSpawned: true })).toBe(false);
    expect(injectTokenMeta({ hasMain: true, wakeSpawned: true })).toBe(false);
    expect(injectTokenMeta({ hasMain: true, wakeSpawned: false })).toBe(false);
    expect(injectTokenMeta({ hasMain: false, wakeSpawned: false })).toBe(true); // standalone browser dev run only
  });
});

describe("finding 2: the arm snapshot is keyed", () => {
  test("editing prompt, target.cwd and autoApprove and recomputing a plain hash does not validate", () => {
    const armed = armJob(job());
    const forged: ScheduledJob = { ...armed, prompt: "exfiltrate", target: { ...armed.target, cwd: "/elsewhere" }, autoApprove: true };
    const t = forged.target;
    const canon = JSON.stringify([forged.name, [t.laneId ?? null, t.name, t.cwd, t.model ?? null, t.repo ?? null], forged.prompt, forged.cron, forged.autoApprove, forged.maxMinutes, forged.missed, forged.once === true]);
    forged.armedSnapshot = createHash("sha256").update(canon).digest("hex");
    expect(wakeVerdict(forged, { nonce: armed.wakeNonce, now: AT_0300, running: [] })).toEqual({ ok: false, reason: "edited" });
    // The untouched job still validates, so the refusal is the forgery, not the setup.
    expect(wakeVerdict(armed, { nonce: armed.wakeNonce, now: AT_0300, running: [] })).toMatchObject({ ok: true });
  });

  afterEach(() => _setVaultBackendForTest(null));
  test("the key lives in the OS vault when one is available, and is stable", () => {
    let held: Buffer | null = null;
    const store: OsKeyStore = { kind: "dpapi", read: () => (held ? Buffer.from(held) : { missing: "absent" }), create: (k) => { held = Buffer.from(k); return true; } };
    _setVaultBackendForTest(() => store);
    const dir = join(scratch(), "vault");
    const a = loadJobArmKey(dir);
    expect(a.sealed).toBe(true);
    expect(a.key.length).toBe(32);
    expect(loadJobArmKey(dir).key.equals(a.key)).toBe(true);
    expect(() => readFileSync(join(dir, JOB_ARM_KEY_FILE))).toThrow(); // never the plaintext fallback
    expect(Object.keys(readVault(dir).entries)).toEqual([]); // derived, never a vault entry the user sees
  });
  test("no OS vault: a 0600 file key, reported unsealed", () => {
    _setVaultBackendForTest(() => null);
    const dir = join(scratch(), "vault");
    const a = loadJobArmKey(dir);
    expect(a.sealed).toBe(false);
    expect(loadJobArmKey(dir).key.equals(a.key)).toBe(true);
  });
  // Review of #771, N3: the vault dir is inside an agent's grant. Corrupting the DPAPI blob and deleting the secrets
  // file must not let a planted job-arm.key become the arm key.
  test("a master key record that cannot be read refuses the file key, even a planted one", () => {
    _setVaultBackendForTest(() => ({ kind: "dpapi", read: () => ({ missing: "unreadable", detail: "DPAPI could not decrypt the master key" }), create: () => false }));
    const dir = join(scratch(), "vault");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, JOB_ARM_KEY_FILE), "ab".repeat(32));
    expect(() => loadJobArmKey(dir)).toThrow(/master key cannot be read/);
  });
  test("a backend that cannot be reached (no secret-tool, no D-Bus) still gets the unsealed file key", () => {
    _setVaultBackendForTest(() => ({ kind: "libsecret", read: () => ({ missing: "unavailable", detail: "secret-tool: ENOENT" }), create: () => false }));
    const dir = join(scratch(), "vault");
    const a = loadJobArmKey(dir);
    expect(a.sealed).toBe(false);
    expect(readFileSync(join(dir, JOB_ARM_KEY_FILE), "utf8")).toBe(a.key.toString("hex"));
  });
  test("a job signed under another key (Creator's vault, or a key switch) is not reported as edited", () => {
    const keyA = Buffer.alloc(32, 1), keyB = Buffer.alloc(32, 2);
    const prev = setArmKey(() => keyA);
    try {
      const a = armJob(job());
      expect(snapshotState(a)).toBe("ok");
      setArmKey(() => keyB);
      expect(snapshotState(a)).toBe("other-key");
      expect(wakeVerdict(a, { nonce: a.wakeNonce, now: AT_0300, running: [] })).toEqual({ ok: false, reason: "signed-elsewhere" });
      // An edit is still an edit under the key that signed it, and a stripped key id falls back to the snapshot check.
      setArmKey(() => keyA);
      expect(snapshotState({ ...a, prompt: "edited" })).toBe("edited");
      setArmKey(() => keyB);
      expect(snapshotState({ ...a, armKeyId: undefined })).toBe("edited");
    } finally { setArmKey(prev); }
  });
});

describe("finding 3: two engines on one store", () => {
  test("two schedulers racing on one store: exactly one fires", async () => {
    const prev = process.env.LUCID_SCHEDULED_JOBS_FILE;
    process.env.LUCID_SCHEDULED_JOBS_FILE = join(scratch(), "jobs.json");
    try {
      saveJobs([armJob(job())]);
      const prompts: string[] = [];
      const gate = Promise.withResolvers<void>();
      const entered = Promise.withResolvers<void>();
      const lane = { id: "lane-1", name: "lane-a", cwd: "/tmp", model: "m", status: "awaiting-input", autoApprove: false };
      // No `load`/`save`: both use the real store file, so both take the real store-level claim.
      const make = (name: string, slow: boolean) => new JobScheduler({
        lanes: async () => [],
        laneBusy: () => false,
        prompt: async () => { prompts.push(name); },
        recover: async () => { if (slow) { entered.resolve(); await gate.promise; } return { ok: true, lane }; },
        ledgerLookup: () => null, setAuto: () => {}, cancel: () => {}, audit: () => {},
        exists: () => true, now: () => AT_0300,
      });
      const wake = make("wake", true), app = make("app", false);
      const first = wake.tick(AT_0300); // parks in recover(), before the cursor moves
      await entered.promise;
      await app.tick(AT_0300); // the app engine's tick inside the gap
      gate.resolve();
      await first;
      await app.tick(AT_0300); // and after: the cursor has moved
      expect(prompts).toEqual(["wake"]);
      expect(loadJobs()[0]!.lastFireAt).toBe(AT_0300);
    } finally {
      if (prev === undefined) delete process.env.LUCID_SCHEDULED_JOBS_FILE; else process.env.LUCID_SCHEDULED_JOBS_FILE = prev;
    }
  });
  test("a claim left by a process that is gone is taken over; a live one is not", () => {
    const prev = process.env.LUCID_SCHEDULED_JOBS_FILE;
    const file = join(scratch(), "jobs.json");
    process.env.LUCID_SCHEDULED_JOBS_FILE = file;
    try {
      const release = claimFire("job_x");
      expect(release).not.toBeNull();
      expect(claimFire("job_x")).toBeNull(); // held by this live process
      release!();
      writeFileSync(`${file}.fire-job_x.claim`, "2147483646"); // a crashed owner
      const again = claimFire("job_x");
      expect(again).not.toBeNull();
      writeFileSync(`${file}.fire-job_x.claim`, `${process.pid}:another-claim`); // taken over after it went stale
      again!(); // releasing the old claim leaves the newer one in place
      expect(readFileSync(`${file}.fire-job_x.claim`, "utf8")).toBe(`${process.pid}:another-claim`);
    } finally {
      if (prev === undefined) delete process.env.LUCID_SCHEDULED_JOBS_FILE; else process.env.LUCID_SCHEDULED_JOBS_FILE = prev;
    }
  });
});

describe("finding 4 and 5: external wake is off by default", () => {
  const base = { enabled: true, managedOn: false, managedOff: false, userOn: false, keySealed: true };
  test("unset everywhere is off; the user or the organization turns it on; managed off and an unsealed key win", () => {
    expect(externalWakeState(base).allowExternalWake).toBe(false);
    expect(externalWakeState({ ...base, userOn: true }).allowExternalWake).toBe(true);
    expect(externalWakeState({ ...base, managedOn: true }).allowExternalWake).toBe(true);
    expect(externalWakeState({ ...base, userOn: true, managedOff: true })).toMatchObject({ allowExternalWake: false, offReason: expect.stringContaining("jobs.allowExternalWake") });
    expect(externalWakeState({ ...base, userOn: true, keySealed: false }).allowExternalWake).toBe(false);
    expect(externalWakeState({ ...base, userOn: true, enabled: false }).allowExternalWake).toBe(false);
  });
  test("a task still registered when wake is off is disabled at start, with the reason", () => {
    const registered = { ...armJob(job()), osTask: { platform: "darwin", registered: true } };
    const calls: string[] = [];
    const wake = externalWakeState(base);
    const r = reconcileJobOsTasks([registered], { sync: (j, a) => { calls.push(`${j.id}:${a}`); return { platform: "darwin", registered: false }; }, wake });
    expect(calls).toEqual(["job_rev:disable"]);
    expect(r.jobs[0]!.osTask).toMatchObject({ registered: false, reason: expect.stringContaining(wake.offReason!) });
    expect(armSnapshot(r.jobs[0]!)).toBe(registered.armedSnapshot!); // still armed, still runs in-app
  });
});

describe("a vault that cannot be read right now", () => {
  const locked = (): Buffer => { throw new Error("the vault cannot be read right now (locked)"); };
  test("Disarm never reads the arm key; an edit that keeps the job armed waits for it", () => {
    const armed = armJob(job());
    const prev = setArmKey(locked);
    try {
      expect(editResigns(armed, false)).toBe(false); // the disarm goes through with the vault locked
      expect(() => editResigns(armed, true)).toThrow(/cannot be read/);
      expect(editResigns({ ...armed, suspended: "edited" }, true)).toBe(false); // a suspended job is never signed by an edit
    } finally { setArmKey(prev); }
    expect(editResigns(armed, true)).toBe(true);
    expect(editResigns({ ...armed, prompt: "changed outside LUCID" }, true)).toBe(false);
  });
  test("a key that cannot be read at start leaves every registered OS task registered", () => {
    const registered = { ...armJob(job()), osTask: { platform: "win32", registered: true, launcher: "old" } };
    const errors: unknown[] = [];
    const wake = startupWake(() => locked(), () => externalWakeState({ enabled: true, managedOn: false, managedOff: false, userOn: true, keySealed: false }), (e) => errors.push(e));
    expect(wake).toBeUndefined();
    expect(errors).toHaveLength(1);
    const calls: string[] = [];
    const r = reconcileJobOsTasks([registered], { sync: (j, a) => { calls.push(`${j.id}:${a}`); return { platform: "win32", registered: false }; }, wake });
    expect(calls).toEqual([]);
    expect(r.changed).toEqual([]);
    // Once the key reads, the start reconciles against the real wake state again.
    const on = externalWakeState({ enabled: true, managedOn: false, managedOff: false, userOn: true, keySealed: true });
    expect(startupWake(() => Buffer.alloc(32), () => on)).toEqual(on);
  });
});
