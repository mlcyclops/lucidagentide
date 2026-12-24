// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Seeds state into a parity capture run from OUTSIDE the harness (no harness change):
//  1. waits for this run's engine snapshot (<out>/.work/engine-snapshot, taken after priming),
//     then writes the seeded incidents into its data root and drops govconCui from its settings, so every
//     entry's restore starts with unseen incidents and an unanswered gov/CUI question;
//  2. keeps the live engine's settings without govconCui for the rest of the run, so the first-run
//     "Do you handle Government CUI?" dialog shows again when an entry reloads the page (navigate "/").
// node bell-seed-watch.mjs <out> <port> <tmpdir>      (stop it with SIGTERM once the capture run ends)
import { existsSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";

const [out, port, tmp] = process.argv.slice(2);
const snap = join(out, ".work", "engine-snapshot");
const live = join(tmp, `lucid-qa-fleet-${port}`, "home", ".omp", "lucid-gui.json");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
rmSync(snap, { recursive: true, force: true }); // only this run's snapshot counts

function stripGov(file) {
  let s;
  try { s = JSON.parse(readFileSync(file, "utf8")); } catch { return false; }
  if (!("govconCui" in s)) return false;
  delete s.govconCui;
  const tmpf = `${file}.seedwatch.tmp`;
  try { writeFileSync(tmpf, JSON.stringify(s, null, 2), { mode: 0o600 }); renameSync(tmpf, file); } catch { return false; } // the harness may be restoring the folder
  return true;
}

while (!existsSync(join(snap, "home", ".omp", "lucid-gui.json")) || !existsSync(join(snap, "data"))) await sleep(100);
await sleep(800); // the copy is synchronous in the harness; let it finish
console.log(execFileSync("bun", [join(import.meta.dirname, "bell-seed-incidents.ts"), join(snap, "data")], { encoding: "utf8" }).trim());
// The run's first entry is not restored from the snapshot: seed the restarted live engine too.
while (!existsSync(join(tmp, `lucid-qa-fleet-${port}`, "data"))) await sleep(100);
console.log(execFileSync("bun", [join(import.meta.dirname, "bell-seed-incidents.ts"), join(tmp, `lucid-qa-fleet-${port}`, "data")], { encoding: "utf8" }).trim());
console.log(`snapshot gov stripped: ${stripGov(join(snap, "home", ".omp", "lucid-gui.json"))} at ${new Date().toISOString()}`);
let n = 0;
for (;;) {
  if (existsSync(live) && stripGov(live)) console.log(`live gov stripped #${++n} at ${new Date().toISOString()} `);
  await sleep(150);
}
