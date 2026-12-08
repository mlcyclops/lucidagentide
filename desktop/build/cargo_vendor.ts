// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/cargo_vendor.ts - air-gapped Rust builds for the sidecars every installer ships (lucid-pty,
// lucid-holder). Committing vendored crates is too heavy (winapi alone is tens of MB), so a connected machine runs
// `bun run vendor-pty` / `bun run vendor-holder` (`cargo vendor --locked` into native/<crate>/vendor), the folder
// is carried across the air gap, and build-pty.ts / build-holder.ts then build from it with no network.
//
// cargo verifies every vendored crate against its .cargo-checksum.json, and `--locked` keeps the build on the
// committed Cargo.lock, so a vendor folder that does not match the lock fails the build instead of drifting.

import { existsSync } from "node:fs";
import { join } from "node:path";

/** The vendor folder `cargo vendor` writes for `crateDir` (made by the package.json `vendor-*` scripts). */
export function vendorDir(crateDir: string): string {
  return join(crateDir, "vendor");
}

/**
 * Extra `cargo build` arguments that resolve every crates.io dependency from `<crateDir>/vendor` with no
 * network, or [] when that folder does not exist (the normal connected build). The directory is absolute so the
 * build does not depend on cargo's working directory; it is written as a TOML basic string.
 */
export function vendoredSourceArgs(crateDir: string, exists: (path: string) => boolean = existsSync): string[] {
  const dir = vendorDir(crateDir);
  if (!exists(dir)) return [];
  return [
    "--offline",
    "--config",
    'source.crates-io.replace-with="vendored-sources"',
    "--config",
    `source.vendored-sources.directory=${JSON.stringify(dir)}`,
  ];
}
