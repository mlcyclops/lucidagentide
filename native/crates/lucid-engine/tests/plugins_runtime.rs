// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The plugin runtime with stand-in plugins run by bun (`LUCID_TEST_BUN`, else the one on PATH): start, health,
//! stop, crash, cancel, the run-again record, the port, the web kind, and what an engine that was ended leaves.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_base::processes::has_ended;
use lucid_engine::plugins::intent::{read_run_intents, run_intent_dir, set_run_intent};
use lucid_engine::plugins::ports::{PORT_MAX, PORT_MIN, plugin_origin};
use lucid_engine::plugins::runtime::{PluginRuntime, PluginState, RuntimeDeps, StopBy};
use lucid_skills::host::Block;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const SERVER: &str = r#"
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const data = process.env.LUCID_PLUGIN_DATA;
const has = (name) => fs.existsSync(path.join(data, name));
// A child that is still saving when it is asked to end, where the plugin says so. Neither outlives a broken off test.
const saver = 'const fs = require("node:fs"), d = process.env.LUCID_PLUGIN_DATA + "/";'
  + 'process.on("SIGTERM", () => setTimeout(() => { fs.writeFileSync(d + "saved", ""); process.exit(0); }, 700));'
  + 'fs.writeFileSync(d + "ready", "");';
const child = spawn(process.execPath, ["-e", (has("saving") ? saver : "") + "setTimeout(() => {}, 300000)"], { stdio: "ignore" });
setTimeout(() => process.exit(0), 300000);
const facts = { server: process.pid, child: child.pid, env: process.env };
fs.writeFileSync(path.join(data, "facts.tmp"), JSON.stringify(facts));
fs.renameSync(path.join(data, "facts.tmp"), path.join(data, "facts.json"));
console.log("booting " + process.env.LUCID_PLUGIN_ID);
require("node:http").createServer((req, res) => {
  if (req.url === "/api/health") { res.statusCode = has("sick") ? 503 : 200; return res.end("ok"); }
  if (req.url === "/host/who") {
    res.statusCode = req.headers.authorization === "Bearer " + process.env.LUCID_PLUGIN_HOST_TOKEN ? 200 : 401;
    return res.end();
  }
  if (req.url === "/crash") {
    console.error("the stand-in gives up now");
    res.end();
    return setTimeout(() => process.exit(7), 50);
  }
  res.statusCode = 404;
  res.end();
}).listen(Number(process.env.PORT), process.env.HOST);
"#;

const ENGINE: &str = "LUCID_TEST_PLUGIN_ENGINE";

fn bun() -> PathBuf {
    std::env::var_os("LUCID_TEST_BUN").map_or_else(|| "bun".into(), PathBuf::from)
}

/// A data folder of its own, with what is installed and recorded in it.
struct Home {
    dir: PathBuf,
    mcp_changes: Arc<AtomicUsize>,
    blocks: Arc<Mutex<Vec<Block>>>,
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-plugins-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp folder");
        Self::at(dir)
    }

    fn at(dir: PathBuf) -> Self {
        Self {
            dir,
            mcp_changes: Arc::default(),
            blocks: Arc::default(),
        }
    }

    /// A plugin id no other run of these tests uses, so that no two prefer one port on purpose.
    fn id(&self, word: &str) -> String {
        let name = self.dir.file_name().expect("a name").to_string_lossy();
        format!("{word}-{}", name.trim_start_matches("lucid-plugins-"))
    }

    fn env(&self) -> HashMap<String, String> {
        let basics = [
            "PATH",
            "Path",
            "PATHEXT",
            "SystemRoot",
            "SYSTEMROOT",
            "windir",
            "SystemDrive",
            "COMSPEC",
            "TEMP",
            "TMP",
            "TMPDIR",
        ];
        let mut env: HashMap<String, String> = basics
            .iter()
            .filter_map(|k| Some(((*k).to_owned(), std::env::var(k).ok()?)))
            .collect();
        let text = |p: PathBuf| p.to_string_lossy().into_owned();
        env.insert("HOME".into(), text(self.dir.join("home")));
        env.insert("USERPROFILE".into(), text(self.dir.join("home")));
        env.insert("LUCID_DATA_ROOT".into(), text(self.dir.join("data")));
        env.insert("OPENAI_API_KEY".into(), "made-up-for-this-test".into());
        env.insert("LUCID_LICENSE_DEV".into(), "1".into());
        env
    }

    fn plugins(&self) -> PathBuf {
        self.dir.join("data").join("plugins")
    }

    fn data(&self, id: &str) -> PathBuf {
        self.dir.join("data").join("plugin-data").join(id)
    }

    fn intents(&self) -> Vec<String> {
        read_run_intents(&run_intent_dir(&self.dir.join("data").join("plugin-data")))
    }

    fn runtime_with(&self, change: impl FnOnce(&mut RuntimeDeps)) -> PluginRuntime {
        let home = self.dir.join("home");
        std::fs::create_dir_all(&home).expect("home");
        let mut deps = RuntimeDeps::new(self.env(), home, self.dir.join("desktop"));
        deps.node_exe = Box::new(|| Some(bun()));
        deps.agent_bin = Box::new(|| "/made-up/omp".into());
        let changes = Arc::clone(&self.mcp_changes);
        deps.on_mcp_change = Box::new(move || {
            changes.fetch_add(1, Ordering::SeqCst);
        });
        let blocks = Arc::clone(&self.blocks);
        deps.record = Box::new(move |b| blocks.lock().expect("blocks").push(b));
        deps.app_version = "2.8.4".into();
        change(&mut deps);
        PluginRuntime::new(deps)
    }

    fn runtime(&self) -> PluginRuntime {
        self.runtime_with(|_| {})
    }

    /// An installed package: its files, the manifest that lists them, and the version pointer.
    fn install(
        &self,
        id: &str,
        kind: &str,
        entry: &Value,
        mcp: Option<&Value>,
        files: &[(&str, &str)],
    ) {
        let dir = self.plugins().join(id).join("0.1.0");
        let mut listed = serde_json::Map::new();
        for (name, text) in files.iter().chain(&[("LICENSE", "made up")]) {
            let file = dir.join(name);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("folder");
            std::fs::write(&file, text).expect("file");
            let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
            listed.insert((*name).to_owned(), hash.into());
        }
        let mut manifest = json!({
            "schema": 1, "id": id, "name": "Stand-in", "version": "0.1.0", "publisher": "Nobody",
            "license": "MIT", "tier": "free", "section": "civilian", "kind": kind, "entry": entry,
            "files": listed,
        });
        if let Some(mcp) = mcp {
            manifest["mcp"] = mcp.clone();
        }
        std::fs::write(dir.join("lucid-plugin.json"), manifest.to_string()).expect("manifest");
        let pointer = json!({ "id": id, "version": "0.1.0", "installedAt": "2027-01-01T00:00:00.000Z",
            "signed": false, "source": "private" });
        std::fs::write(
            self.plugins().join(id).join("current.json"),
            pointer.to_string(),
        )
        .expect("pointer");
    }

    fn server(&self, id: &str) {
        self.install(
            id,
            "server",
            &json!({ "main": "app/server.cjs", "healthPath": "/api/health" }),
            Some(&json!({ "command": "node", "args": ["app/mcp.cjs", "--flag"] })),
            &[
                ("app/server.cjs", SERVER),
                ("app/mcp.cjs", "// an MCP server\n"),
            ],
        );
    }

    /// What the running stand-in wrote about itself.
    async fn facts(&self, id: &str) -> Value {
        let file = self.data(id).join("facts.json");
        until(|| {
            let bytes = std::fs::read(&file).ok()?;
            serde_json::from_slice(&bytes).ok()
        })
        .await
    }
}

fn pids(facts: &Value) -> [i64; 2] {
    ["server", "child"].map(|k| facts[k].as_i64().expect("a pid"))
}

async fn until<T>(mut look: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "never came");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn ended(pids: [i64; 2]) {
    until(|| pids.iter().all(|p| has_ended(*p)).then_some(())).await;
}

/// One request on a connection of its own: the head in lower case, and the body.
async fn http(port: u16, request: &str, extra: &str) -> (String, String) {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connects");
    let text = format!("{request} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n");
    stream.write_all(text.as_bytes()).await.expect("sent");
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await.expect("answered");
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let (head, body) = reply.split_once("\r\n\r\n").expect("a head");
    (head.to_ascii_lowercase(), body.to_owned())
}

fn port_of(url: &str) -> u16 {
    url::Url::parse(url).expect("a url").port().expect("a port")
}

fn state_of(runtime: &PluginRuntime, id: &str) -> PluginState {
    let list = runtime.list();
    list.iter().find(|p| p.id == id).expect("listed").state
}

#[tokio::test]
async fn a_server_plugin_starts_answers_offers_mcp_and_stops_with_all_it_started() {
    let home = Home::new();
    let id = home.id("server");
    home.server(&id);
    let runtime = home.runtime();
    assert_eq!(state_of(&runtime, &id), PluginState::Installed);
    assert_eq!(runtime.host_endpoint(&id), None);

    let (first, second) = tokio::join!(runtime.start(&id), runtime.start(&id));
    let url = first.expect("starts");
    assert_eq!(second, Ok(url.clone()), "concurrent calls share one start");
    assert!(plugin_origin(&url).is_some(), "{url}");
    let port = port_of(&url);
    assert!((PORT_MIN..=PORT_MAX).contains(&port));
    assert_eq!(state_of(&runtime, &id), PluginState::Running);
    assert_eq!(home.intents(), std::slice::from_ref(&id));

    let facts = home.facts(&id).await;
    let env = &facts["env"];
    assert_eq!(env["PORT"], port.to_string());
    assert_eq!(env["HOST"], "127.0.0.1");
    assert_eq!(env["LUCID_AGENT_BIN"], "/made-up/omp");
    assert_eq!(env["ELECTRON_RUN_AS_NODE"], "1");
    assert_eq!(env.get("OPENAI_API_KEY"), None);
    assert_eq!(env.get("LUCID_DATA_ROOT"), None);
    assert_eq!(env.get("LUCID_LICENSE_DEV"), None, "a release drops it");

    let (endpoint, token) = runtime.host_endpoint(&id).expect("an endpoint");
    assert_eq!(endpoint, format!("http://127.0.0.1:{port}"));
    assert_eq!(env["LUCID_PLUGIN_HOST_TOKEN"], token);
    let (head, _) = http(
        port,
        "GET /host/who",
        &format!("Authorization: Bearer {token}\r\n"),
    )
    .await;
    assert!(head.starts_with("http/1.1 200"), "{head}");

    let servers = runtime.mcp_servers();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, format!("plugin-{id}"));
    assert_eq!(servers[0].args.last().map(String::as_str), Some("--flag"));
    let script = &servers[0].args[servers[0].args.len() - 2];
    assert!(
        Path::new(script).is_absolute() && script.ends_with("mcp.cjs"),
        "{script}"
    );
    assert!(
        servers[0]
            .env
            .iter()
            .all(|e| e.name != "LUCID_PLUGIN_HOST_TOKEN")
    );
    assert_eq!(home.mcp_changes.load(Ordering::SeqCst), 1);

    runtime.stop(&id, StopBy::Engine).await.expect("stops");
    ended(pids(&facts)).await;
    assert_eq!(state_of(&runtime, &id), PluginState::Installed);
    assert_eq!(runtime.mcp_servers(), []);
    assert_eq!(home.mcp_changes.load(Ordering::SeqCst), 2);
    assert_eq!(
        home.intents(),
        std::slice::from_ref(&id),
        "not the user's stop"
    );

    // The same origin again, and a new token.
    assert_eq!(runtime.start(&id).await, Ok(url.clone()));
    assert_ne!(runtime.host_endpoint(&id).expect("an endpoint").1, token);
    runtime.stop(&id, StopBy::User).await.expect("stops");
    assert_eq!(home.intents(), Vec::<String>::new());

    // Something else holds the home port: the plugin moves, and that is written down.
    let holder = std::net::TcpListener::bind(("127.0.0.1", port)).expect("holds the port");
    let moved = port_of(&runtime.start(&id).await.expect("starts"));
    assert_ne!(moved, port);
    let ports = std::fs::read(home.plugins().join("ports.json")).expect("ports.json");
    let ports: Value = serde_json::from_slice(&ports).expect("JSON");
    assert_eq!(ports[&id], moved);
    drop(holder);
    runtime.stop_all().await;
    assert_eq!(home.intents(), std::slice::from_ref(&id));
}

#[cfg(unix)]
#[tokio::test]
async fn a_stop_gives_what_the_plugin_started_the_time_to_save() {
    let home = Home::new();
    let id = home.id("saving");
    home.server(&id);
    let data = home.data(&id);
    std::fs::create_dir_all(&data).expect("the data folder");
    std::fs::write(data.join("saving"), "").expect("written");
    let runtime = home.runtime();
    runtime.start(&id).await.expect("starts");
    let facts = home.facts(&id).await;
    until(|| data.join("ready").exists().then_some(())).await;
    // The plugin's own process ends at once; its child needs 700 ms more.
    runtime.stop(&id, StopBy::User).await.expect("stops");
    assert!(
        data.join("saved").exists(),
        "the child was killed while it saved"
    );
    ended(pids(&facts)).await;
}

#[tokio::test]
async fn a_development_build_passes_the_development_license_variables() {
    let home = Home::new();
    let id = home.id("dev");
    home.server(&id);
    let runtime = home.runtime_with(|deps| deps.app_version = "2.8.4-dev.3".into());
    runtime.start(&id).await.expect("starts");
    let facts = home.facts(&id).await;
    assert_eq!(facts["env"]["LUCID_LICENSE_DEV"], "1");
    assert_eq!(facts["env"].get("OPENAI_API_KEY"), None);
    runtime.stop_all().await;
    ended(pids(&facts)).await;
}

#[tokio::test]
async fn a_crash_shows_the_error_with_its_output_and_takes_the_mcp_server_away() {
    let home = Home::new();
    let id = home.id("crash");
    home.server(&id);
    let runtime = home.runtime();
    let port = port_of(&runtime.start(&id).await.expect("starts"));
    let facts = home.facts(&id).await;
    http(port, "GET /crash", "").await;
    until(|| (state_of(&runtime, &id) == PluginState::Error).then_some(())).await;
    let error = runtime.list()[0].error.clone().expect("an error");
    assert!(error.starts_with("exited (7): "), "{error}");
    assert!(error.contains("the stand-in gives up now"), "{error}");
    assert_eq!(runtime.mcp_servers(), []);
    assert_eq!(runtime.host_endpoint(&id), None);
    assert_eq!(home.mcp_changes.load(Ordering::SeqCst), 2);
    // What it started went with it.
    ended(pids(&facts)).await;
    assert_eq!(
        home.intents(),
        std::slice::from_ref(&id),
        "a crash keeps it"
    );

    // A new start clears the failed one.
    assert!(runtime.start(&id).await.is_ok());
    assert_eq!(state_of(&runtime, &id), PluginState::Running);
    runtime.stop_all().await;
}

#[tokio::test]
async fn a_start_that_a_stop_cancels_neither_launches_nor_records() {
    let home = Home::new();
    let id = home.id("cancel");
    home.server(&id);
    let runtime = home.runtime();
    let (started, stopped) = tokio::join!(runtime.start(&id), runtime.stop(&id, StopBy::User));
    assert_eq!(started, Err("stopped before it finished starting".into()));
    assert_eq!(stopped, Ok(()));
    assert!(
        !home.data(&id).join("facts.json").exists(),
        "it was launched"
    );
    assert_eq!(home.intents(), Vec::<String>::new());
    assert_eq!(state_of(&runtime, &id), PluginState::Installed);

    // Stopped while it waits for health.
    std::fs::create_dir_all(home.data(&id)).expect("data");
    std::fs::write(home.data(&id).join("sick"), "").expect("sick");
    let starting = tokio::spawn({
        let (runtime, id) = (runtime.clone(), id.clone());
        async move { runtime.start(&id).await }
    });
    let facts = home.facts(&id).await;
    assert_eq!(state_of(&runtime, &id), PluginState::Starting);
    assert_eq!(runtime.mcp_servers(), []);
    runtime.stop(&id, StopBy::Engine).await.expect("stops");
    let started = starting.await.expect("joins");
    assert_eq!(started, Err("stopped before it finished starting".into()));
    ended(pids(&facts)).await;
    assert_eq!(home.intents(), Vec::<String>::new());
    assert_eq!(runtime.mcp_servers(), []);
}

#[tokio::test]
async fn a_plugin_that_does_not_answer_is_ended_and_reported() {
    let home = Home::new();
    let id = home.id("sick");
    home.server(&id);
    std::fs::create_dir_all(home.data(&id)).expect("data");
    std::fs::write(home.data(&id).join("sick"), "").expect("sick");
    let runtime = home.runtime_with(|deps| deps.health_timeout = Duration::from_secs(3));
    let error = runtime.start(&id).await.expect_err("never healthy");
    assert!(
        error.starts_with("no healthy answer from /api/health within 3s"),
        "{error}"
    );
    assert_eq!(state_of(&runtime, &id), PluginState::Installed);
    assert_eq!(home.intents(), Vec::<String>::new());
    if let Ok(bytes) = std::fs::read(home.data(&id).join("facts.json")) {
        ended(pids(&serde_json::from_slice(&bytes).expect("JSON"))).await;
    }
}

#[tokio::test]
async fn a_program_that_cannot_start_and_a_plugin_that_is_none_say_so() {
    let home = Home::new();
    let id = home.id("missing");
    home.server(&id);
    let gone = home.dir.join("no-such-runtime");
    let runtime = home.runtime_with(|deps| deps.node_exe = Box::new(move || Some(gone.clone())));
    let error = runtime.start(&id).await.expect_err("no program");
    assert!(error.starts_with("could not start: "), "{error}");
    assert_eq!(state_of(&runtime, &id), PluginState::Error);
    runtime.stop(&id, StopBy::Engine).await.expect("stops");
    assert_eq!(state_of(&runtime, &id), PluginState::Installed);
    assert_eq!(
        runtime.start("nothing-here").await,
        Err("that plugin is not installed".into())
    );
    let none = home.runtime_with(|deps| deps.node_exe = Box::new(|| None));
    assert_eq!(
        none.start(&id).await,
        Err("the Electron runtime for server plugins was not found".into())
    );
    let world = home.id("world");
    let files = [("world.js", "export {}\n")];
    home.install(
        &world,
        "world",
        &json!({ "module": "world.js" }),
        None,
        &files,
    );
    // A world needs its apiVersion.
    let manifest = home.plugins().join(&world).join("0.1.0/lucid-plugin.json");
    let mut value: Value =
        serde_json::from_slice(&std::fs::read(&manifest).expect("manifest")).expect("JSON");
    value["apiVersion"] = 1.into();
    std::fs::write(&manifest, value.to_string()).expect("manifest");
    let error = runtime.start(&world).await.expect_err("not started");
    assert!(error.contains("open it in Visualize"), "{error}");
}

#[tokio::test]
async fn what_the_user_left_running_comes_back_but_not_with_changed_files() {
    let home = Home::new();
    let (good, changed, dev) = (home.id("good"), home.id("changed"), home.id("fromdev"));
    for id in [&good, &changed, &dev] {
        home.server(id);
    }
    let intents = run_intent_dir(&home.dir.join("data").join("plugin-data"));
    set_run_intent(&good, &intents, "2.8.4");
    set_run_intent(&changed, &intents, "2.8.4");
    set_run_intent(&dev, &intents, "2.8.4-dev.1");
    set_run_intent("gone-plugin", &intents, "2.8.4");
    let file = home.plugins().join(&changed).join("0.1.0/app/server.cjs");
    std::fs::write(file, "// not what was signed\n").expect("changed");

    let runtime = home.runtime();
    let outcomes = runtime.autostart().await;
    let outcome = outcomes.iter().find(|o| o.id == good).expect("an outcome");
    assert!(outcome.ok && outcome.attempts == 1, "{outcomes:?}");
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(home.intents(), std::slice::from_ref(&good));
    assert_eq!(state_of(&runtime, &good), PluginState::Running);
    assert_eq!(state_of(&runtime, &changed), PluginState::Installed);
    let blocks = home.blocks.lock().expect("blocks").clone();
    assert_eq!(blocks.len(), 1);
    assert_eq!(
        (blocks[0].tool, blocks[0].severity),
        ("plugin_autostart", "high")
    );
    assert!(blocks[0].reason.contains(&changed), "{blocks:?}");
    assert!(!home.data(&changed).join("facts.json").exists());

    runtime.uninstall(&good, || Ok(())).await.expect("removed");
    assert_eq!(
        home.intents(),
        Vec::<String>::new(),
        "uninstall is the user's stop"
    );
    assert_eq!(runtime.mcp_servers(), []);
}

#[cfg(unix)]
#[tokio::test]
async fn a_daemon_plugin_runs_the_packages_own_program() {
    let home = Home::new();
    let id = home.id("daemon");
    home.install(
        &id,
        "daemon",
        &json!({ "exe": "bin/daemon", "args": ["app/server.cjs"], "healthPath": "/api/health" }),
        None,
        &[("app/server.cjs", SERVER), ("bin/daemon", "")],
    );
    // A link to bun stands for the package's program: a script written now could still be open when it starts.
    let exe = home.plugins().join(&id).join("0.1.0/bin/daemon");
    std::fs::remove_file(&exe).expect("placeholder");
    // A bare name is looked up as a shell would.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|dir| dir.join(bun()))
        .find(|p| p.is_file());
    std::os::unix::fs::symlink(found.unwrap_or_else(bun), &exe).expect("link");

    let runtime = home.runtime();
    runtime.start(&id).await.expect("starts");
    let facts = home.facts(&id).await;
    assert_eq!(facts["env"].get("ELECTRON_RUN_AS_NODE"), None);
    assert!(runtime.host_endpoint(&id).is_some());
    runtime.stop_all().await;
    ended(pids(&facts)).await;
}

#[tokio::test]
async fn a_web_plugin_is_served_from_its_root_only() {
    let home = Home::new();
    let id = home.id("web");
    home.install(
        &id,
        "web",
        &json!({ "root": "site", "index": "index.html" }),
        None,
        &[
            ("site/index.html", "<p>front</p>"),
            ("site/app.js", "export const n = 1;"),
            ("outside.txt", "not served"),
        ],
    );
    #[cfg(unix)]
    {
        let dir = home.plugins().join(&id).join("0.1.0");
        std::fs::write(home.dir.join("private.txt"), "private").expect("file");
        std::os::unix::fs::symlink(home.dir.join("private.txt"), dir.join("site/away.txt"))
            .expect("link");
        std::os::unix::fs::symlink("../outside.txt", dir.join("site/up.txt")).expect("link");
        std::os::unix::fs::symlink("app.js", dir.join("site/same.js")).expect("link");
    }
    let runtime = home.runtime();
    let url = runtime.start(&id).await.expect("starts");
    let port = port_of(&url);
    assert_eq!(runtime.host_endpoint(&id), None);

    let (head, body) = http(port, "GET /", "").await;
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert_eq!(body, "<p>front</p>");
    for line in [
        "content-type: text/html; charset=utf-8",
        "content-security-policy: default-src 'self'; script-src 'self';",
        "x-content-type-options: nosniff",
        "referrer-policy: no-referrer",
        "cache-control: no-cache",
        "content-length: 12",
    ] {
        assert!(head.contains(line), "{line} in {head}");
    }
    let (head, body) = http(port, "HEAD /app.js", "").await;
    assert!(head.contains("content-length: 19"), "{head}");
    assert!(
        head.contains("content-type: text/javascript; charset=utf-8"),
        "{head}"
    );
    assert_eq!(body, "");
    let (head, body) = http(port, "GET /app.js", "Range: bytes=7-11\r\n").await;
    assert!(head.starts_with("http/1.1 206"), "{head}");
    assert!(head.contains("content-range: bytes 7-11/19"), "{head}");
    assert_eq!(body, "const");
    let (head, _) = http(port, "GET /app.js", "Range: bytes=99-\r\n").await;
    assert!(head.starts_with("http/1.1 416"), "{head}");
    // A path of the app's own router serves the first page.
    assert_eq!(http(port, "GET /some/view", "").await.1, "<p>front</p>");
    for path in [
        "/nothing.js",
        "/..%2foutside.txt",
        "/%2e%2e%2foutside.txt",
        "/a%00",
    ] {
        let (head, body) = http(port, &format!("GET {path}"), "").await;
        assert!(head.starts_with("http/1.1 404"), "{path}: {head}");
        assert!(head.contains("content-security-policy:"), "{head}");
        assert_eq!(body, "not found");
    }
    let (_, body) = http(port, "GET /../outside.txt", "").await;
    assert_ne!(body, "not served");
    #[cfg(unix)]
    {
        for path in ["/away.txt", "/up.txt"] {
            let (head, _) = http(port, &format!("GET {path}"), "").await;
            assert!(head.starts_with("http/1.1 404"), "{path}: {head}");
        }
        assert_eq!(
            http(port, "GET /same.js", "").await.1,
            "export const n = 1;"
        );
    }
    let (head, body) = http(port, "POST /", "Content-Length: 0\r\n").await;
    assert!(head.starts_with("http/1.1 405"), "{head}");
    assert_eq!(body, "method not allowed");

    runtime.stop(&id, StopBy::Engine).await.expect("stops");
    // The port is let go. Waited for: on macOS a program that another test starts while the server is made keeps
    // its socket until that program ends.
    until(|| {
        std::net::TcpListener::bind(("127.0.0.1", port))
            .is_ok()
            .then_some(())
    })
    .await;
    assert_eq!(runtime.start(&id).await, Ok(url));
    runtime.stop_all().await;
}

/// The other engine of the test below: this test program again.
async fn be_the_engine(dir: &Path) {
    // Never dropped: this program is ended from outside, and the folder is the other test's.
    let home = std::mem::ManuallyDrop::new(Home::at(dir.to_path_buf()));
    let id = std::fs::read_to_string(dir.join("id")).expect("the id");
    let runtime = home.runtime();
    runtime.start(&id).await.expect("starts");
    std::fs::write(dir.join("ready"), "").expect("ready");
    // Until it is ended from outside.
    tokio::time::sleep(Duration::from_secs(600)).await;
}

/// What is left of the plugin when the next engine starts.
#[derive(Clone, Copy, PartialEq)]
enum Left {
    All,
    /// Only what the plugin started; its own process is gone.
    #[cfg_attr(not(unix), expect(dead_code, reason = "a Linux proof"))]
    Orphans,
}

async fn an_engine_is_ended(what: Left, name: &str) {
    if let Some(dir) = std::env::var_os(ENGINE) {
        be_the_engine(Path::new(&dir)).await;
        return;
    }
    let home = Home::new();
    let id = home.id("left");
    home.server(&id);
    std::fs::write(home.dir.join("id"), &id).expect("the id");
    let mut engine = Command::new(std::env::current_exe().expect("this program"))
        .args(["--exact", name, "--nocapture"])
        .env(ENGINE, &home.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the other engine");
    let ready = home.dir.join("ready");
    until(|| {
        assert_eq!(
            engine.try_wait().expect("asked"),
            None,
            "the other engine ended"
        );
        ready.exists().then_some(())
    })
    .await;
    let facts = home.facts(&id).await;
    let left = pids(&facts);
    let port: u16 = facts["env"]["PORT"]
        .as_str()
        .expect("a port")
        .parse()
        .expect("a port");

    // While that engine runs, another one leaves its plugin alone.
    let other = home.id("other");
    home.server(&other);
    let beside = home.runtime();
    beside.start(&other).await.expect("starts");
    assert!(
        left.iter().all(|p| !has_ended(*p)),
        "a running engine's plugin was ended"
    );
    beside.stop(&other, StopBy::User).await.expect("stops");

    engine.kill().expect("ended");
    engine.wait().expect("gone");
    if cfg!(windows) {
        ended(left).await;
    } else {
        assert!(
            left.iter().all(|p| !has_ended(*p)),
            "unix leaves them until the next engine"
        );
    }
    #[cfg(not(unix))]
    let _ = what; // Only a process group can outlive its leader.
    #[cfg(unix)]
    if what == Left::Orphans {
        let leader = i32::try_from(left[0])
            .ok()
            .and_then(rustix::process::Pid::from_raw);
        rustix::process::kill_process(leader.expect("a pid"), rustix::process::Signal::KILL)
            .expect("the leader is ended");
        until(|| has_ended(left[0]).then_some(())).await;
        assert!(!has_ended(left[1]), "what it started runs on");
    }

    // The next engine ends what is left, then starts the plugin again on its own port.
    let next = home.runtime();
    let outcomes = next.autostart().await;
    assert!(outcomes.iter().all(|o| o.ok), "{outcomes:?}");
    ended(left).await;
    assert_eq!(
        next.host_endpoint(&id).map(|e| e.0),
        Some(format!("http://127.0.0.1:{port}")),
        "its own port again"
    );
    next.stop_all().await;
    let records = home.dir.join("data/plugin-data/.running-processes");
    until(|| {
        let none = std::fs::read_dir(&records).map_or(true, |mut d| d.next().is_none());
        none.then_some(())
    })
    .await;
}

#[tokio::test]
async fn an_engine_that_was_ended_leaves_no_plugin_once_the_next_one_starts() {
    let name = "an_engine_that_was_ended_leaves_no_plugin_once_the_next_one_starts";
    an_engine_is_ended(Left::All, name).await;
}

/// Linux proves what the plugin started also after the plugin's own process is gone.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_a_gone_plugin_started_is_ended_by_the_next_engine_too() {
    let name = "what_a_gone_plugin_started_is_ended_by_the_next_engine_too";
    an_engine_is_ended(Left::Orphans, name).await;
}
