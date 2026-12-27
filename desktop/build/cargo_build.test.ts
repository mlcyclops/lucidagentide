// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { cargoBuild, findCargo } from "./cargo_build.ts";

const dir = mkdtempSync(join(tmpdir(), "cargo-build-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

// A crate with no dependencies: nothing to download, a second of compiling.
function crate(name: string): string {
  const root = join(dir, name);
  mkdirSync(join(root, "src"), { recursive: true });
  writeFileSync(join(root, "Cargo.toml"), `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n`);
  writeFileSync(join(root, "Cargo.lock"), `version = 4\n\n[[package]]\nname = "${name}"\nversion = "0.1.0"\n`);
  writeFileSync(join(root, "src", "main.rs"), `fn main() { println!("${name} here"); }\n`);
  return root;
}

// Without Rust there is nothing to build (a machine that only runs the engine); CI has Rust and must run this.
test.skipIf(!findCargo() && !process.env.CI)("a program built into a target folder elsewhere is found where cargo says it is", () => {
  const root = crate("moved-target");
  const elsewhere = join(dir, "elsewhere");
  const built = cargoBuild(root, { env: { CARGO_TARGET_DIR: elsewhere } }).get("moved-target");
  if (!built) throw new Error("cargoBuild named no program moved-target");
  // Not in the fixed place a build script would have guessed, and it is the program that was built.
  expect(existsSync(join(root, "target"))).toBe(false);
  expect(resolve(built).startsWith(resolve(root))).toBe(false);
  expect(Bun.spawnSync([built], { stdout: "pipe" }).stdout.toString()).toBe("moved-target here\n");
  // A second build compiles nothing and still names the program.
  expect(cargoBuild(root, { env: { CARGO_TARGET_DIR: elsewhere } }).get("moved-target")).toBe(built);
}, 120_000);

test.skipIf(!findCargo() && !process.env.CI)("a build that fails throws, it never returns an old program", () => {
  const root = crate("broken");
  writeFileSync(join(root, "src", "main.rs"), "fn main() { nothing_here(); }\n");
  expect(() => cargoBuild(root, { env: { CARGO_TARGET_DIR: join(dir, "elsewhere-2") } })).toThrow("cargo build failed");
}, 120_000);
