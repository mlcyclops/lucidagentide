// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const TOOL = join(import.meta.dir, "port_drift.ts");
const root = mkdtempSync(join(tmpdir(), "port-drift-"));

function git(...args: string[]): string {
  return execFileSync("git", ["-C", root, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { encoding: "utf8" }).trim();
}
function put(path: string, text: string): void {
  mkdirSync(dirname(join(root, path)), { recursive: true });
  writeFileSync(join(root, path), text);
}
function commit(subject: string): string {
  git("add", "-A");
  git("commit", "-q", "-m", subject);
  return git("rev-parse", "HEAD");
}
function run(...args: string[]): string {
  const r = spawnSync("bun", [TOOL, ...args], { cwd: root, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`exit ${r.status}: ${r.stderr}`);
  return r.stdout;
}
const blob = (path: string) => git("rev-parse", `HEAD:${path}`);
const body = (name: string) => Array.from({ length: 20 }, (_, i) => `export const ${name}${i} = ${i};`).join("\n") + "\n";
const lines = (out: string, path: string) => out.split("\n").filter((l) => l.includes(path));

let base = "";

beforeAll(() => {
  git("init", "-q", "-b", "master");
  for (const n of ["same", "edited", "moved", "gone", "bare", "claimed", "context"]) put(`desktop/${n}.ts`, body(n));
  put("harness/elsewhere.ts", body("elsewhere"));
  commit("first sources");
  const v = Object.fromEntries(["same", "edited", "moved", "gone"].map((n) => [n, blob(`desktop/${n}.ts`)]));

  put("native/crates/a/PORTING.md", [
    "# a",
    "| Rust | TS source | blob |",
    "|---|---|---|",
    `| src/same.rs | desktop/same.ts | ${v.same} |`,
    `Source: \`desktop/edited.ts\` @ \`${v.edited}\``,
    `| src/moved.rs | \`desktop/moved.ts\` | \`${v.moved}\` |`,
    `## gone (desktop/gone.ts ${v.gone})`,
    `| src/strange.rs | harness/elsewhere.ts | ${"0123456789".repeat(4)} |`,
    "| src/x.rs | desktop/context.ts | not ported: named for context |",
    "",
  ].join("\n"));
  put("native/crates/a/src/same.rs", "//! Port of `desktop/same.ts`.\n");
  put("native/crates/a/src/x.rs", "//! What the engine does (`desktop/context.ts`).\n");
  // No line for these two: one is named by its header, one only by its file name.
  put("native/crates/a/src/other_name.rs", "// header\n//! Port of `desktop/claimed.ts`.\n");
  put("native/crates/a/src/bare.rs", "pub fn f() {}\n");
  put("native/crates/b/PORTING.md", "# b\n");
  base = commit("port");

  put("desktop/edited.ts", body("edited") + "export const more = 1;\n");
  commit("change edited once");
  put("desktop/edited.ts", body("edited") + "export const more = 2;\n");
  commit("change edited twice");
  git("mv", "desktop/moved.ts", "desktop/renderer_moved.ts");
  git("rm", "-q", "desktop/gone.ts");
  commit("move one and drop one");
  put("native/crates/b/src/lib.rs", "pub fn g() {}\n");
  commit("touch crate b only");
});

afterAll(() => rmSync(root, { recursive: true, force: true }));

describe("port_drift", () => {
  test("names every recorded module with its state at the ref", () => {
    const out = run("master");
    expect(lines(out, "desktop/same.ts")[0]).toStartWith("current");
    expect(lines(out, "desktop/edited.ts")[0]).toStartWith("changed");
    expect(lines(out, "desktop/moved.ts")[0]).toStartWith("moved");
    expect(lines(out, "desktop/moved.ts")[0]).toContain("desktop/renderer_moved.ts");
    expect(lines(out, "desktop/gone.ts")[0]).toStartWith("deleted");
    expect(out).toContain("1 current, 2 changed, 1 moved, 1 deleted, 2 unrecorded");
  });

  test("lists the commits since the copied version, newest first, and only those", () => {
    const out = run("master").split("\n");
    const at = out.findIndex((l) => l.startsWith("changed") && l.includes("desktop/edited.ts"));
    expect(out[at + 1]).toEndWith("change edited twice");
    expect(out[at + 2]).toEndWith("change edited once");
    expect(out[at + 3] ?? "").not.toStartWith("    ");
  });

  test("says when the recorded blob was never in the ref's history", () => {
    expect(lines(run("master"), "harness/elsewhere.ts")[0]).toContain("not in master history");
  });

  test("flags a ported module without a line, by header or by file name, but not one marked not ported", () => {
    const out = run("master");
    expect(lines(out, "desktop/claimed.ts")[0]).toStartWith("unrecorded");
    expect(lines(out, "desktop/bare.ts")[0]).toStartWith("unrecorded");
    expect(out).not.toContain("desktop/context.ts");
  });

  test("compares with the ref it is given", () => {
    expect(lines(run(base), "desktop/edited.ts")[0]).toStartWith("current");
  });

  test("--since lists only the crates the range touched, with the totals of all", () => {
    const out = run("master", "--since", "HEAD^1");
    expect(out).not.toContain("desktop/edited.ts");
    expect(out).toContain("2 changed");
  });

  test("fails on a ref that does not exist instead of calling everything current", () => {
    const r = spawnSync("bun", [TOOL, "no-such-ref"], { cwd: root, encoding: "utf8" });
    expect(r.status).not.toBe(0);
  });
});
