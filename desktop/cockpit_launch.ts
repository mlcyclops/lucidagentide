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
}

/** A path that may go onto the cockpit command line: absolute, existing, and made only of characters no shell,
 *  AppleScript or cmd.exe treats specially. The repo root and resources dir come from env (LUCID_RESOURCES,
 *  the probed repo root), so anything else is refused rather than quoted. Null when refused. */
export function safeLaunchPath(p: string, exists: (p: string) => boolean): string | null {
  if (!p || (!isAbsolute(p) && !/^[A-Za-z]:\\/.test(p))) return null;
  if (!/^[A-Za-z0-9 _.\/\\:+@-]+$/.test(p)) return null;
  return exists(p) ? p : null;
}

/** The argv that runs `lucid`: the compiled launcher when present, else Bun on the launcher source. */
export function lucidArgv(repo: string, platform: string, bun: string, exists: (p: string) => boolean): string[] {
  const exe = join(repo, "bin", platform === "win32" ? "lucid.exe" : "lucid");
  return exists(exe) ? [exe] : [bun, join(repo, "harness", "launcher", "lucid_acp.ts")];
}

/** The command that opens a terminal running `<lucid> cockpit`. Pure. Null when this platform has no known
 *  terminal program. */
export function cockpitLaunchPlan(platform: string, lucid: readonly string[], hasLinuxTerminal: boolean): CockpitLaunchPlan | null {
  const line = [...lucid.map((a) => `"${a}"`), "cockpit"].join(" ");
  if (platform === "win32") {
    // `start` opens a new console; `cmd /s /k "<line>"` strips exactly the outer quotes and keeps the window
    // open if the cockpit exits with an error, so the user can read it instead of watching a window vanish.
    return { cmd: "cmd.exe", args: ["/d", "/c", "start", "\"LUCID Cockpit\"", "cmd.exe", "/s", "/k", `"${line}"`], verbatim: true };
  }
  if (platform === "darwin") {
    const script = line.replace(/\\/g, "\\\\").replace(/"/g, "\\\"");
    return { cmd: "osascript", args: ["-e", `tell application "Terminal" to do script "${script}"`, "-e", "tell application \"Terminal\" to activate"], verbatim: false };
  }
  if (hasLinuxTerminal) return { cmd: "x-terminal-emulator", args: ["-e", "sh", "-c", line], verbatim: false };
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
    const child = spawn(plan.cmd, plan.args, { detached: true, stdio: "ignore", windowsHide: false, windowsVerbatimArguments: plan.verbatim });
    child.once("error", (e) => resolve({ ok: false, reason: `Could not open a terminal: ${e.message}` }));
    child.once("spawn", () => { child.unref(); resolve({ ok: true }); });
  } catch (e) {
    resolve({ ok: false, reason: `Could not open a terminal: ${e instanceof Error ? e.message : String(e)}` });
  }
  return await promise;
}
