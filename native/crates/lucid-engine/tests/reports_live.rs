// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` answered by this program next to the REAL engine (`desktop/dev.ts`), started and watched as the
//! program starts it: each of the 14 routes goes once to the engine and once to a front door that answers the group
//! itself, on the same files laid out anew each time, and status, the headers of `json()`, the body and the files
//! afterwards have to be the same, but for times and ids.
//!
//! Git is real, `gh` and the speech server are stand-ins. It needs bun, git and `bun install` in the root and in
//! `desktop/`, and opens ports, so it runs by hand in a network of its own, which also keeps every fetch from leaving
//! the machine:
//!
//! ```text
//! unshare -rn sh -c 'ip link set lo up && cargo test -p lucid-engine --test reports_live -- --ignored'
//! ```
#![cfg(unix)]

mod common;
#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use common::{Conn, Folder, header, repo, soon, status};
use lucid_engine::engine::{EngineCommand, EngineState, FirstStart, HandOver, supervise};
use lucid_engine::internal::InternalCalls;
use lucid_engine::link::SocketFolder;
use lucid_engine::old_engine::DataFolder;
use lucid_engine::owner_switch::OwnerSwitch;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::reports::{Config, Reports};
use lucid_engine::settings_link::SettingsLink;
use lucid_engine::start_line::Told;
use lucid_media::tts_backend::{WavFormat, build_wav};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const INTERNAL: &str = "internal-token-of-this-start-0123";
const SETTINGS_TOKEN: &str = "settings-token-of-this-start-0123";
const B: &str = "home/.omp/lucid-briefs";
const L: &str = "ws/.omp/loops";

/// The briefs and loop reports every request starts from: (path under the root, text, seconds, nanoseconds).
fn files() -> Vec<(String, String, u64, u32)> {
    let long = "t".repeat(118);
    [
        (
            format!("{B}/lx1a-executive.md"),
            "# Engineering Update\n\nThe week.".to_owned(),
            1_700_000_100,
            123_456_789,
        ),
        (
            format!("{B}/lx1b-security.md"),
            format!("#  {long}\u{1F600} cut\n"),
            1_700_000_300,
            0,
        ),
        (
            format!("{B}/lx1c-developer.md"),
            "no heading\n\"quotes\" and \\ and \u{1}".to_owned(),
            1_700_000_200,
            500_000,
        ),
        (
            format!("{B}/plain.md"),
            "# Plain name".to_owned(),
            1_700_000_050,
            1,
        ),
        (
            format!("{B}/archived/lx0a-evals.md"),
            "# Model Evaluation".to_owned(),
            1_700_000_010,
            0,
        ),
        (
            format!("{L}/aaa-first.report.md"),
            "# After-Action Report: First goal\n\n**\u{2705} Goal met** - done\n".to_owned(),
            1_700_000_150,
            999_999_999,
        ),
        (
            format!("{L}/bbb-second.report.md"),
            format!("# After-Action Report: {long}\u{1F680}x\n**\u{1F6D1} Cancelled**"),
            1_700_000_250,
            42,
        ),
        (
            format!("{L}/aaa-first.md"),
            "# Goal loop: First goal".to_owned(),
            1_700_000_160,
            0,
        ),
        (
            format!("{L}/archived/ccc-old.report.md"),
            "# After-Action Report: Old\n**\u{23F9}\u{FE0F} Stopped**".to_owned(),
            1_700_000_020,
            0,
        ),
    ]
    .into()
}

/// The folders both sides work on.
struct Root {
    _folder: Folder,
    at: PathBuf,
}

impl Root {
    fn new() -> Self {
        let folder = Folder::new();
        let at = std::fs::canonicalize(&folder.0).expect("real");
        for dir in ["home", "data", "ws", "bin"] {
            std::fs::create_dir_all(at.join(dir)).expect("folders");
        }
        let root = Self {
            _folder: folder,
            at,
        };
        root.repositories();
        root.gh();
        root
    }

    fn path(&self, rel: &str) -> String {
        self.at.join(rel).to_str().expect("UTF-8").to_owned()
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.at.join(path);
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("folders");
        std::fs::write(file, text).expect("written");
    }

    fn git(&self, dir: &str, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.at.join(dir))
            .env("HOME", self.at.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "t@t.test")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "t@t.test")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A repository in `dir` with logs and a commit.
    fn repository(&self, dir: &str, origin: Option<&str>) {
        std::fs::create_dir_all(self.at.join(dir)).expect("folders");
        self.git(dir, &["init", "-q", "-b", "main"]);
        self.write(
            &format!("{dir}/PROGRESS.md"),
            "## P-LIVE.1 Live\n**Shipped:** the token gate answers.\n- **Stubbed:** the rest.\n- **Next:** harden it.\n",
        );
        self.write(
            &format!("{dir}/DECISIONS.md"),
            "## ADR-0001 - A choice\n\n**Status:** Proposed\n\nWe choose the egress allowlist.\n",
        );
        self.git(dir, &["add", "PROGRESS.md", "DECISIONS.md"]);
        self.git(
            dir,
            &["commit", "-q", "-m", "feat: P-LIVE.2 the audit (#4)"],
        );
        if let Some(origin) = origin {
            self.git(dir, &["remote", "add", "origin", origin]);
        }
    }

    /// The workspace and the picked repositories, made once: their commit ids are the same for both sides.
    fn repositories(&self) {
        self.repository("ws", None);
        self.repository("picked", Some("https://127.0.0.1:1/nobody/there.git"));
        self.repository("hub", Some("https://github.com/acme/widgets.git"));
        self.repository("source", None);
        // What `git clone` of a `clone.test` address gets.
        let source = format!(
            "[url \"file://{}\"]\n\tinsteadOf = https://clone.test/source.git\n",
            self.path("source")
        );
        self.write("home/.gitconfig", &source);
    }

    /// A `gh` that is signed in and has one merged pull request.
    fn gh(&self) {
        exec_file::executable(
            self.at.join("bin/gh"),
            r#"#!/bin/sh
case "$*" in
  "auth status") exit 0 ;;
  *"--state merged"*) printf '[{"number":7,"title":"P-LIVE.9 merged","author":{"login":"a"},"state":"MERGED","url":"https://github.com/acme/widgets/pull/7","updatedAt":"%s","mergedAt":"%s"}]\n' "$(date -u +%Y-%m-%dT00:00:00Z)" "$(date -u +%Y-%m-%dT00:00:00Z)" ;;
  "pr list"*) echo '[]' ;;
  *) exit 1 ;;
esac
"#,
        );
    }

    /// The files each request starts from, with `settings` on top of the usual ones, and none of what an earlier one
    /// left. The report copies stay, as they stay between two reports.
    fn seed(&self, settings: &Value) {
        for dir in [B, L, "home/.omp/lucid-workspaces"] {
            let _ = std::fs::remove_dir_all(self.at.join(dir));
        }
        for file in [
            "home/.omp/lucid-eval-metrics.jsonl",
            "home/.omp/lucid-latency.jsonl",
            "home/.omp/lucid-audit.jsonl",
        ] {
            let _ = std::fs::remove_file(self.at.join(file));
        }
        for dir in [B, L] {
            std::fs::create_dir_all(self.at.join(dir).join("archived")).expect("folders");
        }
        for (path, text, s, n) in files() {
            self.write(&path, &text);
            let at = UNIX_EPOCH + Duration::new(s, n);
            std::fs::File::open(self.at.join(path))
                .and_then(|f| f.set_modified(at))
                .expect("time");
        }
        self.write(
            "home/.omp/lucid-eval-metrics.jsonl",
            "{\"runId\":\"a\",\"model\":\"seeded\",\"ts\":1700000000000,\"grossAdd\":4,\"grossDel\":1,\"netLoc\":3,\"churnPct\":25,\"tokensPerNetLoc\":null,\"tokensPerCleanLoc\":null,\"contextEfficiency\":null,\"toolFailRate\":0,\"wastedTokensEst\":null,\"testPassRate\":null,\"specConformance\":null,\"predictedAcceptance\":null,\"tokensPerQualityFeat\":null,\"tiers\":{\"churnPct\":\"measured\"}}\nnot a line\n",
        );
        self.write(
            "home/.omp/lucid-latency.jsonl",
            "{\"id\":\"1\",\"model\":\"seeded\",\"ts\":1767020400000,\"ttftMs\":500,\"totalMs\":900,\"ok\":true}\n",
        );
        let mut all = json!({ "workspace": self.at.join("ws"), "recentWorkspaces": [self.at.join("picked")] });
        for (key, value) in settings.as_object().expect("an object") {
            all[key] = value.clone();
        }
        self.write("data/gui.json", &all.to_string());
        let _ = std::fs::remove_file(self.at.join("data/gui.json.bak"));
    }

    /// Every file of the group and what the engine wrote for it, without times and ids.
    fn snapshot(&self) -> Vec<String> {
        fn walk(path: &Path, out: &mut Vec<String>) {
            if path.is_dir() {
                if path.ends_with("locks") || path.ends_with("objects") {
                    return;
                }
                let entries = std::fs::read_dir(path).expect("a folder").flatten();
                out.push(format!("{}/", path.display()));
                for entry in entries {
                    walk(&entry.path(), out);
                }
            } else if let Ok(text) = std::fs::read_to_string(path) {
                out.push(timeless(&format!("{} = {text}", path.display())));
            }
        }
        let mut out = Vec::new();
        for path in [
            B,
            L,
            "home/.omp/lucid-eval-metrics.jsonl",
            "home/.omp/lucid-audit.jsonl",
            "data/report-copies",
        ] {
            walk(&self.at.join(path), &mut out);
        }
        let settings = std::fs::read_to_string(self.at.join("data/gui.json")).expect("settings");
        let settings: Value = serde_json::from_str(&settings).expect("JSON");
        out.push(format!("settings = {settings}"));
        let clones = std::fs::read_dir(self.at.join("home/.omp/lucid-workspaces"));
        for clone in clones.into_iter().flatten().flatten() {
            out.push(format!("cloned {}", clone.file_name().to_string_lossy()));
        }
        out.sort();
        out
    }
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
        for id in [r#""uid":""#] {
            if let Some(after) = rest.strip_prefix(id) {
                out.push_str(id);
                out.push('*');
                rest = &after[after.find('"').unwrap_or(0)..];
                continue 'text;
            }
        }
        // The base 36 time that names a generated brief.
        for role in [
            "-developer.md",
            "-security.md",
            "-manager.md",
            "-executive.md",
        ] {
            if rest.starts_with(role) {
                let id = out
                    .bytes()
                    .rev()
                    .take_while(u8::is_ascii_alphanumeric)
                    .count();
                if id == 8 {
                    out.truncate(out.len() - id);
                    out.push_str("<id>");
                }
            }
        }
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits >= 13 {
            out.push_str("<ms>");
            rest = &rest[digits..];
        } else if digits > 0 {
            out.push_str(&rest[..digits]);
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

/// A speech server that answers every request with the same short WAV.
async fn speech() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a port");
    let addr = listener.local_addr().expect("bound");
    tokio::spawn(async move {
        let audio = build_wav(
            WavFormat {
                channels: 1,
                sample_rate: 8000,
                bits_per_sample: 16,
            },
            &[1, 0, 2, 0],
        );
        while let Ok((stream, _)) = listener.accept().await {
            let audio = audio.clone();
            tokio::spawn(async move {
                let mut c = Conn::new(stream);
                while let Some(head) = c.head().await {
                    c.body(&head).await;
                    let mut reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\n\r\n",
                        audio.len()
                    )
                    .into_bytes();
                    reply.extend_from_slice(&audio);
                    c.send(reply).await;
                }
            });
        }
    });
    addr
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
            "LUCID_PARENT_WATCH_MS=$LUCID_PARENT_WATCH_MS" "LUCID_SETTINGS_ROLE=$LUCID_SETTINGS_ROLE" "$@""#;
        let mut args = vec!["-c".to_owned(), script.to_owned(), "engine".to_owned()];
        args.extend(env.iter().map(|(name, value)| format!("{name}={value}")));
        let bun = std::env::var("BUN").unwrap_or_else(|_| "bun".to_owned());
        args.extend([
            "LUCID_OMP_BIN=/bin/false".to_owned(),
            "LUCID_JOB_OS_TASKS=0".to_owned(),
            bun,
            // The engine asks no key store of this machine.
            "--preload".to_owned(),
            path(&repo().join("desktop/scripts/settings_no_key_store.ts")),
            path(&repo().join("desktop/dev.ts")),
        ]);
        let command = EngineCommand {
            program: "sh".into(),
            args: args.into_iter().map(Into::into).collect(),
            folder: repo(),
        };

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("a port");
        let public = listener.local_addr().expect("bound").port();
        // The engine answers for the group itself: it is what the front door's answers are compared with.
        let owners = OwnerTable::embedded()
            .with_owners(r#"{ "reports": "typescript", "settings": "typescript" }"#)
            .expect("an owners file");
        let (want, wanted) = watch::channel(owners);
        let (mut switch, served) = OwnerSwitch::new(&data, wanted);
        let (state, mut engine) = watch::channel(EngineState::Down("not yet".to_owned()));
        let passing = FrontDoor::new(public, engine.clone(), served, Limits::default());
        tokio::spawn(passing.serve(listener));
        let what = HandOver {
            public_port: public,
            nonce: "nonce".to_owned(),
            told: Told {
                main_token: UI.to_owned(),
                settings_token: Some(SETTINGS_TOKEN.to_owned()),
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
        drop(
            tokio::time::timeout(Duration::from_secs(120), up)
                .await
                .expect("the engine starts in time")
                .expect("supervised"),
        );
        Self {
            public,
            engine,
            stop,
            supervisor,
            _want: want,
        }
    }
}

/// What both engines are started with: git and the stand-ins for `gh` and the speech server.
fn environment(root: &Root, speech: SocketAddr) -> HashMap<String, String> {
    let search = format!(
        "{}:{}",
        root.path("bin"),
        std::env::var("PATH").expect("a search path")
    );
    [
        ("HOME", root.path("home")),
        ("TMPDIR", root.path("data")),
        ("LUCID_DATA_ROOT", root.path("data")),
        ("LUCID_GUI_SETTINGS_FILE", root.path("data/gui.json")),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        ("LUCID_TTS_URL", format!("http://{speech}")),
        ("LUCID_DOTS_TTS_URL", format!("http://{speech}")),
        ("OPENAI_TTS_URL", format!("http://{speech}/")),
        ("OPENAI_API_KEY", "a-stand-in-key".to_owned()),
        ("PATH", search),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

fn path(p: &Path) -> String {
    p.to_str().expect("UTF-8").to_owned()
}

struct Case {
    method: &'static str,
    target: String,
    token: Option<&'static str>,
    body: Option<Vec<u8>>,
    /// Whether this program answers it itself.
    here: bool,
    /// What the settings file holds beside the workspace.
    settings: Value,
}

fn get(target: impl Into<String>) -> Case {
    Case {
        method: "GET",
        target: target.into(),
        token: Some(UI),
        body: None,
        here: true,
        settings: json!({}),
    }
}

fn head(target: impl Into<String>) -> Case {
    Case {
        method: "HEAD",
        ..get(target)
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "each call hands over a fresh value"
)]
fn post(target: impl Into<String>, body: impl ToString) -> Case {
    Case {
        method: "POST",
        body: Some(body.to_string().into_bytes()),
        ..get(target)
    }
}

fn lent(case: Case) -> Case {
    Case {
        here: false,
        ..case
    }
}

fn anonymous(token: Option<&'static str>, case: Case) -> Case {
    Case { token, ..case }
}

/// The reads and moves of the reports list.
fn list_cases() -> Vec<Case> {
    let brief = |rel: &str| json!({ "kind": "brief", "rel": rel }).to_string();
    let mut cases = vec![
        get("/api/reports"),
        get("/api/reports?archived=1"),
        get("/api/reports?archived=1&archived=0"),
        head("/api/reports"),
        post("/api/reports", "{}"),
        anonymous(None, get("/api/reports")),
        anonymous(Some("wrong"), get("/api/reports")),
        get("/api/report?kind=brief&rel=lx1a-executive.md"),
        get("/api/report?kind=brief&rel=lx1c-developer.md"),
        get("/api/report?kind=brief&rel=lx0a-evals.md&archived=1"),
        get("/api/report?kind=brief&rel=archived%2Flx0a-evals.md"),
        get("/api/report?kind=brief&rel=..%2F..%2F..%2Fdata%2Fgui.json"),
        get("/api/report?kind=brief&rel=missing.md"),
        get("/api/report?kind=brief"),
        get("/api/report?kind=aar&rel=.omp%2Floops%2Faaa-first.report.md"),
        get("/api/report?rel=.omp/loops/bbb-second.report.md"),
        get("/api/report?rel=.omp/loops/archived/ccc-old.report.md"),
        get("/api/report?rel=.omp/loops/aaa-first.md"),
        get("/api/report?rel=..%2F..%2Fdata%2Fgui.json"),
        get("/api/report?kind=x+y&rel=.omp/loops/aaa-first.report.md"),
        get("/api/report"),
        head("/api/report?kind=brief&rel=lx1a-executive.md"),
    ];
    for target in [
        "/api/report/archive",
        "/api/report/restore",
        "/api/report/delete",
    ] {
        for (body, here) in [
            (brief("lx1a-executive.md"), true),
            (brief("lx0a-evals.md"), true),
            (brief("../lucid-briefs/lx1a-executive.md"), true),
            (brief(""), true),
            (brief("archived"), true),
            (
                r#"{"kind":"brief","rel":["lx0a-evals",".md"]}"#.to_owned(),
                true,
            ),
            (r#"{"kind":"brief","rel":null}"#.to_owned(), true),
            (
                r#"{"kind":"brief","rel":1,"rel":"lx0a-evals.md"}"#.to_owned(),
                true,
            ),
            (
                "\u{feff}{\"kind\":\"brief\",\"rel\":\"lx1a-executive.md\"}".to_owned(),
                true,
            ),
            (
                r#"{"kind":"aar","rel":".omp/loops/aaa-first.report.md"}"#.to_owned(),
                false,
            ),
            (
                r#"{"rel":".omp/loops/archived/ccc-old.report.md"}"#.to_owned(),
                false,
            ),
            (
                r#"{"kind":"BRIEF","rel":"lx1a-executive.md"}"#.to_owned(),
                false,
            ),
            ("null".to_owned(), false),
            ("[]".to_owned(), false),
            ("{".to_owned(), false),
        ] {
            let case = post(target, body);
            cases.push(if here { case } else { lent(case) });
        }
        cases.push(anonymous(None, post(target, brief("lx1a-executive.md"))));
    }
    cases
}

/// The brief, its exports and its audio. The order matters: the exports and the audio describe the last brief.
fn brief_cases(root: &Root) -> Vec<Case> {
    let picked = root.path("picked");
    let hub = root.path("hub");
    let turn_all = json!({ "role": "developer", "save": true, "sinceDays": 30, "repos": [
        { "path": picked }, { "path": hub, "fetch": false, "prs": true }, { "path": root.path("gone") }, { "no": 1 }, 5,
    ] });
    let dgx = json!({ "ttsProvider": "dots-tts", "dotsTtsUrl": "" });
    vec![
        // Before a brief, the exports and the audio describe the workspace.
        get("/api/brief/ckl"),
        get("/api/brief/poam"),
        head("/api/brief/ckl"),
        post("/api/brief/audio", json!({ "provider": "local-tts" })),
        get("/api/brief"),
        get("/api/brief?role=developer&since=14"),
        get("/api/brief?role=security&save=1"),
        head("/api/brief?role=manager"),
        anonymous(None, get("/api/brief")),
        post("/api/brief", "{"),
        post("/api/brief", "null"),
        post("/api/brief", "[]"),
        post(
            "/api/brief?role=manager&save=1",
            json!({ "role": "developer", "sinceDays": "14" }),
        ),
        post("/api/brief", turn_all),
        get("/api/brief/ckl"),
        get("/api/brief/poam"),
        head("/api/brief/poam"),
        anonymous(None, get("/api/brief/ckl")),
        post(
            "/api/brief",
            json!({ "role": "executive", "repos": [{ "path": hub, "prs": true, "fetch": false }] }),
        ),
        get("/api/brief/poam"),
        post("/api/brief/audio", json!({ "provider": "local-tts" })),
        post(
            "/api/brief/audio",
            json!({ "provider": "openai-tts", "voiceId": "nova" }),
        ),
        post("/api/brief/audio", json!({})),
        post("/api/brief/audio", json!({ "provider": "elevenlabs" })),
        post("/api/brief/audio", json!({ "provider": "dots-tts" })),
        Case {
            settings: dgx,
            ..post(
                "/api/brief/audio",
                json!({ "provider": "dots-tts", "voiceId": "v1" }),
            )
        },
        post("/api/brief/audio", "null"),
        anonymous(None, post("/api/brief/audio", "{}")),
        Case {
            settings: json!({ "asksageOnly": true }),
            ..post("/api/brief/audio", json!({ "provider": "openai-tts" }))
        },
    ]
}

/// The evaluations, the repositories and the compliance report.
fn other_cases(root: &Root) -> Vec<Case> {
    let turn = json!({ "model": "live-model", "runId": "r1", "ctxTokens": "10", "totalTokens": 120, "costUsd": 0.5,
        "tools": [{ "name": "edit", "path": "a.rs", "add": 3, "del": 1 }, { "name": "bash" }, { "no": "name" }],
        "failures": [{ "tool": "bash", "reason": "exit 1" }], "when": "today" });
    let tracked = json!({ "reportRepos": [root.path("source")] });
    let mut cases = vec![
        post("/api/eval/report", turn),
        post("/api/eval/report", json!({ "runId": "r2" })),
        post("/api/eval/report", "null"),
        post("/api/eval/report", "{"),
        anonymous(None, post("/api/eval/report", "{}")),
        post("/api/eval/rollup", "{}"),
        anonymous(None, post("/api/eval/rollup", "{}")),
        get("/api/report/repos"),
        head("/api/report/repos"),
        Case {
            settings: tracked.clone(),
            ..get("/api/report/repos")
        },
        anonymous(None, get("/api/report/repos")),
    ];
    for body in [
        json!({ "path": root.path("hub") }),
        json!({ "path": root.path("gone") }),
        json!({ "path": root.path("bin") }),
        json!({ "url": "https://clone.test/source.git" }),
        json!({ "url": "https://clone.invalid/none.git" }),
        json!({ "url": "-u" }),
        json!({ "url": "ftp://x" }),
        json!({}),
    ] {
        cases.push(Case {
            settings: tracked.clone(),
            ..post("/api/report/repos/add", body)
        });
    }
    cases.extend([
        post("/api/report/repos/add", "null"),
        anonymous(None, post("/api/report/repos/add", "{}")),
        lent(get("/api/compliance/report")),
        head("/api/compliance/report"),
        post("/api/compliance/report", "{}"),
        anonymous(None, get("/api/compliance/report")),
        anonymous(None, head("/api/reports")),
        anonymous(None, head("/api/compliance/report")),
    ]);
    cases
}

/// The answer as compared, and whether the engine made it: the engine dates its answers (but not those to `HEAD`), this
/// program's have no date.
async fn ask(to: SocketAddr, public: u16, case: &Case) -> (String, bool) {
    let mut c = Conn::open(to).await;
    let mut request = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{public}\r\nConnection: close\r\n",
        case.method, case.target
    )
    .into_bytes();
    if let Some(t) = case.token {
        request.extend(format!("x-lucid-token: {t}\r\n").bytes());
    }
    if let Some(b) = &case.body {
        request.extend(
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                b.len()
            )
            .bytes(),
        );
    }
    request.extend(b"\r\n");
    request.extend(case.body.as_deref().unwrap_or_default());
    c.send(request).await;
    let head = tokio::time::timeout(Duration::from_secs(120), c.head())
        .await
        .expect("a reply in time")
        .expect("a head");
    let mut body = soon("the end", c.rest_of_it()).await;
    let h = |name| header(&head, name).unwrap_or("-").to_owned();
    if h("transfer-encoding").contains("chunked") {
        body = unchunked(&body);
    }
    let answer = format!(
        "{} {} {} {}\n{}",
        status(&head),
        h("content-type"),
        h("cache-control"),
        h("allow"),
        timeless(&String::from_utf8_lossy(&body))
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, git, `bun install` and a network of its own; see the file's head"]
async fn the_group_answers_as_the_real_engine_does() {
    let root = Root::new();
    root.seed(&json!({}));
    let env = environment(&root, speech().await);
    let Real {
        public,
        engine,
        stop,
        supervisor,
        _want,
    } = Real::start(&root, &env).await;

    let owners = OwnerTable::embedded()
        .with_owners(r#"{ "reports": "rust", "settings": "typescript" }"#)
        .expect("a group");
    let (_, owners) = watch::channel(owners);
    let calls = InternalCalls::new(engine.clone(), public, INTERNAL);
    let config = Config::new(root.at.join("home"), repo(), env, UI.to_owned());
    let link = SettingsLink::new(engine.clone(), SETTINGS_TOKEN, config.settings.clone());
    let reports = Reports::new(config).with_engine(calls.clone(), link);
    let answering = FrontDoor::new(public, engine.clone(), owners, Limits::default())
        .with_internal(calls)
        .with_reports(Arc::new(reports));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, free()))
        .await
        .expect("a port");
    let to_door = listener.local_addr().expect("bound");
    tokio::spawn(answering.serve(listener));
    let to_engine = SocketAddr::from((Ipv4Addr::LOCALHOST, public));

    let mut cases = list_cases();
    cases.extend(brief_cases(&root));
    cases.extend(other_cases(&root));
    // Each side goes through all requests in this order, so both have the same last brief at each one.
    let mut fails = Vec::new();
    let mut here = 0;
    for case in &cases {
        root.seed(&case.settings);
        let (ts, dated) = ask(to_engine, public, case).await;
        assert!(
            dated || case.method == "HEAD",
            "the engine dates its answers: {ts}"
        );
        let ts_files = root.snapshot();
        root.seed(&case.settings);
        let (rs, from_engine) = ask(to_door, public, case).await;
        let rs_files = root.snapshot();
        let what = format!(
            "{} {} {:.300}",
            case.method,
            case.target,
            String::from_utf8_lossy(case.body.as_deref().unwrap_or_default())
        );
        here += usize::from(!from_engine);
        if from_engine == case.here && case.method != "HEAD" {
            fails.push(format!("{what}: the engine made the answer: {from_engine}"));
        }
        if ts != rs {
            fails.push(format!("{what}\n  ts:   {ts:.3000}\n  rust: {rs:.3000}"));
        }
        if ts_files != rs_files {
            let only = |a: &[String], b: &[String]| -> Vec<String> {
                a.iter().filter(|f| !b.contains(f)).cloned().collect()
            };
            fails.push(format!(
                "{what}: the files differ\n  ts only:   {:#?}\n  rust only: {:#?}",
                only(&ts_files, &rs_files),
                only(&rs_files, &ts_files)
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
