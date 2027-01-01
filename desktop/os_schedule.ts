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
//
// Disable and remove are built from the job id ALONE (wakeTaskRemovalPlan): a job whose schedule or launcher can no
// longer be planned must still be able to lose its task. The escaping helpers and the one ScheduleRefusedError
// (reason + message) are shared with the maintainer spike, harness/maintainer/os_schedule.ts.

import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { ScheduleRefusedError, sd as sdQuote, sh, xml, type Platform } from "../harness/maintainer/os_schedule.ts";
import { parseCron, type CronFields } from "./cron.ts";
import type { ScheduledJob } from "./scheduled_jobs.ts";

export { ScheduleRefusedError, type Platform };
export type CloudProvider = "azure" | "aws" | "gcp";

export const MAX_TRIGGERS = 48; // Task Scheduler's own per-task trigger limit, applied everywhere
/** WAKE_LEAD_MS in minutes. job_wake.ts imports this module, so the constant is mirrored; a test ties the two. */
export const LEAD_MIN = 2;
/** Every OS command runs inside an engine request handler: bounded like the engine's other sync probes. */
export const OS_COMMAND_TIMEOUT_MS = 6000;

/** What a job's task needs to be disabled, removed or read back: built from the job id alone. */
export interface WakeTaskControl {
  platform: Platform;
  /** Shell commands (darwin, linux), or the display form of `argv` (win32). */
  disable: string;
  remove: string;
  /** Reads the task back (`launchctl print`, `systemctl --user list-timers`, `schtasks /Query`). */
  query: string;
  /** win32: the exact argv per action, run without a shell. `register` names the task XML as TASK_XML. */
  argv?: Partial<Record<WakeTaskAction | "query", string[]>>;
  /** Every file the task owns (`~/`-relative), deleted on remove and on a failed register. */
  files: string[];
}

export interface WakeTaskPlan extends WakeTaskControl {
  register: string;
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
      if (days.months || days.dom || days.dow) throw new ScheduleRefusedError("cadence-inexpressible", "the wake would fall on the previous day of a day-restricted schedule; LUCID must stay open for this job");
      hour = 23;
    }
    out.set(`${hour}:${minute}`, { hour, minute });
    if (out.size > MAX_TRIGGERS) throw new ScheduleRefusedError("cadence-inexpressible", `the schedule fires more than ${MAX_TRIGGERS} times a day; the OS task cannot express it exactly, so LUCID must stay open for this job`);
  }
  return { slots: [...out.values()].sort((a, b) => a.hour - b.hour || a.minute - b.minute), days };
}

const pad = (n: number) => String(n).padStart(2, "0");
// systemd: `%` starts a specifier and `$` a variable in ExecStart, so both are doubled before quoting.
const sd = (raw: string) => sdQuote(raw.replace(/%/g, "%%").replace(/\$/g, "$$$$"));
const DOW_NAMES = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const JOB_ID_OK = /^[A-Za-z0-9_-]{1,64}$/;

function checkJobId(id: string): string {
  if (!JOB_ID_OK.test(id)) throw new ScheduleRefusedError("id-invalid", `job id ${JSON.stringify(id)} is not safe in a task name`);
  return id;
}

function wakeArgv(job: ScheduledJob, exe: string, exeArgs: string[], trigger: string): string[] {
  if (!job.wakeNonce) throw new ScheduleRefusedError("not-armed", "the job has no wake nonce: arm it first");
  checkJobId(job.id);
  if (!exe.trim()) throw new ScheduleRefusedError("exe-missing", "no lucid launcher path");
  const argv = [exe, ...exeArgs, "job", "wake", job.id, "--trigger", trigger];
  // A newline ends a systemd directive or a crontab entry; no control character is legitimate in any argument.
  const bad = argv.find((a) => /[\x00-\x1f]/.test(a));
  if (bad !== undefined) throw new ScheduleRefusedError("arg-unquotable", `the wake command argument ${JSON.stringify(bad)} contains a control character`);
  return argv;
}

// ── disable / remove / query: from the job id alone ─────────────────────────────────────────────

const launchdLabel = (id: string) => `com.techlead187.lucid.job.${id}`;
const systemdUnit = (id: string) => `lucid-job-${id}`;
const SYSTEMD_DIR = "~/.config/systemd/user";
/** The Windows task name. The NSIS uninstaller deletes every `LUCID Job *` task (desktop/build/installer.nsh). */
export const winTaskName = (id: string) => `LUCID Job ${id}`;
const sysRoot = (root: string | undefined) => root || "C:\\Windows";
/** System32 tools by absolute path, so PATH cannot substitute them (as desktop/acp.ts does). */
export const schtasksExe = (root?: string) => `${sysRoot(root)}\\System32\\schtasks.exe`;
export const conhostExe = (root?: string) => `${sysRoot(root)}\\System32\\conhost.exe`;
const show = (a: string[]) => a.map((x) => (/\s/.test(x) ? `"${x}"` : x)).join(" ");

/** PURE: disable, remove and read back the task of job `id`. Needs no schedule and no launcher, so a job whose
 *  cron or launcher can no longer be planned (or that is being deleted) still loses its task. */
export function wakeTaskRemovalPlan(o: { platform: Platform; jobId: string; systemRoot?: string }): WakeTaskControl {
  const id = checkJobId(o.jobId);
  if (o.platform === "darwin") {
    const label = launchdLabel(id);
    const path = `"$HOME/Library/LaunchAgents/${label}.plist"`;
    return {
      platform: "darwin",
      disable: `launchctl bootout gui/$(id -u)/${label}; launchctl disable gui/$(id -u)/${label}`,
      remove: `launchctl bootout gui/$(id -u)/${label}; rm -f ${path}`,
      query: `launchctl print gui/$(id -u)/${label}`,
      files: [`~/Library/LaunchAgents/${label}.plist`],
    };
  }
  if (o.platform === "linux") {
    const unit = systemdUnit(id);
    return {
      platform: "linux",
      disable: `systemctl --user disable --now ${unit}.timer`,
      remove: `systemctl --user disable --now ${unit}.timer; rm -f ${SYSTEMD_DIR}/${unit}.service ${SYSTEMD_DIR}/${unit}.timer; systemctl --user daemon-reload`,
      query: `systemctl --user list-timers ${unit}.timer`,
      files: [`${SYSTEMD_DIR}/${unit}.service`, `${SYSTEMD_DIR}/${unit}.timer`],
    };
  }
  if (o.platform === "win32") {
    const exe = schtasksExe(o.systemRoot), tn = winTaskName(id);
    const argv = {
      disable: [exe, "/Change", "/TN", tn, "/DISABLE"],
      remove: [exe, "/Delete", "/TN", tn, "/F"],
      query: [exe, "/Query", "/TN", tn, "/V", "/FO", "LIST"],
    };
    return { platform: "win32", disable: show(argv.disable), remove: show(argv.remove), query: show(argv.query), argv, files: [] };
  }
  throw new ScheduleRefusedError("platform-unsupported", `no OS scheduler mapping for ${String(o.platform)}`);
}

// ── register: the full plan for one armed job ───────────────────────────────────────────────────

function darwinPlan(job: ScheduledJob, argv: string[]): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  const label = launchdLabel(job.id);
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
  // AbandonProcessGroup: a headless engine the wake started outlives `lucid job wake` when a window attached to
  // it; without it launchd kills the job's whole process group when the CLI exits.
  const unitText =
    `<?xml version="1.0" encoding="UTF-8"?>\n` +
    `<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n` +
    `<plist version="1.0">\n<dict>\n` +
    `  <key>Label</key>\n  <string>${label}</string>\n` +
    `  <key>ProgramArguments</key>\n  <array>\n${argv.map((a) => `    <string>${xml(a)}</string>`).join("\n")}\n  </array>\n` +
    `  <key>StartCalendarInterval</key>\n  <array>\n${entries.join("\n")}\n  </array>\n` +
    `  <key>RunAtLoad</key>\n  <false/>\n` +
    `  <key>AbandonProcessGroup</key>\n  <true/>\n` +
    `  <key>ProcessType</key>\n  <string>Background</string>\n` +
    `</dict>\n</plist>\n`;
  const path = `"$HOME/Library/LaunchAgents/${label}.plist"`;
  const boot = `launchctl bootstrap gui/$(id -u) ${path}`;
  return {
    ...wakeTaskRemovalPlan({ platform: "darwin", jobId: job.id }),
    // bootout is asynchronous: a bootstrap straight after it can fail (error 5) on a re-register, so retry once.
    register: `launchctl bootout gui/$(id -u)/${label} 2>/dev/null; launchctl enable gui/$(id -u)/${label}; ${boot} || { sleep 1; ${boot}; }`,
    unitPath: `~/Library/LaunchAgents/${label}.plist`,
    unitText,
    note: "A per-user LaunchAgent (no root). launchd runs a calendar job missed while the Mac slept when it wakes; it does not wake the Mac by itself (use `pmset repeat` for that). A logged-off user has no gui domain, so nothing runs.",
  };
}

function linuxPlan(job: ScheduledJob, argv: string[]): WakeTaskPlan {
  // systemd takes the program path as it reads (`$$` stays two) and rejects a quote or backslash in it.
  const program = argv[0] ?? "";
  if (/[$"'\\]/.test(program)) throw new ScheduleRefusedError("arg-unquotable", `systemd cannot run a program whose path holds $, a quote or a backslash: ${JSON.stringify(program)}`);
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  const unit = systemdUnit(job.id);
  const dir = SYSTEMD_DIR;
  const mo = days.months ? days.months.map(pad).join(",") : "*";
  const lines: string[] = [];
  const cronLines: string[] = [];
  // crontab turns % into a newline and backslash escaping of it is ambiguous, so a command holding % or a
  // backslash gets no cron line at all (fail closed), never a guessed escape.
  const cronSafe = !argv.some((a) => /[%\\]/.test(a));
  const cmd = argv.map(sh).join(" ");
  for (const s of slots) {
    const hm = `${pad(s.hour)}:${pad(s.minute)}:00`;
    if (!days.dom && !days.dow) lines.push(`OnCalendar=*-${mo}-* ${hm}`);
    if (days.dom) lines.push(`OnCalendar=*-${mo}-${days.dom.map(pad).join(",")} ${hm}`);
    if (days.dow) lines.push(`OnCalendar=${days.dow.map((d) => DOW_NAMES[d]).join(",")} *-${mo}-* ${hm}`);
    // crontab keeps the Vixie OR rule itself, so one line per slot is exact.
    cronLines.push(`${s.minute} ${s.hour} ${days.dom ? days.dom.join(",") : "*"} ${days.months ? days.months.join(",") : "*"} ${days.dow ? days.dow.join(",") : "*"} ${cmd}`);
  }
  // No WakeSystem=: it needs privileges a `systemctl --user` timer does not have (systemd.timer(5)), and a timer
  // that fails to start would fail every arm. KillMode=process: the oneshot service's cgroup is not killed when
  // `lucid job wake` exits, so an engine a window attached to keeps running.
  const unitText =
    `# ---- ${dir}/${unit}.service ----\n[Unit]\nDescription=LUCID scheduled job wake (${job.id})\n\n[Service]\nType=oneshot\nKillMode=process\nExecStart=${argv.map(sd).join(" ")}\n\n` +
    `# ---- ${dir}/${unit}.timer ----\n[Unit]\nDescription=LUCID scheduled job wake timer (${job.id})\n\n[Timer]\n${lines.join("\n")}\nPersistent=true\nUnit=${unit}.service\n\n[Install]\nWantedBy=timers.target\n`;
  return {
    ...wakeTaskRemovalPlan({ platform: "linux", jobId: job.id }),
    register: `systemctl --user daemon-reload && systemctl --user enable --now ${unit}.timer`,
    unitPath: `${dir}/${unit}.timer`,
    unitText,
    note: `Write both files (split on the "# ---- <path> ----" banners), then register. A user timer runs only while the user's systemd instance runs (loginctl enable-linger for logged-off runs); it does not wake a sleeping machine. LUCID does not apply a crontab; for a host without systemd --user, these lines are the exact equivalent:\n${cronSafe ? cronLines.join("\n") : "(none: the command path holds % or a backslash, which crontab cannot carry unambiguously)"}`,
  };
}

const WIN_DOW = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const WIN_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/** The first time at or after `now` (local) with this hour:minute, as a Task Scheduler StartBoundary. A boundary in
 *  the past would count as a missed start under StartWhenAvailable and fire once right after registration. */
function startBoundary(now: number, s: Slot): string {
  const d = new Date(now);
  d.setSeconds(0, 0);
  const at = new Date(d);
  at.setHours(s.hour, s.minute, 0, 0);
  if (at.getTime() < now) at.setDate(at.getDate() + 1);
  return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}:00`;
}

function winPlan(job: ScheduledJob, argv: string[], now: number, systemRoot?: string): WakeTaskPlan {
  const { slots, days } = wakeSlots(parseCron(job.cron)!);
  // Task Scheduler expands %VAR% in Command and Arguments, and CreateProcess cannot quote a `"` or an argument
  // ending in a backslash; refuse those instead of encoding them. Everything else (& | ^ < > spaces) is literal
  // here: no shell parses the task, and the XML escapes it.
  for (const a of argv) if (/["%]|\\$/.test(a)) throw new ScheduleRefusedError("arg-unquotable", `Task Scheduler cannot carry this argument exactly: ${JSON.stringify(a)}; LUCID must stay open for this job`);
  if (days.dow && days.months) throw new ScheduleRefusedError("cadence-inexpressible", "Task Scheduler cannot express weekdays limited to some months; LUCID must stay open for this job");
  const months = (days.months ?? Array.from({ length: 12 }, (_, i) => i + 1)).map((m) => `<${WIN_MONTHS[m - 1]}/>`).join("");
  // Cron's day-of-month OR weekday rule: one trigger for each, so either one fires the task.
  const rules: string[] = [];
  if (days.dow) rules.push(`<ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>${days.dow.map((d) => `<${WIN_DOW[d]}/>`).join("")}</DaysOfWeek></ScheduleByWeek>`);
  if (days.dom || days.months) {
    const dom = days.dom ?? Array.from({ length: 31 }, (_, i) => i + 1);
    rules.push(`<ScheduleByMonth><DaysOfMonth>${dom.map((d) => `<Day>${d}</Day>`).join("")}</DaysOfMonth><Months>${months}</Months></ScheduleByMonth>`);
  }
  if (!rules.length) rules.push("<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>");
  if (slots.length * rules.length > MAX_TRIGGERS) throw new ScheduleRefusedError("cadence-inexpressible", `the schedule needs more than ${MAX_TRIGGERS} Task Scheduler triggers; LUCID must stay open for this job`);
  const triggers = slots.flatMap((s) => rules.map((r) => `    <CalendarTrigger><StartBoundary>${startBoundary(now, s)}</StartBoundary><Enabled>true</Enabled>${r}</CalendarTrigger>`));
  // `lucid.exe` is a console program: under InteractiveToken it would open a console window for the whole run.
  // conhost.exe --headless (Windows 10 1809+) hosts it with no window, and it is a System32 binary named by
  // absolute path. Its own argument line is `--headless <exe> <args>`, with the exe always quoted.
  const args = ["--headless", `"${argv[0]!}"`, ...argv.slice(1).map((a) => (/\s/.test(a) ? `"${a}"` : a))].join(" ");
  // InteractiveToken: runs only while the user is logged on (a locked screen is fine). No stored password.
  const unitText =
    `<?xml version="1.0" encoding="UTF-16"?>\n` +
    `<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">\n` +
    `  <RegistrationInfo><Description>LUCID scheduled job wake (${job.id})</Description></RegistrationInfo>\n` +
    `  <Triggers>\n${triggers.join("\n")}\n  </Triggers>\n` +
    `  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\n` +
    `  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><Enabled>true</Enabled><WakeToRun>true</WakeToRun></Settings>\n` +
    `  <Actions Context="Author"><Exec><Command>${xml(conhostExe(systemRoot))}</Command><Arguments>${xml(args)}</Arguments></Exec></Actions>\n` +
    `</Task>\n`;
  const control = wakeTaskRemovalPlan({ platform: "win32", jobId: job.id, systemRoot });
  const register = [schtasksExe(systemRoot), "/Create", "/F", "/TN", winTaskName(job.id), "/XML", TASK_XML];
  return {
    ...control,
    register: show(register),
    argv: { ...control.argv, register },
    unitText,
    note: "Runs only when the user is logged on (a locked screen is fine), with no console window; WakeToRun wakes the machine from sleep.",
  };
}

/** PURE: the OS task for one armed job. Throws ScheduleRefusedError when it cannot be expressed exactly.
 *  `now` is the registration time (the Windows StartBoundary); `systemRoot` locates System32 on Windows. */
export function wakeTaskPlan(o: { platform: Platform; job: ScheduledJob; exe: string; exeArgs?: string[]; now?: number; systemRoot?: string }): WakeTaskPlan {
  const argv = wakeArgv(o.job, o.exe, o.exeArgs ?? [], "os");
  if (!parseCron(o.job.cron)) throw new ScheduleRefusedError("cadence-malformed", `"${o.job.cron}" is not a schedule`);
  if (o.platform === "darwin") return darwinPlan(o.job, argv);
  if (o.platform === "linux") return linuxPlan(o.job, argv);
  if (o.platform === "win32") return winPlan(o.job, argv, o.now ?? Date.now(), o.systemRoot ?? process.env.SystemRoot);
  throw new ScheduleRefusedError("platform-unsupported", `no OS scheduler mapping for ${String(o.platform)}`);
}

// ── cloud templates (ADR-0483 item 4): run on the machine through the provider's own agent ──────────

/** PURE: the template for one provider; every one runs the same `lucid job wake` command. LUCID holds no
 *  cloud credentials: the provider's agent on the machine (Hybrid Runbook Worker, SSM Agent, OS Config)
 *  runs the command as the signed-in user. No secret is embedded: the command reads the job's wake nonce from
 *  the user's own 0600 job store on that machine, so no credential sits at the provider and a re-arm does not
 *  break the template. */
export function cloudWakeTemplate(provider: CloudProvider, o: { jobId: string; exe?: string }): string {
  const exe = o.exe ?? "lucid";
  const cmd = `job wake ${checkJobId(o.jobId)} --trigger ${provider}`; // the id lands in a shell or PowerShell line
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

export interface ApplyDeps {
  /** Runs one command without a shell; the real one is spawnSync (6 s cap, no console window). */
  run?: (cmd: string, args: string[], opts: { windowsHide?: boolean; timeout?: number; encoding?: "utf8" }) => { status: number | null; stdout?: string; stderr?: string; error?: Error };
  home?: string;
}

const RUN_OPTS = { encoding: "utf8" as const, timeout: OS_COMMAND_TIMEOUT_MS, windowsHide: true };

/** Write the unit file(s) and run the command for `action`: a full plan for `register`, the id-only removal plan
 *  for `disable` and `remove`. Never throws: the result says what happened. A failed register is rolled back (the
 *  task removed, every file it wrote deleted), so nothing can activate at the next login while the job says
 *  unregistered. `LUCID_JOB_OS_TASKS=0` turns it into a no-op that reports "not registered" (QA engines, CI). */
export function applyWakeTask(plan: WakeTaskControl | WakeTaskPlan, action: WakeTaskAction, env: Readonly<Record<string, string | undefined>> = process.env, deps: ApplyDeps = {}): { ok: boolean; output: string } {
  if (env.LUCID_JOB_OS_TASKS === "0") return { ok: false, output: "OS tasks are off (LUCID_JOB_OS_TASKS=0)" };
  const runner = deps.run ?? ((cmd, args, opts) => spawnSync(cmd, args, opts));
  const run = (argv: string[]) => {
    const r = runner(argv[0]!, argv.slice(1), RUN_OPTS);
    const output = `${r.stdout ?? ""}${r.stderr ?? ""}`.trim();
    return { ok: r.status === 0, output: (output || (r.error ? r.error.message : "")).slice(0, 400) };
  };
  const home = deps.home ?? homedir();
  const expandHome = (p: string) => (p.startsWith("~/") ? join(home, p.slice(2)) : p);
  const command = (a: WakeTaskAction) => (plan.argv?.[a] ?? ["/bin/sh", "-c", (plan as WakeTaskPlan)[a]]);
  if (action !== "register") {
    try {
      const r = run(command(action));
      if (action === "remove") for (const f of plan.files) rmSync(expandHome(f), { force: true });
      return r;
    } catch (e) {
      return { ok: false, output: e instanceof Error ? e.message : String(e) };
    }
  }
  if (!("register" in plan)) return { ok: false, output: "no registration plan" };
  let tmp: string | null = null;
  const written: string[] = [];
  const write = (path: string, text: string) => {
    mkdirSync(dirname(path), { recursive: true });
    // Temp then rename: a symlink planted at `path` is replaced, never written through, and the swap is atomic.
    const tmpFile = `${path}.tmp-${process.pid}`;
    rmSync(tmpFile, { force: true });
    writeFileSync(tmpFile, text, { mode: 0o600, flag: "wx" });
    chmodSync(tmpFile, 0o600);
    renameSync(tmpFile, path);
    written.push(path);
  };
  let result: { ok: boolean; output: string };
  try {
    if (plan.unitPath && plan.unitText) {
      if (plan.platform === "linux") {
        for (const chunk of plan.unitText.split(/^# ---- (.+) ----\n/m).slice(1).reduce<[string, string][]>((a, v, i, arr) => (i % 2 === 0 ? [...a, [v, arr[i + 1] ?? ""]] : a), [])) write(expandHome(chunk[0]), chunk[1]);
      } else write(expandHome(plan.unitPath), plan.unitText);
    }
    // win32: schtasks straight from argv (no cmd.exe). The task XML goes through a private temp file, UTF-16LE
    // with a BOM as Task Scheduler exports it, deleted afterwards. Elsewhere: the plan's shell command.
    let argv = command("register");
    if (plan.argv && plan.unitText) {
      tmp = mkdtempSync(join(tmpdir(), "lucid-task-"));
      const file = join(tmp, "task.xml");
      writeFileSync(file, Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(plan.unitText, "utf16le")]), { mode: 0o600 });
      argv = argv.map((a) => (a === TASK_XML ? file : a));
    }
    result = run(argv);
  } catch (e) {
    result = { ok: false, output: e instanceof Error ? e.message : String(e) };
  } finally {
    if (tmp) rmSync(tmp, { recursive: true, force: true });
  }
  if (!result.ok) {
    // Roll back: a half-registered task (enable symlink, launchctl enable, a written plist) must not activate later.
    try { run(command("remove")); } catch { /* best effort; the files go below either way */ }
    for (const f of written) { try { rmSync(f, { force: true }); } catch { /* best effort */ } }
  }
  return result;
}
