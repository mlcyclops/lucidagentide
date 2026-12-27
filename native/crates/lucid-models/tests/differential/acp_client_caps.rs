// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_acp_client_caps.ts`.
use lucid_models::acp_client_caps::*;
use serde_json::Value;

pub(crate) fn run(fx: &Value) {
    for (i, c) in fx["acp_interactive_client_caps"]
        .as_array()
        .expect("acp_interactive_client_caps cases")
        .iter()
        .enumerate()
    {
        assert_eq!(
            acp_interactive_client_caps(),
            c["out"],
            "acp_interactive_client_caps case {i}"
        );
    }
    for (i, c) in fx["advertises_elicitation_form"]
        .as_array()
        .expect("advertises_elicitation_form cases")
        .iter()
        .enumerate()
    {
        let got = Value::Bool(advertises_elicitation_form(&c["in"]));
        assert_eq!(
            got, c["out"],
            "advertises_elicitation_form case {i}: in {}",
            c["in"]
        );
    }
}
