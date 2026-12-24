// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/omp_bin.ts - which omp binary do we actually run, and can we PROVE it runs?
//
// THE BUG THIS EXISTS FOR (v2.0.0, reported live): "Connect via OAuth" failed with
//   error: EPERM reading "C:\Program Files\LucidAgentIDE\resources\repo\node_modules\
//          @oh-my-pi\pi-coding-agent\dist\cli.js" Bun v1.3.14 (Windows x64)
//
// A packaged install ships omp inside the app's own directory, and on Windows that directory is
// ACL-protected (the same protection ADR-0261's boot gate exists to detect). The resolver accepted any
// candidate that merely EXISTED, so it handed the OAuth broker a path Bun then could not read, and the
// spawn died with Bun's own EPERM instead of producing a sign-in URL.
//
// `existsSync` was never the right question. A file can exist and still be unusable: unreadable under an
// ACL, a stale shim pointing at a package that has been removed, a zero-byte truncation, the wrong
// architecture. The only honest test of "can we run this" is to RUN it, which is the same doctrine as
// ADR-0261's write probe (probe the thing, do not infer it from a path) and ADR-0305's port handshake.
//
// This module holds the ORDER and the FALLBACK RULE as pure logic with the probe injected, so the decision
// is unit-tested without spawning anything. Three call sites had each grown their own copy of this resolver
// (dev.ts's OAuth broker, acp_backend.ts's chat session, agent_run.ts) and they had already drifted once:
// commit c2d8cf9 exists solely because the broker resolved a DIFFERENT omp than the model list. One
// resolver means that class of bug cannot come back.

import { accessSync, closeSync, constants, existsSync, openSync, readSync, realpathSync } from "node:fs";
import { basename, posix, win32 } from "node:path";
import { programPath } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { untestedRefusal } from "./omp_version.ts"; // P-GATE.2 (ADR-0853)
import { protectionRefusal } from "../harness/omp/protection_refusal.ts";
import { repoAsset, resolvedRepo, type RepoResolution } from "./repo_root.ts";
import { assertNoProjectValues, headLength, startBunfig, StartFolderError, startTsconfig } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)

/** Can this candidate actually be executed?
 *
 *  `true` it ran, `false` it ran and failed, `"timeout"` it did not answer in time. The third case is
 *  NOT a failure and P-OMP-BOOT.2 (ADR-0358) exists because collapsing it into one was an outage: the
 *  bundled omp is a shim over a 98 MB bun that JIT-loads a large cli.js, and on a cold, antivirus-scanned
 *  first launch on a low-power laptop that takes longer than a short probe allows. A timeout means "this
 *  machine is slow", never "this binary is missing".
 *
 *  `{ untested }` it runs, but LUCID was not tested with that version (P-GATE.2, ADR-0853): never started.
 *
 *  MUST NOT throw: a probe that throws is a probe that failed. */
export type OmpVerdict = boolean | "timeout" | { untested: string };
export type OmpRunProbe = (candidate: string) => OmpVerdict;

export interface OmpCandidateInput {
  /** LUCID_OMP_BIN, resolved by the Electron main process (bundled install, or an app-managed one). */
  envBin?: string | undefined;
  /** P-OMP-BOOT.1 (ADR-0357): absolute candidates the CALLER already knows about, probed after `envBin`
   *  and before the generic fallbacks. Electron main passes the packaged `resources/repo` shim, the
   *  app-managed userData install, and the platform bin dirs, which is how `runtime.ts:findOmp()` stops
   *  being a fourth, existence-based copy of this resolver. Blank entries are ignored. */
  installed?: (string | null | undefined)[];
  /** The user's home directory, for the `~/.bun/bin` fallback. */
  home: string;
  /** ".exe" on Windows, "" elsewhere. */
  exeSuffix: string;
  /** Path join, injected so this module needs no node:path and stays trivially testable cross-platform. */
  join: (...parts: string[]) => string;
  /** P-SEC.SPAWNPATH1 (ADR-0833): the omp on PATH as an ABSOLUTE path (exe_path.programPath: PATH's absolute
   *  entries only), or null when there is none. Omitted: looked up here. Never the bare name `omp`: the chosen
   *  binary is spawned with the agent's workspace as its working folder, and Windows searches that folder
   *  before PATH, so a bare `omp` would run an omp.exe the agent wrote there, outside the sandbox. */
  pathBin?: string | null;
}

/** The candidate order, most specific first. Pure. Exported for the test and for diagnostics: when every
 *  candidate fails a probe, the caller logs THIS list so the failure names what it tried. */
export function ompCandidates(i: OmpCandidateInput): string[] {
  const out: string[] = [];
  if (i.envBin && i.envBin.trim()) out.push(i.envBin.trim());
  for (const c of i.installed ?? []) if (c && c.trim()) out.push(c.trim());
  out.push(i.join(i.home, ".bun", "bin", `omp${i.exeSuffix}`));
  // PATH last: on a dev box this is usually the right omp anyway, and it is the one candidate that cannot be
  // an unreadable file inside a protected install directory. By its absolute path, never the bare name.
  const onPath = i.pathBin === undefined ? programPath("omp") : i.pathBin;
  if (onPath) out.push(onPath);
  return [...new Set(out)]; // main's `installed` can repeat envBin; probing the same path twice is waste
}

export interface OmpResolution {
  /** The binary to spawn, never the bare name `omp`. Never empty: the last candidate tried is the final
   *  fallback, so a caller always has something to try and the OS reports a missing binary in its own words. */
  bin: string;
  /** True when a probe actually CONFIRMED this binary runs. */
  proven: boolean;
  /** P-OMP-BOOT.2 (ADR-0358): nothing was proven, but a candidate TIMED OUT rather than failing, and
   *  `bin` is that candidate. The caller must treat this as "probably fine, machine is slow": use it,
   *  say so once, and NEVER show the it-is-missing diagnostic. Distinguishing this from `proven: false`
   *  is the whole fix: the old resolver counted a timeout as a rejection and fell through to the bare
   *  name, which on a packaged install is the one candidate guaranteed not to exist. */
  indeterminate?: boolean;
  /** Every candidate that was probed and REJECTED (ran and failed, or threw), in order. A timed-out
   *  candidate is deliberately NOT in here: it was never shown to be broken. */
  rejected: string[];
  /** Why no candidate was tried at all: LUCID's start folder could not be made (ADR-0858). `bin` is then empty. */
  reason?: string;
  /** Candidates that did not answer in time, in order. Reported so a slow machine is diagnosable. */
  timedOut: string[];
  /** The rejected candidates that run but are versions LUCID was not tested with, when there are any. */
  untested?: Untested[];
  /** P-GATE.2 (ADR-0853): set when no omp may be started because the ones that run are versions LUCID was not tested
   *  with. The text for the user; a caller throws it and never spawns `bin`. */
  refusal?: string;
}

/** The candidates of a LUCID whose own omp is in `repo`, for the engine and the launcher alike: the one LUCID_OMP_BIN
 *  names, LUCID's own (`node_modules/.bin`), the one in `~/.bun/bin`, the one on PATH. */
export function lucidOmpCandidates(env: Record<string, string | undefined>, repo: string, home: string, platform: string = process.platform): OmpCandidateInput {
  const exeSuffix = platform === "win32" ? ".exe" : "";
  const { join } = platform === "win32" ? win32 : posix;
  return { envBin: env.LUCID_OMP_BIN, installed: [join(repo, "node_modules", ".bin", `omp${exeSuffix}`)], home, exeSuffix, join, pathBin: programPath("omp", env, platform) };
}

/** Pick the first candidate that PROVABLY runs. Pure apart from the injected probe.
 *
 *  Order of preference when nothing is proven: the first candidate that TIMED OUT (it exists and was
 *  merely slow), then the bare name. Returning `proven: false` rather than throwing keeps the caller in
 *  charge of the message, because "omp is not installed or not on PATH" is a better thing for a user to
 *  read than an exception out of a resolver. */
export function resolveOmpBin(i: OmpCandidateInput, canRun: OmpRunProbe): OmpResolution {
  const candidates = ompCandidates(i);
  const rejected: string[] = [];
  const timedOut: string[] = [];
  const untested: Untested[] = [];
  for (const c of candidates) {
    let verdict: OmpVerdict = false;
    try { verdict = canRun(c); } catch { verdict = false; } // a throwing probe is a failed probe
    if (verdict === true) return { bin: c, proven: true, rejected, timedOut, ...named(untested) };
    note(c, verdict, rejected, timedOut, untested);
  }
  return unproven(rejected, timedOut, untested);
}

/** P-BOOTPERF.1 (ADR-pending): resolveOmpBin with an ASYNC probe. Same candidate order, same verdicts,
 *  same fallback rule. The engine needs it because the sync probe ran `omp --version` through
 *  Bun.spawnSync on the one event loop that serves every /api route: up to OMP_PROBE_TIMEOUT_MS per
 *  candidate on a cold, antivirus-scanned Windows launch, during which the workspace bar, the status
 *  probes and every other request simply waited. Pure apart from the injected probe. */
export async function resolveOmpBinAsync(i: OmpCandidateInput, canRun: (candidate: string) => Promise<OmpVerdict>): Promise<OmpResolution> {
  const rejected: string[] = [];
  const timedOut: string[] = [];
  const untested: Untested[] = [];
  for (const c of ompCandidates(i)) {
    let verdict: OmpVerdict = false;
    try { verdict = await canRun(c); } catch { verdict = false; } // a throwing probe is a failed probe
    if (verdict === true) return { bin: c, proven: true, rejected, timedOut, ...named(untested) };
    note(c, verdict, rejected, timedOut, untested);
  }
  return unproven(rejected, timedOut, untested);
}

type Untested = { bin: string; version: string };
const named = (untested: Untested[]): { untested?: Untested[] } => (untested.length ? { untested } : {});
function note(bin: string, verdict: Exclude<OmpVerdict, true>, rejected: string[], timedOut: string[], untested: Untested[]): void {
  if (verdict === "timeout") timedOut.push(bin); // slow, not broken: still a usable fallback
  else {
    rejected.push(bin);
    if (verdict) untested.push({ bin, version: verdict.untested });
  }
}

/** Nothing answered successfully. A candidate that timed out beats the rest. Otherwise the LAST candidate tried
 *  (the omp on PATH, else ~/.bun/bin/omp): an absolute path, so the spawn fails in the OS's own words naming it,
 *  and never the bare name a working folder could supply (P-SEC.SPAWNPATH1, ADR-0833). */
function unproven(rejected: string[], timedOut: string[], untested: Untested[]): OmpResolution {
  if (timedOut.length) return { bin: timedOut[0]!, proven: false, indeterminate: true, rejected, timedOut, ...named(untested) };
  return { bin: rejected[rejected.length - 1]!, proven: false, rejected, timedOut, ...named(untested), ...(untested.length ? { refusal: untestedRefusal(untested) } : {}) };
}

/** How long a capability probe may take before we call it INDETERMINATE rather than failed.
 *
 *  P-OMP-BOOT.2 (ADR-0358): this was 6000, and 6 seconds is simply not enough. The bundled omp is a shim
 *  that execs a 98 MB bun which then loads a large cli.js; measured warm on a desktop it answers in about
 *  1.2 s, but on a cold first launch after an upgrade, with a real-time antivirus scanner reading both
 *  files for the first time, on a 15 W mobile CPU, it exceeds 6 s often enough that the reporting user's
 *  engine log shows 10 of 21 boots deciding omp was unrunnable, from an install where it plainly worked
 *  on the other 11. Raised to 30 s because this is a ONE-OFF cost on an otherwise dead launch, and
 *  because a timeout no longer condemns the candidate anyway. */
export const OMP_PROBE_TIMEOUT_MS = 30_000;

/** Interpret a Bun.spawnSync result. Bun reports a timeout by killing the child, so there is no exit
 *  code and a signal is present; newer Bun also sets `exitedDueToTimeout`, preferred when available.
 *
 *  TRADEOFF: a child that dies on a SIGNAL for a real reason (a segfaulting omp) also reads as a timeout
 *  here. That is deliberate and safe in this direction: the cost is that we try to use a binary that
 *  will fail loudly at the real spawn, which is strictly better than the old behavior of silently
 *  substituting a bare `omp` that does not exist at all. */
export function bunProbeVerdict(r: { exitCode?: number | null; signalCode?: string | null; exitedDueToTimeout?: boolean }): boolean | "timeout" {
  if (r.exitedDueToTimeout === true) return "timeout";
  if (r.exitCode === 0) return true;
  if ((r.exitCode === null || r.exitCode === undefined) && r.signalCode) return "timeout";
  return false;
}

/** Same rule for node's child_process.spawnSync, which reports a timeout as `signal` set (SIGTERM) and
 *  `status` null, or as an ETIMEDOUT error. Used by the Electron main process, which has no Bun.
 *
 *  `error` is typed as `Error & { code?: string }` (node's ErrnoException shape) rather than a bare
 *  `{ code?: string }`: a structural type with only optional members has nothing in common with `Error`,
 *  so passing a real `SpawnSyncReturns` at the call site was rejected outright. */
export function nodeProbeVerdict(r: { status?: number | null; signal?: string | null; error?: (Error & { code?: string }) | null }): boolean | "timeout" {
  if (r.error?.code === "ETIMEDOUT") return "timeout";
  if (r.status === 0) return true;
  if ((r.status === null || r.status === undefined) && r.signal) return "timeout";
  return false;
}

// ── P-OMP-BOOT.1 (ADR-0357): saying it ONCE, loudly, instead of a stack per UI poll ──────────────────
//
// The reported v2.2.0 outage: turns died on roughly half of all launches, and the engine log carried
// 192 identical ten-line stack traces, one per `/api/commands` and `/api/modes` poll, all of them the
// same `acp: agent process failed to start: Executable not found in $PATH: "omp"`. Nothing was shown in
// the UI, so the one fact that mattered was the least visible thing in the file. (An earlier draft of
// this comment said "ten days in which every turn died"; the log says 10 of 21 boots. See ADR-0358.)

/** Is this the known "omp cannot be started" failure, rather than a real internal error? Pure, and
 *  deliberately matched on the message TEXT because it arrives from three different layers (Bun's spawn,
 *  node's uv_spawn, our own ACP `die`) and none of them carries a code we control.
 *
 *  A FALSE POSITIVE here is worse than the log spam it prevents: it would hide a genuine internal error
 *  behind a reassuring "omp cannot start" and suppress its stack. So the errno clause demands a
 *  reference to the omp EXECUTABLE itself (the `.bin/omp` shim) or to the package the shim launches, and
 *  not merely the substring "omp". A first pass used `\bomp\b`, which matches `.omp` in
 *  `~/.omp/agent/agent.db` (a `.` is a word boundary), so every EPERM on the user's own config directory
 *  classified as a spawn failure. The test for that case is what caught it. */
export function isOmpSpawnFailure(e: unknown): boolean {
  const msg = e instanceof Error ? `${e.message}` : typeof e === "string" ? e : "";
  if (!msg) return false;
  if (/agent process failed to start/i.test(msg)) return true;
  if (/Executable not found in \$PATH/i.test(msg)) return true;
  // `.bin/omp` (the bundled shim) or `bin/omp` (~/.bun/bin/omp, a PATH dir): the resolver's all-fail answer is
  // now the last absolute candidate rather than the bare name (P-SEC.SPAWNPATH1), so its ENOENT names one of these.
  const namesOmpBinary = /[\\/]\.?bin[\\/]omp(\.exe)?\b/i.test(msg) || /pi-coding-agent/i.test(msg);
  return namesOmpBinary && /\b(ENOENT|EPERM|EACCES)\b/.test(msg);
}

/** The user-facing report for "no omp could be started", built from the resolution that failed. Pure so
 *  the wording is tested rather than eyeballed; Electron main shows it with `dialog.showErrorBox` and the
 *  engine prints `detail` at boot. NAMES every path tried, because the field report for the v2.0.0 EPERM
 *  bug lacked exactly that and cost a diagnosis cycle. */
export function ompUnavailableReport(r: OmpResolution): { title: string; detail: string } {
  const title = "LUCID cannot start its agent";
  if (r.refusal) return { title, detail: r.refusal };
  if (r.reason) return { title, detail: `${r.reason}\n\nCheck that you own this folder and can write to it, then restart LUCID.` };
  return {
    title,
    detail: [
      "The omp agent could not be started, so no model can run. LUCID is otherwise fine: this is the one",
      "missing piece.",
      "",
      "Tried, in order:",
      ...r.rejected.map((c, n) => `  ${n + 1}. ${c}`),
      "",
      "The bundled agent is a shim that needs the bundled `bun` runtime beside it. If this install was",
      "unpacked by hand, run from a temp folder, or had its resources directory pruned, reinstall from the",
      "official installer. Otherwise install bun (https://bun.sh) and restart LUCID.",
    ].join("\n"),
  };
}

// ── ADR-0838 (issue #894): Bun never loads the workspace's bunfig.toml or dotenv files into omp ──────────────────

/** What ompLaunchArgv reads, injected so the rule is tested without a real install. */
export interface OmpLaunchDeps {
  /** The Bun runtime LUCID ships (LUCID_BUN_BIN, an absolute path), or undefined. */
  bun: string | undefined;
  platform: string;
  /** Up to the first 512 bytes of a file, or null when it cannot be read. */
  readHead(p: string): Uint8Array | null;
  /** The resolved target of a link, or null. */
  realpath(p: string): string | null;
  exists(p: string): boolean;
  /** LUCID's empty bunfig.toml (start_folder.ts startBunfig). */
  config: string;
  /** Further flags for Bun, after the isolation flags. */
  flags?: readonly string[];
}

/** Bun's flags that keep a process from reading the working folder's bunfig.toml and dotenv files. `config`: LUCID's
 *  empty bunfig.toml (start_folder.ts startBunfig). Bun does not start when that file is missing. */
export const bunIsolation = (config: string): string[] => [`--config=${config}`, "--no-env-file"];

/** P-SEC.STARTFOLDER1 (ADR-0858): Bun's flags for a LUCID script that starts in the user's folder: none of that folder's
 *  bunfig.toml, dotenv files and tsconfig.json is read. */
export const bunFlags = (): string[] => [...bunIsolation(startBunfig()), `--tsconfig-override=${startTsconfig()}`];

/** P-SEC.STARTFOLDER1 (ADR-0858): from now on, a bun this process starts on `script` (a program re-entering itself) gets `flags`. */
export function flagStartsOf(script: string, flags: readonly string[]): void {
  const real = (p: unknown): unknown => { try { return typeof p === "string" ? realpathSync(p) : p; } catch { return p; } };
  const entry = real(script);
  const flagged = (cmd: unknown): unknown => Array.isArray(cmd) && cmd[0] === process.execPath && real(cmd[1]) === entry ? [cmd[0], ...flags, ...cmd.slice(1)] : cmd;
  for (const name of ["spawn", "spawnSync"] as const) {
    const start = Bun[name] as (...a: unknown[]) => unknown;
    Object.assign(Bun, { [name]: (first: unknown, ...rest: unknown[]) => Array.isArray(first) ? start(flagged(first), ...rest)
      : start(first && typeof first === "object" && "cmd" in first ? { ...first, cmd: flagged(first.cmd) } : first, ...rest) });
  }
}

/** The script a Bun shim for omp runs, or null. Windows: `<dir>\bin\omp.exe` beside `omp.bunx`, whose UTF-16LE text
 *  starts with the script's path relative to `<dir>`, a closing quote, a NUL, then the runtime's name (`bun`). POSIX:
 *  `.bin/omp` links to (or is a copy of) the package's `dist/cli.js`, a script with a bun shebang. */
function ompShimScript(bin: string, d: OmpLaunchDeps): string | null {
  if (d.platform === "win32") {
    if (!/\.exe$/i.test(bin)) return null;
    const bytes = d.readHead(bin.replace(/\.exe$/i, ".bunx"));
    if (!bytes) return null;
    const m = /^([^"\0]+)"\0bun\b/.exec(Buffer.from(bytes).toString("utf16le"));
    if (!m) return null;
    const script = win32.resolve(win32.dirname(win32.dirname(bin)), m[1]!);
    return /\.(c|m)?js$/i.test(script) && d.exists(script) ? script : null;
  }
  const target = d.realpath(bin) ?? bin;
  const head = d.readHead(target);
  return head && /^#!\/usr\/bin\/env bun\s/.test(new TextDecoder().decode(head.subarray(0, 64))) ? target : null;
}

/** Throws when LUCID's folder has no security gate. Without that file a compiled engine does not find its folder either
 *  (repo_root.ts), so this comes before every other file of LUCID's. */
export function assertGateOnDisk(repo: Pick<RepoResolution, "proven"> = resolvedRepo()): void {
  if (!repo.proven) throw new StartFolderError(protectionRefusal(["security_extension"]));
}

/** ompLaunchArgv on this machine. `bun` defaults to LUCID's bundled Bun (LUCID_BUN_BIN), else the Bun running this
 *  process. */
export function ompLaunch(bin: string, bun: string | undefined = process.env.LUCID_BUN_BIN || (/^bun(\.exe)?$/i.test(basename(process.execPath)) ? process.execPath : undefined)): string[] {
  const preload = repoAsset("harness", "omp", "start_preload.ts");
  const argv = ompLaunchArgv(bin, {
    bun,
    platform: process.platform,
    readHead: (p) => {
      let fd: number | undefined;
      try {
        fd = openSync(p, "r");
        const buf = new Uint8Array(512);
        return buf.subarray(0, readSync(fd, buf, 0, 512, 0));
      } catch { return null; } finally { if (fd !== undefined) closeSync(fd); }
    },
    realpath: (p) => { try { return realpathSync(p); } catch { return null; } },
    exists: existsSync,
    config: startBunfig(),
    // ADR-0858: no tsconfig.json of the workspace in omp's worker threads; start_preload.ts covers what omp starts of itself.
    flags: [`--tsconfig-override=${startTsconfig()}`, "--preload", preload],
  });
  if (argv.length > 1) for (const [file, mode] of [[preload, constants.R_OK], ...(process.platform === "win32" ? [] : [[repoAsset("harness", "omp", "omp_bun"), constants.X_OK]])] as [string, number][]) {
    try { accessSync(file, mode); } catch { throw new StartFolderError(`omp was not started. Install LUCID again: its file ${file} is missing or cannot be used.`); }
  }
  return argv;
}

/** ompLaunch for a session in `workspace`. A launcher that does not start on LUCID's Bun reads the workspace's env files. */
export function ompSessionLaunch(bin: string, workspace: string, env: Record<string, string | undefined> = process.env, bun?: string): string[] {
  assertGateOnDisk();
  const argv = ompLaunch(bin, bun);
  if (argv.length === 1) assertNoProjectValues(workspace, env);
  return argv;
}

/**
 * The argv that starts omp (its launcher arguments follow). omp is installed as a Bun shim that runs `bun <cli.js>` in
 * omp's working folder, the agent's workspace, and Bun then loads that folder's `bunfig.toml` (a `preload` runs the
 * workspace's code inside omp, before any LUCID extension and with the session's secrets in its environment) and its
 * dotenv files. A shim cannot pass Bun flags, and BUN_OPTIONS would reach every program the agent starts (omp keeps
 * the other BUN_OPTIONS flags for its tool children), so LUCID runs `<bun> --config=<LUCID's empty bunfig.toml> --no-env-file
 * <cli.js>` itself. omp still reads the workspace's `.env` on purpose (it fills only unset names); with
 * `--no-env-file` omp knows its launch environment and strips those values from its tool shells exactly.
 * A launcher it cannot read this way (no bundled Bun, not a Bun shim, a test double) starts as before: `[bin]`. Pure.
 */
export function ompLaunchArgv(bin: string, d: OmpLaunchDeps): string[] {
  const p = d.platform === "win32" ? win32 : posix;
  if (!d.bun || !p.isAbsolute(d.bun) || !d.exists(d.bun)) return [bin];
  const script = ompShimScript(bin, d);
  return script ? [d.bun, ...bunIsolation(d.config), ...(d.flags ?? []), script] : [bin];
}

/** The omp entry in a launch argv (the script after Bun's flags, else the launcher itself): what the sandbox grants
 *  read access for, and what a lane runtime copy maps. */
export function ompEntryOf(argv: readonly string[]): string {
  return argv[ompHeadLength(argv) - 1]!;
}

/** How many leading argv entries start omp: Bun, its flags and the script, or 1 for a launcher run as is. */
export function ompHeadLength(argv: readonly string[]): number {
  return 1 + headLength(argv.slice(1));
}
