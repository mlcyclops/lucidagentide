// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built engine with the TypeScript engine behind it and a real omp in the real sandbox of this machine:
//! `real_chat_contained.ts`.
//!
//! Needs a Bun on PATH, the repo's `node_modules` and the network; on Linux a bubblewrap that works; on Windows the helper
//! in `bin`, its loopback exemption and `SCANNER_PYTHON`. Without one of them it says so and passes, except with
//! `LUCID_BOTH_PROGRAMS` set, where it fails.
#![cfg(any(target_os = "linux", windows))]

use std::path::Path;
use std::process::{Command, Stdio};

const CHECKOUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/real_chat_contained.ts");

fn works(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

/// What this machine lacks.
fn missing() -> Option<&'static str> {
    let has = |path: &str| Path::new(CHECKOUT).join(path).exists();
    if !works("bun", &["--version"]) {
        return Some("no Bun on PATH");
    }
    if !has("node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js") {
        return Some("no packages: `bun install` was not run in this checkout");
    }
    if cfg!(windows) {
        if !has("bin/lucid-appcontainer.exe") {
            return Some("no bin/lucid-appcontainer.exe");
        }
        return std::env::var_os("SCANNER_PYTHON")
            .is_none()
            .then_some("SCANNER_PYTHON is not set");
    }
    let sandbox = works("bwrap", &["--ro-bind", "/", "/", "--unshare-user", "true"]);
    (!sandbox).then_some("no bubblewrap that works")
}

#[test]
fn a_real_omp_works_for_the_chat_inside_the_sandbox() {
    if let Some(why) = missing() {
        assert!(
            std::env::var_os("LUCID_BOTH_PROGRAMS").is_none(),
            "{why}, and with LUCID_BOTH_PROGRAMS nothing may be left out"
        );
        println!("not run: {why}");
        return;
    }
    let status = Command::new("bun")
        .args([SCRIPT, env!("CARGO_BIN_EXE_lucid-engine-rs")])
        .current_dir(CHECKOUT)
        .status()
        .expect("bun starts");
    assert!(status.success(), "{SCRIPT} ended with {status}");
}
