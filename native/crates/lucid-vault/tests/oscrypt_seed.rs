// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/oscrypt_seed.test.ts`.

use lucid_vault::oscrypt_seed::*;
use serde_json::{Map, Value, json};

const KEY_A: &str = "RFBBUEkA_canonical_key";
const KEY_B: &str = "RFBBUEkA_divergent_key";

fn state(key: Option<&str>, extra: Option<(&str, Value)>) -> String {
    let mut m = Map::new();
    if let Some((k, v)) = extra {
        m.insert(k.to_string(), v);
    }
    if let Some(k) = key {
        m.insert(
            "os_crypt".into(),
            json!({"encrypted_key": k, "audit_enabled": true}),
        );
    }
    Value::Object(m).to_string()
}

#[test]
fn ts_oscrypt_seed_extract_os_crypt_key_reads_the_key_null_for_empty_unparseable_keyless_or_non_string_keys()
 {
    assert_eq!(
        extract_os_crypt_key(&state(Some(KEY_A), None)),
        Some(KEY_A.to_string())
    );
    assert_eq!(extract_os_crypt_key(""), None);
    assert_eq!(extract_os_crypt_key("not json {"), None);
    assert_eq!(extract_os_crypt_key(&state(None, None)), None);
    assert_eq!(
        extract_os_crypt_key(&json!({"os_crypt": {"encrypted_key": 42}}).to_string()),
        None
    );
    assert_eq!(extract_os_crypt_key(&json!([1, 2]).to_string()), None);
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_fresh_instance_no_local_state_adopts_the_canonical_key_as_a_minimal_valid_file()
 {
    let r = seed_instance_from_canonical(&state(Some(KEY_A), None), "");
    assert!(r.changed);
    assert_eq!(
        extract_os_crypt_key(&r.content.unwrap()),
        Some(KEY_A.to_string())
    );
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_a_divergent_pre_fix_instance_key_is_replaced_convergence_is_the_point()
 {
    let r = seed_instance_from_canonical(&state(Some(KEY_A), None), &state(Some(KEY_B), None));
    assert!(r.changed);
    assert_eq!(
        extract_os_crypt_key(&r.content.unwrap()),
        Some(KEY_A.to_string())
    );
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_preserves_unrelated_local_state_fields_and_os_crypt_siblings_on_merge()
 {
    let inst = state(Some(KEY_B), Some(("browser", json!({"theme": "dark"}))));
    let r = seed_instance_from_canonical(&state(Some(KEY_A), None), &inst);
    let parsed: Value = serde_json::from_str(&r.content.unwrap()).unwrap();
    assert_eq!(parsed["browser"], json!({"theme": "dark"}));
    assert_eq!(parsed["os_crypt"]["audit_enabled"], json!(true));
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_no_op_when_the_instance_already_matches() {
    let s = state(Some(KEY_A), None);
    assert!(!seed_instance_from_canonical(&s, &s).changed);
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_no_op_when_the_canonical_side_has_no_key_yet_backfill_handles_that_direction()
 {
    assert!(!seed_instance_from_canonical("", &state(Some(KEY_B), None)).changed);
    assert!(!seed_instance_from_canonical(&state(None, None), "").changed);
}

#[test]
fn ts_oscrypt_seed_seed_instance_from_canonical_refuses_to_overwrite_a_non_empty_unparseable_instance_file_never_destroys_user_data()
 {
    let r = seed_instance_from_canonical(&state(Some(KEY_A), None), "corrupt{{{");
    assert!(!r.changed);
    assert!(r.reason.unwrap().contains("refusing to overwrite"));
}

#[test]
fn ts_oscrypt_seed_backfill_canonical_from_instance_an_absent_canonical_file_adopts_the_instances_freshly_minted_key()
 {
    let r = backfill_canonical_from_instance("", &state(Some(KEY_B), None));
    assert!(r.changed);
    assert_eq!(
        extract_os_crypt_key(&r.content.unwrap()),
        Some(KEY_B.to_string())
    );
}

#[test]
fn ts_oscrypt_seed_backfill_canonical_from_instance_never_touches_a_canonical_file_that_already_holds_a_key()
 {
    let r = backfill_canonical_from_instance(&state(Some(KEY_A), None), &state(Some(KEY_B), None));
    assert!(!r.changed);
}

#[test]
fn ts_oscrypt_seed_backfill_canonical_from_instance_no_op_when_the_instance_has_nothing_to_offer() {
    assert!(!backfill_canonical_from_instance("", "").changed);
}

#[test]
fn ts_oscrypt_seed_round_trip_the_incident_replayed_store_on_port_a_relaunch_onto_port_b_b_seeds_from_canonical_and_shares_as_key()
 {
    let canon = state(Some(KEY_A), None);
    let port_a = seed_instance_from_canonical(&canon, "");
    let port_b = seed_instance_from_canonical(&canon, "");
    assert_eq!(
        extract_os_crypt_key(&port_a.content.unwrap()),
        extract_os_crypt_key(&port_b.content.unwrap())
    );
}
