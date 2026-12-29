// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_fleet_resources.json (from diff/cases_fleet_resources.ts, the original
// desktop/fleet_resources.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::replay;
use lucid_base::system_profile::SystemSnapshot;
use lucid_workspace::fleet_resources::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_fleet_resources.json");

fn pct(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| u32::try_from(n).expect("pct"))
}

#[test]
fn diff_fleet_resources_push_sample_and_lane_admission() {
    replay(FIXTURE, "runs", 30, |i| {
        let mut history = Vec::new();
        for s in i.as_array().expect("samples") {
            push_sample(
                &mut history,
                PressureSample {
                    at: s["at"].as_i64().expect("at"),
                    cpu_pct: pct(&s["cpuPct"]),
                    mem_pct: pct(&s["memPct"]),
                },
            );
        }
        json!({
            "kept": history.len(),
            "first": history.first().map(|s| s.at),
            "admission": lane_admission(&history),
        })
    });
}

#[test]
fn diff_fleet_resources_mem_pct_of() {
    replay(FIXTURE, "mem_pct_of", 8, |i| {
        json!(mem_pct_of(&SystemSnapshot {
            mem_total_mb: i["total"].as_u64().expect("total"),
            mem_free_mb: i["free"].as_u64().expect("free"),
            ..SystemSnapshot::default()
        }))
    });
}
