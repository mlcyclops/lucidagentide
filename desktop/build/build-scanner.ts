// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/build-scanner.ts: build native/lucid-scanner (Rust, ADR-R008) for this machine and make sure it
// is where harness/security/scanner_client.ts besideProgram() and scanner-sidecar's tests look for it:
// native/lucid-scanner/target/release/lucid-scanner(.exe).
//
// With a plain cargo that is where the build lands and nothing is copied. Where the target folder is elsewhere
// (CARGO_TARGET_DIR, a cargo config, a cargo wrapper) the program is copied there from the path cargo reports.
//
// Usage: `bun run build-scanner` (from desktop/). Needs Rust.

import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { besideProgram } from "../../harness/security/scanner_client.ts";
import { cargoBuild } from "./cargo_build.ts";

const CRATE = resolve(import.meta.dir, "..", "..", "native", "lucid-scanner");

let built: string | undefined;
try { built = cargoBuild(CRATE).get("lucid-scanner"); }
catch (e) {
  console.error(`build-scanner: ${e instanceof Error ? e.message : String(e)}`);
  process.exit(1);
}
if (!built) {
  console.error("build-scanner: cargo built no program named lucid-scanner");
  process.exit(1);
}
const version = Bun.spawnSync([built, "--version"], { stdout: "pipe" });
if (version.exitCode !== 0 || !version.stdout.toString().startsWith("lucid-scanner ")) {
  console.error("build-scanner: the built binary does not run (`--version` failed)");
  process.exit(1);
}
const place = resolve(besideProgram());
if (resolve(built) !== place) {
  mkdirSync(dirname(place), { recursive: true });
  copyFileSync(built, place);
}
console.log(`build-scanner: ${version.stdout.toString().trim().split("\n")[0]} -> ${place}`);
