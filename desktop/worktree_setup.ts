// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/worktree_setup.ts - P-WTSETUP.1 (ADR-0787): setup commands that run in a lane's new git worktree.
//
// WHY. A lane worktree (lane_worktree.ts) is a clean checkout: dependencies, generated files and local tools are
// missing until something recreates them, so the agent's first build fails or the agent spends its turn on
// `bun install`. The user can now say, per repository, which commands prepare a fresh worktree.
//
// TWO SOURCES, one list. (1) Settings, Repository: commands the user typed in LUCID. Saving them is the user's own
// act, so they need no further approval. (2) The repository's own `.lucid/worktree-setup.json` (`{"commands":
// [...]}`), read from the MAIN checkout. That file is untrusted code execution: anyone who can push to the repo
// can put a command in it. It runs only when the user approved that EXACT list for that repository: the approval
// stores a sha256 of the list, and any change to the list (a command added, removed, reordered or edited) makes
// the hash differ, so the list needs approval again. Approval happens only on a UI-token route.
//
// ALL OR NOTHING. A repository list that is unapproved, changed or malformed BLOCKS the whole setup (the Settings
// commands do not run either), so a lane is never left half prepared without saying so. The lane is kept, the
// block is shown on its card and in Settings, and Retry runs the plan again after the user approves.
//
// CONTAINMENT, the same as the lane's own shell commands. A lane is a gated omp child (acp_backend.fleetLaneArgv)
// whose shell commands run in the lane's cwd with the lane's env overlay (workspace vault secrets, the git PATH
// overlay) after the in-process security gate scanned the command text, fail-closed, and whose output reaches the
// model only through the vault redactor. Setup commands get exactly that: each command is scanned by the caller's
// `scan` (dev.ts wires the scanner gate; any scan failure blocks), runs in the worktree with the lane's env
// overlay (dev.ts passes the same function the fleet spawns lanes with), and every output line passes the vault
// redactor (harness/omp/vault_redact_extension.ts buildRedactor over LUCID_VAULT_REDACT_NAMES) before it is kept
// or shown. A redactor that cannot be built withholds every line (fail-closed). Unlike the lane's agent, a setup
// command never gets LUCID's tokens or a provider key (child_env.scrubChildEnv, ADR-0804): the overlay's workspace
// secrets stay (names env_name_policy.mayHoldWorkspaceEnv allows), its LUCID_* routing does not, and provider names
// that cannot be read stop the run before a command starts.
//
// BOUNDS. Each command has the repository's timeout (default 10 minutes); a command that outlives it has its whole
// process tree killed and the run fails with that reason. Commands run one after another; the first failure stops
// the run. The log keeps the last LOG_LINES lines, each clamped to LINE_CHARS.
//
// ACROSS RESTARTS (P-PERSIST.1, ADR-0796). With a `file` (dev.ts: SETUP_RUNS_FILE under the data root) each run's
// summary and whether it still holds the lane's prompts are saved on every change, atomically: the lane, its
// worktree, the state, the counts, a failure's index, exit code and reason, the block's reason, the times and
// `released`. Never a command's text and never its output (the log stays in memory). On start a run that was
// running is marked "interrupted" (no process survived the engine), which holds the prompts like a failure and
// offers Retry; once the fleet is back (fleetLoaded) each lane that came back gets its hold again and the runs of
// lanes that did not are dropped. A missing, unreadable or malformed file starts with no runs.

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { system32Exe } from "./exe_path.ts";
import { systemShell } from "./external_agents.ts";
import { buildRedactor, type VaultSecret } from "../harness/omp/vault_redact_extension.ts";
import { writeAtomic } from "./atomic_file.ts";
import { liveProviderNames, scrubChildEnv } from "./child_env.ts";
import { mayHoldWorkspaceEnv } from "./env_name_policy.ts";

/** The repository's own list, relative to the main checkout's top level. */
export const REPO_SETUP_FILE = join(".lucid", "worktree-setup.json");
export const MAX_COMMANDS = 20;
export const MAX_COMMAND_CHARS = 2000;
const MAX_FILE_BYTES = 64 * 1024;
export const DEFAULT_TIMEOUT_SEC = 600;
export const MIN_TIMEOUT_SEC = 5;
export const MAX_TIMEOUT_SEC = 3600;
export const LOG_LINES = 400;
const LINE_CHARS = 2000;
/** Settled runs kept in memory beyond the live ones (oldest dropped first). */
const MAX_RUNS = 200;
/** The saved runs' name under the engine data root (P-PERSIST.1). */
export const SETUP_RUNS_FILE = "worktree-setup-runs.json";
const RUNS_FILE_VERSION = 1;
const MAX_RUNS_FILE_BYTES = 1024 * 1024;
/** A saved reason (a failure's, a block's) is clipped to this. */
const SAVED_REASON_CHARS = 600;

// ------------------------------------------------------------------------------------------- command lists

export type CleanResult = { ok: true; commands: string[] } | { ok: false; error: string };

/** Validate a command list: an array of one-line, non-empty strings, each at most MAX_COMMAND_CHARS, at most
 *  MAX_COMMANDS of them. One command per entry, never a multi-line entry: a second line could hide a command
 *  from the list the user reviews. Surrounding whitespace is trimmed; nothing else is rewritten. */
export function cleanCommands(raw: unknown): CleanResult {
  if (!Array.isArray(raw)) return { ok: false, error: "commands must be a list of strings" };
  if (raw.length > MAX_COMMANDS) return { ok: false, error: `at most ${MAX_COMMANDS} commands are allowed` };
  const commands: string[] = [];
  for (const [i, c] of raw.entries()) {
    if (typeof c !== "string") return { ok: false, error: `command ${i + 1} is not text` };
    const t = c.trim();
    if (!t) return { ok: false, error: `command ${i + 1} is empty` };
    if (/[\r\n\0]/.test(t)) return { ok: false, error: `command ${i + 1} spans more than one line; put each command in its own entry` };
    if (t.length > MAX_COMMAND_CHARS) return { ok: false, error: `command ${i + 1} is longer than ${MAX_COMMAND_CHARS} characters` };
    commands.push(t);
  }
  return { ok: true, commands };
}

/** The approval hash of an exact command list (order and text both count). */
export function commandsHash(commands: readonly string[]): string {
  return createHash("sha256").update(JSON.stringify(commands)).digest("hex");
}

export type RepoSetupFile =
  | { present: false }
  | { present: true; ok: true; commands: string[]; hash: string }
  | { present: true; ok: false; error: string };

/** Parse the repository file's text: `{ "commands": ["..."] }`. */
export function parseRepoSetupFile(text: string): RepoSetupFile {
  if (text.length > MAX_FILE_BYTES) return { present: true, ok: false, error: `the file is larger than ${MAX_FILE_BYTES / 1024} KB` };
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return { present: true, ok: false, error: "the file is not valid JSON" }; }
  if (!raw || typeof raw !== "object" || Array.isArray(raw) || !("commands" in raw)) return { present: true, ok: false, error: "the file must be an object with a \"commands\" list" };
  const c = cleanCommands(raw.commands);
  return c.ok ? { present: true, ok: true, commands: c.commands, hash: commandsHash(c.commands) } : { present: true, ok: false, error: c.error };
}

/** Read the repository file from the main checkout `root`. A missing file is `present: false`. */
export function readRepoSetup(root: string): RepoSetupFile {
  let text: string;
  try { text = readFileSync(join(root, REPO_SETUP_FILE), "utf8"); } catch (e) {
    const code = e && typeof e === "object" && "code" in e ? e.code : undefined;
    return code === "ENOENT" || code === "ENOTDIR" ? { present: false } : { present: true, ok: false, error: "the file could not be read" };
  }
  return parseRepoSetupFile(text);
}

export const clampTimeoutSec = (v: unknown): number => {
  const n = Math.floor(Number(v));
  return Number.isFinite(n) ? Math.min(MAX_TIMEOUT_SEC, Math.max(MIN_TIMEOUT_SEC, n)) : DEFAULT_TIMEOUT_SEC;
};

// ------------------------------------------------------------------------------------------- per-repo store

export interface RepoSetupConfig {
  /** Settings, Repository: the user's own commands. */
  commands: string[];
  timeoutSec: number;
  /** The hash of the repository file's list the user approved, or null. */
  approvedHash: string | null;
  approvedAt: number | null;
}

interface StoreFile { v: 1; repos: Record<string, RepoSetupConfig & { root: string }> }

const EMPTY: RepoSetupConfig = { commands: [], timeoutSec: DEFAULT_TIMEOUT_SEC, approvedHash: null, approvedAt: null };

/** The store key of a repository: its resolved top level, case-folded on Windows (one folder, one key). */
export function repoKey(root: string, platform: NodeJS.Platform = process.platform): string {
  const r = resolve(root).replace(/[\\/]+$/, "");
  return platform === "win32" ? r.replace(/\//g, "\\").toLowerCase() : r;
}

/** One JSON file under the engine's data root. A missing or malformed file reads as empty, which means "nothing
 *  approved" (fail-closed). Writes go to a temp file first and are renamed over the old one. */
export class WorktreeSetupStore {
  constructor(private readonly file: string) {}

  #read(): StoreFile {
    try {
      const raw = JSON.parse(readFileSync(this.file, "utf8")) as Partial<StoreFile> | null;
      const repos: StoreFile["repos"] = {};
      if (raw && raw.v === 1 && raw.repos && typeof raw.repos === "object") {
        for (const [k, r] of Object.entries(raw.repos)) {
          const c = cleanCommands(r?.commands);
          repos[k] = {
            root: typeof r?.root === "string" ? r.root : k,
            commands: c.ok ? c.commands : [],
            timeoutSec: clampTimeoutSec(r?.timeoutSec),
            approvedHash: typeof r?.approvedHash === "string" && /^[0-9a-f]{64}$/.test(r.approvedHash) ? r.approvedHash : null,
            approvedAt: typeof r?.approvedAt === "number" ? r.approvedAt : null,
          };
        }
      }
      return { v: 1, repos };
    } catch {
      return { v: 1, repos: {} };
    }
  }

  #write(s: StoreFile): void {
    mkdirSync(dirname(this.file), { recursive: true });
    const tmp = `${this.file}.${process.pid}.tmp`;
    writeFileSync(tmp, `${JSON.stringify(s, null, 2)}\n`);
    renameSync(tmp, this.file);
  }

  #update(root: string, fn: (c: RepoSetupConfig) => RepoSetupConfig): RepoSetupConfig {
    const s = this.#read();
    const key = repoKey(root);
    const next = fn(s.repos[key] ?? { ...EMPTY });
    s.repos[key] = { ...next, root };
    this.#write(s);
    return next;
  }

  get(root: string): RepoSetupConfig {
    const r = this.#read().repos[repoKey(root)];
    return r ? { commands: r.commands, timeoutSec: r.timeoutSec, approvedHash: r.approvedHash, approvedAt: r.approvedAt } : { ...EMPTY };
  }

  /** Every repository with a stored entry, as the root it was saved under. */
  roots(): string[] {
    return Object.values(this.#read().repos).map((r) => r.root);
  }

  save(root: string, commands: string[], timeoutSec: number): RepoSetupConfig {
    return this.#update(root, (c) => ({ ...c, commands, timeoutSec: clampTimeoutSec(timeoutSec) }));
  }

  approve(root: string, hash: string, at: number): RepoSetupConfig {
    return this.#update(root, (c) => ({ ...c, approvedHash: hash, approvedAt: at }));
  }

  revoke(root: string): RepoSetupConfig {
    return this.#update(root, (c) => ({ ...c, approvedHash: null, approvedAt: null }));
  }
}

// ------------------------------------------------------------------------------------------- the plan

export type RepoApproval = "none" | "approved" | "unapproved" | "changed" | "invalid";

export interface SetupPlan {
  /** What runs, in order: the Settings commands, then the approved repository commands. Empty when blocked. */
  commands: { command: string; source: "settings" | "repo" }[];
  timeoutSec: number;
  repo: { approval: RepoApproval; commands: string[]; hash: string | null; error?: string };
  /** Why nothing runs, in words the card and Settings show, or null. */
  blocked: string | null;
}

/** PURE: what a new worktree of this repository runs, given the stored config and the repository file. */
export function setupPlan(cfg: RepoSetupConfig, file: RepoSetupFile): SetupPlan {
  const settings = cfg.commands.map((command) => ({ command, source: "settings" as const }));
  const base = { timeoutSec: cfg.timeoutSec };
  if (!file.present) return { ...base, commands: settings, repo: { approval: "none", commands: [], hash: null }, blocked: null };
  if (!file.ok) {
    return { ...base, commands: [], repo: { approval: "invalid", commands: [], hash: null, error: file.error }, blocked: `the repository's ${REPO_SETUP_FILE} cannot be used (${file.error}). Fix or delete it, then Retry.` };
  }
  if (file.commands.length === 0) return { ...base, commands: settings, repo: { approval: "none", commands: [], hash: file.hash }, blocked: null };
  const repo = { commands: file.commands, hash: file.hash };
  if (cfg.approvedHash === file.hash) {
    return { ...base, commands: [...settings, ...file.commands.map((command) => ({ command, source: "repo" as const }))], repo: { ...repo, approval: "approved" }, blocked: null };
  }
  const n = file.commands.length;
  const what = `${n} setup command${n === 1 ? "" : "s"}`;
  return cfg.approvedHash === null
    ? { ...base, commands: [], repo: { ...repo, approval: "unapproved" }, blocked: `the repository's ${REPO_SETUP_FILE} lists ${what} you have not approved. Review them in Settings, Workspace, Agent worktrees, then Retry.` }
    : { ...base, commands: [], repo: { ...repo, approval: "changed" }, blocked: `the repository's ${REPO_SETUP_FILE} changed since you approved it (${what} now). Review the new list in Settings, Workspace, Agent worktrees, then Retry.` };
}

// ------------------------------------------------------------------------------------------- running commands

export interface CommandFailure {
  /** 0-based index into the commands that ran. */
  index: number;
  command: string;
  reason: string;
  exitCode: number | null;
  timedOut: boolean;
  /** The security gate refused the command (it never started). */
  gated: boolean;
}

export type RunOutcome = { ok: true; ran: number } | { ok: false; ran: number; failure: CommandFailure };

export interface RunCommandsOpts {
  commands: readonly string[];
  cwd: string;
  /** The env overlay on top of process.env (the lane's own overlay); see setupChildEnv for what reaches a command. */
  env: Readonly<Record<string, string>>;
  /** The provider env names scrubbed from a command's environment (default: child_env.liveProviderNames). */
  providerNames?: () => Iterable<string>;
  timeoutMs: number;
  /** The security gate. Must never throw "allow": a throw is treated as a block. */
  scan: (text: string) => Promise<{ block: boolean; reason: string }>;
  onLine?: (text: string, stream: "out" | "err") => void;
  onStep?: (step: { index: number; command: string; status: "open" | "done" | "failed"; elapsedMs?: number }) => void;
  signal?: AbortSignal;
  now?: () => number;
}

/** The env a setup command runs with: the engine's env (process.env) plus the lane's overlay, minus LUCID's
 *  tokens and every provider key (child_env.scrubChildEnv); the overlay's workspace secrets survive (the names a
 *  workspace secret may take), the overlay's LUCID_* routing for the lane's agent does not. */
export function setupChildEnv(overlay: Readonly<Record<string, string>>, providerNames: Iterable<string>): Record<string, string> {
  return scrubChildEnv({ ...process.env, ...overlay }, providerNames, Object.keys(overlay).filter(mayHoldWorkspaceEnv));
}

/** The redactor for one run: every vault value the overlay names (LUCID_VAULT_REDACT_NAMES), read from the env the
 *  commands run with. Throws only when building it fails; the caller then withholds every line. */
export function setupRedactor(env: Readonly<Record<string, string | undefined>>): (text: string) => string {
  const secrets: VaultSecret[] = [];
  for (const raw of (env.LUCID_VAULT_REDACT_NAMES ?? "").split(",")) {
    const name = raw.trim();
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) continue;
    const value = env[name];
    if (value) secrets.push({ name, value });
  }
  return buildRedactor(secrets);
}

/** The shell a command runs in: cmd.exe on Windows (the arguments verbatim, as Node's own `shell: true` does), else
 *  /bin/sh. Its own process group on POSIX so a timeout can end the whole tree. */
function startShell(command: string, cwd: string, env: NodeJS.ProcessEnv): ChildProcess {
  if (process.platform === "win32") {
    // #885: cmd.exe by absolute path (systemShell); a bare "cmd.exe" is looked up in the new worktree first.
    const comspec = systemShell(env.ComSpec ?? process.env.ComSpec, env.SystemRoot ?? process.env.SystemRoot) ?? system32Exe("cmd.exe");
    return spawn(comspec, ["/d", "/s", "/c", `"${command}"`], { cwd, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true, windowsVerbatimArguments: true });
  }
  return spawn("/bin/sh", ["-c", command], { cwd, env, stdio: ["ignore", "pipe", "pipe"], detached: true });
}

/** End a child's whole tree: taskkill /T by absolute path on Windows (the acp.ts rule), the process group elsewhere. */
function killTree(child: ChildProcess): void {
  const pid = child.pid;
  if (pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  if (process.platform === "win32") {
    const tk = join(process.env.SystemRoot || "C:\\Windows", "System32", "taskkill.exe");
    const r = spawnSync(tk, ["/PID", String(pid), "/T", "/F"], { windowsHide: true, stdio: "ignore", timeout: 10_000 });
    if (r.status !== 0) { try { child.kill(); } catch { /* gone */ } }
    return;
  }
  try { process.kill(-pid, "SIGKILL"); } catch { try { child.kill("SIGKILL"); } catch { /* gone */ } }
}

/** Split a stream into lines, each emitted once complete (the tail at close). */
function lineSplitter(emit: (line: string) => void): { push: (chunk: Buffer) => void; end: () => void } {
  let buf = "";
  const decoder = new TextDecoder();
  return {
    push(chunk) {
      buf += decoder.decode(chunk, { stream: true });
      let nl = buf.search(/\r?\n/);
      while (nl >= 0) {
        emit(buf.slice(0, nl));
        buf = buf.slice(buf[nl] === "\r" ? nl + 2 : nl + 1);
        nl = buf.search(/\r?\n/);
      }
    },
    end() { buf += decoder.decode(); if (buf) emit(buf); buf = ""; },
  };
}

/** Run one command to its end, a timeout or an abort. */
function runOne(command: string, o: RunCommandsOpts, env: NodeJS.ProcessEnv): Promise<{ exitCode: number | null; timedOut: boolean; aborted: boolean; error?: string }> {
  const { promise, resolve: done } = Promise.withResolvers<{ exitCode: number | null; timedOut: boolean; aborted: boolean; error?: string }>();
  let child: ChildProcess;
  try { child = startShell(command, o.cwd, env); } catch (e) {
    done({ exitCode: null, timedOut: false, aborted: false, error: e instanceof Error ? e.message : String(e) });
    return promise;
  }
  let timedOut = false;
  let aborted = false;
  let error: string | undefined;
  let settled = false;
  let grace: ReturnType<typeof setTimeout> | undefined;
  const out = lineSplitter((l) => o.onLine?.(l, "out"));
  const err = lineSplitter((l) => o.onLine?.(l, "err"));
  const settle = (exitCode: number | null): void => {
    if (settled) return;
    settled = true;
    clearTimeout(timer);
    clearTimeout(grace);
    o.signal?.removeEventListener("abort", onAbort);
    out.end();
    err.end();
    done({ exitCode, timedOut, aborted, ...(error ? { error } : {}) });
  };
  // After a kill, a pipe a stray grandchild still holds must not keep the run open: settle after a grace period.
  const stop = (): void => { killTree(child); grace = setTimeout(() => settle(null), 5_000); };
  child.stdout?.on("data", (c: Buffer) => out.push(c));
  child.stderr?.on("data", (c: Buffer) => err.push(c));
  const timer = setTimeout(() => { timedOut = true; stop(); }, o.timeoutMs);
  const onAbort = (): void => { aborted = true; stop(); };
  o.signal?.addEventListener("abort", onAbort, { once: true });
  child.on("error", (e) => { error = e.message; if (child.pid === undefined) settle(null); });
  child.on("close", (code) => settle(typeof code === "number" ? code : null));
  return promise;
}

/** Run the commands in order in `cwd`; the first failure (gate, start error, non-zero exit, timeout, abort) stops. */
export async function runSetupCommands(o: RunCommandsOpts): Promise<RunOutcome> {
  const now = o.now ?? Date.now;
  let env: NodeJS.ProcessEnv | null = null, envError = "";
  try { env = setupChildEnv(o.env, (o.providerNames ?? liveProviderNames)()); } catch (e) { envError = e instanceof Error ? e.message : String(e); }
  for (const [index, command] of o.commands.entries()) {
    const fail = (reason: string, extra: Partial<CommandFailure> = {}): RunOutcome => {
      o.onStep?.({ index, command, status: "failed" });
      return { ok: false, ran: index, failure: { index, command, reason, exitCode: null, timedOut: false, gated: false, ...extra } };
    };
    if (o.signal?.aborted) return fail("the setup was canceled");
    if (!env) return fail(`the provider key names could not be read to keep them out of its environment: ${envError}`);
    let verdict: { block: boolean; reason: string };
    try { verdict = await o.scan(command); } catch { verdict = { block: true, reason: "fail-closed: the scan could not run" }; }
    if (verdict.block) return fail(`the security gate blocked it: ${verdict.reason}`, { gated: true });
    // A cancel that landed while the scan was pending fired its abort before runOne listens for it (an AbortSignal
    // does not replay "abort"), so the command would have run to its own end. From here to runOne's listener nothing
    // awaits.
    if (o.signal?.aborted) return fail("the setup was canceled");
    const started = now();
    o.onStep?.({ index, command, status: "open" });
    const r = await runOne(command, o, env);
    const elapsedMs = now() - started;
    const failed = (reason: string, extra: Partial<CommandFailure> = {}): RunOutcome => {
      o.onStep?.({ index, command, status: "failed", elapsedMs });
      return { ok: false, ran: index, failure: { index, command, reason, exitCode: r.exitCode, timedOut: r.timedOut, gated: false, ...extra } };
    };
    if (r.timedOut) return failed(`it did not finish in ${Math.round(o.timeoutMs / 1000)} s and was stopped`);
    if (r.aborted) return failed("the setup was canceled");
    if (r.error && r.exitCode === null) return failed(`it could not start: ${r.error}`);
    if (r.exitCode !== 0) return failed(`it exited with code ${r.exitCode ?? "unknown"}`);
    o.onStep?.({ index, command, status: "done", elapsedMs });
  }
  return { ok: true, ran: o.commands.length };
}

// ------------------------------------------------------------------------------------------- per-lane runs

/** `interrupted` (P-PERSIST.1): the run was going when the engine stopped; it holds like a failure and offers Retry. */
export type SetupState = "running" | "ok" | "failed" | "blocked" | "interrupted";
const SETUP_STATES: Readonly<Record<SetupState, true>> = { running: true, ok: true, failed: true, blocked: true, interrupted: true };

export interface SetupLogLine { at: number; stream: "out" | "err" | "info"; text: string }

export interface SetupRun {
  laneId: string;
  root: string;
  path: string;
  branch: string;
  state: SetupState;
  attempt: number;
  /** What runs, in order. Empty for a run read back after a restart (command text is never saved). */
  commands: { command: string; source: "settings" | "repo" }[];
  /** How many commands the run has (kept across a restart, unlike `commands`). */
  total: number;
  /** Commands finished so far. */
  done: number;
  /** The command running now, or null. */
  current: string | null;
  failure: CommandFailure | null;
  blocked: string | null;
  startedAt: number;
  endedAt: number | null;
  log: SetupLogLine[];
  /** The lane's prompts no longer wait for this setup: it once finished, or the user chose Start anyway. Never
   *  held again after that, retries included (an agent at work is not stopped mid-task). */
  released: boolean;
}

/** What a lane card and the fleet status show. No command text and no output: /api/fleet/status is an agent route
 *  (the master's fleet_status tool), and repository text never reaches a model this way. */
export interface LaneSetupSummary {
  state: SetupState;
  done: number;
  total: number;
  reason?: string;
  /** The lane's prompts wait for this setup (staged, not run). */
  holding: boolean;
}

/** PURE: why the lane's prompts wait for its setup, or null when they may run. They wait from the start of the setup
 *  until it finishes ok; a failure or a missing approval keeps them waiting (Retry or Start anyway release them); once
 *  released, never again. */
export function setupHold(run: Pick<SetupRun, "state" | "released">): string | null {
  if (run.released || run.state === "ok") return null;
  return run.state === "running" ? "the worktree setup is running" : run.state === "failed" ? "the worktree setup failed"
    : run.state === "interrupted" ? "the worktree setup was interrupted when LUCID restarted" : "the worktree setup needs approval";
}

/** PURE (P-PERSIST.1): saved runs' JSON text, read leniently. Any file that is not a version-1 list reads as no runs; a
 *  malformed run alone is skipped. A run that was running comes back `interrupted` at `now` (no process outlives the
 *  engine). Never throws. */
export function parseSetupRuns(text: string, now: number): SetupRun[] {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return []; }
  if (!raw || typeof raw !== "object" || !("v" in raw) || raw.v !== RUNS_FILE_VERSION || !("runs" in raw)) return [];
  const list = raw.runs;
  if (!Array.isArray(list)) return [];
  const str = (v: unknown, max = 4096): v is string => typeof v === "string" && v.length > 0 && v.length <= max;
  const count = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v >= 0 && v <= 10_000;
  const time = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v) && v >= 0;
  const out: SetupRun[] = [];
  const seen = new Set<string>();
  for (const x of list.slice(-MAX_RUNS)) {
    if (!x || typeof x !== "object") continue;
    const r = x as Record<string, unknown>;
    if (!str(r.laneId, 200) || seen.has(r.laneId) || !str(r.root) || !str(r.path) || !str(r.branch, 400)) continue;
    if (typeof r.state !== "string" || !Object.hasOwn(SETUP_STATES, r.state)) continue;
    if (!count(r.attempt) || r.attempt < 1 || !count(r.total) || !count(r.done) || r.done > r.total || !time(r.startedAt)) continue;
    if (typeof r.released !== "boolean" || (r.endedAt !== null && !time(r.endedAt))) continue;
    const f = r.failure as Record<string, unknown> | null | undefined;
    const failure: CommandFailure | null = f && typeof f === "object" && count(f.index) && typeof f.reason === "string"
      ? { index: f.index, command: "", reason: f.reason.slice(0, SAVED_REASON_CHARS), exitCode: typeof f.exitCode === "number" && Number.isSafeInteger(f.exitCode) ? f.exitCode : null, timedOut: f.timedOut === true, gated: f.gated === true }
      : null;
    const wasRunning = r.state === "running";
    seen.add(r.laneId);
    out.push({
      laneId: r.laneId, root: r.root, path: r.path, branch: r.branch,
      state: wasRunning ? "interrupted" : r.state as SetupState, attempt: r.attempt, commands: [], total: r.total, done: r.done, current: null,
      failure, blocked: typeof r.blocked === "string" ? r.blocked.slice(0, SAVED_REASON_CHARS) : null,
      startedAt: r.startedAt, endedAt: wasRunning ? now : time(r.endedAt) ? r.endedAt : null, released: r.released,
      log: [{ at: now, stream: "info", text: wasRunning
        ? "LUCID restarted while this setup was running, so it stopped. Retry runs it again."
        : "LUCID restarted; this run's output was not kept." }],
    });
  }
  return out;
}

/** The saved form of a run: its summary and hold, never a command's text or its output. */
function savedRun(r: SetupRun): Record<string, unknown> {
  return {
    laneId: r.laneId, root: r.root, path: r.path, branch: r.branch, state: r.state, attempt: r.attempt, total: r.total, done: r.done,
    failure: r.failure ? { index: r.failure.index, reason: r.failure.reason.slice(0, SAVED_REASON_CHARS), exitCode: r.failure.exitCode, timedOut: r.failure.timedOut, gated: r.failure.gated } : null,
    blocked: r.blocked === null ? null : r.blocked.slice(0, SAVED_REASON_CHARS), startedAt: r.startedAt, endedAt: r.endedAt, released: r.released,
  };
}

/** The lane's tool-step shape the setup reports into (fleet_lanes LaneEvent "tool"). */
export interface SetupActivity { id: string; name: string; detail: string; status: "open" | "done" | "failed"; elapsedMs?: number }

export interface WorktreeSetupDeps {
  store: Pick<WorktreeSetupStore, "get">;
  readRepo?: (root: string) => RepoSetupFile;
  /** The lane's env overlay (dev.ts: the same function the fleet spawns lanes with). */
  env: (laneId: string, cwd: string) => Record<string, string>;
  /** The provider env names kept out of a command's environment (default: child_env.liveProviderNames). */
  providerNames?: () => Iterable<string>;
  scan: (text: string) => Promise<{ block: boolean; reason: string }>;
  /** Report a setup step into the lane's activity (dev.ts: fleet.noteActivity). */
  note?: (laneId: string, e: SetupActivity) => void;
  /** Hold the lane's prompts (`reason`) or release them (null) (dev.ts: fleet.setHold). */
  hold?: (laneId: string, reason: string | null) => void;
  /** ADR-0804: may setup commands run on this host now (dev.ts: regulated_policy.featureAllowed("worktreeSetup"),
   *  which audits a refusal). Absent: they may. */
  policy?: () => { allowed: boolean; reason: string };
  /** Record each command as it starts (dev.ts: an exec_decision allow event, metadata only: setupAuditReason). */
  audit?: (e: SetupAudit) => void;
  now?: () => number;
  /** P-PERSIST.1 (ADR-0796): where the runs' summaries are saved (dev.ts: SETUP_RUNS_FILE under the data root).
   *  Absent: memory only. */
  file?: string;
}

/** One setup command about to run, for the audit trail. */
export interface SetupAudit { laneId: string; root: string; index: number; total: number; command: string; source: "settings" | "repo" }

/** PURE: the audit event's reason for one setup command: which lane and repository, which command of how many, where it
 *  came from, and its sha256 (never the command text, which a repository writes and may hold a token). */
export function setupAuditReason(e: SetupAudit): string {
  const hash = createHash("sha256").update(e.command, "utf8").digest("hex").slice(0, 16);
  return `worktree setup for lane ${e.laneId} in ${basename(e.root)}: command ${e.index + 1} of ${e.total} from ${e.source === "repo" ? REPO_SETUP_FILE : "Settings"}, sha256 ${hash}`.slice(0, 200);
}

export interface LaneWorktreeRef { laneId: string; root: string; path: string; branch: string }

export class WorktreeSetupRuns {
  #runs = new Map<string, SetupRun>();
  #settled = new Map<string, Promise<void>>();
  #abort = new Map<string, AbortController>();
  readonly #deps: WorktreeSetupDeps;

  constructor(deps: WorktreeSetupDeps) {
    this.#deps = deps;
    if (!deps.file) return;
    let text = "";
    try {
      const buf = readFileSync(deps.file);
      if (buf.length <= MAX_RUNS_FILE_BYTES) text = buf.toString("utf8");
    } catch { /* no saved runs */ }
    for (const run of parseSetupRuns(text, this.#now())) this.#runs.set(run.laneId, run);
    if (this.#runs.size) this.#save(); // a run read back as interrupted is saved that way
  }

  #now(): number { return (this.#deps.now ?? Date.now)(); }

  /** P-PERSIST.1: write every run's summary (never a command's text or output). A failed write keeps the runs in memory;
   *  the next change writes again. */
  #save(): void {
    const file = this.#deps.file;
    if (!file) return;
    try {
      mkdirSync(dirname(file), { recursive: true });
      writeAtomic(file, `${JSON.stringify({ v: RUNS_FILE_VERSION, runs: [...this.#runs.values()].map(savedRun) })}\n`);
    } catch { /* memory still holds them */ }
  }

  /** P-PERSIST.1: the engine finished bringing back the lanes of its previous run. Each lane that came back gets its
   *  hold again (its prompts are staged until the setup succeeds or the user chooses Start anyway); the runs of lanes
   *  that did not come back are dropped. */
  fleetLoaded(laneIds: Iterable<string>): void {
    const present = new Set(laneIds);
    let dropped = false;
    for (const [id, run] of this.#runs) {
      if (present.has(id)) this.#syncHold(run);
      else if (run.state !== "running") { this.#runs.delete(id); this.#settled.delete(id); dropped = true; }
    }
    if (dropped) this.#save();
  }

  /** Plan and start the setup of a lane's new worktree. Null when the repository has nothing to run and nothing
   *  blocked (no run is recorded, the card shows nothing). */
  start(wt: LaneWorktreeRef): SetupRun | null {
    return this.#begin(wt, 1);
  }

  /** Run the plan again for a lane whose setup failed or was blocked (the user approved, fixed the file, or the
   *  failure was transient). Refused while a run is in progress or when the lane has no recorded worktree. */
  retry(laneId: string): { ok: true; run: SetupRun | null } | { ok: false; reason: string } {
    const prev = this.#runs.get(laneId);
    if (!prev) return { ok: false, reason: "this agent has no worktree setup to retry" };
    if (prev.state === "running") return { ok: false, reason: "the setup is still running" };
    return { ok: true, run: this.#begin(prev, prev.attempt + 1, prev.released) };
  }

  /** Start anyway: the lane's prompts stop waiting for its setup now, whatever the setup's state. A running setup
   *  keeps running; a failed or blocked one stays on the card with Retry. */
  startAnyway(laneId: string): { ok: true } | { ok: false; reason: string } {
    const run = this.#runs.get(laneId);
    if (!run) return { ok: false, reason: "this agent has no worktree setup" };
    run.released = true;
    this.#syncHold(run);
    this.#save();
    return { ok: true };
  }

  /** Stop a running setup (its process tree is killed). Resolves when the run has settled. */
  async cancel(laneId: string): Promise<void> {
    this.#abort.get(laneId)?.abort();
    await this.#settled.get(laneId);
  }

  forget(laneId: string): void {
    this.#abort.get(laneId)?.abort();
    this.#runs.delete(laneId);
    this.#settled.delete(laneId);
    this.#deps.hold?.(laneId, null);
    this.#save();
  }

  /** Tell the lane whether its prompts wait, from the run's state. */
  #syncHold(run: SetupRun): void {
    this.#deps.hold?.(run.laneId, setupHold(run));
  }

  get(laneId: string): SetupRun | undefined { return this.#runs.get(laneId); }

  /** Every recorded run (a removed lane's run is found by its worktree path). */
  all(): SetupRun[] { return [...this.#runs.values()]; }

  /** Resolves when the lane's current run has settled (immediately when there is none). */
  settled(laneId: string): Promise<void> { return this.#settled.get(laneId) ?? Promise.resolve(); }

  summary(laneId: string): LaneSetupSummary | undefined {
    const r = this.#runs.get(laneId);
    if (!r) return undefined;
    const total = r.total;
    const reason = r.state === "blocked" ? "needs approval or a fix in Settings, Workspace, Agent worktrees"
      : r.state === "interrupted" ? "interrupted when LUCID restarted"
      : r.state === "failed" && r.failure ? `command ${r.failure.index + 1} of ${total} failed${r.failure.timedOut ? " (timed out)" : r.failure.gated ? " (blocked by the security gate)" : r.failure.exitCode !== null ? ` (exit code ${r.failure.exitCode})` : ""}`
      : undefined;
    return { state: r.state, done: r.done, total, ...(reason ? { reason } : {}), holding: setupHold(r) !== null };
  }

  /** The fleet status with each lane's setup summary added (lanes with no run are unchanged). */
  decorate<T extends { lanes: { id: string }[] }>(status: T): T {
    return { ...status, lanes: status.lanes.map((l) => { const s = this.summary(l.id); return s ? { ...l, setup: s } : l; }) };
  }

  #trim(): void {
    if (this.#runs.size <= MAX_RUNS) return;
    for (const [id, r] of this.#runs) {
      if (this.#runs.size <= MAX_RUNS) break;
      if (r.state !== "running") { this.#runs.delete(id); this.#settled.delete(id); }
    }
  }

  #begin(wt: LaneWorktreeRef, attempt: number, released = false): SetupRun | null {
    let plan = setupPlan(this.#deps.store.get(wt.root), (this.#deps.readRepo ?? readRepoSetup)(wt.root));
    if (!plan.blocked && plan.commands.length === 0) {
      if (attempt > 1) { this.#runs.delete(wt.laneId); this.#deps.hold?.(wt.laneId, null); this.#save(); } // nothing configured any more: the old failure is moot
      return null;
    }
    // ADR-0804: an admin may turn setup commands off (FeatureWorktreeSetup); a regulated posture does by default.
    let policyOff = false;
    if (!plan.blocked) {
      const verdict = this.#deps.policy?.() ?? { allowed: true, reason: "" };
      if (!verdict.allowed) {
        policyOff = true;
        plan = { ...plan, commands: [], blocked: verdict.reason };
      }
    }
    const at = this.#now();
    const run: SetupRun = {
      laneId: wt.laneId, root: wt.root, path: wt.path, branch: wt.branch,
      state: plan.blocked ? "blocked" : "running", attempt, commands: plan.commands, total: plan.commands.length, done: 0, current: null,
      failure: null, blocked: plan.blocked, startedAt: at, endedAt: plan.blocked ? at : null, log: [], released,
    };
    this.#runs.set(wt.laneId, run);
    this.#trim();
    this.#syncHold(run);
    this.#save();
    if (plan.blocked) {
      this.#log(run, "info", `Setup did not run: ${plan.blocked}`);
      this.#deps.note?.(wt.laneId, { id: `wtsetup-${attempt}-blocked`, name: "worktree setup", detail: policyOff ? "turned off by your organization's policy (Start anyway lets the agent work without it)" : "needs approval or a fix in Settings, Workspace, Agent worktrees", status: "failed" });
      this.#settled.set(wt.laneId, Promise.resolve());
      return run;
    }
    const ctl = new AbortController();
    this.#abort.set(wt.laneId, ctl);
    this.#settled.set(wt.laneId, this.#execute(run, plan.timeoutSec * 1000, ctl).finally(() => {
      if (this.#abort.get(wt.laneId) === ctl) this.#abort.delete(wt.laneId);
    }));
    return run;
  }

  #log(run: SetupRun, stream: SetupLogLine["stream"], text: string): void {
    run.log.push({ at: this.#now(), stream, text: text.length > LINE_CHARS ? `${text.slice(0, LINE_CHARS)}\u2026` : text });
    if (run.log.length > LOG_LINES) run.log.splice(0, run.log.length - LOG_LINES);
  }

  async #execute(run: SetupRun, timeoutMs: number, ctl: AbortController): Promise<void> {
    const n = run.commands.length;
    this.#log(run, "info", `Setting up ${run.path} on ${run.branch}: ${n} command${n === 1 ? "" : "s"}, ${Math.round(timeoutMs / 1000)} s each at most.`);
    let env: Record<string, string>;
    try { env = this.#deps.env(run.laneId, run.path); } catch (e) {
      this.#finish(run, { ok: false, ran: 0, failure: { index: 0, command: run.commands[0]?.command ?? "", reason: `the agent's environment could not be built: ${e instanceof Error ? e.message : String(e)}`, exitCode: null, timedOut: false, gated: false } });
      return;
    }
    let redact: (text: string) => string;
    try { redact = setupRedactor({ ...process.env, ...env }); } catch { redact = () => "[output withheld: the vault redactor could not be built]"; }
    const outcome = await runSetupCommands({
      commands: run.commands.map((c) => c.command), cwd: run.path, env, providerNames: this.#deps.providerNames, timeoutMs, scan: this.#deps.scan, signal: ctl.signal, now: () => this.#now(),
      onLine: (text, stream) => {
        let safe: string;
        try { safe = redact(text); } catch { safe = "[output withheld: the vault redactor failed]"; }
        this.#log(run, stream, safe);
      },
      onStep: (s) => {
        if (s.status === "open") {
          run.current = s.command;
          this.#log(run, "info", `$ ${s.command}`);
          this.#deps.audit?.({ laneId: run.laneId, root: run.root, index: s.index, total: n, command: s.command, source: run.commands[s.index]?.source ?? "settings" });
        }
        else { run.current = null; if (s.status === "done") { run.done = s.index + 1; this.#save(); } }
        this.#deps.note?.(run.laneId, { id: `wtsetup-${run.attempt}-${s.index}`, name: "worktree setup", detail: s.command, status: s.status, ...(s.elapsedMs !== undefined ? { elapsedMs: s.elapsedMs } : {}) });
      },
    });
    this.#finish(run, outcome);
  }

  #finish(run: SetupRun, outcome: RunOutcome): void {
    run.current = null;
    run.endedAt = this.#now();
    if (outcome.ok) {
      run.state = "ok";
      run.done = outcome.ran;
      run.released = true;
      this.#log(run, "info", "Setup finished.");
      this.#syncHold(run);
      this.#save();
      return;
    }
    run.state = "failed";
    run.failure = outcome.failure;
    this.#log(run, "info", `Setup stopped at command ${outcome.failure.index + 1}: ${outcome.failure.reason}. The agent keeps running; its prompts wait until Retry succeeds or you choose Start anyway.`);
    this.#syncHold(run);
    this.#save();
  }
}
