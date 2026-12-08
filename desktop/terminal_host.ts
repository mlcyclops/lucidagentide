// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/terminal_host.ts - P-TERM.1 (ADR-0800): the engine's side of native/lucid-pty. One sidecar process per
// terminal, spoken to in the frames of native/lucid-pty/src/frame.rs over its stdin and stdout. This file is
// mechanics only: it starts exactly what it is told (terminal_routes.ts decides folder, program and environment),
// keeps the last RING_BYTES of each terminal's output so a reopened panel (or P-TERM.2's handoff) can attach from
// any offset, and ends every sidecar with the engine (stdin closes, and lucid-pty ends its program on that). Every
// open and every exit is a SecurityEvent (exec_decision, tool "terminal"): metadata only, never a path or a byte of
// what ran.

import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { emitSecurityEvent, type SecurityEventInput } from "./audit_export.ts";
import { managedConfig } from "./managed_config.ts";
import { repoAsset } from "./repo_root.ts";

/** Frame kinds (frame.rs). */
export const FRAME = { INPUT: 0x49, RESIZE: 0x52, KILL: 0x4b, STARTED: 0x53, OUTPUT: 0x4f, EXIT: 0x58, ERROR: 0x45 } as const;
/** A frame that claims more is a broken peer: its sidecar is ended rather than buffered. */
export const MAX_FRAME = 1024 * 1024;
/** Output kept per terminal for a later attach. */
export const RING_BYTES = 256 * 1024;
/** Running terminals at once. */
export const MAX_TERMINALS = 12;
/** One input write (a paste) at most. */
export const MAX_INPUT = 64 * 1024;
export const MIN_DIM = 2;
export const MAX_DIM = 1000;
const KILL_GRACE_MS = 3000;
/** After the helper exits, how long its stdout may still deliver frames before it is let go. */
const EXIT_DRAIN_MS = 500;

/** The sidecar this engine runs, or null when it is not built or shipped. LUCID_PTY_BIN names one explicitly, but only
 *  in a source run (no LUCID_RESOURCES, which main.ts sets to the app's resources folder when it is packaged) on a
 *  machine with no managed config: a packaged or managed engine always runs the helper it shipped with. */
export function ptyBinary(env: Record<string, string | undefined> = process.env, managed: boolean = managedConfig().config !== null): string | null {
  const exe = process.platform === "win32" ? "lucid-pty.exe" : "lucid-pty";
  const override = !env.LUCID_RESOURCES && !managed ? env.LUCID_PTY_BIN : undefined;
  const candidates = [override, repoAsset("bin", exe), repoAsset("native", "lucid-pty", "target", "release", exe)];
  for (const c of candidates) if (c && existsSync(c)) return c;
  return null;
}

/** What the panel says when there is no sidecar. */
export const UNAVAILABLE = "The terminal is unavailable: this build has no lucid-pty helper. A source checkout builds it with `cd desktop && bun run build-pty` (needs Rust).";

export function encodeFrame(kind: number, payload: Uint8Array = new Uint8Array(0)): Uint8Array {
  const out = new Uint8Array(5 + payload.length);
  out[0] = kind;
  new DataView(out.buffer).setUint32(1, payload.length, true);
  out.set(payload, 5);
  return out;
}

export function resizePayload(cols: number, rows: number): Uint8Array {
  const p = new Uint8Array(4);
  const v = new DataView(p.buffer);
  v.setUint16(0, cols, true);
  v.setUint16(2, rows, true);
  return p;
}

/** Incremental frame decoder over a sidecar's stdout. Throws on a frame over MAX_FRAME. */
export class FrameReader {
  #buf = new Uint8Array(0);
  push(chunk: Uint8Array): { kind: number; payload: Uint8Array }[] {
    const merged = new Uint8Array(this.#buf.length + chunk.length);
    merged.set(this.#buf);
    merged.set(chunk, this.#buf.length);
    const out: { kind: number; payload: Uint8Array }[] = [];
    let at = 0;
    while (merged.length - at >= 5) {
      const len = new DataView(merged.buffer, merged.byteOffset + at + 1, 4).getUint32(0, true);
      if (len > MAX_FRAME) throw new Error(`a ${len} byte frame is over the ${MAX_FRAME} byte cap`);
      if (merged.length - at < 5 + len) break;
      out.push({ kind: merged[at]!, payload: merged.slice(at + 5, at + 5 + len) });
      at += 5 + len;
    }
    this.#buf = merged.slice(at);
    return out;
  }
}

export const clampDim = (n: unknown, fallback: number): number =>
  typeof n === "number" && Number.isFinite(n) ? Math.min(MAX_DIM, Math.max(MIN_DIM, Math.round(n))) : fallback;

export type TerminalEvent =
  | { t: "out"; at: number; bytes: Uint8Array }
  | { t: "exit"; code: number | null; error: string };

export interface TerminalInfo {
  id: string;
  /** The tab's name: the agent's name, or the folder's. */
  label: string;
  cwd: string;
  laneId?: string;
  /** The program's file name (its path stays in the engine). */
  program: string;
  cols: number;
  rows: number;
  status: "running" | "exited";
  code: number | null;
  error: string;
  startedAt: number;
  /** Who asked: the user from the panel, or the engine on the user's behalf (P-TERM.2 handoff). */
  origin: "user" | "handoff";
  /** It runs an outside agent's CLI (P-TERM.2, ADR-0801): its tab says "Outside the Lucid gate". */
  outsideGate?: true;
  /** Bytes of output so far (the offset a new attach would start live at). */
  end: number;
}

export interface OpenSpec {
  cwd: string;
  program: string;
  args: readonly string[];
  /** The program's WHOLE environment (lucid-pty passes its own environment to the program). */
  env: Record<string, string>;
  cols: number;
  rows: number;
  label: string;
  programLabel: string;
  laneId?: string;
  origin?: "user" | "handoff";
  outsideGate?: boolean;
  /** What the folder is (terminal_policy.folderKind), for the audit event, which never carries the path. */
  folderKind?: "workspace" | "agent";
}

/** Where a terminal's open and exit events go (audit_export.emitSecurityEvent). Injected in tests. */
export type TerminalAudit = (e: SecurityEventInput) => void;
export const auditTerminal: TerminalAudit = (e) => { emitSecurityEvent(e); };

/** A started sidecar, as the host needs it. Injected in tests. */
export interface PtyProcess {
  write(bytes: Uint8Array): void;
  end(): void;
  kill(): void;
  stdout: ReadableStream<Uint8Array>;
  exited: Promise<number>;
}
export type PtySpawn = (argv: string[], env: Record<string, string>) => PtyProcess;

const bunSpawn: PtySpawn = (argv, env) => {
  const p = Bun.spawn(argv, { env, stdin: "pipe", stdout: "pipe", stderr: "ignore", windowsHide: true });
  return {
    write: (bytes) => { p.stdin.write(bytes); void p.stdin.flush(); },
    end: () => { try { void p.stdin.end(); } catch { /* already closed */ } },
    kill: () => { try { p.kill(); } catch { /* already gone */ } },
    stdout: p.stdout,
    exited: p.exited,
  };
};

interface Session {
  info: TerminalInfo;
  proc: PtyProcess;
  chunks: { at: number; bytes: Uint8Array }[];
  kept: number;
  listeners: Set<(e: TerminalEvent) => void>;
  exitCode: number | null;
  killTimer: ReturnType<typeof setTimeout> | null;
}

export class TerminalHost {
  readonly #binary: () => string | null;
  readonly #spawn: PtySpawn;
  readonly #audit: TerminalAudit;
  readonly #sessions = new Map<string, Session>();

  constructor(opts: { binary?: () => string | null; spawn?: PtySpawn; audit?: TerminalAudit } = {}) {
    this.#binary = opts.binary ?? (() => ptyBinary());
    this.#spawn = opts.spawn ?? bunSpawn;
    this.#audit = opts.audit ?? auditTerminal;
  }

  binary(): string | null {
    return this.#binary();
  }

  list(): TerminalInfo[] {
    return [...this.#sessions.values()].map((s) => ({ ...s.info }));
  }

  info(id: string): TerminalInfo | null {
    const s = this.#sessions.get(id);
    return s ? { ...s.info } : null;
  }

  /** Start a terminal. Refused when there is no sidecar, MAX_TERMINALS run already, or the sidecar cannot start. */
  open(spec: OpenSpec): { ok: true; terminal: TerminalInfo } | { ok: false; error: string } {
    const bin = this.#binary();
    if (!bin) return { ok: false, error: UNAVAILABLE };
    const running = [...this.#sessions.values()].filter((s) => s.info.status === "running").length;
    if (running >= MAX_TERMINALS) return { ok: false, error: `${MAX_TERMINALS} terminals are open already. Close one to open another.` };
    this.#pruneExited();
    const cols = clampDim(spec.cols, 80);
    const rows = clampDim(spec.rows, 24);
    const argv = [bin, "run", "--cwd", spec.cwd, "--cols", String(cols), "--rows", String(rows), "--", spec.program, ...spec.args];
    let proc: PtyProcess;
    try { proc = this.#spawn(argv, spec.env); }
    catch (e) { return { ok: false, error: `The terminal helper did not start: ${e instanceof Error ? e.message : String(e)}` }; }
    const id = `t-${randomBytes(6).toString("hex")}`;
    const info: TerminalInfo = {
      id, label: spec.label, cwd: spec.cwd, ...(spec.laneId ? { laneId: spec.laneId } : {}), program: spec.programLabel,
      cols, rows, status: "running", code: null, error: "", startedAt: Date.now(), origin: spec.origin ?? "user",
      ...(spec.outsideGate ? { outsideGate: true as const } : {}), end: 0,
    };
    const s: Session = { info, proc, chunks: [], kept: 0, listeners: new Set(), exitCode: null, killTimer: null };
    this.#sessions.set(id, s);
    // One line each way in engine.out.log (the program and folder only: no argument, no environment value).
    console.log(`[terminal] ${id} opened: ${spec.program} in ${spec.cwd} (${info.origin}${spec.outsideGate ? ", outside the gate" : ""})`);
    // The audit trail: metadata only (program file name, folder kind, who asked), never a path, argument or value.
    const who = spec.outsideGate ? "outside agent" : info.origin;
    this.#audit({
      category: "exec", type: "exec_decision", decision: "allow", severity: "info", tool: "terminal", sessionId: id,
      reason: `opened ${info.program.slice(0, 60)} in the ${spec.folderKind ?? "workspace"} folder, origin ${who}`,
    });
    void this.#pump(s);
    return { ok: true, terminal: { ...info } };
  }

  /** Replay what is kept from byte offset `from` (older output that was dropped is skipped), then stream live until
   *  the terminal exits. An exited terminal replays and then reports its exit. Returns the detach, or null for an
   *  unknown id. */
  attach(id: string, from: number, fn: (e: TerminalEvent) => void): (() => void) | null {
    const s = this.#sessions.get(id);
    if (!s) return null;
    const start = Number.isFinite(from) && from > 0 ? from : 0;
    for (const c of s.chunks) {
      if (c.at + c.bytes.length <= start) continue;
      const cut = Math.max(0, start - c.at);
      fn({ t: "out", at: c.at + cut, bytes: cut ? c.bytes.subarray(cut) : c.bytes });
    }
    if (s.info.status === "exited") {
      fn({ t: "exit", code: s.info.code, error: s.info.error });
      return () => {};
    }
    s.listeners.add(fn);
    return () => { s.listeners.delete(fn); };
  }

  write(id: string, bytes: Uint8Array): boolean {
    const s = this.#sessions.get(id);
    if (!s || s.info.status !== "running" || bytes.length === 0 || bytes.length > MAX_INPUT) return false;
    try { s.proc.write(encodeFrame(FRAME.INPUT, bytes)); return true; } catch { return false; }
  }

  resize(id: string, cols: number, rows: number): boolean {
    const s = this.#sessions.get(id);
    if (!s || s.info.status !== "running") return false;
    const c = clampDim(cols, s.info.cols);
    const r = clampDim(rows, s.info.rows);
    try { s.proc.write(encodeFrame(FRAME.RESIZE, resizePayload(c, r))); }
    catch { return false; }
    s.info.cols = c;
    s.info.rows = r;
    return true;
  }

  /** End a terminal and forget it: `K`, stdin closed, and the sidecar killed if it is still there after a grace. */
  kill(id: string): boolean {
    const s = this.#sessions.get(id);
    if (!s) return false;
    this.#sessions.delete(id);
    this.#end(s);
    return true;
  }

  killAll(): void {
    for (const id of [...this.#sessions.keys()]) this.kill(id);
  }

  #end(s: Session): void {
    if (s.info.status !== "running") return;
    try { s.proc.write(encodeFrame(FRAME.KILL)); } catch { /* the sidecar is gone already */ }
    s.proc.end();
    s.killTimer ??= setTimeout(() => s.proc.kill(), KILL_GRACE_MS);
  }

  /** Exited terminals stay listed (their tab shows the exit) until closed; past 2 x MAX_TERMINALS the oldest go. */
  #pruneExited(): void {
    const exited = [...this.#sessions.values()].filter((s) => s.info.status === "exited");
    for (const s of exited.slice(0, Math.max(0, this.#sessions.size - 2 * MAX_TERMINALS + 1))) this.#sessions.delete(s.info.id);
  }

  #emit(s: Session, e: TerminalEvent): void {
    for (const fn of [...s.listeners]) {
      try { fn(e); } catch { s.listeners.delete(fn); }
    }
  }

  #onFrame(s: Session, kind: number, payload: Uint8Array): void {
    if (kind === FRAME.OUTPUT) {
      const at = s.info.end;
      s.info.end += payload.length;
      s.chunks.push({ at, bytes: payload });
      s.kept += payload.length;
      while (s.kept > RING_BYTES && s.chunks.length > 1) s.kept -= s.chunks.shift()!.bytes.length;
      this.#emit(s, { t: "out", at, bytes: payload });
    } else if (kind === FRAME.EXIT && payload.length === 4) {
      s.exitCode = new DataView(payload.buffer, payload.byteOffset, 4).getUint32(0, true) | 0;
    } else if (kind === FRAME.ERROR) {
      s.info.error = new TextDecoder().decode(payload).slice(0, 500);
    }
  }

  async #pump(s: Session): Promise<void> {
    const reader = s.proc.stdout.getReader();
    const frames = new FrameReader();
    // A program in the terminal that inherited the helper's stdout (an older helper, before lucid-pty made its stdio
    // non-inheritable) would keep this stream open after the helper is gone, and the exit would never be reported
    // (ADR-0801): once the helper has exited, what is left drains for a moment, then the stream is let go.
    void s.proc.exited.then(() => setTimeout(() => { reader.cancel().catch(() => {}); }, EXIT_DRAIN_MS), () => {});
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        for (const f of frames.push(value)) this.#onFrame(s, f.kind, f.payload);
      }
    } catch (e) {
      s.info.error ||= `The terminal helper sent something it should not have (${e instanceof Error ? e.message : String(e)}), so it was ended.`;
      s.proc.kill();
    }
    const status = await s.proc.exited.catch(() => -1);
    clearTimeout(s.killTimer ?? undefined);
    if (s.exitCode === null && !s.info.error && status !== 0) s.info.error = `The terminal helper ended unexpectedly (exit ${status}).`;
    s.info.status = "exited";
    s.info.code = s.exitCode;
    console.log(`[terminal] ${s.info.id} exited: code ${s.info.code ?? "none"}, helper ${status}, ${s.info.end} bytes of output${s.info.error ? `, ${s.info.error}` : ""}`);
    this.#audit({
      category: "exec", type: "exec_decision", decision: "allow", severity: "info", tool: "terminal", sessionId: s.info.id,
      reason: `${s.info.program.slice(0, 60)} exited, code ${s.info.code ?? "none"}, helper exit ${status}`,
    });
    this.#emit(s, { t: "exit", code: s.info.code, error: s.info.error });
    s.listeners.clear();
  }
}
