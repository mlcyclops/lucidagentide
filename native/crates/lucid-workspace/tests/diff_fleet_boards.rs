// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Replays fixtures/diff_fleet_boards.json (from diff/cases_fleet_boards.ts, the original
// desktop/fleet_boards.ts) through the Rust port.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::{Tmp, replay};
use lucid_workspace::fleet_boards::*;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/diff_fleet_boards.json");

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn apply(s: &Boards, step: &Value) -> Result<Boards, BoardsError> {
    let (id, name) = (st(&step["id"]), st(&step["name"]));
    let keys: Vec<&str> = step["keys"]
        .as_array()
        .expect("keys")
        .iter()
        .map(st)
        .collect();
    match st(&step["op"]) {
        "create" => create_board(s, name),
        "rename" => rename_board(s, id, name),
        "remove" => remove_board(s, id),
        "move" => move_board(s, id, step["to"].as_f64().expect("to")),
        "add" => add_agents(s, id, &keys),
        "drop" => drop_agents(s, id, &keys),
        "layout" => set_layout(s, id, st(&step["layout"]), step["focus"].as_str()),
        _ => Ok(prune_boards(s, &keys)),
    }
}

#[test]
fn diff_fleet_boards_operation_scripts() {
    replay(FIXTURE, "scripts", 150, |i| {
        let mut s = Boards::default();
        let errors: Vec<Option<String>> = i
            .as_array()
            .expect("steps")
            .iter()
            .map(|step| match apply(&s, step) {
                Ok(next) => {
                    s = next;
                    None
                }
                Err(e) => Some(e.to_string()),
            })
            .collect();
        let file = serde_json::to_string_pretty(&s).expect("serializes");
        json!({"errors": errors, "file": file})
    });
}

#[test]
fn diff_fleet_boards_parse_boards() {
    replay(FIXTURE, "parse_boards", 15, |i| {
        json!(parse_boards(&serde_json::from_str(st(i)).expect("json")))
    });
}

#[test]
fn diff_fleet_boards_request_bodies() {
    replay(FIXTURE, "agents_body", 15, |i| match parse_agents_body(i) {
        Ok(b) => json!({"ok": true, "value": {"id": b.id, "add": b.add, "drop": b.drop}}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    });
    replay(FIXTURE, "prune_body", 15, |i| match parse_prune_body(i) {
        Ok(live) => json!({"ok": true, "value": {"live": live}}),
        Err(e) => json!({"ok": false, "error": e.to_string()}),
    });
}

#[test]
fn diff_fleet_boards_written_bytes() {
    replay(FIXTURE, "written", 1, |i| {
        let dir = Tmp::new("boardsdiff");
        dir.write(
            BOARDS_FILE,
            "{\"v\":1,\"boards\":[{\"id\":\"b3\",\"name\":\"q\\\"\\u00e9 \u{1F600}\",\"agents\":[],\"layout\":\"side\"}]}",
        );
        BoardsStore::open(dir.path())
            .update(|s| create_board(s, st(i)))
            .expect("update");
        json!(dir.read(BOARDS_FILE))
    });
}
