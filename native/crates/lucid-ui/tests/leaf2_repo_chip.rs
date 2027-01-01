// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the label cases of `desktop/repo_identity.test.ts` and `desktop/renderer/repo_chip.test.ts`.

use lucid_api::workspace::{GitProvider, RepoContext, RepoView};
use lucid_ui::repo_chip::{
    ChipVariant, chip_parts, hosted_repo, provider_label, push_label, push_slug, repo_details,
    repo_tooltip,
};
use serde_json::{Value, json};

fn merge(mut base: Value, over: Value) -> Value {
    let Value::Object(over) = over else {
        panic!("object")
    };
    for (k, v) in over {
        base[k] = v;
    }
    base
}

fn push(over: Value) -> Value {
    merge(
        json!({"remote": "origin", "branch": "main", "host": "github.com", "provider": "github",
               "owner": "acme", "repo": "demo", "webUrl": "https://github.com/acme/demo"}),
        over,
    )
}

fn view_json(over: Value) -> Value {
    merge(
        json!({"root": "/r/demo", "name": "demo", "branch": "main", "head": "abc1234",
               "worktree": false, "remotes": 1, "push": push(json!({}))}),
        over,
    )
}

fn view(over: Value) -> RepoView {
    serde_json::from_value(view_json(over)).expect("view")
}

fn context(over: Value) -> RepoContext {
    serde_json::from_value(merge(
        json!({"cwd": "/r/demo", "repo": view_json(json!({})), "source": "activity", "others": []}),
        over,
    ))
    .expect("context")
}

#[test]
fn provider_names() {
    let got = [
        GitProvider::Github,
        GitProvider::Gitlab,
        GitProvider::Azure,
        GitProvider::Bitbucket,
        GitProvider::Other,
    ]
    .map(provider_label);
    assert_eq!(
        got,
        ["GitHub", "GitLab", "Azure DevOps", "Bitbucket", "Git"]
    );
}

#[test]
fn slug_with_and_without_owner() {
    let v = view(json!({}));
    assert_eq!(push_slug(v.push.as_ref().expect("push")), "acme/demo");
    let v = view(json!({"push": push(json!({"owner": ""}))}));
    assert_eq!(push_slug(v.push.as_ref().expect("push")), "demo");
}

#[test]
fn push_labels() {
    assert_eq!(push_label(&view(json!({}))), "GitHub acme/demo (main)");
    let v =
        view(json!({"push": push(json!({"provider": "other", "host": "git.corp", "branch": ""}))}));
    assert_eq!(push_label(&v), "git.corp acme/demo");
    let v = view(
        json!({"push": push(json!({"remote": "mirror", "host": "", "provider": "other", "owner": "", "repo": "app", "webUrl": ""}))}),
    );
    assert_eq!(push_label(&v), "mirror, a folder on disk (main)");
}

#[test]
fn no_remote_reads_differently_from_no_target() {
    let v = view(json!({"push": null, "remotes": 0}));
    assert_eq!(push_label(&v), "Local only: no remote");
    let v = view(json!({"push": null, "remotes": 2}));
    assert_eq!(push_label(&v), "No push target for this branch");
}

#[test]
fn only_a_hosted_repo_shows() {
    assert_eq!(hosted_repo(None), None);
    assert_eq!(hosted_repo(Some(&context(json!({"repo": null})))), None);
    let local = context(json!({"repo": view_json(json!({"push": push(json!({"host": ""}))}))}));
    assert_eq!(hosted_repo(Some(&local)), None);
    let c = context(json!({}));
    assert_eq!(hosted_repo(Some(&c)), c.repo.as_ref());
}

#[test]
fn chip_variants() {
    let v = view(json!({}));
    let full = chip_parts(&v, ChipVariant::Full);
    assert_eq!(
        (
            full.name.as_deref(),
            full.branch.as_deref(),
            full.push.as_deref()
        ),
        (Some("demo"), Some("main"), Some("acme/demo"))
    );
    let compact = chip_parts(&v, ChipVariant::Compact);
    assert_eq!(
        (
            compact.name.as_deref(),
            compact.branch.as_deref(),
            compact.push
        ),
        (Some("demo"), Some("main"), None)
    );
    let p = chip_parts(&v, ChipVariant::Push);
    assert_eq!(
        (p.name, p.branch.as_deref(), p.push.as_deref()),
        (None, Some("main"), Some("acme/demo"))
    );
}

#[test]
fn detached_and_other_host_chip() {
    let v =
        view(json!({"branch": "", "push": push(json!({"provider": "other", "host": "git.corp"}))}));
    let parts = chip_parts(&v, ChipVariant::Full);
    assert_eq!(parts.branch.as_deref(), Some("@abc1234"));
    assert_eq!(parts.push.as_deref(), Some("git.corp acme/demo"));
    let v = view(json!({"branch": "", "head": ""}));
    assert_eq!(chip_parts(&v, ChipVariant::Full).branch, None);
}

#[test]
fn tooltip_lists_every_fact() {
    let c = context(json!({}));
    let tip = repo_tooltip(&view(json!({})), &c);
    assert_eq!(tip.title, "demo");
    assert_eq!(
        tip.body,
        "/r/demo\nBranch: main\nPushes to: GitHub acme/demo (main)\nhttps://github.com/acme/demo\nKnown from the files this session changed"
    );
}

#[test]
fn tooltip_worktree_folder_others_and_no_pipes() {
    let c = context(
        json!({"cwd": "/w|x", "source": "folder", "others": [view_json(json!({"name": "a"})), view_json(json!({"name": "b"}))]}),
    );
    let v = view(
        json!({"worktree": true, "branch": "", "push": push(json!({"webUrl": "", "branch": ""}))}),
    );
    let tip = repo_tooltip(&v, &c);
    assert_eq!(tip.title, "demo (worktree)");
    assert_eq!(
        tip.body,
        "/r/demo\nBranch: detached at abc1234\nPushes to: GitHub acme/demo\nFrom the session's folder\nSession folder: /w/x\nAlso touched: a, b"
    );
    let tip = repo_tooltip(
        &view(json!({"branch": "", "head": ""})),
        &context(json!({})),
    );
    assert!(tip.body.contains("Branch: no commits yet"), "{}", tip.body);
}

#[test]
fn details_of_a_hosted_repo() {
    let d = repo_details(&view(json!({})), &context(json!({})), "Main");
    assert_eq!(
        (
            d.name.as_str(),
            d.worktree,
            d.subject.as_str(),
            d.folder.as_str(),
            d.branch.as_str()
        ),
        ("demo", false, "Main", "/r/demo", "main")
    );
    assert_eq!(d.pushes_to, "GitHub acme/demo (main)");
    assert_eq!(d.remote.as_deref(), Some("origin on GitHub"));
    assert_eq!(
        d.note,
        "Known from the files this session changed or ran commands in."
    );
    assert_eq!(d.also_changed, None);
    let open = d.open.expect("open");
    assert_eq!(
        (open.url.as_str(), open.label.as_str()),
        ("https://github.com/acme/demo", "Open acme/demo")
    );
}

#[test]
fn details_from_the_folder() {
    let c = context(
        json!({"cwd": "/home/x", "source": "folder", "others": [view_json(json!({"name": "a"}))]}),
    );
    let v = view(
        json!({"branch": "", "push": push(json!({"provider": "other", "host": "git.corp", "webUrl": ""}))}),
    );
    let d = repo_details(&v, &c, "agent y");
    assert_eq!(d.branch, "detached at abc1234");
    assert_eq!(d.remote.as_deref(), Some("origin on git.corp"));
    assert_eq!(
        d.note,
        "From the session's folder; it updates once the session changes a file. Session folder: /home/x."
    );
    assert_eq!(d.also_changed.as_deref(), Some("a"));
    assert_eq!(d.open, None);
}
