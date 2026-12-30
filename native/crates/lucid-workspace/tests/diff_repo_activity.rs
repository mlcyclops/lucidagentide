// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_repo_activity.json (from diff/cases_repo_activity.ts, the original
// harness/brief/repo_activity.ts) through the Rust port. One rule differs, see `refused_here`.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::replay;
use lucid_workspace::repo_activity::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_repo_activity.json");

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}

fn status(v: &Value) -> PrStatus {
    match v.as_str().expect("status") {
        "ok" => PrStatus::Ok,
        "skipped-off" => PrStatus::SkippedOff,
        "skipped-nonhub" => PrStatus::SkippedNonhub,
        "skipped-unauthed" => PrStatus::SkippedUnauthed,
        _ => PrStatus::Error,
    }
}

fn raw(v: &Value) -> RepoRaw {
    RepoRaw {
        label: text(&v["label"]),
        path: text(&v["path"]),
        remote_url: text(&v["remoteUrl"]),
        fetch_ok: v["fetchOk"] == true,
        fetch_reason: v["fetchReason"].as_str().map(str::to_owned),
        branch_logs: list(&v["branchLogs"])
            .iter()
            .map(|b| BranchLog {
                branch: text(&b["branch"]),
                remote: b["remote"] == true,
                log: text(&b["log"]),
            })
            .collect(),
        numstat: text(&v["numstat"]),
        name_status: text(&v["nameStatus"]),
        pr_json: v["prJson"].as_str().map(str::to_owned),
        pr_status: status(&v["prStatus"]),
        not_read: v["notRead"].as_str().map(str::to_owned),
        gaps: v["gaps"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| RepoGap {
                what: match g["what"].as_str().expect("what") {
                    "branches" => GapKind::Branches,
                    "log" => GapKind::Log,
                    _ => GapKind::Diff,
                },
                text: text(&g["text"]),
            })
            .collect(),
    }
}

fn built(i: &Value) -> Vec<RepoActivity> {
    list(i)
        .iter()
        .map(|v| build_repo_activity(&raw(v)))
        .collect()
}

fn item(v: &Value) -> UpdateItem {
    UpdateItem {
        title: text(&v["title"]),
        detail: v["detail"].as_str().map(str::to_owned),
        source: text(&v["source"]),
    }
}

#[test]
fn diff_repo_activity_remote_urls_and_clean() {
    replay(FIXTURE, "remotes", 400, |i| {
        json!(parse_remote_url(i.as_str().expect("url")))
    });
    replay(FIXTURE, "cleans", 500, |i| {
        let max = usize::try_from(i["max"].as_u64().expect("max")).expect("max");
        json!(clean(&text(&i["s"]), max))
    });
    replay(FIXTURE, "codes", 500, |i| {
        let max = usize::try_from(i["max"].as_u64().expect("max")).expect("max");
        json!(clean_code(&text(&i["s"]), max))
    });
}

/// Rust neither shows nor fetches an address with an `@` after its host, a web address's query
/// included, or an ssh one with a `?` or `#` there. `theirs` is the recorded TypeScript answer.
fn refused_here(input: &str, theirs: &Value) -> bool {
    let shown = theirs["shown"].as_str().expect("shown");
    let Some((scheme, rest)) = shown.split_once("://") else {
        return false;
    };
    let path = rest.split_once('/').map_or("", |(_, path)| path);
    match scheme {
        "ssh" => path.contains(['@', '?', '#']),
        "http" | "https" => {
            path.contains('@')
                || input
                    .split_once(['?', '#'])
                    .is_some_and(|(_, query)| query.contains('@'))
        }
        _ => false,
    }
}

#[test]
fn diff_repo_activity_addresses_and_reasons() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    let cases = list(&fixture["addresses"]);
    assert!(cases.len() >= 1200, "addresses: only {} cases", cases.len());
    let hidden = json!({ "shown": "(address not shown)", "address": null });
    let mut refused = 0;
    for case in cases {
        let input = case["in"].as_str().expect("url");
        let got = json!(remote_address(input));
        if refused_here(input, &case["out"]) {
            refused += 1;
            assert_eq!(got, hidden, "{input}");
        } else {
            assert_eq!(got, case["out"], "{input}");
        }
        let shown = got["shown"].as_str().expect("shown");
        assert!(!shown.contains(['@', '?', '#']), "{input}: {shown}");
    }
    assert!(refused > 0, "no case reaches the Rust rule");
    replay(FIXTURE, "reasons", 800, |i| {
        json!(plain_reason(&text(&i["err"]), &text(&i["shown"])))
    });
}

#[test]
fn diff_repo_activity_commits_and_prs() {
    replay(FIXTURE, "commits", 150, |i| {
        json!(parse_commits(i.as_str().expect("log")))
    });
    replay(FIXTURE, "prs", 250, |i| json!(parse_pr_json(i.as_str())));
}

#[test]
fn diff_repo_activity_build_render_and_fold() {
    replay(FIXTURE, "builds", 150, |i| {
        json!(build_repo_activity(&raw(i)))
    });
    replay(FIXTURE, "annexes", 150, |i| {
        let options = AnnexOptions {
            per_branch: usize::try_from(i["perBranch"].as_u64().expect("n")).expect("n"),
            period_days: i["periodDays"].as_u64().and_then(|d| u32::try_from(d).ok()),
        };
        json!(render_repo_activity_annex(&built(&i["raws"]), options))
    });
    replay(FIXTURE, "folds", 150, |i| {
        let u = &i["update"];
        let items = |k: &str| list(&u[k]).iter().map(item).collect();
        let mut update = EngineeringUpdate::default();
        update.label = text(&u["label"]);
        update.recently_shipped = items("recentlyShipped");
        update.upcoming_decisions = items("upcomingDecisions");
        let per_repo = usize::try_from(i["perRepo"].as_u64().expect("n")).expect("n");
        json!(fold_activity(&update, &built(&i["raws"]), 7, per_repo))
    });
}
