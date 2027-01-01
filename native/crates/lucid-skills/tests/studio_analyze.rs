// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of Skill Studio's analysis against what `desktop/skill_studio.ts` answered
//! (`fixtures/studio_analyze.json`, written by that module).

use lucid_skills::studio::{ANALYSIS_SYSTEM, WorkDigestInput, build_work_digest, parse_candidates};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/studio_analyze.json")).expect("fixture")
}

#[test]
fn the_instructions_are_the_same() {
    assert_eq!(ANALYSIS_SYSTEM, fixture()["system"]);
}

#[test]
fn the_digest_is_the_same() {
    for case in fixture()["digests"].as_array().expect("cases") {
        let input: WorkDigestInput = serde_json::from_value(case["input"].clone()).expect("input");
        assert_eq!(
            build_work_digest(&input),
            case["out"].as_str().expect("out")
        );
    }
}

#[test]
fn candidates_are_read_the_same() {
    for case in fixture()["parses"].as_array().expect("cases") {
        let found = parse_candidates(case["raw"].as_str().expect("raw"));
        let found = serde_json::to_value(found).expect("candidates");
        assert_eq!(found, case["out"], "{}", case["raw"]);
    }
}
