// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use lucid_base::process_view::{ProcessKind, ProcessRegistry, ProcessView};
use serde_json::{Value, json};

fn dec_kind(s: &str) -> ProcessKind {
    match s {
        "master-turn" => ProcessKind::MasterTurn,
        "lane" => ProcessKind::Lane,
        "import" => ProcessKind::Import,
        "browser" => ProcessKind::Browser,
        other => panic!("bad kind {other}"),
    }
}

fn dec_view(v: &Value) -> ProcessView {
    let s = |k: &str| v[k].as_str().unwrap().to_string();
    ProcessView {
        id: s("id"),
        kind: dec_kind(v["kind"].as_str().unwrap()),
        label: s("label"),
        status: s("status"),
        started_at: v["startedAt"].as_f64(),
        last_activity_at: v["lastActivityAt"].as_f64(),
        detail: s("detail"),
    }
}

fn enc_view(v: &ProcessView) -> Value {
    json!({
        "id": v.id,
        "kind": v.kind.as_str(),
        "label": v.label,
        "status": v.status,
        "startedAt": v.started_at,
        "lastActivityAt": v.last_activity_at,
        "detail": v.detail,
    })
}

/// Numbers compare by value (JSON 0 and 0.0 are the same number).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        _ => a == b,
    }
}

fn run_scenario(input: &Value) -> Value {
    let mut r = ProcessRegistry::new();
    match input["source"].as_str().unwrap() {
        "none" => {}
        "throws" => r.set_browser_process_source(|| Err("boom".into())),
        _ => {
            let items: Vec<ProcessView> = input["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(dec_view)
                .collect();
            r.set_browser_process_source(move || Ok(items.clone()));
        }
    }
    Value::Array(r.browser_processes().iter().map(enc_view).collect())
}

#[test]
fn diff_process_view() {
    let fixture = super::common::fixture();
    let cases = fixture["process_view"]
        .as_array()
        .expect("process_view cases");
    assert!(!cases.is_empty());
    for (n, case) in cases.iter().enumerate() {
        assert_eq!(case["fn"], "browserProcesses");
        let got = run_scenario(&case["input"]);
        assert!(
            same(&got, &case["output"]),
            "case {n}: input {} expected {} got {got}",
            case["input"],
            case["output"]
        );
    }
}
