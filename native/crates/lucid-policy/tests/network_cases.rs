// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The network rules of ADR-0843, written as data in the case file the TypeScript tests read
//! (`native/fixtures/policy_cases/README.md`). Port of `desktop/network_cases.test.ts`; `network_store.rs` holds
//! the rest of it.

use std::path::Path;

use lucid_policy::egress_policy::{
    EgressStore, EgressVerdict, decide_egress, extract_host, load_egress,
};
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedConfig, ManagedEgressPolicy};
use lucid_policy::network_whitelist::{
    WhitelistContext, WhitelistStore, empty_store, load_whitelist, normalize_host, sanitize_store,
};
use serde_json::{Value as Json, json};

const CASES: &str = include_str!("../../../fixtures/policy_cases/network.json");

fn section(name: &str) -> Json {
    let mut file: Json = serde_json::from_str(CASES).expect("the case file parses");
    file[name].take()
}

fn strings(list: &Json) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

fn whitelist_of(v: &Json) -> WhitelistStore {
    if v.is_null() {
        return empty_store();
    }
    sanitize_store(&Value::parse(&v.to_string()).expect("a store"))
}

fn egress_of(v: &Json) -> EgressStore {
    EgressStore {
        danger_mode: v["dangerMode"] == json!(true),
        allow_hosts: strings(&v["allowHosts"]),
        always_ask_hosts: strings(&v["alwaysAskHosts"]),
        ..EgressStore::default()
    }
}

fn managed_of(v: &Json) -> Option<ManagedEgressPolicy> {
    if v.is_null() {
        return None;
    }
    let policy = json!({ "security": { "egress": v } }).to_string();
    ManagedConfig::parse(&policy)
        .expect("a policy")
        .egress_policy()
}

#[test]
fn every_shared_case_is_in_the_copy_as_it_is() {
    let shared = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../desktop/fixtures/policy_cases/network.json");
    match std::fs::read_to_string(shared) {
        // The copy may hold more: rules this crate has before the TypeScript does.
        Ok(text) => {
            let shared: Json = serde_json::from_str(&text).expect("the shared cases");
            for name in ["cases", "stored_files", "quiet"] {
                let copy = section(name);
                let copy = copy.as_array().expect(name);
                for case in shared[name].as_array().expect(name) {
                    assert!(copy.contains(case), "{name}: {case}");
                }
            }
            let copy = section("hosts");
            for (target, host) in shared["hosts"].as_object().expect("hosts") {
                assert_eq!(copy.get(target), Some(host), "{target}");
            }
        }
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
    }
}

#[test]
fn every_decision_case() {
    let cases = section("cases");
    let cases = cases.as_array().expect("cases");
    assert!(!cases.is_empty(), "no cases");
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let ctx = WhitelistContext {
                project: c["ctx"]["project"].as_str().map(str::to_owned),
                r#loop: c["ctx"]["loop"].as_bool(),
            };
            let d = decide_egress(
                c["url"].as_str().expect("url"),
                &ctx,
                managed_of(&c["managed"]).as_ref(),
                &whitelist_of(&c["whitelist"]),
                &egress_of(&c["egress"]),
            );
            let got = (d.verdict.as_str(), d.via.as_str());
            let want = (
                c["verdict"].as_str().expect("verdict"),
                c["via"].as_str().expect("via"),
            );
            (got != want).then(|| format!("{}: got {got:?}, want {want:?}", c["id"]))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} failed\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}

#[test]
fn every_host_case() {
    let hosts = section("hosts");
    let hosts = hosts.as_object().expect("hosts");
    assert!(!hosts.is_empty(), "no hosts");
    let failed: Vec<String> = hosts
        .iter()
        .filter_map(|(target, want)| {
            let got = (extract_host(target), normalize_host(target));
            let want = want.as_str().map(str::to_owned);
            (got != (want.clone(), want.clone()))
                .then(|| format!("{target:?}: got {got:?}, want {want:?}"))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} failed\n{}",
        failed.len(),
        hosts.len(),
        failed.join("\n")
    );
}

#[test]
fn every_stored_file_case() {
    let cases = section("stored_files");
    let cases = cases.as_array().expect("stored_files");
    assert!(!cases.is_empty(), "no cases");
    let root = std::env::temp_dir().join(format!("lucid-netcases-{}", std::process::id()));
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let id = c["id"].as_str().expect("id");
            let dir = root.join(id);
            std::fs::create_dir_all(&dir).expect("temp dir");
            let (netwl, egress) = (dir.join("netwl.json"), dir.join("egress.json"));
            let kind = c["file"].as_str().expect("file");
            let (path, other) = if kind == "whitelist" {
                (&netwl, &egress)
            } else {
                (&egress, &netwl)
            };
            for (path, text) in [(path, &c["text"]), (other, &c["other"])] {
                if let Some(text) = text.as_str() {
                    std::fs::write(path, text).expect("write");
                }
            }
            let (w, g) = (load_whitelist(&netwl), load_egress(&egress));
            let loaded = if kind == "whitelist" {
                json!({
                    "allowAll": w.posture.allow_all,
                    "allowWebSearch": w.posture.allow_web_search,
                    "entries": w.entries.len(),
                })
            } else {
                json!({ "dangerMode": g.danger_mode, "allowHosts": g.allow_hosts.len() })
            };
            let ctx = WhitelistContext::default();
            let asks = decide_egress("https://example.org/", &ctx, None, &w, &g).verdict
                == EgressVerdict::Prompt;
            (loaded != c["loaded"] || json!(asks) != c["asks"])
                .then(|| format!("{id}: loaded {loaded}, asks {asks}"))
        })
        .collect();
    std::fs::remove_dir_all(&root).expect("cleanup");
    assert!(
        failed.is_empty(),
        "{} of {} failed\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}

#[test]
fn everyday_targets_do_not_ask_with_the_default_settings() {
    let quiet = strings(&section("quiet"));
    assert!(!quiet.is_empty(), "no targets");
    let (ctx, store) = (WhitelistContext::default(), EgressStore::default());
    let asked: Vec<&String> = quiet
        .iter()
        .filter(|url| {
            decide_egress(url, &ctx, None, &empty_store(), &store).verdict != EgressVerdict::Allow
        })
        .collect();
    assert!(asked.is_empty(), "these ask: {asked:?}");
}
