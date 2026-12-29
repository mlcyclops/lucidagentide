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
use lucid_engine::engine::{EngineCommand, EngineState, FirstStart, HandOver, supervise};
use lucid_engine::internal::{
    Block, CallError, CommandEvent, CommandMode, InternalCalls, ReachoutKind,
};
use lucid_engine::link::SocketFolder;
use lucid_engine::old_engine::DataFolder;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::{Owner, OwnerTable};
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::start_line::Told;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::{oneshot, watch};

const ENGINE: &str = r#"
const { appendFileSync, existsSync, readFileSync } = require("node:fs");
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const { engineProof, takeHandoff } = await import(desktop + "/engine_handoff.ts");
const owners = await import(desktop + "/engine_owners.ts");
const { handleInternal } = await import(desktop + "/internal_routes.ts");
const note = (file, text) => appendFileSync(data + "/" + file, text + "\n");
const line = await takeHandoff();
note("starts", "start");
// It ends with the program that started it, as the engine does.
const { parentAlive, parentWatchConfig } = await import(desktop + "/parent_watch.ts");
const watch = parentWatchConfig(process.env, process.pid);
setInterval(() => { if (!parentAlive(watch.pid, (pid) => process.kill(pid, 0))) process.exit(0); }, watch.intervalMs);
try {
  if (line.owners.knowledge === "rust" && existsSync(data + "/refuse")) throw new Error("not with these owners");
  owners.takeOwners(line.owners, owners.readOwnerTable(desktop + "/.."));
  await owners.takeGroups(data, line.publicPort, 0);
} catch (e) { console.error(e.message); process.exit(1); }
let session = "s1";
const calls = {
  token: line.internalToken,
  restartAgent: () => { note("calls", "restart"); session = null; },
  reloadCredentials: () => note("calls", "reload"),
  recordBlock: (b) => { note("calls", JSON.stringify(b)); return { id: "b1" }; },
  securityEvent: (e) => note("calls", JSON.stringify(e)),
  commandEvent: (event, fields) => note("calls", JSON.stringify({ event, ...fields })),
  // The folder asked for decides how long the list is.
  discoverSkills: async (workspace) => {
    const one = { name: "one", description: "", source: "native:project", filePath: workspace + "/SKILL.md", baseDir: workspace };
    if (workspace.endsWith("large")) return Array(1000).fill({ ...one, description: "x".repeat(1000) });
    if (workspace.endsWith("huge")) return Array(5000).fill({ ...one, description: "x".repeat(1000) });
    return [{ ...one, nativeInvocation: "/skill:one", hide: false }, one];
  },
  currentSession: () => session,
  busy: () => {
    const how = existsSync(data + "/busy") ? readFileSync(data + "/busy", "utf8") : null;
    if (how === "refuse") throw new Error("this test refuses the answer");
    while (how === "hang") Bun.sleepSync(1000);
    if (how === "long") return "x".repeat(65536);
    return how === null ? null : "a test is running";
  },
  cloneRepo: async (url) => {
    if (url === "die") process.exit(7);
    return url === "good" ? { ok: true, path: data } : { ok: false, error: "no such repository" };
  },
};
Bun.serve({ unix: line.engineSocket, idleTimeout: 0, async fetch(req) {
  const path = new URL(req.url).pathname;
  if (path === "/api/health") return Response.json({ ok: true, nonce: process.env.LUCID_ENGINE_NONCE, owns: owners.takenGroups(), proof: engineProof(line.engineSecret, req.headers.get("x-lucid-challenge")) });
  const internal = await handleInternal(req, path, calls);
  if (internal) return internal;
  const refused = owners.refusedRequest(req.method, path);
  if (refused) return owners.notOwnerReply(refused);
  if (req.method === "GET") return Response.json({ ok: true });
  const id = await req.text();
  await Bun.sleep(id === "slow" ? 1000 : 25); // as a write that takes its time
  owners.mustOwn("knowledge");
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

/// A write of the group `knowledge`, which has files and which no part of this program serves.
const WRITE: &str = "/api/kb/create";
const ROUNDS: usize = 15;

async fn write(addr: SocketAddr, id: usize) -> (u16, String) {
    let id = format!("\"{id}\"");
    let request = format!(
        "POST {WRITE} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{id}",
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
        .env_remove("LUCID_ENGINE_HANDOFF")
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
                    // The number of connections of a test is limited, and on a loaded machine the changes take
                    // long: after many writes they come further apart.
                    let pause = if id < 2_000 { 15 } else { 300 };
                    tokio::time::sleep(Duration::from_millis(pause)).await;
                }
                answers
            })
        })
        .collect();
    for round in 0..ROUNDS {
        for (owners, code) in [(r#"{ "knowledge": "rust" }"#, 501), ("{}", 200)] {
            std::fs::write(&file, owners).expect("written");
            input.write_all(b"owners\n").await.expect("it reads");
            reaches(code).await;
            assert_eq!(free(&data.0, "knowledge"), code == 200, "{round}");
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
            // 502 as well: a request on its way is answered before the engine is ended.
            _ => panic!("{id}: {code} {name}"),
        }
    }
    println!("{ROUNDS} times there and back: {counts:?}");
    assert!(counts[&(200, "")] > 40, "{counts:?}");
    assert!(counts[&(501, "route_not_served")] > 10, "{counts:?}");
    program.kill().await.expect("it can be killed");
    soon("the group to be free", async {
        while !free(&data.0, "knowledge") {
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
        (Some(r#"{ "settings": "rust" }"#), "cannot run without"),
    ] {
        if let Some(text) = text {
            std::fs::write(file, text).expect("written");
        }
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let port = probe.expect("binds").local_addr().expect("bound").port();
        let out = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &port.to_string(), "--owners", file])
            .args(["--engine-folder", folder, "--", "lucid-no-such-program"])
            .env_remove("LUCID_ENGINE_HANDOFF")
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
    for ours in ["{}", r#"{ "knowledge": "rust" }"#] {
        let data = Folder::new();
        let held = group_lock(&data.0, "knowledge", Duration::ZERO).expect("a lock");
        let running = Running::start(&data, ours).await;
        let mut state = running.engine.clone();
        let down = state.wait_for(|s| matches!(s, EngineState::Down(r) if r.contains("next try")));
        drop(soon("a reason", down).await.expect("supervised"));
        drop(held.expect("free"));
        running.up().await;
        running.stop().await;
    }
}

#[tokio::test]
async fn owners_the_engine_does_not_start_with_give_way_to_the_last_ones() {
    let data = Folder::new();
    let refuse = data.0.join("refuse");
    std::fs::write(&refuse, "").expect("written");
    let running = Running::start(&data, "{}").await;
    running.up().await;
    running.wish(r#"{ "knowledge": "rust" }"#);
    let starts = data.0.join("starts");
    soon("two tries and the way back", async {
        while lines(&starts).len() < 4 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    running.owned_by(Owner::Typescript).await;
    let addr = (Ipv4Addr::LOCALHOST, running.port).into();
    assert_eq!(write(addr, 1).await.0, 200, "it writes again");
    // The next wish counts, also when it is the same one.
    std::fs::remove_file(&refuse).expect("it is ours");
    running.wish(r#"{ "knowledge": "rust" }"#);
    running.owned_by(Owner::Rust).await;
    assert_eq!(write(addr, 2).await.0, 501, "it has moved");
    assert_eq!(lines(&starts).len(), 5);
    running.stop().await;
}

#[tokio::test]
async fn a_group_waits_for_a_busy_engine_and_a_wish_taken_back_ends_nothing() {
    let data = Folder::new();
    let (busy, starts) = (data.0.join("busy"), data.0.join("starts"));
    std::fs::write(&busy, "").expect("written");
    let running = Running::start(&data, "{}").await;
    running.up().await;
    let addr = (Ipv4Addr::LOCALHOST, running.port).into();
    let said = running.calls(TOKEN).busy().await;
    assert_eq!(said, Ok(Some("a test is running".to_owned())));
    running.wish(r#"{ "knowledge": "rust" }"#);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(write(addr, 1).await.0, 200, "it goes on");
    running.wish("{}");
    std::fs::remove_file(&busy).expect("it is ours");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(lines(&starts).len(), 1, "nothing to change");

    // Taken back while the engine still answers a request.
    let slow = tokio::spawn(async move {
        let request = format!(
            "POST {WRITE} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 4\r\n\r\nslow"
        );
        connect_when_up(addr).await.ask(request).await.0
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    running.wish(r#"{ "knowledge": "rust" }"#);
    let mut state = running.engine.clone();
    let down = state.wait_for(|s| matches!(s, EngineState::Down(_)));
    drop(soon("the change", down).await.expect("supervised"));
    running.wish("{}");
    assert_eq!(slow.await.expect("it ends"), 200, "it is answered");
    running.up().await;
    assert_eq!(write(addr, 2).await.0, 200, "the same engine goes on");
    assert_eq!(lines(&starts).len(), 1, "it was not ended");

    running.wish(r#"{ "knowledge": "rust" }"#);
    running.owned_by(Owner::Rust).await;
    assert_eq!(lines(&starts).len(), 2);
    running.stop().await;
}

#[tokio::test]
async fn an_engine_that_refuses_the_question_is_busy_and_one_that_hangs_is_ended() {
    for (how, moves) in [("refuse", false), ("hang", true)] {
        let data = Folder::new();
        let busy = data.0.join("busy");
        std::fs::write(&busy, how).expect("written");
        let running = Running::start(&data, "{}").await;
        running.up().await;
        running.wish(r#"{ "knowledge": "rust" }"#);
        if !moves {
            // Longer than a silent one gets.
            tokio::time::sleep(Duration::from_secs(6)).await;
            assert_eq!(lines(&data.0.join("starts")).len(), 1, "it goes on");
            std::fs::remove_file(&busy).expect("it is ours");
        }
        running.owned_by(Owner::Rust).await;
        assert_eq!(lines(&data.0.join("starts")).len(), 2, "{how}");
        running.stop().await;
    }
}

/// With nothing switched a second LUCID on the folder runs beside the first. While both run nothing moves, and the first
/// goes on as before. Once a group has moved, no engine that would own it starts.
#[tokio::test]
async fn two_on_one_folder_share_it_until_a_group_moves() {
    let data = Folder::new();
    let first = Running::start(&data, "{}").await;
    first.up().await;
    let second = Running::start(&data, "{}").await;
    second.up().await;
    let starts = data.0.join("starts");
    assert_eq!(lines(&starts).len(), 2);
    first.wish(r#"{ "knowledge": "rust" }"#);
    // Both tries fail before an engine is started.
    soon("the way back", async {
        while lines(&starts).len() < 3 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    first.owned_by(Owner::Typescript).await;
    second.up().await;
    second.stop().await;

    first.wish(r#"{ "knowledge": "rust" }"#);
    first.owned_by(Owner::Rust).await;
    let second = Running::start(&data, "{}").await;
    let mut state = second.engine.clone();
    let down = state.wait_for(|s| matches!(s, EngineState::Down(r) if r.contains("next try")));
    drop(soon("a reason", down).await.expect("supervised"));
    first.stop().await;
    second.up().await;
    second.stop().await;
}

/// As the app starts the program: it gives up when the engine does not come up, but not because of the owners.
#[tokio::test]
async fn owners_that_never_worked_give_way_to_the_table_and_the_user_is_told() {
    let data = Folder::new();
    let file = data.0.join("owners.json");
    std::fs::write(&file, r#"{ "knowledge": "rust" }"#).expect("written");
    std::fs::write(data.0.join("refuse"), "").expect("written");
    let port = common::free_port();
    let log = std::fs::File::create(data.0.join("log")).expect("a file");
    let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
        .args(["--port", &port.to_string(), "--owners"])
        .arg(&file)
        .arg("--engine-folder")
        .arg(&data.0)
        .arg("--")
        .args(engine())
        .env_remove("LUCID_MAIN_PID")
        .env("LUCID_ENGINE_HANDOFF", "stdin")
        .env("LUCID_DATA_ROOT", &data.0)
        .stdin(Stdio::piped())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()
        .expect("starts");
    let mut input = program.stdin.take().expect("piped");
    let line = format!("{{\"v\":1,\"mainToken\":\"{}\"}}\n", "m".repeat(32));
    input.write_all(line.as_bytes()).await.expect("it reads");
    let addr = (Ipv4Addr::LOCALHOST, port).into();
    soon("an engine", async {
        while write(addr, 1).await.0 != 200 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    assert_eq!(lines(&data.0.join("starts")).len(), 3);
    let told = "[front-door] for the user: The engine did not start with the changed settings";
    soon("the message", async {
        while !lines(&data.0.join("log"))
            .iter()
            .any(|l| l.starts_with(told))
        {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    program.kill().await.expect("it can be killed");
}

const TOKEN: &str = "internal-token-of-this-start-0123";

/// A supervised engine in this process.
struct Running {
    want: watch::Sender<OwnerTable>,
    served: watch::Receiver<OwnerTable>,
    engine: watch::Receiver<EngineState>,
    port: u16,
    stop: oneshot::Sender<()>,
    supervisor: tokio::task::JoinHandle<Result<(), String>>,
}

impl Running {
    async fn start(data: &Folder, owners: &str) -> Self {
        common::limit_run();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        let listener = listener.expect("binds");
        let port = listener.local_addr().expect("bound").port();
        let table = OwnerTable::embedded().with_owners(owners).expect("owners");
        let (want, wanted) = watch::channel(table);
        let (switch, served) = OwnerSwitch::new(&data.0, wanted);
        let (state, engine) = watch::channel(EngineState::Down("not yet".to_owned()));
        let front = FrontDoor::new(port, engine.clone(), served.clone(), Limits::default());
        tokio::spawn(front.serve(listener));
        // The stand-in finds the data folder as the engine does.
        let args = engine_args(&data.0);
        let what = HandOver {
            public_port: port,
            nonce: "nonce".to_owned(),
            told: Told {
                main_token: "m".repeat(32),
                ..Told::default()
            },
            internal_token: Some(TOKEN.to_owned()),
        };
        let command = EngineCommand {
            program: "bun".into(),
            args: args.into_iter().map(Into::into).collect(),
            folder: data.0.clone(),
        };
        let sockets = SocketFolder::new(&data.0, port).expect("a name");
        let old = DataFolder::new(&data.0, port, "nonce");
        let (stop, stopped) = oneshot::channel::<()>();
        let supervisor = tokio::spawn(supervise(
            command,
            FirstStart::Repeat,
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
            want,
            served,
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

    fn wish(&self, owners: &str) {
        let table = OwnerTable::embedded().with_owners(owners);
        self.want.send_replace(table.expect("owners"));
    }

    /// Until this program or the engine owns the group, and the engine is up.
    async fn owned_by(&self, owner: Owner) {
        let mut served = self.served.clone();
        let there = served.wait_for(|t| t.owner_of("POST", WRITE) == owner);
        drop(soon("the owner", there).await.expect("supervised"));
        self.up().await;
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        let ended = soon("the end", self.supervisor).await.expect("it ends");
        ended.expect("as it was told");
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

    let project = data.0.join("project");

    // The page's token and any other are refused, and nothing is done.
    for wrong in ["", &"m".repeat(32), "another-token-of-this-start-01234"] {
        let calls = running.calls(wrong);
        let refused = Err(CallError::Refused("status 403".to_owned()));
        assert_eq!(calls.restart_agent().await, refused);
        assert_eq!(calls.reload_credentials().await, refused);
        assert!(calls.record_block(&block).await.is_err());
        assert!(calls.current_session().await.is_err());
        assert_eq!(
            calls.busy().await,
            Err(CallError::Refused("status 403".to_owned()))
        );
        assert!(calls.clone_repository("good").await.is_err());
        let fetch = calls.record_reachout(ReachoutKind::ReportFetch, FETCHED);
        assert_eq!(fetch.await, refused);
        assert_eq!(calls.command_event(CREATED).await, refused);
        assert!(calls.discover_skills(&project).await.is_err());
    }
    // Neither does the public port pass them on, whatever the token.
    let mut client = Conn::open((Ipv4Addr::LOCALHOST, running.port).into()).await;
    for path in [
        "/internal/agent/restart",
        "/internal/credentials/reload",
        "/internal/security/block",
        "/internal/session",
        "/internal/busy",
        "/internal/workspace/clone",
        "/internal/security/event",
        "/internal/command/event",
        "/internal/skills/discover",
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
    assert_eq!(calls.busy().await, Ok(None));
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

    events_are_noted(&calls, &done).await;
    skills_are_found(&calls, &data.0).await;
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
    assert_eq!(lines(&done).len(), 6, "nothing was asked twice");
}

const FETCHED: &str = "report: git fetch host.invalid (ok)";
const CREATED: CommandEvent<'static> = CommandEvent::Created {
    name: "fix",
    mode: CommandMode::Send,
};

/// The calls that only write something down, each as the engine's functions get it.
async fn events_are_noted(calls: &InternalCalls, done: &Path) {
    let before = lines(done).len();
    let fetch = calls.record_reachout(ReachoutKind::ReportFetch, FETCHED);
    assert_eq!(fetch.await, Ok(()), "a fetch");
    let long = "x".repeat(301);
    let listed = calls.record_reachout(ReachoutKind::ReportPrList, &long);
    let refused = Err(CallError::Refused("not a security event".to_owned()));
    assert_eq!(listed.await, refused, "too long");
    assert_eq!(calls.command_event(CREATED).await, Ok(()), "created");
    let rejected = CommandEvent::Rejected {
        name: "",
        reason: "invalid",
    };
    assert_eq!(calls.command_event(rejected).await, Ok(()), "rejected");
    let noted: Vec<Value> = lines(done)[before..]
        .iter()
        .map(|l| serde_json::from_str(l).expect("JSON"))
        .collect();
    assert_eq!(
        noted,
        [
            json!({ "category": "egress", "decision": "allow", "severity": "info", "type": "report_fetch", "tool": "git", "reason": "report: git fetch host.invalid (ok)" }),
            json!({ "event": "command_created", "name": "fix", "mode": "send" }),
            json!({ "event": "command_rejected", "name": "", "reason": "invalid" }),
        ],
        "the refused one is not among them"
    );
}

async fn skills_are_found(calls: &InternalCalls, data: &Path) {
    let project = data.join("project");
    let found = calls.discover_skills(&project).await.expect("found");
    let [first, second] = &found[..] else {
        panic!("two skills: {found:?}");
    };
    assert_eq!(
        (&*first.name, &*first.source),
        ("one", "native:project"),
        "the texts"
    );
    assert_eq!(
        (&first.base_dir, &first.file_path),
        (&project, &project.join("SKILL.md")),
        "the paths"
    );
    let invoked = [&first.native_invocation, &second.native_invocation];
    assert_eq!(
        invoked.map(Option::as_deref),
        [Some("/skill:one"), None],
        "one has a name of its own"
    );
    // More than any other answer may have, and more than this one may.
    let large = calls.discover_skills(&data.join("large")).await;
    assert_eq!(large.map(|s| s.len()), Ok(1000), "about 1 MiB");
    let huge = calls.discover_skills(&data.join("huge")).await;
    assert!(matches!(huge, Err(CallError::NoAnswer(_))), "{huge:?}");
    // The larger limit is for this list alone.
    std::fs::write(data.join("busy"), "long").expect("written");
    let busy = calls.busy().await;
    assert!(matches!(busy, Err(CallError::NoAnswer(_))), "{busy:?}");
    std::fs::remove_file(data.join("busy")).expect("removed");
    let relative = calls.discover_skills(Path::new("project")).await;
    assert_eq!(
        relative,
        Err(CallError::Refused("no full path".to_owned())),
        "a relative path"
    );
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
