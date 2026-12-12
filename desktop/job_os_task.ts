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

export interface OsTaskDeps {
  platform: Platform;
  policy: () => { enabled: boolean; allowExternalWake: boolean };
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
  if (!policy.allowExternalWake) return { platform, registered: false, reason: `your organization keeps scheduled jobs in-app (jobs.allowExternalWake is off); ${STAY_OPEN}` };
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
 *    while the engine was down, or by an older engine) has its task disabled. */
export function reconcileJobOsTasks(jobs: readonly ScheduledJob[], o: { migrate: boolean; platform: string; arm: (j: ScheduledJob) => ScheduledJob; sync: (j: ScheduledJob, action: WakeTaskAction) => OsTaskState }): { jobs: ScheduledJob[]; changed: string[] } {
  const changed: string[] = [];
  const out = jobs.map((j) => {
    if (o.migrate && j.armed && !j.suspended && !j.wakeNonce && !j.armedSnapshot) {
      changed.push(j.id);
      return { ...o.arm(j), osTask: { platform: o.platform, registered: false, reason: REARM_FOR_OS_TASK } };
    }
    if ((!j.armed || j.suspended) && j.osTask?.registered) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "disable") };
    }
    return j;
  });
  return { jobs: out, changed };
}
