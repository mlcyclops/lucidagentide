// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_client.ts
//
// TS side of the scanner IPC contract (ADR-0002). Spawns the pure Python
// scanner sidecar and speaks newline-delimited JSON over stdin/stdout.
//
// FAIL-CLOSED LAW (CLAUDE.md #3): every way of NOT getting a valid scan result
// -- dead process, malformed response, timeout, missing id -- surfaces here as a
// thrown `ScanUnavailableError`. This module never returns "no findings" to mean
// "couldn't scan". The GATE that consumes this (gate.ts) maps the throw to BLOCK.
//
// The sidecar is invoked via the project venv's Python directly (no runtime `uv`
// on PATH required); override with env SCANNER_PYTHON if needed.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join, dirname } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import type { Finding } from "../contracts.ts";
// P-PACKSCAN.1 (ADR-0368): the ONE probed repo root (ADR-0356). Same import direction the launcher
// already uses (harness/launcher/lucid_acp.ts imports it too), so this adds no new coupling.
import { repoAsset } from "../../desktop/repo_root.ts";
import { programPath } from "../../desktop/exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { ScannerBeside, type BesideOptions, type PythonScanner } from "./scanner_beside.ts"; // ADR-R008

const HERE = dirname(fileURLToPath(import.meta.url));

/** Where the Python sidecar lives on disk.
 *
 *  LUCID_SCANNER_DIR is the explicit override the standalone launcher sets (`lucid_acp.ts`), and it
 *  wins when it holds `server.py`. Read LAZILY, never as a module-level const: the launcher sets it in
 *  main() AFTER this module is imported, so a const would capture the stale value.
 *
 *  P-PACKSCAN.1 (ADR-0368): the FALLBACK is now the PROBED repo root, not `join(HERE, "..", "..")`.
 *  This is the third appearance of the ADR-0356 bug. `HERE` comes from `import.meta.url`, which a
 *  `bun build --compile` binary VIRTUALIZES to `B:\~BUN\root`, so the old fallback resolved to
 *  `B:\~BUN\scanner-sidecar`, a path in no filesystem. The launcher was immune because it sets the env
 *  explicitly; the packaged desktop ENGINE (`bin/lucid-engine`, also a compiled binary, ADR-0260) never
 *  set it, so on every packaged install the engine's ScannerClient spawned `python server.py` with a
 *  nonexistent cwd, the child died instantly, and EVERY engine-side scan failed closed. The visible
 *  symptom was a KG Pack import refusing with `page "..." flagged: fail-closed: scan unavailable
 *  (scanner not running)`, which reads like a malicious pack and was in fact a missing directory.
 *
 *  Still fail-closed either way: an unresolvable dir makes the scan THROW, never pass. The probe only
 *  changes whether a correct install can find a sidecar that is sitting right there.
 *
 *  P-SCANLIVE.2 (ADR-0604): the override wins only when it holds `server.py`. See chooseSidecarDir. */
export function resolveSidecarDir(): SidecarDir {
  return chooseSidecarDir(process.env.LUCID_SCANNER_DIR, repoAsset("scanner-sidecar"), (d) => existsSync(join(d, "server.py")));
}

/** Where cargo puts the Rust scanner of this install (ADR-R008). */
export function besideProgram(): string {
  return repoAsset("native", "lucid-scanner", "target", "release", process.platform === "win32" ? "lucid-scanner.exe" : "lucid-scanner");
}

/** Which directory the sidecar is spawned from, where that came from, and whether it can run at all. */
export interface SidecarDir {
  dir: string;
  /** `env`: LUCID_SCANNER_DIR. `probe`: the probed repo root's `scanner-sidecar`. */
  source: "env" | "probe";
  /** False when `dir` has no `server.py`: nothing is spawned and every scan fails closed. */
  usable: boolean;
  /** Why the other candidate lost or why nothing is usable; empty when the plain choice won. */
  note: string;
}

/** P-SCANLIVE.2 (ADR-0604): pick the sidecar directory. Pure apart from the injected `hasServer`.
 *
 *  LUCID_SCANNER_DIR used to win whenever it was set. A user-level value left over from an older
 *  install or a deleted worktree then pointed every engine and lane at a directory with no sidecar,
 *  the spawn died, and every tool call was blocked with nothing saying why (#631). Now:
 *  1. an override that holds `server.py` wins (the launcher sets it for its own child, `lucid_acp.ts`
 *     resolveScannerEnv, and that value always names a real sidecar);
 *  2. an override without `server.py` cannot run, so the probed directory wins if IT holds one, and
 *     `note` says the override was ignored;
 *  3. with neither usable the result is `usable: false` and `note` names every directory tried. The
 *     client then spawns nothing and every scan THROWS with that note: still fail-closed, now with a
 *     reason. */
export function chooseSidecarDir(override: string | undefined, probed: string, hasServer: (dir: string) => boolean): SidecarDir {
  const explicit = (override ?? "").trim();
  if (explicit && hasServer(explicit)) return { dir: explicit, source: "env", usable: true, note: "" };
  const probeOk = hasServer(probed);
  if (!explicit) {
    return probeOk
      ? { dir: probed, source: "probe", usable: true, note: "" }
      : { dir: probed, source: "probe", usable: false, note: `no server.py in the probed ${probed} (LUCID_SCANNER_DIR is not set)` };
  }
  if (probeOk) {
    return { dir: probed, source: "probe", usable: true, note: `LUCID_SCANNER_DIR ${explicit} has no server.py, ignored; using the probed ${probed}` };
  }
  return { dir: explicit, source: "env", usable: false, note: `no server.py in LUCID_SCANNER_DIR ${explicit} nor in the probed ${probed}` };
}

export interface ScanResponse {
  id: string;
  findings: Finding[];
  scanner_version: string;
}

/** P-SCANLIVE.3 (ADR-0605): what `instanceof ScanUnavailableError` checks. omp evaluates an extension's
 *  module graph again for every session, while the extensions share the one client the first evaluation
 *  built (harness/omp/shared_scanner.ts), so the client that throws and the code that catches can hold
 *  different copies of this class. A registry symbol is the same in every evaluation; the class is not. */
const SCAN_UNAVAILABLE = Symbol.for("lucid.scanner.ScanUnavailableError");

/** Thrown for ANY failure to obtain a valid scan result. The gate treats this
 *  as block/quarantine. Never swallow it into a "safe" path. */
export class ScanUnavailableError extends Error {
  constructor(
    message: string,
    readonly cause?: unknown,
    /** True when the scanner answered, with an error or a broken reply; false when no answer came. */
    readonly answered = false,
  ) {
    super(message);
    this.name = "ScanUnavailableError";
    Object.defineProperty(this, SCAN_UNAVAILABLE, { value: true });
  }

  static [Symbol.hasInstance](value: unknown): value is ScanUnavailableError {
    return typeof value === "object" && value !== null && Reflect.get(value, SCAN_UNAVAILABLE) === true;
  }
}

function resolvePython(dir: string): string | null {
  if (process.env.SCANNER_PYTHON) return process.env.SCANNER_PYTHON;
  const win = join(dir, ".venv", "Scripts", "python.exe");
  const posix = join(dir, ".venv", "bin", "python");
  if (existsSync(win)) return win;
  if (existsSync(posix)) return posix;
  // Last resort, and on POSIX it used to be the bare name `python`, which modern Linux does not ship:
  // Ubuntu 24.04 provides `python3` only (no python-is-python3 by default), so the spawn failed
  // instantly and the gate reported "scanner stdin not writable" (P-SCANPY.1 / ADR-0366). `python3` is
  // the correct name to ask for; a caller that needs a specific interpreter sets SCANNER_PYTHON, and
  // the packaged launcher now always does (harness/launcher/lucid_acp.ts scannerPythonCandidates).
  // P-SEC.SPAWNPATH1 (ADR-0833): by its absolute PATH location, never the bare name (the `lucid` launcher's
  // working folder is usually the project, and Windows looks there first). Null: none installed.
  return programPath(process.platform === "win32" ? "python" : "python3");
}

/** What the scanner's Python inherits: the search path, the home and temp folders, the system root and
 *  locale on Windows and POSIX, and SCANNER_* settings. Names compare without regard to case (Windows). */
const SCANNER_ENV = /^(PATH|HOME|USERPROFILE|HOMEDRIVE|HOMEPATH|SYSTEMROOT|WINDIR|TEMP|TMP|TMPDIR|LANG|LC_[A-Z]+|SCANNER_[A-Z0-9_]+)$/i;

/** How the scanner's Python is started. `-E -s`: no PYTHON* variables and no user site folder, so the
 *  user's Python settings cannot change which modules the scanner loads; `-B`: no __pycache__ beside
 *  server.py (in a packaged build that folder is the install folder, P-UPDATE.2). Not `-I` or `-P`: they
 *  drop the script's folder from sys.path, and server.py imports scanner.py from it. The working folder
 *  is the sidecar folder, never the workspace. */
export function scannerSpawnSpec(py: string, dir: string, env: NodeJS.ProcessEnv, platform: string): {
  cmd: string; args: string[]; options: { cwd: string; env: Record<string, string>; stdio: ["pipe", "pipe", "pipe"] };
} {
  const own: Record<string, string> = {};
  for (const [k, v] of Object.entries(env)) {
    if (v === undefined || !SCANNER_ENV.test(k)) continue;
    if (platform !== "win32" && /^(USERPROFILE|HOMEDRIVE|HOMEPATH|SYSTEMROOT|WINDIR|TEMP|TMP)$/i.test(k)) continue;
    own[k] = v;
  }
  return { cmd: py, args: ["-E", "-s", "-B", "server.py"], options: { cwd: dir, env: own, stdio: ["pipe", "pipe", "pipe"] } };
}

/** One scan worth waiting for, the first of an import or one that got no answer before: a sidecar that just
 *  ended is started again after its pause, and the answer may take `timeoutMs`. Aborting `signal` gives the
 *  wait up and leaves the sidecar running. */
export interface ScanWait {
  timeoutMs: number;
  signal?: AbortSignal;
}

interface Pending {
  resolve: (r: ScanResponse) => void;
  reject: (e: unknown) => void;
  timer: ReturnType<typeof setTimeout>;
}

/** Reported when the sidecar ends without `stop()`: why it ended, the tail of its stderr, and how
 *  long until the next scan may respawn it. */
export interface ScannerExit {
  reason: string;
  stderrTail: string;
  restartInMs: number;
}

const STDERR_TAIL_CHARS = 2000;
const RESPAWN_BACKOFF_MIN_MS = 500;
const RESPAWN_BACKOFF_MAX_MS = 30_000;

/** P-SCANLIVE.1 (ADR-0571): a sidecar that dies on its own is RESPAWNED by the next scan, after a
 *  backoff that doubles while it keeps dying and resets on the first good response. Before this, a
 *  sidecar killed from outside (an installer closing every python.exe, AV, OOM) left the client dead
 *  for the life of the process: every later tool call failed closed with "scanner not running" and
 *  only restarting the app recovered it. Fail-closed is unchanged: the requests in flight when it
 *  dies are rejected, a scan during the backoff is rejected, and a respawn that cannot start rejects.
 *  `stop()` is terminal: a stopped client never respawns itself. */
export class ScannerClient {
  #proc: ReturnType<typeof spawn> | undefined;
  #pending = new Map<string, Pending>();
  #buf = "";
  #seq = 0;
  #alive = false;
  #timeoutMs: number;
  #onExit: ((e: ScannerExit) => void) | undefined;
  /** Set when the sidecar ended without stop(): the next scan may respawn it. */
  #crashed = false;
  #lastExit = "";
  #restartAt = 0;
  #backoffMs = 0;
  #stderrTail = "";
  /** Ends the running sidecar's part in this client; set by start(). */
  #die: ((why: string) => void) | undefined;
  #resolveDir: () => SidecarDir;
  #sidecar: SidecarDir | undefined;
  /** ADR-R008: the Rust scanner, compared and never obeyed. Undefined unless set. */
  #beside: ScannerBeside | undefined;
  /** The interpreter and folder the running sidecar was started with. */
  #python: PythonScanner = { program: "", dir: "" };

  /** `resolveDir` defaults to resolveSidecarDir; injectable so a test can make no directory usable.
   *  `beside` is off unless LUCID_SCANNER_BESIDE is "1"; the program is then the one cargo builds in
   *  native/lucid-scanner of this install. The variable is a switch and never names a program. */
  constructor(opts: { timeoutMs?: number; onExit?: (e: ScannerExit) => void; resolveDir?: () => SidecarDir; beside?: BesideOptions } = {}) {
    this.#timeoutMs = opts.timeoutMs ?? 5000;
    this.#onExit = opts.onExit;
    this.#resolveDir = opts.resolveDir ?? resolveSidecarDir;
    const beside = opts.beside ?? (process.env.LUCID_SCANNER_BESIDE === "1" ? { command: [besideProgram()] } : undefined);
    if (beside) this.#beside = new ScannerBeside({ timeoutMs: this.#timeoutMs, ...beside });
  }

  /** True when a second scanner is asked too (ADR-R008). */
  get comparing(): boolean {
    return this.#beside !== undefined;
  }

  get alive(): boolean {
    return this.#alive;
  }

  /** The directory the last start() chose, its source and any note; undefined before the first start. */
  get sidecar(): SidecarDir | undefined {
    return this.#sidecar;
  }

  /** The running sidecar's pid, for diagnostics; undefined when none is running. */
  get pid(): number | undefined {
    return this.#proc?.pid;
  }

  start(): void {
    if (this.#proc) return;
    this.#crashed = false;
    this.#buf = "";
    this.#stderrTail = "";
    const sidecar = this.#resolveDir();
    this.#sidecar = sidecar;
    // P-SCANLIVE.2 (ADR-0604): no server.py anywhere means nothing to spawn. Fail closed exactly like a
    // sidecar that died on start (a later scan retries after the backoff), but with the directories
    // named, so the block and the onExit notice say why instead of a bare exit code.
    if (!sidecar.usable) {
      this.#crash(`not started: ${sidecar.note}`);
      return;
    }
    const py = resolvePython(sidecar.dir);
    if (!py) {
      this.#crash("not started: no Python found (set SCANNER_PYTHON, or create scanner-sidecar/.venv)");
      return;
    }
    this.#python = { program: py, dir: sidecar.dir };
    const spec = scannerSpawnSpec(py, sidecar.dir, process.env, process.platform);
    const proc = spawn(spec.cmd, spec.args, spec.options);
    this.#proc = proc;
    this.#alive = true;

    proc.stdout.setEncoding("utf8");
    proc.stdout.on("data", (chunk: string) => {
      if (this.#proc === proc) this.#onData(chunk);
    });
    // Drain stderr: an unread pipe fills and blocks the sidecar's next write, which hangs every scan.
    // The tail goes into the exit report, the only record of why a sidecar died.
    proc.stderr.setEncoding("utf8");
    proc.stderr.on("data", (chunk: string) => {
      if (this.#proc === proc) this.#stderrTail = (this.#stderrTail + chunk).slice(-STDERR_TAIL_CHARS);
    });

    // Death of the sidecar fails every in-flight request closed. Only the CURRENT process may do this:
    // the exit of one already replaced (stop() then start(), or a respawn) must not touch its successor.
    const die = (why: string) => {
      if (this.#proc !== proc) return;
      this.#proc = undefined;
      this.#alive = false;
      // Close our end: on Windows a venv python.exe is a launcher, and a killed launcher can leave the
      // real interpreter running on the inherited pipe until it reads EOF.
      proc.stdin?.destroy();
      this.#crash(why);
    };
    this.#die = die;
    proc.on("exit", (code, signal) => die(`exited code=${code} signal=${signal}`));
    proc.on("error", (e) => die(`spawn error: ${String(e)}`));
    // A pipe that breaks (EPIPE while a scan is written, a closed stream) ends this sidecar: every waiting
    // scan is refused now and the gate's process carries on; the next scan starts a new sidecar.
    for (const stream of [proc.stdin, proc.stdout, proc.stderr]) {
      stream.on("error", (e) => {
        if (this.#proc === proc) { die(`pipe error: ${String(e)}`); proc.kill("SIGKILL"); }
      });
    }
  }

  /** No sidecar is running: reject everything in flight, record why, schedule the respawn backoff and
   *  report it through onExit. */
  #crash(reason: string): void {
    const err = new ScanUnavailableError(`scanner sidecar unavailable: ${reason}`);
    for (const [, p] of this.#pending) {
      clearTimeout(p.timer);
      p.reject(err);
    }
    this.#pending.clear();
    this.#crashed = true;
    this.#lastExit = reason;
    this.#backoffMs = Math.min(Math.max(this.#backoffMs * 2, RESPAWN_BACKOFF_MIN_MS), RESPAWN_BACKOFF_MAX_MS);
    this.#restartAt = Date.now() + this.#backoffMs;
    try {
      this.#onExit?.({ reason, stderrTail: this.#stderrTail.trim(), restartInMs: this.#backoffMs });
    } catch { /* a reporting failure never changes the outcome: the requests are already rejected */ }
  }

  #onData(chunk: string): void {
    this.#buf += chunk;
    let nl: number;
    while ((nl = this.#buf.indexOf("\n")) >= 0) {
      const line = this.#buf.slice(0, nl).trim();
      this.#buf = this.#buf.slice(nl + 1);
      if (!line) continue;
      this.#dispatch(line);
    }
  }

  #dispatch(line: string): void {
    let resp: unknown;
    try {
      resp = JSON.parse(line);
    } catch {
      return; // unparseable line -> pending requests will time out -> fail closed
    }
    if (typeof resp !== "object" || resp === null) return;
    const r = resp as Record<string, unknown>;
    const id = typeof r.id === "string" ? r.id : undefined;
    if (!id) return; // no id to correlate -> requests time out -> fail closed
    const pending = this.#pending.get(id);
    if (!pending) return;
    this.#pending.delete(id);
    clearTimeout(pending.timer);

    if ("error" in r) {
      pending.reject(new ScanUnavailableError(`scanner error: ${String(r.error)}`, undefined, true));
      return;
    }
    if (!Array.isArray(r.findings) || typeof r.scanner_version !== "string") {
      pending.reject(new ScanUnavailableError("malformed scan response", undefined, true));
      return;
    }
    this.#backoffMs = 0; // a sidecar that answers is healthy: the next death starts the backoff over
    pending.resolve({
      id,
      findings: r.findings as Finding[],
      scanner_version: r.scanner_version,
    });
  }

  /** A scan timed out: the sidecar is hung or still busy with an oversized request, and every request
   *  queued behind it would time out too. Kill it and count it as gone at once, not when its exit is
   *  heard of: those are rejected, and a scan asked right now waits for a fresh one. */
  #killHung(timeoutMs: number): void {
    const proc = this.#proc;
    if (!proc) return;
    proc.kill("SIGKILL");
    this.#die?.(`no response within ${timeoutMs}ms, killed`);
  }

  /** Scan text. Resolves with findings on success; REJECTS (fail-closed) on any
   *  inability to obtain a valid result. */
  scan(text: string, policy?: Record<string, unknown>, wait?: ScanWait): Promise<ScanResponse> {
    const signal = wait?.signal;
    const cancelled = () => new ScanUnavailableError("scan cancelled");
    if (signal?.aborted) return Promise.reject(cancelled());
    const pause = wait && this.#crashed ? Math.min(this.#restartAt - Date.now(), wait.timeoutMs) : 0;
    if (wait && pause > 0) {
      const rest = { timeoutMs: wait.timeoutMs - pause, signal };
      return delay(pause, undefined, { signal }).then(() => this.scan(text, policy, rest), () => Promise.reject(cancelled()));
    }
    const timeoutMs = wait?.timeoutMs ?? this.#timeoutMs;
    if (!this.#alive && this.#crashed && Date.now() >= this.#restartAt) this.start();
    if (!this.#proc || !this.#alive) {
      const why = this.#crashed ? `scanner not running (last exit: ${this.#lastExit}; restart pending)` : "scanner not running";
      return Promise.reject(new ScanUnavailableError(why));
    }
    const id = `s${++this.#seq}`;
    const payload = JSON.stringify({ id, text, policy: policy ?? {} }) + "\n";

    const answer = new Promise<ScanResponse>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.#pending.delete(id);
        reject(new ScanUnavailableError(`scan timeout after ${timeoutMs}ms`));
        this.#killHung(timeoutMs);
      }, timeoutMs);
      this.#pending.set(id, { resolve, reject, timer });
      signal?.addEventListener("abort", () => {
        clearTimeout(timer);
        if (this.#pending.delete(id)) reject(cancelled());
      }, { once: true });

      const stdin = this.#proc?.stdin;
      if (!stdin || !stdin.writable) {
        clearTimeout(timer);
        this.#pending.delete(id);
        reject(new ScanUnavailableError("scanner stdin not writable"));
        return;
      }
      stdin.write(payload, (err) => {
        if (err) {
          clearTimeout(timer);
          this.#pending.delete(id);
          reject(new ScanUnavailableError("write to scanner failed", err));
        }
      });
    });
    // Not awaited: the caller's answer is Python's, at Python's time.
    this.#beside?.observe(id, payload, text, answer, this.#python);
    return answer;
  }

  /** Terminal: the sidecar is killed and never respawned by scan(); only an explicit start() revives it. */
  stop(): void {
    this.#alive = false;
    this.#crashed = false;
    this.#proc?.kill("SIGKILL");
    this.#proc = undefined;
    this.#beside?.stop();
  }
}
