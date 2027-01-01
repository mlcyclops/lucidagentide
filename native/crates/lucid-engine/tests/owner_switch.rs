// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A group that changes its owner while the program runs, a group that two programs own together, and the calls this
//! program makes to the engine. The engine is a stand-in run by bun with the real engine's own modules for its part
//! (`desktop/engine_owners.ts`), for the start line and for the calls (`desktop/internal_routes.ts`).

mod common;
#[cfg(unix)]
#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use common::{AGAIN, Conn, Folder, connect_when_up, door, free_port, repo, soon, up};
use lucid_base::common_lock::{FileLock, group_lock};
use lucid_engine::engine::{EngineCommand, EngineState, FirstStart, HandOver, supervise};
use lucid_engine::internal::{
    Block, CallError, ChatAsk, CommandEvent, CommandMode, CreatorMode, EndedTurn, InternalCalls,
    Ran, ReachoutKind,
};
use lucid_engine::link::SocketFolder;
use lucid_engine::old_engine::DataFolder;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::{Owner, OwnerTable};
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::start_line::Told;
use lucid_policy::incident_report::{IncidentInput, IncidentKind, IncidentOutcome};
use lucid_policy::incident_store::{INCIDENT_KEEP, list_incidents, record_incident};
use lucid_skills::lock::Locks;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::TcpListener;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{oneshot, watch};

const ENGINE: &str = r#"
const { appendFileSync, existsSync, readFileSync } = require("node:fs");
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const { engineProof, takeHandoff } = await import(desktop + "/engine_handoff.ts");
const owners = await import(desktop + "/engine_owners.ts");
const { handleInternal } = await import(desktop + "/internal_routes.ts");
const note = (file, text) => appendFileSync(data + "/" + file, text + "\n");
const line = await takeHandoff();
// The group that no part of the front door serves.
const unserved = "knowledge";
note("starts", "start");
require("node:fs").writeFileSync(data + "/engine-pid-" + line.publicPort, String(process.pid));
// It ends with the program that started it, as the engine does.
const { parentAlive, parentWatchConfig } = await import(desktop + "/parent_watch.ts");
const watch = parentWatchConfig(process.env, process.pid);
setInterval(() => { if (!parentAlive(watch.pid, (pid) => process.kill(pid, 0))) process.exit(0); }, watch.intervalMs);
// As an engine that crashes, when a test says so.
setInterval(() => { if (existsSync(data + "/die")) { require("node:fs").rmSync(data + "/die"); process.exit(7); } }, 20);
// As an engine that hangs at its start.
if (line.owners[unserved] === "rust" && existsSync(data + "/hang")) await new Promise(() => {});
try {
  if (line.owners.usage === "rust" && existsSync(data + "/refuse-usage")) throw new Error("not with usage in Rust");
  if (line.owners[unserved] === "rust" && existsSync(data + "/refuse")) throw new Error("not with these owners");
  owners.takeOwners(line.owners, owners.readOwnerTable(desktop + "/.."));
  // With the file `group-wait`, as long as the real engine waits for its groups (`GROUP_LOCK_WAIT_MS`).
  await owners.takeGroups(data, line.publicPort, existsSync(data + "/group-wait") ? 5000 : 0);
} catch (e) { console.error(e.message); process.exit(1); }
let session = "s1";
const calls = {
  token: line.internalToken,
  restartAgent: () => { note("calls", "restart"); session = null; },
  workspaceChanged: () => note("calls", "workspace"),
  reloadCredentials: () => note("calls", "reload"),
  recordBlock: (b) => { note("calls", JSON.stringify(b)); return { id: "b1" }; },
  securityEvent: (e) => note("calls", JSON.stringify(e)),
  commandEvent: (event, fields) => note("calls", JSON.stringify({ event, ...fields })),
  // The folder asked for decides how long the list is.
  discoverSkills: async (workspace) => {
    const one = { name: "one", description: "", source: "native:project", filePath: workspace + "/SKILL.md", baseDir: workspace };
    const skill = workspace + "/.omp/skills/a";
    if (existsSync(skill)) return [{ ...one, name: "a", filePath: skill + "/SKILL.md", baseDir: skill }];
    if (workspace.endsWith("large")) return Array(1000).fill({ ...one, description: "x".repeat(1000) });
    if (workspace.endsWith("huge")) return Array(5000).fill({ ...one, description: "x".repeat(1000) });
    return [{ ...one, nativeInvocation: "/skill:one", hide: false }, one];
  },
  skillNames: async () => ["one"],
  relayHost: (omp) => ({ hostCommand: ["/made/up/bun"], ompBin: omp ? "/made/up/omp" : null }),
  prepareAgent: async (workspace) => {
    if (workspace.endsWith("broken")) throw new Error("its skills cannot be read");
    return { skills: workspace + "/skills.json", env: { LUCID_KB_RETRIEVE_URL: "http://127.0.0.1:1/x?t=agent" }, mcpServers: [{ name: "one", key: "sk-1" }] };
  },
  chatPreamble: async (session, creator) => session + " " + creator,
  chatAsk: async (asked, model) => asked.no ? { refused: "not " + model } : { text: model + asked.text, shown: asked.text, note: "" },
  chatEnded: (turn) => note("calls", JSON.stringify(turn)),
  isUsageLimit: (error) => error.includes("limit"),
  currentSession: () => ({ sessionId: session, stored: false, ui: "agent" }),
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
  // A record that takes its time.
  if (path === "/internal/security/event" && existsSync(data + "/slow")) {
    note("slow", "got");
    await Bun.sleep(1500);
  }
  const internal = await handleInternal(req, path, calls);
  if (internal) return internal;
  // What a report asks for, the names of the saved keys and the speech of its podcast: not given while the file
  // `hold` is there.
  if (path === "/api/vault/list" || path === "/api/tts/speak") {
    note("asked", path);
    while (existsSync(data + "/hold")) await Bun.sleep(10);
    const spoken = { audioB64: "UklGRiYAAABXQVZFZm10IBAAAAABAAEAQB8AAIA+AAACABAAZGF0YQIAAAABAA==", mime: "audio/wav", note: "" };
    return Response.json({ ok: true, data: path === "/api/tts/speak" ? spoken : { entries: [] } });
  }
  // A lent request, which can take its time.
  if (path === "/api/usage/limits/report") {
    const report = await req.text();
    if (report.includes("slow")) await Bun.sleep(report.includes("forever") ? 60_000 : 5000);
    return Response.json({ ok: true, data: { recorded: true } });
  }
  const refused = owners.refusedRequest(req.method, path);
  if (refused) return owners.notOwnerReply(refused);
  if (path === "/api/chat/status") return Response.json({ ok: true, data: null });
  if (req.method === "GET") return Response.json({ ok: true, by: "typescript" });
  const id = await req.text();
  await Bun.sleep(id === "slow" ? 1000 : 25); // as a write that takes its time
  owners.mustOwn(unserved);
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

/// The group that no part of this program serves. It has state files.
const KNOWLEDGE: &str = "knowledge";
/// A write of it.
const WRITE: &str = "/api/kb/create";
const KNOWLEDGE_IN_RUST: &str = r#"{ "knowledge": "rust" }"#;
/// It in Rust and the shared groups in TypeScript.
const KNOWLEDGE_ALONE: &str = r#"{ "incidents": "typescript", "usage": "typescript", "skills": "typescript", "voice": "typescript", "reports": "typescript", "settings": "typescript", "fleet-boards": "typescript", "code-graph": "typescript", "network-rules": "typescript", "agent-builder": "typescript", "attachments": "typescript", "personal": "typescript", "plugins": "typescript", "image-edit": "typescript", "browser-relay": "typescript", "left-out": "typescript", "knowledge": "rust" }"#;
const INCIDENTS_AND_KNOWLEDGE_IN_RUST: &str = r#"{ "incidents": "rust", "knowledge": "rust" }"#;
const USAGE_AND_KNOWLEDGE_IN_RUST: &str = r#"{ "usage": "rust", "knowledge": "rust" }"#;
#[cfg(unix)]
const INCIDENTS_USAGE_AND_KNOWLEDGE_IN_RUST: &str =
    r#"{ "incidents": "rust", "usage": "rust", "knowledge": "rust" }"#;
const ROUNDS: usize = 15;
/// What the log says of a change that is put off while a request, or work of the front door itself, is not over.
const AT_WORK: &str = "a request to LUCID is still at work";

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
        for (owners, code) in [(KNOWLEDGE_IN_RUST, 501), ("{}", 200)] {
            std::fs::write(&file, owners).expect("written");
            input.write_all(b"owners\n").await.expect("it reads");
            reaches(code).await;
            assert_eq!(free(&data.0, KNOWLEDGE), code == 200, "{round}");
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
        while !free(&data.0, KNOWLEDGE) {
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
    for ours in ["{}", KNOWLEDGE_IN_RUST] {
        let data = Folder::new();
        let held = group_lock(&data.0, KNOWLEDGE, Duration::ZERO).expect("a lock");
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
    running.wish(KNOWLEDGE_IN_RUST);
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
    running.wish(KNOWLEDGE_IN_RUST);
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
    running.wish(KNOWLEDGE_IN_RUST);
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
    running.wish(KNOWLEDGE_IN_RUST);
    let mut state = running.engine.clone();
    let down = state.wait_for(|s| matches!(s, EngineState::Down(_)));
    drop(soon("the change", down).await.expect("supervised"));
    running.wish("{}");
    assert_eq!(slow.await.expect("it ends"), 200, "it is answered");
    running.up().await;
    assert_eq!(write(addr, 2).await.0, 200, "the same engine goes on");
    assert_eq!(lines(&starts).len(), 1, "it was not ended");

    running.wish(KNOWLEDGE_IN_RUST);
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
        running.wish(KNOWLEDGE_IN_RUST);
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
///
/// Both front doors are in this process, which can hold a shared lock once only, so they leave the shared groups to their
/// engines.
#[tokio::test]
async fn two_on_one_folder_share_it_until_a_group_moves() {
    let data = Folder::new();
    let first = Running::start(&data, SHARED_BACK).await;
    first.up().await;
    let second = Running::start(&data, SHARED_BACK).await;
    second.up().await;
    let starts = data.0.join("starts");
    assert_eq!(lines(&starts).len(), 2);
    first.wish(KNOWLEDGE_ALONE);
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

    first.wish(KNOWLEDGE_ALONE);
    first.owned_by(Owner::Rust).await;
    let second = Running::start(&data, SHARED_BACK).await;
    let mut state = second.engine.clone();
    let down = state.wait_for(|s| matches!(s, EngineState::Down(r) if r.contains("next try")));
    drop(soon("a reason", down).await.expect("supervised"));
    first.stop().await;
    second.up().await;
    second.stop().await;
}

/// What the log says when the engine is ended for a change of owner.
const ENDS: &str = "starts again, because a group changes its owner";
/// The page's token in the start line of a [`Front`].
const MAIN: &str = "ui-token-ui-token-ui-token-ui-to";
const USAGE_IN_RUST: &str = r#"{ "usage": "rust" }"#;
/// The way back for the group `incidents`, which the built-in table gives to this program.
const INCIDENTS_BACK: &str = r#"{ "incidents": "typescript" }"#;
/// The way back for the group `usage`.
const USAGE_BACK: &str = r#"{ "usage": "typescript" }"#;
/// The way back for the group `skills`.
const SKILLS_BACK: &str = r#"{ "skills": "typescript" }"#;
/// All shared groups in TypeScript.
const SHARED_BACK: &str = r#"{ "incidents": "typescript", "usage": "typescript", "skills": "typescript", "voice": "typescript", "reports": "typescript", "settings": "typescript", "fleet-boards": "typescript", "code-graph": "typescript", "network-rules": "typescript", "agent-builder": "typescript", "attachments": "typescript", "personal": "typescript", "plugins": "typescript", "image-edit": "typescript", "browser-relay": "typescript", "left-out": "typescript" }"#;

/// A front door with its engine as processes of their own, as two LUCIDs on one data folder are.
struct Front {
    child: Child,
    input: ChildStdin,
    addr: SocketAddr,
    log: PathBuf,
}

impl Front {
    /// Starts it on `data` and `port` with the owners file `<name>.json`, which holds `owners`.
    async fn start(data: &Path, name: &str, port: u16, owners: &str) -> Self {
        Self::start_with(data, name, port, owners, None).await
    }

    /// [`Self::start`] with the programs in `first` found before all others.
    async fn start_with(
        data: &Path,
        name: &str,
        port: u16,
        owners: &str,
        first: Option<&Path>,
    ) -> Self {
        common::limit_run();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = first
            .into_iter()
            .map(Path::to_owned)
            .chain(std::env::split_paths(&path));
        let path = std::env::join_paths(path).expect("a path");
        let file = data.join(format!("{name}.json"));
        std::fs::write(&file, owners).expect("written");
        let home = data.join("home");
        std::fs::create_dir_all(&home).expect("made");
        let log = data.join(format!("{name}.log"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
        for name in [
            "LUCID_MAIN_PID",
            "LUCID_ENGINE_NONCE",
            "LUCID_WHISPER_PORT",
            "LUCID_LANE_HOLDERS",
            "LUCID_SCANNER_DIR",
            "SCANNER_PYTHON",
        ] {
            command.env_remove(name);
        }
        let mut child = command
            .args(["--port", &port.to_string(), "--owners"])
            .arg(&file)
            .arg("--engine-folder")
            .arg(data)
            .arg("--")
            .args(engine())
            .env("LUCID_DATA_ROOT", data)
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            // The trusted keys of the skills registry, when a test writes them.
            .env("LUCID_SKILL_REGISTRY_KEYS_PATH", data.join("keys.json"))
            .env_remove("LUCID_SKILL_REGISTRY_KEYS")
            .env("PATH", path)
            // Never the files or the helper of whoever runs the tests.
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("OMP_DAEMON_DIR", data)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).expect("a file"))
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
        let mut input = child.stdin.take().expect("piped");
        let line = format!("{}\n", json!({ "v": 1, "mainToken": MAIN }));
        input.write_all(line.as_bytes()).await.expect("it reads");
        Self {
            child,
            input,
            addr: (Ipv4Addr::LOCALHOST, port).into(),
            log,
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// The log, once `done` with it.
    async fn until(&self, what: &str, done: impl Fn(&str) -> bool) -> String {
        soon(what, async {
            loop {
                let log = self.log();
                if done(&log) {
                    return log;
                }
                assert!(!log.contains("cannot start: "), "{log}");
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await
    }

    /// Until its engine has come up `times` times.
    async fn up(&self, times: usize) -> String {
        let up = |log: &str| log.matches("the TypeScript engine is up").count() >= times;
        self.until("the engine", up).await
    }

    /// Who answers for the group `usage`, from the moment the port listens: nobody while this program has not settled the
    /// group or the engine that would answer is away.
    async fn usage_answer(&self) -> Option<Owner> {
        let request = format!(
            "GET /api/usage HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
            self.addr
        );
        let (code, _, body) = connect_when_up(self.addr).await.ask(request).await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        if code == 503 {
            assert_eq!(body["code"], "engine_down", "{body}");
            return None;
        }
        assert_eq!(code, 200, "{body} {}", self.log());
        if body["by"] == "typescript" {
            return Some(Owner::Typescript);
        }
        assert!(body["data"]["totals"].is_object(), "{body}");
        Some(Owner::Rust)
    }

    /// Who answers for the group `usage`, once the engine is up.
    async fn usage_by(&self) -> Owner {
        let by = self.usage_answer().await;
        by.unwrap_or_else(|| panic!("nobody answers: {}", self.log()))
    }

    /// Writes its owners file anew and has it read.
    async fn give(&mut self, name: &str, owners: &str) {
        std::fs::write(self.log.with_file_name(format!("{name}.json")), owners).expect("written");
        self.wish().await;
    }

    /// Has it read its owners file again.
    async fn wish(&mut self) {
        self.input.write_all(b"owners\n").await.expect("it reads");
    }

    /// Ends it as the app does. Windows has no signal for that, so there it is ended as it is by a crash.
    async fn stop(&mut self) {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, Signal, kill_process};
            let pid = self
                .child
                .id()
                .and_then(|id| Pid::from_raw(id.cast_signed()));
            kill_process(pid.expect("runs"), Signal::TERM).expect("it can be told to end");
            let status = soon("the end", self.child.wait()).await.expect("ends");
            assert!(status.success(), "{status}: {}", self.log());
        }
        #[cfg(windows)]
        self.crash().await;
    }

    /// Ends it hard: its engine ends a moment later, by itself.
    async fn crash(&mut self) {
        self.child.kill().await.expect("it can be killed");
    }
}

/// A TypeScript engine that was given no part and so owns every group (`noGroupHeld`): it says `owns` once it does, or why
/// it does not start.
const ALONE: &str = r#"
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const owners = await import(desktop + "/engine_owners.ts");
setTimeout(() => process.exit(0), 120_000); // for a test program that was killed
try { await owners.noGroupHeld(data, 0, () => owners.readOwnerTable(desktop + "/..")); }
catch (e) { console.log(e.message); process.exit(1); }
console.log("owns");
"#;

/// A TypeScript engine that has found `usage` free, at the moment in which it still holds the lock of its try, as one
/// that stands still there does: it says `holding`, and `released` once a line has told it to go on. It owns the group
/// from then on.
const STALLED: &str = r#"
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const { groupLock } = await import(desktop + "/common_lock.ts");
setTimeout(() => process.exit(0), 120_000); // for a test program that was killed
const own = await groupLock(data, "alone-0", 0);
const found = await groupLock(data, "usage", 0);
console.log(own && found ? "holding" : "failed");
process.stdin.once("data", () => { found.release(); console.log("released"); });
"#;

/// A TypeScript engine behind another front door, which owns every group and waits for them: it says `owns` once it has
/// them.
#[cfg(unix)]
const WAITING: &str = r#"
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const owners = await import(desktop + "/engine_owners.ts");
setTimeout(() => process.exit(0), 120_000); // for a test program that was killed
const table = owners.readOwnerTable(desktop + "/..");
owners.takeOwners(Object.fromEntries(JSON.parse(table).groups.map((g) => [g.name, "typescript"])), table);
await owners.takeGroups(data, 9, 60_000);
console.log("owns");
"#;

/// A bun script on the data folder that stands for a TypeScript engine, until it is killed.
struct Script {
    child: Child,
    out: Lines<BufReader<ChildStdout>>,
}

impl Script {
    fn start(data: &Path, script: &str) -> Self {
        let [_, _, _, desktop] = engine();
        let script = format!("{script}\nsetInterval(() => {{}}, 1000);");
        let mut child = Command::new("bun")
            .args(["-e", &script, &desktop])
            .env("LUCID_DATA_ROOT", data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("bun is on PATH");
        let out = BufReader::new(child.stdout.take().expect("piped")).lines();
        Self { child, out }
    }

    /// Its next line.
    async fn said(&mut self) -> String {
        let line = soon("the engine", self.out.next_line()).await;
        line.expect("it is read").expect("it says something")
    }

    async fn go_on(&mut self) {
        let input = self.child.stdin.as_mut().expect("piped");
        input.write_all(b"go on\n").await.expect("it reads");
    }

    async fn kill(&mut self) {
        self.child.kill().await.expect("it can be killed");
    }
}

/// A lock that this test holds, as another program would.
fn held(data: &Path, group: &str) -> FileLock {
    let lock = group_lock(data, group, Duration::ZERO).expect("a lock file");
    lock.expect("it is free")
}

/// Until no engine behind a front door on one of `ports` runs.
async fn engines_gone(data: &Path, ports: &[u16]) {
    soon("the engines to end", async {
        for port in ports {
            while !free(data, &format!("engine-{port}")) {
                tokio::time::sleep(AGAIN).await;
            }
        }
    })
    .await;
}

/// Each stops, crashes and starts again while the other one goes on and holds the group.
#[tokio::test]
async fn two_front_doors_own_usage_together_and_each_goes_on_without_the_other() {
    let data = Folder::new();
    let ports = [free_port(), free_port()];
    let start = async |i: usize| {
        let name = ["a", "b"][i];
        let front = Front::start(&data.0, name, ports[i], USAGE_IN_RUST).await;
        front.up(1).await;
        front
    };
    let mut fronts = [start(0).await, start(1).await];
    for i in [0, 1] {
        for crash in [false, true] {
            let [first, second] = &mut fronts;
            let (gone, stays) = if i == 0 {
                (first, second)
            } else {
                (second, first)
            };
            assert_eq!(gone.usage_by().await, Owner::Rust);
            assert_eq!(stays.usage_by().await, Owner::Rust);
            if crash {
                gone.crash().await;
            } else {
                gone.stop().await;
            }
            assert_eq!(stays.usage_by().await, Owner::Rust);
            assert!(!free(&data.0, "usage"), "{i} {crash}: the other holds it");
            *gone = start(i).await;
            assert_eq!(gone.usage_by().await, Owner::Rust, "{}", gone.log());
        }
    }
    for front in &mut fronts {
        front.stop().await;
    }
    assert!(free(&data.0, "usage"), "nobody is left");
}

/// Whichever is first, both own the group.
#[tokio::test]
async fn two_front_doors_started_at_once_both_own_usage() {
    let data = Folder::new();
    let ports = [free_port(), free_port()];
    for round in 0..20 {
        let (mut a, mut b) = tokio::join!(
            Front::start(&data.0, "a", ports[0], USAGE_IN_RUST),
            Front::start(&data.0, "b", ports[1], USAGE_IN_RUST),
        );
        tokio::join!(a.up(1), b.up(1));
        let by = (a.usage_by().await, b.usage_by().await);
        assert_eq!(
            by,
            (Owner::Rust, Owner::Rust),
            "{round}: {}{}",
            a.log(),
            b.log()
        );
        a.crash().await;
        b.crash().await;
        engines_gone(&data.0, &ports).await;
    }
}

/// A TypeScript engine without a start line that runs first keeps the group: the front door comes up with it in
/// TypeScript and holds nothing of it, refuses a wish while that engine runs, and takes the group after its end.
#[tokio::test]
async fn a_typescript_engine_that_runs_first_keeps_usage() {
    let data = Folder::new();
    let mut alone = Script::start(&data.0, ALONE);
    assert_eq!(alone.said().await, "owns");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    let log = front.up(1).await;
    let named = "another LUCID without a start line uses the data folder";
    assert!(log.contains(named), "{log}");
    assert_eq!(front.usage_by().await, Owner::Typescript);
    assert!(free(&data.0, "usage"), "the front door holds nothing of it");

    front.wish().await;
    let told = "[front-door] for the user: The engine did not start with the changed settings";
    let log = front.until("the refusal", |log| log.contains(told)).await;
    assert!(log.contains("quit it first"), "{log}");
    assert_eq!(front.usage_by().await, Owner::Typescript);
    assert!(free(&data.0, "usage"));

    alone.kill().await;
    front.wish().await;
    front.up(3).await;
    assert_eq!(front.usage_by().await, Owner::Rust);
    assert!(!free(&data.0, "usage"));
    front.stop().await;
}

#[tokio::test]
async fn a_typescript_engine_that_comes_second_does_not_start() {
    let data = Folder::new();
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    front.up(1).await;
    let said = Script::start(&data.0, ALONE).said().await;
    assert!(said.starts_with("another LUCID runs on "), "{said}");
    assert_eq!(front.usage_by().await, Owner::Rust);
    front.stop().await;
}

/// Started at any overlap, the two never own `usage` at the same time.
#[tokio::test]
async fn a_typescript_engine_and_a_front_door_never_own_usage_together() {
    let data = Folder::new();
    let port = free_port();
    let mut outcomes = std::collections::BTreeMap::new();
    for round in 0..16_u64 {
        let mut alone = Script::start(&data.0, ALONE);
        // From beside the engine's look to long after it.
        tokio::time::sleep(Duration::from_millis(round * 8)).await;
        let mut front = Front::start(&data.0, "a", port, USAGE_IN_RUST).await;
        // From the moment the port listens.
        let mut answers = BTreeSet::new();
        while !front.log().contains("the TypeScript engine is up") {
            answers.insert(format!("{:?}", front.usage_answer().await));
            tokio::time::sleep(AGAIN * 2).await;
        }
        let owns = alone.said().await == "owns";
        let by = front.usage_by().await;
        answers.insert(format!("{:?}", Some(by)));
        if owns {
            assert!(!answers.contains("Some(Rust)"), "{round}: {}", front.log());
            assert!(free(&data.0, "usage"), "{round}");
        }
        *outcomes.entry((owns, format!("{by:?}"))).or_insert(0) += 1;
        front.stop().await;
        alone.kill().await;
        engines_gone(&data.0, &[port]).await;
    }
    println!("(the engine owns, the front door's usage): {outcomes:?}");
}

/// The built-in table gives `reports` to both, and both move the same briefs at once: each move is made once, and no
/// brief is lost or copied.
#[tokio::test]
async fn two_front_doors_own_reports_together_and_each_move_of_a_brief_is_made_once() {
    let data = Folder::new();
    let shelf = data.0.join("home/.omp/lucid-briefs");
    let archive = shelf.join("archived");
    std::fs::create_dir_all(&archive).expect("made");
    let names: Vec<String> = (0..40).map(|i| format!("{i}-manager.md")).collect();
    for name in &names {
        std::fs::write(shelf.join(name), name).expect("written");
    }
    let mut a = Front::start(&data.0, "a", free_port(), "{}").await;
    a.up(1).await;
    let mut b = Front::start(&data.0, "b", free_port(), "{}").await;
    b.up(1).await;
    assert!(!free(&data.0, "reports"), "held");
    let mut clients = [connect_when_up(a.addr).await, connect_when_up(b.addr).await];
    for (verb, made, from, to) in [
        ("archive", "archived", &shelf, &archive),
        ("restore", "restored", &archive, &shelf),
    ] {
        for name in &names {
            let body = json!({ "kind": "brief", "rel": name }).to_string();
            let path = format!("/api/report/{verb}");
            let [one, two] = &mut clients;
            let (one, two) = tokio::join!(
                one.ask(post(&a, &path, &body)),
                two.ask(post(&b, &path, &body))
            );
            let done = [one, two].map(|(code, _, answer)| {
                let answer: Value = serde_json::from_slice(&answer).expect("JSON");
                assert_eq!(code, 200, "{answer}");
                answer["data"][made].as_bool().expect("says whether")
            });
            assert_ne!(done[0], done[1], "{verb} {name}: one of the two");
            assert!(!from.join(name).exists(), "{verb} {name}");
            let kept = std::fs::read_to_string(to.join(name)).expect("there");
            assert_eq!(&kept, name, "{verb}");
        }
    }
    a.stop().await;
    b.stop().await;
    assert!(free(&data.0, "reports"), "nobody is left");
}

/// A group that another front door has does not take the shared one with it: the second comes up with `knowledge` in
/// TypeScript and shares `usage`.
#[tokio::test]
async fn a_front_door_that_cannot_take_another_group_still_shares_usage() {
    let data = Folder::new();
    let mut a = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    a.up(1).await;
    let owners = USAGE_AND_KNOWLEDGE_IN_RUST;
    let mut b = Front::start(&data.0, "b", free_port(), owners).await;
    let log = b.up(1).await;
    let kept = "for this run the TypeScript engine has the groups with state files";
    assert!(log.contains(kept), "{log}");
    assert_eq!(b.usage_by().await, Owner::Rust);
    assert!(free(&data.0, KNOWLEDGE), "it holds nothing of it");
    a.stop().await;
    b.stop().await;
}

/// The port listens before the groups are settled: what has state files is nobody's here until then.
#[tokio::test]
async fn nothing_of_a_group_is_answered_before_its_lock_is_held() {
    let data = Folder::new();
    let switching = held(&data.0, "owner-switch");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    assert_eq!(front.usage_answer().await, None, "{}", front.log());
    drop(switching);
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Rust);
    front.stop().await;
}

/// The other one holds a lock that looks like that of a front door for as long as it stands still.
#[tokio::test]
async fn a_typescript_probe_that_stands_still_is_not_taken_for_a_front_door() {
    let data = Folder::new();
    let mut engine = Script::start(&data.0, STALLED);
    assert_eq!(engine.said().await, "holding");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    soon("the switch", async {
        while free(&data.0, "owner-switch") {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    // Longer than the front door waits for one that only looks.
    tokio::time::sleep(Duration::from_millis(330)).await;
    engine.go_on().await;
    assert_eq!(engine.said().await, "released");
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Typescript, "{}", front.log());
    assert!(free(&data.0, "usage"));
    front.stop().await;
}

/// A front door that stands still at any point of its start while the one that shares the group dies, and a TypeScript
/// engine that waits for the group: the two never own it together.
#[cfg(unix)]
#[tokio::test]
async fn a_sharer_that_dies_while_the_next_one_stands_still_leaves_one_owner() {
    use rustix::process::{Pid, Signal, kill_process};
    let data = Folder::new();
    let ports = [free_port(), free_port()];
    let mut outcomes = std::collections::BTreeMap::new();
    // The front door of the waiting engine, which runs.
    let _its_door = held(&data.0, "front-door-9");
    for round in 0..12_u64 {
        let mut first = Front::start(&data.0, "a", ports[0], USAGE_IN_RUST).await;
        first.up(1).await;
        let mut engine = Script::start(&data.0, WAITING);
        soon("the waiting engine", async {
            while free(&data.0, "engine-9") {
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
        let mut second = Front::start(&data.0, "b", ports[1], USAGE_IN_RUST).await;
        tokio::time::sleep(Duration::from_millis(round * 10)).await;
        let pid = second.child.id().map(u32::cast_signed);
        let pid = pid.and_then(Pid::from_raw).expect("runs");
        kill_process(pid, Signal::STOP).expect("our own child");
        first.crash().await;
        // Longer than its engine outlives it, and than the waiting one needs to see the group free.
        tokio::time::sleep(Duration::from_millis(400)).await;
        kill_process(pid, Signal::CONT).expect("our own child");
        second.up(1).await;
        let by = second.usage_by().await;
        let owns = tokio::time::timeout(Duration::from_millis(200), engine.out.next_line());
        let owns = owns.await.is_ok();
        assert!(
            !(owns && by == Owner::Rust),
            "{round}: both own usage: {}",
            second.log()
        );
        *outcomes.entry((owns, format!("{by:?}"))).or_insert(0) += 1;
        second.stop().await;
        engine.kill().await;
        engines_gone(&data.0, &ports).await;
    }
    println!("(the waiting engine owns, the second front door's usage): {outcomes:?}");
}

/// The engine of a front door that was killed ends a moment after it, and holds its lock until then.
#[tokio::test]
async fn an_engine_of_this_port_that_still_ends_is_waited_for() {
    let data = Folder::new();
    let port = free_port();
    let ending = held(&data.0, &format!("engine-{port}"));
    let mut front = Front::start(&data.0, "a", port, USAGE_IN_RUST).await;
    let waits = |log: &str| log.contains("waiting: ") || log.contains("is up");
    let log = front.until("the wait", waits).await;
    let named = "waiting: an earlier LUCID engine still uses the data folder";
    assert!(log.contains(named), "{log}");
    drop(ending);
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Rust);
    front.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_to_end_is_heard_while_another_lucid_switches() {
    let data = Folder::new();
    let _switching = held(&data.0, "owner-switch");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    drop(connect_when_up(front.addr).await);
    // It listens, and waits for the lock.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let told = std::time::Instant::now();
    front.stop().await;
    assert!(
        told.elapsed() < Duration::from_secs(3),
        "{:?}",
        told.elapsed()
    );
}

/// A POST as the page sends it.
fn post(front: &Front, path: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\nContent-Type: application/json\r\nContent-Length: \
         {}\r\n\r\n{body}",
        front.addr,
        body.len()
    )
}

/// An incident in the data folder; its id and the file of its record.
fn incident(data: &Path) -> (String, PathBuf) {
    let dir = data.join("incidents");
    let input = IncidentInput {
        kind: IncidentKind::UncleanShutdown,
        outcome: IncidentOutcome::Pending,
        product: "LucidAgent".into(),
        version: "2.3.0".into(),
        platform: "linux".into(),
        arch: "x64".into(),
        summary: "The previous run exited without a clean shutdown.".into(),
        events: Vec::new(),
        processes: None,
        logs: None,
        home: None,
    };
    let id = record_incident(&input, Some(&dir), 1_790_000_000_000)
        .expect("recorded")
        .id;
    let file = dir.join(format!("{id}.json"));
    (id, file)
}

/// An import of one clean file.
const IMPORT: &str = r##"{"files":[{"name":"a.md","content":"# A\n"}]}"##;

/// A workspace in the data folder, named by the settings a front door on that folder reads.
fn workspace(data: &Path) -> PathBuf {
    let ws = data.join("ws");
    std::fs::create_dir_all(&ws).expect("made");
    let settings = json!({ "workspace": ws }).to_string();
    std::fs::write(data.join("lucid-gui.json"), settings).expect("settings");
    ws
}

/// A scanner that says it was asked and answers, with nothing found, once it may. It stands where the front door
/// looks for one, below the engine's folder.
const SLOW_SCANNER: &str = r#"
import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
for raw in sys.stdin:
    open(os.path.join(here, "asked"), "w").close()
    while not os.path.exists(os.path.join(here, "go")):
        time.sleep(0.01)
    answer = {"id": json.loads(raw)["id"], "findings": [], "scanner_version": "slow"}
    print(json.dumps(answer), flush=True)
"#;

/// Two front doors own `skills` at once, and every write of the group waits for the write lock of the folder it
/// changes, in `~/.omp/locks`. This test's process holds that lock, as another LUCID does during a write of its own.
#[tokio::test]
async fn two_front_doors_own_skills_together_and_each_write_waits_for_the_others() {
    let data = Folder::new();
    let ws = workspace(&data.0);
    let scanner = data.0.join("scanner-sidecar");
    std::fs::create_dir_all(&scanner).expect("made");
    std::fs::write(scanner.join("server.py"), SLOW_SCANNER).expect("written");
    std::fs::write(scanner.join("go"), "").expect("written");
    let content = "---\nname: notes\n---\nWrite the notes.\n";
    let made = common::bun(common::SIGN, &json!({ "text": content }));
    let keys = made["keys"].as_str().expect("keys");
    std::fs::write(data.0.join("keys.json"), keys).expect("written");
    let artifact = json!({ "artifact": {
        "name": "notes", "version": "1.0.0", "content": content, "signature": made["signature"],
    } });
    let artifact = artifact.to_string();

    let mut fronts = Vec::new();
    for name in ["a", "b"] {
        let front = Front::start(&data.0, name, free_port(), "{}").await;
        front.up(1).await;
        fronts.push(front);
    }
    assert!(!free(&data.0, "skills"), "both hold it");

    let (in_ws, in_home) = (ws.join(".omp"), data.0.join("home/.omp"));
    let skill = in_ws.join("skills/a/SKILL.md");
    let command = in_ws.join("commands/retro.json");
    let ledger = in_home.join("lucid-skill-scans.jsonl");
    // Beside `~/.omp/lucid-gui.json` when nothing names a settings file, wherever the settings are.
    let switches = in_home.join("lucid-skill-enabled.json");
    let installed = in_ws.join("skills/notes/SKILL.md");
    let registry = in_home.join("skill-registry");
    let published = registry.join("a/1.0.0/SKILL.md");
    let drafted = in_ws.join("skills/plan/SKILL.md");
    let plan = r#"{"candidate":{"name":"plan","description":"d","body":"Plan it."}}"#;
    let off = r#"{"overrides":{"builtin:lucid-sketch":false}}"#;
    let draft =
        r#"{"command":{"name":"retro","description":"d","body":"Look back.","mode":"send"}}"#;
    let (a, retro) = (r#"{"name":"a"}"#, r#"{"name":"retro"}"#);
    // Path, body, the folder whose lock the write takes, the file it changes and whether that file is there after it.
    let writes: [(&str, &str, &Path, &Path, bool); 9] = [
        ("/api/skill-studio/draft", plan, &in_ws, &drafted, true),
        ("/api/skills", off, &in_home, &switches, true),
        ("/api/skills/import", IMPORT, &in_ws, &skill, true),
        ("/api/usercommand", draft, &in_ws, &command, true),
        ("/api/usercommand/delete", retro, &in_ws, &command, false),
        (
            "/api/skills/registry/install",
            &artifact,
            &in_ws,
            &installed,
            true,
        ),
        ("/api/skills/rescan", a, &in_home, &ledger, true),
        ("/api/skills/publish", a, &registry, &published, true),
        ("/api/skills/remove", a, &in_ws, &skill, false),
    ];
    let locks = Locks::of_home(&data.0.join("home"));
    for (i, (path, body, folder, file, there)) in writes.into_iter().enumerate() {
        let other = locks.writer(folder, Duration::ZERO).expect("free");
        let front = &fronts[i % 2];
        let mut client = connect_when_up(front.addr).await;
        client.send(post(front, path, body)).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(file.exists(), !there, "{path} waits: {}", front.log());
        drop(other);
        let head = soon("the answer", client.head()).await.expect("answered");
        let answer = client.body(&head).await;
        let answer = String::from_utf8_lossy(&answer);
        assert!(answer.starts_with(r#"{"ok":true"#), "{path}: {answer}");
        assert_eq!(file.exists(), there, "{path}: {answer}");
    }
    for front in &mut fronts {
        front.stop().await;
    }
}

/// An import whose scan runs when its group is wanted elsewhere ends first, the write included.
#[tokio::test]
async fn an_import_under_way_ends_before_its_group_goes() {
    let data = Folder::new();
    let ws = workspace(&data.0);
    let scanner = data.0.join("scanner-sidecar");
    std::fs::create_dir_all(&scanner).expect("made");
    std::fs::write(scanner.join("server.py"), SLOW_SCANNER).expect("written");
    let mut front = Front::start(&data.0, "a", free_port(), r#"{ "skills": "rust" }"#).await;
    front.up(1).await;
    let mut client = connect_when_up(front.addr).await;
    client
        .send(post(&front, "/api/skills/import", IMPORT))
        .await;
    soon("the scan", async {
        while !scanner.join("asked").exists() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    front.give("a", SKILLS_BACK).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!free(&data.0, "skills"), "the group stays meanwhile");
    assert!(!front.log().contains(ENDS), "and so does the engine");
    assert!(!ws.join(".omp").exists(), "not written before the scan");
    std::fs::write(scanner.join("go"), "").expect("written");
    let head = soon("the answer", client.head()).await.expect("answered");
    let body = client.body(&head).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(body["data"]["results"][0]["ok"], true, "{head}{body}");
    assert!(ws.join(".omp/skills/a/SKILL.md").is_file());
    front.up(2).await;
    assert!(free(&data.0, "skills"), "and goes then");
    front.stop().await;
}

/// Whatever its body had still to bring when the group went away is not done, in any group this program answers.
#[tokio::test]
async fn a_request_whose_body_ends_after_its_group_has_gone_does_nothing() {
    let data = Folder::new();
    let (id, record) = incident(&data.0);
    let before = std::fs::read(&record).expect("there");
    let ws = workspace(&data.0);
    let owners = r#"{ "incidents": "rust", "usage": "rust", "reports": "rust", "skills": "rust" }"#;
    let mut front = Front::start(&data.0, "a", free_port(), owners).await;
    front.up(1).await;
    let update = format!(r#"{{"id":"{id}","outcome":"recovered","note":"late"}}"#);
    let seen = format!(r#"{{"id":"{id}"}}"#);
    let requests = [
        ("/api/incidents/update", update.as_str()),
        ("/api/incidents/seen", seen.as_str()),
        ("/api/report/archive", r#"{"kind":"brief","rel":"a.md"}"#),
        (
            "/api/usage/limits/report",
            r#"{"provider":"p","headers":{}}"#,
        ),
        ("/api/skills/import", IMPORT),
    ];
    let mut under_way = Vec::new();
    for (path, body) in requests {
        let whole = post(&front, path, body);
        let (first, last) = whole.split_at(whole.len() - 1);
        let mut client = connect_when_up(front.addr).await;
        client.send(first).await;
        under_way.push((path, client, last.to_owned()));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    front.give("a", SHARED_BACK).await;
    front.up(2).await;
    for (path, mut client, last) in under_way {
        let (code, _, body) = client.ask(last).await;
        let body = String::from_utf8_lossy(&body);
        assert_eq!(code, 503, "{path}: {body}");
        assert!(body.contains("a group changes its owner"), "{path}: {body}");
    }
    assert_eq!(std::fs::read(&record).expect("there"), before, "unchanged");
    assert!(!ws.join(".omp").exists(), "nothing was imported");
    front.stop().await;
}

/// A record of an incident that is a pipe for now: whoever reads it waits, for as long as the test wants, so that a
/// request that changes it is under way.
#[cfg(unix)]
struct Stalled {
    record: PathBuf,
    text: Vec<u8>,
}

#[cfg(unix)]
impl Stalled {
    /// Once the front door has looked at the incidents at its start.
    async fn new(record: &Path) -> Self {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let text = std::fs::read(record).expect("there");
        std::fs::remove_file(record).expect("it is ours");
        let made = std::process::Command::new("mkfifo").arg(record).status();
        assert!(made.expect("mkfifo").success(), "no pipe");
        Self {
            record: record.to_owned(),
            text,
        }
    }

    /// Gives whoever waits for it the record.
    async fn go_on(self) {
        let written = tokio::task::spawn_blocking(move || std::fs::write(self.record, self.text));
        let written = soon("a reader", written).await.expect("runs");
        written.expect("written");
    }
}

/// A write that runs when the group is wanted elsewhere ends first, also when its client has gone.
#[cfg(unix)]
#[tokio::test]
async fn a_write_under_way_ends_before_its_group_goes() {
    for client_stays in [true, false] {
        let data = Folder::new();
        let (id, record) = incident(&data.0);
        let owners = r#"{ "incidents": "rust" }"#;
        let mut front = Front::start(&data.0, "a", free_port(), owners).await;
        front.up(1).await;
        let writing = Stalled::new(&record).await;
        let mut client = connect_when_up(front.addr).await;
        let seen = format!(r#"{{"id":"{id}"}}"#);
        client
            .send(post(&front, "/api/incidents/seen", &seen))
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        front.give("a", INCIDENTS_BACK).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(!free(&data.0, "incidents"), "the group stays meanwhile");
        assert!(!front.log().contains(ENDS), "and so does the engine");
        let client = client_stays.then_some(client);
        writing.go_on().await;
        if let Some(mut client) = client {
            let head = soon("the answer", client.head()).await.expect("answered");
            let body = client.body(&head).await;
            assert_eq!(common::status(&head), 200, "{head}");
            let body: Value = serde_json::from_slice(&body).expect("JSON");
            assert_eq!(body["data"]["ok"], true, "{body}");
        }
        front.up(2).await;
        assert!(free(&data.0, "incidents"), "and goes then");
        let record: Value =
            serde_json::from_slice(&std::fs::read(&record).expect("there")).expect("JSON");
        assert_eq!(record["seen"], true, "{client_stays}: {record}");
        front.stop().await;
    }
}

/// The TypeScript engine is told to end only once no request of a group that goes is at work: its routes go on.
#[tokio::test]
async fn the_engine_goes_on_while_a_request_of_a_group_that_goes_is_at_work() {
    let data = Folder::new();
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    front.up(1).await;
    // A write that takes 5 s.
    let mut client = connect_when_up(front.addr).await;
    let report = r#"{"provider":"slow","headers":{}}"#;
    client
        .send(post(&front, "/api/usage/limits/report", report))
        .await;
    let sent = std::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(300)).await;
    front.give("a", USAGE_BACK).await;
    let mut answered = 0;
    let head = {
        let done = client.head();
        tokio::pin!(done);
        loop {
            tokio::select! {
                head = &mut done => break head.expect("answered"),
                // Not in the write's last second: the engine may end as soon as it is answered.
                () = tokio::time::sleep(Duration::from_millis(500)), if sent.elapsed() < Duration::from_secs(4) => {
                    let request = format!("GET {WRITE} HTTP/1.1\r\nHost: {}\r\n\r\n", front.addr);
                    let (code, _, body) = connect_when_up(front.addr).await.ask(request).await;
                    let body = String::from_utf8_lossy(&body);
                    assert_eq!(code, 200, "{answered}: {body}");
                    answered += 1;
                }
            }
        }
    };
    let body = client.body(&head).await;
    let body = String::from_utf8_lossy(&body);
    assert_eq!(common::status(&head), 200, "{body}");
    assert!(answered >= 3, "{answered}");
    front.up(2).await;
    assert_eq!(front.usage_by().await, Owner::Typescript);
    front.stop().await;
}

/// A request can have something to record in the TypeScript engine, so that one is not ended under it, also when the
/// request's own group stays.
#[cfg(unix)]
#[tokio::test]
async fn the_engine_is_not_ended_under_a_request_of_a_group_that_stays() {
    let data = Folder::new();
    let (id, record) = incident(&data.0);
    let owners = r#"{ "incidents": "rust", "usage": "rust" }"#;
    let mut front = Front::start(&data.0, "a", free_port(), owners).await;
    front.up(1).await;
    let writing = Stalled::new(&record).await;
    let mut client = connect_when_up(front.addr).await;
    let seen = format!(r#"{{"id":"{id}"}}"#);
    client
        .send(post(&front, "/api/incidents/seen", &seen))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Only `usage` goes.
    front
        .give("a", r#"{ "incidents": "rust", "usage": "typescript" }"#)
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!front.log().contains(ENDS), "{}", front.log());
    writing.go_on().await;
    let head = soon("the answer", client.head()).await.expect("answered");
    assert_eq!(common::status(&head), 200, "{head}");
    front.up(2).await;
    assert_eq!(front.usage_by().await, Owner::Typescript);
    front.stop().await;
}

fn read(front: &Front, path: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
        front.addr
    )
}

/// Wishes `reports` to the TypeScript engine while `client`'s report is under way, until `end` lets it finish: the
/// engine takes the group only once that is answered, and goes on meanwhile.
async fn the_group_stays_until_answered(
    front: &mut Front,
    data: &Path,
    mut client: Conn,
    end: impl FnOnce(),
) {
    front.give("a", r#"{ "reports": "typescript" }"#).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        get(front, WRITE).await,
        200,
        "the app goes on: {}",
        front.log()
    );
    assert_eq!(lines(&data.join("starts")).len(), 1, "{}", front.log());
    end();
    let head = soon("the answer", client.head()).await.expect("answered");
    let body = client.body(&head).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(common::status(&head), 200, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    front.up(2).await;
    let request = read(front, "/api/reports");
    let (code, _, body) = connect_when_up(front.addr).await.ask(request).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!((code, &body["by"]), (200, &json!("typescript")), "{body}");
}

#[tokio::test]
async fn a_brief_the_picker_and_the_podcast_end_before_their_group_goes() {
    for target in ["/api/brief", "/api/report/repos", "/api/brief/audio"] {
        let data = Folder::new();
        workspace(&data.0);
        let hold = data.0.join("hold");
        std::fs::write(&hold, "").expect("written");
        // The engine names the saved keys, so the settings are its own.
        let owners = r#"{ "reports": "rust", "settings": "typescript" }"#;
        let mut front = Front::start(&data.0, "a", free_port(), owners).await;
        front.up(1).await;
        let mut client = connect_when_up(front.addr).await;
        let request = match target {
            "/api/brief/audio" => post(&front, target, "{}"),
            _ => read(&front, target),
        };
        client.send(request).await;
        soon("the question to the engine", async {
            while !data.0.join("asked").exists() {
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
        let end = || std::fs::remove_file(&hold).expect("removed");
        the_group_stays_until_answered(&mut front, &data.0, client, end).await;
        front.stop().await;
    }
}

/// The rollup asks the engine nothing: it is held by a ledger that is a pipe.
#[cfg(unix)]
#[tokio::test]
async fn a_rollup_ends_before_its_group_goes() {
    let data = Folder::new();
    let ledger = data.0.join("home/.omp/lucid-eval-metrics.jsonl");
    std::fs::create_dir_all(ledger.parent().expect("parent")).expect("made");
    let made = std::process::Command::new("mkfifo").arg(&ledger).status();
    assert!(made.expect("mkfifo runs").success());
    let owners = r#"{ "reports": "rust" }"#;
    let mut front = Front::start(&data.0, "a", free_port(), owners).await;
    front.up(1).await;
    let mut client = connect_when_up(front.addr).await;
    client.send(post(&front, "/api/eval/rollup", "{}")).await;
    // The pipe opens for writing once the rollup reads it. A thread of its own, which nothing waits for.
    let (opened, writer) = oneshot::channel();
    std::thread::spawn(move || opened.send(std::fs::File::options().write(true).open(ledger)));
    let writer = soon("the read of the ledger", writer)
        .await
        .expect("opened")
        .expect("a writer");
    the_group_stays_until_answered(&mut front, &data.0, client, || drop(writer)).await;
    front.stop().await;
}

/// Records incidents as a TypeScript engine that does not own the group and so deletes none.
const RECORD_WITHOUT_THE_GROUP: &str = r#"
const { takeOwners } = await import("./desktop/engine_owners.ts");
const { recordIncident } = await import("./desktop/incident_store.ts");
const { dir, count } = await Bun.stdin.json();
const table = await Bun.file("docs/parity/engine-owners.json").text();
takeOwners(Object.fromEntries(JSON.parse(table).groups.map((g) => [g.name, g.name === "incidents" ? "rust" : "typescript"])), table);
const input = { kind: "unclean-shutdown", outcome: "pending", product: "LucidAgent", version: "2.3.0", platform: "linux", arch: "x64", summary: "The previous run exited without a clean shutdown.", events: [] };
console.log(JSON.stringify(Array.from({ length: count }, (_, n) => recordIncident(input, dir, 1790000000000 + n * 1000).id)));
"#;

/// The front door deletes the old incidents when it gets the group: a change of owner waits for that.
#[tokio::test]
async fn the_deletion_of_old_incidents_ends_before_the_group_goes() {
    let data = Folder::new();
    let dir = data.0.join("incidents");
    let count = INCIDENT_KEEP + 1;
    common::bun(
        RECORD_WITHOUT_THE_GROUP,
        &json!({ "dir": dir, "count": count }),
    );
    let recorded = list_incidents(Some(&dir));
    assert_eq!(recorded.len(), count);
    // The deletion reads them all first: one that is a pipe holds it for as long as this test likes.
    #[cfg(unix)]
    let (record, text) = {
        let record = dir.join(format!("{}.json", recorded[0].id));
        let text = std::fs::read(&record).expect("there");
        std::fs::remove_file(&record).expect("it is ours");
        let made = std::process::Command::new("mkfifo").arg(&record).status();
        assert!(made.expect("mkfifo runs").success());
        (record, text)
    };
    // Windows has none: there the deletion is held at the lock of the folder, for which it waits 2 s.
    #[cfg(windows)]
    let writing = held(&dir, "incidents-write");
    let owners = r#"{ "incidents": "rust" }"#;
    let mut front = Front::start(&data.0, "a", free_port(), owners).await;
    // The pipe opens for writing once the deletion reads it. A thread of its own, which nothing waits for.
    #[cfg(unix)]
    let writer = {
        let (opened, writer) = oneshot::channel();
        let pipe = record.clone();
        std::thread::spawn(move || opened.send(std::fs::File::options().write(true).open(pipe)));
        let writer = soon("the deletion", writer).await.expect("opened");
        front.up(1).await;
        writer.expect("a writer")
    };
    // The 2 s run from the start of the deletion, so the engine is not waited for.
    #[cfg(windows)]
    front
        .until("the groups", |log| {
            log.contains("the TypeScript engine starts")
        })
        .await;
    front.give("a", INCIDENTS_BACK).await;
    front
        .until("the change to wait", |log| log.contains(AT_WORK))
        .await;
    assert!(!free(&data.0, "incidents"), "the group stays meanwhile");
    #[cfg(unix)]
    {
        use std::io::Write as _;
        // A file again before the deletion goes on, for whoever reads it next.
        std::fs::remove_file(&record).expect("it is ours");
        std::fs::write(&record, &text).expect("written");
        let mut writer = writer;
        writer.write_all(&text).expect("read");
    }
    #[cfg(windows)]
    drop(writing);
    // A report deletes nothing, so what is gone now was deleted by the front door when it got the group.
    soon("the group to go", async {
        loop {
            let request = read(&front, "/api/incidents/report?id=none");
            let (_, _, body) = connect_when_up(front.addr).await.ask(request).await;
            let body: Value = serde_json::from_slice(&body).expect("JSON");
            if body["by"] == "typescript" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(list_incidents(Some(&dir)).len(), INCIDENT_KEEP);
    front.stop().await;
}

/// The group comes with a change: the deletion waits until the engine is back, and is not left out.
#[tokio::test]
async fn the_old_incidents_are_deleted_once_a_change_has_brought_the_group() {
    let data = Folder::new();
    let dir = data.0.join("incidents");
    let count = INCIDENT_KEEP + 1;
    common::bun(
        RECORD_WITHOUT_THE_GROUP,
        &json!({ "dir": dir, "count": count }),
    );
    let mut front = Front::start(&data.0, "a", free_port(), INCIDENTS_BACK).await;
    front.up(1).await;
    front.give("a", r#"{ "incidents": "rust" }"#).await;
    front.up(2).await;
    soon("the oldest goes", async {
        while list_incidents(Some(&dir)).len() > INCIDENT_KEEP {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    front.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_to_end_is_heard_while_a_request_is_waited_for() {
    let data = Folder::new();
    let (id, record) = incident(&data.0);
    let mut front = Front::start(&data.0, "a", free_port(), r#"{ "incidents": "rust" }"#).await;
    front.up(1).await;
    let _writing = Stalled::new(&record).await;
    let mut client = connect_when_up(front.addr).await;
    let seen = format!(r#"{{"id":"{id}"}}"#);
    client
        .send(post(&front, "/api/incidents/seen", &seen))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    front.give("a", INCIDENTS_BACK).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!front.log().contains(ENDS), "{}", front.log());
    let told = std::time::Instant::now();
    front.stop().await;
    assert!(
        told.elapsed() < Duration::from_secs(1),
        "{:?}",
        told.elapsed()
    );
}

/// A front door that was killed leaves its engine for a moment, also when it was on another port.
#[tokio::test]
async fn an_engine_left_by_a_front_door_on_another_port_is_waited_for() {
    let data = Folder::new();
    let ending = held(&data.0, &format!("engine-{}", free_port()));
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    drop(connect_when_up(front.addr).await);
    tokio::time::sleep(Duration::from_secs(1)).await;
    // Nothing that another front door waits for is held meanwhile.
    assert!(
        free(&data.0, "owner-switch") && free(&data.0, "usage"),
        "{}",
        front.log()
    );
    drop(ending);
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Rust, "{}", front.log());
    front.stop().await;
}

/// A TypeScript engine that looks whether a shared group is free has it alone meanwhile.
#[tokio::test]
async fn a_shared_group_that_somebody_has_alone_is_waited_for() {
    let data = Folder::new();
    let looking = held(&data.0, "usage");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    drop(connect_when_up(front.addr).await);
    tokio::time::sleep(Duration::from_secs(2)).await;
    drop(looking);
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Rust, "{}", front.log());
    front.stop().await;
}

/// The one that gives up says why, and none does because another front door takes its time.
#[tokio::test]
async fn three_front_doors_at_once_outlast_a_group_that_is_held_for_a_while() {
    let data = Folder::new();
    let held_usage = held(&data.0, "usage");
    let (a, b, c) = tokio::join!(
        Front::start(&data.0, "a", free_port(), USAGE_IN_RUST),
        Front::start(&data.0, "b", free_port(), USAGE_IN_RUST),
        Front::start(&data.0, "c", free_port(), USAGE_IN_RUST),
    );
    tokio::time::sleep(Duration::from_secs(8)).await;
    drop(held_usage);
    let mut in_rust = 0;
    for mut front in [a, b, c] {
        // One that waited for the group for too long ends: the table gives it to this program, so no other owners are left.
        let log = soon("up or ended", async {
            loop {
                let log = front.log();
                if log.contains("cannot start: ") || log.contains("the TypeScript engine is up") {
                    return log;
                }
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
        assert!(!log.contains("still holds the lock owner-switch"), "{log}");
        if log.contains("cannot start: ") {
            assert!(log.contains("still holds the group usage"), "{log}");
        } else {
            assert_eq!(front.usage_by().await, Owner::Rust, "{log}");
            in_rust += 1;
            front.stop().await;
        }
    }
    assert!(in_rust >= 2, "{in_rust}");
}

/// The stand-in engine of the front door on `port`, standing still until this is dropped: then it is killed, also when
/// the test fails.
#[cfg(unix)]
struct Stopped(rustix::process::Pid);

#[cfg(unix)]
impl Stopped {
    fn engine_on(data: &Path, port: u16) -> Self {
        use rustix::process::{Pid, Signal, kill_process};
        let pid = std::fs::read_to_string(data.join(format!("engine-pid-{port}")));
        let pid = pid.expect("it has started").parse().expect("a number");
        let pid = Pid::from_raw(pid).expect("a process");
        kill_process(pid, Signal::STOP).expect("our own front door's engine");
        Self(pid)
    }
}

#[cfg(unix)]
impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = rustix::process::kill_process(self.0, rustix::process::Signal::KILL);
    }
}

/// Two front doors start beside the engine of one that was killed, one of them on its port, and that engine takes a
/// while to end: both wait for it, and both own `usage`.
#[cfg(unix)]
#[tokio::test]
async fn an_ending_engine_is_waited_for_also_beside_a_front_door_on_its_port() {
    let data = Folder::new();
    std::fs::write(data.0.join("group-wait"), "").expect("written");
    for goes_on in [400, 570].map(Duration::from_millis) {
        let ports = [free_port(), free_port()];
        let mut gone = Front::start(&data.0, "gone", ports[0], USAGE_IN_RUST).await;
        gone.up(1).await;
        let engine = Stopped::engine_on(&data.0, ports[0]);
        gone.crash().await;
        assert!(
            !free(&data.0, &format!("engine-{}", ports[0])),
            "still held"
        );
        let (mut a, mut b) = tokio::join!(
            Front::start(&data.0, "a", ports[0], USAGE_IN_RUST),
            Front::start(&data.0, "b", ports[1], USAGE_IN_RUST),
        );
        tokio::time::sleep(goes_on).await;
        drop(engine);
        a.up(1).await;
        b.up(1).await;
        assert_eq!(
            (a.usage_by().await, b.usage_by().await),
            (Owner::Rust, Owner::Rust),
            "{goes_on:?}: {}{}",
            a.log(),
            b.log()
        );
        a.stop().await;
        b.stop().await;
        engines_gone(&data.0, &ports).await;
    }
}

/// Only a regular file can be the lock of an engine.
#[tokio::test]
async fn what_is_no_file_in_the_place_of_an_engine_s_lock_is_nobody() {
    let data = Folder::new();
    std::fs::create_dir_all(data.0.join("locks/engine-6000.lock")).expect("made");
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    front.up(1).await;
    assert_eq!(front.usage_by().await, Owner::Rust, "{}", front.log());
    front.stop().await;
}

/// The status of a GET as the page sends it.
async fn get(front: &Front, target: &str) -> u16 {
    let request = format!(
        "GET {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
        front.addr
    );
    let (code, ..) = connect_when_up(front.addr).await.ask(request).await;
    code
}

#[cfg(unix)]
const COUNT: &str = "/api/code-activity?count=1";

/// A `git` that takes `seconds`, and a session in a repository, so that a count of the code activity takes that long.
/// Gives the folder of that `git`.
#[cfg(unix)]
fn slow_git(data: &Path, seconds: u32) -> PathBuf {
    git_that(data, &format!("sleep {seconds}"))
}

/// [`slow_git`] that goes on while the file `git-hold` of `data` is there, and makes `git-ran` once it is asked.
#[cfg(unix)]
fn held_git(data: &Path) -> PathBuf {
    let (ran, hold) = (data.join("git-ran"), data.join("git-hold"));
    std::fs::write(&hold, "").expect("written");
    let (ran, hold) = (ran.display(), hold.display());
    git_that(
        data,
        &format!(": > '{ran}'\nwhile [ -e '{hold}' ]; do sleep 0.05; done"),
    )
}

#[cfg(unix)]
fn git_that(data: &Path, does: &str) -> PathBuf {
    // Only a repository under the home folder is counted.
    let (repo, bin) = (data.join("home/repo"), data.join("bin"));
    let sessions = data.join("home/.omp/agent/sessions/w");
    for folder in [&repo.join(".git"), &bin, &sessions] {
        std::fs::create_dir_all(folder).expect("made");
    }
    let session = json!({ "type": "session", "cwd": repo });
    std::fs::write(sessions.join("1.jsonl"), format!("{session}\n")).expect("written");
    let git = bin.join("git");
    exec_file::executable(&git, format!("#!/bin/sh\n{does}\nexit 1\n"));
    bin
}

/// A change taken back while the engine it started hangs ends that engine and goes back.
#[tokio::test]
async fn a_change_taken_back_while_the_new_engine_hangs_is_undone() {
    let data = Folder::new();
    std::fs::write(data.0.join("hang"), "").expect("written");
    let owners = r#"{ "incidents": "rust" }"#;
    let mut front = Front::start(&data.0, "a", free_port(), owners).await;
    front.up(1).await;
    front.give("a", INCIDENTS_AND_KNOWLEDGE_IN_RUST).await;
    front
        .until("the engine's end", |log| log.contains(ENDS))
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let began = std::time::Instant::now();
    front.give("a", owners).await;
    front.up(2).await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(get(&front, "/api/incidents").await, 200, "{}", front.log());
    front.stop().await;
}

/// A change brings `usage`, the engine does not start with it, and a long count begins between the tries: the way back
/// does not wait for it, and the program goes on.
#[cfg(unix)]
#[tokio::test]
async fn a_long_request_between_the_tries_of_a_start_holds_nothing_up() {
    let data = Folder::new();
    let git = slow_git(&data.0, 8);
    let mut front = Front::start_with(&data.0, "a", free_port(), USAGE_BACK, Some(&git)).await;
    front.up(1).await;
    std::fs::write(data.0.join("refuse-usage"), "").expect("written");
    front.give("a", USAGE_IN_RUST).await;
    let failed = |log: &str| log.contains("next try within");
    front.until("a failed start", failed).await;
    let mut client = connect_when_up(front.addr).await;
    client
        .send(format!(
            "GET {COUNT} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
            front.addr
        ))
        .await;
    let began = std::time::Instant::now();
    front.up(2).await;
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    soon("the count's answer", client.head())
        .await
        .expect("answered");
    assert!(
        front.child.try_wait().expect("asked").is_none(),
        "{}",
        front.log()
    );
    front.stop().await;
}

/// While a long request of a group that stays is at work, a change waits and everything goes on as before.
#[cfg(unix)]
#[tokio::test]
async fn a_change_waits_for_a_long_request_without_refusing_others() {
    let data = Folder::new();
    let git = slow_git(&data.0, 6);
    let owners = r#"{ "incidents": "rust", "usage": "rust" }"#;
    let mut front = Front::start_with(&data.0, "a", free_port(), owners, Some(&git)).await;
    front.up(1).await;
    let mut client = connect_when_up(front.addr).await;
    client
        .send(format!(
            "GET {COUNT} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
            front.addr
        ))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    front.give("a", INCIDENTS_USAGE_AND_KNOWLEDGE_IN_RUST).await;
    // Well before the count's end.
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(3) {
        assert_eq!(get(&front, "/api/incidents").await, 200, "{}", front.log());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!front.log().contains(ENDS), "{}", front.log());
    let head = soon("the count", client.head()).await.expect("answered");
    assert_eq!(common::status(&head), 200, "{head}");
    front.up(2).await;
    front.stop().await;
}

/// An engine that hangs is ended for a change although a report waits for it.
#[tokio::test]
async fn an_engine_that_hangs_is_ended_while_a_report_waits_for_it() {
    let data = Folder::new();
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    front.up(1).await;
    let mut client = connect_when_up(front.addr).await;
    let report = r#"{"provider":"slow-forever","headers":{}}"#;
    client
        .send(post(&front, "/api/usage/limits/report", report))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::write(data.0.join("busy"), "hang").expect("written");
    let began = std::time::Instant::now();
    front.give("a", USAGE_AND_KNOWLEDGE_IN_RUST).await;
    soon(
        "the engine's end",
        front.until("its end", |log| log.contains(ENDS)),
    )
    .await;
    std::fs::remove_file(data.0.join("busy")).expect("it is ours");
    front.up(2).await;
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "{:?}",
        began.elapsed()
    );
    front.stop().await;
}

/// An orphaned engine that stands still is waited for once, not at every try of a change.
#[tokio::test]
async fn an_orphaned_engine_that_stands_still_is_waited_for_once() {
    let data = Folder::new();
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_BACK).await;
    front.up(1).await;
    let _stuck = held(&data.0, &format!("engine-{}", free_port()));
    let began = std::time::Instant::now();
    front.give("a", USAGE_IN_RUST).await;
    front.up(2).await;
    // One wait is 10 s (`OLD_ENGINE_WAIT`).
    assert!(
        began.elapsed() < Duration::from_secs(19),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(front.usage_by().await, Owner::Typescript);
    front.stop().await;
}

/// The engine dies while a change waits for a long request on a group that is to go: it is up again at once with the
/// owners it had, and the change comes after the request.
#[cfg(unix)]
#[tokio::test]
async fn an_engine_that_dies_while_a_change_waits_is_up_again_before_the_change() {
    let data = Folder::new();
    // A count that goes on until this test lets it end.
    let git = held_git(&data.0);
    let mut front = Front::start_with(&data.0, "a", free_port(), USAGE_IN_RUST, Some(&git)).await;
    front.up(1).await;
    let mut client = connect_when_up(front.addr).await;
    client
        .send(format!(
            "GET {COUNT} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {MAIN}\r\n\r\n",
            front.addr
        ))
        .await;
    soon("the count", async {
        while !data.0.join("git-ran").exists() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    front.give("a", USAGE_BACK).await;
    front
        .until("the change to wait", |log| log.contains(AT_WORK))
        .await;
    std::fs::write(data.0.join("die"), "").expect("written");
    // The count is not over, so the engine does not wait for it to come up again.
    front.up(2).await;
    assert!(!free(&data.0, "usage"), "with the owners it had");
    std::fs::remove_file(data.0.join("git-hold")).expect("removed");
    let head = soon("the count", client.head()).await.expect("answered");
    assert_eq!(common::status(&head), 200, "{head}");
    front.up(3).await;
    assert_eq!(front.usage_by().await, Owner::Typescript);
    front.stop().await;
}

/// A report whose body ends after a change that leaves `usage` here goes to the engine that runs then, and the change
/// did not wait for it.
#[tokio::test]
async fn a_report_that_ends_after_a_change_reaches_the_new_engine() {
    let data = Folder::new();
    let mut front = Front::start(&data.0, "a", free_port(), USAGE_IN_RUST).await;
    front.up(1).await;
    let whole = post(
        &front,
        "/api/usage/limits/report",
        r#"{"provider":"p","headers":{}}"#,
    );
    let (first, last) = whole.split_at(whole.len() - 1);
    let mut client = connect_when_up(front.addr).await;
    client.send(first).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let began = std::time::Instant::now();
    front.give("a", USAGE_AND_KNOWLEDGE_IN_RUST).await;
    front.up(2).await;
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    let (code, _, body) = client.ask(last).await;
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    front.stop().await;
}

/// As the app starts the program: it gives up when the engine does not come up, but not because of the owners.
#[tokio::test]
async fn owners_that_never_worked_give_way_to_the_table_and_the_user_is_told() {
    let data = Folder::new();
    let file = data.0.join("owners.json");
    std::fs::write(&file, KNOWLEDGE_IN_RUST).expect("written");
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

/// Where this program would start no agent, because the only sandbox program is one that others could have put there, the
/// chat stays with the TypeScript engine, whatever the owners say.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_chat_that_would_not_start_here_is_not_taken() {
    use std::os::unix::fs::PermissionsExt as _;

    let data = Folder::new();
    let (owners, bin) = (data.0.join("owners.json"), data.0.join("bin"));
    std::fs::write(&owners, r#"{ "chat": "rust" }"#).expect("written");
    std::fs::create_dir(&bin).expect("made");
    let said = async || {
        // Without a line on its input it ends before it starts an engine.
        let ran = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &common::free_port().to_string(), "--owners"])
            .arg(&owners)
            .arg("--engine-folder")
            .arg(&data.0)
            .args(["--", "/nowhere/engine"])
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            .env("LUCID_DATA_ROOT", &data.0)
            .env("HOME", &data.0)
            .env("PATH", &bin)
            .stdin(Stdio::null())
            .output();
        let ran = soon("its end", ran).await.expect("it runs");
        String::from_utf8_lossy(&ran.stderr).into_owned()
    };
    let kept = "the TypeScript engine keeps the chat";
    let log = said().await;
    assert!(
        !log.contains(kept),
        "no sandbox at all is no refusal: {log}"
    );

    let bwrap = bin.join("bwrap");
    std::fs::write(&bwrap, "#!/bin/sh\n").expect("written");
    std::fs::set_permissions(&bwrap, std::fs::Permissions::from_mode(0o777)).expect("changed");
    let log = said().await;
    assert!(log.contains(kept), "{log}");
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
        let (mut switch, served) = OwnerSwitch::new(&data.0, wanted);
        let (state, engine) = watch::channel(EngineState::Down("not yet".to_owned()));
        let front = FrontDoor::new(port, engine.clone(), served.clone(), Limits::default())
            .with_guards(switch.guards());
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
            chat: Arc::default(),
            personal_key: None,
        };
        let command = EngineCommand {
            program: "bun".into(),
            args: args.into_iter().map(Into::into).collect(),
            folder: data.0.clone(),
        };
        let sockets = SocketFolder::new(&data.0, port).expect("a name");
        let mut old = DataFolder::new(&data.0, port, "nonce");
        let (stop, stopped) = oneshot::channel::<()>();
        let supervisor = tokio::spawn(async move {
            let stop = async {
                let _ = stopped.await;
            };
            supervise(
                command,
                FirstStart::Repeat,
                what,
                sockets,
                &mut old,
                &mut switch,
                state,
                stop,
            )
            .await
        });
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

async fn a_turn_is_told(calls: &InternalCalls, done: &Path) {
    let before = calls.chat_preamble("s 1", CreatorMode::On).await;
    assert_eq!(before, Ok("s 1 true".to_owned()), "both are handed on");
    let message = |body: Value| body.as_object().expect("an object").clone();
    assert_eq!(
        calls.chat_ask("p/m", &message(json!({ "no": 1 }))).await,
        Ok(ChatAsk::Refused {
            refused: "not p/m".to_owned()
        }),
        "why it goes nowhere"
    );
    assert_eq!(
        calls.chat_ask("m ", &message(json!({ "text": "x" }))).await,
        Ok(ChatAsk::Ready {
            text: "m x".to_owned(),
            shown: "x".to_owned(),
            note: String::new(),
            goal: None,
        }),
        "what it is for whom"
    );
    for (error, limited) in [("a limit", true), ("no route", false)] {
        assert_eq!(calls.is_usage_limit(error).await, Ok(limited), "{error}");
    }
    let turn = EndedTurn {
        session: "s1".to_owned(),
        asked: "a question".to_owned(),
        // More than any other call may hold.
        answer: "x".repeat(200_000),
        model: "p/m".to_owned(),
        ran: Some(Ran {
            started_at: 5,
            took_ms: 9,
            first_ms: None,
            ok: true,
            tokens_in: Some(7.0),
            cost_usd: None,
        }),
    };
    assert_eq!(calls.chat_ended(&turn).await, Ok(()), "taken");
    let last = lines(done).pop().expect("noted");
    let noted: Value = serde_json::from_str(&last).expect("JSON");
    assert_eq!(noted["answer"], turn.answer, "whole");
    let ran = json!({ "startedAt": 5, "tookMs": 9, "ok": true, "tokensIn": 7 });
    assert_eq!(noted["ran"], ran, "what is known of it");
    let shown = format!("{turn:?}");
    assert!(!shown.contains("a question"), "no text in a log");
}

async fn an_agent_is_prepared(calls: &InternalCalls, data: &Path) {
    let prepared = calls.prepare_agent(data).await.expect("prepared");
    assert_eq!(prepared.skills, data.join("skills.json"), "its skills");
    let link = "http://127.0.0.1:1/x?t=agent".to_owned();
    assert_eq!(
        prepared.env,
        [("LUCID_KB_RETRIEVE_URL".to_owned(), link)].into(),
        "the addresses for it"
    );
    let servers = serde_json::json!([{ "name": "one", "key": "sk-1" }]);
    assert_eq!(prepared.mcp_servers, servers, "its tool servers");
    let shown = format!("{prepared:?}");
    assert!(
        !shown.contains("t=agent") && !shown.contains("sk-1"),
        "names only"
    );
    let broken = calls.prepare_agent(&data.join("broken")).await;
    assert_eq!(
        broken.map(|p| p.skills),
        Err(CallError::Refused("internal error".to_owned())),
        "no start without its skills"
    );
}

/// Whatever the token.
async fn the_public_port_passes_none_on(port: u16) {
    let mut client = Conn::open((Ipv4Addr::LOCALHOST, port).into()).await;
    for path in [
        "/internal/agent/prepare",
        "/internal/agent/restart",
        "/internal/browser-relay/host",
        "/internal/chat/ask",
        "/internal/chat/ended",
        "/internal/chat/preamble",
        "/internal/chat/startup-model",
        "/internal/chat/usage-limit",
        "/internal/workspace/changed",
        "/internal/credentials/reload",
        "/internal/security/block",
        "/internal/session",
        "/internal/busy",
        "/internal/workspace/clone",
        "/internal/security/event",
        "/internal/command/event",
        "/internal/complete",
        "/internal/skills/discover",
        "/internal/history/live",
        "/internal/history/steps",
        "/x/../internal/session",
        "/%2e/internal/session",
    ] {
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-lucid-internal: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
        );
        assert_eq!(client.ask(request).await.0, 403, "{path}");
        client = Conn::open((Ipv4Addr::LOCALHOST, port).into()).await;
    }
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
    the_public_port_passes_none_on(running.port).await;
    let done = data.0.join("calls");
    assert_eq!(lines(&done), [""; 0], "nothing was done");

    assert_eq!(calls.current_session().await, Ok(Some("s1".to_owned())));
    assert_eq!(calls.busy().await, Ok(None));
    assert_eq!(calls.restart_agent().await, Ok(()));
    assert_eq!(calls.current_session().await, Ok(None));
    assert_eq!(calls.reload_credentials().await, Ok(()));
    assert_eq!(calls.record_block(&block).await, Ok(()));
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
    assert_eq!(calls.workspace_changed().await, Ok(()));
    assert_eq!(lines(&done).last().map(String::as_str), Some("workspace"));
    let host = calls.relay_host(true).await.expect("answered");
    assert_eq!(host.host_command, Some(vec!["/made/up/bun".to_owned()]));
    assert_eq!(host.omp_bin.as_deref(), Some("/made/up/omp"));
    assert_eq!(
        calls.relay_host(false).await.expect("answered").omp_bin,
        None
    );

    events_are_noted(&calls, &done).await;
    skills_are_found(&calls, &data.0).await;
    an_agent_is_prepared(&calls, &data.0).await;
    a_turn_is_told(&calls, &done).await;
    let told = lines(&done);
    let different: std::collections::HashSet<_> = told.iter().collect();
    assert_eq!(different.len(), told.len(), "each call once: {told:?}");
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
    assert_eq!(lines(&done), told, "nothing was asked twice");
}

/// The engine is not ended for the change while a record is on its way, which would leave nobody knowing what became of
/// it.
#[tokio::test]
async fn a_change_of_owner_waits_for_a_record_on_its_way() {
    let data = Folder::new();
    let running = Running::start(&data, "{}").await;
    running.up().await;
    let seen = data.0.join("slow");
    std::fs::write(&seen, "").expect("written");
    let calls = running.calls(TOKEN);
    let record = tokio::spawn(async move {
        calls
            .record_reachout(ReachoutKind::ReportFetch, FETCHED)
            .await
    });
    soon("the record", async {
        while lines(&seen).is_empty() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    running.wish(r#"{ "knowledge": "rust" }"#);
    running.owned_by(Owner::Rust).await;
    assert_eq!(record.await.expect("it ran"), Ok(()), "it was answered");
    let done = lines(&data.0.join("calls"));
    assert_eq!(done.len(), 1, "the engine wrote it down: {done:?}");
    running.stop().await;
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
