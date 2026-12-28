// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_wake.ts - P-WAKE.1 (ADR-0483 items 1-2): what an external wake may do. PURE except wakeJob's
// injected edges. An OS task or a cloud agent runs `lucid job wake <id> --trigger <name>`, which reads the job's nonce;
// the launcher finds (or starts) the engine and calls POST /api/jobs/<id>/wake; the engine runs wakeJob,
// whose `fire` is the JobScheduler fire path, so the in-process gate, the egress allowlist, lockdown clamps
// and the audit trail are the ones every interactive turn uses. No scheduler ever starts omp.
//
// A wake fires ONLY a job that exists, is armed, is not suspended, presents the nonce minted when the user
// armed it (constant-time compare), still matches the snapshot taken at arm time (an edit to name, target,
// prompt, cron or the unattended knobs after arming needs a re-arm), is not already running, and has a
// scheduled fire inside the wake window. Nothing else travels on the command line: no prompt, model or target.
//
// Replay: the nonce is a static bearer value kept in the 0600 job store, never on a command line (same-user
// boundary, ADR-0022, ADR-0483 build addendum 9). A replayed wake is bounded by the window: once a fire has been
// acted on, the job's cursor moves past it, so the same nonce outside the next fire's window is `stale`.

import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { dueVerdict, nextFireAt, type ScheduledJob } from "./scheduled_jobs.ts";
export { cloudWakeTemplate, wakeTaskPlan } from "./os_schedule.ts";

/** The OS task fires this long before the job's fire, so the engine is up in time (ADR-0483 item 3). */
export const WAKE_LEAD_MS = 2 * 60_000;
/** Slack after the lead for a slow OS scheduler or a slow machine wake. */
export const WAKE_SLACK_MS = 60_000;

/** `unarmed-legacy`: armed with no nonce (before P-WAKE.1, or stripped outside LUCID; engine start disarms such a job
 *  for the user to re-arm, and this is what a wake gets before that ran). Not `forged`: nothing was presented wrongly. */
export type WakeRefusal = "unknown" | "disarmed" | "suspended" | "edited" | "signed-elsewhere" | "stale" | "forged" | "unarmed-legacy" | "already-running" | "external-wake-disabled";

/** 192 random bits, base64url (no quotes or shell metacharacters, safe in every OS task argv). */
export function mintWakeNonce(): string {
  return randomBytes(24).toString("base64url");
}

/** Until dev.ts installs the engine's arm key (job_arm_key.ts, held in the OS vault), a per-process random key:
 *  a snapshot then verifies only inside the process that took it, never against a hash a store writer computed. */
let armKey: () => Buffer = (() => { const k = randomBytes(32); return () => k; })();
/** Install the key armSnapshot signs with; returns the previous getter. A getter that throws makes armSnapshot throw
 *  (nothing arms or verifies). */
export function setArmKey(get: () => Buffer): () => Buffer { const prev = armKey; armKey = get; return prev; }

/** A one-way id of the current arm key, stored beside each snapshot (armJob), so a job signed under another key (the
 *  Creator flavor's vault, which shares the job store, or a vault that read differently at another start) is told
 *  apart from a job edited outside LUCID: it is not this engine's to run, and not an edit to suspend. */
export function armKeyId(): string {
  return createHash("sha256").update("lucid-job-arm-key-id\0").update(armKey()).digest("hex").slice(0, 16);
}

/** Whether a job's stored snapshot is the one this engine's key signs for what the job says now. `other-key`: signed
 *  under another key (armKeyId differs); `edited`: no snapshot, or it does not match. Throws when the key is
 *  unavailable (the caller fires nothing). A store writer who changes `armKeyId` only stops the job from running here. */
export type SnapshotState = "ok" | "edited" | "other-key";
export function snapshotState(job: ScheduledJob): SnapshotState {
  if (!job.armedSnapshot) return "edited";
  if (job.armKeyId && job.armKeyId !== armKeyId()) return "other-key";
  return job.armedSnapshot === armSnapshot(job) ? "ok" : "edited";
}

/** Whether a Jobs-sheet edit signs `current` again: only when the job stays armed, is not suspended, and its stored
 *  snapshot is the one this engine signed. A disarm never reads the key, so it works while the vault cannot be read.
 *  Throws (the key is unavailable) only for an edit that keeps the job armed. */
export function editResigns(current: ScheduledJob, staysArmed: boolean): boolean {
  if (!staysArmed || !current.armed || current.suspended) return false;
  return snapshotState(current) === "ok";
}

/** An HMAC-SHA-256, under the engine's arm key (kept outside the job store), of everything that decides what an
 *  unattended run does. A writer of the job store cannot recompute it after editing the job. */
export function armSnapshot(job: ScheduledJob): string {
  const t = job.target;
  // The id is signed too, so a snapshot (and nonce) copied onto another job entry does not verify there.
  const canon = JSON.stringify([job.id, job.name, [t.laneId ?? null, t.name, t.cwd, t.model ?? null, t.repo ?? null], job.prompt, job.cron, job.autoApprove, job.maxMinutes, job.missed, job.once === true,
    // P-SCHED.MODEL1 (ADR-0860): signed only when set, so every job armed before these fields existed still verifies.
    ...(job.model || job.report ? [job.model ?? "", job.report === true] : [])]);
  return createHmac("sha256", armKey()).update(canon).digest("hex");
}

/** Whether GET / may carry the UI token as a meta tag (ADR-0024, P-SANDBOX.15): only in a standalone browser dev
 *  run. Never under an Electron main (it hands the token over IPC), and never in an engine `lucid job wake`
 *  spawned: that one runs unattended with no window, and any local process could read the tag. */
export function injectTokenMeta(o: { hasMain: boolean; wakeSpawned: boolean }): boolean {
  return !o.hasMain && !o.wakeSpawned;
}

/** Whether this engine may write its token-bearing discovery file (ADR-0419) into `dataRoot`. An engine `lucid job
 *  wake` spawned runs unattended, so it publishes only into the desktop app's data root (job_cli.ts wakeDataRoot sets
 *  LUCID_DATA_ROOT), never ~/.omp, which a contained lane can read (and on Windows AppContainer, write). Unset or
 *  ~/.omp under a wake: no token file; the wake that started it then finds no engine and runs nothing. */
export function publishTokenDiscovery(o: { wakeSpawned: boolean; dataRoot: string | undefined; home: string; platform: string }): boolean {
  if (!o.wakeSpawned) return true;
  if (!o.dataRoot) return false;
  const n = (p: string) => { const s = p.replace(/\\/g, "/").replace(/\/+$/, ""); return o.platform === "win32" || o.platform === "darwin" ? s.toLowerCase() : s; };
  return n(o.dataRoot) !== n(`${o.home}/.omp`);
}

/** Arm (or re-arm) a job: a fresh nonce every time, so a nonce read before the re-arm stops working. */
export function armJob(job: ScheduledJob): ScheduledJob {
  const j = { ...job, armed: true };
  return { ...j, wakeNonce: mintWakeNonce(), armedSnapshot: armSnapshot(j), armKeyId: armKeyId() };
}

function nonceMatches(stored: string | undefined, presented: string | undefined): boolean {
  if (!stored || !presented) return false;
  const a = Buffer.from(stored), b = Buffer.from(presented);
  return a.length === b.length && timingSafeEqual(a, b);
}

export interface WakeRequest { nonce?: string; now: number; running: string[]; allowExternalWake?: boolean }

/** PURE: may this wake fire this job, and which fire does it act on. */
export function wakeVerdict(job: ScheduledJob | undefined, req: WakeRequest): { ok: true; fireAt: number } | { ok: false; reason: WakeRefusal } {
  if (!job) return { ok: false, reason: "unknown" };
  if (req.allowExternalWake === false) return { ok: false, reason: "external-wake-disabled" };
  if (!job.armed) return { ok: false, reason: "disarmed" };
  if (job.suspended) return { ok: false, reason: "suspended" };
  if (!job.wakeNonce) return { ok: false, reason: "unarmed-legacy" };
  if (!nonceMatches(job.wakeNonce, req.nonce)) return { ok: false, reason: "forged" };
  const signed = snapshotState(job);
  if (signed !== "ok") return { ok: false, reason: signed === "other-key" ? "signed-elsewhere" : "edited" };
  if (req.running.includes(job.id)) return { ok: false, reason: "already-running" };
  // A fire still owed (inside the minute, or a run-once catch-up within grace), else the next fire if it is
  // inside the lead window and after the last fire already acted on.
  const due = dueVerdict(job, req.now);
  if (due.due) return { ok: true, fireAt: due.fireAt };
  const next = nextFireAt(job, req.now);
  if (next !== null && next - req.now <= WAKE_LEAD_MS + WAKE_SLACK_MS && next > (job.lastFireAt ?? -Infinity)) return { ok: true, fireAt: next };
  return { ok: false, reason: "stale" };
}

export interface WakeDeps {
  load: () => ScheduledJob[];
  running: () => string[];
  fire: (job: ScheduledJob, fireAt: number, now: number) => Promise<void>;
  audit: (e: { jobId: string; outcome: "woken" | WakeRefusal; trigger?: string }) => void;
}

/** The route's body: one audit row per wake, and `fire` only on an accepted wake. */
export async function wakeJob(id: string, req: { nonce?: string; trigger?: string; now: number; allowExternalWake?: boolean }, deps: WakeDeps): Promise<{ ok: true; fireAt: number } | { ok: false; reason: WakeRefusal }> {
  const job = deps.load().find((j) => j.id === id);
  const v = wakeVerdict(job, { nonce: req.nonce, now: req.now, running: deps.running(), allowExternalWake: req.allowExternalWake });
  deps.audit({ jobId: id, outcome: v.ok ? "woken" : v.reason, trigger: req.trigger });
  if (!v.ok) return v;
  await deps.fire(job!, v.fireAt, req.now);
  return v;
}

/** P-WAKE.1: a desktop window counts as attached this long after its last authenticated API call. The app polls
 *  /api/jobs every 60 s, so two missed polls (a closed window) let a CLI-started engine stop again. */
export const UI_ATTACH_TTL_MS = 120_000;
/** The header `lucid job wake` sends, so its own token-bearing calls never count as a window. */
export const CLI_CLIENT_HEADER = "x-lucid-client";
/** Whether a request is the app's heartbeat: a valid UI token in the header (never `?t=`, never a bare asset like
 *  /app.js, which loopback serves without a token) on an /api/ route, not sent by the wake CLI. */
export function isUiHeartbeat(path: string, headerTokenValid: boolean, client: string | null): boolean {
  return headerTokenValid && path.startsWith("/api/") && client !== "job-wake";
}
/** Why /api/engine/shutdown refuses, or null to stop. Only an engine `lucid job wake` spawned itself
 *  (LUCID_ENGINE_WAKE_SPAWNED=1, read once at start) stops, only for the wake, and never under a window. */
export function shutdownRefusal(o: { client: string | null; attached: boolean; wakeSpawned: boolean }): { status: number; error: string } | null {
  if (o.client !== "job-wake") return { status: 403, error: "only `lucid job wake` stops the engine here" };
  if (!o.wakeSpawned) return { status: 403, error: "this engine was not started by `lucid job wake`" };
  if (o.attached) return { status: 409, error: "a LUCID window is attached; the engine stays running" };
  return null;
}

export function uiAttachedAt(seenAt: number, now: number): boolean {
  return seenAt > 0 && now - seenAt <= UI_ATTACH_TTL_MS;
}
