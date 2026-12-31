// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_lock.ts
//
// The one lock under which a standing answer is saved: lucid-exec.json (exec_policy.ts) and lucid-egress.json
// (egress_policy.ts). Both engines and several processes of each save there, so a load and the save that follows it
// happen under this lock, in every one of them. The Rust side is `store_lock::policy_write` of lucid-policy, over the
// same lock file (common_lock.ts).

import { Database } from "bun:sqlite";
import { lstatSync } from "node:fs";
import { dirname, join } from "node:path";
import { groupLockSync } from "./common_lock.ts";

export const POLICY_LOCK_GROUP = "policy-write";
/** How long a save waits for the save of another process. */
const WAIT_MS = 2000;

const isLink = (path: string): boolean => { try { return lstatSync(path).isSymbolicLink(); } catch { return false; } };

/** Runs `change`, a load and a save of the store at `file`, as the only one among all processes that share its folder.
 *  Throws when the lock cannot be had: nothing was run and nothing was saved. */
export function changePolicy<T>(file: string, change: () => T): T {
  const folder = dirname(file);
  // The agent's programs may write this folder: a link would have the lock take the access rights of another file.
  if (isLink(join(folder, "locks")) || isLink(join(folder, "locks", `${POLICY_LOCK_GROUP}.lock`))) throw new Error("the lock path is a link");
  const lock = groupLockSync(Database, folder, POLICY_LOCK_GROUP, WAIT_MS);
  if (!lock) throw new Error("another LUCID is saving an answer");
  try { return change(); } finally { lock.release(); }
}
