// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { aptPackages, evaluate, plan, podmanRun, STUBS, unsteady, type Context } from "./preflight.ts";

test("without --tests preflight ends at the Linux clippy, with the choice of the tests before it", () => {
  const names = (tests: boolean) => plan(false, "x", tests).map(({ check, step }) => `${check}: ${step.name ?? step.id}`);
  expect(names(false).slice(-2)).toEqual(["rust: clippy (-D warnings)", "rust: doc (-D warnings) of the affected crates"]);
  expect(names(false)).toContain("rust: choose the tests");
  expect(names(false)).toContain("tree: Bun tests that read the whole source tree");
  expect(names(true).slice(0, names(false).length - 1)).toEqual(names(false).slice(0, -1));
  expect(names(true)).toContain("rust: test");
  expect(names(true)).not.toContain("rust: doc (-D warnings) of the affected crates");
});

test("the tests that passed only when run again are named, from both runners' summaries", () => {
  const summary = [
    "### Unsteady: passed only when run again alone", "", "```text",
    "lucid-ui fleet_commit-ae9b5e2799640a1b: exit status: 101", "  test commit_blocked ... FAILED", "  test commit_hook ... FAILED", "  thread 'commit_hook' panicked at src/a.rs:1:1:",
    "lucid-jobs races-0f.exe: exit code: 1", "```", "### Engine tests", "", "```text", "engine tests: 3 of 3 files", "", "UNSTEADY: passed only when run again alone (1):", "  desktop/a.test.ts: it saves", "```", "",
  ].join("\n");
  expect(unsteady(summary)).toEqual(["lucid-ui fleet_commit commit_blocked", "lucid-ui fleet_commit commit_hook", "lucid-jobs races", "desktop/a.test.ts: it saves"]);
  expect(unsteady("### Engine tests\n\nnothing\n")).toEqual([]);
});

test("every condition and expression of the two Linux jobs can be decided, so a new form shows here and not before a push", () => {
  const ctx: Context = { temp: "/t", outputs: { tests: { scope: "some", smoke: "false", config: "/t/c", queue: "/t/q" } } };
  const ran: string[] = [];
  for (const { check, step } of plan(true, "origin/x", true)) {
    const runs = !step.if || evaluate(step.if, ctx);
    if (runs) ran.push(`${check}: ${step.name ?? step.id}`);
    // "choose the tests" compares with GitHub's event; preflight writes that command itself.
    if (step.id !== "tests") for (const m of [step.run, step["working-directory"], ...Object.values(step.env ?? {})].join("\n").matchAll(/\$\{\{(.*?)\}\}/g)) evaluate(m[1]!.trim(), ctx);
  }
  // The cheap ones first, each once.
  expect(ran.slice(0, 8)).toEqual(["owners: licence headers, engine owners", "tree: Bun tests that read the whole source tree", "ux: UX gate", "fmt: fmt", "deny: install cargo-deny (pinned, sha256 checked)", "deny: cargo-deny check", "cross: clippy for aarch64-apple-darwin", "cross: clippy for x86_64-pc-windows-gnu"]);
  expect(ran.filter((s) => s.endsWith(": fmt"))).toHaveLength(1);
  expect(ran.filter((s) => s.endsWith("licence headers, engine owners"))).toHaveLength(1);
  expect(ran).toContain("rust: clippy (-D warnings)");
  expect(ran).toContain("rust: omp inside the sandbox (Linux, macOS)");
  expect(ran).toContain("engine: bun test");
  expect(ran).not.toContain("rust: process tests where ps is forbidden (macOS)");
  expect(ran).not.toContain("rust: delete the build (Windows)");
  expect(ran).not.toContain("rust: lucid-app --version smoke");
});

test("expressions are the runner's on Linux, and an unknown one is an error rather than a step left out", () => {
  const ctx: Context = { temp: "/t", outputs: {} };
  expect(evaluate("runner.os == 'Linux' && 16 || runner.os == 'Windows' && 8 || 4", ctx)).toBe(16);
  expect(evaluate("steps.tests.outputs.scope != 'none'", ctx)).toBe(true);
  expect(evaluate("always() && runner.os == 'Windows'", ctx)).toBe(false);
  expect(evaluate("!cancelled()", ctx)).toBe(true);
  expect(() => evaluate("github.ref == 'x'", ctx)).toThrow("github.ref");
  expect(() => evaluate("process.exit()", ctx)).toThrow("process.exit");
});

test("the packages the job installs with sudo go into the image", () => {
  expect(aptPackages(plan(false, "x", true).map((p) => p.step))).toEqual(["bubblewrap", "libasound2-dev"]);
});

test("worktree and clone are overlays at their own paths, and only the caches are written to", () => {
  const argv = podmanRun({ tag: "t", worktree: "/w/tree", clone: "/w/clone", cache: "/c", hidden: ["desktop/node_modules"], bun: "/b/bun", uid: 1000, gid: 1000, body: "UX: N/A (x)", args: ["--base=x"] });
  expect(argv).toContain("PR_BODY=UX: N/A (x)");
  const mounts = argv.flatMap((a, i) => (argv[i - 1] === "-v" ? [a] : []));
  expect(mounts.slice(0, 2)).toEqual(["/w/clone:/w/clone:O", "/w/tree:/w/tree:O"]);
  expect(mounts).toContain("/c/native-target:/w/tree/native/target");
  expect(mounts).toContain("/c/desktop-node_modules:/w/tree/desktop/node_modules");
  expect(mounts.filter((m) => m.startsWith("/w/"))).toHaveLength(2);
  expect(argv.slice(-4)).toEqual(["/opt/preflight/bin/bun", "tools/preflight.ts", "--inside", "--base=x"]);
});

test("the stand-in compiler and archiver make the files a build script asks for", () => {
  const dir = mkdtempSync(join(tmpdir(), "preflight-stub-"));
  const run = (name: keyof typeof STUBS, args: string[]) => {
    writeFileSync(join(dir, name), STUBS[name], { mode: 0o755 });
    return Bun.spawnSync([join(dir, name), ...args], { cwd: dir }).exitCode;
  };
  expect([run("cc", ["-O2", "-o", "a.o", "-c", "a.c"]), run("cc", ["--version"]), run("ar", ["cq", "liba.a", "a.o"])]).toEqual([0, 0, 0]);
  expect([existsSync(join(dir, "a.o")), existsSync(join(dir, "liba.a"))]).toEqual([true, true]);
  rmSync(dir, { recursive: true, force: true });
});
