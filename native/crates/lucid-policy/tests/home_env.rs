// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! TS uses `os.homedir()` (passwd fallback on Unix when HOME is unset). A HOME-then-USERPROFILE-then-empty
//! chain accepts an agent-writable ~/.omp data root when HOME is unset. Single test in its own binary: it
//! edits the process environment.
#![cfg(unix)]
use lucid_policy::incident_store::engine_data_root;
use lucid_policy::network_whitelist::default_whitelist_path;

#[test]
fn unset_home_still_rejects_a_data_root_inside_the_passwd_home() {
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::remove_var("HOME") };
    // SAFETY: as above, single-threaded test binary.
    unsafe { std::env::remove_var("USERPROFILE") };
    // Resolve after the unset: CI runners may set HOME to a folder other than the passwd home.
    let Some(home) = std::env::home_dir() else {
        return; // no passwd entry either: nothing to pin
    };
    let root = format!("{}/.omp/x", home.display());
    assert_eq!(
        engine_data_root(Some(&root), Some(home.to_str().unwrap())),
        None,
        "baseline, explicit home"
    );
    assert_eq!(
        engine_data_root(Some(&root), None::<&str>),
        None,
        "HOME unset must fall back to the passwd home"
    );
    assert!(
        default_whitelist_path().is_some_and(|p| p.starts_with(&home)),
        "whitelist path falls back to the passwd home like os.homedir()"
    );
}
