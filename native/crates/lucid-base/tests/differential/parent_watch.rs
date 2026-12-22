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

use std::collections::HashMap;

use lucid_base::parent_watch::{parent_alive, parent_watch_config};
use serde_json::{Value, json};

fn run_case(fn_name: &str, input: &Value) -> Value {
    match fn_name {
        "parentWatchConfig" => {
            let env: HashMap<String, String> = input["env"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect();
            let self_pid = input["selfPid"].as_u64().unwrap();
            match parent_watch_config(&env, self_pid) {
                None => Value::Null,
                Some(w) => json!({ "pid": w.pid, "intervalMs": w.interval_ms }),
            }
        }
        "parentAlive" => {
            let pid = input["pid"].as_u64().unwrap();
            let err = &input["err"];
            json!(parent_alive(pid, |_| {
                if err.is_null() {
                    Ok(())
                } else {
                    Err(err["code"].as_str().map(str::to_string))
                }
            }))
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_parent_watch() {
    let fixture = super::common::fixture();
    let cases = fixture["parent_watch"]
        .as_array()
        .expect("parent_watch cases");
    assert!(!cases.is_empty());
    for (n, case) in cases.iter().enumerate() {
        let fn_name = case["fn"].as_str().unwrap();
        let got = run_case(fn_name, &case["input"]);
        assert_eq!(
            got, case["output"],
            "case {n} {fn_name}: input {}",
            case["input"]
        );
    }
}
