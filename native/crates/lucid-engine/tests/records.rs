// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The records the TypeScript engine did not get are kept, in order, and sent once an engine is up
//! (`docs/parity/internal-calls.md`). A stand-in takes the calls.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{AGAIN, Conn, Folder, SmallEngine, prove, soon, who};
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::internal::{
    Block, CallError, CommandEvent, CommandMode, CommitDecision, InternalCalls, ReachoutKind,
};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::sleep;

const TOKEN: &str = "internal-token-of-this-start-0123";
/// Longer than the pause before a record that did not arrive is sent again.
const PAST_A_PAUSE: Duration = Duration::from_millis(1500);
const BLOCK: Block<'static> = Block {
    tool: "skill_import",
    severity: "high",
    findings: "1",
    reason: "a test",
    session_id: None,
};

#[derive(Default)]
struct Seen {
    /// Path and body of each call, in the order they arrived.
    calls: Mutex<Vec<(String, Value)>>,
    /// Calls are taken and get no answer.
    mute: AtomicBool,
    /// As many of the next connections are closed at the health question, before anything is sent on them.
    refused: AtomicUsize,
    /// As many of the next connections stay open and say nothing to the health question.
    silent: AtomicUsize,
}

/// One of `left`, which only this takes from.
fn takes_one(left: &AtomicUsize) -> bool {
    left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

async fn serve(seen: Arc<Seen>, mut c: Conn, who: Identity) {
    if takes_one(&seen.refused) {
        let _ = c.head().await;
        return;
    }
    if takes_one(&seen.silent) {
        let _ = c.head().await;
        std::future::pending::<()>().await;
    }
    if !prove(&mut c, &who).await {
        return;
    }
    while let Some(head) = c.head().await {
        let body = c.body(&head).await;
        let path = head.split(' ').nth(1).expect("a path").to_owned();
        let body = serde_json::from_slice(&body).expect("JSON");
        seen.calls.lock().expect("lock poisoned").push((path, body));
        if seen.mute.load(Ordering::SeqCst) {
            return;
        }
        let answer = r#"{"ok":true,"data":null}"#;
        c.send(format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        ))
        .await;
    }
}

/// A stand-in engine that is not up until the test says so.
struct Stand {
    seen: Arc<Seen>,
    state: watch::Sender<EngineState>,
    up: EngineState,
    calls: InternalCalls,
    _engine: SmallEngine,
    _folder: Folder,
}

impl Stand {
    fn new() -> Self {
        let folder = Folder::new();
        let file = folder.0.join("engine.sock");
        let seen = Arc::new(Seen::default());
        let it = who();
        let (serving, identity) = (Arc::clone(&seen), it.clone());
        let engine = SmallEngine::on_file(&file, move |c| {
            serve(Arc::clone(&serving), c, identity.clone())
        });
        let (running, mut lifeline) = Engine::started(&file, std::process::id(), it);
        tokio::spawn(async move {
            while let Some(yes) = lifeline.asked().await {
                let _ = yes.send(());
            }
        });
        let (state, watched) = watch::channel(EngineState::Down("it is starting".to_owned()));
        let calls = InternalCalls::new(watched, 4000, TOKEN);
        Self {
            seen,
            state,
            up: EngineState::Up(running),
            calls,
            _engine: engine,
            _folder: folder,
        }
    }

    fn come_up(&self) {
        self.state.send_replace(self.up.clone());
    }

    fn go_down(&self) {
        self.state
            .send_replace(EngineState::Down("it has ended".to_owned()));
    }

    fn arrived(&self) -> Vec<(String, Value)> {
        self.seen.calls.lock().expect("lock poisoned").clone()
    }

    /// The `reason` of each call that arrived, in their order.
    fn reasons(&self) -> Vec<String> {
        let arrived = self.arrived();
        let reasons = arrived
            .iter()
            .filter_map(|(_, body)| body["reason"].as_str());
        reasons.map(str::to_owned).collect()
    }

    async fn until_arrived(&self, n: usize) {
        soon("the records", async {
            while self.arrived().len() < n {
                sleep(AGAIN).await;
            }
        })
        .await;
    }

    async fn record(&self, reason: &str) {
        let sent = self
            .calls
            .record_reachout(ReachoutKind::ReportFetch, reason)
            .await;
        assert_eq!(sent, Ok(()), "{reason}");
    }
}

#[tokio::test]
async fn kept_records_arrive_in_their_order_once_an_engine_is_up() {
    let stand = Stand::new();
    assert_eq!(stand.calls.record_block(&BLOCK).await, Ok(()), "a block");
    let created = CommandEvent::Created {
        name: "fix",
        mode: CommandMode::Send,
    };
    assert_eq!(stand.calls.command_event(created).await, Ok(()), "an event");
    stand.record("third").await;
    assert_eq!(stand.arrived(), []);
    // Only the three records are kept.
    let restart = stand.calls.restart_agent().await;
    assert!(matches!(restart, Err(CallError::NotSent(_))), "{restart:?}");

    stand.come_up();
    // Those before it still wait, so it goes behind them.
    stand.record("fourth").await;
    stand.until_arrived(4).await;
    sleep(PAST_A_PAUSE).await;
    let fetch = |reason: &str| {
        let body = json!({ "type": "report_fetch", "tool": "git", "reason": reason });
        ("/internal/security/event".to_owned(), body)
    };
    assert_eq!(
        stand.arrived(),
        [
            (
                "/internal/security/block".to_owned(),
                json!({ "tool": "skill_import", "severity": "high", "findings": "1", "reason": "a test" })
            ),
            (
                "/internal/command/event".to_owned(),
                json!({ "event": "command_created", "name": "fix", "mode": "send" })
            ),
            fetch("third"),
            fetch("fourth"),
        ],
        "each once, and no restart"
    );
}

#[tokio::test]
async fn a_commit_decision_is_a_security_event() {
    let stand = Stand::new();
    stand.come_up();
    for (decision, reason) in [
        (CommitDecision::Allow, "hooks run: lane"),
        (CommitDecision::Block, "required isolation: lane"),
    ] {
        assert_eq!(stand.calls.record_commit(decision, reason).await, Ok(()));
    }
    stand.until_arrived(2).await;
    let event = |decision: &str, reason: &str| {
        let body = json!({ "type": "exec_decision", "tool": "git_ai.commit",
            "decision": decision, "reason": reason });
        ("/internal/security/event".to_owned(), body)
    };
    assert_eq!(
        stand.arrived(),
        [
            event("allow", "hooks run: lane"),
            event("block", "required isolation: lane"),
        ]
    );
}

#[tokio::test]
async fn a_record_without_an_answer_is_not_sent_again() {
    let stand = Stand::new();
    stand.seen.mute.store(true, Ordering::SeqCst);
    stand.come_up();
    let sent = stand.calls.record_block(&BLOCK).await;
    assert!(matches!(sent, Err(CallError::NoAnswer(_))), "{sent:?}");
    // A kept one that gets no answer when its turn comes.
    stand.go_down();
    stand.record("kept").await;
    stand.come_up();
    stand.until_arrived(2).await;
    sleep(PAST_A_PAUSE).await;
    assert_eq!(stand.arrived().len(), 2, "{:?}", stand.arrived());

    // And nothing is left in the way of the next one.
    stand.seen.mute.store(false, Ordering::SeqCst);
    stand.record("next").await;
    stand.until_arrived(3).await;
    assert_eq!(stand.reasons(), ["a test", "kept", "next"]);
}

#[tokio::test]
async fn a_record_that_an_engine_which_is_up_did_not_get_stays_in_front() {
    let stand = Stand::new();
    stand.come_up();
    // The call itself and the first try of the queue.
    stand.seen.refused.store(2, Ordering::SeqCst);
    stand.record("first").await;
    stand.record("second").await;
    stand.until_arrived(2).await;
    assert_eq!(stand.reasons(), ["first", "second"]);
    assert_eq!(stand.seen.refused.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn records_of_a_burst_keep_their_order() {
    let stand = Stand::new();
    stand.come_up();
    // The first one does not get through at once, the second would.
    stand.seen.refused.store(1, Ordering::SeqCst);
    tokio::join!(stand.record("first"), stand.record("second"));
    stand.until_arrived(2).await;
    assert_eq!(stand.reasons(), ["first", "second"]);
}

#[tokio::test(start_paused = true)]
async fn a_record_to_an_engine_that_is_silent_before_it_proves_itself_is_kept() {
    let stand = Stand::new();
    stand.come_up();
    stand.seen.silent.store(1, Ordering::SeqCst);
    // It never went out, so it goes again.
    stand.record("waited").await;
    stand.until_arrived(1).await;
    sleep(PAST_A_PAUSE).await;
    assert_eq!(stand.reasons(), ["waited"]);
}

#[tokio::test]
async fn a_full_queue_loses_the_oldest() {
    let stand = Stand::new();
    for n in 0..201 {
        stand.record(&n.to_string()).await;
    }
    stand.come_up();
    stand.until_arrived(200).await;
    sleep(PAST_A_PAUSE).await;
    let kept: Vec<String> = (1..201).map(|n| n.to_string()).collect();
    assert_eq!(stand.reasons(), kept);
}

#[tokio::test]
async fn a_caller_that_stops_waiting_does_not_lose_the_record() {
    let stand = Stand::new();
    stand.come_up();
    let record = stand
        .calls
        .record_reachout(ReachoutKind::ReportFetch, "given up");
    // Asked once, so that it is queued, and then dropped.
    tokio::select! {
        biased;
        sent = record => panic!("answered at once: {sent:?}"),
        () = std::future::ready(()) => {}
    }
    stand.until_arrived(1).await;
    assert_eq!(stand.reasons(), ["given up"]);
}

/// The program itself: an engine that comes up once and then stays down, and what its front door records after that.
#[cfg(unix)]
mod program {
    use std::net::{Ipv4Addr, SocketAddr};
    use std::process::Stdio;

    use common::{connect_when_up, free_port, repo};
    use rustix::process::{Pid, Signal, kill_process};
    use tokio::io::AsyncWriteExt as _;
    use tokio::process::Command;

    use super::*;

    const UI: &str = "ui-token-ui-token-ui-token-ui-to";

    const ENGINE: &str = r#"
const { existsSync } = require("node:fs");
const desktop = process.argv.at(-1), data = process.env.LUCID_DATA_ROOT;
const { engineProof, takeHandoff } = await import(desktop + "/engine_handoff.ts");
const owners = await import(desktop + "/engine_owners.ts");
const line = await takeHandoff();
if (existsSync(data + "/down")) process.exit(1);
owners.takeOwners(line.owners, owners.readOwnerTable(desktop + "/.."));
await owners.takeGroups(data, line.publicPort, 0);
setInterval(() => { if (existsSync(data + "/down")) process.exit(1); }, 20);
Bun.serve({ unix: line.engineSocket, idleTimeout: 0, fetch(req) {
  return Response.json({ ok: true, nonce: process.env.LUCID_ENGINE_NONCE, owns: owners.takenGroups(), proof: engineProof(line.engineSecret, req.headers.get("x-lucid-challenge")) });
} });
"#;

    async fn post(addr: SocketAddr, path: &str, body: &str) -> (u16, String) {
        let length = body.len();
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {UI}\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}"
        );
        let (code, _, body) = connect_when_up(addr).await.ask(request).await;
        (code, String::from_utf8_lossy(&body).into_owned())
    }

    /// `POST /api/usercommand` with a draft that is none: the group writes down that it was refused.
    async fn refused_draft(addr: SocketAddr) -> (u16, String) {
        post(addr, "/api/usercommand", "{}").await
    }

    /// An import of a file with a character without width, which the gate refuses: the group records a block.
    async fn refused_import(addr: SocketAddr) -> (u16, String) {
        let files = json!({ "files": [{ "name": "bad.md", "content": "x\u{200b}" }] });
        post(addr, "/api/skills/import", &files.to_string()).await
    }

    #[tokio::test]
    async fn it_ends_with_records_left_and_says_how_many() {
        let folder = Folder::new();
        let data = &folder.0;
        let owners = data.join("owners.json");
        std::fs::write(&owners, r#"{ "skills": "rust" }"#).expect("written");
        let log = data.join("log");
        let desktop = repo().join("desktop");
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
        let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(["--port", &addr.port().to_string(), "--owners"])
            .arg(&owners)
            .arg("--engine-folder")
            .arg(data)
            .args(["--", "bun", "-e", ENGINE])
            .arg(&desktop)
            .env_remove("LUCID_MAIN_PID")
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            .env("LUCID_DATA_ROOT", data)
            .env("LUCID_GUI_SETTINGS_FILE", data.join("gui.json"))
            .env("LUCID_SCANNER_DIR", repo().join("scanner-sidecar"))
            .env("HOME", data)
            .stdin(Stdio::piped())
            .stderr(std::fs::File::create(&log).expect("a file"))
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
        let mut input = program.stdin.take().expect("piped");
        let line = format!("{{\"v\":1,\"mainToken\":\"{UI}\"}}\n");
        input.write_all(line.as_bytes()).await.expect("it reads");
        let said = || std::fs::read_to_string(&log).unwrap_or_default();

        // Up: the workspace routes of the group answer, and the event is refused by the stand-in, which takes none.
        soon("an engine", async {
            while refused_draft(addr).await.0 != 200 {
                sleep(AGAIN).await;
            }
        })
        .await;
        std::fs::write(data.join("down"), "").expect("written");
        soon("its end", async {
            while !said().contains("the TypeScript engine is down") {
                sleep(AGAIN).await;
            }
        })
        .await;
        for _ in 0..201 {
            let (code, body) = refused_draft(addr).await;
            assert_eq!(code, 200, "{body}");
        }
        let (code, body) = refused_import(addr).await;
        assert_eq!(code, 200, "{body}");
        let pid = program.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        kill_process(pid.expect("it runs"), Signal::TERM).expect("told to end");
        let ended = soon("the end", program.wait()).await.expect("it ends");
        assert!(ended.success(), "{ended}");
        let said = said();
        // Each is in the log as it is kept, so a program that is killed leaves a trace.
        for kept in [
            "a command event waits for the TypeScript engine",
            "a block of skill_import waits for the TypeScript engine",
            "200 records for the TypeScript engine were not sent",
            "2 older records for the TypeScript engine were dropped",
        ] {
            assert!(said.contains(kept), "{kept}: {said}");
        }
        assert!(!said.contains("command_rejected"), "{said}");
    }
}
