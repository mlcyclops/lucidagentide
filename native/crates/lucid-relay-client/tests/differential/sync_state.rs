// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `sync_state`: runs the Rust port on every fixture input.
use lucid_relay_client::sync_state::{SYNC_AUTO_WINDOW_MS, TargetProgress, plan_sync};
use serde_json::{Value, json};

/// A number, or one of "NaN", "Infinity", "-Infinity".
fn number(v: &Value) -> f64 {
    v.as_f64()
        .unwrap_or_else(|| v.as_str().expect("tagged").parse().expect("non-finite"))
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let input = &c["input"];
        let targets: Vec<TargetProgress<'_>> = input["targets"]
            .as_array()
            .expect("targets")
            .iter()
            .map(|t| TargetProgress {
                target: t["target"].as_str().expect("target"),
                label: t["label"].as_str().expect("label"),
                total: number(&t["total"]),
                seen: number(&t["seen"]),
            })
            .collect();
        let window = if input["window"].is_null() {
            SYNC_AUTO_WINDOW_MS
        } else {
            number(&input["window"])
        };
        let plan = plan_sync(
            &targets,
            input["focus"].as_str().expect("focus"),
            number(&input["away"]),
            window,
        );
        let unseen: Vec<Value> = plan
            .unseen
            .iter()
            .map(|u| {
                json!({"target": u.target, "label": u.label, "count": u.count, "firstUnseen": u.first_unseen})
            })
            .collect();
        assert_eq!(
            json!({"unseen": unseen, "totalUnseen": plan.total_unseen, "auto": plan.auto, "summary": plan.summary}),
            c["output"],
            "sync_state case {i}"
        );
    }
}
