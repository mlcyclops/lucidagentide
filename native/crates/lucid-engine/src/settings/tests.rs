// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the group does that no answer of the TypeScript engine shows.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::differential::{Begin, Lucid};
use super::{Answer, SettingsGroup};

/// The answer to a request, as JSON.
fn ask(group: &SettingsGroup, method: &str, path: &str, body: &Value) -> Value {
    let route = SettingsGroup::route(method, path).expect("a route of the group");
    match group.answer(route, method, body.to_string().as_bytes()) {
        Answer::Json(body) => serde_json::from_slice(&body).expect("JSON"),
        Answer::Status(status, body) => panic!("{status} {body}"),
    }
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set");
}

#[test]
fn a_setting_that_cannot_be_saved_is_not_said_to_be() {
    let begin = Begin {
        settings: json!({ "username": "Ann", "apiKeys": "kept" }),
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, _) = lucid.group(&begin);
    let name = |group: &SettingsGroup| {
        let answer = ask(group, "GET", "/api/settings", &Value::Null);
        answer["data"]["username"].clone()
    };
    assert_eq!(name(&group), "Ann", "it reads");
    let before = fs::read(lucid.settings()).expect("there");
    let folder = lucid.home().join(".omp");
    mode(&folder, 0o555);
    let answer = ask(
        &group,
        "POST",
        "/api/settings",
        &json!({ "username": "Bob" }),
    );
    mode(&folder, 0o755);
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().expect("an error");
    assert!(error.starts_with("Nothing was saved"), "{error}");
    assert!(!error.contains('/'), "no path in {error}");
    let after = fs::read(lucid.settings()).expect("there");
    assert_eq!(after, before, "the old file is whole");
    assert_eq!(name(&group), "Ann", "what counts is what is stored");
}

#[test]
fn the_agent_starts_again_when_what_it_gets_changed() {
    let begin = Begin {
        settings: json!({ "lastModel": "x/y", "judgeFailures": { "x/y": { "failures": 2 } } }),
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, agent) = lucid.group(&begin);
    let mut before = 0;
    for (path, body, times) in [
        ("/api/codegraph/agent", json!({ "enabled": false }), 1),
        ("/api/judgment", json!({ "mode": "chat-model" }), 0),
        ("/api/judgment/bans/reset", json!({}), 1),
        ("/api/judgment/bans/reset", json!({}), 0),
        ("/api/per-call-model", json!({ "setting": "on" }), 1),
        ("/api/per-call-model", json!({ "setting": "on" }), 0),
        ("/api/per-call-model", json!({ "setting": "off" }), 1),
        ("/api/settings", json!({ "username": "Bob" }), 0),
    ] {
        ask(&group, "POST", path, &body);
        let now = agent.restarts.load(Ordering::Relaxed);
        assert_eq!(now - before, times, "{path} {body}");
        before = now;
    }
}
