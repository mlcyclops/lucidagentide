// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This group against the real TypeScript engine (`desktop/dev.ts`): the same requests, one after the other, to both,
//! each on a home of its own that began the same. Every answer and the settings file after it are compared.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::FipsCrypto;
use serde_json::{Value, json};

use crate::usage::js;

use super::{Agent, Answer, Config, SettingsGroup};

/// Starts the engine, asks it what `INPUT` says and writes each answer with the settings file after it to `OUTPUT`.
const SCRIPT: &str = r#"
const { existsSync, readFileSync, writeFileSync } = await import("node:fs");
const { createServer } = await import("node:net");
const { join } = await import("node:path");
const { REPO, INPUT, OUTPUT, SETTINGS, LOG } = process.env;
const probe = createServer();
await new Promise((r) => probe.listen(0, "127.0.0.1", r));
const port = probe.address().port;
probe.close();
const token = "ui".padEnd(64, "0");
const env = { ...process.env, PORT: String(port), LUCID_MAIN_TOKEN: token };
const engine = Bun.spawn([process.execPath, "--preload", join(REPO, "desktop/scripts/settings_no_key_store.ts"), join(REPO, "desktop/dev.ts")], { env, cwd: process.env.HOME, stdin: "ignore", stdout: "ignore", stderr: Bun.file(LOG) });
const ask = (method, path, body) => fetch(`http://127.0.0.1:${port}${path}`, { method, body, headers: { "x-lucid-token": token, "content-type": "application/json" }, signal: AbortSignal.timeout(20_000) });
let up = false;
for (let i = 0; i < 600 && !up; i++) { up = await ask("GET", "/api/health").then((r) => r.ok, () => false); if (!up) await Bun.sleep(100); }
const out = [];
if (up) for (const [method, path, body] of JSON.parse(readFileSync(INPUT, "utf8"))) {
  const r = await ask(method, path, body ?? undefined);
  const text = await r.text();
  out.push({ status: r.status, text, file: existsSync(SETTINGS) ? readFileSync(SETTINGS, "utf8") : "" });
}
engine.kill("SIGKILL");
await engine.exited;
writeFileSync(OUTPUT, JSON.stringify(out));
process.exit(up ? 0 : 1);
"#;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

/// A LUCID of temporary folders, removed afterwards.
pub(super) struct Lucid(PathBuf);

impl Drop for Lucid {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Counts what is asked of the TypeScript engine.
#[derive(Default)]
pub(super) struct Counted {
    pub(super) restarts: AtomicUsize,
}

impl Agent for Arc<Counted> {
    fn restart(&self) {
        self.restarts.fetch_add(1, Ordering::Relaxed);
    }
}

/// How both sides of a case begin.
#[derive(Default)]
pub(super) struct Begin {
    pub(super) settings: Value,
    pub(super) policy: Option<Value>,
    /// Files below the home folder.
    pub(super) files: Vec<(&'static str, String)>,
    pub(super) env: Vec<(&'static str, &'static str)>,
}

impl Lucid {
    pub(super) fn new(begin: &Begin) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = format!("lucid-settings-{}-{n}", std::process::id());
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("there")
            .join(root);
        let _ = fs::remove_dir_all(&root);
        let lucid = Self(root);
        fs::create_dir_all(lucid.home().join(".omp")).expect("a temporary folder");
        if !begin.settings.is_null() {
            fs::write(lucid.settings(), begin.settings.to_string()).expect("written");
        }
        if let Some(policy) = &begin.policy {
            fs::write(lucid.policy(), policy.to_string()).expect("written");
        }
        for (name, text) in &begin.files {
            let path = lucid.home().join(name);
            fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            fs::write(path, text).expect("written");
        }
        lucid
    }

    pub(super) fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    pub(super) fn settings(&self) -> PathBuf {
        self.home().join(".omp/lucid-gui.json")
    }

    fn policy(&self) -> PathBuf {
        self.0.join("policy.json")
    }

    fn env(&self, begin: &Begin) -> HashMap<String, String> {
        let own = |name: &str| {
            name.starts_with("LUCID_") || name.starts_with("PI_") || name.starts_with("OMP_")
        };
        let mut env: HashMap<_, _> = std::env::vars()
            .filter(|(name, _)| !own(name) && !name.contains("API_KEY"))
            .collect();
        let mut set = |name: &str, value: &Path| {
            env.insert(name.to_owned(), value.to_string_lossy().into_owned());
        };
        let home = self.home();
        set("HOME", &home);
        set("XDG_CONFIG_HOME", &home.join(".config"));
        set("XDG_DATA_HOME", &home.join(".local/share"));
        set("XDG_STATE_HOME", &home.join(".local/state"));
        set("XDG_CACHE_HOME", &home.join(".cache"));
        set("LUCID_GUI_SETTINGS_FILE", &self.settings());
        set("LUCID_DATA_ROOT", &self.0.join("data"));
        set("LUCID_OMP_BIN", &self.0.join("no-omp"));
        if begin.policy.is_some() {
            set("LUCID_MANAGED_CONFIG", &self.policy());
        }
        env.insert("LUCID_JOB_OS_TASKS".to_owned(), "0".to_owned());
        for (name, value) in &begin.env {
            env.insert((*name).to_owned(), (*value).to_owned());
        }
        env
    }

    /// The group on this folder, without a key store.
    pub(super) fn group(&self, begin: &Begin) -> (SettingsGroup, Arc<Counted>) {
        let env = self.env(begin);
        let vault = self.home().join(".omp/lucid-engine-vault");
        let agent = Arc::new(Counted::default());
        let config = Config {
            home: self.home(),
            settings: self.settings(),
            vault: EngineVault::with_store(&vault, Arc::clone(FipsCrypto::system()), None),
            policy: PolicySources {
                machine: self.0.join("no-policy"),
                variable: env.get("LUCID_MANAGED_CONFIG").map(Into::into),
                registry: GroupPolicy::Absent,
            },
            env,
            ui_token: "ui".to_owned(),
            settings_token: "s".to_owned(),
        };
        (
            SettingsGroup::with_agent(config, Box::new(Arc::clone(&agent))),
            agent,
        )
    }

    /// `text` with nothing in it that names this folder.
    fn neutral(&self, text: &str) -> String {
        text.replace(&*self.0.to_string_lossy(), "<root>")
    }
}

/// A request: method, path and the body as it is sent.
pub(super) type Asked = (&'static str, &'static str, Option<String>);

pub(super) fn get(path: &'static str) -> Asked {
    ("GET", path, None)
}

pub(super) fn post(path: &'static str, body: &Value) -> Asked {
    ("POST", path, Some(body.to_string()))
}

/// Status, body and settings file, comparable.
type Seen = (u64, String, String);

fn typescript(begin: &Begin, requests: &[Asked]) -> Vec<Seen> {
    let lucid = Lucid::new(begin);
    let at = |name: &str| lucid.0.join(name);
    fs::write(at("input"), json!(requests).to_string()).expect("written");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let ran = Command::new(bun)
        .args(["-e", SCRIPT])
        .env_clear()
        .envs(lucid.env(begin))
        .env("REPO", REPO)
        .env("INPUT", at("input"))
        .env("OUTPUT", at("output"))
        .env("SETTINGS", lucid.settings())
        .env("LOG", at("log"))
        .output()
        .expect("bun runs");
    let log = fs::read_to_string(at("log")).unwrap_or_default();
    assert!(
        ran.status.success(),
        "{}\n{log}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let out = fs::read_to_string(at("output")).expect("written");
    let out: Vec<Value> = serde_json::from_str(&out).expect("JSON");
    out.iter()
        .map(|seen| {
            let text = |key: &str| lucid.neutral(seen[key].as_str().expect("text"));
            let status = seen["status"].as_u64().expect("a status");
            (status, text("text"), file(&text("file")))
        })
        .collect()
}

/// The settings file as it is compared: with the order of its keys, without its layout.
fn file(text: &str) -> String {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    String::from_utf8(js::stringify(&value)).expect("UTF-8")
}

fn rust(begin: &Begin, requests: &[Asked]) -> Vec<Seen> {
    let lucid = Lucid::new(begin);
    let (group, _) = lucid.group(begin);
    let answer = |(method, path, body): &Asked| {
        let route = SettingsGroup::route(method, path).expect("a route of the group");
        let body = body.as_deref().unwrap_or_default().as_bytes();
        let (status, text) = match group.answer(route, method, body) {
            Answer::Json(body) => (200, body),
            Answer::Status(status, body) => (status.as_u16().into(), body.into_bytes()),
        };
        let text = lucid.neutral(std::str::from_utf8(&text).expect("UTF-8"));
        let now = fs::read_to_string(lucid.settings()).unwrap_or_default();
        (status, text, file(&lucid.neutral(&now)))
    };
    requests.iter().map(answer).collect()
}

/// Both sides give the same to `requests`, byte for byte, and leave the same settings.
pub(super) fn same(begin: &Begin, requests: &[Asked]) {
    let (theirs, ours) = (typescript(begin, requests), rust(begin, requests));
    let mut wrong = String::new();
    for ((request, theirs), ours) in requests.iter().zip(&theirs).zip(&ours) {
        if theirs != ours {
            let line = |seen: &Seen| format!("{} {}\n       {}", seen.0, seen.1, seen.2);
            let (theirs, ours) = (line(theirs), line(ours));
            // From a little before the first difference.
            let pairs = theirs.chars().zip(ours.chars());
            let from = pairs.take_while(|(a, b)| a == b).count().saturating_sub(60);
            let part = |line: &str| line.chars().skip(from).take(300).collect::<String>();
            let (theirs, ours) = (part(&theirs), part(&ours));
            let _ = writeln!(wrong, "{request:?}\n  ts   {theirs}\n  rust {ours}");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
    assert_eq!(theirs.len(), requests.len(), "every request has an answer");
}

fn endpoint(id: &str, at: u32) -> Value {
    json!({ "kind": "lucid-voice-endpoint", "version": 1, "id": id, "label": " Box ", "engine": "dots-tts", "url": "http://127.0.0.1:9001/a//", "model": " m ", "exportedAt": at, "source": "x", "transport": { "kind": "ssh-forward", "command": "ssh -L", "note": " " } })
}

#[test]
fn who_the_user_is() {
    let path = "/api/settings";
    let requests = [
        get(path),
        post(
            path,
            &json!({ "role": "security", "tourSeen": 1, "govconCui": false, "theme": " dark " }),
        ),
        post(
            path,
            &json!({ "role": "king", "tourSeen": null, "govconCui": "yes", "theme": 3, "whatsNewSeen": "2.7.1-rc.1" }),
        ),
        post(
            path,
            &json!({ "role": ["manager"], "whatsNewSeen": "new", "email": "a@b.example" }),
        ),
        post(
            path,
            &json!({ "username": "Ann \u{1f980}", "email": " ann@corp.example " }),
        ),
        post(path, &json!({ "username": 5, "email": "" })),
        post(path, &json!({ "skip": true, "username": "not taken" })),
        post(path, &json!({ "theme": "  " })),
        ("POST", path, Some("null".to_owned())),
        ("POST", path, Some("{broken".to_owned())),
        ("POST", path, Some("7".to_owned())),
        ("POST", path, None),
        get("/api/managed"),
        get(path),
    ];
    same(&Begin::default(), &requests);
    let old = json!({ "username": 7, "email": "x@y.example", "userRole": "king", "govconCui": null, "unknown": { "kept": [1.5, 1e21] } });
    same(
        &Begin {
            settings: old,
            ..Begin::default()
        },
        &requests,
    );
}

#[test]
fn what_the_organization_allows() {
    let path = "/api/settings";
    let requests = [
        get("/api/managed"),
        get(path),
        post(path, &json!({ "role": "manager", "skip": true })),
        post(path, &json!({ "email": "a@else.example", "username": "A" })),
        post(path, &json!({ "email": "a@corp.example", "username": "A" })),
        get("/api/per-call-model"),
        post("/api/per-call-model", &json!({ "setting": "on" })),
        get("/api/judgment"),
        post("/api/judgment", &json!({ "mode": "llm" })),
    ];
    let policies = [
        json!({ "orgName": "Corp", "attribution": { "requireEmail": true, "allowedEmailDomains": ["corp.example", "b.example"] }, "models": { "denied": ["x"] }, "mcpCatalog": [{ "name": "Wiki", "url": "https://wiki.corp.example/mcp", "note": "n" }, { "name": "no" }] }),
        json!({ "attribution": { "allowSkip": false }, "models": { "asksageOnly": true } }),
        json!({ "models": { "lock": true, "allowed": [] }, "egress": { "lock": true } }),
        json!({ "attribution": { "requireEmail": "perhaps" } }),
        json!([]),
        json!({}),
    ];
    for policy in policies {
        same(
            &Begin {
                policy: Some(policy),
                ..Begin::default()
            },
            &requests,
        );
    }
}

#[test]
fn switches_and_preferences() {
    let (ack, prefs, agent) = ("/api/china-ack", "/api/ui/prefs", "/api/codegraph/agent");
    let requests = [
        get(ack),
        post(ack, &json!({ "acknowledge": "yes" })),
        post(ack, &json!({})),
        get("/api/thirdparty-ack"),
        post("/api/thirdparty-ack", &json!({ "acknowledge": true })),
        get(prefs),
        post(prefs, &json!({ "key": "lucid.leftWidth", "value": "300" })),
        post(prefs, &json!({ "key": "nobody.knows", "value": "300" })),
        post(prefs, &json!({ "key": "lucid.leftWidth", "value": 300 })),
        post(prefs, &json!({ "key": "lucid.leftWidth" })),
        ("POST", prefs, Some("[]".to_owned())),
        get(agent),
        post(agent, &json!({ "enabled": true })),
        post(agent, &json!({ "enabled": 0 })),
        get("/api/result-window"),
        post("/api/result-window", &json!({ "setting": 12 })),
        post("/api/result-window", &json!({ "setting": 12.5 })),
        post("/api/result-window", &json!({ "setting": "12" })),
        post("/api/result-window", &json!({ "setting": 1 })),
        post("/api/result-window", &json!({ "setting": 9999 })),
        post("/api/result-window", &json!({ "setting": "omp" })),
        post("/api/result-window", &json!({ "setting": "auto" })),
    ];
    same(&Begin::default(), &requests);
    let provider = json!({ "id": "p", "name": "P", "ompProvider": "local-p", "baseUrl": "http://127.0.0.1:1", "api": "openai-completions", "authKind": "none", "zone": "internal", "enabled": true, "models": [{ "id": "m", "contextWindow": 32000 }, { "id": "n" }] });
    let settings = json!({ "localProviders": [provider], "lastModel": "local-p/m", "uiPrefs": { "x": "1", "lucid.leftWidth": "20" } });
    same(
        &Begin {
            settings,
            ..Begin::default()
        },
        &requests,
    );
}

#[test]
#[expect(clippy::too_many_lines, reason = "a list of requests")]
fn how_it_listens_and_speaks() {
    let (path, all) = ("/api/voice-settings", "/api/voice/endpoints");
    let (import, activate, remove) = (
        "/api/voice/endpoints/import",
        "/api/voice/endpoints/activate",
        "/api/voice/endpoints/remove",
    );
    let sent = |config: Value| post(import, &json!({ "json": config.to_string() }));
    let with = |key: &str, value: Value| {
        let mut config = endpoint("box", 3);
        config[key] = value;
        config
    };
    let mut requests = vec![
        get(path),
        post(
            path,
            &json!({ "sttProvider": "whistle", "ttsVoice": " v1 ", "sttUrl": " http://h:1 " }),
        ),
        post(
            path,
            &json!({ "sttProvider": "else", "ttsProvider": "dots-tts", "ttsVoice": "v2" }),
        ),
        post(
            path,
            &json!({ "ttsVoice": "", "sttUrl": "", "dotsTtsUrl": "http://d" }),
        ),
        post(
            path,
            &json!({ "ttsProvider": "elevenlabs", "ttsVoice": " ", "ttsVoiceFavorites": vec!["f"; 120] }),
        ),
        post(
            path,
            &json!({ "ttsConversation": true, "ttsReadAloudChosen": true }),
        ),
        post(path, &json!({ "ttsDigest": true })),
        post(
            path,
            &json!({ "ttsAutoSpeak": false, "ttsConversation": true, "ttsReadAloudChosen": false }),
        ),
        post(path, &json!({ "ttsAutoSpeak": "yes" })),
        post(path, &json!({ "ttsProvider": "x", "sttUrl": 7 })),
        ("POST", path, Some("null".to_owned())),
        ("POST", path, Some("7".to_owned())),
        get(all),
        sent(endpoint("box", 3)),
        post(activate, &json!({ "id": "box" })),
        get(path),
        sent(with("model", json!(""))),
        post(activate, &json!({ "id": "box" })),
        post(activate, &json!({ "id": "nobody" })),
        post(activate, &json!({})),
        post(import, &json!({ "json": "{" })),
        post(import, &json!({})),
        post(import, &json!({ "json": 5 })),
    ];
    let bad = [
        ("kind", json!("x")),
        ("version", json!(2)),
        ("version", json!("1")),
        ("version", Value::Null),
        ("version", json!(1.0)),
        ("id", json!("Box")),
        ("id", json!("-b")),
        ("label", json!(" ")),
        ("label", json!("l".repeat(81))),
        ("engine", json!(["a", 1])),
        ("url", json!("ftp://x")),
        ("url", json!("no url at all")),
        ("url", json!("http://u:p@h")),
        ("url", json!("HTTPS://H.example:443/v1/?q=1#f")),
        ("url", json!(5)),
        (
            "transport",
            json!({ "kind": "x", "note": "n", "deep": [{ "myApiKey": 1 }] }),
        ),
        ("transport", json!({ "kind": "x", "note": "n" })),
        ("transport", json!([1])),
        ("transport", json!("direct")),
        ("exportedAt", json!("5")),
        ("source", json!("\u{1f980}".repeat(50))),
        ("model", json!("m".repeat(200))),
    ];
    requests.extend(bad.map(|(key, value)| sent(with(key, value))));
    requests.extend([
        sent(endpoint("other", 1)),
        post(remove, &json!({ "id": "box" })),
        post(remove, &json!({ "id": "other" })),
        post(remove, &json!({ "id": "a" })),
        get(all),
        get(path),
    ]);
    let files = vec![
        (".omp/voice_endpoints/a.json", endpoint("a", 5).to_string()),
        (".omp/voice_endpoints/b.txt", "no".to_owned()),
        (".omp/voice_endpoints/c.json", "{broken".to_owned()),
    ];
    same(
        &Begin {
            files: files.clone(),
            ..Begin::default()
        },
        &requests,
    );
    let settings = json!({ "voiceEndpoints": [endpoint("a", 4), endpoint("z", 1)], "ttsVoice": "old", "sttProvider": "gone", "ttsAutoSpeak": true, "ttsConversation": true });
    let env = vec![
        ("LUCID_STT_URL", "http://stt"),
        ("LUCID_DOTS_TTS_MODEL", "from-env"),
        ("LUCID_DOTS_TTS_URL", "http://dots"),
    ];
    same(
        &Begin {
            settings,
            files,
            env,
            policy: None,
        },
        &requests,
    );
}

#[test]
fn who_judges() {
    let (path, reset, call) = (
        "/api/judgment",
        "/api/judgment/bans/reset",
        "/api/per-call-model",
    );
    let mut requests = vec![get(path)];
    for mode in ["typesafe", "llm", "auto", "none", "x"] {
        requests.push(post(path, &json!({ "mode": mode })));
    }
    requests.extend([
        post(path, &json!({ "mode": 5 })),
        post(reset, &json!({})),
        ("POST", reset, None),
        get(call),
        post(call, &json!({ "setting": "eval" })),
        post(call, &json!({ "setting": "on" })),
        post(call, &json!({ "setting": true })),
    ]);
    let provider = |id: &str, enabled: bool| json!({ "id": id, "name": id, "ompProvider": format!("local-{id}"), "baseUrl": "http://127.0.0.1:1", "api": "openai-completions", "authKind": "none", "zone": "internal", "enabled": enabled, "models": [{ "id": "m" }, { "id": "n" }] });
    let settings = json!({
        "localProviders": [provider("a", true), provider("b", false), provider("c", true)],
        "lastModel": "anthropic/x",
        "judgeFailures": { "local-a/m": { "failures": 3, "lastError": "e", "lastAt": 9 }, "local-c/n": { "failures": 2, "lastAt": 4 }, "local-a/n": { "failures": 1, "lastAt": 1 } },
    });
    let mut locked = settings.clone();
    locked["asksageOnly"] = json!(true);
    for (settings, env) in [
        (Value::Null, vec![]),
        (settings.clone(), vec![]),
        (settings, vec![("TYPESAFE_API_KEY", "made-up")]),
        (locked, vec![("TYPESAFE_API_KEY", "made-up")]),
    ] {
        same(
            &Begin {
                settings,
                env,
                ..Begin::default()
            },
            &requests,
        );
    }
}
