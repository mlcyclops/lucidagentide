// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check: every input recorded by diff/gen.ts from the TS modules must give the same output in Rust.
//! Fixture shape: { <module>: { <fn>: [ { "in": ..., "out": ... } ] } }. Each module has `run(&Value)` in tests/differential/<module>.rs.
use serde_json::Value;

#[path = "differential/acp.rs"]
mod acp;
#[path = "differential/acp_client_caps.rs"]
mod acp_client_caps;
#[path = "differential/claude_releases.rs"]
mod claude_releases;
#[cfg(not(windows))]
#[path = "differential/engine_discovery.rs"]
mod engine_discovery;
#[cfg(not(windows))]
#[path = "differential/engine_launch.rs"]
mod engine_launch;
#[path = "differential/lane_review_model.rs"]
mod lane_review_model;
#[path = "differential/local_providers.rs"]
mod local_providers;
#[path = "differential/local_providers_runtime.rs"]
mod local_providers_runtime;
#[path = "differential/market_config.rs"]
mod market_config;
#[path = "differential/model_pricing.rs"]
mod model_pricing;
#[path = "differential/model_roles.rs"]
mod model_roles;
// The fixture records POSIX paths.
#[cfg(not(windows))]
#[path = "differential/omp_bin.rs"]
mod omp_bin;
#[path = "differential/result_window.rs"]
mod result_window;
#[path = "differential/usage_meter.rs"]
mod usage_meter;

fn fixture() -> Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    );
    serde_json::from_str(
        &std::fs::read_to_string(p).expect("run: bun native/crates/lucid-models/diff/gen.ts"),
    )
    .expect("fixture is valid JSON")
}

#[test]
fn diff_acp_client_caps() {
    acp_client_caps::run(&fixture()["acp_client_caps"]);
}

#[test]
fn diff_claude_releases() {
    claude_releases::run(&fixture()["claude_releases"]);
}

// The fixture records POSIX node:path; Windows results are pinned in tests/engine_launch.rs.
#[cfg(not(windows))]
#[test]
fn diff_engine_launch() {
    engine_launch::run(&fixture()["engine_launch"]);
}

#[test]
fn diff_lane_review_model() {
    lane_review_model::run(&fixture()["lane_review_model"]);
}

#[test]
fn diff_local_providers() {
    local_providers::run(&fixture()["local_providers"]);
}

#[test]
fn diff_market_config() {
    market_config::run(&fixture()["market_config"]);
}

#[test]
fn diff_model_pricing() {
    model_pricing::run(&fixture()["model_pricing"]);
}

#[test]
fn diff_model_roles() {
    model_roles::run(&fixture()["model_roles"]);
}

#[cfg(not(windows))]
#[test]
fn diff_omp_bin() {
    omp_bin::run(&fixture()["omp_bin"]);
}

#[cfg(not(windows))]
#[test]
fn diff_engine_discovery() {
    engine_discovery::run(&fixture()["engine_discovery"]);
}

#[test]
fn diff_local_providers_runtime() {
    local_providers_runtime::run(&fixture()["local_providers_runtime"]);
}

#[test]
fn diff_result_window() {
    result_window::run(&fixture()["result_window"]);
}

#[test]
fn diff_usage_meter() {
    usage_meter::run(&fixture()["usage_meter"]);
}

#[test]
fn diff_acp() {
    acp::run(&fixture()["acp"]);
}
