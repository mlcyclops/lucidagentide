// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden parity for the vault area's pure layer: every case in
//! `native/fixtures/lucid-ui/vault/vault_view.json` was produced by the TypeScript original
//! (`desktop/renderer/vault_settings_view.ts`) via `export_vault_view.ts`, and the Rust port must
//! give the same output.
//!
//! The fixture is one flat array of strings/nulls per line, so a tiny parser reads it
//! (lucid-ui has no `serde_json`).

use lucid_ui::areas::vault::view::{
    VaultMeta, kind_label, parse_vault_list, passphrase_strength, short_date, source_label,
    where_used,
};

const FIXTURE: &str = include_str!("../../../fixtures/lucid-ui/vault/vault_view.json");

/// Parses one fixture line: a JSON array of strings or nulls.
fn parse_line(line: &str) -> Vec<Option<String>> {
    let line = line.trim().trim_end_matches(',');
    let inner = line
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(']'))
        .expect("array line");
    let mut out = Vec::new();
    let mut it = inner.chars().peekable();
    loop {
        match it.peek() {
            None => break,
            Some(',') => {
                it.next();
            }
            Some('n') => {
                for want in "null".chars() {
                    assert_eq!(it.next(), Some(want), "bad null literal in {line}");
                }
                out.push(None);
            }
            Some('"') => {
                it.next();
                let mut units: Vec<u16> = Vec::new();
                loop {
                    let c = it.next().expect("unterminated string");
                    match c {
                        '"' => break,
                        '\\' => match it.next().expect("escape") {
                            'u' => {
                                let hex: String = (0..4).map(|_| it.next().expect("hex")).collect();
                                units.push(u16::from_str_radix(&hex, 16).expect("hex"));
                            }
                            'n' => units.push(b'\n'.into()),
                            't' => units.push(b'\t'.into()),
                            'r' => units.push(b'\r'.into()),
                            other => units.extend(other.encode_utf16(&mut [0; 2]).iter()),
                        },
                        other => units.extend(other.encode_utf16(&mut [0; 2]).iter()),
                    }
                }
                out.push(Some(String::from_utf16(&units).expect("utf16")));
            }
            Some(c) => panic!("unexpected {c:?} in {line}"),
        }
    }
    out
}

fn cases() -> Vec<Vec<Option<String>>> {
    FIXTURE
        .lines()
        .filter(|l| l.starts_with('[') && l.len() > 2)
        .map(parse_line)
        .collect()
}

fn s(c: Option<&String>) -> &str {
    c.expect("non-null cell")
}

fn opt_num(v: Option<f64>) -> Option<String> {
    v.map(|n| n.to_string())
}

#[test]
fn golden_matches_typescript() {
    let all = cases();
    assert!(all.len() > 80, "fixture has {} cases", all.len());
    let mut fails = Vec::new();
    for c in &all {
        let (want, got): (Vec<Option<String>>, Vec<Option<String>>) = match s(c[0].as_ref()) {
            "source" => (
                vec![c[2].clone()],
                vec![Some(source_label(s(c[1].as_ref())).to_owned())],
            ),
            "kind" => (
                vec![c[2].clone()],
                vec![Some(kind_label(s(c[1].as_ref())).to_owned())],
            ),
            "where" => {
                let m = VaultMeta {
                    reference: s(c[1].as_ref()).to_owned(),
                    label: "L".into(),
                    kind: "other".into(),
                    source: "typed".into(),
                    workspace: c[3].clone(),
                    env_name: c[2].clone(),
                    added_at: 0.0,
                    updated_at: 0.0,
                    rotated_at: None,
                    expires_at: None,
                    rotation_interval_days: None,
                    last4: None,
                };
                (vec![c[4].clone()], vec![Some(where_used(&m))])
            }
            "strength" => {
                let (score, label) = passphrase_strength(s(c[1].as_ref()));
                (
                    c[2..].to_vec(),
                    vec![Some(score.to_string()), Some(label.to_owned())],
                )
            }
            "date" => {
                let ms = c[1].as_deref().map(|v| v.parse::<f64>().expect("number"));
                (vec![c[2].clone()], vec![Some(short_date(ms))])
            }
            "list" => {
                let mut got = Vec::new();
                match parse_vault_list(s(c[1].as_ref())) {
                    None => got.push(None),
                    Some(v) => {
                        let st = &v.status;
                        got.push(Some(st.state.clone()));
                        got.push(st.custody.clone());
                        got.push(Some(st.entries.to_string()));
                        got.push(st.crypto.as_ref().map(|k| k.module.clone()));
                        got.push(st.crypto.as_ref().map(|k| k.fips.to_string()));
                        for e in &v.entries {
                            got.extend([
                                Some(e.reference.clone()),
                                Some(e.label.clone()),
                                Some(e.kind.clone()),
                                Some(e.source.clone()),
                                e.workspace.clone(),
                                e.env_name.clone(),
                                Some(e.added_at.to_string()),
                                Some(e.updated_at.to_string()),
                                opt_num(e.rotated_at),
                                opt_num(e.expires_at),
                                opt_num(e.rotation_interval_days),
                                e.last4.clone(),
                            ]);
                        }
                    }
                }
                (c[2..].to_vec(), got)
            }
            other => panic!("unknown case kind {other}"),
        };
        if want != got {
            fails.push(format!("{c:?}\n  ts:   {want:?}\n  rust: {got:?}"));
        }
    }
    assert!(
        fails.is_empty(),
        "{} mismatches:\n{}",
        fails.len(),
        fails.join("\n")
    );
}
