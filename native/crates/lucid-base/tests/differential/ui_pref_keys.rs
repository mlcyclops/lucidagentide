// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::ui_pref_keys::{
    UI_PREF_KEYS, UI_PREF_MAX, is_ui_pref_key, is_ui_pref_value, sanitize_ui_prefs,
};
use serde_json::{Value, json};

#[test]
fn diff_ui_pref_keys() {
    let fx = super::common::fixture();
    let fx = &fx["ui_pref_keys"];
    assert_eq!(
        fx["constants"],
        json!({"keys": UI_PREF_KEYS, "max": UI_PREF_MAX})
    );
    for row in fx["keys"].as_array().expect("key rows") {
        let key = row[0].as_str().expect("key");
        assert_eq!(Value::from(is_ui_pref_key(key)), row[1], "{key:?}");
    }
    for row in fx["values"].as_array().expect("value rows") {
        let unit = row[0].as_str().expect("unit");
        let n = usize::try_from(row[1].as_u64().expect("repeats")).expect("fits");
        assert_eq!(
            Value::from(is_ui_pref_value(&unit.repeat(n))),
            row[2],
            "{unit:?} x {n}"
        );
    }
    for row in fx["sanitize"].as_array().expect("sanitize rows") {
        assert_eq!(json!(sanitize_ui_prefs(&row[0])), row[1], "{}", row[0]);
    }
}
