// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_claude_releases.ts`.
use lucid_models::claude_releases::*;
use serde_json::{Value, json};

fn version(v: ClaudeVersion) -> Value {
    json!({ "line": format!("{:?}", v.line).to_lowercase(), "major": v.major, "minor": v.minor })
}

pub(crate) fn run(fx: &Value) {
    for c in fx["parse_claude_version"].as_array().expect("cases") {
        let id = c["in"].as_str().expect("model id");
        let got = parse_claude_version(id).map_or(Value::Null, version);
        assert_eq!(got, c["out"], "parse_claude_version {id:?}");
    }
    for c in fx["claude_release_for"].as_array().expect("cases") {
        let id = c["in"].as_str().expect("model id");
        let (got, want) = (claude_release_for(id), &c["out"]);
        assert_eq!(got.is_none(), want.is_null(), "claude_release_for {id:?}");
        let Some(r) = got else { continue };
        for (k, v) in version(r.version).as_object().expect("object") {
            assert_eq!(v, &want[k], "{id:?} {k}");
        }
        for (k, v) in [
            ("inPerM", r.in_per_m),
            ("outPerM", r.out_per_m),
            ("ctx", f64::from(r.ctx)),
        ] {
            assert_eq!(Some(v), want[k].as_f64(), "{id:?} {k}");
        }
    }
}
