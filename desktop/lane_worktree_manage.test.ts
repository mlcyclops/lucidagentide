// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WTSETUP.1 (ADR-0787): the Worktrees list in Settings, Repository, against a real git repository in a temp folder.
// Pins: what the list reports (branch, ahead/behind, changed files, lock, a missing folder), that a plain Remove
// leaves a locked worktree with uncommitted changes alone and offers Force remove, that Force remove really ends it,
// that a branch with unmerged commits is never deleted, and that Prune drops a registration whose folder is gone.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { gitExe } from "../harness/runs/sandbox_exec.ts";
import {
  createLaneWorktree, isLaneWorktreePath, laneWorktreesDir, listLaneWorktrees, parseWorktreePorcelain, pruneLaneWorktrees,
  removeLaneWorktreeAt, repoMainRoot,
} from "./lane_worktree.ts";

// A real path (no 8.3 short names on Windows), so git's own paths compare equal to ours.
const base = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-wtmanage-")));
const repo = join(base, "proj");
afterAll(() => rmSync(base, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }));

function git(cwd: string, ...args: string[]): string {
  const r = Bun.spawnSync([gitExe(), "-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
  return r.stdout.toString().trim();
}

mkdirSync(repo, { recursive: true });
git(repo, "init", "-q", "-b", "main");
writeFileSync(join(repo, "README.md"), "# proj\n");
git(repo, "add", "-A");
git(repo, "commit", "-q", "-m", "first");

async function newWorktree(name: string): Promise<{ path: string; branch: string }> {
  const r = await createLaneWorktree(repo, name);
  if (!r.ok) throw new Error(r.reason);
  return { path: r.path, branch: r.branch };
}

const rowOf = async (path: string) => {
  const list = await listLaneWorktrees(repo);
  if (!list.ok) throw new Error(list.reason);
  return list.worktrees.find((w) => w.path.toLowerCase() === path.toLowerCase());
};

const branchExists = (branch: string): boolean => git(repo, "branch", "--list", branch) !== "";

describe("parseWorktreePorcelain and the lane folder rule", () => {
  test("parses branch, lock reason, a bare lock, prunable and a detached head", () => {
    const text = [
      "worktree /w/proj", "HEAD aaa", "branch refs/heads/main", "",
      "worktree /w/proj.lucid-worktrees/a-1", "HEAD bbb", "branch refs/heads/lucid/a-1", "locked held by a test", "",
      "worktree /w/proj.lucid-worktrees/b-2", "HEAD ccc", "detached", "locked", "prunable gitdir file points to non-existent location", "",
    ].join("\n");
    const rows = parseWorktreePorcelain(text);
    expect(rows.map((r) => [r.branch, r.locked, r.prunable])).toEqual([["main", null, false], ["lucid/a-1", "held by a test", false], [null, "", true]]);
  });

  test("only a direct child of <repo>.lucid-worktrees counts, never the main checkout or a look-alike", () => {
    expect(isLaneWorktreePath(repo, join(laneWorktreesDir(repo), "x-1"))).toBe(true);
    expect(isLaneWorktreePath(repo, repo)).toBe(false);
    expect(isLaneWorktreePath(repo, join(laneWorktreesDir(repo), "x-1", "nested"))).toBe(false);
    expect(isLaneWorktreePath(repo, join(dirname(repo), "other.lucid-worktrees", "x-1"))).toBe(false);
  });
});

describe("the worktrees of a real repository", () => {
  test("lists a lane worktree with its branch, ahead/behind, changed files and lock; finds the main checkout from it", async () => {
    const wt = await newWorktree("list me");
    expect(await rowOf(wt.path)).toMatchObject({ branch: wt.branch, ahead: 0, behind: 0, dirty: 0, locked: null, stale: false });
    expect((await repoMainRoot(wt.path))?.toLowerCase()).toBe(repo.toLowerCase());
    writeFileSync(join(wt.path, "new.txt"), "x");
    git(wt.path, "add", "new.txt");
    git(wt.path, "commit", "-q", "-m", "on the lane");
    writeFileSync(join(wt.path, "scratch.txt"), "y");
    writeFileSync(join(repo, "main-only.txt"), "z");
    git(repo, "add", "-A");
    git(repo, "commit", "-q", "-m", "on main");
    expect(await rowOf(wt.path)).toMatchObject({ ahead: 1, behind: 1, dirty: 1 });
  });

  test("Remove refuses a locked worktree with uncommitted changes and offers Force remove; Force remove ends it", async () => {
    const wt = await newWorktree("stuck");
    writeFileSync(join(wt.path, "README.md"), "# edited, not committed\n");
    writeFileSync(join(wt.path, "untracked.txt"), "u");
    git(repo, "worktree", "lock", "--reason", "held by a test", wt.path);
    expect(await rowOf(wt.path)).toMatchObject({ locked: "held by a test", dirty: 2 });

    const plain = await removeLaneWorktreeAt(repo, wt.path, false);
    expect(plain).toMatchObject({ ok: false, canForce: true });
    expect(existsSync(wt.path)).toBe(true);

    const forced = await removeLaneWorktreeAt(repo, wt.path, true);
    expect(forced).toEqual({ ok: true, branch: wt.branch, branchDeleted: true, note: null });
    expect(existsSync(wt.path)).toBe(false);
    expect(await rowOf(wt.path)).toBeUndefined();
    expect(branchExists(wt.branch)).toBe(false); // nothing on it the main branch lacks
  });

  test("a branch with commits the main checkout lacks is kept when its worktree is removed", async () => {
    const wt = await newWorktree("keep work");
    writeFileSync(join(wt.path, "work.txt"), "w");
    git(wt.path, "add", "work.txt");
    git(wt.path, "commit", "-q", "-m", "work");
    const r = await removeLaneWorktreeAt(repo, wt.path, false);
    expect(r.ok).toBe(true);
    if (r.ok) { expect(r.branchDeleted).toBe(false); expect(r.note).toContain("1 commit is not on main"); }
    expect(existsSync(wt.path)).toBe(false);
    expect(branchExists(wt.branch)).toBe(true);
  });

  test("a worktree whose folder vanished shows as stale, and Prune drops it", async () => {
    const wt = await newWorktree("vanish");
    rmSync(wt.path, { recursive: true, force: true });
    expect(await rowOf(wt.path)).toMatchObject({ stale: true, dirty: null });
    const pruned = await pruneLaneWorktrees(repo);
    expect(pruned.ok).toBe(true);
    if (pruned.ok) expect(pruned.pruned.length).toBeGreaterThan(0);
    expect(await rowOf(wt.path)).toBeUndefined();
  });

  test("a path that is not one of the repository's lane worktrees is refused", async () => {
    const r = await removeLaneWorktreeAt(repo, repo, true);
    expect(r).toMatchObject({ ok: false, canForce: false });
    expect(existsSync(join(repo, "README.md"))).toBe(true);
  });
});
