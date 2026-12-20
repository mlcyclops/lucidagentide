// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/job_precheck.ts - P-JOBPRE.1 (ADR-0788): the optional precheck command a scheduled job runs before
// it wakes its lane (Orca's automation precheck). Exit 0 runs the job; any other exit, a timeout, or a policy
// refusal records the run as `skipped_precheck` with the reason and the tail of the command's output.
//
// Containment is the lane's own: the command runs in the lane's folder, with the env overlay the lane's
// child gets (dev.ts supplies it), and it passes the same exec policy an unattended lane command passes
// (exec_policy.ts: classifyCommand + execVerdict with `unattended`, so a risky command the operator never
// allowed is refused, not run; a managed denylisted program is refused even for an auto-approve job).
// Under a managed policy that requires exec isolation (RequireIsolation) a precheck is refused, not run: it would run
// on the host outside the lane's sandbox (ADR-0804 amendment); the refusal is audited like an exec policy refusal.
// Fail-closed: a command that cannot be spawned is a skip with the spawn error, never a pass. The command never
// gets LUCID's tokens or a provider key (child_env.scrubChildEnv, ADR-0804); provider names that cannot be read
// are a skip too.

import { liveProviderNames, scrubChildEnv } from "./child_env.ts";
import { system32Exe } from "./exe_path.ts";
import { mayHoldWorkspaceEnv } from "./env_name_policy.ts";
import { classifyCommand, execVerdict, type ExecStore } from "./exec_policy.ts";
import { systemShell } from "./external_agents.ts";

export const PRECHECK_TIMEOUT_DEFAULT_S = 60;
export const PRECHECK_TIMEOUT_CAP_S = 600;
export const PRECHECK_COMMAND_MAX = 2000;
/** The output tail kept on the history row. */
export const PRECHECK_TAIL_MAX = 600;

export type PrecheckResult =
  | { pass: true; exitCode: 0; tail: string }
  | { pass: false; reason: string; tail: string; exitCode?: number | null; timedOut?: boolean };

export interface PrecheckIo {
  /** The live exec policy store (exec_policy.execStore in production). */
  store: () => ExecStore;
  /** The env overlay the lane's child gets for this folder. */
  env: (cwd: string) => Record<string, string>;
  /** The provider env names kept out of the precheck's environment (default: child_env.liveProviderNames). */
  providerNames?: () => Iterable<string>;
  /** ADR-0804: the machine's managed policy requires exec isolation (managed_config.managedRequireIsolation). A
   *  precheck runs on the host, outside the lane's sandbox, so it is refused then. Absent: not required. */
  isolationRequired?: () => boolean;
  /** Told of a precheck the policy refused before it ran (dev.ts: an exec_decision block event). */
  refused?: (reason: string) => void;
  platform?: NodeJS.Platform;
}

/** Why a precheck does not run while the managed policy requires isolation. */
export const PRECHECK_ISOLATION_REASON = "your organization's policy requires agent commands to run isolated, and a precheck runs on this computer outside the sandbox, so LUCID did not run it; remove the precheck or ask an administrator";

/** S8 (#885): why a job cannot be saved with this precheck. Under RequireIsolation every fire would refuse it, so the
 *  job editor's save says so instead of a job that shows "skipped by precheck" forever. An unreadable policy refuses
 *  (fail-closed); an empty precheck always saves. */
export function precheckSaveRefusal(precheck: string | undefined, isolationRequired: () => boolean): string | null {
  if (!precheck?.trim()) return null;
  let isolated: boolean;
  try { isolated = isolationRequired(); } catch { isolated = true; }
  return isolated ? "Your organization's policy requires agent commands to run isolated, and a precheck runs on this computer outside the sandbox, so LUCID would refuse it on every run. Leave the precheck empty to save this job." : null;
}

/** The env a precheck runs with: the engine's env (process.env) plus the lane's overlay, minus LUCID's tokens and
 *  every provider key (child_env.scrubChildEnv). The overlay's workspace secrets survive (the names a workspace
 *  secret may take); its PATH overlay is never scrubbed. The precheck needs no LUCID_* name, so none is kept. */
export function precheckEnv(overlay: Readonly<Record<string, string>>, providerNames: Iterable<string>): Record<string, string> {
  return scrubChildEnv({ ...process.env, ...overlay }, providerNames, Object.keys(overlay).filter(mayHoldWorkspaceEnv));
}

/** PURE: the shell argv a precheck runs through on this platform, or null when Windows has no absolute cmd.exe.
 *  On Windows the command line is passed verbatim as `/s /c "<command>"` (node's `shell: true` form), so cmd.exe
 *  sees the user's quotes unchanged. cmd.exe is named by absolute path (external_agents.systemShell): a bare
 *  "cmd.exe" is searched in the working folder first, and the precheck's working folder is the lane's worktree,
 *  where a repository can ship its own cmd.exe (#885). */
export function precheckArgv(command: string, platform: NodeJS.Platform = process.platform, shell: string | null = systemShell(process.env.ComSpec, process.env.SystemRoot)): string[] | null {
  if (platform !== "win32") return ["/bin/sh", "-c", command];
  return shell ? [shell, "/d", "/s", "/c", `"${command}"`] : null;
}

/** PURE: the last `max` characters of the combined output, trimmed, on whole lines where possible. */
export function outputTail(text: string, max = PRECHECK_TAIL_MAX): string {
  const t = text.replace(/\r\n/g, "\n").trim();
  if (t.length <= max) return t;
  const cut = t.slice(t.length - max);
  const nl = cut.indexOf("\n");
  return nl >= 0 && nl < cut.length - 1 ? cut.slice(nl + 1) : cut;
}

/** Splits a command line into the commands it chains, pipes, substitutes or redirects, so each one's program can
 *  be checked against the denylist (a compound command has no single program to pin). */
const SEGMENT_SPLIT = /&&|\|\||[|;&<>()\r\n`]|\$\(/;

/** The first program in `command`, any segment of it, that the managed denylist names; null when none. */
function deniedProgram(command: string, deny: readonly string[]): string | null {
  if (!deny.length) return null;
  for (const part of [command, ...command.split(SEGMENT_SPLIT)]) {
    const key = classifyCommand(part).key;
    if (key && deny.includes(key)) return key;
  }
  return null;
}

/** PURE: may this precheck run unattended under the lane's exec policy? A reason when it may not.
 *  A managed denylisted program never runs, wherever it sits in the line. Auto-approve stands in for a standing
 *  allow of ONE named program: a compound command (no program to pin) or a catastrophic one (T4) still takes the
 *  unattended exec verdict, so it runs only when the user allowed it outright (danger mode, the ADR-0639 full auto)
 *  (#885). Without auto-approve every precheck takes that verdict. */
export function precheckRefusal(command: string, store: ExecStore, autoApprove: boolean): string | null {
  const cls = classifyCommand(command);
  const denied = deniedProgram(command, store.denyPrograms ?? []);
  if (denied) return `blocked by exec policy: ${denied} is on the denylist`;
  if (autoApprove && cls.key !== null && !cls.alwaysPrompt) return null;
  if (execVerdict(store, cls, { unattended: true }) === "allow") return null;
  return autoApprove
    ? `blocked by exec policy (${cls.reason}); auto-approve covers one named program, so run a single command or allow everything in Security`
    : `blocked by exec policy (${cls.reason}); allow the program in Security or turn on auto-approve for this job`;
}

/** Run one precheck. Never throws. */
export async function runPrecheck(job: { precheck: string; precheckTimeoutSec: number; autoApprove: boolean; target: { cwd: string } }, io: PrecheckIo): Promise<PrecheckResult> {
  let isolated: boolean;
  try { isolated = io.isolationRequired?.() ?? false; } catch { isolated = true; } // fail-closed: an unreadable policy refuses
  const refused = isolated ? PRECHECK_ISOLATION_REASON : precheckRefusal(job.precheck, io.store(), job.autoApprove);
  if (refused) {
    try { io.refused?.(refused); } catch { /* the audit never changes the verdict */ }
    return { pass: false, reason: refused, tail: "" };
  }
  let env: Record<string, string>;
  try { env = precheckEnv(io.env(job.target.cwd), (io.providerNames ?? liveProviderNames)()); } catch (e) {
    return { pass: false, reason: `the precheck's environment could not be built: ${e instanceof Error ? e.message : String(e)}`, tail: "" };
  }
  let child: Bun.Subprocess<"ignore", "pipe", "pipe">;
  const platform = io.platform ?? process.platform;
  const argv = precheckArgv(job.precheck, platform);
  if (!argv) return { pass: false, reason: "the precheck could not start: Windows' command interpreter (cmd.exe) could not be located by absolute path (ComSpec and SystemRoot are unset)", tail: "" };
  try {
    child = Bun.spawn(argv, {
      windowsVerbatimArguments: platform === "win32",
      cwd: job.target.cwd,
      env,
      stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true,
    });
  } catch (e) {
    return { pass: false, reason: `the precheck could not start: ${e instanceof Error ? e.message : String(e)}`, tail: "" };
  }
  // Output is collected as it arrives, so a timeout reports what the command printed so far; the wait never
  // depends on the pipes closing (a grandchild can hold them open after the shell is killed).
  const text = { out: "", err: "" };
  const pump = async (s: ReadableStream<Uint8Array>, key: "out" | "err") => {
    const dec = new TextDecoder();
    try { for await (const c of s) text[key] = (text[key] + dec.decode(c, { stream: true })).slice(-PRECHECK_TAIL_MAX * 4); } catch { /* closed */ }
  };
  const done = Promise.all([pump(child.stdout, "out"), pump(child.stderr, "err"), child.exited]).then(() => false);
  const late = Promise.withResolvers<boolean>();
  const timer = setTimeout(() => late.resolve(true), job.precheckTimeoutSec * 1000);
  const timedOut = await Promise.race([done, late.promise]);
  clearTimeout(timer);
  if (timedOut) killTree(child, platform);
  const tail = outputTail([text.out, text.err].filter((s) => s.trim()).join("\n"));
  if (timedOut) return { pass: false, reason: `the precheck timed out after ${job.precheckTimeoutSec} s`, tail, timedOut: true, exitCode: null };
  if (child.exitCode === 0) return { pass: true, exitCode: 0, tail };
  return { pass: false, reason: `the precheck exited ${child.exitCode ?? `on signal ${child.signalCode ?? "unknown"}`}`, tail, exitCode: child.exitCode };
}

function killTree(child: Bun.Subprocess, platform: NodeJS.Platform): void {
  if (platform === "win32") {
    // By absolute System32 path, never a bare name PATH or the working folder could substitute (the acp.ts rule).
    try { Bun.spawn([system32Exe("taskkill.exe"), "/pid", String(child.pid), "/T", "/F"], { stdin: "ignore", stdout: "ignore", stderr: "ignore", windowsHide: true }); } catch { /* fall through to kill */ }
  }
  try { child.kill(); } catch { /* already gone */ }
}

