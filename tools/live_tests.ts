// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/live_tests.ts: the live tests of the Rust front door (native/crates/lucid-engine/tests/real_*.ts). It builds
// the debug `lucid-engine-rs`, then runs every real_*.ts program against the real desktop/dev.ts, one after another,
// each with a time limit and in a network namespace with only loopback up. One line per program, the output of each
// that fails, and exit code 1 when any does.
//
// Usage: bun tools/live_tests.ts
//
// Linux only, with cargo, python3, git and openssl, and `bun install` done in the root and in desktop/. LUCID_TEST_BUN
// names the bun the programs run with (the version the app ships), else it is this one. Their environment has no
// OMP_*, PI_*, LUCID_* or CLAUDE_CODE_* variable of the caller; only LUCID_HOLDER_BIN is passed on, which adds the held
// lane to real_engine.ts. The lane holder that real_jobs_switch.ts runs its agents under is built here too and named in
// LUCID_TEST_HOLDER: not at its usual place, where the engine would find it and hold the lanes of every program.

import { closeSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { offlinePrefix } from "./engine_tests.ts";

const REPO = join(import.meta.dir, "..");
const TESTS = join(REPO, "native", "crates", "lucid-engine", "tests");
/** What the programs import or preload, and the one that needs the network (tests/both_programs.rs runs it); every other
 *  real_*.ts is a test. */
const NOT_TESTS = ["real_common.ts", "real_model.ts", "real_settings.ts", "real_chat_contained.ts"];
const TIMEOUT_MS = 600_000;

/** Builds the front door and says where it is. */
function build(): string {
  const cargo = Bun.spawnSync(["cargo", "build", "-p", "lucid-engine", "--message-format=json-render-diagnostics"], { cwd: join(REPO, "native"), stdout: "pipe", stderr: "inherit" });
  if (cargo.exitCode !== 0) throw new Error(`cargo build exited ${cargo.exitCode}`);
  for (const line of cargo.stdout.toString().split("\n").filter(Boolean)) {
    const m = JSON.parse(line) as { reason: string; executable?: string | null; target?: { name: string } }; // cargo's messages
    if (m.reason === "compiler-artifact" && m.target?.name === "lucid-engine-rs" && m.executable) return m.executable;
  }
  throw new Error("cargo named no lucid-engine-rs");
}

/** Builds the lane holder and says where it is. */
function buildHolder(): string {
  const holder = join(REPO, "native", "lucid-holder");
  const target = join(holder, "target", "live-tests");
  const cargo = Bun.spawnSync(["cargo", "build", "--release", "--target-dir", target], { cwd: holder, stdout: "inherit", stderr: "inherit" });
  if (cargo.exitCode !== 0) throw new Error(`cargo build of lucid-holder exited ${cargo.exitCode}`);
  return join(target, "release", "lucid-holder");
}

async function main(): Promise<number> {
  const offline = offlinePrefix();
  if ("lacks" in offline) {
    console.error(`live tests: nothing was run. They run without a network, and this host lacks ${offline.lacks}`);
    return 2;
  }
  const bun = process.env.LUCID_TEST_BUN || process.execPath;
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k === "LUCID_HOLDER_BIN" || !/^(OMP_|PI_|LUCID_|CLAUDE_CODE_)/.test(k)));
  const binary = build();
  env.LUCID_TEST_HOLDER = buildHolder();
  const files = [...new Bun.Glob("real_*.ts").scanSync(TESTS)].filter((f) => !NOT_TESTS.includes(f)).sort();
  if (!files.length) throw new Error(`no real_*.ts in ${TESTS}`);
  const work = mkdtempSync(join(tmpdir(), "lucid-live-tests-"));
  let failed = 0;
  for (const file of files) {
    const log = join(work, `${file}.log`);
    const out = openSync(log, "w");
    const started = performance.now();
    // Its own process group, so that a program over its time takes its front door and engine with it.
    const child = Bun.spawn([...offline.prefix, bun, join(TESTS, file), binary], { cwd: REPO, env, stdin: "ignore", stdout: out, stderr: out, detached: true });
    let late = false;
    const timer = setTimeout(() => { late = true; process.kill(-child.pid, "SIGKILL"); }, TIMEOUT_MS);
    const exit = await child.exited;
    clearTimeout(timer);
    closeSync(out);
    const passed = exit === 0 && !late;
    const why = late ? `over ${TIMEOUT_MS / 1000} s` : child.signalCode ?? `exit ${exit}`;
    console.log(`${passed ? "pass" : "FAIL"}  ${file}  ${((performance.now() - started) / 1000).toFixed(1)} s${passed ? "" : `  (${why})`}`);
    if (!passed) {
      failed++;
      console.log(readFileSync(log, "utf8").trimEnd());
    }
  }
  rmSync(work, { recursive: true, force: true });
  console.log(`live tests: ${files.length - failed} of ${files.length} passed`);
  return failed ? 1 : 0;
}

process.exit(await main());
