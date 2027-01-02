// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.WT1: where a lane's own worktree goes. A worktree inside the repo would show up as untracked files
// in the checkout the other agents share, and a lane started at the repo root when the user picked a
// subfolder would work in the wrong place; both are placement bugs this pins.

import { describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { closeLaneWorktree, createLaneWorktree, remoteWorktreePlan, worktreePlan } from "./lane_worktree.ts";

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

// ADR-0804 (host_git.ts, PR #850 review): an agent can write the repository's .git/hooks, .git/config and
// attributes, and a lane's worktree is made in that repository. Host git here runs no hook and no filter: a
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

  // PR #868 review item 1: `make install` sets core.hooksPath=.githooks (husky does the same), and VS Code and gh write
  // inert keys. The forced `-c core.hooksPath=<empty folder>` overrides the repository's, so such a repository still
  // gets a lane worktree, closes it, and no hook from .githooks or .git/hooks runs.
  test("a repository with core.hooksPath=.githooks and tool-written keys gets a worktree, closes it, and runs no hook", async () => {
    const s = scratch();
    try {
      const hookBody = `#!/bin/sh\necho ran >> "${fwd(s.marker)}"\n`;
      const writeHooks = (d: string): void => {
        mkdirSync(d, { recursive: true });
        for (const name of ["post-checkout", "pre-commit", "post-commit", "reference-transaction"]) {
          writeFileSync(join(d, name), hookBody);
          chmodSync(join(d, name), 0o755);
        }
      };
      // .githooks is committed (as in this repository), so every worktree carries it; .git/hooks is filled after the
      // commit so the setup itself runs none of them.
      writeHooks(join(s.repo, ".githooks"));
      s.git(s.repo, "add", ".githooks");
      s.git(s.repo, "commit", "-q", "--no-verify", "-m", "hooks");
      writeHooks(join(s.repo, ".git", "hooks"));
      s.git(s.repo, "config", "core.hooksPath", ".githooks");
      s.git(s.repo, "config", "core.fsmonitor", "false");
      s.git(s.repo, "config", "branch.main.vscode-merge-base", "origin/main");
      s.git(s.repo, "config", "remote.origin.url", "https://example.invalid/r.git");
      s.git(s.repo, "config", "remote.origin.gh-resolved", "base");
      const wt = await createLaneWorktree(s.repo, "githooks");
      if (!wt.ok) throw new Error(wt.reason);
      expect(existsSync(join(wt.path, "a.txt"))).toBe(true);
      writeFileSync(join(wt.path, "b.txt"), "agent work\n");
      const closed = await closeLaneWorktree(wt, "lane snapshot");
      if (!closed.ok) throw new Error(closed.reason);
      expect(closed.commit).toMatch(/^[0-9a-f]{40}$/);
      expect(existsSync(wt.path)).toBe(false);
      expect(s.git(s.repo, "show", `${wt.branch}:b.txt`)).toBe("agent work");
      expect(existsSync(s.marker)).toBe(false);
      s.git(s.repo, "worktree", "add", "-q", "-b", "plain", join(s.base, "plain"), "HEAD");
      expect(existsSync(s.marker)).toBe(true); // the .githooks hook is real
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  // A submodule's own config is not host git's to check, and `git add -A` looks inside every populated one whatever
  // --ignore-submodules or the forced config says. So a worktree holding a nested repository, untracked or already a
  // submodule entry, is not snapshotted: the worktree stays and the nested repository's filter never runs.
  test("a worktree holding a nested repository is not snapshotted; it stays, and the nested filter never runs", async () => {
    const s = scratch();
    try {
      const wt = await createLaneWorktree(s.repo, "nested");
      if (!wt.ok) throw new Error(wt.reason);
      const lib = join(wt.path, "vendor", "lib");
      mkdirSync(lib, { recursive: true });
      writeFileSync(join(lib, "a.txt"), "nested\n");
      s.git(lib, "init", "-q", "-b", "main");
      s.git(lib, "add", "-A");
      s.git(lib, "commit", "-q", "--no-verify", "-m", "nested");
      s.git(lib, "config", "filter.x.clean", `sh "${fwd(s.script)}"`);
      writeFileSync(join(lib, ".git", "info", "attributes"), "*.txt filter=x\n");
      writeFileSync(join(wt.path, "b.txt"), "agent work\n");
      const stale = (): void => utimesSync(join(lib, "a.txt"), new Date(2001, 0, 1), new Date(2001, 0, 1)); // git re-reads it
      stale();
      const untracked = await closeLaneWorktree(wt, "lane snapshot");
      expect(!untracked.ok && untracked.reason).toContain("another git repository at vendor/lib/");
      expect(existsSync(join(wt.path, "b.txt"))).toBe(true);
      s.git(wt.path, "add", "vendor/lib"); // now a submodule entry of the lane's branch
      stale();
      const linked = await closeLaneWorktree(wt, "lane snapshot");
      expect(!linked.ok && linked.reason).toContain("another git repository at vendor/lib.");
      expect(existsSync(s.marker)).toBe(false);
      stale();
      s.git(wt.path, "add", "-A");
      expect(existsSync(s.marker)).toBe(true); // the nested filter is real
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  // PR #868 review: a repository with a submodule, cloned with --recurse-submodules (`submodule.active=.`), still gets a
  // lane worktree, and closes it: a worktree add leaves the submodule folder empty, which is no nested repository.
  test("a repository with a submodule and submodule.active gets a worktree and closes it with a snapshot", async () => {
    const s = scratch();
    try {
      const src = join(s.base, "libsrc");
      mkdirSync(src);
      writeFileSync(join(src, "l.md"), "lib\n");
      s.git(src, "init", "-q", "-b", "main");
      s.git(src, "add", "-A");
      s.git(src, "commit", "-q", "--no-verify", "-m", "lib");
      s.git(s.repo, "-c", "protocol.file.allow=always", "submodule", "add", "-q", "../libsrc", "lib");
      s.git(s.repo, "commit", "-q", "--no-verify", "-m", "add lib");
      s.git(s.repo, "config", "submodule.active", ".");
      const wt = await createLaneWorktree(s.repo, "withsub");
      if (!wt.ok) throw new Error(wt.reason);
      writeFileSync(join(wt.path, "b.txt"), "agent work\n");
      const closed = await closeLaneWorktree(wt, "lane snapshot");
      if (!closed.ok) throw new Error(closed.reason);
      expect(existsSync(wt.path)).toBe(false);
      expect(s.git(s.repo, "show", `${wt.branch}:b.txt`)).toBe("agent work");
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  // status.showUntrackedFiles=no (a setting people use on large repositories) hides new files from `git status`,
  // and the removal deletes them. The close asks for them whatever the settings say.
  test("closing keeps an untracked file when status.showUntrackedFiles is no", async () => {
    const s = scratch();
    try {
      s.git(s.repo, "config", "status.showUntrackedFiles", "no");
      const wt = await createLaneWorktree(s.repo, "untracked");
      if (!wt.ok) throw new Error(wt.reason);
      writeFileSync(join(wt.path, "b.txt"), "agent work\n");
      const closed = await closeLaneWorktree(wt, "lane snapshot");
      if (!closed.ok) throw new Error(closed.reason);
      expect(s.git(s.repo, "show", `${wt.branch}:b.txt`)).toBe("agent work");
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);

  // The close removes a folder. It does so only while that folder is still the worktree it was made as, on its branch.
  const replaced: Record<string, (s: ReturnType<typeof scratch>, path: string) => void> = {
    "another repository": (s, path) => {
      rmSync(path, { recursive: true, force: true });
      mkdirSync(path);
      s.git(path, "init", "-q", "-b", "main");
      writeFileSync(join(path, "keep.md"), "kept\n");
      s.git(path, "add", "-A");
      s.git(path, "commit", "-q", "-m", "theirs");
    },
    "a plain folder inside an outer repository": (s, path) => {
      s.git(s.base, "init", "-q", "-b", "outer");
      s.git(s.base, "commit", "-q", "--allow-empty", "-m", "outer");
      rmSync(path, { recursive: true, force: true });
      mkdirSync(path);
      writeFileSync(join(path, "keep.md"), "kept\n");
    },
    "a detached HEAD with a commit": (s, path) => {
      s.git(path, "checkout", "-q", "--detach");
      writeFileSync(join(path, "keep.md"), "kept\n");
      s.git(path, "add", "-A");
      s.git(path, "commit", "-q", "--no-verify", "-m", "detached");
    },
    "another branch": (s, path) => {
      s.git(path, "checkout", "-q", "-b", "elsewhere");
      writeFileSync(join(path, "keep.md"), "kept\n");
    },
  };
  for (const [what, replace] of Object.entries(replaced)) {
    test(`closing leaves a folder that is no longer the lane's worktree: ${what}`, async () => {
      const s = scratch();
      try {
        const wt = await createLaneWorktree(s.repo, "moved");
        if (!wt.ok) throw new Error(wt.reason);
        replace(s, wt.path);
        const closed = await closeLaneWorktree(wt, "lane snapshot");
        expect(closed.ok).toBe(false);
        expect(existsSync(join(wt.path, "keep.md"))).toBe(true);
        if (what === "a plain folder inside an outer repository") expect(s.git(s.base, "log", "--format=%s")).toBe("outer");
      } finally { rmSync(s.base, { recursive: true, force: true }); }
    }, 60_000);
  }

  test("a repository whose config defines a smudge filter, in the shared file or in its own per-worktree file, gets no worktree; the key is named and the filter never runs", async () => {
    const s = scratch();
    try {
      s.git(s.repo, "config", "filter.x.smudge", `sh "${fwd(s.script)}"`);
      const r = await createLaneWorktree(s.repo, "smudged");
      expect(r.ok).toBe(false);
      if (!r.ok) { expect(r.reason).toContain(`"filter.<...>.smudge"`); expect(r.code).toBeUndefined(); }
      expect(existsSync(join(dirname(s.repo), `${basename(s.repo)}.lucid-worktrees`))).toBe(false);
      expect(existsSync(s.marker)).toBe(false);
      s.git(s.repo, "worktree", "add", "-q", "-b", "plain", join(s.base, "plain"), "HEAD");
      expect(existsSync(s.marker)).toBe(true); // the filter is real

      s.git(s.repo, "config", "--unset", "filter.x.smudge");
      s.git(s.repo, "config", "extensions.worktreeConfig", "true");
      s.git(s.repo, "config", "--worktree", "filter.x.smudge", `sh "${fwd(s.script)}"`);
      const wc = await createLaneWorktree(s.repo, "per-worktree");
      expect(!wc.ok && wc.reason).toContain(`"filter.<...>.smudge"`);
    } finally { rmSync(s.base, { recursive: true, force: true }); }
  }, 60_000);
});
