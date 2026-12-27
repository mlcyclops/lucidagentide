// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `usage` behind the front door: what this program answers, what it leaves to the TypeScript engine, and
//! the comparison of the two. The engine here is a small one made for the test.

mod common;

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{Conn, Folder, SmallEngine, header, repo, soon, up};
use lucid_engine::compare::Compare;
use lucid_engine::engine::EngineState;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::usage::{Config, Usage};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The owner table with the group `usage` given to `owner`.
fn table(owner: &str) -> OwnerTable {
    let text =
        std::fs::read_to_string(repo().join("docs/parity/engine-owners.json")).expect("the table");
    let mut table: Value = serde_json::from_str(&text).expect("JSON");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "usage" {
            group["owner"] = json!(owner);
        }
    }
    OwnerTable::from_json(&table.to_string()).expect("a table")
}

fn config(home: &Path) -> Config {
    std::fs::create_dir_all(home.join("engine/harness/memory/migrations")).expect("made");
    let env: HashMap<String, String> = std::env::vars().filter(|(n, _)| n != "PATH").collect();
    Config::new(home.to_owned(), home.join("engine"), env, TOKEN.to_owned())
}

/// One session with one turn of a model.
fn session(home: &Path, id: &str) {
    let folder = home.join(".omp/agent/sessions/w");
    std::fs::create_dir_all(&folder).expect("made");
    let turn = r#"{"type":"message","message":{"model":"claude-x","usage":{"input":7,"cost":{"total":1}}}}"#;
    std::fs::write(folder.join(format!("2026_{id}.jsonl")), format!("{turn}\n")).expect("written");
}

/// What the engine got: the head and the body of each request.
type Got = mpsc::UnboundedReceiver<(String, Vec<u8>)>;

/// An engine that answers each request with what `answer` gives for it.
async fn engine(
    answer: impl Fn(&str, &[u8]) -> (u16, String) + Send + Sync + 'static,
) -> (SmallEngine, Got) {
    let (seen, got) = mpsc::unbounded_channel();
    let answer = Arc::new(answer);
    let engine = SmallEngine::start(move |mut c| {
        let (seen, answer) = (seen.clone(), Arc::clone(&answer));
        async move {
            while let Some(head) = c.head().await {
                let body = c.body(&head).await;
                let (status, reply) = answer(&head, &body);
                let _ = seen.send((head, body));
                c.send(format!(
                    "HTTP/1.1 {status} X\r\nX-Lucid-Channel-Proof: p\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                ))
                .await;
            }
        }
    })
    .await;
    (engine, got)
}

struct Front {
    addr: SocketAddr,
    state: watch::Sender<EngineState>,
}

impl Front {
    async fn start(
        engine: &SmallEngine,
        owner: &str,
        usage: Option<Arc<Usage>>,
        compare: Option<Arc<Compare>>,
    ) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, engine) = watch::channel(up(engine.addr));
        let (_, owners) = watch::channel(table(owner));
        let mut door = FrontDoor::new(addr.port(), engine, owners, Limits::default());
        if let Some(usage) = usage {
            door = door.with_usage(usage);
        }
        if let Some(compare) = compare {
            door = door.with_compare(compare);
        }
        tokio::spawn(door.serve(listener));
        Self { addr, state }
    }

    async fn send(
        &self,
        method: &str,
        target: &str,
        token: &str,
        body: &str,
    ) -> (u16, String, Vec<u8>) {
        let mut client = Conn::open(self.addr).await;
        let length = if method == "POST" {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        } else {
            String::new()
        };
        client
            .ask(format!(
                "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
                self.addr
            ))
            .await
    }

    async fn get(&self, target: &str) -> Value {
        let (status, head, body) = self.send("GET", target, TOKEN, "").await;
        assert_eq!(status, 200, "{head}");
        serde_json::from_slice(&body).expect("JSON")
    }
}

#[tokio::test]
async fn reads_are_answered_here_and_only_with_the_ui_token() {
    let home = Folder::new();
    session(&home.0, "a");
    let (engine, mut got) = engine(|_, _| (200, "engine".to_owned())).await;
    let usage = Arc::new(Usage::new(config(&home.0)));
    let front = Front::start(&engine, "rust", Some(usage), None).await;

    for token in ["", "no", &TOKEN[1..]] {
        for target in [
            "/api/usage",
            "/api/budget",
            "/api/memory",
            "/api/code-activity",
            "/api/usage/limits",
        ] {
            let (status, head, body) = front.send("GET", target, token, "").await;
            assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{target}");
            assert_eq!(header(&head, "connection"), None, "the connection stays");
        }
    }
    let (status, head, body) = front.send("GET", "/api/usage", TOKEN, "").await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&head, "content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(header(&head, "cache-control"), Some("no-store"));
    let data: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(
        (&data["ok"], &data["data"]["totals"]["tokens"]),
        (&json!(true), &json!(7))
    );
    assert_eq!(
        front.get("/api/budget").await,
        json!({ "ok": true, "data": null })
    );
    assert_eq!(
        front.get("/api/code-activity").await["data"]["countedAt"],
        Value::Null
    );
    assert!(front.get("/api/code-activity?count=1").await["data"]["countedAt"].is_string());
    assert!(got.try_recv().is_err(), "the engine was asked nothing");
}

#[tokio::test]
async fn what_typescript_owns_and_what_rests_on_it_is_passed_on() {
    let home = Folder::new();
    let (engine, mut got) = engine(|_, _| (200, "engine".to_owned())).await;
    let usage = Arc::new(Usage::new(config(&home.0)));
    let typescript = Front::start(&engine, "typescript", Some(Arc::clone(&usage)), None).await;
    let rust = Front::start(&engine, "rust", Some(usage), None).await;
    for (front, target) in [
        (&typescript, "/api/usage"),
        (&typescript, "/api/memory"),
        (&rust, "/api/ratelimits?force=1"),
    ] {
        let (status, _, body) = front.send("GET", target, "any", "").await;
        assert_eq!((status, &body[..]), (200, &b"engine"[..]), "{target}");
        let (head, _) = soon("the request", got.recv()).await.expect("a request");
        assert!(head.starts_with(&format!("GET {target} ")), "{head}");
    }
}

#[tokio::test]
async fn a_group_given_to_this_program_without_its_state_is_not_served() {
    let home = Folder::new();
    let (engine, _got) = engine(|_, _| (200, String::new())).await;
    let front = Front::start(&engine, "rust", None, None).await;
    let (status, _, _) = front.send("GET", "/api/usage", TOKEN, "").await;
    assert_eq!(status, 501);
    drop(home);
}

#[tokio::test]
async fn a_report_goes_to_the_engine_as_it_came_and_is_kept_when_the_engine_took_it() {
    let home = Folder::new();
    let report = |provider: &str| {
        format!(r#"{{"provider":"{provider}","headers":{{"x-codex-primary-used-percent":"41"}}}}"#)
    };
    let (engine, mut got) = engine(|_, body| {
        let took = String::from_utf8_lossy(body);
        if took.contains("refused") {
            (403, "forbidden".to_owned())
        } else {
            let recorded = !took.contains("unknown");
            (
                200,
                format!(r#"{{"ok":true,"data":{{"recorded":{recorded}}}}}"#),
            )
        }
    })
    .await;
    let front = Front::start(
        &engine,
        "rust",
        Some(Arc::new(Usage::new(config(&home.0)))),
        None,
    )
    .await;

    for provider in ["refused", "unknown", "openai-codex"] {
        let body = report(provider);
        let (status, head, reply) = front
            .send("POST", "/api/usage/limits/report?t=agent", "", &body)
            .await;
        let (sent_head, sent) = soon("the report", got.recv()).await.expect("a request");
        assert!(
            sent_head.starts_with("POST /api/usage/limits/report?t=agent HTTP/1.1\r\n"),
            "{sent_head}"
        );
        assert_eq!(sent, body.as_bytes());
        assert_eq!(
            header(&head, "x-lucid-channel-proof"),
            Some("p"),
            "the reply is the engine's"
        );
        assert_eq!(status, if provider == "refused" { 403 } else { 200 });
        assert_ne!(reply, b"", "the engine's reply");
    }
    let view = front.get("/api/usage/limits").await;
    let providers = view["data"]["providers"].as_array().expect("providers");
    assert_eq!(providers.len(), 1, "{view}");
    assert_eq!(
        (&providers[0]["provider"], &providers[0]["peak"]["percent"]),
        (&json!("openai-codex"), &json!(41))
    );

    // Too large to hold: passed on as a stream and kept by nobody here.
    let large = format!(
        r#"{{"provider":"xai","pad":"{}","headers":{{"x-codex-primary-used-percent":"1"}}}}"#,
        "x".repeat(70_000)
    );
    let (status, ..) = front
        .send("POST", "/api/usage/limits/report", "", &large)
        .await;
    assert_eq!(status, 200);
    assert_eq!(got.recv().await.expect("a request").1.len(), large.len());
    assert_eq!(
        front.get("/api/usage/limits").await["data"]["providers"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
}

#[tokio::test]
async fn the_memory_view_asks_which_session_is_open_and_passes_on_what_it_cannot_read() {
    let home = Folder::new();
    session(&home.0, "open1");
    session(&home.0, "other2");
    let (engine, mut got) = engine(|head, _| {
        if head.starts_with("GET /api/session/busy ") {
            (
                200,
                r#"{"ok":true,"data":{"busy":null,"sessionId":"open1"}}"#.to_owned(),
            )
        } else {
            (200, "engine".to_owned())
        }
    })
    .await;
    let front = Front::start(
        &engine,
        "rust",
        Some(Arc::new(Usage::new(config(&home.0)))),
        None,
    )
    .await;

    let view = front.get("/api/memory").await;
    let path = view["data"]["session"]["path"].as_str().expect("a session");
    assert!(
        path.starts_with('~') && path.ends_with("2026_open1.jsonl"),
        "{path}"
    );
    assert_eq!(view["data"]["session"]["prompts"], json!([7]));
    let (head, _) = soon("the question", got.recv()).await.expect("a request");
    assert!(
        head.starts_with("GET /api/session/busy HTTP/1.1\r\n"),
        "{head}"
    );
    assert_eq!(header(&head, "x-lucid-token"), Some(TOKEN));
    assert_eq!(
        header(&head, "host"),
        Some(front.addr.to_string().as_str()),
        "the public port"
    );

    // The database is newer than its summary: only TypeScript can read it.
    std::fs::write(home.0.join("engine/agent_obs.duckdb"), "newer").expect("written");
    let (status, _, body) = front.send("GET", "/api/memory", TOKEN, "").await;
    assert_eq!((status, &body[..]), (200, &b"engine"[..]));
}

#[tokio::test]
async fn without_the_engine_only_what_needs_it_fails() {
    let home = Folder::new();
    let (engine, _got) = engine(|_, _| (200, String::new())).await;
    let front = Front::start(
        &engine,
        "rust",
        Some(Arc::new(Usage::new(config(&home.0)))),
        None,
    )
    .await;
    front
        .state
        .send_replace(EngineState::Down("gone".to_owned()));
    assert_eq!(front.get("/api/usage").await["ok"], true);
    let (status, _, body) = front.send("GET", "/api/memory", TOKEN, "").await;
    assert_eq!(status, 503, "{}", String::from_utf8_lossy(&body));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compared_answers_leave_the_user_and_the_files_alone() {
    let home = Folder::new();
    session(&home.0, "a");
    let config = config(&home.0);
    std::fs::create_dir_all(&config.files).expect("made");
    let ledger = config.files.join("lucid-usage-ledger.json");
    std::fs::write(&ledger, "{}").expect("written");

    // The engine's answer is this program's own with a moment of its own and one planted difference.
    let own = {
        let front_engine = engine(|_, _| (200, String::new())).await.0;
        let mut scratch = config.clone();
        scratch.files = home.0.join("scratch");
        std::fs::create_dir_all(&scratch.files).expect("made");
        let front = Front::start(
            &front_engine,
            "rust",
            Some(Arc::new(Usage::new(scratch))),
            None,
        )
        .await;
        front.get("/api/usage").await
    };
    let mut theirs = own.clone();
    theirs["data"]["generatedAt"] = json!("another moment");
    theirs["data"]["totals"]["tokens"] = json!(8);
    let theirs = theirs.to_string();
    let answer = theirs.clone();
    // The comparison's request is held until the user has the answer.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let (engine, mut got) = engine(move |head, _| {
        if header(head, "x-lucid-compare").is_some() {
            let _ = held
                .lock()
                .expect("lock poisoned")
                .recv_timeout(common::HANG);
        }
        (200, answer.clone())
    })
    .await;
    let (found, mut findings) = mpsc::unbounded_channel();
    let compare = Compare::new(
        config,
        home.0.join("copies"),
        Box::new(move |line| {
            let _ = found.send(line);
        }),
    )
    .expect("made");
    let front = Front::start(&engine, "typescript", None, Some(Arc::new(compare))).await;

    let (status, _, body) = front.send("GET", "/api/usage", TOKEN, "").await;
    assert_eq!(
        (status, body),
        (200, theirs.into_bytes()),
        "the owner's answer, byte for byte"
    );
    release.send(()).expect("the engine waits");
    let line = soon("the finding", findings.recv())
        .await
        .expect("a finding");
    assert_eq!(
        line,
        "compare GET /api/usage: differs at /data/totals/tokens"
    );
    for _ in 0..2 {
        soon("both requests", got.recv()).await.expect("a request");
    }
    // A read that starts work is asked once.
    let (status, ..) = front
        .send("GET", "/api/code-activity?count=1", TOKEN, "")
        .await;
    assert_eq!(status, 200);
    let (recount, _) = soon("the recount", got.recv()).await.expect("a request");
    assert_eq!(header(&recount, "x-lucid-compare"), None, "{recount}");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(got.try_recv().is_err(), "it was repeated");
    assert_eq!(
        std::fs::read_to_string(&ledger).expect("there"),
        "{}",
        "the real file is not written"
    );
    assert!(
        std::fs::read_to_string(home.0.join("copies/lucid-usage-ledger.json"))
            .expect("the copy")
            .contains("claude-x")
    );
}
