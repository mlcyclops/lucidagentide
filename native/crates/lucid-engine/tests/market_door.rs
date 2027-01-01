// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `market` behind the front door, compared with `desktop/market_auth_routes.ts` run by bun on the same
//! requests, and each side reading the vault the other wrote. The vault's master key is in a file of the test's folder,
//! the values are made up, and nothing goes on the network.

mod common;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{Conn, Door, Folder, SmallEngine, bun, door_with, header, up};
use lucid_engine::market::{Market, Transport};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_vault::engine_vault::{
    EngineVault, MasterMiss, MasterRead, OsKeyStore, VaultBackendKind, VaultKey,
};
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use lucid_vault::market_token::{FetchError, FetchResponse};
use lucid_vault::vault_store::VaultStore;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The routes over the real module, with the vault of `dir` and its master key in `dir/master.bin`. Google's answers
/// are `google`, in turn; `null` is no answer.
const TYPESCRIPT: &str = r#"
const { readFileSync, writeFileSync } = await import("node:fs");
const { dir, calls, google = [] } = await Bun.stdin.json();
const asked = [];
const fetchImpl = async (url, init) => {
  asked.push([url, init.body]);
  const answer = google.shift();
  if (!answer) throw new Error("offline");
  return new Response(answer[1], { status: answer[0] });
};
process.env.LUCID_GUI_SETTINGS_FILE = dir + "/lucid-gui.json";
delete process.env.LUCID_ENGINE_VAULT_DIR;
const { _setVaultBackendForTest } = await import("./desktop/engine_vault.ts");
const { handleMarketAuthRoutes } = await import("./desktop/market_auth_routes.ts");
const key = dir + "/master.bin";
_setVaultBackendForTest(() => ({ kind: "dpapi",
  read: () => { try { return readFileSync(key); } catch { return { missing: "absent" }; } },
  create: (k) => { writeFileSync(key, k); return true; } }));
const out = [];
for (const [method, path, body] of calls) {
  const init = { method, headers: { "x-lucid-token": "t" }, ...(method === "GET" ? {} : { body }) };
  const r = await handleMarketAuthRoutes(new Request("http://x" + path, init), path, { uiToken: "t", fetchImpl });
  out.push([r.status, await r.json(), r.headers.get("content-type"), r.headers.get("cache-control")]);
}
if (google.length) throw new Error("answers left over");
if (asked.length) out.push(asked);
console.log(JSON.stringify(out));
"#;

/// The key store of the script above.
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

fn market(dir: &Path) -> Market {
    let crypto = Arc::new(FipsCrypto::probe(FipsPolicy::new(None, None, None)));
    let store = FileStore(dir.join("master.bin"));
    let vault = EngineVault::with_store(
        &dir.join("lucid-engine-vault"),
        crypto,
        Some(Box::new(store)),
    );
    Market::new(VaultStore::new(vault))
}

struct Front {
    door: Door,
    passed: Arc<Mutex<Vec<String>>>,
    _engine: SmallEngine,
}

async fn front(dir: &Path) -> Front {
    front_of(market(dir)).await
}

async fn front_of(market: Market) -> Front {
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"market":"rust"}"#)
        .expect("a table");
    let passed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&passed);
    let engine = SmallEngine::start(move |mut c: Conn| {
        let seen = Arc::clone(&seen);
        async move {
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                let line = head.split(" HTTP/").next().expect("a line").to_owned();
                seen.lock().expect("lock poisoned").push(line);
                c.send("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nthem")
                    .await;
            }
        }
    })
    .await;
    let group = Arc::new(market);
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

async fn send(
    front: &Front,
    method: &str,
    path: &str,
    token: &str,
    body: &str,
) -> (u16, String, Vec<u8>) {
    let addr = front.door.addr;
    Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await
}

/// One answer as the script prints it.
async fn answer(front: &Front, call: &(&str, &str, String)) -> Value {
    let (method, path, body) = call;
    let (status, head, body) = send(front, method, path, TOKEN, body).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    json!([
        status,
        body,
        header(&head, "content-type"),
        header(&head, "cache-control")
    ])
}

fn record(more: &Value) -> String {
    let mut record = json!({ "idToken": "made-up-id", "expiresAt": 1_790_000_000_000_u64,
        "refreshToken": "made-up-refresh" });
    for (k, v) in more.as_object().expect("an object") {
        record[k] = v.clone();
    }
    json!({ "record": record }).to_string()
}

#[tokio::test]
async fn every_answer_is_that_of_typescript() {
    let (rust, typescript) = (Folder::new(), Folder::new());
    let front = front(&rust.0).await;
    let auth = "/api/market/auth";
    let receipts = "/api/market/receipts";
    let clear = "/api/market/auth/clear";
    let calls: Vec<(&str, &str, String)> = vec![
        ("GET", auth, String::new()),
        ("GET", receipts, String::new()),
        ("POST", auth, record(&json!({ "email": "a@example.com" }))),
        ("GET", auth, String::new()),
        (
            "POST",
            auth,
            record(
                &json!({ "driveToken": "made-up-drive", "driveExpiresAt": 1_790_000_100_000_u64 }),
            ),
        ),
        ("GET", auth, String::new()),
        ("POST", auth, record(&json!({ "expiresAt": 0 }))),
        ("POST", auth, "{}".to_owned()),
        ("POST", auth, "[1]".to_owned()),
        ("POST", auth, "not json".to_owned()),
        ("POST", auth, String::new()),
        (
            "POST",
            auth,
            format!("{{\"record\":\"{}\"}}", "x".repeat(70_000)),
        ),
        (
            "POST",
            receipts,
            json!({ "set": { "b-world": 2, "a.world_1": 1, "Bad": 3, "c": "4", "d": -1 } })
                .to_string(),
        ),
        ("GET", receipts, String::new()),
        (
            "POST",
            receipts,
            json!({ "set": { "b-world": 1, "a.world_1": 9 }, "drop": ["b-world", 7] }).to_string(),
        ),
        ("GET", receipts, String::new()),
        (
            "POST",
            receipts,
            json!({ "set": [], "drop": "x" }).to_string(),
        ),
        (
            "POST",
            receipts,
            json!({ "drop": ["a.world_1"] }).to_string(),
        ),
        ("GET", receipts, String::new()),
        ("GET", clear, String::new()),
        ("PUT", auth, "{}".to_owned()),
        ("DELETE", receipts, "{}".to_owned()),
        ("GET", "/api/market/auth/renew", String::new()),
        ("POST", clear, "{}".to_owned()),
        ("GET", auth, String::new()),
    ];
    let theirs = bun(TYPESCRIPT, &json!({ "dir": typescript.0, "calls": calls }));
    for (i, call) in calls.iter().enumerate() {
        let ours = answer(&front, call).await;
        assert_eq!(ours, theirs[i], "{} {} {}", i, call.0, call.1);
    }
    assert!(front.passed.lock().expect("lock poisoned").is_empty());
}

#[tokio::test]
async fn each_side_reads_the_vault_the_other_wrote() {
    let dir = Folder::new();
    let front = front(&dir.0).await;
    let (auth, receipts) = ("/api/market/auth", "/api/market/receipts");
    let written: Vec<(&str, &str, String)> = vec![
        (
            "POST",
            auth,
            record(&json!({ "email": "rust@example.com" })),
        ),
        ("POST", receipts, r#"{"set":{"w1":5}}"#.to_owned()),
    ];
    for call in &written {
        assert_eq!(answer(&front, call).await[0], 200);
    }
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "dir": dir.0, "calls": [
            ["GET", auth, ""], ["GET", receipts, ""],
            ["POST", receipts, r#"{"set":{"w2":6}}"#],
        ] }),
    );
    assert_eq!(theirs[0][1]["data"]["view"]["email"], "rust@example.com");
    assert_eq!(theirs[1][1]["data"]["receipts"], json!({ "w1": 5 }));
    let read = answer(&front, &("GET", receipts, String::new())).await;
    assert_eq!(read[1]["data"]["receipts"], json!({ "w2": 6, "w1": 5 }));
}

#[tokio::test]
async fn the_token_is_needed() {
    let dir = Folder::new();
    let front = front(&dir.0).await;
    let renew = "/api/market/auth/renew";
    for path in [
        "/api/market/auth",
        "/api/market/auth/clear",
        renew,
        "/api/market/receipts",
    ] {
        let (status, _, _) = send(&front, "POST", path, "no", "{}").await;
        assert_eq!(status, 403, "{path}");
    }
    assert!(front.passed.lock().expect("lock poisoned").is_empty());
    assert!(
        !dir.0.join("lucid-engine-vault").exists(),
        "nothing opened a vault"
    );
}

#[tokio::test]
async fn a_vault_that_does_not_open_refuses_a_change_and_stays_as_it_is() {
    let dir = Folder::new();
    let (auth, receipts) = ("/api/market/auth", "/api/market/receipts");
    let signed_in = front(&dir.0).await;
    let call = ("POST", auth, record(&json!({})));
    assert_eq!(answer(&signed_in, &call).await[0], 200);
    drop(signed_in);
    std::fs::write(dir.0.join("master.bin"), [9u8; 32]).expect("another key");
    let vault = dir.0.join("lucid-engine-vault");
    let files = || {
        let mut names: Vec<String> = std::fs::read_dir(&vault)
            .expect("the vault folder")
            .map(|e| {
                e.expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.starts_with("secrets.v1"))
            .collect();
        names.sort();
        let bytes = std::fs::read(vault.join("secrets.v1.json")).expect("the vault");
        (names, bytes)
    };
    let before = files();
    let calls: Vec<(&str, &str, String)> = vec![
        ("POST", auth, record(&json!({ "email": "b@example.com" }))),
        ("POST", receipts, r#"{"set":{"w1":5}}"#.to_owned()),
        ("POST", receipts, r#"{"drop":["w1"]}"#.to_owned()),
    ];
    let front = front(&dir.0).await;
    let mut ours = Vec::new();
    for call in &calls {
        ours.push(answer(&front, call).await);
        assert_eq!(files(), before, "after {} {}", call.1, call.2);
    }
    let theirs = bun(TYPESCRIPT, &json!({ "dir": dir.0, "calls": calls }));
    assert_eq!(files(), before, "after TypeScript");
    for (i, ours) in ours.iter().enumerate() {
        assert_eq!(ours, &theirs[i], "{} {}", calls[i].1, calls[i].2);
        assert_eq!(ours[0], 500);
        assert_eq!(
            ours[1]["error"],
            "the key store could not be opened, so nothing was changed"
        );
    }
}

/// Google's answers to come: a status and a body, or none.
type Answers = VecDeque<Option<(u16, String)>>;

/// The answer with `expiresAt` as whole minutes from `start`, so that both sides' clocks read the same.
fn minutes(mut answer: Value, start: i64) -> Value {
    let expires = &mut answer[1]["data"]["view"]["expiresAt"];
    if let Some(at) = expires.as_i64() {
        *expires = ((at - start + 30_000).div_euclid(60_000)).into();
    }
    answer
}

#[tokio::test]
async fn a_renewal_asks_and_answers_as_typescript_does() {
    let (rust, typescript) = (Folder::new(), Folder::new());
    let google: Arc<Mutex<Answers>> = Arc::default();
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let transport: Transport = {
        let (google, asked) = (Arc::clone(&google), Arc::clone(&asked));
        Box::new(move |request| {
            asked
                .lock()
                .expect("lock poisoned")
                .push(json!([request.url, request.body]));
            let answer = google.lock().expect("lock poisoned").pop_front().flatten();
            let (status, body) = answer.ok_or(FetchError)?;
            Ok(FetchResponse { status, body })
        })
    };
    let front = front_of(market(&rust.0).with_transport(transport)).await;
    let start = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("fits");

    let (auth, renew) = ("/api/market/auth", "/api/market/auth/renew");
    let call = |body: Value| ("POST", renew, body.to_string());
    let calls = [
        call(json!({ "apiKey": "made-up key&" })),
        (
            "POST",
            auth,
            record(&json!({ "expiresAt": 4_000_000_000_000_u64 })),
        ),
        call(json!({ "apiKey": "made-up key&" })),
        call(json!({ "apiKey": "made-up key&", "force": true })),
        call(json!({ "apiKey": "made-up key&", "force": true })),
        call(json!({ "apiKey": "made-up key&", "force": true })),
        call(json!({ "apiKey": "k".repeat(201), "force": true })),
        call(json!({ "apiKey": 7, "force": true })),
        // The window is cut to an hour, which the renewed token is inside of.
        call(json!({ "apiKey": "made-up key&", "skewMs": 1e12 })),
        call(json!({ "apiKey": "made-up key&", "skewMs": -5 })),
        call(json!({ "apiKey": "made-up key&", "force": true })),
        ("GET", auth, String::new()),
        ("GET", renew, String::new()),
    ];
    let answers = [
        Some((
            200,
            json!({ "id_token": "new-id", "refresh_token": "new refresh", "expires_in": "3600" })
                .to_string(),
        )),
        Some((500, "down".to_owned())),
        None,
        Some((200, json!({ "id_token": "newer-id" }).to_string())),
        Some((
            400,
            json!({ "error": { "message": "TOKEN_EXPIRED : gone" } }).to_string(),
        )),
    ];
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "dir": typescript.0, "calls": calls, "google": answers }),
    );
    google.lock().expect("lock poisoned").extend(answers);
    for (i, call) in calls.iter().enumerate() {
        let ours = answer(&front, call).await;
        assert_eq!(
            minutes(ours, start),
            minutes(theirs[i].clone(), start),
            "{i} {} {}",
            call.1,
            call.2
        );
    }
    assert_eq!(
        Value::from(asked.lock().expect("lock poisoned").clone()),
        theirs[calls.len()]
    );
    assert!(google.lock().expect("lock poisoned").is_empty());
    assert!(front.passed.lock().expect("lock poisoned").is_empty());
}
