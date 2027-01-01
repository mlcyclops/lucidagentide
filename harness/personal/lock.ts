// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/lock.ts - the one lock of the personal folder, for every write of a store file or of the protector
// file. The Rust store takes the same one (native/crates/lucid-vault/src/personal.rs), so two engines or two windows
// cannot write over each other. A write takes it, reads the file, changes what it read and replaces the file.

import { readdirSync, realpathSync, rmSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { groupLockSync } from "../../desktop/common_lock.ts";
import { mustOwn } from "../../desktop/engine_owners.ts";

export const PERSONAL_LOCK = "personal-store";
/** How long a write waits. A holder derives at most a few keys under the lock. */
const WAIT_MS = 10_000;
const held = new Set<string>();

/** Run `write` under the lock of the folder `path` lies in. A `write` that gets there again keeps the one lock.
 *  `waitMs` is how long the caller can wait: the wait blocks its thread. */
export function withPersonalLock<T>(path: string, write: () => T, waitMs = WAIT_MS): T {
  mustOwn("personal");
  const folder = resolve(dirname(path));
  if (held.has(folder)) return write();
  const lock = groupLockSync(folder, PERSONAL_LOCK, waitMs);
  if (!lock) throw new Error("the personal store is busy in another LUCID process; nothing was written");
  held.add(folder);
  try { return write(); } finally { held.delete(folder); lock.release(); }
}

/** Removes what writes that never finished left beside `path`: files named as writeAtomic names its temporary file,
 *  and no others. Call it under the lock: then no writer is at one of them. THROWS when one cannot be removed. */
export function removeLeftovers(path: string): void {
  try {
    // Where the store file is a link, writes go beside the file it leads to, and one from before that file was moved
    // may still lie beside the link.
    const target = linkedFile(path);
    removeBeside(target);
    if (target !== path) removeBeside(path);
  } catch (e) {
    throw new Error(`an unfinished copy of the store could not be removed, so nothing was done: ${String((e as Error)?.message ?? e)}`);
  }
}

function removeBeside(target: string): void {
  const folder = dirname(target);
  const head = `${basename(target)}.`;
  let names: string[];
  try { names = readdirSync(folder); }
  catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return;
    throw e;
  }
  for (const name of names) {
    if (name.startsWith(head) && /^\d+\.[0-9a-f]{8}\.tmp$/.test(name.slice(head.length))) rmSync(join(folder, name), { force: true });
  }
}

/** The file to replace for `path`, so that a link stays a link and its target is what changes. */
export function linkedFile(path: string): string {
  try { return realpathSync(path); }
  catch (e) {
    if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    return path; // not there yet
  }
}
