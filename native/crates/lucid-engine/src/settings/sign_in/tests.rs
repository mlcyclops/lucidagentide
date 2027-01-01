// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `sign-in` step by step beside `desktop/dev.ts` run by bun. Every key here is made up.

use std::sync::Arc;
use std::time::Duration;

use hyper::StatusCode;
use hyper::body::Bytes;
use serde_json::{Value, json};

use super::super::Answer;
use super::super::differential::{Asked, Begin, Lucid, get, post, same};
use super::{SignIn, keys_ready};
use crate::local::{self, Local as _, Outcome};
use crate::owners::OwnerTable;

/// One active identity per provider, so that the engine parks nothing at its start.
const SIGN_INS: &[(&str, &str, Option<&str>)] = &[
    ("anthropic", "email:a@example.test", None),
    (
        "anthropic",
        "email:b@example.test",
        Some("lucid:inactive-account"),
    ),
    ("openai-codex", "account:123", None),
    ("cursor", "email:c@example.test", Some("logged out by user")),
];

/// With what was seen of those sign-ins, so that the engine writes nothing about them at its start.
fn signed_in() -> Begin {
    Begin {
        settings: json!({ "oauthMemory": {
            "seen": ["anthropic", "openai-codex"],
            "displaced": { "github-copilot": "a-model" },
        } }),
        env: vec![("OPENROUTER_API_KEY", "made-up-from-the-shell")],
        vault: true,
        sign_ins: SIGN_INS,
        ..Begin::default()
    }
}

fn accounts() -> Asked {
    get("/api/accounts")
}

fn key(env: &str, key: &str) -> Asked {
    post("/api/auth/key", &json!({ "env": env, "key": key }))
}

fn after_limit(provider: &str) -> Asked {
    post(
        "/api/accounts/after-limit",
        &json!({ "providerId": provider }),
    )
}

fn add(provider: &str, name: &str, key: &str) -> Asked {
    let body = json!({ "providerId": provider, "name": name, "key": key });
    post("/api/accounts/add", &body)
}

fn rename(account: &str, name: &str) -> Asked {
    let body = json!({ "providerId": "anthropic", "accountId": account, "name": name });
    post("/api/accounts/rename", &body)
}

#[test]
fn accounts_are_listed_added_and_renamed_as_typescript_does() {
    let requests = [
        accounts(),
        after_limit("anthropic"),
        after_limit("openai"),
        after_limit("no-such"),
        add("anthropic", "  Work \t key ", " sk-made-up-1111 "),
        add("github-copilot", "x", "sk-made-up"),
        add("no-such", "x", "sk-made-up"),
        add("anthropic", "<x>", "sk-made-up"),
        add("anthropic", "x", "   "),
        post("/api/accounts/add", &json!({ "providerId": "openai" })),
        rename("oauth:email:a@example.test", "Mine"),
        rename("oauth:email:a@example.test", "Still mine"),
        rename("oauth:unknown", "Not there yet"),
        rename("key:legacy", "Old"),
        rename("key:nothing", "None"),
        rename("oauth:email:a@example.test", "  "),
        post("/api/accounts/rename", &json!(7)),
        after_limit("anthropic"),
        post("/api/accounts", &json!({})),
    ];
    same(&signed_in(), &requests);
}

#[test]
fn keys_and_sign_outs_answer_as_typescript_does() {
    let requests = [
        key("ANTHROPIC_API_KEY", "sk-made-up-2222"),
        accounts(),
        after_limit("anthropic"),
        add("anthropic", "Second", "sk-made-up-3333"),
        key("AZURE_OPENAI_RESOURCE_NAME", "a-resource"),
        key("AWS_SECRET_ACCESS_KEY", "made-up-secret-9999"),
        key("ANTHROPIC_API_KEY", ""),
        accounts(),
        post(
            "/api/auth/relogin-restored",
            &json!({ "oauthId": "github-copilot" }),
        ),
        post(
            "/api/auth/relogin-restored",
            &json!({ "oauthId": "no-such" }),
        ),
        post("/api/auth/relogin-restored", &json!({})),
        post("/api/auth/logout-all", &json!({})),
        accounts(),
    ];
    same(&signed_in(), &requests);
}

const STORED: &str = "key:11111111-1111-4111-8111-111111111111";

/// `signed_in` with a second key of anthropic kept as an account.
fn with_a_stored_key() -> Begin {
    let mut begin = signed_in();
    begin.settings["accounts"] = json!({ "anthropic": [
        { "id": STORED, "name": "Stored", "kind": "key", "key": "sk-made-up-stored", "createdAt": 1 },
    ] });
    begin
}

fn switch(provider: &str, account: &str) -> Asked {
    let body = json!({ "providerId": provider, "accountId": account });
    post("/api/accounts/switch", &body)
}

fn remove(provider: &str, account: &str) -> Asked {
    let body = json!({ "providerId": provider, "accountId": account });
    post("/api/accounts/remove", &body)
}

#[test]
fn accounts_are_switched_and_removed_as_typescript_does() {
    let requests = [
        // A first write, after which neither side has the stored key in the settings file.
        key("GROQ_API_KEY", "sk-made-up-first"),
        switch("no-such", STORED),
        switch("anthropic", "key:nothing"),
        switch("anthropic", "oauth:email:b@example.test"),
        accounts(),
        key("ANTHROPIC_API_KEY", "sk-made-up-in-the-field"),
        // The key in the field is kept as an account of its own before the stored one takes its place.
        switch("anthropic", STORED),
        accounts(),
        switch("anthropic", "oauth:email:a@example.test"),
        switch("anthropic", "key:legacy"),
        accounts(),
        // Its key sits in the field, which goes with it.
        remove("anthropic", STORED),
        accounts(),
        remove("anthropic", "key:legacy"),
        remove("anthropic", "oauth:email:b@example.test"),
        remove("anthropic", "oauth:email:a@example.test"),
        remove("openai-codex", "oauth:account:123"),
        remove("anthropic", "key:nothing"),
        remove("no-such", STORED),
        accounts(),
        post("/api/accounts/switch", &json!(7)),
        ("POST", "/api/accounts/remove", Some("no json".to_owned())),
    ];
    same(&with_a_stored_key(), &requests);
}

/// Unlike `desktop/dev.ts`, which has set the sign-ins aside before it finds that the key cannot be stored.
#[test]
fn a_vault_that_refuses_switches_nothing() {
    let begin = Begin {
        refuses: true,
        ..with_a_stored_key()
    };
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let route =
        super::super::SettingsGroup::route("POST", "/api/accounts/switch").expect("a route");
    let body = json!({ "providerId": "anthropic", "accountId": STORED }).to_string();
    let answer = group.answer(
        route,
        &super::super::Asked {
            method: "POST",
            path: "/api/accounts/switch",
            vault_nonce: None,
            vault_auth: None,
            body: body.as_bytes(),
        },
    );
    let Answer::Json(said) = answer else {
        panic!("an answer of the route");
    };
    let said: Value = serde_json::from_slice(&said).expect("JSON");
    assert_eq!(said["ok"], false);
    let awake = rusqlite::Connection::open(lucid.home().join(".omp/agent/agent.db"))
        .expect("there")
        .query_row(
            "select count(*) from auth_credentials where disabled_cause is null",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("counted");
    assert_eq!(awake, 2, "the sign-ins are as they were");
    assert_eq!(asked.keeps.load(std::sync::atomic::Ordering::Relaxed), 0);
}

/// A switch or a removal asks first whether something runs, and then changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn no_account_changes_while_something_runs() {
    let begin = with_a_stored_key();
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let (_owners, served) = tokio::sync::watch::channel(OwnerTable::embedded());
    let sign_in = SignIn::new(Arc::new(group), served);
    sign_in.asker.fill(Box::new(|_, path, _| {
        assert_eq!(path, "/api/session/busy");
        Box::pin(async {
            let body = br#"{"ok":true,"data":{"busy":"a turn is running","sessionId":"s"}}"#;
            Ok((StatusCode::OK, Bytes::from_static(body)))
        })
    }));
    let before = std::fs::read(lucid.settings()).expect("written");
    let answers = tokio::task::spawn_blocking(move || {
        [switch("anthropic", STORED), remove("anthropic", STORED)].map(|(method, path, body)| {
            let asked = local::Asked::new(method, path, None);
            sign_in.answer(&asked, body.unwrap_or_default().as_bytes())
        })
    })
    .await
    .expect("answered");
    let refused = Outcome::json(&json!({
        "ok": false,
        "error": "Wait for it to finish, or stop it: a turn is running.",
    }));
    for answer in &answers {
        assert_eq!(*answer, refused);
    }
    assert_eq!(std::fs::read(lucid.settings()).expect("there"), before);
    let restarts = asked.keeps.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(restarts, 0);
}

/// Only the TypeScript engine can take a variable it was started with out of itself.
#[tokio::test]
async fn removing_the_key_of_a_started_variable_is_left_to_typescript() {
    let begin = signed_in();
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let (_owners, served) = tokio::sync::watch::channel(OwnerTable::embedded());
    let sign_in = SignIn::new(Arc::new(group), served);
    let (method, path, body) = remove("openrouter", "key:legacy");
    let asked_for = local::Asked::new(method, path, None);
    let answer = sign_in.answer(&asked_for, body.expect("a body").as_bytes());
    assert_eq!(answer, Outcome::Pass);
    assert_eq!(asked.keeps.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[test]
fn an_empty_start_and_bodies_that_cannot_be_read_answer_as_typescript_does() {
    let raw = |path, body: &str| -> Asked { ("POST", path, Some(body.to_owned())) };
    let requests = [
        accounts(),
        raw("/api/accounts/add", "null"),
        raw("/api/accounts/rename", "no json"),
        raw("/api/accounts/after-limit", "[1]"),
        raw("/api/auth/key", "null"),
        raw("/api/auth/relogin-restored", ""),
        post(
            "/api/auth/relogin-restored",
            &json!({ "oauthId": "anthropic" }),
        ),
        post("/api/auth/logout-all", &json!({})),
        key("OPENAI_API_KEY", "ab"),
        accounts(),
    ];
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    same(&begin, &requests);
}

#[test]
fn a_vault_that_refuses_takes_no_key() {
    let requests = [key("ANTHROPIC_API_KEY", "sk-made-up-4444"), accounts()];
    let begin = Begin {
        vault: true,
        refuses: true,
        ..Begin::default()
    };
    same(&begin, &requests);
}

#[test]
fn without_a_key_store_a_key_is_stored_as_typescript_stores_it() {
    let requests = [
        key("GROQ_API_KEY", "sk-made-up-5555"),
        add("openai", "One", "sk-made-up-6666"),
        accounts(),
    ];
    same(&Begin::default(), &requests);
}

#[test]
fn the_agent_gets_a_new_key_and_nothing_else_restarts_it() {
    let begin = signed_in();
    let lucid = Lucid::new(&begin);
    let (group, asked) = lucid.group(&begin);
    let ask = |(method, path, body): Asked| {
        let route = super::super::SettingsGroup::route(method, path).expect("a route");
        group.answer(
            route,
            &super::super::Asked {
                method,
                path,
                vault_nonce: None,
                vault_auth: None,
                body: body.unwrap_or_default().as_bytes(),
            },
        );
    };
    let counts = || {
        use std::sync::atomic::Ordering::Relaxed;
        (
            asked.reloads.load(Relaxed),
            asked.restarts.load(Relaxed),
            asked.keeps.load(Relaxed),
        )
    };
    ask(add("anthropic", "x", "sk-made-up-7777"));
    ask(rename("oauth:email:a@example.test", "y"));
    ask(post("/api/auth/logout-all", &json!({})));
    assert_eq!(counts(), (0, 0, 0));
    ask(key("ANTHROPIC_API_KEY", "sk-made-up-8888"));
    assert_eq!(counts(), (1, 1, 0));
    // A change of the account in use restarts the agent without ending the open chat.
    ask(switch("anthropic", "key:legacy"));
    ask(remove("anthropic", "key:legacy"));
    assert_eq!(counts(), (3, 1, 2));
}

#[test]
fn a_keyring_that_says_nothing_is_not_taken_for_no_keys() {
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    let lucid = Lucid::new(&begin);
    let (group, _) = lucid.group(&begin);
    // Nothing stored: nothing to wait for.
    assert!(keys_ready(&group, Duration::ZERO));
    let body: Value = json!({ "env": "ANTHROPIC_API_KEY", "key": "sk-made-up-9999" });
    let route = super::super::SettingsGroup::route("POST", "/api/auth/key").expect("a route");
    let body = body.to_string();
    group.answer(
        route,
        &super::super::Asked {
            method: "POST",
            path: "/api/auth/key",
            vault_nonce: None,
            vault_auth: None,
            body: body.as_bytes(),
        },
    );
    let silent = lucid.silent_group(&begin);
    assert!(!keys_ready(&silent, Duration::from_millis(200)));
    assert!(keys_ready(&group, Duration::ZERO));
}
