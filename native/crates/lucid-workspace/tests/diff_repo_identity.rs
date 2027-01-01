// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_repo_identity.json (from diff/cases_repo_identity.ts, the original
// desktop/repo_identity.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::replay;
use lucid_base::git_url::GitProvider;
use lucid_workspace::repo_identity::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_repo_identity.json");

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn provider(v: &Value) -> GitProvider {
    match st(v) {
        "github" => GitProvider::Github,
        "gitlab" => GitProvider::Gitlab,
        "azure" => GitProvider::Azure,
        "bitbucket" => GitProvider::Bitbucket,
        _ => GitProvider::Other,
    }
}

fn view(v: &Value) -> RepoView {
    let push = v["push"].as_object().map(|p| RepoPush {
        remote: st(&p["remote"]).into(),
        branch: st(&p["branch"]).into(),
        host: st(&p["host"]).into(),
        provider: provider(&p["provider"]),
        owner: st(&p["owner"]).into(),
        repo: st(&p["repo"]).into(),
        web_url: st(&p["webUrl"]).into(),
    });
    RepoView {
        root: st(&v["root"]).into(),
        name: st(&v["name"]).into(),
        branch: st(&v["branch"]).into(),
        head: st(&v["head"]).into(),
        worktree: v["worktree"] == json!(true),
        remotes: usize::try_from(v["remotes"].as_u64().expect("remotes")).expect("fits"),
        push,
    }
}

fn plain(c: &PushConfig) -> Value {
    let drop_unset = |pairs: &[(&str, &Option<String>)]| {
        Value::Object(
            pairs
                .iter()
                .filter_map(|(k, v)| Some(((*k).to_owned(), json!(v.as_ref()?))))
                .collect(),
        )
    };
    let remotes: Vec<Value> = c
        .remotes
        .iter()
        .map(|(n, r)| json!([n, drop_unset(&[("url", &r.url), ("pushUrl", &r.push_url)])]))
        .collect();
    let branches: Vec<Value> = c
        .branches
        .iter()
        .map(|(n, b)| {
            let fields = drop_unset(&[
                ("remote", &b.remote),
                ("pushRemote", &b.push_remote),
                ("merge", &b.merge),
            ]);
            json!([n, fields])
        })
        .collect();
    json!({"remotes": remotes, "branches": branches, "pushDefault": c.push_default, "pushMode": c.push_mode})
}

#[test]
fn diff_repo_identity_parse_git_config_z() {
    replay(FIXTURE, "parse_git_config_z", 8, |i| {
        plain(&parse_git_config_z(st(i)))
    });
}

#[test]
fn diff_repo_identity_push_target() {
    replay(FIXTURE, "push_target", 40, |i| {
        json!(push_target(
            &parse_git_config_z(st(&i["config"])),
            st(&i["branch"])
        ))
    });
}

#[test]
fn diff_repo_identity_push_from() {
    replay(FIXTURE, "push_from", 20, |i| {
        json!(push_from("origin", "main", st(i)))
    });
}

#[test]
fn diff_repo_identity_web_url_for() {
    replay(FIXTURE, "web_url_for", 100, |i| {
        json!(web_url_for(
            st(&i["host"]),
            provider(&i["provider"]),
            st(&i["owner"]),
            st(&i["repo"])
        ))
    });
}

#[test]
fn diff_repo_identity_labels() {
    replay(FIXTURE, "labels", 20, |i| {
        let v = view(&i["view"]);
        let c = &i["ctx"];
        let ctx = RepoContext {
            cwd: st(&c["cwd"]).into(),
            repo: c["repo"].is_object().then(|| view(&c["repo"])),
            source: Some(if c["source"] == json!("activity") {
                RepoSource::Activity
            } else {
                RepoSource::Folder
            }),
            others: c["others"]
                .as_array()
                .expect("others")
                .iter()
                .map(view)
                .collect(),
        };
        let tip = repo_tooltip(&v, &ctx);
        json!({
            "label": push_label(&v),
            "chip": repo_chip(&v),
            "hosted": hosted_repo(Some(&ctx)).is_some(),
            "tooltip": {"title": tip.title, "body": tip.body},
        })
    });
}

#[test]
fn diff_repo_identity_clean_tool_path() {
    replay(FIXTURE, "clean_tool_path", 50, |i| {
        json!(clean_tool_path(st(i)))
    });
}

#[test]
fn diff_repo_identity_command_dir() {
    replay(FIXTURE, "command_dir", 20, |i| json!(command_dir(st(i))));
}

#[test]
fn diff_repo_identity_tool_call_touches() {
    replay(FIXTURE, "tool_call_touches", 15, |i| {
        json!(tool_call_touches(i))
    });
}
