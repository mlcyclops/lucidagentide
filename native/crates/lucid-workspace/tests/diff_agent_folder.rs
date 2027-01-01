// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_agent_folder.json (from diff/cases_agent_folder.ts, the original
// desktop/agent_folder.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::time::UNIX_EPOCH;

use common::replay;
use lucid_workspace::agent_folder::*;
use lucid_workspace::path_rules::PathRules;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_agent_folder.json");

fn text(v: &Value) -> &str {
    v.as_str().expect("string")
}
fn rules(v: &Value) -> PathRules {
    if v["win"] == true {
        PathRules::Windows
    } else {
        PathRules::Posix
    }
}
fn spellings_of(i: &Value) -> Vec<Spelling> {
    path_spellings(text(&i["from"]), text(&i["to"]), text(&i["home"]), rules(i))
}

#[test]
fn diff_agent_folder_same_path_key_within_and_rebase() {
    replay(FIXTURE, "keys", 40, |i| {
        json!(same_path_key(text(&i["p"]), rules(i)))
    });
    replay(FIXTURE, "inside", 300, |i| {
        json!(within(text(&i["child"]), text(&i["parent"]), rules(i)))
    });
    replay(FIXTURE, "rebased", 300, |i| {
        json!(rebase(
            text(&i["p"]),
            text(&i["from"]),
            text(&i["to"]),
            rules(i)
        ))
    });
}

#[test]
fn diff_agent_folder_path_spellings_and_repoint_text() {
    replay(FIXTURE, "spellings", 160, |i| {
        spellings_of(i)
            .into_iter()
            .map(|s| json!({ "find": s.find, "put": s.put }))
            .collect()
    });
    replay(FIXTURE, "repoints", 700, |i| {
        json!(repoint_text(text(&i["text"]), &spellings_of(i), rules(i)))
    });
}

#[test]
fn diff_agent_folder_is_agent_file_and_tree_diff() {
    replay(FIXTURE, "agent_files", 400, |i| {
        json!(is_agent_file(text(i)))
    });
    let tree = |v: &Value| -> Vec<TreeEntry> {
        v.as_array()
            .expect("tree")
            .iter()
            .map(|e| TreeEntry {
                node: Node::default(),
                rel: text(&e["rel"]).to_owned(),
                kind: match text(&e["kind"]) {
                    "dir" => EntryKind::Dir,
                    "file" => EntryKind::File,
                    _ => EntryKind::Link,
                },
                size: e["size"].as_u64().expect("size"),
                accessed: UNIX_EPOCH,
                modified: UNIX_EPOCH,
            })
            .collect()
    };
    replay(FIXTURE, "diffs", 300, |i| {
        json!(tree_diff(&tree(&i["a"]), &tree(&i["b"])))
    });
}

#[derive(Clone)]
struct Job(Value);
impl FolderJob for Job {
    fn cwd(&self) -> &str {
        text(&self.0["target"]["cwd"])
    }
    fn move_to(&mut self, cwd: String) {
        let target = self.0["target"].as_object_mut().expect("target");
        target.remove("laneId");
        target.insert("cwd".to_owned(), cwd.into());
    }
}

#[test]
fn diff_agent_folder_repoint_state() {
    replay(FIXTURE, "states", 250, |i| {
        let s = &i["s"];
        let list = |k: &str| {
            s[k].as_array()
                .map(|a| a.iter().map(|p| text(p).to_owned()).collect())
        };
        let mut state = FolderState::default();
        state.workspace = s["workspace"].as_str().map(str::to_owned);
        state.recent_workspaces = list("recentWorkspaces");
        state.report_repos = list("reportRepos");
        state.workspace_setup_asked = s["workspaceSetupAsked"].as_object().cloned();
        let jobs: Vec<Job> = i["jobs"]
            .as_array()
            .expect("jobs")
            .iter()
            .cloned()
            .map(Job)
            .collect();
        let origin = if i["gone"] == true {
            Origin::Gone
        } else {
            Origin::Here
        };
        let mode = text(&i["mode"]).parse().expect("mode");
        let out = repoint_state(
            &state,
            &jobs,
            r"C:\work\app",
            text(&i["to"]),
            mode,
            origin,
            PathRules::Windows,
            &|_| None,
        );
        json!({
            "settings": out.settings,
            "jobs": out.jobs.into_iter().map(|j| j.0).collect::<Vec<_>>(),
            "mainMoved": out.main_moved,
            "jobsMoved": out.jobs_moved,
        })
    });
}

#[test]
fn diff_agent_folder_unsafe_folder() {
    replay(FIXTURE, "unsafe", 18, |i| {
        let home = "/nxh/me";
        let places = Places {
            rules: PathRules::Posix,
            home: home.to_owned(),
            temp: text(&i["temp"]).to_owned(),
            clones: "/nxh/me/.omp/lucid-workspaces".to_owned(),
            protect: [home, "/nxh/me/.omp", "/nxh/me/.lucid", "/nxu", "/nxv"]
                .map(str::to_owned)
                .to_vec(),
        };
        json!(unsafe_folder(text(&i["p"]), &places))
    });
}
