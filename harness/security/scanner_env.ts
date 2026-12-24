// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/security/scanner_env.ts - which scanner a LUCID program and the omp it starts use (P-SCANPY.1, ADR-0366).
// The launcher and the engine set both variables on their own environment before anything starts, so the omp they start
// never finds them unset (P-GATE.2, ADR-0853).

import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { programPath } from "../../desktop/exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)

type Env = Record<string, string | undefined>;

/** The desktop app's userData dir (Electron app.getPath('userData') == productName under the OS app-data
 *  root), where first-run provisioning puts the scanner venv. The standalone launcher mirrors it so it
 *  can find that interpreter when an IDE (not Electron) spawned it. */
function userDataDir(): string {
  const home = homedir();
  if (process.platform === "win32") return join(process.env.APPDATA || join(home, "AppData", "Roaming"), "LucidAgentIDE");
  if (process.platform === "darwin") return join(home, "Library", "Application Support", "LucidAgentIDE");
  return join(process.env.XDG_CONFIG_HOME || join(home, ".config"), "LucidAgentIDE");
}

/** Every interpreter the standalone launcher may use for the scanner, best first.
 *
 *  The BUNDLED relocatable CPython comes first, because that is the whole point of ADR-0225: a packaged
 *  install must provision its scanner interpreter OFFLINE. `desktop/runtime.ts` already does exactly
 *  this (`findScannerPython() = bundledPython() ?? venvs`), but it reads Electron's
 *  `process.resourcesPath`, which does not exist here, so this path had NO bundled branch at all and
 *  fell through `scanner_client.resolvePython()` to the bare name `python`.
 *
 *  P-SCANPY.1 (ADR-0366): that is why a packaged arm64 install failed `lucid check` with "scanner
 *  sidecar unreachable: scanner stdin not writable" on a box whose bundled interpreter was sitting
 *  right there and working. Ubuntu 24.04 ships `python3` and NO `python`, so the fallback could not
 *  resolve and the child died instantly. Nothing arm64-specific about it: `bin/lucid` is the binary the
 *  marketplace IDE extensions spawn (P-EXT.1/ADR-0038), so on ANY packaged platform without a global
 *  `python` or a pre-existing scanner venv, the gated ACP agent could not start.
 *
 *  Two bundled layouts, because the launcher runs from both: a packaged tree puts `repo` and `runtimes`
 *  side by side under `resources/`, while a dev checkout has `desktop/runtimes/` (build/fetch-runtimes
 *  writes there). POSIX prefers `bin/python3` and falls back to the versioned `bin/python3.12`, the real
 *  binary the aliases symlink to, matching runtime.ts bundledPython(). */
function scannerPythonCandidates(repo: string): string[] {
  const leaf = `python-${process.platform}-${process.arch}`;
  const rel = process.platform === "win32"
    ? [["python.exe"]]
    : [["bin", "python3"], ["bin", "python3.12"], ["bin", "python"]];
  const out: string[] = [];
  for (const base of [join(repo, "..", "runtimes", leaf), join(repo, "desktop", "runtimes", leaf)]) {
    for (const parts of rel) out.push(join(base, ...parts));
  }
  // Then the venvs: a dev checkout's project venv, then the desktop app's first-run provisioning.
  const venvPy = process.platform === "win32" ? ["Scripts", "python.exe"] : ["bin", "python"];
  for (const venv of [join(repo, "scanner-sidecar", ".venv"), join(userDataDir(), "runtimes", "scanner-venv")]) {
    out.push(join(venv, ...venvPy));
  }
  return out;
}

/** Point the scanner at the on-disk sidecar and a Python, so the gate's fail-closed scan can run from a standalone or
 *  compiled launch. A value LUCID was started with stays when it names something that is there. Both are always set
 *  afterwards: with no Python at all, to the project venv's path, and then the scanner does not start and every scan
 *  fails closed. Changes `env`, which the omp child inherits. */
export function resolveScannerEnv(env: Env, repo: string): void {
  if (!env.LUCID_SCANNER_DIR || !existsSync(join(env.LUCID_SCANNER_DIR, "server.py"))) env.LUCID_SCANNER_DIR = join(repo, "scanner-sidecar");
  if (env.SCANNER_PYTHON && existsSync(env.SCANNER_PYTHON)) return;
  const candidates = scannerPythonCandidates(repo);
  env.SCANNER_PYTHON = candidates.find((c) => existsSync(c)) ?? programPath(process.platform === "win32" ? "python" : "python3") ?? candidates.at(-1)!;
}
