// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::svg_check::svg_safety_check;
use serde_json::{Value, json};

pub(crate) fn run(f: &Value) {
    let cases = f.as_array().unwrap();
    assert!(
        cases.iter().any(|c| c["reason"].is_null()),
        "some documents pass"
    );
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let reason = svg_safety_check(text).err().map(|e| e.to_string());
        assert_eq!(json!(reason), case["reason"], "{text:?}");
    }
}
