// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `fleet-boards` behind the front door, compared with `desktop/fleet_boards.ts` run by bun on the same
//! requests: status, body and the bytes of the file.

mod common;

use std::sync::Arc;

use common::{Conn, Door, Folder, bun, door_with, up};
use lucid_base::common_lock::group_lock;
use lucid_engine::boards::FleetBoards;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The handlers of `desktop/dev.ts` over the real module. `null` as a body stands for one that is no JSON object.
const TYPESCRIPT: &str = r#"
const b = await import("./desktop/fleet_boards.ts");
const { dir, calls } = await Bun.stdin.json();
const store = b.openBoards(dir);
const text = (v) => (typeof v === "string" ? v : "");
const answer = (path, body) => {
  if (path === "/api/fleet/boards") return [200, { ok: true, data: store.read() }];
  if (path === "/api/fleet/boards/agents") {
    const p = b.parseAgentsBody(body);
    if (!p.ok) return [400, { ok: false, error: p.error }];
    const { id, add, drop } = p.value;
    return [200, store.update((s) => { const d = b.dropAgents(s, id, drop); return d.ok ? b.addAgents(d.data, id, add) : d; })];
  }
  if (path === "/api/fleet/boards/prune") {
    const p = b.parsePruneBody(body);
    if (!p.ok) return [400, { ok: false, error: p.error }];
    return [200, store.update((s) => ({ ok: true, data: b.pruneBoards(s, p.value.live) }))];
  }
  const id = String(body.id ?? "");
  return [200, store.update((s) =>
    path.endsWith("/create") ? b.createBoard(s, text(body.name))
    : path.endsWith("/rename") ? b.renameBoard(s, id, text(body.name))
    : path.endsWith("/remove") ? b.removeBoard(s, id)
    : path.endsWith("/move") ? b.moveBoard(s, id, typeof body.to === "number" ? body.to : Number.NaN)
    : b.setLayout(s, id, text(body.layout), typeof body.focus === "string" ? body.focus : undefined))];
};
console.log(JSON.stringify(calls.map(([path, body]) => answer(path, body))));
"#;

async fn front(data: &Folder) -> Door {
    let boards = Arc::new(FleetBoards::new(
        &data.0,
        &data.0,
        Some(data.0.to_str().expect("text")),
    ));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"fleet-boards":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![boards]),
    )
    .await
}

async fn ask(door: &Door, method: &str, path: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

#[tokio::test]
async fn every_answer_and_the_file_are_those_of_typescript() {
    let (rust, typescript) = (Folder::new(), Folder::new());
    let door = front(&rust).await;
    let p = "/api/fleet/boards";
    let many: Vec<String> = (0..201).map(|n| format!("lane-{n}")).collect();
    let calls: Vec<(String, Value)> = [
        ("", json!(null)),
        ("/create", json!({ "name": "  Build  " })),
        ("/create", json!({ "name": "build" })),
        ("/create", json!({ "name": "" })),
        ("/create", json!({ "name": 7 })),
        ("/create", json!({ "name": "x".repeat(41) })),
        ("/create", json!({ "name": "Zoë \u{2028}" })),
        ("/create", json!({ "name": "Review \"two\"" })),
        ("/rename", json!({ "id": "b1", "name": "Ship" })),
        ("/rename", json!({ "id": ["b1"], "name": "Ship it" })),
        ("/rename", json!({ "id": "b9", "name": "Gone" })),
        (
            "/agents",
            json!({ "id": "b1", "add": ["lane-1", "rs:node:task", "lane-1"] }),
        ),
        (
            "/agents",
            json!({ "id": "b1", "add": ["lane-2"], "drop": ["lane-1"] }),
        ),
        ("/agents", json!({ "id": "b1", "add": ["not a key"] })),
        ("/agents", json!({ "id": "b1", "add": many })),
        ("/agents", json!({ "id": 1 })),
        ("/agents", json!([])),
        (
            "/layout",
            json!({ "id": "b1", "layout": "focus", "focus": "lane-2" }),
        ),
        ("/layout", json!({ "id": "all", "layout": "grid4" })),
        ("/layout", json!({ "id": "b1", "layout": "round" })),
        ("/move", json!({ "id": "b2", "to": 0 })),
        ("/move", json!({ "id": "b2", "to": 1.5 })),
        ("/move", json!({ "id": "b2", "to": "0" })),
        ("/prune", json!({ "live": ["rs:node:task"] })),
        ("/prune", json!({ "live": "lane-1" })),
        ("/remove", json!({ "id": "b2" })),
        ("/remove", json!({})),
        ("", json!(null)),
    ]
    .into_iter()
    .map(|(route, body)| (format!("{p}{route}"), body))
    .collect();

    let theirs = bun(TYPESCRIPT, &json!({ "dir": typescript.0, "calls": calls }));
    for (i, (path, body)) in calls.iter().enumerate() {
        let method = if path == p { "GET" } else { "POST" };
        let sent = if path == p {
            String::new()
        } else {
            body.to_string()
        };
        let (status, answer) = ask(&door, method, path, TOKEN, &sent).await;
        let answer: Value = serde_json::from_slice(&answer).expect("JSON");
        assert_eq!(json!([status, answer]), theirs[i], "{path} {body}");
    }
    let file = |folder: &Folder| {
        std::fs::read_to_string(folder.0.join("fleet-boards.json")).expect("saved")
    };
    assert_eq!(file(&rust), file(&typescript));
}

#[tokio::test]
async fn a_file_that_is_no_store_stays_as_it_is() {
    let data = Folder::new();
    std::fs::write(data.0.join("fleet-boards.json"), "{ not json").expect("written");
    let door = front(&data).await;
    let (status, body) = ask(
        &door,
        "POST",
        "/api/fleet/boards/create",
        TOKEN,
        r#"{"name":"A"}"#,
    )
    .await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!((status, &body["ok"]), (200, &json!(false)), "{body}");
    assert_eq!(
        std::fs::read_to_string(data.0.join("fleet-boards.json")).expect("there"),
        "{ not json"
    );
}

#[tokio::test]
async fn a_body_that_is_no_json_fails_and_changes_nothing() {
    let data = Folder::new();
    let door = front(&data).await;
    for body in ["", "{", "null"] {
        let (status, _) = ask(&door, "POST", "/api/fleet/boards/create", TOKEN, body).await;
        assert_eq!(status, 500, "{body}");
    }
    assert!(!data.0.join("fleet-boards.json").exists());
}

#[tokio::test]
async fn a_change_waits_for_another_writer_of_the_file() {
    let data = Folder::new();
    let door = front(&data).await;
    let held = group_lock(&data.0, "fleet-boards-write", std::time::Duration::ZERO)
        .expect("usable")
        .expect("free");
    let file = data.0.join("fleet-boards.json");
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            !file.exists(),
            "nothing is written while another one holds the lock"
        );
        drop(held);
    });
    let (status, _) = ask(
        &door,
        "POST",
        "/api/fleet/boards/create",
        TOKEN,
        r#"{"name":"A"}"#,
    )
    .await;
    release.join().expect("released");
    assert_eq!(status, 200);
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let data = Folder::new();
    let door = front(&data).await;
    let routes = [
        "", "/agents", "/create", "/layout", "/move", "/prune", "/remove", "/rename",
    ];
    for route in routes {
        let method = if route.is_empty() { "GET" } else { "POST" };
        let path = format!("/api/fleet/boards{route}");
        for token in ["", "no", &TOKEN[1..]] {
            let (status, body) = ask(&door, method, &path, token, "{}").await;
            assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{path}");
        }
    }
}
