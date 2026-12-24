// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/host_git_sites.test.ts - the other places LUCID starts git itself go through host_git.ts (ADR-0851): the
// goal loop's scopes (acp_backend.ts), the report's change graph input (repo_collect.windowDiff, used by dev.ts), the
// Agent folder's worktree repair (agent_folder.ts) and the vault's .env scan. None of these commands runs a program a
// config names, so the sign that host git ran is its answer: a repository whose settings it does not read gets none.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { backend } from "./acp_backend.ts";
import { FolderChanges, type FolderRunDeps, type FolderState, type JobLike } from "./agent_folder.ts";
import { planGitCall, refusedGitCall } from "./git_broker.ts";
import { windowDiff } from "./repo_collect.ts";
import { scanEnvFile } from "./vault_env_import.ts";

const tools = !!Bun.which("git");
const KEYS = ["LUCID_GUI_SETTINGS_FILE", "LUCID_ENGINE_VAULT_DIR"] as const;
const saved = KEYS.map((k) => [k, process.env[k]] as const);
let root = "", n = 0;
const git = (cwd: string, ...args: string[]): void => {
  const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
};
/** A repository with one commit holding .env and a .gitignore that names it. */
function repo(refused: boolean): string {
  const d = join(root, `repo-${++n}`);
  mkdirSync(d);
  git(d, "init", "-q", "-b", "main");
  writeFileSync(join(d, ".env"), "OPENAI_API_KEY=value\n");
  writeFileSync(join(d, ".gitignore"), ".env\n");
  git(d, "add", "-f", "-A");
  git(d, "commit", "-q", "-m", "one");
  if (refused) git(d, "config", "core.pager", "cat");
  return d;
}

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "host-git-sites-")));
  process.env.LUCID_GUI_SETTINGS_FILE = join(root, "gui.json");
  process.env.LUCID_ENGINE_VAULT_DIR = join(root, "vault");
});
afterAll(() => {
  for (const [k, v] of saved) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  rmSync(root, { recursive: true, force: true });
});

describe("goal loop scopes", () => {
  test.skipIf(!tools)("lists branches, and none for a repository host git does not read", async () => {
    writeFileSync(join(root, "gui.json"), JSON.stringify({ workspace: repo(false) }));
    const s = await backend.loopScopes();
    expect([s.current, s.branches, s.worktrees.length]).toEqual(["main", ["main"], 1]);
  });
  test.skipIf(!tools)("a refused repository has no scope", async () => {
    writeFileSync(join(root, "gui.json"), JSON.stringify({ workspace: repo(true), note: "2" }));
    expect(await backend.loopScopes()).toEqual({ current: "", branches: [], worktrees: [] });
  });
});

describe("the change graph's input", () => {
  test.skipIf(!tools)("says why the diff was not read", async () => {
    expect((await windowDiff(repo(false), "2000-01-01")).numstat).toContain(".env");
    expect(await windowDiff(repo(true), "2000-01-01")).toEqual({ numstat: "", nameStatus: "", why: "its git settings name core.pager" });
  });
});

describe("Agent folder move", () => {
  const deps: FolderRunDeps<FolderState, JobLike> = {
    lanes: async () => [],
    main: { folder: () => join(root, "elsewhere"), busy: () => null, hold: (work) => work(), restart: () => {} },
    settings: { load: () => ({}), save: () => {} },
    jobs: { load: () => [], save: () => {} },
    sessions: async () => ({ moved: 0, failed: 0 }),
    ledger: () => 0,
    journal: { read: () => null, write: () => {} },
    audit: () => {},
  };
  const move = async (refused: boolean): Promise<string | null> => {
    const from = repo(refused);
    git(from, "worktree", "add", "-q", "-b", "side", join(root, `side-${n}`));
    const r = await new FolderChanges().run({ from, to: join(root, `moved-${n}`), mode: "move", rewrite: false }, deps);
    if (!r.ok) throw new Error(r.error);
    return r.data.worktrees;
  };
  test.skipIf(!tools)("repairs worktrees, and leaves those of a repository host git does not read", async () => {
    expect(await move(false)).toBe("repaired");
    expect(await move(true)).toBeNull();
  });
});

describe("vault .env scan", () => {
  test.skipIf(!tools)("a file whose history git cannot tell about counts as the repository's, and as not ignored", async () => {
    const s = await scanEnvFile(repo(true));
    expect([s.isGit, s.ignored, s.committed, s.tracked]).toEqual([true, false, null, true]);
  });
  test.skipIf(!tools)("so does one beside a .git that git cannot open", async () => {
    const d = join(root, `broken-${++n}`);
    mkdirSync(join(d, ".git"), { recursive: true });
    writeFileSync(join(d, ".env"), "OPENAI_API_KEY=value\n");
    writeFileSync(join(d, ".gitignore"), ".env\n");
    const s = await scanEnvFile(d);
    expect([s.isGit, s.ignored, s.committed, s.tracked]).toEqual([true, false, null, true]);
  });
});

describe("agent git refusals", () => {
  test("name the subcommand or the option, never its value", () => {
    for (const argv of [["--config-env=http.extraHeader=tok-1", "status"], ["-chttp.extraHeader=tok-1", "status"], ["rebase", "-xecho tok-1"], ["nope tok-1"]]) {
      const p = planGitCall(argv, "C:\\w", "C:\\w");
      expect(p.ok).toBe(false);
      if (p.ok) continue;
      const r = refusedGitCall(argv, p.reason);
      expect(p.reason + r.sub).not.toContain("tok-1");
    }
  });
});
