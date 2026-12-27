// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/lean_start.ts - omp and whisper-server run while they are needed (docs/parity/lean-start.md). The Rust app
// turns this on in the engine's start line (engine_handoff.ts: ompIdleMs, whisperIdleMs) and names the idle times there.
// Without those fields nothing here is used, and both run from the start as before.

import { closeSync, fstatSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, renameSync, statSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { listProcesses } from "./leftover_reaper.ts";

export interface IdleStopOptions {
  idleMs: number;
  /** Whether there is a process to stop. */
  runs(): boolean;
  /** Why it must not be stopped now, or null. Asked again in the same step as the stop. */
  busy(): string | null;
  /** A slower look for the same question, for what `busy` cannot know. */
  look?(): Promise<string | null>;
  /** Told why the slower look kept it. */
  stays?(why: string): void;
  /** Lets go of the process before it returns. */
  stop(): void;
}

/** Stops a helper process that nobody has used for `idleMs`. One timer while the process runs, none without it. */
export class IdleStop {
  private lastUse = performance.now();
  private uses = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private looking = false;

  constructor(private readonly o: IdleStopOptions) {}

  /** It is used now. Called for every sign of life, so it only notes the time. */
  used(): void {
    this.lastUse = performance.now();
    this.uses++;
    if (!this.timer && !this.looking) this.arm(this.o.idleMs);
  }

  private arm(ms: number): void {
    this.timer = setTimeout(() => { this.timer = null; void this.check(); }, ms);
    this.timer.unref?.();
  }

  /** Whether the idle time is over and nothing speaks against a stop; if not, looks again later. */
  private idle(): boolean {
    if (!this.o.runs()) return false; // the next use arms the timer
    if (this.o.busy()) this.lastUse = performance.now(); // the idle time begins when the work ends
    const left = this.lastUse + this.o.idleMs - performance.now();
    if (left > 0) this.arm(Math.ceil(left));
    return left <= 0;
  }

  private async check(): Promise<void> {
    if (!this.idle()) return;
    if (this.o.look) {
      const uses = this.uses;
      this.looking = true;
      const why = await this.o.look().catch(() => "the look failed");
      this.looking = false;
      if (why || uses !== this.uses) this.lastUse = performance.now();
      if (why) this.o.stays?.(why);
      if (!this.idle()) return;
    }
    this.o.stop();
  }
}

/** A process and how long it has run. */
export interface Running { pid: number; ppid: number; ageMs: number; command: string | null }

/** By how much an age from `listRunning` may be too large. */
const AGE_ERROR_MS = process.platform === "darwin" ? 2_000 : 50;

/** Ages instead of start times: no change of the clock or its zone moves them. */
async function listRunning(): Promise<Running[]> {
  if (process.platform === "win32") {
    const rows = await listProcesses(); // takes 300 ms and more: the clock is read after it, as for the prompt, or omp looks younger than that
    const now = Date.now();
    return rows.map((r) => ({ pid: r.pid, ppid: r.ppid, ageMs: r.startedAt === null ? 0 : now - r.startedAt, command: r.command }));
  }
  if (process.platform === "linux") {
    const uptime = Number(readFileSync("/proc/uptime", "utf8").split(" ")[0]);
    return readdirSync("/proc").flatMap((name) => {
      if (!/^\d+$/.test(name)) return [];
      try {
        // Fields after the name, which is in brackets and may hold anything: state, ppid, ..., the start in 1/100 s (22nd).
        const stat = readFileSync(`/proc/${name}/stat`, "utf8");
        const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
        return [{ pid: Number(name), ppid: Number(fields[1]), ageMs: uptime * 1_000 - Number(fields[19]) * 10, command: readFileSync(`/proc/${name}/cmdline`, "utf8") }];
      } catch { return []; } // it has ended
    });
  }
  const ps = Bun.spawn(["/bin/ps", "-A", "-o", "pid=,ppid=,etime=,args="], { stdout: "pipe", stderr: "ignore", timeout: 15_000 });
  return parsePs(await new Response(ps.stdout).text());
}

/** The lines of `ps -o pid=,ppid=,etime=,args=`; `etime` is [[days-]hours:]minutes:seconds. */
export function parsePs(text: string): Running[] {
  return text.split("\n").flatMap((line) => {
    const m = /^\s*(\d+)\s+(\d+)\s+(?:(?:(\d+)-)?(\d+):)?(\d+):(\d+)\s+(.*)$/.exec(line);
    if (!m) return [];
    const [days, hours, minutes, seconds] = m.slice(3, 7).map((n) => Number(n ?? 0));
    return [{ pid: Number(m[1]), ppid: Number(m[2]), ageMs: (((days! * 24 + hours!) * 60 + minutes!) * 60 + seconds!) * 1_000, command: m[7]! }];
  });
}

/** What omp may still do outside a turn of ours, as far as it shows outside omp: a program one of its tools started, a
 *  turn omp began by itself. Null means none was found. Whatever cannot be seen counts as work. What lives inside omp
 *  (a job of its own shell, a sub-agent) omp says itself: harness/omp/open_work_extension.ts. */
export async function ompWork(omp: { pid: number | null; firstPrompt: { date: number; performance: number } | null }, sessionFile: string | null, idleMs: number, list: () => Promise<Running[]> = listRunning): Promise<string | null> {
  if (!omp.firstPrompt) return null;
  const rows = await list();
  if (!rows.some((r) => r.pid === omp.pid)) return "its processes could not be listed";
  // The larger one: the computer may have slept, or its clock may have been set back.
  const sincePrompt = Math.max(Date.now() - omp.firstPrompt.date, performance.now() - omp.firstPrompt.performance);
  // What ran before the first prompt belongs to omp: the program itself behind a shim or a sandbox, MCP servers.
  const tree = new Set([omp.pid]);
  for (let before = 0; before < tree.size;) {
    before = tree.size;
    for (const r of rows) if (tree.has(r.ppid)) tree.add(r.pid);
  }
  // omp's own helper, shared by every omp of this user, ends by itself.
  const work = rows.some((r) => tree.has(r.pid) && r.pid !== omp.pid && r.ageMs <= sincePrompt + AGE_ERROR_MS && !r.command?.includes("__omp_worker_daemon"));
  if (work) return "a program it started runs";
  if (!sessionFile) return "the session has no file to look at";
  if (Date.now() - statSync(sessionFile).mtimeMs < idleMs) return "the session was written to";
  return turnEnded(sessionFile) ? null : "the last turn has no end";
}

const TAIL_BYTES = 256 * 1024;

/** Whether the last message of an omp session file ends a turn: an answer that calls no tool. A session without a
 *  message has none open. */
export function turnEnded(file: string): boolean {
  const fd = openSync(file, "r");
  let text: string;
  let cut: boolean;
  try {
    const size = fstatSync(fd).size;
    const tail = Buffer.alloc(Math.min(size, TAIL_BYTES));
    text = tail.subarray(0, readSync(fd, tail, 0, tail.length, size - tail.length)).toString("utf8");
    cut = size > tail.length;
  } finally { closeSync(fd); }
  const lines = text.split("\n");
  if (cut) lines.shift();
  for (const line of lines.reverse()) {
    let entry: { type?: unknown; message?: { role?: unknown; content?: unknown } };
    try { entry = JSON.parse(line); } catch { if (line.trim()) return false; else continue; }
    if (entry?.type !== "message") continue;
    const { role, content } = entry.message ?? {};
    return role === "assistant" && !(Array.isArray(content) && content.some((part) => part?.type === "toolCall"));
  }
  return !cut;
}

/** An option of omp's session (`configOptions` of the ACP). */
export interface SessionOption { id?: string; currentValue?: unknown; value?: unknown }

/** The part of omp's answer to session/resume and session/set_config_option that is read here. */
export interface SessionReply {
  configOptions?: SessionOption[];
  modes?: { currentModeId?: string; availableModes?: { id: string; name?: string }[] } | null;
}

/** What a session has selected, by option id. */
export function selected(options: readonly SessionOption[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const o of options) {
    const v = o?.currentValue ?? o?.value;
    if (typeof o?.id === "string" && typeof v === "string") out[o.id] = v;
  }
  return out;
}

/** What the model picker and the command list show before omp runs. Never a basis for a decision: a turn reads omp's own
 *  answer after its start. */
export interface Catalog { configOptions: SessionOption[]; modes: unknown[]; commands: unknown[] }
/** `at`: when omp gave it. `here`: for this workspace and this version; if not, only the models are of use. */
export interface KnownCatalog extends Catalog { at: number; here: boolean }

export function readCatalog(file: string | null, workspace: string, version: string): KnownCatalog | null {
  if (!file) return null;
  try {
    const c = JSON.parse(readFileSync(file, "utf8"));
    if (c?.v !== 1) return null;
    const { configOptions, modes, commands } = c;
    return [configOptions, modes, commands].every(Array.isArray) && configOptions.length
      ? { configOptions, modes, commands, at: Number(c.at) || 0, here: c.version === version && c.workspace === workspace }
      : null;
  } catch { return null; }
}

export function writeCatalog(file: string | null, workspace: string, version: string, c: Catalog): void {
  if (!file) return;
  try {
    mkdirSync(dirname(file), { recursive: true });
    const next = `${file}.${process.pid}.tmp`;
    writeFileSync(next, JSON.stringify({ v: 1, at: Date.now(), version, workspace, ...c }), { mode: 0o600 });
    renameSync(next, file);
  } catch { /* the next start asks omp */ }
}

export interface WhisperDeps {
  idleMs: number;
  /** Whether the settings ask for the managed server and this computer can run it. */
  wanted(): boolean;
  /** Whether a server answers on the managed port, no matter who started it. */
  answers(): Promise<boolean>;
  start(): Promise<unknown>;
  /** Whether this engine started the server that runs. */
  owned(): boolean;
  stop(): void;
  /** How long a clip waits for a start. Absent: 45 s, above the 30 s that `startWhisper` gives the server to answer. */
  startWaitMs?: number;
}

/** The managed whisper-server, started by the first clip that needs it. */
export class WhisperOnDemand {
  private using = 0;
  private starting: Promise<void> | null = null;
  /** The start that a clip has waited for in vain. No later clip waits for that one. */
  private late: Promise<void> | null = null;
  private off = false;
  private readonly idle: IdleStop;

  constructor(private readonly d: WhisperDeps) {
    this.idle = new IdleStop({ idleMs: d.idleMs, runs: d.owned, busy: () => (this.using > 0 ? "a clip is transcribed" : null), stop: d.stop });
  }

  /** Runs `transcribe` with the server up. If it cannot be started, `transcribe` runs all the same and says so. */
  async use<T>(transcribe: () => Promise<T>): Promise<T> {
    this.using++;
    try {
      await this.ready();
      return await transcribe();
    } finally {
      this.using--;
      this.idle.used();
    }
  }

  private async ready(): Promise<void> {
    // Stopped by the user: no clip starts it or waits for it. Otherwise a start that is under way is waited for,
    // whatever the settings say about a new one meanwhile.
    if (this.off || (this.starting ? this.starting === this.late : !this.d.wanted())) return;
    const starting = this.starting ??= (async () => {
      if (!(await this.d.answers())) await this.d.start();
    })().catch(() => {}).finally(() => { this.starting = null; });
    const limit = Promise.withResolvers<void>();
    const timer = setTimeout(() => { this.late = starting; limit.resolve(); }, this.d.startWaitMs ?? 45_000);
    await Promise.race([starting, limit.promise]).finally(() => clearTimeout(timer));
  }

  /** The user started or stopped the server in the settings. Stopped means that no clip starts it again. */
  switched(on: boolean): void {
    this.off = !on;
    if (on) this.idle.used();
  }
}
