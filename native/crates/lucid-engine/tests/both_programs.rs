// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The built engine with the TypeScript engine behind it: a real omp in the real sandbox of this machine
//! (`real_chat_contained.ts`), and the chat that changes its owner and goes on (`real_chat_shared.ts --switch`).
//!
//! Needs a Bun on PATH, the repo's `node_modules` and the network; on Linux a bubblewrap that works; on Windows the helper
//! in `bin`, its loopback exemption and `SCANNER_PYTHON`. Without one of them it says so and passes, except with
//! `LUCID_BOTH_PROGRAMS` set, where it fails.
#![cfg(any(target_os = "linux", windows))]

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

const CHECKOUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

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

/// `before`: what the script is started with.
fn run(before: &[&str], script: &str, more: &[&str]) {
    if let Some(why) = missing() {
        assert!(
            std::env::var_os("LUCID_BOTH_PROGRAMS").is_none(),
            "{why}, and with LUCID_BOTH_PROGRAMS nothing may be left out"
        );
        writeln!(std::io::stderr(), "not run: {why}").expect("stderr");
        return;
    }
    let script = format!("{}/tests/{script}", env!("CARGO_MANIFEST_DIR"));
    let start = [before, &["bun"]].concat();
    let status = Command::new(start[0])
        .args(&start[1..])
        .args([&script, env!("CARGO_BIN_EXE_lucid-engine-rs")])
        .args(more)
        .current_dir(CHECKOUT)
        .status()
        .expect("it starts");
    assert!(status.success(), "{script} ended with {status}");
}

#[test]
fn a_real_omp_works_for_the_chat_inside_the_sandbox() {
    run(&[], "real_chat_contained.ts", &[]);
}

/// With stand-ins for omp and the sandbox, and in a network of its own: that is a matter of Linux.
#[cfg(target_os = "linux")]
#[test]
fn the_chat_goes_on_when_its_owner_changes() {
    let alone = [
        "unshare",
        "-rn",
        "sh",
        "-c",
        // `ip link set lo up`, which the runner image does not have.
        "bun tools/engine_tests.ts --lo-up && exec \"$@\"",
        "sh",
    ];
    run(&alone, "real_chat_shared.ts", &["--switch"]);
}
