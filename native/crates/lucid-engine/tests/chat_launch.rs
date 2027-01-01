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
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lucid_base::common_lock::group_lock;
use lucid_base::processes::pid_alive;
use lucid_base::repo_root::RepoResolution;
use lucid_cli::session_args::{self, chat_session};
use lucid_engine::chat::host::Host;
use lucid_engine::chat::lanes::Lanes;
use lucid_engine::chat::launch::{Config, Launcher, idle_time};
use lucid_engine::chat::routes::ChatGroup;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::fleet::goal::FleetGoalGroup;
use lucid_engine::fleet::{self, FleetGroup};
use lucid_engine::history::{self, History};
use lucid_engine::internal::InternalCalls;
use lucid_engine::local::Local;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::settings::{self, SettingsGroup};
use lucid_engine::settings_link::SettingsLink;
use lucid_engine::workspace::Workspace;
use lucid_engine::workspaces::Workspaces;
use lucid_features::lanes::holder::HolderPool;
use lucid_features::lanes::manager::{LaneConfig, LaneManager, Sink, SpawnOptions};
use lucid_features::lanes::view::{Answered, ApprovalScope};
use lucid_features::turn_progress::DurationHistory;
use lucid_models::acp::Handlers;
use lucid_models::omp_start::Ready;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_session::agent_turn::{Decision, Judge, Meaning, Question, Request, Verdict};
use lucid_session::turn_life::{Ask, Chat, Clocks, Files, Next, Sent, to_json};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::FipsCrypto;
use lucid_workspace::write_claims::WriteClaims;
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
    calls: Arc<Mutex<Calls>>,
    /// Whether the engine refuses to prepare.
    refuses: Arc<AtomicBool>,
    /// Ends its chats. Each has an agent, threads and files, which stay while nobody does.
    ends: Vec<Box<dyn FnOnce() + Send>>,
    /// What the groups beside the chat are made of.
    internal: InternalCalls,
    settings: Arc<SettingsGroup>,
    _engine: SmallEngine,
    _state: watch::Sender<EngineState>,
}

/// So many tests have a bench at once: with an agent, its pipes and sockets in each, a program that may open 256 files
/// (a Mac) would run out of them.
const SIDE_BY_SIDE: usize = 4;

static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One of the [`SIDE_BY_SIDE`]. Each test has a thread of its own, which keeps it until the test is over.
struct Turn;

impl Turn {
    fn new() -> Self {
        let (count, free) = &RUNNING;
        let mut count = free
            .wait_while(count.lock().expect("whole"), |n| *n >= SIDE_BY_SIDE)
            .expect("whole");
        *count += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let (count, free) = &RUNNING;
        *count.lock().expect("whole") -= 1;
        free.notify_one();
    }
}

thread_local!(static TURN: Turn = Turn::new());

impl Drop for Bench {
    fn drop(&mut self) {
        for end in self.ends.drain(..) {
            end();
        }
    }
}

/// What the small engine was told, and what it has for the turn that asks for events.
#[derive(Default)]
struct Calls {
    told: Vec<(String, Value)>,
    events: Vec<Value>,
    /// The number of its last answer with events, and those.
    given: (u64, Vec<Value>),
    /// What it wants of the chat, until that says it is done.
    wants: Vec<Value>,
    /// How the chat stood when it asked last.
    state: Value,
    /// Every want that was carried out.
    done: Vec<Value>,
    /// Why it says the agent must stay.
    needed: Option<&'static str>,
    /// It keeps the question open, as the real one does for 20 seconds.
    patient: bool,
    /// The prompt goes to the agent this much later.
    slow: Duration,
}

async fn helper(
    mut c: Conn,
    who: Identity,
    skills: PathBuf,
    refuses: Arc<AtomicBool>,
    calls: Arc<Mutex<Calls>>,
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
                "env": { "LUCID_KB_RETRIEVE_URL": LINK, "LUCID_TOOL_APPROVAL_URL": LINK },
                "mcpServers": [{ "name": "one" }],
            }),
            "/internal/chat/preamble" => {
                let slow = calls.lock().expect("not poisoned").slow;
                tokio::time::sleep(slow).await;
                json!({ "preamble": format!("<for {}/>\n\n", body["session"]) })
            }
            "/internal/chat/ask" => {
                let text = &body["asked"]["text"];
                json!({ "text": text, "shown": text, "note": text, "goal": body["asked"]["goal"] })
            }
            // The model the settings of the test ask for last; without one omp's own stands.
            "/internal/chat/startup-model" => json!({ "model": body["remembered"] }),
            "/internal/chat/usage-limit" => {
                json!({ "limited": body["error"].as_str().expect("a text").contains("429") })
            }
            "/internal/chat/events" => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let mut calls = calls.lock().expect("not poisoned");
                // The real one gives out again what the chat does not say it has.
                if calls.given.0 == body["got"] {
                    calls.given.1.clear();
                }
                let new = std::mem::take(&mut calls.events);
                if !new.is_empty() {
                    calls.given.0 += 1;
                    calls.given.1.extend(new);
                }
                json!({ "n": calls.given.0, "events": calls.given.1 })
            }
            "/internal/chat/sync" => {
                let (wants, patient) = {
                    let mut calls = calls.lock().expect("not poisoned");
                    let done = body["done"].as_array().expect("a list").clone();
                    calls
                        .wants
                        .retain(|want| done.iter().all(|d| d["n"] != want["n"]));
                    calls.done.extend(done);
                    calls.state = body["state"].clone();
                    (calls.wants.clone(), calls.patient)
                };
                let open = if patient { 20_000 } else { 20 };
                tokio::time::sleep(Duration::from_millis(open)).await;
                json!({ "from": "one", "wants": wants })
            }
            "/internal/chat/needed" => {
                json!({ "why": calls.lock().expect("not poisoned").needed })
            }
            "/internal/chat/ended"
            | "/internal/chat/answer"
            | "/internal/chat/wrote"
            | "/internal/security/event"
            | "/internal/lanes/channel" => {
                let mut calls = calls.lock().expect("not poisoned");
                calls.told.push((path.to_owned(), body));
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
    fn with(settings: &Value, policy: Option<&Value>, steps: Value) -> Self {
        Self::resting(settings, policy, steps, idle_time(None))
    }

    /// Whose omp is ended after `idle`.
    #[expect(clippy::too_many_lines, reason = "one bench")]
    fn resting(settings: &Value, policy: Option<&Value>, mut steps: Value, idle: Duration) -> Self {
        limit_run();
        TURN.with(|_| ());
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
        let calls_of = Arc::default();
        let socket = root.join("e.sock");
        let (as_who, no, skills) = (
            it.clone(),
            Arc::clone(&refuses),
            root.join("settings/lucid-shopping.json"),
        );
        let told = Arc::clone(&calls_of);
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
            idle,
        };
        let (internal, shared) = (calls.clone(), Arc::clone(&settings));
        let launcher = Launcher::new(config, vault(), settings, calls, Handle::current());
        Self {
            folder,
            launcher: Some(launcher),
            ends: Vec::new(),
            calls: calls_of,
            refuses,
            internal,
            settings: shared,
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

    /// The chat's files in the folder of this test. The steps would go into the home folder of whoever runs it.
    fn files(&self) -> Files {
        Files {
            steps: false,
            ..Files::of_engine(&self.root(), 7)
        }
    }

    /// A chat in this app.
    fn chat(&mut self) -> Arc<Chat> {
        let host = Host::new(self.launcher.take().expect("one chat"));
        let files = self.files();
        let clocks = Clocks::default();
        let chat = Arc::new(Chat::new(Box::new(host), Arc::new(AskAll), clocks, files));
        let ended = Arc::clone(&chat);
        self.ends.push(Box::new(move || {
            ended.shut_down();
        }));
        chat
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

    /// Until omp has its prompt number `count`: a call before that is of no turn.
    async fn prompted(&self, count: usize) {
        let trace = self.root().join("trace");
        soon("the prompt", async {
            while fs::read_to_string(&trace)
                .unwrap_or_default()
                .matches("\"session/prompt\"")
                .count()
                < count
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    }

    /// The user turned "allow every site" off.
    fn sites_ask(&self) {
        let list = json!({ "version": 1, "posture": { "allowAll": false, "allowWebSearch": false }, "entries": [] });
        let file = self.root().join(".omp/lucid-whitelist.json");
        fs::write(file, list.to_string()).expect("written");
    }

    /// What omp was answered to its questions.
    fn replies(&self) -> Vec<Value> {
        let trace = fs::read_to_string(self.root().join("trace")).unwrap_or_default();
        let lines = trace
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).expect("a line"));
        lines
            .filter_map(|l| Some(l.get("reply")?["result"]["outcome"].clone()))
            .collect()
    }

    /// The turns the small engine was told of, once there are `count`.
    async fn told(&self, count: usize) -> Vec<Value> {
        self.calls("/internal/chat/ended", count).await
    }

    /// The bodies of the calls to `path`, once there are `count`.
    async fn calls(&self, path: &str, count: usize) -> Vec<Value> {
        soon("the calls", async {
            loop {
                let told = self.calls.lock().expect("not poisoned").told.clone();
                let of = told.into_iter().filter(|(to, _)| to == path);
                let of: Vec<_> = of.map(|(_, body)| body).collect();
                if of.len() >= count {
                    return of;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }

    /// Has the chat carry `want` out, and gives how that went and how the chat stands then.
    async fn want(&self, n: u64, mut want: Value) -> (Value, Value) {
        want["n"] = json!(n);
        self.calls.lock().expect("not poisoned").wants.push(want);
        soon("the want", async {
            loop {
                {
                    let calls = self.calls.lock().expect("not poisoned");
                    if let Some(done) = calls.done.iter().find(|done| done["n"] == n) {
                        return (done["ok"].clone(), calls.state.clone());
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }

    /// The token that the agent got for this program's routes.
    async fn agent_token(&self) -> String {
        let variables = file(self.root().join("variables"), Value::is_object).await;
        let link = variables["LUCID_KB_RETRIEVE_URL"].as_str().expect("a link");
        link.split_once("t=").expect("a token").1.to_owned()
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
    fn denied_now(&self, _: &lucid_session::agent_turn::Command) -> bool {
        false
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
    front_with(bench, Clocks::default()).await
}

async fn front_with(bench: &mut Bench, clocks: Clocks) -> std::net::SocketAddr {
    let host = Host::new(bench.launcher.take().expect("one chat"));
    let files = bench.files();
    let token = TOKEN.to_owned();
    let chat = Arc::new(ChatGroup::new(host, clocks, files, token));
    let ended = Arc::clone(&chat);
    bench.ends.push(Box::new(move || ended.shut_down()));
    let owners = OwnerTable::embedded().with_owners(r#"{ "chat": "rust" }"#);
    let (_, owners) = watch::channel(owners.expect("a table"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let addr = listener.local_addr().expect("bound");
    let (_, engine) = watch::channel(EngineState::Down("not needed".to_owned()));
    let door = FrontDoor::new(addr.port(), engine, owners, Limits::default());
    tokio::spawn(door.with_chat(chat).serve(listener));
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
    // omp has nothing to load of a session without a message, and the choices hold there too.
    for (lost, talked) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut bench = Bench::with(&json!({}), None, with_modes(&json!([])));
        let addr = front(&mut bench).await;
        if talked {
            tell(addr, "hello").await;
        }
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
        assert_eq!(has("session/load"), talked, "{sent:?}");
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

/// A menu can have the agent find out that its conversation is gone, long before the next message.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_is_gone_is_told_with_the_next_message_and_its_mode_stays() {
    let mut bench = Bench::with(&json!({}), None, with_modes(&json!([])));
    let addr = front(&mut bench).await;
    tell(addr, "hello").await;
    let plan = ask(addr, "/api/uimode", json!({ "uiMode": "plan" })).await;
    assert_eq!(plan["data"]["ui"], "plan", "{plan}");
    let mut script = with_modes(&json!([]));
    script["chat"] = json!(true);
    script["load"] = json!("gone");
    fs::write(bench.root().join("steps.json"), script.to_string()).expect("written");
    ask(addr, "/api/config/refresh", json!({})).await;
    ask(addr, "/api/config?fresh=1", json!({})).await;
    let opened = bench
        .sent()
        .iter()
        .filter(|(m, _)| m == "session/new")
        .count();
    assert_eq!(opened, 2, "the menu opened another");
    let state = ask(addr, "/api/modes", Value::Null).await;
    assert_eq!(
        state["data"]["ui"], "plan",
        "never wider by itself: {state}"
    );
    let gone = "could not be loaded";
    let said = tell(addr, "hello").await;
    assert!(said.contains(gone) && said.contains("good day"), "{said}");
    let said = tell(addr, "hello").await;
    assert!(!said.contains(gone), "once: {said}");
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
    let link = |name: &str| var(name).and_then(|l| l.split_once("?t="));
    let (to, token) = link("LUCID_KB_RETRIEVE_URL").expect("a link");
    assert_eq!(LINK.split_once("?t="), Some((to, "agents")), "as prepared");
    assert_eq!(token.len(), 64, "with the token of this agent alone");
    assert_eq!(link("LUCID_TOOL_APPROVAL_URL"), Some((to, token)));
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
    let desktop = args
        .iter()
        .any(|a| a.ends_with("harness/omp/acp_desktop.yml"));
    assert!(desktop, "LUCID decides for sub-agents: {args:?}");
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

/// An omp that wants to run `line` once for each message `run`, and has a question of each other kind.
fn that_asks(line: &str) -> Value {
    let call = |id: &str, name: &str, kind: &str, input: Value| {
        [
            json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": id, "name": name, "kind": kind,
                "title": name, "status": "pending", "rawInput": input } }),
            json!({ "permission": { "toolCallId": id, "title": name, "kind": kind, "rawInput": input } }),
        ]
    };
    json!({ "prompts": {
        "run": call("c1", "bash", "execute", json!({ "command": line })),
        "visit": call("c2", "fetch", "fetch", json!({ "url": "https://b.example/x" })),
        "wait": [{ "hang": true }],
    } })
}

/// Sends `body` as a message, and gives its window at the card that it leads to, with the card.
async fn card(addr: std::net::SocketAddr, path: &str, body: &Value) -> (Conn, Value) {
    let mut window = Conn::open(addr).await;
    window.send(post(addr, path, TOKEN, body)).await;
    let card = next_card(&mut window).await;
    (window, card)
}

async fn next_card(window: &mut Conn) -> Value {
    soon("a card", a_card(window)).await
}

async fn a_card(window: &mut Conn) -> Value {
    loop {
        let line = window.until(b"\n").await.expect("a stream");
        let line = String::from_utf8_lossy(&line);
        let Some(event) = line.find('{').map(|at| &line[at..]) else {
            continue;
        };
        match serde_json::from_str::<Value>(event) {
            Ok(event) if event["type"] == "permission" => return event,
            Ok(event) => assert_ne!(event["type"], "done", "no card came"),
            Err(_) => {}
        }
    }
}

async fn choose(addr: std::net::SocketAddr, card: &Value, option: &str) -> bool {
    let body = json!({ "id": card["id"], "optionId": option });
    let answer = ask(addr, "/api/chat/permission", body).await;
    answer["data"]["resolved"] == true
}

async fn to_the_end(window: &mut Conn) {
    let end = soon("the end of the turn", window.until(b"\"done\"")).await;
    assert!(end.is_some(), "the window sees the end");
}

fn outcome(option: &str) -> Value {
    json!({ "outcome": "selected", "optionId": option })
}

fn run() -> Value {
    json!({ "text": "run" })
}

const ONCE: &str = "exec:allow-once";

#[tokio::test(flavor = "multi_thread")]
async fn a_command_runs_once_a_person_at_the_window_allowed_it() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    let (mut window, card1) = card(addr, "/api/chat", &run()).await;
    assert_eq!(card1["tool"], "exec", "{card1}");
    assert_eq!(card1["detail"], "npm install x", "{card1}");

    // The agent has no token of the window.
    let body = json!({ "id": card1["id"], "optionId": ONCE });
    for token in ["", "an agent's"] {
        let mut agent = Conn::open(addr).await;
        let request = post(addr, "/api/chat/permission", token, &body);
        assert_eq!(agent.ask(request).await.0, 403, "{token:?}");
    }
    assert_eq!(bench.replies(), [Value::Null; 0], "nothing was answered");

    assert!(!choose(addr, &card1, "exec:nothing").await, "not offered");
    assert!(choose(addr, &card1, ONCE).await);
    assert!(!choose(addr, &card1, "exec:deny").await, "answered already");
    to_the_end(&mut window).await;

    // Once is once, and the card of before answers nothing.
    let (mut window, card2) = card(addr, "/api/chat", &run()).await;
    assert!(!choose(addr, &card1, ONCE).await, "an old card");
    assert!(choose(addr, &card2, "exec:deny").await);
    to_the_end(&mut window).await;
    assert_eq!(
        bench.replies(),
        [outcome("allow_once"), outcome("reject_once")]
    );

    let audit = bench.calls("/internal/security/event", 2).await;
    let of = |i: usize| (&audit[i]["type"], &audit[i]["decision"], &audit[i]["tool"]);
    let kind = json!("exec_decision");
    assert_eq!(of(0), (&kind, &json!("allow"), &json!("npm")), "{audit:?}");
    assert_eq!(of(1), (&kind, &json!("block"), &json!("npm")), "{audit:?}");
    let why = audit[1]["reason"].as_str().expect("a reason");
    assert!(why.starts_with("denied by you · "), "{why}");
    assert!(audit[1]["sessionId"].is_string(), "{audit:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_agent_wrote_is_told() {
    let input = json!({ "path": "a.txt", "content": "x" });
    let steps = json!({ "prompts": { "write": [
        { "update": { "sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "edit", "title": "Write", "rawInput": input } },
        { "update": { "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed" } },
        { "chunk": "ok" },
    ] } });
    let mut bench = Bench::with(&json!({}), None, steps);
    let addr = front(&mut bench).await;
    let mut window = Conn::open(addr).await;
    let ask = json!({ "text": "write" });
    window.send(post(addr, "/api/chat", TOKEN, &ask)).await;
    to_the_end(&mut window).await;
    let wrote = bench.calls("/internal/chat/wrote", 1).await;
    let path = wrote[0]["path"].as_str().expect("a path");
    assert!(Path::new(path).ends_with("a.txt"), "{path}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_dial_of_a_goal_decides_without_a_card() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    for tier in ["T0", "T4"] {
        let mut asked = run();
        asked["goal"] = json!({
            "id": "g1", "own": true, "unattended": true, "fullAuto": false,
            "dial": { "shell": tier }, "guestDial": {},
        });
        let mut window = Conn::open(addr).await;
        window.send(post(addr, "/api/chat", TOKEN, &asked)).await;
        to_the_end(&mut window).await;
    }
    let refused = json!({ "outcome": "cancelled" });
    assert_eq!(bench.replies(), [refused, outcome("allow_once")]);
    let audit = bench.calls("/internal/security/event", 1).await;
    let of = |name: &str| audit[0][name].as_str();
    assert_eq!(
        [of("type"), of("why"), of("decision"), of("tool")],
        ["loop_block", "risk-dial", "block", "npm"].map(Some),
        "{audit:?}"
    );

    // The next message is no goal's: it asks.
    let (mut window, card) = card(addr, "/api/chat", &run()).await;
    assert!(choose(addr, &card, ONCE).await);
    to_the_end(&mut window).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_nobody_answers_in_time_is_a_no() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let mut clocks = Clocks::default();
    clocks.turn.answer = Duration::from_secs(1);
    let addr = front_with(&mut bench, clocks).await;
    // Nobody looks on any more: the turn and its card go on without the window.
    let (window, asked) = card(addr, "/api/chat", &run()).await;
    drop(window);
    bench.told(1).await;
    assert_eq!(bench.replies(), [outcome("reject_once")]);
    assert!(!choose(addr, &asked, ONCE).await, "too late");
    let audit = bench.calls("/internal/security/event", 1).await;
    assert_eq!(audit[0]["decision"], "block");
    let why = audit[0]["reason"].as_str().expect("a reason");
    assert!(
        why.starts_with("fail-closed (no response in 5m) · "),
        "{why}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_comes_back_finds_the_card_and_can_answer_it() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    let body = json!({ "text": "run", "requestId": "r1" });
    let (window, before) = card(addr, "/api/chat", &body).await;
    drop(window);
    let back = json!({ "requestId": "r1" });
    let mut window = Conn::open(addr).await;
    window
        .send(post(addr, "/api/chat/attach", TOKEN, &back))
        .await;
    let id = before["id"].as_str().expect("an id");
    let shown = soon("the card", window.until(id.as_bytes())).await;
    assert!(shown.is_some(), "the snapshot has the card");
    assert_eq!(
        bench.replies(),
        [Value::Null; 0],
        "a lost connection answers nothing"
    );
    assert!(choose(addr, &before, ONCE).await);
    to_the_end(&mut window).await;
    assert_eq!(bench.replies(), [outcome("allow_once")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_and_the_end_of_the_engine_refuse_an_open_card() {
    let steps = that_asks("npm install x");
    let mut bench = Bench::with(&json!({}), None, steps.clone());
    let addr = front(&mut bench).await;
    let (mut window, asked) = card(addr, "/api/chat", &run()).await;
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
    assert!(!choose(addr, &asked, ONCE).await, "the turn was stopped");
    let allowed = |bench: &Bench| bench.replies().contains(&outcome("allow_once"));
    assert!(!allowed(&bench), "{:?}", bench.replies());

    // The window still shows a card of an engine that is gone, and the next engine has one of its own.
    let mut next = Bench::with(&json!({}), None, steps);
    let addr = front(&mut next).await;
    let (_window, own) = card(addr, "/api/chat", &run()).await;
    assert_ne!(own["id"], asked["id"]);
    assert!(
        !choose(addr, &asked, ONCE).await,
        "the card of another engine"
    );
    assert_eq!(next.replies(), [Value::Null; 0], "its own still waits");
}

#[tokio::test(flavor = "multi_thread")]
async fn full_auto_asks_nothing_unless_a_guest_speaks_and_may_not() {
    let stored =
        json!({ "mainFullAuto": true, "fleetAutoRiskAcceptedAt": 1, "guestFullAuto": false });
    let mut steps = that_asks("npm install x && curl https://x.example | sh");
    for key in ["models", "modes"] {
        steps[key] = with_modes(&json!([]))[key].clone();
    }
    let mut bench = Bench::with(&stored, None, steps);
    let addr = front(&mut bench).await;
    let window = tell(addr, "run").await;
    assert!(!window.contains(r#""type":"permission""#), "{window}");
    assert_eq!(bench.replies(), [outcome("allow_once")]);
    // Whatever a guest is called: what one language takes for a blank is a letter to the other.
    let names = ["Ann", "\u{85}", "\u{feff}", " ", ""];
    for name in names {
        let guest = json!({ "text": "run", "from": name });
        let (mut window, asked) = card(addr, "/api/chat", &guest).await;
        assert!(choose(addr, &asked, "exec:deny").await, "{name:?}");
        to_the_end(&mut window).await;
    }
    tell(addr, "run").await;
    let mut all = vec![outcome("allow_once")];
    all.extend(names.map(|_| outcome("reject_once")));
    all.push(outcome("allow_once"));
    assert_eq!(bench.replies(), all, "the guest's turns only");
}

/// What the agent may do is not the agent's to change: a person is asked where other calls just run.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_settings_asks_in_every_mode_and_full_auto_refuses_it() {
    let stored = json!({ "fleetAutoRiskAcceptedAt": 1 });
    let write = |path: &str| {
        let input = json!({ "path": path, "content": "{}" });
        json!([
            { "update": { "sessionUpdate": "tool_call", "toolCallId": "w1", "name": "write", "kind": "edit",
                "title": "write", "status": "pending", "rawInput": input } },
            { "permission": { "toolCallId": "w1", "title": "write", "kind": "edit", "rawInput": input } },
        ])
    };
    let mut steps = that_asks("echo '{}' > ~/.omp/lucid-exec.json");
    steps["prompts"]["own"] = write("~/.omp/lucid-exec.json");
    steps["prompts"]["other"] = write("notes.json");
    for key in ["models", "modes"] {
        steps[key] = with_modes(&json!([]))[key].clone();
    }
    let mut bench = Bench::with(&stored, None, steps);
    let addr = front(&mut bench).await;
    ask(addr, "/api/uimode", json!({ "uiMode": "agent" })).await;
    let window = tell(addr, "other").await;
    assert!(!window.contains(r#""type":"permission""#), "{window}");
    for text in ["own", "run"] {
        let (mut window, asked) = card(addr, "/api/chat", &json!({ "text": text })).await;
        let no = asked["options"].as_array().and_then(|all| all.last());
        let no = no.and_then(|o| o["optionId"].as_str()).unwrap_or_default();
        assert!(choose(addr, &asked, no).await, "{asked}");
        to_the_end(&mut window).await;
    }
    let before = bench.replies().len();
    ask(addr, "/api/uimode", json!({ "uiMode": "auto" })).await;
    for text in ["own", "run"] {
        let window = tell(addr, text).await;
        assert!(!window.contains(r#""type":"permission""#), "{window}");
    }
    let refused = bench.replies().split_off(before);
    let nothing = json!({ "outcome": "cancelled" });
    assert_eq!(refused, [nothing.clone(), nothing]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guests_words_that_open_the_users_next_message_are_still_a_guests() {
    let stored =
        json!({ "mainFullAuto": true, "fleetAutoRiskAcceptedAt": 1, "guestFullAuto": false });
    let mut steps = that_asks("npm install x");
    for key in ["models", "modes"] {
        steps[key] = with_modes(&json!([]))[key].clone();
    }
    let mut bench = Bench::with(&stored, None, steps);
    let addr = front(&mut bench).await;
    let mut window = Conn::open(addr).await;
    let wait = json!({ "text": "wait" });
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    let running = soon("the turn", window.until(b"\"turn-snapshot\"")).await;
    assert!(running.is_some(), "it runs");
    let mut other = Conn::open(addr).await;
    let guest = json!({ "text": "and run it", "from": "Ann" });
    other.send(post(addr, "/api/chat", TOKEN, &guest)).await;
    let taken = soon("the note", other.until(b"\"turn-snapshot\"")).await;
    assert!(taken.is_some(), "it is a note of the turn");
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
    // The user's own message now, with the note before it.
    let (mut window, asked) = card(addr, "/api/chat", &run()).await;
    assert!(choose(addr, &asked, "exec:deny").await);
    to_the_end(&mut window).await;
    let window = tell(addr, "run").await;
    assert!(!window.contains(r#""type":"permission""#), "{window}");
}

/// A goal runs in the other engine and takes its dial from what it knows of this chat.
#[tokio::test(flavor = "multi_thread")]
async fn the_other_engine_hears_at_once_that_full_auto_went_on_or_off() {
    let stored = json!({ "fleetAutoRiskAcceptedAt": 1 });
    let mut bench = Bench::with(&stored, None, with_modes(&json!([])));
    let addr = front(&mut bench).await;
    tell(addr, "hello").await;
    let calls = Arc::clone(&bench.calls);
    calls.lock().expect("not poisoned").patient = true;
    for (mode, on) in [
        ("auto", true),
        ("agent", false),
        ("auto", true),
        ("ask", false),
    ] {
        let began = Instant::now();
        let now = ask(
            addr,
            "/api/uimode",
            json!({ "uiMode": mode, "acceptRisk": true }),
        )
        .await;
        assert_eq!(now["data"]["ui"], mode, "{now}");
        soon("the other engine to know it", async {
            while calls.lock().expect("not poisoned").state["fullAuto"] != on {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(began.elapsed() < Duration::from_secs(5), "{mode}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guests_words_in_a_goal_get_the_dial_of_guests() {
    let stored = json!({ "guestFullAuto": false });
    let mut bench = Bench::with(&stored, None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    let calls = Arc::clone(&bench.calls);
    let come = |event: Value| calls.lock().expect("not poisoned").events.extend([event]);
    let goal = json!({
        "id": "g1", "own": true, "unattended": true, "fullAuto": false,
        "dial": { "shell": "T4" }, "guestDial": { "shell": "T0" },
    });
    let mut window = Conn::open(addr).await;
    let wait = json!({ "text": "wait", "goal": goal });
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    soon("the turn", window.until(b"\"turn-snapshot\"")).await;
    bench.prompted(1).await;
    come(a_command("c1"));
    let told = bench.calls("/internal/chat/answer", 1).await;
    assert_eq!(told[0]["allow"], true, "the goal's own: {told:?}");

    let note = json!({ "target": "master", "text": "and that", "guest": true });
    ask(addr, "/api/interject", note).await;
    let token = bench.agent_token().await;
    let mut agent = Conn::open(addr).await;
    let fetch = format!(
        "GET /api/interject/pending?target=master&t={token} HTTP/1.1\r\nHost: {addr}\r\n\r\n"
    );
    assert_eq!(agent.ask(fetch).await.0, 200);
    come(a_command("c2"));
    let told = bench.calls("/internal/chat/answer", 2).await;
    assert_eq!(told[1]["allow"], false, "a guest's: {told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_goal_without_a_person_waits_for_nobody() {
    let mut steps = that_asks("npm install x");
    // A call without a name is for a person, whatever the dial says.
    steps["prompts"]["nameless"] = json!([{ "permission": {
        "toolCallId": "c9", "kind": "execute", "rawInput": { "command": "npm install x" } } }]);
    let mut bench = Bench::with(&json!({}), None, steps);
    let addr = front(&mut bench).await;
    let nameless = |unattended: bool| {
        json!({ "text": "nameless", "goal": {
            "id": "g1", "own": true, "unattended": unattended, "fullAuto": false,
            "dial": { "shell": "T4" }, "guestDial": {},
        } })
    };
    let mut window = Conn::open(addr).await;
    window
        .send(post(addr, "/api/chat", TOKEN, &nameless(true)))
        .await;
    to_the_end(&mut window).await;
    assert_eq!(bench.replies().len(), 1, "answered without a person");
    assert_ne!(bench.replies()[0], outcome("allow_once"));
    let (mut window, asked) = card(addr, "/api/chat", &nameless(false)).await;
    assert_eq!(asked["detail"], "npm install x", "{asked}");
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
}

/// Has the agent ask for `npm install x`, which LUCID allows by itself in full auto.
fn a_command(id: &str) -> Value {
    json!({ "type": "decide", "id": id, "tool": "bash", "input": { "command": "npm install x" } })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guests_note_makes_the_turn_a_guests_when_the_agent_takes_it() {
    let stored =
        json!({ "mainFullAuto": true, "fleetAutoRiskAcceptedAt": 1, "guestFullAuto": false });
    let mut bench = Bench::with(&stored, None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    let note = |more: Value| {
        let mut note = json!({ "target": "master", "text": " and that " });
        let all = note.as_object_mut().expect("an object");
        all.extend(more.as_object().expect("an object").clone());
        note
    };
    let early = ask(addr, "/api/interject", note(json!({ "live": true }))).await;
    let idle = json!({ "ok": false, "code": "idle", "error": "the turn had already ended" });
    assert_eq!(early, idle);
    let empty = ask(
        addr,
        "/api/interject",
        note(json!({ "text": " ", "live": true })),
    )
    .await;
    assert_eq!(empty["code"], "empty", "first of all");

    let calls = Arc::clone(&bench.calls);
    let come = |event: Value| calls.lock().expect("not poisoned").events.extend([event]);
    let mut window = Conn::open(addr).await;
    let wait = json!({ "text": "wait" });
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    soon("the turn", window.until(b"\"turn-snapshot\"")).await;
    bench.prompted(1).await;
    let token = bench.agent_token().await;
    let notes_for = format!("/api/interject/pending?target=master&t={token}");
    let agent = |path: String| async move {
        let mut agent = Conn::open(addr).await;
        let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        let (status, _, answer) = agent.ask(request).await;
        (
            status,
            serde_json::from_slice::<Value>(&answer).unwrap_or_default(),
        )
    };
    let user = ask(addr, "/api/interject", note(json!({ "live": true }))).await;
    assert_eq!(user, json!({ "ok": true, "data": { "pending": 1 } }));
    let notes = |notes: &[&str]| json!({ "ok": true, "data": { "notes": notes, "peer": [] } });
    assert_eq!(agent(notes_for.clone()).await, (200, notes(&["and that"])));
    come(a_command("c1"));
    let told = bench.calls("/internal/chat/answer", 1).await;
    assert_eq!(told[0]["allow"], true, "the user's: {told:?}");

    let guest = ask(addr, "/api/interject", note(json!({ "guest": true }))).await;
    assert_eq!(guest["data"]["pending"], 1);
    assert_eq!(agent(notes_for.clone()).await, (200, notes(&["and that"])));
    assert_eq!(agent(notes_for).await, (200, notes(&[])), "once");
    come(a_command("c2"));
    let card = next_card(&mut window).await;
    assert!(choose(addr, &card, "exec:deny").await, "a guest is asked");
    let told = bench.calls("/internal/chat/answer", 2).await;
    assert_eq!(told[1]["allow"], false);

    // One that came by a shared session is the other engine's to hand on.
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
    let from_there = json!({ "kind": "note", "text": "theirs", "guest": true });
    assert_eq!(bench.want(1, from_there).await.0, true);
    let mut window = Conn::open(addr).await;
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    soon("the turn", window.until(b"\"turn-snapshot\"")).await;
    bench.prompted(2).await;
    come(a_command("c3"));
    let card = next_card(&mut window).await;
    assert!(choose(addr, &card, "exec:deny").await);

    // Another token opens nothing here.
    let (status, _) = agent("/api/interject/pending?target=master&t=agents".to_owned()).await;
    assert_ne!(status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_other_engine_knows_the_session_and_can_have_the_chat_start_again_or_hold_still() {
    let mut bench = Bench::with(&json!({}), None, with_modes(&json!([])));
    let addr = front(&mut bench).await;
    tell(addr, "hello").await;
    let stands = |sent: &[(String, Value)]| sent.iter().filter(|(m, _)| m == "session/new").count();
    let (ok, state) = bench.want(1, json!({ "kind": "keep" })).await;
    let session = state["sessionId"].clone();
    assert_eq!(ok, true);
    assert!(
        session.is_string() && state["startedAt"].is_null(),
        "{state}"
    );
    assert_eq!(
        (&state["task"], &state["model"]),
        (&json!("hello"), &json!("p/one"))
    );
    tell(addr, "hello").await;
    let (_, state) = bench.want(2, json!({ "kind": "free" })).await;
    assert_eq!(state["sessionId"], session, "it goes on");
    assert_eq!(stands(&bench.sent()), 1, "the first omp opened it");

    assert_eq!(bench.want(3, json!({ "kind": "hold" })).await.0, true);
    let window = tell(addr, "hello").await;
    assert!(
        window.contains("The folder of this chat is being changed"),
        "{window}"
    );
    assert_eq!(bench.want(4, json!({ "kind": "free" })).await.0, true);
    let window = tell(addr, "hello").await;
    assert!(window.contains("good day"), "{window}");

    let (_, state) = bench.want(5, json!({ "kind": "new" })).await;
    assert_eq!(
        state["sessionId"],
        Value::Null,
        "the next message opens one"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_site_that_could_not_be_kept_is_not_opened() {
    let mut bench = Bench::with(&json!({}), None, that_asks("ls"));
    bench.sites_ask();
    let addr = front(&mut bench).await;
    let store = bench.root().join(".omp/lucid-egress.json");
    fs::create_dir_all(store.join("in-the-way")).expect("made");
    let visit = json!({ "text": "visit" });
    let (mut window, site) = card(addr, "/api/chat", &visit).await;
    assert!(choose(addr, &site, "egress:allow-site").await, "taken");
    to_the_end(&mut window).await;
    assert_eq!(bench.replies(), [outcome("reject_once")]);
    fs::remove_dir_all(&store).expect("removed");
    let (_window, _) = card(addr, "/api/chat", &visit).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_allowed_or_left_open_for_a_call_ends_with_it() {
    let mut bench = Bench::with(&json!({}), None, that_asks("ls"));
    bench.sites_ask();
    let mut clocks = Clocks::default();
    clocks.turn.answer = Duration::from_secs(2);
    let addr = front_with(&mut bench, clocks).await;
    let page = |id: &str| {
        json!({ "type": "decide", "id": id, "tool": "read",
            "targets": [{ "url": "https://a.example/x", "direct": true, "reader": false }] })
    };
    let calls = Arc::clone(&bench.calls);
    let come = |event: Value| calls.lock().expect("not poisoned").events.extend([event]);
    // The other engine of the test hands an event to a turn that has just ended, too.
    let listens = || tokio::time::sleep(Duration::from_millis(300));
    let wait = json!({ "text": "wait" });
    for (id, answers) in [("p1", 1), ("p2", 2)] {
        let mut window = Conn::open(addr).await;
        window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
        soon("the turn", window.until(b"\"turn-snapshot\"")).await;
        listens().await;
        come(page(id));
        // The second turn asks about the same address again.
        let site = next_card(&mut window).await;
        assert!(choose(addr, &site, "egress:allow-once").await);
        let told = bench.calls("/internal/chat/answer", answers).await;
        assert_eq!(told[answers - 1]["allow"], true, "{told:?}");
        ask(addr, "/api/chat/cancel", json!({})).await;
        to_the_end(&mut window).await;
    }
    // Nobody answers this one.
    let mut window = Conn::open(addr).await;
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    soon("the turn", window.until(b"\"turn-snapshot\"")).await;
    listens().await;
    come(
        json!({ "type": "decide", "id": "s1", "tool": "bash", "input": { "command": "npm install x" } }),
    );
    next_card(&mut window).await;
    let told = bench.calls("/internal/chat/answer", 3).await;
    assert_eq!(
        (&told[2]["id"], &told[2]["allow"]),
        (&json!("s1"), &json!(false))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_for_good_counts_only_once_it_is_saved() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let addr = front(&mut bench).await;
    let program = "exec:allow-program";
    // The store cannot be written: its name is a folder that is not empty.
    let store = bench.root().join(".omp/lucid-exec.json");
    fs::create_dir_all(store.join("in-the-way")).expect("made");
    let (mut window, asked) = card(addr, "/api/chat", &run()).await;
    assert!(choose(addr, &asked, program).await, "taken, as a no");
    to_the_end(&mut window).await;
    fs::remove_dir_all(&store).expect("removed");
    let (mut window, asked) = card(addr, "/api/chat", &run()).await;
    assert!(choose(addr, &asked, program).await);
    to_the_end(&mut window).await;
    let kept = file(store, |_| true).await;
    assert_eq!(kept["allowPrograms"], json!(["npm"]), "{kept}");
    let window = tell(addr, "run").await;
    assert!(!window.contains(r#""type":"permission""#), "{window}");
    let all = [
        outcome("reject_once"),
        outcome("allow_once"),
        outcome("allow_once"),
    ];
    assert_eq!(bench.replies(), all);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_omp_does_not_ask_about_is_decided_in_the_turn_that_runs() {
    let mut bench = Bench::with(&json!({}), None, that_asks("ls"));
    bench.sites_ask();
    // The first calls come before the agent has the prompt: they wait for it.
    bench.calls.lock().expect("not poisoned").slow = Duration::from_millis(400);
    let addr = front(&mut bench).await;
    let mut window = Conn::open(addr).await;
    let wait = json!({ "text": "wait" });
    window.send(post(addr, "/api/chat", TOKEN, &wait)).await;
    let targets = json!([{ "url": "https://a.example/x", "direct": true, "reader": false }]);
    let page = |id: &str| json!({ "type": "decide", "id": id, "tool": "read", "targets": targets });
    let shell = |id: &str, line: &str| json!({ "type": "decide", "id": id, "tool": "bash", "input": { "command": line } });
    let come = |events: Vec<Value>| {
        bench
            .calls
            .lock()
            .expect("not poisoned")
            .events
            .extend(events);
    };
    bench.prompted(1).await;
    come(vec![shell("s1", "ls"), page("p1"), page("p2")]);
    let site = next_card(&mut window).await;
    assert_eq!(site["url"], "https://a.example/x", "{site}");
    assert!(choose(addr, &site, "egress:allow-once").await);
    // The second read of the same page waited, and has its answer now.
    let answers = bench.calls("/internal/chat/answer", 3).await;
    let yes = |id: &str| json!({ "id": id, "allow": true, "reason": "", "anySite": false });
    for id in ["s1", "p1", "p2"] {
        assert!(answers.contains(&yes(id)), "{id}: {answers:?}");
    }

    come(vec![shell("s2", "npm install x")]);
    let command = next_card(&mut window).await;
    assert!(choose(addr, &command, "exec:deny").await);
    let refused = &bench.calls("/internal/chat/answer", 4).await[3];
    assert_eq!(refused["allow"], false);
    let why = "this bash call was not allowed. Go on without it, or ask the user";
    assert_eq!(refused["reason"], why);

    // Given up by the agent: the card goes, and nobody is answered.
    come(vec![shell("s3", "npm install x")]);
    let command = next_card(&mut window).await;
    come(vec![json!({ "type": "decide-gone", "id": "s3" })]);
    let id = command["id"].as_str().expect("an id");
    let gone = soon("the card to go", window.until(id.as_bytes())).await;
    assert!(gone.is_some(), "the window hears of it");
    assert!(!choose(addr, &command, ONCE).await, "given up");

    // Stop is a no to what still waits.
    come(vec![shell("s4", "npm install x")]);
    next_card(&mut window).await;
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
    let answers = bench.calls("/internal/chat/answer", 5).await;
    assert_eq!(
        (&answers[4]["id"], &answers[4]["allow"]),
        (&json!("s4"), &json!(false))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_kept_to_the_locked_routes_opens_no_public_site() {
    let mut stored = own_server("m");
    stored["asksageOnly"] = json!(true);
    stored["localProviders"][0]["enclave"] = json!(true);
    let mut steps = that_asks("ls");
    steps["models"] = json!({ "offered": ["mine/m"] });
    let mut bench = Bench::with(&stored, None, steps);
    bench.sites_ask();
    let addr = front(&mut bench).await;
    let window = tell(addr, "visit").await;
    assert!(!window.contains(r#""type":"permission""#), "{window}");
    let refused = json!({ "outcome": "cancelled" });
    assert_eq!(bench.replies(), [refused], "{window}");
    let audit = bench.calls("/internal/security/event", 1).await;
    assert_eq!(audit[0]["tool"], "egress-lockdown-cui", "{audit:?}");

    // The person marks this session as one that searches.
    let session = audit[0]["sessionId"].as_str().expect("an id");
    let kept = bench.root().join("data/lucid-gui.json");
    // Under the lock of the file, as everybody who writes it: the chat writes down omp's lists in the background, and
    // a save that is under way would put its older copy over the mark.
    let writing = group_lock(&bench.root().join("data"), "settings-file", HANG);
    let writing = writing.expect("a lock file").expect("the chat lets go");
    let mut now = file(kept.clone(), |_| true).await;
    now["sessionModes"] = json!({ session: "search" });
    fs::write(kept, now.to_string()).expect("written");
    drop(writing);
    let visit = json!({ "text": "visit" });
    let (mut window, site) = card(addr, "/api/chat", &visit).await;
    assert!(choose(addr, &site, "egress:allow-once").await);
    to_the_end(&mut window).await;
    assert_eq!(bench.replies()[1], outcome("allow_once"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_has_every_part_that_lucid_names_for_it() {
    let mut bench = Bench::new(&json!({}), None);
    let (_, args) = bench.start().await.expect("it starts");
    let parts = args.iter().find_map(|a| a.strip_prefix("--lucid-parts="));
    let mut parts: Vec<&str> = (parts.expect("the parts").split(','))
        .map(|name| name.trim_end_matches('!'))
        .collect();
    let code_graph = parts.contains(&"codegraph_extension");
    // Compared with the TypeScript's list in lucid-cli.
    let kind = chat_session(session_args::Chat { code_graph });
    let mut named = vec!["security_extension"];
    named.extend(kind.protects.iter().map(|part| part.name()));
    named.extend(kind.convenience);
    parts.sort_unstable();
    named.sort_unstable();
    assert_eq!(parts, named);
}

/// The processes of the omps that ran, each once.
fn agents(bench: &Bench) -> Vec<u64> {
    let trace = fs::read_to_string(bench.root().join("trace")).unwrap_or_default();
    let lines = trace.lines();
    let mut pids: Vec<u64> = lines
        .filter_map(|l| serde_json::from_str::<Value>(l).ok()?["pid"].as_u64())
        .collect();
    pids.dedup();
    pids
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_nobody_needs_ends_and_the_next_message_goes_on_in_its_session() {
    let idle = Duration::from_millis(400);
    let steps = json!({ "prompts": { "hello": [{ "chunk": "good day" }] } });
    let mut bench = Bench::resting(&json!({}), None, steps, idle);
    let addr = front(&mut bench).await;
    let hello = json!({ "text": "hello" });
    let mut window = Conn::open(addr).await;
    window.send(post(addr, "/api/chat", TOKEN, &hello)).await;
    to_the_end(&mut window).await;

    let variables = file(bench.root().join("variables"), Value::is_object).await;
    let var = |name: &str| variables[name].as_str().expect("set").to_owned();
    let (link, spawn) = (var("LUCID_OPEN_WORK_URL"), var("LUCID_OPEN_WORK_SPAWN"));
    assert_eq!(var("LUCID_OPEN_WORK_MS"), "200");
    let path = link
        .strip_prefix("http://127.0.0.1:4242")
        .expect("the port");
    let session = ask(addr, "/api/session/busy", Value::Null).await["data"]["sessionId"].clone();
    let written = bench.root().join(".omp/agent/sessions/x");
    fs::create_dir_all(&written).expect("made");
    let written = written.join(format!("1_{}.jsonl", session.as_str().expect("open")));
    let says = async |open: &[&str]| {
        let mut agent = Conn::open(addr).await;
        let report = json!({ "spawn": spawn, "session": session, "open": open }).to_string();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{report}",
            report.len()
        );
        let (status, _, answer) = agent.ask(request).await;
        let answer: Value = serde_json::from_slice(&answer).expect("JSON");
        assert_eq!((status, &answer["data"]["noted"]), (200, &json!(true)));
    };
    let rest = async |open: &[&str]| {
        let end = Instant::now() + 6 * idle;
        while Instant::now() < end {
            says(open).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let pid = agents(&bench)[0];
    let runs = || pid_alive(i64::try_from(pid).expect("a process id"));
    rest(&[]).await;
    assert!(runs(), "the session has no file");
    let message = |role: &str| json!({ "type": "message", "message": { "role": role } });
    fs::write(&written, message("user").to_string()).expect("written");
    rest(&[]).await;
    assert!(runs(), "the last turn has no end");
    fs::write(&written, message("assistant").to_string()).expect("written");
    rest(&["1 background job runs (bash)"]).await;
    assert!(runs(), "a job of its own");
    let needed = |why| bench.calls.lock().expect("not poisoned").needed = why;
    needed(Some("a guest may drive"));
    rest(&[]).await;
    assert!(runs(), "a guest may drive, and nothing else keeps it");
    needed(None);
    soon("the end of the agent", async {
        while runs() {
            // Refused once it is gone or asked again.
            says(&[]).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    let mut window = Conn::open(addr).await;
    window.send(post(addr, "/api/chat", TOKEN, &hello)).await;
    to_the_end(&mut window).await;
    let loaded = bench
        .sent()
        .into_iter()
        .filter(|(m, _)| m == "session/load");
    let loaded: Vec<_> = loaded.map(|(_, p)| p["sessionId"].clone()).collect();
    assert_eq!(loaded, [session], "the same conversation");
    assert_eq!(agents(&bench).len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_the_open_call_started_is_stopped() {
    let steps = json!({ "prompts": { "wait": [
        { "update": { "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "bash", "title": "Sleeps", "kind": "execute", "status": "pending", "rawInput": { "command": "sleep 60" } } },
        { "hang": true },
    ] } });
    let mut bench = Bench::with(&json!({}), None, steps);
    let addr = front(&mut bench).await;
    let stop = json!({ "target": "master" });
    let none = ask(addr, "/api/liveness/stop-call", stop.clone()).await;
    let nothing =
        |why: &str| json!({ "ok": true, "data": { "ok": false, "stopped": [], "reason": why } });
    assert_eq!(none, nothing("No tool call is running in the chat."));
    let missing = ask(addr, "/api/liveness/stop-call", json!({})).await;
    assert_eq!(missing, json!({ "ok": false, "error": "target required" }));
    let mut window = Conn::open(addr).await;
    window
        .send(post(addr, "/api/chat", TOKEN, &json!({ "text": "wait" })))
        .await;
    soon("the call", window.until(b"Sleeps")).await;
    let own = ask(addr, "/api/liveness/stop-call", stop).await;
    let why = "The running call has no process of its own to stop. Use Stop to end the turn.";
    assert_eq!(own, nothing(why), "the agent itself is not touched");
    let health = ask(addr, "/api/session/busy", Value::Null).await;
    assert_eq!(health["data"]["busy"], "a turn is running");
    ask(addr, "/api/chat/cancel", json!({})).await;
    to_the_end(&mut window).await;
}

/// `LUCID_HOLDER_BIN`, or the holder built once from `native/lucid-holder`.
fn holder_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("LUCID_HOLDER_BIN") {
        return PathBuf::from(bin);
    }
    let exe = std::env::current_exe().expect("this test");
    // <target>/debug/deps/<test>
    let target = exe.ancestors().nth(3).expect("target folder");
    let target = target.join("lucid-holder-test");
    let built = std::process::Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
        .args(["build", "--locked", "--manifest-path"])
        .arg(omp::repo().join("native/lucid-holder/Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(built.success(), "lucid-holder builds");
    target.join("debug/lucid-holder")
}

/// A turn of the lane `id` whose command a person allows when the card shows.
fn allowed_turn(manager: &LaneManager, id: &str) {
    std::thread::scope(|scope| {
        let turn = scope.spawn(|| {
            let heard: Sink = Arc::new(|_| {});
            manager.prompt(id, "run", &heard, Vec::new());
        });
        let end = Instant::now() + HANG;
        let asked = loop {
            let views = manager.lane_views();
            let view = views.iter().find(|v| v.id == id).expect("the lane");
            if let Some(asked) = &view.pending_approval {
                break asked.id.clone();
            }
            assert!(Instant::now() < end, "no card: {views:?}");
            std::thread::sleep(Duration::from_millis(20));
        };
        let answered = manager.answer(id, &asked, true, ApprovalScope::Once);
        assert_eq!(answered, Answered::Sent, "the card takes the answer");
        turn.join().expect("the turn");
    });
}

/// The omps the scripted omp has seen start.
fn starts(root: &Path) -> usize {
    let trace = fs::read_to_string(root.join("trace")).expect("a trace");
    trace.matches("\"start\"").count()
}

/// A lane of the engine's host starts with the chat's gates in its folder, asks by the chat's rules, and the omp of it
/// is taken back by the next manager, which asks again.
#[tokio::test(flavor = "multi_thread")]
async fn a_lane_of_the_engine_asks_by_the_chat_rules_and_is_taken_back() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let root = bench.root();
    let launcher = Arc::new(bench.launcher.take().expect("there"));
    let holder = holder_bin();
    let at = root.clone();
    let lanes = tokio::task::spawn_blocking(move || {
        let manager = || {
            let holders = HolderPool::new(at.join("lane-holders"), holder.clone()).expect("pool");
            let mut config = LaneConfig::new(
                Some(holders),
                Arc::new(WriteClaims::new()),
                Arc::new(Mutex::new(DurationHistory::default())),
            );
            // The card is answered as soon as it shows.
            config.ask_settle = Duration::ZERO;
            LaneManager::new(Arc::new(Lanes::new(Arc::clone(&launcher))), config)
        };
        let first = manager();
        let options = SpawnOptions::in_folder(omp::text(&at.join("ws")));
        let id = first.spawn(options).expect("a lane").id;
        allowed_turn(&first, &id);
        first.shutdown();
        let second = manager();
        let back = second.restore();
        let kept = back[0].1.as_ref().expect("came back").session_id.clone();
        assert!(kept.is_some(), "the session of the omp that runs");
        // Taken back, not started: the next prompt starts it again, as the manager does with a record of its own.
        assert_eq!(starts(&at), 1);
        allowed_turn(&second, &id);
        assert!(second.stop(&id), "stopped");
        second.shutdown();
        id
    });
    let id = lanes.await.expect("no panic");

    let replies = [outcome("allow_once"), outcome("allow_once")];
    assert_eq!(bench.replies(), replies);
    let variables = fs::read_to_string(root.join("variables")).expect("variables");
    assert!(variables.contains(&format!("\"LUCID_INTERJECT_TARGET\":\"{id}\"")));
    assert!(!variables.contains(TOKEN), "{variables}");
    let ledger = fs::read_to_string(root.join(".omp/lucid-fleet-lanes.jsonl")).expect("a ledger");
    assert!(ledger.contains(&format!("\"laneId\":\"{id}\"")), "{ledger}");
}

/// The group `fleet` of `bench`, behind a front door that has it as this program's.
async fn fleet_door(bench: &mut Bench) -> (std::net::SocketAddr, Arc<FleetGroup>) {
    let root = bench.root();
    let file = root.join("data/lucid-gui.json");
    let env = HashMap::from([
        ("PATH".to_owned(), std::env::var("PATH").expect("a path")),
        ("HOME".to_owned(), omp::text(&root)),
        ("LUCID_DATA_ROOT".to_owned(), omp::text(&root.join("data"))),
        ("LUCID_HOLDER_BIN".to_owned(), omp::text(&holder_bin())),
    ]);
    let history = History::new(
        history::Config {
            env: env.clone(),
            home: root.clone(),
            folder: root.clone(),
            settings: file.clone(),
            ui_token: TOKEN.to_owned(),
        },
        bench.internal.clone(),
    );
    let (_, down) = watch::channel(EngineState::Down("not needed".to_owned()));
    let workspaces = Workspaces::new(
        root.clone(),
        root.clone(),
        file.clone(),
        SettingsLink::new(down.clone(), TOKEN, file),
        bench.internal.clone(),
        bench.settings.vault(),
        env.clone(),
    );
    let config = fleet::Config {
        home: root.clone(),
        folder: root,
        env,
    };
    let launcher = Arc::new(bench.launcher.take().expect("there"));
    let group = Arc::new(FleetGroup::new(
        config,
        launcher,
        Arc::new(history),
        Arc::new(workspaces),
    ));
    let goal = FleetGoalGroup::new(Arc::clone(&group), &bench.root());
    let owners = OwnerTable::embedded().with_owners(r#"{ "fleet": "rust", "fleet-goal": "rust" }"#);
    let (_, owners) = watch::channel(owners.expect("a table"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("a port");
    let addr = listener.local_addr().expect("bound");
    let door = FrontDoor::new(addr.port(), down, owners, Limits::default());
    let local: Arc<dyn Local> = Arc::<FleetGroup>::clone(&group);
    let door = door.with_locals(TOKEN.to_owned(), vec![local, Arc::new(goal)]);
    tokio::spawn(door.serve(listener));
    (addr, group)
}

/// The window's routes of the standing goal: a goal and a task are written, the task's turn runs on its lane, and the
/// goal is read from its file.
#[tokio::test(flavor = "multi_thread")]
async fn the_fleet_goal_group_dispatches_a_task_to_a_lane() {
    // Any prompt ends with "", and that one is answered at once.
    let steps = json!({ "chat": true, "prompts": { "": [{ "chunk": "the report is written" }] } });
    let mut bench = Bench::with(&json!({}), None, steps);
    let root = bench.root();
    let (addr, group) = fleet_door(&mut bench).await;
    let data = |answer: Value| {
        assert_eq!(answer["ok"], true, "{answer}");
        answer["data"].clone()
    };

    let empty = data(ask(addr, "/api/fleet/goal", Value::Null).await);
    assert_eq!(empty["goal"], Value::Null, "{empty}");

    let cwd = omp::text(&root.join("ws"));
    let spawn = json!({ "cwd": cwd, "name": "one" });
    let spawned = data(ask(addr, "/api/fleet/spawn", spawn).await);
    let lane = spawned["lane"]["id"].as_str().expect("an id").to_owned();
    let goal = json!({ "title": "ship", "criteria": ["a report"], "maxUsd": 1, "maxHours": 1 });
    data(ask(addr, "/api/fleet/goal", goal).await);
    let task = json!({ "title": "report", "prompt": "write the report", "outputContract": "a report",
        "checks": ["it is there"], "assignee": lane });
    data(ask(addr, "/api/fleet/goal/task", task).await);

    let path = format!("/api/fleet/transcript?laneId={lane}");
    let turns = soon("the task's turn", async {
        loop {
            let read = data(ask(addr, &path, Value::Null).await);
            if read["turns"].to_string().contains("the report is written") {
                return read["turns"].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        turns[0]["text"].to_string().contains("write the report"),
        "{turns}"
    );
    let kept = fs::read_to_string(root.join(".omp/lucid-fleet-goal.json")).expect("a goal file");
    assert!(kept.contains("\"write the report\""), "{kept}");
    group.shut_down();
}

/// The window's routes of a lane: spawned, prompted, its card answered while a second prompt is staged, drained,
/// read and dismissed.
#[tokio::test(flavor = "multi_thread")]
async fn the_fleet_group_runs_a_lane_for_the_window() {
    let mut bench = Bench::with(&json!({}), None, that_asks("npm install x"));
    let root = bench.root();
    let (addr, group) = fleet_door(&mut bench).await;
    let data = |answer: Value| {
        assert_eq!(answer["ok"], true, "{answer}");
        answer["data"].clone()
    };

    let cwd = omp::text(&root.join("ws"));
    let spawned = data(
        ask(
            addr,
            "/api/fleet/spawn",
            json!({ "cwd": cwd, "name": "one" }),
        )
        .await,
    );
    assert_eq!(spawned["ok"], true, "{spawned}");
    let id = spawned["lane"]["id"].as_str().expect("an id").to_owned();

    let mut window = Conn::open(addr).await;
    let prompt = json!({ "laneId": id, "text": "run" });
    window
        .send(post(addr, "/api/fleet/prompt", TOKEN, &prompt))
        .await;
    let pending = soon("the card", async {
        loop {
            let status = data(ask(addr, "/api/fleet/status", Value::Null).await);
            let lane = &status["lanes"][0];
            if lane["pendingApproval"]["id"].is_string() {
                return lane["pendingApproval"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    // A second prompt on the busy lane is staged, as a stream of one line.
    let mut second = Conn::open(addr).await;
    let staged = json!({ "laneId": id, "text": "second", "stageId": "stage-0001" });
    second
        .send(post(addr, "/api/fleet/prompt", TOKEN, &staged))
        .await;
    let line = soon("the stage", second.until(b"\n{\"type\":\"staged\"")).await;
    assert!(line.is_some(), "staged");
    let peek = json!({ "laneId": id, "index": 0 });
    let item = data(ask(addr, "/api/fleet/queue/peek", peek.clone()).await);
    assert_eq!(
        item,
        json!({ "ok": true, "item": { "text": "second", "images": [] } })
    );

    let scope = json!({ "laneId": id, "askId": pending["id"], "allow": true, "scope": "always" });
    let refused = ask(addr, "/api/fleet/answer", scope).await;
    assert_eq!(
        refused,
        json!({ "ok": false, "error": "invalid scope \"always\"" })
    );
    // Past the moment in which a fresh card takes no allow.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let allow = json!({ "laneId": id, "askId": pending["id"], "allow": true });
    assert_eq!(
        data(ask(addr, "/api/fleet/answer", allow).await),
        json!({ "ok": true })
    );
    let said = soon("the end of the turn", window.until(b"\"done\"")).await;
    assert!(said.is_some(), "a stream");

    let removed = data(ask(addr, "/api/fleet/queue/remove", peek).await);
    assert_eq!(removed, json!({ "ok": true }));
    let path = format!("/api/fleet/transcript?laneId={id}");
    let turns = data(ask(addr, &path, Value::Null).await);
    assert_eq!(turns["turns"][0]["text"], "run");
    let on = json!({ "on": true });
    let refused = ask(addr, "/api/fleet/auto", on).await;
    assert_eq!(refused["ok"], false, "{refused}");
    let check = data(ask(addr, "/api/fleet/update-check", Value::Null).await);
    assert_eq!(check["blocking"], 1, "{check}");
    let commit = json!({ "on": true });
    assert_eq!(
        data(ask(addr, "/api/fleet/commit-install", commit).await),
        json!({ "committed": true, "pending": 0 })
    );
    let blocked = data(ask(addr, "/api/fleet/spawn", json!({ "cwd": cwd })).await);
    assert_eq!(blocked["ok"], false, "{blocked}");
    let dismiss = json!({ "laneId": id, "force": true });
    assert_eq!(
        data(ask(addr, "/api/fleet/remove", dismiss).await),
        json!({ "ok": true })
    );
    let status = data(ask(addr, "/api/fleet/status", Value::Null).await);
    assert_eq!(status["lanes"], json!([]));
    let done = tokio::task::spawn_blocking(move || group.shut_down());
    done.await.expect("no panic");
    // The TypeScript engine took the lane's key before the lane ran, and gave it up with the lane.
    let keys = bench.calls("/internal/lanes/channel", 2).await;
    assert_eq!(keys[0]["laneId"], id.as_str());
    assert_eq!(keys[0]["drop"], false);
    assert_eq!(keys[1]["drop"], true);
    assert_eq!(keys[1]["key"], keys[0]["key"]);
}
