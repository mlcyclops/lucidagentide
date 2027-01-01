// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `workspace` behind the front door, compared with `desktop/workspace.ts`, `workspace_setup.ts`,
//! `repo_probe.ts` and `settings_store.ts` run by bun on the same inputs. The engine is a small stand-in; clones go to
//! a folder of this test or to a server of its own on this machine. Every token is made up.

#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use common::{Conn, Door, Folder, SmallEngine, door_with, limit_run, prove, repo, who};
use lucid_engine::engine::{Engine, EngineState};
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_engine::settings::{self, SettingsGroup};
use lucid_engine::settings_link::SettingsLink;
use lucid_engine::workspace::Workspace;
use lucid_engine::workspaces::Workspaces;
use lucid_policy::managed_config::PolicySources;
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use lucid_vault::vault_store::VaultPut;
use lucid_vault::vault_types::{VaultKind, VaultSource};
use serde_json::{Value, json};
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";
const INTERNAL: &str = "internal-internal-internal";

/// Runs the TypeScript functions behind the routes, one after the other.
const TYPESCRIPT: &str = r#"
const ws = await import("./desktop/workspace.ts");
const setup = await import("./desktop/workspace_setup.ts");
const probe = await import("./desktop/repo_probe.ts");
const store = await import("./desktop/settings_store.ts");
const { ops } = await Bun.stdin.json();
const out = [];
for (const [op, ...a] of ops) {
  if (op === "set") { ws.setWorkspace(a[0]); out.push(ws.workspaceInfo()); }
  else if (op === "info") out.push(ws.workspaceInfo());
  else if (op === "remove") out.push(ws.removeRecentWorkspace(a[0]));
  else if (op === "profile") out.push(setup.profileWorkspace(ws.currentWorkspace()));
  else if (op === "scaffold") out.push(setup.scaffoldAgentsFramework(a[0], a[1]));
  else if (op === "mode") { store.setSessionMode(a[0], a[1]); out.push({ id: a[0], mode: store.sessionMode(a[0]) }); }
  else if (op === "choices") {
    const s = store.load();
    const cur = ws.currentWorkspace();
    const seeds = [{ path: cur, source: "workspace" }, ...a[0].map((path) => ({ path, source: "lane" })),
      ...(s.recentWorkspaces ?? []).map((path) => ({ path, source: "recent" })), ...(s.reportRepos ?? []).map((path) => ({ path, source: "report" }))];
    out.push(await probe.localRepoChoices(seeds, [{ dir: cur, source: "nearby" }, { dir: ws.CLONE_ROOT(), source: "clone" }]));
  } else if (op === "clone") {
    const [{ url, pat, patHost, patSaved }] = a;
    let r;
    if (patSaved === true) {
      const use = !!pat && ws.generalTokenHost(url);
      r = await ws.cloneWithToken(url, use ? pat : undefined);
      if (!r.ok && pat && !use) r = { ...r, error: `The saved general token is only for github.com, gitlab.com and Azure DevOps, so it was not sent to this host. Save a token for this host. ${r.error ?? ""}`.trim() };
    } else r = await ws.cloneRepo(url, pat, undefined, patHost);
    out.push(r);
  }
}
console.log(JSON.stringify(out));
"#;

/// A stand-in for a git host over HTTPS: it wants a login, sends `/moved/` elsewhere and knows nothing under `/gone`.
const REMOTE: &str = r#"
const { appendFileSync } = require("node:fs");
const [cert, key, log] = process.argv.slice(1);
const server = Bun.serve({ hostname: "127.0.0.1", port: 0, tls: { cert: Bun.file(cert), key: Bun.file(key) }, fetch(req) {
  const u = new URL(req.url);
  appendFileSync(log, JSON.stringify({ path: u.pathname, auth: req.headers.get("authorization") }) + "\n");
  if (u.pathname.startsWith("/moved/")) return new Response(null, { status: 302, headers: { location: `https://127.0.0.1:${server.port}/elsewhere` } });
  if (u.pathname.startsWith("/gone")) return new Response("no", { status: 404 });
  return new Response("login", { status: 401, headers: { "www-authenticate": "Basic realm=\"t\"" } });
} });
console.log(server.port);
"#;

fn run(command: &mut Command) {
    let out = command.output().expect("runs");
    assert!(
        out.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git(folder: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    git.current_dir(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args);
    run(&mut git);
}

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().expect("a folder")).expect("made");
    std::fs::write(at, text).expect("written");
}

fn text(path: &Path) -> String {
    path.to_str().expect("text").to_owned()
}

/// A checkout with one commit and a remote it pushes to.
fn checkout(at: &Path, remote: &str) {
    std::fs::create_dir_all(at).expect("made");
    git(at, &["init", "-q"]);
    write(&at.join("a.txt"), "a\n");
    git(at, &["add", "."]);
    git(at, &["commit", "-qm", "one"]);
    git(at, &["remote", "add", "origin", remote]);
    git(at, &["config", "branch.main.remote", "origin"]);
    git(at, &["config", "branch.main.merge", "refs/heads/main"]);
}

struct Front {
    door: Door,
    home: PathBuf,
    settings: PathBuf,
    vault: Arc<lucid_vault::vault_store::VaultStore>,
    /// What reached the stand-in engine: the request line, and whether it was marked as lent.
    asked: Arc<Mutex<Vec<(String, bool)>>>,
    _engine: SmallEngine,
    _state: watch::Sender<EngineState>,
    _folder: Folder,
}

/// The front door with this group and `settings`, both owned here, over a home of its own.
async fn front(env: HashMap<String, String>, lanes: Vec<String>) -> Front {
    let folder = Folder::new();
    let home = folder.0.canonicalize().expect("there");
    let settings = home.join("gui.json");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let it = who();
    let (socket, identity) = (home.join("engine.sock"), it.clone());
    let engine = SmallEngine::on_file(&socket, move |mut c: Conn| {
        let (seen, identity) = (Arc::clone(&seen), identity.clone());
        let lanes: Vec<Value> = lanes.iter().map(|cwd| json!({ "cwd": cwd })).collect();
        async move {
            if !prove(&mut c, &identity).await {
                return;
            }
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                let line = head.split(" HTTP/").next().expect("a line").to_owned();
                let marked = head.to_ascii_lowercase().contains("x-lucid-internal:");
                let data = match line.as_str() {
                    "GET /api/session/busy" => json!({ "busy": false, "sessionId": "s-live" }),
                    "GET /api/fleet/status" => json!({ "lanes": lanes }),
                    _ => Value::Null,
                };
                seen.lock().expect("lock poisoned").push((line, marked));
                let body = json!({ "ok": true, "data": data }).to_string();
                c.send(format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ))
                .await;
            }
        }
    });
    let (running, mut lifeline) = Engine::started(&socket, std::process::id(), it);
    tokio::spawn(async move {
        while let Some(yes) = lifeline.asked().await {
            let _ = yes.send(());
        }
    });
    let (state, watched) = watch::channel(EngineState::Up(running));
    let vault = EngineVault::with_store(
        &home.join("vault"),
        Arc::new(FipsCrypto::probe(FipsPolicy::new(None, None, None))),
        Some(Box::new(FileStore(home.join("master.bin")))),
    );
    let calls = InternalCalls::new(watched.clone(), 1, INTERNAL);
    let door_calls = calls.clone();
    let own = Arc::new(SettingsGroup::new(
        settings::Config {
            home: home.clone(),
            settings: settings.clone(),
            before: None,
            vault,
            env: env.clone(),
            workspace: Workspace::new(home.clone(), home.clone(), settings.clone()),
            policy: PolicySources::from_process(),
            ui_token: TOKEN.to_owned(),
            settings_token: "s".repeat(32),
            vault_token: String::new(),
        },
        calls.clone(),
    ));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"workspace":"rust","settings":"rust"}"#)
        .expect("a table");
    let (_, served) = watch::channel(owners.clone());
    let up = watched.borrow().clone();
    let link = SettingsLink::new(watched, &"s".repeat(32), settings.clone())
        .with_own(Arc::clone(&own), served);
    let group = Arc::new(Workspaces::new(
        home.clone(),
        home.clone(),
        settings.clone(),
        link,
        calls,
        own.vault(),
        env,
    ));
    let door = door_with(up, owners, Limits::default(), |door| {
        door.with_internal(door_calls)
            .with_locals(TOKEN.to_owned(), vec![group])
    })
    .await;
    Front {
        door,
        home,
        settings,
        vault: own.vault(),
        asked,
        _engine: engine,
        _state: state,
        _folder: folder,
    }
}

/// The key store of the tests.
struct FileStore(PathBuf);

impl lucid_vault::engine_vault::OsKeyStore for FileStore {
    fn kind(&self) -> lucid_vault::engine_vault::VaultBackendKind {
        lucid_vault::engine_vault::VaultBackendKind::Dpapi
    }

    fn read(&self) -> lucid_vault::engine_vault::MasterRead {
        use lucid_vault::engine_vault::MasterMiss;
        let bytes = std::fs::read(&self.0).map_err(|_| MasterMiss::Absent)?;
        <[u8; 32]>::try_from(&bytes[..])
            .map(lucid_vault::engine_vault::VaultKey::from)
            .map_err(|_| MasterMiss::Unreadable("length".into()))
    }

    fn create(&self, key: &lucid_vault::engine_vault::VaultKey) -> bool {
        std::fs::write(&self.0, key.expose()).is_ok()
    }
}

impl Front {
    async fn send(&self, method: &str, target: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
        let addr = self.door.addr;
        let (status, _, body) = Conn::open(addr)
            .await
            .ask(format!(
                "{method} {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ))
            .await;
        (status, body)
    }

    async fn json(&self, method: &str, target: &str, body: &Value) -> Value {
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let (status, answer) = self.send(method, target, TOKEN, &body).await;
        assert_eq!(status, 200, "{method} {target}");
        serde_json::from_slice(&answer).expect("JSON")
    }

    fn settings(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.settings).expect("read")).expect("JSON")
    }

    fn lines(&self) -> Vec<(String, bool)> {
        self.asked.lock().expect("lock poisoned").clone()
    }
}

/// The TypeScript functions with `home` as the user's folder and `settings` as the settings file, and nothing else of
/// this process's environment.
fn typescript(
    home: &Path,
    settings: &Path,
    env: &HashMap<String, String>,
    ops: &Value,
) -> Vec<Value> {
    use std::io::Write as _;
    limit_run();
    let mut child = Command::new("bun")
        .args(["-e", TYPESCRIPT])
        .current_dir(repo())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").expect("a path"))
        .env("HOME", home)
        .env("LUCID_GUI_SETTINGS_FILE", settings)
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is on PATH");
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(json!({ "ops": ops }).to_string().as_bytes())
        .expect("bun reads its input");
    let out = child.wait_with_output().expect("bun ends");
    assert!(out.status.success(), "bun failed: {}", out.status);
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
}

/// `value` with every `from` in its texts written as `to`.
fn moved(value: &Value, from: &str, to: &str) -> Value {
    serde_json::from_str(&value.to_string().replace(from, to)).expect("JSON")
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one sequence of requests, compared as a whole"
)]
async fn workspace_and_session_mode_answers_are_those_of_typescript() {
    let front = front(HashMap::new(), Vec::new()).await;
    let home = front.home.clone();
    let [app, empty, notes] = ["app", "empty", "notes"].map(|n| home.join("work").join(n));
    checkout(&app, "https://github.com/o/app.git");
    std::fs::create_dir_all(&empty).expect("made");
    write(&notes.join("README.md"), "notes\n");
    let start = json!({ "workspace": text(&empty), "recentWorkspaces": [text(&empty), "/missing/x", text(&notes)] });
    write(&front.settings, &start.to_string());
    let theirs_file = home.join("theirs.json");
    write(&theirs_file, &start.to_string());

    let mut answers = Vec::new();
    for path in [
        text(&app),
        "/missing/dir".to_owned(),
        String::new(),
        text(&notes),
    ] {
        answers.push(
            front
                .json("POST", "/api/workspace", &json!({ "path": path }))
                .await["data"]
                .clone(),
        );
    }
    answers.push(front.json("GET", "/api/workspace", &Value::Null).await["data"].clone());
    for path in [text(&empty), "/nothing".to_owned()] {
        answers.push(
            front
                .json(
                    "POST",
                    "/api/workspace/recent-remove",
                    &json!({ "path": path }),
                )
                .await["data"]
                .clone(),
        );
    }
    let profile = front
        .json("GET", "/api/workspace/setup-profile", &Value::Null)
        .await;
    assert_eq!(profile["data"]["asked"], false);
    let mut profile = profile["data"].clone();
    profile.as_object_mut().expect("an object").remove("asked");
    answers.push(profile);
    for (id, mode) in [
        ("a", "search"),
        ("b", "other"),
        ("c", "search"),
        ("a", "search"),
    ] {
        answers.push(
            front
                .json(
                    "POST",
                    "/api/session-mode",
                    &json!({ "id": id, "mode": mode }),
                )
                .await["data"]
                .clone(),
        );
    }
    let ops = json!([
        ["set", app],
        ["set", "/missing/dir"],
        ["set", ""],
        ["set", notes],
        ["info"],
        ["remove", empty],
        ["remove", "/nothing"],
        ["profile"],
        ["mode", "a", "search"],
        ["mode", "b", "cui"],
        ["mode", "c", "search"],
        ["mode", "a", "search"],
    ]);
    let theirs = typescript(&home, &theirs_file, &HashMap::new(), &ops);
    assert_eq!(answers, theirs);
    let (ours, theirs) = (
        front.settings(),
        serde_json::from_str::<Value>(&std::fs::read_to_string(&theirs_file).expect("read"))
            .expect("JSON"),
    );
    for key in ["workspace", "recentWorkspaces", "sessionModes"] {
        assert_eq!(ours[key].to_string(), theirs[key].to_string(), "{key}");
    }

    // The session Main is on, when the request names none.
    let live = front
        .json("POST", "/api/session-mode", &json!({ "mode": "search" }))
        .await;
    assert_eq!(live["data"], json!({ "id": "s-live", "mode": "search" }));
    for (query, mode) in [
        ("?id=a", "search"),
        ("?id=b", "cui"),
        ("", "search"),
        ("?id=__proto__", "cui"),
    ] {
        let got = front
            .json("GET", &format!("/api/session-mode{query}"), &Value::Null)
            .await;
        assert_eq!(got["data"]["mode"], mode, "{query}");
    }
    // The engine was told of every switch, also of one to a folder that is not there.
    let changed = front
        .lines()
        .iter()
        .filter(|(l, _)| l == "POST /internal/workspace/changed")
        .count();
    assert_eq!(changed, 4);

    // A file is no workspace, in either engine.
    let readme = notes.join("README.md");
    let before = front.settings()["workspace"].clone();
    front
        .json("POST", "/api/workspace", &json!({ "path": text(&readme) }))
        .await;
    assert_eq!(front.settings()["workspace"], before);
    typescript(
        &home,
        &theirs_file,
        &HashMap::new(),
        &json!([["set", readme]]),
    );
    let theirs: Value =
        serde_json::from_str(&std::fs::read_to_string(&theirs_file).expect("read")).expect("JSON");
    assert_eq!(theirs["workspace"], before);

    // A body that is no JSON, or `null`, is answered as the engine's thrown handler is.
    for body in ["", "null", "{"] {
        let (status, answer) = front.send("POST", "/api/workspace", TOKEN, body).await;
        assert_eq!(
            (
                status,
                serde_json::from_slice::<Value>(&answer).expect("JSON")
            ),
            (200, json!({ "ok": false, "error": "internal error" })),
            "{body:?}"
        );
    }
    let refused = front
        .json(
            "POST",
            "/api/workspace/agents-init",
            &json!({ "purpose": "game" }),
        )
        .await;
    assert_eq!(refused, json!({ "ok": false, "error": "invalid purpose" }));
    assert_eq!(
        front
            .json("POST", "/api/workspace/setup-dismiss", &json!({}))
            .await,
        json!({ "ok": true, "data": { "asked": true } })
    );
    assert_eq!(
        front
            .json("GET", "/api/workspace/setup-profile", &Value::Null)
            .await["data"]["asked"],
        true
    );
    assert!(front.settings()["workspaceSetupAsked"][text(&notes)].is_u64());
}

/// Every file under `folder`, by its path in it.
fn files(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(dir).expect("listed") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                open.push(path);
            } else {
                let inside = path.strip_prefix(folder).expect("inside").to_path_buf();
                found.push((inside, std::fs::read(&path).expect("read")));
            }
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn the_scaffold_writes_the_bytes_typescript_writes() {
    let front = front(HashMap::new(), Vec::new()).await;
    let home = front.home.clone();
    let theirs_file = home.join("theirs.json");
    for (n, (purpose, scan)) in [
        ("app", true),
        ("docs", false),
        ("analysis", true),
        ("other", false),
        ("app", false),
    ]
    .into_iter()
    .enumerate()
    {
        let [ours, theirs] =
            ["ours", "theirs"].map(|side| home.join(side).join(n.to_string()).join("project"));
        for at in [&ours, &theirs] {
            // The second time over a folder that already has some of the files.
            if n == 4 {
                write(&at.join("AGENTS.md"), "mine\n");
                write(&at.join(".gitignore"), "target/\n");
            }
            write(
                &at.join("package.json"),
                r#"{"name":"p","scripts":{"test":"t","build":"b"},"dependencies":{"react":"1"}}"#,
            );
            write(&at.join("src").join("main.ts"), "x\n");
            write(&at.join("README.md"), "# P\n\nWhat it does.\n");
        }
        front
            .json("POST", "/api/workspace", &json!({ "path": text(&ours) }))
            .await;
        let answer = front
            .json(
                "POST",
                "/api/workspace/agents-init",
                &json!({ "purpose": purpose, "scan": scan }),
            )
            .await;
        let made = typescript(
            &home,
            &theirs_file,
            &HashMap::new(),
            &json!([["scaffold", theirs, { "purpose": purpose, "scan": scan }]]),
        );
        let made = moved(&made[0], &text(&theirs), &text(&ours));
        assert_eq!(answer["data"], made, "{purpose} {scan}");
        assert_eq!(answer["ok"], made["ok"]);
        assert_eq!(files(&ours), files(&theirs), "{purpose} {scan}");
        assert!(front.settings()["workspaceSetupAsked"][text(&ours)].is_u64());
    }
}

#[tokio::test]
async fn repository_choices_are_those_of_typescript() {
    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    let work = root.join("work");
    checkout(&work.join("Beta"), "git@gitlab.com:g/sub/beta.git");
    checkout(&work.join("alpha"), "https://github.com/o/alpha.git");
    checkout(&work.join(".hidden"), "https://github.com/o/hidden.git");
    git(
        &work.join("alpha"),
        &["worktree", "add", "-q", "-b", "side", "../alpha-side"],
    );
    std::fs::create_dir_all(work.join("plain")).expect("made");
    let lane = root.join("lane");
    checkout(&lane, "https://dev.azure.com/org/proj/_git/lane");
    let front = front(
        HashMap::new(),
        vec![
            text(&lane),
            text(&work.join("plain")),
            "relative".to_owned(),
        ],
    )
    .await;
    let home = front.home.clone();
    let cloned = home.join(".omp").join("lucid-workspaces");
    checkout(&cloned.join("got"), "https://example.invalid/x/got.git");
    std::fs::create_dir_all(cloned.join("default")).expect("made");
    let start = json!({
        "workspace": text(&work),
        "recentWorkspaces": [text(&work.join("alpha")), format!("{}/", text(&lane)), text(&root.join("gone")), text(&work.join("alpha").join("a.txt"))],
        "reportRepos": [text(&work.join("plain")), text(&work.join("Beta"))],
    });
    write(&front.settings, &start.to_string());
    let theirs_file = home.join("theirs.json");
    write(&theirs_file, &start.to_string());
    let ours = front.json("GET", "/api/repo/choices", &Value::Null).await;
    let lanes = json!([lane, work.join("plain"), "relative"]);
    let theirs = typescript(
        &home,
        &theirs_file,
        &HashMap::new(),
        &json!([["choices", lanes]]),
    );
    assert_eq!(ours["data"], theirs[0]);
    assert!(ours["data"].as_array().map(Vec::len) >= Some(6), "{ours}");
}

/// The server of [`REMOTE`], with its certificate and its log.
struct Remote {
    server: Child,
    port: u16,
    log: PathBuf,
}

impl Remote {
    fn start(folder: &Path) -> Self {
        let [cert, key, log] = ["cert.pem", "key.pem", "remote.log"].map(|n| folder.join(n));
        run(Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "2",
                "-subj",
                "/CN=127.0.0.1",
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert));
        let mut server = Command::new("bun")
            .args(["-e", REMOTE])
            .args([&cert, &key, &log])
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun is on PATH");
        let mut line = String::new();
        BufReader::new(server.stdout.take().expect("piped"))
            .read_line(&mut line)
            .expect("the port");
        Self {
            server,
            port: line.trim().parse().expect("a port"),
            log,
        }
    }

    /// The logins it was sent, and forgets them.
    fn logins(&self) -> Vec<String> {
        let said = std::fs::read_to_string(&self.log).unwrap_or_default();
        let _ = std::fs::remove_file(&self.log);
        said.lines()
            .filter_map(|l| {
                serde_json::from_str::<Value>(l).expect("JSON")["auth"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect()
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// What git runs with in the clone tests: nobody's configuration, no prompt, the certificate of this test, and
/// `https://git.invalid/` read from `origin`.
fn clone_env(origin: &Path) -> HashMap<String, String> {
    [
        ("PATH", std::env::var("PATH").expect("a path")),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ("GIT_SSL_NO_VERIFY", "true".to_owned()),
        ("GIT_ASKPASS", String::new()),
        ("SSH_ASKPASS", String::new()),
        ("LC_ALL", "C".to_owned()),
        ("GIT_CONFIG_COUNT", "1".to_owned()),
        (
            "GIT_CONFIG_KEY_0",
            format!("url.{}/.insteadOf", text(origin)),
        ),
        ("GIT_CONFIG_VALUE_0", "https://git.invalid/".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

/// A bare repository for each name.
fn origin(at: &Path, names: &[&str]) {
    let source = at.join("source");
    checkout(&source, "https://git.invalid/source.git");
    for name in names {
        git(
            at,
            &[
                "clone",
                "-q",
                "--bare",
                "source",
                &format!("origin/{name}.git"),
            ],
        );
    }
}

#[tokio::test]
async fn clones_and_their_refusals_are_those_of_typescript() {
    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    origin(&root, &["repo", "default", "left"]);
    let remote = Remote::start(&root);
    let at = format!("https://127.0.0.1:{}", remote.port);
    let host = format!("127.0.0.1:{}", remote.port);
    let mut env = clone_env(&root.join("origin"));
    env.insert("LUCID_GIT_PAT".to_owned(), "made-up-general".to_owned());
    let front = front(env.clone(), Vec::new()).await;
    let theirs_home = root.join("theirs");
    let theirs_file = theirs_home.join("gui.json");
    write(&theirs_file, "{}");

    let pat = "made-up-typed";
    let cases = [
        json!({ "url": "" }),
        json!({ "url": "ftp://host.invalid/x" }),
        json!({ "url": "-oProxyCommand=x" }),
        json!({ "url": "git@-host:x/y" }),
        json!({ "url": "https://host.invalid/a b" }),
        json!({ "url": "https://host.invalid/x.git", "pat": pat, "patHost": "other.invalid" }),
        json!({ "url": format!("{at}/a.git"), "pat": pat }),
        json!({ "url": format!("{at}/a.git"), "pat": pat, "patHost": host }),
        json!({ "url": format!("{at}/a.git"), "pat": pat, "patSaved": true }),
        json!({ "url": format!("{at}/a.git"), "patSaved": true }),
        json!({ "url": "ftp://host.invalid/x", "pat": pat, "patSaved": true }),
        json!({ "url": format!("{at}/a.git") }),
        json!({ "url": format!("{at}/gone/b.git") }),
        json!({ "url": format!("{at}/gone/b.git"), "pat": pat, "patHost": host }),
    ];
    for case in cases {
        let ours = front.json("POST", "/api/workspace/clone", &case).await;
        let sent = remote.logins();
        let theirs = typescript(&theirs_home, &theirs_file, &env, &json!([["clone", case]]));
        assert_eq!(remote.logins(), sent, "{case}: the logins sent");
        let error = moved(&theirs[0]["error"], &text(&theirs_home), &text(&front.home));
        assert_eq!(ours["ok"], false, "{case}");
        assert_eq!(ours["data"]["cloned"], false, "{case}");
        assert_eq!(ours["data"]["error"], error, "{case}");
        assert!(!ours.to_string().contains(pat), "{case}");
        assert!(!ours.to_string().contains("made-up-general"), "{case}");
    }

    // A folder that has a repository is used as it is, an empty one is taken.
    let clones = front.home.join(".omp").join("lucid-workspaces");
    std::fs::create_dir_all(clones.join("left")).expect("made");
    for name in ["repo", "left", "repo"] {
        let got = front
            .json(
                "POST",
                "/api/workspace/clone",
                &json!({ "url": format!("https://git.invalid/{name}.git") }),
            )
            .await;
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["data"]["current"], text(&clones.join(name)));
        assert_eq!(got["data"].get("error"), None);
    }
    assert_eq!(front.settings()["workspace"], text(&clones.join("repo")));

    // A folder that holds something and is no repository is never replaced, here or there.
    for home in [&front.home, &theirs_home] {
        write(
            &home
                .join(".omp")
                .join("lucid-workspaces")
                .join("default")
                .join("kept"),
            "x",
        );
    }
    let case = json!({ "url": "https://git.invalid/default.git" });
    let ours = front.json("POST", "/api/workspace/clone", &case).await;
    let theirs = typescript(&theirs_home, &theirs_file, &env, &json!([["clone", case]]));
    assert_eq!(ours["ok"], false, "{ours}");
    assert_eq!(
        ours["data"]["error"],
        moved(&theirs[0]["error"], &text(&theirs_home), &text(&front.home))
    );
    for home in [&front.home, &theirs_home] {
        assert!(
            home.join(".omp")
                .join("lucid-workspaces")
                .join("default")
                .join("kept")
                .exists()
        );
    }
}

#[tokio::test]
async fn two_clones_into_one_folder_both_find_it_whole() {
    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    origin(&root, &["same"]);
    let env = clone_env(&root.join("origin"));
    let front = front(env.clone(), Vec::new()).await;
    let theirs_file = front.home.join("theirs.json");
    let case = json!({ "url": "https://git.invalid/same.git" });
    let (home, ops) = (front.home.clone(), json!([["clone", case]]));
    let theirs = tokio::task::spawn_blocking(move || typescript(&home, &theirs_file, &env, &ops));
    let (a, b, theirs) = tokio::join!(
        front.json("POST", "/api/workspace/clone", &case),
        front.json("POST", "/api/workspace/clone", &case),
        theirs,
    );
    assert_eq!(
        (&a["ok"], &b["ok"]),
        (&json!(true), &json!(true)),
        "{a} {b}"
    );
    assert_eq!(theirs.expect("ran")[0]["ok"], true);
    let got = front
        .home
        .join(".omp")
        .join("lucid-workspaces")
        .join("same");
    git(&got, &["fsck", "--full"]);
    assert!(got.join("a.txt").exists());
    // Both engines locked the folder under one name.
    let locks = std::fs::read_dir(front.home.join(".omp").join("locks")).expect("locks");
    let names: Vec<String> = locks
        .map(|l| {
            l.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|n| n.starts_with("clone-") && Path::new(n).extension() == Some("lock".as_ref()))
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
}

/// A git that, on a clone, logs its environment and does what the file `wrap` beside it says: `cut` (killed in the
/// middle), `intrude` (the user writes into the folder meanwhile), `deny` (it names the address it was given) or
/// `checkout` (it cannot check out).
const WRAPPER: &str = r#"#!/bin/sh
if [ "$1" = clone ]; then
  env >> "$BIN/env.log"
  case "$(cat "$BIN/wrap" 2>/dev/null)" in
    cut) mkdir -p "$3/.git"; : > "$3/.git/HEAD"; kill -9 $$ ;;
    intrude) mkdir -p "$(dirname "$3")/tools"; echo mine > "$(dirname "$3")/tools/mine.txt" ;;
    deny) echo "fatal: could not read Password for '$2'" >&2; exit 128 ;;
    checkout) printf "warning: Clone succeeded, but checkout failed.\nYou can inspect what was checked out with 'git status'\nand retry with 'git restore --source=HEAD :/'\n" >&2; exit 128 ;;
  esac
fi
exec "$REAL_GIT" "$@"
"#;

fn text_of(file: &Path) -> String {
    std::fs::read_to_string(file).expect("read")
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one folder through all that a clone meets"
)]
async fn a_clone_keeps_what_it_did_not_make_and_takes_no_login_from_an_address() {
    use std::os::unix::fs::PermissionsExt as _;

    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    origin(&root, &["alice/tools", "bob/tools"]);
    let bin = root.join("bin");
    write(&bin.join("git"), WRAPPER);
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755))
        .expect("executable");
    let path = std::env::var("PATH").expect("a path");
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.is_file())
        .expect("git is on PATH");
    let mut env = clone_env(&root.join("origin"));
    env.insert("PATH".to_owned(), format!("{}:{path}", text(&bin)));
    env.insert("BIN".to_owned(), text(&bin));
    env.insert("REAL_GIT".to_owned(), text(&real));
    let front = front(env.clone(), Vec::new()).await;
    let theirs_home = root.join("theirs");
    let theirs_file = theirs_home.join("gui.json");
    write(&theirs_file, "{}");
    let dests = [&front.home, &theirs_home]
        .map(|home| home.join(".omp").join("lucid-workspaces").join("tools"));

    // Both engines answer alike; gives whether it went well, the error and what git ran with.
    let clone = async |wrap: &str, url: &str| -> (bool, String, String) {
        write(&bin.join("wrap"), wrap);
        let log = bin.join("env.log");
        let _ = std::fs::remove_file(&log);
        let case = json!({ "url": url });
        let ours = front.json("POST", "/api/workspace/clone", &case).await;
        let ran = std::fs::read_to_string(&log).unwrap_or_default();
        let theirs = typescript(&theirs_home, &theirs_file, &env, &json!([["clone", case]]));
        assert_eq!(
            ours["ok"], theirs[0]["ok"],
            "{wrap} {url}: {ours} {theirs:?}"
        );
        let error = moved(&theirs[0]["error"], &text(&theirs_home), &text(&front.home));
        assert_eq!(
            ours["data"].get("error").unwrap_or(&Value::Null),
            &error,
            "{wrap} {url}"
        );
        let error = error.as_str().unwrap_or_default().to_owned();
        (ours["ok"] == true, error, ran)
    };
    let clear = || {
        for dest in &dests {
            let _ = std::fs::remove_dir_all(dest);
        }
    };
    let alice = "https://git.invalid/alice/tools.git";

    // The user writes into the folder while git runs.
    assert!(!clone("intrude", alice).await.0);
    for dest in &dests {
        assert_eq!(
            files(dest),
            [(PathBuf::from("mine.txt"), b"mine\n".to_vec())]
        );
        let beside = std::fs::read_dir(dest.parent().expect("a folder")).expect("listed");
        let hidden: Vec<_> = beside
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "nothing is left beside it: {hidden:?}");
    }
    clear();

    // git is killed in the middle: nothing is left that a second try would take for a clone.
    assert!(!clone("cut", alice).await.0);
    for dest in &dests {
        assert!(!dest.exists());
    }
    assert!(clone("", alice).await.0);
    for dest in &dests {
        assert!(dest.join("a.txt").exists());
    }

    // The folder is used again for its own repository only.
    for same in [
        "https://git.invalid/Alice/tools",
        "git@git.invalid:alice/tools.git",
        "https://me:made-up-pass@git.invalid/alice/tools",
    ] {
        assert!(clone("", same).await.0, "{same}");
    }
    let (ok, error, _) = clone("", "https://me:made-up-pass@git.invalid/bob/tools.git").await;
    assert!(!ok);
    assert!(error.contains(alice), "{error}");
    assert!(
        error.contains("https://git.invalid/bob/tools.git"),
        "{error}"
    );
    assert!(!error.contains("made-up"), "{error}");

    // Another port is another server.
    let port = "https://git.invalid:8443/alice/tools.git";
    let (ok, error, _) = clone("", port).await;
    assert!(!ok && error.contains(&format!("not of {port}")), "{error}");

    // The address asked for is recorded: it finds the clone after origin records a followed move.
    for dest in &dests {
        let config = text_of(&dest.join(".git").join("config"));
        assert!(
            config.contains(&format!("clonedFrom = {alice}\n")),
            "{config}"
        );
        git(
            dest,
            &[
                "remote",
                "set-url",
                "origin",
                "https://git.invalid/bob/tools.git",
            ],
        );
    }
    assert!(clone("", alice).await.0);
    // A folder with no origin is judged by its only remote.
    for dest in &dests {
        git(dest, &["config", "--unset", "lucid.clonedFrom"]);
        git(dest, &["remote", "set-url", "origin", alice]);
        git(dest, &["remote", "rename", "origin", "up.stream"]);
    }
    assert!(clone("", alice).await.0);
    for dest in &dests {
        git(dest, &["remote", "add", "second", alice]);
    }
    let (ok, error, _) = clone("", alice).await;
    assert!(!ok && error.contains("no origin"), "{error}");

    // A killed clone's folder is left for the user.
    let leftovers = dests
        .each_ref()
        .map(|dest| dest.with_file_name(".tools.clone-0123456789ab"));
    clear();
    for left in &leftovers {
        std::fs::create_dir_all(left).expect("made");
    }
    // The new folder gets the mode of the empty one it replaces.
    for dest in &dests {
        std::fs::create_dir_all(dest).expect("made");
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o700)).expect("private");
    }
    assert!(clone("", alice).await.0);
    for dest in &dests {
        let mode = dest.metadata().expect("there").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert!(leftovers.iter().all(|left| left.exists()));

    // A failed checkout does not point at a folder that is gone.
    clear();
    let (ok, error, _) = clone("checkout", alice).await;
    assert!(!ok && error.contains("checkout failed"), "{error}");
    assert!(
        !error.contains("git restore") && !error.contains("git status"),
        "{error}"
    );

    // A login in the address is sent, a token alone as the password; a plain user name alone is dropped. None is kept.
    for (login, sent) in [
        // "me:made-up-pass", "deploy-1:made@up" and "x-access-token:ghp_madeup1234"
        ("me:made-up-pass", Some("bWU6bWFkZS11cC1wYXNz")),
        ("deploy-1:made%40up", Some("ZGVwbG95LTE6bWFkZUB1cA==")),
        (
            "ghp_madeup1234",
            Some("eC1hY2Nlc3MtdG9rZW46Z2hwX21hZGV1cDEyMzQ="),
        ),
        (
            "glpat-madeup1234:",
            Some("eC1hY2Nlc3MtdG9rZW46Z2xwYXQtbWFkZXVwMTIzNA=="),
        ),
        ("org-name", None),
    ] {
        clear();
        let (ok, error, ran) =
            clone("", &format!("https://{login}@git.invalid/alice/tools.git")).await;
        assert!(ok, "{login}: {error}");
        match sent {
            Some(basic) => assert!(ran.contains(&format!("Authorization: Basic {basic}"))),
            None => assert!(!ran.contains("Authorization"), "{login}"),
        }
        for dest in &dests {
            let config = text_of(&dest.join(".git").join("config"));
            assert!(config.contains(&format!("url = {alice}\n")), "{config}");
            assert!(!config.contains("made"), "{config}");
        }
    }
    clear();
    let (ok, error, _) = clone("deny", "https://ghp_madeup1234@git.invalid/alice/tools.git").await;
    assert!(!ok && !error.contains("madeup"), "{error}");
}

#[tokio::test]
async fn a_stored_token_goes_to_its_host_only() {
    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    let remote = Remote::start(&root);
    let front = front(clone_env(&root), Vec::new()).await;
    let host = format!("127.0.0.1:{}", remote.port);
    // As the settings panel stores one: by the host's name, with the host and port it is for.
    let slug = lucid_base::git_url::git_cred_ref("127.0.0.1");
    front
        .vault
        .put(&VaultPut {
            host: Some(&host),
            ..VaultPut::new(&slug, "made-up-stored", VaultKind::Pat, VaultSource::Typed)
        })
        .expect("stored");
    front
        .vault
        .put(&VaultPut::new(
            "git_pat",
            "made-up-general",
            VaultKind::Pat,
            VaultSource::Typed,
        ))
        .expect("stored");
    let url = format!("https://{host}/a.git");
    let got = front
        .json("POST", "/api/workspace/clone", &json!({ "url": url }))
        .await;
    assert_eq!(got["ok"], false);
    assert!(!got.to_string().contains("made-up"));
    let logins = remote.logins();
    assert_ne!(logins, Vec::<String>::new());
    // "x-access-token:made-up-stored"
    assert!(
        logins
            .iter()
            .all(|l| l == "Basic eC1hY2Nlc3MtdG9rZW46bWFkZS11cC1zdG9yZWQ="),
        "{logins:?}"
    );
}

#[tokio::test]
async fn a_redirect_and_the_github_list_go_to_the_engine_as_lent() {
    let folder = Folder::new();
    let root = folder.0.canonicalize().expect("there");
    let remote = Remote::start(&root);
    let front = front(clone_env(&root), Vec::new()).await;
    let host = format!("127.0.0.1:{}", remote.port);
    let body = json!({ "url": format!("https://{host}/moved/repo"), "pat": "made-up-typed", "patHost": host });
    front.json("POST", "/api/workspace/clone", &body).await;
    front
        .json("GET", "/api/repo/github?refresh=1", &Value::Null)
        .await;
    assert_eq!(
        front.lines(),
        [
            ("POST /api/workspace/clone".to_owned(), true),
            ("GET /api/repo/github?refresh=1".to_owned(), true),
        ]
    );
    assert!(
        !front
            .home
            .join(".omp")
            .join("lucid-workspaces")
            .join("repo")
            .exists()
    );
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let front = front(HashMap::new(), Vec::new()).await;
    for (method, path) in [
        ("GET", "/api/workspace"),
        ("POST", "/api/workspace"),
        ("POST", "/api/workspace/recent-remove"),
        ("POST", "/api/workspace/clone"),
        ("GET", "/api/workspace/setup-profile"),
        ("POST", "/api/workspace/agents-init"),
        ("POST", "/api/workspace/setup-dismiss"),
        ("POST", "/api/session-mode"),
        ("GET", "/api/repo/choices"),
        ("GET", "/api/repo/github"),
    ] {
        for token in ["", "another-token-another-token-anot"] {
            assert_eq!(
                front.send(method, path, token, "{}").await.0,
                403,
                "{method} {path}"
            );
        }
    }
    assert_eq!(front.lines(), []);
    assert!(!front.settings.exists());
}
