// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_binaries (see tests/differential.rs).
use lucid_media::whisper_binaries::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["whisper_binaries"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "whisperBinarySpec") {
        let got = whisper_binary_spec(
            c["in"]["platform"].as_str().expect("fixture shape"),
            c["in"]["arch"].as_str().expect("fixture shape"),
        );
        assert_eq!(json!(got), c["out"], "{c}");
    }
    for c in cases(fixture, "keepWhisperMember") {
        assert_eq!(
            json!(keep_whisper_member(
                c["in"].as_str().expect("fixture shape")
            )),
            c["out"],
            "{c}"
        );
    }
}
