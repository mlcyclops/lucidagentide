// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_os_task.ts - P-WAKE.1 (ADR-0483 item 3): what the engine does to a job's OS task when the job is armed,
// disarmed or deleted. Moved out of dev.ts so the wiring is unit-tested with an injected `apply`.
//
// Disable and remove are built from the job id alone (wakeTaskRemovalPlan): a job whose schedule or launcher can no
// longer be planned still loses its task. A register the planner refuses removes the task the job had, so it never
// keeps firing on the old times. Managed `jobs.enabled: false` or `jobs.allowExternalWake: false` never registers.

import { ScheduleRefusedError, wakeTaskPlan, wakeTaskRemovalPlan, type Platform, type WakeTaskAction, type WakeTaskControl, type WakeTaskPlan } from "./os_schedule.ts";
import type { ScheduledJob } from "./scheduled_jobs.ts";

export type OsTaskState = NonNullable<ScheduledJob["osTask"]>;

/** Whether external wake is on, and why not (the sheet shows `offReason` as is). */
export interface ExternalWakeState { enabled: boolean; allowExternalWake: boolean; offReason?: string }

/** PURE (ADR-0483): external wake is OFF by default under every posture. It is on only when scheduled jobs are on,
 *  managed policy did not force it off, the organization (managed `jobs.allowExternalWake: true`) or the user (the
 *  Jobs sheet's "Run armed jobs while LUCID is closed") turned it on, and the arm key is sealed by the OS vault
 *  (job_arm_key.ts): with an unsealed key a job-store writer could forge the snapshot of a job the OS would run. */
export function externalWakeState(o: { enabled: boolean; managedOn: boolean; managedOff: boolean; userOn: boolean; keySealed: boolean }): ExternalWakeState {
  const off = (offReason: string): ExternalWakeState => ({ enabled: o.enabled, allowExternalWake: false, offReason });
  if (!o.enabled) return off("your organization has turned scheduled jobs off (jobs.enabled is false)");
  if (o.managedOff) return off("your organization keeps scheduled jobs in-app (jobs.allowExternalWake is off)");
  if (!o.managedOn && !o.userOn) return off("running while LUCID is closed is off (turn it on at the top of this sheet)");
  if (!o.keySealed) return off("no OS key store is available to protect the jobs (running while LUCID is closed needs one)");
  return { enabled: true, allowExternalWake: true };
}

export interface OsTaskDeps {
  platform: Platform;
  policy: () => ExternalWakeState;
  launcher: () => { exe: string; exeArgs: string[] };
  /** applyWakeTask in production. Method syntax: tests may type `plan` as the full WakeTaskPlan. */
  apply(plan: WakeTaskPlan | WakeTaskControl, action: WakeTaskAction): { ok: boolean; output: string };
  /** Told about every failure (dev.ts: a scheduled_job security event). */
  onFailure?: (job: ScheduledJob, action: WakeTaskAction, reason: string) => void;
}

/** The `reason` every unregistered state ends with, so the Jobs sheet can show it as is. */
export const STAY_OPEN = "LUCID must stay open for this job";

/** Register, disable or remove a job's OS task. Never throws; the result is stored on the job (`osTask`). */
export function syncJobOsTask(job: ScheduledJob, action: WakeTaskAction, deps: OsTaskDeps): OsTaskState {
  const platform = deps.platform;
  const fail = (reason: string): OsTaskState => {
    deps.onFailure?.(job, action, reason);
    // The planner's refusals already say LUCID must stay open; say it once.
    return { platform, registered: false, reason: action === "register" && !/must stay open/i.test(reason) ? `${reason}; ${STAY_OPEN}` : reason };
  };
  if (action !== "register") {
    let r: { ok: boolean; output: string };
    try { r = deps.apply(wakeTaskRemovalPlan({ platform, jobId: job.id }), action); } catch (e) { return fail(e instanceof Error ? e.message : String(e)); }
    return r.ok ? { platform, registered: false } : fail(r.output || `the OS refused to ${action} the task`);
  }
  const policy = deps.policy();
  if (!policy.enabled) return { platform, registered: false, reason: `your organization has turned scheduled jobs off (jobs.enabled is false); ${STAY_OPEN}` };
  if (!policy.allowExternalWake) return { platform, registered: false, reason: `${policy.offReason ?? "running while LUCID is closed is off"}; ${STAY_OPEN}` };
  let plan: WakeTaskPlan;
  try {
    plan = wakeTaskPlan({ platform, job, ...deps.launcher() });
  } catch (e) {
    // Refused (or no launcher): the task registered for the job's previous schedule must not keep firing.
    try { deps.apply(wakeTaskRemovalPlan({ platform, jobId: job.id }), "remove"); } catch { /* an unsafe id has no task */ }
    return fail(e instanceof ScheduleRefusedError || e instanceof Error ? e.message : String(e));
  }
  const r = deps.apply(plan, "register");
  return r.ok ? { platform, registered: true } : fail(r.output || "the OS refused the task");
}

/** The reason a migrated job carries: the user never opted into out-of-app runs, so no OS task until they re-arm. */
export const REARM_FOR_OS_TASK = "re-arm to run while LUCID is closed";

/** What the engine does to the store at start, before the tick runs. PURE apart from `sync` (syncJobOsTask).
 *  - `migrate` (scheduled_jobs.ts wakeMigrationDue: the store predates WAKE_STORE_VERSION, ADR-0483): a job armed
 *    before P-WAKE.1 has no snapshot and no nonce. It is stamped (armJob: a fresh nonce and the snapshot of what the
 *    user armed), so the tick's "a missing snapshot is an edit" rule does not suspend every legacy job. It gets NO
 *    OS task: running while LUCID is closed is opt-in, by re-arming. Once the store is saved at the new version, a
 *    missing snapshot is an edit for good, and its wake stays refused `unarmed-legacy`.
 *  - always: a job that is no longer armed (or is suspended) but still says its task is registered (a disarm made
 *    while the engine was down, or by an older engine) has its task disabled.
 *  - `wake` off (externalWakeState: policy, the user setting or the key custody turned it off): every task still
 *    registered is disabled too, so a stale task no longer boots a full engine only to be refused. Its reason says why.
 *  - `wake` on and `register` set (the user just turned it on): every armed job without a registered task gets one. */
export function reconcileJobOsTasks(jobs: readonly ScheduledJob[], o: { migrate: boolean; platform: string; arm: (j: ScheduledJob) => ScheduledJob; sync: (j: ScheduledJob, action: WakeTaskAction) => OsTaskState; wake?: ExternalWakeState; register?: boolean }): { jobs: ScheduledJob[]; changed: string[] } {
  const changed: string[] = [];
  const wakeOff = o.wake !== undefined && !o.wake.allowExternalWake;
  const out = jobs.map((j) => {
    if (o.migrate && j.armed && !j.suspended && !j.wakeNonce && !j.armedSnapshot) {
      changed.push(j.id);
      return { ...o.arm(j), osTask: { platform: o.platform, registered: false, reason: REARM_FOR_OS_TASK } };
    }
    if ((!j.armed || j.suspended) && j.osTask?.registered) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "disable") };
    }
    if (wakeOff && j.osTask?.registered) {
      changed.push(j.id);
      const r = o.sync(j, "disable");
      return { ...j, osTask: r.reason ? r : { ...r, reason: `${o.wake!.offReason ?? "running while LUCID is closed is off"}; ${STAY_OPEN}` } };
    }
    if (o.register && !wakeOff && j.armed && !j.suspended && j.wakeNonce && !j.osTask?.registered) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "register") };
    }
    return j;
  });
  return { jobs: out, changed };
}
