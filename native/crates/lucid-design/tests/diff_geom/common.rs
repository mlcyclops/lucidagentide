// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Fixture access and the tolerant JSON comparison.

use serde_json::Value;

pub(crate) fn module(fixture: &str) -> Value {
    serde_json::from_str(fixture).expect("fixture parses")
}

/// Where two values differ: numbers agree within 1e-9 (relative above 1).
fn difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    let differ = || Some(format!("{at}: got {a}, want {b}"));
    match (a, b) {
        (Value::Number(_), Value::Number(_)) => {
            let (x, y) = (num(a), num(b));
            ((x - y).abs() > 1e-9 * x.abs().max(1.0))
                .then(differ)
                .flatten()
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (x, y))| difference(x, y, &format!("{at}[{i}]"))),
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            x.iter().find_map(|(k, x)| match y.get(k) {
                Some(y) => difference(x, y, &format!("{at}.{k}")),
                None => differ(),
            })
        }
        (Value::Array(x), Value::Array(y)) => {
            Some(format!("{at}: got {} items, want {}", x.len(), y.len()))
        }
        _ => (a != b).then(differ).flatten(),
    }
}

/// Runs every case of `name`, `f` mapping the input to the Rust output.
pub(crate) fn each(module: &Value, name: &str, f: impl Fn(&Value) -> Value) {
    let cases = module[name].as_array().expect("case list");
    assert!(!cases.is_empty(), "{name}: no cases");
    for (i, case) in cases.iter().enumerate() {
        let difference = difference(&f(&case["input"]), &case["output"], "");
        assert!(
            difference.is_none(),
            "{name} case {i}: {}\n input: {}",
            difference.unwrap_or_default(),
            case["input"]
        );
    }
}

pub(crate) fn num(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}
