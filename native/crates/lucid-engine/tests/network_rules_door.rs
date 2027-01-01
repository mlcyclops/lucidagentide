// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `network-rules` behind the front door, step by step beside `desktop/network_whitelist.ts` and
//! `desktop/egress_policy.ts` run by bun, each on files of its own.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{Conn, Door, Folder, bun_at, door_with, in_json, up};
use lucid_engine::network_rules::NetworkRules;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// What the routes of `desktop/dev.ts` do with each step: the reply, then the whitelist file.
const TYPESCRIPT: &str = r#"
const { readFileSync, writeFileSync, mkdirSync } = await import("node:fs");
const { join } = await import("node:path");
const wl = await import("./desktop/network_whitelist.ts");
const eg = await import("./desktop/egress_policy.ts");
const { steps } = await Bun.stdin.json();
const dir = join(process.env.HOME, ".omp");
mkdirSync(dir, { recursive: true });
const out = [];
for (const s of steps) {
  let reply;
  if (s.file !== undefined) { writeFileSync(join(dir, s.name), s.file); reply = null; }
  else if (s.path === "/api/whitelist" && s.method === "POST") {
    const b = s.body;
    const id = typeof b.id === "string" && b.id ? b.id : "made";
    const store = wl.editWhitelist((w) => wl.upsertEntry(w, { ...b, id }));
    reply = { ok: true, data: store.entries.find((e) => e.id === id) ?? null };
  } else if (s.path === "/api/whitelist") {
    const store = wl.loadWhitelist();
    reply = { ok: true, data: store.entries, unreadable: !!store.unreadable };
  } else if (s.path === "/api/whitelist/remove") {
    const id = String(s.body.id ?? "");
    wl.editWhitelist((w) => wl.removeEntry(w, id));
    reply = { ok: true };
  } else {
    if (s.method === "POST") {
      const patch = {};
      if (typeof s.body.allowAll === "boolean") patch.allowAll = s.body.allowAll;
      if (typeof s.body.allowWebSearch === "boolean") patch.allowWebSearch = s.body.allowWebSearch;
      wl.editWhitelist((w) => wl.setPosture(w, patch));
    }
    reply = { ok: true, data: { ...eg.egressPosture(), managedLocked: eg.egressAllowAllManaged(), unreadable: eg.unreadableNetworkFiles() } };
  }
  let file = null;
  try { file = JSON.parse(readFileSync(join(dir, "lucid-whitelist.json"), "utf8")); } catch {}
  out.push({ reply, file });
}
console.log(JSON.stringify(out));
"#;

async fn front(home: &Folder) -> Door {
    let sources = PolicySources {
        machine: home.0.join("no-machine-policy.json"),
        variable: Some(home.0.join("policy.json")),
        registry: GroupPolicy::Absent,
    };
    let group = Arc::new(NetworkRules::new(
        &home.0,
        &home.0,
        home.0.join("lucid-gui.json"),
        Some(sources),
    ));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"network-rules":"rust"}"#)
        .expect("a table");
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        owners,
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![group]),
    )
    .await
}

async fn send(door: &Door, method: &str, target: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

fn whitelist_file(home: &Path) -> Value {
    std::fs::read(home.join(".omp").join("lucid-whitelist.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn every_step_answers_and_writes_as_typescript_does() {
    let mine = Folder::new();
    let theirs = Folder::new();
    let add = |body: Value| json!({ "method": "POST", "path": "/api/whitelist", "body": body });
    let list = || json!({ "method": "GET", "path": "/api/whitelist" });
    let posture = || json!({ "method": "GET", "path": "/api/whitelist/posture" });
    let turn =
        |body: Value| json!({ "method": "POST", "path": "/api/whitelist/posture", "body": body });
    let remove =
        |body: Value| json!({ "method": "POST", "path": "/api/whitelist/remove", "body": body });
    let file = |name: &str, text: &str| json!({ "name": name, "file": text });
    let steps = vec![
        list(),
        posture(),
        add(
            json!({ "id": "a", "pattern": " example.com ", "kind": "domain", "zone": "external", "scope": "always", "addedAt": 7, "callBudget": 2.5 }),
        ),
        add(
            json!({ "id": "b", "pattern": "10.0.0.0/8", "kind": "ip", "zone": "internal", "scope": "loop", "auth": { "kind": "bearer", "vaultRef": "made-up-ref", "note": "n", "extra": 1 } }),
        ),
        add(
            json!({ "id": "c", "pattern": "p.example", "scope": "project", "project": "/some/where", "auth": { "kind": "none-such", "vaultRef": "x" } }),
        ),
        add(
            json!({ "id": "d", "pattern": "flags.example", "localAddress": true, "noLookup": true }),
        ),
        add(json!({ "id": "a", "pattern": "example.org" })),
        add(json!({ "id": "empty", "pattern": "   " })),
        add(json!({ "id": "a", "pattern": "" })),
        add(json!({ "pattern": "no-id.example", "id": 5 })),
        list(),
        turn(json!({ "allowAll": false })),
        turn(json!({ "allowAll": "yes", "allowWebSearch": false })),
        posture(),
        remove(json!({ "id": "b" })),
        remove(json!({})),
        list(),
        file("lucid-egress.json", "not json"),
        posture(),
        file("lucid-egress.json", "{}"),
        turn(json!({ "allowAll": true, "allowWebSearch": true })),
        file("lucid-whitelist.json", "not json"),
        list(),
        posture(),
        add(json!({ "id": "after", "pattern": "after.example" })),
        posture(),
    ];
    // The entry without an id is given one by each side: "made" stands for it.
    let expected = bun_at(&theirs.0, TYPESCRIPT, &json!({ "steps": steps }));
    let door = front(&mine).await;
    let mut made = String::new();
    for (i, step) in steps.iter().enumerate() {
        let reply = if let Some(text) = step["file"].as_str() {
            let dir = mine.0.join(".omp");
            std::fs::create_dir_all(&dir).expect("made");
            let name = step["name"].as_str().expect("a name");
            std::fs::write(dir.join(name), text).expect("written");
            Value::Null
        } else {
            let method = step["method"].as_str().expect("a method");
            let path = step["path"].as_str().expect("a path");
            let body = step.get("body").map_or_else(String::new, Value::to_string);
            let (status, body) = send(&door, method, path, TOKEN, &body).await;
            assert_eq!(status, 200, "step {i}");
            serde_json::from_slice(&body).expect("JSON")
        };
        if let Some(id) = reply["data"]["id"]
            .as_str()
            .filter(|id| id.starts_with("wl_"))
        {
            id.clone_into(&mut made);
        }
        let mut got = json!({ "reply": reply, "file": whitelist_file(&mine.0) }).to_string();
        if !made.is_empty() {
            got = got.replace(&made, "made");
        }
        got = got.replace(&in_json(&mine.0), &in_json(&theirs.0));
        let got: Value = serde_json::from_str(&got).expect("JSON");
        assert_eq!(got, expected[i], "step {i}: {step}");
    }
    assert_ne!(made, "", "no id was made");
}

#[tokio::test]
async fn a_changed_policy_counts_at_the_next_question() {
    let home = Folder::new();
    std::fs::write(home.0.join("policy.json"), "{}").expect("written");
    let door = front(&home).await;
    let allow = r#"{"allowAll":true}"#;
    let (status, _) = send(&door, "POST", "/api/whitelist/posture", TOKEN, allow).await;
    assert_eq!(status, 200);
    let locked = async || {
        let (_, body) = send(&door, "GET", "/api/whitelist/posture", TOKEN, "").await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        body["data"]["managedLocked"].clone()
    };
    assert_eq!(locked().await, json!(false));
    let text = r#"{"security":{"egress":{"disableDangerMode":true}}}"#;
    std::fs::write(home.0.join("policy.json"), text).expect("written");
    assert_eq!(locked().await, json!(true));
}

#[tokio::test]
async fn a_body_that_is_none_changes_nothing() {
    let home = Folder::new();
    let door = front(&home).await;
    for target in [
        "/api/whitelist",
        "/api/whitelist/remove",
        "/api/whitelist/posture",
    ] {
        for body in ["", "null", "{"] {
            let (status, _) = send(&door, "POST", target, TOKEN, body).await;
            assert_eq!(status, 500, "{target} {body:?}");
        }
    }
    assert_eq!(whitelist_file(&home.0), Value::Null);
}

#[tokio::test]
async fn a_held_lock_refuses_the_save() {
    let home = Folder::new();
    let dir = home.0.join(".omp");
    std::fs::create_dir_all(&dir).expect("made");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("now")
        .as_millis();
    // Held by this process, and not yet stale for the whole wait.
    let lock = json!({ "pid": std::process::id(), "token": "someone-else", "ts": now + 3000 });
    std::fs::write(dir.join("lucid-whitelist.json.lock"), lock.to_string()).expect("written");
    let door = front(&home).await;
    let (status, _) = send(
        &door,
        "POST",
        "/api/whitelist",
        TOKEN,
        r#"{"id":"a","pattern":"example.com"}"#,
    )
    .await;
    assert_eq!(status, 500);
    assert_eq!(whitelist_file(&home.0), Value::Null);
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let home = Folder::new();
    let door = front(&home).await;
    for (method, target) in [
        ("GET", "/api/whitelist"),
        ("POST", "/api/whitelist"),
        ("POST", "/api/whitelist/remove"),
        ("GET", "/api/whitelist/posture"),
    ] {
        let (status, body) = send(&door, method, target, "no", "{}").await;
        assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{target}");
    }
}
