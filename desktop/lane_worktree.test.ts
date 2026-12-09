// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.WT1: where a lane's own worktree goes. A worktree inside the repo would show up as untracked files
// in the checkout the other agents share, and a lane started at the repo root when the user picked a
// subfolder would work in the wrong place; both are placement bugs this pins.

import { describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  branchWorktreePlan, createLaneWorktree, laneWorktreesDir, removeLaneWorktree, remoteWorktreePlan, worktreeDiffstat, worktreeHead, worktreePlan,
} from "./lane_worktree.ts";

const root = join("C:", "work", "myrepo");

describe("worktreePlan", () => {
  test("the worktree sits beside the repo, never inside it, and the lane starts in the subfolder the user picked", () => {
    const p = worktreePlan(root, join(root, "desktop", "renderer"), "UI polish", "a1b2c3");
    expect(p.path).toBe(join("C:", "work", "myrepo.lucid-worktrees", "ui-polish-a1b2c3"));
    expect(p.path.startsWith(root + (root.includes("\\") ? "\\" : "/"))).toBe(false);
    expect(p.laneCwd).toBe(join(p.path, "desktop", "renderer"));
    expect(worktreePlan(root, root, "x", "1").laneCwd).toBe(worktreePlan(root, root, "x", "1").path);
  });

  test("ADR-0502: a remote lane's review worktree is named after its lane id, on remote/<lane id>", () => {
    const p = remoteWorktreePlan(root, join(root, "app"), "lane-1a2b3c4d");
    expect(p).toEqual({ path: join("C:", "work", "myrepo.lucid-worktrees", "remote-lane-1a2b3c4d"), branch: "remote/lane-1a2b3c4d", laneCwd: join("C:", "work", "myrepo.lucid-worktrees", "remote-lane-1a2b3c4d", "app") });
  });

  test("any lane name becomes a valid branch and folder name", () => {
    expect(worktreePlan(root, root, "Fix: the ../../ login bug!", "ff").branch).toBe("lucid/fix-the-login-bug-ff");
    expect(worktreePlan(root, root, "***", "ff").branch).toBe("lucid/lane-ff");
  });
});

// P-ISSUE.1 (ADR-0784): an issue names its lane's branch. A new one is created from HEAD; an existing one (the
// ticket's earlier work) is checked out instead of refused, and undoing a refused spawn never deletes it.
describe("a caller-named branch", () => {
  test("the folder is the slugged branch plus the tag; the branch is kept as given", () => {
    const p = branchWorktreePlan(root, join(root, "app"), "octo/ENG-123-crash", "beef01");
    expect(p).toEqual({ path: join("C:", "work", "myrepo.lucid-worktrees", "octo-eng-123-crash-beef01"), branch: "octo/ENG-123-crash", laneCwd: join("C:", "work", "myrepo.lucid-worktrees", "octo-eng-123-crash-beef01", "app"), reuse: true });
  });

  test("an unsafe branch is refused before git runs", async () => {
    const r = await createLaneWorktree(tmpdir(), "x", "../escape");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toContain("is not a branch name");
  });

  test("new branch created, existing branch reused, and only a created branch is deleted on undo", async () => {
    const repo = mkdtempSync(join(tmpdir(), "lucid-wt-branch-"));
    const git = (...args: string[]) => Bun.spawnSync(["git", "-C", repo, ...args], { stdout: "pipe", stderr: "pipe" });
    const hasBranch = (b: string) => git("rev-parse", "--verify", "--quiet", `refs/heads/${b}`).exitCode === 0;
    try {
      git("init", "-q", "-b", "main");
      git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init");
      const first = await createLaneWorktree(repo, "#42 Fix", "lucid/gh-42-fix");
      if (!first.ok) throw new Error(first.reason);
      expect(first.createdBranch).toBe(true);
      expect(first.branch).toBe("lucid/gh-42-fix");
      await removeLaneWorktree(first);
      expect(hasBranch("lucid/gh-42-fix")).toBe(false);
      git("branch", "lucid/gh-42-fix");
      const again = await createLaneWorktree(repo, "#42 Fix", "lucid/gh-42-fix");
      if (!again.ok) throw new Error(again.reason);
      expect(again.createdBranch).toBe(false);
      expect(Bun.spawnSync(["git", "-C", again.path, "rev-parse", "--abbrev-ref", "HEAD"]).stdout.toString().trim()).toBe("lucid/gh-42-fix");
      await removeLaneWorktree(again);
      expect(hasBranch("lucid/gh-42-fix")).toBe(true);
    } finally {
      rmSync(repo, { recursive: true, force: true });
      rmSync(`${repo}.lucid-worktrees`, { recursive: true, force: true });
    }
  });
});

// P-PUSH.PAR1 (ADR-pending): a folder that is not a repo is a TYPED refusal, so the composer's Push now can
// tell "no worktree is possible here" (steer the running turn instead) from git failing on a real repo.
describe("createLaneWorktree refusals", () => {
  test("a folder outside any git repository refuses with code no-repo and a reason", async () => {
    const dir = mkdtempSync(join(tmpdir(), "lucid-norepo-"));
    try {
      const r = await createLaneWorktree(dir, "push");
      expect(r.ok).toBe(false);
      if (!r.ok) { expect(r.code).toBe("no-repo"); expect(r.reason).toContain("not inside a git repository"); }
    } finally { rmSync(dir, { recursive: true, force: true }); }
  });
});

// ADR-0785 amendment (PR #850 review): coord_spawn and coord_branches reach these calls from an agent, and the agent
// can write the repository's .git/hooks, .git/config and attributes. Host git here runs no hook and no filter: a
// config that defines one is refused with the key named. Each case first proves the hook or filter is real by
// letting plain git run it.
describe("host git on an agent-writable repository", () => {
  const fwd = (p: string): string => p.replace(/\\/g, "/");
  function scratch(): { base: string; repo: string; marker: string; script: string; git(dir: string, ...args: string[]): string } {
    const base = mkdtempSync(join(tmpdir(), "lucid-wt-guard-"));
    const repo = join(base, "repo");
    mkdirSync(repo);
    const git = (dir: string, ...args: string[]): string => {
      const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd: dir, stdout: "pipe", stderr: "pipe" });
      if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
      return r.stdout.toString().trim();
    };
    git(repo, "init", "-q", "-b", "main");
    writeFileSync(join(repo, ".gitattributes"), "*.txt filter=x\n"); // no driver defined yet: git stores the file as is
    writeFileSync(join(repo, "a.txt"), "one\n");
    git(repo, "add", "-A");
    git(repo, "commit", "-q", "--no-verify", "-m", "init");
    const marker = join(base, "ran");
    const script = join(base, "filter.sh");
    writeFileSync(script, `#!/bin/sh\necho ran >> "${fwd(marker)}"\ncat\n`);
    return { base, repo, marker, script, git };
  }

  test("createLaneWorktree runs no post-checkout hook from .git/hooks", async () => {
    const s = scratch();
    try {
      const hook = join(s.repo, ".git", "hooks", "post-checkout");
      mkdirSync(join(s.repo, ".git", "hooks"), { recursive: true });
      writeFileSync(hook, `#!/bin/sh\necho ran >> "${fwd(s.marker)}"\n`);
      chmodSync(hook, 0o755);
      const wt = await createLaneWorktree(s.repo, "hooked");
      if (!wt.ok) throw new Error(wt.reason);
      expect(existsSync(join(wt.path, "a.txt"))).toBe(true);
      expect(existsSync(s.marker)).toBe(false);
      s.git(s.repo, "-c", `core.hooksPath=${fwd(join(s.repo, ".git", "hooks"))}`, "worktree", "add", "-q", "-b", "plain", join(s.base, "plain"), "HEAD");
      expect(existsSync(s.marker)).toBe(true); // the hook is real
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  test("a repository whose config defines a smudge filter, or turns on per-worktree config, gets no worktree; the key is named and the filter never runs", async () => {
    const s = scratch();
    try {
      s.git(s.repo, "config", "filter.x.smudge", `sh "${fwd(s.script)}"`);
      const r = await createLaneWorktree(s.repo, "smudged");
      expect(r.ok).toBe(false);
      if (!r.ok) { expect(r.reason).toContain(`"filter.x.smudge"`); expect(r.code).toBeUndefined(); }
      expect(existsSync(laneWorktreesDir(s.repo))).toBe(false);
      expect(existsSync(s.marker)).toBe(false);
      s.git(s.repo, "worktree", "add", "-q", "-b", "plain", join(s.base, "plain"), "HEAD");
      expect(existsSync(s.marker)).toBe(true); // the filter is real

      s.git(s.repo, "config", "--unset", "filter.x.smudge");
      s.git(s.repo, "config", "extensions.worktreeConfig", "true"); // config.worktree files would join the config git reads
      const wc = await createLaneWorktree(s.repo, "per-worktree");
      expect(!wc.ok && wc.reason).toContain(`"extensions.worktreeconfig"`);
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  test("worktreeDiffstat runs no clean filter: once the config defines one, the measure is refused with the key named", async () => {
    const s = scratch();
    try {
      const wt = await createLaneWorktree(s.repo, "measured");
      if (!wt.ok) throw new Error(wt.reason);
      const base = await worktreeHead(wt.path);
      if (!base) throw new Error("no base commit");
      writeFileSync(join(wt.path, "a.txt"), "one\nchanged by the worker\n");
      const before = await worktreeDiffstat(wt, base);
      expect(before.ok && before.stat.files).toBe(1);
      s.git(s.repo, "config", "filter.x.clean", `sh "${fwd(s.script)}"`);
      const after = await worktreeDiffstat(wt, base);
      expect(after.ok).toBe(false);
      if (!after.ok) expect(after.reason).toContain(`"filter.x.clean"`);
      expect(existsSync(s.marker)).toBe(false);
      s.git(wt.path, "diff", "--numstat", base);
      expect(existsSync(s.marker)).toBe(true); // the filter is real
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);
});
