// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/plugins/write_lock.ts - the lock of a write to an installed package or to the install ledger while two
// engines run: the Rust engine runs the plugins (group `plugins`), and Agent Worlds, which share those files, stay in
// this one. Both take the same lock: `~/.omp/locks/skills-write-<16 hex of sha256(real path)>.lock`
// (`lucid_skills::lock::Locks::writer`, docs/parity/common-lock.md).

import { createHash } from "node:crypto";
import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { groupLock } from "../common_lock.ts";

const WAIT_MS = 10_000;

/** The real path of `place`, there or not: that of the nearest folder above that is, with the rest as given. */
function realPlace(place: string): string {
  const absolute = resolve(place);
  const rest: string[] = [];
  for (let there = absolute; ; there = dirname(there)) {
    try { return join(realpathSync.native(there), ...rest); } catch { /* the folder above */ }
    if (dirname(there) === there) return absolute;
    rest.unshift(basename(there));
  }
}

/** `run` under the write lock of `place`, held until it has ended. The wait does not stop this process: its chats and
 *  routes go on. Throws when another engine still holds the lock. */
export async function withWriteLock<T>(place: string, run: () => T | Promise<T>, home: string = homedir()): Promise<T> {
  const name = `skills-write-${createHash("sha256").update(realPlace(place)).digest("hex").slice(0, 16)}`;
  const lock = await groupLock(join(home, ".omp"), name, WAIT_MS);
  if (!lock) throw new Error("another engine is writing there; try again");
  try { return await run(); } finally { lock.release(); }
}
