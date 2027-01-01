// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_scheduler.ts - P-SCHED.1 (ADR-0443 decisions 2-3): the timer that fires scheduled jobs and
// the lane wake. Every edge is injected (the fleet manager, the ledger, the clock, the audit sink), so
// the whole decision path is unit-tested with fakes; dev.ts wires the real ones.
//
// One tick (every 30 s, like P-GOAL.5): for each armed job, dueVerdict says whether a fire is owed.
//   - a LIVE lane that is idle gets the prompt NOW through the manager's own prompt path (the renderer's
//     watch stream shows the turn); a live lane that is busy is left alone and the job is retried on the
//     next tick (recorded `waiting`, the fire is not consumed), so a human's turn is never preempted; a lane another
//     engine's holder runs (`heldElsewhere`) counts as busy;
//   - a lane that is GONE is brought back exactly as the orbit's Recover does (name, folder, model and the
//     recorded session from the ledger), then prompted; not while another running engine has that session open
//     (`sessionElsewhere`), then the job waits; an engine with `stopBroughtBack` stops it again after the run;
//   - a target whose folder no longer exists SUSPENDS the job with the reason (never retargeted);
//   - the job's autoApprove snapshot is applied for the run and the lane's previous value restored after;
//   - `maxMinutes` cancels the lane's turn and records `timeout`;
//   - a job with a `model` runs on it and the lane gets its own back after; a job with `report` leaves an HTML page of
//     the run (job_report.ts) whose path is on the run's history row (ADR-0860).
// Runs are recorded in the job's history and as SecurityEvents (category exec, type scheduled_job), so
// overnight work sits in the same audit as daytime work.

import { owns } from "./engine_owners.ts";
import { existsSync } from "node:fs";
import { claimFire, dueVerdict, loadJobs, saveJobs, withRun, type JobRun, type RunOutcome, type ScheduledJob } from "./scheduled_jobs.ts";
import { redactSecrets } from "./ask_lucid_screen.ts";
import { snapshotState, type SnapshotState } from "./job_wake.ts";
import { ANSWER_MAX, reportInstructions } from "./job_report.ts";

export interface SchedulerLaneView { id: string; name: string; cwd: string; model: string; status: string; autoApprove: boolean }
export interface LedgerHit { laneId: string; name: string; cwd: string; model?: string; sessionId?: string }

export interface JobSchedulerDeps {
  lanes: () => Promise<SchedulerLaneView[]>;
  laneBusy: (laneId: string) => boolean | null;
  /** An engine without lane holders: whether another engine's holder still runs the agent of this lane, which
   *  `lanes` does not list. It counts as busy, so it is never started a second time. */
  heldElsewhere?: (laneId: string) => boolean;
  /** Whether another running engine has this session open. No lane is brought back on such a session. */
  sessionElsewhere?: (sessionId: string) => boolean;
  /** Resolves when the lane's turn ends; the sink sees the lane's events. */
  prompt: (laneId: string, text: string, sink: (e: { type: string; message?: string; text?: string }) => void) => Promise<void>;
  /** Bring a recorded lane back (name, cwd, model, session). */
  recover: (hit: LedgerHit) => Promise<{ ok: boolean; lane?: SchedulerLaneView; reason?: string }>;
  /** An engine where no one stops a lane (the lucid CLI started it): stop the lane `recover` brought back for a
   *  run, once that run has ended, so its session is not left open here. */
  stopBroughtBack?: (laneId: string) => void;
  /** Newest ledger line for a lane id, else for a name + cwd. */
  ledgerLookup: (target: { laneId?: string; name: string; cwd: string }) => LedgerHit | null;
  setAuto: (laneId: string, on: boolean) => void;
  /** P-SCHED.MODEL1 (ADR-0860): switch a live lane's model for a run (and back). */
  setModel: (laneId: string, model: string) => Promise<{ ok: boolean; reason?: string }>;
  /** P-SCHED.REPORT1 (ADR-0860): write the run's HTML report and open it; the file's path and headline. */
  report?: (job: ScheduledJob, run: { startedAt: number; endedAt: number; outcome: RunOutcome; error?: string; model: string }, answer: string) => { path: string; headline: string };
  /** The HTML report the run itself left in the Agent's folder, if any (a job without `report`). */
  ownReport?: (folder: string, since: number) => string | null;
  cancel: (laneId: string) => void;
  /** P-WAKE.1 (ADR-0483 item 6): managed `jobs.enabled: false` stops the scheduler firing anything. */
  enabled?: () => boolean;
  /** P-WAKE.1: managed `jobs.allowExternalWake` (and `enabled`), re-read when a claimed wake reaches its fire time. */
  wakeAllowed?: () => boolean;
  /** P-WAKE.1: managed `jobs.maxAutoTier` with `security.loop.maxAutoTier`: false = a job may not turn its lane's
   *  auto-approve on (lane auto-approve grants every tier, so any ceiling below T4 forbids it). Absent = allowed. */
  autoAllowed?: () => boolean;
  /** P-WAKE.1: told whenever the scheduler disarms a job (a one-time job after its run, the folder-gone and the
   *  changed-outside-LUCID suspends), so the job's OS task is disabled too. dev.ts: syncJobOsTask(job, "disable"). */
  osDisarm?: (job: ScheduledJob) => void;
  audit: (e: { jobId: string; name: string; outcome: RunOutcome | "started"; laneId?: string; note?: string }) => void;
  now?: () => number;
  exists?: (path: string) => boolean;
  load?: () => ScheduledJob[];
  save?: (jobs: ScheduledJob[]) => void;
  /** P-WAKE.1: take the cross-process fire claim for a job; the release function, or null when another engine holds
   *  it. Default: scheduled_jobs.ts claimFire when the real store is used. */
  claim?: (jobId: string) => (() => void) | null;
}

export const JOB_TICK_MS = 30_000;
/** The note of a run whose end was never recorded (lucid-jobs `scheduler.rs` writes the same). */
const CUT_OFF = "the run's end was not recorded: LUCID was restarted or the job changed hands while it ran";
/** A history row of a run that is on, or was when its engine last wrote it. */
const unended = (h: JobRun): boolean => h.note === "running" && h.endedAt === undefined;

interface InFlight { jobId: string; laneId: string; startedAt: number; fireAt: number; restoreAuto: boolean | null; timer: Timer }

export class JobScheduler {
  #timer: Timer | null = null;
  #inFlight = new Map<string, InFlight>();
  #ticking = false;
  /** P-WAKE.1: jobs an external wake has claimed, waiting for their fire time (count as running). */
  #woken = new Set<string>();
  /** Jobs whose fire() has started and not finished, claimed synchronously before fire's first await, so a
   *  tick and a wake (or two ticks' worth of callers) can never fire the same job twice. */
  #firing = new Set<string>();
  /** The store-level fire claim: `deps.claim`, else claimFire on the real store. An injected in-memory store (`load`
   *  without `claim`) has no second process, so it takes none. */
  readonly #claim: ((jobId: string) => (() => void) | null) | null;
  constructor(private readonly deps: JobSchedulerDeps) {
    this.#claim = deps.claim ?? (deps.load ? null : (id) => claimFire(id));
  }

  start(): void {
    if (this.#timer) return;
    this.#timer = setInterval(() => { void this.tick(); }, JOB_TICK_MS);
    if (typeof this.#timer.unref === "function") this.#timer.unref();
  }
  stop(): void { if (this.#timer) { clearInterval(this.#timer); this.#timer = null; } }

  /** Jobs with a run in progress right now (for the tile's `attn` and the sheet). */
  running(): string[] { return [...new Set([...this.#inFlight.keys(), ...this.#woken, ...this.#firing])]; }

  /** P-WAKE.1 (ADR-0483): an accepted external wake. Claims the job at once (a second wake or the tick sees it
   *  running), waits until the fire time (the OS task fires WAKE_LEAD_MS early), then re-checks everything that
   *  could have changed meanwhile (managed policy, armed, suspended, the arm-time nonce and snapshot) and fires
   *  it through the same path as the tick only if all still hold. Resolves once claimed. */
  async wake(job: ScheduledJob, fireAt: number, now = this.#now()): Promise<void> {
    if (this.#woken.has(job.id) || this.#inFlight.has(job.id) || this.#firing.has(job.id)) return;
    this.#woken.add(job.id);
    const t = setTimeout(() => {
      // try/finally: a throw from load or audit must still release the claim, or the job counts as running forever.
      let go: Promise<void> = Promise.resolve();
      try {
        const current = this.#load().find((j) => j.id === job.id);
        // The policy re-read matters only to a host whose managed config can change while the engine runs (today the
        // engine caches managedConfig() per process, so in production it repeats the accept-time check; kept so a
        // future live reload cannot fire a wake the new policy forbids).
        const why = this.deps.enabled?.() === false || this.deps.wakeAllowed?.() === false ? "managed policy turned external wake off"
          : !current ? "the job was deleted"
          : !current.armed || current.suspended ? "the job was disarmed or suspended"
          : current.wakeNonce !== job.wakeNonce || snapshotState(current) !== "ok" ? "the job changed after the wake was accepted"
          : null;
        if (why) this.deps.audit({ jobId: job.id, name: job.name, outcome: "cancelled", note: `wake dropped at fire time: ${why}` });
        else if (current) go = this.fire(current, fireAt, this.#now()).catch(() => { /* fire records its own errors */ });
      } catch (err) {
        // load or audit threw: nothing runs (fail-closed), but the operator can see the wake was dropped.
        console.error(`[jobs] wake for ${job.id} dropped: ${err instanceof Error ? err.message : String(err)}`);
      } finally {
        void go.finally(() => { this.#woken.delete(job.id); });
      }
    }, Math.max(0, fireAt - now));
    if (typeof t.unref === "function") t.unref();
  }
  /** One tick: fire every job that is due. Overlapping ticks are refused, never queued. */
  async tick(now = this.#now()): Promise<void> {
    if (this.#ticking || !owns("jobs")) return;
    this.#closeCutOff(now);
    if (this.deps.enabled?.() === false) return;
    this.#ticking = true;
    try {
      const jobs = this.#load();
      for (const job of jobs) {
        if (this.#inFlight.has(job.id) || this.#woken.has(job.id) || this.#firing.has(job.id)) continue;
        // A store edit that bypassed the routes (which re-arm and re-snapshot) leaves the arm-time snapshot stale, and
        // a missing snapshot counts as edited, as the wake does: the job is suspended, not run, until re-armed. A job
        // signed under another key (another LUCID flavor sharing the store, or a key switch) is skipped, not suspended.
        // A key that cannot be read right now skips every job this tick (fail-closed) instead of throwing out of it.
        let signed: SnapshotState = "ok";
        if (job.armed && !job.suspended) {
          try { signed = snapshotState(job); } catch (err) {
            console.error(`[jobs] ${job.id} not checked: ${err instanceof Error ? err.message : String(err)}`);
            continue;
          }
        }
        if (signed === "other-key") continue;
        if (signed === "edited") {
          const note = "the job changed outside LUCID after it was armed; re-arm it to run it";
          this.#patch(job.id, (j) => ({ ...j, armed: false, suspended: note }));
          this.deps.audit({ jobId: job.id, name: job.name, outcome: "suspended", note });
          continue;
        }
        const v = dueVerdict(job, now);
        if (!v.due) {
          if ("skippedFireAt" in v) this.#patch(job.id, (j) => withRun(j, { startedAt: now, endedAt: now, outcome: "cancelled", note: `missed fire at ${new Date(v.skippedFireAt).toLocaleString()} skipped (policy: skip)` }, v.skippedFireAt));
          continue;
        }
        await this.fire(job, v.fireAt, now);
      }
    } finally { this.#ticking = false; }
  }

  /** Closes the runs whose end was never recorded: their engine went, or the list changed hands under them. Nobody
   *  holds the claim of such a run. */
  #closeCutOff(now: number): void {
    if (!this.#claim) return;
    for (const job of this.#load().filter((j) => j.history.some(unended))) {
      if (this.#firing.has(job.id) || this.#inFlight.has(job.id)) continue;
      const release = this.#claim(job.id);
      if (!release) continue;
      let closed = false;
      try {
        this.#patch(job.id, (j) => ({
          ...j,
          ...(j.history[0] && unended(j.history[0]) ? { lastOutcome: "interrupted" as const } : {}),
          history: j.history.map((h) => {
            if (!unended(h)) return h;
            closed = true;
            return { ...h, endedAt: now, outcome: "interrupted" as const, note: CUT_OFF };
          }),
        }));
      } finally { release(); }
      if (closed) this.deps.audit({ jobId: job.id, name: job.name, outcome: "interrupted", note: CUT_OFF });
    }
  }

  /** Fire one job now (the tick, or the sheet's Run now, which passes `manual`). A job already firing is a no-op. */
  async fire(job: ScheduledJob, fireAt: number, now = this.#now(), manual = false): Promise<void> {
    if (this.#firing.has(job.id) || this.#inFlight.has(job.id) || this.deps.enabled?.() === false) return;
    // P-WAKE.1: the store-level claim, taken (synchronously, beside the in-process one) before the lane is resolved, so
    // a second engine on the same store (the app opened during a wake) cannot fire the job in the gap before the cursor
    // moves. Held for the whole run.
    const release = this.#claim ? this.#claim(job.id) : () => {};
    if (!release) return;
    this.#firing.add(job.id); // synchronous claim, before the first await
    try {
      // Read again after claiming, and run what is there now: the tick that found the job may have run others for
      // minutes since. One that was deleted, switched off or changed by hand meanwhile does not run, and a fire the
      // other engine already acted on (the cursor moved past it) is not owed.
      const current = this.#load().find((j) => j.id === job.id);
      const owed = (j: ScheduledJob): boolean => {
        if (!j.armed || j.suspended || (j.lastFireAt ?? -Infinity) >= fireAt) return false;
        try { return snapshotState(j) === "ok"; } catch { return false; } // an unreadable key runs nothing
      };
      if (current && (manual || owed(current))) await this.#fire(current, fireAt, now, manual);
    } finally { this.#firing.delete(job.id); release(); }
  }

  async #fire(job: ScheduledJob, fireAt: number, now: number, manual: boolean): Promise<void> {
    const target = job.target;
    const exists = this.deps.exists ?? existsSync;
    if (!exists(target.cwd)) {
      this.#patch(job.id, (j) => ({ ...withRun(j, { startedAt: now, endedAt: now, outcome: "suspended", note: `folder not found: ${target.cwd}` }, fireAt), armed: false, suspended: `the agent's folder no longer exists: ${target.cwd}` }));
      this.deps.audit({ jobId: job.id, name: job.name, outcome: "suspended", note: `folder not found: ${target.cwd}` });
      return;
    }
    // Live lane first: by id, then by the durable name + folder pair.
    const live = await this.deps.lanes();
    let lane = live.find((l) => l.status !== "stopped" && ((target.laneId && l.id === target.laneId) || (l.name === target.name && samePath(l.cwd, target.cwd))));
    if (lane && this.deps.laneBusy(lane.id)) return this.#waiting(job, lane.id, "the agent is busy; the run starts when it is idle", now, manual);
    const broughtBack = !lane;
    if (!lane) {
      const hit = this.deps.ledgerLookup({ laneId: target.laneId, name: target.name, cwd: target.cwd }) ?? { laneId: "", name: target.name, cwd: target.cwd, model: target.model };
      if (this.deps.heldElsewhere?.(hit.laneId)) return this.#waiting(job, hit.laneId, "another engine's holder runs the agent; the run starts when that has ended", now, manual);
      if (hit.sessionId && this.deps.sessionElsewhere?.(hit.sessionId)) return this.#waiting(job, hit.laneId, "another LUCID has the agent's session open; the run starts when it is closed there", now, manual);
      const r = await this.deps.recover({ ...hit, model: job.model || (hit.model ?? target.model) });
      if (!r.ok || !r.lane) {
        const reason = r.reason === undefined ? undefined : redactSecrets(r.reason);
        this.#patch(job.id, (j) => withRun(j, { startedAt: now, endedAt: now, outcome: "error", note: `could not bring the lane back: ${reason ?? "unknown"}` }, fireAt));
        this.deps.audit({ jobId: job.id, name: job.name, outcome: "error", note: reason });
        return;
      }
      lane = r.lane;
    }
    const laneId = lane.id;
    // P-SCHED.MODEL1: the picked model or nothing. Running on another one could send the work to a provider the user
    // did not choose, so a switch that fails ends the run here.
    const laneModel = lane.model;
    const switched = !!job.model && laneModel !== job.model;
    if (switched) {
      const r = await this.deps.setModel(laneId, job.model!);
      if (!r.ok) {
        const note = `could not switch the agent to ${job.model}: ${redactSecrets(r.reason ?? "unknown")}`;
        this.#patch(job.id, (j) => withRun(j, { startedAt: now, endedAt: now, outcome: "error", laneId, note }, fireAt));
        this.deps.audit({ jobId: job.id, name: job.name, outcome: "error", laneId, note });
        if (broughtBack) this.deps.stopBroughtBack?.(laneId);
        return;
      }
    }
    const auto = job.autoApprove && this.deps.autoAllowed?.() !== false;
    const restoreAuto = lane.autoApprove === auto ? null : lane.autoApprove;
    if (restoreAuto !== null) this.deps.setAuto(laneId, auto);
    const startedAt = this.#now(); // not `now`: bringing the agent back may have taken a while
    this.#patch(job.id, (j) => withRun(j, { startedAt, outcome: "ok", laneId, note: "running" }, fireAt));
    this.deps.audit({ jobId: job.id, name: job.name, outcome: "started", laneId });
    const timer = setTimeout(() => { this.deps.cancel(laneId); }, job.maxMinutes * 60_000);
    if (typeof timer.unref === "function") timer.unref();
    const flight: InFlight = { jobId: job.id, laneId, startedAt, fireAt, restoreAuto, timer };
    this.#inFlight.set(job.id, flight);
    let error: string | null = null;
    let sawError = false;
    let answer = "";
    try {
      await this.deps.prompt(laneId, job.report ? job.prompt + reportInstructions() : job.prompt, (e) => {
        if (e.type === "error") { sawError = true; error = e.message ?? "error"; }
        else if (job.report && e.type === "token" && e.text) { answer += e.text; if (answer.length > 2 * ANSWER_MAX) answer = answer.slice(-ANSWER_MAX); }
      });
    } catch (e) { sawError = true; error = e instanceof Error ? e.message : String(e); }
    finally {
      // An agent's error may quote what it was given to work with; the history and the audit keep it masked.
      if (error !== null) error = redactSecrets(error);
      clearTimeout(timer);
      this.#inFlight.delete(job.id);
      if (restoreAuto !== null) this.deps.setAuto(laneId, restoreAuto);
      if (switched) await this.deps.setModel(laneId, laneModel).catch(() => { /* the lane keeps the job's model; its card shows it */ });
      if (broughtBack) this.deps.stopBroughtBack?.(laneId);
    }
    const endedAt = this.#now();
    const timedOut = endedAt - startedAt >= job.maxMinutes * 60_000 - 1000;
    const outcome: RunOutcome = timedOut ? "timeout" : sawError ? "error" : "ok";
    const why: string | undefined = timedOut ? `canceled after ${job.maxMinutes} min` : (error ?? undefined);
    let report: string | undefined;
    let note = why;
    try {
      if (job.report && this.deps.report) {
        const r = this.deps.report(job, { startedAt, endedAt, outcome, error: why, model: job.model || laneModel }, answer);
        report = r.path;
        note ??= r.headline;
      } else report = this.deps.ownReport?.(target.cwd, startedAt) ?? undefined;
    } catch (e) { note = `${why ? `${why}; ` : ""}the report was not written: ${e instanceof Error ? e.message : String(e)}`; }
    this.#patch(job.id, (j) => ({ ...j, lastOutcome: outcome, history: j.history.map((h, i) => (i === 0 && h.startedAt === startedAt ? { ...h, endedAt, outcome, note, ...(report ? { report } : {}) } : h)) }));
    this.deps.audit({ jobId: job.id, name: job.name, outcome, laneId, note: error ?? undefined });
  }

  /** Never preempt: leave the fire owed and try again next tick. Recorded once per fire so the sheet shows
   *  "waiting for the lane", without consuming the fire (lastFireAt is not advanced). */
  #waiting(job: ScheduledJob, laneId: string, note: string, now: number, manual: boolean): void {
    if (job.lastOutcome !== "waiting" || manual) {
      this.#patch(job.id, (j) => ({ ...j, lastOutcome: "waiting", history: [{ startedAt: now, endedAt: now, outcome: "waiting" as const, laneId, note }, ...j.history].slice(0, 50) }));
    }
  }

  #now(): number { return (this.deps.now ?? Date.now)(); }
  #load(): ScheduledJob[] { return (this.deps.load ?? loadJobs)(); }
  #patch(id: string, f: (j: ScheduledJob) => ScheduledJob): void {
    if (!owns("jobs")) return; // the owner changed under a run: the list is the other program's now
    const jobs = this.#load();
    const i = jobs.findIndex((j) => j.id === id);
    if (i < 0) return;
    const before = jobs[i]!;
    jobs[i] = f(before);
    (this.deps.save ?? saveJobs)(jobs);
    // Every scheduler disarm goes through here; the OS task follows it.
    if (before.armed && !jobs[i]!.armed) {
      try { this.deps.osDisarm?.(jobs[i]!); } catch (err) { console.error(`[jobs] disabling the OS task of ${id} failed: ${err instanceof Error ? err.message : String(err)}`); }
    }
  }
}

function samePath(a: string, b: string): boolean {
  const n = (p: string) => p.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
  return n(a) === n(b);
}

/** PURE: the history row a run left, for the sheet. */
export function runLabel(r: JobRun): string {
  const when = new Date(r.startedAt).toLocaleString();
  const dur = r.endedAt ? ` (${Math.max(1, Math.round((r.endedAt - r.startedAt) / 60_000))} min)` : "";
  return `${when}: ${r.outcome}${dur}${r.note ? ` - ${r.note}` : ""}`;
}
