// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// One process under test for the common lock, run with bun or node by desktop/common_lock.test.ts and
// native/crates/lucid-base/tests/common_lock.rs (whose Rust child speaks the same lines).
// Arguments: app|group|tries <dir> <waitMs> <argument or group name>.
// "tries" takes the group lock again and again for waitMs and says whether it ever got it, and every error.
// It says @@ready, starts on "go", says the outcome, releases on "release" and ends when stdin closes. "take" (the start
// value), "slow" (take after 20 ms), "refuse" and "throw" set what it does with the arguments of later launches.

import { createInterface } from "node:readline";
import { join } from "node:path";
import { rmSync } from "node:fs";
import { appLock, groupLock, tryFileLock } from "../common_lock.ts";

const [mode, dir, wait, value] = process.argv.slice(2) as [string, string, string, string];
const say = (s: string) => process.stdout.write(`@@${s}\n`);
let release = () => { /* nothing held */ };
let then = "take";

// "throw" fails on purpose: the report of that one error is left out, because a log reader takes it for a failed test.
const onPurpose = new Error("this helper fails on purpose");
const report = console.error;
console.error = (...what: unknown[]) => { if (!what.includes(onPurpose)) report(...what); };

function onSecond(argv: string[]): boolean {
  if (then === "throw") throw onPurpose;
  if (then === "slow") Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20);
  say(`${then === "refuse" ? "refused" : "second"} ${argv.join(" ")}`);
  return then !== "refuse";
}

async function take(): Promise<string> {
  if (mode === "tries") {
    let won = 0;
    const errors: string[] = [];
    for (const end = performance.now() + Number(wait); performance.now() < end;) {
      try { const lock = await groupLock(dir, value, 0); if (lock) { won++; lock.release(); } } catch (e) { errors.push(String(e)); }
    }
    return `${won > 0} ${JSON.stringify(errors)}`;
  }
  if (mode === "group") {
    const lock = await groupLock(dir, value, Number(wait));
    if (lock) release = lock.release;
    return lock ? "primary" : "held";
  }
  const lock = await appLock(dir, [value], onSecond, Number(wait));
  if (lock.kind === "primary") release = lock.release;
  return lock.kind === "primary" && lock.unreachable ? "primary unreachable" : lock.kind;
}

createInterface({ input: process.stdin })
  .on("line", (line) => {
    if (line === "go") take().then(say, (e) => say(`error ${e}`));
    if (line === "release") { release(); say("released"); }
    if (["take", "slow", "refuse", "throw"].includes(line)) { then = line; say(line); }
  })
  .on("close", () => process.exit(0));
// Load SQLite before "ready", so that two processes told to go at once really try at once.
const warm = join(dir, `warm-${process.pid}`);
(await tryFileLock(warm))?.release();
rmSync(warm);
say("ready");
