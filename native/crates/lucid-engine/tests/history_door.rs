// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `history` behind the front door: its routes are answered here, with a stand-in for the TypeScript engine
//! that says which sessions are held and what was recorded beside one.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{Conn, Folder, SmallEngine, header, prove, who};
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::history::{Config, History};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
const INTERNAL: &str = "internal-token-of-this-start-0123";

/// Every route of the group.
const ROUTES: [(&str, &str); 11] = [
    ("GET", "/api/sessions/transfer"),
    ("POST", "/api/sessions/export"),
    ("POST", "/api/sessions/import"),
    ("GET", "/api/sessions"),
    ("GET", "/api/sessions/search?q=hello"),
    ("GET", "/api/sessions/archived"),
    ("POST", "/api/sessions/ingest/clear"),
    ("GET", "/api/session?id=s1"),
    ("POST", "/api/session/restore"),
    ("GET", "/api/timeline"),
    ("POST", "/api/timeline/session"),
];

/// What the stand-in was asked: `METHOD path` and the body.
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

async fn serve(mut c: Conn, who: Identity, seen: Seen) {
    if !prove(&mut c, &who).await {
        return;
    }
    while let Some(head) = c.head().await {
        let body = c.body(&head).await;
        let request = head.split(" HTTP/").next().expect("a line").to_owned();
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        seen.lock()
            .expect("lock poisoned")
            .push((request.clone(), body));
        let data = match request.split(' ').nth(1) {
            Some("/internal/history/live") => json!({
                "appVersion": "9.9.9", "sessionId": "s1", "busy": true, "driven": null,
                "lanes": [{ "id": "l1", "name": "Scout", "sessionId": "s2", "status": "working" }],
            }),
            Some("/internal/history/steps") => json!({ "steps": [{ "turn": 1 }] }),
            _ => Value::Null,
        };
        let answer = json!({ "ok": true, "data": data }).to_string();
        c.send(format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        ))
        .await;
    }
}

struct Front {
    addr: SocketAddr,
    root: PathBuf,
    seen: Seen,
    _state: watch::Sender<EngineState>,
    _engine: SmallEngine,
    _folder: Folder,
}

impl Front {
    /// A front door that owns the group, on a home with two sessions of one workspace.
    async fn start() -> Self {
        let folder = Folder::new();
        let (home, ws) = (folder.0.join("home"), folder.0.join("ws"));
        let root = home.join(".omp/agent/sessions");
        for dir in [&ws, &root.join("w")] {
            std::fs::create_dir_all(dir).expect("made");
        }
        for (id, said) in [("s1", "hello there"), ("s2", "a lane's work")] {
            let lines = format!(
                "{}\n{}\n",
                json!({ "type": "session", "id": id, "cwd": ws }),
                json!({ "type": "message", "message": { "role": "user", "content": said } }),
            );
            std::fs::write(root.join(format!("w/{id}.jsonl")), lines).expect("written");
        }
        let settings = folder.0.join("gui.json");
        std::fs::write(&settings, json!({ "workspace": ws }).to_string()).expect("settings");

        let seen = Seen::default();
        let file = folder.0.join("engine.sock");
        let it = who();
        let (serving, identity) = (Arc::clone(&seen), it.clone());
        let engine = SmallEngine::on_file(&file, move |c| {
            serve(c, identity.clone(), Arc::clone(&serving))
        });
        let (running, mut lifeline) = Engine::started(&file, std::process::id(), it);
        tokio::spawn(async move {
            while let Some(yes) = lifeline.asked().await {
                let _ = yes.send(());
            }
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, watched) = watch::channel(EngineState::Up(running));
        let owners = OwnerTable::embedded()
            .with_owners(r#"{ "history": "rust" }"#)
            .expect("a group");
        let (_, owners) = watch::channel(owners);
        let config = Config {
            home,
            folder: folder.0.clone(),
            settings,
            ui_token: TOKEN.to_owned(),
            env: std::collections::HashMap::new(),
        };
        let history = History::new(
            config,
            InternalCalls::new(watched.clone(), addr.port(), INTERNAL),
        );
        let door = FrontDoor::new(addr.port(), watched, owners, Limits::default())
            .with_history(Arc::new(history));
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            root,
            seen,
            _state: state,
            _engine: engine,
            _folder: folder,
        }
    }

    async fn send(
        &self,
        method: &str,
        target: &str,
        token: &str,
        body: &str,
    ) -> (u16, String, Vec<u8>) {
        let length = if method == "GET" {
            String::new()
        } else {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        };
        let request = format!(
            "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
            self.addr
        );
        Conn::open(self.addr).await.ask(request).await
    }

    /// The `data` of an answer as `json()` of the engine writes it.
    async fn data(&self, method: &str, target: &str, body: &str) -> Value {
        let (code, head, body) = self.send(method, target, TOKEN, body).await;
        let text = String::from_utf8_lossy(&body);
        assert_eq!(code, 200, "{method} {target}: {text}");
        assert_eq!(
            header(&head, "content-type"),
            Some("application/json; charset=utf-8"),
            "{method} {target}"
        );
        assert_eq!(
            header(&head, "cache-control"),
            Some("no-store"),
            "{method} {target}"
        );
        let answer: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(answer["ok"], true, "{method} {target}: {answer}");
        answer["data"].clone()
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.seen.lock().expect("lock poisoned").clone()
    }
}

#[tokio::test]
async fn every_route_needs_the_ui_token_in_its_header() {
    let front = Front::start().await;
    for (method, target) in ROUTES {
        let with_query = format!(
            "{target}{}t={TOKEN}",
            if target.contains('?') { '&' } else { '?' }
        );
        for token in ["", "no", &TOKEN[1..]] {
            for target in [target, &with_query] {
                let (code, _, body) = front.send(method, target, token, "{}").await;
                assert_eq!(
                    (code, &body[..]),
                    (403, &b"forbidden"[..]),
                    "{method} {target}"
                );
            }
        }
    }
    assert_eq!(front.asked(), Vec::new());
}

#[tokio::test]
async fn the_list_and_search_say_where_a_session_is_live() {
    let front = Front::start().await;
    let listed = front.data("GET", "/api/sessions", "").await;
    let row = |id: &str| {
        let rows = listed["sessions"].as_array().expect("rows");
        rows.iter().find(|r| r["id"] == id).expect("listed").clone()
    };
    assert_eq!(row("s1")["live"], json!({ "where": "main", "busy": true }));
    assert_eq!(
        row("s2")["live"],
        json!({ "where": "spoke", "laneId": "l1", "name": "Scout", "status": "working" })
    );
    let found = front
        .data("GET", "/api/sessions/search?q=LANE%27S", "")
        .await;
    assert_eq!(found["total"], 1);
    assert_eq!(found["hits"][0]["live"]["where"], "spoke");
    assert_eq!(
        front.asked()[0],
        ("POST /internal/history/live".to_owned(), json!({}))
    );
}

#[tokio::test]
async fn without_a_scanner_nothing_is_exported_and_the_block_is_recorded() {
    let front = Front::start().await;
    let can = front.data("GET", "/api/sessions/transfer", "").await;
    assert_eq!(
        (&can["project"], &can["sessions"]),
        (&json!("ws"), &json!(2))
    );
    assert_eq!(
        can["lanes"],
        json!([{ "id": "l1", "name": "Scout", "sessions": 1 }])
    );
    let done = front
        .data(
            "POST",
            "/api/sessions/export",
            r#"{"scope":{"kind":"project"}}"#,
        )
        .await;
    assert_eq!(
        (&done["ok"], &done["stage"], done.get("file")),
        (&json!(false), &json!("scanner"), None)
    );
    let block = front
        .asked()
        .into_iter()
        .find(|(request, _)| request == "POST /internal/security/block")
        .expect("recorded");
    assert_eq!(block.1["tool"], "session_export");
    assert_eq!(block.1["findings"], "scanner-unavailable");

    for (method, target, body, code, error) in [
        (
            "POST",
            "/api/sessions/transfer",
            "{}",
            405,
            "method not allowed",
        ),
        ("GET", "/api/sessions/export", "", 405, "method not allowed"),
        (
            "POST",
            "/api/sessions/export",
            "[]",
            400,
            "a JSON body is required",
        ),
        (
            "POST",
            "/api/sessions/import",
            "{}",
            400,
            "a history file is required",
        ),
    ] {
        let (got, _, answer) = front.send(method, target, TOKEN, body).await;
        let want = json!({ "ok": false, "error": error });
        let answer: Value = serde_json::from_slice(&answer).expect("JSON");
        assert_eq!((got, answer), (code, want), "{method} {target}");
    }
}

#[tokio::test]
async fn a_session_comes_with_the_steps_recorded_beside_it() {
    let front = Front::start().await;
    let page = front.data("GET", "/api/session?id=s1&limit=5", "").await;
    assert_eq!(page["messages"][0]["text"], "hello there");
    assert_eq!(page["userTotal"], 1);
    assert_eq!(page["steps"], json!([{ "turn": 1 }]));
    assert_eq!(
        front.asked(),
        vec![(
            "POST /internal/history/steps".to_owned(),
            json!({ "sessionId": "s1", "userTotal": 1 })
        )]
    );
}

#[tokio::test]
async fn the_timeline_restore_and_sweep_ask_nothing_of_the_engine() {
    let front = Front::start().await;
    let page = front.data("GET", "/api/timeline", "").await;
    assert_eq!(page["total"], 2);
    let (code, _, body) = front
        .send("GET", "/api/timeline?kind=other", TOKEN, "")
        .await;
    assert_eq!(
        (code, &body[..]),
        (
            400,
            &br#"{"ok":false,"error":"kind must be chat, lane, or ingest"}"#[..]
        )
    );
    let one = front
        .data("POST", "/api/timeline/session", r#"{"id":"s2"}"#)
        .await;
    assert_eq!(one["total"], 1);

    let archived = front.root.with_file_name("sessions-archive").join("w");
    std::fs::create_dir_all(&archived).expect("made");
    std::fs::rename(front.root.join("w/s2.jsonl"), archived.join("s2.jsonl")).expect("moved");
    let group = front.data("GET", "/api/sessions/archived", "").await;
    assert_eq!(group["sessions"][0]["id"], "s2");
    let back = front
        .data("POST", "/api/session/restore", r#"{"id":"s2"}"#)
        .await;
    assert_eq!(back, json!({ "ok": true, "restored": true }));
    assert!(front.root.join("w/s2.jsonl").exists());
    let swept = front.data("POST", "/api/sessions/ingest/clear", "{}").await;
    assert_eq!(swept, json!({ "ok": true, "cleared": 0 }));
    assert_eq!(front.asked(), Vec::new());

    // As the engine's handler answers a session asked for without an id.
    let (code, _, body) = front.send("GET", "/api/session", TOKEN, "").await;
    assert_eq!((code, &body[..]), (404, &b"not found"[..]));
}
