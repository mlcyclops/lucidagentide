// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A group that changes its owner while the program runs, and the calls this program makes to the engine. The engine is
//! a stand-in run by bun with the real engine's own modules for its part (`desktop/engine_owners.ts`), for the start
//! line and for the calls (`desktop/internal_routes.ts`).

mod common;

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use common::{AGAIN, Conn, Folder, connect_when_up, door, repo, soon, up};
use lucid_base::common_lock::group_lock;
use lucid_engine::engine::{EngineCommand, EngineState, HandOver, supervise};
use lucid_engine::internal::{Block, CallError, InternalCalls};
use lucid_engine::link::SocketFolder;
use lucid_engine::old_engine::LastEngine;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::{oneshot, watch};

const ENGINE: &str = r#"
const { appendFileSync } = require("node:fs");
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const { takeHandoff } = await import(desktop + "/engine_handoff.ts");
const owners = await import(desktop + "/engine_owners.ts");
const { handleInternal } = await import(desktop + "/internal_routes.ts");
const note = (file, text) => appendFileSync(data + "/" + file, text + "\n");
const line = await takeHandoff();
// It ends with the program that started it, as the engine does.
const { parentAlive, parentWatchConfig } = await import(desktop + "/parent_watch.ts");
const watch = parentWatchConfig(process.env, process.pid);
setInterval(() => { if (!parentAlive(watch.pid, (pid) => process.kill(pid, 0))) process.exit(0); }, watch.intervalMs);
try {
  owners.takeOwners(line.owners, owners.readOwnerTable(desktop + "/.."));
  await owners.lockGroups(data, 0);
} catch (e) { console.error(e.message); process.exit(1); }
let session = "s1";
const calls = {
  token: line.internalToken,
  restartAgent: () => { note("calls", "restart"); session = null; },
  reloadCredentials: () => note("calls", "reload"),
  recordBlock: (b) => { note("calls", JSON.stringify(b)); return { id: "b1" }; },
  currentSession: () => session,
  cloneRepo: async (url) => {
    if (url === "die") process.exit(7);
    return url === "good" ? { ok: true, path: data } : { ok: false, error: "no such repository" };
  },
};
Bun.serve({ unix: line.engineSocket, idleTimeout: 0, async fetch(req) {
  const path = new URL(req.url).pathname;
  if (path === "/api/health") return Response.json({ ok: true, nonce: process.env.LUCID_ENGINE_NONCE });
  const internal = await handleInternal(req, path, calls);
  if (internal) return internal;
  const refused = owners.refusedRequest(req.method, path);
  if (refused) return owners.notOwnerReply(refused);
  if (req.method === "GET") return Response.json({ ok: true });
  const id = await req.text();
  await Bun.sleep(3); // as a write that takes its time
  owners.mustOwn("skills");
  note("written", id);
  return Response.json({ ok: true });
} });
"#;

/// What the front door is started with in place of the TypeScript engine.
fn engine() -> [String; 4] {
    let desktop = repo().join("desktop");
    let desktop = desktop.to_str().expect("UTF-8").to_owned();
    ["bun".into(), "-e".into(), ENGINE.into(), desktop]
}

fn lines(file: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// Whether nobody holds the group.
fn free(data: &Path, group: &str) -> bool {
    let lock = group_lock(data, group, Duration::ZERO).expect("a lock file");
    lock.is_some()
}

const SKILLS: &str = "/api/usercommand";
const ROUNDS: usize = 15;

async fn write(addr: SocketAddr, id: usize) -> (u16, String) {
    let id = format!("\"{id}\"");
    let request = format!(
        "POST {SKILLS} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{id}",
        id.len()
    );
    let (code, _, body) = connect_when_up(addr).await.ask(request).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    let code_name = body["code"].as_str().unwrap_or_default();
    (code, code_name.to_owned())
}

/// Writes without a pause while the group goes there and back: what was confirmed is in the file once, what was
/// refused is not, and at no moment do both sides hold the group.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_write_is_lost_or_done_twice_while_the_owner_changes_there_and_back() {
    let data = Folder::new();
    let file = data.0.join("owners.json");
    std::fs::write(&file, "{}").expect("written");
    let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
    let addr = probe.expect("binds").local_addr().expect("bound");
    let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
        .args(["--port", &addr.port().to_string(), "--owners"])
        .arg(&file)
        .arg("--engine-folder")
        .arg(&data.0)
        .arg("--")
        .args(engine())
        .env_remove("LUCID_MAIN_PID")
        .env("LUCID_DATA_ROOT", &data.0)
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("starts");
    let mut input = program.stdin.take().expect("piped");
    let reaches = async |code: u16| {
        soon("the owner", async {
            // Writes that nobody counts.
            while write(addr, 0).await.0 != code {
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
    };
    reaches(200).await;

    let done = Arc::new(AtomicBool::new(false));
    let next = Arc::new(AtomicUsize::new(1));
    let writers: Vec<_> = (0..4)
        .map(|_| {
            let (done, next) = (Arc::clone(&done), Arc::clone(&next));
            tokio::spawn(async move {
                let mut answers = Vec::new();
                while !done.load(Ordering::Relaxed) {
                    let id = next.fetch_add(1, Ordering::Relaxed);
                    answers.push((id, write(addr, id).await));
                    // The number of connections of a test is limited.
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
                answers
            })
        })
        .collect();
    for round in 0..ROUNDS {
        for (owners, code) in [(r#"{ "skills": "rust" }"#, 501), ("{}", 200)] {
            std::fs::write(&file, owners).expect("written");
            input.write_all(b"owners\n").await.expect("it reads");
            reaches(code).await;
            assert!(!free(&data.0, "skills"), "{round}: exactly one holds it");
            // The other groups stay where they are.
            let other = format!("GET /api/usage HTTP/1.1\r\nHost: {addr}\r\n\r\n");
            let mut client = connect_when_up(addr).await;
            assert_ne!(client.ask(other).await.0, 501, "{round}");
            // Time for some writes, so that the next change comes in the middle of them.
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }
    // A file that cannot be used changes nothing.
    std::fs::write(&file, r#"{ "skills": "nobody" }"#).expect("written");
    input.write_all(b"owners\n").await.expect("it reads");
    tokio::time::sleep(Duration::from_millis(200)).await;
    done.store(true, Ordering::Relaxed);

    let mut answers = Vec::new();
    for writer in writers {
        answers.extend(writer.await.expect("it ends"));
    }
    assert_eq!(write(addr, 0).await.0, 200, "still the same owner");
    let written = lines(&data.0.join("written"));
    let written: Vec<&String> = written.iter().filter(|id| *id != "\"0\"").collect();
    let once: BTreeSet<&String> = written.iter().copied().collect();
    assert_eq!(
        once.len(),
        written.len(),
        "nothing is written twice: {written:?}"
    );
    let mut counts = std::collections::BTreeMap::new();
    for (id, (code, name)) in &answers {
        *counts.entry((*code, name.as_str())).or_insert(0) += 1;
        let there = once.contains(&format!("\"{id}\""));
        match code {
            200 => assert!(there, "{id} was confirmed and is lost"),
            // Not passed on.
            501 | 503 => assert!(!there, "{id} was refused and is written ({name})"),
            // It may have reached the engine, and the client was told so.
            502 => {}
            _ => panic!("{id}: {code} {name}"),
        }
    }
    println!("{ROUNDS} times there and back: {counts:?}");
    assert!(counts[&(200, "")] > 50, "{counts:?}");
    assert!(counts[&(501, "route_not_served")] > 10, "{counts:?}");
    program.kill().await.expect("it can be killed");
    soon("the group to be free", async {
        while !free(&data.0, "skills") {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
}

#[tokio::test]
async fn owners_that_cannot_be_used_stop_the_start() {
    let data = Folder::new();
    let file = data.0.join("owners.json");
    let file = file.to_str().expect("UTF-8");
    let folder = data.0.to_str().expect("UTF-8");
    for (text, reason) in [
        (None, "cannot be read"),
        (Some("{"), "cannot be used"),
        (Some(r#"{ "games": "rust" }"#), "there is no group"),
        (Some(r#"{ "skills": "nobody" }"#), "unknown variant"),
        (Some(r#"{ "center": "rust" }"#), "cannot run without"),
    ] {
        if let Some(text) = text {
            std::fs::write(file, text).expect("written");
        }
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let port = probe.expect("binds").local_addr().expect("bound").port();
        let out = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &port.to_string(), "--owners", file])
            .args(["--engine-folder", folder, "--", "lucid-no-such-program"])
            .env("LUCID_DATA_ROOT", folder)
            .output();
        let out = soon("the end", out).await.expect("runs");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{error}");
        assert!(error.contains(reason), "{error}");
    }
}

#[tokio::test]
async fn an_engine_is_not_started_while_somebody_else_holds_its_group_or_ours() {
    for ours in ["{}", r#"{ "skills": "rust" }"#] {
        let data = Folder::new();
        let held = group_lock(&data.0, "skills", Duration::ZERO).expect("a lock");
        let running = Running::start(&data, ours).await;
        let mut state = running.engine.clone();
        let down = state.wait_for(|s| matches!(s, EngineState::Down(r) if r.contains("next try")));
        drop(soon("a reason", down).await.expect("supervised"));
        drop(held.expect("free"));
        running.up().await;
        running.stop().await;
    }
}

const TOKEN: &str = "internal-token-of-this-start-0123";

/// A supervised engine in this process.
struct Running {
    engine: watch::Receiver<EngineState>,
    port: u16,
    stop: oneshot::Sender<()>,
    supervisor: tokio::task::JoinHandle<()>,
}

impl Running {
    async fn start(data: &Folder, owners: &str) -> Self {
        common::limit_run();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let listener = listener.expect("binds");
        let port = listener.local_addr().expect("bound").port();
        let table = OwnerTable::embedded().with_owners(owners).expect("owners");
        let (_, wanted) = watch::channel(table);
        let (switch, served) = OwnerSwitch::new(&data.0, wanted);
        let (state, engine) = watch::channel(EngineState::Down("not yet".to_owned()));
        let front = FrontDoor::new(port, engine.clone(), served, Limits::default());
        tokio::spawn(front.serve(listener));
        // The stand-in finds the data folder as the engine does.
        let args = engine_args(&data.0);
        let what = HandOver {
            public_port: port,
            nonce: "nonce".to_owned(),
            main_token: "m".repeat(32),
            vault_token: None,
            settings_token: None,
            internal_token: Some(TOKEN.to_owned()),
        };
        let command = EngineCommand {
            program: "bun".into(),
            args: args.into_iter().map(Into::into).collect(),
            folder: data.0.clone(),
        };
        let sockets = SocketFolder::new(&data.0).expect("a name");
        let old = LastEngine::new(&data.0, port, "nonce");
        let (stop, stopped) = oneshot::channel::<()>();
        let supervisor = tokio::spawn(supervise(
            command,
            what,
            sockets,
            old,
            switch,
            state,
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            engine,
            port,
            stop,
            supervisor,
        }
    }

    async fn up(&self) {
        let mut state = self.engine.clone();
        let up = state.wait_for(|s| matches!(s, EngineState::Up(_)));
        drop(soon("the engine", up).await.expect("supervised"));
    }

    fn calls(&self, token: &str) -> InternalCalls {
        InternalCalls::new(self.engine.clone(), self.port, token)
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        soon("the end", self.supervisor).await.expect("it ends");
    }
}

/// `bun -e` with the data folder as an argument: this process cannot change its own environment for one engine.
fn engine_args(data: &Path) -> Vec<String> {
    let [_, _, script, desktop] = engine();
    let env = "process.env.LUCID_DATA_ROOT = process.argv.at(-2);\n";
    let data = data.to_str().expect("UTF-8").to_owned();
    vec!["-e".to_owned(), format!("{env}{script}"), data, desktop]
}

#[tokio::test]
async fn each_internal_call_does_its_work_and_only_with_its_token() {
    let data = Folder::new();
    let running = Running::start(&data, "{}").await;
    let calls = running.calls(TOKEN);
    running.up().await;
    let block = Block {
        tool: "skill_import",
        severity: "high",
        findings: "1",
        reason: "a test",
        session_id: Some("s1"),
    };

    // The page's token and any other are refused, and nothing is done.
    for wrong in ["", &"m".repeat(32), "another-token-of-this-start-01234"] {
        let calls = running.calls(wrong);
        let refused = Err(CallError::Refused("status 403".to_owned()));
        assert_eq!(calls.restart_agent().await, refused);
        assert_eq!(calls.reload_credentials().await, refused);
        assert!(calls.record_block(&block).await.is_err());
        assert!(calls.current_session().await.is_err());
        assert!(calls.clone_repository("good").await.is_err());
    }
    // Neither does the public port pass them on, whatever the token.
    let mut client = Conn::open((Ipv4Addr::LOCALHOST, running.port).into()).await;
    for path in [
        "/internal/agent/restart",
        "/internal/credentials/reload",
        "/internal/security/block",
        "/internal/session",
        "/internal/workspace/clone",
        "/x/../internal/session",
        "/%2e/internal/session",
    ] {
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nx-lucid-internal: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}",
            running.port
        );
        assert_eq!(client.ask(request).await.0, 403, "{path}");
        client = Conn::open((Ipv4Addr::LOCALHOST, running.port).into()).await;
    }
    let done = data.0.join("calls");
    assert_eq!(lines(&done), [""; 0], "nothing was done");

    assert_eq!(calls.current_session().await, Ok(Some("s1".to_owned())));
    assert_eq!(calls.restart_agent().await, Ok(()));
    assert_eq!(calls.current_session().await, Ok(None));
    assert_eq!(calls.reload_credentials().await, Ok(()));
    assert_eq!(calls.record_block(&block).await, Ok("b1".to_owned()));
    let seen = lines(&done);
    assert_eq!(seen[..2], ["restart", "reload"]);
    let seen: Value = serde_json::from_str(&seen[2]).expect("JSON");
    assert_eq!(
        seen,
        json!({ "tool": "skill_import", "severity": "high", "findings": "1", "reason": "a test", "sessionId": "s1" })
    );
    assert_eq!(calls.clone_repository("good").await, Ok(data.0.clone()));
    let refused = CallError::Refused("no such repository".to_owned());
    assert_eq!(calls.clone_repository("bad").await, Err(refused));
    assert!(!format!("{calls:?}").contains(TOKEN));
    // Whatever the client had there is replaced.
    let mut headers = hyper::HeaderMap::new();
    headers.insert(
        "x-lucid-internal",
        hyper::header::HeaderValue::from_static("x"),
    );
    calls.mark(&mut headers).expect("a header");
    let marks: Vec<_> = headers.get_all("x-lucid-internal").iter().collect();
    assert_eq!(marks, [TOKEN]);
    assert!(!format!("{headers:?}").contains(TOKEN));

    // An engine that ends while it works, and one that is not there.
    let cut = calls.clone_repository("die").await;
    assert!(matches!(cut, Err(CallError::NoAnswer(_))), "{cut:?}");
    let engine = running.engine.clone();
    let port = running.port;
    running.stop().await;
    let gone = InternalCalls::new(engine, port, TOKEN)
        .restart_agent()
        .await;
    assert!(matches!(gone, Err(CallError::NotSent(_))), "{gone:?}");
    assert_eq!(lines(&done).len(), 3, "nothing was asked twice");
}

/// The token goes only to the engine this program has started.
#[tokio::test]
async fn an_engine_of_somebody_else_is_never_asked() {
    let engine = common::SmallEngine::start(|mut c| async move {
        c.rest_of_it().await;
    })
    .await;
    let table = OwnerTable::embedded();
    let door = door(up(engine.addr), table, Limits::default()).await;
    let calls = InternalCalls::new(door.engine.subscribe(), engine.addr.port(), TOKEN);
    let refused = calls.current_session().await;
    assert!(matches!(refused, Err(CallError::NotSent(_))), "{refused:?}");
    assert_eq!(engine.accepted(), 0);
}
