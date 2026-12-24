// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]

use lucid_base::step_text::StepTextJoiner;
use serde_json::{Value, json};

/// Step encoding from `diff/cases/step_text.ts`: string = text chunk, null = tool call, object = reset.
fn run_script(steps: &[Value]) -> Value {
    let mut j = StepTextJoiner::new();
    let out = steps
        .iter()
        .map(|step| match step {
            Value::String(chunk) => json!(j.text(chunk)),
            Value::Null => {
                j.tool();
                Value::Null
            }
            _ => {
                j.reset();
                Value::Null
            }
        })
        .collect();
    Value::Array(out)
}

#[test]
fn diff_step_text() {
    let fixture = super::common::fixture();
    let cases = fixture["step_text"].as_array().expect("step_text cases");
    assert!(!cases.is_empty());
    for (n, case) in cases.iter().enumerate() {
        assert_eq!(case["fn"], "StepTextJoiner");
        let got = run_script(case["input"].as_array().unwrap());
        assert_eq!(got, case["output"], "case {n}: input {}", case["input"]);
    }
}
