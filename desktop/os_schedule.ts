// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/os_schedule.ts - P-WAKE.1 (ADR-0483 items 3-4): one OS task per armed scheduled job, and the cloud
// trigger templates. Promoted from the maintainer spike (harness/maintainer/os_schedule.ts keeps its own
// interval/daily plans). The plan builders are PURE and emit exact commands and unit text; applyWakeTask is
// the one place that writes the unit file and runs a command, and the engine calls it only when the user arms,
// disarms or deletes a job.
//
// Every registered command is `<lucid launcher> job wake <id> --trigger <name> --nonce <nonce>`: never omp,
// never a prompt. The task fires WAKE_LEAD_MS before each fire. A cron that a platform cannot express EXACTLY
// as at most MAX_TRIGGERS explicit triggers is refused (ScheduleRefusedError), never approximated: the job
// stays armed in-app and the sheet says LUCID must stay open.

import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { parseCron, type CronFields } from "./cron.ts";
import type { ScheduledJob } from "./scheduled_jobs.ts";

export type Platform = "win32" | "darwin" | "linux";
export type CloudProvider = "azure" | "aws" | "gcp";

export const MAX_TRIGGERS = 48; // Task Scheduler's own per-task trigger limit, applied everywhere
const LEAD_MIN = 2; // WAKE_LEAD_MS in minutes (job_wake.ts imports this module, so the constant is mirrored)

export class ScheduleRefusedError extends Error {
  constructor(message: string) { super(message); this.name = "ScheduleRefusedError"; }
}

export interface WakeTaskPlan {
  platform: Platform;
  register: string;
  disable: string;
  remove: string;
  /** Reads the task back (`launchctl print`, `systemctl --user list-timers`, `schtasks /Query`). */
  query: string;
  unitPath?: string;
  unitText?: string;
  note: string;
}

interface Slot { minute: number; hour: number }
interface Days { months: number[] | null; dom: number[] | null; dow: number[] | null }

/** The cron's fires shifted LEAD_MIN earlier, as explicit hour:minute slots plus the day fields. */
function wakeSlots(f: CronFields): { slots: Slot[]; days: Days } {
  const sorted = (s: Set<number>) => [...s].sort((a, b) => a - b);
  const days: Days = {
    months: f.month.size === 12 ? null : sorted(f.month),
    dom: f.domAny ? null : sorted(f.dom),
    dow: f.dowAny ? null : sorted(f.dow),
  };
  const out = new Map<string, Slot>();
  for (const h of f.hour) for (const m of f.minute) {
    let minute = m - LEAD_MIN, hour = h;
    if (minute < 0) { minute += 60; hour -= 1; }
    if (hour < 0) {
      // The wake falls on the previous day: exact only when every day matches.
      if (days.months || days.dom || days.dow) throw new ScheduleRefusedError("the wake would fall on the previous day of a day-restricted schedule; LUCID must stay open for this job");
      hour = 23;
    }
    out.set(`${hour}:${minute}`, { hour, minute });
    if (out.size > MAX_TRIGGERS) throw new ScheduleRefusedError(`the schedule fires more than ${MAX_TRIGGERS} times a day; the OS task cannot express it exactly, so LUCID must stay open for this job`);
  }
  return { slots: [...out.values()].sort((a, b) => a.hour - b.hour || a.minute - b.minute), days };
}

const pad = (n: number) => String(n).padStart(2, "0");
const xml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const sd = (s: string) => (/[\s"'\\]/.test(s) ? `"${s.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"` : s);
const DOW_NAMES = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MON_NAMES = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
const ID_OK = /^[A-Za-z0-9_-]{1,64}$/;

function wakeArgv(job: ScheduledJob, exe: string, exeArgs: string[], trigger: string): string[] {
  if (!job.wakeNonce) throw new ScheduleRefusedError("the job has no wake nonce: arm it first");
  if (!ID_OK.test(job.id)) throw new ScheduleRefusedError(`job id ${JSON.stringify(job.id)} is not safe in a task name`);
  if (!exe.trim()) throw new ScheduleRefusedError("no lucid launcher path");
  return [exe, ...exeArgs, "job", "wake", job.id, "--trigger", trigger, "--nonce", job.wakeNonce];
}

function darwinPlan(job: ScheduledJob, argv: string[]): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  const label = `com.techlead187.lucid.job.${job.id}`;
  const dayDicts: Record<string, number>[] = [];
  const months = days.months ?? [null];
  for (const mo of months) {
    const base: Record<string, number> = mo === null ? {} : { Month: mo };
    if (!days.dom && !days.dow) dayDicts.push(base);
    for (const d of days.dom ?? []) dayDicts.push({ ...base, Day: d });
    for (const w of days.dow ?? []) dayDicts.push({ ...base, Weekday: w });
  }
  const entries: string[] = [];
  for (const s of slots) for (const d of dayDicts) {
    const keys = { ...d, Hour: s.hour, Minute: s.minute };
    entries.push(`    <dict>\n${Object.entries(keys).map(([k, v]) => `      <key>${k}</key>\n      <integer>${v}</integer>`).join("\n")}\n    </dict>`);
  }
  const unitText =
    `<?xml version="1.0" encoding="UTF-8"?>\n` +
    `<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n` +
    `<plist version="1.0">\n<dict>\n` +
    `  <key>Label</key>\n  <string>${label}</string>\n` +
    `  <key>ProgramArguments</key>\n  <array>\n${argv.map((a) => `    <string>${xml(a)}</string>`).join("\n")}\n  </array>\n` +
    `  <key>StartCalendarInterval</key>\n  <array>\n${entries.join("\n")}\n  </array>\n` +
    `  <key>RunAtLoad</key>\n  <false/>\n` +
    `  <key>ProcessType</key>\n  <string>Background</string>\n` +
    `</dict>\n</plist>\n`;
  const path = `"$HOME/Library/LaunchAgents/${label}.plist"`;
  return {
    platform: "darwin",
    register: `launchctl bootout gui/$(id -u)/${label} 2>/dev/null; launchctl enable gui/$(id -u)/${label}; launchctl bootstrap gui/$(id -u) ${path}`,
    disable: `launchctl bootout gui/$(id -u)/${label}; launchctl disable gui/$(id -u)/${label}`,
    remove: `launchctl bootout gui/$(id -u)/${label}; rm -f ${path}`,
    query: `launchctl print gui/$(id -u)/${label}`,
    unitPath: `~/Library/LaunchAgents/${label}.plist`,
    unitText,
    note: "A per-user LaunchAgent (no root). launchd runs a calendar job missed while the Mac slept when it wakes; it does not wake the Mac by itself (use `pmset repeat` for that). A logged-off user has no gui domain, so nothing runs.",
  };
}

function linuxPlan(job: ScheduledJob, argv: string[]): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  const unit = `lucid-job-${job.id}`;
  const dir = "~/.config/systemd/user";
  const mo = days.months ? days.months.map(pad).join(",") : "*";
  const lines: string[] = [];
  const cronLines: string[] = [];
  const cmd = argv.map((a) => (/^[A-Za-z0-9._\-/=:+@,]+$/.test(a) ? a : `'${a.replace(/'/g, `'\\''`)}'`)).join(" ");
  for (const s of slots) {
    const hm = `${pad(s.hour)}:${pad(s.minute)}:00`;
    if (!days.dom && !days.dow) lines.push(`OnCalendar=*-${mo}-* ${hm}`);
    if (days.dom) lines.push(`OnCalendar=*-${mo}-${days.dom.map(pad).join(",")} ${hm}`);
    if (days.dow) lines.push(`OnCalendar=${days.dow.map((d) => DOW_NAMES[d]).join(",")} *-${mo}-* ${hm}`);
    // crontab keeps the Vixie OR rule itself, so one line per slot is exact.
    cronLines.push(`${s.minute} ${s.hour} ${days.dom ? days.dom.join(",") : "*"} ${days.months ? days.months.join(",") : "*"} ${days.dow ? days.dow.join(",") : "*"} ${cmd}`);
  }
  const unitText =
    `# ---- ${dir}/${unit}.service ----\n[Unit]\nDescription=LUCID scheduled job wake (${job.id})\n\n[Service]\nType=oneshot\nExecStart=${argv.map(sd).join(" ")}\n\n` +
    `# ---- ${dir}/${unit}.timer ----\n[Unit]\nDescription=LUCID scheduled job wake timer (${job.id})\n\n[Timer]\n${lines.join("\n")}\nPersistent=true\nWakeSystem=true\nUnit=${unit}.service\n\n[Install]\nWantedBy=timers.target\n`;
  return {
    platform: "linux",
    register: `systemctl --user daemon-reload && systemctl --user enable --now ${unit}.timer`,
    disable: `systemctl --user disable --now ${unit}.timer`,
    remove: `systemctl --user disable --now ${unit}.timer; rm -f ${dir}/${unit}.service ${dir}/${unit}.timer; systemctl --user daemon-reload`,
    query: `systemctl --user list-timers ${unit}.timer`,
    unitPath: `${dir}/${unit}.timer`,
    unitText,
    note: `Write both files (split on the "# ---- <path> ----" banners), then register. A user timer runs only while the user's systemd instance runs (loginctl enable-linger for logged-off runs). crontab fallback for a host without systemd --user:\n${cronLines.join("\n")}`,
  };
}

function winPlan(job: ScheduledJob, argv: string[], loggedOff: boolean): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  if (slots.length !== 1) throw new ScheduleRefusedError("Task Scheduler's command line registers one time of day per task; this schedule has several, so LUCID must stay open for it");
  const s = slots[0]!;
  let sc: string;
  if (!days.dom && !days.dow && !days.months) sc = "/SC DAILY";
  else if (days.dow && !days.dom && !days.months) sc = `/SC WEEKLY /D ${days.dow.map((d) => DOW_NAMES[d]!.toUpperCase()).join(",")}`;
  else if (days.dom && !days.dow) sc = `/SC MONTHLY /D ${days.dom.join(",")}${days.months ? ` /M ${days.months.map((m) => MON_NAMES[m - 1]).join(",")}` : ""}`;
  else throw new ScheduleRefusedError("Task Scheduler's command line cannot express this combination of days; LUCID must stay open for this job");
  for (const a of argv) if (a.includes('"')) throw new ScheduleRefusedError(`a task argument cannot contain a double quote: ${JSON.stringify(a)}`);
  const tr = `"${argv.map((a, i) => (i === 0 || /\s/.test(a) ? `\\"${a}\\"` : a)).join(" ")}"`;
  const tn = `"LUCID Job ${job.id}"`;
  // /IT: run only when the user is logged on (default). The opt-in stores the user's password with Task Scheduler.
  const who = loggedOff ? `/RU "%USERDOMAIN%\\%USERNAME%" /RP` : "/IT";
  const wake = `powershell -NoProfile -Command "Set-ScheduledTask -TaskName 'LUCID Job ${job.id}' -Settings (New-ScheduledTaskSettingsSet -WakeToRun -StartWhenAvailable)"`;
  return {
    platform: "win32",
    register: `schtasks /Create /F /RL LIMITED ${who} /TN ${tn} /TR ${tr} ${sc} /ST ${pad(s.hour)}:${pad(s.minute)} && ${wake}`,
    disable: `schtasks /Change /TN ${tn} /DISABLE`,
    remove: `schtasks /Delete /TN ${tn} /F`,
    query: `schtasks /Query /TN ${tn} /V /FO LIST`,
    note: loggedOff
      ? "Runs whether the user is logged on or not: Task Scheduler stores the user's password to do that (schtasks prompts for it)."
      : "Runs only when the user is logged on (a locked screen is fine); WakeToRun wakes the machine from sleep.",
  };
}

/** PURE: the OS task for one armed job. Throws ScheduleRefusedError when it cannot be expressed exactly. */
export function wakeTaskPlan(o: { platform: Platform; job: ScheduledJob; exe: string; exeArgs?: string[]; loggedOff?: boolean }): WakeTaskPlan {
  const argv = wakeArgv(o.job, o.exe, o.exeArgs ?? [], "os");
  if (!parseCron(o.job.cron)) throw new ScheduleRefusedError(`"${o.job.cron}" is not a schedule`);
  if (o.platform === "darwin") return darwinPlan(o.job, argv);
  if (o.platform === "linux") return linuxPlan(o.job, argv);
  if (o.platform === "win32") return winPlan(o.job, argv, o.loggedOff === true);
  throw new ScheduleRefusedError(`no OS scheduler mapping for ${String(o.platform)}`);
}

// ── cloud templates (ADR-0483 item 4): run on the machine through the provider's own agent ──────────

/** PURE: the template for one provider; every one runs the same `lucid job wake` command. LUCID holds no
 *  cloud credentials: the provider's agent on the machine (Hybrid Runbook Worker, SSM Agent, OS Config)
 *  runs the command as the signed-in user. */
export function cloudWakeTemplate(provider: CloudProvider, o: { jobId: string; nonce: string; exe?: string }): string {
  const exe = o.exe ?? "lucid";
  const cmd = `job wake ${o.jobId} --trigger ${provider} --nonce ${o.nonce}`;
  if (provider === "azure") {
    return `# Azure Automation runbook (PowerShell) for a Hybrid Runbook Worker on the machine running LUCID.\n` +
      `# Run it as the LUCID user (worker run-as). Link it to an Automation schedule two minutes before the job's time.\n` +
      `& "${exe}" ${cmd}\nif ($LASTEXITCODE -ne 0) { throw "lucid job wake exited $LASTEXITCODE" }\n`;
  }
  if (provider === "aws") {
    return JSON.stringify({
      schemaVersion: "2.2",
      description: `LUCID: wake scheduled job ${o.jobId}. Associate with a State Manager cron two minutes before the job's time.`,
      mainSteps: [{ action: "aws:runShellScript", name: "lucidJobWake", inputs: { runCommand: [`sudo -u "$LUCID_USER" ${exe} ${cmd}`] } }],
    }, null, 2) + "\n";
  }
  return `#!/bin/sh\n# Google Cloud: deliver with an OS Config guest policy or a Pub/Sub pull subscriber on the VM, triggered by\n` +
    `# a Cloud Scheduler job two minutes before the job's time. Runs as the LUCID user.\n` +
    `exec sudo -u "$LUCID_USER" ${exe} ${cmd}\n`;
}

// ── applying a plan (the one side-effecting part) ─────────────────────────────────────────────────

export type WakeTaskAction = "register" | "disable" | "remove";

const expandHome = (p: string) => (p.startsWith("~/") ? join(homedir(), p.slice(2)) : p);

/** Write the unit file(s) and run the plan's command for `action`. Never throws: the result says what happened.
 *  `LUCID_JOB_OS_TASKS=0` turns it into a no-op that reports "not registered" (QA engines, CI). */
export function applyWakeTask(plan: WakeTaskPlan, action: WakeTaskAction, env: Readonly<Record<string, string | undefined>> = process.env): { ok: boolean; output: string } {
  if (env.LUCID_JOB_OS_TASKS === "0") return { ok: false, output: "OS tasks are off (LUCID_JOB_OS_TASKS=0)" };
  try {
    if (action === "register" && plan.unitPath && plan.unitText) {
      if (plan.platform === "linux") {
        for (const chunk of plan.unitText.split(/^# ---- (.+) ----\n/m).slice(1).reduce<[string, string][]>((a, v, i, arr) => (i % 2 === 0 ? [...a, [v, arr[i + 1] ?? ""]] : a), [])) {
          const path = expandHome(chunk[0]);
          mkdirSync(dirname(path), { recursive: true });
          writeFileSync(path, chunk[1], { mode: 0o600 });
        }
      } else {
        const path = expandHome(plan.unitPath);
        mkdirSync(dirname(path), { recursive: true });
        writeFileSync(path, plan.unitText, { mode: 0o600 });
        chmodSync(path, 0o600); // the plist carries the wake nonce
      }
    }
    const cmd = plan[action];
    const r = plan.platform === "win32"
      ? spawnSync("cmd.exe", ["/d", "/s", "/c", cmd], { encoding: "utf8", timeout: 30_000, windowsVerbatimArguments: true })
      : spawnSync("/bin/sh", ["-c", cmd], { encoding: "utf8", timeout: 30_000 });
    if (action === "remove" && plan.unitPath && plan.platform !== "linux") rmSync(expandHome(plan.unitPath), { force: true });
    const output = `${r.stdout ?? ""}${r.stderr ?? ""}`.trim().slice(0, 400);
    return { ok: r.status === 0, output: output || (r.error ? r.error.message : "") };
  } catch (e) {
    return { ok: false, output: e instanceof Error ? e.message : String(e) };
  }
}
