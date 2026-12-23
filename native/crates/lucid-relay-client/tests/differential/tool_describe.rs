// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `tool_describe`: runs the Rust port on every fixture input.
use lucid_relay_client::tool_describe::{ToolCall, describe_tool};
use serde_json::{Value, json};

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let input = &c["input"];
        let s = |k: &str| input[k].as_str();
        let d = describe_tool(&ToolCall {
            name: s("name").expect("name"),
            kind: s("kind"),
            title: s("title"),
            intent: s("intent"),
            input: s("input"),
            path: s("path"),
        });
        assert_eq!(
            json!({"doing": d.doing, "verb": d.verb, "informative": d.informative}),
            c["output"],
            "tool_describe case {i}"
        );
    }
}
