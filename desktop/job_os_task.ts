// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_os_task.ts - P-WAKE.1 (ADR-0483 item 3): what the engine does to a job's OS task when the job is armed,
// disarmed or deleted. Moved out of dev.ts so the wiring is unit-tested with an injected `apply`.
//
// Disable and remove are built from the job id alone (wakeTaskRemovalPlan): a job whose schedule or launcher can no
// longer be planned still loses its task. A register the planner refuses removes the task the job had, so it never
// keeps firing on the old times. Managed `jobs.enabled: false` or `jobs.allowExternalWake: false` never registers.

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { mustOwn } from "./engine_owners.ts";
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

/** The wake state engine start reconciles OS tasks against, or undefined to leave every registered task as it is. A
 *  key that cannot be read right now (a locked vault) is not "no OS key store": treating it so would disable every
 *  task at this start, and nothing registers them again afterwards. Returns `wake()` once the key reads. */
export function startupWake(readKey: () => unknown, wake: () => ExternalWakeState, onKeyError?: (e: unknown) => void): ExternalWakeState | undefined {
  try { readKey(); } catch (e) { onKeyError?.(e); return undefined; }
  return wake();
}

export interface OsTaskDeps {
  platform: Platform;
  policy: () => ExternalWakeState;
  launcher: () => { exe: string; exeArgs: string[] };
  /** applyWakeTask in production. Method syntax: tests may type `plan` as the full WakeTaskPlan. */
  apply(plan: WakeTaskPlan | WakeTaskControl, action: WakeTaskAction): { ok: boolean; output: string };
  /** LUCID_JOB_TASK_OWNER: the name of this install when it is one of several on one job store. Written on every task
   *  it registers; at its start it changes only tasks that carry this name (reconcileJobOsTasks). */
  owner?: string;
  /** Told about every failure (dev.ts: a scheduled_job security event). */
  onFailure?: (job: ScheduledJob, action: WakeTaskAction, reason: string) => void;
  /** Where the ids of tasks the OS refused to switch off or remove wait for the next start. */
  removalsFile?: string;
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
  let launcher: string;
  try {
    const l = deps.launcher();
    launcher = launcherKey(l);
    plan = wakeTaskPlan({ platform, job, ...l });
  } catch (e) {
    // Refused (or no launcher): the task registered for the job's previous schedule must not keep firing.
    try { deps.apply(wakeTaskRemovalPlan({ platform, jobId: job.id }), "remove"); } catch { /* an unsafe id has no task */ }
    return fail(e instanceof ScheduleRefusedError || e instanceof Error ? e.message : String(e));
  }
  const r = deps.apply(plan, "register");
  return r.ok ? { platform, registered: true, launcher, ...(deps.owner ? { owner: deps.owner } : {}) } : fail(r.output || "the OS refused the task");
}

/** What an armed job with no arm-time nonce or snapshot shows: armed before P-WAKE.1, or its store entry was
 *  edited outside LUCID (the nonce and snapshot stripped). Either way only the user may sign it again. */
export const REARM_TO_KEEP = "armed without LUCID's arm record (set before this version, or changed outside LUCID): re-arm to keep this job running";

/** PURE (ADR-0483): why this install cannot carry an OS task, or null. An OS task outlives LUCID, so it may only point
 *  at a launcher that is still there after LUCID closes, and only on an install whose uninstaller removes the task:
 *  - an AppImage runs from a mount that is gone once it closes (APPIMAGE/APPDIR are set by the AppImage runtime);
 *  - the Windows portable build unpacks into a temporary folder (PORTABLE_EXECUTABLE_DIR is set by its stub);
 *  - a macOS app run from a disk image or translocated by Gatekeeper lives under /Volumes or AppTranslocation;
 *  - anything under the temp dir;
 *  - a packaged Windows install with no NSIS uninstaller beside it (MSI, Microsoft Store/AppX, portable): only the
 *    NSIS uninstaller removes the `LUCID Job *` tasks (installer.nsh), so the others would leave a task waking the
 *    machine for a missing program;
 *  - `leavesTasks`: an install that is removed by deleting its folder, on any system (the packaged Rust app). */
export function ephemeralInstallReason(o: { platform: string; repoDir: string; env: Readonly<Record<string, string | undefined>>; tmpDir: string; packaged: boolean; hasUninstaller: boolean; leavesTasks?: boolean }): string | null {
  const fold = o.platform === "win32" || o.platform === "darwin";
  const norm = (p: string) => { const s = p.replace(/\\/g, "/").replace(/\/+$/, ""); return fold ? s.toLowerCase() : s; };
  const repo = norm(o.repoDir);
  const under = (root: string | undefined) => !!root && (repo === norm(root) || repo.startsWith(`${norm(root)}/`));
  if (o.env.APPIMAGE || under(o.env.APPDIR)) return "LUCID is running as an AppImage, whose files are gone once LUCID closes (install the .deb or .rpm package to run jobs while LUCID is closed)";
  if (o.env.PORTABLE_EXECUTABLE_DIR || o.env.PORTABLE_EXECUTABLE_FILE) return "LUCID is running as the portable build, which unpacks into a temporary folder (install LUCID with the Setup installer to run jobs while LUCID is closed)";
  if (o.platform === "darwin" && (repo.includes("/apptranslocation/") || repo.startsWith("/volumes/"))) return "LUCID is running from a disk image or a translocated copy (move LUCID to Applications and open it from there to run jobs while LUCID is closed)";
  if (under(o.tmpDir)) return "LUCID is running from a temporary folder";
  if (o.leavesTasks) return "this LUCID is removed by deleting its folder, which would leave the OS task behind (arm the job in the installed LUCID to run it while LUCID is closed)";
  if (o.platform === "win32" && o.packaged && !o.hasUninstaller) return "this kind of LUCID install (MSI, Microsoft Store or portable) cannot remove the OS task when LUCID is uninstalled (install LUCID with the Setup installer to run jobs while LUCID is closed)";
  return null;
}

/** The OS task command line, for telling a moved launcher from the one a task was registered with. */
export function launcherKey(l: { exe: string; exeArgs: string[] }): string {
  return [l.exe, ...l.exeArgs].join(" ");
}

/** What the engine does to the store at start, before the tick runs. PURE apart from `sync` (syncJobOsTask).
 *  NOTHING here signs a job: arming (armJob) happens only on the UI-token routes, when the user arms.
 *  - always: an armed job with no nonce or no snapshot (armed before P-WAKE.1, or a store writer stripped them to get
 *    an edited job re-signed) is DISARMED, its nonce and snapshot cleared, and it says why (`suspended`, which the
 *    Jobs sheet shows on the row and the tile flags) until the user re-arms it. Its OS task is disabled by job id
 *    whether or not the store still records one: the record is the writer's to forge.
 *  - always: a job that is no longer armed (or is suspended) but still says its task is registered (a disarm made
 *    while the engine was down, or by an older engine) has its task disabled.
 *  - `wake` off (externalWakeState: policy, the user setting or the key custody turned it off): every task still
 *    registered is disabled too, so a stale task no longer boots a full engine only to be refused. Its reason says why.
 *  - `wake` on and `launcher` given: a registered task whose launcher is not this install's (an update or a move) is
 *    registered again, so it never points at a path that is gone; a refusal removes it (syncJobOsTask).
 *  - `wake` on and `register` set (the user just turned it on): every armed job without a registered task gets one.
 *  - `owner` given (this install is one of several on the store): a task belongs to the install that registered it.
 *    The two rules about a registered task of a job that is still armed (wake off, another launcher) then hold only
 *    for tasks this install registered. The task of another install stays as it is: that install's own start keeps it
 *    right, and this one may be deleted tomorrow. */
export function reconcileJobOsTasks(jobs: readonly ScheduledJob[], o: { sync: (j: ScheduledJob, action: WakeTaskAction) => OsTaskState; wake?: ExternalWakeState; register?: boolean; launcher?: string | null; owner?: string }): { jobs: ScheduledJob[]; changed: string[] } {
  const changed: string[] = [];
  const wakeOff = o.wake !== undefined && !o.wake.allowExternalWake;
  const mine = (j: ScheduledJob): boolean => o.owner === undefined || j.osTask?.owner === o.owner;
  const out = jobs.map((j) => {
    if (j.armed && (!j.wakeNonce || !j.armedSnapshot)) {
      changed.push(j.id);
      const off: ScheduledJob = { ...j, armed: false, suspended: REARM_TO_KEEP, wakeNonce: undefined, armedSnapshot: undefined, armKeyId: undefined };
      const r = o.sync(off, "disable");
      return { ...off, osTask: r.reason ? r : { ...r, reason: REARM_TO_KEEP } };
    }
    if ((!j.armed || j.suspended) && j.osTask?.registered) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "disable") };
    }
    if (wakeOff && j.osTask?.registered && mine(j)) {
      changed.push(j.id);
      const r = o.sync(j, "disable");
      return { ...j, osTask: r.reason ? r : { ...r, reason: `${o.wake!.offReason ?? "running while LUCID is closed is off"}; ${STAY_OPEN}` } };
    }
    if (!wakeOff && o.launcher !== undefined && j.armed && !j.suspended && j.osTask?.registered && mine(j) && j.osTask.launcher !== o.launcher) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "register") };
    }
    if (o.register && !wakeOff && j.armed && !j.suspended && j.wakeNonce && !j.osTask?.registered) {
      changed.push(j.id);
      return { ...j, osTask: o.sync(j, "register") };
    }
    return j;
  });
  return { jobs: out, changed };
}

/** What an install that is one of several on the job list says to a change of a job another install runs. */
export const RUN_ELSEWHERE = "This job is run by the installed LUCID. Change it there.";

/** PURE: [`RUN_ELSEWHERE`] when `job` has a registered system task that the install named `owner` did not register;
 *  null otherwise, and always for an install without a name. An edit, a disarm or a delete made here would take that
 *  task away (this install can register none in its place), so the route refuses it before anything is written. */
export function changeRefusal(job: ScheduledJob, owner: string | undefined): string | null {
  return owner !== undefined && job.osTask?.registered === true && job.osTask.owner !== owner ? RUN_ELSEWHERE : null;
}

/** The reconcile of one install, bound to its `deps`: the policy and the owner in `deps` hold at every place the
 *  engine calls it (its start, the Jobs sheet's switch), so neither can be left out at one of them. The start hands in
 *  `wake` itself (startupWake): undefined there leaves registered tasks alone. `sync` leaves a task
 *  another install registered as it is when it is asked to register (a changed Agent's folder signs the job again): the
 *  task names only the job, so it stays right, and a refused registration here would remove it. */
/** The ids that wait; none when there is no file or it does not parse. */
function waiting(file: string): string[] {
  try {
    const ids: unknown = JSON.parse(readFileSync(file, "utf8"));
    return Array.isArray(ids) ? ids.filter((x): x is string => typeof x === "string") : [];
  } catch { return []; }
}
function keepWaiting(file: string | undefined, id: string, wait: boolean): void {
  if (!file) return;
  const ids = waiting(file);
  if (ids.includes(id) === wait) return;
  const left = wait ? [...ids, id] : ids.filter((x) => x !== id);
  try {
    mustOwn("jobs");
    if (!left.length) return rmSync(file, { force: true });
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify(left));
  } catch (e) { console.error(`[jobs] the OS task of ${id} is not noted for another try: ${e instanceof Error ? e.message : String(e)}`); }
}

export function jobOsTasks(deps: OsTaskDeps): { /** Tries the switch-offs and removals the OS refused once more. */ retryRemovals: (jobs: readonly ScheduledJob[]) => void; sync: (job: ScheduledJob, action: WakeTaskAction) => OsTaskState; refusal: (job: ScheduledJob) => string | null; reconcile: (jobs: readonly ScheduledJob[], o?: { wake?: ExternalWakeState; register?: boolean; launcher?: string | null }) => { jobs: ScheduledJob[]; changed: string[] } } {
  const sync = (job: ScheduledJob, action: WakeTaskAction): OsTaskState => {
    if (action === "register" && job.osTask && changeRefusal(job, deps.owner)) return job.osTask;
    const state = syncJobOsTask(job, action, deps);
    // A task that may still be there and was to go is tried again; one that is gone or registered anew waits no more.
    if (action === "register") { if (state.registered) keepWaiting(deps.removalsFile, job.id, false); }
    else if (!state.reason) keepWaiting(deps.removalsFile, job.id, false);
    else if (job.osTask?.registered) keepWaiting(deps.removalsFile, job.id, true);
    return state;
  };
  const retryRemovals = (jobs: readonly ScheduledJob[]): void => {
    for (const id of deps.removalsFile ? waiting(deps.removalsFile) : []) {
      const job = jobs.find((j) => j.id === id);
      if (!job?.armed || job.suspended) {
        try { if (!deps.apply(wakeTaskRemovalPlan({ platform: deps.platform, jobId: id }), job ? "disable" : "remove").ok) continue; } catch { /* an unsafe id has no task */ }
      }
      keepWaiting(deps.removalsFile, id, false);
    }
  };
  return { retryRemovals, sync, refusal: (job) => changeRefusal(job, deps.owner), reconcile: (jobs, o = {}) => reconcileJobOsTasks(jobs, { wake: "wake" in o ? o.wake : deps.policy(), register: o.register, ...("launcher" in o ? { launcher: o.launcher } : {}), sync, owner: deps.owner }) };
}
