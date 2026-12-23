// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_acp.ts`.
use lucid_models::acp::rpc_error;
use serde_json::{Value, json};

pub(crate) fn run(fx: &Value) {
    for c in fx["rpc_error"].as_array().expect("cases") {
        let e = rpc_error(&c["in"]);
        let got = json!({ "message": e.message, "code": e.code, "data": e.data });
        assert_eq!(got, c["out"], "rpc_error {}", c["in"]);
    }
}
