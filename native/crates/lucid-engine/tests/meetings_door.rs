// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `meetings` behind the front door, beside `desktop/meetings_hub.ts` run by bun: both against one made-up
//! Meeting Hub, which keeps what it was asked.

mod common;

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{Conn, Door, Folder, bun_at, door_with, up};
use lucid_engine::meetings::Meetings;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_vault::engine_vault::{
    EngineVault, MasterMiss, MasterRead, OsKeyStore, VaultBackendKind, VaultKey,
};
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use lucid_vault::vault_store::{VaultPut, VaultStore};
use lucid_vault::vault_types::{VaultKind, VaultSource};
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// One request of the Hub: method, target, `authorization`, body.
type Asked = (String, String, String, String);

struct Hub {
    url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

/// What the made-up Hub says.
fn reply(method: &str, target: &str, authorization: &str, body: &str) -> (u16, String) {
    let ok = |v: Value| (200, v.to_string());
    let path = target.split('?').next().unwrap_or("");
    match (method, path) {
        ("HEAD", _) => (501, String::new()),
        ("GET", "/ext/meetings") if authorization == "Bearer revoked" => {
            (401, json!({ "error": "revoked" }).to_string())
        }
        ("GET", "/ext/meetings") => ok(json!({
            "total": 2, "limit": 50, "offset": 0,
            "rows": [
                { "filename": "a.md", "date": "2026-01-01", "app": "Teams", "title": "Plän", "duration": "10m", "todos": 1.5, "has_video": true },
                { "filename": "" },
                { "filename": "b.md" },
            ],
        })),
        ("GET", "/ext/todos") => ok(json!({ "todos": [
            { "id": "t1", "text": "do it", "done": false, "filename": "a.md", "meeting": "Plan", "date": "2026-01-01", "owner": "me" },
            { "id": "" },
        ] })),
        ("GET", "/ext/premeeting") => ok(json!({ "event": {
            "title": "Next", "start": "2026-01-02T10:00:00Z", "attendees": ["a", 2], "related": [{ "filename": "a.md", "title": "Plan" }],
        } })),
        ("GET", "/ext/meeting/a%20b.md") => ok(json!({
            "app": "Zoom", "title": "T", "date": "d", "notes": "## Summary\nx", "has_video": false,
            "todos": [{ "id": "t1", "text": "do it", "done": true }],
        })),
        ("GET", "/ext/meeting/locked.md") => (403, json!({ "error": "vault locked" }).to_string()),
        ("POST", "/ext/todos/mark") => {
            ok(json!({ "todo": { "id": "t1", "text": "do it", "done": true } }))
        }
        ("POST", "/ext/pair/claim") if body.contains("123456") => {
            ok(json!({ "token": "made-up-fresh" }))
        }
        ("POST", "/ext/pair/claim") => (400, json!({ "error": "wrong code" }).to_string()),
        _ => (404, "not found".to_owned()),
    }
}

impl Hub {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = Arc::clone(&seen);
                std::thread::spawn(move || {
                    let mut from = BufReader::new(stream.try_clone().expect("the same stream"));
                    let mut line = String::new();
                    if from.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut first = line.split_ascii_whitespace().map(str::to_owned);
                    let (method, target) = (
                        first.next().unwrap_or_default(),
                        first.next().unwrap_or_default(),
                    );
                    let (mut authorization, mut length) = (String::new(), 0);
                    loop {
                        let mut header = String::new();
                        if from.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                            break;
                        }
                        let Some((name, value)) = header.split_once(':') else {
                            continue;
                        };
                        match &*name.to_ascii_lowercase() {
                            "authorization" => value.trim().clone_into(&mut authorization),
                            "content-length" => length = value.trim().parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    let mut body = vec![0; length];
                    if from.read_exact(&mut body).is_err() {
                        return;
                    }
                    let body = String::from_utf8_lossy(&body).into_owned();
                    let (status, text) = reply(&method, &target, &authorization, &body);
                    let sent = if method == "HEAD" { "" } else { &text };
                    let reply = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sent}",
                        sent.len()
                    );
                    seen.lock()
                        .expect("the log")
                        .push((method, target, authorization, body));
                    let _ = (&stream).write_all(reply.as_bytes());
                });
            }
        });
        Self { url, asked }
    }

    /// What it was asked since the last look, in no order: the panel's three readings run together.
    fn take(&self) -> Vec<Asked> {
        let mut asked = std::mem::take(&mut *self.asked.lock().expect("the log"));
        asked.sort();
        asked
    }
}

/// The handlers of the four routes.
const TYPESCRIPT: &str = r#"
const { url, token, steps } = await Bun.stdin.json();
process.env.LUCID_MEETING_HUB_URL = url;
process.env.LUCID_MEETING_HUB_TOKEN = token;
const m = await import("./desktop/meetings_hub.ts");
const out = [];
for (const [method, target, body] of steps) {
  const u = new URL("http://x" + target);
  const p = u.pathname;
  let reply;
  try {
    if (p === "/api/meetings") {
      const limit = Number(u.searchParams.get("limit") ?? 50);
      const offset = Number(u.searchParams.get("offset") ?? 0);
      reply = { ok: true, data: await m.meetingsView({ limit, offset, q: u.searchParams.get("q") ?? "" }) };
    } else if (p === "/api/meetings/detail") {
      reply = { ok: true, data: await m.meetingDetail(u.searchParams.get("file") ?? "") };
    } else if (p === "/api/meetings/todo") {
      const b = JSON.parse(body);
      reply = { ok: true, data: await m.markTodo(String(b.id ?? ""), !!b.done) };
    } else {
      const b = JSON.parse(body);
      const r = await m.claimPairing(String(b.code ?? ""));
      reply = { ok: true, data: { ok: r.ok, error: r.error, token: r.token, vaultRef: m.MEETING_HUB_CRED_REF } };
    }
    out.push([200, reply]);
  } catch { out.push([500, null]); }
}
console.log(JSON.stringify(out));
"#;

/// A master key in a file, in place of the system's key store.
struct FileStore(PathBuf);

impl OsKeyStore for FileStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Dpapi
    }

    fn read(&self) -> MasterRead {
        let bytes = std::fs::read(&self.0).map_err(|_| MasterMiss::Absent)?;
        <[u8; 32]>::try_from(&bytes[..])
            .map(VaultKey::from)
            .map_err(|_| MasterMiss::Unreadable("length".into()))
    }

    fn create(&self, key: &VaultKey) -> bool {
        std::fs::write(&self.0, key.expose()).is_ok()
    }
}

fn vault(dir: &Path) -> Arc<VaultStore> {
    let crypto = Arc::new(FipsCrypto::probe(FipsPolicy::new(None, None, None)));
    let store = FileStore(dir.join("master.bin"));
    Arc::new(VaultStore::new(EngineVault::with_store(
        &dir.join("lucid-engine-vault"),
        crypto,
        Some(Box::new(store)),
    )))
}

async fn front(home: &Path, vault: Arc<VaultStore>, hub: &Hub, token: &str) -> Door {
    let env = HashMap::from([("LUCID_MEETING_HUB_URL".to_owned(), hub.url.clone())]);
    let group = Arc::new(Meetings::new(vault, home, &env, token));
    door_with(
        up("127.0.0.1:1".parse().expect("an address")),
        OwnerTable::embedded(),
        Limits::default(),
        |door| door.with_locals(TOKEN.to_owned(), vec![group]),
    )
    .await
}

async fn send(door: &Door, method: &str, target: &str, token: &str, body: &str) -> (u16, Value) {
    let addr = door.addr;
    let (status, _, reply) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    let value = serde_json::from_slice(&reply).unwrap_or(Value::Null);
    (status, value)
}

fn steps() -> Vec<(&'static str, &'static str, &'static str)> {
    let get = |target| ("GET", target, "");
    let todo = |body| ("POST", "/api/meetings/todo", body);
    let pair = |body| ("POST", "/api/meetings/pair", body);
    vec![
        get("/api/meetings"),
        get("/api/meetings?limit=999&offset=2.5&q=%20plan%20"),
        get("/api/meetings?limit=abc&offset=-3&q="),
        get("/api/meetings/detail?file=a%20b.md"),
        get("/api/meetings/detail?file=locked.md"),
        get("/api/meetings/detail?file=..%2Fx"),
        get("/api/meetings/detail"),
        todo(r#"{"id":" t1 ","done":1}"#),
        todo(r#"{"done":false}"#),
        todo("not json"),
        pair(r#"{"code":"12"}"#),
        pair(r#"{"code":"000 000"}"#),
        pair(r#"{"code":"123-456"}"#),
        // With the bearer the pairing gave.
        get("/api/meetings"),
    ]
}

#[tokio::test]
async fn every_step_answers_and_asks_the_hub_as_typescript_does() {
    let home = Folder::new();
    let hub = Hub::start();
    let theirs = bun_at(
        &home.0,
        TYPESCRIPT,
        &json!({ "url": hub.url, "token": "made-up-first", "steps": steps() }),
    );
    let asked_by_them = hub.take();

    let door = front(&home.0, vault(&home.0), &hub, "made-up-first").await;
    for (at, (method, target, body)) in steps().into_iter().enumerate() {
        let (status, reply) = send(&door, method, target, TOKEN, body).await;
        let want = &theirs[at];
        assert_eq!(json!(status), want[0], "{target} {body}");
        if status == 200 {
            assert_eq!(reply, want[1], "{target} {body}");
        }
    }
    assert_eq!(hub.take(), asked_by_them);
    assert_eq!(send(&door, "GET", "/api/meetings", "no", "").await.0, 403);
}

#[tokio::test]
async fn the_bearer_of_the_vault_is_taken_as_the_engine_takes_it() {
    let home = Folder::new();
    let hub = Hub::start();
    let vault = vault(&home.0);
    let keep = |value: &str| {
        vault
            .put(&VaultPut::new(
                "meeting_hub_token",
                value,
                VaultKind::Bearer,
                VaultSource::Typed,
            ))
            .expect("stored");
    };
    let door = front(&home.0, Arc::clone(&vault), &hub, "from-the-app").await;
    let sent = async || {
        let (_, reply) = send(&door, "GET", "/api/meetings", TOKEN, "").await;
        let asked = hub.take();
        let bearer = asked.into_iter().find(|a| a.1.starts_with("/ext/meetings"));
        (bearer.map(|a| a.2), reply["data"]["paired"] == json!(true))
    };
    let with = |token: &str| (Some(format!("Bearer {token}")), true);

    // The vault's replaces the one of the start.
    keep("of-the-vault");
    assert_eq!(sent().await, with("of-the-vault"));
    // A pairing that is not stored yet stays.
    let code = r#"{"code":"123456"}"#;
    send(&door, "POST", "/api/meetings/pair", TOKEN, code).await;
    hub.take();
    assert_eq!(sent().await, with("made-up-fresh"));
    // A changed one in the vault does not replace it either, until the vault has held the pairing.
    keep("made-up-fresh");
    assert_eq!(sent().await, with("made-up-fresh"));
    keep("later");
    assert_eq!(sent().await, with("later"));
    // Deleted there, deleted here.
    vault.delete("meeting_hub_token").expect("deleted");
    assert_eq!(sent().await, (None, false));
}
