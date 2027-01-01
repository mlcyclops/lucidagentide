// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_local_providers_runtime.ts`.
use std::collections::BTreeSet;
use std::fs;

use lucid_models::local_providers::to_omp_runtime_overlay;
use lucid_models::local_providers_runtime::*;
use serde_json::{Map, Value, json};

use crate::local_providers::{def_from, defs_from};

fn each<'a>(fx: &'a Value, f: &str) -> impl Iterator<Item = &'a Value> {
    fx[f].as_array().expect("cases").iter()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("strings")
        .iter()
        .map(|s| s.as_str().expect("string").to_owned())
        .collect()
}

fn run_materialize(fx: &Value) {
    let root = std::env::temp_dir().join(format!("lucid-diff-lpr-{}", std::process::id()));
    fs::create_dir(&root).expect("temp dir");
    for (n, c) in each(fx, "materialize").enumerate() {
        let i = &c["in"];
        let dir = root.join(n.to_string());
        fs::create_dir(&dir).expect("case dir");
        let file = dir.join("models.yml");
        let sidecar = dir.join(".lucid-local-managed.json");
        let existing = i["existing"].as_str().expect("existing");
        if !existing.is_empty() {
            fs::write(&file, existing).expect("seed");
        }
        if let Some(managed) = i["managed"].as_str() {
            fs::write(&sidecar, managed).expect("seed");
        }
        let r = materialize_local_providers(
            &defs_from(&i["defs"]),
            |r| i["secrets"][r].as_str().map(str::to_owned),
            &file,
        );
        let parse = |s: Option<&str>| -> Option<Value> {
            s.map(|s| serde_json::from_str(s).unwrap_or_else(|_| Value::from(s)))
        };
        let read = |p: &std::path::Path| fs::read_to_string(p).ok();
        let skipped: Vec<Value> = r
            .skipped
            .iter()
            .map(|s| json!({ "id": s.id, "reason": s.reason }))
            .collect();
        let env: Map<String, Value> = r
            .child_env
            .iter()
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        let want = &c["out"];
        assert_eq!(Value::Object(env), want["childEnv"], "{i}");
        assert_eq!(json!(r.included), want["included"], "{i}");
        assert_eq!(json!(skipped), want["skipped"], "{i}");
        assert_eq!(json!(r.wrote), want["wrote"], "{i}");
        assert_eq!(
            parse(read(&file).as_deref()),
            parse(want["file"].as_str()),
            "{i}"
        );
        let ids = |v: Option<Value>| {
            v.map(|v| match v {
                Value::Array(mut a) => {
                    a.sort_by_key(ToString::to_string);
                    Value::Array(a)
                }
                other => other,
            })
        };
        assert_eq!(
            ids(parse(read(&sidecar).as_deref())),
            ids(parse(want["managed"].as_str())),
            "{i}"
        );
    }
    fs::remove_dir_all(root).expect("cleanup");
}

pub(crate) fn run(fx: &Value) {
    for c in each(fx, "merge_models_yaml") {
        let i = &c["in"];
        let refs: BTreeSet<String> = strings(&i["refs"]).into_iter().collect();
        let overlay = to_omp_runtime_overlay(&defs_from(&i["defs"]), &refs).overlay;
        let got = merge_models_yaml(
            i["existing"].as_str().expect("existing"),
            &overlay,
            &strings(&i["managed"]),
        );
        let want = &c["out"];
        match got {
            Ok(m) => {
                assert_eq!(
                    m.managed_ids.len(),
                    strings(&want["managedIds"]).len(),
                    "{i}"
                );
                assert_eq!(json!(m.preserved), want["preserved"], "{i}");
                // Key order among LUCID's own ids differs (sorted here); the parsed value must match.
                let parse = |s: &str| serde_json::from_str::<Value>(s).expect("content");
                assert_eq!(
                    parse(&m.content),
                    parse(want["content"].as_str().expect("content")),
                    "{i}"
                );
                // With at most one LUCID provider the order agrees too, so the bytes must.
                if m.managed_ids.len() <= 1 {
                    assert_eq!(json!(m.content), want["content"], "{i}");
                }
            }
            Err(e) => assert_eq!(json!(e.to_string()), want["reason"], "{i}"),
        }
    }
    run_materialize(fx);
    for c in each(fx, "egress_entry") {
        let got = local_provider_egress_entry(&def_from(&c["in"]), 1_700_000_000_000.0, None).map(|e| {
            let mut v = json!({
                "id": e.id, "kind": e.kind.as_str(), "pattern": e.pattern, "zone": e.zone.as_str(),
                "scope": e.scope.as_str(), "addedAt": 1_700_000_000_000_u64,
                "auth": null,
            });
            if let Some(a) = e.auth {
                v["auth"] =
                    json!({ "kind": a.kind.as_str(), "vaultRef": a.vault_ref, "note": a.note });
            }
            v
        });
        assert_eq!(json!(got), c["out"], "egress_entry {}", c["in"]);
    }
}
