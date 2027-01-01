// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This group against the real TypeScript engine (`desktop/dev.ts`): the same requests, one after the other, to both,
//! each on a home of its own that began the same. Every answer and the settings file after it are compared.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use lucid_vault::engine_vault::{
    EngineVault, MasterMiss, MasterRead, OsKeyStore, VaultBackendKind,
};
use lucid_vault::fips_crypto::FipsCrypto;
use lucid_vault::vault_types::VaultKey;
use regex::Regex;
use serde_json::{Value, json};

use crate::usage::js;

use super::vault::hex;
use super::{Agent, Answer, Config, SettingsGroup};
use crate::workspace::Workspace;

/// Starts the engine, asks it what `INPUT` says and writes each answer with the settings file after it to `OUTPUT`.
const SCRIPT: &str = r#"
const { existsSync, readFileSync, writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const { createHash, createHmac } = await import("node:crypto");
const { REPO, INPUT, OUTPUT, SETTINGS, LOG, PORT: port } = process.env;
const token = "ui".padEnd(64, "0");
const env = { ...process.env, LUCID_MAIN_TOKEN: token, LUCID_VAULT_MAIN_TOKEN: "vault-token" };
const engine = Bun.spawn([process.execPath, "--preload", process.env.KEY_STORE, join(REPO, "desktop/dev.ts")], { env, cwd: process.env.HOME, stdin: "ignore", stdout: "ignore", stderr: Bun.file(LOG) });
const nonce = Buffer.alloc(32, 7);
const mac = (...parts) => createHmac("sha256", "vault-token").update(Buffer.concat(parts.map((p) => Buffer.from(p)))).digest("hex");
const sha = (body) => createHash("sha256").update(body).digest();
const ask = (method, path, body) => fetch(`http://127.0.0.1:${port}${path}`, { method, body, headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-vault-nonce": nonce.toString("hex"), "x-lucid-vault-auth": mac("lucid-vault-request-v1\0", `${method}\0${path}\0`, nonce, sha(body ?? "")) }, signal: AbortSignal.timeout(60_000) });
let up = false;
for (let i = 0; i < 600 && !up; i++) { up = await ask("GET", "/api/health").then((r) => r.ok, () => false); if (!up) await Bun.sleep(100); }
const out = [];
if (up) for (const [method, path, body] of JSON.parse(readFileSync(INPUT, "utf8"))) {
  const r = await ask(method, path, body ?? undefined);
  const text = await r.text();
  const signed = r.headers.get("x-lucid-vault-mac");
  out.push({ status: r.status, text, signed: signed === null ? "no" : signed === mac(nonce, sha(text)) ? "right" : "wrong", file: existsSync(SETTINGS) ? readFileSync(SETTINGS, "utf8") : "" });
}
engine.kill("SIGKILL");
await engine.exited;
writeFileSync(OUTPUT, JSON.stringify(out));
process.exit(up ? 0 : 1);
"#;

/// `--preload` this for a vault with the key that [`Fixed`] has.
const KEY_STORE: &str = r#"
import { _setVaultBackendForTest } from "REPO/desktop/engine_vault.ts";
_setVaultBackendForTest(() => ({ kind: "libsecret", read: () => Buffer.alloc(32, 7), create: () => false }));
"#;

/// A free port that no other test of this program gets: engines of tests that run at once start on theirs.
fn own_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = std::process::id()
            .wrapping_mul(61)
            .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        // Below the ports the system gives out, and beside those of `tests/common`.
        let port = 19_000 + u16::try_from(n % 1_000).expect("small");
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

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
    pub(super) reloads: AtomicUsize,
    pub(super) keeps: AtomicUsize,
    pub(super) behind: AtomicBool,
}

impl Agent for Arc<Counted> {
    fn restart(&self) {
        self.restarts.fetch_add(1, Ordering::Relaxed);
    }

    fn restart_keeping(&self) {
        self.keeps.fetch_add(1, Ordering::Relaxed);
    }

    fn reload_credentials(&self) {
        self.reloads.fetch_add(1, Ordering::Relaxed);
    }

    fn is_behind(&self) -> bool {
        self.behind.load(Ordering::Relaxed)
    }
}

/// How both sides of a case begin.
#[derive(Default)]
pub(super) struct Begin {
    pub(super) settings: Value,
    pub(super) policy: Option<Value>,
    /// Files below the home folder.
    pub(super) files: Vec<(String, String)>,
    pub(super) env: Vec<(&'static str, &'static str)>,
    /// Whether the vault has a key store.
    pub(super) vault: bool,
    /// Whether that key store refuses.
    pub(super) refuses: bool,
    /// The sign-ins in omp's vault: provider, identity and why it is disabled.
    pub(super) sign_ins: &'static [(&'static str, &'static str, Option<&'static str>)],
}

/// A key store that has not said yet whether it has the key.
struct Silent;

impl OsKeyStore for Silent {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Libsecret
    }

    fn read(&self) -> MasterRead {
        Err(MasterMiss::Unreadable(
            "The keyring has not answered yet".to_owned(),
        ))
    }

    fn create(&self, _: &VaultKey) -> bool {
        false
    }
}

/// A key store: it gives its key or refuses.
struct Fixed(bool);

impl OsKeyStore for Fixed {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Libsecret
    }

    fn read(&self) -> MasterRead {
        if self.0 {
            return Err(MasterMiss::Unreadable("locked".to_owned()));
        }
        Ok(VaultKey::from([7; 32]))
    }

    fn create(&self, _: &VaultKey) -> bool {
        false
    }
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
            let settings = begin.settings.to_string();
            let settings = settings.replace("HOME/", &format!("{}/", lucid.home().display()));
            fs::write(lucid.settings(), settings).expect("written");
        }
        if let Some(policy) = &begin.policy {
            fs::write(lucid.policy(), policy.to_string()).expect("written");
        }
        if !begin.sign_ins.is_empty() {
            lucid.sign_in(begin.sign_ins);
        }
        for (name, text) in &begin.files {
            let path = lucid.home().join(name);
            fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            fs::write(path, text).expect("written");
        }
        lucid
    }

    fn sign_in(&self, rows: &[(&str, &str, Option<&str>)]) {
        let folder = self.home().join(".omp/agent");
        fs::create_dir_all(&folder).expect("made");
        let db = rusqlite::Connection::open(folder.join("agent.db")).expect("made");
        db.execute_batch(
            "create table auth_credentials (id integer primary key autoincrement, provider text not null, \
             credential_type text not null, data text not null default '{}', disabled_cause text, \
             identity_key text, created_at integer not null default 0, updated_at integer not null default 0)",
        )
        .expect("made");
        let add = "insert into auth_credentials (provider, credential_type, identity_key, disabled_cause) \
                   values (?1, 'oauth', ?2, ?3)";
        for row in rows {
            db.execute(add, [Some(row.0), Some(row.1), row.2])
                .expect("added");
        }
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
        let store = begin
            .vault
            .then(|| -> Box<dyn OsKeyStore> { Box::new(Fixed(begin.refuses)) });
        self.group_with(begin, store)
    }

    /// A group whose keyring does not answer.
    pub(super) fn silent_group(&self, begin: &Begin) -> SettingsGroup {
        self.group_with(begin, Some(Box::new(Silent))).0
    }

    fn group_with(
        &self,
        begin: &Begin,
        store: Option<Box<dyn OsKeyStore>>,
    ) -> (SettingsGroup, Arc<Counted>) {
        let env = self.env(begin);
        let vault = self.home().join(".omp/lucid-engine-vault");
        let agent = Arc::new(Counted::default());
        let config = Config {
            home: self.home(),
            settings: self.settings(),
            before: None,
            vault: EngineVault::with_store(&vault, Arc::clone(FipsCrypto::system()), store),
            workspace: Workspace::new(self.home(), REPO.into(), self.settings()),
            policy: PolicySources {
                machine: self.0.join("no-policy"),
                variable: env.get("LUCID_MANAGED_CONFIG").map(Into::into),
                registry: GroupPolicy::Absent,
            },
            env,
            ui_token: "ui".to_owned(),
            settings_token: "s".to_owned(),
            vault_token: VAULT_TOKEN.to_owned(),
        };
        (
            SettingsGroup::with_agent(config, Arc::new(Arc::clone(&agent))),
            agent,
        )
    }

    /// `text` with nothing in it that names this folder or that is another on every run.
    fn neutral(&self, text: &str) -> String {
        // A time below another key is the one the case gave.
        static MADE: LazyLock<Regex> = LazyLock::new(|| {
            let made = r#"\b(key:)[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b|(@)[0-9a-f]{8}\b|\b(ws:)[0-9a-f]{16}\b|\b(cred_[a-z0-9]+_)[0-9a-z]+_[0-9a-z]+\b|\b(lp_[a-z0-9_]+_)[0-9a-z]{8}\b|\b(mcp-|agent-)[0-9a-f]{8}\b|("(?:created|updated|added|rotated)At": ?|"until": ?)1[0-9]{12}\b"#;
            Regex::new(made).expect("a valid pattern")
        });
        let text = text.replace(&*self.0.to_string_lossy(), "<root>");
        // What encrypts is another on each side.
        let text = text.replace("rust-crypto", "bun-boringssl").replace(
            "RustCrypto (compiled into LUCID)",
            "node:crypto (Bun 1.4.4 BoringSSL)",
        );
        MADE.replace_all(&text, "${1}${2}${3}${4}${5}${6}${7}0")
            .into_owned()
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

const VAULT_TOKEN: &str = "vault-token";

/// Status, body with whether it is signed, and settings file, comparable.
type Seen = (u64, String, String);

fn typescript(begin: &Begin, requests: &[Asked]) -> Vec<Seen> {
    let lucid = Lucid::new(begin);
    let at = |name: &str| lucid.0.join(name);
    fs::write(at("input"), json!(requests).to_string()).expect("written");
    let key_store = if begin.vault {
        let script = at("key_store.ts");
        let mut text = KEY_STORE.replace("REPO", REPO);
        if begin.refuses {
            let locked = r#"({ missing: "unreadable", detail: "locked" })"#;
            text = text.replace("Buffer.alloc(32, 7)", locked);
        }
        fs::write(&script, text).expect("written");
        script
    } else {
        Path::new(REPO).join("desktop/scripts/settings_no_key_store.ts")
    };
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let ran = Command::new(bun)
        .args(["-e", SCRIPT])
        .env_clear()
        .envs(lucid.env(begin))
        .env("REPO", REPO)
        .env("KEY_STORE", key_store)
        .env("INPUT", at("input"))
        .env("OUTPUT", at("output"))
        .env("SETTINGS", lucid.settings())
        .env("LOG", at("log"))
        .env("PORT", own_port().to_string())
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
            (
                status,
                format!("{} signed: {}", text("text"), text("signed")),
                file(&text("file")),
            )
        })
        .collect()
}

/// The settings file as it is compared: with the order of its keys, without its layout.
fn file(text: &str) -> String {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let text = String::from_utf8(js::stringify(&value)).expect("UTF-8");
    // This program names the key of each account it writes ("" for none), the TypeScript owner leaves both out.
    text.replace(r#","keyRef":"account:key:0@0""#, "")
        .replace(r#","keyRef":"""#, "")
}

fn rust(begin: &Begin, requests: &[Asked]) -> Vec<Seen> {
    let lucid = Lucid::new(begin);
    let (group, _) = lucid.group(begin);
    let answer = |(method, path, body): &Asked| {
        let route = SettingsGroup::route(method, path).expect("a route of the group");
        let body = body.as_deref().unwrap_or_default().as_bytes();
        let crypto = FipsCrypto::system();
        let mac = |parts: &[&[u8]]| {
            let mac = crypto.hmac_sha256(VAULT_TOKEN.as_bytes(), &parts.concat());
            hex(&mac.expect("made"))
        };
        let hash = |body: &[u8]| crypto.sha256(body).expect("made");
        let nonce = [7; 32];
        let named = format!("lucid-vault-request-v1\0{method}\0{path}\0");
        let proof = mac(&[named.as_bytes(), &nonce, &hash(body)]);
        let asked = super::Asked {
            method,
            path,
            vault_nonce: Some(&hex(&nonce)),
            vault_auth: Some(&proof),
            body,
        };
        let (status, text, signed) = match group.answer(route, &asked) {
            Answer::Json(body) => (200, body, None),
            Answer::Status(status, body) => (status.as_u16().into(), body.into_bytes(), None),
            Answer::Vault(status, body, signed) => (status.as_u16().into(), body, signed),
        };
        let signed = match signed {
            None => "no",
            Some(signed) if signed == mac(&[&nonce, &hash(&text)]) => "right",
            Some(_) => "wrong",
        };
        let text = lucid.neutral(std::str::from_utf8(&text).expect("UTF-8"));
        let text = format!("{text} signed: {signed}");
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
        (
            ".omp/voice_endpoints/a.json".to_owned(),
            endpoint("a", 5).to_string(),
        ),
        (".omp/voice_endpoints/b.txt".to_owned(), "no".to_owned()),
        (
            ".omp/voice_endpoints/c.json".to_owned(),
            "{broken".to_owned(),
        ),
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
            ..Begin::default()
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

#[test]
fn servers_and_agents() {
    let (mcp, agents) = ("/api/mcp", "/api/agents");
    let requests = [
        get(mcp),
        post(
            mcp,
            &json!({ "name": " Wiki ", "url": " https://w.example/mcp ", "transport": "sse", "token": " made-up-token " }),
        ),
        post(mcp, &json!({ "id": "b", "url": 5, "enabled": false })),
        post(mcp, &json!({ "id": "b", "name": "B", "token": "abc" })),
        post(mcp, &json!({ "id": "b", "name": "B" })),
        post("/api/mcp/toggle", &json!({ "id": "b", "enabled": 1 })),
        post("/api/mcp/toggle", &json!({ "id": "nobody" })),
        get(mcp),
        post("/api/mcp/remove", &json!({ "id": "b" })),
        post("/api/mcp/remove", &json!({})),
        get(agents),
        post(
            agents,
            &json!({ "name": " Her ", "kind": "hermes", "command": " run ", "args": " a  b\tc ", "cwd": "/w", "permissionPolicy": "allow", "remoteUrl": "ws://x" }),
        ),
        post(
            agents,
            &json!({ "id": "x", "kind": "else", "command": "c", "args": ["1", 2, null], "enabled": false }),
        ),
        post(agents, &json!({ "id": "x", "name": "X" })),
        post(
            "/api/agents/toggle",
            &json!({ "id": "x", "enabled": false }),
        ),
        get(agents),
        post("/api/agents/remove", &json!({ "id": "x" })),
        post("/api/agents/remove", &json!({ "id": "nobody" })),
        get(agents),
    ];
    let token = "made-up-old-token";
    let settings = json!({ "mcpServers": [{ "id": "old", "name": "Old", "transport": "http", "url": "https://o.example", "token": token, "enabled": true }] });
    let agents = json!({ "agents": [{ "id": "o", "name": "O", "kind": "acp", "command": "c", "args": [], "enabled": true }] });
    let files = vec![(".omp/lucid-agents.json".to_owned(), agents.to_string())];
    same(&Begin::default(), &requests);
    same(
        &Begin {
            settings,
            files,
            ..Begin::default()
        },
        &requests,
    );
}

#[test]
fn the_picture_behind_the_chat() {
    let path = "/api/chat-bg";
    let requests = [
        get(path),
        post(path, &json!({ "mode": "ambient" })),
        post(
            path,
            &json!({ "image": "data:image/png;base64,AA==", "mode": "ambient", "opacity": 0.5 }),
        ),
        post(path, &json!({ "opacity": 7 })),
        post(path, &json!({ "opacity": null, "mode": 5, "image": 5 })),
        post(
            path,
            &json!({ "mode": "flashlight", "image": "i".repeat(12 * 1024 * 1024 + 1) }),
        ),
        post(path, &json!({ "image": "" })),
        ("POST", path, Some("null".to_owned())),
    ];
    same(&Begin::default(), &requests);
}

fn provider(id: &str, url: &str) -> Value {
    json!({ "id": id, "name": format!(" {id} "), "ompProvider": id, "baseUrl": url, "api": "openai-completions", "authKind": "none", "zone": "internal", "models": [{ "id": "m", "name": " ", "contextWindow": 32000, "reasoning": false, "supportsTools": false, "extra": 1 }], "createdAt": 5, "updatedAt": 6, "apiKey": "made-up" })
}

#[test]
fn models_the_user_serves() {
    let path = "/api/local-providers";
    let add = |provider: Value| post(path, &json!({ "provider": provider }));
    let with = |changes: Value| {
        let mut out = provider("p", "http://10.0.0.1:8000/v1");
        for (key, value) in changes.as_object().expect("changes") {
            out[key] = value.clone();
        }
        add(out)
    };
    let keyed =
        json!({ "authKind": "bearer", "vaultRef": "BOX_KEY", "baseUrl": "https://a.example/v1" });
    let moved =
        json!({ "authKind": "bearer", "vaultRef": "BOX_KEY", "baseUrl": "https://b.example/v1" });
    let confirm = |origin: &str, vault_ref: &str| {
        let mut out = provider("p", "https://b.example/v1");
        out["authKind"] = json!("bearer");
        out["vaultRef"] = json!("BOX_KEY");
        post(
            path,
            &json!({ "provider": out, "confirmOrigin": origin, "confirmVaultRef": vault_ref }),
        )
    };
    let requests = [
        get(path),
        with(json!({})),
        with(
            json!({ "enabled": false, "enclave": true, "models": [{ "id": "g", "compat": { "thinkingFormat": "qwen", "x": 1 }, "reasoning": true, "vision": true, "maxTokens": 9 }] }),
        ),
        with(json!({ "enclave": true, "zone": "external" })),
        with(json!({ "enclave": "yes" })),
        with(json!({ "ompProvider": "openai" })),
        with(json!({ "ompProvider": "asksage-x" })),
        with(json!({ "models": [] })),
        with(json!({ "models": [{ "id": "m", "contextWindow": 1.5 }] })),
        with(json!({ "models": [{ "id": "m", "contextWindow": null }] })),
        with(json!({ "models": [{ "id": "m" }, { "id": "m" }] })),
        with(json!({ "authKind": "x" })),
        with(json!({ "api": "x" })),
        with(json!({ "zone": "x" })),
        with(json!({ "name": "" })),
        with(json!({ "name": 5 })),
        with(json!({ "headerName": null, "name": "sk-ant-REDACTED" })),
        post(path, &json!({})),
        with(keyed),
        with(moved),
        confirm("https://c.example", "BOX_KEY"),
        confirm("https://b.example", "BOX"),
        confirm("https://b.example", "BOX_KEY"),
        with(json!({ "authKind": "bearer", "vaultRef": "lpkey_p" })),
        with(json!({})),
        add(provider("q", "http://127.0.0.1:1/")),
        post(
            "/api/local-providers/enable",
            &json!({ "id": "q", "enabled": 0 }),
        ),
        post("/api/local-providers/enable", &json!({ "id": 5 })),
        post("/api/local-providers/delete", &json!({ "id": "p" })),
        post("/api/local-providers/delete", &json!({})),
        get(path),
    ];
    same(&Begin::default(), &requests);
}

fn served(id: &str) -> Value {
    json!({ "kind": "lucid-model-endpoint", "version": 1, "id": id, "label": "Box", "baseUrl": "http://127.0.0.1:8000/v1/", "auth": { "kind": "none" }, "models": [{ "id": "glm-5.3-flash", "contextWindow": 1000 }, { "id": "x/y", "reasoning": true, "supportsTools": true }] })
}

#[test]
#[expect(clippy::too_many_lines, reason = "a list of files and requests")]
fn endpoints_another_program_offers() {
    let with = |id: &str, changes: Value| {
        let mut out = served(id);
        for (key, value) in changes.as_object().expect("changes") {
            out[key] = value.clone();
        }
        out
    };
    let key = json!({ "kind": "bearer", "credentialName": "BOX_KEY" });
    let cases = [
        ("a-open", json!({})),
        (
            "b-key",
            json!({ "baseUrl": "https://api.example:8443/v1", "auth": key, "zone": "internal", "label": "  Key box ", "engine": "vllm", "transport": { "kind": "ssh-forward", "command": "ssh", "note": "a\u{202e}b" }, "exportedAt": 5.0, "source": "s".repeat(90) }),
        ),
        (
            "c-lan",
            json!({ "baseUrl": "http://192.168.1.4:1/v1", "zone": "external", "models": [{ "id": "qwen3.8-27b", "reasoning": false }, { "id": "z", "compat": { "thinkingFormat": "zai" } }] }),
        ),
        (
            "d-head",
            json!({ "baseUrl": "https://[fd00::1]/v1", "auth": { "kind": "apikey", "credentialName": "BOX_KEY", "headerName": "x-key" } }),
        ),
        ("e1", json!({ "auth": key, "baseUrl": "http://10.0.0.1" })),
        ("e2", json!({ "auth": { "kind": "bearer" } })),
        (
            "e3",
            json!({ "auth": { "kind": "bearer", "credentialName": "sk-made-up" } }),
        ),
        (
            "e4",
            json!({ "auth": { "kind": "apikey", "credentialName": "BOX_KEY", "headerName": "a b" } }),
        ),
        ("e5", json!({ "accessToken": 1 })),
        (
            "e6",
            json!({ "models": [{ "id": "m", "deep": { "clientSecret": 1 } }] }),
        ),
        ("e7", json!({ "maxTokens": 1, "version": 2 })),
        ("e8", json!({ "baseUrl": "ftp://x" })),
        ("e9", json!({ "baseUrl": "http://u:p@h/" })),
        ("f1", json!({ "baseUrl": "no url \u{7}" })),
        ("f2", json!({ "label": "a\u{200b}" })),
        ("f3", json!({ "api": ["x", null, 1.0] })),
        ("f4", json!({ "zone": "moon" })),
        ("f5", json!({ "models": [{ "id": "a,b" }] })),
        ("f6", json!({ "models": [] })),
        ("f7", json!({ "auth": [] })),
        (
            "f8",
            json!({ "baseUrl": "http://169.254.1.1/", "models": [{ "id": "m" }, { "id": "m" }] }),
        ),
        (
            "f9",
            json!({ "baseUrl": "http://localhost", "HTTPToken": 1 }),
        ),
    ];
    let mut files: Vec<_> = cases
        .into_iter()
        .map(|(id, changes)| {
            (
                format!(".omp/model_endpoints/{id}.json"),
                with(id, changes).to_string(),
            )
        })
        .collect();
    files.push((
        ".omp/model_endpoints/other-name.json".to_owned(),
        served("name").to_string(),
    ));
    files.push((
        ".omp/model_endpoints/broken.json".to_owned(),
        "{".to_owned(),
    ));
    files.push((
        ".omp/model_endpoints/large.json".to_owned(),
        " ".repeat(256_001),
    ));
    files.push((".omp/model_endpoints/dir.json/x".to_owned(), String::new()));
    files.push((".omp/model_endpoints/no.txt".to_owned(), String::new()));
    let (all, add) = ("/api/model-endpoints", "/api/model-endpoints/add");
    let yes = |id: &str, origin: &str, vault_ref: &str| {
        post(
            add,
            &json!({ "id": id, "confirmOrigin": origin, "confirmVaultRef": vault_ref }),
        )
    };
    let mut requests = vec![get(all)];
    for id in ["a-open", "a-open", "b-key", "c-lan", "d-head", "nobody"] {
        requests.push(post(add, &json!({ "id": id })));
    }
    requests.extend([
        yes("b-key", "https://api.example", "BOX_KEY"),
        yes("b-key", "https://api.example:8443", "BOX_KEY"),
        yes("d-head", "https://[fd00::1]", "BOX_KEY"),
        post(add, &json!({ "id": 5 })),
        get(all),
        get("/api/local-providers"),
        post(
            "/api/local-providers/enable",
            &json!({ "id": "old", "enabled": false }),
        ),
    ]);
    same(
        &Begin {
            files: files.clone(),
            ..Begin::default()
        },
        &requests,
    );
    // Providers that were added from other versions of these files.
    let mut keyed = provider("old", "https://old.example/v1");
    keyed["ompProvider"] = json!("b_key");
    keyed["vaultRef"] = json!("OLD_KEY");
    let mut open = provider("old2", "http://127.0.0.1:8000/v1");
    open["ompProvider"] = json!("a_open");
    open["enclave"] = json!(true);
    open["vaultRef"] = json!("OLD_KEY");
    let same_url = provider("old3", "HTTP://192.168.1.4:1/v1/");
    let settings = json!({ "localProviders": [keyed, open, same_url] });
    same(
        &Begin {
            settings,
            files,
            ..Begin::default()
        },
        &requests,
    );
}

#[test]
fn secrets_of_the_vault() {
    let (list, put) = ("/api/vault/list", "/api/vault/put");
    let (rotate, delete) = ("/api/vault/rotate", "/api/vault/delete");
    let secret = "made-up-secret-1234";
    let given = |more: Value| {
        let mut out = json!({ "value": secret, "kind": "pat" });
        for (key, value) in more.as_object().expect("members") {
            out[key] = value.clone();
        }
        post(put, &out)
    };
    let requests = [
        get(list),
        post(list, &json!({})),
        get(put),
        given(json!({})),
        given(json!({ "value": "", "label": "a" })),
        given(json!({ "kind": "x", "label": "a" })),
        given(json!({ "envName": "1A" })),
        given(json!({ "envName": " BOX_KEY ", "label": " Box " })),
        given(json!({ "envName": "BOX_KEY", "value": "another-made-up-one" })),
        given(json!({ "envName": "WS_KEY", "workspace": "/no/such/folder" })),
        given(json!({ "envName": "WS_KEY", "workspace": "/tmp" })),
        given(json!({ "label": " My  Key! \u{e9}\u{212a}x " })),
        given(json!({ "label": "my key", "expiresAt": 1.5, "rotationIntervalDays": 30 })),
        given(json!({ "label": "My Key" })),
        given(json!({ "label": "\u{1f980}", "value": "short" })),
        given(json!({ "label": "a".repeat(80) })),
        given(json!({ "ref": "bad ref" })),
        given(json!({ "ref": "cred_x", "label": 5, "expiresAt": "5" })),
        ("POST", put, Some("[1]".to_owned())),
        ("POST", put, Some("{".to_owned())),
        get(rotate),
        post(
            rotate,
            &json!({ "ref": "cred_x", "value": "new-made-up-one", "expiresAt": 7 }),
        ),
        post(rotate, &json!({ "ref": "cred_x" })),
        post(rotate, &json!({ "ref": "nobody", "value": "v" })),
        post(rotate, &json!({ "ref": "bad ref", "value": "v" })),
        get(list),
        get(delete),
        post(delete, &json!({ "ref": "cred_x" })),
        post(delete, &json!({ "ref": "cred_x" })),
        post(delete, &json!({ "ref": "" })),
        get(list),
        get("/api/settings"),
    ];
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    same(&begin, &requests);
    same(&Begin::default(), &requests[..12]);
}

#[test]
fn what_the_starting_program_asks_of_the_vault() {
    let at = |what: &str| -> &'static str {
        let all = [
            "status", "list", "store", "rotate", "delete", "import", "shutdown",
        ];
        let at = all.iter().position(|w| *w == what).expect("known");
        [
            "/api/vault/main/status",
            "/api/vault/main/list",
            "/api/vault/main/store",
            "/api/vault/main/rotate",
            "/api/vault/main/delete",
            "/api/vault/main/import",
            "/api/vault/main/shutdown",
        ][at]
    };
    let legacy = |value: &str, meta: Value| {
        post(
            at("import"),
            &json!({ "ref": "old", "value": value, "meta": meta }),
        )
    };
    let requests = [
        get(at("status")),
        post(at("status"), &json!({})),
        get(at("store")),
        post(at("store"), &json!({})),
        post(
            at("store"),
            &json!({ "secret": "made-up-secret-1234", "label": " Git ", "kind": "pat", "host": "GIT.example" }),
        ),
        post(
            at("store"),
            &json!({ "secret": "made-up", "ref": "a", "kind": "x", "expiresAt": 5, "rotationIntervalDays": 3 }),
        ),
        post(at("store"), &json!({ "secret": "made-up", "ref": "key:A" })),
        post(
            at("rotate"),
            &json!({ "ref": "a", "secret": "made-up-secret-5678" }),
        ),
        post(at("rotate"), &json!({ "ref": "a" })),
        post(at("rotate"), &json!({ "ref": "b", "secret": "s" })),
        post(at("rotate"), &json!({ "ref": "key:A", "secret": "s" })),
        legacy(
            "one",
            json!({ "kind": "basic", "label": " L ", "createdAt": 5, "rotatedAt": 9 }),
        ),
        legacy("one", json!({})),
        legacy("two", json!({ "rotatedAt": 10 })),
        legacy("three", json!({ "rotatedAt": 9 })),
        legacy("", json!({})),
        get(at("list")),
        post(at("delete"), &json!({ "ref": "a" })),
        post(at("delete"), &json!({ "ref": "a" })),
        post(at("delete"), &json!({ "ref": "key:A" })),
        post(at("shutdown"), &json!({})),
        get(at("shutdown")),
        get(at("list")),
        get("/api/vault/list"),
    ];
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    same(&begin, &requests);
}

#[test]
fn a_backup_opens_on_either_side() {
    let (backup, restore) = ("/api/vault/backup", "/api/vault/restore");
    let passphrase = "a made-up passphrase";
    let entries = [("secret:a", "made-up-1"), ("key:BOX_KEY", "made-up-2")];
    let begin = Begin {
        vault: true,
        ..Begin::default()
    };
    let mut requests: Vec<_> = entries
        .map(|(name, value)| {
            post(
                "/api/vault/put",
                &json!({ "ref": name, "value": value, "kind": "pat", "label": "l" }),
            )
        })
        .to_vec();
    requests.push(post(backup, &json!({ "passphrase": passphrase })));
    let file = |seen: Vec<Seen>| {
        let (status, text, _) = seen.last().expect("an answer");
        assert_eq!(*status, 200, "{text}");
        let body = text.split(" signed: ").next().expect("a body");
        let body: Value = serde_json::from_str(body).expect("JSON");
        assert_eq!(body["data"]["count"], 2);
        let name = body["data"]["filename"].as_str().expect("a name");
        assert!(
            name.starts_with("lucid-vault-20") && name.ends_with(".lucidvault"),
            "{name}"
        );
        body["data"]["file"].as_str().expect("a file").to_owned()
    };
    let (theirs, ours) = (
        file(typescript(&begin, &requests)),
        file(rust(&begin, &requests)),
    );
    let shape = |file: &str| {
        let digits = Regex::new(r#""[A-Za-z0-9+/=]{16,}"|[0-9]{13}"#).expect("a valid pattern");
        digits.replace_all(file, "x").into_owned()
    };
    assert_eq!(shape(&theirs), shape(&ours));
    let open = |file: &Value| post(restore, &json!({ "passphrase": passphrase, "file": file }));
    let theirs_open: Value = serde_json::from_str(&theirs).expect("JSON");
    let requests = [
        get(backup),
        post(backup, &json!([])),
        post(backup, &json!({ "passphrase": "" })),
        post(backup, &json!({ "passphrase": "short" })),
        post(restore, &json!({ "passphrase": passphrase })),
        post(
            restore,
            &json!({ "passphrase": "the wrong passphrase", "file": ours }),
        ),
        open(&json!("{}")),
        open(&json!("no JSON")),
        open(&json!([])),
        open(&json!(5)),
        open(&json!(ours)),
        open(&json!(ours)),
        open(&theirs_open),
        get("/api/vault/list"),
        post("/api/vault/delete", &json!({ "ref": "secret:a" })),
        open(&theirs_open),
        get("/api/vault/list"),
    ];
    same(&begin, &requests);
}

#[test]
fn the_env_file_of_the_workspace() {
    let at = |what: &str| -> &'static str {
        match what {
            "scan" => "/api/vault/env/scan",
            "import" => "/api/vault/env/import",
            "fill" => "/api/vault/env/materialize",
            _ => "/api/vault/env/unmaterialize",
        }
    };
    let text = "# mine\nBOX_KEY=\"made up 1\"\nexport OPENAI_API_KEY=sk-made-up-key-0001\nPATH=/x\nEMPTY=\nbad line\nBOX_KEY=again\n";
    let begin = |settings: Value| Begin {
        settings,
        files: vec![
            ("work/.env".to_owned(), text.to_owned()),
            (
                "work/.env.local".to_owned(),
                "LOCAL_ONE=made-up-2\n".to_owned(),
            ),
        ],
        vault: true,
        ..Begin::default()
    };
    let requests = [
        get(at("scan")),
        post(at("scan"), &json!({})),
        post(at("scan"), &json!({ "file": ".env.none" })),
        post(at("scan"), &json!({ "file": "../x" })),
        post(at("fill"), &json!({})),
        post(at("import"), &json!({ "names": ["BOX_KEY", 5, "NOBODY"] })),
        post(
            at("import"),
            &json!({ "file": ".env.local", "blank": true, "gitignore": true }),
        ),
        post(
            at("import"),
            &json!({ "confirmReplace": ["OPENAI_API_KEY"], "blank": 1 }),
        ),
        post(at("scan"), &json!({})),
        post(at("scan"), &json!({ "file": ".env.local" })),
        post(at("fill"), &json!({ "file": ".env.local", "minutes": 2.5 })),
        post(at("blank"), &json!({ "file": ".env.local" })),
        post(at("blank"), &json!({ "file": ".env.local" })),
        get("/api/vault/list"),
    ];
    let folder = json!({ "workspace": "HOME/work" });
    same(&begin(folder), &requests);
}

#[test]
fn stores_of_the_organization() {
    let all = "/api/vault/destinations";
    let old = json!({ "id": "dest-1", "name": "Old", "kind": "azure-kv", "config": { "vaultUrl": "https://x.vault.azure.net" }, "autoBackup": true, "addedAt": 5 });
    let requests = [
        get(all),
        post(all, &json!({})),
        get("/api/vault/push"),
        post("/api/vault/destinations/save", &json!({ "name": "A" })),
        post(
            "/api/vault/destinations/auto-backup",
            &json!({ "id": "dest-1" }),
        ),
        post("/api/vault/destinations/check", &json!({ "id": "dest-1" })),
        post("/api/vault/destinations/list", &json!({ "id": "dest-1" })),
        post("/api/vault/push", &json!({ "id": "dest-1" })),
        post("/api/vault/pull", &json!({ "id": "dest-1", "refs": [] })),
        post("/api/vault/destinations/remove", &json!({ "id": "nobody" })),
        get(all),
        post("/api/vault/destinations/remove", &json!({ "id": "dest-1" })),
        get(all),
    ];
    let settings = json!({ "vaultDestinations": [old] });
    same(
        &Begin {
            settings,
            vault: true,
            ..Begin::default()
        },
        &requests,
    );
    same(&Begin::default(), &requests);
}

#[test]
fn the_gateway_of_the_organization() {
    let path = "/api/asksage";
    let requests = [
        get(path),
        post(path, &json!({})),
        post(path, &json!([])),
        ("POST", path, Some("null".to_owned())),
        post(
            path,
            &json!({ "baseUrl": "https://gov.example/server//", "limit": 5.5, "only": 1 }),
        ),
        post(path, &json!({ "limit": 1e21, "only": true })),
        post(
            path,
            &json!({ "limit": -5, "datasets": ["a", 5, null], "queryModel": "m", "persona": "p" }),
        ),
        post(
            path,
            &json!({ "limit": 0.4, "datasets": null, "queryModel": null }),
        ),
        get("/api/judgment"),
        post(
            path,
            &json!({ "baseUrl": "", "datasets": [], "queryModel": "", "persona": "", "only": false, "limit": 0 }),
        ),
        get("/api/judgment"),
        post("/api/ratelimits", &json!({ "enabled": 1 })),
        post("/api/ratelimits", &json!({})),
        post("/api/ratelimits", &json!([])),
    ];
    let begin = Begin {
        settings: json!({ "keys": { "TYPESAFE_API_KEY": "made-up" }, "asksageBaseUrl": "" }),
        env: vec![("ASKSAGE_API_KEY", "made-up")],
        ..Begin::default()
    };
    same(&begin, &requests);
    // Without a change the original writes an empty file where there was none.
    same(&Begin::default(), &requests[4..]);
}

#[test]
fn a_stored_key_goes_to_a_new_host_after_a_yes() {
    let path = "/api/embeddings-config";
    let config = |url: &str, key: &str, kind: &str| json!({ "baseUrl": url, "model": "m", "dim": 5, "authKind": kind, "vaultRef": key });
    let given = |config: &Value| post(path, &json!({ "config": config }));
    let yes = |config: &Value, origin: &str, key: &str| {
        post(
            path,
            &json!({ "config": config, "confirmOrigin": origin, "confirmVaultRef": key }),
        )
    };
    let put = |name: &str| {
        post(
            "/api/vault/put",
            &json!({ "ref": name, "value": "made-up", "kind": "apikey" }),
        )
    };
    let first = config("https://a.example/v1", "search", "bearer");
    let moved = config("https://b.example/v1", "search", "bearer");
    let requests = [
        // Nothing is stored under the name yet.
        given(&first),
        put("search"),
        put("other"),
        given(&config("https://a.example/v2", "search", "apikey")),
        given(&moved),
        get(path),
        yes(&moved, "https://a.example", "search"),
        yes(&moved, "https://b.example", "other"),
        yes(&moved, "https://b.example", "search"),
        given(&moved),
        given(&config("https://b.example/v1", "other", "bearer")),
        // Without a key there is nothing to ask.
        given(&config("https://c.example/v1", "search", "none")),
        given(&config("https://c.example/v1", "search", "bearer")),
        given(&config("no address", "search", "bearer")),
        given(&Value::Null),
        given(&config("https://own.example/v1", "lpkey_own", "bearer")),
    ];
    let own = json!({ "id": "own", "name": "Own", "ompProvider": "own", "baseUrl": "https://else.example/v1", "api": "openai-completions", "authKind": "bearer", "vaultRef": "lpkey_own", "zone": "external", "enabled": true, "models": [] });
    let begin = Begin {
        settings: json!({ "localProviders": [own] }),
        vault: true,
        ..Begin::default()
    };
    same(&begin, &requests);
}

#[test]
fn a_key_store_that_refuses() {
    let server = json!({ "id": "mcp-1", "name": "one", "url": "https://one.example", "transport": "http", "enabled": true, "token": "made-up" });
    let begin = Begin {
        settings: json!({ "keys": { "ASKSAGE_API_KEY": "made-up" }, "mcpServers": [server] }),
        vault: true,
        refuses: true,
        ..Begin::default()
    };
    // What is no secret is saved, and the secrets of the file stay where they are.
    let requests = [
        get("/api/vault/list"),
        post("/api/asksage", &json!({ "limit": 5 })),
        post("/api/ratelimits", &json!({ "enabled": true })),
        get("/api/mcp"),
    ];
    same(&begin, &requests);
    // A new secret is not saved: not in the vault, not as text.
    let lucid = Lucid::new(&begin);
    let (group, _) = lucid.group(&begin);
    let before = fs::read(lucid.settings()).expect("there");
    let new = json!({ "name": "two", "url": "https://two.example", "transport": "http", "token": "made-up-new" });
    let answer = super::tests::ask(&group, "POST", "/api/mcp", &new);
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().expect("a reason");
    assert!(error.contains("Nothing was saved"), "{error}");
    assert_eq!(fs::read(lucid.settings()).expect("there"), before);
}

#[test]
fn the_endpoint_for_searches_by_meaning() {
    let path = "/api/embeddings-config";
    let given = |config: Value| post(path, &json!({ "config": config }));
    let base = "http://localhost:11434/v1";
    let requests = [
        get(path),
        post(path, &json!({})),
        given(json!("text")),
        given(json!({ "baseUrl": " ", "model": "m" })),
        given(json!({ "baseUrl": base, "model": 5 })),
        given(json!({ "baseUrl": format!(" {base} "), "model": " m ", "dim": "768.9" })),
        given(
            json!({ "baseUrl": "https://out.example/v1", "model": "m", "dim": -5, "enabled": 0 }),
        ),
        post("/api/asksage", &json!({ "only": true })),
        get(path),
        given(json!({ "baseUrl": "http://gpu.lan/v1", "model": "m", "dim": 1 })),
        given(json!({ "baseUrl": "http://off.lan/v1", "model": "m", "dim": 1 })),
        post("/api/asksage", &json!({ "only": false })),
        given(json!({ "baseUrl": base, "model": "m", "enabled": false })),
        given(
            json!({ "baseUrl": base, "model": "m", "authKind": "x", "headerName": 5, "vaultRef": "r" }),
        ),
        given(
            json!({ "baseUrl": base, "model": "m", "authKind": "apikey", "headerName": "api-key", "vaultRef": "none" }),
        ),
        given(Value::Null),
        given(Value::Null),
    ];
    let host = |url: &str, enabled: bool| json!({ "id": "x", "ompProvider": "x", "enabled": enabled, "enclave": true, "baseUrl": url });
    let begin = Begin {
        settings: json!({ "localProviders": [host("http://gpu.lan:8000/v1", true), host("http://off.lan/v1", false)] }),
        ..Begin::default()
    };
    same(&begin, &requests);
    let begin = Begin {
        env: vec![("LUCID_EMBEDDINGS_KEY", "made-up")],
        policy: Some(json!({ "models": { "asksageOnly": true } })),
        ..begin
    };
    same(&begin, &requests);
}
