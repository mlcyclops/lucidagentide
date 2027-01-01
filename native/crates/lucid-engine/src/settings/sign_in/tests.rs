// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `sign-in` step by step beside `desktop/dev.ts` run by bun. Every key here is made up.

use std::time::Duration;

use serde_json::{Value, json};

use super::super::differential::{Asked, Begin, Lucid, get, post, same};
use super::keys_ready;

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
        (asked.reloads.load(Relaxed), asked.restarts.load(Relaxed))
    };
    ask(add("anthropic", "x", "sk-made-up-7777"));
    ask(rename("oauth:email:a@example.test", "y"));
    ask(post("/api/auth/logout-all", &json!({})));
    assert_eq!(counts(), (0, 0));
    ask(key("ANTHROPIC_API_KEY", "sk-made-up-8888"));
    assert_eq!(counts(), (1, 1));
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
