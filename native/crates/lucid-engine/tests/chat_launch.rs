// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A start of the main agent, from the settings on disk to the process, and turns in it: the scripted omp of
//! `lucid-models` runs in the sandbox of this machine and writes down what it got.

#![cfg(unix)]

mod common;
#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test file uses its own part of this module"
)]
#[path = "../../lucid-models/tests/support/omp.rs"]
mod omp;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_base::repo_root::RepoResolution;
use lucid_engine::chat::host::Host;
use lucid_engine::chat::launch::{Config, Launcher};
use lucid_engine::chat::routes::ChatGroup;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::settings::{self, SettingsGroup};
use lucid_engine::workspace::Workspace;
use lucid_models::acp::Handlers;
use lucid_models::omp_start::Ready;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_session::agent_turn::{Decision, Judge, Meaning, Question, Request, Verdict};
use lucid_session::turn_life::{Ask, Chat, Clocks, Files, Next, Sent, to_json};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::FipsCrypto;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use common::{Conn, Folder, HANG, SmallEngine, limit_run, prove, soon, who};

const KEY: &str = "sk-stored-0123456789";
const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
const LINK: &str = "http://127.0.0.1:1/api/kb/retrieve?t=agents";

/// A home folder with the scripted omp in it, and a small engine that prepares a start.
struct Bench {
    folder: Folder,
    launcher: Option<Launcher>,
    /// What the small engine was told of turns that ended.
    ended: Arc<Mutex<Vec<Value>>>,
    /// Whether the engine refuses to prepare.
    refuses: Arc<AtomicBool>,
    _engine: SmallEngine,
    _state: watch::Sender<EngineState>,
}

async fn helper(
    mut c: Conn,
    who: Identity,
    skills: PathBuf,
    refuses: Arc<AtomicBool>,
    ended: Arc<Mutex<Vec<Value>>>,
) {
    if !prove(&mut c, &who).await {
        return;
    }
    while let Some(head) = c.head().await {
        let body: Value = serde_json::from_slice(&c.body(&head).await).expect("JSON");
        let path = head.split(' ').nth(1).expect("a path");
        let data = match path {
            "/internal/agent/prepare" => json!({
                "skills": skills,
                "env": { "LUCID_KB_RETRIEVE_URL": LINK },
                "mcpServers": [{ "name": "one" }],
            }),
            "/internal/chat/preamble" => {
                json!({ "preamble": format!("<for {}/>\n\n", body["session"]) })
            }
            "/internal/chat/ask" => {
                let text = &body["asked"]["text"];
                json!({ "text": text, "shown": text, "note": text })
            }
            // The model the settings of the test ask for last; without one omp's own stands.
            "/internal/chat/startup-model" => json!({ "model": body["remembered"] }),
            "/internal/chat/usage-limit" => {
                json!({ "limited": body["error"].as_str().expect("a text").contains("429") })
            }
            "/internal/chat/ended" => {
                ended.lock().expect("not poisoned").push(body);
                Value::Null
            }
            other => panic!("not a call of a chat: {other}"),
        };
        let (status, answer) = if refuses.load(Ordering::SeqCst) {
            ("500 No", json!({ "ok": false, "error": "internal error" }))
        } else {
            ("200 OK", json!({ "ok": true, "data": data }))
        };
        let answer = answer.to_string();
        c.send(format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        ))
        .await;
    }
}

impl Bench {
    fn new(settings: &Value, policy: Option<&Value>) -> Self {
        Self::with(settings, policy, json!({ "prompts": {} }))
    }

    /// With an omp that follows `steps`.
    fn with(settings: &Value, policy: Option<&Value>, mut steps: Value) -> Self {
        limit_run();
        steps["chat"] = json!(true);
        let folder = Folder::new();
        // With its links resolved: the sandbox shows folders by their real names.
        let root = folder.0.canonicalize().expect("there");
        omp::stand_in(&root, &steps);
        fs::create_dir_all(root.join(".omp/agent")).expect("made");
        fs::create_dir_all(root.join("data")).expect("made");
        let file = root.join("data/lucid-gui.json");
        let mut settings = settings.clone();
        settings["workspace"] = json!(root.join("ws"));
        fs::write(&file, settings.to_string()).expect("written");
        if let Some(policy) = policy {
            fs::write(root.join("policy.json"), policy.to_string()).expect("written");
        }
        let text = |name: &str| omp::text(&root.join(name));
        let env = HashMap::from([
            ("PATH".to_owned(), std::env::var("PATH").expect("a path")),
            ("HOME".to_owned(), omp::text(&root)),
            ("LUCID_DATA_ROOT".to_owned(), text("data")),
            ("LUCID_OMP_ONLY".to_owned(), omp::text(&omp::script(&root))),
            ("LUCID_BUN_BIN".to_owned(), omp::bun()),
            ("LUCID_MAIN_TOKEN".to_owned(), "page-token".to_owned()),
            ("HTTPS_PROXY".to_owned(), "http://user.invalid:1".to_owned()),
            ("OPENAI_API_KEY".to_owned(), "sk-of-the-user".to_owned()),
            ("EDITOR".to_owned(), "ed".to_owned()),
        ]);
        let sources = PolicySources {
            machine: root.join("no-policy.json"),
            variable: policy.map(|_| root.join("policy.json")),
            registry: GroupPolicy::Absent,
        };
        let vault = || {
            let place = root.join(".omp/lucid-engine-vault");
            EngineVault::with_store(&place, Arc::clone(FipsCrypto::system()), None)
        };
        let workspace = || Workspace::new(root.clone(), root.join("ws"), file.clone());

        let it = who();
        let refuses = Arc::new(AtomicBool::new(false));
        let ended = Arc::default();
        let socket = root.join("e.sock");
        let (as_who, no, skills) = (
            it.clone(),
            Arc::clone(&refuses),
            root.join("settings/lucid-shopping.json"),
        );
        let told = Arc::clone(&ended);
        let engine = SmallEngine::on_file(&socket, move |c| {
            helper(
                c,
                as_who.clone(),
                skills.clone(),
                Arc::clone(&no),
                Arc::clone(&told),
            )
        });
        let (up, mut lifeline) = Engine::started(&socket, std::process::id(), it);
        tokio::spawn(async move {
            while let Some(yes) = lifeline.asked().await {
                let _ = yes.send(());
            }
        });
        let (state, watched) = watch::channel(EngineState::Up(up));
        let calls = InternalCalls::new(watched, 1, "internal");

        let group = settings::Config {
            home: root.clone(),
            settings: file.clone(),
            before: None,
            vault: vault(),
            env: env.clone(),
            workspace: workspace(),
            policy: sources.clone(),
            ui_token: "ui".to_owned(),
            settings_token: "s".to_owned(),
            vault_token: String::new(),
        };
        let settings = Arc::new(SettingsGroup::new(group, calls.clone()));
        let config = Config {
            home: root.clone(),
            repo: RepoResolution {
                root: omp::text(&omp::repo()),
                proven: true,
                rejected: Vec::new(),
            },
            env,
            workspace: workspace(),
            policy: sources,
            public_port: 4242,
        };
        let launcher = Launcher::new(config, vault(), settings, calls, Handle::current());
        Self {
            folder,
            launcher: Some(launcher),
            ended,
            refuses,
            _engine: engine,
            _state: state,
        }
    }

    fn root(&self) -> PathBuf {
        self.folder.0.canonicalize().expect("there")
    }

    /// Starts omp, and gives its variables and its arguments. Or why it did not start.
    async fn start(&mut self) -> Result<(HashMap<String, String>, Vec<String>), String> {
        let (launcher, root) = (self.launcher.take().expect("back"), self.root());
        let run = tokio::task::spawn_blocking(move || {
            for file in ["variables", "trace"] {
                let _ = fs::remove_file(root.join(file));
            }
            let started = launcher.launch().map(|ready| Self::run(ready, &root));
            (launcher, started)
        });
        let (launcher, started) = run.await.expect("no panic");
        self.launcher = Some(launcher);
        started
    }

    fn run(ready: Ready, root: &Path) -> (HashMap<String, String>, Vec<String>) {
        let seen = [root.join("variables"), root.join("trace")];
        let log = root.join("omp.log");
        let omp = ready.connect(Handlers::default(), Some(log.clone()));
        omp.client().start();
        let end = Instant::now() + HANG;
        let whole = |file: &PathBuf| {
            let text = fs::read_to_string(file).ok()?;
            serde_json::from_str::<Value>(text.lines().next()?).ok()
        };
        let (variables, trace) = loop {
            if let (Some(v), Some(t)) = (whole(&seen[0]), whole(&seen[1])) {
                break (v, t);
            }
            assert!(
                Instant::now() < end,
                "omp did not start: {}",
                fs::read_to_string(&log).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(omp.stop(), "it ended");
        let args = trace["start"]["args"].clone();
        (
            serde_json::from_value(variables).expect("texts"),
            serde_json::from_value(args).expect("texts"),
        )
    }

    /// A chat in this app.
    fn chat(&mut self) -> Arc<Chat> {
        let host = Host::new(self.launcher.take().expect("one chat"));
        let files = Files::of_engine(&self.root(), 7);
        let clocks = Clocks::default();
        Arc::new(Chat::new(Box::new(host), Arc::new(AskAll), clocks, files))
    }

    /// What omp was sent: the method and its parameters.
    fn sent(&self) -> Vec<(String, Value)> {
        let trace = fs::read_to_string(self.root().join("trace")).unwrap_or_default();
        let lines = trace
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).expect("a line"));
        lines
            .filter_map(|l| Some((l["method"].as_str()?.to_owned(), l["params"].clone())))
            .collect()
    }

    /// The turns the small engine was told of, once there are `count`.
    async fn told(&self, count: usize) -> Vec<Value> {
        soon("the end of the turn", async {
            loop {
                let ended = self.ended.lock().expect("not poisoned").clone();
                if ended.len() >= count {
                    return ended;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }

    fn overlay(&self, name: &str) -> String {
        let file = self.root().join("data/engine-chat/settings").join(name);
        fs::read_to_string(file).expect("written for the start")
    }
}

/// Asks about everything.
struct AskAll;

impl Judge for AskAll {
    fn judge(&self, _: Request<'_>) -> Verdict {
        Verdict::Ask
    }
    fn remember(&self, _: &Question, _: Meaning) -> Result<(), String> {
        Ok(())
    }
    fn record(&self, _: &Decision) {}
}

/// Says `text`, and gives the events of the turn as the window gets them.
async fn say(chat: &Arc<Chat>, text: &str) -> Vec<Value> {
    let (chat, ask) = (Arc::clone(chat), Ask::new(text));
    let run = tokio::task::spawn_blocking(move || {
        let Sent::Started(window) = chat.send(ask) else {
            panic!("no turn began");
        };
        let mut events = Vec::new();
        loop {
            match window.next(HANG) {
                Next::Event(seen) => events.push(to_json(&seen)),
                Next::Over => return events,
                other => panic!("not an end: {other:?}"),
            }
        }
    });
    run.await.expect("no panic")
}

/// A front door that owns the chat, and its address.
async fn front(bench: &mut Bench) -> std::net::SocketAddr {
    let host = Host::new(bench.launcher.take().expect("one chat"));
    let files = Files::of_engine(&bench.root(), 7);
    let token = TOKEN.to_owned();
    let chat = ChatGroup::new(host, Arc::new(AskAll), Clocks::default(), files, token);
    let owners = OwnerTable::embedded().with_owners(r#"{ "chat": "rust" }"#);
    let (_, owners) = watch::channel(owners.expect("a table"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let addr = listener.local_addr().expect("bound");
    let (_, engine) = watch::channel(EngineState::Down("not needed".to_owned()));
    let door = FrontDoor::new(addr.port(), engine, owners, Limits::default());
    tokio::spawn(door.with_chat(Arc::new(chat)).serve(listener));
    addr
}

fn post(addr: std::net::SocketAddr, path: &str, token: &str, body: &Value) -> String {
    let body = body.to_string();
    let n = body.len();
    format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nX-Lucid-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {n}\r\n\r\n{body}"
    )
}

/// What a route of the chat answers to `body`, or to a GET without one.
async fn ask(addr: std::net::SocketAddr, path: &str, body: Value) -> Value {
    let mut client = Conn::open(addr).await;
    let request = if body.is_null() {
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nX-Lucid-Token: {TOKEN}\r\n\r\n")
    } else {
        post(addr, path, TOKEN, &body)
    };
    let (status, _, answer) = client.ask(request).await;
    assert_eq!(status, 200, "{path}");
    serde_json::from_slice(&answer).expect("JSON")
}

/// A message, and all its window gets of the turn.
async fn tell(addr: std::net::SocketAddr, text: &str) -> String {
    let mut window = Conn::open(addr).await;
    let body = json!({ "text": text });
    window.send(post(addr, "/api/chat", TOKEN, &body)).await;
    let said = soon("the end of the turn", window.until(b"\"done\"")).await;
    String::from_utf8(said.expect("a stream")).expect("UTF-8")
}

/// The JSON of a file, once `ready` says so of it.
async fn file(path: PathBuf, ready: impl Fn(&Value) -> bool) -> Value {
    soon("the file", async {
        loop {
            let text = fs::read_to_string(&path).unwrap_or_default();
            if let Some(read) = serde_json::from_str(&text).ok().filter(|v| ready(v)) {
                return read;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

/// An omp with two models and a plan mode, that does not take what `refuse` names.
fn with_modes(refuse: &Value) -> Value {
    json!({
        "models": { "offered": ["p/one", "p/two"], "refuse": refuse },
        "modes": { "offered": ["default", "plan"], "refuse": refuse },
        "commands": [{ "name": "init", "description": "d" }, { "name": "ask", "input": { "hint": "h" } }],
        "prompts": { "hello": [{ "chunk": "good day" }], "die": [{ "exit": 3 }] },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_starts_on_the_model_used_last_and_the_lists_are_kept_for_the_next_run() {
    let settings = json!({ "lastModel": "p/two", "modelsSeen": ["p/one"] });
    let mut bench = Bench::with(&settings, None, with_modes(&json!([])));
    let addr = front(&mut bench).await;
    let nothing = ask(addr, "/api/config", json!({})).await;
    assert_eq!(nothing, json!({ "ok": true, "data": [], "asOf": 0 }));
    assert!(bench.sent().is_empty(), "looking starts no omp");

    let given = ask(addr, "/api/config?fresh=1", json!({})).await;
    assert_eq!(given["data"][0]["currentValue"], "p/two", "the user's");
    assert_eq!(given.get("asOf"), None, "omp's own");
    assert!(tell(addr, "hello").await.contains("good day"));
    let order: Vec<_> = bench.sent().into_iter().map(|(m, _)| m).collect();
    let model = order.iter().position(|m| m == "session/set_config_option");
    let prompt = order.iter().position(|m| m == "session/prompt");
    assert!(model.is_some() && model < prompt, "{order:?}");

    let root = bench.root();
    let catalog = file(root.join("data/omp-catalog.json"), |c| {
        c["commands"].as_array().is_some_and(|c| c.len() == 2)
    });
    let catalog = catalog.await;
    assert_eq!(catalog["v"], 1, "{catalog}");
    assert_eq!(catalog["configOptions"][0]["currentValue"], "p/two");
    let kept = file(root.join("data/lucid-gui.json"), |s| {
        s["modelsSeen"] == json!(["p/one", "p/two"])
    });
    assert_eq!(kept.await["lastModel"], "p/two");
    let commands = ask(addr, "/api/commands", json!({})).await;
    let shown = json!([{ "name": "init", "description": "d" }, { "name": "ask", "hint": "h" }]);
    assert_eq!(commands["data"], shown);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_omp_does_not_take_is_said_and_nothing_shows_it() {
    let refuse = json!(["p/two", "plan"]);
    let mut bench = Bench::with(&json!({}), None, with_modes(&refuse));
    let addr = front(&mut bench).await;
    let change = json!({ "configId": "model", "value": "p/two" });
    let model = ask(addr, "/api/setConfig", change).await;
    assert_eq!(model["ok"], false, "{model}");
    let why = model["error"].as_str().expect("why");
    assert!(why.contains("Unknown ACP model"), "{why}");
    let shown = ask(addr, "/api/config", json!({})).await;
    assert_eq!(shown["data"][0]["currentValue"], "p/one", "{shown}");

    for (path, body) in [
        ("/api/uimode", json!({ "uiMode": "plan" })),
        ("/api/modes", json!({ "modeId": "plan" })),
    ] {
        let mode = ask(addr, path, body).await;
        assert_eq!(mode["ok"], false, "{mode}");
        assert_eq!(mode["data"]["ui"], "agent", "what holds: {mode}");
    }
    let back = ask(addr, "/api/uimode", json!({ "uiMode": "agent" })).await;
    assert_eq!(back["data"]["ui"], "agent", "{back}");
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_mode_and_the_model_hold_in_the_next_omp_or_no_message_goes_there() {
    for lost in [false, true] {
        let mut bench = Bench::with(&json!({}), None, with_modes(&json!([])));
        let addr = front(&mut bench).await;
        let change = json!({ "configId": "model", "value": "p/two" });
        ask(addr, "/api/setConfig", change).await;
        let plan = ask(addr, "/api/uimode", json!({ "uiMode": "plan" })).await;
        assert_eq!(plan["data"]["ui"], "plan", "{plan}");
        if lost {
            let steps = bench.root().join("steps.json");
            let mut script = with_modes(&json!(["plan"]));
            script["chat"] = json!(true);
            fs::write(steps, script.to_string()).expect("written");
        }
        let before = bench.sent().len();
        ask(addr, "/api/config/refresh", json!({})).await;
        let said = tell(addr, "hello").await;
        let sent = bench.sent().split_off(before);
        let has = |method: &str| sent.iter().any(|(m, _)| m == method);
        assert!(has("session/load"), "the same conversation: {sent:?}");
        if lost {
            assert!(said.contains("did not go back to Plan mode"), "{said}");
            assert!(!has("session/prompt"), "{sent:?}");
        } else {
            assert!(said.contains("good day"), "{said}");
            let state = ask(addr, "/api/modes", Value::Null).await;
            assert_eq!(state["data"]["ui"], "plan", "{state}");
            let config = ask(addr, "/api/config", Value::Null).await;
            assert_eq!(config["data"][0]["currentValue"], "p/two", "{config}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn full_auto_needs_the_risk_accepted_and_an_organization_that_allows_it() {
    let mut bench = Bench::with(&json!({}), None, with_modes(&json!([])));
    let addr = front(&mut bench).await;
    let auto = json!({ "uiMode": "auto" });
    let refused = ask(addr, "/api/uimode", auto.clone()).await;
    let why = "full auto needs an explicit risk acceptance first";
    assert_eq!(refused, json!({ "ok": false, "error": why }));
    let yes = json!({ "uiMode": "auto", "acceptRisk": true });
    let on = ask(addr, "/api/uimode", yes.clone()).await;
    assert_eq!(on["data"]["ui"], "auto", "{on}");
    let view = json!({ "allowed": true, "accepted": true, "guests": true });
    assert_eq!(on["data"]["fullAuto"], view);
    let kept = bench.root().join("data/lucid-gui.json");
    assert_eq!(file(kept.clone(), |_| true).await["mainFullAuto"], true);
    ask(addr, "/api/uimode", json!({ "uiMode": "ask" })).await;
    assert_eq!(file(kept, |_| true).await["mainFullAuto"], false);
    let again = ask(addr, "/api/uimode", auto).await;
    assert_eq!(again["data"]["ui"], "auto", "accepted once: {again}");

    let policy = json!({ "security": { "exec": { "disableDangerMode": true } } });
    let stored = json!({ "mainFullAuto": true, "fleetAutoRiskAcceptedAt": 1 });
    let mut bench = Bench::with(&stored, Some(&policy), with_modes(&json!([])));
    let addr = front(&mut bench).await;
    let refused = ask(addr, "/api/uimode", yes).await;
    assert_eq!(refused["error"], "your organization turned full auto off");
    let state = ask(addr, "/api/modes", Value::Null).await;
    assert_eq!(state["data"]["ui"], "agent", "not as stored: {state}");
    let mut bench = Bench::with(&stored, None, with_modes(&json!([])));
    let state = ask(front(&mut bench).await, "/api/modes", Value::Null).await;
    assert_eq!(state["data"]["ui"], "auto", "as stored: {state}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_a_running_turn_does_not_take_is_said_to_the_person() {
    let steps = json!({ "prompts": { "hello": [{ "chunk": "good day" }, { "hang": true }] } });
    let mut bench = Bench::with(&json!({}), None, steps);
    let addr = front(&mut bench).await;
    let mut first = Conn::open(addr).await;
    let hello = json!({ "text": "hello" });
    let refused = first.ask(post(addr, "/api/chat", "another", &hello)).await;
    assert_eq!(refused.0, 403, "only with the token, as below");

    // The refusal may have ended its connection.
    let mut first = Conn::open(addr).await;
    first.send(post(addr, "/api/chat", TOKEN, &hello)).await;
    let began = soon("the answer", first.until(b"good day")).await;
    assert!(began.is_some(), "{}", String::from_utf8_lossy(&first.rest));
    let mut second = Conn::open(addr).await;
    let long = json!({ "text": "x".repeat(5000) });
    second.send(post(addr, "/api/chat", TOKEN, &long)).await;
    let said = soon("the snapshot", second.until(b"turn-snapshot")).await;
    let said = String::from_utf8(said.expect("a stream")).expect("UTF-8");
    assert!(said.contains(r#""type":"note""#), "{said}");
    assert!(said.contains("note too long (5000 chars"), "{said}");

    let stop = json!({});
    let mut third = Conn::open(addr).await;
    let stopped = third.ask(post(addr, "/api/chat/cancel", TOKEN, &stop));
    assert_eq!(stopped.await.0, 200, "stopped");
    for window in [&mut first, &mut second] {
        let end = soon("the end", window.until(b"\"done\"")).await;
        assert!(end.is_some(), "both windows see the end");
    }
    let prompts = bench.sent().into_iter();
    let prompts = prompts.filter(|(m, _)| m == "session/prompt").count();
    assert_eq!(prompts, 1, "one turn");
}

/// The settings of a user with one model server of their own.
fn own_server(model: &str) -> Value {
    json!({
        "lastModel": "x/forbidden",
        "localProviders": [{
            "id": "p", "name": "P", "ompProvider": "mine", "baseUrl": "https://a.example/v1",
            "api": "openai-completions", "authKind": "none", "zone": "external", "enabled": true,
            "models": [{ "id": model }],
        }],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_runs_with_what_the_other_engine_keeps_and_is_told_to_it() {
    let steps = json!({ "prompts": {
        "hello": [{ "chunk": "good " }, { "chunk": "day" }],
        "more": [{ "error": "429 too many requests" }],
        "alone": [{ "chunk": "still here" }],
    } });
    let mut bench = Bench::with(&json!({}), None, steps);
    let chat = bench.chat();
    say(&chat, "hello").await;
    let sent = bench.sent();
    let of = |method: &str| -> Vec<Value> {
        let all = sent.iter().filter(|(m, _)| m == method);
        all.map(|(_, params)| params.clone()).collect()
    };
    let opened = &of("session/new")[0];
    assert_eq!(opened["mcpServers"], json!([{ "name": "one" }]), "servers");
    let ws = omp::text(&bench.root().join("ws"));
    assert_eq!(opened["cwd"], ws, "the workspace of the settings");
    let text = &of("session/prompt")[0]["prompt"][0]["text"];
    assert_eq!(text, "<for \"s1\"/>\n\nhello", "what stands before it");
    let told = &bench.told(1).await[0];
    assert_eq!(told["asked"], "hello", "without the preamble");
    assert_eq!(told["answer"], "good day", "whole");
    assert_eq!(told["session"], "s1", "its session");
    assert_eq!(told["ran"]["ok"], true, "{told}");
    assert!(told["ran"]["firstMs"].is_u64(), "{told}");

    let events = say(&chat, "more").await;
    let limited = events.iter().any(|e| e["usageLimit"] == true);
    assert!(limited, "{events:?}");
    assert_eq!(bench.told(2).await[1]["ran"]["ok"], false, "it failed");

    // Without that engine a turn has no persona, but it runs.
    bench.refuses.store(true, Ordering::SeqCst);
    let events = say(&chat, "alone").await;
    let answer = events.iter().any(|e| e["text"] == "still here");
    assert!(answer, "{events:?}");
    let sent = bench.sent();
    let last = &sent.last().expect("sent").1["prompt"][0]["text"];
    assert_eq!(last, "alone", "nothing before it");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_prompt_goes_to_a_model_the_policy_does_not_permit() {
    let policy = json!({ "models": { "allowed": ["only-this"] } });
    for refuse in [false, true] {
        let refused: &[&str] = if refuse { &["mine/only-this"] } else { &[] };
        let steps = json!({
            "models": { "offered": ["mine/other", "mine/only-this"], "refuse": refused },
            "prompts": { "hello": [{ "chunk": "good day" }] },
        });
        let mut bench = Bench::with(&own_server("only-this"), Some(&policy), steps);
        let events = say(&bench.chat(), "hello").await;
        let methods: Vec<_> = bench.sent().into_iter().map(|(m, _)| m).collect();
        let at = |method: &str| methods.iter().position(|m| m == method);
        let switched = at("session/set_config_option").expect("asked to switch");
        let told = &bench.told(1).await[0];
        if refuse {
            assert_eq!(at("session/prompt"), None, "{methods:?}");
            let blocked = format!("{events:?}").contains("[blocked: Could not switch");
            assert!(blocked, "{events:?}");
            assert_eq!(told["ran"], Value::Null, "omp got nothing");
        } else {
            assert!(at("session/prompt") > Some(switched), "{methods:?}");
            assert_eq!(told["model"], "mine/only-this", "the model it ran on");
        }
    }

    // An omp that does not say its models: nobody knows which one would answer.
    let steps = json!({ "prompts": { "hello": [{ "chunk": "good day" }] } });
    let mut bench = Bench::with(&own_server("only-this"), Some(&policy), steps);
    let events = say(&bench.chat(), "hello").await;
    assert!(format!("{events:?}").contains("[blocked: "), "{events:?}");
    let prompted = bench.sent().iter().any(|(m, _)| m == "session/prompt");
    assert!(!prompted, "omp got nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn omp_starts_with_what_is_stored_now() {
    let mut bench = Bench::new(
        &json!({
            "keys": { "OPENAI_API_KEY": KEY, "PATH": "/tmp/not-this" },
            "asksageDatasets": ["a", "b"],
            "lastModel": "google/gemini-3-pro",
            "email": "ann@example.org",
            "developerMode": true,
            "perCallModel": "eval",
        }),
        None,
    );
    let (env, args) = bench.start().await.expect("it starts");
    let var = |name: &str| env.get(name).map(String::as_str);
    assert_eq!(var("OPENAI_API_KEY"), Some(KEY), "the stored one wins");
    assert_ne!(var("PATH"), Some("/tmp/not-this"), "no key is a path");
    assert_eq!(var("ASKSAGE_DATASETS"), Some("a,b"), "of the settings");
    assert_eq!(var("EDITOR"), Some("ed"), "the user's own");
    assert_eq!(var("LUCID_MAIN_TOKEN"), None, "the page's token stays here");
    assert_eq!(var("LUCID_KB_RETRIEVE_URL"), Some(LINK), "as prepared");
    assert_eq!(var("LUCID_DEV_URL"), Some("http://127.0.0.1:4242"), "ours");
    assert_eq!(var("LUCID_INTERJECT_TARGET"), Some("master"), "the chat");
    assert_eq!(var("LUCID_ASKSAGE_DEBUG"), Some("1"), "developer mode");
    assert_eq!(var("LUCID_MODEL"), Some("google/gemini-3-pro"), "the last");
    assert_eq!(var("LUCID_IDENTITY"), Some("ann@example.org"), "who");
    let hidden = var("LUCID_VAULT_REDACT_NAMES").expect("said");
    let hidden: Vec<_> = hidden.split(',').collect();
    assert!(hidden.contains(&"OPENAI_API_KEY"), "{hidden:?}");
    assert!(!hidden.contains(&"ASKSAGE_DATASETS"), "no secret");
    let asks = args
        .windows(2)
        .any(|a| a == ["--approval-mode", "always-ask"]);
    assert!(asks, "{args:?}");
    assert!(bench.overlay("lucid-model-roles.yml").contains("gemini"));
    assert!(
        bench
            .overlay("lucid-per-call-model.yml")
            .ends_with("task:\n  perCallModel: eval\n")
    );
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_contained_omp_reaches_the_network_through_the_proxy_only() {
    let there = std::env::split_paths(&std::env::var_os("PATH").expect("a path"))
        .any(|dir| dir.join("bwrap").is_file());
    if !there {
        eprintln!("skipped: no bubblewrap here");
        return;
    }
    let mut bench = Bench::new(&json!({}), None);
    let (env, _) = bench.start().await.expect("it starts");
    for name in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY"] {
        let proxy = env.get(name).expect("steered");
        assert!(proxy.starts_with("http://127.0.0.1:"), "{name} {proxy}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_when_the_other_engine_does_not_prepare_it() {
    let mut bench = Bench::new(&json!({}), None);
    bench.refuses.store(true, Ordering::SeqCst);
    let why = bench.start().await.expect_err("refused");
    assert!(why.contains("could not be prepared"), "{why}");
    assert!(!bench.root().join("variables").exists(), "omp never ran");
    bench.refuses.store(false, Ordering::SeqCst);
    bench.start().await.expect("the next one starts");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_that_permits_no_known_model_starts_nothing() {
    let policy = json!({ "models": { "allowed": ["only-this"] } });
    let mut bench = Bench::new(&own_server("other"), Some(&policy));
    let why = bench.start().await.expect_err("refused");
    assert!(why.contains("permitted"), "{why}");
    assert!(!bench.root().join("variables").exists(), "omp never ran");

    let mut bench = Bench::new(&own_server("only-this"), Some(&policy));
    let (env, _) = bench.start().await.expect("it starts");
    assert_eq!(env["LUCID_MODEL"], "mine/only-this", "not the last one");
    assert!(env["LUCID_PERMITTED_MODELS"].contains("mine/only-this"));
}
