// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/cockpit_launch.ts - P-TUI.2: open `lucid cockpit` (Cockpit, P-TUI.1) in a NEW terminal window from
// the app, so the Fleet view and the launcher can offer it without the user knowing it is a CLI.
//
// The cockpit attaches to THIS engine through the P-TUI.0 discovery file, so the window it opens is a second
// client of the same fleet: lanes spawned in the GUI appear in its Fleet deck and vice versa.
//
// What runs: bin/lucid(.exe), the compiled launcher every desktop dist ships (P-EXT.4); in a source checkout
// that never compiled it, Bun runs harness/launcher/lucid_acp.ts instead. The engine opens the window (not
// the renderer, not the agent): the route is UI-token only, the command is fixed with no argument from the
// request, and it never runs inside the agent's sandbox.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { isAbsolute, join } from "node:path";

export interface CockpitLaunchPlan {
  cmd: string;
  args: string[];
  /** Windows needs the command line passed through untouched so the nested quotes survive. */
  verbatim: boolean;
  /** The lucid argv travels here (LUCID_COCKPIT_ARG0..n), never inside `args`: the command line is a constant
   *  per platform and the terminal's shell or AppleScript expands the paths as data, so no env-derived path
   *  is ever parsed as shell, AppleScript or cmd.exe syntax. */
  env: Record<string, string>;
}

/** A path that may go onto the cockpit command line: absolute, existing, and made only of characters no shell,
 *  AppleScript or cmd.exe treats specially. The repo root and resources dir come from env (LUCID_RESOURCES,
 *  the probed repo root), so anything else is refused rather than quoted. Null when refused. */
export function safeLaunchPath(p: string, exists: (p: string) => boolean): string | null {
  if (!p || (!isAbsolute(p) && !/^[A-Za-z]:\\/.test(p))) return null;
  // Keep this allow-list tight: on Windows the value is expanded by cmd.exe as %VAR% in parse phase 1, BEFORE quotes
  // or & | ^ < > ( ) ! % are handled, so widening it (for example for "Program Files (x86)") re-opens injection.
  if (!/^[A-Za-z0-9 _.\/\\:+@-]+$/.test(p)) return null;
  return exists(p) ? p : null;
}

/** The argv that runs `lucid`: the compiled launcher when present, else Bun on the launcher source. */
export function lucidArgv(repo: string, platform: string, bun: string, exists: (p: string) => boolean): string[] {
  const exe = join(repo, "bin", platform === "win32" ? "lucid.exe" : "lucid");
  return exists(exe) ? [exe] : [bun, join(repo, "harness", "launcher", "lucid_acp.ts")];
}

/** The command that opens a terminal running `<lucid> cockpit`. Pure. Null when this platform has no known
 *  terminal program. Only the argv COUNT shapes the command line; the values go through `env`. */
export function cockpitLaunchPlan(platform: string, lucid: readonly string[], hasLinuxTerminal: boolean): CockpitLaunchPlan | null {
  const names = lucid.map((_, i) => `LUCID_COCKPIT_ARG${i}`);
  const env = Object.fromEntries(names.map((n, i) => [n, lucid[i]!]));
  if (platform === "win32") {
    // `start` opens a new console that inherits env; `cmd /s /k "<line>"` strips exactly the outer quotes and keeps
    // the window open if the cockpit exits with an error, so the user can read it instead of watching it vanish.
    const line = [...names.map((n) => `"%${n}%"`), "cockpit"].join(" ");
    return { cmd: "cmd.exe", args: ["/d", "/c", "start", "\"LUCID Cockpit\"", "cmd.exe", "/s", "/k", `"${line}"`], verbatim: true, env };
  }
  if (platform === "darwin") {
    // Terminal's new shell does not inherit osascript's env, so AppleScript reads it and quotes it for the shell.
    const parts = names.map((n) => `quoted form of (system attribute "${n}")`).join(" & \" \" & ");
    return { cmd: "osascript", args: ["-e", `tell application "Terminal" to do script (${parts} & " cockpit")`, "-e", "tell application \"Terminal\" to activate"], verbatim: false, env };
  }
  if (hasLinuxTerminal) return { cmd: "x-terminal-emulator", args: ["-e", "sh", "-c", [...names.map((n) => `"$${n}"`), "cockpit"].join(" ")], verbatim: false, env };
  return null;
}

/** Open the window. Resolves with a sentence for the UI either way; never throws. */
export async function openCockpitWindow(repo: string, resources: string): Promise<{ ok: boolean; reason?: string }> {
  const bundled = resources ? safeLaunchPath(join(resources, "runtimes", process.platform === "win32" ? "bun.exe" : "bun"), existsSync) : null;
  const bun = bundled ?? "bun";
  const argv = lucidArgv(repo, process.platform, bun, existsSync);
  const lucid = argv.map((a) => (a === "bun" ? a : safeLaunchPath(a, existsSync)));
  if (lucid.some((a) => a === null)) return { ok: false, reason: "The LUCID install path has characters Cockpit cannot launch safely. Run `lucid cockpit` in a terminal yourself." };
  const plan = cockpitLaunchPlan(process.platform, lucid as string[], existsSync("/usr/bin/x-terminal-emulator"));
  if (!plan) return { ok: false, reason: "No terminal program was found to open Cockpit in. Run `lucid cockpit` in a terminal yourself." };
  const { promise, resolve } = Promise.withResolvers<{ ok: boolean; reason?: string }>();
  try {
    const child = spawn(plan.cmd, plan.args, { detached: true, stdio: "ignore", env: { ...process.env, ...plan.env }, windowsHide: false, windowsVerbatimArguments: plan.verbatim });
    child.once("error", (e) => resolve({ ok: false, reason: `Could not open a terminal: ${e.message}` }));
    child.once("spawn", () => { child.unref(); resolve({ ok: true }); });
  } catch (e) {
    resolve({ ok: false, reason: `Could not open a terminal: ${e instanceof Error ? e.message : String(e)}` });
  }
  return await promise;
}
