// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `goal-reads` behind the front door, compared with `desktop/goal_memory.ts`, `desktop/loop_runlog.ts` and
//! `desktop/host_git.ts` run by bun on the same workspace.

mod common;

use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use common::{Conn, Door, Folder, SmallEngine, bun, door_with, up};
use lucid_engine::goals::GoalReads;
use lucid_engine::internal::InternalCalls;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_engine::settings::{self, SettingsGroup};
use lucid_engine::workspace::Workspace;
use lucid_policy::managed_config::PolicySources;
use lucid_vault::engine_vault::EngineVault;
use lucid_vault::fips_crypto::{FipsCrypto, FipsPolicy};
use serde_json::{Value, json};
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The handlers of `desktop/dev.ts` over the real modules.
const TYPESCRIPT: &str = r#"
const g = await import("./desktop/goal_memory.ts");
const l = await import("./desktop/loop_runlog.ts");
const { hostGit } = await import("./desktop/host_git.ts");
const { ws, targets } = await Bun.stdin.json();
const lines = async (args) => {
  const r = await hostGit(ws, args, { timeoutMs: 5000, cap: 2 * 1024 * 1024, providerNames: [] });
  return r.ok && !r.capped ? r.out.split("\n").map((s) => s.trim()).filter(Boolean) : [];
};
const answer = async (target) => {
  const url = new URL(target, "http://x");
  if (url.pathname === "/api/goal/resumable") return { ok: true, data: g.listResumableLoops(ws) };
  if (url.pathname === "/api/goal/reports") {
    const rel = url.searchParams.get("rel");
    if (!rel) return { ok: true, data: g.listGoalReports(ws) };
    const markdown = g.readGoalReport(ws, rel);
    return markdown != null ? { ok: true, data: { rel, markdown } } : { ok: false, error: "report not found" };
  }
  if (url.pathname === "/api/goal/stats") {
    const records = g.readRunLog(ws);
    const stats = l.aggregateRuns(records);
    return { ok: true, data: { stats, summary: l.summarizeRunStats(stats), recent: records.slice(0, 10) } };
  }
  const [head, branches, listed] = await Promise.all([
    lines(["rev-parse", "--abbrev-ref", "HEAD"]), lines(["branch", "--format=%(refname:short)"]), lines(["worktree", "list", "--porcelain"])]);
  return { ok: true, data: { current: head[0] ?? "", branches, worktrees: listed.filter((x) => x.startsWith("worktree ")).map((x) => x.slice(9).trim()) } };
};
const out = [];
for (const target of targets) out.push(await answer(target));
console.log(JSON.stringify(out));
"#;

/// An engine that names no saved keys.
async fn engine() -> SmallEngine {
    SmallEngine::start(|mut c: Conn| async move {
        while let Some(head) = c.head().await {
            let _ = c.body(&head).await;
            let body = r#"{"ok":true,"data":{"entries":[]}}"#;
            c.send(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ))
            .await;
        }
    })
    .await
}

struct Front {
    door: Door,
    _engine: SmallEngine,
}

async fn front(home: &Folder, workspace: &Path) -> Front {
    let settings = home.0.join("lucid-gui.json");
    let text = json!({ "workspace": workspace }).to_string();
    std::fs::write(&settings, text).expect("written");
    let env: HashMap<String, String> = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let reads = Arc::new(GoalReads::new(&home.0, &home.0, settings, env));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"goal-reads":"rust"}"#)
        .expect("a table");
    let engine = engine().await;
    let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_locals(TOKEN.to_owned(), vec![reads])
    })
    .await;
    Front {
        door,
        _engine: engine,
    }
}

async fn get(front: &Front, target: &str, token: &str) -> (u16, Vec<u8>) {
    let addr = front.door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "GET {target} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\n\r\n"
        ))
        .await;
    (status, body)
}

fn git(at: &Path, args: &[&str]) {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .expect("git");
    assert!(ran.status.success(), "git {args:?}");
}

/// Each file is a second newer than the one before: the lists are sorted by time, and two files written in one tick of
/// the clock have no order.
fn put(dir: &Path, name: &str, text: &str) {
    static SECONDS: AtomicU64 = AtomicU64::new(1_800_000_000);
    std::fs::create_dir_all(dir).expect("made");
    let mut file = File::create(dir.join(name)).expect("made");
    file.write_all(text.as_bytes()).expect("written");
    let at = UNIX_EPOCH + Duration::from_secs(SECONDS.fetch_add(1, Ordering::Relaxed));
    file.set_modified(at).expect("dated");
}

/// A repository with a branch, a worktree and every kind of loop file.
fn workspace(at: &Path) {
    std::fs::create_dir_all(at).expect("made");
    git(at, &["init", "-q", "-b", "main"]);
    git(at, &["commit", "-q", "--allow-empty", "-m", "one"]);
    git(at, &["branch", "side"]);
    git(at, &["worktree", "add", "-q", "../tree", "side"]);
    let loops = at.join(".omp").join("loops");
    let memory = |goal: &str, more: &str| {
        format!(
            "# Goal loop: {goal}\n\n- condition: tests pass\n{more}- status: running\n\n## Iteration 1\nwork\n\n## Iteration 2\nmore\n"
        )
    };
    put(
        &loops,
        "a1-first.md",
        &memory("First", "- verify: `make test`\n"),
    );
    put(&loops, "a2-second.md", &memory("Second \u{e9}", ""));
    put(
        &loops,
        "a3-done.md",
        &format!("{}\n## Result\n\nGoal met.\n", memory("Done", "")),
    );
    put(&loops, "notes.md", "not a loop\n");
    put(
        &loops,
        "a3-done.report.md",
        "# After-Action Report: Done\n\n**Outcome:** met\n",
    );
    put(&loops, "a4-stopped.report.md", "nothing to summarize\n");
    put(
        &loops.join("archived"),
        "a0-old.report.md",
        "# After-Action Report: Old\n",
    );
    let run = |n: u32, outcome: &str, reason: &str| {
        json!({ "ts": 1_790_000_000_000_u64 + u64::from(n), "id": format!("r{n}"), "goal": "g", "outcome": outcome,
            "outcomeReason": reason, "iterations": n, "maxIters": 9, "durationMs": 1000 * n + 1, "tools": 3,
            "toolsByType": { "read": 2, "bash": 1 }, "added": n, "removed": 1, "hasLoc": true, "errors": 0,
            "websites": 0, "spendUsd": 0.125, "hasSpend": n.is_multiple_of(2) })
        .to_string()
    };
    let mut log: Vec<String> = (1..=12)
        .map(|n| match n % 3 {
            0 => run(n, "met", ""),
            1 => run(n, "stopped", &format!("{n} of 9 tests fail")),
            _ => run(n, "error", "model went away"),
        })
        .collect();
    log.push("not json".to_owned());
    log.push(json!({ "id": 3, "goal": "g", "outcome": "met" }).to_string());
    put(&loops, "run-log.jsonl", &format!("{}\n", log.join("\n")));
}

#[tokio::test]
async fn a_repository_git_is_not_run_on_has_no_scopes() {
    let (home, place) = (Folder::new(), Folder::new());
    workspace(&place.0.join("ws"));
    git(&place.0, &["clone", "-q", "--shared", "ws", "clone"]);
    let front = front(&home, &place.0.join("clone")).await;
    let (status, body) = get(&front, "/api/goal/scopes", TOKEN).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    let none = json!({ "ok": true, "data": { "current": "", "branches": [], "worktrees": [] } });
    assert_eq!((status, body), (200, none));
}

#[tokio::test]
async fn every_read_is_that_of_typescript() {
    let (home, place) = (Folder::new(), Folder::new());
    let ws = place.0.join("ws");
    workspace(&ws);
    let front = front(&home, &ws).await;
    let targets = [
        "/api/goal/resumable",
        "/api/goal/reports",
        "/api/goal/reports?rel=",
        "/api/goal/reports?rel=.omp/loops/a3-done.report.md",
        "/api/goal/reports?rel=.omp%2Floops%2Farchived%2Fa0-old.report.md",
        "/api/goal/reports?rel=.omp/loops/missing.report.md",
        "/api/goal/reports?rel=../../lucid-gui.json",
        "/api/goal/stats",
        "/api/goal/scopes",
    ];
    let theirs = bun(TYPESCRIPT, &json!({ "ws": ws, "targets": targets }));
    for (i, target) in targets.iter().enumerate() {
        let (status, body) = get(&front, target, TOKEN).await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!((status, &body), (200, &theirs[i]), "{target}");
    }
    // The comparison says something only when there is something to compare.
    assert_eq!(theirs[0]["data"].as_array().map(Vec::len), Some(2));
    assert_eq!(theirs[1]["data"].as_array().map(Vec::len), Some(2));
    assert_eq!(theirs[7]["data"]["stats"]["runs"], 12);
    assert_eq!(
        theirs[8]["data"]["branches"].as_array().map(Vec::len),
        Some(2)
    );
}

/// The TypeScript engine refuses to name the saved keys while this program owns the settings, and git runs only when
/// their names are known.
#[tokio::test]
async fn git_runs_while_this_program_owns_the_settings() {
    let (home, place) = (Folder::new(), Folder::new());
    let ws = place.0.join("ws");
    workspace(&ws);
    let file = home.0.join("lucid-gui.json");
    std::fs::write(&file, json!({ "workspace": ws }).to_string()).expect("written");
    let env = HashMap::from([("PATH".to_owned(), std::env::var("PATH").expect("a PATH"))]);
    let engine = SmallEngine::start(|mut c: Conn| async move {
        while let Some(head) = c.head().await {
            let _ = c.body(&head).await;
            c.send("HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\n\r\n{}")
                .await;
        }
    })
    .await;
    let (_state, state) = watch::channel(up(engine.addr));
    let settings = Arc::new(SettingsGroup::new(
        settings::Config {
            home: home.0.clone(),
            settings: file.clone(),
            before: None,
            vault: EngineVault::with_store(
                &home.0.join("vault"),
                Arc::new(FipsCrypto::probe(FipsPolicy::new(None, None, None))),
                None,
            ),
            env: env.clone(),
            workspace: Workspace::new(home.0.clone(), home.0.clone(), file.clone()),
            policy: PolicySources::from_process(),
            ui_token: TOKEN.to_owned(),
            settings_token: "s".repeat(32),
            vault_token: String::new(),
        },
        InternalCalls::new(state, 1, "internal"),
    ));
    let current = async |owner: &str| {
        let reads = GoalReads::new(&home.0, &home.0, file.clone(), env.clone());
        let owners = format!(r#"{{ "goal-reads": "rust", "settings": "{owner}" }}"#);
        let owners = OwnerTable::embedded()
            .with_owners(&owners)
            .expect("a table");
        let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
            door.with_settings(Arc::clone(&settings))
                .with_locals(TOKEN.to_owned(), vec![Arc::new(reads)])
        })
        .await;
        let request = format!(
            "GET /api/goal/scopes HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\n\r\n",
            door.addr
        );
        let (_, _, body) = Conn::open(door.addr).await.ask(request).await;
        let body: Value = serde_json::from_slice(&body).expect("JSON");
        body["data"]["current"].clone()
    };
    assert_eq!(current("rust").await, "main");
    assert_eq!(current("typescript").await, "", "this engine names none");
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let (home, place) = (Folder::new(), Folder::new());
    let front = front(&home, &place.0).await;
    for route in ["resumable", "reports", "stats", "scopes"] {
        let (status, body) = get(&front, &format!("/api/goal/{route}"), "no").await;
        assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{route}");
    }
}
