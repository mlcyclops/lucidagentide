// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! A name is judged together with the addresses it stands for (ADR-0857): the shared case file the TypeScript tests
//! read (`native/fixtures/policy_cases/README.md`). Port of `desktop/resolved_cases.test.ts`.

use std::path::Path;

use lucid_policy::egress_policy::EgressStore;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedConfig, ManagedEgressPolicy};
use lucid_policy::network_whitelist::{
    WhitelistContext, WhitelistStore, empty_store, sanitize_store,
};
use lucid_policy::resolved::{Lists, decide_resolved};
use serde_json::{Value as Json, json};

const CASES: &str = include_str!("../../../fixtures/policy_cases/resolved.json");
const NETWORK: &str = include_str!("../../../fixtures/policy_cases/network.json");

fn parsed(text: &str) -> Json {
    serde_json::from_str(text).expect("the case file parses")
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
fn the_copy_equals_the_shared_case_file_where_both_exist() {
    let shared = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../desktop/fixtures/policy_cases/resolved.json");
    match std::fs::read_to_string(shared) {
        Ok(text) => assert!(text == CASES, "resolved.json differs from the shared file"),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
    }
}

#[test]
fn every_resolved_case() {
    let file = parsed(CASES);
    let cases = file["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "no cases");
    let ctx = WhitelistContext::default();
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let egress = EgressStore {
                danger_mode: c["egress"]["dangerMode"] == json!(true),
                allow_hosts: strings(&c["egress"]["allowHosts"]),
                always_ask_hosts: strings(&c["egress"]["alwaysAskHosts"]),
                unreadable: c["egress"]["unreadable"] == json!(true),
                ..EgressStore::default()
            };
            let managed = managed_of(&c["managed"]);
            let whitelist = whitelist_of(&c["whitelist"]);
            let lists = Lists {
                ctx: &ctx,
                managed: managed.as_ref(),
                whitelist: &whitelist,
                egress: &egress,
            };
            let url = c["url"].as_str().expect("url");
            let d = decide_resolved(url, lists, &strings(&c["addresses"]));
            let want = c["verdict"].as_str().expect("verdict");
            let question = c["question"].as_str();
            (d.verdict.as_str() != want
                || question.is_some_and(|q| d.question.as_deref() != Some(q)))
            .then(|| format!("{}: got {d:?}, want {want} {question:?}", c["id"]))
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
fn everyday_targets_do_not_ask_when_their_names_resolve_to_public_addresses() {
    let public = strings(&parsed(CASES)["public_addresses"]);
    let quiet = strings(&parsed(NETWORK)["quiet"]);
    assert!(!public.is_empty() && !quiet.is_empty());
    let (ctx, whitelist, egress) = (
        WhitelistContext::default(),
        empty_store(),
        EgressStore::default(),
    );
    let lists = Lists {
        ctx: &ctx,
        managed: None,
        whitelist: &whitelist,
        egress: &egress,
    };
    let asks: Vec<&String> = quiet
        .iter()
        .filter(|url| decide_resolved(url, lists, &public).verdict.as_str() != "allow")
        .collect();
    assert_eq!(asks, Vec::<&String>::new());
}
