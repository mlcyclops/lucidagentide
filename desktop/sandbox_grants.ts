// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/sandbox_grants.ts — P-SANDBOX.8: user-approved standing directory grants for the AppContainer.
//
// P-SANDBOX.7 (ADR-0173) contains the agent's exec inside a Windows AppContainer whose container SID can
// read/write ONLY the dirs it was explicitly ACL-granted (workspace + tool dirs). That is correct and
// fail-closed — but absolute: the agent cannot reach a directory the USER wants it to use (a data folder,
// a second repo). This module is the desktop-owned half of the grant flow:
//
//   - the agent calls `sandbox_grant_dir` (harness/omp/sandbox_grant_extension.ts); omp PROMPTS
//     (acp_config.yml) and acp_backend shows the approval dialog;
//   - on the user's "Grant until revoked", acp_backend records the approved {path,mode} in the engine's
//     in-memory ONE-SHOT `pending` slot (approveFolder; never the JSON file, ADR-0824) BEFORE replying
//     allow (defense in depth: the loopback endpoint refuses a POST that no fresh user approval
//     matches, so a forged/replayed request applies nothing);
//   - the /api/sandbox/grant endpoint (dev.ts) consumes the pending slot, applies the DACL ACE via the
//     bundled helper (`lucid-appcontainer --apply-acl`), and records the grant here, in the engine data
//     root the contained agent cannot write (ADR-0827);
//   - the Security panel lists `grants` with a Revoke button → /api/security/sandbox-grant/revoke →
//     `--revoke-acl` + removeGrant (revokeSavedGrant);
//   - rows from the pre-ADR-0827 store in ~/.omp are imported once as `unconfirmed`: listed and revocable,
//     never launched until the user adds the folder again (migrateLegacyGrants).
//
// Every persistent host mutation is therefore user-approved, logged, listed, and reversible.
// Store shape mirrors egress_policy (pure updaters over a small JSON file); persistence mirrors
// settings_store (one fd for write + fchmod 0600 best-effort).

import { closeSync, existsSync, fchmodSync, mkdirSync, openSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, win32 } from "node:path";
import { engineDataRoot } from "./incident_store.ts";
import { powershellExe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { managedConfig, managedSandboxFolders } from "./managed_config.ts";
import { policyFolderPlan, refuseGrantPath, type PolicyFolderPlan } from "./sandbox_control.ts";

/** "rx" = read-only (GENERIC_READ|GENERIC_EXECUTE); "rw" = read-write (GENERIC_ALL). Helper vocabulary. */
export type GrantMode = "rx" | "rw";

export interface SandboxGrant {
  path: string;
  mode: GrantMode;
  grantedAt: string; // ISO
  reason: string;
  /** ADR-0827: imported from the pre-0827 store in ~/.omp, which the agent could write. Listed and revocable,
   *  never launched; the user's Add folder or grant flow replaces it with a confirmed row. */
  unconfirmed?: true;
  /** ADR-0827: an unconfirmed row for a folder LUCID no longer grants (refuseGrantPath: too broad, or it holds or
   *  sits inside the engine data root). Kept so its folder's Windows permission can still be revoked. */
  revokeOnly?: true;
}

/** The one-shot approved-pending slot acp_backend fills on the user's allow, consumed by the endpoint. */
export interface PendingGrant {
  path: string;
  mode: GrantMode;
  reason: string;
  at: string; // ISO — a stale approval no longer matches (see PENDING_MAX_AGE_MS)
}

export interface SandboxGrantsStore {
  grants: SandboxGrant[];
  pending?: PendingGrant;
}

/** An approval older than this can no longer be consumed — the tool executes right after the user's
 *  click, so minutes of slack is plenty; a forgotten slot must not stay claimable forever. */
export const PENDING_MAX_AGE_MS = 5 * 60_000;

/** PURE: the case/separator-normalized key two Windows paths are compared under (mirrors the
 *  aclTargets dedupe key in tools/appcontainer/lucid_appcontainer.ts). */
export function normalizeGrantPath(p: string): string {
  return p.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

/** PURE: fold a granted directory into the store (newest first). Re-granting the same dir replaces the
 *  old record — the helper's SetEntriesInAclW merge makes the ACE side idempotent, so one row per dir. */
export function addGrant(store: SandboxGrantsStore, grant: SandboxGrant): SandboxGrantsStore {
  const key = normalizeGrantPath(grant.path);
  return { ...store, grants: [grant, ...store.grants.filter((g) => normalizeGrantPath(g.path) !== key)] };
}

/** PURE: drop a grant record by path (normalized compare). */
export function removeGrant(store: SandboxGrantsStore, path: string): SandboxGrantsStore {
  const key = normalizeGrantPath(path);
  return { ...store, grants: store.grants.filter((g) => normalizeGrantPath(g.path) !== key) };
}

/** PURE: park the user-approved {path,mode} for the endpoint to consume. Overwrites any prior slot —
 *  only the LATEST approval is claimable (one dialog, one claim). */
export function setPending(store: SandboxGrantsStore, pending: PendingGrant): SandboxGrantsStore {
  return { ...store, pending };
}

/**
 * PURE: claim the pending approval for {path,mode}. ONE-SHOT and fail-closed: ANY claim attempt clears
 * the slot (matched or not — a mismatched probe must not leave a still-claimable approval behind), and
 * `ok` is true only when a FRESH pending slot names the same normalized path and the same mode.
 */
export function consumePending(store: SandboxGrantsStore, path: string, mode: GrantMode, nowMs: number): { store: SandboxGrantsStore; ok: boolean; reason?: string } {
  const { pending, ...rest } = store;
  const cleared: SandboxGrantsStore = { ...rest, grants: store.grants };
  if (!pending) return { store: cleared, ok: false, reason: "no pending approval" };
  const age = nowMs - Date.parse(pending.at);
  if (!(age >= 0 && age <= PENDING_MAX_AGE_MS)) return { store: cleared, ok: false, reason: "the approval expired" };
  if (normalizeGrantPath(pending.path) !== normalizeGrantPath(path)) return { store: cleared, ok: false, reason: "path does not match the approval" };
  if (pending.mode !== mode) return { store: cleared, ok: false, reason: "mode does not match the approval" };
  return { store: cleared, ok: true };
}

// ADR-0824: both the dialog (acp_backend) and the endpoint (dev.ts) run in the desktop engine. A pending
// approval is never read from or written to the grants file (an older build kept it in the agent-writable
// ~/.omp, where a forged `pending` row let the agent approve its own grant).
let approvals: SandboxGrantsStore = { grants: [] };

/** Park the user-approved {path,mode} in engine memory (only the latest approval is claimable). */
export function approveFolder(pending: PendingGrant): void {
  approvals = setPending(approvals, pending);
}

/** Claim the parked approval: one-shot and fail-closed, exactly as consumePending. */
export function claimFolder(path: string, mode: GrantMode, nowMs: number): { ok: boolean; reason?: string } {
  const { store, ok, reason } = consumePending(approvals, path, mode, nowMs);
  approvals = store;
  return { ok, reason };
}

// ── thin persistence (env seam for tests, like LUCID_GUI_SETTINGS_FILE) ───────────────────────────────
// ADR-0827: a saved row puts a folder on every MXC launch, so the store lives in the engine data root
// (Electron's userData), which the contained agent is never granted. ~/.omp is agent-writable: a row
// there is unauthenticated, and an explicit ACE on the folder proves nothing (the helper backend leaves
// one on every workspace it ever launched in).

/** Why no folder can be granted when there is no engine store (a standalone dev engine). */
export const NO_GRANT_STORE = "folder grants need the desktop app's data folder (LUCID_DATA_ROOT outside ~/.omp)";

/** The grant store: LUCID_SANDBOX_GRANTS_FILE (test seam), else `<engine data root>/sandbox-grants.json`,
 *  else null (no data root outside ~/.omp: nothing is read, and nothing can be granted). */
export function grantsFile(env: Record<string, string | undefined> = process.env, home: string = homedir()): string | null {
  if (env.LUCID_SANDBOX_GRANTS_FILE) return env.LUCID_SANDBOX_GRANTS_FILE;
  // `?? ""`: an undefined argument would fall back to engineDataRoot's process.env default.
  const root = engineDataRoot(env.LUCID_DATA_ROOT ?? "", home);
  return root ? join(root, "sandbox-grants.json") : null;
}

/** The pre-ADR-0827 store in the agent-writable ~/.omp. Read only by migrateLegacyGrants; none under the
 *  test seam, so a test never reads the real profile. */
export function legacyGrantsFile(env: Record<string, string | undefined> = process.env, home: string = homedir()): string | null {
  return env.LUCID_SANDBOX_GRANTS_FILE ? null : join(home, ".omp", "lucid-sandbox-grants.json");
}

export function loadGrants(file: string | null = grantsFile()): SandboxGrantsStore {
  if (!file) return { grants: [] };
  try {
    const fd = openSync(file, "r"); // throws when missing → empty store
    try {
      const s = JSON.parse(readFileSync(fd, "utf8")) as SandboxGrantsStore;
      // ADR-0824: never `pending` (approvals live in engine memory), and only well-formed rows.
      return { grants: Array.isArray(s.grants) ? s.grants.filter(g => typeof g?.path === "string" && (g.mode === "rx" || g.mode === "rw") && typeof g.grantedAt === "string" && typeof g.reason === "string") : [] };
    } finally { closeSync(fd); }
  } catch { return { grants: [] }; }
}

/** Callers that apply an ACE check grantsFile() first (NO_GRANT_STORE), so a grant is never applied
 *  without a row the panel can list and revoke. */
export function saveGrants(s: SandboxGrantsStore, file: string | null = grantsFile()): void {
  if (!file) throw new Error(NO_GRANT_STORE);
  try { mkdirSync(dirname(file), { recursive: true }); } catch { /* exists */ }
  const fd = openSync(file, "w");
  try {
    writeFileSync(fd, JSON.stringify({ grants: s.grants }, null, 2), "utf8");
    try { fchmodSync(fd, 0o600); } catch { /* best-effort on Windows */ }
  } finally { closeSync(fd); }
}

/** The Security panel's list (already newest-first — addGrant unshifts). */
export function sandboxGrantsView(): SandboxGrant[] {
  return loadGrants().grants;
}

// ── the helper edge (NOT pure): apply / check / revoke one DACL ACE via lucid-appcontainer ────────────

/** Single-quote a token for a PowerShell -ArgumentList element ('' escapes an embedded quote). */
function psQuote(a: string): string {
  return `'${a.replace(/'/g, "''")}'`;
}

function runHelper(helper: string, args: string[]): { code: number; stderr: string } {
  const r = Bun.spawnSync([helper, ...args], { stdout: "pipe", stderr: "pipe" });
  return { code: r.exitCode ?? 3, stderr: new TextDecoder().decode(r.stderr).trim() };
}

/** Re-run a failed helper subcommand ELEVATED (UAC) — used only when the un-elevated attempt failed with
 *  Win32 err=5 (ERROR_ACCESS_DENIED: the user lacks WRITE_DAC on the dir). Start-Process -Verb RunAs
 *  cannot pipe the child's stderr back, so the caller MUST re-check the outcome via `--check-acl`. */
function runHelperElevated(helper: string, args: string[]): boolean {
  const list = args.map(psQuote).join(",");
  const cmd = `$p = Start-Process -FilePath ${psQuote(helper)} -ArgumentList ${list} -Verb RunAs -Wait -PassThru; exit $p.ExitCode`;
  const r = Bun.spawnSync([powershellExe(), "-NoProfile", "-Command", cmd], { stdout: "pipe", stderr: "pipe" });
  return (r.exitCode ?? 1) === 0;
}

/** P-SANDBOX.12 (ADR-0390): (un)register the one-time loopback exemption from the Security panel. It needs
 *  admin, so it always goes through the same UAC path as the ACL retries above. The exit code of an
 *  elevated Start-Process is only "the prompt was accepted and the helper ran"; the caller re-checks the
 *  real state (loopbackExempted, after resetLoopbackExemptCache) before reporting success. */
export function setLoopbackRegistrationElevated(helper: string, register: boolean): boolean {
  return runHelperElevated(helper, [register ? "--register-loopback" : "--unregister-loopback"]);
}

/** Does the container SID currently hold an ACE on `path`? (helper `--check-acl`: 0 yes, 1 no). */
export function checkGrantAce(helper: string, path: string): boolean {
  return runHelper(helper, ["--check-acl", path]).code === 0;
}

/**
 * Apply the inheritable container-SID ACE for `mode` on `path` via `--apply-acl`. When the un-elevated
 * attempt fails with err=5 (no WRITE_DAC), retry ONCE elevated (UAC prompt) and trust only a mode-specific
 * --verify-grant check, never the elevated exit path alone. Returns a human-readable verdict for the agent.
 */
export function applyGrantAce(helper: string, mode: GrantMode, path: string): { ok: boolean; detail: string } {
  // ADR-0824: every caller gets the same breadth check, and a junction, symlink, 8.3 name or subst
  // drive cannot carry the ACE to a folder the path does not name.
  const refused = refuseGrantPath(path, homedir(), engineDataRoot());
  if (refused) return { ok: false, detail: refused };
  try {
    if (normalizeGrantPath(realpathSync.native(path)) !== normalizeGrantPath(path)) {
      return { ok: false, detail: "choose the resolved local directory directly" };
    }
  } catch { return { ok: false, detail: "the directory is unavailable" }; }
  // GRANT_ACCESS merges rights. It cannot downgrade a previous write ACE to read-only.
  if (mode === "rx" && runHelper(helper, ["--verify-grant", "rw", path]).code === 0) {
    return { ok: false, detail: "Revoke the existing read-write grant before adding read-only access." };
  }
  const r = runHelper(helper, ["--apply-acl", mode, path]);
  if (r.code === 0) return { ok: true, detail: `acl grant ${mode} applied` };
  if (r.stderr.includes("err=5")) {
    const launched = runHelperElevated(helper, ["--apply-acl", mode, path]);
    if (launched && runHelper(helper, ["--verify-grant", mode, path]).code === 0) return { ok: true, detail: `acl grant ${mode} applied (elevated)` };
    return { ok: false, detail: `elevated retry ${launched ? "did not take effect" : "was refused"} · ${r.stderr || `exit ${r.code}`}` };
  }
  return { ok: false, detail: r.stderr || `helper exit ${r.code}` };
}

/** Strip every container-SID ACE on `path` via `--revoke-acl` — same shape (and err=5 elevated retry,
 *  re-checked: revoked means `--check-acl` now says ABSENT) as applyGrantAce. */
export function revokeGrantAce(helper: string, path: string): { ok: boolean; detail: string } {
  const r = runHelper(helper, ["--revoke-acl", path]);
  if (r.code === 0) return { ok: true, detail: "acl revoked" };
  if (r.stderr.includes("err=5")) {
    const launched = runHelperElevated(helper, ["--revoke-acl", path]);
    if (launched && !checkGrantAce(helper, path)) return { ok: true, detail: "acl revoked (elevated)" };
    return { ok: false, detail: `elevated retry ${launched ? "did not take effect" : "was refused"} · ${r.stderr || `exit ${r.code}`}` };
  }
  return { ok: false, detail: r.stderr || `helper exit ${r.code}` };
}

/** Whether the container SID holds an explicit ACE on `path` (helper `--check-acl`: 0 present, 1 absent, else the
 *  check failed). A folder that no longer exists carries no ACE. */
export function grantAceState(helper: string, path: string): "present" | "absent" | "unknown" {
  if (!existsSync(path)) return "absent";
  const code = runHelper(helper, ["--check-acl", path]).code;
  return code === 0 ? "present" : code === 1 ? "absent" : "unknown";
}

/** The Security panel's Revoke, for a confirmed or an unconfirmed row alike: the Windows ACL first (an unconfirmed
 *  row's folder can still carry a live ACE), and the row leaves the list only when that succeeded (an ACE that
 *  persists while the panel forgets it would be invisible standing access). When the folder is gone or the helper
 *  says it carries no ACE, there is nothing to revoke and no DACL is rewritten (an imported row can name a whole
 *  drive, where a rewrite would walk every folder on it); "unknown" revokes as before. No engine store: no row. */
export function revokeSavedGrant(path: string, revokeAce: (path: string) => { ok: boolean; detail: string }, file: string | null = grantsFile(),
  aceState: (path: string) => "present" | "absent" | "unknown" = () => "unknown"): { ok: boolean; detail: string } {
  const r = aceState(path) === "absent" ? { ok: true, detail: "no Windows permission was left on this folder" } : revokeAce(path);
  if (r.ok && file) saveGrants(removeGrant(loadGrants(file), path), file);
  return r;
}

// ── P-SANDBOX.14 (ADR-0394): the admin-approved folders, resolved for this user and host ───────────────
/** At most this many saved folders are verified per launch: each check spawns the helper synchronously on
 *  the launch path, so a long list would delay every agent start. */
export const MXC_FOLDER_CHECKS_MAX = 16;

/** A saved row's folder as a literal path (separators folded, no trailing slash), or null when the row is malformed
 *  or not literal (`..`, a device or stream name, a control character). Breadth is not checked here. */
function literalPath(row: SandboxGrant): string | null {
  if (typeof row?.path !== "string" || (row.mode !== "rx" && row.mode !== "rw")) return null;
  const trimmed = row.path.replace(/\//g, "\\").replace(/\\+$/, "");
  const path = /^[a-z]:$/i.test(trimmed) ? `${trimmed}\\` : trimmed; // a drive root keeps its backslash ("C:" is relative)
  if (!path || win32.normalize(path) !== path || /[\x00-\x1f:*?"<>|]/.test(path.slice(2))) return null;
  return path;
}

/** literalPath, and null as well when the folder is too broad or touches the data root (refuseGrantPath). */
function literalGrantPath(row: SandboxGrant, home: string, dataRoot: string | null): string | null {
  const path = literalPath(row);
  return path && !refuseGrantPath(path, home, dataRoot) ? path : null;
}

/** ADR-0827. `grants` come from the engine store (loadGrants), which the contained agent cannot write; each
 *  row must still pass `verify` (an explicit Windows grant for the mode), so a stale row adds nothing, and an
 *  `unconfirmed` row (imported from ~/.omp) is never launched. `dataRoot` is engineDataRoot (refuseGrantPath).
 * Unlike managed paths, user picks are literal. Never expand variables or follow a moved junction. */
export function mxcFolderPlan(policy: PolicyFolderPlan, grants: readonly SandboxGrant[], home: string, dataRoot: string | null,
  verify: (path: string, mode: GrantMode) => boolean): PolicyFolderPlan {
  const seen = new Set([...policy.grantRx, ...policy.grantRw].map(normalizeGrantPath));
  const plan: PolicyFolderPlan = { grantRx: [], grantRw: [], skipped: [] };
  const readers = policy.grantRx.map(p => normalizeGrantPath(p) + "\\");
  let checks = 0;
  for (const row of grants) {
    if (row.unconfirmed) {
      const entry = literalPath(row);
      if (entry) plan.skipped.push({ entry, why: row.revokeOnly ? "not confirmed, and LUCID no longer grants this folder: revoke it in Security" : "not confirmed: add the folder again in Security to use it" });
      continue;
    }
    const path = literalGrantPath(row, home, dataRoot);
    if (!path) continue;
    const key = normalizeGrantPath(path);
    if (seen.has(key)) continue;
    seen.add(key); // newest first; never fall through to an older, broader permission
    if (row.mode === "rw" && readers.some(p => key.startsWith(p) || p.startsWith(key + "\\"))) continue;
    if (checks >= MXC_FOLDER_CHECKS_MAX) {
      plan.skipped.push({ entry: path, why: `over the limit of ${MXC_FOLDER_CHECKS_MAX} saved folders per launch` });
      continue;
    }
    checks++;
    if (!verify(path, row.mode)) {
      plan.skipped.push({ entry: path, why: "no verified Windows grant for this folder and mode" });
      continue;
    }
    (row.mode === "rw" ? plan.grantRw : plan.grantRx).push(path);
  }
  return plan;
}

/** The reason an imported row carries (the old file's own reason and date are the agent's to write). */
export const UNCONFIRMED_GRANT_REASON = "found in the old grant list in ~/.omp, which the agent could edit";

/** At most this many rows are imported from the old list. Far above what a person grants by hand; a longer list was
 *  written by the agent, and the rows past it are logged by path so a live permission can still be found. */
export const LEGACY_GRANT_IMPORT_MAX = 256;

/**
 * ADR-0827: import the pre-0827 store in ~/.omp into the engine store, then delete it. Its rows are unauthenticated
 * (the agent can write the file, and an ACE on a former helper workspace proves nothing), so every well-formed,
 * literal row becomes an `unconfirmed` row: listed in Security and revocable (its folder may still carry a live
 * ACE), never launched until the user adds the folder again, which saves a confirmed row. A row for a folder LUCID
 * no longer grants (refuseGrantPath: a whole drive, the home folder or a parent of it, the data root) is imported
 * too, as `revokeOnly`: an older build may have granted it, and dropping the row while the old file is deleted would
 * leave its ACE with nothing to revoke. No helper runs; the old reason and date are not kept. A folder the engine
 * store already lists keeps its row. Should the delete fail, a later import is harmless: unconfirmed rows never
 * launch. Never throws (boot calls it); returns how many rows were imported.
 */
export function migrateLegacyGrants(file: string | null = grantsFile(), legacy: string | null = legacyGrantsFile(),
  home: string = homedir(), dataRoot: string | null = engineDataRoot(), now: Date = new Date()): number {
  if (!file || !legacy || !existsSync(legacy)) return 0;
  const store = loadGrants(file);
  const seen = new Set(store.grants.map(g => normalizeGrantPath(g.path)));
  const candidates = loadGrants(legacy).grants;
  const imported: SandboxGrant[] = [];
  const over: string[] = [];
  for (const row of candidates) {
    const path = literalPath(row);
    if (!path || seen.has(normalizeGrantPath(path))) continue;
    seen.add(normalizeGrantPath(path)); // newest first: one row per folder
    if (imported.length >= LEGACY_GRANT_IMPORT_MAX) { over.push(path); continue; }
    imported.push({ path, mode: row.mode, grantedAt: now.toISOString(), reason: UNCONFIRMED_GRANT_REASON, unconfirmed: true,
      ...(refuseGrantPath(path, home, dataRoot) ? { revokeOnly: true as const } : {}) });
  }
  try {
    if (imported.length) saveGrants({ grants: [...store.grants, ...imported] }, file);
  } catch (e) { // the old file stays, so the next boot tries again
    console.error(`[sandbox] the old folder grant list was not imported: ${(e as Error).message} (ADR-0827)`);
    return 0;
  }
  console.error(`[sandbox] imported ${imported.length} of ${candidates.length} saved folder grants from ~/.omp as unconfirmed; add a folder again in Security to use it (ADR-0827)`);
  if (over.length) console.error(`[sandbox] the old grant list had more than ${LEGACY_GRANT_IMPORT_MAX} folders; not imported (any Windows permission on them stays until removed by hand): ${over.join("; ").slice(0, 4000)} (ADR-0827)`);
  try { rmSync(legacy, { force: true }); }
  catch (e) { console.error(`[sandbox] could not delete ${legacy}: ${(e as Error).message}; a later import adds only unconfirmed rows (ADR-0827)`); }
  return imported.length;
}

/** The launch check for one saved folder: an existing, literal directory carrying the helper's explicit,
 *  inheritable grant for `mode`. A stale, replaced or inaccessible directory is false, never a new ACL. */
function verifiedFolder(helper: string): (path: string, mode: GrantMode) => boolean {
  return (path, mode) => {
    try {
      if (!statSync(path).isDirectory() || normalizeGrantPath(realpathSync.native(path)) !== normalizeGrantPath(path)) return false;
      return runHelper(helper, ["--verify-grant", mode, path]).code === 0;
    } catch { return false; }
  };
}

/** A stale, replaced or inaccessible directory must not break startup or create a new ACL. */
export function verifiedMxcFolders(helper: string, policy: PolicyFolderPlan): PolicyFolderPlan {
  const plan = mxcFolderPlan(policy, loadGrants().grants, homedir(), engineDataRoot(), verifiedFolder(helper));
  for (const skip of plan.skipped) console.error("[sandbox] skipped folder: %s (%s)", skip.entry, skip.why);
  return plan;
}

/** The managed folder lists expanded and checked against this machine (see policyFolderPlan). Impure edge:
 *  reads managed policy, the environment, and the filesystem. `log` names each skipped entry in the engine
 *  log (the spawn path logs; the panel's poll reads quietly). */
export function managedPolicyFolderPlan(log = true): PolicyFolderPlan {
  const { read, readWrite } = managedSandboxFolders(managedConfig().config);
  if (!read.length && !readWrite.length) return { grantRx: [], grantRw: [], skipped: [] };
  const isDir = (p: string) => { try { return statSync(p).isDirectory(); } catch { return false; } };
  const plan = policyFolderPlan({ read, readWrite, env: process.env, home: homedir(), dataRoot: engineDataRoot(), isDir });
  if (log) for (const s of plan.skipped) console.error(`[sandbox] policy folder skipped: ${s.entry} (${s.why})`);
  return plan;
}
