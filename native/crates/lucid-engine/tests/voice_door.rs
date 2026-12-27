// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `voice` behind the front door: the managed Whisper is answered here with the answers of `desktop/dev.ts`,
//! the rest of the group goes on to the TypeScript engine. The machine is a stand-in, so nothing is downloaded or
//! started.

mod common;

use std::collections::HashMap;
use std::io::Cursor;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{Conn, Folder, SmallEngine, repo, soon, up};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::voice::{Config, System, Voice};
use lucid_media::whisper_capability::{Accel, MachineSpecs};
use lucid_media::whisper_manager::HttpResponse;
use lucid_media::whisper_runtime::WhisperProc;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
/// The file of the default tier.
const TINY: &str = "ggml-tiny.en.bin";

/// The owner table with the group `voice` given to `owner`.
fn table(owner: &str) -> OwnerTable {
    let text =
        std::fs::read_to_string(repo().join("docs/parity/engine-owners.json")).expect("the table");
    let mut table: Value = serde_json::from_str(&text).expect("JSON");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "voice" {
            group["owner"] = json!(owner);
        }
    }
    OwnerTable::from_json(&table.to_string()).expect("a table")
}

/// A Linux machine with room for every offered tier, where downloads answer with `status` and a body of `bytes`.
#[derive(Debug)]
struct Fake {
    status: u16,
    bytes: usize,
    fetched: Mutex<Vec<String>>,
    spawned: Mutex<Vec<(String, Vec<String>)>>,
    /// Whether a server answers on the port.
    serving: Arc<AtomicBool>,
    kills: Arc<AtomicUsize>,
}

impl Fake {
    fn new(status: u16, bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            status,
            bytes,
            fetched: Mutex::default(),
            spawned: Mutex::default(),
            serving: Arc::default(),
            kills: Arc::default(),
        })
    }
}

impl System for Fake {
    fn specs(&self) -> MachineSpecs {
        MachineSpecs {
            arch: "x64".to_owned(),
            platform: "linux".to_owned(),
            total_ram_gb: 32.0,
            cpu_cores: 8,
            accel: Some(Accel::Cpu),
        }
    }

    fn fetch(&self, url: &str) -> Result<HttpResponse, String> {
        self.fetched.lock().expect("lock").push(url.to_owned());
        Ok(HttpResponse {
            ok: (200..300).contains(&self.status),
            status: self.status,
            content_length: Some(self.bytes.to_string()),
            body: Some(Box::new(Cursor::new(vec![0_u8; self.bytes]))),
        })
    }

    fn spawn(&self, bin: &str, args: &[String]) -> WhisperProc {
        self.spawned
            .lock()
            .expect("lock")
            .push((bin.to_owned(), args.to_vec()));
        self.serving.store(true, Ordering::SeqCst);
        let (serving, kills) = (Arc::clone(&self.serving), Arc::clone(&self.kills));
        WhisperProc {
            pid: 4242,
            kill: Box::new(move || {
                serving.store(false, Ordering::SeqCst);
                kills.fetch_add(1, Ordering::SeqCst);
            }),
            failure: None,
        }
    }

    fn health(&self, _port: u16) -> bool {
        self.serving.load(Ordering::SeqCst)
    }

    fn reap_port(&self, _port: u16) {}

    fn which(&self, _name: &str) -> Option<String> {
        None
    }

    fn sleep(&self, _ms: u64) {}
}

/// Whether `LUCID_WHISPER_BIN` names a whisper-server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bin {
    Given,
    Missing,
}

/// The group in `home`.
fn voice(home: &Path, bin: Bin, fake: &Arc<Fake>) -> Arc<Voice> {
    let mut env = HashMap::new();
    if bin == Bin::Given {
        let server = home.join("whisper-server");
        std::fs::write(&server, "").expect("written");
        env.insert(
            "LUCID_WHISPER_BIN".to_owned(),
            server.to_string_lossy().into_owned(),
        );
    }
    let mut config = Config::new(home.to_owned(), home, env, TOKEN.to_owned());
    "linux".clone_into(&mut config.platform);
    "x64".clone_into(&mut config.arch);
    let system: Arc<dyn System> = Arc::<Fake>::clone(fake);
    Arc::new(Voice::with_system(config, system))
}

/// What the engine got: the head of each request.
type Got = mpsc::UnboundedReceiver<String>;

/// An engine that answers each request with `engine`.
async fn engine() -> (SmallEngine, Got) {
    let (seen, got) = mpsc::unbounded_channel();
    let engine = SmallEngine::start(move |mut c| {
        let seen = seen.clone();
        async move {
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                let _ = seen.send(head);
                c.send(
                    "HTTP/1.1 200 X\r\nX-Lucid-Channel-Proof: p\r\nContent-Length: 6\r\n\r\nengine",
                )
                .await;
            }
        }
    })
    .await;
    (engine, got)
}

struct Front {
    addr: SocketAddr,
    _state: watch::Sender<lucid_engine::engine::EngineState>,
}

impl Front {
    async fn start(engine: &SmallEngine, owner: &str, voice: Arc<Voice>) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, engine) = watch::channel(up(engine.addr));
        let door =
            FrontDoor::new(addr.port(), engine, table(owner), Limits::default()).with_voice(voice);
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            _state: state,
        }
    }

    async fn send(&self, method: &str, target: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
        let mut client = Conn::open(self.addr).await;
        let length = if method == "POST" {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        } else {
            String::new()
        };
        let (status, _, body) = soon(
            target,
            client.ask(format!(
                "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
                self.addr
            )),
        )
        .await;
        (status, body)
    }

    /// The JSON answer of a request with the UI token.
    async fn ask(&self, method: &str, target: &str, body: &str) -> Value {
        let (status, reply) = self.send(method, target, TOKEN, body).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
        serde_json::from_slice(&reply).expect("JSON")
    }
}

#[tokio::test]
async fn whisper_is_answered_here_with_the_ui_token_and_the_rest_goes_on() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, mut got) = engine().await;
    let front = Front::start(&engine, "rust", voice(&home.0, Bin::Given, &fake)).await;

    for token in ["", "no", &TOKEN[1..]] {
        for (method, target) in [
            ("GET", "/api/whisper/status"),
            ("POST", "/api/whisper/install"),
            ("POST", "/api/whisper/start"),
            ("POST", "/api/whisper/stop"),
            ("POST", "/api/whisper/remove"),
        ] {
            let (status, body) = front.send(method, target, token, "{}").await;
            assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{target}");
        }
    }
    let status = front.ask("GET", "/api/whisper/status", "").await;
    assert_eq!(status["ok"], json!(true));
    let data = &status["data"];
    assert_eq!(
        (
            &data["running"],
            &data["port"],
            &data["serveUrl"],
            &data["binHint"]
        ),
        (
            &json!(false),
            &json!(9111),
            &Value::Null,
            &json!("whisper-server (env)")
        )
    );
    assert_eq!(data["tiers"].as_array().map(Vec::len), Some(5));
    assert!(got.try_recv().is_err(), "the engine was asked nothing");

    for (method, target) in [
        ("GET", "/api/voices"),
        ("GET", "/api/voice-settings"),
        ("POST", "/api/voice-settings"),
        ("GET", "/api/voice/endpoints"),
        ("POST", "/api/transcribe"),
        ("POST", "/api/tts/speak"),
    ] {
        let (status, body) = front.send(method, target, TOKEN, "{}").await;
        assert_eq!((status, &body[..]), (200, &b"engine"[..]), "{target}");
        let head = soon("the request", got.recv()).await.expect("a request");
        assert!(head.starts_with(&format!("{method} {target} ")), "{head}");
    }
}

#[tokio::test]
async fn while_typescript_owns_the_group_whisper_goes_on_to_it() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, mut got) = engine().await;
    let front = Front::start(&engine, "typescript", voice(&home.0, Bin::Given, &fake)).await;
    let (status, body) = front.send("GET", "/api/whisper/status", "any", "").await;
    assert_eq!((status, &body[..]), (200, &b"engine"[..]));
    soon("the request", got.recv()).await.expect("a request");
}

#[tokio::test]
async fn install_stages_a_missing_server_first_and_says_why_it_could_not() {
    let home = Folder::new();
    let fake = Fake::new(503, 10);
    let (engine, _got) = engine().await;
    let front = Front::start(&engine, "rust", voice(&home.0, Bin::Missing, &fake)).await;
    let reason = "whisper-server download failed (HTTP 503)";
    for target in ["/api/whisper/install", "/api/whisper/start"] {
        assert_eq!(
            front.ask("POST", target, "{}").await,
            json!({ "ok": false, "data": { "ok": false, "reason": reason }, "error": reason }),
            "{target}"
        );
    }
    let fetched = fake.fetched.lock().expect("lock").clone();
    assert_eq!(fetched.len(), 2);
    assert!(fetched[0].starts_with("https://github.com/"), "{fetched:?}");
    assert!(!home.0.join(".omp/whisper/bin/whisper-server").exists());
}

#[tokio::test]
async fn install_downloads_the_default_model_into_the_whisper_folder() {
    let home = Folder::new();
    // Half of the expected size passes the gate.
    let fake = Fake::new(200, 41 * 1024 * 1024);
    let (engine, _got) = engine().await;
    let front = Front::start(&engine, "rust", voice(&home.0, Bin::Given, &fake)).await;
    assert_eq!(
        front.ask("POST", "/api/whisper/install", "{}").await,
        json!({ "ok": true, "data": { "ok": true, "tier": "tiny" } })
    );
    let model = home.0.join(".omp/whisper").join(TINY);
    assert_eq!(
        std::fs::metadata(&model).map(|m| m.len()).ok(),
        Some(41 * 1024 * 1024)
    );
    assert!(
        !home
            .0
            .join(".omp/whisper")
            .join(format!("{TINY}.part"))
            .exists()
    );
    let status = front.ask("GET", "/api/whisper/status", "").await;
    assert_eq!(
        (
            &status["data"]["tiers"][0]["installed"],
            &status["data"]["install"]["phase"]
        ),
        (&json!(true), &json!("done"))
    );
    // Installed already: nothing is fetched again.
    assert_eq!(
        front
            .ask("POST", "/api/whisper/install", r#"{"tier":"tiny"}"#)
            .await,
        json!({ "ok": true, "data": { "ok": true, "tier": "tiny" } })
    );
    assert_eq!(fake.fetched.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn a_tier_the_catalog_does_not_know_and_a_body_that_is_no_json() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let front = Front::start(&engine, "rust", voice(&home.0, Bin::Given, &fake)).await;
    let unoffered = "The huge model is no longer offered (slow and unstable through the local whisper server) - use \
                     tiny, base, or small.";
    for target in ["/api/whisper/install", "/api/whisper/start"] {
        assert_eq!(
            front.ask("POST", target, r#"{"tier":"huge"}"#).await,
            json!({ "ok": false, "data": { "ok": false, "reason": unoffered }, "error": unoffered }),
            "{target}"
        );
    }
    for (body, name) in [
        (r#"{"tier":"huge"}"#, "huge"),
        (r#"{"tier":3}"#, ""),
        ("[]", ""),
    ] {
        let reason = format!("unknown model tier: {name}");
        assert_eq!(
            front.ask("POST", "/api/whisper/remove", body).await,
            json!({ "ok": false, "data": { "ok": false, "reason": reason }, "error": reason }),
            "{body}"
        );
    }
    for body in ["", "no", "null"] {
        assert_eq!(
            front.ask("POST", "/api/whisper/remove", body).await,
            json!({ "ok": false, "error": "internal error" }),
            "{body:?}"
        );
    }
    // A model of an older offer is removed as well.
    std::fs::write(home.0.join(".omp/whisper/ggml-medium.en.bin"), "w").expect("written");
    assert_eq!(
        front
            .ask("POST", "/api/whisper/remove", r#"{"tier":"medium"}"#)
            .await,
        json!({ "ok": true, "data": { "ok": true, "tier": "medium" } })
    );
    assert!(!home.0.join(".omp/whisper/ggml-medium.en.bin").exists());
    assert!(fake.spawned.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn start_serves_the_model_stop_ends_it_and_the_loaded_model_stays() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    std::fs::create_dir_all(home.0.join(".omp/whisper")).expect("made");
    std::fs::write(home.0.join(".omp/whisper").join(TINY), "w").expect("written");

    assert_eq!(
        front.ask("POST", "/api/whisper/start", "{}").await,
        json!({ "ok": true, "data": { "ok": true, "tier": "tiny" } })
    );
    let spawned = fake.spawned.lock().expect("lock").clone();
    let model = home.0.join(".omp/whisper").join(TINY);
    assert_eq!(
        spawned[0].1,
        [
            "-m",
            &*model.to_string_lossy(),
            "--host",
            "127.0.0.1",
            "--port",
            "9111"
        ]
    );
    let data = front.ask("GET", "/api/whisper/status", "").await["data"].clone();
    assert_eq!(
        (&data["running"], &data["activeTier"], &data["serveUrl"]),
        (
            &json!(true),
            &json!("tiny"),
            &json!("http://127.0.0.1:9111")
        )
    );
    let loaded = "The tiny model is loaded by the running server - stop it first.";
    assert_eq!(
        front
            .ask("POST", "/api/whisper/remove", r#"{"tier":"tiny"}"#)
            .await,
        json!({ "ok": false, "data": { "ok": false, "reason": loaded }, "error": loaded })
    );
    assert_eq!(
        front.ask("POST", "/api/whisper/stop", "").await,
        json!({ "ok": true, "data": { "ok": true } })
    );
    assert_eq!(fake.kills.load(Ordering::SeqCst), 1);
    assert_eq!(
        front.ask("GET", "/api/whisper/status", "").await["data"]["running"],
        json!(false)
    );
    assert!(model.exists());
}

#[tokio::test]
async fn the_server_ends_when_this_program_does() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    std::fs::create_dir_all(home.0.join(".omp/whisper")).expect("made");
    std::fs::write(home.0.join(".omp/whisper").join(TINY), "w").expect("written");
    assert_eq!(
        front.ask("POST", "/api/whisper/start", "{}").await["ok"],
        json!(true)
    );
    voice.stop_whisper();
    assert_eq!(fake.kills.load(Ordering::SeqCst), 1);
    assert!(!fake.serving.load(Ordering::SeqCst));
    // Once only.
    voice.stop_whisper();
    assert_eq!(fake.kills.load(Ordering::SeqCst), 1);
}
