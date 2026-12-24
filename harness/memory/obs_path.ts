// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/memory/obs_path.ts - P-UPDATE.2 (ADR-0742): where agent_obs.duckdb lives.
//
// The gate child used to write the DB beside the repo, which in a packaged install is resources/repo:
// every NSIS update deletes that folder, so gate history and telemetry were wiped on each update. A
// packaged engine now keeps the DB in its data root (Electron's userData, LUCID_DATA_ROOT). The engine
// passes that root to every omp child through the inherited environment, so the gate child and the
// engine's read-only readers resolve the same path from the same two variables. A source checkout
// has its own folder under ~/.omp (obsDbPath).
//
// The DB path is pure: it never depends on whether the one-time move below succeeded, so a failed move
// leaves the gate on the data-root path (a fresh DB there), never on the install folder and never
// without its DB path. The gate's block decision does not read the DB at all (invariant 3).

import { closeSync, fsyncSync, linkSync, lstatSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, renameSync, statSync, unlinkSync, utimesSync, writeFileSync, writeSync } from "node:fs";
import { createHash } from "node:crypto";
import { basename, dirname, isAbsolute, join } from "node:path";
import { userHome } from "../../desktop/start_folder.ts";
import { mirrorPathFor } from "./obs_mirror.ts";

export const OBS_DB_FILE = "agent_obs.duckdb";

/** The DB path. Packaged means main.ts set LUCID_RESOURCES (it passes "" when not packaged). A source checkout, a dev
 *  Electron run included, has a DB of its own under ~/.omp (P-GATE.2, ADR-0853): a contained session reads the folder
 *  LUCID runs from and does not write it. A packaged run whose data root is
 *  missing or relative (a scrubbed child env, a launcher that sets only LUCID_RESOURCES) falls back to
 *  ~/.omp, the same user-writable root dev.ts and engine_discovery.ts use. Never the install folder. */
export function obsDbPath(
  env: Readonly<Record<string, string | undefined>>,
  repoRoot: string,
  home: string = userHome(env),
): string {
  if (!env.LUCID_RESOURCES) return join(home, ".omp", "lucid-checkouts", `${basename(repoRoot)}-${createHash("sha256").update(repoRoot).digest("hex").slice(0, 8)}`, OBS_DB_FILE);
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
  /** Cross-volume fallback: copy src to a dst that must not exist, fsync it, verify the size. Calls
   *  tick while it copies so a long copy keeps its lock fresh. */
  copyNoReplace?(a: string, b: string, tick?: () => void): void;
  /** Called between files and during a copy (the engine refreshes its lock here). */
  tick?(): void;
};

/** lstat, not stat: a dangling symlink at the target counts as present (never replaced). */
function lexists(p: string): boolean {
  try { lstatSync(p); return true; } catch { return false; }
}

/** A copy in progress is written here, never at dst, so a crash mid-copy never leaves a truncated target.
 *  A leftover never counts as a target (obsDbFiles never names it) and the next launch removes it. */
const TMP_MARK = ".tmp-";
const isCopyTmp = (f: string) => f.startsWith(OBS_DB_FILE) && f.includes(TMP_MARK);

/** Make dst's directory entry durable. Windows has no directory fsync from Node: opening a directory may work, but
 *  fsync on that handle fails with EPERM (CI, windows-latest), and NTFS journals the metadata itself. */
function fsyncDir(dir: string): void {
  if (process.platform === "win32") return;
  const fd = openSync(dir, "r");
  try { fsyncSync(fd); } finally { closeSync(fd); }
}

/** Copy src to dst.tmp-<token> in chunks (ticking between them), fsync, size check, then publish it at dst
 *  without replacing anything (link, or rename if dst is absent), fsync dst's directory, drop the tmp. */
export function copyNoReplace(src: string, dst: string, tick: () => void = () => {}): void {
  const tmp = `${dst}${TMP_MARK}${process.pid}-${Math.random().toString(36).slice(2)}`;
  try {
    const rfd = openSync(src, "r");
    try {
      const wfd = openSync(tmp, "wx");
      try {
        const buf = Buffer.allocUnsafe(8 << 20);
        for (let n; (n = readSync(rfd, buf, 0, buf.length, null)) > 0;) {
          for (let off = 0; off < n;) off += writeSync(wfd, buf, off, n - off);
          tick();
        }
        fsyncSync(wfd);
      } finally { closeSync(wfd); }
    } finally { closeSync(rfd); }
    if (statSync(tmp).size !== statSync(src).size) throw new Error(`size mismatch copying ${src} -> ${dst}`);
    try {
      linkSync(tmp, dst);
    } catch (e) {
      if (code(e) === "EEXIST" || lexists(dst)) throw e;
      renameSync(tmp, dst);
    }
    try { fsyncDir(dirname(dst)); } catch (e) { unlinkSync(dst); throw e; }
  } finally {
    try { unlinkSync(tmp); } catch { /* renamed, or never created */ }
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
        fs.copyNoReplace(src, dst, fs.tick);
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
  return moveLegacy(from, to, fs).r;
}

/** stranded: a rollback failed, so some legacy files now sit in the target. */
function moveLegacy(from: string, to: string, fs: MoveFs): { r: ObsMove; stranded: boolean } {
  try {
    if (!fs.existsSync(from)) return { r: "absent", stranded: false };
    const dsts = obsDbFiles(to);
    const pairs = obsDbFiles(from).map((f, i) => [f, dsts[i]!] as const);
    if (pairs.some(([, dst]) => fs.existsSync(dst))) return { r: "kept-target", stranded: false };
    const moved: (readonly [string, string])[] = [];
    try {
      for (const pair of pairs) {
        if (!fs.existsSync(pair[0])) continue;
        fs.tick?.();
        moveNoReplace(fs, pair[0], pair[1]);
        moved.push(pair);
      }
      return { r: "moved", stranded: false };
    } catch {
      let stranded = false;
      for (const [src, dst] of moved.reverse()) {
        try { moveNoReplace(fs, dst, src); } catch { stranded = true; /* the target copy stays */ }
      }
      return { r: "failed", stranded };
    }
  } catch {
    return { r: "failed", stranded: false };
  }
}

/** A lock is refreshed (mtime) between files and during a copy; one whose holder pid is dead, or that has
 *  not been refreshed for this long, was left by a crashed engine. */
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

function pidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return code(e) === "EPERM"; }
}

/** Stale: the holder pid (the token's prefix) is dead, or the lock has not been refreshed in LOCK_STALE_MS.
 *  An empty lock (holder between create and write) is judged by its mtime alone. */
function lockStale(lock: string, now: () => number): boolean {
  const mtime = statSync(lock).mtimeMs;
  const pid = Number(readFileSync(lock, "utf8").split(":")[0]);
  if (Number.isInteger(pid) && pid > 0 && pid !== process.pid && !pidAlive(pid)) return true;
  return now() - mtime > LOCK_STALE_MS;
}

type Lock = { fd: number; token: string };

/** Take the lock, or null. A live lock held by another engine is waited on briefly; a stale one is taken
 *  over, and the takeover is confirmed by reading our own token back (two engines taking over the same
 *  stale lock: the one whose token is not there backs off). */
function acquireLock(lock: string, now: () => number): Lock | null {
  const token = `${process.pid}:${Math.random().toString(36).slice(2)}`;
  const deadline = now() + LOCK_WAIT_MS;
  for (;;) {
    try {
      const fd = openSync(lock, "wx");
      writeFileSync(fd, token);
      return { fd, token };
    } catch { /* held */ }
    try {
      if (lockStale(lock, now)) {
        unlinkSync(lock);
        const fd = openSync(lock, "wx");
        writeFileSync(fd, token);
        if (readFileSync(lock, "utf8") === token) return { fd, token };
        closeSync(fd);
        return null;
      }
    } catch { /* gone or raced: poll again */ }
    if (now() >= deadline) return null;
    sleepSync(LOCK_POLL_MS);
  }
}

/** Move the target's DB set aside (same directory, so a plain rename) under a unique suffix. Never
 *  deleted. Returns the moved pairs so a failed legacy move can put them back. All or nothing: a rename
 *  that throws part way puts back what already moved and returns [] (the move then sees kept-target). */
function setTargetAside(fs: MoveFs, to: string): (readonly [string, string])[] {
  const suffix = `.pre-move-${Date.now()}`;
  const done: (readonly [string, string])[] = [];
  try {
    for (const f of obsDbFiles(to)) {
      if (!fs.existsSync(f)) continue;
      fs.renameSync(f, `${f}${suffix}`);
      done.push([f, `${f}${suffix}`]);
    }
    return done;
  } catch {
    for (const [orig, moved] of done.reverse()) {
      try { fs.renameSync(moved, orig); } catch { /* stays aside, never deleted */ }
    }
    return [];
  }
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
  if (to === from || !env.LUCID_RESOURCES) return "absent"; // a checkout's earlier file stays where it is
  const dir = dirname(to);
  const pending = join(dir, PENDING_FILE);
  try {
    mkdirSync(dir, { recursive: true });
  } catch (e) {
    log(`[obs] cannot create the data root ${dir} (${code(e) ?? String(e)}); moving the legacy gate DB ${from} -> ${to} failed`);
    return "failed";
  }
  const lockPath = join(dir, LOCK_FILE);
  const lock = acquireLock(lockPath, now);
  if (lock === null) {
    // Written without the lock, so it can race the holder clearing it after a good move. Accepted: a stale
    // marker with no legacy DB is cleared as "absent" on the next launch, and the aside needs both.
    if (fs.existsSync(from)) try { writeFileSync(pending, ""); } catch { /* best-effort */ }
    return "busy";
  }
  const mfs: MoveFs = { ...fs, tick: () => { try { const t = new Date(); utimesSync(lockPath, t, t); } catch { /* best-effort */ } } };
  try {
    // A copy that crashed part way left a tmp: never a target, removed here under the lock.
    try { for (const f of readdirSync(dir)) if (isCopyTmp(f)) try { unlinkSync(join(dir, f)); } catch { /* next launch */ } } catch { /* unreadable */ }
    let aside: (readonly [string, string])[] = [];
    if (fs.existsSync(pending) && fs.existsSync(from)) aside = setTargetAside(fs, to);
    const { r, stranded } = moveLegacy(from, to, mfs);
    if ((r === "failed" && !stranded) || r === "kept-target") {
      for (const [orig, moved] of aside.reverse()) {
        try { fs.renameSync(moved, orig); } catch { /* stays aside, never deleted */ }
      }
    }
    if (r === "failed") {
      // Stranded legacy files in the target must never be set aside by the next launch: no marker then.
      log(`[obs] moving the legacy gate DB ${from} -> ${to} failed; the gate opens ${to}${stranded ? " (some legacy files stayed in the target, no retry)" : ""}`);
      if (!stranded) try { writeFileSync(pending, ""); } catch { /* best-effort */ }
    } else if (r !== "kept-target") {
      try { unlinkSync(pending); } catch { /* absent */ }
    }
    if (aside.length && r === "moved") log(`[obs] set the interim gate DB aside as ${aside[0]![1]} and moved the legacy DB in`);
    return r;
  } finally {
    try { closeSync(lock.fd); } catch { /* best-effort */ }
    try { if (readFileSync(lockPath, "utf8") === lock.token) unlinkSync(lockPath); } catch { /* taken over or gone */ }
  }
}
