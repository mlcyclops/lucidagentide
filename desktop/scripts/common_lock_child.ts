// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// One process under test for the common lock, run with bun or node by desktop/common_lock.test.ts and
// native/crates/lucid-base/tests/common_lock.rs (whose Rust child speaks the same lines).
// Arguments: app|group <dir> <waitMs> <argument or group name>.
// It says @@ready, starts on "go", says the outcome, releases on "release" and ends when stdin closes.

import { createInterface } from "node:readline";
import { join } from "node:path";
import { rmSync } from "node:fs";
import { appLock, groupLock, tryFileLock } from "../common_lock.ts";

const [mode, dir, wait, value] = process.argv.slice(2) as [string, string, string, string];
const say = (s: string) => process.stdout.write(`@@${s}\n`);
let release = () => { /* nothing held */ };

async function take(): Promise<string> {
  if (mode === "group") {
    const lock = await groupLock(dir, value, Number(wait));
    if (lock) release = lock.release;
    return lock ? "primary" : "held";
  }
  const lock = await appLock(dir, [value], (argv) => say(`second ${argv.join(" ")}`), Number(wait));
  if (lock.kind === "primary") release = lock.release;
  return lock.kind;
}

createInterface({ input: process.stdin })
  .on("line", (line) => {
    if (line === "go") take().then(say, (e) => say(`error ${e}`));
    if (line === "release") { release(); say("released"); }
  })
  .on("close", () => process.exit(0));
// Load SQLite before "ready", so that two processes told to go at once really try at once.
const warm = join(dir, `warm-${process.pid}`);
(await tryFileLock(warm))?.release();
rmSync(warm);
say("ready");
