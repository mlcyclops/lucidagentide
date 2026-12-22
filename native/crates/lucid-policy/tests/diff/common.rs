// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Shared helpers for the differential harness. Uses only the public
//! `lucid_policy::json::Value` enum (Null, Bool, Number(f64), String, Array, Object(Vec<(String, Value)>)).
use lucid_policy::json::Value;

/// Object field lookup; absent -> Null.
pub(crate) fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    match v {
        Value::Object(kv) => kv.iter().find(|(k, _)| k == key).map_or(&NULL, |(_, v)| v),
        _ => &NULL,
    }
}
pub(crate) fn s(v: &Value) -> Option<&str> {
    if let Value::String(x) = v {
        Some(x)
    } else {
        None
    }
}
pub(crate) fn b(v: &Value) -> bool {
    matches!(v, Value::Bool(true))
}
pub(crate) fn n(v: &Value) -> Option<f64> {
    if let Value::Number(x) = v {
        Some(*x)
    } else {
        None
    }
}
pub(crate) fn arr(v: &Value) -> &[Value] {
    if let Value::Array(a) = v { a } else { &[] }
}
pub(crate) fn strs(v: &Value) -> Vec<String> {
    arr(v)
        .iter()
        .filter_map(|x| s(x).map(String::from))
        .collect()
}
pub(crate) fn opt_s(v: &Value) -> Option<String> {
    s(v).map(String::from)
}

// Builders for expected-shape comparison.
pub(crate) fn vs(x: &str) -> Value {
    Value::String(x.to_string())
}
pub(crate) fn vopt(x: Option<&str>) -> Value {
    x.map_or(Value::Null, vs)
}
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the JSON Bool constructor; the bool is the payload"
)]
pub(crate) fn vb(x: bool) -> Value {
    Value::Bool(x)
}
pub(crate) fn vn(x: f64) -> Value {
    Value::Number(x)
}
pub(crate) fn vobj(kv: Vec<(&str, Value)>) -> Value {
    Value::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}
pub(crate) fn varr(xs: Vec<Value>) -> Value {
    Value::Array(xs)
}

/// Canonical form: object keys with Null values dropped and keys sorted, so absent == null
/// and key order is irrelevant. Arrays keep order.
pub(crate) fn canon(v: &Value) -> Value {
    match v {
        Value::Object(kv) => {
            let mut out: Vec<(String, Value)> = kv
                .iter()
                .filter(|(_, x)| !matches!(x, Value::Null))
                .map(|(k, x)| (k.clone(), canon(x)))
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canon).collect()),
        o => o.clone(),
    }
}

fn show(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(x) => x.to_string(),
        Value::Number(x) => x.to_string(),
        Value::String(x) => format!("{x:?}"),
        Value::Array(a) => format!("[{}]", a.iter().map(show).collect::<Vec<_>>().join(",")),
        Value::Object(kv) => format!(
            "{{{}}}",
            kv.iter()
                .map(|(k, x)| format!("{k:?}:{}", show(x)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// Panics with module, fn, case index and both sides when they differ.
pub(crate) fn check(
    module: &str,
    func: &str,
    idx: usize,
    input: &Value,
    got: &Value,
    want: &Value,
) {
    let (g, w) = (canon(got), canon(want));
    assert!(
        show(&g) == show(&w),
        "{module}::{func} case {idx}\n input: {}\n  want: {}\n   got: {}",
        show(input),
        show(&w),
        show(&g)
    );
}

/// Fixture integer (ms timestamp, pid) as `i64`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "fixture numbers are integral and below 2^53, so the cast is exact"
)]
pub(crate) fn int(x: f64) -> i64 {
    x as i64
}

/// Port `i64` (ms timestamp) as a JSON number.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "timestamps stay below 2^53, so the cast is exact"
)]
pub(crate) fn num(x: i64) -> f64 {
    x as f64
}
