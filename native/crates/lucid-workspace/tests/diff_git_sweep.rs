// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_git_sweep.json (from diff/cases_git_sweep.ts, the original
// desktop/git_sweep.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::replay;
use lucid_workspace::git_sweep::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_git_sweep.json");

fn text(v: &Value) -> String {
    v.as_str().expect("string").to_owned()
}

fn owner(v: &Value) -> Option<Owner> {
    (!v.is_null()).then(|| Owner {
        id: text(&v["id"]),
        name: text(&v["name"]),
    })
}

#[test]
fn diff_git_sweep_git_sweeps() {
    replay(FIXTURE, "parses", 4000, |i| {
        serde_json::to_value(git_sweeps(i.as_str().expect("command"))).expect("sweeps")
    });
}

#[test]
fn diff_git_sweep_sweep_decision() {
    replay(FIXTURE, "decisions", 300, |i| {
        let dirty: Vec<DirtyFile> = i["dirty"]
            .as_array()
            .expect("dirty")
            .iter()
            .map(|d| DirtyFile {
                path: text(&d["path"]),
                owner: owner(&d["owner"]),
            })
            .collect();
        let sweeps = if i["sweeps"] == 0 {
            Vec::new()
        } else {
            git_sweeps("git add -A; git stash")
        };
        json!(sweep_decision(
            &sweeps,
            &owner(&i["me"]).expect("me"),
            &dirty
        ))
    });
}
