// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/build-pty.ts - P-TERM.1 (ADR-0800): build native/lucid-pty (Rust) for this machine and stage it as
// bin/lucid-pty(.exe), which electron-builder ships under `<resources>/repo/bin` beside lucid-holder and
// terminal_host.ts ptyBinary() finds there. Same shape as build-holder.ts.
//
// `cargo build --release --locked`: the crate's Cargo.lock is committed, so a release builds the exact dependency
// versions the tests ran. Fails the build (exit 1) when cargo is missing or the build fails: a dist without the
// sidecar would ship a Terminal panel that can only say it is unavailable.
//
// Usage: `bun run build-pty` (from desktop/). Needs Rust (rustup; on Windows the MSVC toolchain).
// Cross-target (stage-mac-arch.ts builds both mac arches on one runner):
//   bun run build/build-pty.ts --target=x86_64-apple-darwin --outdir=bin-darwin-x64

import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { vendoredSourceArgs } from "./cargo_vendor.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = join(HERE, "..", "..");
const CRATE = join(REPO, "native", "lucid-pty");
const EXE = process.platform === "win32" ? "lucid-pty.exe" : "lucid-pty";

const flag = (name: string): string | null => {
  const hit = process.argv.slice(2).find((a) => a.startsWith(`--${name}=`));
  return hit ? hit.slice(name.length + 3) : null;
};
const TARGET = flag("target");
const OUTDIR = flag("outdir") ?? "bin";
const HOST_TRIPLE = process.platform === "darwin" ? (process.arch === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin") : TARGET;
const RUNNABLE = TARGET === null || TARGET === HOST_TRIPLE;

const cargoName = process.platform === "win32" ? "cargo.exe" : "cargo";
const cargo = Bun.which("cargo") ?? [join(homedir(), ".cargo", "bin", cargoName)].find((p) => existsSync(p));
if (!cargo) {
  console.error("build-pty: cargo was not found. Install Rust (https://rustup.rs), then run `bun run build-pty` again.");
  process.exit(1);
}

// Air-gapped builds (cargo_vendor.ts): when native/lucid-pty/vendor exists, build from it with no network.
const vendored = vendoredSourceArgs(CRATE);
if (vendored.length > 0) console.log("build-pty: building OFFLINE from the vendored sources in native/lucid-pty/vendor (cargo --offline --locked)");
const args = [cargo, "build", "--release", "--locked", ...vendored, ...(TARGET ? ["--target", TARGET] : [])];
const build = Bun.spawnSync(args, { cwd: CRATE, stdout: "inherit", stderr: "inherit" });
if (build.exitCode !== 0) {
  console.error(`build-pty: cargo build failed (exit ${build.exitCode})`);
  process.exit(1);
}
const built = TARGET ? join(CRATE, "target", TARGET, "release", EXE) : join(CRATE, "target", "release", EXE);
if (!existsSync(built)) {
  console.error(`build-pty: ${built} is missing after the build`);
  process.exit(1);
}
let label = `lucid-pty (${TARGET}, cross-built, not run here)`;
if (RUNNABLE) {
  const version = Bun.spawnSync([built, "--version"], { stdout: "pipe" });
  if (version.exitCode !== 0 || !version.stdout.toString().startsWith("lucid-pty ")) {
    console.error("build-pty: the built binary does not run (`--version` failed)");
    process.exit(1);
  }
  label = version.stdout.toString().trim();
}
mkdirSync(join(REPO, OUTDIR), { recursive: true });
copyFileSync(built, join(REPO, OUTDIR, EXE));
console.log(`build-pty: ${label} -> ${OUTDIR}/${EXE}`);
