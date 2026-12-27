// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/cargo_build.ts: `cargo build --release --locked` of one crate, and where cargo put its programs.
//
// The path of a built program is cargo's to say, never `<crate>/target/release/<name>`: CARGO_TARGET_DIR, a
// `build.target-dir` in a cargo config, or a cargo wrapper moves the target folder, and a build script that looks
// in the fixed place then reports a program "missing after the build" that was built. cargo names each program in
// the `executable` field of its `compiler-artifact` message (`--message-format=json`).

import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

/** cargo on PATH, or rustup's default place for it; null when Rust is not installed. */
export function findCargo(): string | null {
  const home = join(homedir(), ".cargo", "bin", process.platform === "win32" ? "cargo.exe" : "cargo");
  return Bun.which("cargo") ?? (existsSync(home) ? home : null);
}

/** Builds the crate in `crate` and returns the programs it made: binary target name to the path cargo gave it.
 *  cargo's own progress and errors go to this process's stderr. Throws when cargo is missing or the build fails. */
export function cargoBuild(crate: string, opts: { target?: string | null; env?: Record<string, string | undefined> } = {}): Map<string, string> {
  const cargo = findCargo();
  if (!cargo) throw new Error("cargo was not found. Install Rust (https://rustup.rs), then run this again.");
  // json-render-diagnostics: the messages on stdout, warnings and errors as people read them on stderr.
  const args = [cargo, "build", "--release", "--locked", "--message-format=json-render-diagnostics", ...(opts.target ? ["--target", opts.target] : [])];
  const build = Bun.spawnSync(args, { cwd: crate, env: { ...process.env, ...opts.env }, stdout: "pipe", stderr: "inherit" });
  if (build.exitCode !== 0) throw new Error(`cargo build failed (exit ${build.exitCode})`);
  const programs = new Map<string, string>();
  for (const line of build.stdout.toString().split("\n")) {
    if (!line.startsWith("{")) continue;
    const m = JSON.parse(line) as { reason?: string; executable?: string | null; target?: { name?: string } };
    if (m.reason === "compiler-artifact" && m.executable && m.target?.name) programs.set(m.target.name, m.executable);
  }
  return programs;
}
