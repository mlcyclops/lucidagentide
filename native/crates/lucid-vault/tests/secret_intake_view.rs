// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization tests for `desktop/secret_intake_view.ts` (it has no TS tests): the wire shapes the
//! engine and the renderer share (camelCase names), the store-answer shape gate, and the manager labels.

use lucid_vault::secret_intake_view::*;
use serde_json::{Value, json};

fn stored() -> Value {
    json!({"stored": true, "ref": "r", "kind": "apikey", "label": "l", "envName": null, "last4": null})
}

#[test]
fn char_secret_intake_view_shape_gate_accepts_a_complete_store_answer() {
    assert!(is_secret_stored_view(&stored()));
    let mut v = stored();
    v["envName"] = json!("E");
    v["last4"] = json!("abcd");
    v["extra"] = json!(1);
    assert!(is_secret_stored_view(&v));
}

#[test]
fn char_secret_intake_view_shape_gate_requires_stored_true_and_string_ref_kind_label() {
    for (k, bad) in [
        ("stored", json!(false)),
        ("stored", json!("true")),
        ("ref", json!(1)),
        ("kind", json!(null)),
        ("label", json!(5)),
    ] {
        let mut v = stored();
        v[k] = bad;
        assert!(!is_secret_stored_view(&v), "{k}");
    }
    for k in ["stored", "ref", "kind", "label"] {
        let mut v = stored();
        v.as_object_mut().unwrap().remove(k);
        assert!(!is_secret_stored_view(&v), "missing {k}");
    }
}

#[test]
fn char_secret_intake_view_shape_gate_env_name_and_last4_are_string_or_null_but_not_absent() {
    for k in ["envName", "last4"] {
        let mut v = stored();
        v[k] = json!(5);
        assert!(!is_secret_stored_view(&v), "{k} number");
        let mut v = stored();
        v.as_object_mut().unwrap().remove(k);
        assert!(!is_secret_stored_view(&v), "{k} absent");
    }
}

#[test]
fn char_secret_intake_view_shape_gate_rejects_non_objects() {
    for v in [
        json!(null),
        json!("stored"),
        json!(5),
        json!(true),
        json!([stored()]),
        json!({}),
    ] {
        assert!(!is_secret_stored_view(&v), "{v}");
    }
}

#[test]
fn char_secret_intake_view_request_view_uses_the_camel_case_wire_names_and_round_trips() {
    let wire = json!({
        "id": "s1", "requester": "Main agent", "name": "OpenAI API key", "kind": "apikey", "purpose": "to call the API",
        "envName": "OPENAI_API_KEY", "workspace": null, "ref": "openai/key", "replaces": true, "replacesLabel": "old ****abcd",
        "createdAt": 1000, "expiresAt": 2000
    });
    let v: SecretRequestView = serde_json::from_value(wire.clone()).expect("deserialize");
    assert_eq!(serde_json::to_value(&v).unwrap(), wire);
}

#[test]
fn char_secret_intake_view_stored_view_round_trips_with_camel_case_names() {
    let wire = json!({"ref": "r", "kind": "apikey", "label": "l", "envName": "E", "last4": "abcd"});
    let v: SecretStoredView = serde_json::from_value(wire.clone()).expect("deserialize");
    assert_eq!(serde_json::to_value(&v).unwrap(), wire);
}

#[test]
fn char_secret_intake_view_manager_kinds_are_the_four_contract_c_destinations_in_order() {
    assert_eq!(SECRET_MANAGER_KINDS.len(), 4);
    let labels: Vec<&str> = SECRET_MANAGER_KINDS
        .iter()
        .map(|k| secret_manager_label(SecretManagerAnswer::Kind(*k)))
        .collect();
    assert_eq!(
        labels,
        [
            "Azure Key Vault",
            "AWS Secrets Manager",
            "Google Secret Manager",
            "HashiCorp Vault"
        ]
    );
}

#[test]
fn char_secret_intake_view_manager_labels_cover_none_and_other() {
    assert_eq!(
        secret_manager_label(SecretManagerAnswer::None),
        "No, only LUCID"
    );
    assert_eq!(
        secret_manager_label(SecretManagerAnswer::Other),
        "Another one"
    );
}

#[test]
fn char_secret_intake_view_manager_outcome_names_what_happened_without_a_secret_value() {
    let o = SecretManagerOutcome {
        saved: false,
        recorded: true,
        enterprise: false,
        detail: "Recorded locally.".into(),
    };
    assert!(o.recorded && !o.saved && !o.enterprise);
    assert_eq!(o.detail, "Recorded locally.");
}
