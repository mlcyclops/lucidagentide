// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_arm_key.ts - P-WAKE.1 (ADR-0483): the key that signs each job's arm-time snapshot (job_wake.ts
// armSnapshot, an HMAC). It lives in the engine vault (engine_vault.ts, ADR-0472): sealed under the OS-held
// master key, so a process that can write the job store (an agent tool included) cannot recompute a valid
// snapshot after changing a job's prompt, folder or auto-approve.
//
// No OS vault backend (or a vault that cannot be read right now, which is never written over): the key falls
// back to a 0600 file in the vault directory, the same custody rule settings_store.ts uses for saved keys.
// That key is NOT sealed, so `sealed: false`, and dev.ts refuses external wake (an unattended run with LUCID
// closed) on such a host; in-app firing still works, as it did before P-WAKE.1.

import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { mutateVault, readVault, vaultStatus, type VaultDelta } from "./engine_vault.ts";

/** The vault ref the key is stored under. */
export const JOB_ARM_KEY_REF = "lucid-scheduled-jobs-arm-key";
/** The fallback file in the vault directory when no OS vault can hold the key. */
export const JOB_ARM_KEY_FILE = "job-arm.key";

export interface JobArmKey { key: Buffer; sealed: boolean }

const KEY_RE = /^[0-9a-f]{64}$/;

/** The arm key for this vault directory, minted on first use. Throws only when neither the vault nor the
 *  fallback file can produce a key (the caller then refuses to arm, and the scheduler fires nothing). */
export function loadJobArmKey(vaultDir: string): JobArmKey {
  if (vaultStatus(vaultDir).state === "ok") {
    const have = readVault(vaultDir).secrets[JOB_ARM_KEY_REF];
    const value = have && KEY_RE.test(have) ? have : mutateVault(vaultDir, (cur): VaultDelta => {
      const existing = cur[JOB_ARM_KEY_REF]?.value;
      if (existing && KEY_RE.test(existing)) return { set: {}, del: [] };
      return { set: { [JOB_ARM_KEY_REF]: randomBytes(32).toString("hex") }, del: [], meta: { [JOB_ARM_KEY_REF]: { kind: "other", label: "Scheduled jobs arm key (LUCID internal)" } }, source: "typed" };
    })[JOB_ARM_KEY_REF]?.value;
    if (!value || !KEY_RE.test(value)) throw new Error("the vault did not return the scheduled jobs arm key");
    return { key: Buffer.from(value, "hex"), sealed: true };
  }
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
