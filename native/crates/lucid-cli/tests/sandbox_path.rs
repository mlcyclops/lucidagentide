// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Finding the sandbox program starts nothing of the working folder: with `.` first on PATH and a `bwrap` and a
//! `true` in the working folder, neither runs. One test, alone in its process, because it changes the working
//! folder and PATH.
#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use lucid_cli::sandbox::{Backend, live_resolution};

/// Sets PATH of this process, byte for byte.
fn set_path(path: &OsStr) {
    // SAFETY: this file has one test, alone in its process, and nothing else reads or writes the environment
    // while it runs.
    unsafe { std::env::set_var("PATH", path) };
}

#[test]
fn a_bwrap_or_a_true_in_the_working_folder_is_never_started() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let marker = dir.join("started");
    for name in ["bwrap", "true"] {
        let planted = dir.join(name);
        let script = format!("#!/bin/sh\necho {name} >> '{}'\n", marker.display());
        std::fs::write(&planted, script).expect("write");
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let path = format!(".:{}", std::env::var("PATH").unwrap_or_default());
    std::env::set_current_dir(&dir).expect("working folder");
    set_path(OsStr::new(&path));

    let home = std::env::var("HOME").unwrap_or_default();
    let workspace = dir.to_str().expect("utf-8");
    let resolution = live_resolution(&home, workspace);

    let started = std::fs::read_to_string(&marker).unwrap_or_default();
    assert_eq!(started, "", "a program of the working folder was started");

    // bwrap only in a relative folder of PATH: not started, and no start without it either.
    std::fs::create_dir_all(dir.join("bin")).expect("folder");
    std::fs::copy(dir.join("bwrap"), dir.join("bin/bwrap")).expect("copy");
    set_path(OsStr::new("bin"));
    let relative = live_resolution(&home, workspace);
    let reason = relative.expect_err("a bwrap that is only in a relative folder is a refusal");
    assert!(reason.contains("bin/bwrap"), "{reason}");
    let started = std::fs::read_to_string(&marker).unwrap_or_default();
    assert_eq!(started, "", "a program of the working folder was started");

    match resolution {
        Ok(r) => match r.backend {
            Backend::Bwrap(bin) => {
                assert!(bin.starts_with('/'), "{bin}");
                assert!(!Path::new(&bin).starts_with(&dir), "{bin}");
            }
            other => eprintln!("no bwrap that works on this host: {other:?}"),
        },
        Err(reason) => eprintln!("no bwrap that works on this host: {reason}"),
    }
    std::env::set_current_dir("/").expect("working folder");
    let _ = std::fs::remove_dir_all(&dir);
}
