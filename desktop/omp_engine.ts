// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/omp_engine.ts - the engine's omp: found, run once and checked against the tested versions, one answer per
// engine process (P-GATE.2, ADR-0853). The chat, side completions, lanes, built agents, sign-in and the relay all use
// it; the order and the rules are omp_bin.ts, the versions omp_version.ts.

import { homedir } from "node:os";
import { join } from "node:path";
import { bunProbeVerdict, OMP_PROBE_TIMEOUT_MS, type OmpCandidateInput, type OmpResolution, type OmpVerdict, resolveOmpBin, resolveOmpBinAsync } from "./omp_bin.ts";
import { judgeOmp } from "./omp_version.ts";
import { REPAIR } from "../harness/omp/protection_refusal.ts";
import { repoAsset } from "./repo_root.ts";
import { lucidStart, startFolder } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)

const EXE = process.platform === "win32" ? ".exe" : "";
/** The omp of this LUCID (`node_modules/.bin`) comes right after the one LUCID_OMP_BIN names. */
const candidates = (): OmpCandidateInput => ({ envBin: process.env.LUCID_OMP_BIN, installed: [repoAsset("node_modules", ".bin", `omp${EXE}`)], home: homedir(), exeSuffix: EXE, join });

let resolved: OmpResolution | null = null;
let pending: Promise<OmpResolution> | null = null;

function probe(candidate: string): OmpVerdict {
  try {
    const r = Bun.spawnSync([candidate, "--version"], { ...lucidStart(), stdin: "ignore", stdout: "pipe", stderr: "ignore", timeout: OMP_PROBE_TIMEOUT_MS, windowsHide: true });
    return judgeOmp(candidate, bunProbeVerdict(r), r.stdout.toString());
  } catch { return false; } // EPERM, ENOENT, EACCES: cannot run this one
}

/** Exported for its test; `timeoutMs` too. */
export async function probeAsync(candidate: string, timeoutMs = OMP_PROBE_TIMEOUT_MS): Promise<OmpVerdict> {
  try {
    const child = Bun.spawn([candidate, "--version"], { ...lucidStart(), stdin: "ignore", stdout: "pipe", stderr: "ignore", windowsHide: true });
    let timedOut = false;
    // The timer ends the wait by itself: a grandchild can hold the pipe open after the probe is gone.
    const late = Promise.withResolvers<string>();
    const timer = setTimeout(() => { timedOut = true; child.kill(); late.resolve(""); }, timeoutMs);
    let stdout = "";
    try { stdout = await Promise.race([new Response(child.stdout).text(), late.promise]); if (!timedOut) await child.exited; } finally { clearTimeout(timer); }
    return judgeOmp(candidate, timedOut ? "timeout" : bunProbeVerdict({ exitCode: child.exitCode, signalCode: child.signalCode }), stdout);
  } catch { return false; }
}

function adopt(r: OmpResolution): OmpResolution {
  if (resolved) return resolved;
  if (r.indeterminate) console.error(`[omp] probe timed out; using ${r.bin} anyway (slow cold start, not a missing binary): ${r.timedOut.join(", ")}`);
  else if (!r.proven) console.error(`[omp] ${r.refusal ?? `no runnable omp found; tried: ${r.rejected.join(", ")}`}`);
  else if (r.rejected.length) console.error(`[omp] using ${r.bin} (skipped: ${r.rejected.join(", ")})`);
  return (resolved = r);
}

function binOf(r: OmpResolution): string {
  if (r.refusal) throw new Error(r.refusal);
  if (!r.proven && !r.indeterminate) throw new Error(`LUCID did not start its agent: omp, which it runs on, is not there or did not run (${r.bin}). ${REPAIR}`);
  return r.bin;
}

/** What was found, for a report. Blocks the event loop on the first call; engineOmpBinAsync does not. */
export function engineOmp(): OmpResolution {
  if (resolved) return resolved;
  startFolder(); // throws its own reason (ADR-0858); inside the probe it would read as "no omp"
  return adopt(resolveOmpBin(candidates(), probe));
}

/** The omp to start. Throws, with the text for the user, when there is none or only an untested version. */
export const engineOmpBin = (): string => binOf(engineOmp());

/** The same without blocking the engine (P-BOOTPERF.1): the first probe can take seconds on a cold machine. */
export async function engineOmpBinAsync(): Promise<string> {
  if (resolved) return binOf(resolved);
  startFolder(); // as in engineOmp
  pending ??= resolveOmpBinAsync(candidates(), (c) => probeAsync(c)).then(adopt);
  return binOf(await pending);
}
