// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/vault_env_import.ts
//
// P-VAULT-ENV.1 (ADR-0477): `.env` import into the engine vault and workspace-scoped secrets. Engine-only
// (Bun). The parsing and slot mapping are pure (env_file.ts); this module does the I/O:
//   - scanEnvFile: names, slot, last-4 and vault status of each `NAME=value` in the workspace's `.env`,
//     plus whether the file is git-ignored and whether git history ever held it. Never a value.
//   - importEnvFile: every chosen name into its slot in ONE locked vault write (vault_store vaultPutMany:
//     all or nothing, verified, every write observer told per entry), then (each opt-in) blank the file to
//     `NAME=` placeholders and add it to `.gitignore`. A failed store blanks nothing; a file action that
//     fails after the store is reported (EnvImportResult.fileProblem), never thrown. A row that would
//     REPLACE a saved global provider key or git host token is never pre-ticked and is imported only when
//     its name is in `confirmReplace`. A `.env` git tracks (committed, or not ignored in a repository)
//     came from whoever wrote the repository: its provider and git names become `ws:` overrides of this
//     workspace, never the user's global slots.
//   - Env names: env_name_policy.ts is THE reserved-name rule (a workspace secret never takes one).
//   - Every read or rewrite of the file goes through readEnvFileSafe: a regular file (no link, junction,
//     FIFO or folder), at most 256 KiB, whose realpath sits directly in the workspace.
//   - workspaceSecretEnv: the env overlay of a session whose cwd is a workspace (or one of its lane
//     worktrees, `<repo>.lucid-worktrees/<slug>`): that workspace's `ws:` secrets and no other's. The
//     master agent spawn (acp_backend.ts) and every fleet lane spawn (dev.ts lane env) add it, so the
//     agent's own shell and the commands it runs see them; nothing goes into the engine's process.env.
//   - materializeEnvFile / unmaterializeEnvFile: the explicit "write .env temporarily" action for tools
//     that only read a file. Never the default; refused unless the file is git-ignored, and refused in a
//     folder a cloud client syncs (it would upload and keep versions of the plaintext). Every write is
//     journaled first (path, names, until and a keyed digest of each written value; never a value) under
//     the data root, so the file is re-blanked by its timer, on request, at graceful shutdown
//     (unmaterializeAll, called through main's /api/vault/main/shutdown) or at the next engine start
//     after a crash or a hard kill (reblankMaterializedJournal, vault_lifecycle.ts). A re-blank empties
//     only an assignment whose value matches a digest: what LUCID wrote, never a value the user wrote.
// Values never reach a log line, an HTTP response or an event: only names, counts and last-4.

import { closeSync, constants as fsConstants, existsSync, fstatSync, lstatSync, mkdirSync, openSync, readFileSync, realpathSync, renameSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, relative, sep } from "node:path";
import { hmacSha256, randomBytes } from "../harness/crypto/fips_crypto.ts";
import { gitExe } from "../harness/runs/sandbox_exec.ts";
import { writeAtomic } from "./atomic_file.ts";
import { blankDotEnv, mapEnvName, parseDotEnv, type DotEnvAssignment, type DotEnvProblem, type EnvSlotKind } from "./env_file.ts";
import { mayHoldWorkspaceEnv, providerKeyEnvs } from "./env_name_policy.ts";
import { workspaceNameState } from "./env_name_reserved.ts";
import { isEnvName, readVault, vaultLast4, type NameAnswer, type VaultKind, type VaultMetaPatch } from "./engine_vault.ts";
import { keyVaultDir } from "./settings_store.ts";
import { isSyncedPath } from "./synced_path.ts";
import { applyVaultEnv } from "./vault_env.ts";
import { vaultPutMany, workspaceRef } from "./vault_store.ts";

/** The file names a scan may read: `.env` and `.env.<suffix>` directly in the workspace folder. */
const ENV_FILE_RE = /^\.env(\.[A-Za-z0-9_-]{1,40})?$/;
export const DEFAULT_ENV_FILE = ".env";
/** The largest `.env` read: far above any real one, small enough that a planted huge file is refused. */
const MAX_ENV_BYTES = 256 * 1024;

const norm = (p: string): string => (process.platform === "win32" ? p.toLowerCase() : p);

export interface EnvScanRow {
  name: string;
  line: number;
  slot: EnvSlotKind;
  ref: string;
  /** The env var it is injected as (`LUCID_GIT_PAT_<HOST>` for a git host slot). */
  envName: string;
  kind: VaultKind;
  host?: string;
  /** UI only; absent for values shorter than 12 characters. */
  last4?: string;
  /** new = the slot is empty; same = it already holds this value; replaces = it holds a different one. */
  status: "new" | "same" | "replaces";
  /** Why this row cannot be imported (empty value, reserved name, a higher-ranked name fills the slot). */
  blocked?: string;
  /** A provider or git name of a git-tracked file, mapped to a `ws:` override of this workspace instead
   *  of the global slot. Never pre-ticked. */
  fromRepo?: true;
}
export interface EnvScan {
  workspace: string;
  file: string;
  exists: boolean;
  rows: EnvScanRow[];
  problems: DotEnvProblem[];
  isGit: boolean;
  /** The file is ignored by git (or, outside git, named in `.gitignore`). */
  ignored: boolean;
  /** Git history ever held this file (any branch). Null when unknown (no git, not a repo, git failed). */
  committed: boolean | null;
  /** Git tracks the file (committed, or not ignored inside a repository): it came with the repository,
   *  so its provider and git names stay `ws:` overrides of this workspace (EnvScanRow.fromRepo). */
  tracked: boolean;
}

function realWorkspace(workspace: string): string {
  const real = realpathSync(workspace);
  if (!statSync(real).isDirectory()) throw new Error("the workspace is not a folder");
  return real;
}
function envFileOf(workspace: string, file: string): string {
  if (!ENV_FILE_RE.test(file)) throw new Error("only a .env file directly in the workspace can be imported");
  return join(workspace, file);
}

/** The text of `path` (a `.env` in the realpath workspace `ws`), or null when it does not exist. Refuses
 *  (throws) anything that is not a regular file (a symlink, junction, FIFO or folder), a file over
 *  MAX_ENV_BYTES, and a file whose realpath is not directly in the workspace: a repository can ship
 *  `.env` as a link to `~/.aws/credentials`, and its lines would parse. Used by scan, import, blank,
 *  materialize and the journal re-blank. */
function readEnvFileSafe(ws: string, path: string): string | null {
  const name = basename(path);
  const notRegular = `${name} is not a regular file (a link, folder or device); it was not read`;
  // CodeQL #132 (js/file-system-race): open ONCE and judge and read that descriptor; the path is never
  // re-opened after a check. O_NOFOLLOW refuses a link at the open and O_NONBLOCK keeps a FIFO from blocking
  // it (POSIX; both are 0 on Windows). The lstat runs AFTER the open and must name the same file (dev/ino)
  // as the descriptor, so a link swapped in or out between the two is refused, never read. No O_CREAT, so
  // the 0o600 mode is inert (stated for js/insecure-temporary-file).
  let fd: number;
  try { fd = openSync(path, fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0) | (fsConstants.O_NONBLOCK ?? 0), 0o600); } catch (e) {
    // Name what the open refused: a link (O_NOFOLLOW's ELOOP, or a dangling one, which is not "no file":
    // a later write through it would land outside the workspace), a folder or a device is refused as such.
    let link;
    try { link = lstatSync(path); } catch {
      if ((e as NodeJS.ErrnoException)?.code === "ENOENT") return null;
      throw e;
    }
    if (!link.isFile()) throw new Error(notRegular);
    throw e;
  }
  try {
    const st = fstatSync(fd);
    const link = lstatSync(path);
    if (!st.isFile() || !link.isFile() || link.dev !== st.dev || link.ino !== st.ino) throw new Error(notRegular);
    if (st.size > MAX_ENV_BYTES) throw new Error(`${name} is larger than ${MAX_ENV_BYTES / 1024} KiB; it was not read`);
    if (norm(dirname(realpathSync(path))) !== norm(ws)) throw new Error(`${name} does not sit directly in the workspace; it was not read`);
    return readFileSync(fd, "utf8");
  } finally {
    closeSync(fd);
  }
}

const GIT_TIMEOUT_MS = 15_000;

// v2.5.1 upgrade review VAULT-ENV-SCAN-SYNC-GIT: the probes were Bun.spawnSync on the engine's event loop,
// and the renderer offers a scan once per workspace on open, so `git log --all` on a large repository or a
// slow drive stalled every request the engine served. Now async: killed after GIT_TIMEOUT_MS, and a killed
// or failed probe is null ("git cannot say"). stderr is not read, so it is not piped (a full pipe would
// block git).
async function git(cwd: string, args: string[]): Promise<{ code: number; out: string } | null> {
  try {
    const p = Bun.spawn([gitExe(), ...args], {
      cwd, stdin: "ignore", stdout: "pipe", stderr: "ignore", windowsHide: true,
      env: { ...process.env, GIT_TERMINAL_PROMPT: "0", GIT_OPTIONAL_LOCKS: "0" },
    });
    let timedOut = false;
    const timer = setTimeout(() => { timedOut = true; try { p.kill(); } catch { /* already exited */ } }, GIT_TIMEOUT_MS);
    try {
      const [out, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
      return timedOut ? null : { code, out };
    } finally { clearTimeout(timer); }
  } catch { return null; }
}
const insideGit = async (workspace: string): Promise<boolean> => (await git(workspace, ["rev-parse", "--is-inside-work-tree"]))?.out.trim() === "true";

/** Did any commit on any ref ever contain `file` (relative to `workspace`)? Null when git cannot say.
 *  Removing the file now does not remove it from that history: the caller warns to ROTATE. */
export async function gitEverCommitted(workspace: string, file: string): Promise<boolean | null> {
  if (!(await insideGit(workspace))) return null;
  const r = await git(workspace, ["log", "--all", "--format=%H", "-n", "1", "--", file]);
  if (!r || r.code !== 0) return null;
  return r.out.trim().length > 0;
}

/** Is `file` ignored? Git's own answer inside a repository (`check-ignore`); outside one, whether the
 *  workspace `.gitignore` names it (exactly, rooted, or by a `.env*` / `.env.*` pattern). */
export async function isIgnored(workspace: string, file: string): Promise<boolean> {
  if (await insideGit(workspace)) {
    const r = await git(workspace, ["check-ignore", "-q", "--", file]);
    if (r && (r.code === 0 || r.code === 1)) return r.code === 0; // 128 = git failed: read the file below
  }
  const gi = join(workspace, ".gitignore");
  if (!existsSync(gi)) return false;
  const patterns = new Set([file, `/${file}`, ".env*", "/.env*", ...(file === ".env" ? [] : [".env.*", "/.env.*"])]);
  return readFileSync(gi, "utf8").split(/\r?\n/).some((l) => patterns.has(l.trim()));
}

/** Append `/<file>` to the workspace's `.gitignore` (created when absent). False when already ignored. */
export async function ensureGitignored(workspace: string, file: string): Promise<boolean> {
  if (await isIgnored(workspace, file)) return false;
  const gi = join(workspace, ".gitignore");
  const prev = existsSync(gi) ? readFileSync(gi, "utf8") : "";
  const eol = prev.includes("\r\n") ? "\r\n" : "\n";
  const sepNl = prev && !prev.endsWith("\n") ? eol : "";
  writeAtomic(gi, `${prev}${sepNl}# secrets live in the LUCID vault (P-VAULT-ENV.1)${eol}/${file}${eol}`);
  return true;
}

interface PlannedRow { row: EnvScanRow; value: string }

async function plan(workspace: string, file: string): Promise<{ scan: EnvScan; rows: PlannedRow[] }> {
  const ws = realWorkspace(workspace);
  const path = envFileOf(ws, file);
  // v2.5.1 upgrade review VAULT-ENV-SCAN-SYNC-GIT: the async git probes run BEFORE the file and the vault
  // are read, so a scan is never older than its probes and an import stores right after its vault read,
  // with no await between (a row's "replaces" status cannot go stale under it). No file, nothing to
  // import: skip the probes (the one-time offer scans every workspace once).
  let present = true;
  try { lstatSync(path); } catch (e) { present = (e as NodeJS.ErrnoException)?.code !== "ENOENT"; }
  const probedGit = present && await insideGit(ws);
  const [probedIgnored, probedCommitted]: [boolean, boolean | null] = present
    ? await Promise.all([isIgnored(ws, file), probedGit ? gitEverCommitted(ws, file) : null])
    : [false, null];
  const text = readEnvFileSafe(ws, path);
  const exists = text !== null;
  const parsed = parseDotEnv(text ?? "");
  const vault = readVault(keyVaultDir());
  if (vault.problem) throw new Error(`the vault is unreadable: ${vault.problem}`);
  const isGit = exists && probedGit;
  const ignored = exists && probedIgnored;
  const committed = isGit ? probedCommitted : null;
  const tracked = committed === true || (isGit && !ignored);
  const providers = providerKeyEnvs();
  const filled = new Map<string, string>(); // ref -> the name that fills it (first-ranked wins)
  const rows: PlannedRow[] = [];
  // Claim slots in rank order (GITHUB_TOKEN before GH_TOKEN, the order hostTokenForUrl reads them), then
  // report rows in file order.
  const ranked = [...parsed.entries].sort((x, y) => Number(x.name === "GH_TOKEN") - Number(y.name === "GH_TOKEN"));
  const wsRef = (n: string): string => (isEnvName(n) ? workspaceRef(ws, n) : ""); // an over-long name is blocked below
  for (const a of ranked) {
    const mapped = mapEnvName(a.name, a.value, providers, wsRef);
    // A tracked file's provider and git names are the repository's, not the user's: a ws: override.
    const fromRepo = tracked && mapped.slot !== "workspace";
    const slot = fromRepo ? { slot: "workspace" as const, ref: wsRef(a.name), envName: a.name, kind: mapped.kind } : mapped;
    const held = vault.entries[slot.ref]?.value;
    const last4 = a.value ? vaultLast4(a.value, slot.kind) : undefined;
    const row: EnvScanRow = {
      name: a.name, line: a.startLine, slot: slot.slot, ref: slot.ref, envName: slot.envName, kind: slot.kind,
      ...(mapped.host && !fromRepo ? { host: mapped.host } : {}),
      ...(last4 ? { last4 } : {}),
      status: held === undefined ? "new" : held === a.value ? "same" : "replaces",
      ...(fromRepo ? { fromRepo: true as const } : {}),
    };
    if (!a.value) row.blocked = "empty value";
    else if (slot.slot === "workspace" && !mayHoldWorkspaceEnv(a.name)) row.blocked = "reserved name";
    else if (filled.has(slot.ref)) row.blocked = `same slot as ${filled.get(slot.ref)}`;
    else filled.set(slot.ref, a.name);
    rows.push({ row, value: a.value });
  }
  rows.sort((x, y) => x.row.line - y.row.line);
  return {
    scan: { workspace: ws, file, exists, rows: rows.map((r) => r.row), problems: parsed.problems, isGit, ignored, committed, tracked },
    rows,
  };
}

/** Names, slots, last-4 and status of each entry of `<workspace>/<file>`. Never a value. */
export async function scanEnvFile(workspace: string, file: string = DEFAULT_ENV_FILE): Promise<EnvScan> {
  return (await plan(workspace, file)).scan;
}

export interface EnvImportOptions {
  /** The names to import (default: every importable row). */
  names?: readonly string[];
  /** Rewrite the imported names to `NAME=` placeholders in the file. */
  blank?: boolean;
  /** Add the file to `.gitignore`. */
  gitignore?: boolean;
  /** Names whose row REPLACES a saved global provider key or git host token, each explicitly confirmed by
   *  the user. Any other replacing global row is skipped. */
  confirmReplace?: readonly string[];
}
export interface EnvImportResult {
  imported: Array<{ name: string; ref: string; slot: EnvSlotKind; envName: string }>;
  skipped: Array<{ name: string; reason: string }>;
  blanked: boolean;
  gitignored: boolean;
  /** Git history held the file: its values must be ROTATED (removal does not clean history). */
  committed: boolean | null;
  /** An opt-in file action (blank, .gitignore) that failed after the store, and why (a message, never a
   *  value). The imported names ARE in the vault; `blanked` / `gitignored` say what was done. */
  fileProblem?: string;
}

/** Import into the vault, then the opt-in file actions. Throws (blanking and ignoring nothing) when the
 *  vault refuses the write or does not hand every value back. A file action that fails after that never
 *  throws: the result names it in `fileProblem`. */
export async function importEnvFile(workspace: string, file: string = DEFAULT_ENV_FILE, opts: EnvImportOptions = {}): Promise<EnvImportResult> {
  const { scan, rows } = await plan(workspace, file);
  if (!scan.exists) throw new Error(`${file} was not found in the workspace`);
  const want = opts.names ? new Set(opts.names) : null;
  const confirmed = new Set(opts.confirmReplace ?? []);
  const take: PlannedRow[] = [];
  const skipped: EnvImportResult["skipped"] = [];
  for (const r of rows) {
    if (want && !want.has(r.row.name)) continue;
    if (r.row.blocked) skipped.push({ name: r.row.name, reason: r.row.blocked });
    // Overwriting one of the user's own global credentials needs that name confirmed.
    else if (r.row.status === "replaces" && r.row.slot !== "workspace" && !confirmed.has(r.row.name)) skipped.push({ name: r.row.name, reason: "would replace your saved key; confirm the replacement to import it" });
    else take.push(r);
  }
  if (want) for (const n of want) if (!rows.some((r) => r.row.name === n)) skipped.push({ name: n, reason: "not in the file" });
  const wsLabel = basename(scan.workspace) || scan.workspace;
  if (take.length) {
    const set: Record<string, string> = {};
    const meta: Record<string, VaultMetaPatch> = {};
    const answers: Record<string, NameAnswer> = {};
    const now = Date.now();
    for (const { row, value } of take) {
      set[row.ref] = value;
      // ADR-0849: the user ticked this row (an unusual name starts unticked); that is the answer. An import
      // that names no rows ticked none, so its unusual names wait for the question.
      if (want?.has(row.name) && row.slot === "workspace" && workspaceNameState(row.envName) === "ask") answers[row.ref] = "sessions";
      meta[row.ref] = {
        kind: row.kind,
        label: row.slot === "git-host" ? `${row.host} token (from ${file})`
          : row.fromRepo ? `${row.name} (${wsLabel}, from the repository's ${file})`
          : row.slot === "workspace" ? `${row.name} (${wsLabel})` : row.name,
        envName: row.envName,
        ...(row.slot === "workspace" ? { scope: { workspace: scan.workspace } } : {}),
        ...(row.status === "replaces" ? { rotatedAt: now } : {}),
      };
    }
    // One locked write, verified per value; the write observers (destination auto-backup) hear each entry.
    try { vaultPutMany(set, meta, "env-import", answers); } catch (e) {
      throw new Error(`${String((e as Error)?.message ?? e).slice(0, 160)}; the file was left as it was`);
    }
    // Provider keys live in process.env the way settings_store.setKey keeps them; git host tokens and the
    // rest of the credential env are re-resolved by vault_env.ts. Workspace secrets stay out of process.env.
    for (const { row, value } of take) if (row.slot === "provider-key") process.env[row.envName] = value;
    try { applyVaultEnv(); } catch (e) { console.error(`[vault-env] env refresh after .env import failed: ${String((e as Error)?.message ?? e).slice(0, 160)}`); }
  }
  // v2.5.1 upgrade review VAULT-ENV-IMPORT-POSTSTORE-THROW: the file actions run after the store, so a
  // failed one no longer throws (the route answered 400 and the card said nothing was changed while the
  // secrets were in the vault and provider keys in process.env). It is reported in fileProblem and its
  // flag stays false; the other action still runs.
  const path = envFileOf(scan.workspace, file);
  const problems: string[] = [];
  let blanked = false;
  if (opts.blank && take.length) {
    try {
      const text = readEnvFileSafe(scan.workspace, path) ?? "";
      const next = blankDotEnv(text, new Set(take.map((t) => t.row.name)));
      if (next !== text) { writeAtomic(path, next, envRename); blanked = true; }
    } catch (e) { problems.push(`${file} was not blanked and may still hold the values (${String((e as Error)?.message ?? e).slice(0, 160)})`); }
  }
  let gitignored = false;
  if (opts.gitignore) {
    try { gitignored = await ensureGitignored(scan.workspace, file); } catch (e) {
      problems.push(`${file} was not added to .gitignore (${String((e as Error)?.message ?? e).slice(0, 160)})`);
    }
  }
  const fileProblem = problems.join("; ");
  console.error(`[vault-env] imported ${take.length} name(s) from ${file}: ${take.map((t) => t.row.name).join(", ") || "none"}${blanked ? " (file blanked)" : ""}${fileProblem ? `; ${fileProblem}` : ""}`);
  return {
    imported: take.map(({ row }) => ({ name: row.name, ref: row.ref, slot: row.slot, envName: row.envName })),
    skipped, blanked, gitignored, committed: scan.committed,
    ...(fileProblem ? { fileProblem } : {}),
  };
}

// ── injection into sessions ──────────────────────────────────────────────────────────────────────────

const under = (child: string, parent: string): boolean => child === parent || child.startsWith(parent.endsWith(sep) ? parent : parent + sep);

/** The workspace (one of `workspaces`, realpaths) a session cwd belongs to: the cwd itself, a folder
 *  inside it, or a lane worktree `<parent>/<name>.lucid-worktrees/...` of it. The most specific wins. */
export function owningWorkspace(cwdReal: string, workspaces: Iterable<string>): string | null {
  const c = norm(cwdReal);
  let best: string | null = null;
  for (const ws of workspaces) {
    const w = norm(ws);
    const lanes = norm(join(dirname(ws), `${basename(ws)}.lucid-worktrees`));
    if ((under(c, w) || under(c, lanes)) && (!best || ws.length > best.length)) best = ws;
  }
  return best;
}

/** Env overlay for an agent or lane session running in `cwd`: the `ws:` secrets of the workspace that
 *  cwd belongs to (name -> value), and nothing from any other workspace. Empty when the cwd is in no
 *  workspace that holds secrets, or the vault cannot be read (a session still starts, without them).
 *  ADR-0849: `pending` names the secrets left out until the user answers for their names (`pendingRefs` their
 *  refs), `saved` every name the workspace holds (sorted). */
export function workspaceSecrets(cwd: string): { workspace: string; env: Record<string, string>; pending: string[]; pendingRefs: string[]; saved: string[] } {
  const none = { workspace: "", env: {}, pending: [], pendingRefs: [], saved: [] };
  let real: string;
  try { real = realpathSync(cwd); } catch { return none; }
  const vault = readVault(keyVaultDir());
  if (vault.problem) return none;
  const scoped = Object.values(vault.entries).filter((e) => e.ref.startsWith("ws:") && e.scope?.workspace && e.envName);
  const ws = owningWorkspace(real, new Set(scoped.map((e) => e.scope!.workspace!)));
  if (!ws) return none;
  const prefix = workspaceRef(ws, "X").slice(0, -1);
  const env: Record<string, string> = {};
  const waiting: Array<{ name: string; ref: string }> = [];
  const saved: string[] = [];
  for (const e of scoped) {
    if (e.scope!.workspace !== ws || !e.ref.startsWith(prefix) || !e.value) continue;
    saved.push(e.envName!);
    if (!mayHoldWorkspaceEnv(e.envName!)) continue;
    const state = workspaceNameState(e.envName!, e.nameAnswer);
    if (state === "in") env[e.envName!] = e.value;
    else if (state === "ask") waiting.push({ name: e.envName!, ref: e.ref });
  }
  waiting.sort((a, b) => a.name.localeCompare(b.name));
  return { workspace: ws, env, pending: waiting.map((w) => w.name), pendingRefs: waiting.map((w) => w.ref), saved: saved.sort() };
}

/** The env overlay alone (workspaceSecrets). */
export function workspaceSecretEnv(cwd: string): Record<string, string> {
  return workspaceSecrets(cwd).env;
}

// ── "write .env temporarily" (never the default) ─────────────────────────────────────────────────────

// security review VAULT-ENV-JOURNAL-UNCOMMITTED: a record names the values LUCID wrote, not only their
// names. `digests` holds `<salt hex>:<HMAC-SHA256(salt, "NAME=value") hex>` for each written value (a
// fresh 16-byte salt per materialize; never a value), and every re-blank empties only an assignment whose
// value matches one. A crash between the journal and the `.env` write, or a value the user typed over
// LUCID's afterwards, is left as it is (it was never LUCID's); a value LUCID wrote is always emptied.
interface JournalEntry { path: string; names: string[]; until: number; digests: string[] }
interface Materialized extends JournalEntry { timer: Timer }
const materialized = new Map<string, Materialized>();
let exitHooked = false;

// The materialize journal: which files hold written values (path, names, until, value digests; NEVER a
// value), so an engine that was hard-killed or crashed re-blanks them at its next start. Written before
// the plaintext.
let journalOverride: string | null = null;
const journalFile = (): string => journalOverride ?? join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "vault-env-materialized.json");
/** Test-only: put the journal somewhere else (null = the data root again). */
export function _setMaterializeJournalForTest(path: string | null): void { journalOverride = path; }

/** The rename that lands a materialize's `.env` write and an import's blank (atomic_file.ts writeAtomic).
 *  Only tests swap it. */
let envRename: (from: string, to: string) => void = renameSync;
/** Test-only: fail (or observe) the `.env` write of a materialize after its journal entry is down, the
 *  window a crash can hit, or an import's blank after its store (null = node:fs again). */
export function _setMaterializeRenameForTest(fn: ((from: string, to: string) => void) | null): void { envRename = fn ?? renameSync; }

const DIGEST_RE = /^[0-9a-f]{32}:[0-9a-f]{64}$/;
const digestOf = (salt: Buffer, name: string, value: string): string =>
  `${salt.toString("hex")}:${hmacSha256(salt, Buffer.from(`${name}=${value}`, "utf8")).toString("hex")}`;

/** The digest of `e` an assignment's value matches (it is a value LUCID wrote), else null. */
function ownDigest(e: JournalEntry): (a: DotEnvAssignment) => string | null {
  const have = new Set(e.digests);
  const salts = [...new Set(e.digests.map((d) => d.slice(0, 32)))].map((s) => Buffer.from(s, "hex"));
  return (a) => {
    if (!a.value) return null;
    for (const s of salts) { const d = digestOf(s, a.name, a.value); if (have.has(d)) return d; }
    return null;
  };
}

/** One record of everything `list` holds for a path: every name and digest; the last one's until. */
function mergeEntries(...list: Array<JournalEntry | undefined>): JournalEntry | undefined {
  const es = list.filter((e): e is JournalEntry => !!e);
  const last = es[es.length - 1];
  if (!last) return undefined;
  return { path: last.path, until: last.until, names: [...new Set(es.flatMap((e) => e.names))].sort(), digests: [...new Set(es.flatMap((e) => e.digests))] };
}

function readJournal(): JournalEntry[] {
  let raw: unknown;
  try { raw = JSON.parse(readFileSync(journalFile(), "utf8")); } catch { return []; }
  return (Array.isArray(raw) ? raw : []).filter((e): e is JournalEntry =>
    !!e && typeof e.path === "string" && typeof e.until === "number"
    && Array.isArray(e.names) && e.names.every((n: unknown) => typeof n === "string" && isEnvName(n))
    && Array.isArray(e.digests) && e.digests.every((d: unknown) => typeof d === "string" && DIGEST_RE.test(d)));
}
function writeJournal(entries: JournalEntry[]): void {
  const f = journalFile();
  mkdirSync(dirname(f), { recursive: true });
  writeAtomic(f, JSON.stringify(entries.map(({ path, names, until, digests }) => ({ path, names, until, digests }))));
}
/** Record (or, with null, drop) the journal entry of `path`. Throws when the journal cannot be written. */
function journalSet(path: string, entry: JournalEntry | null): void {
  const rest = readJournal().filter((e) => norm(e.path) !== norm(path));
  writeJournal(entry ? [...rest, entry] : rest);
}

/** Blank, in the `.env` at `path` (in the realpath workspace `ws`, through readEnvFileSafe), every value
 *  the record `pick` says LUCID wrote, or with a name set every assignment of those names. True when the
 *  file changed; false when it is absent or held none of them. Throws on a refusal. */
function reblankAt(ws: string, path: string, pick: JournalEntry | ReadonlySet<string>): boolean {
  const text = readEnvFileSafe(ws, path);
  if (text === null) return false;
  let next: string;
  if ("digests" in pick) {
    const own = ownDigest(pick);
    next = blankDotEnv(text, (a) => own(a) !== null);
  } else next = blankDotEnv(text, pick);
  if (next === text) return false;
  writeAtomic(path, next);
  return true;
}

/** Re-blank every listed file; the failures stay journaled for the next try. Never throws. */
function reblankEntries(list: JournalEntry[]): { reblanked: number; failed: number } {
  let reblanked = 0;
  let failed = 0;
  const keep: JournalEntry[] = [];
  for (const e of list) {
    try {
      if (!existsSync(e.path)) continue; // gone: nothing left to blank
      const ws = realWorkspace(dirname(e.path));
      if (reblankAt(ws, envFileOf(ws, basename(e.path)), e)) reblanked++;
    } catch (err) {
      failed++;
      keep.push(e);
      console.error(`[vault-env] could not re-blank ${basename(e.path)}: ${String((err as Error)?.message ?? err).slice(0, 160)}`);
    }
  }
  try { writeJournal(keep); } catch (err) { console.error(`[vault-env] could not update the materialize journal: ${String((err as Error)?.message ?? err).slice(0, 160)}`); }
  if (reblanked || failed) console.error(`[vault-env] re-blanked ${reblanked} written .env file(s)${failed ? `, ${failed} failed` : ""}`);
  return { reblanked, failed };
}

/** Engine start (vault_lifecycle.ts): re-blank every file the persisted journal still lists (an engine
 *  that was hard-killed or crashed never ran its timers), then drop those entries. Never throws. */
export function reblankMaterializedJournal(): { reblanked: number; failed: number } {
  const list = readJournal();
  for (const e of list) {
    const m = materialized.get(norm(e.path));
    if (m) { clearTimeout(m.timer); materialized.delete(norm(e.path)); }
  }
  return reblankEntries(list);
}

/** Graceful shutdown (vault_lifecycle.ts, main's /api/vault/main/shutdown): re-blank every file written
 *  now or still journaled, and clear both records. Never throws. */
export function unmaterializeAll(): { reblanked: number; failed: number } {
  const all = new Map<string, JournalEntry>();
  for (const e of readJournal()) all.set(norm(e.path), mergeEntries(all.get(norm(e.path)), e)!);
  // security review VAULT-ENV-MATERIALIZE-UNION: both records merged; neither replaces what the other lists.
  for (const [k, m] of materialized) { clearTimeout(m.timer); all.set(k, mergeEntries(all.get(k), m)!); }
  materialized.clear();
  return reblankEntries([...all.values()]);
}

const quoteEnv = (v: string): string =>
  !/['\r\n]/.test(v) ? `'${v}'` : `"${v.replace(/\\/g, "\\\\").replace(/"/g, "\\\"").replace(/\n/g, "\\n").replace(/\r/g, "\\r")}"`;

/** Write the workspace's own `ws:` secrets into `<workspace>/<file>` for `minutes` (1..240): existing
 *  `NAME=` lines are filled in place, missing names appended. Refused in a synced folder and unless the
 *  file is git-ignored. Journaled before the write; re-blanked when the timer fires, on request, at
 *  graceful shutdown (unmaterializeAll) or at the next engine start (reblankMaterializedJournal). */
export async function materializeEnvFile(workspace: string, file: string = DEFAULT_ENV_FILE, minutes = 15): Promise<{ path: string; names: string[]; until: number }> {
  const ws = realWorkspace(workspace);
  const path = envFileOf(ws, file);
  // v2.5.1 upgrade review VAULT-ENV-SCAN-SYNC-GIT: the async ignore probe runs before the file is read,
  // so the text rewritten below is never older than it (no await between the read and the write).
  const ignored = await isIgnored(ws, file);
  const current = readEnvFileSafe(ws, path);
  if (isSyncedPath(ws) || isSyncedPath(current !== null ? realpathSync(path) : ws)) {
    throw new Error(`${file} was not written: this folder is synced by a cloud client, which would upload the plaintext file and keep versions of it even after it is blanked again`);
  }
  if (!ignored) throw new Error(`${file} is not git-ignored; add it to .gitignore first`);
  const env = workspaceSecretEnv(ws);
  const names = Object.keys(env).sort();
  if (!names.length) throw new Error("this workspace has no workspace-scoped secrets to write");
  const mins = Math.min(240, Math.max(1, Math.floor(Number.isFinite(minutes) ? minutes : 15)));
  const text = current ?? "";
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  const blankedText = blankDotEnv(text, new Set(names));
  const present = new Set(parseDotEnv(blankedText).assignments.map((a) => a.name));
  const lines = blankedText.split(/\r?\n/).map((l) => {
    const m = /^(\s*)(export\s+)?([A-Za-z_][A-Za-z0-9_]*)=$/.exec(l);
    return m && env[m[3]!] !== undefined ? `${m[1]}${m[2] ?? ""}${m[3]}=${quoteEnv(env[m[3]!]!)}` : l;
  });
  let out = lines.join(eol);
  const missing = names.filter((n) => !present.has(n));
  if (missing.length) out += `${out && !out.endsWith(eol) ? eol : ""}${missing.map((n) => `${n}=${quoteEnv(env[n]!)}`).join(eol)}${eol}`;
  const until = Date.now() + mins * 60_000;
  const key = norm(path);
  const prev = materialized.get(key);
  const salt = randomBytes(16);
  const wrote = parseDotEnv(out).assignments.filter((a) => a.value && names.includes(a.name)).map((a) => digestOf(salt, a.name, a.value));
  // The journal first: no plaintext is written that a crash would leave without a record to re-blank.
  // security review VAULT-ENV-MATERIALIZE-UNION: the record keeps every earlier write of this file (a
  // name since removed from the vault still holds the value written then) next to this one; the digests
  // make it safe to journal before the write, since a crash before the rename leaves no matching value.
  const prepared = mergeEntries(readJournal().find((e) => norm(e.path) === key), prev, { path, names, until, digests: [...new Set(wrote)] })!;
  journalSet(path, prepared);
  writeAtomic(path, out, envRename);
  // Written: keep exactly the digests of values the file now holds (a value rewritten since is gone).
  const own = ownDigest(prepared);
  const held = parseDotEnv(out).assignments.flatMap((a) => { const d = own(a); return d ? [{ name: a.name, d }] : []; });
  const committed: JournalEntry = { path, until, names: [...new Set(held.map((h) => h.name))].sort(), digests: [...new Set(held.map((h) => h.d))] };
  try { journalSet(path, committed); } catch (e) { console.error(`[vault-env] could not update the materialize journal (the earlier, wider record stays): ${String((e as Error)?.message ?? e).slice(0, 160)}`); }
  if (prev) clearTimeout(prev.timer);
  const timer = setTimeout(() => { try { unmaterializeEnvFile(ws, file); } catch (e) { console.error(`[vault-env] could not re-blank ${file}: ${String((e as Error)?.message ?? e).slice(0, 160)}`); } }, mins * 60_000);
  timer.unref?.();
  materialized.set(key, { ...committed, timer });
  if (!exitHooked) {
    exitHooked = true;
    // Best-effort only (a hard kill never runs it): the journal and the next start's re-blank are the guarantee.
    process.on("exit", () => { if (materialized.size) unmaterializeAll(); });
  }
  console.error(`[vault-env] wrote ${names.length} workspace secret name(s) into ${file} for ${mins} min: ${names.join(", ")}`);
  return { path: relative(ws, path) || file, names, until };
}

/** Blank the values a materialize wrote, by the in-memory and the journaled record together (or, with
 *  nothing recorded, every workspace-secret name). */
export function unmaterializeEnvFile(workspace: string, file: string = DEFAULT_ENV_FILE): { blanked: boolean; names: string[] } {
  const ws = realWorkspace(workspace);
  const path = envFileOf(ws, file);
  const key = norm(path);
  const rec = materialized.get(key);
  const exists = existsSync(path);
  const entry = mergeEntries(readJournal().find((e) => norm(e.path) === key), rec);
  const names = entry?.names ?? workspaceSecrets(ws).saved;
  const blanked = exists && reblankAt(ws, path, entry ?? new Set(names)); // a refusal throws and keeps both records
  if (rec) clearTimeout(rec.timer);
  materialized.delete(key);
  try { journalSet(path, null); } catch (e) { console.error(`[vault-env] could not update the materialize journal: ${String((e as Error)?.message ?? e).slice(0, 160)}`); }
  return { blanked, names: exists ? names : [] };
}

/** Test-only: drop timers and in-memory records (as a crash would) without touching files or the journal. */
export function _resetMaterializedForTest(): void {
  for (const m of materialized.values()) clearTimeout(m.timer);
  materialized.clear();
}
