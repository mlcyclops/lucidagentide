// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript writer of tests/policy_lock.rs: saves standing answers with the real modules into the HOME it was
// started with. Says "ready", waits for a line, then saves. A refused save is asked again, as a user clicks again: in
// a loop this tight the other writers can hold the lock for a save's whole wait. Says "not saved" when that never ends.

import { classifyCommand, recordExec } from "../../../../desktop/exec_policy.ts";
import { recordEgress } from "../../../../desktop/egress_policy.ts";

const rounds = Number(process.argv[2]);
const name = process.argv[3]!;
const tries = Number(process.argv[4]);
console.log("ready");
for await (const _ of console) break;
for (let i = 0; i < rounds; i++) {
  for (const save of [
    () => recordExec(classifyCommand(`${name}${i} --write`, "posix"), "allow-program"),
    () => recordEgress(`https://${name}${i}.example/`, "ask-site"),
    () => recordEgress(`https://ok-${name}${i}.example/`, "allow-site"),
  ]) {
    for (let t = 1; ; t++) {
      try { save(); break; } catch { if (t === tries) { console.log("not saved"); break; } }
    }
  }
}
process.exit(0);
