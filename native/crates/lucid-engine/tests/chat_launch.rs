// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A start of the main agent, from the settings on disk to the process: the scripted omp of `lucid-models` runs in the
//! sandbox of this machine and writes down what it got.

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
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lucid_base::repo_root::RepoResolution;
use lucid_engine::chat::launch::{Config, Launcher};
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::InternalCalls;
use lucid_engine::settings::{self, SettingsGroup};
use lucid_engine::workspace::Workspace;
use lucid_models::acp::Handlers;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::FipsCrypto;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use common::{Conn, Folder, HANG, SmallEngine, limit_run, prove, who};

const KEY: &str = "sk-stored-0123456789";
const LINK: &str = "http://127.0.0.1:1/api/kb/retrieve?t=agents";

/// A home folder with the scripted omp in it, and a small engine that prepares a start.
struct Bench {
    folder: Folder,
    launcher: Arc<Launcher>,
    /// Whether the engine refuses to prepare.
    refuses: Arc<AtomicBool>,
    _engine: SmallEngine,
    _state: watch::Sender<EngineState>,
}

async fn prepare(mut c: Conn, who: Identity, skills: PathBuf, refuses: Arc<AtomicBool>) {
    if !prove(&mut c, &who).await {
        return;
    }
    while let Some(head) = c.head().await {
        let _ = c.body(&head).await;
        assert!(head.starts_with("POST /internal/agent/prepare "), "{head}");
        let (status, answer) = if refuses.load(Ordering::SeqCst) {
            ("500 No", json!({ "ok": false, "error": "internal error" }))
        } else {
            let data = json!({ "skills": skills, "env": { "LUCID_KB_RETRIEVE_URL": LINK } });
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
        limit_run();
        let folder = Folder::new();
        // With its links resolved: the sandbox shows folders by their real names.
        let root = folder.0.canonicalize().expect("there");
        omp::stand_in(&root, &json!({ "chat": true, "prompts": {} }));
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
        let socket = root.join("e.sock");
        let (as_who, no, skills) = (
            it.clone(),
            Arc::clone(&refuses),
            root.join("settings/lucid-shopping.json"),
        );
        let engine = SmallEngine::on_file(&socket, move |c| {
            prepare(c, as_who.clone(), skills.clone(), Arc::clone(&no))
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
            launcher: Arc::new(launcher),
            refuses,
            _engine: engine,
            _state: state,
        }
    }

    fn root(&self) -> PathBuf {
        self.folder.0.canonicalize().expect("there")
    }

    /// Starts omp, and gives its variables and its arguments. Or why it did not start.
    async fn start(&self) -> Result<(HashMap<String, String>, Vec<String>), String> {
        let (launcher, root) = (Arc::clone(&self.launcher), self.root());
        let run = tokio::task::spawn_blocking(move || {
            let seen = [root.join("variables"), root.join("trace")];
            for file in &seen {
                let _ = fs::remove_file(file);
            }
            let log = root.join("omp.log");
            let omp = launcher
                .launch()?
                .connect(Handlers::default(), Some(log.clone()));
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
            Ok((
                serde_json::from_value(variables).expect("texts"),
                serde_json::from_value(args).expect("texts"),
            ))
        });
        run.await.expect("no panic")
    }

    fn overlay(&self, name: &str) -> String {
        let file = self.root().join("data/engine-chat/settings").join(name);
        fs::read_to_string(file).expect("written for the start")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn omp_starts_with_what_is_stored_now() {
    let bench = Bench::new(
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
    let bench = Bench::new(&json!({}), None);
    let (env, _) = bench.start().await.expect("it starts");
    for name in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY"] {
        let proxy = env.get(name).expect("steered");
        assert!(proxy.starts_with("http://127.0.0.1:"), "{name} {proxy}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_when_the_other_engine_does_not_prepare_it() {
    let bench = Bench::new(&json!({}), None);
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
    let provider = |id: &str| {
        json!({
            "id": "p", "name": "P", "ompProvider": "mine", "baseUrl": "https://a.example/v1",
            "api": "openai-completions", "authKind": "none", "zone": "external", "enabled": true,
            "models": [{ "id": id }],
        })
    };
    let other = json!({ "localProviders": [provider("other")], "lastModel": "mine/other" });
    let bench = Bench::new(&other, Some(&policy));
    let why = bench.start().await.expect_err("refused");
    assert!(why.contains("permitted"), "{why}");
    assert!(!bench.root().join("variables").exists(), "omp never ran");

    let known = json!({ "localProviders": [provider("only-this")], "lastModel": "x/forbidden" });
    let bench = Bench::new(&known, Some(&policy));
    let (env, _) = bench.start().await.expect("it starts");
    assert_eq!(env["LUCID_MODEL"], "mine/only-this", "not the last one");
    assert!(env["LUCID_PERMITTED_MODELS"].contains("mine/only-this"));
}
