// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `skills` answered by this program next to the REAL engine (`desktop/dev.ts`), started and watched as the
//! program starts it. Each request goes once to a front door that passes it on and once to one that answers the group
//! itself, on the same files laid out anew each time, and status, headers, body and the files afterwards have to be
//! the same, but for times, ids and the fields that only the Rust writes (PORTING.md of `lucid-skills`).
//!
//! It needs bun, python3 and `bun install` in the root and in `desktop/`, and opens ports, so it runs by hand in a
//! network of its own:
//!
//! ```text
//! unshare -rn sh -c 'ip link set lo up && cargo test -p lucid-engine --test skills_live -- --ignored'
//! ```
#![cfg(unix)]

mod common;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::{AGAIN, Conn, Folder, header, repo, soon, status};
use lucid_engine::engine::{EngineCommand, EngineState, FirstStart, HandOver, supervise};
use lucid_engine::internal::InternalCalls;
use lucid_engine::link::SocketFolder;
use lucid_engine::old_engine::DataFolder;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::skills::{Config, Skills};
use lucid_engine::start_line::Told;
use lucid_policy::managed_config::{GroupPolicy, PolicySources};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const INTERNAL: &str = "internal-token-of-this-start-0123";
const HIDDEN: &str = "\u{200b}";

/// The content of the signed artifact.
const SIGNED: &str = "---\nname: signed\ndescription: From a registry\n---\nFollow it.\n";

/// Signs `input.text` with the Ed25519 test key of `desktop/fixtures/skill_manifest_v1.json`.
const SIGN: &str = r#"
const { createPrivateKey, sign } = require("node:crypto");
const { text } = await Bun.stdin.json();
const [key] = (await Bun.file("desktop/fixtures/skill_manifest_v1.json").json()).examples;
const secret = createPrivateKey({ key: Buffer.from(key.privateKeyPkcs8, "base64"), type: "pkcs8", format: "der" });
console.log(JSON.stringify({ signature: sign(null, Buffer.from(text), secret).toString("base64"),
  keys: JSON.stringify([{ id: key.keyId, spki: key.publicKeySpki }]) }));
"#;

/// The folders both sides work on.
struct Root {
    _folder: Folder,
    at: PathBuf,
}

impl Root {
    fn new() -> Self {
        let folder = Folder::new();
        let at = std::fs::canonicalize(&folder.0).expect("real");
        for dir in ["home", "data", "ws", "engine"] {
            std::fs::create_dir_all(at.join(dir)).expect("folders");
        }
        let settings = json!({ "workspace": at.join("ws") });
        std::fs::write(at.join("data/gui.json"), settings.to_string()).expect("settings");
        Self {
            _folder: folder,
            at,
        }
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.at.join(path);
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("folders");
        std::fs::write(file, text).expect("written");
    }

    /// The files each request starts from, and none of what an earlier one left.
    fn seed(&self) {
        for folder in [
            "ws/.omp",
            "home/.omp/skill-registry",
            "home/.omp/agent/skills",
        ] {
            let _ = std::fs::remove_dir_all(self.at.join(folder));
        }
        for file in [
            "home/.omp/lucid-skill-scans.jsonl",
            "home/.omp/lucid-blocks.jsonl",
            "home/.omp/lucid-events.ndjson",
            "data/lucid-skill-enabled.json",
        ] {
            let _ = std::fs::remove_file(self.at.join(file));
        }
        self.write(
            "ws/.omp/skills/alpha/SKILL.md",
            "---\nname: alpha\ndescription: The first one\n---\nDo the thing.\n",
        );
        self.write("ws/.omp/skills/alpha/scripts/run.sh", "echo run\n");
        self.write(
            "ws/.omp/skills/flagged/SKILL.md",
            &format!("---\nname: flagged\ndescription: d\n---\nhid{HIDDEN}den\n"),
        );
        self.write(
            "home/.omp/agent/skills/mine/SKILL.md",
            "---\nname: mine\ndescription: The user's\n---\nMine.\n",
        );
        self.write(
            "ws/.omp/commands/standup.json",
            r#"{"name":"standup","description":"d","body":"Summarize.","mode":"send","spec_version":1,"created_at":1700000000000,"updated_at":1700000000000}"#,
        );
    }

    /// Every file of the group, and the blocks and events the engine wrote, without times and ids.
    fn snapshot(&self) -> Vec<String> {
        fn walk(path: &Path, out: &mut Vec<String>) {
            if path.is_dir() {
                if path.ends_with("locks") {
                    return;
                }
                let entries = std::fs::read_dir(path).expect("a folder").flatten();
                let mut entries: Vec<_> = entries.map(|e| e.path()).collect();
                entries.sort();
                out.push(format!("{}/", path.display()));
                for entry in entries {
                    walk(&entry, out);
                }
            } else if let Ok(text) = std::fs::read_to_string(path) {
                let text =
                    if path.ends_with("artifact.json") || path.ends_with(".lucid-registry.json") {
                        without_added_fields(&text)
                    } else if path.ends_with("lucid-skill-scans.jsonl") {
                        text.lines().map(without_added_fields).collect()
                    } else {
                        text
                    };
                out.push(format!("{} = {}", path.display(), timeless(&text)));
            }
        }
        let mut out = Vec::new();
        for path in [
            "ws/.omp/skills",
            "ws/.omp/commands",
            "ws/.omp/skills-replaced",
            "home/.omp/agent/skills",
            "home/.omp/skill-registry",
            "home/.omp/lucid-skill-scans.jsonl",
            "home/.omp/lucid-blocks.jsonl",
            "home/.omp/lucid-events.ndjson",
            "data/lucid-skill-enabled.json",
        ] {
            walk(&self.at.join(path), &mut out);
        }
        out
    }
}

/// A record without what only the Rust writes into it: a signature and a file list in the registry files, the
/// content's hash in the scan ledger.
fn without_added_fields(text: &str) -> String {
    let mut file: Value = serde_json::from_str(text).expect("JSON");
    let fields = file.as_object_mut().expect("an object");
    fields.retain(|key, _| !matches!(key.as_str(), "manifestSignature" | "files" | "sha256"));
    file.to_string()
}

/// `text` with every time of day, epoch time and made-up id replaced.
fn timeless(text: &str) -> String {
    /// `2026-01-02T03:04:05.678Z`, as `0` for a digit.
    const TIME: &[u8] = b"0000-00-00T00:00:00.000Z";
    let is_time = |at: &[u8]| {
        at.len() >= TIME.len()
            && at.iter().zip(TIME).all(|(c, shape)| match shape {
                b'0' => c.is_ascii_digit(),
                _ => c == shape,
            })
    };
    let mut out = String::new();
    let mut rest = text;
    'text: while let Some(c) = rest.chars().next() {
        if is_time(rest.as_bytes()) {
            out.push_str("<time>");
            rest = &rest[TIME.len()..];
            continue;
        }
        for id in [r#""id":""#, r#""event_id":""#, r#""run_id":""#] {
            if let Some(after) = rest.strip_prefix(id) {
                out.push_str(id);
                out.push('*');
                rest = &after[after.find('"').unwrap_or(0)..];
                continue 'text;
            }
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits >= 13 {
            out.push_str("<ms>");
            rest = &rest[digits..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

fn free() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .expect("a port")
        .port()
}

struct Case {
    method: &'static str,
    target: &'static str,
    token: Option<&'static str>,
    body: String,
    /// Whether this program answers it itself.
    here: bool,
    /// The files afterwards differ by design.
    files_differ: bool,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "each call hands over a fresh value"
)]
fn case(method: &'static str, target: &'static str, body: impl ToString) -> Case {
    Case {
        method,
        target,
        token: Some(UI),
        body: body.to_string(),
        here: true,
        files_differ: false,
    }
}

fn passed(method: &'static str, target: &'static str, body: &str) -> Case {
    Case {
        here: false,
        ..case(method, target, body)
    }
}

#[expect(clippy::too_many_lines, reason = "one table of requests")]
fn cases(signature: &str) -> Vec<Case> {
    let name = |n: &str| json!({ "name": n });
    let command = |name: &str, body: &str| json!({ "command": { "name": name, "description": "d", "body": body } });
    let many: Vec<Value> = (0..21)
        .map(|n| json!({ "name": format!("f{n}.md"), "content": "" }))
        .collect();
    let artifact = |signature: &str| json!({ "artifact": { "name": "signed", "version": "1.0.0", "content": SIGNED, "signature": signature } });
    let mut cases = vec![
        Case {
            token: None,
            ..case("GET", "/api/skills", "")
        },
        Case {
            token: Some("wrong"),
            ..case("GET", "/api/skills", "")
        },
        case("GET", "/api/skills", ""),
        case("HEAD", "/api/skills", ""),
        case("PUT", "/api/skills", "{}"),
        case("GET", "/api/skills?x=1", ""),
        case("GET", "/api/skills/overrides", ""),
        case("POST", "/api/skills/overrides", "{}"),
        case(
            "POST",
            "/api/skills",
            json!({ "overrides": { "builtin:lucid-sketch": false, "other": 1 } }),
        ),
        case("POST", "/api/skills", json!({ "overrides": {} })),
        case(
            "POST",
            "/api/skills",
            json!({ "overrides": { "builtin:lucid-sketch": "no" } }),
        ),
        case("POST", "/api/skills", json!({})),
        case("POST", "/api/skills", "{"),
        case(
            "POST",
            "/api/skills/import",
            json!({ "files": [
                { "name": "Clean File.md", "content": "# Clean\n" },
                { "name": "bad.md", "content": format!("x{HIDDEN}y") },
                { "name": "empty.md", "content": " \n" },
                { "content": "---\nname: named\n---\nBody\n" },
                { "name": 5, "content": 7 },
            ] }),
        ),
        case("POST", "/api/skills/import", json!({})),
        case("POST", "/api/skills/import", json!({ "files": many })),
        case("POST", "/api/skills/import", "null"),
        passed("GET", "/api/skills/import", ""),
        case("POST", "/api/skills/inspect", name("alpha")),
        case("POST", "/api/skills/inspect", name("mine")),
        case("POST", "/api/skills/inspect", name("gone")),
        case("POST", "/api/skills/inspect", "{"),
        case(
            "POST",
            "/api/skills/inspect",
            "\u{feff}{\"name\":\"alpha\"}",
        ),
        case("POST", "/api/skills/rescan", name("alpha")),
        case("POST", "/api/skills/rescan", name("flagged")),
        case("POST", "/api/skills/rescan", name("mine")),
        case("POST", "/api/skills/rescan", name("gone")),
        case("GET", "/api/skills", ""),
        case("POST", "/api/skills/remove", name("alpha")),
        case("POST", "/api/skills/remove", name("mine")),
        case("POST", "/api/skills/remove", name("lucid-sketch")),
        case("POST", "/api/skills/remove", name("gone")),
        case("POST", "/api/skills/registry/install", json!({})),
        case("POST", "/api/skills/registry/install", artifact("")),
        case("POST", "/api/skills/registry/install", artifact("bm8=")),
        case("POST", "/api/skills/registry/install", artifact(signature)),
        case("POST", "/api/skills/publish", name("alpha")),
        case(
            "POST",
            "/api/skills/publish",
            json!({ "name": "alpha", "version": "2.0.0", "targets": ["local", "cloud", 1] }),
        ),
        case("POST", "/api/skills/publish", name("gone")),
        case("POST", "/api/skill-studio/draft", json!({})),
        case(
            "POST",
            "/api/skill-studio/draft",
            json!({ "candidate": { "name": "hidden", "description": "d", "body": format!("x{HIDDEN}y") } }),
        ),
        // The TypeScript writes its file below its own folder (PORTING.md, "Differences").
        Case {
            files_differ: true,
            ..case(
                "POST",
                "/api/skill-studio/draft",
                json!({ "candidate": { "name": "Daily Standup", "description": "d", "body": "Summarize." } }),
            )
        },
        case("GET", "/api/usercommand", ""),
        passed("HEAD", "/api/usercommand", ""),
        passed("DELETE", "/api/usercommand", "{}"),
        case("POST", "/api/usercommand", command("retro", "Look back.")),
        case("POST", "/api/usercommand", command("standup", "Again.")),
        case("POST", "/api/usercommand", command("Bad Name", "b")),
        case(
            "POST",
            "/api/usercommand",
            command("hidden", &format!("x{HIDDEN}y")),
        ),
        case(
            "POST",
            "/api/usercommand",
            command("leak", "password = hunter2hunter2hunter2"),
        ),
        case("POST", "/api/usercommand", json!({})),
        case("POST", "/api/usercommand/delete", name("standup")),
        case("POST", "/api/usercommand/delete", name("gone")),
    ];
    cases.push(case(
        "POST",
        "/api/skills/rescan",
        json!({ "name": "x".repeat(400) }),
    ));
    cases
}

/// The answer as compared (status, the headers of `json()` and the body), and whether the engine made it: the engine
/// dates its answers (but not those to `HEAD`), this program's have no date.
async fn ask(to: SocketAddr, public: u16, case: &Case) -> (String, bool) {
    let Case {
        method,
        target,
        token,
        body,
        ..
    } = case;
    let mut request =
        format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{public}\r\nConnection: close\r\n");
    if let Some(token) = token {
        write!(request, "x-lucid-token: {token}\r\n").expect("written");
    }
    if matches!(*method, "GET" | "HEAD") {
        request.push_str("\r\n");
    } else {
        let length = body.len();
        write!(
            request,
            "Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}"
        )
        .expect("written");
    }
    let mut c = Conn::open(to).await;
    c.send(request).await;
    let head = soon("a reply", c.head()).await.expect("a head");
    let mut rest = soon("the end", c.rest_of_it()).await;
    let h = |name| header(&head, name).unwrap_or("-").to_owned();
    if h("transfer-encoding").contains("chunked") {
        rest = unchunked(&rest);
    }
    let answer = format!(
        "{} {} {}\n{}",
        status(&head),
        h("content-type"),
        h("cache-control"),
        timeless(&String::from_utf8_lossy(&rest))
    );
    (answer, header(&head, "date").is_some())
}

fn unchunked(mut bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(line) = bytes.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&bytes[..line]).expect("ASCII").trim();
        let size = usize::from_str_radix(size, 16).expect("hex");
        if size == 0 {
            break;
        }
        out.extend_from_slice(&bytes[line + 2..line + 2 + size]);
        bytes = &bytes[line + 4 + size..];
    }
    out
}

/// The real engine behind a front door that passes everything on, watched by the supervisor.
struct Real {
    /// The port of that front door, which the engine takes for its own.
    public: u16,
    engine: watch::Receiver<EngineState>,
    stop: oneshot::Sender<()>,
    supervisor: JoinHandle<Result<(), String>>,
    /// The switch of owners waits on it.
    _want: watch::Sender<OwnerTable>,
}

impl Real {
    async fn start(root: &Root, env: &HashMap<String, String>) -> Self {
        let data = root.at.join("data");
        // The engine gets these variables and what the supervisor sets, and nothing of this process.
        let script = r#"exec env -i "LUCID_ENGINE_NONCE=$LUCID_ENGINE_NONCE" \
            "LUCID_ENGINE_HANDOFF=$LUCID_ENGINE_HANDOFF" "LUCID_MAIN_PID=$LUCID_MAIN_PID" \
            "LUCID_PARENT_WATCH_MS=$LUCID_PARENT_WATCH_MS" "$@""#;
        let mut args = vec!["-c".to_owned(), script.to_owned(), "engine".to_owned()];
        args.extend(env.iter().map(|(name, value)| format!("{name}={value}")));
        let dev = repo().join("desktop/dev.ts");
        args.extend([
            "LUCID_OMP_BIN=/bin/false".to_owned(),
            "LUCID_JOB_OS_TASKS=0".to_owned(),
            "bun".to_owned(),
            dev.to_str().expect("UTF-8").to_owned(),
        ]);
        let command = EngineCommand {
            program: "sh".into(),
            args: args.into_iter().map(Into::into).collect(),
            folder: root.at.join("engine"),
        };

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a port");
        let public = listener.local_addr().expect("bound").port();
        // The engine compared with owns the group, so it answers it.
        let theirs = OwnerTable::embedded()
            .with_owners(r#"{ "skills": "typescript", "settings": "typescript" }"#)
            .expect("a group");
        let (want, wanted) = watch::channel(theirs);
        let (mut switch, served) = OwnerSwitch::new(&data, wanted);
        let (state, mut engine) = watch::channel(EngineState::Down("not yet".to_owned()));
        let passing = FrontDoor::new(public, engine.clone(), served, Limits::default());
        tokio::spawn(passing.serve(listener));
        let what = HandOver {
            public_port: public,
            nonce: "nonce".to_owned(),
            told: Told {
                main_token: UI.to_owned(),
                ..Told::default()
            },
            internal_token: Some(INTERNAL.to_owned()),
            chat: Arc::default(),
            personal_key: None,
        };
        let sockets = SocketFolder::new(&data, public).expect("a socket folder");
        let mut old = DataFolder::new(&data, public, "nonce");
        let (stop, stopped) = oneshot::channel::<()>();
        let supervisor = tokio::spawn(async move {
            let stop = async {
                let _ = stopped.await;
            };
            supervise(
                command,
                FirstStart::GiveUp,
                what,
                sockets,
                &mut old,
                &mut switch,
                state,
                stop,
            )
            .await
        });
        let up = engine.wait_for(|s| matches!(s, EngineState::Up(_)));
        drop(soon("the engine", up).await.expect("supervised"));
        Self {
            public,
            engine,
            stop,
            supervisor,
            _want: want,
        }
    }
}

/// What the real engine and the scanner of this program are given.
fn environment(root: &Root) -> HashMap<String, String> {
    let data = root.at.join("data");
    let text = |p: &Path| p.to_str().expect("UTF-8").to_owned();
    [
        ("HOME", text(&root.at.join("home"))),
        ("LUCID_DATA_ROOT", text(&data)),
        ("LUCID_GUI_SETTINGS_FILE", text(&data.join("gui.json"))),
        ("LUCID_COMPANION", "1".to_owned()),
        ("PATH", std::env::var("PATH").expect("a search path")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

/// A front door that answers the group itself, next to the real engine, and its address.
async fn answering(
    root: &Root,
    env: HashMap<String, String>,
    engine: watch::Receiver<EngineState>,
    public: u16,
) -> SocketAddr {
    let owners = OwnerTable::embedded()
        .with_owners(r#"{ "skills": "rust", "settings": "typescript" }"#)
        .expect("a group");
    let (_, owners) = watch::channel(owners);
    let calls = InternalCalls::new(engine.clone(), public, INTERNAL);
    let skills = Skills::new(
        Config {
            home: root.at.join("home"),
            folder: repo(),
            settings: root.at.join("data/gui.json"),
            env,
            policy: PolicySources {
                machine: root.at.join("no-policy.json"),
                variable: None,
                registry: GroupPolicy::Absent,
            },
            ui_token: UI.to_owned(),
        },
        calls.clone(),
    );
    let answering = FrontDoor::new(public, engine, owners, Limits::default())
        .with_internal(calls)
        .with_skills(Arc::new(skills));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, free()))
        .await
        .expect("a port");
    let to_door = listener.local_addr().expect("bound");
    tokio::spawn(answering.serve(listener));
    to_door
}

/// The real scanner of this checkout, which holds each answer until the file `go` is there, and says with `scanning`
/// that it was asked.
const HELD_SCANNER: &str = r"
import pathlib, sys, time

here = pathlib.Path(__file__).parent
sys.path.insert(0, (here / 'real').read_text())
import server

scan = server.inspect_text

def held(text):
    (here / 'scanning').touch()
    while not (here / 'go').exists():
        time.sleep(0.02)
    return scan(text)

server.inspect_text = held
raise SystemExit(server.main())
";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, python3, `bun install` and a network of its own; see the file's head"]
async fn a_block_of_a_scan_during_which_the_engine_was_killed_is_recorded_after_its_restart() {
    let root = Root::new();
    root.seed();
    root.write("scanner/server.py", HELD_SCANNER);
    let real = repo().join("scanner-sidecar");
    root.write("scanner/real", real.to_str().expect("UTF-8"));
    let env = environment(&root);
    let Real {
        public,
        mut engine,
        stop,
        supervisor,
        _want,
    } = Real::start(&root, &env).await;
    let mut held = env;
    let scanner = root.at.join("scanner");
    held.insert(
        "LUCID_SCANNER_DIR".to_owned(),
        scanner.to_str().expect("UTF-8").to_owned(),
    );
    let to_door = answering(&root, held, engine.clone(), public).await;

    let files = json!({ "files": [{ "name": "bad.md", "content": format!("x{HIDDEN}") }] });
    let import = case("POST", "/api/skills/import", files);
    let request = tokio::spawn(async move { ask(to_door, public, &import).await });
    soon("the scan", async {
        while !scanner.join("scanning").exists() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    // Who it is stands in a folder of its data folder's own (`discoveryDir`, `desktop/engine_discovery.ts`).
    let folders = std::fs::read_dir(root.at.join("home/.lucid-engine")).expect("made");
    let name = format!("engine-discovery-{public}.json");
    let discovery = folders
        .flatten()
        .find_map(|folder| std::fs::read(folder.path().join(&name)).ok())
        .expect("the engine says who it is");
    let discovery: Value = serde_json::from_slice(&discovery).expect("JSON");
    let pid = discovery["pid"]
        .as_i64()
        .and_then(|p| i32::try_from(p).ok());
    let pid = pid.and_then(Pid::from_raw).expect("its process");
    kill_process(pid, Signal::KILL).expect("killed");
    let down = engine.wait_for(|s| matches!(s, EngineState::Down(_)));
    drop(soon("its end", down).await.expect("supervised"));
    root.write("scanner/go", "");
    let (answer, _) = request.await.expect("answered");
    assert!(answer.contains(r#""blocked":true"#), "{answer}");
    assert!(
        matches!(*engine.borrow(), EngineState::Down(_)),
        "the refusal came while no engine ran"
    );

    let up = engine.wait_for(|s| matches!(s, EngineState::Up(_)));
    drop(soon("the next engine", up).await.expect("supervised"));
    let blocks = root.at.join("home/.omp/lucid-blocks.jsonl");
    let recorded = || {
        let text = std::fs::read_to_string(&blocks).unwrap_or_default();
        text.lines().filter(|l| l.contains("skill_import")).count()
    };
    soon("the block", async {
        while recorded() == 0 {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(recorded(), 1, "once");
    let _ = stop.send(());
    soon("the end", supervisor)
        .await
        .expect("it ends")
        .expect("as it was told");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, python3, `bun install` and a network of its own; see the file's head"]
async fn the_group_answers_as_the_real_engine_does() {
    let root = Root::new();
    let made = common::bun(SIGN, &json!({ "text": SIGNED }));
    let signature = made["signature"].as_str().expect("a signature");
    let keys = made["keys"].as_str().expect("keys");
    root.seed();

    let mut env = environment(&root);
    env.insert("LUCID_SKILL_REGISTRY_KEYS".to_owned(), keys.to_owned());
    let Real {
        public,
        engine,
        stop,
        supervisor,
        _want,
    } = Real::start(&root, &env).await;

    let to_door = answering(&root, env, engine.clone(), public).await;
    let to_engine = SocketAddr::from((Ipv4Addr::LOCALHOST, public));

    let cases = cases(signature);
    let mut fails = Vec::new();
    let mut here = 0;
    for case in &cases {
        root.seed();
        let (ts, dated) = ask(to_engine, public, case).await;
        assert!(
            dated || case.method == "HEAD",
            "the engine dates its answers: {ts}"
        );
        let ts_files = root.snapshot();
        root.seed();
        let (rs, from_engine) = ask(to_door, public, case).await;
        let rs_files = root.snapshot();
        let what = format!("{} {} {:.200}", case.method, case.target, case.body);
        here += usize::from(!from_engine);
        if from_engine == case.here && case.method != "HEAD" {
            fails.push(format!("{what}: the engine made the answer: {from_engine}"));
        }
        if ts != rs {
            fails.push(format!("{what}\n  ts:   {ts}\n  rust: {rs}"));
        }
        if ts_files != rs_files && !case.files_differ {
            fails.push(format!(
                "{what}: the files differ\n  ts:   {ts_files:#?}\n  rust: {rs_files:#?}"
            ));
        }
    }
    let _ = stop.send(());
    soon("the end", supervisor)
        .await
        .expect("it ends")
        .expect("as it was told");
    eprintln!(
        "{here} of {} requests answered by this program, the rest by the engine",
        cases.len()
    );
    assert!(
        fails.is_empty(),
        "{} of {} differ:\n{}",
        fails.len(),
        cases.len(),
        fails.join("\n")
    );
}
