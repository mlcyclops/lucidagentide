// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The bench deletes and rewrites inside its work dir, so it only ever does that in a dir it made or was told is its own.

import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const MARKER = ".parity-bench";

/** Throws unless dir is missing, empty or holds the marker file. */
export function assertWorkDir(dir) {
  if (!existsSync(dir)) return;
  if (readdirSync(dir).length === 0 || existsSync(join(dir, MARKER))) return;
  throw new Error("refusing --work-dir " + dir + ": it is not empty and has no " + MARKER + " marker (the bench deletes inside it)");
}

/** assertWorkDir, then create the dir and write the marker. */
export function prepareWorkDir(dir) {
  assertWorkDir(dir);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, MARKER), "created by bench_parity.mjs\n");
}
