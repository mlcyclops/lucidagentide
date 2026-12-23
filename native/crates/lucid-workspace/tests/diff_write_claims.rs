// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_write_claims.json (from diff/cases_write_claims.ts, the original
// desktop/write_claims.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::time::Duration;

use common::replay;
use lucid_workspace::path_rules::PathRules;
use lucid_workspace::write_claims::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_write_claims.json");

fn text(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn claimant(v: &Value) -> Claimant {
    Claimant {
        id: text(&v["id"]).to_owned(),
        name: text(&v["name"]).to_owned(),
    }
}

#[test]
fn diff_write_claims_normalize_checkout_path() {
    replay(FIXTURE, "normalize", 300, |i| {
        let rules = match text(&i["platform"]) {
            "win32" => PathRules::Windows,
            _ => PathRules::Posix,
        };
        json!(normalize_checkout_path(text(&i["p"]), rules))
    });
}

#[test]
fn diff_write_claims_acquire_and_end_turn_scripts() {
    replay(FIXTURE, "scripts", 60, |ops| {
        let claims = WriteClaims::with_rules(PathRules::Posix);
        ops.as_array()
            .expect("ops")
            .iter()
            .map(|op| {
                if let Some(id) = op["end"].as_str() {
                    claims.end_turn(id);
                    return Value::Null;
                }
                let paths: Vec<&str> = op["paths"]
                    .as_array()
                    .expect("paths")
                    .iter()
                    .map(text)
                    .collect();
                let verdict = claims.acquire(
                    &claimant(&op["me"]),
                    &paths,
                    text(&op["cwd"]),
                    Duration::ZERO,
                    |_| {},
                );
                serde_json::to_value(verdict).expect("verdict")
            })
            .collect()
    });
}

#[test]
fn diff_write_claims_write_refusal() {
    replay(FIXTURE, "refusals", 24, |i| {
        let why = match text(&i["why"]) {
            "busy" => HeldWhy::Busy,
            "deadlock" => HeldWhy::Deadlock,
            _ => HeldWhy::Ended,
        };
        let held = Held {
            on: Some(claimant(&i["on"])),
            file: text(&i["file"]).to_owned(),
            why,
        };
        let waited = Duration::from_millis(i["waited"].as_u64().expect("waited"));
        json!(write_refusal(&held, waited))
    });
}
