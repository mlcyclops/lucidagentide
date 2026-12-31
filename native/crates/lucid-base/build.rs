// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app's version is the release version: `APP_VERSION` of `desktop/version.ts`, which a release bumps.

use std::path::Path;

fn main() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/version.ts");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("the release version, {}: {e}", file.display()));
    let version = text
        .lines()
        .find_map(|l| {
            l.strip_prefix("export const APP_VERSION = \"")?
                .split('"')
                .next()
        })
        .unwrap_or_else(|| panic!("{} has no `export const APP_VERSION`", file.display()));
    println!("cargo:rustc-env=LUCID_APP_VERSION={version}");
}
