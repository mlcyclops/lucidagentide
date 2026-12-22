// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for voice_flags (see tests/differential.rs).
use lucid_media::voice_flags::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["voice_flags"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "effectiveReadAloud") {
        let p: ReadAloudPatch = serde_json::from_value(c["in"].clone()).expect("patch");
        assert_eq!(json!(effective_read_aloud(&p)), c["out"], "{c}");
    }
    for c in cases(fixture, "applyReadAloudPatch") {
        let cur: ReadAloudFlags = serde_json::from_value(c["in"]["cur"].clone()).expect("cur");
        let p: ReadAloudPatch = serde_json::from_value(c["in"]["patch"].clone()).expect("patch");
        assert_eq!(json!(apply_read_aloud_patch(cur, &p)), c["out"], "{c}");
    }
    for c in cases(fixture, "touchesReadAloud") {
        assert_eq!(
            json!(touches_read_aloud(c["in"].as_object().expect("object"))),
            c["out"],
            "{c}"
        );
    }
}
