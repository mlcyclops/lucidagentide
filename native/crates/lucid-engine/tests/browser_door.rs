// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `browser` behind the front door, before a TypeScript engine that answers nothing for a while.

mod common;

use std::sync::Arc;

use common::{Conn, Folder, SmallEngine, door_with, soon, up, who};
use lucid_engine::agent_sender::Senders;
use lucid_engine::browser::{Browser, Holds};
use lucid_engine::engine::{Engine, EngineState};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

async fn call(addr: std::net::SocketAddr, method: &str, path: &str, body: Value) -> Value {
    let body = body.to_string();
    let (status, _, answer) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    assert_eq!(status, 200, "{method} {path}");
    serde_json::from_slice(&answer).expect("JSON")
}

/// The window takes the next command there is.
async fn taken(addr: std::net::SocketAddr) -> Value {
    soon("a command for the window", async {
        loop {
            let answer = call(addr, "GET", "/api/browser/commands", json!({})).await;
            let command = answer["data"]["commands"][0].clone();
            if !command.is_null() {
                return command;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
}

/// `agent_browser.rs` of the window posts its status and runs no command meanwhile, and a command that waits must
/// hear that the user closed the window, not that it timed out.
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_does_not_wait_for_the_typescript_engine() {
    let folder = Folder::new();
    let file = folder.0.join("engine.sock");
    let _silent = SmallEngine::on_file(&file, |mut c| async move { while c.more().await {} });
    let (running, mut lifeline) = Engine::started(&file, std::process::id(), who());
    tokio::spawn(async move {
        while let Some(yes) = lifeline.asked().await {
            let _ = yes.send(());
        }
    });
    let (_engine, state) = watch::channel(EngineState::Up(running));
    let calls = InternalCalls::new(state, 1, "internal");
    let browser = Browser::new(Senders::new(calls, Handle::current()), Holds::default());
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"browser":"rust"}"#)
        .expect("a table");
    let door = door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![Arc::new(browser)]),
    )
    .await;
    let addr = door.addr;

    let opening = tokio::spawn(call(
        addr,
        "POST",
        "/api/browser/open",
        json!({ "url": "https://one.test/" }),
    ));
    let open = taken(addr).await;
    call(
        addr,
        "POST",
        "/api/browser/result",
        json!({ "id": open["id"], "ok": true }),
    )
    .await;
    assert_eq!(soon("open", opening).await.expect("ran")["ok"], true);

    let capture = tokio::spawn(call(addr, "POST", "/api/browser/capture", json!({})));
    taken(addr).await;
    let closed = call(
        addr,
        "POST",
        "/api/browser/status",
        json!({ "closedByUser": true }),
    );
    assert_eq!(
        soon("the window's word", closed).await["data"]["active"],
        false
    );
    let answer = soon("the capture", capture).await.expect("ran");
    assert_eq!(answer["error"], "browser closed by user", "{answer}");
}
