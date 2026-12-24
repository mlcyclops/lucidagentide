// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/omp_version.ts - the omp versions LUCID runs (P-GATE.2, ADR-0853).
//
// LUCID's extensions work inside omp, so LUCID starts only an omp it was tested with. The list is exact: a newer omp on
// the user's PATH is not used until its version is added here, after desktop/extension_loading.test.ts passed on it
// (LUCID_TEST_OMP_CLI names its dist/cli.js). No import of Bun: Electron's main process uses this file too.

import { readFileSync, realpathSync } from "node:fs";
import { dirname, join } from "node:path";
import type { OmpVerdict } from "./omp_bin.ts";
import { REPAIR } from "../harness/omp/protection_refusal.ts";

/** The first one is the version LUCID ships and installs: package.json pins the same one, and a test compares the two.
 *  Raising the pin means running the test on the new version and putting it first here, in the same change. */
export const TESTED_OMP: readonly string[] = ["19.6.0", "19.8.11", "19.8.12"];

/** PURE: the version in the output of `omp --version` (`omp/19.6.0`), or null. */
export function versionInOutput(stdout: string): string | null {
  return /^omp\/(\d+\.\d+\.\d+\S*)/m.exec(stdout)?.[1] ?? null;
}

function packageVersion(file: string): string | null {
  try {
    const j: unknown = JSON.parse(readFileSync(file, "utf8"));
    return j && typeof j === "object" && "name" in j && j.name === "@oh-my-pi/pi-coding-agent" && "version" in j && typeof j.version === "string" ? j.version : null;
  } catch { return null; }
}

/** The version of an omp that IS the script of an npm package (a link to it on macOS and Linux), or null. */
export function versionOfPackage(bin: string): string | null {
  try { return packageVersion(join(dirname(realpathSync(bin)), "..", "package.json")); } catch { return null; }
}

/** The same for a launcher too: the package beside one in `.bin` or in Bun's global `bin` folder (Windows). The launcher
 *  need not belong to that package, so this counts only when the program itself does not answer. */
export function versionOnDisk(bin: string): string | null {
  const pkg = join("@oh-my-pi", "pi-coding-agent", "package.json");
  return versionOfPackage(bin) ?? packageVersion(join(dirname(bin), "..", pkg)) ?? packageVersion(join(dirname(bin), "..", "install", "global", "node_modules", pkg));
}

/** The verdict on one omp: did it run (`ran`), and was LUCID tested with its version? One that did not answer in time
 *  is judged by the package on disk; without a version from either, it is not used. */
export function judgeOmp(bin: string, ran: boolean | "timeout", stdout: string): OmpVerdict {
  if (ran === false) return false;
  const version = ran === true ? versionInOutput(stdout) : versionOnDisk(bin);
  return version !== null && TESTED_OMP.includes(version) ? ran : { untested: version ?? "unknown" };
}

/** PURE: what the user reads when the only omp found is one LUCID was not tested with. */
export function untestedRefusal(found: readonly { bin: string; version: string }[]): string {
  return `LUCID did not start its agent: the omp that comes with LUCID did not run, and LUCID was not tested with ${found.map((f) => `omp ${f.version} (${f.bin})`).join(" or ")}. ${REPAIR}`;
}
