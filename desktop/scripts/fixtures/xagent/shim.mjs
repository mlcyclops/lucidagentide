// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fixtures/xagent/shim.mjs - P-XCLI.1 (ADR-0791): put the fake ACP agent on PATH under a real
// agent's command name, the way an npm global install does (a `.cmd` shim on Windows, an executable sh script
// elsewhere), so tests and the demo exercise the same PATH detection and launch path a real install takes.
// Written at runtime into a temp folder, so no executable bit has to live in git.

import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const FAKE_XAGENT = join(dirname(fileURLToPath(import.meta.url)), "fake_xagent.mjs");

/** Write `<dir>/<bin>` (`<bin>.cmd` on Windows) running the fake agent with `runtime` (bun or node). Returns its path. */
export function writeAgentShim(dir, bin, runtime, extraArgs = []) {
  mkdirSync(dir, { recursive: true });
  const extra = extraArgs.map((a) => ` ${a}`).join("");
  if (process.platform === "win32") {
    const p = join(dir, `${bin}.cmd`);
    // `@echo off` first: a batch file echoes its commands to stdout, which is the agent's ACP channel.
    writeFileSync(p, `@echo off\r\n"${runtime}" "${FAKE_XAGENT}"${extra} %*\r\n`);
    return p;
  }
  const p = join(dir, bin);
  writeFileSync(p, `#!/bin/sh\nexec "${runtime}" "${FAKE_XAGENT}"${extra} "$@"\n`);
  chmodSync(p, 0o755);
  return p;
}
