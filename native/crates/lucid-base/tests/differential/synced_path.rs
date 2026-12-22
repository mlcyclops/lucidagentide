// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]
#![cfg(unix)]
// The fixture is generated with node's POSIX path rules, which the port follows on POSIX hosts only.

use std::collections::HashMap;

use lucid_base::synced_path::{SyncedPathEnv, is_synced_path, synced_roots};
use serde_json::{Value, json};

fn env_of(v: &Value) -> HashMap<String, String> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect()
}

fn run(f: &str, input: &Value) -> Value {
    let o = if f == "syncedRoots" { input } else { &input[1] };
    let env = env_of(&o["env"]);
    let opts = SyncedPathEnv {
        env: &env,
        home: o["home"].as_str().unwrap(),
        platform: o["platform"].as_str().unwrap(),
    };
    match f {
        "syncedRoots" => json!(synced_roots(&opts)),
        "isSyncedPath" => json!(is_synced_path(input[0].as_str().unwrap(), &opts)),
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_synced_path() {
    let fx = super::common::fixture();
    let cases = fx["synced_path"].as_array().expect("synced_path cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in cases {
        let f = c["fn"].as_str().unwrap();
        let got = run(f, &c["input"]);
        if got != c["output"] {
            failures.push(format!("{f}({}) = {got}, TS = {}", c["input"], c["output"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
