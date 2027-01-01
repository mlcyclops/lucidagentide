// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { lstatSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

/** Every regular file under dir (symlinks not followed). */
export function listFiles(dir) {
  const out = [];
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.isFile()) out.push(p);
    }
  };
  walk(dir);
  return out;
}

/** Apparent bytes of all regular files under dir; a hard-linked file counts once. */
export function installedBytes(dir) {
  const seen = new Set();
  let total = 0;
  for (const f of listFiles(dir)) {
    const st = lstatSync(f);
    const key = st.dev + ":" + st.ino;
    if (st.nlink > 1 && seen.has(key)) continue;
    seen.add(key);
    total += st.size;
  }
  return total;
}

export function packageSizes(files) {
  return files.map((file) => ({ file, bytes: statSync(file).size }));
}
