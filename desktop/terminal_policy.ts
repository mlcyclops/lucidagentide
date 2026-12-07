// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/terminal_policy.ts - P-TERM.1 (ADR-0800): what the built-in terminal may do. The PTY sidecar
// (native/lucid-pty) holds no policy; every decision lives here and is applied by terminal_routes.ts before a
// session starts:
//   - managed policy can turn the terminal off (`terminal.allow: false`, GPO `TerminalAllow`); open terminals end;
//   - a terminal opens only in the workspace or in a live agent's folder (its worktree), or a folder inside one of
//     those, symlinks resolved on both sides;
//   - it runs the user's own shell (or a program the engine names) with the user's environment MINUS every
//     LUCID_* / OMP_* / PI_* token and URL, every provider key LUCID knows or holds, and ELECTRON_RUN_AS_NODE.
// Pure apart from the file system probes it is handed.

import { existsSync, statSync } from "node:fs";
import { basename, posix, win32 } from "node:path";
import { findOnPath, insideWorktree, pathEnvFrom, envValue, systemShell, type IsExec, isExecutable } from "./external_agents.ts";
import type { ManagedConfig } from "./managed_config.ts";

// ── managed switch ───────────────────────────────────────────────────────────────────────────────────

export interface TerminalPolicyView {
  allowed: boolean;
  /** Why not, one sentence for the panel. Empty when allowed. */
  reason: string;
  /** Managed policy decided this. */
  managed: boolean;
  org?: string;
}

/** May a terminal run? On by default; a managed `terminal.allow: false` turns it off. Tighten-only: nothing else in a
 *  managed config turns it off, since the terminal is the user's own shell, exactly what they can already open. */
export function terminalPolicy(mc: ManagedConfig | null): TerminalPolicyView {
  if (mc?.terminal?.allow === false) {
    const org = typeof mc.orgName === "string" && mc.orgName.trim() ? mc.orgName.trim() : undefined;
    return { allowed: false, reason: `${org ?? "Your organization"} turned the built-in terminal off.`, managed: true, ...(org ? { org } : {}) };
  }
  return { allowed: true, reason: "", managed: false };
}

// ── folders ──────────────────────────────────────────────────────────────────────────────────────────

export interface TerminalFolder {
  path: string;
  /** What the panel calls it: the workspace folder's name, or the agent's name. */
  label: string;
  kind: "workspace" | "agent";
  laneId?: string;
}

/** The roots a terminal may open in: the workspace, then each live agent's folder (deduplicated; an agent working in
 *  the workspace itself adds nothing). */
export function terminalFolders(workspace: string, lanes: readonly { id: string; name: string; cwd: string }[], platform: string = process.platform): TerminalFolder[] {
  const key = (p: string) => (platform === "win32" ? p.toLowerCase() : p).replace(/[\\/]+$/, "");
  const seen = new Set<string>();
  const out: TerminalFolder[] = [];
  if (workspace) {
    seen.add(key(workspace));
    out.push({ path: workspace, label: basename(workspace) || workspace, kind: "workspace" });
  }
  for (const l of lanes) {
    if (!l.cwd || seen.has(key(l.cwd))) continue;
    seen.add(key(l.cwd));
    out.push({ path: l.cwd, label: l.name || basename(l.cwd), kind: "agent", laneId: l.id });
  }
  return out;
}

const isDir = (p: string): boolean => {
  try { return statSync(p).isDirectory(); } catch { return false; }
};

/** Is `cwd` an existing folder at or inside one of `roots`? Absolute paths only. */
export function folderAllowed(cwd: string, roots: readonly TerminalFolder[], platform: string = process.platform, dirExists: (p: string) => boolean = isDir): boolean {
  if (!cwd || !(platform === "win32" ? win32.isAbsolute(cwd) : posix.isAbsolute(cwd))) return false;
  if (!dirExists(cwd)) return false;
  return roots.some((r) => !!r.path && insideWorktree(r.path, cwd, r.path, platform));
}

// ── environment ──────────────────────────────────────────────────────────────────────────────────────

/** Prefixes no terminal inherits: LUCID's own tokens, ready URLs and switches, and its agent runtime's. */
const SCRUB_PREFIX = /^(LUCID_|OMP_|PI_|ASKSAGE_)/i;
/** Process switches the engine runs under that would break a program the user starts (an Electron app run as Node). */
const SCRUB_EXACT: Record<string, true> = { electron_run_as_node: true, electron_no_attach_console: true };
/** A provider key by its shape, also when LUCID does not list that provider. */
const KEY_SHAPE = /_API_KEY$/i;

/** The terminal's whole environment: `src` (the engine's, i.e. the user's plus what LUCID pushed into it) minus the
 *  LUCID prefixes, the exact switches, anything shaped like an API key and every name in `providerNames` (the env
 *  names Settings > Providers configures and the keys the user saved, any case), plus terminal identification. */
export function terminalEnv(src: Record<string, string | undefined>, providerNames: Iterable<string>, platform: string = process.platform): Record<string, string> {
  const drop = new Set<string>([...providerNames].map((n) => n.toLowerCase()));
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(src)) {
    if (v === undefined) continue;
    const lower = k.toLowerCase();
    if (SCRUB_PREFIX.test(k) || SCRUB_EXACT[lower] === true || KEY_SHAPE.test(k) || drop.has(lower)) continue;
    out[k] = v;
  }
  out.TERM = "xterm-256color";
  out.COLORTERM = "truecolor";
  out.TERM_PROGRAM = "Lucid";
  if (platform !== "win32" && !out.LANG && !out.LC_ALL) out.LANG = "en_US.UTF-8";
  return out;
}

// ── programs ─────────────────────────────────────────────────────────────────────────────────────────

export interface ShellPlan { program: string; args: string[]; label: string }

/** The user's shell. Windows: PowerShell 7 (`pwsh`) on PATH, else Windows PowerShell, else cmd.exe, each by absolute
 *  path (a bare name would be looked up in the terminal's folder first). macOS: $SHELL (absolute) as a login shell,
 *  else /bin/zsh. Elsewhere: $SHELL (absolute), else /bin/bash, else /bin/sh. Null when none exists. */
export function defaultShell(env: Record<string, string | undefined>, platform: string = process.platform, exists: (p: string) => boolean = existsSync, isExec: IsExec = isExecutable): ShellPlan | null {
  if (platform === "win32") {
    const pwsh = findOnPath("pwsh", pathEnvFrom(env, platform), isExec);
    if (pwsh) return { program: pwsh, args: ["-NoLogo"], label: "PowerShell" };
    const root = envValue(env, "SystemRoot");
    if (root && win32.isAbsolute(root)) {
      const ps = win32.join(root, "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
      if (exists(ps)) return { program: ps, args: ["-NoLogo"], label: "Windows PowerShell" };
    }
    const cmd = systemShell(envValue(env, "ComSpec"), root);
    return cmd && exists(cmd) ? { program: cmd, args: [], label: "Command Prompt" } : null;
  }
  const shell = env.SHELL;
  const login = platform === "darwin" ? ["-l"] : [];
  if (shell && posix.isAbsolute(shell) && exists(shell)) return { program: shell, args: login, label: posix.basename(shell) };
  for (const s of platform === "darwin" ? ["/bin/zsh", "/bin/bash", "/bin/sh"] : ["/bin/bash", "/bin/sh"]) {
    if (exists(s)) return { program: s, args: login, label: posix.basename(s) };
  }
  return null;
}

const SAFE_ARG = /^[^\0\r\n]{0,4096}$/;

/** A program the engine was asked to run (P-TERM.2's handoff API): an absolute path, or a bare name found on PATH
 *  (absolute PATH entries only). Arguments are passed as they are, one per element; none may hold NUL or a line
 *  break, and at most 64. Null when it cannot be resolved. */
export function resolveCommand(command: string, args: readonly string[], env: Record<string, string | undefined>, platform: string = process.platform, isExec: IsExec = isExecutable): ShellPlan | null {
  if (!command || args.length > 64 || !args.every((a) => SAFE_ARG.test(a))) return null;
  const abs = platform === "win32" ? win32.isAbsolute(command) : posix.isAbsolute(command);
  let program: string | null = null;
  if (abs) program = isExec(command, platform) ? command : null;
  else if (/^[A-Za-z0-9_.+-]{1,128}$/.test(command)) program = findOnPath(command, pathEnvFrom(env, platform), isExec);
  if (!program) return null;
  const label = program.split(/[\\/]/).pop() || program;
  // Windows cannot start a .cmd or .bat by itself: it runs through cmd.exe /d /c by absolute path.
  if (platform === "win32" && /\.(cmd|bat)$/i.test(program)) {
    const cmd = systemShell(envValue(env, "ComSpec"), envValue(env, "SystemRoot"));
    if (!cmd || /["%^&|<>!]/.test(program)) return null;
    return { program: cmd, args: ["/d", "/c", program, ...args], label };
  }
  return { program, args: [...args], label };
}
