// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/scripts/demo_p_wake_1.ts
//
// P-WAKE.1 (ADR-0483): an OS or cloud scheduler wakes LUCID through one command that only fires armed jobs.
//   (a) refusals: unknown, disarmed, edited after arming, stale, forged, already running, managed off: each runs
//       nothing and leaves one audit row;
//   (b) a woken run with the scanner sidecar dead blocks in-process (the model is never reached);
//   (c) a second wake while the first is claimed reports already-running;
//   (d) OS task plans for launchd, systemd and Task Scheduler call `lucid job wake`, two minutes early, never omp;
//   (e) the cloud templates call the same command; (f) managed jobs policy.
// Live, opt-in (macOS, throwaway HOME, removed after):
//   LUCID_WAKE_LIVE_LAUNCHD=1  registers a launchd agent, reads it back with `launchctl print`, disables and removes it.
//   LUCID_WAKE_LIVE_ENGINE=1   with LUCID stopped, `lucid job wake` starts an isolated engine (LUCID_WAKE_PORT, default
//                              7888, fake agent), the job runs to ok, the engine stops; a disarmed job is refused.
//
// Run: bun run harness/scripts/demo_p_wake_1.ts

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { JobScheduler } from "../../desktop/job_scheduler.ts";
import { armJob, cloudWakeTemplate, wakeJob, wakeTaskPlan, type WakeRefusal } from "../../desktop/job_wake.ts";
import { managedJobsPolicy } from "../../desktop/managed_config.ts";
import { applyWakeTask } from "../../desktop/os_schedule.ts";
import { createJob, type ScheduledJob } from "../../desktop/scheduled_jobs.ts";
import { scanAndDecide } from "../security/gate.ts";
import { ScannerClient } from "../security/scanner_client.ts";
import { buildFakeOmp } from "../../desktop/scripts/demo_fake_omp.ts";

const fail = (m: string): never => { console.error(`FAIL: ${m}`); process.exit(1); };
const ok = (cond: boolean, m: string) => { if (!cond) fail(m); console.log(`  ok  ${m}`); };
const REPO = join(import.meta.dir, "..", "..");

console.log("== #ADR-0483 P-WAKE.1: external wake ==\n");
const T = new Date(2026, 11, 7, 2, 58).getTime();
const base = createJob({ name: "nightly", target: { name: "lane-a", cwd: "/tmp" }, prompt: "run the tests", cron: "0 3 * * *", armed: false, autoApprove: false, maxMinutes: 30, missed: "run-once", once: false, model: "", report: false }, T - 86_400_000, "job_demo");
const armed = armJob(base);

console.log("[a] refusals run nothing");
const cases: [string, ScheduledJob[], string, string | undefined, number, string[], boolean, WakeRefusal][] = [
  ["unknown job", [armed], "job_nope", armed.wakeNonce, T, [], true, "unknown"],
  ["disarmed job", [{ ...armed, armed: false }], armed.id, armed.wakeNonce, T, [], true, "disarmed"],
  ["edited after arming", [{ ...armed, prompt: "something else" }], armed.id, armed.wakeNonce, T, [], true, "edited"],
  ["stale trigger (noon)", [armed], armed.id, armed.wakeNonce, T + 9 * 3600_000, [], true, "stale"],
  ["forged nonce", [armed], armed.id, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", T, [], true, "forged"],
  ["already running", [armed], armed.id, armed.wakeNonce, T, [armed.id], true, "already-running"],
  ["managed allowExternalWake false", [armed], armed.id, armed.wakeNonce, T, [], false, "external-wake-disabled"],
];
for (const [name, jobs, id, nonce, now, running, allow, want] of cases) {
  let fired = 0;
  const audits: string[] = [];
  const r = await wakeJob(id, { nonce, now, trigger: "os", allowExternalWake: allow }, { load: () => jobs, running: () => running, fire: async () => { fired++; }, audit: (e) => { audits.push(e.outcome); } });
  ok(!r.ok && r.reason === want && fired === 0 && audits.join() === want, `${name}: refused ${want}, nothing fired, one audit row`);
}

console.log("\n[b] the gate runs in-process for the woken turn");
{
  const client = new ScannerClient({ timeoutMs: 1000 }); // never started: the sidecar is dead
  let store = [armed];
  let modelCalls = 0;
  const sched = new JobScheduler({
    lanes: async () => [{ id: "L1", name: "lane-a", cwd: "/tmp", model: "m", status: "idle", autoApprove: false }],
    laneBusy: () => false,
    prompt: async (_l, text, sink) => { const d = await scanAndDecide(client, text); if (d.block) { sink({ type: "error", message: d.reason }); return; } modelCalls++; },
    recover: async () => ({ ok: false }), ledgerLookup: () => null, setModel: async () => ({ ok: true }), setAuto: () => {}, cancel: () => {}, audit: () => {},
    now: () => T, exists: () => true, load: () => store, save: (s) => { store = s; },
  });
  const r = await wakeJob(armed.id, { nonce: armed.wakeNonce, now: T, trigger: "os" }, { load: () => store, running: () => sched.running(), fire: (j, at, n) => sched.fire(j, at, n), audit: () => {} });
  ok(r.ok && modelCalls === 0 && store[0]!.lastOutcome === "error" && (store[0]!.history[0]!.note ?? "").includes("fail-closed"), "sidecar dead: the woken run blocks fail-closed, the model is never reached");

  console.log("\n[c] a second wake while the first is claimed");
  store = [armed];
  const sched2 = new JobScheduler({ lanes: async () => [], laneBusy: () => false, prompt: async () => {}, recover: async () => ({ ok: false }), ledgerLookup: () => null, setModel: async () => ({ ok: true }), setAuto: () => {}, cancel: () => {}, audit: () => {}, now: () => T, exists: () => true, load: () => store, save: (s) => { store = s; } });
  const deps = { load: () => store, running: () => sched2.running(), fire: (j: ScheduledJob, at: number, n: number) => sched2.wake(j, at, n), audit: () => {} };
  const first = await wakeJob(armed.id, { nonce: armed.wakeNonce, now: T, trigger: "os" }, deps);
  const second = await wakeJob(armed.id, { nonce: armed.wakeNonce, now: T, trigger: "os" }, deps);
  ok(first.ok && !second.ok && second.reason === "already-running", "the first wake claims the job until its 03:00 fire; the second reports already-running");
}

console.log("\n[d] OS task plans");
for (const platform of ["darwin", "linux", "win32"] as const) {
  const p = wakeTaskPlan({ platform, job: armed, exe: platform === "win32" ? "C:\\LUCID\\lucid.exe" : "/opt/lucid/bin/lucid" });
  const text = `${p.register}\n${p.unitText ?? ""}`;
  ok(text.includes(armed.id) && !text.includes(armed.wakeNonce!) && /job/.test(text) && /\bomp\b/.test(text) === false && !text.includes(armed.prompt) && /02[:<]|<integer>2<\/integer>/.test(text), `${platform}: calls lucid job wake at 02:58 with no nonce on argv, no prompt and no omp`);
}

console.log("\n[e] cloud templates");
for (const provider of ["azure", "aws", "gcp"] as const) {
  const t = cloudWakeTemplate(provider, { jobId: "job_demo" });
  ok(t.includes(`job wake job_demo --trigger ${provider}`) && !/nonce/i.test(t), `${provider} template calls the same command and embeds no secret`);
}

console.log("\n[f] managed policy");
ok(managedJobsPolicy({ jobs: { allowExternalWake: false } }).externalWakeForcedOff, "jobs.allowExternalWake: false keeps jobs in-app (the user switch cannot turn it on)");
ok(!managedJobsPolicy(null).allowExternalWake && !managedJobsPolicy(null).externalWakeForcedOff, "unset jobs.allowExternalWake: off until the user turns it on");
ok(managedJobsPolicy({ jobs: { enabled: false } }).enabled === false, "jobs.enabled: false refuses arming and stops the scheduler");
ok(managedJobsPolicy({ jobs: { maxAutoTier: "T9" as never, lock: "no" as never, maxArmed: "3" as never } }).maxAutoTier === "T0" && managedJobsPolicy({ jobs: { lock: "no" as never } }).lock && managedJobsPolicy({ jobs: { maxArmed: "3" as never } }).maxArmed === 0, "junk maxAutoTier, lock and maxArmed fail closed (T0, locked, 0)");

if (process.env.LUCID_WAKE_LIVE_LAUNCHD === "1" && process.platform === "darwin") {
  console.log("\n[live] launchd, throwaway HOME");
  const home = mkdtempSync(join(tmpdir(), "p-wake-home-"));
  const prevHome = process.env.HOME;
  process.env.HOME = home;
  const job = armJob({ ...base, id: `job_demo_${process.pid}` });
  const plan = wakeTaskPlan({ platform: "darwin", job, exe: "/usr/bin/true" });
  const sh = (c: string) => spawnSync("/bin/sh", ["-c", c], { encoding: "utf8", env: { ...process.env, HOME: home } });
  try {
    const reg = applyWakeTask(plan, "register", { ...process.env, HOME: home });
    ok(reg.ok && sh(plan.query).status === 0, `registered and read back with launchctl print (${plan.unitPath})`);
    applyWakeTask(plan, "disable", { ...process.env, HOME: home });
    ok(sh(plan.query).status !== 0, "disarm: launchctl print no longer finds it");
    applyWakeTask(plan, "remove", { ...process.env, HOME: home });
    ok(!existsSync(join(home, "Library", "LaunchAgents", `com.techlead187.lucid.job.${job.id}.plist`)), "delete: the plist is gone");
  } finally {
    sh(`${plan.remove}; launchctl enable gui/$(id -u)/com.techlead187.lucid.job.${job.id}`);
    process.env.HOME = prevHome;
    rmSync(home, { recursive: true, force: true });
  }
}

if (process.env.LUCID_WAKE_LIVE_ENGINE === "1") {
  console.log(`\n[live] lucid job wake with LUCID stopped (isolated engine on ${process.env.LUCID_WAKE_PORT ?? "7888"}, fake agent)`);
  // A fresh private dir (mkdtemp, 0700) unless the caller names a root it owns; never a predictable shared /tmp path.
  const root = process.env.LUCID_WAKE_ROOT ? join(process.env.LUCID_WAKE_ROOT, "p-wake-live") : mkdtempSync(join(tmpdir(), "p-wake-live-"));
  if (process.env.LUCID_WAKE_ROOT) rmSync(root, { recursive: true, force: true });
  const home = join(root, "home"), data = join(root, "data"), ws = join(root, "ws");
  for (const d of [join(home, ".omp"), data, ws]) mkdirSync(d, { recursive: true });
  const shim = buildFakeOmp(join(root, "shim"), REPO);
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_)/i.test(k)) env[k] = v;
  const port = process.env.LUCID_WAKE_PORT ?? "7888";
  Object.assign(env, { HOME: home, USERPROFILE: home, PORT: port, LUCID_DATA_ROOT: data, LUCID_OMP_BIN: shim, LUCID_JOB_OS_TASKS: "0", LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json") });
  writeFileSync(env.LUCID_GUI_SETTINGS_FILE!, JSON.stringify({ workspace: ws }));
  const fireAt = new Date(Math.ceil((Date.now() + 90_000) / 60_000) * 60_000);
  const job = armJob(createJob({ name: "wake demo", target: { name: "wake-lane", cwd: ws }, prompt: "say hello", cron: `${fireAt.getMinutes()} ${fireAt.getHours()} * * *`, armed: false, autoApprove: false, maxMinutes: 5, missed: "run-once", once: false, model: "", report: false }, Date.now(), "job_live"));
  const store = join(home, ".omp", "lucid-scheduled-jobs.json");
  writeFileSync(store, JSON.stringify({ jobs: [job, { ...job, id: "job_live_off", armed: false }] }), { mode: 0o600 });
  // The CLI carries no nonce: it reads the job's own from the store, so the refusal shown live is a disarmed job.
  const wake = (id: string) => spawnSync(process.execPath, [join(REPO, "harness", "launcher", "lucid_acp.ts"), "job", "wake", id, "--trigger", "os"], { cwd: REPO, env, encoding: "utf8", timeout: 10 * 60_000 });
  const off = wake("job_live_off");
  ok(off.status === 3 && off.stdout.includes("disarmed"), "disarmed job: the CLI started the engine, the route refused it (exit 3)");
  console.log(`  ..  waking for the ${fireAt.toLocaleTimeString()} fire (waits for it)`);
  const r = wake(job.id);
  const after = (JSON.parse(readFileSync(store, "utf8")) as { jobs: ScheduledJob[] }).jobs[0]!;
  ok(r.status === 0 && after.lastOutcome === "ok", `armed job: the CLI started the engine and the run ended ok (${after.history[0]?.note ?? ""})`);
  const health = await fetch(`http://127.0.0.1:${port}/api/health`, { signal: AbortSignal.timeout(1500) }).then(() => true, () => false);
  ok(!health, "the engine the wake started is stopped after the run");
  const audit = spawnSync("grep", ["-rh", "wake \\[job_live", data, home], { encoding: "utf8" }).stdout;
  ok(audit.includes("disarmed") && audit.includes("woken"), "audit rows: disarmed and woken");
  rmSync(root, { recursive: true, force: true });
}

console.log("\nP-WAKE.1 demo: all checks passed");
