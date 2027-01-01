// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden parity for the "Import from .env" card's pure layer: every case in
//! `native/fixtures/lucid-ui/vault/env_view.json` was produced by the TypeScript original
//! (`desktop/renderer/vault_env_view.ts`) via `export_env_view.ts`. The markup is compared as its
//! visible text runs in document order, plus which boxes are ticked, disabled or confirmations.

use lucid_ui::areas::vault::env_view::{
    BLANK_NOW, EnvScan, EnvScanRow, IMPORT, INTRO, MINUTES, ROTATE_BADGE, SCAN, Tone, WRITE_NOW,
    blank_label, committed_note, confirm_label, gitignore_label, ignored_note, import_from,
    import_summary, last4_badge, no_entries, not_found, preselected, problems_note,
    replaces_global, scan_from, slot_badge, state_badge, tracked_note, write_note, write_summary,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../../fixtures/lucid-ui/vault/env_view.json");

/// The card's texts for a scan, in the order the original's markup shows them. Compared trimmed, as
/// the fixture's runs are.
fn scan_runs(s: &EnvScan) -> Vec<String> {
    let f = s.file.as_str();
    if !s.exists {
        return vec![not_found(f)];
    }
    let mut out: Vec<String> = problems_note(s).into_iter().collect();
    if s.rows.is_empty() {
        out.push(no_entries(f));
        return out;
    }
    if let Some(c) = committed_note(s) {
        out.extend([ROTATE_BADGE.into(), c]);
    }
    out.extend(tracked_note(s));
    for r in &s.rows {
        out.extend([r.name.clone(), slot_badge(r)]);
        out.extend(last4_badge(r));
        out.push(state_badge(r).0);
        out.extend(confirm_label(r));
    }
    out.push(blank_label(f));
    out.push(if s.ignored {
        ignored_note(f)
    } else {
        gitignore_label(f)
    });
    out.extend([IMPORT.into(), write_summary(f), write_note(f)]);
    out.extend(MINUTES.iter().map(|(_, l)| (*l).to_owned()));
    out.extend([WRITE_NOW.into(), BLANK_NOW.into()]);
    out
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|s| s.as_str().expect("string").to_owned())
        .collect()
}

#[test]
fn golden_matches_typescript() {
    let all: Vec<Value> = serde_json::from_str(FIXTURE).expect("fixture");
    assert!(all.len() > 15, "fixture has {} cases", all.len());
    for c in &all {
        match c["case"].as_str().expect("case") {
            "body" => {
                let mut want: Vec<String> = INTRO.iter().map(|s| (*s).to_owned()).collect();
                want.push(SCAN.into());
                assert_eq!(strings(&c["runs"]), want);
            }
            "scan" => {
                let s = scan_from(&c["scan"]).expect("scan parses");
                let got: Vec<String> = scan_runs(&s).iter().map(|r| r.trim().to_owned()).collect();
                assert_eq!(strings(&c["runs"]), got, "{}", c["scan"]);
                let names = |f: &dyn Fn(&EnvScanRow) -> bool| -> Vec<String> {
                    s.rows
                        .iter()
                        .filter(|r| f(r))
                        .map(|r| r.name.clone())
                        .collect()
                };
                let shown = !s.rows.is_empty() && s.exists;
                assert_eq!(strings(&c["preselected"]), names(&preselected));
                assert_eq!(strings(&c["replacesGlobal"]), names(&replaces_global));
                if shown {
                    assert_eq!(strings(&c["checked"]), names(&preselected));
                    assert_eq!(strings(&c["disabled"]), names(&|r| r.blocked.is_some()));
                    assert_eq!(
                        strings(&c["confirm"]),
                        names(&|r| confirm_label(r).is_some())
                    );
                }
                assert_eq!(c["gitignoreBox"].as_bool(), Some(shown && !s.ignored));
            }
            "summary" => {
                let r = import_from(&c["result"]).expect("result parses");
                let got = import_summary(&r);
                assert_eq!(c["title"].as_str(), Some(got.title));
                assert_eq!(c["desc"].as_str(), Some(got.desc.as_str()));
                let tone = if got.tone == Tone::Ok { "ok" } else { "warn" };
                assert_eq!(c["tone"].as_str(), Some(tone));
            }
            other => panic!("unknown case {other}"),
        }
    }
}

#[test]
fn malformed_replies_are_refused() {
    for bad in [
        "null",
        "{}",
        r#"{"file":".env","exists":true,"rows":{},"problems":[]}"#,
        r#"{"file":".env","exists":true,"rows":[{"name":"A","slot":"x","status":"new"}],"problems":[]}"#,
        r#"{"file":".env","exists":true,"rows":[],"problems":[{"line":"1"}]}"#,
    ] {
        let v: Value = serde_json::from_str(bad).expect("json");
        assert!(scan_from(&v).is_none(), "{bad}");
    }
    let v: Value = serde_json::from_str(r#"{"imported":[{}],"skipped":[]}"#).expect("json");
    assert!(import_from(&v).is_none());
}
