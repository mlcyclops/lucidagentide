// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps.ts - P-CRASHDUMP.1 (ADR-0748, issue #764): where local crash dumps live, the startup
// cap, and the Windows Error Reporting LocalDumps values the per-machine installer writes. Nothing here
// uploads: Electron's crashReporter runs with uploadToServer:false and WER LocalDumps is a local-only feature.

import { closeSync, fstatSync, openSync, readFileSync, readSync, readdirSync, statSync, unlinkSync } from "node:fs";
import { basename, isAbsolute, join, posix, win32 } from "node:path";

export const CRASH_DUMP_DIR_NAME = "crash-dumps";
/** Dumps kept after a startup prune. Also the WER DumpCount, so both writers honor the same cap. */
export const CRASH_DUMP_KEEP = 5;
/** A dump older than this goes at the next startup prune whatever the count: a dump can hold secrets. */
export const CRASH_DUMP_MAX_AGE_MS = 14 * 24 * 60 * 60 * 1000;
/** File in the dump folder where main records its pid each launch, so a WER dump (`<exe>.<pid>.dmp`) of the
 *  main process can be told apart from a renderer or GPU child of the same exe. */
export const MAIN_PIDS_FILE = "main-pids";
const MAIN_PIDS_KEEP = 50;

/** The folder this instance's crash reporter writes to. macOS/Linux: `<userData>/crash-dumps`. Windows:
 *  `%LOCALAPPDATA%\\<userData folder name>\\crash-dumps`, because userData sits in the Roaming profile and a
 *  roaming or redirected profile would copy dumps (which can hold secrets) off the machine. Null when the
 *  inputs are missing or relative: no reporter beats a cwd-relative or roaming folder. Every input is explicit
 *  (no defaults), so an absent LOCALAPPDATA stays absent and the platform's own path rules apply on any host. */
export function crashDumpDirFor(userData: string | undefined, platform: string, localAppData: string | undefined): string | null {
  if (platform !== "win32") return userData && posix.isAbsolute(userData) ? posix.join(posix.resolve(userData), CRASH_DUMP_DIR_NAME) : null;
  if (!userData || !localAppData || !win32.isAbsolute(userData) || !win32.isAbsolute(localAppData)) return null;
  return win32.join(localAppData, win32.basename(userData), CRASH_DUMP_DIR_NAME);
}

/** What /api/build-info shows: the folder main set in LUCID_CRASH_DUMP_DIR after crashReporter.start()
 *  succeeded (QA engines may set it by hand), or "" so the Settings note stays hidden. Relative is ignored. */
export function reportedCrashDumpDir(env: string | undefined): string {
  return env && (isAbsolute(env) || win32.isAbsolute(env)) ? env : "";
}

const isDump = (p: string): boolean => /\.dmp$/i.test(p);

export interface DumpFile { path: string; mtimeMs: number; main?: boolean }
export interface PruneOptions { keep?: number; maxAgeMs?: number; now?: number }

/** Paths to delete: every dump older than `maxAgeMs`, then the oldest beyond `keep`. The newest main-process
 *  dump inside the age limit is never deleted for the count, so a renderer or GPU crash loop cannot evict
 *  the dump this feature exists for. Non-dump files are never listed. */
export function planDumpPrune(files: DumpFile[], opts: PruneOptions = {}): string[] {
  const { keep = CRASH_DUMP_KEEP, maxAgeMs = CRASH_DUMP_MAX_AGE_MS, now = Date.now() } = opts;
  const dumps = files.filter((f) => isDump(f.path)).sort((a, b) => b.mtimeMs - a.mtimeMs);
  const fresh = dumps.filter((f) => now - f.mtimeMs <= maxAgeMs);
  const keepers = new Set(fresh.slice(0, Math.max(0, keep)));
  const newestMain = fresh.find((f) => f.main);
  if (newestMain) keepers.add(newestMain);
  return dumps.filter((f) => !keepers.has(f)).map((f) => f.path);
}

/** Length-prefixed MINIDUMP_UTF8_STRING, as crashpad stores annotation keys and values. */
const mdString = (t: string): Buffer => { const b = Buffer.alloc(4 + t.length); b.writeUInt32LE(t.length, 0); b.write(t, 4); return b; };
const PTYPE = mdString("ptype"), BROWSER = mdString("browser");
const SCAN_BYTES = 4 * 1024 * 1024;
/** At most this many of the newest fresh dumps are read when looking for main, so a crash loop stays cheap. */
const SCAN_FILES = 20;

/** True for a main-process dump: a WER `<exe>.<pid>.dmp` whose pid main recorded, or a crashpad dump whose
 *  `ptype` annotation is `browser` (Chromium's name for the main process). Unreadable means not main. */
export function isMainProcessDump(path: string, mainPids: Set<string>): boolean {
  const pid = /\.(\d+)\.dmp$/i.exec(basename(path))?.[1];
  if (pid && mainPids.has(pid)) return true;
  let fd: number | undefined;
  try {
    fd = openSync(path, "r");
    const buf = Buffer.alloc(Math.min(SCAN_BYTES, fstatSync(fd).size));
    const n = readSync(fd, buf, 0, buf.length, 0);
    const head = buf.subarray(0, n);
    return head.includes(PTYPE) && head.includes(BROWSER);
  } catch { return false; } finally { if (fd !== undefined) closeSync(fd); }
}

/** Main's recorded pids (newest last), trimmed to the last MAIN_PIDS_KEEP, with `pid` appended. */
export function nextMainPids(previous: string, pid: number): string {
  return [...previous.split(/\s+/).filter((p) => /^\d+$/.test(p)), String(pid)].slice(-MAIN_PIDS_KEEP).join("\n") + "\n";
}

/** Startup prune of `dir` (recursive: crashpad nests reports under completed/, pending/, new/). Returns what
 *  it deleted; a missing folder is a no-op. A file that vanishes or refuses deletion is skipped. */
export function pruneCrashDumps(dir: string, opts: PruneOptions = {}): string[] {
  let names: string[];
  try { names = readdirSync(dir, { recursive: true }) as string[]; } catch { return []; }
  let mainPids = new Set<string>();
  try { mainPids = new Set(readFileSync(join(dir, MAIN_PIDS_FILE), "utf8").split(/\s+/).filter(Boolean)); } catch { /* none yet */ }
  const files: DumpFile[] = [];
  for (const n of names) {
    const path = join(dir, n);
    if (!isDump(path)) continue;
    try { const s = statSync(path); if (s.isFile()) files.push({ path, mtimeMs: s.mtimeMs }); } catch { /* gone */ }
  }
  // Only the newest few can be kept for being main, so scan those alone, newest first, stopping at the first hit.
  files.sort((a, b) => b.mtimeMs - a.mtimeMs);
  const now = opts.now ?? Date.now(), maxAgeMs = opts.maxAgeMs ?? CRASH_DUMP_MAX_AGE_MS;
  for (const f of files.slice(0, SCAN_FILES)) {
    if (now - f.mtimeMs > maxAgeMs) break;
    if (isMainProcessDump(f.path, mainPids)) { f.main = true; break; }
  }
  const deleted: string[] = [];
  for (const p of planDumpPrune(files, { ...opts, now })) {
    try { unlinkSync(p); deleted.push(p); } catch { /* locked or gone: next startup retries */ }
  }
  return deleted;
}

export interface RegValue { name: string; type: "REG_DWORD" | "REG_EXPAND_SZ"; data: number | string }

/** WER LocalDumps for one executable. Microsoft reads LocalDumps from HKLM only (admin required), so this is
 *  written by the per-machine installer; per-user installs rely on crashReporter alone. `dataRoot` may carry
 *  environment variables (REG_EXPAND_SZ expands them for the crashing user). */
export function werLocalDumps(exeName: string, dataRoot: string): { key: string; values: RegValue[] } {
  if (!/^[^\\/:"*?<>|]+\.exe$/i.test(exeName) || exeName.includes("..")) throw new Error(`not a bare executable name: ${exeName}`);
  const root = dataRoot.replace(/[\\/]+$/, "");
  return {
    key: `HKLM\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\${exeName}`,
    values: [
      { name: "DumpFolder", type: "REG_EXPAND_SZ", data: `${root}\\${CRASH_DUMP_DIR_NAME}` },
      { name: "DumpCount", type: "REG_DWORD", data: CRASH_DUMP_KEEP },
      { name: "DumpType", type: "REG_DWORD", data: 1 },
    ],
  };
}
