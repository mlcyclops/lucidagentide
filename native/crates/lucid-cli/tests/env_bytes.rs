// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A variable whose value is not text is not taken for one that is not set: it names something that is not there,
//! and what reads it refuses. The test starts itself again with such values, byte for byte.
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use lucid_cli::preflight::resolve_scanner_env;
use lucid_cli::repo::{process_env, resolve_omp};
use lucid_cli::scanner_probe::probe_scanner;

const NAME: &str = "a_value_that_is_not_text_is_not_taken_for_unset";
/// Set in the second run: the folder the first one prepared.
const SCRATCH: &str = "LUCID_ENV_BYTES_SCRATCH";

fn program(file: &Path) {
    std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    std::fs::write(file, "#!/bin/sh\n").expect("write");
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

/// The byte strings of `env_bytes.json` under the variable that carries each, with the text Bun shows for it.
fn renderings() -> Vec<(String, Vec<u8>, String)> {
    let table: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/lucid-cli/env_bytes.json"))
            .expect("the table");
    let rows = table.as_array().expect("a list");
    assert!(!rows.is_empty(), "no rows");
    let byte = |pair: &[u8]| {
        u8::from_str_radix(std::str::from_utf8(pair).expect("ascii"), 16).expect("hex")
    };
    rows.iter()
        .enumerate()
        .map(|(at, row)| {
            let hex = row["bytes"].as_str().expect("bytes");
            let bytes = hex.as_bytes().chunks(2).map(byte).collect();
            let text = row["text"].as_str().expect("text").to_owned();
            (format!("LUCID_ROW_{at}"), bytes, text)
        })
        .collect()
}

/// The second run: each of these would pass if the variable were left out.
fn second_run(scratch: &str) {
    let env = process_env();
    let at = |rel: &str| format!("{scratch}/{rel}");
    assert_eq!(env["LUCID_OMP_ONLY"], "/only\u{FFFD}", "as Bun shows it");
    assert_eq!(
        resolve_omp(&env, &at("repo"), &at("home")),
        None,
        "another omp"
    );

    assert_eq!(env["XDG_CONFIG_HOME"], "/cfg\u{FFFD}", "as Bun shows it");
    let mut scanner = env.clone();
    scanner.remove("SCANNER_PYTHON");
    resolve_scanner_env(&mut scanner, &at("repo"), &at("home")).expect("no Python is named");
    assert_eq!(
        scanner.get("SCANNER_PYTHON"),
        None,
        "the home folder's Python"
    );

    assert_eq!(env["SCANNER_PYTHON"], "/python\u{FFFD}", "as Bun shows it");
    let reason = probe_scanner(&env, &at("repo"), Duration::from_secs(5)).expect_err("no scanner");
    assert_eq!(reason, "scanner stdin not writable", "the named Python");

    assert_eq!(env["PATH"], "/nope\u{FFFD}:/usr/bin", "PATH is kept");
    assert_eq!(env["LUCID_TWICE\u{FFFD}"], "exact", "the exactly named one");
    assert!(
        !env.contains_key("LUCID_ODD\u{FFFD}"),
        "a name that is not text"
    );

    for (name, _, text) in renderings() {
        assert_eq!(env[&name], text, "{name} as Bun shows it");
    }
}

#[test]
fn a_value_that_is_not_text_is_not_taken_for_unset() {
    if let Ok(scratch) = std::env::var(SCRATCH) {
        second_run(&scratch);
        return;
    }
    let scratch =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("env-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    // What would be used if the variables were not set: an omp of the user's, and a Python in the app's folder.
    program(&scratch.join("home/.bun/bin/omp"));
    program(&scratch.join("home/.config/LucidAgentIDE/runtimes/scanner-venv/bin/python"));
    program(&scratch.join("repo/scanner-sidecar/server.py"));

    let raw = OsStr::from_bytes;
    let rows = renderings();
    let out = Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", NAME, "--nocapture"])
        .envs(rows.iter().map(|(name, bytes, _)| (name, raw(bytes))))
        .env(SCRATCH, &scratch)
        .env("LUCID_OMP_ONLY", raw(b"/only\xff"))
        .env("XDG_CONFIG_HOME", raw(b"/cfg\xff"))
        .env("SCANNER_PYTHON", raw(b"/python\xff"))
        .env("PATH", raw(b"/nope\xff:/usr/bin"))
        .env("LUCID_TWICE\u{FFFD}", "exact")
        .env(raw(b"LUCID_TWICE\xff"), "changed")
        .env(raw(b"LUCID_ODD\xff"), "x")
        .output()
        .expect("the second run");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    let _ = std::fs::remove_dir_all(&scratch);
}
