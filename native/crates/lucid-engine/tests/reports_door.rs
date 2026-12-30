// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` in the front door, against a small engine that says what it got: what this program answers
//! itself once the table gives it the group, and what still goes to the engine, byte for byte.

mod common;

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Conn, SmallEngine, header, up};
use lucid_engine::engine::EngineState;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_engine::reports::{Config, Reports};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc, watch};

const UI: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ENGINE_SAYS: &str = r#"{"from":"engine"}"#;

/// A home folder with a settings file that names a workspace, removed at the end.
struct Home {
    root: PathBuf,
}

impl Home {
    fn new(name: &str) -> Self {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = base.join(format!("lucid-reports-door-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in [
            "home/.omp/lucid-briefs/archived",
            "ws/.omp/loops/archived",
            "data",
        ] {
            std::fs::create_dir_all(root.join(dir)).expect("folders");
        }
        let root = std::fs::canonicalize(root).expect("real");
        let settings = serde_json::json!({ "workspace": root.join("ws") });
        std::fs::write(root.join("data/gui.json"), settings.to_string()).expect("settings");
        Self { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn put(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("folder");
        std::fs::write(p, text).expect("file");
    }

    fn has(&self, rel: &str) -> bool {
        self.root.join(rel).exists()
    }

    fn reports(&self, folder: &Path) -> Reports {
        let settings = self.root.join("data/gui.json");
        Reports::new(Config::new(
            self.home(),
            folder.to_owned(),
            |name| (name == "LUCID_GUI_SETTINGS_FILE").then(|| settings.display().to_string()),
            UI.to_owned(),
        ))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The owner table of this checkout with `reports` given to `owner`.
fn table(owner: &str) -> OwnerTable {
    let text = include_str!("../../../../docs/parity/engine-owners.json");
    let mut table: serde_json::Value = serde_json::from_str(text).expect("the table");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "reports" {
            group["owner"] = owner.into();
        }
    }
    OwnerTable::from_json(&table.to_string()).expect("a table")
}

/// An engine that keeps each request it got, head and body, and answers [`ENGINE_SAYS`].
async fn engine() -> (SmallEngine, Arc<Mutex<mpsc::UnboundedReceiver<String>>>) {
    let (got, seen) = mpsc::unbounded_channel();
    let engine = SmallEngine::start(move |mut c: Conn| {
        let got = got.clone();
        async move {
            while let Some(head) = c.head().await {
                let body = c.body(&head).await;
                let _ = got.send(format!("{head}{}", String::from_utf8_lossy(&body)));
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ENGINE_SAYS}",
                    ENGINE_SAYS.len()
                );
                c.send(reply).await;
            }
        }
    })
    .await;
    (engine, Arc::new(Mutex::new(seen)))
}

/// A front door before `engine` with `reports` given to `owner`.
async fn door(engine: &SmallEngine, owner: &str, reports: Reports) -> (String, Keep) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("binds");
    let addr = listener.local_addr().expect("bound");
    let (keep, state) = watch::channel(up(engine.addr));
    let (_, owners) = watch::channel(table(owner));
    let door = FrontDoor::new(addr.port(), state, owners, Limits::default())
        .with_reports(Arc::new(reports));
    tokio::spawn(door.serve(listener));
    (addr.to_string(), keep)
}

/// Held for as long as the door is to know where the engine is.
type Keep = watch::Sender<EngineState>;

async fn ask(
    addr: &str,
    method: &str,
    target: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> (u16, String, String) {
    let mut c = Conn::open(addr.parse().expect("an address")).await;
    let token = token.map_or_else(String::new, |t| format!("x-lucid-token: {t}\r\n"));
    let body_head = body.map_or_else(String::new, |b| {
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        )
    });
    let request = format!(
        "{method} {target} HTTP/1.1\r\nHost: {addr}\r\n{token}{body_head}\r\n{}",
        body.unwrap_or_default()
    );
    let (status, head, body) = c.ask(request).await;
    (status, head, String::from_utf8(body).expect("UTF-8"))
}

#[tokio::test]
async fn a_given_group_is_answered_here_and_the_rest_goes_on_unchanged() {
    let home = Home::new("given");
    home.put(
        "home/.omp/lucid-briefs/k1-executive.md",
        "# Engineering Update\nbody",
    );
    home.put(
        "ws/.omp/loops/aaa-x.report.md",
        "# After-Action Report: Goal\n**\u{2705} Goal met**",
    );
    let (engine, seen) = engine().await;
    let (addr, _keep) = door(&engine, "rust", home.reports(&home.root)).await;

    let (status, head, body) = ask(&addr, "GET", "/api/reports", Some(UI), None).await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&head, "content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(header(&head, "cache-control"), Some("no-store"));
    let list: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    let kinds: Vec<&str> = list["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|r| r["kind"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(kinds.len(), 2, "{body}");
    assert!(kinds.contains(&"aar") && kinds.contains(&"brief"), "{body}");

    let (_, _, body) = ask(
        &addr,
        "GET",
        "/api/report?kind=brief&rel=k1-executive.md",
        Some(UI),
        None,
    )
    .await;
    assert_eq!(
        body,
        r##"{"ok":true,"data":{"kind":"brief","rel":"k1-executive.md","markdown":"# Engineering Update\nbody"}}"##
    );
    let (_, _, body) = ask(
        &addr,
        "GET",
        "/api/report?rel=.omp%2Floops%2Faaa-x.report.md",
        Some(UI),
        None,
    )
    .await;
    assert!(body.starts_with(r##"{"ok":true,"data":{"kind":null,"rel":".omp/loops/aaa-x.report.md","markdown":"# After-Action Report"##), "{body}");

    let brief = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
    let (_, _, body) = ask(&addr, "POST", "/api/report/archive", Some(UI), Some(brief)).await;
    assert_eq!(body, r#"{"ok":true,"data":{"archived":true}}"#);
    assert!(home.has("home/.omp/lucid-briefs/archived/k1-executive.md"));
    let (_, _, body) = ask(&addr, "POST", "/api/report/delete", Some(UI), Some(brief)).await;
    assert_eq!(body, r#"{"ok":true,"data":{"deleted":true}}"#);
    let (_, _, body) = ask(&addr, "POST", "/api/report/delete", Some(UI), Some(brief)).await;
    assert_eq!(
        body,
        r#"{"ok":false,"data":{"deleted":false},"error":"only archived reports can be permanently deleted"}"#
    );
    assert!(
        seen.lock().await.try_recv().is_err(),
        "nothing of this reached the engine"
    );

    // A report of a loop is in the files of the group `center`: the engine moves it, with the body as sent.
    let aar = r#"{"kind":"aar","rel":".omp/loops/aaa-x.report.md"}"#;
    for (path, body) in [
        ("/api/report/archive", aar),
        ("/api/report/restore", "{\"rel\":1}"),
        ("/api/report/delete", "not json"),
    ] {
        let (status, _, answer) = ask(&addr, "POST", path, Some(UI), Some(body)).await;
        assert_eq!((status, answer.as_str()), (200, ENGINE_SAYS));
        let got = seen.lock().await.recv().await.expect("the engine got it");
        assert!(
            got.starts_with(&format!("POST {path} HTTP/1.1\r\n")),
            "{got}"
        );
        assert!(got.ends_with(&format!("\r\n\r\n{body}")), "{got}");
    }
    assert!(
        home.has("ws/.omp/loops/aaa-x.report.md"),
        "the loop's report stays where it was"
    );
}

#[tokio::test]
async fn a_brief_is_changed_while_the_engine_is_down() {
    let home = Home::new("down");
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    let (engine, _seen) = engine().await;
    let (addr, keep) = door(&engine, "rust", home.reports(&home.root)).await;
    keep.send_replace(EngineState::Down("it starts again".to_owned()));

    let brief = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
    for (path, answer) in [
        (
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":true}}"#,
        ),
        (
            "/api/report/restore",
            r#"{"ok":true,"data":{"restored":true}}"#,
        ),
        (
            "/api/report/archive",
            r#"{"ok":true,"data":{"archived":true}}"#,
        ),
        (
            "/api/report/delete",
            r#"{"ok":true,"data":{"deleted":true}}"#,
        ),
    ] {
        let (status, _, body) = ask(&addr, "POST", path, Some(UI), Some(brief)).await;
        assert_eq!((status, body.as_str()), (200, answer), "{path}");
    }
    assert!(!home.has("home/.omp/lucid-briefs/archived/k1-executive.md"));

    // A loop's report is the engine's to move, and the engine is down.
    let aar = r#"{"kind":"aar","rel":".omp/loops/aaa-x.report.md"}"#;
    let (status, _, body) = ask(&addr, "POST", "/api/report/archive", Some(UI), Some(aar)).await;
    assert_eq!(status, 503, "{body}");
    assert!(body.contains("engine_down"), "{body}");
}

#[tokio::test]
async fn a_change_with_a_body_of_unknown_length_goes_to_the_engine_unread() {
    let home = Home::new("chunked");
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    let (engine, seen) = engine().await;
    let (addr, _keep) = door(&engine, "rust", home.reports(&home.root)).await;

    let brief = r#"{"kind":"brief","rel":"k1-executive.md"}"#;
    let request = format!(
        "POST /api/report/archive HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {UI}\r\nContent-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{brief}\r\n0\r\n\r\n",
        brief.len()
    );
    let mut c = Conn::open(addr.parse().expect("an address")).await;
    let (status, _, answer) = c.ask(request).await;
    assert_eq!((status, answer.as_slice()), (200, ENGINE_SAYS.as_bytes()));
    let got = seen.lock().await.recv().await.expect("the engine got it");
    assert!(got.ends_with(brief), "{got}");
    assert!(home.has("home/.omp/lucid-briefs/k1-executive.md"));
}

#[tokio::test]
async fn without_the_token_or_for_routes_not_served_here_the_engine_decides() {
    let home = Home::new("passed");
    let (engine, seen) = engine().await;
    let (addr, _keep) = door(&engine, "rust", home.reports(&home.root)).await;
    for (method, target, token) in [
        ("GET", "/api/reports", None),
        ("GET", "/api/reports", Some("wrong")),
        ("GET", "/api/brief", Some(UI)),
        ("POST", "/api/eval/rollup", Some(UI)),
    ] {
        let body = (method == "POST").then_some("{}");
        let (status, _, answer) = ask(&addr, method, target, token, body).await;
        assert_eq!(
            (status, answer.as_str()),
            (200, ENGINE_SAYS),
            "{method} {target}"
        );
        let got = seen.lock().await.recv().await.expect("the engine got it");
        assert!(
            got.starts_with(&format!("{method} {target} HTTP/1.1\r\n")),
            "{got}"
        );
    }
}

#[tokio::test]
async fn while_the_table_says_typescript_everything_goes_to_the_engine() {
    let home = Home::new("typescript");
    home.put(
        "home/.omp/lucid-briefs/k1-executive.md",
        "# Engineering Update",
    );
    let (engine, seen) = engine().await;
    let (addr, _keep) = door(&engine, "typescript", home.reports(&home.root)).await;
    for (method, target, body) in [
        ("GET", "/api/reports", None),
        (
            "POST",
            "/api/report/archive",
            Some(r#"{"kind":"brief","rel":"k1-executive.md"}"#),
        ),
    ] {
        let (_, _, answer) = ask(&addr, method, target, Some(UI), body).await;
        assert_eq!(answer, ENGINE_SAYS);
        seen.lock().await.recv().await.expect("the engine got it");
    }
    assert!(home.has("home/.omp/lucid-briefs/k1-executive.md"));
}

#[tokio::test]
async fn without_settings_or_a_default_workspace_the_engine_answers() {
    let home = Home::new("nosettings");
    std::fs::write(home.root.join("data/gui.json"), "{ damaged").expect("damaged settings");
    let (engine, seen) = engine().await;
    // No `.git` in the engine's folder and no default workspace in the home folder either.
    let (addr, _keep) = door(&engine, "rust", home.reports(&home.root.join("data"))).await;
    let (_, _, answer) = ask(&addr, "GET", "/api/reports", Some(UI), None).await;
    assert_eq!(answer, ENGINE_SAYS);
    seen.lock().await.recv().await.expect("the engine got it");
    // A brief needs no workspace.
    home.put("home/.omp/lucid-briefs/k1-executive.md", "# E");
    let (_, _, answer) = ask(
        &addr,
        "GET",
        "/api/report?kind=brief&rel=k1-executive.md",
        Some(UI),
        None,
    )
    .await;
    assert_eq!(
        answer,
        r##"{"ok":true,"data":{"kind":"brief","rel":"k1-executive.md","markdown":"# E"}}"##
    );
}

#[tokio::test]
async fn the_reports_are_those_of_the_workspace_in_the_data_roots_settings() {
    let home = Home::new("dataroot");
    // The file in `~/.omp` names another workspace, one without reports.
    let legacy = serde_json::json!({ "workspace": home.root.join("home") });
    home.put("home/.omp/lucid-gui.json", &legacy.to_string());
    let named = serde_json::json!({ "workspace": home.root.join("ws") });
    home.put("data/lucid-gui.json", &named.to_string());
    home.put(
        "ws/.omp/loops/aaa-x.report.md",
        "# After-Action Report: Goal",
    );
    let data = home.root.join("data").display().to_string();
    let reports = Reports::new(Config::new(
        home.home(),
        home.root.clone(),
        |name| (name == "LUCID_DATA_ROOT").then(|| data.clone()),
        UI.to_owned(),
    ));
    let (engine, _seen) = engine().await;
    let (addr, _keep) = door(&engine, "rust", reports).await;
    let (_, _, body) = ask(&addr, "GET", "/api/reports", Some(UI), None).await;
    let list: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    // With the separators of the system, as the TypeScript gives it.
    let rel = list["data"][0]["rel"].as_str().expect("a report");
    assert_eq!(
        Path::new(rel),
        Path::new(".omp/loops/aaa-x.report.md"),
        "{body}"
    );
}
