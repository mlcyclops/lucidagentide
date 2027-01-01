// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `usage` changes its owner and back with the app running: the program in front and the engine behind it
//! restart with another owner table, the app keeps its port, and no entry of the two files is lost. The engine behind
//! is a stand-in that answers with the real functions of `tools/memory_data.ts`, so the TypeScript side reads and
//! writes the files exactly as the TypeScript engine does. Of its part of the switch it takes its groups, names them, and
//! refuses what it does not own as `desktop/dev.ts` does.

mod common;

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use common::{Folder, connect_when_up, free_port, repo, soon};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::process::{Child, Command};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const ENGINE: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { join } = await import("node:path");
const { homedir } = await import("node:os");
const root = process.env.REPO;
// Before the line is taken, as desktop/dev.ts imports it: it takes its part once it has the line's token.
const { takeSettingsToken } = await import(join(root, "desktop/settings_store.ts"));
const { takeHandoff, engineProof } = await import(join(root, "desktop/engine_handoff.ts"));
const { parentWatchConfig, parentAlive } = await import(join(root, "desktop/parent_watch.ts"));
const line = await takeHandoff();
takeSettingsToken(line.settingsToken);
const owners = await import(join(root, "desktop/engine_owners.ts"));
owners.takeOwners(line.owners, owners.readOwnerTable(root));
// The engine before it ends a moment after the program that started it.
await owners.takeGroups(process.env.LUCID_DATA_ROOT, line.publicPort, 5000);
const watch = parentWatchConfig(process.env, process.pid);
setInterval(() => { if (!parentAlive(watch.pid, (pid) => process.kill(pid, 0))) process.exit(0); }, watch.intervalMs);
const md = await import(join(root, "tools/memory_data.ts"));
md.setCodeActivityStore(join(homedir(), ".omp", "agent", "lucid-code-activity.json"));
md.setUsageLedgerStore(join(homedir(), ".omp", "agent", "lucid-usage-ledger.json"));
Bun.serve({ unix: line.engineSocket, async fetch(req) {
  const url = new URL(req.url);
  const json = (data) => Response.json({ ok: true, data });
  if (url.pathname === "/api/health") return Response.json({ ok: true, nonce: process.env.LUCID_ENGINE_NONCE, owns: owners.takenGroups(), proof: engineProof(line.engineSecret, req.headers.get("x-lucid-challenge")) });
  const refused = owners.refusedRequest(req.method, url.pathname, req.headers.get("x-lucid-internal") === line.internalToken);
  if (refused) return owners.notOwnerReply(refused);
  if (req.headers.get("x-lucid-token") !== line.mainToken) return new Response("forbidden", { status: 403 });
  if (url.pathname === "/api/usage/limits/report" && req.method === "POST") return json({ recorded: true });
  if (url.pathname === "/api/usage") return json({ ...await md.usageLedger(), by: "typescript" });
  if (url.pathname === "/api/code-activity") return json({ ...await md.codeActivity(), by: "typescript" });
  return new Response("not found", { status: 404 });
} });
"#;

struct App {
    dir: Folder,
    home: PathBuf,
    addr: SocketAddr,
    sessions: u32,
}

fn git(repo: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(repo)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

impl App {
    fn new() -> Self {
        let dir = Folder::new();
        let home = dir.0.join("home");
        std::fs::create_dir_all(home.join(".omp/agent")).expect("made");
        std::fs::create_dir_all(dir.0.join("engine")).expect("made");
        std::fs::write(dir.0.join("engine.mjs"), ENGINE).expect("written");
        Self {
            addr: SocketAddr::from((Ipv4Addr::LOCALHOST, free_port())),
            home,
            dir,
            sessions: 0,
        }
    }

    /// Work of omp between two looks at the app: a session of its own repository with a commit.
    fn work(&mut self) {
        self.sessions += 1;
        let n = self.sessions;
        let repo = self.home.join(format!("repo{n}"));
        std::fs::create_dir_all(&repo).expect("made");
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("a"), "1\n2\n").expect("written");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "c"]);
        let folder = self.home.join(".omp/agent/sessions/w");
        std::fs::create_dir_all(&folder).expect("made");
        let cwd = json!({ "type": "session", "cwd": repo.to_string_lossy() });
        let turn = json!({ "type": "message", "message": { "model": "claude-x", "usage": { "input": n, "cost": { "total": 1 } } } });
        std::fs::write(
            folder.join(format!("{n}.jsonl")),
            format!("{cwd}\n{turn}\n"),
        )
        .expect("written");
    }

    /// The program in front and its engine, with the group `usage` owned by `owner`.
    fn start(&self, owner: &str) -> Child {
        let owners = self.dir.0.join(format!("{owner}.json"));
        std::fs::write(&owners, json!({ "usage": owner }).to_string()).expect("written");
        let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &self.addr.port().to_string(), "--owners"])
            .arg(&owners)
            .arg("--engine-folder")
            .arg(self.dir.0.join("engine"))
            .args(["--", "bun"])
            .arg(self.dir.0.join("engine.mjs"))
            .env("REPO", repo())
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("LUCID_DATA_ROOT", self.dir.0.join("data"))
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            .stdin(Stdio::piped())
            .env("GIT_CONFIG_GLOBAL", self.dir.0.join("none"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("LUCID_MAIN_PID")
            .env_remove("LUCID_ENGINE_NONCE")
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
        let line = format!("{}\n", json!({ "v": 1, "mainToken": TOKEN }));
        let mut input = child.stdin.take().expect("piped");
        tokio::spawn(async move { input.write_all(line.as_bytes()).await });
        child
    }

    async fn ask(&self, target: &str) -> Value {
        soon("the answer", async {
            loop {
                let mut client = connect_when_up(self.addr).await;
                let (status, _, body) = client
                    .ask(format!(
                        "GET {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\n\r\n",
                        self.addr
                    ))
                    .await;
                if status == 200 {
                    let body: Value = serde_json::from_slice(&body).expect("JSON");
                    // The engine may still be starting; its answers are the ones that count.
                    return body["data"].clone();
                }
                assert!([502, 503].contains(&status), "{status}");
                tokio::time::sleep(common::AGAIN).await;
            }
        })
        .await
    }

    /// What the two files hold: the transcripts of the ledger and the repositories of the count.
    fn lines(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let read = |name: &str| -> Value {
            let bytes = std::fs::read(self.home.join(".omp/agent").join(name)).expect("there");
            serde_json::from_slice(&bytes).expect("a whole file")
        };
        let keys = |v: &Value| v.as_object().expect("a map").keys().cloned().collect();
        (
            keys(&read("lucid-usage-ledger.json")),
            keys(&read("lucid-code-activity.json")["repos"]),
        )
    }

    /// Both reads of the group with `owner` as the owner.
    async fn look(&self, owner: &str) -> (Value, Value) {
        let mut door = self.start(owner);
        // The first answers after a start may still come while the engine comes up: ask until both have come.
        let usage = self.ask("/api/usage").await;
        let activity = self.ask("/api/code-activity?count=1").await;
        let by = if owner == "rust" {
            Value::Null
        } else {
            json!("typescript")
        };
        assert_eq!(
            (&usage["by"], &activity["by"]),
            (&by, &by),
            "answered by {owner}"
        );
        door.kill().await.expect("stopped");
        (usage, activity)
    }
}

#[tokio::test]
async fn the_owner_changes_there_and_back_and_no_line_is_lost() {
    common::limit_run();
    let mut app = App::new();
    app.work();
    app.work();
    let mut before = (BTreeSet::new(), BTreeSet::new());
    for (i, owner) in ["typescript", "rust", "typescript", "rust"]
        .into_iter()
        .enumerate()
    {
        let (usage, activity) = app.look(owner).await;
        let after = app.lines();
        assert!(
            after.0.is_superset(&before.0) && after.1.is_superset(&before.1),
            "{owner}: {before:?} -> {after:?}"
        );
        assert_eq!((after.0.len(), after.1.len()), (i + 2, i + 2), "{owner}");
        assert_eq!(usage["totals"]["turns"], json!(i + 2), "{owner}");
        assert_eq!(activity["totals"]["added"], json!(2 * (i + 2)), "{owner}");
        before = after;
        app.work();
    }
}

#[tokio::test]
async fn a_report_reaches_the_engine_when_this_program_owns_the_group() {
    common::limit_run();
    let app = App::new();
    let mut door = app.start("rust");
    let report = r#"{"provider":"p","headers":{}}"#;
    let status = soon("the answer", async {
        loop {
            let mut client = connect_when_up(app.addr).await;
            let (status, _, _) = client
                .ask(format!(
                    "POST /api/usage/limits/report HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\n\
                     Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{report}",
                    app.addr,
                    report.len()
                ))
                .await;
            if ![502, 503].contains(&status) {
                return status;
            }
            tokio::time::sleep(common::AGAIN).await;
        }
    })
    .await;
    assert_eq!(status, 200, "the engine takes it from this program");
    // Another method of a lent path goes to the engine too, which says here that it has no such route.
    let mut client = connect_when_up(app.addr).await;
    let (status, _, _) = client
        .ask(format!(
            "PUT /api/memory HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\n\
             Content-Type: application/json\r\nContent-Length: 0\r\n\r\n",
            app.addr
        ))
        .await;
    assert_eq!(status, 404);
    door.kill().await.expect("stopped");
}

#[tokio::test]
async fn an_owners_file_that_cannot_be_used_stops_the_program() {
    common::limit_run();
    let dir = Folder::new();
    let broken = dir.0.join("broken.json");
    std::fs::write(&broken, r#"{"usage":"nobody"}"#).expect("written");
    for owners in [broken, dir.0.join("none.json")] {
        let out = soon(
            "the program to end",
            Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
                .args(["--port", &free_port().to_string(), "--owners"])
                .arg(&owners)
                .arg("--engine-folder")
                .arg(&dir.0)
                .args(["--", "bun"])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .expect("runs");
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{said}");
        assert!(said.contains("cannot start: the owners in"), "{said}");
    }
}
