// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `sign-in` behind the front door: which program answers, and what opens it.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{Conn, Folder, SmallEngine, door_with, header, repo, up};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_engine::settings::{Config, SettingsGroup, SignIn};
use lucid_engine::workspace::Workspace;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::FipsCrypto;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// A front door whose engine names the path and whether the request came as this program's own.
async fn front(folder: &Folder, owners: &str) -> (common::Door, SmallEngine) {
    front_with(folder, owners, owners).await
}

/// The same, where `sign_in` is what the group itself reads and `owners` what the door holds its requests to.
async fn front_with(folder: &Folder, owners: &str, sign_in: &str) -> (common::Door, SmallEngine) {
    let engine = SmallEngine::start(|mut c: Conn| async move {
        while let Some(head) = c.head().await {
            c.body(&head).await;
            let own = header(&head, "x-lucid-internal").is_some();
            let body = format!(r#"{{"by":"engine","own":{own}}}"#);
            c.send(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ))
            .await;
        }
    })
    .await;
    let home = folder.0.clone();
    let settings = home.join("lucid-gui.json");
    let owners = OwnerTable::embedded().with_owners(owners).expect("a table");
    let served = OwnerTable::embedded()
        .with_owners(sign_in)
        .expect("a table");
    let (_, served) = watch::channel(served);
    let (state, _) = watch::channel(up(engine.addr));
    let calls = InternalCalls::new(state.subscribe(), 1, "internal");
    let env = HashMap::from([(
        "GROQ_API_KEY".to_owned(),
        "made-up-from-the-shell".to_owned(),
    )]);
    let config = Config {
        home: home.clone(),
        settings: settings.clone(),
        before: None,
        vault: EngineVault::with_store(&home.join("vault"), Arc::clone(FipsCrypto::system()), None),
        env,
        workspace: Workspace::new(home.clone(), repo(), settings),
        policy: PolicySources {
            machine: home.join("no-policy"),
            variable: None,
            registry: GroupPolicy::Absent,
        },
        ui_token: TOKEN.to_owned(),
        settings_token: "s".to_owned(),
        vault_token: String::new(),
    };
    let settings = Arc::new(SettingsGroup::new(config, calls.clone()));
    let sign_in = Arc::new(SignIn::new(settings, served));
    let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_internal(calls)
            .with_locals(TOKEN.to_owned(), vec![sign_in])
    })
    .await;
    (door, engine)
}

async fn send(door: &common::Door, line: &str, token: &str, body: &str) -> (u16, String) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{line} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, String::from_utf8(body).expect("UTF-8"))
}

const LINES: [&str; 7] = [
    "GET /api/accounts",
    "POST /api/accounts/add",
    "POST /api/accounts/after-limit",
    "POST /api/accounts/rename",
    "POST /api/auth/key",
    "POST /api/auth/logout-all",
    "POST /api/auth/relogin-restored",
];

#[tokio::test]
async fn the_ui_token_alone_opens_the_routes_and_this_program_answers() {
    let folder = Folder::new();
    let (door, engine) = front(&folder, "{}").await;
    for line in LINES {
        assert_eq!(send(&door, line, "another", "{}").await.0, 403, "{line}");
    }
    assert!(!folder.0.join("lucid-gui.json").exists());
    let (status, body) = send(&door, "GET /api/accounts", TOKEN, "").await;
    assert_eq!((status, &*body), (200, r#"{"ok":true,"data":{}}"#));
    let body = r#"{"providerId":"groq","name":"One","key":"made-up-1111"}"#;
    let (_, body) = send(&door, "POST /api/accounts/add", TOKEN, body).await;
    assert!(body.contains(r#""keyLast4":"1111""#), "{body}");
    assert_eq!(engine.accepted(), 0);
}

#[tokio::test]
async fn a_key_the_engine_has_in_its_environment_is_cleared_by_the_engine() {
    let folder = Folder::new();
    let (door, _engine) = front(&folder, "{}").await;
    let clear = r#"{"env":"GROQ_API_KEY","key":""}"#;
    let (_, body) = send(&door, "POST /api/auth/key", TOKEN, clear).await;
    assert_eq!(body, r#"{"by":"engine","own":true}"#);
}

#[tokio::test]
async fn a_request_that_writes_settings_holds_their_owner() {
    let folder = Folder::new();
    // The door already gives the settings away while the group still takes the request as its own.
    let (door, _engine) = front_with(&folder, r#"{"settings":"typescript"}"#, "{}").await;
    let body = r#"{"providerId":"groq","name":"One","key":"made-up-1111"}"#;
    let (status, answer) = send(&door, "POST /api/accounts/add", TOKEN, body).await;
    assert_eq!(status, 503, "{answer}");
    assert!(!folder.0.join("lucid-gui.json").exists());
}

#[tokio::test]
async fn a_sign_out_the_store_does_not_take_says_so() {
    let folder = Folder::new();
    let (door, _engine) = front(&folder, "{}").await;
    let store = lucid_vault::auth_vault::vault_path(None, &folder.0);
    std::fs::create_dir_all(store.parent().expect("a folder")).expect("made");
    std::fs::write(
        &store,
        "not a database, and long enough to be read as one: ".repeat(40),
    )
    .expect("written");
    let (status, answer) = send(&door, "POST /api/auth/logout-all", TOKEN, "{}").await;
    assert_eq!(status, 200);
    assert!(
        answer.starts_with(r#"{"ok":false,"error":"Could not sign out"#),
        "{answer}"
    );
    assert!(!folder.0.join("lucid-gui.json").exists());
}

#[tokio::test]
async fn with_the_settings_at_the_typescript_engine_every_request_goes_to_it() {
    let folder = Folder::new();
    let (door, _engine) = front(&folder, r#"{"settings":"typescript"}"#).await;
    for line in LINES {
        let (_, body) = send(&door, line, TOKEN, "{}").await;
        assert_eq!(body, r#"{"by":"engine","own":true}"#, "{line}");
    }
    assert!(!folder.0.join("lucid-gui.json").exists());
}
