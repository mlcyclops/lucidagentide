// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/acp_client_caps.test.ts` plus characterization tests (expected values taken from running the TS).
//! Skipped: the three source-level suites (`test.each(CLIENTS)` x2 and "both clients really do answer ...") read
//! `desktop/acp_backend.ts` and `desktop/fleet_lanes.ts` source text; they guard those TS files, not this module.
use lucid_models::acp_client_caps::*;
use serde_json::json;

#[test]
fn ts_acp_client_caps_advertises_the_form_elicitation_which_is_what_makes_omp_s() {
    assert!(advertises_elicitation_form(&acp_interactive_client_caps()));
}

#[test]
fn ts_acp_client_caps_keeps_client_side_file_i_o_off_so_no_unscanned_path_opens() {
    let caps = acp_interactive_client_caps();
    assert_eq!(caps["fs"]["readTextFile"], json!(false));
    assert_eq!(caps["fs"]["writeTextFile"], json!(false));
}

#[test]
fn ts_acp_client_caps_the_bug_the_capabilities_fleet_lanes_used_to_send_are() {
    assert!(!advertises_elicitation_form(
        &json!({ "fs": { "readTextFile": false, "writeTextFile": false } })
    ));
}

#[test]
fn ts_acp_client_caps_an_empty_form_object_is_enough_because_the_key_is_the_signal() {
    assert!(advertises_elicitation_form(
        &json!({ "elicitation": { "form": {} } })
    ));
}

#[test]
fn ts_acp_client_caps_a_half_declared_elicitation_does_not_count_as_reachable() {
    assert!(!advertises_elicitation_form(&json!({ "elicitation": {} })));
    assert!(!advertises_elicitation_form(
        &json!({ "elicitation": null })
    ));
    assert!(!advertises_elicitation_form(
        &json!({ "elicitation": "form" })
    ));
}

#[test]
fn ts_acp_client_caps_garbage_refuses_rather_than_throwing_since_this_inspects_a() {
    // TS also passes `undefined`; serde_json has no undefined, Value::Null covers both.
    for bad in [
        json!(null),
        json!(0),
        json!(""),
        json!("caps"),
        json!([]),
        json!(true),
    ] {
        assert!(!advertises_elicitation_form(&bad), "{bad}");
    }
}

#[test]
fn characterization_caps_constant_is_exactly_the_ts_literal() {
    assert_eq!(
        acp_interactive_client_caps(),
        json!({ "fs": { "readTextFile": false, "writeTextFile": false }, "elicitation": { "form": {} } })
    );
}

#[test]
fn characterization_form_key_presence_counts_whatever_its_value() {
    for v in [json!(null), json!(false), json!(0), json!(""), json!([])] {
        assert!(
            advertises_elicitation_form(&json!({ "elicitation": { "form": v } })),
            "form: {v}"
        );
    }
}

#[test]
fn characterization_non_object_elicitation_values_are_refused() {
    for v in [
        json!(1),
        json!(0),
        json!(true),
        json!(false),
        json!(""),
        json!([]),
        json!(["form"]),
        json!([{ "form": {} }]),
    ] {
        assert!(
            !advertises_elicitation_form(&json!({ "elicitation": v })),
            "elicitation: {v}"
        );
    }
}

#[test]
fn characterization_keys_are_exact_and_case_sensitive() {
    assert!(!advertises_elicitation_form(
        &json!({ "Elicitation": { "form": {} } })
    ));
    assert!(!advertises_elicitation_form(
        &json!({ "elicitation": { "Form": {} } })
    ));
    assert!(!advertises_elicitation_form(
        &json!({ "elicitation": { "form ": {} } })
    ));
    assert!(!advertises_elicitation_form(
        &json!({ "nested": { "elicitation": { "form": {} } } })
    ));
    assert!(!advertises_elicitation_form(
        &json!([{ "elicitation": { "form": {} } }])
    ));
    assert!(advertises_elicitation_form(
        &json!({ "elicitation": { "form": {}, "url": {} }, "fs": {} })
    ));
}
