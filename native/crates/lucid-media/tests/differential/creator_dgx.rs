// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the DGX avatar and CAD clients' checks (see tests/differential.rs).
use lucid_media::creator_dgx_avatar::*;
use lucid_media::creator_dgx_cad::*;
use serde::Serialize;
use serde_json::{Value, json};

fn check(f: &Value, name: &str, got: impl Fn(&Value) -> Value) {
    let cases = f["creator_dgx"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"));
    for case in cases {
        let shown: String = case["input"].to_string().chars().take(300).collect();
        assert_eq!(got(&case["input"]), case["output"], "{name} {shown}");
    }
}

fn value(v: impl Serialize) -> Value {
    serde_json::to_value(v).expect("serializes")
}

fn outcome<T: Serialize>(result: Result<T, String>, key: &str) -> Value {
    match result {
        Ok(ok) => json!({"ok": true, key: ok}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

pub(super) fn run(f: &Value) {
    check(f, "avatarHealth", |i| {
        parse_avatar_health(i).map_or(
            Value::Null,
            |h| json!({"health": h, "caps": avatar_health_capabilities(&h)}),
        )
    });
    check(f, "templates", |i| value(parse_avatar_templates(i)));
    check(f, "jobs", |i| value(parse_avatar_job(i)));
    check(f, "specs", |i| outcome(build_avatar_spec(i), "spec"));
    check(f, "cadHealth", |i| {
        parse_cad_health(i).map_or(
            Value::Null,
            |h| json!({"health": h, "caps": cad_health_capabilities(&h)}),
        )
    });
    check(f, "names", |i| {
        outcome(check_inspect_name(i.as_str().expect("a name")), "name")
    });
    check(f, "requests", |i| {
        outcome(build_cad_model_request(i), "request")
    });
    check(f, "results", |i| value(parse_cad_model_result(i)));
    check(f, "inspects", |i| value(parse_cad_inspect(i.clone())));
}
