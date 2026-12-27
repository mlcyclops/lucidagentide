// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::color::{is_hex_color, named_color, parse_color, to_hex};
use serde_json::{Value, json};

pub(crate) fn run(f: &Value) {
    for case in f["parse"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        assert_eq!(json!(parse_color(input)), case["output"], "{input:?}");
        assert_eq!(json!(is_hex_color(input)), case["strict"], "{input:?}");
    }
    for case in f["named"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        assert_eq!(json!(named_color(input)), case["output"], "{input:?}");
    }
    for case in f["hex"].as_array().unwrap() {
        let input: Vec<f64> = serde_json::from_value(case["input"].clone()).unwrap();
        assert_eq!(json!(to_hex(&input)), case["output"], "{input:?}");
    }
}
