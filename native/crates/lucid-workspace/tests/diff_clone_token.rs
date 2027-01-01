// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_clone_token.json (from diff/cases_clone_token.ts, the source PORTING.md
// names for ADR-0846) through the Rust port, `patHost` first.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::collections::BTreeMap;

use common::replay;
use lucid_base::git_url::{host_from_label, parse_git_remote, token_host};
use lucid_workspace::clone_token::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_clone_token.json");

fn text(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn map(v: &Value) -> BTreeMap<String, String> {
    v.as_object()
        .expect("object")
        .iter()
        .map(|(k, v)| (k.clone(), text(v).to_owned()))
        .collect()
}

#[test]
fn diff_clone_token_pat_host() {
    replay(FIXTURE, "patHost", 1000, |i| {
        let url = text(&i["url"]);
        let typed = typed_clone_token(url, i["pat"].as_str(), i["patHost"].as_str());
        let remote = parse_git_remote(url).map(|r| {
            json!({ "host": r.host, "scheme": r.scheme.as_str(), "repo": r.repo, "owner": r.owner })
        });
        json!({
            "tokenHost": token_host(url),
            "remote": remote,
            "typed": { "token": typed.token, "refuse": typed.refuse, "note": typed.note },
            "general": general_token_host(url),
        })
    });
}

#[test]
fn diff_clone_token_which_token_the_environment_gives() {
    replay(FIXTURE, "chosen", 1000, |i| {
        let url = text(&i["url"]);
        let env = map(&i["env"]);
        json!({
            "token": host_token_for_url(url, &env),
            "resolved": resolve_clone_token(url, i["given"].as_str(), &env),
            "note": saved_token_note(url, &env),
        })
    });
}

#[test]
fn diff_clone_token_clone_command() {
    replay(FIXTURE, "commands", 300, |i| {
        let login = i["token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(Login::token);
        let (argv, env) = clone_command(text(&i["url"]), "/dst", login.as_ref(), &map(&i["base"]));
        json!({ "argv": argv, "env": env })
    });
}

#[test]
fn diff_clone_token_labels_hints_and_redirects() {
    replay(FIXTURE, "texts", 60, |i| {
        let said = text(&i["text"]);
        match text(&i["kind"]) {
            "label" => json!(host_from_label(said).unwrap_or_default()),
            "hint" => json!(clone_error_hint(said, i["had"] == true, i["ssh"] == true)),
            _ => json!(git_saw_redirect(said)),
        }
    });
}
