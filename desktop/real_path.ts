// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/real_path.ts - the real path a path names on disk, shared by every check that must judge where a path
// leads rather than how it is spelled (controller/remote_policy.ts, agent_folder.ts).

import { lstatSync, realpathSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** The real path `abs` (absolute, no `..` segment) names: its longest existing ancestor realpath'd (symlinks,
 *  junctions and 8.3 short names resolved), the segments that do not exist yet re-appended. Null when that cannot
 *  be determined: a dangling link (writing through it lands wherever it points), a loop, a path through a file,
 *  an unreadable directory. */
export function realOf(abs: string): string | null {
  const missing: string[] = [];
  for (let cur = abs; ; ) {
    try {
      return join(realpathSync.native(cur), ...missing.reverse());
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== "ENOENT") return null;
      try { lstatSync(cur); return null; } catch { /* truly absent: step up */ }
      const up = dirname(cur);
      if (up === cur) return null;
      missing.push(basename(cur));
      cur = up;
    }
  }
}
