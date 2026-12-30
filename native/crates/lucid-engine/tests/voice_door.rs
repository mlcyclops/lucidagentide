// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `voice` behind the front door: the managed Whisper is answered here with the answers of `desktop/dev.ts`,
//! the rest of the group goes on to the TypeScript engine, and the server lives and ends with the group. Before a
//! request goes on, the server and the files it needs are brought, which the engine does not do then. The machine is a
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
use lucid_base::common_lock::{FileLock, group_lock};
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
    /// A spawned server never answers.
    dead: AtomicBool,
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
    /// When set, a look at the specs says it began and waits for a go.
    specs_gate: Mutex<Option<Gate>>,
    /// Whether the servers spawned from now on stay when asked to end.
    stubborn: AtomicBool,
    /// What ends each of those by force.
    forced: Mutex<Vec<End>>,
    /// Whether no server answers, and the waits for one take their time.
    silent: AtomicBool,
    /// The ports on which a server of somebody else accepts connections.
    others: Mutex<Vec<u16>>,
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
    /// A message lets the rest come; the end of the channel is the end of the download.
    ended: std::sync::mpsc::Receiver<()>,
    going: bool,
    rest: Cursor<Vec<u8>>,
}

impl Read for Stalled {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(began) = self.began.take() {
            began.send(()).expect("told");
            buf[0] = 0;
            return Ok(1);
        }
        if !self.going {
            self.going = self.ended.recv_timeout(common::HANG).is_ok();
        }
        if !self.going {
            return Err(io::Error::other("the download was ended"));
        }
        self.rest.read(buf)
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
            dead: AtomicBool::new(false),
            kills: Arc::default(),
            live: Arc::default(),
            most: AtomicUsize::new(0),
            reaped: AtomicUsize::new(0),
            gate: Mutex::default(),
            stall: Mutex::default(),
            stalled: Mutex::default(),
            probe: Mutex::default(),
            specs_gate: Mutex::default(),
            stubborn: AtomicBool::new(false),
            forced: Mutex::default(),
            silent: AtomicBool::new(false),
            others: Mutex::default(),
        })
    }

    fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    /// Says where servers of somebody else accept connections from now on.
    fn elsewhere(&self, ports: &[u16]) {
        ports.clone_into(&mut self.others.lock().expect("lock"));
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

    /// The next look at this machine's specs waits: gives what says it began, and what lets it go.
    fn hold_specs(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (began, began_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        *self.specs_gate.lock().expect("lock") = Some((began, go_rx));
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
        let gate = self.specs_gate.lock().expect("lock").take();
        if let Some((began, go)) = gate {
            began.send(()).expect("told");
            // A thread of the runtime waits here: its other work, the sockets included, goes to another one.
            tokio::task::block_in_place(move || go.recv().expect("a go"));
        }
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
                    going: false,
                    rest: Cursor::new(vec![0_u8; self.bytes.saturating_sub(1)]),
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
        self.serving
            .store(!self.dead.load(Ordering::SeqCst), Ordering::SeqCst);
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

    fn accepts(&self, _host: &str, port: u16) -> bool {
        self.others.lock().expect("lock").contains(&port)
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
    voice_with(home, bin, fake, &[])
}

/// The group in `home`, with `vars` in its environment.
fn voice_with(home: &Path, bin: Bin, fake: &Arc<Fake>, vars: &[(&str, &str)]) -> Arc<Voice> {
    let mut env: HashMap<String, String> = vars
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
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

/// What the engine got: the head of each request, with its body after it.
type Got = mpsc::UnboundedReceiver<String>;

/// An engine that answers each request with `engine`.
async fn engine() -> (SmallEngine, Got) {
    let (seen, got) = mpsc::unbounded_channel();
    let engine = SmallEngine::start(move |mut c| {
        let seen = seen.clone();
        async move {
            while let Some(mut head) = c.head().await {
                let body = c.body(&head).await;
                head.push_str(&String::from_utf8_lossy(&body));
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
        let asked = request(self.addr, method, target, token, body);
        let (status, _, body) = soon(target, client.ask(asked)).await;
        (status, body)
    }

    /// The JSON answer of a request with the UI token.
    async fn ask(&self, method: &str, target: &str, body: &str) -> Value {
        let (status, reply) = self.send(method, target, TOKEN, body).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
        serde_json::from_slice(&reply).expect("JSON")
    }
}

/// A request as a client of `addr` sends it.
fn request(addr: SocketAddr, method: &str, target: &str, token: &str, body: &str) -> String {
    let length = if method == "POST" {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        )
    } else {
        String::new()
    };
    format!(
        "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}"
    )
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
    // As TS writes it: the folder, a `/` and the file name.
    let folder = home.0.join(".omp").join("whisper");
    let model = format!("{}/{TINY}", folder.display());
    assert_eq!(
        spawned[0].1,
        ["-m", &*model, "--host", "127.0.0.1", "--port", "9111"]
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
    assert!(Path::new(&model).exists());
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
    let clip = send_clip(&front);
    tokio::time::sleep(Duration::from_millis(100)).await;
    engine_starts(&voice, "typescript", None).await;
    assert!(!part.exists() && !model.exists());
    let answer = soon("the start", start).await.expect("answered");
    assert_eq!(answer["ok"], json!(false), "{answer}");
    assert_eq!(soon("the clip", clip).await.expect("answered"), 200);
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
    let (engine, mut got) = watching_engine(&fake).await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_spawn();
    let waiting = send_clip(&front);
    told("the spawn", began).await;
    let leaving = Arc::clone(&voice);
    let release = tokio::spawn(async move { engine_starts(&leaving, "typescript", None).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    go.send(()).expect("sent");
    soon("the release", release).await.expect("released");
    assert_eq!((fake.spawns(), fake.live()), (1, 0));
    assert_eq!(soon("the clip", waiting).await.expect("answered"), 200);
    let arrived = got.try_recv().expect("the clip went on");
    assert_eq!(
        arrived,
        (0, CLIP.as_bytes().to_vec()),
        "whole, with no server"
    );

    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    let (without, _) = got.try_recv().expect("passed on");
    assert_eq!((without, fake.spawns()), (0, 1), "the other engine's now");

    engine_starts(&voice, "rust", None).await;
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    let (with, _) = got.try_recv().expect("passed on");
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

/// Two front doors on one home folder: what both want to fetch is fetched once and is whole, and one that waits for the
/// other's download does not hold up its own change of owner.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_front_doors_fetch_a_model_once_and_whole() {
    let home = Folder::new();
    // Half of the expected size passes the gate.
    let size = 41 * 1024 * 1024;
    let (first, second) = (Fake::new(200, size), Fake::new(200, size));
    let (engine, _got) = engine().await;
    let one = voice(&home.0, Bin::Given, &first);
    let other = voice(&home.0, Bin::Given, &second);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&other)).await);
    let model = home.0.join(".omp/whisper").join(TINY);
    let part = home.0.join(".omp/whisper").join(format!("{TINY}.part"));

    let began = first.hold_download();
    engine_starts(&one, "rust", None).await;
    told("the fetch of the first", began).await;
    // The gain of the second fetches the model too, and waits.
    engine_starts(&other, "rust", None).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    engine_starts(&other, "typescript", None).await;
    engine_starts(&other, "rust", None).await;
    let asking = Arc::clone(&front);
    let install =
        tokio::spawn(async move { asking.ask("POST", "/api/whisper/install", "{}").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!install.is_finished(), "it waits for the first");
    assert!(part.exists() && !model.exists());

    for end in first.stalled.lock().expect("lock").iter() {
        end.send(()).expect("the download goes on");
    }
    let answer = soon("the install", install).await.expect("answered");
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert_eq!(
        std::fs::metadata(&model).map(|m| m.len()).ok(),
        u64::try_from(size).ok()
    );
    assert!(!part.exists());
    let fetched = |fake: &Fake| fake.fetched.lock().expect("lock").len();
    assert_eq!((fetched(&first), fetched(&second)), (1, 0));
}

/// The owner of the settings refused the change of a clip's start: the server is up and the STT elsewhere, so the next
/// clip asks for the change again.
#[tokio::test]
async fn a_refused_change_of_the_settings_is_asked_for_again_by_the_next_clip() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({}));
    owner.refuses.store(true, Ordering::SeqCst);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    soon("the refused change", owner.got.recv())
        .await
        .expect("sent");
    owner.refuses.store(false, Ordering::SeqCst);
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    let settings: Value =
        serde_json::from_slice(&std::fs::read(&owner.file).expect("read")).expect("JSON");
    assert_eq!(settings["sttUrl"], json!("http://127.0.0.1:9111"));
    assert_eq!(fake.spawns(), 1);
    owner.got.try_recv().expect("sent");
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    owner.got.try_recv().expect_err("nothing differs");
}

/// What the settings of `owner` name as the STT.
fn stt_url(owner: &Owner) -> Value {
    let settings: Value =
        serde_json::from_slice(&std::fs::read(&owner.file).expect("read")).expect("JSON");
    settings["sttUrl"].clone()
}

/// Names `url` as the STT in the settings of `owner`, as the user does.
fn name_stt(owner: &Owner, url: &str) {
    std::fs::write(&owner.file, json!({ "sttUrl": url }).to_string()).expect("written");
}

/// Two LUCIDs on one data folder share the setting of the STT. While the other's server accepts, a clip leaves the
/// setting at it; after that one has quit, the next clip points it back.
#[tokio::test]
async fn a_clip_points_the_stt_back_once_the_other_lucid_has_quit() {
    let home = Folder::new();
    with_model(&home.0);
    let owner = owner(&home.0, &json!({}));
    let (engine, _got) = engine().await;
    let lucid = |fake: &Arc<Fake>| {
        let voice = Arc::into_inner(voice(&home.0, Bin::Given, fake)).expect("its own");
        Arc::new(voice.with_settings(owner.link.clone()))
    };
    let (first, second) = (Fake::new(200, 0), Fake::new(200, 0));
    let (one, other) = (lucid(&first), lucid(&second));
    let front = Front::start(&engine, "rust", Arc::clone(&one)).await;
    let beside = Front::start(&engine, "rust", Arc::clone(&other)).await;
    engine_starts(&one, "rust", None).await;
    engine_starts(&other, "rust", Some(9200)).await;

    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9111"));
    beside.ask("POST", "/api/whisper/start", "{}").await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9200"));
    first.elsewhere(&[9200]);
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9200"));
    other.stop_whisper();
    first.elsewhere(&[]);
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9111"));
    assert_eq!((first.spawns(), second.spawns()), (1, 1));
}

/// The user's own server is named and accepts: a clip leaves the setting and starts no server, whether or not
/// somebody's server answers on the managed port.
#[tokio::test]
async fn a_clip_leaves_the_user_s_own_server_named_and_starts_none() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({ "sttUrl": "http://localhost:9000" }));
    let fake = Fake::new(200, 0);
    fake.elsewhere(&[9000]);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    for somebody_on_the_managed_port in [false, true] {
        fake.serving
            .store(somebody_on_the_managed_port, Ordering::SeqCst);
        front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
        assert_eq!(stt_url(&owner), json!("http://localhost:9000"));
        owner.got.try_recv().expect_err("no change");
        assert_eq!(fake.spawns(), 0, "{somebody_on_the_managed_port}");
    }
}

/// The user names a server of their own while the managed one is up: it stays named.
#[tokio::test]
async fn a_server_the_user_names_while_the_managed_one_is_up_stays_named() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({}));
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    owner.got.try_recv().expect("pointed at the managed server");

    name_stt(&owner, "http://127.0.0.1:9000");
    fake.elsewhere(&[9000]);
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9000"));
    owner.got.try_recv().expect_err("no change");
    assert_eq!(fake.spawns(), 1);
}

/// Settings that cannot be written are asked to change once by each clip while the address they name accepts nothing,
/// and not at all while it does.
#[tokio::test]
async fn settings_that_cannot_be_written_cost_nothing_while_the_named_server_accepts() {
    let home = Folder::new();
    with_model(&home.0);
    let mut owner = owner(&home.0, &json!({ "sttUrl": "http://127.0.0.1:9000" }));
    owner.refuses.store(true, Ordering::SeqCst);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    for clip in 0..2 {
        front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
        owner.got.try_recv().expect("asked");
        owner.got.try_recv().expect_err("once");
        assert_eq!(fake.spawns(), 1, "{clip}");
    }
    fake.elsewhere(&[9000]);
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    owner.got.try_recv().expect_err("not asked");
}

/// A share is on already when the setting is moved: the look once a minute points it back from a server that has ended,
/// and leaves one that accepts.
#[tokio::test]
async fn a_share_that_is_on_points_the_stt_back_at_its_look_once_a_minute() {
    let home = Folder::new();
    with_model(&home.0);
    let owner = owner(&home.0, &json!({}));
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    engine
        .change(&front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    until("the server", || {
        stt_url(&owner) == json!("http://127.0.0.1:9111")
    })
    .await;

    name_stt(&owner, "http://127.0.0.1:9200");
    engine.a_minute().await;
    until("the change", || {
        stt_url(&owner) == json!("http://127.0.0.1:9111")
    })
    .await;
    name_stt(&owner, "http://127.0.0.1:9000");
    fake.elsewhere(&[9000]);
    engine.a_minute().await;
    assert_eq!(stt_url(&owner), json!("http://127.0.0.1:9000"));
    assert_eq!(fake.spawns(), 1);
}

/// A share that begins while the user's own server is named starts none; once that server is gone, the next look does.
#[tokio::test]
async fn a_share_starts_the_server_when_the_user_s_own_one_is_gone() {
    let home = Folder::new();
    with_model(&home.0);
    let owner = owner(&home.0, &json!({ "sttUrl": "http://127.0.0.1:9000" }));
    let fake = Fake::new(200, 0);
    fake.elsewhere(&[9000]);
    let mut engine = sharing().await;
    let voice = Arc::into_inner(voice(&home.0, Bin::Given, &fake)).expect("its own");
    let voice = Arc::new(voice.with_settings(owner.link.clone()));
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    engine
        .change(&front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    assert_eq!(fake.spawns(), 0);

    fake.elsewhere(&[]);
    engine.a_minute().await;
    until("the change", || {
        stt_url(&owner) == json!("http://127.0.0.1:9111")
    })
    .await;
    assert_eq!(fake.spawns(), 1);
}

/// Holds a lock of the whisper folder of `home`, as another front door does.
fn hold_folder(home: &Path, name: &str) -> FileLock {
    group_lock(&home.join(".omp/whisper"), name, Duration::ZERO)
        .expect("usable")
        .expect("free")
}

/// The server below the whisper folder, as a staging leaves it.
fn stage(home: &Path) {
    let bin = home.join(".omp/whisper/bin");
    std::fs::create_dir_all(&bin).expect("made");
    std::fs::write(bin.join("whisper-server"), "").expect("written");
}

/// Another front door stages the server: a start from the settings waits for it and then stages nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_from_the_settings_waits_for_the_staging_of_another() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Missing, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let staging = hold_folder(&home.0, "whisper-server");
    let asking = Arc::clone(&front);
    let start = tokio::spawn(async move { asking.ask("POST", "/api/whisper/start", "{}").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!start.is_finished(), "it waits");
    stage(&home.0);
    drop(staging);
    let answer = soon("the start", start).await.expect("answered");
    assert_eq!(answer["ok"], json!(true), "{answer}");
    assert!(fake.fetched.lock().expect("lock").is_empty());
}

/// Half of the server can be there while another front door copies it in: a clip starts it only afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clip_waits_for_the_staging_of_another_before_it_starts_the_server() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Missing, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;

    let staging = hold_folder(&home.0, "whisper-server");
    stage(&home.0);
    let clip = send_clip(&front);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake.spawns(), 0, "it waits");
    drop(staging);
    assert_eq!(soon("the clip", clip).await.expect("answered"), 200);
    assert_eq!(fake.spawns(), 1);
}

/// Without the lock nobody can say whether another front door is still copying the server in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clip_starts_no_server_when_the_lock_of_the_staging_cannot_be_used() {
    let home = Folder::new();
    with_model(&home.0);
    stage(&home.0);
    let locks = home.0.join(".omp/whisper/locks");
    std::fs::write(&locks, "a file where the folder of the locks goes").expect("written");
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Missing, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;
    assert_eq!(
        soon("the clip", send_clip(&front)).await.expect("answered"),
        200
    );
    assert_eq!(fake.spawns(), 0);

    std::fs::remove_file(&locks).expect("removed");
    assert_eq!(
        soon("the clip", send_clip(&front)).await.expect("answered"),
        200
    );
    assert_eq!(fake.spawns(), 1);
}

/// A server from elsewhere needs nothing written below the whisper folder.
#[cfg(unix)]
#[tokio::test]
async fn a_server_from_elsewhere_starts_beside_a_whisper_folder_that_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let folder = home.0.join(".omp/whisper");
    let mode = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    mode(0o555);
    // As root the folder can be written all the same, and the test says nothing.
    for target in ["/api/whisper/install", "/api/whisper/start"] {
        let answer = front.ask("POST", target, "{}").await;
        assert_eq!(answer["ok"], json!(true), "{target} {answer}");
    }
    mode(0o755);
    assert_eq!(fake.spawns(), 1);
}

const CLIP: &str = r#"{"audioB64":"UklGRg==","mime":"audio/wav"}"#;

/// Sends a clip through `front` and gives the status of the answer.
fn send_clip(front: &Arc<Front>) -> tokio::task::JoinHandle<u16> {
    let front = Arc::clone(front);
    tokio::spawn(async move { front.send("POST", "/api/transcribe", TOKEN, CLIP).await.0 })
}

/// An engine that says of each request how many servers ran when it arrived, with its body.
async fn watching_engine(
    fake: &Arc<Fake>,
) -> (SmallEngine, mpsc::UnboundedReceiver<(usize, Vec<u8>)>) {
    let (arrived, got) = mpsc::unbounded_channel();
    let fake = Arc::clone(fake);
    let engine = SmallEngine::start(move |mut c| {
        let (fake, arrived) = (Arc::clone(&fake), arrived.clone());
        async move {
            while let Some(head) = c.head().await {
                let body = c.body(&head).await;
                let _ = arrived.send((fake.live(), body));
                c.send("HTTP/1.1 200 X\r\nContent-Length: 6\r\n\r\nengine")
                    .await;
            }
        }
    })
    .await;
    (engine, got)
}

/// The idle time of the server.
const IDLE: Duration = Duration::from_mins(10);

/// Moves tokio's clock on by `by` and lets what that wakes run.
async fn later(by: Duration) {
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// Lets idle times pass until the server is stopped.
async fn stopped_when_idle(fake: &Fake) {
    // Some, for what has to happen first on a loaded machine.
    for _ in 0..50 {
        later(IDLE + Duration::from_secs(1)).await;
        if fake.live() == 0 {
            return;
        }
    }
    panic!("the server is still up");
}

#[tokio::test]
async fn a_lent_clip_finds_the_server_up_and_uses_it_until_its_answer_is_through() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let rest = Arc::new(tokio::sync::Notify::new());
    let (arrived, mut got) = mpsc::unbounded_channel();
    let engine = SmallEngine::start({
        let (fake, rest) = (Arc::clone(&fake), Arc::clone(&rest));
        move |mut c| {
            let (fake, rest, arrived) = (Arc::clone(&fake), Arc::clone(&rest), arrived.clone());
            async move {
                let Some(head) = c.head().await else {
                    return;
                };
                let body = c.body(&head).await;
                let _ = arrived.send((fake.live(), body));
                c.send("HTTP/1.1 200 X\r\nContent-Length: 10\r\n\r\nthe w")
                    .await;
                rest.notified().await;
                c.send("ords.").await;
                c.head().await;
            }
        }
    })
    .await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    let mut client = Conn::open(front.addr).await;
    client
        .send(request(front.addr, "POST", "/api/transcribe", TOKEN, CLIP))
        .await;
    let head = soon("a reply", client.head()).await.expect("a reply");
    assert_eq!(common::status(&head), 200);
    assert_eq!(soon("the start", client.exactly(5)).await, b"the w");
    assert_eq!(
        got.try_recv().ok(),
        Some((1, CLIP.as_bytes().to_vec())),
        "the server was up when the clip went on"
    );
    later(IDLE * 2).await;
    assert_eq!(
        fake.kills.load(Ordering::SeqCst),
        0,
        "in use while the answer is not through"
    );
    rest.notify_one();
    assert_eq!(soon("the end", client.exactly(5)).await, b"ords.");
    stopped_when_idle(&fake).await;
    assert_eq!(fake.spawns(), 1);
}

#[tokio::test]
async fn a_clip_goes_on_when_the_server_does_not_come_up() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    fake.dead.store(true, Ordering::SeqCst);
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let (status, body) = front.send("POST", "/api/transcribe", TOKEN, "{}").await;
    assert_eq!((status, &body[..]), (200, &b"engine"[..]));
    assert_eq!((fake.spawns(), fake.live()), (1, 0));
}

#[tokio::test]
async fn nothing_is_brought_for_what_the_engine_refuses_or_sees_to_itself() {
    for (owner, token) in [("rust", ""), ("rust", "no"), ("typescript", TOKEN)] {
        let home = Folder::new();
        with_model(&home.0);
        let fake = Fake::new(200, 0);
        let (engine, mut got) = engine().await;
        let creator = [("LUCID_BUILD_FLAVOR", "creator")];
        let voice = voice_with(&home.0, Bin::Given, &fake, &creator);
        let front = Front::start(&engine, owner, Arc::clone(&voice)).await;
        engine_starts(&voice, owner, None).await;
        for (target, body) in [
            ("/api/transcribe", "{}"),
            ("/api/creator/align", "{}"),
            ("/api/creator/probe", "{}"),
            ("/api/collab/start", r#"{"allowEdit":true}"#),
        ] {
            let (status, reply) = front.send("POST", target, token, body).await;
            assert_eq!((status, &reply[..]), (200, &b"engine"[..]), "{target}");
            soon("the request", got.recv()).await.expect("a request");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        got.try_recv().expect_err("the share is not looked at");
        assert_eq!(fake.spawns(), 0, "{owner} {token:?}");
        assert!(fake.fetched.lock().expect("lock").is_empty(), "{owner}");
    }
}

#[tokio::test]
async fn a_clip_whose_client_leaves_while_it_waits_reaches_the_engine_and_is_let_go() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let (engine, mut got) = watching_engine(&fake).await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_spawn();
    let mut client = Conn::open(front.addr).await;
    client
        .send(request(front.addr, "POST", "/api/transcribe", TOKEN, CLIP))
        .await;
    told("the spawn", began).await;
    drop(client);
    tokio::time::sleep(Duration::from_millis(100)).await;
    go.send(()).expect("sent");
    let arrived = soon("the clip", got.recv()).await;
    assert_eq!(arrived, Some((1, CLIP.as_bytes().to_vec())));
    stopped_when_idle(&fake).await;
}

/// An engine that has a share: whether guests may drive it, `None` while none is on.
struct Sharing {
    engine: SmallEngine,
    share: Arc<Mutex<Option<bool>>>,
    /// The next look at the share gets no answer.
    mute: Arc<AtomicBool>,
    /// What the last look said it was.
    looked_as: Arc<Mutex<Option<String>>>,
    /// The method and path of each request.
    got: Got,
}

/// A look at the share, as the engine gets it.
const LOOK: &str = "GET /api/collab/status";

async fn sharing() -> Sharing {
    let share = Arc::new(Mutex::new(None));
    let mute = Arc::new(AtomicBool::new(false));
    let looked_as = Arc::new(Mutex::new(None));
    let (seen, got) = mpsc::unbounded_channel();
    let engine = SmallEngine::start({
        let (share, mute) = (Arc::clone(&share), Arc::clone(&mute));
        let looked_as = Arc::clone(&looked_as);
        move |mut c| {
            let (share, seen) = (Arc::clone(&share), seen.clone());
            let (mute, looked_as) = (Arc::clone(&mute), Arc::clone(&looked_as));
            async move {
                while let Some(head) = c.head().await {
                    let body = c.body(&head).await;
                    let line = head.split(" HTTP/").next().expect("a request line");
                    let data = {
                        let mut share = share.lock().expect("lock");
                        match line {
                            "POST /api/collab/start" => {
                                let body: Value = serde_json::from_slice(&body).expect("JSON");
                                *share = Some(body["allowEdit"] == true);
                            }
                            "POST /api/collab/stop" => *share = None,
                            _ => {}
                        }
                        json!({ "ok": true, "data": {
                            "active": share.is_some(), "allowEdit": *share == Some(true)
                        } })
                        .to_string()
                    };
                    let mut status = "200 X";
                    if line == LOOK {
                        *looked_as.lock().expect("lock") =
                            common::header(&head, "x-lucid-client").map(str::to_owned);
                        if mute.swap(false, Ordering::SeqCst) {
                            status = "500 X";
                        }
                    }
                    let _ = seen.send(line.to_owned());
                    let length = data.len();
                    c.send(format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{data}"
                    ))
                    .await;
                }
            }
        }
    })
    .await;
    Sharing {
        engine,
        share,
        mute,
        looked_as,
        got,
    }
}

impl Sharing {
    /// Sends a change of the share through `front` and waits for the look at it that follows.
    async fn change(&mut self, front: &Front, target: &str, body: &str) {
        while self.got.try_recv().is_ok() {}
        let (status, _) = front.send("POST", target, TOKEN, body).await;
        assert_eq!(status, 200, "{target}");
        self.looked().await;
    }

    /// Waits for a look and for what follows from its answer.
    async fn looked(&mut self) {
        soon("the look", async {
            while self.got.recv().await.expect("a request") != LOOK {}
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    /// Lets a minute pass and waits for the look that is then due. On a loaded machine the watch may not have begun
    /// its minute yet when the clock moves, so the clock moves again when no look comes.
    async fn a_minute(&mut self) {
        while self.got.try_recv().is_ok() {}
        for _ in 0..15 {
            later(Duration::from_secs(61)).await;
            if tokio::time::timeout(Duration::from_secs(2), self.looked())
                .await
                .is_ok()
            {
                return;
            }
        }
        panic!("no look in 15 minutes of the clock");
    }
}

/// Waits until `what` is so.
async fn until(what: &str, so: impl Fn() -> bool) {
    soon(what, async {
        while !so() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_share_that_guests_may_drive_keeps_the_server_up_until_it_ends() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let start = "/api/collab/start";

    engine.change(&front, start, r#"{"allowEdit":false}"#).await;
    assert_eq!(fake.spawns(), 0, "guests who only watch send no clips");

    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    until("the server", || fake.live() == 1).await;
    for _ in 0..2 {
        later(IDLE * 2).await;
        assert_eq!(fake.kills.load(Ordering::SeqCst), 0, "up while shared");
    }
    engine.change(&front, "/api/collab/stop", "{}").await;
    stopped_when_idle(&fake).await;

    // One that ends by itself is seen by the look once a minute.
    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    until("the server again", || fake.live() == 1).await;
    *engine.share.lock().expect("lock") = None;
    engine.a_minute().await;
    stopped_when_idle(&fake).await;
    assert_eq!(fake.spawns(), 2);
}

#[tokio::test]
async fn a_new_share_takes_the_look_over_and_one_look_without_an_answer_ends_nothing() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let start = "/api/collab/start";

    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    until("the server", || fake.live() == 1).await;
    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    engine.a_minute().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    engine.got.try_recv().expect_err("one look a minute");
    assert_eq!(
        engine.looked_as.lock().expect("lock").as_deref(),
        Some("job-wake"),
        "no window of the engine's"
    );

    engine.mute.store(true, Ordering::SeqCst);
    engine.a_minute().await;
    assert!(!engine.mute.load(Ordering::SeqCst), "it got no answer");
    later(IDLE * 2).await;
    assert_eq!(fake.kills.load(Ordering::SeqCst), 0, "still shared");

    *engine.share.lock().expect("lock") = None;
    engine.a_minute().await;
    stopped_when_idle(&fake).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_look_that_is_late_brings_nothing_for_a_share_that_has_ended() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    // What the gain does has looked at the machine by then.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (began, go) = fake.hold_specs();
    engine
        .change(&front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    told("the look at what the share needs", began).await;
    engine.change(&front, "/api/collab/stop", "{}").await;
    go.send(()).expect("sent");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(fake.spawns(), 0);
}

#[tokio::test]
async fn a_server_that_comes_up_long_after_its_share_has_ended_is_stopped_when_idle() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    let (began, go) = fake.hold_spawn();
    engine
        .change(&front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    told("the spawn", began).await;
    engine.change(&front, "/api/collab/stop", "{}").await;
    later(IDLE + Duration::from_secs(1)).await;
    go.send(()).expect("sent");
    until("the server", || fake.live() == 1).await;
    stopped_when_idle(&fake).await;
}

#[tokio::test]
async fn a_share_tries_a_server_that_does_not_come_up_once_and_the_next_clip_tries_again() {
    let home = Folder::new();
    with_model(&home.0);
    let fake = Fake::new(200, 0);
    fake.dead.store(true, Ordering::SeqCst);
    let mut engine = sharing().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let start = "/api/collab/start";

    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    until("the try", || fake.spawns() == 1).await;
    for _ in 0..3 {
        engine.a_minute().await;
    }
    assert_eq!(fake.spawns(), 1, "not at each look");
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!(fake.spawns(), 2, "a clip tries");
    engine.change(&front, start, r#"{"allowEdit":true}"#).await;
    until("the try of the new share", || fake.spawns() == 3).await;
}

#[tokio::test]
async fn a_share_holds_the_server_only_while_the_settings_ask_for_it() {
    let home = Folder::new();
    with_model(&home.0);
    // As a start would store them, so none of these tests' starts sends a change.
    let whisper = json!({ "sttProvider": "whisper", "sttUrl": "http://127.0.0.1:9111" });
    let settings = owner(&home.0, &whisper);
    let fake = Fake::new(200, 0);
    let mut engine = sharing().await;
    let group = voice(&home.0, Bin::Given, &fake);
    let group = Arc::into_inner(group).expect("its own");
    let voice = Arc::new(group.with_settings(settings.link.clone()));
    let front = Front::start(&engine.engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;

    engine
        .change(&front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    until("the server", || fake.live() == 1).await;
    let other = json!({ "sttProvider": "elevenlabs" }).to_string();
    std::fs::write(&settings.file, other).expect("written");
    engine.a_minute().await;
    stopped_when_idle(&fake).await;

    std::fs::write(&settings.file, whisper.to_string()).expect("written");
    engine.a_minute().await;
    until("the server again", || fake.live() == 1).await;
    later(IDLE * 2).await;
    assert_eq!((fake.spawns(), fake.live()), (2, 1));
}

#[tokio::test]
async fn requests_wait_for_one_fetch_of_whistle_s_files_and_not_for_ever() {
    let home = Folder::new();
    let settings = owner(&home.0, &json!({ "sttProvider": "whistle" }));
    let fake = Fake::new(200, 0);
    let (engine, _got) = engine().await;
    let group = voice(&home.0, Bin::Given, &fake);
    let group = Arc::into_inner(group).expect("its own");
    let voice = Arc::new(group.with_settings(settings.link.clone()));
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    let asked = request(front.addr, "POST", "/api/transcribe", TOKEN, CLIP);
    let fetched = || fake.fetched.lock().expect("lock").len();

    // Two wait for the one under way, and it fails.
    let began = fake.hold_download();
    let mut first = Conn::open(front.addr).await;
    first.send(&asked).await;
    told("the download", began).await;
    let mut second = Conn::open(front.addr).await;
    second.send(&asked).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    fake.cancel_downloads();
    for client in [&mut first, &mut second] {
        let head = soon("a reply", client.head()).await.expect("a reply");
        assert_eq!(client.body(&head).await, b"engine");
    }
    assert_eq!(fetched(), 1, "not again for who waited");

    // One that stands still is waited for as long as a server is.
    let began = fake.hold_download();
    let mut first = Conn::open(front.addr).await;
    first.send(&asked).await;
    told("the download", began).await;
    later(Duration::from_secs(46)).await;
    let head = soon("a reply", first.head()).await.expect("a reply");
    assert_eq!(first.body(&head).await, b"engine");
    let (status, _) = front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
    assert_eq!((status, fetched()), (200, 2), "the next does not wait");
    fake.cancel_downloads();
}

/// Whistle's files as a fetch leaves them.
fn with_whistle(dir: &Path) {
    std::fs::create_dir_all(dir).expect("made");
    for name in ["needle.js", "needle.wasm", "whistle.cact"] {
        std::fs::write(dir.join(name), "w").expect("written");
    }
}

#[tokio::test]
async fn whistle_s_files_are_fetched_before_a_request_that_runs_it_goes_on() {
    let home = Folder::new();
    let settings = owner(&home.0, &json!({ "sttProvider": "whistle" }));
    let fake = Fake::new(200, 0);
    let (engine, mut got) = engine().await;
    let creator = [("LUCID_BUILD_FLAVOR", "creator")];
    let group = voice_with(&home.0, Bin::Given, &fake, &creator);
    let group = Arc::into_inner(group).expect("its own");
    let voice = Arc::new(group.with_settings(settings.link.clone()));
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;
    let fetched = || fake.fetched.lock().expect("lock").clone();

    let runs_whistle = [
        ("/api/transcribe", "{}"),
        ("/api/creator/align", r#"{"trackId":"x"}"#),
        ("/api/creator/probe", r#"{"providerId":"whistle"}"#),
        ("/api/creator/probe", "{}"),
        ("/api/creator/probe", r#"{"providerId":"nobody"}"#),
    ];
    for (target, body) in runs_whistle {
        let began = fake.hold_download();
        let asking = Arc::clone(&front);
        let answer = tokio::spawn(async move { asking.send("POST", target, TOKEN, body).await });
        told("the download", began).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        got.try_recv().expect_err("not before the files");
        // It fails, and the next request tries again.
        fake.cancel_downloads();
        let answer = soon(target, answer).await.expect("answered");
        assert_eq!((answer.0, &answer.1[..]), (200, &b"engine"[..]), "{target}");
        let arrived = soon("the request", got.recv()).await.expect("a request");
        assert!(arrived.starts_with(&format!("POST {target} ")), "{arrived}");
        assert!(arrived.ends_with(body), "{arrived}");
    }
    assert_eq!(fetched().len(), runs_whistle.len());
    assert!(fetched().iter().all(|url| url.ends_with("/needle.js")));
    assert_eq!(fake.spawns(), 0, "no server for Whistle");

    let other = r#"{"providerId":"comfyui"}"#;
    front.send("POST", "/api/creator/probe", TOKEN, other).await;
    assert_eq!(fetched().len(), runs_whistle.len(), "not probed");

    // A guest's clips do not pass this program: the files are fetched at the start of the share.
    let mut shared = sharing().await;
    let other_front = Front::start(&shared.engine, "rust", Arc::clone(&voice)).await;
    let before = fetched().len();
    shared
        .change(&other_front, "/api/collab/start", r#"{"allowEdit":true}"#)
        .await;
    until("the fetch for the share", || fetched().len() > before).await;
    for _ in 0..2 {
        shared.a_minute().await;
    }
    assert_eq!(fetched().len(), before + 1, "once for a share");
    shared.change(&other_front, "/api/collab/stop", "{}").await;

    with_whistle(&home.0.join(".omp/whistle"));
    let before = fetched().len();
    for (target, body) in runs_whistle {
        front.send("POST", target, TOKEN, body).await;
    }
    assert_eq!(fetched().len(), before, "they are there");
}

#[tokio::test]
async fn whistle_s_files_are_found_where_the_engine_looks_and_the_creator_routes_fetch_in_that_build()
 {
    let home = Folder::new();
    let settings = owner(&home.0, &json!({ "sttProvider": "whistle" }));
    with_whistle(&home.0.join("named"));
    let creator = ("LUCID_BUILD_FLAVOR", "creator");
    // A relative folder is read from the engine's folder, which is `home` here.
    let named: &[(&str, &str)] = &[creator, ("LUCID_WHISTLE_DIR", "named")];
    let standard: &[(&str, &str)] = &[];
    for (vars, targets) in [
        (
            named,
            &[
                "/api/transcribe",
                "/api/creator/align",
                "/api/creator/probe",
            ][..],
        ),
        (standard, &["/api/creator/align", "/api/creator/probe"][..]),
    ] {
        let fake = Fake::new(200, 0);
        let (engine, _got) = engine().await;
        let group = voice_with(&home.0, Bin::Given, &fake, vars);
        let group = Arc::into_inner(group).expect("its own");
        let voice = Arc::new(group.with_settings(settings.link.clone()));
        let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
        engine_starts(&voice, "rust", None).await;
        for &target in targets {
            front.send("POST", target, TOKEN, "{}").await;
        }
        assert!(fake.fetched.lock().expect("lock").is_empty(), "{vars:?}");
    }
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
        let voice = Arc::new(voice.with_settings(owner.link.clone()));
        let (engine, _got) = engine().await;
        let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
        engine_starts(&voice, "rust", None).await;
        front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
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
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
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
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Front::start(&engine, "rust", Arc::clone(&voice)).await;
    engine_starts(&voice, "rust", None).await;
    front.send("POST", "/api/transcribe", TOKEN, CLIP).await;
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
    let (engine, _got) = engine().await;
    let voice = voice(&home.0, Bin::Given, &fake);
    let front = Arc::new(Front::start(&engine, "rust", Arc::clone(&voice)).await);
    engine_starts(&voice, "rust", None).await;
    let clip = send_clip(&front);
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
    assert_eq!(soon("the clip", clip).await.expect("answered"), 200);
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
