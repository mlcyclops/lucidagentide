// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/lock.ts - the one lock of the personal folder, for every write of a store file or of the protector
// file. The Rust store takes the same one (native/crates/lucid-vault/src/personal.rs), so two engines or two windows
// cannot write over each other. A write takes it, reads the file, changes what it read and replaces the file.

import { realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { groupLockSync } from "../../desktop/common_lock.ts";
import { mustOwn } from "../../desktop/engine_owners.ts";

export const PERSONAL_LOCK = "personal-store";
/** How long a write waits. A holder derives at most a few keys under the lock. */
const WAIT_MS = 10_000;
const held = new Set<string>();

/** Run `write` under the lock of the folder `path` lies in. A `write` that gets there again keeps the one lock. */
export function withPersonalLock<T>(path: string, write: () => T): T {
  mustOwn("personal");
  const folder = resolve(dirname(path));
  if (held.has(folder)) return write();
  const lock = groupLockSync(folder, PERSONAL_LOCK, WAIT_MS);
  if (!lock) throw new Error("the personal store is busy in another LUCID process; nothing was written");
  held.add(folder);
  try { return write(); } finally { held.delete(folder); lock.release(); }
}

/** The file to replace for `path`, so that a link stays a link and its target is what changes. */
export function linkedFile(path: string): string {
  try { return realpathSync(path); }
  catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    return path; // not there yet
  }
}
