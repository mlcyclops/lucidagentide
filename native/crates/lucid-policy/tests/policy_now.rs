// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rules for commands and sites read the organization's policy at every question (`desktop/policy_now.test.ts`,
//! same steps and same answers). Single test in its own binary: it edits the process environment.
#![cfg(unix)]

use std::fs;

use lucid_policy::egress_policy::{egress_decision, egress_posture};
use lucid_policy::exec_policy::exec_store;
use lucid_policy::managed_config::managed_config;
use lucid_policy::network_whitelist::WhitelistContext;

#[test]
fn a_policy_that_changes_while_lucid_runs_counts_at_the_next_question() {
    let dir = std::env::temp_dir().join(format!("lucid-policy-now-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("made");
    let file = dir.join("policy.json");
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("HOME", &dir) };
    // SAFETY: as above.
    unsafe { std::env::set_var("LUCID_MANAGED_CONFIG", &file) };

    fs::write(&file, "{}").expect("written");
    let _ = managed_config(); // what is read once per process is read now
    assert_eq!(exec_store().deny_programs, Vec::<String>::new());
    let text = r#"{"security":{"exec":{"denylist":["curl"]},"egress":{"deniedHosts":["closed.test"],"disableDangerMode":true}}}"#;
    fs::write(&file, text).expect("written");
    assert_eq!(exec_store().deny_programs, ["curl"]);
    assert!(!egress_posture().allow_all);
    let verdict = egress_decision("https://closed.test/x", &WhitelistContext::default());
    assert_eq!(verdict.as_str(), "prompt");
    fs::remove_dir_all(&dir).expect("removed");
}
