// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/checkout_registry.test.ts - P-OWN.1: the engine-side registry over the pure owners/sweep
// modules: checkout roots (a `.git` file counts, a worktree is its own root), the dirty set is git's
// truth, owner entries for clean files are pruned, and the gate refuses a sweep by owner name.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, rmdirSync, symlinkSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { CheckoutRegistry, GATE_NAMES_MAX, GATE_PATH_CHARS_MAX, gitDirtyPaths, parsePorcelainZ, type CheckoutSession } from "./checkout_registry.ts";

let root = "";
let other = "";
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "lucid-own-"));
  mkdirSync(join(root, ".git"));
  mkdirSync(join(root, "src"));
  other = mkdtempSync(join(tmpdir(), "lucid-own-wt-"));
  writeFileSync(join(other, ".git"), "gitdir: elsewhere\n"); // a linked worktree: `.git` is a file
});
afterEach(() => { rmSync(root, { recursive: true, force: true }); rmSync(other, { recursive: true, force: true }); });

function registry(sessions: CheckoutSession[], dirty: Record<string, string[]>, clock = { now: 0 }): CheckoutRegistry {
  return new CheckoutRegistry({
    sessions: () => sessions,
    gitStatus: async (r) => dirty[r.toLowerCase().replaceAll("\\", "/")] ?? dirty["*"] ?? [],
    now: () => clock.now,
  });
}

describe("root", () => {
  test("walks up to .git (dir or file); outside a checkout is null; relative paths are null", () => {
    const reg = registry([], {});
    expect(reg.root(join(root, "src", "a.ts"))).toBe(reg.root(root));
    expect(reg.root(root)).not.toBeNull();
    expect(reg.root(join(other, "x"))).toBe(reg.root(other));
    expect(reg.root(other)).not.toBe(reg.root(root)); // two working trees, two roots
    expect(reg.root("relative/path")).toBeNull();
  });
});

describe("peers and gate", () => {
  test("a peer is another session with dirty files it wrote, or running here; my files are omitted", async () => {
    const sessions: CheckoutSession[] = [
      { id: "master", name: "main composer", cwd: root, task: "review", running: false },
      { id: "lane-a", name: "alpha", cwd: join(root, "src"), task: "refactor auth", running: true },
      { id: "lane-z", name: "zeta", cwd: other, task: "elsewhere", running: true },
    ];
    const reg = registry(sessions, { "*": ["src/a.ts", "src/b.ts", "notes.md"] });
    reg.recordWrite({ id: "lane-a", name: "alpha" }, "a.ts", join(root, "src"));
    reg.recordWrite({ id: "master", name: "main composer" }, join(root, "src", "b.ts"), root);
    const v = await reg.peers("master", root);
    expect(v.root).toBe(reg.root(root));
    expect(v.peers.map((p) => p.id)).toEqual(["lane-a"]); // zeta is in another working tree
    expect(v.peers[0]!.files).toEqual(["src/a.ts"]);
    expect(v.unowned).toEqual(["notes.md"]);
    const fromLane = await reg.peers("lane-a", join(root, "src"));
    expect(fromLane.peers.map((p) => p.id)).toEqual(["master"]);
    expect(fromLane.peers[0]!.files).toEqual(["src/b.ts"]);
  });

  test("an owner entry for a file git reports clean is pruned; the dirty set is cached briefly", async () => {
    const dirty: Record<string, string[]> = { "*": ["src/a.ts"] };
    const clock = { now: 0 };
    const reg = registry([{ id: "lane-a", name: "alpha", cwd: root, task: "", running: false }], dirty, clock);
    const a = join(root, "src", "a.ts");
    reg.recordWrite({ id: "lane-a", name: "alpha" }, a, root);
    expect((await reg.peers("master", root)).peers[0]!.files).toEqual(["src/a.ts"]);
    dirty["*"] = []; // committed
    clock.now = 1_000; // inside the status TTL: the earlier answer stands, no second git call
    expect((await reg.peers("master", root)).peers[0]!.files).toEqual(["src/a.ts"]);
    clock.now = 5_000; // past it: git is asked again, the file is clean, the entry is pruned
    expect((await reg.peers("master", root)).peers.length).toBe(0);
    expect(reg.owners.owner(reg.root(root)!, a)).toBeNull();
  });

  test("gate: a sweep over another session's dirty file is refused by name; explicit paths pass", async () => {
    const reg = registry([
      { id: "master", name: "main composer", cwd: root, task: "", running: false },
      { id: "lane-a", name: "alpha", cwd: root, task: "scroll fix", running: true },
    ], { "*": ["src/a.ts", "src/mine.ts"] });
    reg.recordWrite({ id: "lane-a", name: "alpha" }, join(root, "src", "a.ts"), root);
    reg.recordWrite({ id: "master", name: "main composer" }, join(root, "src", "mine.ts"), root);
    const sweep = await reg.gate("master", root, "git add -A && git commit -m x");
    expect(sweep.block).toBe(true);
    expect(sweep.reason).toContain("alpha");
    expect(sweep.reason).toContain("src/a.ts");
    expect(sweep.reason).toContain("src/mine.ts");
    expect((await reg.gate("master", root, "git add src/mine.ts && git commit -m x")).block).toBe(false);
    expect((await reg.gate("lane-a", root, "git add -A")).block).toBe(true); // mine.ts is the master's
    expect((await reg.gate("master", "/not/a/checkout", "git add -A")).block).toBe(false);
  });

  test("gate: `git -C <dir>` is gated on the checkout it reaches into, from a cwd outside it", async () => {
    const reg = registry([
      { id: "lane-a", name: "alpha", cwd: root, task: "", running: true },
    ], { "*": ["src/a.ts"] });
    reg.recordWrite({ id: "lane-a", name: "alpha" }, join(root, "src", "a.ts"), root);
    const outside = tmpdir(); // no .git above it in these tests
    const viaAbs = await reg.gate("lane-b", outside, `git -C "${root}" add -A`);
    expect(viaAbs.block).toBe(true);
    expect(viaAbs.reason).toContain("alpha");
    const viaRel = await reg.gate("lane-b", join(root, ".."), `git -C ${basename(root)} add -A`);
    expect(viaRel.block).toBe(true);
    expect((await reg.gate("lane-b", outside, "git add -A")).block).toBe(false); // no -C: the cwd's (non) checkout
  });

  test("a git status failure is not a clean tree: the ledger survives and the next answer still blocks", async () => {
    let fail = true;
    const clock = { now: 0 };
    const reg = new CheckoutRegistry({
      sessions: () => [{ id: "lane-a", name: "alpha", cwd: root, task: "", running: true }],
      gitStatus: async () => (fail ? null : ["src/a.ts"]),
      now: () => clock.now,
    });
    reg.recordWrite({ id: "lane-a", name: "alpha" }, join(root, "src", "a.ts"), root);
    // Unknown: this one call fails open, and nothing is pruned.
    expect((await reg.gate("lane-b", root, "git add -A")).block).toBe(false);
    expect((await reg.peers("lane-b", root)).peers.map((p) => p.id)).toEqual(["lane-a"]);
    fail = false;
    clock.now = 10_000;
    const g = await reg.gate("lane-b", root, "git add -A");
    expect(g.block).toBe(true);
    expect(g.reason).toContain("alpha");
  });

  test("an update-mode add scoped to my own path passes; one scoped over another's file is refused", async () => {
    const reg = registry([], { "*": ["src/a.ts", "src/mine.ts", "docs/x.md"] });
    reg.recordWrite({ id: "lane-a", name: "alpha" }, join(root, "src", "a.ts"), root);
    reg.recordWrite({ id: "master", name: "main composer" }, join(root, "src", "mine.ts"), root);
    expect((await reg.gate("master", root, "git add -u -- src/mine.ts")).block).toBe(false);
    expect((await reg.gate("master", root, "git add -A docs")).block).toBe(false);
    expect((await reg.gate("master", root, "git add -u src")).block).toBe(true); // src/ holds alpha's a.ts
    expect((await reg.gate("master", join(root, "src"), "git add -u .")).block).toBe(true); // "." is the whole tree
  });

  test("one checkout opened through a junction or symlink is one root, and its owners are shared", async () => {
    const alias = `${root}-alias`;
    try { symlinkSync(root, alias, process.platform === "win32" ? "junction" : "dir"); }
    catch { return; } // the platform refuses links here; nothing to test
    try {
      const reg = registry([], { "*": ["src/a.ts"] });
      expect(reg.root(join(alias, "src"))).toBe(reg.root(root));
      reg.recordWrite({ id: "lane-a", name: "alpha" }, join(root, "src", "a.ts"), root);
      const g = await reg.gate("lane-b", alias, "git add -A");
      expect(g.block).toBe(true);
      expect(g.reason).toContain("alpha");
    } finally { try { unlinkSync(alias); } catch { rmdirSync(alias); } } // removes the link only, never the target
  });
});

describe("parsePorcelainZ", () => {
  test("reads XY + path entries, skips the rename source field, normalizes slashes", () => {
    const out = [" M src/a.ts", "?? new file.md", "R  b.ts", "old\\b.ts", "A  dir\\c.ts"].join("\0") + "\0";
    expect(parsePorcelainZ(out)).toEqual(["src/a.ts", "new file.md", "b.ts", "dir/c.ts"]);
    expect(parsePorcelainZ("")).toEqual([]);
  });
});

// The checkout is a session's, so its agent can write .git/config: a plain `git status` there runs the agent's
// core.fsmonitor command or clean filter on the host. gitDirtyPaths goes through host git, which forces fsmonitor
// off and refuses a config that defines a filter. Each case first proves plain git runs the program.
describe("gitDirtyPaths on an agent-writable checkout", () => {
  test("a core.fsmonitor command never runs, and a clean filter in .git/config makes it answer null without running", async () => {
    const base = mkdtempSync(join(tmpdir(), "lucid-own-git-"));
    try {
      const repo = join(base, "repo");
      mkdirSync(repo);
      const git = (...args: string[]): void => {
        const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd: repo, stdout: "pipe", stderr: "pipe" });
        if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr.toString()}`);
      };
      git("init", "-q", "-b", "main");
      writeFileSync(join(repo, ".gitattributes"), "*.txt filter=x\n");
      writeFileSync(join(repo, "a.txt"), "a\n");
      git("add", "-A");
      git("commit", "-q", "--no-verify", "-m", "init");
      const marker = join(base, "ran").replace(/\\/g, "/");
      const hook = join(base, "fsmonitor.sh");
      writeFileSync(hook, `#!/bin/sh\necho ran >> "${marker}"\nexit 1\n`);
      chmodSync(hook, 0o755);
      git("config", "core.fsmonitor", hook.replace(/\\/g, "/"));
      writeFileSync(join(repo, "b.md"), "new\n");
      expect(await gitDirtyPaths(repo)).toEqual(["b.md"]);
      expect(existsSync(marker)).toBe(false);
      git("status", "--porcelain");
      expect(existsSync(marker)).toBe(true); // the fsmonitor command is real
      rmSync(marker);

      git("config", "--unset", "core.fsmonitor");
      git("config", "filter.x.clean", `sh -c 'echo ran >> "${marker}"; cat'`);
      utimesSync(join(repo, "a.txt"), new Date(2001, 0, 1), new Date(2001, 0, 1)); // git re-reads it
      expect(await gitDirtyPaths(repo)).toBeNull();
      expect(existsSync(marker)).toBe(false);
      git("status", "--porcelain");
      expect(existsSync(marker)).toBe(true); // the filter is real
    } finally { rmSync(base, { recursive: true, force: true }); }
  }, 60_000);
});

describe("what one gate call weighs is bounded", () => {
  test("more paths or git calls than the gate weighs, or longer paths, are refused before any is resolved", async () => {
    const reg = registry([], { "*": [] });
    const refused = async (command: string): Promise<boolean> => (await reg.gate("master", root, command)).block;
    expect(await refused(`git add -A${" a".repeat(GATE_NAMES_MAX - 1)}`)).toBe(false);
    expect(await refused(`git add -A${" a".repeat(GATE_NAMES_MAX)}`)).toBe(true);
    expect(await refused("git add -A;".repeat(GATE_NAMES_MAX))).toBe(false);
    expect(await refused("git add -A;".repeat(GATE_NAMES_MAX + 1))).toBe(true);
    expect(await refused(`git add -A ${"a".repeat(GATE_PATH_CHARS_MAX + 1)}`)).toBe(true);
    expect(await refused(`git -C ${"a/".repeat(GATE_PATH_CHARS_MAX)} add -A`)).toBe(true);
    // Text that names no sweeping call is not counted.
    expect(await refused(`git status # ${"a ".repeat(GATE_PATH_CHARS_MAX)}`)).toBe(false);
  });
});
