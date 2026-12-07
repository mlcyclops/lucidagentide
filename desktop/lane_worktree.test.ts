// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.WT1: where a lane's own worktree goes. A worktree inside the repo would show up as untracked files
// in the checkout the other agents share, and a lane started at the repo root when the user picked a
// subfolder would work in the wrong place; both are placement bugs this pins.

import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { branchWorktreePlan, createLaneWorktree, removeLaneWorktree, remoteWorktreePlan, worktreePlan } from "./lane_worktree.ts";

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
