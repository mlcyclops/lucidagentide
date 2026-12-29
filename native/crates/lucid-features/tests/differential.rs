// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check: every input recorded by diff/gen.ts from the TS modules must give the same output in Rust.
//! Fixture shape: { <module>: { <fn>: [ { "in": ..., "out": ... } ] } }. Each module has `run(&Value)` in tests/differential/<module>.rs.
use std::sync::LazyLock;

use serde_json::Value;

#[path = "differential/aos.rs"]
mod aos;
#[path = "differential/ask_lucid_actions.rs"]
mod ask_lucid_actions;
#[path = "differential/ask_lucid_features.rs"]
mod ask_lucid_features;
#[path = "differential/ask_lucid_followups.rs"]
mod ask_lucid_followups;
#[path = "differential/attention.rs"]
mod attention;
#[path = "differential/browser_snapshot.rs"]
mod browser_snapshot;
#[path = "differential/eta_backtest.rs"]
mod eta_backtest;
#[path = "differential/lanes.rs"]
mod lanes;
#[path = "differential/turn_progress.rs"]
mod turn_progress;

static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    );
    serde_json::from_str(
        &std::fs::read_to_string(p).expect("run: bun native/crates/lucid-features/diff/gen.ts"),
    )
    .expect("fixture is valid JSON")
});

/// Runs `got` on every recorded case of `module`.`name`; at least one case must exist.
fn check(module: &Value, name: &str, got: impl Fn(&Value) -> Value) {
    let cases = module[name].as_array().expect(name);
    assert!(!cases.is_empty(), "{name} has no cases");
    for (i, case) in cases.iter().enumerate() {
        assert_eq!(
            got(&case["in"]),
            case["out"],
            "{name}[{i}] in {}",
            case["in"]
        );
    }
}

#[test]
fn diff_aos() {
    aos::run(&FIXTURE["aos"]);
}

#[test]
fn diff_ask_lucid_actions() {
    ask_lucid_actions::run(&FIXTURE["ask_lucid_actions"]);
}

#[test]
fn diff_ask_lucid_features() {
    ask_lucid_features::run(&FIXTURE["ask_lucid_features"]);
}

#[test]
fn diff_browser_snapshot() {
    browser_snapshot::run(&FIXTURE["browser_snapshot"]);
}

#[test]
fn diff_ask_lucid_followups() {
    ask_lucid_followups::run(&FIXTURE["ask_lucid_followups"]);
}

#[test]
fn diff_attention() {
    attention::run(&FIXTURE["attention"]);
}

#[test]
fn diff_turn_progress() {
    turn_progress::run(&FIXTURE["turn_progress"]);
}

#[test]
fn diff_eta_backtest() {
    eta_backtest::run(&FIXTURE["eta_backtest"]);
}

#[test]
fn diff_lanes() {
    lanes::run(&FIXTURE["lanes"]);
}
