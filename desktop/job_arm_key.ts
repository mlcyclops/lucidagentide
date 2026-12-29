// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_arm_key.ts - P-WAKE.1 (ADR-0483): the key that signs each job's arm-time snapshot (job_wake.ts
// armSnapshot, an HMAC). It is derived from the engine vault's OS-held master key (engine_vault.ts
// vaultDerivedKey, ADR-0472), so a process that can only write the job store cannot recompute a valid
// snapshot after changing a job's prompt, folder or auto-approve. It does not stop same-user code that can read
// the OS key store (on macOS a Seatbelt `(allow default)` profile can read the Keychain item): that one can derive
// the key and sign (ADR-0483, 2026-12-21 addendum). Derived, not stored: it never shows up as an entry in the
// user's vault list.
//
// A vault holding sealed data, or a master key record, that cannot be read right now throws: falling back would switch
// keys under the same job store. Otherwise, with no usable OS vault, the key falls back to a 0600 file in the vault directory, the
// same custody rule settings_store.ts uses for saved keys. That key is NOT sealed, so `sealed: false`, and dev.ts
// refuses external wake (an unattended run with LUCID closed) on such a host; in-app firing still works, as it did
// before P-WAKE.1.

import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { vaultDerivedKey, vaultStatus } from "./engine_vault.ts";

/** The derivation purpose for vaultDerivedKey. Changing it changes the key, which suspends every armed job. */
export const JOB_ARM_KEY_PURPOSE = "scheduled-jobs-arm-snapshot";
/** The fallback file in the vault directory when no OS vault can produce the key. */
export const JOB_ARM_KEY_FILE = "job-arm.key";

export interface JobArmKey { key: Buffer; sealed: boolean }

const KEY_RE = /^[0-9a-f]{64}$/;

/** The arm key for this vault directory. Throws only when neither the vault nor the fallback file can produce
 *  a key (the caller then refuses to arm, and the scheduler fires nothing). */
export function loadJobArmKey(vaultDir: string): JobArmKey {
  const status = vaultStatus(vaultDir);
  if (status.state === "ok") {
    const key = vaultDerivedKey(vaultDir, JOB_ARM_KEY_PURPOSE);
    if (!key) throw new Error("the vault master key is unavailable, so the scheduled jobs arm key cannot be derived");
    return { key, sealed: true };
  }
  // A vault that holds sealed data but cannot be read right now is not "no vault": switching to the file key would
  // sign under a different key. Throw; nothing arms or fires until it reads. (A switch that still happens, for one a
  // backend that answers `unavailable` at one start and `ok` at the next, is caught by the key id, armKeyId.)
  if (status.state === "unreadable") throw new Error(`the vault cannot be read right now (${status.detail ?? "unreadable"}), so the scheduled jobs arm key is unavailable`);
  // Nor is a master key record that exists but cannot be read (review of #771, N3). The vault directory sits inside an
  // agent's grant, so a writer could corrupt the DPAPI blob, delete the secrets file and plant job-arm.key: the
  // fallback would then adopt the writer's key, and the writer could re-sign an edited job for in-app fires. The file
  // key is only for a host whose backend is missing or cannot be reached, which a file write cannot cause.
  if (status.masterMiss === "unreadable") throw new Error(`the vault master key cannot be read right now (${status.detail ?? "unreadable"}), so the scheduled jobs arm key is unavailable`);
  const file = join(vaultDir, JOB_ARM_KEY_FILE);
  mkdirSync(vaultDir, { recursive: true, mode: 0o700 });
  // `wx`: two engines racing at first start agree on whichever key was written first.
  try { writeFileSync(file, randomBytes(32).toString("hex"), { flag: "wx", mode: 0o600 }); } catch (e) {
    if ((e as NodeJS.ErrnoException)?.code !== "EEXIST") throw e;
  }
  const value = readFileSync(file, "utf8").trim();
  if (!KEY_RE.test(value)) throw new Error(`${file} does not hold a scheduled jobs arm key`);
  return { key: Buffer.from(value, "hex"), sealed: false };
}
