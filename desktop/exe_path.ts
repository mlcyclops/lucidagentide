// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/exe_path.ts - #885: how LUCID's own code names a program it starts. On Windows a bare program name is looked
// up in the child's working folder before PATH (Bun.spawn, proven live by scripts/qa_885_live.mjs --phases plant), and
// LUCID starts programs in folders an agent can write (a lane's worktree). So a first-party spawn never passes a bare
// name: a Windows system tool by its System32 path, the command interpreter by external_agents.systemShell, anything
// else from PATH's absolute entries only (external_agents.findOnPath: no working folder, no relative entry).

import { win32 } from "node:path";
import { envValue, findOnPath, isExecutable, pathEnvFrom, type IsExec } from "./external_agents.ts";

/** A Windows system tool (taskkill.exe, reg.exe, ...) by its absolute System32 path: SystemRoot when it is absolute,
 *  else C:\Windows. */
export function system32Exe(name: string, env: Record<string, string | undefined> = process.env): string {
  const root = envValue(env, "SystemRoot");
  return win32.join(root && win32.isAbsolute(root) ? root : "C:\\Windows", "System32", name);
}

/** A program named on PATH (`gh`) as an absolute path from PATH's absolute entries, or null when it is not installed. */
export function programPath(bin: string, env: Record<string, string | undefined> = process.env, platform: string = process.platform, isExec: IsExec = isExecutable): string | null {
  return findOnPath(bin, pathEnvFrom(env, platform), isExec);
}
