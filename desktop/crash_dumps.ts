// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/crash_dumps.ts - P-CRASHDUMP.1 (ADR-0748, issue #764): where local crash dumps live, the startup
// cap, and the Windows Error Reporting LocalDumps values the per-machine installer writes. Nothing here
// uploads: Electron's crashReporter runs with uploadToServer:false and WER LocalDumps is a local-only feature.

import { readdirSync, statSync, unlinkSync } from "node:fs";
import { isAbsolute, join, posix, resolve, win32 } from "node:path";

export const CRASH_DUMP_DIR_NAME = "crash-dumps";
/** Dumps kept after a startup prune. Also the WER DumpCount, so both writers honor the same cap. */
export const CRASH_DUMP_KEEP = 5;

/** `<data root>/crash-dumps`, or null when the root is missing or relative (never cwd-relative). */
export function crashDumpDir(dataRoot: string | undefined): string | null {
  if (!dataRoot || !isAbsolute(dataRoot)) return null;
  return join(resolve(dataRoot), CRASH_DUMP_DIR_NAME);
}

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

/** Paths to delete so at most `keep` minidumps remain, oldest first out. Non-dump files are never listed. */
export function planDumpPrune(files: { path: string; mtimeMs: number }[], keep = CRASH_DUMP_KEEP): string[] {
  return files.filter((f) => isDump(f.path)).sort((a, b) => b.mtimeMs - a.mtimeMs).slice(Math.max(0, keep)).map((f) => f.path);
}

/** Startup prune of `dir` (recursive: crashpad nests reports under completed/, pending/, new/). Returns what
 *  it deleted; a missing folder is a no-op. A file that vanishes or refuses deletion is skipped. */
export function pruneCrashDumps(dir: string, keep = CRASH_DUMP_KEEP): string[] {
  let names: string[];
  try { names = readdirSync(dir, { recursive: true }) as string[]; } catch { return []; }
  const files: { path: string; mtimeMs: number }[] = [];
  for (const n of names) {
    const path = join(dir, n);
    if (!isDump(path)) continue;
    try { const s = statSync(path); if (s.isFile()) files.push({ path, mtimeMs: s.mtimeMs }); } catch { /* gone */ }
  }
  const deleted: string[] = [];
  for (const p of planDumpPrune(files, keep)) {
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
