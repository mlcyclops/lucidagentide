// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::fmt::Write as _;

use lucid_relay_client::pwa_history::{parse_history, serialize_history};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn expand(v: &Value) -> Value {
    match v {
        Value::Array(a) => a.iter().map(expand).collect(),
        Value::Object(o) => match o.get("rep").and_then(Value::as_str) {
            Some(rep) => {
                let n = usize::try_from(o["n"].as_u64().expect("n")).expect("small");
                Value::from(rep.repeat(n))
            }
            None => Value::Object(o.iter().map(|(k, v)| (k.clone(), expand(v))).collect()),
        },
        other => other.clone(),
    }
}

fn seal(s: Option<String>) -> Value {
    let Some(s) = s else { return Value::Null };
    if s.encode_utf16().count() <= 600 {
        return Value::from(s);
    }
    let mut out = String::from("sha256:");
    for b in Sha256::digest(s.as_bytes()) {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
    }
    Value::from(out)
}

#[test]
fn pwa_history_matches_ts() {
    let cases = super::cases("pwa_history");
    assert!(cases.len() > 60);
    for (n, case) in cases.iter().enumerate() {
        let room = case["roomId"].as_str().expect("roomId");
        let got = if case["fn"] == "serialize" {
            let items: Vec<Value> = case["items"]
                .as_array()
                .expect("items")
                .iter()
                .map(expand)
                .collect();
            let posture = Some(&case["posture"]).filter(|p| !p.is_null());
            seal(serialize_history(
                room,
                &items,
                case["since"].as_f64().expect("since"),
                posture,
                case["now"].as_i64().expect("now"),
            ))
        } else {
            let raw = case["raw"].as_str().expect("raw");
            parse_history(Some(raw), room).map_or(Value::Null, |h| {
                let since = serde_json::Number::from_f64(h.since).expect("finite");
                // `JSON.stringify` writes an integral number without a fraction.
                let since = since.to_string();
                let since = since.strip_suffix(".0").unwrap_or(&since);
                let items = json!(h.items);
                Value::from(format!("{{\"items\":{items},\"since\":{since}}}"))
            })
        };
        assert_eq!(got, case["output"], "case {n}: {}", case["fn"]);
    }
}
