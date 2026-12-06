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

import { existsSync, renameSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { mirrorPathFor } from "./obs_mirror.ts";

export const OBS_DB_FILE = "agent_obs.duckdb";

/** The DB path. Packaged means main.ts set LUCID_RESOURCES (it passes "" when not packaged); a dev
 *  Electron run also sets LUCID_DATA_ROOT but keeps the repo-root path. */
export function obsDbPath(env: Readonly<Record<string, string | undefined>>, repoRoot: string): string {
  const dataRoot = env.LUCID_DATA_ROOT ?? "";
  if (env.LUCID_RESOURCES && isAbsolute(dataRoot)) return join(dataRoot, OBS_DB_FILE);
  return join(repoRoot, OBS_DB_FILE);
}

/** The DB and every sibling that belongs to it: DuckDB's WAL and the dashboard mirror (obs_mirror.ts). */
export function obsDbFiles(dbPath: string): string[] {
  return [dbPath, `${dbPath}.wal`, mirrorPathFor(dbPath)];
}

export type ObsMove = "moved" | "absent" | "kept-target" | "failed";

/** The first launch of a version that keeps the DB in the data root: move an install-folder DB there.
 *  A rename only, never a merge or a copy. Any file already at the target means the target wins and
 *  nothing is touched. A rename that throws part way renames back what already moved, so both sides
 *  stay as they were. Never throws. */
export function moveLegacyObsDb(
  from: string,
  to: string,
  fs: { existsSync(p: string): boolean; renameSync(a: string, b: string): void } = { existsSync, renameSync },
): ObsMove {
  try {
    if (!fs.existsSync(from)) return "absent";
    const pairs = obsDbFiles(from).map((f, i) => [f, obsDbFiles(to)[i]!] as const);
    if (pairs.some(([, dst]) => fs.existsSync(dst))) return "kept-target";
    const moved: (readonly [string, string])[] = [];
    try {
      for (const pair of pairs) {
        if (!fs.existsSync(pair[0])) continue;
        fs.renameSync(pair[0], pair[1]);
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
