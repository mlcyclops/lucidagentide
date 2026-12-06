// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/os_schedule.ts - P-WAKE.1 (ADR-0483 items 3-4): one OS task per armed scheduled job, and the cloud
// trigger templates. Promoted from the maintainer spike (harness/maintainer/os_schedule.ts keeps its own
// interval/daily plans). The plan builders are PURE and emit exact commands and unit text; applyWakeTask is
// the one place that writes the unit file and runs a command, and the engine calls it only when the user arms,
// disarms or deletes a job.
//
// Every registered command is `<lucid launcher> job wake <id> --trigger os`: never omp, never a prompt, never the
// wake nonce (argv is readable by every local user through `ps`; `lucid job wake` reads the nonce from the 0600
// job store, ADR-0483). The task fires WAKE_LEAD_MS before each fire. A cron that a platform cannot express
// EXACTLY as at most MAX_TRIGGERS explicit triggers is refused (ScheduleRefusedError), never approximated: the
// job stays armed in-app and the sheet says LUCID must stay open. Windows tasks are registered from a task XML
// file with schtasks run WITHOUT a shell, so no cmd.exe string ever carries a path.

import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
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
  /** Shell commands (darwin, linux), or the display form of `argv` (win32). */
  register: string;
  disable: string;
  remove: string;
  /** Reads the task back (`launchctl print`, `systemctl --user list-timers`, `schtasks /Query`). */
  query: string;
  /** win32: the exact argv per action, run without a shell. `register` names the task XML as TASK_XML. */
  argv?: Record<WakeTaskAction, string[]>;
  unitPath?: string;
  unitText?: string;
  note: string;
}

/** The placeholder in a win32 `register` argv that applyWakeTask replaces with the temp task XML path. */
export const TASK_XML = "{task.xml}";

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
// systemd: `%` starts a specifier and `$` a variable in ExecStart, so both are doubled before quoting.
const sd = (raw: string) => {
  const s = raw.replace(/%/g, "%%").replace(/\$/g, "$$$$");
  return /[\s"'\\]/.test(s) ? `"${s.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"` : s;
};
const DOW_NAMES = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const ID_OK = /^[A-Za-z0-9_-]{1,64}$/;

function wakeArgv(job: ScheduledJob, exe: string, exeArgs: string[], trigger: string): string[] {
  if (!job.wakeNonce) throw new ScheduleRefusedError("the job has no wake nonce: arm it first");
  if (!ID_OK.test(job.id)) throw new ScheduleRefusedError(`job id ${JSON.stringify(job.id)} is not safe in a task name`);
  if (!exe.trim()) throw new ScheduleRefusedError("no lucid launcher path");
  const argv = [exe, ...exeArgs, "job", "wake", job.id, "--trigger", trigger];
  // A newline ends a systemd directive or a crontab entry; no control character is legitimate in any argument.
  const bad = argv.find((a) => /[\x00-\x1f]/.test(a));
  if (bad !== undefined) throw new ScheduleRefusedError(`the wake command argument ${JSON.stringify(bad)} contains a control character`);
  return argv;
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
  // crontab turns an unescaped % into a newline.
  const cmd = argv.map((a) => (/^[A-Za-z0-9._\-/=:+@,]+$/.test(a) ? a : `'${a.replace(/'/g, `'\\''`)}'`)).join(" ").replace(/%/g, "\\%");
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

const WIN_DOW = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const WIN_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

function winPlan(job: ScheduledJob, argv: string[]): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  // Task Scheduler expands %VAR% in Command and Arguments, and CreateProcess cannot quote a `"` or an argument
  // ending in a backslash; refuse those instead of encoding them. Everything else (& | ^ < > spaces) is literal
  // here: no shell parses the task, and the XML escapes it.
  for (const a of argv) if (/["%]|\\$/.test(a)) throw new ScheduleRefusedError(`Task Scheduler cannot carry this argument exactly: ${JSON.stringify(a)}; LUCID must stay open for this job`);
  if (days.dow && days.months) throw new ScheduleRefusedError("Task Scheduler cannot express weekdays limited to some months; LUCID must stay open for this job");
  const months = (days.months ?? Array.from({ length: 12 }, (_, i) => i + 1)).map((m) => `<${WIN_MONTHS[m - 1]}/>`).join("");
  // Cron's day-of-month OR weekday rule: one trigger for each, so either one fires the task.
  const rules: string[] = [];
  if (days.dow) rules.push(`<ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>${days.dow.map((d) => `<${WIN_DOW[d]}/>`).join("")}</DaysOfWeek></ScheduleByWeek>`);
  if (days.dom || days.months) {
    const dom = days.dom ?? Array.from({ length: 31 }, (_, i) => i + 1);
    rules.push(`<ScheduleByMonth><DaysOfMonth>${dom.map((d) => `<Day>${d}</Day>`).join("")}</DaysOfMonth><Months>${months}</Months></ScheduleByMonth>`);
  }
  if (!rules.length) rules.push("<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>");
  if (slots.length * rules.length > MAX_TRIGGERS) throw new ScheduleRefusedError(`the schedule needs more than ${MAX_TRIGGERS} Task Scheduler triggers; LUCID must stay open for this job`);
  const triggers = slots.flatMap((s) => rules.map((r) => `    <CalendarTrigger><StartBoundary>2026-01-01T${pad(s.hour)}:${pad(s.minute)}:00</StartBoundary><Enabled>true</Enabled>${r}</CalendarTrigger>`));
  const args = argv.slice(1).map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" ");
  // InteractiveToken: runs only while the user is logged on (a locked screen is fine). No stored password.
  const unitText =
    `<?xml version="1.0" encoding="UTF-16"?>\n` +
    `<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">\n` +
    `  <RegistrationInfo><Description>LUCID scheduled job wake (${job.id})</Description></RegistrationInfo>\n` +
    `  <Triggers>\n${triggers.join("\n")}\n  </Triggers>\n` +
    `  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\n` +
    `  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><Enabled>true</Enabled><WakeToRun>true</WakeToRun></Settings>\n` +
    `  <Actions Context="Author"><Exec><Command>${xml(argv[0]!)}</Command><Arguments>${xml(args)}</Arguments></Exec></Actions>\n` +
    `</Task>\n`;
  const tn = `LUCID Job ${job.id}`;
  const run: Record<WakeTaskAction, string[]> = {
    register: ["schtasks", "/Create", "/F", "/TN", tn, "/XML", TASK_XML],
    disable: ["schtasks", "/Change", "/TN", tn, "/DISABLE"],
    remove: ["schtasks", "/Delete", "/TN", tn, "/F"],
  };
  const show = (a: string[]) => a.map((x) => (/\s/.test(x) ? `"${x}"` : x)).join(" ");
  return {
    platform: "win32",
    register: show(run.register),
    disable: show(run.disable),
    remove: show(run.remove),
    query: show(["schtasks", "/Query", "/TN", tn, "/V", "/FO", "LIST"]),
    argv: run,
    unitText,
    note: "Runs only when the user is logged on (a locked screen is fine); WakeToRun wakes the machine from sleep.",
  };
}

/** PURE: the OS task for one armed job. Throws ScheduleRefusedError when it cannot be expressed exactly. */
export function wakeTaskPlan(o: { platform: Platform; job: ScheduledJob; exe: string; exeArgs?: string[] }): WakeTaskPlan {
  const argv = wakeArgv(o.job, o.exe, o.exeArgs ?? [], "os");
  if (!parseCron(o.job.cron)) throw new ScheduleRefusedError(`"${o.job.cron}" is not a schedule`);
  if (o.platform === "darwin") return darwinPlan(o.job, argv);
  if (o.platform === "linux") return linuxPlan(o.job, argv);
  if (o.platform === "win32") return winPlan(o.job, argv);
  throw new ScheduleRefusedError(`no OS scheduler mapping for ${String(o.platform)}`);
}

// ── cloud templates (ADR-0483 item 4): run on the machine through the provider's own agent ──────────

/** PURE: the template for one provider; every one runs the same `lucid job wake` command. LUCID holds no
 *  cloud credentials: the provider's agent on the machine (Hybrid Runbook Worker, SSM Agent, OS Config)
 *  runs the command as the signed-in user. No secret is embedded: the command reads the job's wake nonce from
 *  the user's own 0600 job store on that machine, so no credential sits at the provider and a re-arm does not
 *  break the template. */
export function cloudWakeTemplate(provider: CloudProvider, o: { jobId: string; exe?: string }): string {
  const exe = o.exe ?? "lucid";
  const cmd = `job wake ${o.jobId} --trigger ${provider}`;
  if (provider === "azure") {
    return `# Azure Automation runbook (PowerShell) for a Hybrid Runbook Worker on the machine running LUCID.\n` +
      `# Run it as the LUCID user (worker run-as). Link it to an Automation schedule two minutes before the job's time.\n` +
      `& "${exe}" ${cmd}\nif ($LASTEXITCODE -ne 0) { throw "lucid job wake exited $LASTEXITCODE" }\n`;
  }
  if (provider === "aws") {
    return JSON.stringify({
      schemaVersion: "2.2",
      description: `LUCID: wake scheduled job ${o.jobId}. Associate with a State Manager cron two minutes before the job's time.`,
      mainSteps: [{ action: "aws:runShellScript", name: "lucidJobWake", inputs: { runCommand: [`sudo -H -u "$LUCID_USER" ${exe} ${cmd}`] } }],
    }, null, 2) + "\n";
  }
  return `#!/bin/sh\n# Google Cloud: deliver with an OS Config guest policy or a Pub/Sub pull subscriber on the VM, triggered by\n` +
    `# a Cloud Scheduler job two minutes before the job's time. Runs as the LUCID user.\n` +
    `exec sudo -H -u "$LUCID_USER" ${exe} ${cmd}\n`;
}

// ── applying a plan (the one side-effecting part) ─────────────────────────────────────────────────

export type WakeTaskAction = "register" | "disable" | "remove";

const expandHome = (p: string) => (p.startsWith("~/") ? join(homedir(), p.slice(2)) : p);

/** Write the unit file(s) and run the plan's command for `action`. Never throws: the result says what happened.
 *  `LUCID_JOB_OS_TASKS=0` turns it into a no-op that reports "not registered" (QA engines, CI). */
export function applyWakeTask(plan: WakeTaskPlan, action: WakeTaskAction, env: Readonly<Record<string, string | undefined>> = process.env): { ok: boolean; output: string } {
  if (env.LUCID_JOB_OS_TASKS === "0") return { ok: false, output: "OS tasks are off (LUCID_JOB_OS_TASKS=0)" };
  let tmp: string | null = null;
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
        chmodSync(path, 0o600);
      }
    }
    // win32: schtasks straight from argv (no cmd.exe). The task XML goes through a private temp file, UTF-16LE
    // with a BOM as Task Scheduler exports it, deleted afterwards. Elsewhere: the plan's shell command.
    let argv = plan.argv ? plan.argv[action] : ["/bin/sh", "-c", plan[action]];
    if (plan.argv && action === "register" && plan.unitText) {
      tmp = mkdtempSync(join(tmpdir(), "lucid-task-"));
      const file = join(tmp, "task.xml");
      writeFileSync(file, Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(plan.unitText, "utf16le")]), { mode: 0o600 });
      argv = argv.map((a) => (a === TASK_XML ? file : a));
    }
    const r = spawnSync(argv[0]!, argv.slice(1), { encoding: "utf8", timeout: 30_000 });
    if (action === "remove" && plan.unitPath && plan.platform !== "linux") rmSync(expandHome(plan.unitPath), { force: true });
    const output = `${r.stdout ?? ""}${r.stderr ?? ""}`.trim().slice(0, 400);
    return { ok: r.status === 0, output: output || (r.error ? r.error.message : "") };
  } catch (e) {
    return { ok: false, output: e instanceof Error ? e.message : String(e) };
  } finally {
    if (tmp) rmSync(tmp, { recursive: true, force: true });
  }
}
