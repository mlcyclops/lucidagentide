// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` in the front door, against a stand-in for the TypeScript engine that proves itself, names the
//! saved keys, speaks, clones, takes the audit records and owns the settings file.

mod common;

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Conn, Folder, SmallEngine, header, prove, soon, status, who};
use lucid_base::origin_guard::ReqShape;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owner_switch::Guards;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::reports::{Config, Reports};
use lucid_engine::settings_link::SettingsLink;
use lucid_media::tts_backend::{WavFormat, build_wav};
use lucid_settings::change::Change;
use lucid_settings::clock::SystemClock;
use lucid_settings::owner::{FollowUp, Owner, Request as SettingsRequest};
use lucid_settings::registry::Effect;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use lucid_workspace::report_copy::{CLEAN_BUSY, ObjectFormat, copy_name};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const INTERNAL: &str = "internal-token-of-this-start-0123";
const SETTINGS_TOKEN: &str = "settings-token-of-this-start-0123";
const ENGINE_SAYS: &str = r#"{"from":"engine"}"#;
/// Names the stand-ins' socket files, of which a test may start several.
static STARTED: AtomicUsize = AtomicUsize::new(0);

/// Every route of the group.
const ROUTES: [(&str, &str); 14] = [
    ("GET", "/api/reports"),
    ("GET", "/api/report"),
    ("POST", "/api/report/archive"),
    ("POST", "/api/report/restore"),
    ("POST", "/api/report/delete"),
    ("GET", "/api/brief"),
    ("GET", "/api/brief/ckl"),
    ("GET", "/api/brief/poam"),
    ("POST", "/api/brief/audio"),
    ("POST", "/api/eval/report"),
    ("POST", "/api/eval/rollup"),
    ("GET", "/api/report/repos"),
    ("POST", "/api/report/repos/add"),
    ("GET", "/api/compliance/report"),
];

/// A home folder with a settings file that names a workspace, removed at the end.
struct Home {
    root: PathBuf,
    folder: Folder,
}

impl Home {
    fn new() -> Self {
        let folder = Folder::new();
        for dir in [
            "home/.omp/lucid-briefs/archived",
            "ws/.omp/loops/archived",
            "data",
            "bin",
        ] {
            std::fs::create_dir_all(folder.0.join(dir)).expect("folders");
        }
        // git does not take the `\\?\` form that Windows gives a real path.
        let root = if cfg!(windows) {
            folder.0.clone()
        } else {
            std::fs::canonicalize(&folder.0).expect("real")
        };
        let home = Self { root, folder };
        home.settings(&json!({ "workspace": home.root.join("ws") }));
        // Nobody is signed in to GitHub, and nothing asks GitHub.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let gh = home.root.join("bin/gh");
            std::fs::write(&gh, "#!/bin/sh\nexit 1\n").expect("written");
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        home
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn settings(&self, value: &Value) {
        std::fs::write(self.root.join("data/gui.json"), value.to_string()).expect("settings");
    }

    fn read_settings(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.root.join("data/gui.json")).expect("there"))
            .expect("JSON")
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("folder");
        std::fs::write(p, text).expect("file");
    }

    fn has(&self, rel: &str) -> bool {
        self.root.join(rel).exists()
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).expect("there")
    }

    fn env(&self) -> HashMap<String, String> {
        let text = |p: PathBuf| p.to_str().expect("UTF-8").to_owned();
        let mut path = vec![self.root.join("bin")];
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").expect("a search path"),
        ));
        let path = std::env::join_paths(path).expect("a search path");
        let mut env = HashMap::from([
            ("PATH".to_owned(), path.into_string().expect("UTF-8")),
            ("HOME".to_owned(), text(self.home())),
            ("USERPROFILE".to_owned(), text(self.home())),
            ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
            (
                "LUCID_GUI_SETTINGS_FILE".to_owned(),
                text(self.root.join("data/gui.json")),
            ),
            ("LUCID_DATA_ROOT".to_owned(), text(self.root.join("data"))),
        ]);
        // git on Windows needs them.
        for name in ["SystemRoot", "TEMP", "TMP"] {
            if let Ok(value) = std::env::var(name) {
                env.insert(name.to_owned(), value);
            }
        }
        env
    }

    fn config(&self, env: HashMap<String, String>) -> Config {
        Config::new(self.home(), self.root.clone(), env, UI.to_owned())
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@t.test")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@t.test")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("UTF-8")
            .trim()
            .to_owned()
    }

    fn commit(&self, dir: &Path, file: &str, subject: &str) {
        std::fs::write(dir.join(file), format!("{subject}\n")).expect("written");
        self.git(dir, &["add", "-A"]);
        self.git(dir, &["commit", "-q", "-m", subject]);
    }

    /// A repository with a log and one commit.
    fn repo(&self, name: &str) -> PathBuf {
        let dir = self.root.join(name);
        std::fs::create_dir_all(&dir).expect("made");
        self.git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(
            dir.join("PROGRESS.md"),
            "## P-DOOR.1 The door\n**Shipped:** the front door answers.\n",
        )
        .expect("written");
        self.commit(&dir, "a.txt", "add a.txt");
        dir
    }
}

/// The file of a loose object.
fn loose(repo: &Path, id: &str) -> PathBuf {
    repo.join(".git/objects").join(&id[..2]).join(&id[2..])
}

fn remove(file: &Path) {
    let mut rights = std::fs::metadata(file).expect("there").permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "git writes objects read-only, Windows keeps them"
    )]
    rights.set_readonly(false);
    std::fs::set_permissions(file, rights).expect("chmod");
    std::fs::remove_file(file).expect("removed");
}

/// The owner table of this checkout with `reports` given to `owner`.
fn table(owner: &str) -> OwnerTable {
    let text = include_str!("../../../../docs/parity/engine-owners.json");
    let mut table: serde_json::Value = serde_json::from_str(text).expect("the table");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "reports" {
            group["owner"] = owner.into();
        }
    }
    OwnerTable::from_json(&table.to_string()).expect("a table")
}

/// No secret is stored here.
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

/// A WAV of 8 kHz mono 16-bit.
fn wav(samples: &[u8]) -> Vec<u8> {
    build_wav(
        WavFormat {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
        },
        samples,
    )
}

fn spoken(audio: &[u8], mime: &str) -> Value {
    json!({ "ok": true, "data": { "audioB64": STANDARD.encode(audio), "mime": mime, "note": "" } })
}

fn silent(note: &str) -> Value {
    json!({ "ok": true, "data": { "audioB64": null, "mime": "audio/mpeg", "note": note } })
}

/// What the stand-in was asked, and what it answers.
struct Stand {
    /// `METHOD path`, the head and the body of each request after the health question.
    seen: Mutex<Vec<(String, String, Value)>>,
    settings: Owner,
    /// The answers to `/api/tts/speak`, in order; then a short WAV. `null`: the connection closes without one.
    speak: Mutex<VecDeque<Value>>,
    /// The answer to `/internal/workspace/clone`.
    clone: Mutex<Value>,
    /// The settings owner stores nothing.
    refuses: AtomicBool,
    /// The vault does not name its keys.
    vault_shut: AtomicBool,
}

impl Stand {
    fn bodies(&self, request: &str) -> Vec<Value> {
        let seen = self.seen.lock().expect("lock poisoned");
        let of = seen.iter().filter(|(r, _, _)| r == request);
        of.map(|(_, _, body)| body.clone()).collect()
    }

    fn head(&self, request: &str) -> String {
        let seen = self.seen.lock().expect("lock poisoned");
        let found = seen.iter().find(|(r, _, _)| r == request);
        found.expect("it was asked").1.clone()
    }

    fn asked(&self) -> Vec<String> {
        let seen = self.seen.lock().expect("lock poisoned");
        seen.iter().map(|(r, _, _)| r.clone()).collect()
    }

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
            let (code, answer) = match &*path {
                "/api/vault/list" if self.vault_shut.load(Ordering::Relaxed) => {
                    (200, json!({ "ok": false, "error": "no" }).to_string())
                }
                "/api/vault/list" => {
                    let entries = json!([{ "ref": "key:SAVED_KEY" }, { "ref": "turn:credential" }]);
                    (
                        200,
                        json!({ "ok": true, "data": { "status": {}, "entries": entries } })
                            .to_string(),
                    )
                }
                "/api/tts/speak" => {
                    let next = self.speak.lock().expect("lock poisoned").pop_front();
                    if next == Some(Value::Null) {
                        return;
                    }
                    (
                        200,
                        next.unwrap_or_else(|| spoken(&wav(&[1, 0]), "audio/wav"))
                            .to_string(),
                    )
                }
                "/internal/workspace/clone" => {
                    (200, self.clone.lock().expect("lock poisoned").to_string())
                }
                "/internal/security/event" => {
                    (200, json!({ "ok": true, "data": null }).to_string())
                }
                "/internal/settings/change" if self.refuses.load(Ordering::Relaxed) => {
                    (500, json!({ "v": 1, "result": "failed" }).to_string())
                }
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
                _ => (200, ENGINE_SAYS.to_owned()),
            };
            c.send(format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            ))
            .await;
        }
    }
}

/// Whether the stand-in has come up when the front door starts.
#[derive(Clone, Copy)]
enum Came {
    Up,
    NotYet,
}

struct Front {
    addr: SocketAddr,
    state: watch::Sender<EngineState>,
    owners: watch::Sender<OwnerTable>,
    stand: Arc<Stand>,
    reports: Arc<Reports>,
    _engine: SmallEngine,
}

impl Front {
    async fn start(home: &Home) -> Self {
        Self::with(home, "rust", home.env(), Came::Up).await
    }

    /// A front door with `reports` given to `owner`, before the stand-in, which is up or has not come up yet.
    async fn with(home: &Home, owner: &str, env: HashMap<String, String>, came: Came) -> Self {
        let config = home.config(env);
        let note = Arc::new(|_: &str| {});
        let settings = Owner::open(
            &config.settings,
            SETTINGS_TOKEN,
            Arc::new(SystemClock::default()),
            Arc::new(NoVault),
            Box::new(Nothing),
            note,
        )
        .expect("the settings");
        let stand = Arc::new(Stand {
            seen: Mutex::default(),
            settings,
            speak: Mutex::default(),
            clone: Mutex::new(json!({ "ok": false, "error": "no clone was expected" })),
            refuses: AtomicBool::default(),
            vault_shut: AtomicBool::default(),
        });
        let socket = format!("{}.sock", STARTED.fetch_add(1, Ordering::Relaxed));
        let file = home.folder.0.join(socket);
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
        let (state, watched) = watch::channel(match came {
            Came::Up => EngineState::Up(running),
            Came::NotYet => EngineState::Down("it is starting".to_owned()),
        });
        let (owners, served) = watch::channel(table(owner));
        let calls = InternalCalls::new(watched.clone(), addr.port(), INTERNAL);
        let link = SettingsLink::new(watched.clone(), SETTINGS_TOKEN, config.settings.clone());
        let reports = Arc::new(Reports::new(config).with_engine(calls.clone(), link));
        let door = FrontDoor::new(addr.port(), watched, served, Limits::default())
            .with_internal(calls)
            .with_reports(Arc::clone(&reports));
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            state,
            owners,
            stand,
            reports,
            _engine: engine,
        }
    }

    fn request(&self, method: &str, target: &str, token: &str, body: &str) -> String {
        // The guard asks a request that may change something for a JSON body.
        let length = if matches!(method, "GET" | "HEAD") {
            String::new()
        } else {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        };
        format!(
            "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
            self.addr
        )
    }

    async fn send(&self, method: &str, target: &str, body: &str) -> (u16, String, String) {
        let request = self.request(method, target, UI, body);
        let (code, head, body) = Conn::open(self.addr).await.ask(request).await;
        (code, head, String::from_utf8(body).expect("UTF-8"))
    }

    /// The body of an answer of a route, with the headers of `json()`.
    async fn answer(&self, method: &str, target: &str, body: &str) -> String {
        let (code, head, answer) = self.send(method, target, body).await;
        assert_eq!(code, 200, "{method} {target}: {answer}");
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
        answer
    }

    async fn json(&self, method: &str, target: &str, body: &Value) -> Value {
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        serde_json::from_str(&self.answer(method, target, &body).await).expect("JSON")
    }

    /// A brief of `repos`, without a fetch of its own.
    async fn brief(&self, repos: &[&Path], role: &str) -> String {
        let repos: Vec<Value> = repos
            .iter()
            .map(|path| json!({ "path": path, "fetch": false }))
            .collect();
        let answer = self
            .json(
                "POST",
                "/api/brief",
                &json!({ "repos": repos, "role": role }),
            )
            .await;
        assert_eq!(answer["ok"], true, "{answer}");
        answer["data"]["brief"]
            .as_str()
            .expect("a brief")
            .to_owned()
    }
}

#[tokio::test]
async fn every_route_needs_the_ui_token_in_its_header() {
    let home = Home::new();
    let front = Front::start(&home).await;
    for (method, target) in ROUTES {
        for token in ["", "no", &UI[1..]] {
            for target in [target.to_owned(), format!("{target}?t={UI}")] {
                let request = front.request(method, &target, token, "{}");
                let (code, _, body) = Conn::open(front.addr).await.ask(request).await;
                assert_eq!(
                    (code, &body[..]),
                    (403, &b"forbidden"[..]),
                    "{method} {target}"
                );
            }
        }
    }
    assert_eq!(front.stand.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn head_is_answered_here_and_the_compliance_report_is_lent() {
    let home = Home::new();
    let front = Front::start(&home).await;
    for target in [
        "/api/reports",
        "/api/report",
        "/api/brief/ckl",
        "/api/brief/poam",
    ] {
        let mut c = Conn::open(front.addr).await;
        c.send(front.request("HEAD", target, UI, "")).await;
        let head = soon("a head", c.head()).await.expect("a reply");
        assert_eq!(status(&head), 200, "{target}: {head}");
        let length: usize = header(&head, "content-length")
            .expect("a length")
            .parse()
            .expect("a number");
        assert!(length > 0, "{target}");
    }
    assert_eq!(front.stand.asked(), Vec::<String>::new());

    for method in ["HEAD", "POST"] {
        let mut c = Conn::open(front.addr).await;
        c.send(front.request(method, "/api/compliance/report", UI, "{}"))
            .await;
        let head = soon("a head", c.head()).await.expect("a reply");
        assert_eq!(
            (status(&head), header(&head, "allow")),
            (405, Some("GET")),
            "{method}"
        );
    }
    let (code, _, body) = front.send("GET", "/api/compliance/report", "").await;
    assert_eq!((code, body.as_str()), (200, ENGINE_SAYS));
    let head = front.stand.head("GET /api/compliance/report");
    assert_eq!(
        header(&head, "x-lucid-internal"),
        Some(INTERNAL),
        "marked as lent"
    );
}

#[tokio::test]
async fn reports_are_listed_read_and_moved_here_and_loop_reports_are_lent() {
    let home = Home::new();
    home.put(
        "home/.omp/lucid-briefs/k1-executive.md",
        "# Engineering Update\nbody",
    );
    home.put(
        "ws/.omp/loops/aaa-x.report.md",
        "# After-Action Report: Goal\n**\u{2705} Goal met**",
    );
    let front = Front::start(&home).await;

    let list = front.json("GET", "/api/reports", &Value::Null).await;
    let kinds: Vec<&str> = list["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|r| r["kind"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(kinds.len(), 2, "{list}");
    assert!(kinds.contains(&"aar") && kinds.contains(&"brief"), "{list}");
    assert_eq!(
        front
            .answer("GET", "/api/report?kind=brief&rel=k1-executive.md", "")
            .await,
        r##"{"ok":true,"data":{"kind":"brief","rel":"k1-executive.md","markdown":"# Engineering Update\nbody"}}"##
    );
    let loop_report = front
        .answer("GET", "/api/report?rel=.omp%2Floops%2Faaa-x.report.md", "")
        .await;
    assert!(loop_report.starts_with(r##"{"ok":true,"data":{"kind":null,"rel":".omp/loops/aaa-x.report.md","markdown":"# After-Action Report"##), "{loop_report}");

    // A body with a byte order mark is read as `req.json()` reads it.
    let brief = "\u{feff}{\"kind\":\"brief\",\"rel\":\"k1-executive.md\"}";
    assert_eq!(
        front.answer("POST", "/api/report/archive", brief).await,
        r#"{"ok":true,"data":{"archived":true}}"#
    );
    assert!(home.has("home/.omp/lucid-briefs/archived/k1-executive.md"));
    assert_eq!(
        front.answer("POST", "/api/report/delete", brief).await,
        r#"{"ok":true,"data":{"deleted":true}}"#
    );
    assert_eq!(
        front.answer("POST", "/api/report/delete", brief).await,
        r#"{"ok":false,"data":{"deleted":false},"error":"only archived reports can be permanently deleted"}"#
    );
    assert_eq!(
        front.stand.asked(),
        Vec::<String>::new(),
        "nothing reached the engine"
    );

    let aar = r#"{"kind":"aar","rel":".omp/loops/aaa-x.report.md"}"#;
    for (path, body) in [
        ("/api/report/archive", aar),
        ("/api/report/restore", "{\"rel\":1}"),
        ("/api/report/delete", "not json"),
    ] {
        let (code, _, answer) = front.send("POST", path, body).await;
        assert_eq!((code, answer.as_str()), (200, ENGINE_SAYS));
        let head = front.stand.head(&format!("POST {path}"));
        assert_eq!(header(&head, "x-lucid-internal"), Some(INTERNAL));
    }
    assert!(home.has("ws/.omp/loops/aaa-x.report.md"));
}

#[tokio::test]
async fn a_brief_is_changed_while_the_engine_is_down() {
    let home = Home::new();
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    let front = Front::start(&home).await;
    front
        .state
        .send_replace(EngineState::Down("it starts again".to_owned()));

    let brief = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
    for (path, answer) in [
        (
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":true}}"#,
        ),
        (
            "/api/report/restore",
            r#"{"ok":true,"data":{"restored":true}}"#,
        ),
        (
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":true}}"#,
        ),
        (
            "/api/report/delete",
            r#"{"ok":true,"data":{"deleted":true}}"#,
        ),
    ] {
        assert_eq!(front.answer("POST", path, brief).await, answer, "{path}");
    }
    assert!(!home.has("home/.omp/lucid-briefs/archived/k1-executive.md"));

    // A loop's report is the engine's to move, and the engine is down.
    let aar = r#"{"kind":"aar","rel":".omp/loops/aaa-x.report.md"}"#;
    let (code, _, body) = front.send("POST", "/api/report/archive", aar).await;
    assert_eq!(code, 503, "{body}");
    assert!(body.contains("engine_down"), "{body}");
}

#[tokio::test]
async fn a_move_with_a_large_body_or_one_of_unknown_length_is_answered_here() {
    let home = Home::new();
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    let front = Front::start(&home).await;
    let chunked = |body: &str| {
        format!(
            "POST /api/report/archive HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {UI}\r\nContent-Type: application/json\r\n\
             Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            front.addr,
            body.len()
        )
    };
    let large = format!(
        r#"{{"kind":"brief","rel":"k1-executive.md","pad":"{}"}}"#,
        "x".repeat(64 * 1024)
    );
    let declared = front.request("POST", "/api/report/archive", UI, &large);
    for request in [declared, chunked(&large)] {
        let (code, _, body) = Conn::open(front.addr).await.ask(request).await;
        let body = String::from_utf8_lossy(&body).into_owned();
        assert_eq!(code, 413, "{body}");
        assert!(body.contains("body_too_large"), "{body}");
    }
    assert!(home.has("home/.omp/lucid-briefs/k1-executive.md"));

    let brief = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
    let (code, _, body) = Conn::open(front.addr).await.ask(chunked(brief)).await;
    assert_eq!(
        (code, String::from_utf8_lossy(&body).as_ref()),
        (200, r#"{"ok":true,"data":{"archived":true}}"#)
    );
    let aar = r#"{"kind":"aar","rel":".omp/loops/aaa-x.report.md"}"#;
    let (_, _, body) = Conn::open(front.addr).await.ask(chunked(aar)).await;
    assert_eq!(body, ENGINE_SAYS.as_bytes());
    assert_eq!(
        front.stand.bodies("POST /api/report/archive"),
        [serde_json::from_str::<Value>(aar).expect("JSON")]
    );
}

#[tokio::test]
async fn while_the_table_says_typescript_everything_goes_to_the_engine() {
    let home = Home::new();
    home.put(
        "home/.omp/lucid-briefs/k1-executive.md",
        "# Engineering Update",
    );
    let front = Front::with(&home, "typescript", home.env(), Came::Up).await;
    for (method, target) in ROUTES {
        let body = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
        let body = if method == "GET" { "" } else { body };
        let (_, _, answer) = front.send(method, target, body).await;
        assert_eq!(answer, ENGINE_SAYS, "{method} {target}");
    }
    assert!(home.has("home/.omp/lucid-briefs/k1-executive.md"));
}

#[tokio::test]
async fn a_route_that_needs_the_workspace_waits_until_the_engine_has_come_up_once() {
    let home = Home::new();
    let front = Front::with(&home, "rust", home.env(), Came::NotYet).await;
    for (method, target) in ROUTES {
        if matches!(
            target,
            "/api/eval/report" | "/api/eval/rollup" | "/api/compliance/report"
        ) || (method == "POST" && target.starts_with("/api/report/"))
            && target != "/api/report/repos/add"
        {
            continue;
        }
        let (code, _, body) = front
            .send(method, target, if method == "GET" { "" } else { "{}" })
            .await;
        assert_eq!(code, 503, "{method} {target}: {body}");
        assert!(body.contains("engine_down"), "{body}");
    }
    let rollup = front.json("POST", "/api/eval/rollup", &json!({})).await;
    assert_eq!(rollup["ok"], true);
}

#[tokio::test]
async fn damaged_settings_fail_a_route_and_a_missing_default_workspace_is_made() {
    let home = Home::new();
    home.settings(&json!({}));
    let front = Front::start(&home).await;
    assert_eq!(
        front.answer("GET", "/api/reports", "").await,
        r#"{"ok":true,"data":[]}"#
    );
    assert!(home.has("home/.omp/lucid-workspaces/default"));

    let home = Home::new();
    let front = Front::start(&home).await;
    std::fs::write(home.root.join("data/gui.json"), "{ damaged").expect("damaged settings");
    let _ = std::fs::remove_file(home.root.join("data/gui.json.bak"));
    assert_eq!(
        front.answer("GET", "/api/reports", "").await,
        r#"{"ok":false,"error":"internal error"}"#
    );
    // A brief needs no workspace.
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    assert_eq!(
        front
            .answer("GET", "/api/report?kind=brief&rel=k1-executive.md", "")
            .await,
        r##"{"ok":true,"data":{"kind":"brief","rel":"k1-executive.md","markdown":"# E"}}"##
    );
}

#[tokio::test]
async fn a_brief_is_made_from_the_picked_repositories_and_described_by_its_exports() {
    let home = Home::new();
    let repo = home.repo("picked-repo");
    home.git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://127.0.0.1:1/nobody/there.git",
        ],
    );
    home.put(
        "ws/PROGRESS.md",
        "## P-WS.1 Workspace\n**Shipped:** only here.\n",
    );
    let front = Front::start(&home).await;

    // Before a brief, the exports describe the current workspace.
    let ckl = front.json("GET", "/api/brief/ckl", &Value::Null).await;
    assert_eq!(ckl["data"]["filename"], "ws-crosswalk.ckl", "{ckl}");

    let answer = front
        .json(
            "POST",
            "/api/brief?role=manager",
            &json!({ "role": "developer", "save": true, "sinceDays": "14", "repos": [{ "path": repo }, { "no": "path" }] }),
        )
        .await;
    let data = &answer["data"];
    assert_eq!(
        data["role"], "manager",
        "the address counts before the body"
    );
    assert_eq!(data["counts"]["commits"], 1, "{answer}");
    // The log's entry and the one commit, which the log does not name.
    assert_eq!(data["counts"]["shipped"], 2, "{answer}");
    let brief = data["brief"].as_str().expect("a brief");
    assert!(
        brief.contains("## Annex C - Cross-repo activity"),
        "{brief}"
    );
    assert!(brief.contains("the last 14 days"), "{brief}");
    assert!(
        data["scriptText"]
            .as_str()
            .expect("a script")
            .contains("Host")
    );
    let rel = data["savedRel"].as_str().expect("saved");
    assert!(rel.ends_with("-manager.md"), "{rel}");
    assert_eq!(home.text(&format!("home/.omp/lucid-briefs/{rel}")), brief);

    // The fetch reached out, and that is in the audit.
    let events = front.stand.bodies("POST /internal/security/event");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["type"], "report_fetch");
    assert_eq!(events[0]["tool"], "git");
    let reason = events[0]["reason"].as_str().expect("a reason");
    assert!(
        reason.starts_with("report: git fetch 127.0.0.1") && reason.ends_with("(failed)"),
        "{reason}"
    );

    for (path, field, name) in [
        ("/api/brief/ckl", "ckl", "picked-repo-crosswalk.ckl"),
        ("/api/brief/poam", "csv", "picked-repo-poam.csv"),
    ] {
        let export = front.json("GET", path, &Value::Null).await;
        assert_eq!(export["data"]["filename"], name, "{export}");
        assert!(
            export["data"][field]
                .as_str()
                .is_some_and(|t| !t.is_empty())
        );
        assert!(export["data"]["rows"].is_u64());
    }

    // A developer's brief also has the change annexes of the first repo.
    let brief = front.brief(&[&repo], "developer").await;
    assert!(brief.contains("Annex A"), "{brief}");

    for body in ["null", "{", ""] {
        assert_eq!(
            front.answer("POST", "/api/brief", body).await,
            r#"{"ok":false,"error":"internal error"}"#,
            "{body:?}"
        );
    }
}

#[tokio::test]
async fn one_branch_that_cannot_be_read_is_named_in_the_brief_and_the_others_are_listed() {
    let home = Home::new();
    let dir = home.repo("work");
    let first = home.git(&dir, &["rev-parse", "HEAD"]);
    home.git(&dir, &["checkout", "-q", "-b", "topic"]);
    home.commit(&dir, "t.txt", "add t.txt");
    home.git(&dir, &["checkout", "-q", "--orphan", "other"]);
    home.commit(&dir, "o.txt", "add o.txt");
    remove(&loose(&dir, &first));
    home.git(&dir, &["update-ref", "-d", "refs/heads/main"]);
    let front = Front::start(&home).await;
    let brief = front.brief(&[&dir], "executive").await;
    assert!(
        brief.contains("Could not read the log of topic: "),
        "{brief}"
    );
    assert!(
        brief.contains("_Could not read the log of topic: "),
        "{brief}"
    );
    assert!(brief.contains("add o.txt"), "{brief}");
}

#[tokio::test]
async fn the_brief_and_its_script_name_a_repository_whose_settings_are_not_read() {
    let home = Home::new();
    let dir = home.repo("work");
    home.git(&dir, &["config", "core.pager", "cat"]);
    let front = Front::start(&home).await;
    let answer = front
        .json(
            "POST",
            "/api/brief",
            &json!({ "role": "manager", "repos": [{ "path": dir, "fetch": false }] }),
        )
        .await;
    let brief = answer["data"]["brief"].as_str().expect("a brief");
    assert!(
        brief.contains("not read: its git settings name core.pager"),
        "{brief}"
    );
    assert!(!brief.contains("no commits or pull requests"), "{brief}");
    let script = answer["data"]["scriptText"].as_str().expect("a script");
    assert!(script.contains("LUCID could not read it"), "{script}");
    assert!(!script.contains("Quiet cycle"), "{script}");
}

#[tokio::test]
async fn the_brief_claims_no_line_totals_git_did_not_give() {
    let home = Home::new();
    let dir = home.repo("work");
    let tree = home.git(&dir, &["rev-parse", "HEAD^{tree}"]);
    remove(&loose(&dir, &tree));
    let front = Front::start(&home).await;
    let brief = front.brief(&[&dir], "developer").await;
    assert!(
        brief.contains("_Could not read the line totals: "),
        "{brief}"
    );
    assert!(brief.contains("Not read: "), "{brief}");
    let annex = brief
        .split("## Annex C")
        .nth(1)
        .expect("the activity annex");
    assert!(!annex.contains("+0 / -0"), "{brief}");
    assert!(annex.contains("add a.txt"), "{brief}");
}

#[tokio::test]
async fn a_clone_that_borrows_objects_of_another_repository_is_reported_as_not_read() {
    let home = Home::new();
    let source = home.repo("source");
    let borrowing = home.root.join("borrowing");
    home.git(
        &home.root,
        &[
            "clone",
            "-q",
            "--shared",
            source.to_str().expect("UTF-8"),
            borrowing.to_str().expect("UTF-8"),
        ],
    );
    let front = Front::start(&home).await;
    let brief = front.brief(&[&borrowing], "manager").await;
    assert!(brief.contains("not read: "), "{brief}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn twenty_evaluations_at_once_give_twenty_files() {
    let home = Home::new();
    let front = Front::start(&home).await;
    let mut asked = tokio::task::JoinSet::new();
    for i in 0..20 {
        let turn = json!({ "model": format!("model-{i}"), "runId": format!("r{i}") });
        let request = front.request("POST", "/api/eval/report", UI, &turn.to_string());
        let addr = front.addr;
        asked.spawn(async move { (i, Conn::open(addr).await.ask(request).await) });
    }
    let mut files = std::collections::BTreeSet::new();
    while let Some(done) = asked.join_next().await {
        let (i, (code, _, body)) = done.expect("asked");
        let report: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!((code, &report["ok"]), (200, &json!(true)), "{report}");
        let id = report["data"]["id"].as_str().expect("an id");
        let rel = report["data"]["rel"].as_str().expect("saved");
        assert_eq!(rel, format!("{id}-evals.md"));
        let kept = home.text(&format!("home/.omp/lucid-briefs/{rel}"));
        assert!(
            kept.contains(&format!("# Model Evaluation - model-{i}\n")),
            "{rel} is its own: {kept}"
        );
        assert!(files.insert(rel.to_owned()), "{rel} is named twice");
    }
    let shelf = std::fs::read_dir(home.root.join("home/.omp/lucid-briefs")).expect("there");
    // The twenty and `archived`.
    assert_eq!(shelf.count(), 21, "no temporary file is left");
}

#[tokio::test]
async fn an_evaluation_is_saved_and_goes_into_the_rollup() {
    let home = Home::new();
    let front = Front::start(&home).await;
    let turn = json!({ "model": "door-model", "runId": "r1", "totalTokens": 100, "tools": [{ "name": "edit", "path": "a.rs", "add": 3, "del": 1 }] });
    let report = front.json("POST", "/api/eval/report", &turn).await;
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["data"]["kind"], "brief");
    assert_eq!(report["data"]["title"], "Model Evaluation - door-model");
    let id = report["data"]["id"].as_str().expect("an id");
    let rel = report["data"]["rel"].as_str().expect("saved");
    assert_eq!(rel, format!("{id}-evals.md"));
    assert!(report.get("error").is_none());
    assert!(
        home.text(&format!("home/.omp/lucid-briefs/{rel}"))
            .contains("door-model")
    );
    let line = home.text("home/.omp/lucid-eval-metrics.jsonl");
    assert!(
        line.contains(r#""runId":"r1""#) && line.ends_with('\n'),
        "{line}"
    );

    let rollup = front.json("POST", "/api/eval/rollup", &json!({})).await;
    assert_eq!(
        rollup["data"]["title"], "Model Evaluation Rollup",
        "{rollup}"
    );
    let rel = rollup["data"]["rel"].as_str().expect("saved");
    assert!(
        home.text(&format!("home/.omp/lucid-briefs/{rel}"))
            .contains("door-model")
    );

    assert_eq!(
        front.answer("POST", "/api/eval/report", "null").await,
        r#"{"ok":false,"error":"internal error"}"#
    );
}

#[tokio::test]
async fn repositories_are_listed_and_added_through_the_engine() {
    let home = Home::new();
    let listed = home.repo("listed");
    let local = home.repo("local");
    let cloned = home.repo("cloned");
    home.settings(&json!({ "workspace": home.root.join("ws"), "recentWorkspaces": [listed, home.root.join("gone")] }));
    let front = Front::start(&home).await;

    let paths = |answer: &Value| -> Vec<String> {
        let repos = answer["data"]["repos"].as_array().expect("repos");
        repos
            .iter()
            .map(|r| r["path"].as_str().expect("a path").to_owned())
            .collect()
    };
    let text = |p: &Path| p.to_str().expect("UTF-8").to_owned();
    let answer = front.json("GET", "/api/report/repos", &Value::Null).await;
    assert_eq!(paths(&answer), [text(&home.root.join("ws")), text(&listed)]);
    assert_eq!(answer["data"]["repos"][1]["isGit"], true);
    assert!(
        answer["data"]["repos"][1]["lastActive"].as_u64() > Some(0),
        "{answer}"
    );
    // On Windows the `gh` of this machine may be asked.
    assert!(!cfg!(unix) || answer["data"]["ghAuth"] == false, "{answer}");
    assert!(home.has("data/report-copies/empty.git/config"));

    let add = front
        .json("POST", "/api/report/repos/add", &json!({ "path": local }))
        .await;
    assert_eq!(add["ok"], true, "{add}");
    assert!(add["data"].get("error").is_none());
    assert_eq!(paths(&add)[2], text(&local));
    assert_eq!(home.read_settings()["reportRepos"], json!([local]));

    *front.stand.clone.lock().expect("lock poisoned") = json!({ "ok": true, "path": cloned });
    let url = json!({ "url": "https://example.test/cloned.git" });
    let add = front.json("POST", "/api/report/repos/add", &url).await;
    assert_eq!(add["ok"], true, "{add}");
    assert_eq!(front.stand.bodies("POST /internal/workspace/clone"), [url]);
    assert_eq!(home.read_settings()["reportRepos"], json!([cloned, local]));

    *front.stand.clone.lock().expect("lock poisoned") =
        json!({ "ok": false, "error": "repository not found" });
    for (input, error) in [
        (
            json!({ "url": "https://example.test/no.git" }),
            "repository not found",
        ),
        (
            json!({ "url": "-u" }),
            "A repository address or host cannot start with \"-\".",
        ),
        (
            json!({ "path": home.root.join("gone") }),
            "That path does not exist.",
        ),
        (
            json!({ "path": home.root.join("bin") }),
            "That folder is not a git repository.",
        ),
        (json!({}), "Enter a local repo path or a clone URL."),
    ] {
        let refused = front.json("POST", "/api/report/repos/add", &input).await;
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["data"]["error"], error, "{input}");
        assert_eq!(paths(&refused).len(), 4);
    }
    assert_eq!(home.read_settings()["reportRepos"], json!([cloned, local]));
}

#[tokio::test]
async fn a_setting_the_engine_does_not_confirm_is_not_said_to_be_saved() {
    let home = Home::new();
    let local = home.repo("local");
    let front = Front::start(&home).await;
    front.stand.refuses.store(true, Ordering::Relaxed);
    let add = front
        .json("POST", "/api/report/repos/add", &json!({ "path": local }))
        .await;
    assert!(
        !front
            .stand
            .bodies("POST /internal/settings/change")
            .is_empty(),
        "{add}"
    );
    assert_eq!(add["ok"], false, "{add}");
    assert!(
        add["data"]["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{add}"
    );
    assert!(home.read_settings().get("reportRepos").is_none());
}

#[tokio::test]
async fn an_engine_that_breaks_off_is_not_said_to_be_down() {
    let home = Home::new();
    let front = Front::start(&home).await;
    front
        .stand
        .speak
        .lock()
        .expect("lock poisoned")
        .push_back(Value::Null);
    let (code, _, body) = front.send("POST", "/api/brief/audio", "{}").await;
    assert_eq!(code, 502, "{body}");
    assert!(body.contains("engine_no_answer"), "{body}");
}

#[tokio::test]
async fn the_last_brief_is_forgotten_when_the_group_goes() {
    let home = Home::new();
    let repo = home.repo("first-repo");
    let front = Front::start(&home).await;
    let (serving, served) = watch::channel(table("typescript"));
    let cleaning =
        Arc::clone(&front.reports).clean_when_owned(served, Guards::default(), CLEAN_BUSY);
    tokio::spawn(cleaning);
    serving.send_replace(table("rust"));
    front.brief(&[&repo], "executive").await;
    let filename = async || {
        let ckl = front.json("GET", "/api/brief/ckl", &Value::Null).await;
        ckl["data"]["filename"].clone()
    };
    assert_eq!(filename().await, "first-repo-crosswalk.ckl");
    serving.send_replace(table("typescript"));
    soon("the brief to be forgotten", async {
        while filename().await != "ws-crosswalk.ckl" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    serving.send_replace(table("rust"));
    assert_eq!(filename().await, "ws-crosswalk.ckl");
}

/// The turns of the last brief's podcast, as `/api/tts/speak` got them.
fn voices_asked(front: &Front) -> Vec<(String, String)> {
    front
        .stand
        .bodies("POST /api/tts/speak")
        .iter()
        .map(|b| {
            (
                b["provider"].as_str().expect("a provider").to_owned(),
                b["voiceId"].as_str().unwrap_or("-").to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_podcast_is_spoken_turn_by_turn_and_joined() {
    let home = Home::new();
    let front = Front::start(&home).await;
    let audio = front
        .json(
            "POST",
            "/api/brief/audio",
            &json!({ "provider": "local-tts" }),
        )
        .await;
    assert_eq!(audio["ok"], true, "{audio}");
    let data = &audio["data"];
    let turns = usize::try_from(data["turns"].as_u64().expect("turns")).expect("small");
    let asked = voices_asked(&front);
    assert_eq!(asked.len(), turns);
    assert!(turns > 1);
    assert!(
        asked.contains(&("local-tts".to_owned(), "af_heart".to_owned())),
        "{asked:?}"
    );
    assert!(
        asked.contains(&("local-tts".to_owned(), "am_onyx".to_owned())),
        "{asked:?}"
    );
    let joined = wav(&[1, 0].repeat(turns));
    assert_eq!(data["audioB64"], STANDARD.encode(&joined));
    assert_eq!(data["mime"], "audio/wav");
    assert_eq!(
        data["note"],
        format!(
            "synthesized {turns} turn(s) via http://localhost:8880/v1/audio/speech \u{2192} {} bytes WAV",
            joined.len()
        )
    );
    assert!(data.get("blocked").is_none() && audio.get("error").is_none());
    let head = front.stand.head("POST /api/tts/speak");
    assert_eq!(header(&head, "x-lucid-token"), Some(UI));
    assert_eq!(
        header(&head, "x-lucid-internal"),
        Some(INTERNAL),
        "a lent route once `voice` is Rust"
    );

    // MP3 parts go one after the other, with the stored voices.
    home.settings(
        &json!({ "workspace": home.root.join("ws"), "ttsVoiceFavorites": ["first", "second"] }),
    );
    front.stand.seen.lock().expect("lock poisoned").clear();
    front
        .stand
        .speak
        .lock()
        .expect("lock poisoned")
        .extend((0..turns).map(|_| spoken(b"ID3", "audio/mpeg")));
    let audio = front
        .json(
            "POST",
            "/api/brief/audio",
            &json!({ "provider": "elevenlabs", "voiceId": "second" }),
        )
        .await;
    assert_eq!(audio["data"]["mime"], "audio/mpeg", "{audio}");
    assert_eq!(
        audio["data"]["audioB64"],
        STANDARD.encode(b"ID3".repeat(turns))
    );
    let asked = voices_asked(&front);
    assert!(
        asked.contains(&("elevenlabs".to_owned(), "second".to_owned())),
        "{asked:?}"
    );
    assert!(
        asked.contains(&("elevenlabs".to_owned(), "first".to_owned())),
        "{asked:?}"
    );

    // Parts that cannot be joined.
    let other = build_wav(
        WavFormat {
            channels: 2,
            sample_rate: 8000,
            bits_per_sample: 16,
        },
        &[0; 4],
    );
    front
        .stand
        .speak
        .lock()
        .expect("lock poisoned")
        .push_back(spoken(&other, "audio/wav"));
    let audio = front.json("POST", "/api/brief/audio", &json!({})).await;
    assert_eq!(audio["ok"], false, "{audio}");
    assert_eq!(
        audio["error"],
        "TTS unavailable (concatWav: segment format mismatch); returning script only"
    );
    assert!(audio["data"]["audioB64"].is_null());
}

#[tokio::test]
async fn a_refusal_or_a_missing_voice_is_said_and_nothing_more_is_asked() {
    let home = Home::new();
    let front = Front::start(&home).await;
    let ask = async |provider: &str, answer: Value| {
        front.stand.seen.lock().expect("lock poisoned").clear();
        front
            .stand
            .speak
            .lock()
            .expect("lock poisoned")
            .push_back(answer);
        let heard = front
            .json("POST", "/api/brief/audio", &json!({ "provider": provider }))
            .await;
        assert_eq!(voices_asked(&front).len(), 1, "{heard}");
        heard
    };
    let locked = json!({ "ok": true, "data": { "audioB64": null, "mime": "audio/mpeg", "note": "Under lockdown.", "blocked": true } });
    assert_eq!(
        ask("elevenlabs", locked.clone()).await,
        json!({ "ok": false, "data": { "note": "Under lockdown.", "audioB64": null, "mime": "audio/wav", "turns": 0, "blocked": true }, "error": "Under lockdown." })
    );
    assert_eq!(
        ask("dots-tts", locked).await["data"]["blocked"],
        true,
        "before the voice is missed"
    );
    for (provider, theirs, ours) in [
        (
            "elevenlabs",
            "Add your ElevenLabs API key in Settings \u{2192} Voice.",
            "Add your ElevenLabs API key (Settings \u{2192} Voice) to use ElevenLabs TTS.",
        ),
        (
            "openai-tts",
            "Add your OpenAI API key in Providers \u{2192} OpenAI.",
            "Add your OpenAI API key (Providers \u{2192} OpenAI) to use ChatGPT TTS, or choose Local TTS (Kokoro) / ElevenLabs.",
        ),
        (
            "dots-tts",
            "No dots.tts service answered.",
            "Pick one of your DGX voices first (Settings \u{2192} Voice).",
        ),
    ] {
        assert_eq!(
            ask(provider, silent(theirs)).await,
            json!({ "ok": true, "data": { "note": ours, "audioB64": null, "mime": "audio/wav", "turns": 0 } })
        );
    }
    let failed = ask("local-tts", silent("No Kokoro server answered.")).await;
    assert_eq!(failed["ok"], false, "{failed}");
    assert_eq!(failed["error"], "No Kokoro server answered.");
    assert!(failed["data"]["turns"].as_u64() > Some(1));
}

#[tokio::test]
async fn a_route_that_writes_does_nothing_when_its_group_has_gone_before_the_body_ends() {
    let home = Home::new();
    let local = home.repo("local");
    let front = Front::start(&home).await;
    let repos = json!({ "repos": [{ "path": local, "fetch": false }], "save": true }).to_string();
    let add = json!({ "path": local }).to_string();
    let mut under_way = Vec::new();
    for (target, body) in [
        ("/api/brief", repos.as_str()),
        ("/api/eval/report", r#"{"model":"m"}"#),
        ("/api/report/repos/add", add.as_str()),
        ("/api/brief/audio", "{}"),
    ] {
        let request = front.request("POST", target, UI, body);
        let (first, last) = request.split_at(request.len() - 1);
        let mut client = Conn::open(front.addr).await;
        client.send(first).await;
        under_way.push((target, client, last.to_owned()));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    front.owners.send_replace(table("typescript"));
    for (target, mut client, last) in under_way {
        let (code, _, body) = client.ask(last).await;
        let body = String::from_utf8_lossy(&body);
        assert_eq!(code, 503, "{target}: {body}");
        assert!(
            body.contains("a group changes its owner"),
            "{target}: {body}"
        );
    }
    assert_eq!(front.stand.asked(), Vec::<String>::new());
    assert!(!home.has("home/.omp/lucid-eval-metrics.jsonl"));
    assert!(home.read_settings().get("reportRepos").is_none());
    let briefs = std::fs::read_dir(home.root.join("home/.omp/lucid-briefs")).expect("there");
    assert_eq!(briefs.count(), 1, "only the archive");
}

#[tokio::test]
async fn the_copies_are_cleaned_when_this_program_gets_the_group() {
    let home = Home::new();
    let name = copy_name(home.root.to_str().expect("UTF-8"), ObjectFormat::Sha1);
    let copy = format!("data/report-copies/{name}/config");
    home.put(
        &copy,
        "[remote \"origin\"]\n\turl = https://left@example.test/a.git\n",
    );
    let old = std::fs::File::options()
        .write(true)
        .open(home.root.join(&copy))
        .expect("there");
    old.set_modified(SystemTime::now() - Duration::from_secs(3600))
        .expect("aged");
    let before = format!("home/.omp/report-copies/{name}/config");
    home.put(&before, "[core]\n");
    let front = Front::start(&home).await;
    let (serving, served) = watch::channel(table("typescript"));
    let cleaning =
        Arc::clone(&front.reports).clean_when_owned(served, Guards::default(), CLEAN_BUSY);
    tokio::spawn(cleaning);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(home.has(&before), "not ours yet");
    serving.send_replace(table("rust"));
    soon("the clean-ups", async {
        while home.text(&copy).contains("example.test") || home.has(&before) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_young_copy_is_looked_at_again_only_while_the_group_is_this_program_s() {
    let busy = Duration::from_secs(2);
    let (stays, goes) = (Home::new(), Home::new());
    let mut looked = Vec::new();
    for home in [&stays, &goes] {
        let name = copy_name(home.root.to_str().expect("UTF-8"), ObjectFormat::Sha1);
        let copy = format!("data/report-copies/{name}/config");
        home.put(
            &copy,
            "[remote \"origin\"]\n\turl = https://left@example.test/a.git\n",
        );
        // The first look is over when the old copy is gone.
        let before = format!("home/.omp/report-copies/{name}/config");
        home.put(&before, "[core]\n");
        let (owners, served) = watch::channel(table("typescript"));
        let reports = Arc::new(Reports::new(home.config(home.env())));
        tokio::spawn(reports.clean_when_owned(served, Guards::default(), busy));
        owners.send_replace(table("rust"));
        soon("the first look", async {
            while home.has(&before) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(home.text(&copy).contains("example.test"), "it is young");
        looked.push((owners, copy));
    }
    looked[1].0.send_replace(table("typescript"));
    soon("the second look", async {
        while stays.text(&looked[0].1).contains("example.test") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // The other one's time has passed as well.
    tokio::time::sleep(busy / 2).await;
    assert!(goes.text(&looked[1].1).contains("example.test"));
}

/// A `git` in the test's `bin` that writes down its environment before it runs the real one. Returns the notes.
#[cfg(unix)]
fn watched_git(home: &Home) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let found = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("sh runs");
    let real = String::from_utf8(found.stdout).expect("UTF-8");
    let seen = home.root.join("seen");
    let git = home.root.join("bin/git");
    let script = format!(
        "#!/bin/sh\nenv >> '{}'\nexec '{}' \"$@\"\n",
        seen.display(),
        real.trim()
    );
    std::fs::write(&git, script).expect("written");
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    seen
}

/// A front door whose environment has the variable of a saved key and another one.
#[cfg(unix)]
async fn with_a_saved_key(home: &Home) -> Front {
    let mut env = home.env();
    env.insert("SAVED_KEY".to_owned(), "x1".to_owned());
    env.insert("UNRELATED".to_owned(), "x2".to_owned());
    Front::with(home, "rust", env, Came::Up).await
}

#[cfg(unix)]
#[tokio::test]
async fn git_does_not_get_the_variables_of_the_saved_keys() {
    let home = Home::new();
    let repo = home.repo("picked");
    let seen = watched_git(&home);
    let front = with_a_saved_key(&home).await;
    front.brief(&[&repo], "developer").await;
    let got = std::fs::read_to_string(seen).expect("git ran");
    assert!(got.contains("UNRELATED=x2"), "{got}");
    assert!(!got.contains("SAVED_KEY="), "{got}");
}

#[cfg(unix)]
#[tokio::test]
async fn git_does_not_run_while_the_saved_keys_are_not_named() {
    let home = Home::new();
    let repo = home.repo("picked");
    let seen = watched_git(&home);
    let front = with_a_saved_key(&home).await;
    front.stand.vault_shut.store(true, Ordering::Relaxed);
    let brief = front.brief(&[&repo], "developer").await;
    assert!(brief.contains("the saved keys cannot be read"), "{brief}");
    assert!(!seen.exists(), "git ran");
}
