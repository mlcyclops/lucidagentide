// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/host_git.test.ts - ADR-0804: a repository's own hook, run by LUCID's host git (the commit panel's Commit,
// `repoHooks`), never inherits a provider key or a LUCID token from the engine. A real git runs a real pre-commit hook
// that writes its environment to a file.

import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { hostGit, type HostGitResult } from "./host_git.ts";

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }); });

const PARENT: Record<string, string> = {
  HOSTGIT_TEST_PROVIDER: "provider-secret-1",
  HOSTGIT_TEST_API_KEY: "shape-secret-2",
  LUCID_HOSTGIT_TEST_TOKEN: "lucid-secret-3",
  HOSTGIT_TEST_KEEP: "kept-4",
};

describe("host git's environment", () => {
  test("a repository hook gets no provider key and no LUCID token; PATH, HOME, other variables and the caller's env still reach it", async () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-hostgit-env-"));
    dirs.push(base);
    const repo = join(base, "repo");
    mkdirSync(repo);
    const init = Bun.spawnSync(["git", "init", "-q", "-b", "main"], { cwd: repo, stdout: "pipe", stderr: "pipe" });
    expect(init.exitCode).toBe(0);
    const dump = join(base, "hook-env.txt").replace(/\\/g, "/");
    const hook = join(repo, ".git", "hooks", "pre-commit");
    writeFileSync(hook, `#!/bin/sh\nenv > "${dump}"\n`);
    chmodSync(hook, 0o755);

    const saved = Object.fromEntries(Object.keys(PARENT).map((k) => [k, process.env[k]]));
    Object.assign(process.env, PARENT);
    let r: HostGitResult | null = null;
    try {
      r = await hostGit(repo, ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"], {
        repoHooks: true,
        providerNames: ["HOSTGIT_TEST_PROVIDER"],
        env: { HOSTGIT_TEST_CALLER: "caller-5" },
      });
    } finally {
      for (const [k, v] of Object.entries(saved)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
    }
    expect(r?.refused).toBeNull();
    expect(r?.ok).toBe(true);
    const env = readFileSync(dump, "utf8");
    expect(env).not.toContain("provider-secret-1");
    expect(env).not.toContain("shape-secret-2");
    expect(env).not.toContain("lucid-secret-3");
    expect(env).toContain("HOSTGIT_TEST_KEEP=kept-4");
    expect(env).toContain("HOSTGIT_TEST_CALLER=caller-5");
    expect(env).toMatch(/^PATH=./im);
    expect(env).toMatch(/^HOME=./im);
  }, 30_000);

  test("provider names that cannot be read refuse the call before git runs (fail-closed)", async () => {
    const r = await hostGit(tmpdir(), ["status"], { providerNames: { [Symbol.iterator]: () => { throw new Error("settings unreadable"); } } });
    expect(r.ok).toBe(false);
    expect(r.refused).toContain("settings unreadable");
  });
});
