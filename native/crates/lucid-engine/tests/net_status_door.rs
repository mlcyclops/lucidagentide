// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `net-status` behind the front door, compared with `desktop/net_probe.ts` run by bun against the same
//! server on this computer.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use common::{Conn, Door, Folder, SmallEngine, bun, door_with, up};
use lucid_engine::netstat::NetStatus;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_updater::{Proxies, Web};
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// What `dev.ts` does for the route, over the real modules.
const TYPESCRIPT: &str = r#"
const { override, asksage, models, gap } = await Bun.stdin.json();
const { NetProbe } = await import("./desktop/net_probe.ts");
const { probeTargetFor } = await import("./desktop/renderer/net_status.ts");
let now = 0;
const probe = new NetProbe(undefined, () => (now += gap));
const out = [];
for (const model of models) out.push(await probe.check(probeTargetFor(model, { override: override ?? undefined, asksageBase: asksage })));
console.log(JSON.stringify(out));
"#;

/// A client that asks no proxy, whatever this computer's settings say.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the probe takes a client that may not be made"
)]
fn direct() -> Option<&'static Web> {
    static WEB: LazyLock<Web> =
        LazyLock::new(|| Web::with_proxies(Proxies::builder().build()).expect("a client"));
    Some(&WEB)
}

struct Front {
    door: Door,
    /// The request lines the TypeScript engine got.
    passed: Arc<Mutex<Vec<String>>>,
    _engine: SmallEngine,
}

/// A server that records each request line and answers it.
async fn server(answer: &'static str) -> (SmallEngine, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let server = SmallEngine::start(move |mut c: Conn| {
        let seen = Arc::clone(&seen);
        async move {
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                let line = head.split(" HTTP/").next().expect("a line").to_owned();
                seen.lock().expect("lock poisoned").push(line);
                c.send(answer).await;
            }
        }
    })
    .await;
    (server, asked)
}

async fn front(dir: &Folder, env: &[(&str, &str)]) -> Front {
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"net-status":"rust"}"#)
        .expect("a table");
    let (engine, passed) = server("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nthem").await;
    let env: HashMap<String, String> = env
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let group = Arc::new(NetStatus::new(&env, dir.0.join("lucid-gui.json"), direct));
    let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_locals(TOKEN.to_owned(), vec![group])
    })
    .await;
    Front {
        door,
        passed,
        _engine: engine,
    }
}

async fn send(front: &Front, path: &str, token: &str) -> (u16, Vec<u8>) {
    let addr = front.door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\n\r\n"
        ))
        .await;
    (status, body)
}

async fn view(front: &Front, model: &str) -> Value {
    let (status, body) = send(front, &format!("/api/net-status?model={model}"), TOKEN).await;
    assert_eq!(status, 200, "{model}");
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(body["ok"], true, "{model}");
    body["data"].clone()
}

/// The view without what depends on the clock and the wire: each time becomes `true`.
fn steady(mut view: Value) -> Value {
    for key in ["lastMs", "medianMs", "jitterMs", "lastOkAt", "checkedAt"] {
        if view[key].is_number() {
            view[key] = true.into();
        }
    }
    for ms in view["history"].as_array_mut().expect("a history") {
        if ms.is_number() {
            *ms = true.into();
        }
    }
    view
}

// Threads of its own: the server must answer while this one waits for bun.
#[tokio::test(flavor = "multi_thread")]
async fn a_probe_reads_as_that_of_typescript() {
    let dir = Folder::new();
    // A refusal is an answer: the host is reached.
    let (target, heads) = server("HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n").await;
    let url = format!("http://{}/probe", target.addr);
    let front = front(&dir, &[("LUCID_NET_PROBE_URL", &url)]).await;
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "override": url, "asksage": "", "models": ["claude", "gpt"], "gap": 2500 }),
    );
    assert_eq!(heads.lock().expect("lock poisoned").len(), 2);
    let first = view(&front, "claude").await;
    assert_eq!(steady(first.clone()), steady(theirs[0].clone()));
    // Inside the gap no probe is made and the summary is the same.
    assert_eq!(view(&front, "gpt").await, first);
    assert_eq!(
        heads.lock().expect("lock poisoned")[2..],
        ["HEAD /probe".to_owned()]
    );
    tokio::time::sleep(std::time::Duration::from_millis(2_600)).await;
    assert_eq!(steady(view(&front, "gpt").await), steady(theirs[1].clone()));
    assert_eq!(heads.lock().expect("lock poisoned").len(), 4);
}

#[tokio::test]
async fn a_dead_host_is_offline_and_the_gateway_is_the_settings_then_the_environment() {
    let dir = Folder::new();
    let (gateway, heads) = server("HTTP/1.1 204 No\r\n\r\n").await;
    let base = format!("http://{}/env/", gateway.addr);
    let front = front(&dir, &[("ASKSAGE_BASE_URL", &base)]).await;
    let seen = view(&front, "asksage%2Fgpt").await;
    assert_eq!(seen["target"], gateway.addr.to_string());
    // Nothing listens on port 9.
    std::fs::write(
        dir.0.join("lucid-gui.json"),
        r#"{"asksageBaseUrl":"http://127.0.0.1:9/"}"#,
    )
    .expect("writes");
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "override": null, "asksage": "http://127.0.0.1:9", "models": ["asksage"], "gap": 2500 }),
    );
    let dead = view(&front, "asksage%2Fgpt").await;
    assert_eq!(steady(dead), steady(theirs[0].clone()));
    assert_eq!(*heads.lock().expect("lock poisoned"), ["HEAD /env"]);
}

#[tokio::test]
async fn only_the_chats_own_model_is_left_to_typescript_and_the_token_is_needed() {
    let dir = Folder::new();
    let front = front(&dir, &[("LUCID_NET_PROBE_URL", "http://127.0.0.1:9/")]).await;
    for path in ["/api/net-status", "/api/net-status?model="] {
        assert_eq!(send(&front, path, TOKEN).await, (200, b"them".to_vec()));
    }
    assert_eq!(send(&front, "/api/net-status?model=a", "no").await.0, 403);
    assert_eq!(send(&front, "/api/net-status", "no").await.0, 403);
    assert_eq!(
        *front.passed.lock().expect("lock poisoned"),
        ["GET /api/net-status", "GET /api/net-status?model="]
    );
}
