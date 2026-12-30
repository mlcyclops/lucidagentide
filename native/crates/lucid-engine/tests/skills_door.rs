// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `skills` behind the front door: each route answered here, with a stand-in for the TypeScript engine that
//! names the skills omp would load, says whether a turn runs and takes the blocks, the command events and the
//! restarts. The gate is the Python scanner of this checkout.

mod common;

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Conn, Folder, SmallEngine, header, prove, repo, soon, status, who};
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::skills::{Config, Skills};
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
const INTERNAL: &str = "internal-token-of-this-start-0123";
/// A character without width, which the gate refuses.
const HIDDEN: &str = "\u{200b}";
/// Names the stand-ins' socket files, of which a test may start several.
static STARTED: AtomicUsize = AtomicUsize::new(0);

/// Every route of the group.
const ROUTES: [(&str, &str); 13] = [
    ("GET", "/api/skills"),
    ("POST", "/api/skills"),
    ("GET", "/api/skills/overrides"),
    ("POST", "/api/skills/import"),
    ("POST", "/api/skills/inspect"),
    ("POST", "/api/skills/rescan"),
    ("POST", "/api/skills/remove"),
    ("POST", "/api/skills/registry/install"),
    ("POST", "/api/skills/publish"),
    ("POST", "/api/skill-studio/draft"),
    ("GET", "/api/usercommand"),
    ("POST", "/api/usercommand"),
    ("POST", "/api/usercommand/delete"),
];

/// The folders of one test: a home, a workspace, an engine folder and the settings that name the workspace.
struct Place {
    folder: Folder,
    home: PathBuf,
    ws: PathBuf,
    settings: PathBuf,
}

impl Place {
    fn new() -> Self {
        let folder = Folder::new();
        let (home, ws, state) = (
            folder.0.join("home"),
            folder.0.join("ws"),
            folder.0.join("state"),
        );
        for dir in [&home, &ws, &state, &folder.0.join("engine")] {
            std::fs::create_dir_all(dir).expect("made");
        }
        let settings = state.join("lucid-gui.json");
        std::fs::write(&settings, json!({ "workspace": ws }).to_string()).expect("settings");
        Self {
            folder,
            home,
            ws,
            settings,
        }
    }

    fn env(&self) -> HashMap<String, String> {
        let text = |p: &Path| p.to_str().expect("UTF-8").to_owned();
        HashMap::from([
            (
                "PATH".to_owned(),
                std::env::var("PATH").expect("a search path"),
            ),
            (
                "LUCID_SCANNER_DIR".to_owned(),
                text(&repo().join("scanner-sidecar")),
            ),
            ("LUCID_GUI_SETTINGS_FILE".to_owned(), text(&self.settings)),
        ])
    }

    fn config(&self, env: HashMap<String, String>) -> Config {
        Config {
            home: self.home.clone(),
            folder: self.folder.0.join("engine"),
            settings: self.settings.clone(),
            env,
            policy: PolicySources {
                machine: self.folder.0.join("no-machine-policy.json"),
                variable: Some(self.folder.0.join("policy.json")).filter(|p| p.exists()),
                registry: GroupPolicy::Absent,
            },
            ui_token: TOKEN.to_owned(),
        }
    }

    fn skill_file(&self, name: &str) -> PathBuf {
        self.ws
            .join(".omp")
            .join("skills")
            .join(name)
            .join("SKILL.md")
    }

    /// Writes a project skill and gives the row omp's discovery has for it.
    fn skill(&self, name: &str, content: &str) -> Value {
        let file = self.skill_file(name);
        let base = file.parent().expect("a folder");
        std::fs::create_dir_all(base).expect("made");
        std::fs::write(&file, content).expect("written");
        json!({ "name": name, "description": "a skill", "source": "native:project", "filePath": file, "baseDir": base })
    }
}

/// What the stand-in was asked, and what it answers.
#[derive(Default)]
struct Stand {
    /// `METHOD path`, the head and the body of each request after the health question.
    seen: Mutex<Vec<(String, String, Value)>>,
    /// The answer to `GET /api/chat/status`; `None` ends the connection without one.
    chat: Mutex<Option<Value>>,
    /// What omp discovers.
    skills: Mutex<Vec<Value>>,
    /// The names of skills omp hides.
    hidden: Mutex<Vec<String>>,
    /// As many of the next connections are closed at the health question, before anything is sent on them.
    refused: AtomicUsize,
    /// omp cannot be asked for the names in use.
    blind: AtomicBool,
}

impl Stand {
    fn bodies(&self, request: &str) -> Vec<Value> {
        let seen = self.seen.lock().expect("lock poisoned");
        let of = seen.iter().filter(|(r, _, _)| r == request);
        of.map(|(_, _, body)| body.clone()).collect()
    }

    fn asked(&self) -> Vec<String> {
        let seen = self.seen.lock().expect("lock poisoned");
        seen.iter().map(|(r, _, _)| r.clone()).collect()
    }

    async fn serve(self: Arc<Self>, mut c: Conn, who: Identity) {
        // The tests that refuse make one call at a time.
        if self.refused.load(Ordering::SeqCst) > 0 {
            self.refused.fetch_sub(1, Ordering::SeqCst);
            let _ = c.head().await;
            return;
        }
        if !prove(&mut c, &who).await {
            return;
        }
        while let Some(head) = c.head().await {
            let body = c.body(&head).await;
            let request = head.split(" HTTP/").next().expect("a line").to_owned();
            let path = request.split(' ').nth(1).expect("a path").to_owned();
            let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let names = body["names"] == true;
            self.seen
                .lock()
                .expect("lock poisoned")
                .push((request, head, body));
            let answer = match &*path {
                "/api/chat/status" => match self.chat.lock().expect("lock poisoned").clone() {
                    Some(answer) => answer,
                    None => return,
                },
                "/internal/skills/discover" if names && self.blind.load(Ordering::SeqCst) => {
                    json!({ "ok": false, "error": "internal error" })
                }
                "/internal/skills/discover" => {
                    let skills = self.skills.lock().expect("lock poisoned").clone();
                    if names {
                        let listed = skills.iter().filter_map(|s| s["name"].as_str());
                        let mut all: Vec<String> = listed.map(str::to_owned).collect();
                        all.extend(self.hidden.lock().expect("lock poisoned").iter().cloned());
                        json!({ "ok": true, "data": { "names": all } })
                    } else {
                        json!({ "ok": true, "data": { "skills": skills } })
                    }
                }
                "/internal/security/block" => json!({ "ok": true, "data": { "id": "b1" } }),
                _ => json!({ "ok": true, "data": null }),
            }
            .to_string();
            c.send(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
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
    up: EngineState,
    stand: Arc<Stand>,
    _engine: SmallEngine,
}

impl Front {
    async fn start(place: &Place) -> Self {
        Self::with(place, place.env(), Came::Up, Limits::default()).await
    }

    /// A front door that owns the group, before the stand-in.
    async fn with(
        place: &Place,
        env: HashMap<String, String>,
        stand_in: Came,
        limits: Limits,
    ) -> Self {
        let stand = Arc::new(Stand {
            chat: Mutex::new(Some(json!({ "data": null }))),
            ..Stand::default()
        });
        let socket = format!("{}.sock", STARTED.fetch_add(1, Ordering::Relaxed));
        let file = place.folder.0.join(socket);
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
        let running = EngineState::Up(running);
        let down = EngineState::Down("it is starting".to_owned());
        let (state, watched) = watch::channel(match stand_in {
            Came::Up => running.clone(),
            Came::NotYet => down,
        });
        let owners = OwnerTable::embedded()
            .with_owners(r#"{ "skills": "rust" }"#)
            .expect("a group");
        let (_, owners) = watch::channel(owners);
        let calls = InternalCalls::new(watched.clone(), addr.port(), INTERNAL);
        let skills = Skills::new(place.config(env), calls);
        let door =
            FrontDoor::new(addr.port(), watched, owners, limits).with_skills(Arc::new(skills));
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            state,
            up: running,
            stand,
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

    async fn send(&self, method: &str, target: &str, body: &str) -> (u16, String, Vec<u8>) {
        let request = self.request(method, target, TOKEN, body);
        Conn::open(self.addr).await.ask(request).await
    }

    /// The `data` of an answer as `json()` of the engine writes it.
    async fn data(&self, method: &str, target: &str, body: &Value) -> Value {
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let (code, head, body) = self.send(method, target, &body).await;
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
}

#[tokio::test]
async fn every_route_needs_the_ui_token_in_its_header() {
    let place = Place::new();
    let front = Front::start(&place).await;
    for (method, target) in ROUTES {
        for token in ["", "no", &TOKEN[1..]] {
            for target in [target.to_owned(), format!("{target}?t={TOKEN}")] {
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
    // Two of the header are no token, though the first one is right.
    let twice = front
        .request("GET", "/api/skills", TOKEN, "")
        .replace("\r\n\r\n", "\r\nx-lucid-token: other\r\n\r\n");
    let (code, _, body) = Conn::open(front.addr).await.ask(twice).await;
    assert_eq!((code, &body[..]), (403, &b"forbidden"[..]));
    assert_eq!(front.stand.asked(), Vec::<String>::new());
    assert!(!place.ws.join(".omp").exists());
}

#[tokio::test]
async fn a_long_reason_is_cut_to_what_the_engine_takes() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let artifact =
        json!({ "artifact": { "name": "a".repeat(70_000), "version": "1", "content": "text" } });
    let refused = front
        .data("POST", "/api/skills/registry/install", &artifact)
        .await;
    assert_eq!(refused["installed"], false, "{}", refused["reason"]);
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(blocks.len(), 1);
    let reason = blocks[0]["reason"].as_str().expect("a reason");
    assert_eq!(reason.len(), 4000);
}

#[tokio::test]
async fn the_directory_lists_inspects_rescans_and_removes_what_omp_discovers() {
    let place = Place::new();
    let row = place.skill("alpha", "---\nname: alpha\n---\nDo the thing.\n");
    let front = Front::start(&place).await;
    front.stand.skills.lock().expect("lock poisoned").push(row);
    let alpha = json!({ "name": "alpha" });

    // Any method but `POST` lists.
    for method in ["GET", "PUT", "DELETE"] {
        let listed = front.data(method, "/api/skills", &json!({})).await;
        assert_eq!(listed[0]["name"], "alpha", "{method}");
        assert_eq!(listed[0]["root"], "project");
        assert_eq!(listed[0]["trust"], "untrusted");
        assert_eq!(listed[0]["invocation"], "/skill:alpha");
    }
    for asked in front.stand.bodies("POST /internal/skills/discover") {
        assert_eq!(asked, json!({ "workspace": place.ws }));
    }
    let request = front
        .request("HEAD", "/api/skills", TOKEN, "")
        .replace("\r\n\r\n", "\r\nConnection: close\r\n\r\n");
    let mut c = Conn::open(front.addr).await;
    c.send(request).await;
    let head = soon("a reply", c.head()).await.expect("a head");
    assert_eq!(status(&head), 200);
    assert_ne!(header(&head, "content-length"), Some("0"));
    assert_eq!(soon("the end", c.rest_of_it()).await, b"");

    let seen = front.data("POST", "/api/skills/inspect", &alpha).await;
    assert_eq!(seen["ok"], true, "{seen}");
    assert!(
        seen["body"]
            .as_str()
            .expect("the file")
            .contains("Do the thing."),
        "{seen}"
    );

    let scanned = front.data("POST", "/api/skills/rescan", &alpha).await;
    assert_eq!(scanned["trust"], "trusted", "{scanned}");
    let listed = front.data("GET", "/api/skills", &json!({})).await;
    assert_eq!(listed[0]["trust"], "trusted", "{listed}");
    let ledger = std::fs::read_to_string(place.home.join(".omp/lucid-skill-scans.jsonl"));
    assert!(ledger.expect("a ledger").contains("alpha"));

    std::fs::write(place.skill_file("alpha"), format!("hidden{HIDDEN}")).expect("written");
    let flagged = front.data("POST", "/api/skills/rescan", &alpha).await;
    assert_eq!(flagged["trust"], "quarantined", "{flagged}");
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(blocks[0]["tool"], "skill_rescan", "{blocks:?}");
    assert_eq!(blocks[0]["severity"], "high");
    assert_eq!(blocks[0]["findings"], "1");

    let removed = front.data("POST", "/api/skills/remove", &alpha).await;
    assert_eq!(removed["removed"], true, "{removed}");
    assert!(!place.skill_file("alpha").exists());
}

#[tokio::test]
async fn a_switch_changes_only_while_no_turn_runs_and_restarts_the_agent() {
    let place = Place::new();
    let env = {
        let mut env = place.env();
        env.insert("LUCID_COMPANION".to_owned(), "1".to_owned());
        env
    };
    let front = Front::with(&place, env, Came::Up, Limits::default()).await;
    let off = json!({ "overrides": { "builtin:lucid-sketch": false } });
    let file = place.settings.with_file_name("lucid-skill-enabled.json");

    // Without an answer the request gets that of an engine that is away.
    *front.stand.chat.lock().expect("lock poisoned") = None;
    let (code, _, body) = front.send("POST", "/api/skills", &off.to_string()).await;
    assert_eq!((code, engine_down(&body)), (503, true));
    // The engine runs: it is not said to be away.
    let why = String::from_utf8_lossy(&body);
    assert!(why.contains("runs but gave no answer"), "{why}");
    assert!(!file.exists());

    // A turn that runs, and an answer that says neither.
    for chat in [
        Some(json!({ "data": { "running": true } })),
        Some(json!({ "ok": false })),
    ] {
        *front.stand.chat.lock().expect("lock poisoned") = chat.clone();
        let (code, head, body) = front.send("POST", "/api/skills", &off.to_string()).await;
        assert_eq!(code, 409, "{chat:?}");
        assert_eq!(
            header(&head, "content-type"),
            Some("application/json;charset=utf-8")
        );
        assert_eq!(header(&head, "cache-control"), None);
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(
            body,
            json!({ "ok": false, "error": "Stop the active turn before changing native skills." })
        );
        assert!(!file.exists(), "{chat:?}");
    }
    assert_eq!(
        front.stand.bodies("POST /internal/agent/restart"),
        Vec::<Value>::new()
    );

    *front.stand.chat.lock().expect("lock poisoned") =
        Some(json!({ "data": { "running": false } }));
    let done = front.data("POST", "/api/skills", &off).await;
    assert_eq!(done, json!({ "changed": true }));
    assert_eq!(
        std::fs::read_to_string(&file).expect("the switches"),
        "{\"builtin:lucid-sketch\":false}\n"
    );
    assert_eq!(front.stand.bodies("POST /internal/agent/restart").len(), 1);
    {
        let seen = front.stand.seen.lock().expect("lock poisoned");
        let question = seen.iter().rfind(|(r, _, _)| r == "GET /api/chat/status");
        let head = &question.expect("asked").1;
        assert_eq!(header(head, "x-lucid-token"), Some(TOKEN));
        assert_eq!(header(head, "host"), Some(&*front.addr.to_string()));
    }

    // Nothing to change: nobody is asked.
    let asked = front.stand.asked().len();
    let same = front.data("POST", "/api/skills", &off).await;
    assert_eq!(same, json!({ "changed": false }));
    assert_eq!(front.stand.asked().len(), asked);

    // The overrides route of a companion engine takes any method.
    for method in ["GET", "POST"] {
        let off = front
            .data(method, "/api/skills/overrides", &json!({}))
            .await;
        assert_eq!(off, json!({ "builtin:lucid-sketch": false }));
    }
}

#[tokio::test]
async fn only_a_companion_engine_has_the_overrides_route() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let (code, head, body) = front.send("GET", "/api/skills/overrides", "").await;
    assert_eq!((code, &body[..]), (404, &b"not found"[..]));
    assert_eq!(
        header(&head, "content-type"),
        Some("text/plain;charset=utf-8")
    );
}

#[tokio::test]
async fn an_import_writes_what_the_gate_passes_and_holds_the_rest() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let files = json!({ "files": [
        { "name": "clean.md", "content": "# A clean skill\n" },
        { "name": "bad.md", "content": format!("hidden{HIDDEN}text") },
        { "name": "empty.md", "content": "  \n" },
    ] });
    let done = front.data("POST", "/api/skills/import", &files).await;
    let results = done["results"].as_array().expect("results");
    assert_eq!(results[0]["ok"], true, "{done}");
    assert_eq!(results[1]["blocked"], true, "{done}");
    assert_eq!(results[1]["trustLabel"], "quarantined");
    assert_eq!(results[2]["reason"], "empty file");
    assert_eq!(
        std::fs::read_to_string(place.skill_file("clean")).expect("written"),
        "# A clean skill\n"
    );
    assert!(!place.ws.join(".omp/skills/bad").exists());
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(
        blocks,
        [json!({
            "tool": "skill_import",
            "severity": "high",
            "findings": "1",
            "reason": "skill \"bad\" import blocked: quarantined: 1 finding(s), max severity exceeds high",
        })]
    );
}

#[tokio::test]
async fn a_draft_is_a_new_skill_of_the_current_workspace() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let none = front
        .data("POST", "/api/skill-studio/draft", &json!({}))
        .await;
    assert_eq!(
        none,
        json!({ "ok": false, "name": "", "reason": "invalid candidate" })
    );
    let draft =
        json!({ "candidate": { "name": "standup", "description": "d", "body": "Summarize." } });
    let made = front.data("POST", "/api/skill-studio/draft", &draft).await;
    assert_eq!(made["ok"], true, "{made}");
    let file = std::fs::read_to_string(place.skill_file("standup")).expect("written");
    assert!(file.contains("Summarize."), "{file}");

    // A hidden skill holds its name, and no answer about the names frees none.
    front
        .stand
        .hidden
        .lock()
        .expect("lock poisoned")
        .push("retro".into());
    let taken = json!({ "candidate": { "name": "retro", "description": "d", "body": "b" } });
    let refused = front.data("POST", "/api/skill-studio/draft", &taken).await;
    assert_eq!(refused["ok"], false, "{refused}");
    let new = json!({ "candidate": { "name": "plan", "description": "d", "body": "b" } });
    // omp cannot say which names there are, which the engine answers with a refusal.
    front.stand.blind.store(true, Ordering::SeqCst);
    let refused = front.data("POST", "/api/skill-studio/draft", &new).await;
    let reason = refused["reason"].as_str().expect("why");
    assert!(
        reason.starts_with("cannot tell whether the name is free: "),
        "{reason}"
    );
    // The engine cannot be asked at all.
    front.stand.refused.store(1, Ordering::SeqCst);
    let (code, _, body) = front
        .send("POST", "/api/skill-studio/draft", &new.to_string())
        .await;
    assert_eq!((code, engine_down(&body)), (503, true));
    assert!(!place.skill_file("retro").exists() && !place.skill_file("plan").exists());
}

#[tokio::test]
async fn a_registry_install_needs_a_signed_artifact() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let none = front
        .data("POST", "/api/skills/registry/install", &json!({}))
        .await;
    assert_eq!(
        none,
        json!({ "ok": false, "name": "", "installed": false, "stage": "validate", "reason": "missing artifact" })
    );
    let unsigned =
        json!({ "artifact": { "name": "a", "version": "1", "content": "text", "digest": "00" } });
    let refused = front
        .data("POST", "/api/skills/registry/install", &unsigned)
        .await;
    assert_eq!(refused["installed"], false, "{refused}");
    assert!(!place.ws.join(".omp/skills/a").exists());
}

/// Signs `input.text` with the Ed25519 test key of `desktop/fixtures/skill_manifest_v1.json` and gives the signature
/// and that key as a list of trusted keys.
const SIGN: &str = r#"
const { createPrivateKey, sign } = require("node:crypto");
const { text } = await Bun.stdin.json();
const [key] = (await Bun.file("desktop/fixtures/skill_manifest_v1.json").json()).examples;
const secret = createPrivateKey({ key: Buffer.from(key.privateKeyPkcs8, "base64"), type: "pkcs8", format: "der" });
console.log(JSON.stringify({ signature: sign(null, Buffer.from(text), secret).toString("base64"),
  keys: JSON.stringify([{ id: key.keyId, spki: key.publicKeySpki }]) }));
"#;

#[tokio::test]
async fn a_signed_artifact_is_installed_under_a_trusted_key_only() {
    let place = Place::new();
    let content = "---\nname: notes\n---\nWrite the notes.\n";
    let made = common::bun(SIGN, &json!({ "text": content }));
    let keys = made["keys"].as_str().expect("keys").to_owned();
    let artifact = json!({ "artifact": {
        "name": "notes", "version": "1.0.0", "content": content, "signature": made["signature"],
    } });
    let install = |front: Front| {
        let artifact = artifact.clone();
        async move {
            front
                .data("POST", "/api/skills/registry/install", &artifact)
                .await
        }
    };

    let refused = install(Front::start(&place).await).await;
    assert_eq!(refused["stage"], "signature", "{refused}");
    assert!(!place.skill_file("notes").exists());

    // The variable that holds the keys, and the file another one names, from the engine's folder.
    std::fs::write(place.folder.0.join("engine/keys.json"), &keys).expect("written");
    for (name, value) in [
        ("LUCID_SKILL_REGISTRY_KEYS", &*keys),
        ("LUCID_SKILL_REGISTRY_KEYS_PATH", "keys.json"),
    ] {
        let mut env = place.env();
        env.insert(name.to_owned(), value.to_owned());
        let front = Front::with(&place, env, Came::Up, Limits::default()).await;
        let done = install(front).await;
        assert_eq!(done["installed"], true, "{name}: {done}");
        assert_eq!(
            std::fs::read_to_string(place.skill_file("notes")).expect("installed"),
            content
        );
        std::fs::remove_dir_all(place.ws.join(".omp")).expect("removed");
    }
}

#[tokio::test]
async fn publishing_follows_the_organizations_policy() {
    let place = Place::new();
    let row = place.skill("alpha", "Do the thing.\n");
    let alpha = json!({ "name": "alpha" });
    let publish = |front: Front| {
        let (row, alpha) = (row.clone(), alpha.clone());
        async move {
            front.stand.skills.lock().expect("lock poisoned").push(row);
            front.data("POST", "/api/skills/publish", &alpha).await
        }
    };

    let done = publish(Front::start(&place).await).await;
    assert_eq!(done["ok"], true, "{done}");
    assert!(
        place
            .home
            .join(".omp/skill-registry/alpha/1.0.0/SKILL.md")
            .is_file()
    );

    let policy = place.folder.0.join("policy.json");
    let store = place.folder.0.join("store");
    let elsewhere = json!({ "skillRegistry": { "localRoot": store } });
    std::fs::write(&policy, elsewhere.to_string()).expect("written");
    let done = publish(Front::start(&place).await).await;
    assert_eq!(done["ok"], true, "{done}");
    assert!(store.join("alpha/1.0.0/SKILL.md").is_file());

    for refused in [
        r#"{ "skillRegistry": { "enabled": false } }"#,
        "not a policy",
    ] {
        std::fs::write(&policy, refused).expect("written");
        let done = publish(Front::start(&place).await).await;
        assert_eq!(done, json!({ "ok": false, "receipts": [] }), "{refused}");
    }
}

#[tokio::test]
async fn a_command_is_saved_listed_and_deleted_and_its_fate_is_told() {
    let place = Place::new();
    let front = Front::start(&place).await;
    let command =
        json!({ "command": { "name": "standup", "description": "d", "body": "Summarize." } });
    let made = front.data("POST", "/api/usercommand", &command).await;
    assert_eq!(made["ok"], true, "{made}");
    assert!(place.ws.join(".omp/commands/standup.json").is_file());
    let listed = front.data("GET", "/api/usercommand", &json!({})).await;
    assert!(listed.to_string().contains("standup"), "{listed}");
    let gone = front
        .data(
            "POST",
            "/api/usercommand/delete",
            &json!({ "name": "standup" }),
        )
        .await;
    assert_eq!(gone, json!({ "deleted": true }));

    let hidden =
        json!({ "command": { "name": "bad", "description": "d", "body": format!("x{HIDDEN}y") } });
    let held = front.data("POST", "/api/usercommand", &hidden).await;
    assert_eq!(held["blocked"], true, "{held}");
    let invalid = front
        .data("POST", "/api/usercommand", &json!({ "command": 1 }))
        .await;
    assert_eq!(invalid["ok"], false, "{invalid}");
    assert_eq!(
        front.stand.bodies("POST /internal/command/event"),
        [
            json!({ "event": "command_created", "name": "standup", "mode": "send" }),
            json!({ "event": "command_rejected", "name": "bad", "reason": "quarantined: 1 finding(s), max severity exceeds high" }),
            json!({ "event": "command_rejected", "name": "", "reason": "invalid" }),
        ]
    );
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(blocks[0]["tool"], "slash_command_create", "{blocks:?}");
}

#[tokio::test]
async fn a_dead_scanner_refuses_and_nothing_is_written() {
    let place = Place::new();
    let mut env = place.env();
    let gone = place.folder.0.join("no-python");
    env.insert(
        "SCANNER_PYTHON".to_owned(),
        gone.to_str().expect("UTF-8").to_owned(),
    );
    let front = Front::with(&place, env, Came::Up, Limits::default()).await;
    let unavailable = |reason: &Value| {
        let reason = reason.as_str().expect("a reason");
        assert!(
            reason.starts_with("fail-closed: scan unavailable ("),
            "{reason}"
        );
    };

    let files = json!({ "files": [{ "name": "a.md", "content": "clean" }] });
    let done = front.data("POST", "/api/skills/import", &files).await;
    assert_eq!(done["results"][0]["blocked"], true, "{done}");
    unavailable(&done["results"][0]["reason"]);
    let command = json!({ "command": { "name": "standup", "description": "d", "body": "b" } });
    let held = front.data("POST", "/api/usercommand", &command).await;
    assert_eq!(held["blocked"], true, "{held}");
    let draft = json!({ "candidate": { "name": "standup", "description": "d", "body": "b" } });
    let refused = front.data("POST", "/api/skill-studio/draft", &draft).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!place.ws.join(".omp").exists(), "nothing on disk");
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    for block in blocks {
        assert_eq!(block["severity"], "high", "{block}");
        assert_eq!(block["findings"], "0", "{block}");
    }
}

#[tokio::test]
async fn a_body_the_engine_would_fail_on_is_answered_as_it_answers() {
    let place = Place::new();
    let limits = Limits {
        body: 64,
        ..Limits::default()
    };
    let front = Front::with(&place, place.env(), Came::Up, limits).await;
    for (target, body) in [
        ("/api/skills", "{"),
        ("/api/skills", r#"{"overrides":1}"#),
        ("/api/skills/import", "null"),
        ("/api/usercommand/delete", ""),
    ] {
        let (code, head, answer) = front.send("POST", target, body).await;
        assert_eq!(code, 200, "{target} {body}");
        assert_eq!(header(&head, "cache-control"), Some("no-store"));
        assert_eq!(&answer[..], br#"{"ok":false,"error":"internal error"}"#);
    }
    let long = format!(r#"{{"name":"{}"}}"#, "x".repeat(64));
    assert_eq!(
        front.send("POST", "/api/skills/inspect", &long).await.0,
        413
    );
}

#[tokio::test]
async fn before_the_engine_has_come_up_the_workspace_routes_answer_as_it_starts() {
    let place = Place::new();
    let front = Front::with(&place, place.env(), Came::NotYet, Limits::default()).await;
    for (method, target) in ROUTES {
        if matches!(
            (method, target),
            ("POST", "/api/skills") | (_, "/api/skills/overrides")
        ) {
            continue;
        }
        let (code, _, body) = front.send(method, target, "{}").await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(
            (code, &body["code"]),
            (503, &json!("engine_down")),
            "{method} {target}"
        );
        assert!(
            body["error"].as_str().expect("why").contains("starting"),
            "{body}"
        );
    }
    assert!(!place.ws.join(".omp").exists());
    // A switch needs no workspace, and whether a turn runs cannot be asked.
    let off = json!({ "overrides": { "builtin:lucid-sketch": false } });
    let (code, _, body) = front.send("POST", "/api/skills", &off.to_string()).await;
    assert_eq!((code, engine_down(&body)), (503, true));
    assert!(
        !place
            .settings
            .with_file_name("lucid-skill-enabled.json")
            .exists()
    );
}

/// Whether the answer is that of a request to an engine that is away.
fn engine_down(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body).is_ok_and(|b| b["code"] == "engine_down")
}

#[tokio::test]
async fn once_the_engine_has_come_up_a_refusal_stands_without_it() {
    let place = Place::new();
    let row = place.skill("alpha", "text");
    let front = Front::with(&place, place.env(), Came::NotYet, Limits::default()).await;
    front.stand.skills.lock().expect("lock poisoned").push(row);
    front.state.send_replace(front.up.clone());
    // No request comes while it is up.
    tokio::time::sleep(Duration::from_millis(100)).await;
    front
        .state
        .send_replace(EngineState::Down("it is starting".to_owned()));

    // What needs the engine's discovery or its turn state says that the engine is away: not that there is no skill,
    // and nothing is changed.
    let alpha = r#"{"name":"alpha"}"#;
    let draft = r#"{"candidate":{"name":"n","description":"d","body":"b"}}"#;
    for (method, target, body) in [
        ("GET", "/api/skills", ""),
        (
            "POST",
            "/api/skills",
            r#"{"overrides":{"builtin:lucid-sketch":false}}"#,
        ),
        ("POST", "/api/skills/inspect", alpha),
        ("POST", "/api/skills/rescan", alpha),
        ("POST", "/api/skills/remove", alpha),
        ("POST", "/api/skills/publish", alpha),
        ("POST", "/api/skill-studio/draft", draft),
    ] {
        let (code, _, answer) = front.send(method, target, body).await;
        assert_eq!(
            (code, engine_down(&answer)),
            (503, true),
            "{method} {target}"
        );
        let why = String::from_utf8_lossy(&answer);
        assert!(why.contains("is not running"), "{method} {target}: {why}");
    }
    assert!(place.skill_file("alpha").exists());
    assert!(!place.skill_file("n").exists());
    assert!(!place.home.join(".omp/lucid-skill-scans.jsonl").exists());
    let files = json!({ "files": [{ "name": "bad.md", "content": format!("x{HIDDEN}") }] });
    let done = front.data("POST", "/api/skills/import", &files).await;
    assert_eq!(done["results"][0]["blocked"], true, "{done}");
    assert!(!place.ws.join(".omp/skills/bad").exists());
    assert_eq!(front.stand.asked(), Vec::<String>::new());

    // The block was kept: it arrives once the engine is up again, and once only.
    front.state.send_replace(front.up.clone());
    soon("the block", async {
        while front
            .stand
            .bodies("POST /internal/security/block")
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let blocks = front.stand.bodies("POST /internal/security/block");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert_eq!(blocks[0]["tool"], "skill_import");
}

#[tokio::test]
async fn the_group_is_passed_on_while_typescript_owns_it() {
    let place = Place::new();
    let engine = SmallEngine::start(|mut c| async move {
        while let Some(head) = c.head().await {
            let _ = c.body(&head).await;
            c.send("HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nengine")
                .await;
        }
    })
    .await;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("binds");
    let addr = listener.local_addr().expect("bound");
    let (_state, watched) = watch::channel(common::up(engine.addr));
    let (_, owners) = watch::channel(OwnerTable::embedded());
    let calls = InternalCalls::new(watched.clone(), addr.port(), INTERNAL);
    let skills = Skills::new(place.config(place.env()), calls);
    let door = FrontDoor::new(addr.port(), watched, owners, Limits::default())
        .with_skills(Arc::new(skills));
    tokio::spawn(door.serve(listener));
    let request = format!("GET /api/skills HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    let (code, _, body) = Conn::open(addr).await.ask(request).await;
    assert_eq!((code, &body[..]), (200, &b"engine"[..]));
}
