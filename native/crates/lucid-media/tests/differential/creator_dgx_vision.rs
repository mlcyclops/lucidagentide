// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_dgx_vision (see tests/differential.rs).
use lucid_design::sniff::SniffFormat;
use lucid_media::creator_dgx_vision::*;
use serde_json::{Value, json};

fn check(f: &Value, name: &str, got: impl Fn(&Value) -> Value) {
    let cases = f["creator_dgx_vision"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"));
    for case in cases {
        let shown: String = case["input"].to_string().chars().take(300).collect();
        assert_eq!(got(&case["input"]), case["output"], "{name} {shown}");
    }
}

fn outcome(result: Result<Value, String>, key: &str) -> Value {
    match result {
        Ok(ok) => json!({"ok": true, key: ok}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

fn op(input: &Value) -> VisionOp {
    VisionOp::parse(input["op"].as_str().expect("an op")).expect("a known op")
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::from_value(v.clone()).expect("bytes")
}

pub(super) fn run(f: &Value) {
    // The 8 x 6 image of the TS cases.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x08\0\0\0\x06\x08\x06".to_vec();
    png.resize(33, 0);
    let image = VisionImage {
        bytes: &png,
        width: 8,
        height: 6,
        format: SniffFormat::Png,
    };
    check(f, "requests", |i| {
        outcome(build_vision_request(op(i), &i["input"], &image), "body")
    });
    check(f, "results", |i| {
        let scale = u32::try_from(i["scale"].as_u64().expect("a scale")).expect("small");
        outcome(parse_vision_result(op(i), &i["raw"], 8, 6, scale), "data")
    });
    check(f, "health", |i| {
        parse_vision_health(i).map_or(Value::Null, |h| {
            json!({"health": h, "caps": vision_health_capabilities(&h), "detail": vision_health_detail(&h)})
        })
    });
    check(f, "jobs", |i| json!(parse_vision_job(i)));
    check(f, "ledgers", |i| {
        json!(vision_remote_row(i.as_str().expect("text"), "j"))
    });
    check(f, "texts", |i| {
        json!(untrusted_text(i.as_str().expect("text"), VISION_LABEL_MAX))
    });
    check(f, "images", |i| {
        match check_vision_image(&bytes(i), VISION_MAX_PIXELS) {
            Ok(v) => {
                json!({"ok": true, "width": v.width, "height": v.height, "format": v.format.as_str()})
            }
            Err(error) => json!({"ok": false, "error": error}),
        }
    });
    check(f, "b64", |i| {
        let max = usize::try_from(i["max"].as_u64().expect("max")).expect("fits");
        outcome(decode_b64(&i["v"], max).map(|b| json!(b)), "bytes")
    });
}
