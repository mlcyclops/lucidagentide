// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` answered by this program next to the REAL engine (`desktop/dev.ts`): each request goes once
//! to the engine and once to a front door that answers the group itself, on the same files laid out anew each time,
//! and status, the two headers of `json()`, the body and the files afterwards have to be the same.
//!
//! It needs bun and `bun install` in the root and in `desktop/`, and opens ports, so it runs by hand in a network of
//! its own:
//!
//! ```text
//! unshare -rn sh -c 'ip link set lo up && cargo test -p lucid-engine --test reports_live -- --ignored'
//! ```
#![cfg(unix)]

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use common::{Conn, header, repo, soon, up};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::reports::{Config, Reports};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const B: &str = "home/.omp/lucid-briefs";
const L: &str = "ws/.omp/loops";

/// The files every request starts from: (path under the root, text, seconds, nanoseconds).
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

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = base.join(format!("lucid-reports-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home", "data", "ws"] {
            std::fs::create_dir_all(root.join(dir)).expect("folders");
        }
        let root = std::fs::canonicalize(root).expect("real");
        let settings = serde_json::json!({ "workspace": root.join("ws") });
        std::fs::write(root.join("data/gui.json"), settings.to_string()).expect("settings");
        Self(root)
    }

    /// The briefs and loop reports as [`files`] has them, and nothing else there.
    fn seed(&self) {
        for dir in [B, L] {
            let _ = std::fs::remove_dir_all(self.0.join(dir));
            std::fs::create_dir_all(self.0.join(dir).join("archived")).expect("folders");
        }
        for (path, text, s, n) in files() {
            let p = self.0.join(path);
            std::fs::write(&p, text).expect("file");
            let at = UNIX_EPOCH + Duration::new(s, n);
            std::fs::File::open(&p)
                .and_then(|f| f.set_modified(at))
                .expect("time");
        }
    }

    /// Every name in the two stores with its text.
    fn snapshot(&self) -> Vec<String> {
        fn walk(dir: &Path, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    out.push(format!("{}/", p.display()));
                    walk(&p, out);
                } else {
                    out.push(format!(
                        "{} = {}",
                        p.display(),
                        std::fs::read_to_string(&p).unwrap_or_default()
                    ));
                }
            }
        }
        let mut out = Vec::new();
        for dir in [B, L] {
            walk(&self.0.join(dir), &mut out);
        }
        out
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn free() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .expect("a port")
        .port()
}

/// The real engine on `port`, told that `public` is the port clients name.
async fn engine(root: &Path, port: u16, public: u16) -> Child {
    let bun = std::env::var_os("BUN").unwrap_or_else(|| "bun".into());
    let mut child = Command::new(bun)
        .arg(repo().join("desktop").join("dev.ts"))
        .current_dir(repo())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", root.join("home"))
        .env(
            "TMPDIR",
            std::env::var_os("TMPDIR").unwrap_or_else(|| "/tmp".into()),
        )
        .env("LUCID_DATA_ROOT", root.join("data"))
        .env("LUCID_GUI_SETTINGS_FILE", root.join("data/gui.json"))
        .env("LUCID_OMP_BIN", "/bin/false")
        .env("LUCID_JOB_OS_TASKS", "0")
        .env("LUCID_ENGINE_HANDOFF", "stdin")
        .env("PORT", port.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("bun runs");
    let line = serde_json::json!({ "v": 1, "mainToken": UI, "publicPort": public });
    let mut stdin = child.stdin.take().expect("piped");
    stdin
        .write_all(format!("{line}\n").as_bytes())
        .await
        .expect("the line");
    drop(stdin);
    child
}

/// The answer as compared, and whether it came from the engine: the engine's server dates its answers, this program's
/// answers have no date.
async fn ask(
    to: SocketAddr,
    host: u16,
    method: &str,
    target: &str,
    token: Option<&str>,
    body: Option<&[u8]>,
) -> (String, bool) {
    let mut c = Conn::open(to).await;
    let mut request =
        format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:{host}\r\n").into_bytes();
    if let Some(t) = token {
        request.extend(format!("x-lucid-token: {t}\r\n").bytes());
    }
    if let Some(b) = body {
        request.extend(
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                b.len()
            )
            .bytes(),
        );
    }
    request.extend(b"\r\n");
    request.extend(body.unwrap_or_default());
    let (status, head, body) = c.ask(request).await;
    let h = |name| header(&head, name).unwrap_or("-").to_owned();
    let answer = format!(
        "{status} {} {} {}\n{}",
        h("content-type"),
        h("cache-control"),
        h("content-length"),
        String::from_utf8_lossy(&body)
    );
    (answer, header(&head, "date").is_some())
}

/// Method, target, token, body, and whether this program answers it.
type Case = (
    &'static str,
    String,
    Option<&'static str>,
    Option<Vec<u8>>,
    bool,
);

#[expect(clippy::too_many_lines, reason = "one table of requests")]
fn cases() -> Vec<Case> {
    let brief = |rel: &str| {
        format!(
            r#"{{"kind":"brief","rel":{}}}"#,
            serde_json::to_string(rel).expect("text")
        )
    };
    let mut cases: Vec<Case> = vec![
        ("GET", "/api/reports".into(), Some(UI), None, true),
        (
            "GET",
            "/api/reports?archived=1".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/reports?archived=1&archived=0".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "POST",
            "/api/reports".into(),
            Some(UI),
            Some(b"{}".to_vec()),
            true,
        ),
        ("GET", "/api/reports".into(), None, None, false),
        ("GET", "/api/reports".into(), Some("wrong"), None, false),
        (
            "GET",
            "/api/report?kind=brief&rel=lx1a-executive.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=brief&rel=lx1c-developer.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=brief&rel=lx0a-evals.md&archived=1".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=brief&rel=archived%2Flx0a-evals.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=brief&rel=..%2F..%2F..%2Fdata%2Fgui.json".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=brief&rel=missing.md".into(),
            Some(UI),
            None,
            true,
        ),
        ("GET", "/api/report?kind=brief".into(), Some(UI), None, true),
        (
            "GET",
            "/api/report?kind=aar&rel=.omp%2Floops%2Faaa-first.report.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?rel=.omp/loops/bbb-second.report.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?rel=.omp/loops/archived/ccc-old.report.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?rel=.omp/loops/aaa-first.md".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?rel=..%2F..%2Fdata%2Fgui.json".into(),
            Some(UI),
            None,
            true,
        ),
        (
            "GET",
            "/api/report?kind=x+y&rel=.omp/loops/aaa-first.report.md".into(),
            Some(UI),
            None,
            true,
        ),
        ("GET", "/api/report".into(), Some(UI), None, true),
    ];
    for path in [
        "/api/report/archive",
        "/api/report/restore",
        "/api/report/delete",
    ] {
        for (body, rust) in [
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
            (
                "\u{feff}{\"kind\":\"brief\",\"rel\":\"lx1a-executive.md\"}".to_owned(),
                false,
            ),
            ("null".to_owned(), false),
            ("[]".to_owned(), false),
            ("{".to_owned(), false),
        ] {
            cases.push(("POST", path.into(), Some(UI), Some(body.into_bytes()), rust));
        }
    }
    cases
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, `bun install` and a network of its own; see the file's head"]
async fn the_group_answers_as_the_real_engine_does() {
    let root = Root::new();
    let (port, public) = (free(), free());
    let _engine = engine(&root.0, port, public).await;
    let to_engine = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    soon("the engine", async {
        while common::connect(to_engine).await.is_err() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    let mut table: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/parity/engine-owners.json"))
            .expect("table");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "reports" {
            group["owner"] = "rust".into();
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, public))
        .await
        .expect("the public port");
    let settings = root.0.join("data/gui.json");
    let reports = Reports::new(Config::new(
        root.0.join("home"),
        repo(),
        |name| (name == "LUCID_GUI_SETTINGS_FILE").then(|| settings.display().to_string()),
        UI.to_owned(),
    ));
    let (_keep, state) = tokio::sync::watch::channel(up(to_engine));
    let owners = OwnerTable::from_json(&table.to_string()).expect("table");
    let (_, owners) = tokio::sync::watch::channel(owners);
    let door =
        FrontDoor::new(public, state, owners, Limits::default()).with_reports(Arc::new(reports));
    tokio::spawn(door.serve(listener));
    let to_door = SocketAddr::from((Ipv4Addr::LOCALHOST, public));

    let cases = cases();
    let mut fails = Vec::new();
    let mut answered = 0;
    for (method, target, token, body, rust) in &cases {
        root.seed();
        let (ts, dated) = ask(to_engine, public, method, target, *token, body.as_deref()).await;
        assert!(dated, "the engine dates its answers");
        let ts_files = root.snapshot();
        root.seed();
        let (rs, from_engine) = ask(to_door, public, method, target, *token, body.as_deref()).await;
        let rs_files = root.snapshot();
        let what = format!(
            "{method} {target} {}",
            String::from_utf8_lossy(body.as_deref().unwrap_or_default())
        );
        answered += usize::from(!from_engine);
        if from_engine == *rust {
            fails.push(format!(
                "{what}: answered by {}",
                if from_engine {
                    "the engine"
                } else {
                    "this program"
                }
            ));
        }
        if ts != rs {
            fails.push(format!("{what}\n  ts:   {ts}\n  rust: {rs}"));
        }
        if ts_files != rs_files {
            fails.push(format!(
                "{what}: the files differ\n  ts:   {ts_files:?}\n  rust: {rs_files:?}"
            ));
        }
    }
    eprintln!(
        "{answered} of {} requests answered by this program, the rest by the engine",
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
