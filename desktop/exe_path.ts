// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/exe_path.ts - #885, P-SEC.SPAWNPATH1 (ADR-0833): how LUCID's own code names a program it starts. On Windows
// a bare program name is looked up in the child's working folder before PATH (Bun.spawn, proven live: a git.exe
// planted in the spawn cwd ran instead of the real git), and LUCID starts programs in folders an agent can write (a
// lane's worktree, the workspace, a repo the user added). So a first-party spawn never passes a bare name: a Windows
// system tool by its System32 path, the command interpreter by systemShell, anything else from PATH's absolute
// entries only (findOnPath: no working folder, no relative entry). When none resolves, the caller gets an error,
// never the bare name back (fail-closed).

import { statSync } from "node:fs";
import * as nodePath from "node:path";

// Resolved at call time: the renderer bundle reaches this module through managed_config.ts (preview_resolve -> egress_policy),
// and the browser polyfill of node:path has no `win32` export, so a named import would fail the renderer build.
const win32 = (): typeof nodePath.win32 => nodePath.win32;
const posix = (): typeof nodePath.posix => nodePath.posix;

/** The bits of the environment PATH lookup needs. */
export interface PathEnv { platform: string; path: string; pathExt?: string }

/** Is `p` a file this platform can execute? Injected so tests need no real binaries. */
export type IsExec = (p: string, platform: string) => boolean;

export const isExecutable: IsExec = (p, platform) => {
  try {
    const s = statSync(p);
    return s.isFile() && (platform === "win32" || (s.mode & 0o111) !== 0);
  } catch { return false; }
};

/** Case-insensitive lookup of an environment variable (Windows spells it Path, POSIX PATH). */
export function envValue(env: Record<string, string | undefined>, name: string): string | undefined {
  const lower = name.toLowerCase();
  for (const [k, v] of Object.entries(env)) if (k.toLowerCase() === lower && v !== undefined) return v;
  return undefined;
}

export function pathEnvFrom(env: Record<string, string | undefined>, platform: string = process.platform): PathEnv {
  return { platform, path: envValue(env, "PATH") ?? "", pathExt: envValue(env, "PATHEXT") };
}

/** The first executable named `bin` on PATH. On Windows only PATHEXT extensions count (an npm global install
 *  writes `x.cmd` beside an extensionless sh script the OS cannot run). Relative PATH entries (".", "bin",
 *  "node_modules/.bin") are skipped: the agent runs with its worktree as the working folder, so a relative entry
 *  would let a file the agent wrote there stand in for the real CLI. */
export function findOnPath(bin: string, env: PathEnv, isExec: IsExec = isExecutable): string | null {
  // The lookup's own platform decides the path rules (S1, #885): a win32 lookup joins with `\`, never the host's `/`.
  const { isAbsolute: absolute, join: joinPath } = env.platform === "win32" ? win32() : posix();
  const dirs = env.path.split(env.platform === "win32" ? ";" : ":").map((d) => d.trim().replace(/^"(.*)"$/, "$1")).filter((d) => d && absolute(d));
  const exts = env.platform === "win32"
    ? (env.pathExt || ".COM;.EXE;.BAT;.CMD").split(";").map((e) => e.trim().toLowerCase()).filter((e) => e.startsWith("."))
    : [""];
  for (const dir of dirs) {
    for (const ext of exts) {
      const p = joinPath(dir, bin + ext);
      if (isExec(p, env.platform)) return p;
    }
  }
  return null;
}

/** The Windows command interpreter a .cmd shim runs through, as an absolute path: `ComSpec` when it names a
 *  cmd.exe by absolute path, else `<SystemRoot>\System32\cmd.exe`, else null. Never a bare "cmd.exe": a bare
 *  name is searched in the working folder first, which is the agent's own worktree. Pure. */
export function systemShell(comspec: string | undefined, systemRoot: string | undefined): string | null {
  if (comspec && win32().isAbsolute(comspec) && win32().basename(comspec).toLowerCase() === "cmd.exe") return comspec;
  if (systemRoot && win32().isAbsolute(systemRoot)) return win32().join(systemRoot, "System32", "cmd.exe");
  return null;
}

/** A Windows system tool (taskkill.exe, reg.exe, ...) by its absolute System32 path: SystemRoot when it is absolute,
 *  else C:\Windows. */
export function system32Exe(name: string, env: Record<string, string | undefined> = process.env): string {
  const root = envValue(env, "SystemRoot");
  return win32().join(root && win32().isAbsolute(root) ? root : "C:\\Windows", "System32", name);
}

/** Windows PowerShell 5.1 by its absolute path (it lives under System32\WindowsPowerShell\v1.0, not in System32). */
export function powershellExe(env: Record<string, string | undefined> = process.env): string {
  return system32Exe(win32().join("WindowsPowerShell", "v1.0", "powershell.exe"), env);
}

/** A program named on PATH (`gh`) as an absolute path from PATH's absolute entries, or null when it is not installed. */
export function programPath(bin: string, env: Record<string, string | undefined> = process.env, platform: string = process.platform, isExec: IsExec = isExecutable): string | null {
  return findOnPath(bin, pathEnvFrom(env, platform), isExec);
}

/** An argv[0] a caller passes through: kept when it is already an absolute path, else resolved like requireProgram. */
export function absoluteProgram(cmd: string, env: Record<string, string | undefined> = process.env, platform: string = process.platform, isExec: IsExec = isExecutable): string {
  return (platform === "win32" ? win32() : posix()).isAbsolute(cmd) ? cmd : requireProgram(cmd, env, platform, isExec);
}

/** A tool both platforms ship (tar): Windows' own System32 copy, else the absolute PATH entry (requireProgram). */
export function systemTool(name: string, env: Record<string, string | undefined> = process.env, platform: string = process.platform, isExec: IsExec = isExecutable): string {
  return platform === "win32" ? system32Exe(`${name}.exe`, env) : requireProgram(name, env, platform, isExec);
}

/** programPath, failing closed: the absolute path, or an Error naming the missing program. Never the bare name. */
export function requireProgram(bin: string, env: Record<string, string | undefined> = process.env, platform: string = process.platform, isExec: IsExec = isExecutable): string {
  const p = programPath(bin, env, platform, isExec);
  if (!p) throw new Error(`${bin} is not installed (LUCID looked in the folders on PATH; it never runs a ${bin} from the working folder)`);
  return p;
}
