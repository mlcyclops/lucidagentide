// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]

use lucid_base::path_guard::path_within;
use serde_json::json;

#[test]
fn diff_path_guard() {
    let fx = super::common::fixture();
    let cases = fx["path_guard"].as_array().expect("path_guard cases");
    assert!(!cases.is_empty());
    for c in cases {
        assert_eq!(c["fn"], "pathWithin");
        let input = &c["input"];
        let root = input["root"].as_str().unwrap();
        let candidate = input["candidate"].as_str().unwrap();
        // The fixture is generated on POSIX; on Windows node and std paths differ by design.
        if cfg!(unix) {
            assert_eq!(json!(path_within(root, candidate)), c["output"], "{input}");
        }
    }
}
