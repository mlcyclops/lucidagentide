// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Unprivileged page-cache eviction of an install dir, verified with fincore.

import { spawnSync } from "node:child_process";
import { listFiles } from "./size.mjs";

/** Resident (cached) bytes and total bytes of the files, via fincore. Null when fincore is missing. */
export function cachedFraction(files) {
  let res = 0, size = 0;
  for (let i = 0; i < files.length; i += 200) {
    const r = spawnSync("fincore", ["-b", "-n", "-o", "RES,SIZE", ...files.slice(i, i + 200)], { encoding: "utf8" });
    if (r.error) return null;
    for (const line of r.stdout.split("\n")) {
      const m = /^\s*(\d+)\s+(\d+)/.exec(line);
      if (m) {
        res += Number(m[1]);
        size += Number(m[2]);
      }
    }
  }
  return { cachedBytes: res, totalBytes: size, fraction: size ? res / size : 0 };
}

/**
 * Evict every file under dir from the page cache: dd iflag=nocache count=0 issues posix_fadvise(DONTNEED)
 * and needs no privilege (it drops clean pages only). Returns what fincore reports afterwards.
 */
export function evictDir(dir) {
  const files = listFiles(dir);
  const before = cachedFraction(files);
  const input = files.join("\0") + "\0";
  const r = spawnSync(
    "xargs",
    ["-0", "-n", "1", "-P", "8", "sh", "-c", 'dd if="$1" iflag=nocache count=0 status=none', "_"],
    { input, encoding: "utf8", maxBuffer: 1 << 26 },
  );
  const after = cachedFraction(files);
  return {
    method: "dd iflag=nocache count=0 (posix_fadvise DONTNEED)",
    files: files.length,
    xargsExit: r.status,
    cachedFractionBefore: before ? before.fraction : null,
    cachedFractionAfter: after ? after.fraction : null,
    cachedFraction: after ? after.fraction : null,
    fincore: !!after,
  };
}
