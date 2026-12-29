// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/build-holder.ts - P-HOLDER.1 (ADR-0533, ADR-0534): build native/lucid-holder (Rust) for this machine
// and stage it as bin/lucid-holder(.exe), which electron-builder ships under `<resources>/repo/bin` (the same folder
// as lucid-engine) and lane_holder.ts holderBinary() finds there.
//
// `cargo build --release --locked`: the crate's Cargo.lock is committed, so a release builds the exact dependency
// versions the tests ran. Fails the build (exit 1) when cargo is missing or the build fails: a dist without the
// holder would ship lanes that end with the engine again, silently. The built programs are taken from the paths
// cargo reports (cargo_build.ts), so a target folder that is not native/lucid-holder/target is found too.
//
// Usage: `bun run build-holder` (from desktop/). Needs Rust (rustup; on Windows the MSVC toolchain).
//
// Cross-target (#614, ADR-0569; build/stage-mac-arch.ts builds both mac arches on one runner):
//   bun run build/build-holder.ts --target=x86_64-apple-darwin --outdir=bin-darwin-x64
// `--target` is a rustup target triple (`rustup target add` it first); `--outdir` is relative to the repo root
// (default `bin`). A binary built for another arch is not run here; the caller checks its Mach-O arch instead.

import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { cargoBuild } from "./cargo_build.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = join(HERE, "..", "..");
const CRATE = join(REPO, "native", "lucid-holder");
const EXE = process.platform === "win32" ? "lucid-holder.exe" : "lucid-holder";

const flag = (name: string): string | null => {
  const hit = process.argv.slice(2).find((a) => a.startsWith(`--${name}=`));
  return hit ? hit.slice(name.length + 3) : null;
};
const TARGET = flag("target");
const OUTDIR = flag("outdir") ?? "bin";
// The triple this machine runs natively, for the platforms that cross-build (macOS); elsewhere a --target is
// only ever this machine's own, so it is run like the default build.
const HOST_TRIPLE = process.platform === "darwin" ? (process.arch === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin") : TARGET;
const RUNNABLE = TARGET === null || TARGET === HOST_TRIPLE;

let programs: Map<string, string>;
try { programs = cargoBuild(CRATE, { target: TARGET }); }
catch (e) {
  console.error(`build-holder: ${e instanceof Error ? e.message : String(e)}`);
  process.exit(1);
}
const built = programs.get("lucid-holder");
if (!built) {
  console.error("build-holder: cargo built no program named lucid-holder");
  process.exit(1);
}
let label = `lucid-holder (${TARGET}, cross-built, not run here)`;
if (RUNNABLE) {
  const version = Bun.spawnSync([built, "--version"], { stdout: "pipe" });
  if (version.exitCode !== 0 || !version.stdout.toString().startsWith("lucid-holder ")) {
    console.error("build-holder: the built binary does not run (`--version` failed)");
    process.exit(1);
  }
  label = version.stdout.toString().trim();
}
mkdirSync(join(REPO, OUTDIR), { recursive: true });
copyFileSync(built, join(REPO, OUTDIR, EXE));
console.log(`build-holder: ${label} -> ${OUTDIR}/${EXE}`);

// Issue #722: the Antigravity CLI's tool bridge runs `nc HOST PORT`, and Windows has no netcat. The same crate
// builds lucid-nc; stage it alone in bin/netcat/ as nc.exe so desktop/runtime.ts can append just that folder to
// the agent's PATH. macOS and Linux keep their system netcat.
if (process.platform === "win32" && !TARGET) {
  const nc = programs.get("lucid-nc");
  const ncVersion = nc ? Bun.spawnSync([nc, "--version"], { stdout: "pipe" }) : null;
  if (!nc || ncVersion?.exitCode !== 0 || !ncVersion.stdout.toString().startsWith("lucid-nc ")) {
    console.error("build-holder: lucid-nc.exe is missing or does not run (`--version` failed)");
    process.exit(1);
  }
  mkdirSync(join(REPO, OUTDIR, "netcat"), { recursive: true });
  copyFileSync(nc, join(REPO, OUTDIR, "netcat", "nc.exe"));
  console.log(`build-holder: ${ncVersion.stdout.toString().trim()} -> ${OUTDIR}/netcat/nc.exe`);
}
