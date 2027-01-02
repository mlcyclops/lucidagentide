// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/jobs_view.ts - P-SCHED.2 (ADR-0443 decision 5): the Jobs rail tile, its premium hover
// (a 7-day by 24-hour grid plus the next runs) and the Jobs sheet, as PURE builders (the format.ts
// convention: data in, HTML out) so the layout rules are unit-tested. app.ts owns the DOM, the bridge
// calls and the clicks. Invariant 11 everywhere: every row's label is one ellipsised line, prose never
// sits as raw text among flex items.

import { describeCron, firesBetween, parseCron } from "../cron.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipEsc } from "./tip_text.ts"; // P-TIP.1 (ADR-0599)

export type JobOutcome = "ok" | "error" | "timeout" | "interrupted" | "waiting" | "suspended" | "cancelled";
export interface JobRunView { startedAt: number; endedAt?: number; outcome: JobOutcome; laneId?: string; note?: string; /** P-SCHED.REPORT1: the run's HTML report on disk. */ report?: string }
export interface JobView {
  id: string; name: string; prompt: string; cron: string; armed: boolean; autoApprove: boolean; maxMinutes: number;
  missed: "run-once" | "skip"; createdAt: number; lastRunAt?: number; lastOutcome?: JobOutcome; suspended?: string;
  nextFireAt: number | null; history: JobRunView[];
  /** P-SCHED.AGENT1: a one-time run (disarmed by the engine after its date). */
  once?: boolean;
  /** P-SCHED.MODEL1 / P-SCHED.REPORT1 (ADR-0860): the job's own model ("" = the agent's) and its HTML report option. */
  model?: string; report?: boolean;
  target: { laneId?: string; name: string; cwd: string; model?: string; repo?: string };
  /** P-WAKE.1 (ADR-0483): the job's OS task. Registered: the OS starts LUCID for each fire (on win32 it also wakes
   *  the machine; launchd and systemd user timers do not). */
  osTask?: { platform: string; registered: boolean; reason?: string };
}
export interface UpcomingFire { at: number; jobId: string; name: string; lane: string; repo: string }
/** P-WAKE.1 (ADR-0483): the "Run armed jobs while LUCID is closed" switch. Off by default; `managed` pins it.
 *  `platform`: the engine's OS, so the note says what an OS task does there. */
export interface ExternalWakeView { userOn: boolean; on: boolean; offReason?: string; managed: "on" | "off" | null; platform?: string }
export interface JobsData { jobs: JobView[]; running: string[]; upcoming: UpcomingFire[]; externalWake?: ExternalWakeView }
export interface JobTargetView { laneId: string; name: string; cwd: string; model?: string; live: boolean; repo?: string }

const DAY = 86_400_000;
const DOW = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

export function fmtClock(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}
/** "in 3h", "in 25m", "Fri 02:00", "now". */
export function fmtNext(at: number | null, now: number): string {
  if (at === null) return "none";
  const diff = at - now;
  if (diff <= 60_000) return "now";
  if (diff < 3600_000) return `in ${Math.round(diff / 60_000)}m`;
  if (diff < 24 * 3600_000) return `in ${Math.round(diff / 3600_000)}h`;
  return `${DOW[new Date(at).getDay()]} ${fmtClock(at)}`;
}
export function repoLabel(t: { repo?: string; cwd: string }): string {
  const r = t.repo ?? "";
  if (r) return r.replace(/^https?:\/\//, "").replace(/\.git$/, "").split("/").slice(-2).join("/") || r;
  return t.cwd.split(/[\\/]/).filter(Boolean).pop() ?? t.cwd;
}

/** P-WAKE.1 (ADR-0483): what a registered OS task does on this platform, honestly. Only Task Scheduler wakes the
 *  machine (WakeToRun); a launchd LaunchAgent or a systemd user timer starts LUCID only while the machine is awake
 *  (os_schedule.ts platform notes), so a Mac closed overnight still misses its 03:00 run. */
function machineWord(platform: string | undefined): string {
  return platform === "darwin" ? "the Mac" : "this machine";
}
export function wakesMachine(platform: string | undefined): boolean {
  return platform === "win32";
}

/** P-WAKE.1: whether LUCID must stay open for the armed jobs, as one sentence. Every armed job with a registered OS
 *  task: the OS starts LUCID (on Windows it also wakes the machine), so LUCID may be closed. */
export function stayOpenNote(jobs: readonly JobView[]): string {
  const armed = jobs.filter((j) => j.armed && !j.suspended);
  const tasks = armed.filter((j) => j.osTask?.registered);
  const woken = tasks.length;
  const platform = tasks[0]?.osTask?.platform;
  const wakes = wakesMachine(platform);
  if (armed.length && woken === armed.length) {
    return wakes ? "Each armed job wakes this machine and starts LUCID, so LUCID can be closed."
      : `Each armed job starts LUCID through an OS task, so LUCID can be closed while ${machineWord(platform)} is awake; it does not wake ${machineWord(platform)} from sleep.`;
  }
  if (woken) {
    const need = armed.length - woken;
    const rest = wakes ? (woken === 1 ? "the other wakes this machine" : `the other ${woken} wake this machine`)
      : (woken === 1 ? `the other starts LUCID while ${machineWord(platform)} is awake` : `the other ${woken} start LUCID while ${machineWord(platform)} is awake`);
    return `${need} of ${armed.length} armed jobs ${need === 1 ? "needs" : "need"} LUCID open; ${rest}.`;
  }
  return "LUCID must stay open for a job to run.";
}

/** The "Job armed" toast's second sentence, from the engine's answer about the job's OS task. */
export function osTaskToast(osTask: JobView["osTask"]): string {
  if (osTask?.registered) {
    return wakesMachine(osTask.platform) ? "It wakes this machine, so LUCID can be closed."
      : `An OS task starts LUCID for it, so LUCID can be closed while ${machineWord(osTask.platform)} is awake (it does not wake ${machineWord(osTask.platform)} from sleep).`;
  }
  return `LUCID must stay open${osTask?.reason ? ` (${osTask.reason.replace(/; LUCID must stay open for this job$/, "")})` : ""}.`;
}

/** The Jobs sheet's subtitle. One source for the first paint and every redraw after an arm, disarm, run or delete. */
export function jobsSubText(jobs: readonly JobView[]): string {
  return `Wake a Fleet agent while you are away. ${stayOpenNote(jobs)} A job runs with the agent's model and folder.`;
}

/** The tile. `null` means "no tile" (no jobs exist yet: the LUCID points rule, no dead zero tile). */
export function jobsTile(data: JobsData | null, now: number): { n: string; label: string; attn: boolean; tip: string } | null {
  if (!data || !data.jobs.length) return null;
  const armed = data.jobs.filter((j) => j.armed && !j.suspended);
  const next = armed.map((j) => j.nextFireAt).filter((n): n is number => n !== null).sort((a, b) => a - b)[0] ?? null;
  const running = data.running.length;
  const waiting = data.jobs.some((j) => j.lastOutcome === "waiting" || j.suspended);
  const failed = data.jobs.some((j) => j.lastOutcome === "error" || j.lastOutcome === "timeout" || j.lastOutcome === "interrupted");
  const n = running ? `${running} live` : armed.length ? fmtNext(next, now) : "off";
  const tip = running
    ? `${running} scheduled job${running === 1 ? "" : "s"} running now. Hover for the week, click to manage.`
    : armed.length
      ? `${armed.length} armed job${armed.length === 1 ? "" : "s"}; the next fires ${fmtNext(next, now)}. ${stayOpenNote(data.jobs)} Hover for the week, click to manage.`
      : `${data.jobs.length} job${data.jobs.length === 1 ? "" : "s"}, none armed. Click to manage.`;
  return { n, label: "jobs", attn: waiting || failed || running > 0, tip };
}

/** The hover card: 7 columns (today first) by 24 rows, a filled cell per fire, then the next five runs. */
export function jobsHoverHtml(data: JobsData, now: number): string {
  const start = new Date(now); start.setHours(0, 0, 0, 0);
  const dayStart = start.getTime();
  const cells: string[][] = Array.from({ length: 7 }, () => Array.from({ length: 24 }, () => ""));
  const names: string[][] = Array.from({ length: 7 }, () => Array.from({ length: 24 }, () => ""));
  for (const f of data.upcoming) {
    const day = Math.floor((f.at - dayStart) / DAY);
    if (day < 0 || day > 6) continue;
    const hour = new Date(f.at).getHours();
    cells[day]![hour] = cells[day]![hour] ? "many" : "one";
    names[day]![hour] = names[day]![hour] ? `${names[day]![hour]}, ${f.name}` : f.name;
  }
  const head = Array.from({ length: 7 }, (_, i) => `<div class="jg-h">${i === 0 ? "today" : DOW[new Date(dayStart + i * DAY).getDay()]}</div>`).join("");
  const rows: string[] = [];
  for (let h = 0; h < 24; h++) {
    rows.push(`<div class="jg-hr">${h % 6 === 0 ? `${String(h).padStart(2, "0")}` : ""}</div>` + Array.from({ length: 7 }, (_, d) => `<div class="jg-c ${cells[d]![h]}"${names[d]![h] ? ` data-tip="${esc(tipEsc(`${DOW[new Date(dayStart + d * DAY).getDay()]} ${String(h).padStart(2, "0")}:00 ${names[d]![h]}`))}"` : ""}></div>`).join(""));
  }
  const next = data.upcoming.filter((f) => f.at >= now - 60_000 && f.at < dayStart + 7 * DAY).slice(0, 5).map((f) => `<div class="jn-row"><span class="jn-when">${esc(`${f.at - dayStart < DAY ? "today" : DOW[new Date(f.at).getDay()]} ${fmtClock(f.at)}`)}</span><span class="jn-repo">${esc(f.repo)}</span><span class="jn-name">${esc(f.name)}</span><span class="jn-lane">${esc(f.lane)}</span></div>`).join("");
  const armed = data.jobs.filter((j) => j.armed && !j.suspended).length;
  return `<div class="rt-h">${icon("calendar", 14)} Scheduled jobs</div>
    <div class="jg"><div class="jg-hr"></div>${head}${rows.join("")}</div>
    ${next ? `<div class="jn">${next}</div>` : `<div class="rt-d">${armed ? "No fires in the next seven days." : "No armed jobs. Click the tile to add or arm one."}</div>`}
    <div class="rt-d">${esc(`${data.jobs.length} job${data.jobs.length === 1 ? "" : "s"}, ${armed} armed. ${stayOpenNote(data.jobs)} Click the tile to manage.`)}</div>`;
}

export type CadenceKind = "daily" | "weekly" | "cron";
/** PURE: the builder's pickers to a cron expression. */
export function cadenceToCron(kind: CadenceKind, hhmm: string, days: number[], expr: string): string | null {
  const m = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(hhmm.trim());
  if (kind === "cron") return parseCron(expr) ? expr.trim() : null;
  if (!m) return null;
  const minute = Number(m[2]), hour = Number(m[1]);
  if (kind === "daily") return `${minute} ${hour} * * *`;
  const d = [...new Set(days.filter((x) => x >= 0 && x <= 6))].sort((a, b) => a - b);
  if (!d.length) return null;
  return `${minute} ${hour} * * ${d.join(",")}`;
}
/** The next three fires, for the live readout under the builder. */
export function nextThree(cron: string, now: number): string[] {
  return firesBetween(cron, new Date(now), new Date(now + 400 * DAY), 3).map((d) => `${DOW[d.getDay()]} ${d.toLocaleDateString()} ${fmtClock(d.getTime())}`);
}

function outcomePill(j: JobView, running: boolean): string {
  if (running) return `<span class="pill">running</span>`;
  if (j.suspended) return `<span class="pill quarantined">suspended</span>`;
  if (!j.armed) return `<span class="pill dismissed">disarmed</span>`;
  if (j.lastOutcome === "waiting") return `<span class="pill dismissed">waiting on the agent</span>`;
  if (j.lastOutcome === "error" || j.lastOutcome === "timeout" || j.lastOutcome === "interrupted") return `<span class="pill quarantined">${esc(j.lastOutcome)}</span>`;
  return `<span class="pill">armed</span>`;
}

/** PURE: a run's state in words, with the tone its dot takes. A run with no end is running, or was cut off when LUCID closed. */
export function runState(r: JobRunView, running: boolean): { word: string; tone: "ok" | "bad" | "off" } {
  if (r.endedAt === undefined) return running ? { word: "Running", tone: "off" } : { word: "Interrupted", tone: "bad" };
  switch (r.outcome) {
    case "ok": return { word: "Succeeded", tone: "ok" };
    case "error": return { word: "Failed", tone: "bad" };
    case "timeout": return { word: "Timed out", tone: "bad" };
    case "interrupted": return { word: "Interrupted", tone: "bad" };
    case "suspended": return { word: "Not run", tone: "bad" };
    case "cancelled": return { word: "Missed", tone: "off" };
    case "waiting": return { word: "Waiting for the agent", tone: "off" };
  }
}

/** The runs of one job, newest first (the engine keeps 50): when, how it went, how long it took, and where its report
 *  is. `canOpen`: the desktop shell can open the file and show its folder; without it the path can still be copied.
 *  Only an .html path gets an Open button, so a job store someone edited cannot turn it into a program launcher. */
export function runListHtml(j: JobView, running: boolean, canOpen: boolean): string {
  if (!j.history.length) return `<div class="job-run">No runs yet.</div>`;
  return j.history.map((r, i) => {
    const s = runState(r, running && i === 0);
    const took = r.endedAt !== undefined && r.endedAt > r.startedAt ? `${Math.max(1, Math.round((r.endedAt - r.startedAt) / 60_000))} min` : "";
    const when = new Date(r.startedAt).toLocaleString([], { weekday: "short", month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit" });
    const note = r.note && r.note !== "running" ? r.note : "";
    const file = r.report ? esc(r.report) : "";
    return `<div class="job-run"><div class="job-run-h"><i class="job-run-dot ${s.tone}"></i><span class="job-run-when">${esc(when)}</span><b class="${s.tone}">${s.word}</b><span class="job-run-took">${took}</span></div>`
      + (note ? `<div class="job-run-note" title="${esc(note)}">${esc(note)}</div>` : "")
      + (file ? `<div class="job-run-file"><span title="${file}"><bdi>${file}</bdi></span>`
        + (canOpen && /\.html?$/i.test(r.report!) ? `<button type="button" data-run-open="${file}" aria-label="Open this report in your browser" title="Open in your browser">${icon("link", 12)}</button>` : "")
        + (canOpen ? `<button type="button" data-run-folder="${file}" aria-label="Show this report in its folder" title="Show in folder">${icon("folder", 12)}</button>` : "")
        + `<button type="button" data-run-copy="${file}" aria-label="Copy this report's path" title="Copy path">${icon("copy", 12)}</button></div>` : "")
      + `</div>`;
  }).join("");
}

/** P-WAKE.1: the armed job's OS task line, or "" (disarmed, suspended, or an engine older than P-WAKE.1). */
function osTaskLine(j: JobView): string {
  if (!j.armed || j.suspended || !j.osTask) return "";
  const text = !j.osTask.registered ? `No OS task: ${j.osTask.reason ?? "LUCID must stay open for this job"}`
    : wakesMachine(j.osTask.platform) ? "OS task registered: wakes this machine for each run, so LUCID can be closed"
    : `OS task registered: starts LUCID for each run while ${machineWord(j.osTask.platform)} is awake, so LUCID can be closed (it does not wake ${machineWord(j.osTask.platform)} from sleep)`;
  return `<div class="job-target job-os${j.osTask.registered ? "" : " off"}" data-job-os="${j.osTask.registered ? "on" : "off"}">${icon(j.osTask.registered ? "clock" : "info", 11)}<span data-tip="${esc(tipEsc(text))}">${esc(text)}</span></div>`;
}

/** One job row in the sheet. */
export function jobRowHtml(j: JobView, now: number, running: boolean, canOpen = false): string {
  const next = j.armed && !j.suspended ? `next ${fmtNext(j.nextFireAt, now)}` : j.suspended ? j.suspended : "not scheduled";
  return `<div class="job-row" data-job="${esc(j.id)}">
    <div class="job-head">
      <b class="job-name">${esc(j.name)}</b>${outcomePill(j, running)}
      <span class="job-meta">${esc(describeCron(j.cron))} · ${esc(next)}</span>
    </div>
    <div class="job-target">${icon("folder", 11)}<span>${esc(j.target.name)} · ${esc(repoLabel(j.target))}${j.model || j.target.model ? ` · ${esc(j.model || j.target.model!)}` : ""}${j.report ? " · HTML report" : ""}${j.autoApprove ? " · auto-mode" : " · asks park"} · ${j.maxMinutes} min cap · missed: ${j.missed}</span></div>
    ${osTaskLine(j)}
    <div class="job-prompt">${esc(j.prompt.length > 180 ? `${j.prompt.slice(0, 180)}\u2026` : j.prompt)}</div>
    <div class="job-acts">
      <button class="btn-mini ${j.armed && !j.suspended ? "" : "ok"}" data-job-arm="${esc(j.id)}" data-arm-to="${j.armed && !j.suspended ? "0" : "1"}">${j.armed && !j.suspended ? `${icon("close", 11)} Disarm` : `${icon("check", 11)} Arm`}</button>
      <button class="btn-mini" data-job-run="${esc(j.id)}"${running ? " disabled" : ""}>${icon("bolt", 11)} Run now</button>
      <button class="btn-mini" data-job-edit="${esc(j.id)}">${icon("pen", 11)} Edit</button>
      <button class="btn-mini" data-job-hist="${esc(j.id)}" aria-expanded="false">${icon("clock", 11)} History</button>
      <button class="btn-mini danger" data-job-del="${esc(j.id)}">${icon("trash", 11)} Delete</button>
    </div>
    <div class="job-hist" hidden>${runListHtml(j, running, canOpen)}</div>
  </div>`;
}

/** P-WAKE.1 (ADR-0483): the sheet's external wake switch, or "" for an engine older than it. Off by default; a
 *  managed value disables the checkbox and says so; the line under it is why wake is off right now, if it is. */
export function externalWakeHtml(w: ExternalWakeView | undefined): string {
  if (!w) return "";
  const checked = w.managed === "on" || (w.managed !== "off" && w.userOn);
  const what = wakesMachine(w.platform) ? "Each armed job registers an OS task that wakes this machine and starts LUCID."
    : `Each armed job registers an OS task that starts LUCID while ${machineWord(w.platform)} is awake; it does not wake ${machineWord(w.platform)} from sleep.`;
  // Wake can be off even when the organization turned it on (no OS key store, for one): then say why, not "on".
  const note = w.managed === "off" ? "Your organization keeps scheduled jobs in-app."
    : w.managed === "on" ? (w.on ? `Your organization turned this on. ${what}` : `Your organization turned this on, but it is off: ${w.offReason ?? "unavailable"}.`)
    : w.on ? what
    : w.userOn && w.offReason ? `Off: ${w.offReason}.` : "Off by default: armed jobs run only while LUCID is open.";
  return `<label class="job-wake-switch" data-job-wake-row><input type="checkbox" data-job-wake${checked ? " checked" : ""}${w.managed ? " disabled" : ""} /><span>Run armed jobs while LUCID is closed</span></label><div class="job-target job-os${w.on ? "" : " off"}" data-job-wake-note>${icon(w.on ? "clock" : "info", 11)}<span data-tip="${esc(tipEsc(note))}">${esc(note)}</span></div>`;
}

/** The whole sheet body: the list, then the add form. */
export function jobsSheetHtml(data: JobsData, targets: JobTargetView[], now: number, models: readonly ModelChoice[] = [], canOpen = false): string {
  const rows = data.jobs.map((j) => jobRowHtml(j, now, data.running.includes(j.id), canOpen)).join("");
  return `<div class="jobs-head"><span class="jobs-title">${icon("calendar", 16)} Scheduled jobs</span><span class="jobs-sub">${esc(jobsSubText(data.jobs))}</span><button class="set-close" data-jobs-close aria-label="Close">${icon("close", 16)}</button></div>
  <div class="jobs-body">
    <div class="jobs-wake" data-jobs-wake>${externalWakeHtml(data.externalWake)}</div>
    <div class="jobs-list">${rows || `<div class="cfg-empty">No jobs yet. Add one below; it starts disarmed.</div>`}</div>
    ${jobFormHtml(targets, NEW_JOB_VALUES, undefined, models)}
  </div>`;
}

// P-JOBEDIT.1 (ADR-0798): ONE form for New job and Edit. `values` prefill it; `editing` (a saved job) turns
// the heading, the arm label and the actions into the edit variant and carries the job id on the form.

export interface JobFormValues {
  name: string; targetLaneId: string; prompt: string;
  kind: CadenceKind; hhmm: string; days: number[]; cron: string;
  autoApprove: boolean; armed: boolean; maxMinutes: number; missed: "run-once" | "skip";
  /** "" = the agent's own model. */
  model: string; report: boolean;
}
export const NEW_JOB_VALUES: JobFormValues = {
  name: "", targetLaneId: "", prompt: "", kind: "daily", hhmm: "02:00", days: [1, 2, 3, 4, 5], cron: "",
  autoApprove: false, armed: false, maxMinutes: 60, missed: "run-once", model: "", report: false,
};

/** PURE: the inverse of cadenceToCron. A plain "m h * * *" is daily, "m h * * d,d" weekly, anything else stays a cron expression. */
export function cronToCadence(cron: string): { kind: CadenceKind; hhmm: string; days: number[]; cron: string } {
  const c = cron.trim();
  const m = /^(\d{1,2}) (\d{1,2}) \* \* (\*|[0-6](?:,[0-6])*)$/.exec(c);
  const [, min, hour, dow] = m ?? [];
  if (min !== undefined && hour !== undefined && dow !== undefined && Number(min) <= 59 && Number(hour) <= 23) {
    const hhmm = `${hour.padStart(2, "0")}:${min.padStart(2, "0")}`;
    if (dow === "*") return { kind: "daily", hhmm, days: NEW_JOB_VALUES.days, cron: "" };
    return { kind: "weekly", hhmm, days: [...new Set(dow.split(",").map(Number))].sort((a, b) => a - b), cron: "" };
  }
  return { kind: "cron", hhmm: NEW_JOB_VALUES.hhmm, days: NEW_JOB_VALUES.days, cron: c };
}

/** PURE: a saved job to the form's prefill. */
export function jobFormValues(j: JobView): JobFormValues {
  return {
    name: j.name, targetLaneId: j.target.laneId ?? "", prompt: j.prompt, ...cronToCadence(j.cron),
    autoApprove: j.autoApprove, armed: j.armed, maxMinutes: j.maxMinutes, missed: j.missed,
    model: j.model ?? "", report: j.report === true,
  };
}

/** PURE: the form's fields (FormData-shaped) to values. */
export function jobFormRead(fd: { get(k: string): unknown; getAll(k: string): unknown[] }): JobFormValues {
  const s = (k: string, d = "") => { const v = fd.get(k); return v == null ? d : String(v); };
  const n = (k: string, d: number) => { const v = fd.get(k); return v == null || v === "" ? d : Number(v); };
  return {
    name: s("name"), targetLaneId: s("target"), prompt: s("prompt"),
    kind: s("kind", "daily") as CadenceKind, hhmm: s("hhmm"), days: fd.getAll("day").map((d) => Number(d)), cron: s("cron"),
    autoApprove: fd.get("autoApprove") === "on", armed: fd.get("armed") === "on",
    maxMinutes: n("maxMinutes", 60), missed: s("missed", "run-once") === "skip" ? "skip" : "run-once",
    model: s("model"), report: fd.get("report") === "on",
  };
}

export interface JobSpecOut {
  name: string; prompt: string; cron: string; target: { laneId?: string; name: string; cwd: string; model?: string; repo?: string };
  autoApprove: boolean; armed: boolean; maxMinutes: number; missed: "run-once" | "skip"; model: string; report: boolean;
}
/** PURE: the client-side checks shared by create and edit (the engine's normalizeJobSpec checks the rest).
 *  Editing keeps the saved target when its agent is no longer in the list and the pick is unchanged. */
export function jobSpecFrom(v: JobFormValues, targets: JobTargetView[], editing?: JobView): { ok: true; spec: JobSpecOut } | { ok: false; error: string } {
  const cron = cadenceToCron(v.kind, v.hhmm, v.days, v.cron);
  if (!cron) return { ok: false, error: "Pick a valid time, day set, or cron expression." };
  const t = targets.find((x) => x.laneId === v.targetLaneId);
  const target = t ? { laneId: t.laneId, name: t.name, cwd: t.cwd, model: t.model, repo: t.repo }
    : editing && (editing.target.laneId ?? "") === v.targetLaneId ? editing.target : null;
  if (!target) return { ok: false, error: "Pick an agent (start one in Fleet first)." };
  return { ok: true, spec: {
    name: v.name, prompt: v.prompt, cron, target, autoApprove: v.autoApprove, armed: v.armed,
    maxMinutes: v.maxMinutes, missed: v.missed, model: v.model, report: v.report,
  } };
}

/** PURE: only the fields an edit changed, for /api/jobs/update's `patch` (the engine merges it onto the saved job). */
export function jobPatch(j: JobView, spec: JobSpecOut): Record<string, unknown> {
  const before: JobSpecOut = {
    name: j.name, prompt: j.prompt, cron: j.cron, target: j.target, autoApprove: j.autoApprove, armed: j.armed, maxMinutes: j.maxMinutes,
    missed: j.missed, model: j.model ?? "", report: j.report === true,
  };
  const out: Record<string, unknown> = {};
  for (const k of Object.keys(spec) as (keyof JobSpecOut)[]) {
    const a = before[k], b = spec[k];
    const same = k === "target" ? (before.target.laneId ?? "") === (spec.target.laneId ?? "") && before.target.cwd === spec.target.cwd : a === b;
    if (!same) out[k] = b;
  }
  return out;
}

export interface ModelChoice { value: string; label: string }
/** PURE: a schedule's model choices with `current` selected; a current model that is no longer offered stays listed. */
export function modelOptionsHtml(models: readonly ModelChoice[], current: string): string {
  const all = !current || models.some((m) => m.value === current) ? models : [{ value: current, label: current }, ...models];
  return all.map((m) => `<option value="${esc(m.value)}"${m.value === current ? " selected" : ""}>${esc(m.label)}</option>`).join("");
}

/** The New job / Edit job form (one implementation). */
export function jobFormHtml(targets: JobTargetView[], values: JobFormValues = NEW_JOB_VALUES, editing?: JobView, models: readonly ModelChoice[] = []): string {
  const v = values;
  const sel = (a: string, b: string) => (a === b ? " selected" : "");
  const known = targets.some((t) => t.laneId === v.targetLaneId);
  const keep = editing && !known ? `<option value="${esc(v.targetLaneId)}" selected>${esc(`${editing.target.name} · ${repoLabel(editing.target)} (saved)`)}</option>` : "";
  const opts = keep + targets.map((t) => `<option value="${esc(t.laneId)}"${sel(t.laneId, v.targetLaneId)}>${esc(`${t.name} · ${repoLabel(t)}${t.live ? "" : " (remembered)"}`)}</option>`).join("");
  return `<form class="job-form" data-job-form${editing ? ` data-job-editing="${esc(editing.id)}"` : ""}>
      <div class="job-form-h">${editing ? `${icon("pen", 13)} Edit job <span class="job-form-sub">Changes apply from the next run; a run in progress finishes as it started.</span>` : `${icon("plus", 13)} New job`}</div>
      <label class="job-f"><span>Name</span><input class="prov-key" name="name" required maxlength="80" placeholder="Nightly ticket triage" value="${esc(v.name)}" /></label>
      <label class="job-f"><span>Agent</span><select class="prov-key" name="target" required>${opts || `<option value="">no agents yet (spawn one in Fleet)</option>`}</select></label>
      <label class="job-f"><span>Model</span><select class="prov-key" name="model"><option value="">The agent's own model</option>${modelOptionsHtml(models, v.model)}</select></label>
      <label class="job-f"><span>Prompt</span><textarea class="prov-key" name="prompt" rows="3" required placeholder="What the agent should do when the job fires">${esc(v.prompt)}</textarea></label>
      <div class="job-f"><span id="jobWhenLbl">When</span>
        <div class="job-when">
          <select class="prov-key" name="kind" aria-labelledby="jobWhenLbl"><option value="daily"${sel(v.kind, "daily")}>Every day at</option><option value="weekly"${sel(v.kind, "weekly")}>Weekly at</option><option value="cron"${sel(v.kind, "cron")}>Cron expression</option></select>
          <input class="prov-key job-time" name="hhmm" type="time" aria-labelledby="jobWhenLbl" value="${esc(v.hhmm)}"${v.kind === "cron" ? " hidden" : ""} />
          <span class="job-days" data-job-days${v.kind === "weekly" ? "" : " hidden"}>${DOW.map((d, i) => `<label><input type="checkbox" name="day" value="${i}"${v.days.includes(i) ? " checked" : ""} /> ${d}</label>`).join("")}</span>
          <input class="prov-key job-cron" name="cron" aria-labelledby="jobWhenLbl" placeholder="0 2 * * 1-5" value="${esc(v.cron)}"${v.kind === "cron" ? "" : " hidden"} />
        </div>
        <div class="job-next" data-job-next></div>
      </div>
      <div class="job-f"><span>Options</span><div class="job-opts">
        <label><input type="checkbox" name="autoApprove"${v.autoApprove ? " checked" : ""} /><span>Full auto-mode for the run (the gate still scans every call; without it, an ask parks the run until you answer)</span></label>
        <label><input type="checkbox" name="report"${v.report ? " checked" : ""} /><span>Write an HTML report of each run and open it in the browser</span></label>
        <label><span>Cap</span> <input class="prov-key job-num" name="maxMinutes" type="number" min="1" max="720" value="${v.maxMinutes}" /> <span>min</span></label>
        <label><span>If missed</span> <select class="prov-key" name="missed"><option value="run-once"${sel(v.missed, "run-once")}>run once within 2 h</option><option value="skip"${sel(v.missed, "skip")}>skip</option></select></label>
        <label><input type="checkbox" name="armed"${v.armed ? " checked" : ""} /><span>${editing ? "Armed" : "Arm now"}</span></label>
      </div></div>
      <div class="job-form-acts"><button class="btn-mini ok" type="submit">${icon("check", 12)} ${editing ? "Save changes" : "Save job"}</button>${editing ? `<button class="btn-mini" type="button" data-job-edit-cancel>${icon("close", 12)} Cancel</button>` : ""}<span class="job-form-err" data-job-err></span></div>
    </form>`;
}
