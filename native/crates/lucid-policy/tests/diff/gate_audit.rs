// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
use super::common::*;
use lucid_policy::gate_audit::gate_deny_reason;
use lucid_policy::json::Value;

pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("gate_audit: module is not an object")
    };
    for (f, cases) in fns {
        for (i, c) in arr(cases).iter().enumerate() {
            let (input, want) = (get(c, "input"), get(c, "output"));
            let got = match f.as_str() {
                "gateDenyReason" => vs(&gate_deny_reason(
                    s(get(input, "optionId")),
                    b(get(input, "timedOut")),
                )),
                other => panic!("gate_audit: unknown fn {other}"),
            };
            check("gate_audit", f, i, input, &got, want);
        }
    }
}
