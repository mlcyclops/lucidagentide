// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript writer of tests/policy_lock.rs: saves standing answers with the real modules into the HOME it was
// started with. Says "ready", waits for a line, then saves; says "not saved" for each save that was refused.

import { classifyCommand, recordExec } from "../../../../desktop/exec_policy.ts";
import { recordEgress } from "../../../../desktop/egress_policy.ts";

const rounds = Number(process.argv[2]);
const name = process.argv[3]!;
console.log("ready");
for await (const _ of console) break;
for (let i = 0; i < rounds; i++) {
  for (const save of [
    () => recordExec(classifyCommand(`${name}${i} --write`, "posix"), "allow-program"),
    () => recordEgress(`https://${name}${i}.example/`, "ask-site"),
    () => recordEgress(`https://ok-${name}${i}.example/`, "allow-site"),
  ]) {
    try { save(); } catch { console.log("not saved"); }
  }
}
process.exit(0);
