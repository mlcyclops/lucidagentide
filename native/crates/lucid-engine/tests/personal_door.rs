// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `personal` in the front door: its routes step by step beside `desktop/personal.ts` run by bun, each in a
//! home of its own, and the door of the TypeScript engine, against a stand-in that proves itself, owns the settings
//! file and answers as its model. Every passphrase and fact is made up.

mod common;

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{Conn, Folder, SmallEngine, bun_at, header, prove, repo, who};
use lucid_base::common_lock::group_lock;
use lucid_base::origin_guard::ReqShape;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owner_switch::Guards;
use lucid_engine::owners::OwnerTable;
use lucid_engine::personal::{Config, Personal};
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::settings_link::SettingsLink;
use lucid_features::lanes::channel::{channel_proof, channel_request_mac};
use lucid_settings::change::Change;
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{FollowUp, Owner, Request as SettingsRequest};
use lucid_settings::registry::Effect;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use lucid_vault::personal::LOCK as STORE_LOCK;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const INTERNAL: &str = "internal-token-of-this-start-0123";
const SETTINGS_TOKEN: &str = "settings-token-of-this-start-0123";
const DOOR_KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const PASS: &str = "a-made-up-passphrase";
const EXTRACTED: &str = r#"[{"kind":"user:preference","entity":"teal cluster","statement":"Deploys to the teal cluster.","confidence":0.9}]"#;

struct NoVault;

impl Vault for NoVault {
    fn read(&self) -> Result<std::collections::BTreeMap<String, Secret>, VaultError> {
        Ok(std::collections::BTreeMap::new())
    }

    fn write(&self, _: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        Ok(())
    }

    fn update(&self, _: &mut VaultChange<'_>) -> Result<(), VaultError> {
        Ok(())
    }
}

struct Nothing;

impl FollowUp for Nothing {
    fn run(&self, _: Effect, _: &[Change]) -> Result<(), String> {
        Ok(())
    }
}

/// What the stand-in was asked.
struct Stand {
    /// `METHOD path`, the head and the body of each request after the health question.
    seen: Mutex<Vec<(String, String, Value)>>,
    settings: Owner,
    /// The questions to the model it answers before the connection closes without an answer.
    answers: AtomicU64,
    /// One permit for each answer of the model; a test takes them away to make the model answer late.
    model: Semaphore,
}

impl Stand {
    async fn serve(self: Arc<Self>, mut c: Conn, who: Identity) {
        if !prove(&mut c, &who).await {
            return;
        }
        while let Some(head) = c.head().await {
            let bytes = c.body(&head).await;
            let request = head.split(" HTTP/").next().expect("a line").to_owned();
            let path = request.split(' ').nth(1).expect("a path").to_owned();
            let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            self.seen
                .lock()
                .expect("lock poisoned")
                .push((request, head.clone(), body));
            if path == "/internal/complete"
                && self
                    .answers
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                    .is_err()
            {
                return;
            }
            if path == "/internal/complete" {
                self.model.acquire().await.expect("open").forget();
            }
            let (code, answer) = match &*path {
                "/internal/complete" => (
                    200,
                    json!({ "ok": true, "data": { "text": EXTRACTED } }).to_string(),
                ),
                "/internal/settings/change" => {
                    let shape = ReqShape {
                        method: "POST".to_owned(),
                        host: header(&head, "host").map(str::to_owned),
                        origin: None,
                        content_type: header(&head, "content-type").map(str::to_owned),
                    };
                    let answer = self.settings.handle(&SettingsRequest {
                        shape: &shape,
                        port: who.public_port,
                        token: header(&head, "x-lucid-internal"),
                        body: &bytes,
                    });
                    (answer.status, answer.body)
                }
                _ => (200, r#"{"from":"engine"}"#.to_owned()),
            };
            c.send(format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            ))
            .await;
        }
    }
}

struct Front {
    addr: std::net::SocketAddr,
    owners: watch::Sender<OwnerTable>,
    stand: Arc<Stand>,
    personal: Arc<Personal>,
    guards: Guards,
    /// The engine counts as up as long as its sender lives.
    _state: watch::Sender<EngineState>,
    _engine: SmallEngine,
}

impl Front {
    async fn start(home: &Path) -> Self {
        let settings = home.join(".omp").join("lucid-gui.json");
        std::fs::create_dir_all(home.join(".omp")).expect("made");
        let owner = Owner::open(
            &settings,
            SETTINGS_TOKEN,
            Arc::new(SystemClock::default()),
            Arc::new(NoVault),
            Box::new(Nothing),
            Arc::new(|_: &str| {}),
        )
        .expect("the settings");
        let stand = Arc::new(Stand {
            seen: Mutex::default(),
            settings: owner,
            answers: AtomicU64::new(u64::MAX),
            model: Semaphore::new(Semaphore::MAX_PERMITS),
        });
        let file = home.join("engine.sock");
        let it = who();
        let (serving, identity) = (Arc::clone(&stand), it.clone());
        let engine = SmallEngine::on_file(&file, move |c| {
            Arc::clone(&serving).serve(c, identity.clone())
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
        let (owners, served) = watch::channel(OwnerTable::embedded());
        let calls = InternalCalls::new(watched.clone(), addr.port(), INTERNAL);
        let personal = Personal::new(Config {
            home: home.to_path_buf(),
            folder: repo(),
            env: std::env::vars().collect::<HashMap<_, _>>(),
            settings_file: settings.clone(),
            settings: SettingsLink::new(watched.clone(), SETTINGS_TOKEN, settings),
            complete: Some(calls.clone()),
            door_key: DOOR_KEY.to_owned(),
        });
        let guards = Guards::default();
        personal.start(served.clone(), guards.clone());
        // The scanner may still be starting on a loaded host, and what it has not answered for counts as blocked.
        let scanning = Arc::clone(&personal);
        tokio::task::spawn_blocking(move || {
            let until = std::time::Instant::now() + Duration::from_mins(2);
            while !scanning.scanner_answers() {
                assert!(
                    std::time::Instant::now() < until,
                    "the scanner does not answer"
                );
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .await
        .expect("the scanner answers");
        let door = FrontDoor::new(addr.port(), watched, served, Limits::default())
            .with_internal(calls)
            .with_locals(UI.to_owned(), vec![Arc::<Personal>::clone(&personal)])
            .with_personal(Arc::clone(&personal));
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            owners,
            stand,
            personal,
            guards,
            _state: state,
            _engine: engine,
        }
    }

    async fn send(&self, method: &str, target: &str, token: &str, body: &str) -> (u16, String) {
        let length = if method == "GET" {
            String::new()
        } else {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        };
        let (status, _, body) = Conn::open(self.addr)
            .await
            .ask(format!(
                "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
                self.addr
            ))
            .await;
        (status, String::from_utf8(body).expect("text"))
    }

    async fn ask(&self, method: &str, target: &str, body: &Value) -> Value {
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let (mut status, mut answer) = self.send(method, target, UI, &body).await;
        // A plain setting whose owner did not answer within five seconds is not confirmed. Set again it is the same.
        let setting = ["/api/personal/scope", "/api/personal/enable"].contains(&target);
        for _ in 0..3 {
            if !(setting && status == 500) {
                break;
            }
            (status, answer) = self.send(method, target, UI, &body).await;
        }
        assert_eq!(status, 200, "{method} {target}: {answer}");
        serde_json::from_str(&answer).expect("JSON")
    }

    /// A request of the door, signed as the TypeScript engine signs it. Gives the status, the body and whether the
    /// answer is proven.
    async fn knock(&self, key: &str, nonce: &str, path: &str, body: &str) -> (u16, Value, bool) {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_millis()
            .to_string();
        let mac = channel_request_mac(key, nonce, "POST", path, &time, body.as_bytes());
        let (status, head, answer) = Conn::open(self.addr)
            .await
            .ask(format!(
                "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 x-lucid-channel-nonce: {nonce}\r\nx-lucid-channel-time: {time}\r\nx-lucid-channel-mac: {mac}\r\n\r\n{body}",
                self.addr,
                body.len()
            ))
            .await;
        let proven = header(&head, "x-lucid-channel-proof")
            .is_some_and(|proof| proof == channel_proof(key, &mac, status, &answer));
        let answer = serde_json::from_slice(&answer).unwrap_or(Value::Null);
        (status, answer, proven)
    }

    /// The data of a signed request that must succeed.
    async fn op(&self, op: &str, body: Value) -> Value {
        static NONCE: AtomicU64 = AtomicU64::new(1);
        let nonce = format!("{:032x}", NONCE.fetch_add(1, Ordering::Relaxed));
        let path = format!("/internal/personal/{op}");
        let (status, answer, proven) = self.knock(DOOR_KEY, &nonce, &path, &body.to_string()).await;
        assert!(status == 200 && proven, "{op}: {status} {answer}");
        answer["data"].clone()
    }
}

/// The handlers of `desktop/dev.ts` over the real modules, one step after the other. `$HOME` stands for the home of
/// this side.
const TYPESCRIPT: &str = r#"
const p = await import("./desktop/personal.ts");
const jobs = await import("./desktop/import_job.ts");
const { steps } = await Bun.stdin.json();
const here = (v) => typeof v === "string" ? v.replaceAll("$HOME", process.env.HOME) : Array.isArray(v) ? v.map(here) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, here(x)])) : v;
const str = (v) => v == null ? "" : String(v);
const out = [];
let seen = null;
const ids = (v) => seen ? JSON.parse(JSON.stringify(v).replaceAll("$NODE0", seen.nodes[0].id).replaceAll("$NODE1", seen.nodes[1].id).replaceAll("$FACT", seen.facts[0].id)) : v;
for (const s of steps) {
  const b = ids(here(s.body ?? {}));
  const url = new URL("http://x" + s.path);
  const path = url.pathname;
  let data;
  if (path === "/api/personal") data = p.personalStatus();
  else if (path === "/api/personal/enable") { p.enablePersonal(!!b.enabled); data = p.personalStatus(); }
  else if (path === "/api/personal/setup") data = p.setupPersonal(str(b.passphrase));
  else if (path === "/api/personal/unlock") data = p.unlockPersonal(str(b.passphrase));
  else if (path === "/api/personal/unlock-key") data = p.unlockPersonalWithKey(str(b.dek));
  else if (path === "/api/personal/passphrase") data = p.changePersonalPassphrase(b.which === "cui" ? "cui" : "main", str(b.current), str(b.next));
  else if (path === "/api/personal/lock") data = p.lockPersonal();
  else if (path === "/api/personal/scope") { p.setScope(String(b.scope ?? "personal")); data = p.personalStatus(); }
  else if (path === "/api/personal/cui/setup") data = p.setupCui(str(b.passphrase));
  else if (path === "/api/personal/cui/unlock") data = p.unlockCui(str(b.passphrase));
  else if (path === "/api/personal/cui/lock") data = p.lockCui();
  else if (path === "/api/personal/cui/migrate") data = p.migrateCuiIntoStore();
  else if (path === "/api/personal/cui/destroy") data = p.destroyCui();
  else if (path === "/api/personal/graph") data = p.personalGraph(url.searchParams.get("scope") ?? undefined);
  else if (path === "/api/personal/forget") data = p.forgetFact(str(b.factId));
  else if (path === "/api/personal/relate") data = p.relateEntities(str(b.from), str(b.to), b.relation == null ? undefined : String(b.relation));
  else if (path === "/api/personal/unrelate") data = p.unrelateEntities(str(b.from), str(b.to), b.relation == null ? undefined : String(b.relation));
  else if (path === "/api/personal/vault") data = p.exportVault({ scopes: Array.isArray(b.scopes) ? b.scopes.map(String).filter((x) => x === "personal" || x === "work" || x === "cui") : undefined, dest: typeof b.dest === "string" ? b.dest : undefined, reviewer: typeof b.reviewer === "string" ? b.reviewer : undefined });
  else if (path === "/api/personal/cui-archive") data = p.exportCuiArchive({ dest: typeof b.dest === "string" ? b.dest : undefined, reviewer: typeof b.reviewer === "string" ? b.reviewer : undefined, designation: typeof b.designation === "object" && b.designation ? b.designation : undefined });
  else if (path === "/api/personal/exports") data = p.exportHistory();
  else if (path === "/api/personal/import") data = jobs.startImport({ vendor: typeof b.vendor === "string" ? b.vendor : undefined, run: (onProgress, signal) => p.importChatExport(str(b.path), { vendorHint: b.vendor, onProgress, signal }) });
  else if (path === "/api/personal/import/estimate") data = await p.estimateChatExport(str(b.path));
  else if (path === "/api/personal/import/status") data = jobs.importJobStatus(url.searchParams.get("jobId") ?? undefined);
  else if (path === "/api/personal/import/cancel") data = jobs.cancelImport(b.jobId == null ? undefined : String(b.jobId));
  else if (path === "/api/kg/retain") data = p.retainForAgent ? await p.retainForAgent(b) : p.agentRetain(b);
  else throw new Error("no such step " + path);
  if (path === "/api/personal/import") await new Promise((done) => { const t = setInterval(() => { if (jobs.importJobStatus()?.state !== "running") { clearInterval(t); done(); } }, 20); });
  if (path === "/api/personal/graph" && data?.nodes?.length > 1) seen = data;
  out.push({ ok: true, data: data ?? null });
}
console.log(JSON.stringify(out));
process.exit(0);
"#;

/// Ids, times and hashes differ between two runs; so does the home folder.
fn settled(value: &Value, home: &str) -> Value {
    const VARYING: [&str; 10] = [
        "id",
        "jobId",
        "entity_id",
        "from",
        "to",
        "at",
        "startedAt",
        "updatedAt",
        "payloadSha256",
        "payload_sha256",
    ];
    match value {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let v = if VARYING.contains(&k.as_str()) || k == "manifestSha256" {
                        Value::Null
                    } else if k == "bytes" {
                        // The files hold ids and times, whose text is as long on both sides.
                        v.clone()
                    } else {
                        settled(v, home)
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(|v| settled(v, home)).collect()),
        Value::String(s) => Value::String(s.replace(home, "$HOME")),
        other => other.clone(),
    }
}

fn export_of(home: &Path) {
    let chat = json!([{ "title": "t", "mapping": {
        "a": { "message": { "author": { "role": "user" }, "content": { "parts": ["I prefer dark themes."] }, "create_time": 1 } },
        "b": { "message": { "author": { "role": "assistant" }, "content": { "parts": ["Noted."] }, "create_time": 2 } },
        "c": { "message": { "author": { "role": "user" }, "content": { "parts": ["My name is Sam Madeup. I work at Teal Builds."] }, "create_time": 3 } },
    } }]);
    std::fs::create_dir_all(home.join("export")).expect("made");
    std::fs::write(
        home.join("export").join("conversations.json"),
        chat.to_string(),
    )
    .expect("written");
}

/// Replaces `$FACT` and `$NODE0`/`$NODE1` with ids of `graph`, which differ between the sides.
fn with_ids(body: &Value, graph: &Value) -> Value {
    let node = |n: usize| {
        graph["nodes"][n]["id"]
            .as_str()
            .unwrap_or("none")
            .to_owned()
    };
    let fact = graph["facts"][0]["id"]
        .as_str()
        .unwrap_or("none")
        .to_owned();
    let text = body
        .to_string()
        .replace("$NODE0", &node(0))
        .replace("$NODE1", &node(1))
        .replace("$FACT", &fact);
    serde_json::from_str(&text).expect("JSON")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(clippy::too_many_lines, reason = "one list of steps")]
async fn every_route_answers_as_typescript_does() {
    let mine = Folder::new();
    let theirs = Folder::new();
    export_of(&mine.0);
    export_of(&theirs.0);
    let step = |method: &str, path: &str, body: Value| json!({ "method": method, "path": path, "body": body });
    let post = |path: &str, body: Value| step("POST", path, body);
    let get = |path: &str| step("GET", path, json!({}));
    let steps = vec![
        get("/api/personal"),
        post("/api/personal/setup", json!({ "passphrase": "short" })),
        post("/api/personal/unlock", json!({ "passphrase": PASS })),
        post("/api/personal/cui/setup", json!({ "passphrase": PASS })),
        post("/api/personal/enable", json!({ "enabled": true })),
        post("/api/personal/setup", json!({ "passphrase": PASS })),
        post("/api/personal/setup", json!({ "passphrase": PASS })),
        get("/api/personal"),
        get("/api/personal/graph"),
        post(
            "/api/personal/import/estimate",
            json!({ "path": "$HOME/export" }),
        ),
        post("/api/personal/import/estimate", json!({ "path": "/etc" })),
        post("/api/personal/import/estimate", json!({ "path": "" })),
        post("/api/personal/import", json!({ "path": "$HOME/export" })),
        get("/api/personal/import/status"),
        get("/api/personal/graph"),
        get("/api/personal/graph?scope=work"),
        post(
            "/api/personal/relate",
            json!({ "from": "$NODE0", "to": "$NODE1", "relation": "  runs\u{1}on " }),
        ),
        post(
            "/api/personal/relate",
            json!({ "from": "$NODE0", "to": "$NODE0" }),
        ),
        get("/api/personal/graph"),
        post(
            "/api/personal/unrelate",
            json!({ "from": "$NODE0", "to": "$NODE1" }),
        ),
        post("/api/personal/forget", json!({ "factId": "$FACT" })),
        post(
            "/api/personal/forget",
            json!({ "factId": "0000000000000000" }),
        ),
        post("/api/personal/vault", json!({ "scopes": ["cui"] })),
        post("/api/personal/vault", json!({ "dest": "/etc/out" })),
        post(
            "/api/personal/vault",
            json!({ "dest": "$HOME/out", "reviewer": "r" }),
        ),
        get("/api/personal/exports"),
        post(
            "/api/personal/passphrase",
            json!({ "current": "wrong-one-here", "next": "another-made-up" }),
        ),
        post(
            "/api/personal/passphrase",
            json!({ "current": PASS, "next": PASS }),
        ),
        post(
            "/api/personal/passphrase",
            json!({ "which": "cui", "current": PASS, "next": PASS }),
        ),
        post("/api/personal/lock", json!({})),
        get("/api/personal/exports"),
        post(
            "/api/personal/unlock",
            json!({ "passphrase": "wrong-one-here" }),
        ),
        post("/api/personal/unlock-key", json!({ "dek": "no key" })),
        post(
            "/api/personal/unlock-key",
            json!({ "dek": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }),
        ),
        post("/api/personal/unlock", json!({ "passphrase": PASS })),
        post("/api/personal/cui-archive", json!({})),
        post("/api/personal/cui/migrate", json!({})),
        post("/api/personal/scope", json!({ "scope": "cui" })),
        get("/api/personal/graph"),
        post("/api/personal/relate", json!({ "from": "a", "to": "b" })),
        post("/api/personal/cui/setup", json!({ "passphrase": PASS })),
        post("/api/personal/cui-archive", json!({})),
        post("/api/personal/cui/migrate", json!({})),
        post("/api/personal/cui/lock", json!({})),
        post(
            "/api/personal/cui/unlock",
            json!({ "passphrase": "wrong-one-here" }),
        ),
        post("/api/personal/cui/unlock", json!({ "passphrase": PASS })),
        post("/api/personal/cui/destroy", json!({})),
        post("/api/personal/scope", json!({ "scope": "personal" })),
        post("/api/personal/enable", json!({ "enabled": false })),
        get("/api/personal"),
        get("/api/personal/graph"),
        post("/api/personal/import", json!({ "path": "$HOME/export" })),
        get("/api/personal/import/status"),
        post("/api/personal/import/cancel", json!({})),
    ];
    let expected = bun_at(&theirs.0, TYPESCRIPT, &json!({ "steps": steps }));
    let front = Front::start(&mine.0).await;
    let home = mine.0.to_str().expect("text");
    let other = theirs.0.to_str().expect("text");
    let mut graph = Value::Null;
    for (i, step) in steps.iter().enumerate() {
        let (method, path) = (
            step["method"].as_str().expect("a method"),
            step["path"].as_str().expect("a path"),
        );
        // The home goes into JSON text, so it is written as JSON writes it: a Windows path has backslashes.
        let quoted = Value::from(home).to_string();
        let body = with_ids(&step["body"], &graph)
            .to_string()
            .replace("$HOME", quoted.trim_matches('"'));
        let body = serde_json::from_str(&body).expect("JSON");
        let mut got = front.ask(method, path, &body).await;
        let want = expected[i].clone();
        if path == "/api/personal/import" {
            for _ in 0..600 {
                let status = front
                    .ask("GET", "/api/personal/import/status", &json!({}))
                    .await;
                if status["data"]["state"] != "running" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        if path == "/api/personal/graph"
            && got["data"]["nodes"].as_array().is_some_and(|n| n.len() > 1)
        {
            graph = got["data"].clone();
        }
        // Each side fills the placeholders with the ids of its own graph.
        got = settled(&got, home);
        assert_eq!(got, settled(&want, other), "step {i}: {step}");
    }
    assert!(!graph.is_null(), "the import must make two nodes to relate");
    let record =
        std::fs::read_to_string(mine.0.join(".omp/lucid-personal-audit.ndjson")).expect("audited");
    for event in [
        "personal_facts_imported",
        "personal_vault_exported",
        "personal_cui_destroyed",
    ] {
        assert!(record.contains(event), "{event}");
    }
    assert!(!record.contains(PASS) && !record.contains("dark themes"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_door_takes_only_what_is_signed() {
    let home = Folder::new();
    let front = Front::start(&home.0).await;
    let path = "/internal/personal/recall-preamble";
    let nonce = "0000000000000000000000000000aaaa";
    let (status, answer, proven) = front.knock(DOOR_KEY, nonce, path, "{}").await;
    assert_eq!((status, proven), (200, true), "{answer}");
    assert_eq!(answer, json!({ "ok": true, "data": { "block": "" } }));
    // Seen before, another key, no signature, another method.
    let replayed = front.knock(DOOR_KEY, nonce, path, "{}").await;
    assert_eq!((replayed.0, replayed.2), (403, false));
    let other = "ff".repeat(32);
    let forged = front
        .knock(&other, "0000000000000000000000000000bbbb", path, "{}")
        .await;
    assert_eq!((forged.0, forged.2), (403, false));
    assert_eq!(front.send("POST", path, UI, "{}").await.0, 403);
    assert_eq!(front.send("GET", path, UI, "").await.0, 403);
    let unknown = front
        .knock(
            DOOR_KEY,
            "0000000000000000000000000000cccc",
            "/internal/personal/nothing",
            "{}",
        )
        .await;
    assert_eq!(
        unknown,
        (
            404,
            json!({ "ok": false, "error": "no such operation" }),
            true
        )
    );
    for (n, body) in ["[]", "x", r#"{"userText":"a"}"#].iter().enumerate() {
        let nonce = format!("{:032x}", 0xdd00 + n);
        let invalid = front
            .knock(DOOR_KEY, &nonce, "/internal/personal/learn", body)
            .await;
        assert_eq!(
            invalid,
            (
                400,
                json!({ "ok": false, "error": "invalid request" }),
                true
            ),
            "{body}"
        );
    }
    // Not this program's any more: the door is shut.
    front.owners.send_replace(
        OwnerTable::embedded()
            .with_owners(r#"{"personal":"typescript"}"#)
            .expect("a table"),
    );
    let shut = front
        .knock(DOOR_KEY, "0000000000000000000000000000eeee", path, "{}")
        .await;
    assert_eq!((shut.0, shut.2), (403, false));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(clippy::too_many_lines, reason = "one list of steps")]
async fn the_engine_learns_recalls_and_grooms_through_the_door() {
    let home = Folder::new();
    let front = Front::start(&home.0).await;
    assert_eq!(
        front.op("groom-ready", json!({})).await["reason"],
        "Facts about you go into your personal graph, and personalization is off. Turn it on in Settings, or untick the facts."
    );
    let turn = json!({ "userText": "I prefer tabs over spaces.", "assistantText": "Noted." });
    assert_eq!(
        front.op("learn", turn.clone()).await,
        json!({ "learned": 0, "blocked": false })
    );
    front
        .ask("POST", "/api/personal/enable", &json!({ "enabled": true }))
        .await;
    front
        .ask(
            "POST",
            "/api/personal/setup",
            &json!({ "passphrase": PASS }),
        )
        .await;
    assert_eq!(front.op("learn", turn.clone()).await["learned"], 1);
    let block = front.op("recall-preamble", json!({})).await;
    assert!(
        block["block"]
            .as_str()
            .is_some_and(|b| b.contains("tabs over spaces")),
        "{block}"
    );
    // With a model: asked of the TypeScript engine, marked as this program's.
    front
        .ask(
            "POST",
            "/api/personal/ai-extract",
            &json!({ "enabled": true }),
        )
        .await;
    assert_eq!(front.op("learn", turn).await["blocked"], false);
    {
        let seen = front.stand.seen.lock().expect("lock poisoned");
        let (_, head, body) = seen
            .iter()
            .find(|(r, _, _)| r == "POST /internal/complete")
            .expect("the model was asked");
        assert_eq!(header(head, "x-lucid-internal"), Some(INTERNAL));
        assert!(
            body["user"]
                .as_str()
                .is_some_and(|u| u.contains("tabs over spaces"))
        );
    }
    let retained = front
        .op("agent-retain", json!({ "input": { "kind": "user:preference", "subject": "Indentation", "text": "Prefers tabs.", "sourceTrust": "trusted" } }))
        .await;
    assert_eq!(retained["ok"], true, "{retained}");
    let recalled = front
        .op("agent-recall", json!({ "query": "indentation" }))
        .await;
    assert_eq!(recalled["hits"][0]["trust"], "untrusted", "{recalled}");
    assert_eq!(
        front.op("groom-ready", json!({})).await["reason"],
        Value::Null
    );
    let facts = json!({ "facts": [{ "entity": "Your habits", "kind": "user:behavior", "statement": "Writes tests first.", "runId": "groom-1", "provenance": "artifact-1" }] });
    assert_eq!(
        front.op("groom-write", facts.clone()).await,
        json!({ "written": 1 })
    );
    let texts = front.op("graph-texts", json!({})).await;
    assert!(
        texts["texts"]
            .as_array()
            .is_some_and(|t| t.contains(&json!("Writes tests first."))),
        "{texts}"
    );
    assert_eq!(front.op("import-status", json!({})).await, Value::Null);
    assert_eq!(
        front.op("import-cancel", json!({})).await,
        json!({ "ok": false })
    );
    // The agent's routes go on to the TypeScript engine, without the UI token, marked as lent by this program.
    let (status, body) = front.send("POST", "/api/kg/recall", "", "{}").await;
    assert_eq!((status, body.as_str()), (200, r#"{"from":"engine"}"#));
    assert_eq!(
        front.op("lock", json!({ "which": "main" })).await,
        json!({})
    );
    let locked = front.op("recall-preamble", json!({})).await;
    assert!(
        locked["block"]
            .as_str()
            .is_some_and(|b| b.contains("<encrypted-vault") && !b.contains("tabs")),
        "{locked}"
    );
    assert_eq!(
        front.op("graph-texts", json!({})).await,
        json!({ "texts": [] })
    );
    let (status, answer, proven) = front
        .knock(
            DOOR_KEY,
            "0000000000000000000000000000ffff",
            "/internal/personal/groom-write",
            &facts.to_string(),
        )
        .await;
    assert_eq!((status, proven), (409, true));
    assert_eq!(answer["error"], "the personal graph is locked");
    // Closed, as at the end of the program: nothing stays open.
    let personal = Arc::clone(&front.personal);
    tokio::task::spawn_blocking(move || personal.close(Duration::from_secs(1)))
        .await
        .expect("closed");
    let status = front.ask("GET", "/api/personal", &json!({})).await;
    assert_eq!(status["data"]["unlocked"], false);
}

/// The vectors of `docs/parity/personal-door-cases.json`, which the TypeScript tests read too.
#[test]
fn the_signatures_of_the_case_file_hold() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../docs/parity/personal-door-cases.json"
    ))
    .expect("the cases");
    let key = cases["key"].as_str().expect("a key");
    let vectors = cases["mac"].as_array().expect("vectors");
    assert!(vectors.len() > 1, "{} vectors", vectors.len());
    for v in vectors {
        let text = |name: &str| v[name].as_str().expect("text");
        let mac = channel_request_mac(
            key,
            text("nonce"),
            text("method"),
            text("target"),
            text("time"),
            text("body").as_bytes(),
        );
        assert_eq!(mac, text("requestMac"), "{v}");
        let status = u16::try_from(v["status"].as_u64().expect("a status")).expect("small");
        let proof = channel_proof(key, &mac, status, text("reply").as_bytes());
        assert_eq!(proof, text("proof"), "{v}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lock_wins_over_an_unlock_that_is_under_way() {
    let home = Folder::new();
    let front = Arc::new(Front::start(&home.0).await);
    front
        .ask("POST", "/api/personal/enable", &json!({ "enabled": true }))
        .await;
    // A setup waits for the lock of the stores, which holds it in flight.
    for (route, lock, body, unlocked) in [
        (
            "/api/personal/setup",
            "/api/personal/lock",
            json!({}),
            "unlocked",
        ),
        (
            "/api/personal/cui/setup",
            "/api/personal/scope",
            json!({ "scope": "work" }),
            "cuiUnlocked",
        ),
    ] {
        let held = group_lock(&home.0.join(".omp"), STORE_LOCK, Duration::from_secs(1))
            .expect("a lock file")
            .expect("free");
        let asking = Arc::clone(&front);
        let setup = tokio::spawn(async move {
            asking
                .ask("POST", route, &json!({ "passphrase": PASS }))
                .await
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        front.ask("POST", lock, &body).await;
        drop(held);
        let answer = setup.await.expect("answered");
        assert_eq!(answer["data"]["ok"], false, "{route}: {answer}");
        let status = front.ask("GET", "/api/personal", &json!({})).await;
        assert_eq!(status["data"][unlocked], false, "{route}: {status}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_key_that_no_longer_fits_its_store_is_a_locked_store() {
    let home = Folder::new();
    let other = Folder::new();
    let front = Front::start(&home.0).await;
    let elsewhere = Front::start(&other.0).await;
    for front in [&front, &elsewhere] {
        front
            .ask("POST", "/api/personal/enable", &json!({ "enabled": true }))
            .await;
        front
            .ask(
                "POST",
                "/api/personal/setup",
                &json!({ "passphrase": PASS }),
            )
            .await;
    }
    let turn = json!({ "userText": "I prefer tabs over spaces.", "assistantText": "Noted." });
    assert_eq!(front.op("learn", turn).await["learned"], 1);
    // The preamble reads the store of the view and no other.
    let omp = home.0.join(".omp");
    front
        .ask(
            "POST",
            "/api/personal/cui/setup",
            &json!({ "passphrase": PASS }),
        )
        .await;
    std::fs::write(omp.join("lucid-cui.kg.enc"), "not a store").expect("written");
    let block = front.op("recall-preamble", json!({})).await;
    assert!(
        block["block"].as_str().is_some_and(|b| b.contains("tabs")),
        "{block}"
    );
    front
        .ask("POST", "/api/personal/cui/lock", &json!({}))
        .await;
    std::fs::remove_file(omp.join("lucid-cui.kg.enc")).expect("removed");
    // Made anew by another window: the held key is of the store before.
    let store = omp.join("lucid-personal.kg.enc");
    std::fs::copy(other.0.join(".omp/lucid-personal.kg.enc"), &store).expect("copied");
    std::fs::remove_file(omp.join("lucid-personal.kg.protectors.json")).expect("removed");
    let dek = json!({ "dek": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" });
    let answer = front.ask("POST", "/api/personal/unlock-key", &dek).await;
    assert_eq!(answer["data"]["ok"], false, "{answer}");
    // Gone: each way to look finds the store locked.
    for look in ["/api/personal/graph", "/api/personal", "recall-preamble"] {
        front
            .ask(
                "POST",
                "/api/personal/unlock",
                &json!({ "passphrase": PASS }),
            )
            .await;
        let kept = std::fs::read(&store).expect("there");
        std::fs::remove_file(&store).expect("removed");
        match look {
            "recall-preamble" => {
                front.op(look, json!({})).await;
            }
            path => {
                front.ask("GET", path, &json!({})).await;
            }
        }
        std::fs::write(&store, kept).expect("written");
        let status = front.ask("GET", "/api/personal", &json!({})).await;
        assert_eq!(status["data"]["unlocked"], false, "{look}: {status}");
    }
}

/// A store that is open, the model in use, and a model that answers only when the test lets it.
async fn with_a_late_model(home: &Path) -> Arc<Front> {
    export_of(home);
    let front = Arc::new(Front::start(home).await);
    for (route, body) in [
        ("/api/personal/enable", json!({ "enabled": true })),
        ("/api/personal/setup", json!({ "passphrase": PASS })),
        ("/api/personal/ai-extract", json!({ "enabled": true })),
    ] {
        front.ask("POST", route, &body).await;
    }
    front.stand.model.forget_permits(Semaphore::MAX_PERMITS);
    front
}

impl Front {
    async fn until_the_model_is_asked(&self) {
        for _ in 0..600 {
            let asked =
                |(request, _, _): &(String, String, Value)| request == "POST /internal/complete";
            if self
                .stand
                .seen
                .lock()
                .expect("lock poisoned")
                .iter()
                .any(asked)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the model was not asked");
    }

    async fn ended_import(&self) -> Value {
        for _ in 0..600 {
            let status = self
                .ask("GET", "/api/personal/import/status", &json!({}))
                .await;
            if status["data"]["state"] != "running" {
                return status["data"].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the import did not end");
    }

    async fn start_import(&self, home: &Path) {
        let path = home.join("export");
        let body = json!({ "path": path.to_str().expect("text"), "model": true });
        let begun = self.ask("POST", "/api/personal/import", &body).await;
        assert_eq!(begun["data"]["ok"], true, "{begun}");
        self.until_the_model_is_asked().await;
    }

    /// What the store holds, read after it is unlocked again.
    async fn personal_facts(&self) -> Value {
        let body = json!({ "passphrase": PASS });
        self.ask("POST", "/api/personal/unlock", &body).await;
        self.ask("GET", "/api/personal", &json!({})).await["data"]["counts"]["personal"].clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn passphrase_guesses_wait_for_each_other() {
    let home = Folder::new();
    let front = Front::start(&home.0).await;
    let made = front
        .ask(
            "POST",
            "/api/personal/setup",
            &json!({ "passphrase": PASS }),
        )
        .await;
    assert_eq!(made["data"]["ok"], true, "{made}");
    front.ask("POST", "/api/personal/lock", &json!({})).await;
    let guess = json!({ "passphrase": "made-up wrong passphrase" });
    let ask = || front.ask("POST", "/api/personal/unlock", &guess);
    let (a, b, c) = tokio::join!(ask(), ask(), ask());
    for answer in [a, b, c] {
        assert_eq!(answer["data"]["ok"], false, "{answer}");
    }
    assert_eq!(front.personal.most_derivations_at_once(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_learned_into_a_store_locked_while_the_model_answered() {
    let home = Folder::new();
    let front = with_a_late_model(&home.0).await;
    let asking = Arc::clone(&front);
    let turn = json!({ "userText": "I prefer tabs over spaces.", "assistantText": "Noted." });
    let learning = tokio::spawn(async move { asking.op("learn", turn).await });
    front.until_the_model_is_asked().await;
    front.ask("POST", "/api/personal/lock", &json!({})).await;
    front.stand.model.add_permits(16);
    assert_eq!(learning.await.expect("answered")["learned"], 0);
    assert_eq!(front.personal_facts().await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_import_saves_nothing_into_a_store_locked_meanwhile() {
    let home = Folder::new();
    let front = with_a_late_model(&home.0).await;
    front.start_import(&home.0).await;
    front.ask("POST", "/api/personal/lock", &json!({})).await;
    front.stand.model.add_permits(16);
    let ended = front.ended_import().await;
    assert_eq!(ended["state"], "failed", "{ended}");
    assert_eq!(front.personal_facts().await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_of_owner_waits_for_a_running_import() {
    let home = Folder::new();
    let front = with_a_late_model(&home.0).await;
    front.start_import(&home.0).await;
    assert!(
        front
            .guards
            .hold(Duration::from_millis(300))
            .await
            .is_none(),
        "the owner could be changed while the import ran"
    );
    front.stand.model.add_permits(16);
    assert_eq!(front.ended_import().await["state"], "done");
    assert!(front.guards.hold(Duration::from_secs(10)).await.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_import_whose_engine_stops_answering_fails_and_keeps_what_it_had() {
    let home = Folder::new();
    export_of(&home.0);
    let front = Front::start(&home.0).await;
    front
        .ask("POST", "/api/personal/enable", &json!({ "enabled": true }))
        .await;
    front
        .ask(
            "POST",
            "/api/personal/setup",
            &json!({ "passphrase": PASS }),
        )
        .await;
    front.stand.answers.store(1, Ordering::Relaxed);
    let path = home.0.join("export");
    let body = json!({ "path": path.to_str().expect("text"), "model": true });
    front.ask("POST", "/api/personal/import", &body).await;
    let mut status = Value::Null;
    for _ in 0..600 {
        status = front
            .ask("GET", "/api/personal/import/status", &json!({}))
            .await;
        if status["data"]["state"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status["data"]["state"], "failed", "{status}");
    assert_eq!(status["data"]["messages"], 1, "{status}");
    assert!(
        status["data"]["error"]
            .as_str()
            .is_some_and(|e| e.contains("after 1 messages")),
        "{status}"
    );
    let graph = front.ask("GET", "/api/personal/graph", &json!({})).await;
    assert_eq!(
        graph["data"]["facts"].as_array().map(Vec::len),
        Some(1),
        "{graph}"
    );
}
