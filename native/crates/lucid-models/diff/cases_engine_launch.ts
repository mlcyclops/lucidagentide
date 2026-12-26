// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/engine_launch.ts (node:path is the POSIX flavor: gen.ts runs under Bun on Linux).
// The injected `exists` probe is encoded as `exists: string[]` (the paths that exist); every out also records
// `probes`, the exact paths the function asked about, in call order.
import { engineDesktopDir, engineExeName, resolveEngineSpawn } from "../../../../desktop/engine_launch.ts";

function probe(paths: string[]): { exists: (p: string) => boolean; probes: string[] } {
  const probes: string[] = [];
  return { probes, exists: (p) => (probes.push(p), paths.includes(p)) };
}

const PLATFORMS = ["win32", "linux", "darwin", "", "WIN32", "win32 ", " win32", "win64", "cygwin", "aix", "wïn32"];

// [importMetaDir, execPath, exists]
const DESKTOP_DIR: [string, string, string[]][] = [
  ["/repo/desktop", "/usr/bin/bun", ["/repo/desktop/renderer"]],
  ["/$bunfs/root", "/opt/Lucid/resources/repo/bin/lucid-engine", []],
  ["C:\\repo\\desktop", "C:\\somewhere\\bun.exe", ["C:\\repo\\desktop/renderer"]],
  ["B:\\~BUN\\root", "C:\\Program Files\\LucidAgentIDE\\resources\\repo/bin/lucid-engine.exe", []],
  ["", "", []],
  ["", "", ["renderer"]],
  [".", "lucid-engine", []],
  ["/x/", "/", []],
  ["/x/", "/a/b/", ["/x/renderer"]],
  ["//a//b/./c/..", "//opt//r/./bin//lucid-engine", []],
  ["/a/b", "/a/b/c/d/../../bin/lucid-engine", []],
  ["rel/dir", "rel/bin/engine", []],
  ["../..", "../../bin/x", []],
  ["/ünï/cødé 🦀", "/ünï/bin/lucid-engine", []],
  ["/ünï/cødé 🦀", "/ünï/bin/lucid-engine", ["/ünï/cødé 🦀/renderer"]],
  ["/r", "/one/two/three/four/five/six/seven/eight/nine/ten/bin/lucid-engine", []],
];

// [packaged, repoRoot, bun, platform, exists]
const SPAWN: [boolean, string, string, string, string[]][] = [
  [true, "/opt/repo", "/rt/bun", "linux", ["/opt/repo/bin/lucid-engine"]],
  [true, "/opt/repo", "/rt/bun", "linux", []],
  [false, "/opt/repo", "/rt/bun", "linux", ["/opt/repo/bin/lucid-engine"]],
  [true, "C:\\Program Files\\LucidAgentIDE\\resources\\repo", "C:\\rt\\bun.exe", "win32", ["C:\\Program Files\\LucidAgentIDE\\resources\\repo/bin/lucid-engine.exe"]],
  [true, "C:\\x\\resources\\repo", "C:\\rt\\bun.exe", "win32", []],
  [true, "/opt/repo", "/rt/bun", "win32", ["/opt/repo/bin/lucid-engine"]],
  [true, "", "", "", ["bin/lucid-engine"]],
  [true, "", "bun", "darwin", []],
  [true, "/", "/bun", "linux", ["/bin/lucid-engine"]],
  [true, "/a/../b/./c/", "bun", "linux", ["/b/c/bin/lucid-engine"]],
  [true, "a/b/../../..", "bun", "linux", ["../bin/lucid-engine"]],
  [true, "//srv//repo//", "bun", "darwin", ["/srv/repo/bin/lucid-engine"]],
  [true, "/ünï/ré pö 🦀", "/ünï/bun", "linux", ["/ünï/ré pö 🦀/bin/lucid-engine"]],
  [false, "", "", "", []],
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    engine_exe_name: PLATFORMS.map((p) => ({ in: p, out: engineExeName(p as NodeJS.Platform) })),
    engine_desktop_dir: DESKTOP_DIR.map(([importMetaDir, execPath, exists]) => {
      const pr = probe(exists);
      const result = engineDesktopDir(importMetaDir, execPath, pr.exists);
      return { in: { importMetaDir, execPath, exists }, out: { result, probes: pr.probes } };
    }),
    resolve_engine_spawn: SPAWN.map(([packaged, repoRoot, bun, platform, exists]) => {
      const pr = probe(exists);
      const result = resolveEngineSpawn({ packaged, repoRoot, bun, exists: pr.exists, platform: platform as NodeJS.Platform });
      return { in: { packaged, repoRoot, bun, platform, exists }, out: { result, probes: pr.probes } };
    }),
  };
}
