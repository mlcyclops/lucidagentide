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
pub(super) fn ask(group: &SettingsGroup, method: &str, path: &str, body: &Value) -> Value {
    let route = SettingsGroup::route(method, path).expect("a route of the group");
    let body = body.to_string();
    let asked = super::Asked {
        method,
        path,
        vault_nonce: None,
        vault_auth: None,
        body: body.as_bytes(),
    };
    match group.answer(route, &asked) {
        Answer::Json(body) | Answer::Vault(_, body, _) => {
            serde_json::from_slice(&body).expect("JSON")
        }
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

#[test]
fn the_key_of_a_provider_goes_with_it() {
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let names = || -> Vec<_> {
        group
            .vault
            .list()
            .into_iter()
            .map(|e| e.reference)
            .collect()
    };
    let save = |vault_ref: Option<&str>| {
        let mut provider = json!({
            "id": "p", "name": "P", "ompProvider": "p", "baseUrl": "https://a.example/v1",
            "api": "openai-completions", "authKind": "bearer", "zone": "external",
            "models": [{ "id": "m" }],
        });
        match vault_ref {
            Some(name) => provider["vaultRef"] = json!(name),
            None => provider["authKind"] = json!("none"),
        }
        let body = json!({ "provider": provider, "confirmOrigin": "https://a.example", "confirmVaultRef": vault_ref });
        ask(&group, "POST", "/api/local-providers", &body)
    };
    let store = |name: &str| {
        let body = json!({ "ref": name, "value": "made-up", "kind": "apikey" });
        assert_eq!(ask(&group, "POST", "/api/vault/put", &body)["ok"], true);
    };
    store("lpkey_p");
    store("lpkey_q");
    assert_eq!(asked.reloads.load(Ordering::Relaxed), 2);
    assert_eq!(save(Some("lpkey_p"))["ok"], true);
    assert_eq!(names(), ["lpkey_p", "lpkey_q"], "it is in use");
    assert_eq!(save(None)["ok"], true);
    assert_eq!(names(), ["lpkey_q"]);
    store("lpkey_p");
    let gone = ask(
        &group,
        "POST",
        "/api/local-providers/delete",
        &json!({ "id": "p" }),
    );
    assert_eq!(gone["ok"], true);
    assert_eq!(names(), ["lpkey_q"]);
}

#[test]
fn only_who_knows_the_vaults_token_gets_a_signed_answer() {
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, _) = lucid.group(&begin);
    let path = "/api/vault/main/list";
    let nonce = "0".repeat(64);
    for (vault_nonce, vault_auth) in [
        (None, None),
        (Some("0"), Some("0")),
        (Some(&*nonce), None),
        (Some(&*nonce), Some(&*nonce)),
        (Some("\u{e9}"), Some("\u{e9}")),
    ] {
        let route = SettingsGroup::route("GET", path).expect("a route of the group");
        let asked = super::Asked {
            method: "GET",
            path,
            vault_nonce,
            vault_auth,
            body: b"",
        };
        let refused = br#"{"ok":false,"error":"forbidden"}"#.to_vec();
        let expected = Answer::Vault(hyper::StatusCode::FORBIDDEN, refused, None);
        assert_eq!(group.answer(route, &asked), expected);
    }
}

#[test]
fn what_the_agent_starts_with_is_given_to_it_when_it_changes() {
    let begin = Begin {
        settings: json!({ "judgmentProvider": "typesafe" }),
        vault: true,
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let counts = || {
        let count = |n: &std::sync::atomic::AtomicUsize| n.load(Ordering::Relaxed);
        (count(&asked.reloads), count(&asked.restarts))
    };
    for (body, expected) in [
        (json!({ "limit": 5 }), (0, 0)),
        (json!({ "persona": "p" }), (1, 1)),
        (json!({ "persona": "p" }), (1, 1)),
        (json!({ "only": true }), (1, 2)),
        (json!({ "only": false, "datasets": ["a"] }), (2, 3)),
    ] {
        ask(&group, "POST", "/api/asksage", &body);
        assert_eq!(counts(), expected, "{body}");
    }
    let put = json!({ "ref": "embed", "value": "made-up", "kind": "apikey" });
    ask(&group, "POST", "/api/vault/put", &put);
    let endpoint = json!({ "config": { "baseUrl": "https://a.example", "model": "m", "authKind": "bearer", "vaultRef": "embed" } });
    let saved = ask(&group, "POST", "/api/embeddings-config", &endpoint);
    assert_eq!(saved["data"]["confirm"]["origin"], "https://a.example");
    let mut endpoint = endpoint;
    endpoint["confirmOrigin"] = json!("https://a.example");
    endpoint["confirmVaultRef"] = json!("embed");
    let saved = ask(&group, "POST", "/api/embeddings-config", &endpoint);
    assert_eq!(saved["data"]["active"], true);
    assert_eq!(
        counts(),
        (4, 3),
        "the engine that asks the endpoint gets its key"
    );
}

#[test]
fn a_saved_change_that_the_agent_does_not_have_says_so() {
    let begin = Begin::default();
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let save = json!({ "persona": "p" });
    let saved = ask(&group, "POST", "/api/asksage", &save);
    assert_eq!(saved.get("savedNote"), None);
    asked.behind.store(true, Ordering::Relaxed);
    let saved = ask(&group, "POST", "/api/asksage", &save);
    assert_eq!(saved["ok"], true);
    assert_eq!(saved["savedNote"], super::SAVED_NOTE);
    let read = ask(&group, "GET", "/api/asksage", &Value::Null);
    assert_eq!(read.get("savedNote"), None);
}

#[test]
fn the_older_settings_never_replace_a_file_that_is_there() {
    let lucid = Lucid::new(&Begin::default());
    let (old, new) = (lucid.home().join("old.json"), lucid.settings());
    fs::write(&old, r#"{"username":"Ann"}"#).expect("written");
    assert!(super::copy_new(&old, &new).expect("copied"));
    let kept = fs::metadata(&new).expect("there").permissions().mode();
    assert_eq!(kept & 0o777, 0o600);
    fs::write(&old, r#"{"username":"Eve"}"#).expect("written");
    assert!(!super::copy_new(&old, &new).expect("left"));
    super::start_from(&old, &new).expect("left");
    let there = fs::read_to_string(&new).expect("there");
    assert_eq!(there, r#"{"username":"Ann"}"#);
}

/// The TypeScript engine does one such request after the other, so none sees the state another is about to change.
#[test]
fn requests_that_come_together_do_not_undo_each_other() {
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, _) = lucid.group(&begin);
    let together = |path: &str, body: &(dyn Fn(usize) -> Value + Sync)| -> Vec<Value> {
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let all: Vec<_> = (0..8)
                .map(|n| {
                    let (group, start) = (&group, &start);
                    scope.spawn(move || {
                        start.wait();
                        ask(group, "POST", path, &body(n))
                    })
                })
                .collect();
            all.into_iter()
                .map(|t| t.join().expect("no panic"))
                .collect()
        })
    };
    let puts = together(
        "/api/vault/put",
        &|n| json!({ "label": "Backup", "kind": "token", "value": format!("made-up-{n}") }),
    );
    assert!(puts.iter().all(|a| a["ok"] == true), "{puts:?}");
    assert_eq!(
        group.vault.list().len(),
        8,
        "each secret has a name of its own"
    );
    let added = together(
        "/api/agents",
        &|n| json!({ "id": format!("a{n}"), "name": format!("A{n}"), "kind": "hermes", "command": "x" }),
    );
    assert!(added.iter().all(|a| a["ok"] == true), "{added:?}");
    let listed = ask(&group, "GET", "/api/agents", &Value::Null);
    assert_eq!(listed["data"].as_array().map(Vec::len), Some(8), "{listed}");
}
