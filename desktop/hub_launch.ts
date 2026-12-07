// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/hub_launch.ts - P-TUI.2: open `lucid hub` (the terminal hub, P-TUI.1) in a NEW terminal window from
// the app, so the Fleet view and the launcher can offer it without the user knowing it is a CLI.
//
// The hub attaches to THIS engine through the P-TUI.0 discovery file, so the window it opens is a second
// client of the same fleet: lanes spawned in the GUI appear in its Fleet deck and vice versa.
//
// What runs: bin/lucid(.exe), the compiled launcher every desktop dist ships (P-EXT.4); in a source checkout
// that never compiled it, Bun runs harness/launcher/lucid_acp.ts instead. The engine opens the window (not
// the renderer, not the agent): the route is UI-token only, the command is fixed with no argument from the
// request, and it never runs inside the agent's sandbox.
//
// P-TERM.2 (ADR-0801): `openHub` runs the hub in a built-in Terminal panel tab first (terminal_routes.openTerminal,
// the panel's policy and scrubbed environment plus LUCID_DATA_ROOT so the hub finds this engine's discovery file).
// A source checkout without the compiled launcher prefers a `lucid` on PATH there, the one `lucid hub` in any
// terminal runs. When the terminal is unavailable (no lucid-pty helper) the external window below is the fallback;
// when managed policy turned the terminal off, the hub is refused with that reason, never moved to a window.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { findOnPath, pathEnvFrom } from "./external_agents.ts";
import type { TerminalInfo } from "./terminal_host.ts";
import { openTerminal, terminalBlocked, type TerminalCtx } from "./terminal_routes.ts";

export interface HubLaunchPlan {
  cmd: string;
  args: string[];
  /** Windows needs the command line passed through untouched so the nested quotes survive. */
  verbatim: boolean;
}

/** The argv that runs `lucid`: the compiled launcher when present, else Bun on the launcher source. */
export function lucidArgv(repo: string, platform: string, bun: string, exists: (p: string) => boolean): string[] {
  const exe = join(repo, "bin", platform === "win32" ? "lucid.exe" : "lucid");
  return exists(exe) ? [exe] : [bun, join(repo, "harness", "launcher", "lucid_acp.ts")];
}

/** The command that opens a terminal running `<lucid> hub`. Pure. Null when this platform has no known
 *  terminal program. */
export function hubLaunchPlan(platform: string, lucid: readonly string[], hasLinuxTerminal: boolean): HubLaunchPlan | null {
  const line = [...lucid.map((a) => `"${a}"`), "hub"].join(" ");
  if (platform === "win32") {
    // `start` opens a new console; `cmd /s /k "<line>"` strips exactly the outer quotes and keeps the window
    // open if the hub exits with an error, so the user can read it instead of watching a window vanish.
    return { cmd: "cmd.exe", args: ["/d", "/c", "start", "\"LUCID hub\"", "cmd.exe", "/s", "/k", `"${line}"`], verbatim: true };
  }
  if (platform === "darwin") {
    const script = line.replace(/\\/g, "\\\\").replace(/"/g, "\\\"");
    return { cmd: "osascript", args: ["-e", `tell application "Terminal" to do script "${script}"`, "-e", "tell application \"Terminal\" to activate"], verbatim: false };
  }
  if (hasLinuxTerminal) return { cmd: "x-terminal-emulator", args: ["-e", "sh", "-c", line], verbatim: false };
  return null;
}

/** The Bun that runs the launcher source: the dist's bundled runtime, else `bun` on PATH. */
function bunPath(resources: string): string {
  const bundled = resources ? join(resources, "runtimes", process.platform === "win32" ? "bun.exe" : "bun") : "";
  return bundled && existsSync(bundled) ? bundled : "bun";
}

/** The argv that runs `lucid` in a built-in terminal tab: the compiled launcher when present, else a `lucid` on PATH
 *  (`onPath`, absolute; what `lucid hub` typed in any terminal runs), else Bun on the launcher source. Pure. */
export function hubTerminalArgv(repo: string, platform: string, bun: string, exists: (p: string) => boolean, onPath: string | null): string[] {
  const compiled = join(repo, "bin", platform === "win32" ? "lucid.exe" : "lucid");
  if (onPath && !exists(compiled)) return [onPath];
  return lucidArgv(repo, platform, bun, exists);
}

export type HubOpenResult = { ok: true; terminal: TerminalInfo } | { ok: true; window: true } | { ok: false; reason: string };

/** P-TERM.2 (ADR-0801): the classic hub in a built-in terminal tab, else (no lucid-pty helper, or the tab could not
 *  open) in a new terminal window; refused with the policy's reason when managed policy turned the terminal off.
 *  Resolves with a sentence for the UI either way; never throws. `openWindow` is a test seam. */
export async function openHub(repo: string, resources: string, term: TerminalCtx, openWindow: typeof openHubWindow = openHubWindow): Promise<HubOpenResult> {
  const blocked = terminalBlocked(term);
  if (blocked?.managed) return { ok: false, reason: `${blocked.reason} The classic hub opens in the built-in terminal, so it is off too.` };
  if (!blocked) {
    const env = (term.env ?? (() => process.env))();
    const argv = hubTerminalArgv(repo, process.platform, bunPath(resources), existsSync, findOnPath("lucid", pathEnvFrom(env)));
    const dataRoot = env.LUCID_DATA_ROOT;
    const r = openTerminal(term, { command: argv[0]!, args: [...argv.slice(1), "hub"], label: "Classic hub", origin: "handoff", ...(dataRoot ? { extraEnv: { LUCID_DATA_ROOT: dataRoot } } : {}) });
    if (r.ok) return { ok: true, terminal: r.terminal };
    // Fail-closed: a policy that arrived meanwhile refuses rather than opening a window instead.
    const now = terminalBlocked(term);
    if (now?.managed) return { ok: false, reason: now.reason };
  }
  const w = await openWindow(repo, resources);
  return w.ok ? { ok: true, window: true } : { ok: false, reason: w.reason ?? "The hub did not open." };
}

/** Open the window. Resolves with a sentence for the UI either way; never throws. */
export async function openHubWindow(repo: string, resources: string): Promise<{ ok: boolean; reason?: string }> {
  const bun = bunPath(resources);
  const plan = hubLaunchPlan(process.platform, lucidArgv(repo, process.platform, bun, existsSync), existsSync("/usr/bin/x-terminal-emulator"));
  if (!plan) return { ok: false, reason: "No terminal program was found to open the hub in. Run `lucid hub` in a terminal yourself." };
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
