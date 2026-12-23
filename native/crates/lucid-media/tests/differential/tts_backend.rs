// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for tts_backend (see tests/differential.rs).
use lucid_media::tts_backend::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["tts_backend"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::from_value(v.clone()).expect("bytes")
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "buildWav") {
        let fmt: WavFormat = serde_json::from_value(c["in"]["fmt"].clone()).expect("fmt");
        assert_eq!(
            json!(build_wav(fmt, &bytes(&c["in"]["data"]))),
            c["out"],
            "{c}"
        );
    }
    for c in cases(fixture, "parseWav") {
        let buf = bytes(&c["in"]);
        match parse_wav(&buf) {
            Ok(w) => assert_eq!(json!({ "fmt": w.fmt, "data": w.data }), c["out"], "{c}"),
            // Intended: a `fmt ` chunk cut short is refused; TS reads the missing bytes as 0.
            Err(WavError::TruncatedFmt) => panic!("unexpected truncated fmt: {c}"),
            Err(e) => assert_eq!(json!({ "error": e.to_string() }), c["out"], "{c}"),
        }
    }
    for c in cases(fixture, "concatWav") {
        let segs: Vec<Vec<u8>> = serde_json::from_value(c["in"].clone()).expect("segments");
        let refs: Vec<&[u8]> = segs.iter().map(Vec::as_slice).collect();
        match concat_wav(&refs) {
            Ok(w) => assert_eq!(json!(w), c["out"], "{c}"),
            Err(e) => assert_eq!(json!({ "error": e.to_string() }), c["out"], "{c}"),
        }
    }
}
