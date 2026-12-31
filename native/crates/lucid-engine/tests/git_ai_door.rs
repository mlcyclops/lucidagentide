// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `git-ai` behind the front door, compared with `desktop/git_ai.ts` run by bun: the same steps on two
//! repositories made alike, then the answers and what went to the audit. Real git, no network.

#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{Conn, Door, Folder, SmallEngine, bun, door_with, header, up};
use lucid_engine::git_ai::GitAi;
use lucid_engine::internal::CommitDecision;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The route with the dependencies `dev.ts` gives it, for the steps of the test.
const TYPESCRIPT: &str = r#"
const { writeFileSync, rmSync, chmodSync } = await import("node:fs");
const { execFileSync } = await import("node:child_process");
const { steps, lanes, home, policy } = await Bun.stdin.json();
process.env.HOME = home;
if (policy) process.env.LUCID_MANAGED_CONFIG = policy; else delete process.env.LUCID_MANAGED_CONFIG;
const { GitAi, handleGitAiRoute, realGitAiIo } = await import("./desktop/git_ai.ts");
const audit = [];
const ai = new GitAi({ ...realGitAiIo,
  complete: async () => "", scan: async () => ({ block: false, reason: "" }),
  laneCwd: async (id) => lanes[id] ?? null,
  refused: (reason) => audit.push([false, reason.slice(0, 200)]),
  allowed: (id, hooks) => audit.push([true, `Commit runs the repository's own hooks on the host (${hooks.length ? hooks.join(", ") : "none present"}): ${id}`.slice(0, 200)]),
});
const out = [];
for (const s of steps) {
  if (s.write) writeFileSync(s.write, s.text);
  else if (s.remove) rmSync(s.remove);
  else if (s.run) chmodSync(s.run, 0o755);
  else if (s.git) execFileSync("git", ["-C", s.at, ...s.git]);
  else {
    const init = { method: s.method, ...(s.method === "GET" ? {} : { body: s.body }) };
    const r = await handleGitAiRoute(new Request("http://x" + s.path, init), s.path, ai);
    out.push([r.status, await r.json(), r.headers.get("cache-control")]);
  }
}
console.log(JSON.stringify({ out, audit }));
"#;

/// One side's folders: `repo` with one commit, and `plain`, which is in no repository.
struct Side {
    folder: Folder,
}

impl Side {
    fn new() -> Self {
        let side = Self {
            folder: Folder::new(),
        };
        std::fs::create_dir(side.repo()).expect("a folder");
        std::fs::create_dir(side.plain()).expect("a folder");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "Test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgsign", "false"],
            &["commit", "-q", "--allow-empty", "-m", "start"],
        ] {
            let ran = Command::new("git")
                .arg("-C")
                .arg(side.repo())
                .args(args)
                .status()
                .expect("git");
            assert!(ran.success(), "{args:?}");
        }
        side
    }

    fn repo(&self) -> PathBuf {
        self.folder.0.join("repo")
    }

    fn plain(&self) -> PathBuf {
        self.folder.0.join("plain")
    }

    fn lanes(&self) -> Value {
        json!({ "repo": self.repo(), "plain": self.plain() })
    }
}

enum Step {
    /// A file of the repository.
    Write(&'static str, String),
    Remove(&'static str),
    /// Makes a file executable.
    Run(&'static str),
    Git(&'static [&'static str]),
    Ask(&'static str, &'static str, String),
}

impl Step {
    fn json(&self, repo: &Path) -> Value {
        match self {
            Self::Write(file, text) => json!({ "write": repo.join(file), "text": text }),
            Self::Remove(file) => json!({ "remove": repo.join(file) }),
            Self::Run(file) => json!({ "run": repo.join(file) }),
            Self::Git(args) => json!({ "git": args, "at": repo }),
            Self::Ask(method, path, body) => {
                json!({ "method": method, "path": path, "body": body })
            }
        }
    }
}

struct Front {
    door: Door,
    audit: Arc<Mutex<Vec<(bool, String)>>>,
    passed: Arc<Mutex<Vec<String>>>,
    _engine: SmallEngine,
}

async fn front(side: &Side, policy: Option<PathBuf>) -> Front {
    let lanes: Vec<Value> = side
        .lanes()
        .as_object()
        .expect("lanes")
        .iter()
        .map(|(id, cwd)| json!({ "id": id, "cwd": cwd }))
        .collect();
    let status = json!({ "ok": true, "data": { "lanes": lanes } }).to_string();
    let passed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&passed);
    let engine = SmallEngine::start(move |mut c: Conn| {
        let (status, seen) = (status.clone(), Arc::clone(&seen));
        async move {
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                let line = head.split(" HTTP/").next().expect("a line").to_owned();
                let body = match line.as_str() {
                    "GET /api/fleet/status" => status.clone(),
                    "GET /api/vault/list" => r#"{"ok":true,"data":{"entries":[]}}"#.to_owned(),
                    _ => {
                        seen.lock().expect("lock poisoned").push(line);
                        "them".to_owned()
                    }
                };
                c.send(&format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ))
                .await;
            }
        }
    })
    .await;
    let audit = Arc::new(Mutex::new(Vec::new()));
    let records = Arc::clone(&audit);
    let home = side.folder.0.clone();
    let env: HashMap<String, String> = [
        ("PATH", std::env::var("PATH").expect("a PATH")),
        ("HOME", home.to_str().expect("text").to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let group = Arc::new(GitAi::new(
        &home,
        &home,
        home.join("lucid-gui.json"),
        env,
        PolicySources {
            machine: home.join("no-machine-policy.json"),
            variable: policy,
            registry: GroupPolicy::Absent,
        },
        Box::new(move |decision, reason| {
            let allowed = decision == CommitDecision::Allow;
            records
                .lock()
                .expect("lock poisoned")
                .push((allowed, reason.to_owned()));
        }),
    ));
    let owners = OwnerTable::embedded()
        .with_owners(r#"{"git-ai":"rust"}"#)
        .expect("a table");
    let door = door_with(up(engine.addr), owners, Limits::default(), |door| {
        door.with_locals(TOKEN.to_owned(), vec![group])
    })
    .await;
    Front {
        door,
        audit,
        passed,
        _engine: engine,
    }
}

async fn send(
    front: &Front,
    method: &str,
    path: &str,
    token: &str,
    body: &str,
) -> (u16, String, Vec<u8>) {
    let addr = front.door.addr;
    Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await
}

/// What is not the same on both sides: the folders, the ids of the commits and the time of a failure.
fn alike(mut value: Value, side: &Side) -> Value {
    fn walk(v: &mut Value, folder: &str) {
        match v {
            Value::String(s) => *s = s.replace(folder, "FOLDER"),
            Value::Array(items) => items.iter_mut().for_each(|v| walk(v, folder)),
            Value::Object(map) => {
                for (key, v) in map.iter_mut() {
                    match (key.as_str(), &v) {
                        ("head", Value::String(s)) if !s.is_empty() => *v = "SHA".into(),
                        ("at", Value::Number(_)) => *v = "AT".into(),
                        _ => walk(v, folder),
                    }
                }
            }
            _ => {}
        }
    }
    walk(&mut value, side.folder.0.to_str().expect("text"));
    value
}

/// Takes the steps on both sides and compares every answer and the audit. Gives the answers.
async fn compare(steps: &[Step], policy: Option<PathBuf>) -> Vec<Value> {
    let (rust, typescript) = (Side::new(), Side::new());
    let theirs_steps: Vec<Value> = steps.iter().map(|s| s.json(&typescript.repo())).collect();
    let theirs = bun(
        TYPESCRIPT,
        &json!({ "steps": theirs_steps, "lanes": typescript.lanes(), "home": typescript.folder.0,
            "policy": policy }),
    );
    let front = front(&rust, policy).await;
    let mut ours = Vec::new();
    for step in steps {
        match step {
            Step::Write(file, text) => {
                std::fs::write(rust.repo().join(file), text).expect("writes");
            }
            Step::Remove(file) => std::fs::remove_file(rust.repo().join(file)).expect("removes"),
            Step::Run(file) => {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(
                    rust.repo().join(file),
                    std::fs::Permissions::from_mode(0o755),
                )
                .expect("a mode");
            }
            Step::Git(args) => {
                let ran = Command::new("git")
                    .arg("-C")
                    .arg(rust.repo())
                    .args(*args)
                    .status()
                    .expect("git");
                assert!(ran.success(), "{args:?}");
            }
            Step::Ask(method, path, body) => {
                let (status, head, body) = send(&front, method, path, TOKEN, body).await;
                let body: Value = serde_json::from_slice(&body).expect("JSON");
                ours.push(json!([status, body, header(&head, "cache-control")]));
            }
        }
    }
    let ours: Vec<Value> = ours.into_iter().map(|v| alike(v, &rust)).collect();
    for (i, (ours, theirs)) in ours
        .iter()
        .zip(theirs["out"].as_array().expect("answers"))
        .enumerate()
    {
        assert_eq!(*ours, alike(theirs.clone(), &typescript), "answer {i}");
    }
    assert_eq!(
        ours.len(),
        theirs["out"].as_array().expect("answers").len(),
        "as many answers"
    );
    let audit = json!(*front.audit.lock().expect("lock poisoned"));
    assert_eq!(
        alike(audit, &rust),
        alike(theirs["audit"].clone(), &typescript),
        "the audit"
    );
    assert!(
        front.passed.lock().expect("lock poisoned").is_empty(),
        "nothing went on"
    );
    ours
}

fn status(lane: &str) -> Step {
    Step::Ask(
        "POST",
        "/api/git-ai/status",
        json!({ "laneId": lane }).to_string(),
    )
}

fn commit(message: &str) -> Step {
    let body = json!({ "laneId": "repo", "message": message });
    Step::Ask("POST", "/api/git-ai/commit", body.to_string())
}

fn ask(method: &'static str, path: &'static str, body: &str) -> Step {
    Step::Ask(method, path, body.to_owned())
}

#[tokio::test]
async fn status_and_commit_are_those_of_typescript() {
    let pre = ".git/hooks/pre-commit";
    let message = ".git/hooks/commit-msg";
    let loud = "#!/bin/sh\nprintf '\\033[31mred\\033[0m \\033]0;title\\007lint\\r\\n'\n\
        i=0; while [ $i -lt 250 ]; do echo \"line $i\"; i=$((i+1)); done\nexit 1\n";
    let long = "#!/bin/sh\nhead -c 13000 /dev/zero | tr '\\0' x\nexit 1\n";
    let status_path = "/api/git-ai/status";
    let answers = compare(
        &[
            status("repo"),
            status("plain"),
            status("gone"),
            commit("nothing yet"),
            Step::Write("a b.txt", "one\n".to_owned()),
            Step::Write("\u{e9}.txt", "two\n".to_owned()),
            Step::Git(&["add", "-A"]),
            status("repo"),
            commit("  \r\n "),
            commit(&"x".repeat(4001)),
            Step::Write(pre, loud.to_owned()),
            status("repo"),
            Step::Run(pre),
            commit("refused\r\nby a hook\u{7}"),
            status("repo"),
            Step::Write(pre, long.to_owned()),
            commit("one long line"),
            Step::Write(pre, "#!/bin/sh\nexit 1\n".to_owned()),
            commit("a silent hook"),
            Step::Remove(pre),
            Step::Write(
                message,
                "#!/bin/sh\necho 'commit-msg: bad subject' >&2\nexit 1\n".to_owned(),
            ),
            Step::Run(message),
            commit("a bad subject"),
            Step::Remove(message),
            commit("\u{feff} made \n"),
            status("repo"),
            ask("POST", status_path, "[]"),
            ask("POST", status_path, "{"),
            ask("POST", status_path, "{}"),
            ask("POST", status_path, r#"{"laneId":3}"#),
            ask("POST", "/api/git-ai/other", r#"{"laneId":"repo"}"#),
            ask("POST", "/api/git-ai/other", "{}"),
            ask("GET", status_path, ""),
            ask("PUT", "/api/git-ai/draft", "{}"),
            ask("POST", status_path, &" ".repeat(70_000)),
        ],
        None,
    )
    .await;
    // Not only alike: the steps did what they are there for.
    let hook = |i: usize| answers[i][1]["data"]["failure"]["hook"].clone();
    assert_eq!(hook(9), "pre-commit", "{}", answers[9]);
    assert_eq!(hook(12), "commit-msg", "{}", answers[12]);
    assert_eq!(answers[13][1]["data"]["head"], "SHA", "{}", answers[13]);
    assert_eq!(answers[14][1]["data"]["failure"], Value::Null);
}

#[tokio::test]
async fn the_organization_policy_turns_commits_off() {
    let folder = Folder::new();
    let isolation = folder.0.join("isolation.json");
    std::fs::write(
        &isolation,
        r#"{"security":{"exec":{"requireIsolation":true}}}"#,
    )
    .expect("writes");
    let damaged = folder.0.join("damaged.json");
    std::fs::write(&damaged, "{").expect("writes");
    for policy in [isolation, damaged] {
        let steps = [
            Step::Write("a.txt", "one\n".to_owned()),
            Step::Git(&["add", "-A"]),
            status("repo"),
            commit("refused by policy"),
        ];
        let answers = compare(&steps, Some(policy)).await;
        assert_eq!(answers[1][1]["ok"], false, "{}", answers[1]);
    }
}

#[tokio::test]
async fn the_draft_is_left_to_typescript_and_the_token_is_needed() {
    let side = Side::new();
    let front = front(&side, None).await;
    let body = r#"{"laneId":"repo"}"#;
    let (status, _, answer) = send(&front, "POST", "/api/git-ai/draft", TOKEN, body).await;
    assert_eq!((status, &answer[..]), (200, &b"them"[..]));
    for path in [
        "/api/git-ai/status",
        "/api/git-ai/commit",
        "/api/git-ai/draft",
    ] {
        let (status, _, _) = send(&front, "POST", path, "no", body).await;
        assert_eq!(status, 403, "{path}");
    }
    assert_eq!(
        *front.passed.lock().expect("lock poisoned"),
        ["POST /api/git-ai/draft"]
    );
    assert!(front.audit.lock().expect("lock poisoned").is_empty());
}
