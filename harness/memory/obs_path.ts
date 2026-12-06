// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/memory/obs_path.ts - P-UPDATE.2 (ADR-0742): where agent_obs.duckdb lives.
//
// The gate child used to write the DB beside the repo, which in a packaged install is resources/repo:
// every NSIS update deletes that folder, so gate history and telemetry were wiped on each update. A
// packaged engine now keeps the DB in its data root (Electron's userData, LUCID_DATA_ROOT). The engine
// passes that root to every omp child through the inherited environment, so the gate child and the
// engine's read-only readers resolve the same path from the same two variables. A source checkout
// keeps the repo-root path.
//
// The DB path is pure: it never depends on whether the one-time move below succeeded, so a failed move
// leaves the gate on the data-root path (a fresh DB there), never on the install folder and never
// without its DB path. The gate's block decision does not read the DB at all (invariant 3).

import { closeSync, linkSync, lstatSync, mkdirSync, openSync, renameSync, statSync, unlinkSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join } from "node:path";
import { mirrorPathFor } from "./obs_mirror.ts";

export const OBS_DB_FILE = "agent_obs.duckdb";

/** The DB path. Packaged means main.ts set LUCID_RESOURCES (it passes "" when not packaged); a dev
 *  Electron run also sets LUCID_DATA_ROOT but keeps the repo-root path. A packaged run whose data root is
 *  missing or relative (a scrubbed child env, a launcher that sets only LUCID_RESOURCES) falls back to
 *  ~/.omp, the same user-writable root dev.ts and engine_discovery.ts use. Never the install folder. */
export function obsDbPath(
  env: Readonly<Record<string, string | undefined>>,
  repoRoot: string,
  home: string = homedir(),
): string {
  if (!env.LUCID_RESOURCES) return join(repoRoot, OBS_DB_FILE);
  const dataRoot = env.LUCID_DATA_ROOT ?? "";
  if (isAbsolute(dataRoot)) return join(dataRoot, OBS_DB_FILE);
  process.stderr.write(`[obs] packaged run without an absolute LUCID_DATA_ROOT (${JSON.stringify(dataRoot)}); gate DB under ~/.omp\n`);
  return join(home, ".omp", OBS_DB_FILE);
}

/** The DB and every sibling that belongs to it: DuckDB's WAL and the dashboard mirror (obs_mirror.ts). */
export function obsDbFiles(dbPath: string): string[] {
  return [dbPath, `${dbPath}.wal`, mirrorPathFor(dbPath)];
}

export type ObsMove = "moved" | "absent" | "kept-target" | "failed" | "busy";

type MoveFs = {
  existsSync(p: string): boolean;
  renameSync(a: string, b: string): void;
  linkSync?(a: string, b: string): void;
  unlinkSync?(p: string): void;
};

/** lstat, not stat: a dangling symlink at the target counts as present (never replaced). */
function lexists(p: string): boolean {
  try { lstatSync(p); return true; } catch { return false; }
}

const DEFAULT_FS: MoveFs = { existsSync: lexists, renameSync, linkSync, unlinkSync };

/** Move one file without ever replacing what sits at dst: link (fails EEXIST on any entry, symlinks
 *  included) then unlink the source. A volume that refuses hard links falls back to a rename. */
function moveNoReplace(fs: MoveFs, src: string, dst: string): void {
  if (fs.linkSync && fs.unlinkSync) {
    try {
      fs.linkSync(src, dst);
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code === "EEXIST") throw e;
      if (fs.existsSync(dst)) throw e;
      fs.renameSync(src, dst);
      return;
    }
    try {
      fs.unlinkSync(src);
    } catch (e) {
      fs.unlinkSync(dst); // undo the link so the caller's rollback sees this pair as not moved
      throw e;
    }
    return;
  }
  fs.renameSync(src, dst);
}

/** The first launch of a version that keeps the DB in the data root: move an install-folder DB there.
 *  A move only, never a merge or a copy. Any entry already at the target (a dangling symlink too) means
 *  the target wins and nothing is touched. A move that throws part way moves back what already moved,
 *  so both sides stay as they were. Never throws. */
export function moveLegacyObsDb(from: string, to: string, fs: MoveFs = DEFAULT_FS): ObsMove {
  try {
    if (!fs.existsSync(from)) return "absent";
    const dsts = obsDbFiles(to);
    const pairs = obsDbFiles(from).map((f, i) => [f, dsts[i]!] as const);
    if (pairs.some(([, dst]) => fs.existsSync(dst))) return "kept-target";
    const moved: (readonly [string, string])[] = [];
    try {
      for (const pair of pairs) {
        if (!fs.existsSync(pair[0])) continue;
        moveNoReplace(fs, pair[0], pair[1]);
        moved.push(pair);
      }
      return "moved";
    } catch {
      for (const [src, dst] of moved.reverse()) {
        try { fs.renameSync(dst, src); } catch { /* the target copy stays; the next launch keeps it */ }
      }
      return "failed";
    }
  } catch {
    return "failed";
  }
}

const LOCK_STALE_MS = 60_000;

/** The engine's one-time move, run at startup before it spawns any omp child, so the gate children never
 *  race it (they only open DB_PATH). An exclusive lock file in the data root keeps two engines on one data
 *  root (Agent and Creator) from moving at once: the loser returns "busy" and leaves the files alone. A
 *  "failed" result is written to stderr. Never throws. */
export function migrateLegacyObsDb(
  env: Readonly<Record<string, string | undefined>>,
  repoRoot: string,
  log: (line: string) => void = (l) => process.stderr.write(`${l}\n`),
  fs: MoveFs = DEFAULT_FS,
): ObsMove {
  const from = join(repoRoot, OBS_DB_FILE);
  const to = obsDbPath(env, repoRoot);
  if (to === from) return "absent";
  const lock = join(dirname(to), ".agent_obs.move.lock");
  let fd: number;
  try {
    mkdirSync(dirname(to), { recursive: true });
    fd = openSync(lock, "wx");
  } catch {
    try {
      if (Date.now() - statSync(lock).mtimeMs <= LOCK_STALE_MS) return "busy";
      unlinkSync(lock);
      fd = openSync(lock, "wx");
    } catch {
      return "busy";
    }
  }
  try {
    const r = moveLegacyObsDb(from, to, fs);
    if (r === "failed") log(`[obs] moving the legacy gate DB ${from} -> ${to} failed; the gate opens ${to}`);
    return r;
  } finally {
    try { closeSync(fd); unlinkSync(lock); } catch { /* best-effort */ }
  }
}
