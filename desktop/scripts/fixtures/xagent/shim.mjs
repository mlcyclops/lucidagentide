// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fixtures/xagent/shim.mjs - P-XCLI.1 (ADR-0791): put the fake ACP agent on PATH under a real
// agent's command name, the way an npm global install does (a `.cmd` shim on Windows, an executable sh script
// elsewhere), so tests and the demo exercise the same PATH detection and launch path a real install takes.
// Written at runtime into a temp folder, so no executable bit has to live in git. P-TERM.2 (ADR-0801) puts the fake
// interactive CLI (fake_cli.mjs) on PATH the same way, as an agent's plain CLI or as `lucid`.

import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

export const FAKE_XAGENT = join(dirname(fileURLToPath(import.meta.url)), "fake_xagent.mjs");
/** P-TERM.2 (ADR-0801): the fake interactive CLI (an agent's plain CLI, or `lucid`) for the Terminal panel. */
export const FAKE_CLI = join(dirname(fileURLToPath(import.meta.url)), "fake_cli.mjs");

function writeShim(dir, bin, runtime, script, extraArgs) {
  mkdirSync(dir, { recursive: true });
  const extra = extraArgs.map((a) => ` ${a}`).join("");
  if (process.platform === "win32") {
    const p = join(dir, `${bin}.cmd`);
    // `@echo off` first: a batch file echoes its commands to stdout, which is the agent's ACP channel.
    writeFileSync(p, `@echo off\r\n"${runtime}" "${script}"${extra} %*\r\n`);
    return p;
  }
  const p = join(dir, bin);
  writeFileSync(p, `#!/bin/sh\nexec "${runtime}" "${script}"${extra} "$@"\n`);
  chmodSync(p, 0o755);
  return p;
}

/** Write `<dir>/<bin>` (`<bin>.cmd` on Windows) running the fake agent with `runtime` (bun or node). Returns its path. */
export function writeAgentShim(dir, bin, runtime, extraArgs = []) {
  return writeShim(dir, bin, runtime, FAKE_XAGENT, extraArgs);
}

/** Write `<dir>/<bin>` running the fake interactive CLI as `<bin>`: it prints `fake-<bin> ready` and its argv. */
export function writeCliShim(dir, bin, runtime) {
  return writeShim(dir, bin, runtime, FAKE_CLI, [bin]);
}
