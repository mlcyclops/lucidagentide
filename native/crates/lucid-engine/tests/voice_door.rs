// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `voice` behind the front door: the managed Whisper is answered here with the answers of `desktop/dev.ts`,
//! the rest of the group goes on to the TypeScript engine, and the server lives and ends with the group. The machine is a
//! stand-in, so nothing is downloaded or started.

mod common;

use std::collections::HashMap;
use std::io::{self, Cursor, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{AGAIN, Conn, Folder, SmallEngine, prove, repo, soon, up, who};
use lucid_engine::engine::{Engine, EngineState};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::settings_link::SettingsLink;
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
    /// How many servers run, and how many ran at once at most.
    live: Arc<AtomicUsize>,
    most: AtomicUsize,
    /// How often the servers of ended engines were ended.
    reaped: AtomicUsize,
    /// When set, a spawn says it began and waits for a go.
    gate: Mutex<Option<Gate>>,
    /// When set, the next fetch gives a body that says it began and then stands still.
    stall: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    /// What lets go of the bodies that stand still.
    stalled: Mutex<Vec<std::sync::mpsc::Sender<()>>>,
    /// When set, a health check says it began and waits for a go.
    probe: Mutex<Option<Gate>>,
    /// Whether the servers spawned from now on stay when asked to end.
    stubborn: AtomicBool,
    /// What ends each of those by force.
    forced: Mutex<Vec<End>>,
    /// Whether no server answers, and the waits for one take their time.
    silent: AtomicBool,
}

/// Ends one stand-in server.
struct End(Box<dyn Fn() + Send>);

impl std::fmt::Debug for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("End")
    }
}

/// A body that gives some bytes and then nothing until the downloads are ended.
struct Stalled {
    began: Option<std::sync::mpsc::Sender<()>>,
    ended: std::sync::mpsc::Receiver<()>,
}

impl Read for Stalled {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(began) = self.began.take() {
            began.send(()).expect("told");
            buf[0] = 0;
            return Ok(1);
        }
        let _ = self.ended.recv_timeout(common::HANG);
        Err(io::Error::other("the download was ended"))
    }
}

/// Where a spawn says that it began, and where it waits for its go.
type Gate = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);

impl Fake {
    fn new(status: u16, bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            status,
            bytes,
            fetched: Mutex::default(),
            spawned: Mutex::default(),
            serving: Arc::default(),
            kills: Arc::default(),
            live: Arc::default(),
            most: AtomicUsize::new(0),
            reaped: AtomicUsize::new(0),
            gate: Mutex::default(),
            stall: Mutex::default(),
            stalled: Mutex::default(),
            probe: Mutex::default(),
            stubborn: AtomicBool::new(false),
            forced: Mutex::default(),
            silent: AtomicBool::new(false),
        })
    }

    fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    fn spawns(&self) -> usize {
        self.spawned.lock().expect("lock").len()
    }

    /// The next spawn waits: gives what says it began, and what lets it go.
    fn hold_spawn(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (began, began_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        *self.gate.lock().expect("lock") = Some((began, go_rx));
        (began_rx, go)
    }

    /// The next health check waits: gives what says it began, and what lets it go.
    fn hold_probe(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (began, began_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        *self.probe.lock().expect("lock") = Some((began, go_rx));
        (began_rx, go)
    }

    /// The next download stands still: gives what says it began.
    fn hold_download(&self) -> std::sync::mpsc::Receiver<()> {
        let (began, began_rx) = std::sync::mpsc::channel();
        *self.stall.lock().expect("lock") = Some(began);
        began_rx
    }
}

/// Waits for a message of another thread.
async fn told(what: &str, from: std::sync::mpsc::Receiver<()>) {
    soon(what, tokio::task::spawn_blocking(move || from.recv()))
        .await
        .expect("joined")
        .expect("told");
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
        let body: Box<dyn Read> = match self.stall.lock().expect("lock").take() {
            Some(began) => {
                let (end, ended) = std::sync::mpsc::channel();
                self.stalled.lock().expect("lock").push(end);
                Box::new(Stalled {
                    began: Some(began),
                    ended,
                })
            }
            None => Box::new(Cursor::new(vec![0_u8; self.bytes])),
        };
        Ok(HttpResponse {
            ok: (200..300).contains(&self.status),
            status: self.status,
            content_length: Some(self.bytes.to_string()),
            body: Some(body),
        })
    }

    fn spawn(&self, bin: &str, args: &[String]) -> WhisperProc {
        if let Some((began, go)) = self.gate.lock().expect("lock").take() {
            began.send(()).expect("told");
            go.recv().expect("a go");
        }
        self.spawned
            .lock()
            .expect("lock")
            .push((bin.to_owned(), args.to_vec()));
        self.serving.store(true, Ordering::SeqCst);
        let now = self.live.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let (serving, live) = (Arc::clone(&self.serving), Arc::clone(&self.live));
        let gone = Arc::new(AtomicBool::new(false));
        let end = {
            let gone = Arc::clone(&gone);
            move || {
                if !gone.swap(true, Ordering::SeqCst) {
                    serving.store(false, Ordering::SeqCst);
                    live.fetch_sub(1, Ordering::SeqCst);
                }
            }
        };
        let stubborn = self.stubborn.load(Ordering::SeqCst);
        if stubborn {
            self.forced
                .lock()
                .expect("lock")
                .push(End(Box::new(end.clone())));
        }
        let kills = Arc::clone(&self.kills);
        WhisperProc {
            pid: 4242,
            kill: Box::new(move || {
                kills.fetch_add(1, Ordering::SeqCst);
                if !stubborn {
                    end();
                }
            }),
            failure: Some(Box::new(move || {
                gone.load(Ordering::SeqCst).then(|| "ended".to_owned())
            })),
        }
    }

    fn health(&self, _port: u16) -> bool {
        if let Some((began, go)) = self.probe.lock().expect("lock").take() {
            began.send(()).expect("told");
            go.recv().expect("a go");
        }
        !self.silent.load(Ordering::SeqCst) && self.serving.load(Ordering::SeqCst)
    }

    fn reap_port(&self, _port: u16) {}

    fn reap_left_servers(&self) {
        self.reaped.fetch_add(1, Ordering::SeqCst);
    }

    fn cancel_downloads(&self) {
        self.stalled.lock().expect("lock").clear();
    }

    fn kill_server(&self, pid: u32) {
        assert_eq!(pid, 4242, "the one it spawned");
        for End(end) in self.forced.lock().expect("lock").drain(..) {
            end();
        }
    }

    fn which(&self, _name: &str) -> Option<String> {
        None
    }

    fn sleep(&self, ms: u64) {
        if self.silent.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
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
        Self::start_with(engine, owner, voice, Limits::default()).await
    }

    async fn start_with(
        engine: &SmallEngine,
        owner: &str,
        voice: Arc<Voice>,
        limits: Limits,
    ) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, engine) = watch::channel(up(engine.addr));
        let (_, owners) = watch::channel(table(owner));
        let door = FrontDoor::new(addr.port(), engine, owners, limits).with_voice(voice);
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
    let voice = voice(&home.0, Bin::Missing, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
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
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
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
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    with_model(&home.0);
    engine_starts(&voice, "rust", None).await;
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
    engine_starts(&voice, "rust", None).await;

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
    engine_starts(&voice, "rust", None).await;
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

#[tokio::test]
async fn a_start_under_way_when_this_program_ends_is_ended_and_no_new_one_begins() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (began, began_rx) = std::sync::mpsc::channel();
    let (go, go_rx) = std::sync::mpsc::channel();
    *fake.gate.lock().expect("lock") = Some((began, go_rx));
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    std::fs::create_dir_all(home.0.join(".omp/whisper")).expect("made");
    std::fs::write(home.0.join(".omp/whisper").join(TINY), "w").expect("written");
    engine_starts(&voice, "rust", None).await;

    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    soon(
        "the spawn",
        tokio::task::spawn_blocking(move || began_rx.recv()),
    )
    .await
    .expect("joined")
    .expect("it began");
    // This program ends while the server is being started.
    let ending = Arc::clone(&voice);
    let stop = std::thread::spawn(move || ending.stop_whisper());
    std::thread::sleep(std::time::Duration::from_millis(100));
    go.send(()).expect("sent");
    stop.join().expect("stopped");
    soon("the start", start).await.expect("answered");
    assert_eq!(fake.kills.load(Ordering::SeqCst), 1, "the server is ended");
    assert!(!fake.serving.load(Ordering::SeqCst));

    let again = front.ask("POST", "/api/whisper/start", "{}").await;
    assert_eq!(again["ok"], json!(false), "{again}");
    assert_eq!(fake.spawned.lock().expect("lock").len(), 1, "no new server");
}

#[tokio::test]
async fn a_body_too_large_is_413_and_one_that_stands_still_is_408() {
    let home = Folder::new();
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let limits = Limits {
        body: 10,
        body_wait: std::time::Duration::from_millis(300),
        ..Limits::default()
    };
    let front = Front::start_with(&engine, "rust", voice(&home.0, Bin::Given, &fake), limits).await;
    let code_of = |body: &[u8]| {
        serde_json::from_slice::<Value>(body).expect("JSON")["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let head = |extra: &str, body: &str| {
        format!(
            "POST /api/whisper/remove HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\nContent-Type: application/json\r\n{extra}\r\n{body}",
            front.addr
        )
    };

    let mut client = Conn::open(front.addr).await;
    let chunked = head(
        "Transfer-Encoding: chunked\r\n",
        "6\r\n{\"a\":1\r\n6\r\n,\"b\":2\r\n0\r\n\r\n",
    );
    let (status, _, body) = soon("the answer", client.ask(chunked)).await;
    assert_eq!((status, code_of(&body).as_str()), (413, "body_too_large"));

    let mut client = Conn::open(front.addr).await;
    client.send(head("Content-Length: 8\r\n", "{\"ti")).await;
    let reply = soon("a reply", client.head()).await.expect("a reply");
    let body = client.body(&reply).await;
    assert_eq!(
        (common::status(&reply), code_of(&body).as_str()),
        (408, "upload_stalled")
    );
}

#[tokio::test]
async fn a_relative_whisper_bin_is_the_engines_folder_s() {
    let home = Folder::new();
    let folder = home.0.join("engine");
    std::fs::create_dir_all(folder.join("bin")).expect("made");
    std::fs::write(folder.join("bin/whisper-server"), "").expect("written");
    std::fs::create_dir_all(home.0.join(".omp/whisper")).expect("made");
    std::fs::write(home.0.join(".omp/whisper").join(TINY), "w").expect("written");
    let fake = Fake::new(200, 0);
    let env = HashMap::from([(
        "LUCID_WHISPER_BIN".to_owned(),
        "bin/whisper-server".to_owned(),
    )]);
    let mut config = Config::new(home.0.clone(), &folder, env, TOKEN.to_owned());
    "linux".clone_into(&mut config.platform);
    let system: Arc<dyn System> = Arc::<Fake>::clone(&fake);
    let voice = Arc::new(Voice::with_system(config, system));
    let (engine, _got) = engine().await;
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    assert_eq!(
        front.ask("GET", "/api/whisper/status", "").await["data"]["binHint"],
        json!("whisper-server (env)")
    );
    assert_eq!(
        front.ask("POST", "/api/whisper/start", "{}").await["ok"],
        json!(true)
    );
    let spawned = fake.spawned.lock().expect("lock").clone();
    assert_eq!(Path::new(&spawned[0].0), folder.join("bin/whisper-server"));
}

/// The model of the default tier in `home`, so that a start and a gain fetch nothing.
fn with_model(home: &Path) {
    std::fs::create_dir_all(home.join(".omp/whisper")).expect("made");
    std::fs::write(home.join(".omp/whisper").join(TINY), "w").expect("written");
}

/// Tells `voice` that an engine of the TypeScript starts, with the group owned by `owner`.
async fn engine_starts(voice: &Voice, owner: &str, port: Option<u16>) {
    soon(owner, voice.engine_starts(&table(owner), port)).await;
}

const CHANGING: &str = "LUCID is changing the engine of voice, try again";

#[tokio::test]
async fn the_group_goes_there_and_back_with_never_two_servers_and_none_left() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    let start = || front.ask("POST", "/api/whisper/start", "{}");

    engine_starts(&voice, "rust", None).await;
    assert_eq!(
        fake.reaped.load(Ordering::SeqCst),
        1,
        "what was left is ended"
    );
    assert_eq!(start().await["ok"], json!(true));
    // The engine starts again, the group stays.
    engine_starts(&voice, "rust", None).await;
    assert_eq!((fake.live(), fake.reaped.load(Ordering::SeqCst)), (1, 1));

    for _ in 0..2 {
        engine_starts(&voice, "typescript", None).await;
        assert_eq!(fake.live(), 0, "ended before that engine starts");
    }
    assert_eq!(
        start().await,
        json!({ "ok": false, "data": { "ok": false, "reason": CHANGING }, "error": CHANGING })
    );
    let status = front.ask("GET", "/api/whisper/status", "").await;
    assert_eq!(status["data"]["running"], json!(false));

    engine_starts(&voice, "rust", None).await;
    assert_eq!(fake.reaped.load(Ordering::SeqCst), 2);
    assert_eq!(start().await["ok"], json!(true));
    assert_eq!((fake.spawns(), fake.live()), (2, 1));
    voice.stop_whisper();
    assert_eq!((fake.live(), fake.most.load(Ordering::SeqCst)), (0, 1));
}

#[tokio::test]
async fn the_port_the_engine_is_given_is_the_server_s() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", Some(9200)).await;
    let status = front.ask("GET", "/api/whisper/status", "").await;
    assert_eq!(status["data"]["port"], json!(9200));
    front.ask("POST", "/api/whisper/start", "{}").await;
    let args = fake.spawned.lock().expect("lock")[0].1.clone();
    assert_eq!(args.last().map(String::as_str), Some("9200"), "{args:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_under_way_ends_with_the_change_of_owner() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_spawn();
    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    told("the spawn", began).await;
    let leaving = Arc::clone(&voice);
    let release = tokio::spawn(async move { engine_starts(&leaving, "typescript", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!release.is_finished(), "it waits for the start");
    go.send(()).expect("sent");
    soon("the release", release).await.expect("released");
    assert_eq!((fake.spawns(), fake.live()), (1, 0));
    soon("the start", start).await.expect("answered");
}

#[tokio::test]
async fn a_download_under_way_ends_with_the_change_of_owner() {
    let home = Folder::new();
    // Half of the expected size passes the gate.
    let fake = Fake::new(200, 41 * 1024 * 1024);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    let model = home.0.join(".omp/whisper").join(TINY);
    let part = home.0.join(".omp/whisper").join(format!("{TINY}.part"));

    // The model a gain fetches.
    let began = fake.hold_download();
    engine_starts(&voice, "rust", None).await;
    told("the fetch of the gain", began).await;
    assert!(part.exists());
    engine_starts(&voice, "typescript", None).await;
    assert!(
        !part.exists() && !model.exists(),
        "nothing is left to write"
    );

    // The group that comes back fetches it again.
    engine_starts(&voice, "rust", None).await;
    soon("the model", async {
        while !model.exists() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    assert_eq!(fake.spawns(), 0, "a gain starts no server");

    // A start from the settings, and a clip that comes meanwhile.
    std::fs::remove_file(&model).expect("removed");
    let began = fake.hold_download();
    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    told("the download", began).await;
    let clips = Arc::clone(&voice);
    let clip = tokio::spawn(async move { clips.with_server(async {}).await });
    engine_starts(&voice, "typescript", None).await;
    assert!(!part.exists() && !model.exists());
    let answer = soon("the start", start).await.expect("answered");
    assert_eq!(answer["ok"], json!(false), "{answer}");
    soon("the clip", clip).await.expect("the clip ran");
    assert_eq!(
        (fake.spawns(), fake.fetched.lock().expect("lock").len()),
        (0, 3)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clip_during_the_change_leaves_no_server_and_one_after_it_starts_one() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let voice = voice(&home.0, Bin::Given, &fake);
    let clip = || {
        let (voice, fake) = (Arc::clone(&voice), Arc::clone(&fake));
        tokio::spawn(async move { voice.with_server(async { fake.live() }).await })
    };
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_spawn();
    let waiting = clip();
    told("the spawn", began).await;
    let leaving = Arc::clone(&voice);
    let release = tokio::spawn(async move { engine_starts(&leaving, "typescript", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    go.send(()).expect("sent");
    soon("the release", release).await.expect("released");
    assert_eq!((fake.spawns(), fake.live()), (1, 0));
    soon("the clip", waiting).await.expect("the clip ran");

    let without = soon("a clip", clip()).await.expect("the clip ran");
    assert_eq!((without, fake.spawns()), (0, 1), "the other engine's now");

    engine_starts(&voice, "rust", None).await;
    let with = soon("a clip", clip()).await.expect("the clip ran");
    assert_eq!((with, fake.spawns()), (1, 2));
    engine_starts(&voice, "typescript", None).await;
    assert_eq!((fake.live(), fake.most.load(Ordering::SeqCst)), (0, 1));
}

/// A stand-in for the engine that owns the settings file, on a socket file: it writes what it is sent into the file, or
/// refuses it.
struct Owner {
    link: SettingsLink,
    file: std::path::PathBuf,
    /// The changes it was sent.
    got: mpsc::UnboundedReceiver<Value>,
    refuses: Arc<AtomicBool>,
    state: watch::Sender<EngineState>,
    _served: SmallEngine,
}

fn owner(folder: &Path, settings: &Value) -> Owner {
    let (file, socket) = (folder.join("gui.json"), folder.join("s.sock"));
    std::fs::write(&file, settings.to_string()).expect("written");
    let identity = who();
    let (taken, got) = mpsc::unbounded_channel();
    let refuses = Arc::new(AtomicBool::new(false));
    let served = SmallEngine::on_file(&socket, {
        let (identity, refuses, file) = (identity.clone(), Arc::clone(&refuses), file.clone());
        move |mut c| {
            let (identity, refuses, file, taken) = (
                identity.clone(),
                Arc::clone(&refuses),
                file.clone(),
                taken.clone(),
            );
            async move {
                if !prove(&mut c, &identity).await {
                    return;
                }
                let Some(head) = c.head().await else {
                    return;
                };
                let body: Value = serde_json::from_slice(&c.body(&head).await).expect("JSON");
                let (status, result) = if refuses.load(Ordering::SeqCst) {
                    ("400 Bad Request", "invalid")
                } else {
                    let text = std::fs::read(&file).expect("read");
                    let mut now: Value = serde_json::from_slice(&text).expect("JSON");
                    for change in body["changes"].as_array().expect("changes") {
                        let key = change["path"][0].as_str().expect("a key");
                        now[key] = change["to"].clone();
                    }
                    std::fs::write(&file, now.to_string()).expect("written");
                    ("200 OK", "done")
                };
                let _ = taken.send(body["changes"].clone());
                let answer = json!({ "v": 1, "result": result }).to_string();
                let length = answer.len();
                c.send(format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{answer}"
                ))
                .await;
            }
        }
    });
    let (engine, mut lifeline) = Engine::started(&socket, std::process::id(), identity);
    tokio::spawn(async move {
        while let Some(yes) = lifeline.asked().await {
            let _ = yes.send(());
        }
    });
    let (state, engine) = watch::channel(EngineState::Up(engine));
    Owner {
        state,
        link: SettingsLink::new(
            engine,
            "settings-token-of-this-test-0123456789",
            file.clone(),
        ),
        file,
        got,
        refuses,
        _served: served,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_points_the_stt_at_the_server_only_when_it_is_elsewhere_and_says_a_refusal() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({ "theme": "start" }));
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let voice = Arc::into_inner(voice).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    let start = || front.ask("POST", "/api/whisper/start", "{}");
    engine_starts(&voice, "rust", None).await;

    assert_eq!(start().await["ok"], json!(true));
    let changes = owner.got.try_recv().expect("sent");
    assert_eq!(changes.as_array().map(Vec::len), Some(2), "{changes}");
    let settings: Value =
        serde_json::from_slice(&std::fs::read(&owner.file).expect("read")).expect("JSON");
    assert_eq!(
        settings,
        json!({ "theme": "start", "sttProvider": "whisper", "sttUrl": "http://127.0.0.1:9111" })
    );
    assert_eq!(start().await["ok"], json!(true));
    owner.got.try_recv().expect_err("nothing differs");

    owner.refuses.store(true, Ordering::SeqCst);
    engine_starts(&voice, "typescript", None).await;
    engine_starts(&voice, "rust", Some(9200)).await;
    let refused = "The setting was not saved: LUCID refused the change.";
    assert_eq!(
        start().await,
        json!({ "ok": false, "data": { "ok": false, "reason": refused }, "error": refused })
    );
    owner.got.try_recv().expect("sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_that_ask_for_another_stt_fetch_and_start_nothing() {
    for settings in [
        json!({ "sttProvider": "elevenlabs" }),
        json!({ "sttUrl": "http://stt.example:9000" }),
    ] {
        let home = Folder::new();
        let owner = owner(&home.0, &settings);
        let fake = Fake::new(200, 0);
        let voice = voice(&home.0, Bin::Given, &fake);
        let voice = Arc::into_inner(voice).expect("its own");
        let voice = voice.with_settings(owner.link.clone());
        engine_starts(&voice, "rust", None).await;
        soon("a clip", voice.with_server(async {})).await;
        engine_starts(&voice, "typescript", None).await;
        assert_eq!(fake.spawns(), 0, "{settings}");
        assert!(fake.fetched.lock().expect("lock").is_empty(), "{settings}");
    }
}

/// Before anybody has said that the group is this program's, nothing starts a server or writes a file of the group.
#[tokio::test]
async fn only_the_owner_of_the_group_starts_anything() {
    let home = Folder::new();
    let fake = Fake::new(200, 41 * 1024 * 1024);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    for target in [
        "/api/whisper/start",
        "/api/whisper/install",
        "/api/whisper/remove",
    ] {
        let answer = front.ask("POST", target, "{}").await;
        assert_eq!(answer["error"], json!(CHANGING), "{target}");
    }
    soon("a clip", voice.with_server(async {})).await;
    assert_eq!(fake.spawns(), 0);
    assert!(fake.fetched.lock().expect("lock").is_empty());
    assert!(!home.0.join(".omp/whisper").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_that_has_not_spawned_yet_spawns_nothing_after_the_change() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_probe();
    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    told("the look at the port", began).await;
    let leaving = Arc::clone(&voice);
    let release = tokio::spawn(async move { engine_starts(&leaving, "typescript", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    go.send(()).expect("sent");
    soon("the release", release).await.expect("released");
    assert_eq!(fake.spawns(), 0);
    let answer = soon("the start", start).await.expect("answered");
    assert_eq!(answer["ok"], json!(false), "{answer}");
}

#[tokio::test]
async fn a_server_that_does_not_end_when_asked_is_killed_before_the_group_goes() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    fake.stubborn.store(true, Ordering::SeqCst);
    let voice = voice(&home.0, Bin::Given, &fake);
    engine_starts(&voice, "rust", None).await;
    soon("a clip", voice.with_server(async {})).await;
    assert_eq!(fake.live(), 1);
    let began = std::time::Instant::now();
    engine_starts(&voice, "typescript", None).await;
    assert_eq!((fake.live(), fake.kills.load(Ordering::SeqCst)), (0, 1));
    assert!(
        began.elapsed() >= Duration::from_secs(2),
        "it had its time: {:?}",
        began.elapsed()
    );
}

/// The start waits up to 30 s for such a server to answer; the change of owner does not wait for that start first.
#[tokio::test]
async fn a_server_that_neither_answers_yet_nor_ends_when_asked_does_not_hold_up_the_change() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    fake.stubborn.store(true, Ordering::SeqCst);
    fake.silent.store(true, Ordering::SeqCst);
    let voice = voice(&home.0, Bin::Given, &fake);
    engine_starts(&voice, "rust", None).await;
    let clips = Arc::clone(&voice);
    let clip = tokio::spawn(async move { clips.with_server(async {}).await });
    soon("the server", async {
        while fake.spawns() == 0 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    let began = std::time::Instant::now();
    engine_starts(&voice, "typescript", None).await;
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(fake.live(), 0);
    soon("the clip", clip).await.expect("the clip ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_owner_does_not_wait_for_the_owner_of_the_settings() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({}));
    // No engine is up: the change is tried for some seconds.
    let down = EngineState::Down("it is starting".to_owned());
    let up = owner.state.send_replace(down);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    soon("the server", async {
        while fake.spawns() == 0 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let began = std::time::Instant::now();
    engine_starts(&voice, "typescript", None).await;
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    let answer = soon("the start", start).await.expect("answered");
    assert_eq!(answer["error"], json!(CHANGING), "{answer}");
    assert_eq!(fake.live(), 0);
    // The engine that comes now gets nothing of it.
    owner.state.send_replace(up);
    tokio::time::sleep(Duration::from_secs(1)).await;
    owner.got.try_recv().expect_err("the change was given up");
}

#[tokio::test]
async fn a_server_whose_setting_was_refused_is_still_stopped_when_idle() {
    let home = Folder::new();
    with_model(&home.0);
    let owner = owner(&home.0, &json!({}));
    owner.refuses.store(true, Ordering::SeqCst);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let answer = front.ask("POST", "/api/whisper/start", "{}").await;
    assert_eq!(answer["ok"], json!(false), "{answer}");
    assert_eq!(fake.live(), 1);
    tokio::time::pause();
    tokio::time::sleep(Duration::from_mins(11)).await;
    assert_eq!(fake.live(), 0);
}
