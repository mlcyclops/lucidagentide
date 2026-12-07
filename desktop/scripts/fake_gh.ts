// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fake_gh.ts - P-ISSUE.1 (ADR-0784): build an executable `gh` that runs fake_gh_cli.ts, for the
// Issues demo's QA engine. Same technique as demo_fake_omp.ts: on Windows, bun's own launcher (omp.exe and its
// .bunx, renamed gh.exe / gh.bunx) runs a dist/cli.js that imports the fake; elsewhere a `#!/usr/bin/env bun`
// script. Returns the folder to put FIRST on PATH. `cliFile` picks the fake (P-GITPUSH.1 passes fake_gh_pr_cli.ts).

import { chmodSync, copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

export function buildFakeGh(root: string, repo: string, cliFile = "fake_gh_cli.ts"): string {
  const cli = pathToFileURL(join(repo, "desktop", "scripts", cliFile)).href;
  const body = `await import(${JSON.stringify(cli)});\n`;
  if (process.platform === "win32") {
    const bin = join(root, "node_modules", ".bin");
    const dist = join(root, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    mkdirSync(bin, { recursive: true });
    mkdirSync(dist, { recursive: true });
    copyFileSync(join(repo, "node_modules", ".bin", "omp.exe"), join(bin, "gh.exe"));
    copyFileSync(join(repo, "node_modules", ".bin", "omp.bunx"), join(bin, "gh.bunx"));
    writeFileSync(join(dist, "cli.js"), body);
    return bin;
  }
  const bin = join(root, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "gh"), `#!/usr/bin/env bun\n${body}`, { mode: 0o755 });
  chmodSync(join(bin, "gh"), 0o755);
  return bin;
}
