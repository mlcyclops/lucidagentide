// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Replays `fixtures/diff_host_git.json` (from `diff/cases_host_git.ts`, the source `PORTING.md` names for
//! `desktop/host_git.ts`) through the Rust port. The fixture was made on Linux.
#![cfg(unix)]
mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::replay;
use lucid_workspace::host_git::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_host_git.json");

fn text(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn list(v: &Value) -> Vec<&str> {
    v.as_array().expect("list").iter().map(text).collect()
}

fn map(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .expect("object")
        .iter()
        .map(|(k, v)| (k.clone(), text(v).to_owned()))
        .collect()
}

fn pairs(v: &Value) -> Vec<(&str, &str)> {
    v.as_object()
        .expect("object")
        .iter()
        .map(|(k, v)| (k.as_str(), text(v)))
        .collect()
}

/// The provider names Settings gave the generator.
fn own_names() -> Vec<String> {
    let all: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    list(&all["names"][0]["out"])
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn diff_host_git_arguments_and_environment_on_the_users_repository() {
    replay(FIXTURE, "user", 500, |i| {
        let names: Vec<String> = list(&i["providerNames"])
            .into_iter()
            .map(str::to_owned)
            .collect();
        let args = list(&i["args"]);
        let extra = pairs(&i["extra"]);
        let options = HostOptions {
            repo_hooks: i["repoHooks"] == true,
            lazy_fetch: i["lazyFetch"] == true,
            env: &extra,
            ..HostOptions::default()
        };
        let (full, env) = user_call(
            &map(&i["env"]),
            &names,
            "/dev/null",
            "<ROOT>/repo",
            ("<ROOT>/repo/.git", "<ROOT>/repo/.git", "<ROOT>/repo"),
            &args,
            &options,
        );
        json!({ "argv": full, "env": env })
    });
}

#[test]
fn diff_host_git_arguments_and_environment_on_lucids_own_repository() {
    let names = own_names();
    replay(FIXTURE, "own", 500, |i| {
        let args = list(&i["args"]);
        let extra = pairs(&i["extra"]);
        let options = OwnOptions {
            timeout: i["timeoutMs"].as_u64().map(Duration::from_millis),
            objects: i["objects"].as_str(),
            network: i["network"]["ssh"].as_str(),
            env: &extra,
            ..OwnOptions::default()
        };
        let (full, env) = own_call(
            &map(&i["env"]),
            &names,
            "/dev/null",
            text(&i["gitDir"]),
            &args,
            &options,
        );
        json!({ "argv": full, "env": env })
    });
}

#[test]
fn diff_host_git_the_ssh_command_never_asks() {
    replay(FIXTURE, "ssh", 300, |i| json!(batch_ssh(text(i))));
}

#[test]
fn diff_host_git_refused_config_key() {
    replay(FIXTURE, "refused", 400, |i| {
        json!(host_refused_config_key(
            &list(&i["keys"]),
            i["repoHooks"] == true
        ))
    });
}
