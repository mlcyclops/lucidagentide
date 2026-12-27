// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden parity for the destinations card's pure layer: every case in
//! `native/fixtures/lucid-ui/vault/dest_view.json` was produced by the TypeScript original
//! (`desktop/renderer/vault_dest_card.ts`) via `export_dest_view.ts` in UTC, en-US.

use lucid_ui::areas::vault::dest_view::{
    NO_REFS, PICK_REF, VaultRefOption, auto_backup_line, dest_summary, installed_banner,
    kind_label, load_error, parse_destinations, ref_option_label, stale_note,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("../../../fixtures/lucid-ui/vault/dest_view.json");

fn row(j: &str) -> lucid_ui::areas::vault::dest_view::DestRow {
    let r: Value = serde_json::from_str(j).expect("row json");
    let d = json!({ "addon": { "installed": true, "note": "" }, "destinations": [r] });
    parse_destinations(&d)
        .expect("parses")
        .destinations
        .remove(0)
}

#[test]
fn golden_matches_typescript() {
    let all: Vec<Vec<Option<String>>> = serde_json::from_str(FIXTURE).expect("fixture");
    assert!(all.len() > 40, "fixture has {} cases", all.len());
    let mut fails = Vec::new();
    for c in &all {
        let a = c[1].as_deref().unwrap_or("");
        let want = c[2].clone().unwrap_or_default();
        let got = match c[0].as_deref().expect("tag") {
            "summary" => dest_summary(&row(a)),
            "auto" => auto_backup_line(&row(a)),
            "kind" => kind_label(a).to_owned(),
            "stale" => stale_note(a.parse().expect("count")),
            "banner" => installed_banner(c[1].as_deref()),
            "error" => load_error(a),
            "refs" => {
                let refs: Vec<Value> = serde_json::from_str(a).expect("refs");
                let opts: Vec<String> = refs
                    .iter()
                    .map(|r| {
                        ref_option_label(&VaultRefOption {
                            reference: r["ref"].as_str().expect("ref").into(),
                            label: r["label"].as_str().expect("label").into(),
                        })
                    })
                    .collect();
                if opts.is_empty() {
                    NO_REFS.to_owned()
                } else {
                    format!("{PICK_REF}\n{}", opts.join("\n"))
                }
            }
            other => panic!("unknown case {other}"),
        };
        if got != want {
            fails.push(format!("{c:?}\n  got  {got:?}"));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
