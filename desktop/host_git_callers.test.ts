// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/host_git_callers.test.ts - LUCID's own git on a user's repository runs nothing the repository's config
// names (host_git.ts, ADR-0399, ADR-0804), whichever part of the app reads it: the vault's .env scan
// (vault_env_import.ts) and the monthly code activity count (tools/memory_data.ts). Also: the checkout gate's
// refusal names the program and subcommand, never the whole command line.
//
// Each repository has a commit with a signature header and sets log.showSignature plus a gpg.program that leaves
// a marker file, so any `git log` that read the repository's config would leave the marker.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gitEverCommitted } from "./vault_env_import.ts";
import { gitSweeps, sweepDecision } from "./git_sweep.ts";

const tools = !!Bun.which("git") && process.platform !== "win32";
let root = "";
let gitEnv: Record<string, string> = {};
let n = 0;

const git = (cwd: string, ...args: string[]): string => {
  const r = Bun.spawnSync(["git", ...args], { cwd, env: gitEnv, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  return r.stdout.toString();
};

/** A repository under `parent` with a signed-looking HEAD whose config would run a program on `git log`. */
function repoWithMarker(parent: string): { dir: string; marker: string } {
  const dir = join(parent, `repo-${++n}`);
  const marker = join(root, `gpg-ran-${n}`);
  mkdirSync(dir, { recursive: true });
  git(dir, "init", "-q", "-b", "main");
  writeFileSync(join(dir, ".env"), "A=1\n");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "one");
  const [head, ...rest] = git(dir, "cat-file", "commit", "HEAD").split("\n\n");
  writeFileSync(join(root, "c.tmp"), `${head}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n AAAA\n -----END PGP SIGNATURE-----\n\n${rest.join("\n\n")}`);
  git(dir, "update-ref", "refs/heads/main", git(dir, "hash-object", "-t", "commit", "-w", join(root, "c.tmp")).trim());
  const gpg = join(root, `gpg-${n}.sh`);
  writeFileSync(gpg, `#!/bin/sh\ntouch "${marker}"\nexit 1\n`);
  chmodSync(gpg, 0o755);
  git(dir, "config", "log.showSignature", "true");
  git(dir, "config", "gpg.program", gpg);
  return { dir, marker };
}

beforeAll(() => {
  if (!tools) return;
  root = mkdtempSync(join(tmpdir(), "host-git-callers-"));
  writeFileSync(join(root, ".gitconfig"), "[user]\n\tname = Test\n\temail = t@example.com\n");
  gitEnv = { PATH: process.env.PATH ?? "", HOME: root, GIT_CONFIG_NOSYSTEM: "1", GIT_TERMINAL_PROMPT: "0" };
});
afterAll(() => { if (root) rmSync(root, { recursive: true, force: true }); });

describe("vault .env scan", () => {
  test.skipIf(!tools)("asking whether a file was ever committed runs nothing the repository's config names", async () => {
    const { dir, marker } = repoWithMarker(root);
    await gitEverCommitted(dir, ".env");
    expect(existsSync(marker)).toBe(false);
  });
});

describe("monthly code activity", () => {
  test.skipIf(!tools)("counting a repository's month runs nothing the repository's config names", async () => {
    // codeActivity reads only repositories under the home folder, so it runs in a child bun whose HOME is temp.
    const { dir, marker } = repoWithMarker(root);
    const runner = join(root, "activity.ts");
    writeFileSync(runner, [
      `import { codeActivity } from ${JSON.stringify(join(import.meta.dir, "..", "tools", "memory_data.ts"))};`,
      `const a = await codeActivity({ workspaces: [${JSON.stringify(dir)}], timeoutMs: 20000 });`,
      "process.stdout.write(`\\nRESULT ${JSON.stringify(a.workspaces.map((w) => w.path))}\\n`);",
      "process.exit(0);",
    ].join("\n"));
    const p = Bun.spawn([process.execPath, runner], { cwd: root, env: { PATH: process.env.PATH ?? "", HOME: root, TMPDIR: tmpdir() }, stdout: "pipe", stderr: "pipe" });
    const [out] = await Promise.all([new Response(p.stdout).text(), p.exited]);
    expect(out).toContain("RESULT ");
    expect(existsSync(marker)).toBe(false);
  }, 30_000);
});

describe("checkout gate refusal text", () => {
  test("names git and the subcommand, never the rest of the command line", () => {
    const sweeps = gitSweeps(`git commit -am "note tok-123" -- src/x.ts`);
    expect(sweeps.length).toBe(1);
    const r = sweepDecision({ sweeps, me: { id: "master", name: "Hub" }, dirty: [{ path: "src/a.ts", owner: { id: "lane-a", name: "Alpha" } }] });
    expect(r.block).toBe(true);
    expect(r.reason ?? "").toContain("git commit");
    expect(r.reason ?? "").not.toContain("tok-123");
  });
});
