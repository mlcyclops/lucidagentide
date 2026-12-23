// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/renderer/ui_pref_keys.ts` has no test file: one assertion block from
//! `kgw_tour_model.test.ts`, then characterization tests of each branch.

use lucid_base::ui_pref_keys::{
    UI_PREF_KEYS, UI_PREF_MAX, is_ui_pref_key, is_ui_pref_value, sanitize_ui_prefs,
};
use serde_json::json;

#[test]
fn ts_kgw_tour_model_its_key_is_kept_by_the_engine() {
    assert!(is_ui_pref_key("lucid.kgw.tour.v1"));
}

#[test]
fn char_ui_pref_keys_only_the_exact_listed_keys_are_kept() {
    for k in UI_PREF_KEYS {
        assert!(is_ui_pref_key(k), "{k}");
    }
    let unique: std::collections::HashSet<&str> = UI_PREF_KEYS.into_iter().collect();
    assert_eq!(unique.len(), UI_PREF_KEYS.len());
    for k in [
        "lucid.theme",
        "",
        "LUCID.VIZ.V1",
        "lucid.viz.v1 ",
        "__proto__",
    ] {
        assert!(!is_ui_pref_key(k), "{k:?}");
    }
}

#[test]
fn char_ui_pref_keys_a_value_is_bounded_in_utf16_units() {
    assert_eq!(UI_PREF_MAX, 65_536);
    assert!(is_ui_pref_value(""));
    assert!(is_ui_pref_value(&"x".repeat(UI_PREF_MAX)));
    assert!(!is_ui_pref_value(&"x".repeat(UI_PREF_MAX + 1)));
    // Three UTF-8 bytes, one UTF-16 unit each.
    assert!(is_ui_pref_value(&"\u{20ac}".repeat(UI_PREF_MAX)));
    // Two UTF-16 units each.
    assert!(is_ui_pref_value(&"\u{1f600}".repeat(UI_PREF_MAX / 2)));
    assert!(!is_ui_pref_value(&"\u{1f600}".repeat(UI_PREF_MAX / 2 + 1)));
}

#[test]
fn char_ui_pref_keys_sanitize_keeps_known_string_values_in_list_order() {
    let raw = json!({
        "lucid.season.pick": "xmas",
        "lucid.theme": "dark",
        "lucid.viz.v1": "{}",
        "lucid.viz.cast.v1": 42,
        "lucid.viz.ledger.v1": "x".repeat(UI_PREF_MAX + 1),
    });
    assert_eq!(
        sanitize_ui_prefs(&raw),
        [("lucid.viz.v1", "{}"), ("lucid.season.pick", "xmas")]
    );
}

#[test]
fn char_ui_pref_keys_anything_but_an_object_reads_as_no_preferences() {
    for raw in [
        json!(null),
        json!("lucid.viz.v1"),
        json!(["a"]),
        json!(1),
        json!(false),
    ] {
        assert!(sanitize_ui_prefs(&raw).is_empty(), "{raw}");
    }
}
