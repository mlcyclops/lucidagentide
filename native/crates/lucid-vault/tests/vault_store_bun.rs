// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The same calls to this port and to `desktop/vault_store.ts` under Bun, and backups across the two.
//! Needs `bun` on PATH. Fake secrets, temporary files.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::*;
use lucid_vault::engine_vault::*;
use lucid_vault::vault_backup::*;
use lucid_vault::vault_store::*;
use serde_json::{Value, json};

fn ts(s: &Scratch, mode: &str, input: &Value) -> Value {
    let file = s.0.join("input.json");
    fs::write(&file, input.to_string()).unwrap();
    let mut command = bun("interop_vault_store.ts", s);
    command.arg(mode).arg(s.0.join("master.bin")).arg(file);
    serde_json::from_str(&output(command)).unwrap()
}

fn open(s: &Scratch) -> VaultStore {
    VaultStore::new(vault(&s.vault(), FileStore::new(&s.0.join("master.bin"))))
}

fn number(n: f64) -> Value {
    serde_json::from_str(&n.to_string()).unwrap()
}

fn object(fields: &[(&str, Option<Value>)]) -> Value {
    let present = fields
        .iter()
        .filter_map(|(k, v)| Some(((*k).to_owned(), v.clone()?)));
    Value::Object(present.collect())
}

fn meta_json(m: &VaultEntryMeta) -> Value {
    object(&[
        ("ref", Some(json!(m.reference))),
        ("label", Some(json!(m.label))),
        ("kind", Some(json!(m.kind.as_str()))),
        ("source", Some(json!(m.source.as_str()))),
        ("addedAt", Some(number(m.added_at))),
        ("updatedAt", Some(number(m.updated_at))),
        (
            "scope",
            m.workspace.as_ref().map(|w| json!({ "workspace": w })),
        ),
        ("envName", m.env_name.as_ref().map(|t| json!(t))),
        ("rotatedAt", m.rotated_at.map(number)),
        ("expiresAt", m.expires_at.map(number)),
        ("rotationIntervalDays", m.rotation_interval_days.map(number)),
        ("last4", m.last4.as_ref().map(|t| json!(t))),
    ])
}

fn cred_json(c: &CredView) -> Value {
    object(&[
        ("ref", Some(json!(c.reference))),
        ("kind", Some(json!(c.kind.as_str()))),
        ("label", Some(json!(c.label))),
        ("createdAt", Some(number(c.created_at))),
        ("rotatedAt", Some(number(c.rotated_at))),
        ("last4", c.last4.as_ref().map(|t| json!(t))),
        ("expiresAt", c.expires_at.map(number)),
        ("rotationIntervalDays", c.rotation_interval_days.map(number)),
    ])
}

fn patch(m: &Value) -> VaultMetaPatch {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    VaultMetaPatch {
        kind: m["kind"].as_str().and_then(VaultKind::from_name),
        label: text(&m["label"]),
        source: m["source"].as_str().and_then(VaultSource::from_name),
        workspace: text(&m["scope"]["workspace"]),
        env_name: text(&m["envName"]),
        host: text(&m["host"]),
        added_at: m["addedAt"].as_f64(),
        updated_at: m["updatedAt"].as_f64(),
        rotated_at: m["rotatedAt"].as_f64(),
        expires_at: m["expiresAt"].as_f64(),
        rotation_interval_days: m["rotationIntervalDays"].as_f64(),
    }
}

/// One call of the script's `run`.
#[expect(
    clippy::panic_in_result_fn,
    reason = "a mistake in the test's own list"
)]
fn call(v: &VaultStore, op: &Value) -> Result<Value, VaultError> {
    let text = |i: usize| op[i].as_str().unwrap();
    let source = |v: &Value| VaultSource::from_name(v.as_str().unwrap()).unwrap();
    Ok(match text(0) {
        "put" => {
            let i = &op[1];
            let put = VaultPut {
                label: i["label"].as_str(),
                workspace: i["scope"]["workspace"].as_str(),
                env_name: i["envName"].as_str(),
                expires_at: i["expiresAt"].as_f64(),
                rotation_interval_days: i["rotationIntervalDays"].as_f64(),
                ..VaultPut::new(
                    i["ref"].as_str().unwrap(),
                    i["value"].as_str().unwrap(),
                    VaultKind::from_name(i["kind"].as_str().unwrap()).unwrap(),
                    source(&i["source"]),
                )
            };
            meta_json(&v.put(&put)?.value)
        }
        "putMany" => {
            let set = op[1].as_object().unwrap().iter();
            let set = set.map(|(r, v)| (r.clone(), Secret::from(v.as_str().unwrap())));
            let meta = op[2].as_object().unwrap().iter();
            let meta: BTreeMap<_, _> = meta.map(|(r, m)| (r.clone(), patch(m))).collect();
            let stored = v.put_many(set.collect(), meta, source(&op[3]))?;
            stored.value.iter().map(meta_json).collect()
        }
        "rotate" => {
            let rotated = v.rotate(text(1), text(2), op[3].as_f64())?;
            rotated.map_or(Value::Null, |m| meta_json(&m))
        }
        "delete" => json!(v.delete(text(1))?),
        "get" => json!(v.get(text(1)).map(|s| s.expose().to_owned())),
        "import" => {
            let entries: Vec<ImportEntry> = op[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| ImportEntry {
                    reference: e["ref"].as_str().unwrap().to_owned(),
                    value: e["value"].as_str().unwrap().into(),
                    meta: patch(e),
                })
                .collect();
            let c = v.import_entries(&entries)?.value;
            json!({"added": c.added, "updated": c.updated, "skipped": c.skipped})
        }
        "legacy" => {
            let (outcome, meta) =
                v.import_legacy_credential(text(1), text(2), op[3].as_object().unwrap())?;
            json!({"outcome": outcome.as_str(), "meta": meta_json(&meta)})
        }
        "list" => v.list().iter().map(meta_json).collect(),
        "creds" => v.cred_list().iter().map(cred_json).collect(),
        "status" => {
            let s = v.status();
            json!({"custody": s.custody.as_str(), "state": s.state.as_str(), "entries": s.entries})
        }
        other => panic!("unknown op {other}"),
    })
}

/// Both sides stamp their own "now".
fn without_now(v: Value) -> Value {
    match v {
        Value::Array(a) => a.into_iter().map(without_now).collect(),
        Value::Object(o) => {
            Value::Object(o.into_iter().map(|(k, v)| (k, without_now(v))).collect())
        }
        v if v.as_f64().is_some_and(|n| n > 1.75e12 && n < 3e12) => json!("now"),
        v => v,
    }
}

#[test]
fn diff_vault_store_the_same_calls_give_the_same_answers() {
    let ops = json!([
        ["status"],
        ["list"],
        ["delete", "a"],
        ["rotate", "a", "value", null],
        ["put", {"ref": "key:A_KEY", "value": "sk-FAKE-0000000001", "kind": "apikey", "source": "typed"}],
        ["put", {"ref": "key:A_KEY", "value": "sk-FAKE-0000000001", "kind": "apikey", "source": "restore", "label": " A key "}],
        ["put", {"ref": "key:A_KEY", "value": "sk-FAKE-0000000002", "kind": "token", "source": "restore", "envName": "B_KEY", "scope": {"workspace": "/w"}, "expiresAt": 5, "rotationIntervalDays": 0}],
        ["put", {"ref": "figma_pat", "value": "figd-FAKE", "kind": "pat", "source": "typed", "label": "   "}],
        ["put", {"ref": "bad ref", "value": "x", "kind": "pat", "source": "typed"}],
        ["put", {"ref": "a", "value": "", "kind": "pat", "source": "typed"}],
        ["put", {"ref": "a", "value": "x", "kind": "pat", "source": "typed", "envName": "a-b"}],
        ["putMany", {"b": "value-b", "c": "value-c"}, {"b": {"kind": "pem", "envName": "B"}, "nobody": {"kind": "pem"}}, "env-import"],
        ["putMany", {"b": "value-b2", "d": ""}, {}, "env-import"],
        ["rotate", "b", "value-b3", null],
        ["rotate", "b", "value-b4", 7],
        ["rotate", "nope", "value", null],
        ["rotate", "b", "", null],
        ["get", "b"],
        ["get", "nope"],
        ["import", [
            {"ref": "b", "value": "old", "kind": "token", "updatedAt": 5},
            {"ref": "c", "value": "newer", "kind": "jwt", "updatedAt": 4e12, "label": "C", "source": "typed", "scope": {"workspace": "/x"}},
            {"ref": "i1", "value": "undated", "kind": "token"},
            {"ref": "i2", "value": "dated", "kind": "token", "addedAt": 1, "updatedAt": 2.5, "rotatedAt": 3, "source": "destination-pull"}
        ]],
        ["legacy", "figma_pat", "figd-FAKE", {}],
        ["legacy", "figma_pat", "figd-OLD", {"createdAt": 5}],
        ["legacy", "git_pat", "ghp-FAKE-0000000001", {"kind": "pat", "label": " Git ", "createdAt": 5, "rotatedAt": 6, "expiresAt": 9, "rotationIntervalDays": 30}],
        ["legacy", "git_pat", "ghp-FAKE-0000000002", {"kind": "nonsense", "createdAt": 50}],
        ["legacy", "odd", "value", {"kind": 5, "label": 5, "createdAt": "x", "rotatedAt": null}],
        ["legacy", "key:X", "value", {}],
        ["delete", "i1"],
        ["delete", "i1"],
        ["list"],
        ["creds"],
        ["status"],
    ]);
    let (theirs, ours) = (Scratch::new("store-bun"), Scratch::new("store-bun"));
    let expected = ts(&theirs, "ops", &ops);
    let v = open(&ours);
    let list = ops.as_array().unwrap();
    assert_eq!(expected.as_array().unwrap().len(), list.len());
    for (op, expected) in list.iter().zip(expected.as_array().unwrap()) {
        let got = call(&v, op).unwrap_or_else(|e| json!({"error": e.to_string()}));
        assert_eq!(without_now(got), without_now(expected.clone()), "{op}");
    }
    // And the vault itself, read by the other side.
    let seen = ts(&ours, "export", &json!(null));
    let kept = ts(&theirs, "export", &json!(null));
    assert_eq!(without_now(seen), without_now(kept));
}

#[test]
fn diff_vault_backup_each_side_opens_the_others_file() {
    const PASS: &str = "p\u{e4}ss \u{1f600} staple battery";
    let s = Scratch::new("store-bun");
    let v = open(&s);
    let put = VaultPut {
        label: Some("L \u{4e2d}"),
        workspace: Some("/w"),
        expires_at: Some(1.5),
        ..VaultPut::new(
            "key:A",
            "sk-\u{e9}-FAKE-0001",
            VaultKind::Apikey,
            VaultSource::Typed,
        )
    };
    v.put(&put).unwrap();
    let entries = v.export_entries().unwrap();

    let made = ts(&s, "backup", &json!({ "passphrase": PASS }));
    assert_eq!(made["count"], json!(1));
    let theirs = VaultBackupEnvelope::from_json(&made["envelope"]).unwrap();
    let opened = open_vault_backup(&crypto(), &theirs, PASS).unwrap();
    assert_eq!(opened, [ImportEntry::from(&entries[0])]);

    let (ours, _) = create_vault_backup(&v, PASS).unwrap();
    let open = |file: Value, pass: &str| {
        ts(
            &s,
            "open",
            &json!({"file": file.to_string(), "passphrase": pass}),
        )
    };
    let mut expected = meta_json(&entries[0].meta);
    expected["value"] = json!(entries[0].value.expose());
    assert_eq!(open(ours.to_json(), PASS), json!({ "entries": [expected] }));
    assert_eq!(
        open(ours.to_json(), "wrong passphrase"),
        json!({"code": "auth"})
    );
}
