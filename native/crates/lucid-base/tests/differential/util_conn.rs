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

use lucid_base::util_conn::{CompletionPath, completion_path, needs_chat_yield};
use serde_json::{Value, json};

fn run_case(fn_name: &str, input: &Value) -> Value {
    match fn_name {
        "completionPath" => json!(completion_path(input.as_bool().unwrap()).as_str()),
        "needsChatYield" => {
            let path = match input.as_str().unwrap() {
                "dedicated" => CompletionPath::Dedicated,
                "shared-fallback" => CompletionPath::SharedFallback,
                other => panic!("bad path {other}"),
            };
            json!(needs_chat_yield(path))
        }
        other => panic!("unknown fn {other}"),
    }
}

#[test]
fn diff_util_conn() {
    let fixture = super::common::fixture();
    let cases = fixture["util_conn"].as_array().expect("util_conn cases");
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
