// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/leftover_reaper.ts - P-RECOVER.1 (ADR-0385), P-RECOVER.5 (ADR-0848): stop what the previous run
// PROVABLY left behind, and report what it may have left but cannot be proven.
//
// When the run ledger (run_ledger.ts) says the previous run did not exit cleanly, the processes that run
// started may still be alive: its engine, the omp agent under it, whisper, headroom, the scanner. They hold
// the port, the DuckDB file, and the omp session, and the user's only remedy used to be Task Manager.
// P-PORTGUARD.3 (ADR-0382) offers to reap a port holder that LOOKS like a LUCID engine, after a dialog,
// because a name match proves nothing. This module stops processes WITHOUT asking only where the ledger
// proves ownership:
//
//   1. The previous engine is ours only if its recorded pid is alive AND that process's image path equals
//      the recorded exe (case-insensitive on win32) AND its creation time is within 5s of the recorded
//      start. A recycled pid fails the image or the start-time check, so it is never touched.
//   2. The engine's descendants are ours, walked by ParentProcessId with a creation-order check on every
//      edge (a child must be created no earlier than its parent). Windows never clears ParentProcessId,
//      so a process whose original parent died and whose pid was later recycled can "look like" a child
//      of our engine; the creation-order check rejects it.
//   3. When the recorded engine is not alive as ours (gone, or another program holds its pid), a parent
//      pid proves nothing: the pid may have been reused, even across a restart of the machine. Processes
//      that still name the recorded pid as parent are listed in `unproven` and left running; the caller
//      reports them. Excluded from that list: ones created before the recorded engine, and, when another
//      program holds the pid, ones created after that program started (they are its own).
//   4. A process with an unknown creation time is never stopped and never counts as the same process.
//      A descendant whose creation time lies after the listing (beyond the 5s tolerance) is not proven
//      either: it is listed in `unproven` with its subtree. Known limit: a clock set back AND a reused
//      pid can still make an older program look created after our engine; a Windows job object around
//      the engine would make membership come from the kernel instead.
//   5. Never the current main process or any of its descendants, never pids 0-4, and nothing else. Names
//      are never evidence: an unrelated `bun.exe` or `lucid-engine.exe` is left alone.
//
// Listing policy: a full listing counts only when it holds this process's own pid and every non-empty
// line (POSIX) or item (win32) was understood; anything else is an error and nothing is stopped.
//
// Kill policy: every selected pid is named explicitly. win32 runs ONE `taskkill /F /PID a /PID b ...`
// WITHOUT /T, because /T walks ParentProcessId with no creation-order check and could reach a process
// that merely inherited a recycled parent pid; the tree was already walked safely above. POSIX sends
// SIGTERM to each, waits, then SIGKILLs survivors. Liveness is re-checked by (pid, creation time), so a
// pid recycled during the wait never counts as "still ours".
//
// Pure classification + parsing; plus the two I/O helpers (enumerate, stop) that main.ts and the proof
// script share, so the code proven on a real machine is the code that ships. No Electron.

import { execFile } from "node:child_process";
import type { EngineRecord } from "./run_ledger.ts";
import { powershellExe, system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)

export interface ProcRow {
  pid: number;
  ppid: number;
  /** Image name ("lucid-engine.exe", "bun"). */
  name: string;
  /** Full image path when the OS reports it (win32 ExecutablePath). */
  exe: string | null;
  /** Full command line (POSIX `args`); null on win32. */
  command: string | null;
  /** Creation time, epoch ms. POSIX `lstart` has one-second resolution. */
  startedAt: number | null;
  /** P-LIVENESS.1: cumulative CPU time (kernel + user), ms. win32 only; absent when not reported. */
  cpuMs?: number;
  /** P-LIVENESS.1: cumulative disk/pipe I/O bytes (read + write + other). win32 only. Socket traffic is
   *  NOT counted by Windows, so this never proves network activity. */
  ioBytes?: number;
}

export type EngineVerdict = "no-record" | "alive-ours" | "gone" | "pid-reused";

export interface LeftoverTarget extends ProcRow {
  role: string;
  /** Why this process is provably ours, for the incident and engine.log. */
  why: string;
}

export interface LeftoverPlan {
  engineVerdict: EngineVerdict;
  /** Roots first, then descendants in walk order. */
  targets: LeftoverTarget[];
  /** Processes left running and reported, each with its reason in `why`: ones that name the recorded
   *  engine pid as parent while the engine is not alive as ours, and descendants that started after the
   *  listing. Absent when there is no engine record. */
  unproven?: LeftoverTarget[];
}

export const START_TOLERANCE_MS = 5000;

/** What LUCID used a process for, guessed from its image name. */
export function roleOf(name: string): string {
  const n = name.toLowerCase().replace(/\.exe$/, "");
  if (n === "lucid-engine") return "engine";
  if (n === "omp" || n === "bun") return "agent (omp)";
  if (n.startsWith("whisper-server")) return "speech (whisper)";
  if (n.startsWith("headroom")) return "context proxy (headroom)";
  if (/^python(?:w|3(?:\.\d+)?)?$/.test(n)) return "scanner";
  return "helper";
}

function sameImage(platform: string, row: ProcRow, exe: string): boolean {
  if (platform === "win32") {
    const norm = (p: string): string => p.replace(/\//g, "\\").toLowerCase();
    return row.exe !== null && norm(row.exe) === norm(exe);
  }
  if (row.exe) return row.exe === exe;
  // POSIX has no image-path column in ps; the recorded exe is the command main spawned, so the command
  // line must start with it (a whole token, not a prefix of a longer path).
  return row.command !== null && (row.command === exe || row.command.startsWith(`${exe} `));
}

/** Child created no earlier than parent. POSIX start times are second-resolution, so compare seconds. */
function notBefore(platform: string, child: number, parent: number): boolean {
  return platform === "win32" ? child >= parent : Math.floor(child / 1000) >= Math.floor(parent / 1000);
}

/** Every pid reachable from `root` by ParentProcessId, no creation-order filter. Used only to EXCLUDE,
 *  where over-reach is the safe direction. */
function looseSubtree(rows: ProcRow[], root: number): Set<number> {
  const out = new Set<number>([root]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const r of rows) if (!out.has(r.pid) && out.has(r.ppid) && r.pid !== r.ppid) { out.add(r.pid); grew = true; }
  }
  return out;
}

/** Descendants of `root` whose every edge passes the creation-order check. `root` itself is excluded. */
export function strictDescendants(rows: ProcRow[], root: ProcRow, platform: string): ProcRow[] {
  const out: ProcRow[] = [];
  const seen = new Set<number>([root.pid]);
  const queue: ProcRow[] = [root];
  while (queue.length) {
    const parent = queue.shift()!;
    if (parent.startedAt === null) continue;
    for (const r of rows) {
      if (r.ppid !== parent.pid || seen.has(r.pid) || r.startedAt === null) continue;
      if (!notBefore(platform, r.startedAt, parent.startedAt)) continue;
      seen.add(r.pid);
      out.push(r);
      queue.push(r);
    }
  }
  return out;
}

/**
 * Decide which live processes the previous run provably left behind. See the header for the rules.
 * `rows` is one enumeration of the whole process table; `prev` the previous ledger's engine record.
 */
export function planLeftovers(
  rows: ProcRow[],
  prev: EngineRecord | null,
  o: { selfPid: number; platform: string; toleranceMs?: number; listedAt?: number },
): LeftoverPlan {
  if (!prev) return { engineVerdict: "no-record", targets: [] };
  const tol = o.toleranceMs ?? START_TOLERANCE_MS;
  const listedAt = o.listedAt ?? Date.now();
  const excluded = looseSubtree(rows, o.selfPid);
  const holder = rows.find((r) => r.pid === prev.pid) ?? null;
  const engineOurs = holder !== null && holder.startedAt !== null
    && sameImage(o.platform, holder, prev.exe) && Math.abs(holder.startedAt - prev.startedAt) <= tol;
  const engineVerdict: EngineVerdict = engineOurs ? "alive-ours" : holder ? "pid-reused" : "gone";

  const unproven: LeftoverTarget[] = [];
  const picked = new Map<number, LeftoverTarget>();
  const add = (r: ProcRow, why: string, isEngine = false): void => {
    if (r.pid <= 4 || excluded.has(r.pid) || picked.has(r.pid)) return;
    picked.set(r.pid, { ...r, role: isEngine ? "engine" : roleOf(r.name), why });
  };
  const addTree = (root: ProcRow, why: string, isEngine: boolean): void => {
    add(root, why, isEngine);
    const late = new Set<number>();
    for (const d of strictDescendants(rows, root, o.platform)) {
      // Walk order is parent before child, so a late parent marks its subtree late too.
      if (late.has(d.ppid) || startedAfterListing(d, listedAt)) {
        late.add(d.pid);
        if (d.pid > 4 && !excluded.has(d.pid)) unproven.push({ ...d, role: roleOf(d.name), why: `descendant of pid ${root.pid} whose start time lies after the process listing, so ownership is not proven` });
      } else add(d, `descendant of pid ${root.pid}`);
    }
  };

  if (engineOurs) {
    addTree(holder!, "the previous run's engine (pid, image path and start time match the run ledger)", true);
  } else {
    // Reported, never stopped: a parent pid is no proof once the parent is gone (header rule 3).
    for (const r of rows) {
      if (r.ppid !== prev.pid || r.pid === prev.pid || r.pid <= 4 || excluded.has(r.pid)) continue;
      if (r.startedAt !== null && !notBefore(o.platform, r.startedAt, prev.startedAt)) continue;
      if (r.startedAt !== null && holder?.startedAt != null && r.startedAt >= holder.startedAt) continue;
      unproven.push({ ...r, role: roleOf(r.name), why: `names pid ${prev.pid}, the previous run's engine, as its parent; that engine is no longer running, so ownership is not proven` });
    }
  }
  return { engineVerdict, targets: [...picked.values()], unproven };
}

/**
 * What stopping THIS run's engine may select, from one listing. `stillRunning` is the child handle's state
 * read AFTER the listing: still running means the pid was the child's for the whole listing, so the row
 * with that pid is the engine (its strict descendants follow, late ones reported). Otherwise the engine
 * exited and its pid proves nothing: the ledger rules of planLeftovers apply. A root with an unknown
 * start time selects nothing and leaves `walked` false (nothing under it could be checked).
 */
export function currentEngineTargets(o: {
  rows: ProcRow[]; childPid: number; stillRunning: boolean; ledgerEngine: EngineRecord | null;
  selfPid: number; platform: string; listedAt: number;
}): { targets: LeftoverTarget[]; unproven: LeftoverTarget[]; walked: boolean } {
  if (!o.stillRunning) {
    // The listing may predate the exit (the engine still our child in it), so it cannot vouch for what
    // was left: whatever the ledger rules find is handled, and the stop is never verified.
    const plan = planLeftovers(o.rows, o.ledgerEngine, { selfPid: o.selfPid, platform: o.platform, listedAt: o.listedAt });
    return { targets: plan.targets, unproven: plan.unproven ?? [], walked: false };
  }
  const root = o.rows.find((r) => r.pid === o.childPid);
  if (!root || root.startedAt === null) return { targets: [], unproven: [], walked: false };
  const targets: LeftoverTarget[] = [{ ...root, role: "engine", why: "this run's engine (its own child handle)" }];
  const unproven: LeftoverTarget[] = [];
  const late = new Set<number>();
  for (const d of strictDescendants(o.rows, root, o.platform)) {
    if (late.has(d.ppid) || startedAfterListing(d, o.listedAt)) {
      late.add(d.pid);
      unproven.push({ ...d, role: roleOf(d.name), why: `descendant of pid ${root.pid} whose start time lies after the process listing, so ownership is not proven` });
    } else targets.push({ ...d, role: roleOf(d.name), why: `descendant of pid ${root.pid}` });
  }
  return { targets, unproven, walked: true };
}

/** A creation time after the listing was taken (beyond the start tolerance) cannot be a real creation
 *  order: the clock moved. Such a process is never proven ours. */
export function startedAfterListing(row: ProcRow, listedAt: number): boolean {
  return row.startedAt !== null && row.startedAt > listedAt + START_TOLERANCE_MS;
}

/** The engine record a run writes to its ledger once the spawned engine is visible in the process table.
 *  win32 records the OS image path (the real exe, whatever the spawn command looked like); POSIX records
 *  the spawned command, matched against `args` later. A missing creation time falls back to spawn time. */
export function engineRecordFromProbe(platform: string, pid: number, row: ProcRow | null, spawnedCmd: string, spawnedAt: number): EngineRecord {
  return {
    pid,
    startedAt: row?.startedAt ?? spawnedAt,
    exe: platform === "win32" ? (row?.exe ?? spawnedCmd) : spawnedCmd,
  };
}

// ── Enumeration ────────────────────────────────────────────────────────────────────────────────────

/** One process-table query. win32: a single Get-CimInstance call projecting pid, parent, name, image and
 *  creation time (as epoch ms, so no locale or PowerShell-version date format leaks in). POSIX: ps with
 *  LC_ALL=C so `lstart` is parseable. `pid` narrows to one process (validated: it is interpolated). */
export function processListSpec(platform: string, pid?: number): { cmd: string; args: string[]; env?: Record<string, string> } {
  if (pid !== undefined && (!Number.isInteger(pid) || pid <= 0)) throw new Error(`invalid pid ${pid}`);
  if (platform === "win32") {
    const filter = pid !== undefined ? ` -Filter 'ProcessId=${pid}'` : "";
    const script =
      `$ErrorActionPreference = 'Stop'; ` +
      `Get-CimInstance Win32_Process${filter} | ForEach-Object { [pscustomobject]@{ ` +
      `p = $_.ProcessId; pp = $_.ParentProcessId; n = $_.Name; x = $_.ExecutablePath; ` +
      `t = [long](($_.KernelModeTime + $_.UserModeTime) / 10000); b = [long]($_.ReadTransferCount + $_.WriteTransferCount + $_.OtherTransferCount); ` +
      `c = $(if ($_.CreationDate) { ([DateTimeOffset]($_.CreationDate)).ToUnixTimeMilliseconds() } else { $null }) } } | ConvertTo-Json -Compress`;
    return { cmd: powershellExe(), args: ["-NoProfile", "-NonInteractive", "-Command", script] };
  }
  const sel = pid !== undefined ? ["-p", String(pid)] : ["-e"];
  // TZ=UTC0: start times in UTC, so a zone change while the app runs never shifts them.
  return { cmd: "ps", args: [...sel, "-o", "pid=,ppid=,lstart=,args="], env: { LC_ALL: "C", TZ: "UTC0" } };
}

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
/** `ps` line: pid, ppid, five lstart tokens (weekday month day hh:mm:ss year), then the command. */
const PS_LINE = /^\s*(\d+)\s+(\d+)\s+\S+\s+(\S+)\s+(\d+)\s+(\d+):(\d+):(\d+)\s+(\d{4})(?:\s+(.*))?$/;

export function parseProcessList(platform: string, stdout: string): ProcRow[] {
  const text = stdout.trim();
  if (!text) return [];
  const rows: ProcRow[] = [];
  if (platform === "win32") {
    let parsed: unknown;
    try { parsed = JSON.parse(text); } catch { return []; }
    for (const item of Array.isArray(parsed) ? parsed : [parsed]) {
      if (typeof item !== "object" || item === null) continue;
      const r = item as Record<string, unknown>;
      if (typeof r.p !== "number" || typeof r.pp !== "number") continue;
      const row: ProcRow = {
        pid: r.p,
        ppid: r.pp,
        name: typeof r.n === "string" ? r.n : "",
        exe: typeof r.x === "string" && r.x.length > 0 ? r.x : null,
        command: null,
        startedAt: typeof r.c === "number" && Number.isFinite(r.c) && r.c > 0 ? r.c : null,
      };
      // P-LIVENESS.1: cumulative counters, present only when the OS reported them.
      if (typeof r.t === "number" && Number.isFinite(r.t) && r.t >= 0) row.cpuMs = r.t;
      if (typeof r.b === "number" && Number.isFinite(r.b) && r.b >= 0) row.ioBytes = r.b;
      rows.push(row);
    }
    return rows;
  }
  for (const line of text.split("\n")) {
    const m = PS_LINE.exec(line);
    if (!m) continue;
    const month = MONTHS.indexOf(m[3]!.toLowerCase());
    const started = month < 0 ? NaN : Date.UTC(Number(m[8]), month, Number(m[4]), Number(m[5]), Number(m[6]), Number(m[7]));
    const command = (m[9] ?? "").trim(); // a blank command keeps its row, with an empty name
    const first = command.split(/\s+/)[0] ?? "";
    rows.push({
      pid: Number(m[1]),
      ppid: Number(m[2]),
      name: first.split(/[\\/]/).pop() ?? first,
      exe: null,
      command,
      startedAt: Number.isFinite(started) ? started : null,
    });
  }
  return rows;
}

/** `parseProcessList` that refuses what it cannot fully read: every non-empty POSIX line must parse with a
 *  known start time, every win32 item must carry a pid and parent pid, and a full listing (`selfPid` set)
 *  must hold that pid. Throws otherwise, so a caller never acts on a partial table. */
export function checkProcessList(platform: string, stdout: string, selfPid: number | null): ProcRow[] {
  const rows = parseProcessList(platform, stdout);
  const text = stdout.trim();
  let units = 0;
  if (platform === "win32") {
    if (text) {
      try { const parsed: unknown = JSON.parse(text); units = Array.isArray(parsed) ? parsed.length : 1; } catch { throw new Error("the process list is not valid JSON"); }
    }
  } else {
    units = text ? text.split("\n").filter((l) => l.trim()).length : 0;
    if (rows.some((r) => r.startedAt === null)) throw new Error("the process list has an unreadable start time");
  }
  if (rows.length !== units) throw new Error(`the process list has ${units - rows.length} unreadable entries`);
  if (selfPid !== null && !rows.some((r) => r.pid === selfPid)) throw new Error("the process list does not contain this process");
  return rows;
}

function run(cmd: string, args: string[], env: Record<string, string> | undefined, timeout: number): Promise<string> {
  const { promise, resolve, reject } = Promise.withResolvers<string>();
  execFile(cmd, args, { timeout, windowsHide: true, maxBuffer: 16 * 1024 * 1024, env: env ? { ...process.env, ...env } : process.env }, (err, out) => {
    if (err) reject(err); else resolve(String(out));
  });
  return promise;
}

/** Enumerate the process table (or one pid). Throws when the query fails or its output is not complete
 *  (checkProcessList), so a caller can tell "nothing is running" from "could not look". */
export async function listProcesses(platform: string = process.platform, pid?: number): Promise<ProcRow[]> {
  const spec = processListSpec(platform, pid);
  try {
    return checkProcessList(platform, await run(spec.cmd, spec.args, spec.env, 15_000), pid === undefined ? process.pid : null);
  } catch (e) {
    // `ps -p <pid>` exits 1 when the pid is gone: that is an answer (no rows), not a failure.
    if (pid !== undefined && platform !== "win32" && e && typeof e === "object" && "code" in e && e.code === 1) return [];
    throw e;
  }
}

// ── Stopping ───────────────────────────────────────────────────────────────────────────────────────

/** The win32 kill: every proven pid named, no /T (see the header). */
export function taskkillArgs(pids: number[]): string[] {
  return ["/F", ...pids.flatMap((p) => ["/PID", String(p)])];
}

/** Same process: pid and a KNOWN creation time both match. */
const same = (a: ProcRow, b: ProcRow): boolean => a.startedAt !== null && a.pid === b.pid && a.startedAt === b.startedAt;

/** Which of `targets` are still alive as the SAME process (pid and creation time), or null when the
 *  listing failed: a failed listing proves nothing either way. A pid still listed under another start time
 *  goes into `moved`: it is not ours to signal and not observed stopped. */
async function survivors(list: () => Promise<ProcRow[]>, targets: ProcRow[], moved: Set<number>): Promise<ProcRow[] | null> {
  try {
    const now = await list();
    for (const t of targets) if (!now.some((r) => same(r, t)) && now.some((r) => r.pid === t.pid)) moved.add(t.pid);
    return targets.filter((t) => now.some((r) => same(r, t)));
  } catch {
    return null;
  }
}

function pause(ms: number): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
}

/**
 * Stop exactly `targets` and report each one's fate. win32: one taskkill /F naming every pid. POSIX: a
 * fresh listing first (only targets it still shows with the same start time get SIGTERM), up to `graceMs`
 * for them to go, then SIGKILL only to those a successful listing still shows. A target with an unknown
 * creation time is never signalled and reports "stop-failed"; so does every target whose fate could not
 * be observed. `list` is the process listing (injectable for tests). Never throws.
 */
export async function stopProcesses(
  targets: ProcRow[],
  o: { platform?: string; graceMs?: number; list?: () => Promise<ProcRow[]> } = {},
): Promise<Map<number, "stopped" | "stop-failed">> {
  const platform = o.platform ?? process.platform;
  const grace = o.graceMs ?? 3000;
  const list = o.list ?? (() => listProcesses(platform));
  const fate = new Map<number, "stopped" | "stop-failed">();
  for (const t of targets) fate.set(t.pid, "stop-failed");
  let left: ProcRow[] | null = targets.filter((t) => t.startedAt !== null);
  if (left.length === 0) return fate;
  const known = left;
  const moved = new Set<number>();
  if (platform === "win32") {
    // taskkill exits non-zero when any one pid was already gone; the survivor check is the truth.
    try { await run(system32Exe("taskkill.exe"), taskkillArgs(known.map((t) => t.pid)), undefined, 15_000); } catch { /* see survivors */ }
  } else {
    let now: ProcRow[];
    try { now = await list(); } catch { return fate; }
    left = known.filter((t) => now.some((r) => same(r, t)));
    // Still running under another start time: not ours to signal, and not observed stopped either.
    for (const t of known) if (!left.includes(t) && now.some((r) => r.pid === t.pid)) moved.add(t.pid);
    for (const t of left) { try { process.kill(t.pid, "SIGTERM"); } catch { /* gone or not permitted */ } }
  }
  let seen = await survivors(list, left, moved);
  const deadline = Date.now() + grace;
  while ((seen === null || seen.length) && Date.now() < deadline) {
    await pause(250);
    seen = await survivors(list, seen ?? left, moved);
  }
  let observed = seen !== null;
  if (seen !== null) left = seen;
  if (left.length && platform !== "win32") {
    const fresh = await survivors(list, left, moved);
    if (fresh !== null) {
      for (const t of fresh) { try { process.kill(t.pid, "SIGKILL"); } catch { /* gone */ } }
      await pause(300);
      const after = await survivors(list, fresh, moved);
      observed = after !== null;
      left = after ?? fresh;
    }
  }
  for (const t of known) fate.set(t.pid, !observed || moved.has(t.pid) || left.some((l) => same(l, t)) ? "stop-failed" : "stopped");
  return fate;
}
