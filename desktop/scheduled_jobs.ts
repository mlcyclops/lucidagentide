// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scheduled_jobs.ts - P-SCHED.1 (ADR-0443 decisions 1-3): scheduled jobs that wake a Fleet LANE
// while the operator is away. The model, its validation, the per-user JSON store, and the PURE "is it
// due / was it missed" math. The timer and the lane wake live in job_scheduler.ts; the routes in dev.ts.
//
// A job is a lane target (which lane, by id when it is live and by its recorded name + folder when it is
// not), a prompt, a five-field cron (the sheet builds it from daily / weekly pickers; cron.ts evaluates
// it in local time), and the unattended knobs: `armed` (jobs are created DISARMED, ADR-0047's rule),
// `autoApprove` (applied for the run and restored after, so a lane left in ask-mode never silently
// becomes auto-mode forever), `maxMinutes` (the run is canceled past it), `missed` (what to do with a
// fire that fell in a sleep: run once within the grace window, or skip).
//
// Store: `~/.omp/lucid-scheduled-jobs.json` (the sandbox_grants.ts pattern: 0600, fail-safe reads, the
// agent's loopback token never reaches the routes that write it). Jobs reference lanes across workspaces,
// so the store is per user, not per workspace (P-GOAL.5's goal automations stay per workspace).

import { mustOwn, owns } from "./engine_owners.ts";
import { randomBytes } from "node:crypto";
import { closeSync, fchmodSync, fstatSync, linkSync, mkdirSync, openSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { nextFire, parseCron } from "./cron.ts";
import type { RepoView } from "./repo_identity.ts";

export type MissedPolicy = "run-once" | "skip";
export type RunOutcome = "ok" | "error" | "timeout" | "interrupted" | "waiting" | "suspended" | "cancelled";

export interface JobTarget {
  /** The lane's id when it was live at creation (may be gone later). */
  laneId?: string;
  /** The lane's name and folder, the durable identity the ledger recovers by. */
  name: string;
  cwd: string;
  /** The lane's model at creation; a recovered lane is spawned with it. */
  model?: string;
  /** Display only: the repo's remote or folder basename. */
  repo?: string;
}

export interface JobRun {
  startedAt: number;
  endedAt?: number;
  outcome: RunOutcome;
  laneId?: string;
  sessionId?: string;
  note?: string;
  /** P-SCHED.REPORT1 (ADR-0860): the absolute path of this run's HTML report, when one was written. */
  report?: string;
}

export interface ScheduledJob {
  id: string;
  name: string;
  target: JobTarget;
  prompt: string;
  cron: string;
  armed: boolean;
  autoApprove: boolean;
  maxMinutes: number;
  missed: MissedPolicy;
  /** P-SCHED.AGENT1: a one-time run on a date: the scheduler disarms the job once it acts on that fire. */
  once?: boolean;
  /** P-SCHED.MODEL1 (ADR-0860): the model the user picked for this job. Empty or absent: whatever model the agent has. */
  model?: string;
  /** P-SCHED.REPORT1: write an HTML report of each run and open it in the browser. */
  report?: boolean;
  createdAt: number;
  /** The last fire the scheduler ACTED on (started, skipped, or suspended), as the scheduled instant. */
  lastFireAt?: number;
  lastRunAt?: number;
  lastOutcome?: RunOutcome;
  /** Why the job was suspended (disarmed by the scheduler), if it was. */
  suspended?: string;
  /** P-WAKE.1 (ADR-0483): minted at arm time and kept only in this 0600 store; `lucid job wake` reads it from here
   *  (never from the OS task's command line), and a wake must present it. */
  wakeNonce?: string;
  /** P-WAKE.1: armSnapshot() when armed; a wake is refused once the job was edited after arming. */
  armedSnapshot?: string;
  /** P-WAKE.1: the one-way id of the key that signed `armedSnapshot` (job_wake.ts armKeyId), so a job signed under
   *  another LUCID's key is skipped rather than suspended as edited. */
  armKeyId?: string;
  /** P-WAKE.1: the job's OS task. `registered: false` with a reason means LUCID must stay open for it. `launcher`: the
   *  command line the task was registered with (job_os_task.ts launcherKey), so engine start re-registers a moved one.
   *  `owner`: the install that registered it, when that install has a name (job_os_task.ts OsTaskDeps.owner). */
  osTask?: { platform: string; registered: boolean; reason?: string; launcher?: string; owner?: string };
  history: JobRun[];
}

export interface JobSpec {
  name: string;
  target: JobTarget;
  prompt: string;
  cron: string;
  armed?: boolean;
  autoApprove?: boolean;
  maxMinutes?: number;
  missed?: MissedPolicy;
  once?: boolean;
  model?: string;
  report?: boolean;
}

export const HISTORY_MAX = 50;
/** P-SCHED.AGENT1: a one-time run is a date and a time, at most this far ahead (cron has no year, so a date more than
 *  a year out would fire on its earlier anniversary). */
export const ONCE_MAX_AHEAD_MS = 366 * 86_400_000;
export const MISSED_GRACE_MS = 2 * 3600_000;
export const MAX_MINUTES_DEFAULT = 60;
export const MAX_MINUTES_CAP = 12 * 60;

/** PURE: validate + normalize what the sheet / API sent. A reason instead of a job for anything that
 *  must not arm: no name, no prompt, no folder, a cron that does not parse or never fires. */
export function normalizeJobSpec(raw: unknown): { ok: true; spec: Required<JobSpec> } | { ok: false; reason: string } {
  if (!raw || typeof raw !== "object") return { ok: false, reason: "job must be an object" };
  const o = raw as Record<string, unknown>;
  const name = String(o.name ?? "").trim().slice(0, 80);
  if (!name) return { ok: false, reason: "a job needs a name" };
  const prompt = String(o.prompt ?? "").trim();
  if (!prompt) return { ok: false, reason: "a job needs the prompt it sends to the agent" };
  if (prompt.length > 8000) return { ok: false, reason: "the prompt is longer than 8000 characters" };
  const t = (o.target && typeof o.target === "object" ? o.target : {}) as Record<string, unknown>;
  const cwd = String(t.cwd ?? "").trim();
  if (!cwd) return { ok: false, reason: "a job needs the agent's folder" };
  const target: JobTarget = {
    name: String(t.name ?? "").trim().slice(0, 80) || cwd.split(/[\\/]/).filter(Boolean).pop() || "lane",
    cwd,
    ...(typeof t.laneId === "string" && t.laneId.trim() ? { laneId: t.laneId.trim() } : {}),
    ...(typeof t.model === "string" && t.model.trim() ? { model: t.model.trim() } : {}),
    ...(typeof t.repo === "string" && t.repo.trim() ? { repo: t.repo.trim().slice(0, 160) } : {}),
  };
  const cron = String(o.cron ?? "").trim();
  if (!parseCron(cron)) return { ok: false, reason: `"${cron || "(empty)"}" is not a schedule LUCID understands (minute hour day month weekday)` };
  if (!nextFire(cron, new Date())) return { ok: false, reason: `"${cron}" never fires (no such date)` };
  const maxMinutes = Math.min(MAX_MINUTES_CAP, Math.max(1, Math.round(Number(o.maxMinutes ?? MAX_MINUTES_DEFAULT) || MAX_MINUTES_DEFAULT)));
  const missed: MissedPolicy = o.missed === "skip" ? "skip" : "run-once";
  // P-SCHED.AGENT1: a one-time run names one minute of one day of one month (any weekday), within a year.
  const once = o.once === true;
  if (once) {
    if (!/^\d{1,2} \d{1,2} \d{1,2} \d{1,2} \*$/.test(cron)) return { ok: false, reason: "a one-time run needs one date and one time" };
    const at = nextFire(cron, new Date());
    if (!at || at.getTime() - Date.now() > ONCE_MAX_AHEAD_MS) return { ok: false, reason: "a one-time run must be within the next year" };
  }
  const model = String(o.model ?? "").trim();
  if (model.length > 200 || /[\u0000-\u001f\u007f]/.test(model)) return { ok: false, reason: "that is not a model name" };
  return { ok: true, spec: { name, prompt, target, cron, armed: o.armed === true, autoApprove: o.autoApprove === true, maxMinutes, missed, once, model, report: o.report === true } };
}

/** A lane's repo as the Jobs sheet shows it (JobTarget.repo, display only): the push target's web page, else
 *  `owner/repo`, else the repo folder's name; undefined outside a repo. */
export function jobTargetRepo(view: RepoView | null): string | undefined {
  if (!view) return undefined;
  const push = view.push;
  return push?.webUrl || (push?.owner && push.repo ? `${push.owner}/${push.repo}` : "") || view.name || undefined;
}

export function createJob(spec: Required<JobSpec>, now = Date.now(), id = `job_${now.toString(36)}_${Math.random().toString(36).slice(2, 8)}`): ScheduledJob {
  return { id, ...spec, createdAt: now, history: [] };
}

/** PURE: the next scheduled instant after `now` (ms), or null for a dead schedule. */
export function nextFireAt(job: Pick<ScheduledJob, "cron">, now: number): number | null {
  return nextFire(job.cron, new Date(now))?.getTime() ?? null;
}

export type DueVerdict =
  | { due: false }
  | { due: true; fireAt: number; late: boolean }
  | { due: false; skippedFireAt: number };

/** PURE: decide, for one armed job at `now`, whether a fire is owed. The scan starts after the last
 *  fire the scheduler acted on (or the job's creation), so a sleep that swallowed several fires owes at
 *  most ONE catch-up run under `run-once` (within the grace window) and none under `skip`; either way the
 *  job's cursor moves to the latest missed fire so the same fire is never owed twice. */
export function dueVerdict(job: ScheduledJob, now: number, graceMs = MISSED_GRACE_MS): DueVerdict {
  if (!job.armed || job.suspended) return { due: false };
  let cursor = job.lastFireAt ?? job.createdAt;
  let latest: number | null = null;
  // Walk forward through every fire that has already passed; cap the walk so a stale cursor cannot spin.
  for (let i = 0; i < 10_000; i++) {
    const n = nextFireAt(job, cursor);
    if (n === null || n > now) break;
    latest = n;
    cursor = n;
  }
  if (latest === null) return { due: false };
  const late = now - latest > 60_000; // not within the minute it was scheduled for
  if (!late) return { due: true, fireAt: latest, late: false };
  if (job.missed === "run-once" && now - latest <= graceMs) return { due: true, fireAt: latest, late: true };
  return { due: false, skippedFireAt: latest };
}

/** PURE: the job after a run (or a skip) has been recorded; history is capped newest-first, and a "waiting for the agent"
 *  row goes once the run it waited for is recorded, so the 50 kept rows are 50 runs. A one-time job is
 *  disarmed here, whatever the outcome: its date has been acted on and must not come round again next year. */
export function withRun(job: ScheduledJob, run: JobRun, fireAt: number): ScheduledJob {
  const history = [run, ...job.history.filter((h) => h.outcome !== "waiting")].slice(0, HISTORY_MAX);
  return { ...job, lastFireAt: fireAt, lastRunAt: run.startedAt, lastOutcome: run.outcome, history, ...(job.once ? { armed: false } : {}) };
}

// ── the store ────────────────────────────────────────────────────────────────────────────────────

export function jobsFile(): string {
  return process.env.LUCID_SCHEDULED_JOBS_FILE || join(homedir(), ".omp", "lucid-scheduled-jobs.json");
}

/** P-WAKE.1: the store version saveJobs writes. Informational only: nothing trusts it, since any store writer can
 *  set it. An armed job without its arm-time nonce and snapshot is disarmed at engine start whatever the version
 *  says (job_os_task.ts reconcileJobOsTasks); only the user re-arming signs a job. */
export const WAKE_STORE_VERSION = 1;

function isJob(v: unknown): v is ScheduledJob {
  if (!v || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  const t: unknown = o.target;
  return typeof o.id === "string" && typeof o.name === "string" && typeof o.prompt === "string" && typeof o.cron === "string"
    && !!t && typeof t === "object" && "cwd" in t && typeof t.cwd === "string";
}

/** Read the store; any read or parse error is "no jobs" (never a throw into the scheduler's timer). */
export function loadJobs(): ScheduledJob[] {
  try {
    const raw: unknown = JSON.parse(readFileSync(jobsFile(), "utf8"));
    let list: unknown[] = [];
    if (Array.isArray(raw)) list = raw;
    else if (raw && typeof raw === "object" && "jobs" in raw && Array.isArray(raw.jobs)) list = raw.jobs;
    return list.filter(isJob).map((j) => ({ ...j, history: Array.isArray(j.history) ? j.history : [], armed: j.armed === true, autoApprove: j.autoApprove === true, missed: j.missed === "skip" ? "skip" : "run-once", maxMinutes: Number(j.maxMinutes) || MAX_MINUTES_DEFAULT, once: j.once === true }));
  } catch { return []; }
}

export function saveJobs(jobs: ScheduledJob[]): void {
  mustOwn("jobs");
  const file = jobsFile();
  try { mkdirSync(dirname(file), { recursive: true }); } catch { /* exists */ }
  const fd = openSync(file, "w", 0o600); // created private: the store holds each armed job's wake nonce
  try {
    writeFileSync(fd, JSON.stringify({ wakeVersion: WAKE_STORE_VERSION, jobs }, null, 2), "utf8");
    try { fchmodSync(fd, 0o600); } catch { /* best-effort on Windows */ }
  } finally { closeSync(fd); }
}

/** P-WAKE.1: a fire claim older than this is abandoned even if its pid looks alive (pid reuse); above the 720-minute cap. */
export const FIRE_CLAIM_STALE_MS = 13 * 3600_000;

const pidAlive = (pid: number): boolean => {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); return true; } catch (e) { return (e as NodeJS.ErrnoException)?.code === "EPERM"; }
};

/** P-WAKE.1: the store-level fire claim, so two engines sharing one store (the desktop app's and one a wake started,
 *  ADR-0483) never fire the same job at once. An O_EXCL lock file beside the store, `<store>.fire-<id>.claim`, holding
 *  the owner pid. Returns the release function, or null when another live process holds the claim. A claim whose
 *  owner is gone (or older than FIRE_CLAIM_STALE_MS) is taken over. The caller re-reads the cursor after claiming:
 *  a fire the other engine already acted on is not owed any more. */
export function claimFire(jobId: string, now: number = Date.now()): (() => void) | null {
  if (!owns("jobs")) return null; // the program that owns the jobs fires them
  const file = `${jobsFile()}.fire-${jobId.replace(/[^A-Za-z0-9_-]/g, "_")}.claim`;
  try { mkdirSync(dirname(file), { recursive: true }); } catch { /* exists */ }
  // The body is `<pid>:<nonce>`: release removes only this claim, never one that took over after it went stale.
  const token = `${process.pid}:${randomBytes(8).toString("hex")}`;
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const fd = openSync(file, "wx", 0o600);
      try { writeFileSync(fd, token, "utf8"); } finally { closeSync(fd); }
      let released = false;
      return () => {
        if (released) return;
        released = true;
        const tomb = takeClaimFile(file);
        if (tomb && tomb.body !== token) restoreClaimFile(tomb.path, file); // someone else's claim: put it back
        else if (tomb) try { unlinkSync(tomb.path); } catch { /* already gone */ }
      };
    } catch (e) {
      if ((e as NodeJS.ErrnoException)?.code !== "EEXIST") return null; // cannot claim: fail closed, nothing fires
      const seen = readClaimFile(file);
      if (seen) {
        const pid = Number(seen.body.split(":")[0]);
        // An empty body is a claim being written right now (create, then write): only abandoned when old.
        const stale = now - seen.mtimeMs > FIRE_CLAIM_STALE_MS || (seen.body ? !pidAlive(pid) : now - seen.mtimeMs > 10_000);
        if (!stale) return null;
        // Take over by renaming the stale claim aside (a rename succeeds once), then confirm it was the one judged
        // stale. Another engine that re-claimed in between gets its claim back.
        const tomb = takeClaimFile(file);
        if (tomb && tomb.body !== seen.body) { restoreClaimFile(tomb.path, file); return null; }
        if (tomb) try { unlinkSync(tomb.path); } catch { /* already gone */ }
      } // else it vanished between the create and the read: retry the create
    }
  }
  return null;
}

/** The claim's body and mtime, read through one handle (no check-then-use on the path). Null when it is gone. */
function readClaimFile(path: string): { body: string; mtimeMs: number } | null {
  let fd: number;
  try { fd = openSync(path, "r"); } catch { return null; }
  try { return { body: readFileSync(fd, "utf8").trim(), mtimeMs: fstatSync(fd).mtimeMs }; } catch { return null; } finally { closeSync(fd); }
}

/** Atomically move the claim aside to a unique name and read it there. Null when it was already gone. */
function takeClaimFile(path: string): { path: string; body: string } | null {
  const tomb = `${path}.${process.pid}-${randomBytes(6).toString("hex")}.taken`;
  try { renameSync(path, tomb); } catch { return null; }
  const read = readClaimFile(tomb);
  return { path: tomb, body: read?.body ?? "" };
}

/** Put a claim taken by mistake back, never over a newer one (a hard link fails when the name exists). */
function restoreClaimFile(tomb: string, path: string): void {
  try { linkSync(tomb, path); } catch { /* a newer claim holds the name */ }
  try { unlinkSync(tomb); } catch { /* already gone */ }
}

export function updateJob(id: string, patch: (j: ScheduledJob) => ScheduledJob): ScheduledJob | null {
  const jobs = loadJobs();
  const i = jobs.findIndex((j) => j.id === id);
  if (i < 0) return null;
  jobs[i] = patch(jobs[i]!);
  saveJobs(jobs);
  return jobs[i]!;
}
