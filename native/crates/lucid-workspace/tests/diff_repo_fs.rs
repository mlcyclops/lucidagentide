// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_repo_fs.json (from diff/cases_repo_fs.ts, the original desktop/repo_fs.ts)
// through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::{Tmp, replay};
use lucid_workspace::repo_fs::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_repo_fs.json");

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

#[test]
fn diff_repo_fs_parse_git_config() {
    replay(FIXTURE, "parse_git_config", 20, |i| {
        let entries = parse_git_config(st(i));
        let plain: Vec<Value> = entries
            .iter()
            .map(|e| json!({"section": e.section, "sub": e.sub, "name": e.name, "value": e.value}))
            .collect();
        json!({"entries": plain, "z": push_config_z(&entries)})
    });
}

#[test]
fn diff_repo_fs_push_url_of() {
    replay(FIXTURE, "push_url_of", 10, |i| {
        json!(push_url_of(&parse_git_config(st(i)), "o"))
    });
}

#[test]
fn diff_repo_fs_read_repo_view() {
    replay(FIXTURE, "read_repo_view", 20, |i| {
        let t = Tmp::new("fsdiff");
        for (rel, body) in i["files"].as_object().expect("files") {
            t.write(rel, st(body));
        }
        let mut globals = Vec::new();
        if let Some(global) = i["global"].as_str() {
            t.write("global", global);
            globals.push(t.path().join("global"));
        }
        let at = st(&i["at"]);
        let root = if at.is_empty() {
            t.path().to_path_buf()
        } else {
            t.path().join(at)
        };
        let Some(mut view) = read_repo_view(&root, &globals) else {
            return Value::Null;
        };
        "<ROOT>".clone_into(&mut view.root);
        if at.is_empty() {
            "<NAME>".clone_into(&mut view.name);
        }
        json!(view)
    });
}
