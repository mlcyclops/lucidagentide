// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden parity for the secret request dialog's pure layer: every case in
//! `native/fixtures/lucid-ui/vault/intake_view.json` was produced by the TypeScript original
//! (`desktop/secret_intake_view.ts`, `desktop/renderer/secret_intake.ts`) via `intake_export.ts`.

use lucid_ui::areas::vault::intake_view::{
    MANAGER_ANSWERS, editor_label, help_text, is_stored_view, replace_text, where_text,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../../fixtures/lucid-ui/vault/intake_view.json");

#[test]
fn golden_matches_typescript() {
    let all: Vec<Vec<Option<String>>> = serde_json::from_str(FIXTURE).expect("fixture");
    assert!(all.len() > 30, "fixture has {} cases", all.len());
    let s = |c: &Option<String>| c.clone().expect("non-null cell");
    let mut labels = Vec::new();
    let mut fails = Vec::new();
    for c in &all {
        let (want, got) = match s(&c[0]).as_str() {
            "where" => (s(&c[3]), where_text(c[1].as_deref(), c[2].as_deref())),
            "replace" => (s(&c[3]), replace_text(c[1].as_deref(), &s(&c[2]))),
            "editor" => (
                s(&c[3]),
                editor_label(&s(&c[1]), s(&c[2]) == "1").to_owned(),
            ),
            "help" => (s(&c[2]), help_text(s(&c[1]) == "1")),
            "stored" => {
                let v: Value = serde_json::from_str(&s(&c[1])).expect("json");
                (s(&c[2]), is_stored_view(&v).to_string())
            }
            "label" => {
                labels.push((s(&c[1]), s(&c[2])));
                continue;
            }
            other => panic!("unknown case {other}"),
        };
        if want != got {
            fails.push(format!("{c:?}: want {want:?}, got {got:?}"));
        }
    }
    let ours: Vec<(String, String)> = MANAGER_ANSWERS
        .iter()
        .map(|(k, l)| ((*k).to_owned(), (*l).to_owned()))
        .collect();
    assert_eq!(labels, ours, "manager labels and order");
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
