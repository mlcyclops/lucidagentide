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

import { closeSync, constants as fsConstants, copyFileSync, fsyncSync, linkSync, lstatSync, mkdirSync, openSync, readFileSync, renameSync, statSync, unlinkSync, writeFileSync } from "node:fs";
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
  /** Cross-volume fallback: copy src to a dst that must not exist, fsync it, verify the size. */
  copyNoReplace?(a: string, b: string): void;
};

/** lstat, not stat: a dangling symlink at the target counts as present (never replaced). */
function lexists(p: string): boolean {
  try { lstatSync(p); return true; } catch { return false; }
}

/** Copy with COPYFILE_EXCL (never replaces), fsync, and a size check; a failed check removes the copy. */
function copyNoReplace(src: string, dst: string): void {
  copyFileSync(src, dst, fsConstants.COPYFILE_EXCL);
  try {
    const fd = openSync(dst, "r+");
    try { fsyncSync(fd); } finally { closeSync(fd); }
    if (statSync(dst).size !== statSync(src).size) throw new Error(`size mismatch copying ${src} -> ${dst}`);
  } catch (e) {
    try { unlinkSync(dst); } catch { /* best-effort */ }
    throw e;
  }
}

const DEFAULT_FS: MoveFs = { existsSync: lexists, renameSync, linkSync, unlinkSync, copyNoReplace };

const code = (e: unknown) => (e as NodeJS.ErrnoException).code;

/** Move one file without ever replacing what sits at dst: link (fails EEXIST on any entry, symlinks
 *  included) then unlink the source. A volume that refuses hard links falls back to a rename; a
 *  cross-volume layout (EXDEV) falls back to copy + fsync + size check + unlink of the source. */
function moveNoReplace(fs: MoveFs, src: string, dst: string): void {
  if (fs.linkSync && fs.unlinkSync) {
    try {
      fs.linkSync(src, dst);
    } catch (e) {
      if (code(e) === "EEXIST") throw e;
      if (fs.existsSync(dst)) throw e;
      try {
        fs.renameSync(src, dst);
      } catch (re) {
        if (code(re) !== "EXDEV" || !fs.copyNoReplace) throw re;
        fs.copyNoReplace(src, dst);
        try { fs.unlinkSync(src); } catch (ue) { fs.unlinkSync(dst); throw ue; }
      }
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
 *  A move only, never a merge. Any entry already at the target (a dangling symlink too) means the target
 *  wins and nothing is touched. A move that throws part way moves back what already moved, so both sides
 *  stay as they were. Never throws. */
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
        try { moveNoReplace(fs, dst, src); } catch { /* the target copy stays; the next launch keeps it */ }
      }
      return "failed";
    }
  } catch {
    return "failed";
  }
}

/** A lock is held for milliseconds; one older than this was left by a crashed engine. */
const LOCK_STALE_MS = 10_000;
const LOCK_WAIT_MS = 2_000;
const LOCK_POLL_MS = 100;
export const LOCK_FILE = ".agent_obs.move.lock";
/** Written when a launch could not move the legacy DB. The gate then creates a fresh DB at the target, so
 *  the next launch would see "kept-target" forever; with this marker it sets that fresh DB aside instead. */
export const PENDING_FILE = ".agent_obs.move.pending";

function sleepSync(ms: number): void {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/** Take the lock, or null. A fresh lock held by another engine is waited on briefly; a stale one is taken
 *  over, and the takeover is confirmed by reading our own token back (two engines taking over the same
 *  stale lock: the one whose token is not there backs off). */
function acquireLock(lock: string, now: () => number): number | null {
  const token = `${process.pid}:${Math.random().toString(36).slice(2)}`;
  const deadline = now() + LOCK_WAIT_MS;
  for (;;) {
    try {
      const fd = openSync(lock, "wx");
      writeFileSync(fd, token);
      return fd;
    } catch { /* held */ }
    try {
      if (now() - statSync(lock).mtimeMs > LOCK_STALE_MS) {
        unlinkSync(lock);
        const fd = openSync(lock, "wx");
        writeFileSync(fd, token);
        if (readFileSync(lock, "utf8") === token) return fd;
        closeSync(fd);
        return null;
      }
    } catch { /* gone or raced: poll again */ }
    if (now() >= deadline) return null;
    sleepSync(LOCK_POLL_MS);
  }
}

/** Move the target's DB set aside (same directory, so a plain rename) under a unique suffix. Never
 *  deleted. Returns the moved pairs so a failed legacy move can put them back. */
function setTargetAside(fs: MoveFs, to: string): (readonly [string, string])[] {
  const suffix = `.pre-move-${Date.now()}`;
  const done: (readonly [string, string])[] = [];
  for (const f of obsDbFiles(to)) {
    if (!fs.existsSync(f)) continue;
    fs.renameSync(f, `${f}${suffix}`);
    done.push([f, `${f}${suffix}`]);
  }
  return done;
}

/** The engine's one-time move, run at startup before it spawns any omp child, so the gate children never
 *  race it (they only open DB_PATH). An exclusive lock file in the data root keeps two engines on one data
 *  root (Agent and Creator) from moving at once. A launch that cannot move ("busy" or "failed") leaves a
 *  pending marker; the next launch then sets the gate's fresh target DB aside (renamed, never deleted,
 *  never merged) and moves the legacy DB in. "failed" and an unusable data root go to stderr. Never throws. */
export function migrateLegacyObsDb(
  env: Readonly<Record<string, string | undefined>>,
  repoRoot: string,
  log: (line: string) => void = (l) => process.stderr.write(`${l}\n`),
  fs: MoveFs = DEFAULT_FS,
  now: () => number = Date.now,
): ObsMove {
  const from = join(repoRoot, OBS_DB_FILE);
  const to = obsDbPath(env, repoRoot);
  if (to === from) return "absent";
  const dir = dirname(to);
  const pending = join(dir, PENDING_FILE);
  try {
    mkdirSync(dir, { recursive: true });
  } catch (e) {
    log(`[obs] cannot create the data root ${dir} (${code(e) ?? String(e)}); moving the legacy gate DB ${from} -> ${to} failed`);
    return "failed";
  }
  const fd = acquireLock(join(dir, LOCK_FILE), now);
  if (fd === null) {
    if (fs.existsSync(from)) try { writeFileSync(pending, ""); } catch { /* best-effort */ }
    return "busy";
  }
  try {
    let aside: (readonly [string, string])[] = [];
    if (fs.existsSync(pending) && fs.existsSync(from)) {
      try { aside = setTargetAside(fs, to); } catch { /* partial aside: the move below sees kept-target */ }
    }
    let r = moveLegacyObsDb(from, to, fs);
    if (r === "failed" || r === "kept-target") {
      for (const [orig, moved] of aside.reverse()) {
        try { fs.renameSync(moved, orig); } catch { /* stays aside, never deleted */ }
      }
    }
    if (r === "failed") {
      log(`[obs] moving the legacy gate DB ${from} -> ${to} failed; the gate opens ${to}`);
      try { writeFileSync(pending, ""); } catch { /* best-effort */ }
    } else if (r !== "kept-target") {
      try { unlinkSync(pending); } catch { /* absent */ }
    }
    if (aside.length && r === "moved") log(`[obs] set the interim gate DB aside as ${aside[0]![1]} and moved the legacy DB in`);
    return r;
  } finally {
    try { closeSync(fd); unlinkSync(join(dir, LOCK_FILE)); } catch { /* best-effort */ }
  }
}
