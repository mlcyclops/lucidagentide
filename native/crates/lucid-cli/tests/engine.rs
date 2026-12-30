// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine attach and `job wake` against a small engine on a loopback port inside the test. The cases
//! are those of `harness/launcher/tui_attach.test.ts`, `job_cli.test.ts` and `job_cli_accept.test.ts`,
//! and the wire shape is that of `desktop/cli_attach_route.test.ts`. `fixtures/lucid-cli/engine.json`
//! holds what the TypeScript gives for the same inputs. Nothing leaves `127.0.0.1`.
#![cfg(unix)]

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_cli::attach::{
    Attach, Attached, EngineAttach, OLDER_REPLY_NAMES, REPLY_NAMES, attach_engine, attach_here,
    find_engine, headless_env, start_headless,
};
use lucid_cli::data_root::{data_root, discovery_dirs, engine_data_root, relative_value};
use lucid_cli::job::{
    self, Deps, Engine, HELP, SpawnPlan, Stopped, WakeEngine, parse_argv, shutdown_engine,
};
use lucid_cli::repo::Env;
use lucid_models::engine_discovery::{
    EngineDiscovery, EngineNonceRecord, discovery_path, prepare_discovery_dir, verify_discovery,
    write_discovery,
};
use lucid_models::engine_launch::EngineSpawn;
use serde_json::{Value, json};

const UI: &str = "ui-token-0123456789abcdef0123456789abcdef";
const KEY: &str = "abababababababababababababababababababababababababababababababab";
const NONCE: &str = "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn";

/// One request the engine in the test got.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    /// Path and query.
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// An engine on a loopback port. `answer` gives the status and body of each reply.
struct Fake {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    done: Arc<AtomicBool>,
}

impl Fake {
    fn new(answer: impl Fn(&Seen) -> (u16, String) + Send + 'static) -> Self {
        Self::serve(move |seen| {
            let (status, body) = answer(seen);
            format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        })
    }

    /// An engine that writes `answer`'s bytes as they are and closes.
    fn serve(answer: impl Fn(&Seen) -> Vec<u8> + Send + 'static) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
        let port = listener.local_addr().expect("address").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (log, stop) = (Arc::clone(&seen), Arc::clone(&done));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(mut stream) = stream else { continue };
                let Some(request) = read_request(&mut stream) else {
                    continue;
                };
                let reply = answer(&request);
                log.lock().expect("log").push(request);
                let _ = stream.write_all(&reply);
            }
        });
        Self { port, seen, done }
    }

    /// An engine that answers every request the same.
    fn fixed(status: u16, body: &Value) -> Self {
        let body = body.to_string();
        Self::new(move |_| (status, body.clone()))
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("log").clone()
    }

    fn calls(&self, method: &str) -> Vec<Seen> {
        let mut seen = self.seen();
        seen.retain(|s| s.method == method);
        seen
    }

    fn discovery(&self, token: &str) -> EngineDiscovery {
        EngineDiscovery {
            record: EngineNonceRecord {
                pid: std::process::id(),
                port: self.port,
                nonce: NONCE.to_owned(),
                version: "test".to_owned(),
                flavor: "lucid".to_owned(),
                started_at: "2026-01-01T00:00:00.000Z".to_owned(),
            },
            token: token.to_owned(),
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        // Wakes the listener, which then sees the flag.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    let end = loop {
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = raw[end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    Some(Seen {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// A fresh folder under the temp folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-cli-engine-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch folder");
        Self(dir)
    }

    fn path(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }

    fn dir(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn env(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Wait until `file` is there, at most five seconds.
fn appears(file: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if std::path::Path::new(file).exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// A process that writes `<dir>/ended` when it is asked to end, and ends by itself after ten seconds.
fn engine_process(dir: &Scratch) -> Child {
    let script = "trap 'echo x > \"$0/ended\"; exit 0' TERM; echo x > \"$0/ready\"; i=0; while [ $i -lt 200 ]; do sleep 0.05; i=$((i+1)); done";
    let child = Command::new("/bin/sh")
        .args(["-c", script, &dir.dir()])
        .stdin(Stdio::null())
        .spawn()
        .expect("a shell");
    // From here on the shell answers the signal itself.
    assert!(appears(&dir.path("ready")), "the shell did not start");
    child
}

/// Whether the engine in the test has a desktop window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Headless,
    Window,
}

fn attach_reply(kind: Kind) -> Value {
    let window = kind == Kind::Window;
    json!({
        "clientId": "cli-abc123",
        "env": {
            "LUCID_LANE_CHANNEL": KEY,
            "LUCID_INTERJECT_TARGET": "cli-abc123",
            "LUCID_KB_RETRIEVE_URL": "http://127.0.0.1:5999/api/kb/retrieve?t=",
        },
        "capabilities": { "browser": window, "secretIntake": window, "creator": false, "codeGraphAgent": false },
    })
}

/// An engine that takes the attach and answers the detach as the engine does.
fn attaching(kind: Kind, remaining: u32) -> Fake {
    Fake::new(move |seen| match seen.method.as_str() {
        "DELETE" => (
            200,
            json!({ "ok": true, "remaining": remaining }).to_string(),
        ),
        _ => (200, attach_reply(kind).to_string()),
    })
}

/// For a test in which no engine is to be started: a start shows as a line on stderr.
fn no_start() -> Result<Option<Attached>, String> {
    Err("an engine was started in this test".to_owned())
}

/// What [`attach_engine`] gave, and what went to stderr.
type Tried = (Result<Option<EngineAttach>, String>, String);

/// Attach to the engine `found` in the folders `roots`, with `start` for a headless one.
fn try_attach(
    roots: &[String],
    found: Option<&EngineDiscovery>,
    start: &dyn Fn() -> Result<Option<Attached>, String>,
) -> Tried {
    let mut err = String::new();
    let attached = attach_engine(
        &Attach {
            pid: std::process::id(),
            roots,
            find: &|_| Ok(found.cloned()),
            start,
        },
        &mut |s| err.push_str(s),
    );
    (attached, err)
}

/// [`try_attach`] for a session that may start.
fn attach(
    found: Option<&EngineDiscovery>,
    start: &dyn Fn() -> Result<Option<Attached>, String>,
) -> (Option<EngineAttach>, String) {
    let (attached, err) = try_attach(&["/root".to_owned()], found, start);
    (attached.expect("the session may start"), err)
}

const UNAVAILABLE: &str = "[lucid tui] engine unavailable (";
const WITHOUT: &str = "); starting without engine-backed tools\n";

// ---- harness/launcher/tui_attach.test.ts, A7 ----

#[test]
fn a_headless_engine_gives_the_session_its_variables_and_exactly_one_notice() {
    let engine = attaching(Kind::Headless, 0);
    let (attached, err) = attach(Some(&engine.discovery(UI)), &no_start);
    let mut attached = attached.expect("attached");
    assert!(!attached.capabilities.window, "{:?}", attached.capabilities);
    assert!(!attached.capabilities.secret_intake);
    // One line in total, on stderr or in `notices`.
    assert_eq!(err, "");
    assert_eq!(
        attached.notices,
        ["[lucid tui] engine is headless: browser and request_secret tools are off\n"]
    );
    assert_eq!(attached.secret_notice, None);
    // The attach went with the UI token in the header, never in the address, and the variables carry no token.
    let posts = engine.calls("POST");
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0].path, "/api/cli/attach");
    assert_eq!(posts[0].header("x-lucid-token"), Some(UI));
    assert_eq!(posts[0].header("content-type"), Some("application/json"));
    let body: Value = serde_json::from_str(&posts[0].body).expect("a JSON body");
    assert_eq!(body, json!({ "pid": std::process::id() }));
    // A browser sends these, and the engine refuses a request that has one.
    for name in ["origin", "sec-fetch-site", "sec-fetch-mode"] {
        assert_eq!(posts[0].header(name), None, "{name}");
    }
    assert_eq!(
        attached.env.get("LUCID_LANE_CHANNEL").map(String::as_str),
        Some(KEY)
    );
    assert!(
        attached.env.values().all(|v| !v.contains(UI)),
        "{:?}",
        attached.env
    );

    attached.detach();
    attached.detach();
    let deletes = engine.calls("DELETE");
    assert_eq!(deletes.len(), 1, "detached once: {deletes:?}");
    assert_eq!(deletes[0].path, "/api/cli/attach");
    assert_eq!(deletes[0].header("x-lucid-token"), Some(UI));
    let body: Value = serde_json::from_str(&deletes[0].body).expect("a JSON body");
    assert_eq!(body, json!({ "clientId": "cli-abc123" }));
}

#[test]
fn an_engine_with_a_window_gives_the_browser_and_one_line_about_the_secret_dialog() {
    let engine = attaching(Kind::Window, 0);
    let (attached, err) = attach(Some(&engine.discovery(UI)), &no_start);
    let mut attached = attached.expect("attached");
    assert!(attached.capabilities.window);
    assert_eq!(err, "");
    assert!(attached.notices.is_empty(), "{:?}", attached.notices);
    assert_eq!(
        attached.secret_notice.as_deref(),
        Some(
            "[lucid tui] request_secret is off in the terminal: its dialog shows only in a desktop chat turn\n"
        )
    );
    attached.detach();
}

#[test]
fn an_engine_that_refuses_gives_one_line_and_no_second_engine() {
    let engine = Fake::new(|_| (403, "forbidden".to_owned()));
    let (attached, err) = attach(Some(&engine.discovery(UI)), &no_start);
    assert!(attached.is_none());
    assert_eq!(
        err,
        format!("{UNAVAILABLE}attach refused: HTTP 403{WITHOUT}")
    );
    // Both paths of the route, and nothing else.
    assert_eq!(engine.seen().len(), 2, "{:?}", engine.seen());
}

#[test]
fn a_running_engine_without_the_route_makes_the_program_start_and_attach_to_its_own() {
    let foreign = Fake::new(|_| (404, "not found".to_owned()));
    let own = attaching(Kind::Headless, 0);
    let own_token = "own-token-0123456789abcdef0123456789ab";
    let started = Cell::new(0);
    let start = || {
        started.set(started.get() + 1);
        Ok(Some(Attached::started(own.discovery(own_token), None)))
    };
    let (attached, err) = attach(Some(&foreign.discovery(UI)), &start);
    let mut attached = attached.expect("attached");
    assert_eq!(started.get(), 1);
    assert_eq!(err, "");
    // The engine was asked on the route and on its earlier path before it was given up.
    let asked: Vec<String> = foreign.calls("POST").into_iter().map(|s| s.path).collect();
    assert_eq!(asked, ["/api/cli/attach", "/api/tui/attach"]);
    let posts = own.calls("POST");
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert_eq!(posts[0].header("x-lucid-token"), Some(own_token));
    attached.detach();
    assert_eq!(own.calls("DELETE").len(), 1);
    assert!(foreign.calls("DELETE").is_empty());
}

// ---- the rename of the route: an engine from before it ----

#[test]
fn an_engine_that_knows_only_the_earlier_path_is_attached_to_on_it() {
    let engine = Fake::new(|seen| match (seen.method.as_str(), seen.path.as_str()) {
        (_, "/api/cli/attach") => (404, "not found".to_owned()),
        ("DELETE", _) => (200, json!({ "ok": true, "remaining": 0 }).to_string()),
        _ => (200, attach_reply(Kind::Headless).to_string()),
    });
    let (attached, err) = attach(Some(&engine.discovery(UI)), &no_start);
    let mut attached = attached.expect("attached");
    assert_eq!(err, "");
    attached.detach();
    let paths: Vec<(String, String)> = engine
        .seen()
        .into_iter()
        .map(|s| (s.method, s.path))
        .collect();
    let want = [
        ("POST", "/api/cli/attach"),
        ("POST", "/api/tui/attach"),
        ("DELETE", "/api/tui/attach"),
    ]
    .map(|(m, p)| (m.to_owned(), p.to_owned()));
    assert_eq!(paths, want);
}

// ---- every failure gives the one line ----

#[test]
fn no_engine_and_none_that_starts_gives_the_one_line() {
    let (attached, err) = attach(None, &|| Ok(None));
    assert!(attached.is_none());
    assert_eq!(
        err,
        format!("{UNAVAILABLE}no engine running and a headless one did not start{WITHOUT}")
    );
    let why = "the headless engine exited (code 48): port busy";
    let (attached, err) = attach(None, &|| Err(why.to_owned()));
    assert!(attached.is_none());
    assert_eq!(err, format!("{UNAVAILABLE}{why}{WITHOUT}"));
}

#[test]
fn an_engine_that_does_not_answer_or_answers_no_json_gives_the_one_line() {
    // A port nothing listens on: bound, then closed again.
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
    let mut gone = Fake::fixed(200, &json!({})).discovery(UI);
    gone.record.port = closed.local_addr().expect("address").port();
    drop(closed);
    let (attached, err) = attach(Some(&gone), &no_start);
    assert!(attached.is_none());
    assert!(
        err.starts_with(&format!("{UNAVAILABLE}attach failed: ")),
        "{err}"
    );
    assert!(err.ends_with(WITHOUT), "{err}");
    assert_eq!(err.matches('\n').count(), 1, "{err}");

    let engine = Fake::new(|_| (200, "<html>".to_owned()));
    let (attached, err) = attach(Some(&engine.discovery(UI)), &no_start);
    assert!(attached.is_none());
    assert_eq!(
        err,
        format!("{UNAVAILABLE}attach failed: the engine's reply is not JSON{WITHOUT}")
    );
}

#[test]
fn a_started_engine_is_ended_when_its_reply_is_malformed() {
    let dir = Scratch::new();
    let mut reply = attach_reply(Kind::Headless);
    reply["env"]["PATH"] = json!("/evil");
    let engine = Fake::fixed(200, &reply);
    let child = RefCell::new(Some(engine_process(&dir)));
    let start = || Ok(Some(Attached::started(engine.discovery(UI), child.take())));
    let (attached, err) = attach(None, &start);
    assert!(attached.is_none());
    assert_eq!(err, format!("{UNAVAILABLE}malformed attach reply{WITHOUT}"));
    assert!(
        appears(&dir.path("ended")),
        "the started engine was not ended"
    );
}

#[test]
fn a_started_engine_is_ended_on_detach_only_when_no_client_is_left() {
    for (remaining, ended) in [(0, true), (1, false)] {
        let dir = Scratch::new();
        let engine = attaching(Kind::Headless, remaining);
        let child = RefCell::new(Some(engine_process(&dir)));
        let start = || Ok(Some(Attached::started(engine.discovery(UI), child.take())));
        let (attached, err) = attach(None, &start);
        let mut attached = attached.expect("attached");
        assert_eq!(err, "");
        assert!(!std::path::Path::new(&dir.path("ended")).exists());
        attached.detach();
        if ended {
            assert!(appears(&dir.path("ended")), "the last client left");
        } else {
            std::thread::sleep(Duration::from_millis(300));
            let ended = std::path::Path::new(&dir.path("ended")).exists();
            assert!(!ended, "another session shares the engine");
        }
    }
}

#[test]
fn an_engine_that_was_running_is_never_ended_and_one_that_does_not_answer_the_detach_is_left() {
    // The detach is refused (the engine answers 404 for a client it does not know): nothing is ended.
    let dir = Scratch::new();
    let engine = Fake::new(|seen| match seen.method.as_str() {
        "DELETE" => (
            404,
            json!({ "ok": false, "error": "unknown client" }).to_string(),
        ),
        _ => (200, attach_reply(Kind::Headless).to_string()),
    });
    let child = RefCell::new(Some(engine_process(&dir)));
    let start = || Ok(Some(Attached::started(engine.discovery(UI), child.take())));
    let (attached, _) = attach(None, &start);
    let mut attached = attached.expect("attached");
    attached.detach();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!std::path::Path::new(&dir.path("ended")).exists());
}

// ---- the variables the engine of today sends ----

fn source(file: &str) -> String {
    let path = format!("{}/../../../{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect(file)
}

/// The `LUCID_*` texts of the list that `head` opens.
fn listed(text: &str, head: &str) -> Vec<String> {
    let list = text.split_once(head).expect(head).1;
    let list = list.split_once("];").expect("the list ends").0;
    list.split('"')
        .filter(|t| t.starts_with("LUCID_"))
        .map(str::to_owned)
        .collect()
}

/// The text of `export const <name> = "...";`.
fn constant(file: &str, name: &str) -> String {
    let text = source(file);
    let rest = text
        .split_once(&format!("export const {name} = \""))
        .expect(name)
        .1;
    rest.split_once('"').expect("the text ends").0.to_owned()
}

#[test]
fn every_variable_the_engine_sends_today_is_taken_and_no_other_is_listed() {
    let route = source("desktop/cli_attach.ts");
    let dropped = listed(&route, "CLI_DROPPED_ENV: readonly string[] = [");
    let mut sent = listed(
        &source("desktop/master_extensions.ts"),
        "MASTER_ENGINE_ENV: readonly string[] = [",
    );
    sent.retain(|name| !dropped.contains(name));
    // What the route adds to them: a new one shows here.
    let added: Vec<&str> = route
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("env[") && l.contains(" = ") || l.contains("env.LUCID_"))
        .collect();
    assert_eq!(
        added,
        [
            "env[k] = v;",
            "env[CHANNEL_ENV] = key;",
            "env.LUCID_INTERJECT_TARGET = clientId;",
            "if (endpoint) env[ENDPOINT_ENV] = endpoint;",
        ]
    );
    sent.push(constant("harness/omp/engine_channel.ts", "CHANNEL_ENV"));
    sent.push("LUCID_INTERJECT_TARGET".to_owned());
    sent.push(constant("harness/omp/engine_endpoint.ts", "ENDPOINT_ENV"));
    assert_eq!(sent, REPLY_NAMES);

    let vars: serde_json::Map<String, Value> =
        sent.iter().map(|n| (n.clone(), json!("x"))).collect();
    let engine = Fake::fixed(
        200,
        &json!({ "clientId": "cli-abc123", "env": vars, "capabilities": {} }),
    );
    let (attached, err) = attach(Some(&engine.discovery("ui-token")), &|| Ok(None));
    assert_eq!(attached.expect("taken").env.len(), sent.len(), "{err}");
}

// ---- the TypeScript's answers for the same replies ----

fn golden() -> Value {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/lucid-cli/engine.json"
    );
    serde_json::from_str(&std::fs::read_to_string(file).expect("engine.json")).expect("JSON")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is a list"))
}

fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("a list")
        .iter()
        .map(|t| t.as_str().expect("text").to_owned())
        .collect()
}

fn text_map(v: &Value) -> Env {
    v.as_object()
        .expect("an object")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("text").to_owned()))
        .collect()
}

// The three tests below put the exporter's cases through the TypeScript rule (its answers are in
// engine.json) and through the rule here. A case in which this program allows what the TypeScript
// refuses is "looser" and fails the test. A case in which it refuses what the TypeScript allows is
// "stricter" and has to be one of the kinds named in the test. Every other case has to give the same.

/// Fails when a case is looser, or when the stricter cases are not exactly `allowed`.
fn judge(what: &str, looser: &[String], stricter: &[String], allowed: &[&str]) {
    assert!(
        looser.is_empty(),
        "{what}: looser={} {looser:?}",
        looser.len()
    );
    assert_eq!(stricter, allowed, "{what}: the stricter cases");
}

#[test]
fn no_reply_is_taken_that_the_typescript_refuses() {
    let golden = golden();
    let cases = list(&golden, "attach");
    assert_eq!(cases.len(), 40, "the cases of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let status = u16::try_from(case["status"].as_u64().expect("status")).expect("status");
        let roots = ["/root".to_owned()];
        let (attached, err) = if status == 0 {
            try_attach(&roots, None, &|| Ok(None))
        } else {
            let engine = Fake::fixed(status, &case["reply"]);
            try_attach(&roots, Some(&engine.discovery("ui-token")), &|| Ok(None))
        };
        // A session that does not start is stricter, whatever the TypeScript does.
        let Ok(attached) = attached else {
            stricter.push(name.to_owned());
            continue;
        };
        match (&attached, &case["attached"]) {
            // Refused by both: with the same line.
            (None, Value::Null) => {
                assert_eq!(err, case["stderr"].as_str().expect("stderr"), "{name}");
            }
            // An attach the TypeScript does not make, or a session without what its session has.
            (Some(_), Value::Null) | (None, _) => looser.push(name.to_owned()),
            (Some(got), want) => {
                let allowed = text_map(&want["env"]);
                // A variable the TypeScript does not hand to the session, or a window it does not see.
                let more = got.env.iter().any(|(k, v)| allowed.get(k) != Some(v));
                let window = got.capabilities.window && want["secretNotice"].is_null();
                if more || window {
                    looser.push(name.to_owned());
                    continue;
                }
                assert_eq!(err, "", "{name}");
                let sent: Env = allowed
                    .iter()
                    .filter(|(k, _)| {
                        let older = OLDER_REPLY_NAMES.contains(&k.as_str());
                        older || REPLY_NAMES.contains(&k.as_str())
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                assert_eq!(got.env, sent, "{name}");
                if sent != allowed {
                    stricter.push(name.to_owned());
                }
                assert_eq!(got.notices, texts(&want["notices"]), "{name}");
                assert_eq!(
                    got.secret_notice.as_deref(),
                    want["secretNotice"].as_str(),
                    "{name}"
                );
            }
        }
    }
    // Two stricter kinds: a variable the route does not send is left out (the first three), and
    // capabilities that are a list and not an object stop the session's start.
    judge(
        "attach",
        &looser,
        &stricter,
        &[
            "the scanner's folder",
            "a variable the route drops",
            "a variable named by the prefix alone",
            "capabilities as a list",
            "the web read address beside capabilities as a list",
        ],
    );
}

#[test]
fn no_engine_is_rooted_where_the_typescript_roots_none() {
    let golden = golden();
    let cases = list(&golden, "roots");
    assert_eq!(cases.len(), 20, "the cases of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for case in cases {
        let vars = text_map(&case["env"]);
        let (platform, home) = (
            case["platform"].as_str().expect("platform"),
            case["home"].as_str().expect("home"),
        );
        let present = texts(&case["present"]);
        let exists = |p: &str| present.iter().any(|x| x == p);
        let names = |_: &str| texts(&case["names"]);
        let relative = relative_value(&vars, platform, home);
        let root = data_root(&vars, platform, home, &exists);
        let dirs = discovery_dirs(&vars, platform, home, &exists, &names);
        let theirs = texts(&case["dirs"]);
        if relative.is_some() {
            // Fewer folders than the TypeScript searches, and none it does not.
            if !dirs.iter().all(|d| theirs.contains(d)) {
                looser.push(case.to_string());
            }
            assert!(root.is_none_or(|r| case["root"] == r.as_str()), "{case}");
        } else {
            assert_eq!(root.as_deref(), case["root"].as_str(), "{case}");
            assert_eq!(dirs, theirs, "{case}");
        }
        // The data root of an engine this program starts: none means no engine is started.
        let root = engine_data_root(&vars, platform, home, &exists);
        match (root.as_deref(), case["engineRoot"].as_str()) {
            (Some(_), None) => looser.push(case.to_string()),
            (None, Some(_)) => {
                stricter.push(relative.map_or_else(|| case.to_string(), str::to_owned));
            }
            (got, want) => assert_eq!(got, want, "{case}"),
        }
    }
    // The one stricter kind: a value without a full path, where the TypeScript starts an engine all the same.
    judge(
        "the data root of a started engine",
        &looser,
        &stricter,
        &["XDG_CONFIG_HOME", "LUCID_DATA_ROOT", "the home folder"],
    );
}

/// Put the engine of one raw row through the search and the attach: whether the session is attached, and
/// whether it is refused where the TypeScript gets no engine at all.
fn start_of_session(
    row: &Value,
    found: &EngineDiscovery,
    looser: &mut Vec<String>,
) -> (bool, bool) {
    let name = row["name"].as_str().expect("name");
    let (tried, _) = try_attach(&["/root".to_owned()], Some(found), &|| Ok(None));
    // No engine-backed tools where the TypeScript has them: only a start that is refused will do.
    if matches!(tried, Ok(None)) && row["attached"] == true {
        looser.push(format!("{name}: unattached"));
    }
    let root = Scratch::new();
    write_discovery(&discovery_path(&root.0, found.record.port), found).expect("write");
    let searched = find_engine(&root.dir());
    if matches!(searched, Ok(None)) && row["health"] == true {
        looser.push(format!("{name}: not found"));
    }
    let refused = (tried.is_err() && row["attached"] == false)
        || (searched.is_err() && row["health"] == false);
    (matches!(tried, Ok(Some(_))), refused)
}

#[test]
fn no_raw_reply_counts_that_bun_refuses() {
    let golden = golden();
    let rows = list(&golden, "raw");
    assert_eq!(rows.len(), 54, "the rows of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for row in rows {
        let name = row["name"].as_str().expect("name");
        let bytes: Vec<u8> = row["reply"]
            .as_str()
            .expect("reply")
            .chars()
            .map(|c| u8::try_from(c).expect("one byte a character"))
            .collect();
        let engine = Fake::serve(move |_| bytes.clone());
        let found = engine.discovery("ui-token");
        let health = verify_discovery(&found.record);
        let (attached, mut refused) = start_of_session(row, &found, &mut looser);
        let wake_engine = |_: &Env| {
            Ok(Some(WakeEngine {
                engine: Engine::new(engine.port, "t"),
                stop: None,
            }))
        };
        let code = job::run(
            &["wake", "job_a"],
            &env(&[]),
            &mut Deps {
                attach: &wake_engine,
                nonce: &|_| Some(json!("N")),
                sleep: &|_| {},
                now: &|| 0.0,
                out: &mut |_| {},
            },
            &mut Vec::new(),
        );
        for (what, here) in [
            ("health", health),
            ("attached", attached),
            ("woken", code == 0),
        ] {
            let there = row[what].as_bool().expect(what);
            if here && !there {
                looser.push(format!("{name}: {what}"));
            }
            refused |= there && !here;
        }
        if refused {
            stricter.push(name.to_owned());
        }
    }
    // Stricter: a reply Bun takes and this program cannot read, and one that neither reads but that
    // this program cannot tell from the first sort, so the session does not start on it either.
    judge(
        "raw replies",
        &looser,
        &stricter,
        &[
            "status HTTP/1.x",
            "status 0200",
            "status +200",
            "status 2000",
            "status 101",
            "status 199",
            "a control byte in the reason",
            "a redirect to itself",
            "a gzip encoding over a plain body",
            "a br encoding over a plain body",
            "a deflate encoding over a plain body",
            "a zstd encoding over a plain body",
            "a header without a colon",
            "a space in a header name",
            "an empty header name",
            "a NUL in a header name",
            "a NUL in a header value",
            "a folded header",
            "a lone CR in a header",
            "two lengths that differ",
            "a length with a plus",
            "a body cut short",
            "a length given twice",
            "a redirect without a Location",
            "status 300",
            "status HTTP/1.2",
            "two spaces before the status",
            "lines that end in LF alone",
            "a 100 before the reply",
            "a chunked reply",
            "a transfer encoding that is identity",
            "an unknown content encoding",
            "more than 100 headers",
            "a head over 16 KiB",
            "a body that is not UTF-8",
            "a gzip reply",
            "an identity encoding given twice",
            "an empty content encoding",
            "a lone surrogate escape",
            "a number past a double",
            "nesting past 128",
            "a reply over 64 KiB",
            "the web read address in a chunked reply",
            "the web read address in a reply with lines that end in LF alone",
        ],
    );
}

/// Judge one session against what the TypeScript's gives (`attached` is its session's variables): the
/// stricter and the looser cases are listed by name.
fn compare(
    name: &str,
    tried: Tried,
    attached: &Value,
    looser: &mut Vec<String>,
    stricter: &mut Vec<String>,
) {
    let (tried, _) = tried;
    match tried {
        Err(why) => {
            assert!(why.ends_with("or start with --no-engine"), "{name}: {why}");
            stricter.push(name.to_owned());
        }
        Ok(None) if attached.is_null() => {}
        Ok(Some(got)) if !attached.is_null() => {
            if got.env != text_map(attached) {
                looser.push(format!("{name}: {:?}", got.env));
            }
        }
        Ok(got) => looser.push(format!("{name}: {got:?}")),
    }
}

/// An engine that answers each path of the attach route with its row's status and body; no body at
/// all where the row has none.
fn two_paths(current: Value, earlier: Value) -> Fake {
    Fake::serve(move |seen| {
        let row = if seen.path == "/api/cli/attach" {
            &current
        } else {
            &earlier
        };
        if row.is_null() {
            return Vec::new();
        }
        let body = row["reply"]
            .as_str()
            .map_or_else(|| row["reply"].to_string(), str::to_owned);
        let status = &row["status"];
        format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    })
}

#[test]
fn where_the_two_paths_differ_the_earlier_one_decides_as_in_the_typescript() {
    let golden = golden();
    let cases = list(&golden, "paths");
    assert_eq!(cases.len(), 12, "the cases of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let engine = two_paths(case["current"].clone(), case["earlier"].clone());
        let found = engine.discovery(UI);
        let tried = try_attach(&["/root".to_owned()], Some(&found), &|| Ok(None));
        compare(name, tried, &case["attached"], &mut looser, &mut stricter);
    }
    judge("paths", &looser, &stricter, &[]);
}

/// One engine of a data folder, as export.ts serves it.
fn folder_engine(kind: String, folder: usize) -> Fake {
    Fake::serve(move |seen| {
        let say = |status: &str, headers: &str, body: &str| {
            format!(
                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        };
        let health = json!({ "ok": true, "nonce": NONCE }).to_string();
        if seen.method == "POST" {
            if kind == "refusing" {
                return say("403 X", "", "no");
            }
            let undated = if kind == "undated" { ", undated" } else { "" };
            let env = json!({ "LUCID_WEB_READ_URL": format!("folder {folder}{undated}") });
            let reply = json!({ "clientId": "cli-abc123", "env": env, "capabilities": {} });
            return say("200 OK", "", &reply.to_string());
        }
        match kind.as_str() {
            "banner" | "reused banner" => b"SSH-2.0-OpenSSH_9.9\r\n".to_vec(),
            "gzip page" => gzip_page(),
            "braces reply" => say("200 OK", "", "{x}"),
            "slow redirects" => {
                std::thread::sleep(Duration::from_millis(1500));
                say("302 Found", "Location: /api/health\r\n", "")
            }
            "redirects" | "reused redirects" if seen.path == "/login" => {
                say("200 OK", "", "<html></html>")
            }
            "redirects" | "reused redirects" => say("302 Found", "Location: /login\r\n", ""),
            "redirects to the nonce" | "reused redirect to nonce" if seen.path != "/at" => {
                say("302 Found", "Location: /at\r\n", "")
            }
            _ => say("200 OK", "", &health),
        }
    })
}

/// A page sent in gzip, which nothing asked for.
fn gzip_page() -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(b"<html></html>").expect("encoded");
    let page = gzip.finish().expect("encoded");
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        page.len()
    );
    [head.into_bytes(), page].concat()
}

/// Read the request's first byte only and close: the reply goes out and the connection ends in a reset.
fn resetting_engine() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0_u8]);
            let health = json!({ "ok": true, "nonce": NONCE });
            let _ = write!(stream, "HTTP/1.1 200 OK\r\n\r\n{health}");
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    port
}

/// The number of a process that has ended.
fn ended_pid() -> u32 {
    let mut gone = Command::new("true").spawn().expect("true");
    let pid = gone.id();
    gone.wait().expect("ended");
    pid
}

/// Write the discovery file of the `at`-th newest engine of its folder, of one of export.ts's kinds.
fn folder_file(dir: &std::path::Path, kind: &str, at: usize, found: &EngineDiscovery) {
    let mut found = found.clone();
    let gone = [
        "unseen",
        "redirects",
        "redirects to the nonce",
        "reset",
        "banner",
        "gzip page",
        "braces reply",
        "slow redirects",
    ];
    if gone.contains(&kind) {
        found.record.pid = ended_pid();
    }
    found.record.started_at = format!("2026-01-0{}T00:00:00.000Z", 9 - at);
    if kind == "undated" {
        "~".clone_into(&mut found.record.started_at);
    }
    let file = discovery_path(dir, found.record.port);
    write_discovery(&file, &found).expect("write");
    let text = std::fs::read_to_string(&file).expect("read");
    let text = text.trim_end().strip_suffix('}').expect("an object");
    let more = match kind {
        "big number" => Some("1e999".to_owned()),
        "deep" => Some(format!("{}{}", "[".repeat(200), "]".repeat(200))),
        "long" => Some(format!("\"{}\"", "y".repeat(65536))),
        _ => None,
    };
    let mut text = more.map_or_else(|| format!("{text}}}"), |x| format!("{text},\"x\":{x}}}"));
    if kind == "wide pid" {
        let pid = format!("\"pid\": {}", found.record.pid);
        text = text.replace(&pid, "\"pid\": 4294967297");
    }
    if kind == "another version" {
        text = text.replace("\"v\": 1", "\"v\": 2");
    }
    if kind == "braces file" {
        "{x}".clone_into(&mut text);
    }
    std::fs::write(&file, text).expect("write");
}

#[test]
fn no_engine_of_a_later_folder_or_file_is_joined_past_one_that_the_typescript_joins() {
    let golden = golden();
    let cases = list(&golden, "folders");
    assert_eq!(cases.len(), 24, "the cases of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let began = std::time::Instant::now();
        let root = Scratch::new();
        let (mut roots, mut engines) = (Vec::new(), Vec::new());
        for (folder, files) in list(case, "folders").iter().enumerate() {
            let dir = root.0.join(folder.to_string());
            std::fs::create_dir_all(&dir).expect("folder");
            for (at, kind) in texts(files).into_iter().enumerate() {
                let engine = folder_engine(kind.clone(), folder);
                let mut found = engine.discovery(UI);
                if kind == "reset" {
                    found.record.port = resetting_engine();
                }
                folder_file(&dir, &kind, at, &found);
                engines.push(engine);
            }
            roots.push(dir.to_string_lossy().into_owned());
        }
        let mut err = String::new();
        let tried = attach_engine(
            &Attach {
                pid: std::process::id(),
                roots: &roots,
                find: &find_engine,
                start: &|| Ok(None),
            },
            &mut |s| err.push_str(s),
        );
        // A redirect that takes its time gets the health check's two seconds and no more.
        assert!(began.elapsed() < Duration::from_secs(15), "{name}");
        compare(
            name,
            (tried, err),
            &case["attached"],
            &mut looser,
            &mut stricter,
        );
    }
    // One stricter kind: a sign of an engine that is not joined stops the session, where the
    // TypeScript attaches to it or to a later one, or goes on without.
    judge(
        "folders",
        &looser,
        &stricter,
        &[
            "an unseen engine before a visible one",
            "an unseen engine newer than a visible one",
            "a process number past 32 bits",
            "a number past a double in the file",
            "nesting past 128 in the file",
            "a file over 64 KiB",
            "a gone process whose redirect leads to the nonce",
            "a gone process whose reply ends in a reset",
            "a start time that is no ISO time",
        ],
    );
}

/// Programs that are no engine, each by what it answers to any request.
fn other_programs() -> Vec<(&'static str, Vec<u8>)> {
    let page = |status: &str, headers: &str, body: &str| {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    let tls = vec![0x15, 0x03, 0x01, 0x00, 0x02, 0x02, 0x16];
    vec![
        ("a web page", page("200 OK", "", "<html></html>")),
        (
            "a redirect to a login",
            page("302 Found", "Location: /login\r\n", ""),
        ),
        ("a page in gzip", gzip_page()),
        ("braces that are no JSON", page("200 OK", "", "{x}")),
        ("a TLS server", tls),
        ("ssh", b"SSH-2.0-OpenSSH_9.9\r\n".to_vec()),
        ("redis", b"-ERR unknown command 'GET'\r\n\r\n".to_vec()),
        ("smtp", b"220 mail ESMTP\r\n500 bad\r\n".to_vec()),
    ]
}

#[test]
fn an_ordinary_leftover_does_not_stop_a_start() {
    let found = |dir: &Scratch| find_engine(&dir.dir()).map(|engine| engine.map(|d| d.record.port));
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    let free_port = free.local_addr().expect("address").port();
    drop(free);
    let mut programs = vec![("a free port", None)];
    programs.extend(
        other_programs()
            .into_iter()
            .map(|(name, reply)| (name, Some(Fake::serve(move |_| reply.clone())))),
    );
    for (name, program) in &programs {
        for pid in [ended_pid(), std::process::id()] {
            let dir = Scratch::new();
            let mut left = Fake::fixed(200, &json!({})).discovery("t");
            left.record.port = program.as_ref().map_or(free_port, |p| p.port);
            left.record.pid = pid;
            write_discovery(&discovery_path(&dir.0, left.record.port), &left).expect("write");
            assert_eq!(found(&dir), Ok(None), "{name}, process {pid}");
        }
    }
    for (name, text) in [
        ("an empty file", String::new()),
        ("a cut file", "{\"v\":1,\"port\":1,\"token\":\"t".to_owned()),
        ("a zeroed file", "\0".repeat(200)),
        ("braces", "{x}".to_owned()),
        (
            "a huge number and no token",
            "{\"port\":1,\"x\":1e999}".to_owned(),
        ),
    ] {
        let dir = Scratch::new();
        std::fs::write(dir.path("engine-discovery-1.json"), text).expect("write");
        assert_eq!(found(&dir), Ok(None), "{name}");
    }
}

#[test]
fn a_session_that_cannot_start_an_engine_does_not_start() {
    let root = Scratch::new();
    for bun in ["bun".to_owned(), root.path("no-bun")] {
        let env = env(&[("HOME", &root.dir()), ("LUCID_BUN_BIN", &bun)]);
        let why =
            attach_here(&env, &root.dir(), &root.path("repo"), &mut |_| {}).expect_err("refused");
        assert!(why.contains("LUCID_BUN_BIN"), "{why}");
        assert!(why.ends_with("or start with --no-engine"), "{why}");
    }
}

#[test]
fn a_file_this_program_does_not_judge_stops_the_start_only_beside_an_http_answer() {
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a loopback port");
    let free_port = free.local_addr().expect("address").port();
    drop(free);
    let ssh = Fake::serve(|_| b"SSH-2.0-OpenSSH_9.9\r\n".to_vec());
    let web = Fake::fixed(404, &json!({}));
    for kind in ["undated", "long", "wide pid", "big number", "deep"] {
        for (port, refused) in [(free_port, false), (ssh.port, false), (web.port, true)] {
            let dir = Scratch::new();
            let mut left = web.discovery(UI);
            left.record.port = port;
            folder_file(&dir.0, kind, 0, &left);
            let found = find_engine(&dir.dir());
            assert_eq!(found.is_err(), refused, "{kind} on port {port}");
            assert!(
                discovery_path(&dir.0, port).exists(),
                "{kind} is left alone"
            );
        }
    }
}

/// What a session gets whose own engine exits at once, on the Bun that `env` and the install `repo` give.
fn session_beside_an_exiting_bun(root: &Scratch, env: &Env) -> (Result<bool, String>, String) {
    let repo = root.path("install/repo");
    std::fs::create_dir_all(&repo).expect("repo");
    let mut err = String::new();
    let attached = attach_here(env, &root.path("home"), &repo, &mut |s| err.push_str(s));
    (attached.map(|a| a.is_some()), err)
}

/// `true` where both Linux and macOS have it.
const TRUE: &str = "/usr/bin/true";

/// A link to a program that exits and runs no engine, under the name of a Bun.
fn exiting_bun(root: &Scratch, folder: &str) -> String {
    std::fs::create_dir_all(root.path(folder)).expect("folder");
    let bun = root.path(&format!("{folder}/bun"));
    std::os::unix::fs::symlink(TRUE, &bun).expect("link");
    bun
}

#[test]
fn an_own_engine_that_exits_on_a_named_bun_or_one_from_path_ends_the_session() {
    let root = Scratch::new();
    exiting_bun(&root, "bin");
    for (name, value) in [
        ("LUCID_BUN_BIN", TRUE.to_owned()),
        ("PATH", root.path("bin")),
    ] {
        let env = env(&[("HOME", &root.path("home")), (name, &value)]);
        let (attached, err) = session_beside_an_exiting_bun(&root, &env);
        let why = attached.expect_err(name);
        assert!(why.contains("the headless engine exited (code 0)"), "{why}");
        assert!(why.contains("set LUCID_BUN_BIN"), "{why}");
        assert!(why.ends_with("or start with --no-engine"), "{why}");
        assert_eq!(err, "");
    }
}

// This test program does not lie in `<repo>/bin`, so it runs as a checkout, and there the TypeScript starts its
// engine on the Bun it runs on itself.
#[test]
fn an_own_engine_that_exits_on_the_bun_beside_a_checkout_ends_the_session() {
    let root = Scratch::new();
    exiting_bun(&root, "install/runtimes");
    let env = env(&[("HOME", &root.path("home"))]);
    let (attached, _) = session_beside_an_exiting_bun(&root, &env);
    let why = attached.expect_err("the session does not start");
    assert!(why.contains("the headless engine exited (code 0)"), "{why}");
}

#[test]
fn a_discovery_file_too_long_to_look_through_stops_the_start() {
    let web = Fake::fixed(404, &json!({}));
    let dir = Scratch::new();
    let path = discovery_path(&dir.0, web.port);
    write_discovery(&path, &web.discovery(UI)).expect("write");
    let mut text = std::fs::read(&path).expect("read");
    text.resize(4 * 1024 * 1024 + 1, b' ');
    std::fs::write(&path, text).expect("write");
    let why = find_engine(&dir.dir()).expect_err("a sign of an engine");
    assert!(why.contains(&path.display().to_string()), "{why}");
}

#[test]
fn a_health_check_that_times_out_once_is_judged_by_its_second_answer() {
    let asked = AtomicU32::new(0);
    let engine = Fake::new(move |_| {
        if asked.fetch_add(1, Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(2500));
        }
        (200, json!({ "ok": true, "nonce": NONCE }).to_string())
    });
    let root = Scratch::new();
    let found = engine.discovery(UI);
    write_discovery(&discovery_path(&root.0, engine.port), &found).expect("write");
    assert_eq!(proven(&root).expect("the engine").token, UI);
}

#[test]
fn a_folder_variable_without_a_full_path_stops_the_session() {
    // macOS has no app data variable: its app data folder is under the home folder.
    let app_data = (!cfg!(target_os = "macos")).then_some("XDG_CONFIG_HOME");
    for name in std::iter::once("LUCID_DATA_ROOT").chain(app_data) {
        let root = Scratch::new();
        let env = env(&[(name, "data")]);
        let mut err = String::new();
        let attached = lucid_cli::attach::attach_here(
            &env,
            &root.path("home"),
            &root.path("repo"),
            &mut |s| err.push_str(s),
        );
        let why = attached.expect_err("the session does not start");
        assert!(why.contains(&format!("{name} has no full path")), "{why}");
        assert!(why.ends_with("or start with --no-engine"), "{why}");
        assert_eq!(err, "");
    }
}

#[test]
fn the_usage_and_the_arguments_are_the_typescripts() {
    let golden = golden();
    assert_eq!(HELP, golden["jobHelp"].as_str().expect("help"));
    let cases = list(&golden, "jobArgv");
    assert_eq!(cases.len(), 10, "the cases of the exporter");
    for case in cases {
        let got = parse_argv(&texts(&case["argv"]));
        let got = got.map(|a| json!({ "id": a.id, "trigger": a.trigger }));
        assert_eq!(got.unwrap_or(Value::Null), case["parsed"], "{case}");
    }
}

// ---- the started engine: harness/launcher/tui_attach.ts spawnHeadless ----

fn shell(script: &str, cwd: &Scratch) -> SpawnPlan {
    SpawnPlan {
        shipped: true,
        spawn: EngineSpawn {
            cmd: "/bin/sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            compiled: true,
        },
        cwd: cwd.dir(),
    }
}

#[test]
fn a_started_engine_is_taken_once_its_own_discovery_file_is_there() {
    let root = Scratch::new();
    let health = Fake::fixed(200, &json!({ "ok": true, "nonce": NONCE }));
    // A newer file in the same folder whose engine does not prove itself is passed over.
    let mut other = health.discovery("another");
    other.record.nonce = "another".to_owned();
    other.record.started_at = "2027-01-01T00:00:00.000Z".to_owned();
    // The engine: publishes its discovery file, writes down how it was started, and stays for a while.
    let script = format!(
        concat!(
            "sleep 0.4; umask 077; ",
            "printf '{{\"v\":1,\"pid\":%s,\"port\":{port},\"nonce\":\"{nonce}\",\"version\":\"t\",\"flavor\":\"lucid\",",
            "\"startedAt\":\"2026-06-01T00:00:00.000Z\",\"token\":\"{token}\"}}' $$ > \"$LUCID_DATA_ROOT/engine-discovery-{port}.json\"; ",
            "printf '%s %s %s %s' \"$PORT\" \"$LUCID_CLI_SPAWNED\" \"$LUCID_TUI_SPAWNED\" \"$(pwd -P)\" > \"$LUCID_DATA_ROOT/started\"; ",
            "exec sleep 10"
        ),
        port = health.port,
        nonce = NONCE,
        token = UI
    );
    let other_file = discovery_path(&root.0, 1);
    write_discovery(&other_file, &other).expect("the other engine's file");
    let vars = headless_env(
        &env(&[("PATH", "/usr/bin:/bin"), ("PORT", "5319")]),
        Some(&root.dir()),
    );
    let mut attached = start_headless(
        &shell(&script, &root),
        &vars,
        &root.dir(),
        Duration::from_secs(20),
    )
    .expect("the engine came up");
    let mut child = attached.child.take().expect("the started process");
    assert!(attached.spawned);
    assert_eq!(attached.engine.record.pid, child.id());
    assert_eq!(attached.engine.token, UI);
    let started = std::fs::read_to_string(root.path("started")).expect("what the engine wrote");
    let folder = root.0.canonicalize().expect("folder");
    assert_eq!(started, format!("0 1 1 {}", folder.display()));
    child.kill().expect("end the process of this test");
    let _ = child.wait();
}

#[test]
fn a_started_engine_that_ends_gives_its_exit_code_and_its_last_line() {
    let root = Scratch::new();
    let script = "echo starting >&2; echo '  port 5319 is busy  ' >&2; echo >&2; exit 48";
    let vars = headless_env(&env(&[("PATH", "/usr/bin:/bin")]), Some(&root.dir()));
    let why = start_headless(
        &shell(script, &root),
        &vars,
        &root.dir(),
        Duration::from_secs(20),
    )
    .expect_err("the engine ended");
    assert_eq!(
        why,
        "the headless engine exited (code 48): port 5319 is busy"
    );
}

#[test]
fn the_last_line_of_an_ended_engine_is_read_even_when_it_arrives_after_the_exit() {
    let root = Scratch::new();
    // A process the engine started writes after the engine has ended.
    let script = "(sleep 0.35; echo late >&2) & exit 48";
    let vars = headless_env(&env(&[("PATH", "/usr/bin:/bin")]), Some(&root.dir()));
    let why = start_headless(
        &shell(script, &root),
        &vars,
        &root.dir(),
        Duration::from_secs(20),
    )
    .expect_err("the engine ended");
    assert_eq!(why, "the headless engine exited (code 48): late");
}

#[test]
fn a_started_engine_gets_no_bun_options() {
    let root = Scratch::new();
    let vars = headless_env(
        &env(&[("PATH", "/usr/bin:/bin"), ("BUN_OPTIONS", "--preload x")]),
        Some(&root.dir()),
    );
    let why = start_headless(
        &shell("echo \"[$BUN_OPTIONS]\" >&2; exit 3", &root),
        &vars,
        &root.dir(),
        Duration::from_secs(20),
    )
    .expect_err("the engine ended");
    assert_eq!(why, "the headless engine exited (code 3): []");
}

#[test]
fn a_started_engine_that_does_not_come_up_in_time_is_ended() {
    let root = Scratch::new();
    let script = "trap 'echo x > ended; exit 0' TERM; echo waiting >&2; i=0; while [ $i -lt 200 ]; do sleep 0.05; i=$((i+1)); done";
    let vars = headless_env(&env(&[("PATH", "/usr/bin:/bin")]), Some(&root.dir()));
    let why = start_headless(
        &shell(script, &root),
        &vars,
        &root.dir(),
        Duration::from_secs(1),
    )
    .expect_err("the engine did not come up");
    assert_eq!(
        why,
        "the headless engine did not come up within 1 s: waiting"
    );
    assert!(appears(&root.path("ended")), "the engine was not ended");
}

#[test]
fn a_program_that_cannot_be_started_says_so() {
    let root = Scratch::new();
    let mut plan = shell("", &root);
    plan.spawn.cmd = root.path("no-such-engine");
    let why = start_headless(&plan, &Env::new(), &root.dir(), Duration::from_secs(1))
        .expect_err("nothing to start");
    assert!(
        why.starts_with("the headless engine did not start: "),
        "{why}"
    );
}

// ---- finding an engine: harness/launcher/hub_tui.ts findEngine ----

fn proven(root: &Scratch) -> Option<EngineDiscovery> {
    find_engine(&root.dir()).expect("an engine may be started")
}

#[test]
fn an_engine_is_found_only_when_it_proves_itself_and_a_dead_ones_file_is_removed() {
    let root = Scratch::new();
    let health = Fake::new(|seen| match seen.path.as_str() {
        "/api/health" => (200, json!({ "ok": true, "nonce": NONCE }).to_string()),
        _ => (404, String::new()),
    });
    assert!(
        matches!(find_engine(&root.dir()), Ok(None)),
        "an empty folder"
    );
    let live = health.discovery(UI);
    let live_file = discovery_path(&root.0, live.record.port);
    write_discovery(&live_file, &live).expect("write");
    let found = proven(&root).expect("the engine answers with its nonce");
    assert_eq!((found.record.port, found.token.as_str()), (health.port, UI));

    // A newer file whose engine answers with another nonce, and whose process is gone: not found, removed.
    let mut gone = Command::new("true").spawn().expect("true");
    let pid = gone.id();
    gone.wait().expect("ended");
    let mut dead = health.discovery("dead");
    dead.record.nonce = "another".to_owned();
    dead.record.pid = pid;
    dead.record.started_at = "2027-01-01T00:00:00.000Z".to_owned();
    let dead_file = discovery_path(&root.0, 2);
    write_discovery(&dead_file, &dead).expect("write");
    let found = proven(&root).expect("the proven engine");
    assert_eq!(found.token, UI);
    assert!(!dead_file.exists(), "the dead engine's file stays");
    assert!(live_file.exists());

    // The same with a process that runs: its file stays.
    dead.record.pid = std::process::id();
    write_discovery(&dead_file, &dead).expect("write");
    assert_eq!(proven(&root).expect("the proven engine").token, UI);
    assert!(dead_file.exists(), "a running engine's file was removed");
}

#[test]
fn a_dead_process_number_is_not_trusted_on_the_health_answer_alone() {
    let root = Scratch::new();
    // It answers with the record's nonce: an engine in another process namespace, or anyone who read it.
    let other = Fake::fixed(200, &json!({ "ok": true, "nonce": NONCE }));
    let mut gone = Command::new("true").spawn().expect("true");
    let pid = gone.id();
    gone.wait().expect("ended");
    let mut dead = other.discovery(UI);
    dead.record.pid = pid;
    let file = discovery_path(&root.0, dead.record.port);
    write_discovery(&file, &dead).expect("write");
    assert!(
        find_engine(&root.dir()).is_err(),
        "a dead process number was trusted, or a second engine may start"
    );
    assert!(file.exists(), "a file whose engine answers was removed");
    let seen = other.seen();
    assert!(
        seen.iter()
            .all(|s| s.path == "/api/health" && s.header("x-lucid-token").is_none()),
        "more than the health check went out: {seen:?}"
    );
}

/// The desktop app's data folder in `root`, whose home folder is `root/home`: on Linux under the
/// `XDG_CONFIG_HOME` of these tests, `root/config`; macOS has it under the home folder.
fn app_folder(root: &Scratch) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        "home/Library/Application Support"
    } else {
        "config"
    };
    root.0.join(base).join(lucid_cli::data_root::IDE_USER_DATA)
}

/// The token folder of the data folder `data` under `home`, made as an engine makes it.
fn token_folder(data: &Path, home: &str) -> PathBuf {
    let data = data.to_string_lossy();
    prepare_discovery_dir(Some(&data), Path::new(home)).expect("token folder")
}

/// A scratch folder with the desktop app's data folder and the home folder `home`, and a made-up checkout
/// `repo` in which starting an engine leaves the file `repo/started`.
fn startable() -> (Scratch, Env, String) {
    let root = Scratch::new();
    std::fs::create_dir_all(app_folder(&root)).expect("app data");
    std::fs::create_dir_all(root.0.join("home")).expect("home");
    // As Bun, `/bin/sh` runs the file `run` of the repo.
    std::fs::create_dir_all(root.0.join("repo")).expect("repo");
    std::fs::write(root.0.join("repo/run"), "echo x > started\n").expect("run");
    let env = env(&[
        ("XDG_CONFIG_HOME", &root.path("config")),
        ("LUCID_BUN_BIN", "/bin/sh"),
    ]);
    let repo = root.path("repo");
    (root, env, repo)
}

/// A token file of the app's engine that names a dead process number while the engine still answers, and
/// the checkout of [`startable`].
fn unseen_engine() -> (Scratch, Fake, Env, String) {
    let (root, env, repo) = startable();
    let other = Fake::fixed(200, &json!({ "ok": true, "nonce": NONCE }));
    let mut gone = Command::new("true").spawn().expect("true");
    let mut unseen = other.discovery(UI);
    unseen.record.pid = gone.id();
    gone.wait().expect("ended");
    let folder = token_folder(&app_folder(&root), &root.path("home"));
    write_discovery(&discovery_path(&folder, unseen.record.port), &unseen).expect("write");
    (root, other, env, repo)
}

/// A running engine that answers the health check, the attach and a wake.
fn running_engine() -> Fake {
    Fake::new(|seen| match seen.path.as_str() {
        "/api/health" => (200, json!({ "ok": true, "nonce": NONCE }).to_string()),
        "/api/cli/attach" => (200, attach_reply(Kind::Headless).to_string()),
        _ => (200, json!({ "ok": true }).to_string()),
    })
}

/// Publish `engine` in the folder `dir`.
fn publish(dir: &Path, engine: &Fake) {
    write_discovery(&discovery_path(dir, engine.port), &engine.discovery(UI)).expect("write");
}

#[test]
fn a_token_file_in_a_data_folder_is_neither_joined_nor_asked_and_one_in_its_token_folder_is() {
    let (root, env, repo) = startable();
    let home = root.path("home");
    let omp = root.0.join("home/.omp");
    std::fs::create_dir_all(&omp).expect("folder");
    let (in_app, in_omp) = (running_engine(), running_engine());
    publish(&app_folder(&root), &in_app);
    publish(&omp, &in_omp);
    let started = root.0.join("repo/started");

    let attached = attach_here(&env, &home, &repo, &mut |_| {});
    let why = attached.expect_err("an own engine that ends at once");
    assert!(why.contains("the headless engine exited (code 0)"), "{why}");
    assert!(started.exists(), "no own engine was started");
    std::fs::remove_file(&started).expect("removed");

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = job::run_here(&["wake", "j1"], &env, &home, &repo, &mut out, &mut err);
    assert_eq!(code, 1, "{}", String::from_utf8_lossy(&out));
    assert!(started.exists(), "no own engine was started");
    std::fs::remove_file(&started).expect("removed");
    for engine in [&in_app, &in_omp] {
        assert_eq!(engine.seen().len(), 0, "{:?}", engine.seen());
    }

    publish(&token_folder(&app_folder(&root), &home), &in_app);
    let attached = attach_here(&env, &home, &repo, &mut |_| {});
    assert!(attached.expect("the session may start").is_some());
    let code = job::run_here(&["wake", "j1"], &env, &home, &repo, &mut out, &mut err);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out));
    let posts: Vec<String> = in_app.calls("POST").into_iter().map(|s| s.path).collect();
    assert_eq!(posts, ["/api/cli/attach", "/api/jobs/j1/wake"]);
    assert!(!started.exists(), "an engine was started");
}

#[test]
fn the_data_folders_are_searched_in_their_order_each_in_its_token_folder() {
    let (root, env, repo) = startable();
    let home = root.path("home");
    let app = app_folder(&root);
    let instance = app.with_file_name(format!("{}-5400", lucid_cli::data_root::IDE_USER_DATA));
    let omp = root.0.join("home/.omp");
    let (of_app, of_instance, of_omp) = (running_engine(), running_engine(), running_engine());
    let joined = || {
        let attached = attach_here(&env, &home, &repo, &mut |_| {});
        assert!(attached.expect("the session may start").is_some());
    };

    publish(&token_folder(&omp, &home), &of_omp);
    publish(&token_folder(&instance, &home), &of_instance);
    joined();
    assert_eq!(of_instance.calls("POST").len(), 1);
    assert_eq!(of_omp.seen().len(), 0, "{:?}", of_omp.seen());

    publish(&token_folder(&app, &home), &of_app);
    joined();
    assert_eq!(of_app.calls("POST").len(), 1);
    assert_eq!(of_instance.calls("POST").len(), 1);
    assert!(
        !root.0.join("repo/started").exists(),
        "an engine was started"
    );
}

#[test]
fn where_no_engine_could_publish_its_file_none_is_started_and_one_line_names_the_folder() {
    use std::os::unix::fs::PermissionsExt as _;
    for blocked in ["a file", "read-only"] {
        let (root, env, repo) = startable();
        let home = root.path("home");
        let folder = root.0.join("home/.lucid-engine");
        let mode = |mode| std::fs::Permissions::from_mode(mode);
        if blocked == "a file" {
            std::fs::write(&folder, "").expect("file");
        } else {
            std::fs::create_dir(&folder).expect("folder");
            std::fs::set_permissions(&folder, mode(0o500)).expect("mode");
        }
        let began = Instant::now();

        let mut err = String::new();
        let attached = attach_here(&env, &home, &repo, &mut |s| err.push_str(s));
        let attached = attached.expect("the session may start");
        assert!(attached.is_none(), "{blocked}: {attached:?}");
        assert_eq!(err.lines().count(), 1, "{blocked}: {err}");
        assert!(err.starts_with(UNAVAILABLE), "{blocked}: {err}");
        assert!(err.ends_with(WITHOUT), "{blocked}: {err}");
        assert!(
            err.contains(&folder.display().to_string()),
            "{blocked}: {err}"
        );

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = job::run_here(&["wake", "j1"], &env, &home, &repo, &mut out, &mut err);
        let out = String::from_utf8_lossy(&out);
        assert_eq!(code, 1, "{blocked}: {out}");
        let answer: Value = serde_json::from_str(&out).expect("one JSON line");
        let error = answer["error"].as_str().expect("an error");
        assert_eq!(answer["ok"], json!(false), "{blocked}: {out}");
        let named = folder.display().to_string();
        if blocked == "a file" {
            let why = format!("no engine: {named} is not a folder; remove it");
            assert_eq!(error, why);
        } else {
            assert!(error.starts_with("no engine: cannot "), "{out}");
            assert!(error.contains(&named), "{out}");
        }

        assert!(began.elapsed() < Duration::from_secs(1), "{blocked}");
        assert!(!root.0.join("repo/started").exists(), "{blocked}: started");
        if blocked == "read-only" {
            std::fs::set_permissions(&folder, mode(0o700)).expect("mode");
        }
    }
}

#[test]
fn an_answering_engine_with_an_unseen_process_gets_no_second_engine_for_a_session() {
    let (root, other, env, repo) = unseen_engine();
    let mut err = String::new();
    let attached = lucid_cli::attach::attach_here(&env, &root.path("home"), &repo, &mut |s| {
        err.push_str(s);
    });
    let why = attached.expect_err("the session does not start");
    assert!(
        !root.0.join("repo/started").exists(),
        "an engine was started"
    );
    assert!(why.contains("not visible here"), "{why}");
    assert!(why.contains("or remove /"), "{why}");
    assert!(why.ends_with("or start with --no-engine"), "{why}");
    assert_eq!(err, "");
    let seen = other.seen();
    assert!(seen.iter().all(|s| s.path == "/api/health"), "{seen:?}");
}

#[test]
fn an_answering_engine_with_an_unseen_process_gets_no_second_engine_for_a_wake() {
    let (root, other, env, repo) = unseen_engine();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = job::run_here(
        &["wake", "j1"],
        &env,
        &root.path("home"),
        &repo,
        &mut out,
        &mut err,
    );
    let out = String::from_utf8_lossy(&out);
    assert!(
        !root.0.join("repo/started").exists(),
        "an engine was started"
    );
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("not visible here"), "{out}");
    let seen = other.seen();
    assert!(seen.iter().all(|s| s.path == "/api/health"), "{seen:?}");
}

#[test]
fn no_own_engine_is_started_beside_an_unseen_one_when_the_found_one_has_no_route() {
    let (root, _other, _, _) = unseen_engine();
    let folder = token_folder(&app_folder(&root), &root.path("home"));
    let foreign = Fake::new(|_| (404, "not found".to_owned()));
    let start = || panic!("an engine was started");
    let roots = [folder.to_string_lossy().into_owned()];
    let (attached, _) = try_attach(&roots, Some(&foreign.discovery(UI)), &start);
    let why = attached.expect_err("the session does not start");
    assert!(why.contains("not visible here"), "{why}");
}

#[test]
fn a_reply_only_this_program_refuses_stops_the_start_and_names_the_discovery_file() {
    let mut reply = attach_reply(Kind::Headless);
    reply["capabilities"] = json!([]);
    let engine = Fake::fixed(200, &reply);
    let found = engine.discovery(UI);
    let root = Scratch::new();
    let file = discovery_path(&root.0, engine.port);
    write_discovery(&file, &found).expect("write");
    let (attached, err) = try_attach(&[root.dir()], Some(&found), &no_start);
    let why = attached.expect_err("the session does not start");
    assert!(why.contains("capabilities as a list"), "{why}");
    assert!(why.contains(&format!("remove {}", file.display())), "{why}");
    assert!(why.ends_with("or start with --no-engine"), "{why}");
    assert_eq!(err, "");
}

#[test]
fn a_started_engine_whose_health_reply_is_refused_is_ended_and_nothing_starts() {
    let root = Scratch::new();
    let engine = Fake::serve(|_| {
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n".to_vec()
    });
    let app = app_folder(&root);
    std::fs::create_dir_all(&app).expect("app data");
    std::fs::create_dir_all(root.0.join("repo")).expect("repo");
    std::fs::create_dir_all(root.0.join("home")).expect("home");
    let folder = token_folder(&app, &root.path("home"));
    let mut record = engine.discovery(UI);
    record.record.pid = 4_000_000_000;
    write_discovery(&root.0.join("repo/template"), &record).expect("write");
    // As Bun, `/bin/sh` runs the file `run` of the repo: an engine that publishes under its own number,
    // removes its file when asked to end, and ends by itself after ten seconds.
    let file = discovery_path(&folder, engine.port);
    let script = format!(
        "umask 077; f='{}'; trap 'rm \"$f\"; exit 0' TERM; sed \"s/4000000000/$$/\" template > t; mv t \"$f\"; i=0; while [ $i -lt 200 ]; do sleep 0.05; i=$((i+1)); done\n",
        file.display()
    );
    std::fs::write(root.0.join("repo/run"), script).expect("run");
    let env = env(&[
        ("PATH", "/usr/bin:/bin"),
        ("XDG_CONFIG_HOME", &root.path("config")),
        ("LUCID_BUN_BIN", "/bin/sh"),
    ]);
    let (home, repo) = (root.path("home"), root.path("repo"));
    let gone = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        !file.exists()
    };

    let mut err = String::new();
    let attached = lucid_cli::attach::attach_here(&env, &home, &repo, &mut |s| err.push_str(s));
    let why = attached.expect_err("the session does not start");
    assert!(why.contains("a reply this program cannot read"), "{why}");
    assert!(why.ends_with("or start with --no-engine"), "{why}");
    assert_eq!(err, "");
    assert!(gone(), "the started engine was not ended");

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = job::run_here(&["wake", "j1"], &env, &home, &repo, &mut out, &mut err);
    let out = String::from_utf8_lossy(&out);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("a reply this program cannot read"), "{out}");
    assert!(gone(), "the started engine was not ended");
}

/// [`startable`] with `script` as the engine's source and `PORT=5400`. Each start writes a line into
/// `repo/tries`: the port and `LUCID_LANE_HOLDERS` it was given. In `script`, `publish` moves the discovery
/// file of `engine` (the process of this test) into the app's token folder and `publish_own` puts it there
/// under the number of the script's own process.
fn stand_in(script: &str, engine: &Fake) -> (Scratch, Env, String) {
    let (root, mut env, repo) = startable();
    env.insert("PORT".to_owned(), "5400".to_owned());
    let folder = token_folder(&app_folder(&root), &root.path("home"));
    write_discovery(&root.0.join("engine.json"), &engine.discovery(UI)).expect("write");
    let file = discovery_path(&folder, engine.port);
    let file = file.display();
    let script = format!(
        r#"echo "$PORT ${{LUCID_LANE_HOLDERS-unset}}" >> tries
publish() {{ mv ../engine.json '{file}'; }}
publish_own() {{ sed "s/\"pid\": *[0-9]*/\"pid\":$$/" ../engine.json > ../own && mv ../own '{file}'; }}
{script}
"#
    );
    std::fs::write(root.0.join("repo/run"), script).expect("run");
    (root, env, repo)
}

/// The engine a wake gets in the world of [`stand_in`], and the lines of the starts.
fn wake_engine(world: &(Scratch, Env, String)) -> (Option<job::WakeEngine<'static>>, String) {
    let (root, env, repo) = world;
    let got = job::attach_here(env, &root.path("home"), repo).expect("an engine may be started");
    let tries = std::fs::read_to_string(root.0.join("repo/tries")).expect("tries");
    (got, tries)
}

#[test]
fn a_wake_that_finds_the_port_held_joins_the_engine_that_appears_and_leaves_it_running() {
    let engine = running_engine();
    let world = stand_in("(sleep 0.5; publish) &\nexit 48", &engine);
    let (got, tries) = wake_engine(&world);
    let got = got.expect("joined");
    assert_eq!(got.engine.port, engine.port);
    assert!(got.stop.is_none(), "a joined engine is stopped");
    assert_eq!(tries, "5400 unset\n");
}

#[test]
fn an_engine_that_appears_while_the_wakes_own_starts_is_joined_and_left_running() {
    let engine = running_engine();
    let world = stand_in("publish\nexec sleep 10", &engine);
    let (got, tries) = wake_engine(&world);
    let got = got.expect("joined");
    assert_eq!(got.engine.port, engine.port);
    assert!(got.stop.is_none(), "a joined engine is stopped");
    assert_eq!(tries, "5400 unset\n");
}

#[test]
fn where_the_port_is_held_by_no_engine_the_second_try_takes_a_free_port_without_lane_holders() {
    let engine = running_engine();
    let world = stand_in(
        "[ \"$PORT\" = 5400 ] && exit 48\npublish_own\nwhile [ ! -e ../stop ]; do sleep 0.05; done",
        &engine,
    );
    let (got, tries) = wake_engine(&world);
    let got = got.expect("started");
    assert_eq!(got.engine.port, engine.port);
    assert_eq!(tries, "5400 unset\n0 0\n");
    std::fs::write(world.0.path("stop"), "").expect("the stand-in ends");
    got.stop.expect("its own engine is stopped")();
    let posts: Vec<String> = engine.calls("POST").into_iter().map(|s| s.path).collect();
    assert_eq!(posts, ["/api/engine/shutdown"]);
}

#[test]
fn a_second_try_that_finds_the_data_folder_taken_waits_for_the_engine_that_has_it() {
    let engine = running_engine();
    // Later than the first try is looked for.
    let world = stand_in(
        "[ \"$PORT\" = 5400 ] && exit 48\n(sleep 3.5; publish) &\nexit 48",
        &engine,
    );
    let (got, tries) = wake_engine(&world);
    let got = got.expect("joined");
    assert_eq!(got.engine.port, engine.port);
    assert!(got.stop.is_none(), "a joined engine is stopped");
    assert_eq!(tries, "5400 unset\n0 0\n");
}

#[test]
fn a_wakes_engine_that_ends_any_other_way_gets_no_second_try() {
    let engine = running_engine();
    let (root, env, repo) = stand_in("exit 1", &engine);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let home = root.path("home");
    let code = job::run_here(&["wake", "j1"], &env, &home, &repo, &mut out, &mut err);
    assert_eq!(code, 1);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "{\"ok\":false,\"error\":\"no engine: none running and starting one failed\"}\n"
    );
    let tries = std::fs::read_to_string(root.0.join("repo/tries")).expect("tries");
    assert_eq!(tries, "5400 unset\n");
}

// ---- job wake: harness/launcher/job_cli.test.ts and job_cli_accept.test.ts ----

/// What one `job wake` did.
struct Woke {
    code: i32,
    out: Vec<String>,
    err: String,
    stopped: bool,
    /// How many times the job list was read when the engine was stopped.
    polls_at_stop: usize,
    seen: Vec<Seen>,
}

/// Whether the engine of a wake was running or was started by the command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ran {
    Before,
    Started,
}

/// Run `job wake` against an engine that answers the wake with `wake` and the n-th read of the job list
/// with `poll(n)`.
fn wake(
    argv: &[&str],
    nonce: Option<&Value>,
    ran: Ran,
    wake: &Value,
    poll: impl Fn(usize) -> Value + Send + 'static,
    now: &dyn Fn() -> f64,
) -> Woke {
    let polls = Arc::new(Mutex::new(0_usize));
    let (count, answer) = (Arc::clone(&polls), wake.to_string());
    let engine = Fake::new(move |seen| {
        if seen.path.ends_with("/wake") {
            return (200, answer.clone());
        }
        let mut n = count.lock().expect("count");
        *n += 1;
        (200, json!({ "ok": true, "data": poll(*n) }).to_string())
    });
    let stopped_at = Cell::new(None);
    let sleeps = Cell::new(0);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = job::run(
        argv,
        &Env::new(),
        &mut Deps {
            attach: &|_| {
                Ok(Some(WakeEngine {
                    engine: Engine::new(engine.port, "t"),
                    stop: (ran == Ran::Started).then(|| {
                        let stop: Box<dyn FnOnce() + '_> =
                            Box::new(|| stopped_at.set(Some(*polls.lock().expect("count"))));
                        stop
                    }),
                }))
            },
            nonce: &|_| nonce.cloned(),
            // A wait that never ends fails the test.
            sleep: &|_| {
                sleeps.set(sleeps.get() + 1);
                assert!(sleeps.get() < 5000, "job wake does not stop waiting");
            },
            now,
            out: &mut |line| out.push(line.to_owned()),
        },
        &mut err,
    );
    Woke {
        code,
        out,
        err: String::from_utf8(err).expect("text"),
        stopped: stopped_at.get().is_some(),
        polls_at_stop: stopped_at.get().unwrap_or(0),
        seen: engine.seen(),
    }
}

fn fired() -> Value {
    json!({ "ok": true, "data": { "fireAt": 0 } })
}

#[test]
fn another_job_still_running_keeps_the_started_engine_up_after_this_one_ends() {
    let poll = |n| {
        json!({
            "running": if n < 4 { json!(["job_b"]) } else { json!([]) },
            "jobs": [{ "id": "job_a", "maxMinutes": 30, "lastOutcome": "ok" }, { "id": "job_b", "maxMinutes": 30 }],
        })
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &fired(),
        poll,
        &|| 0.0,
    );
    assert_eq!((woke.code, woke.stopped, woke.polls_at_stop), (0, true, 4));
    assert_eq!(woke.err, "");
}

#[test]
fn another_job_waiting_for_a_busy_lane_keeps_the_started_engine_up() {
    let poll = |n| {
        let outcome = if n < 3 { "waiting" } else { "ok" };
        json!({
            "running": [],
            "jobs": [{ "id": "job_a", "lastOutcome": "ok" }, { "id": "job_b", "maxMinutes": 30, "lastOutcome": outcome }],
        })
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &fired(),
        poll,
        &|| 0.0,
    );
    assert_eq!((woke.code, woke.stopped, woke.polls_at_stop), (0, true, 3));
}

#[test]
fn own_job_done_another_running_then_waiting_the_engine_stops_once_nothing_is_owed() {
    let poll = |n: usize| {
        let done = json!({ "id": "job_a", "lastOutcome": "ok" });
        let other = |outcome: &str| json!({ "id": "job_b", "lastOutcome": outcome });
        let (running, jobs) = match n {
            1 => (json!(["job_b"]), json!([done, other("ok")])),
            2 => (json!([]), json!([done, other("waiting")])),
            _ => (json!([]), json!([done, other("ok")])),
        };
        json!({ "running": running, "jobs": jobs, "uiAttached": false })
    };
    let clock = Cell::new(0.0);
    let now = || {
        clock.set(clock.get() + 1000.0);
        clock.get()
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("n")),
        Ran::Started,
        &fired(),
        poll,
        &now,
    );
    assert_eq!((woke.code, woke.polls_at_stop), (0, 3));
}

#[test]
fn a_job_that_never_ends_is_waited_for_until_its_cap_and_no_longer() {
    // The job runs for ever; its cap is 30 minutes, and five more are given. The clock moves a minute a look.
    let poll = |_| json!({ "running": ["job_a"], "jobs": [{ "id": "job_a", "maxMinutes": 30 }] });
    let clock = Cell::new(0.0);
    let now = || {
        clock.set(clock.get() + 60_000.0);
        clock.get()
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &fired(),
        poll,
        &now,
    );
    assert_eq!(woke.code, 0);
    assert!(woke.stopped);
    // Fired at 0: owed until minute 35. The clock is read once before the first look and once a look.
    assert_eq!(woke.polls_at_stop, 35);
}

#[test]
fn a_cap_the_engine_names_holds_the_command_for_a_day_at_most() {
    let poll =
        |_| json!({ "running": ["job_a"], "jobs": [{ "id": "job_a", "maxMinutes": 1e300 }] });
    let clock = Cell::new(0.0);
    let now = || {
        clock.set(clock.get() + 3_600_000.0);
        clock.get()
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &fired(),
        poll,
        &now,
    );
    assert_eq!(woke.code, 0);
    assert!(woke.stopped);
    // Watched from the first hour on, for 24 hours and five minutes. The clock moves an hour a look.
    assert_eq!(woke.polls_at_stop, 25);
}

#[test]
fn a_new_job_id_at_each_look_does_not_move_the_end() {
    let poll = |n: usize| {
        let id = format!("job_{n}");
        json!({ "running": [id], "jobs": [{ "id": id, "maxMinutes": 1440 }] })
    };
    let clock = Cell::new(0.0);
    let now = || {
        clock.set(clock.get() + 3_600_000.0);
        clock.get()
    };
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &fired(),
        poll,
        &now,
    );
    assert_eq!(woke.code, 0);
    assert!(woke.stopped);
    // Each id is first seen later than the one before it, so without a ceiling the end never comes.
    assert!(woke.polls_at_stop < 30, "{}", woke.polls_at_stop);
}

#[test]
fn the_wake_carries_the_token_the_client_mark_the_trigger_and_the_nonce() {
    let woke = wake(
        &["wake", "job a/b", "--trigger", "os-task"],
        Some(&json!("N")),
        Ran::Before,
        &fired(),
        |_| Value::Null,
        &|| 0.0,
    );
    assert_eq!(woke.code, 0);
    assert_eq!(woke.out, [r#"{"ok":true,"data":{"fireAt":0}}"#]);
    // An engine that was running is neither watched nor stopped.
    assert_eq!(woke.seen.len(), 1, "{:?}", woke.seen);
    assert!(!woke.stopped);
    let post = &woke.seen[0];
    assert_eq!(
        (post.method.as_str(), post.path.as_str()),
        ("POST", "/api/jobs/job%20a%2Fb/wake")
    );
    assert_eq!(post.header("x-lucid-token"), Some("t"));
    assert_eq!(post.header("x-lucid-client"), Some("job-wake"));
    assert_eq!(post.header("content-type"), Some("application/json"));
    assert_eq!(post.body, r#"{"trigger":"os-task","nonce":"N"}"#);
}

#[test]
fn a_job_without_a_nonce_in_the_store_sends_none_and_a_refusal_is_exit_code_3() {
    let refused = json!({ "ok": false, "refused": "not-armed" });
    let woke = wake(
        &["wake", "job_a"],
        None,
        Ran::Started,
        &refused,
        |_| Value::Null,
        &|| 0.0,
    );
    assert_eq!(woke.code, 3);
    assert_eq!(woke.out, [r#"{"ok":false,"refused":"not-armed"}"#]);
    assert_eq!(woke.seen[0].body, r#"{"trigger":"manual"}"#);
    // The engine this command started is stopped again, without a look at the job list.
    assert!(woke.stopped);
    assert_eq!(woke.seen.len(), 1);
}

#[test]
fn a_window_that_attached_meanwhile_keeps_the_started_engine() {
    let poll = |_| json!({ "running": ["job_a"], "uiAttached": true });
    let woke = wake(
        &["wake", "job_a"],
        Some(&json!("N")),
        Ran::Started,
        &json!({ "ok": true }),
        poll,
        &|| 0.0,
    );
    assert_eq!(woke.code, 0);
    assert!(!woke.stopped, "the window owns the engine now");
    assert_eq!(
        woke.out,
        [
            r#"{"ok":true}"#,
            r#"{"ok":true,"note":"a LUCID window attached to the engine; it stays running"}"#
        ]
    );
    // The looks carry the client mark too, so they do not count as a window themselves.
    let look = &woke.seen[1];
    assert_eq!(
        (look.method.as_str(), look.path.as_str()),
        ("GET", "/api/jobs")
    );
    assert_eq!(look.header("x-lucid-client"), Some("job-wake"));
    assert_eq!(look.header("x-lucid-token"), Some("t"));
}

#[test]
fn a_usage_error_is_exit_code_2_and_no_engine_is_exit_code_1() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let attached = Cell::new(0);
    let mut deps = Deps {
        attach: &|_| {
            attached.set(attached.get() + 1);
            Ok(None)
        },
        nonce: &|_| None,
        sleep: &|_| {},
        now: &|| 0.0,
        out: &mut |line| out.push(line.to_owned()),
    };
    assert_eq!(job::run(&["wake"], &Env::new(), &mut deps, &mut err), 2);
    assert_eq!(attached.get(), 0, "no engine is looked for");
    assert_eq!(
        job::run(&["wake", "job_a"], &Env::new(), &mut deps, &mut err),
        1
    );
    assert_eq!(String::from_utf8(err).expect("text"), HELP);
    assert_eq!(
        out,
        [r#"{"ok":false,"error":"no engine: none running and starting one failed"}"#]
    );
}

#[test]
fn an_engine_that_does_not_answer_the_wake_is_exit_code_1_and_is_stopped() {
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
    let port = closed.local_addr().expect("address").port();
    drop(closed);
    let stopped = Cell::new(false);
    let mut out = Vec::new();
    let mut deps = Deps {
        attach: &|_| {
            Ok(Some(WakeEngine {
                engine: Engine::new(port, "t"),
                stop: Some(Box::new(|| stopped.set(true))),
            }))
        },
        nonce: &|_| None,
        sleep: &|_| {},
        now: &|| 0.0,
        out: &mut |line| out.push(line.to_owned()),
    };
    assert_eq!(
        job::run(&["wake", "job_a"], &Env::new(), &mut deps, &mut Vec::new()),
        1
    );
    assert!(stopped.get());
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with(r#"{"ok":false,"error":"the engine did not answer: "#),
        "{out:?}"
    );
}

#[test]
fn a_joined_engine_that_ended_before_the_wake_reached_it_is_replaced_once() {
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
    let gone = closed.local_addr().expect("address").port();
    drop(closed);
    let engine = Fake::fixed(200, &json!({ "ok": false, "refused": "unknown" }));
    let unanswered = r#"{"ok":false,"error":"the engine did not answer: "#;
    // The second engine that is attached to: one that answers, then none that does.
    for (second, code, begins) in [
        (engine.port, 3, r#"{"ok":false,"refused":"unknown"}"#),
        (gone, 1, unanswered),
    ] {
        let attached = Cell::new(0);
        let attach = |_: &Env| {
            attached.set(attached.get() + 1);
            let port = if attached.get() == 1 { gone } else { second };
            Ok(Some(WakeEngine {
                engine: Engine::new(port, "t"),
                stop: None,
            }))
        };
        let mut out = Vec::new();
        let mut deps = Deps {
            attach: &attach,
            nonce: &|_| Some(json!("N")),
            sleep: &|_| {},
            now: &|| 0.0,
            out: &mut |line| out.push(line.to_owned()),
        };
        let got = job::run(&["wake", "job_a"], &Env::new(), &mut deps, &mut Vec::new());
        assert_eq!((got, attached.get()), (code, 2), "{out:?}");
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].starts_with(begins), "{out:?}");
    }
    let sent: Value = serde_json::from_str(&engine.calls("POST")[0].body).expect("a body");
    assert_eq!(sent, json!({ "trigger": "manual", "nonce": "N" }));
}

#[test]
fn no_wake_counts_as_woken_that_the_typescript_counts_as_refused() {
    let golden = golden();
    let cases = list(&golden, "job");
    assert_eq!(cases.len(), 11, "the cases of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let argv = texts(&case["argv"]);
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        if case["engine"] == json!(false) {
            let mut out = Vec::new();
            let mut deps = Deps {
                attach: &|_| Ok(None),
                nonce: &|_| None,
                sleep: &|_| {},
                now: &|| 0.0,
                out: &mut |line| out.push(line.to_owned()),
            };
            let code = job::run(&argv, &Env::new(), &mut deps, &mut Vec::new());
            assert_eq!(json!(code), case["code"], "{name}");
            assert_eq!(out, texts(&case["out"]), "{name}");
            continue;
        }
        let polls = list(case, "polls").clone();
        // The last look is given again, and a case without looks gives nothing to wait for.
        let poll = move |n: usize| {
            polls
                .get(n.min(polls.len()).wrapping_sub(1))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let ran = if case["started"] == json!(true) {
            Ran::Started
        } else {
            Ran::Before
        };
        let woke = wake(&argv, case.get("nonce"), ran, &case["wake"], poll, &|| 0.0);
        match (woke.code, case["code"].as_i64()) {
            (0, Some(1..)) => {
                looser.push(name.to_owned());
                continue;
            }
            (1.., Some(0)) => {
                stricter.push(name.to_owned());
                continue;
            }
            _ => {}
        }
        assert_eq!(json!(woke.code), case["code"], "{name}");
        assert_eq!(woke.out, texts(&case["out"]), "{name}");
        assert_eq!(json!(woke.stopped), case["stopped"], "{name}");
        let calls: Vec<Value> = woke
            .seen
            .iter()
            .map(|s| json!({ "method": s.method, "path": s.path, "body": s.body, "client": s.header("x-lucid-client") }))
            .collect();
        assert_eq!(json!(calls), case["calls"], "{name}");
    }
    judge("job wake", &looser, &stricter, &[]);
}

/// The bytes of a recorded reply: one byte a character.
fn bytes(reply: &Value) -> Vec<u8> {
    reply
        .as_str()
        .expect("reply")
        .chars()
        .map(|c| u8::try_from(c).expect("one byte a character"))
        .collect()
}

#[test]
fn no_watch_leaves_an_engine_up_or_succeeds_where_the_typescript_does_not() {
    const START: f64 = 1_800_000_000_000.0;
    let golden = golden();
    let rows = list(&golden, "watch");
    assert_eq!(rows.len(), 64, "the rows of the exporter");
    let (mut looser, mut stricter) = (Vec::new(), Vec::new());
    for row in rows {
        let name = row["name"].as_str().expect("name");
        let woke = row["wake"].to_string();
        let replies: Vec<Vec<u8>> = match &row["replies"] {
            Value::Array(list) => list.iter().map(bytes).collect(),
            other => vec![bytes(other)],
        };
        let looks = std::sync::atomic::AtomicUsize::new(0);
        let engine = Fake::serve(move |seen| {
            if seen.path.ends_with("/wake") {
                let length = woke.len();
                format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{woke}").into_bytes()
            } else {
                let turn = looks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                replies[turn % replies.len()].clone()
            }
        });
        let (stopped, sleeps) = (Cell::new(false), Cell::new(0_u32));
        let code = job::run(
            &["wake", "job_a"],
            &Env::new(),
            &mut Deps {
                attach: &|_| {
                    Ok(Some(WakeEngine {
                        engine: Engine::new(engine.port, "t"),
                        stop: Some(Box::new(|| stopped.set(true))),
                    }))
                },
                nonce: &|_| Some(json!("N")),
                sleep: &|_| {
                    sleeps.set(sleeps.get() + 1);
                    assert!(
                        sleeps.get() < 5000,
                        "{name}: job wake does not stop waiting"
                    );
                },
                now: &|| START + f64::from(sleeps.get()) * 5000.0,
                out: &mut |_| {},
            },
            &mut Vec::new(),
        );
        let theirs_code = row["code"].as_i64().expect("code");
        let theirs_looks = row["looks"].as_u64().expect("looks");
        let theirs_left = row["left"].as_bool().expect("left");
        let (looks, left) = (u64::from(sleeps.get()), !stopped.get());
        if (code == 0 && theirs_code != 0) || (left && !theirs_left) || looks > theirs_looks {
            looser.push(format!("{name}: code {code}, looks {looks}, left {left}"));
        } else if (i64::from(code), looks, left) != (theirs_code, theirs_looks, theirs_left) {
            stricter.push(name.to_owned());
        }
    }
    // Stricter: the engine is stopped sooner, or the command fails. A redirect's body is not read; a
    // value of the wrong type anywhere the watch reads (a running list that is not a list of texts, a
    // jobs list that is not a list of objects, an entry of either that is no text or no object) ends
    // the watch as unreadable; a cap or a fire time that is no number adds no time; a reply this
    // program cannot read ends the watch.
    judge(
        "the watch of a started engine",
        &looser,
        &stricter,
        &[
            "301 without a Location, a window",
            "302 without a Location, a running job",
            "running an empty text",
            "jobs holding no objects",
            "running a text",
            "running holding a number",
            "running holding null",
            "a job id that is a number",
            "a cap that is a text",
            "a running entry that is null",
            "a jobs entry that is a number",
            "a jobs entry that is a text",
            "a running entry that is null, then jobs a number",
            "a jobs entry that is a number, then a window",
            "a jobs entry that is a text, then busy",
            "a job id that is a number, then jobs false",
            "a job without an id, then one without",
            "a waiting job without an id, then jobs a number",
            "a waiting job whose id is null, then jobs a number",
            "a fireAt that is false",
            "a fireAt that is true",
            "a fireAt that is an empty text",
            "a fireAt that is a text",
            "a fireAt that is an object",
            "a window in a gzip reply",
            "a window beside a number past a double",
        ],
    );
}

// ---- stopping a started engine: harness/launcher/job_cli.test.ts ----

#[test]
fn the_shutdown_is_posted_with_the_token_and_an_engine_that_exits_is_not_killed() {
    let dir = Scratch::new();
    let asked = dir.path("asked");
    // The engine: exits by itself once its shutdown route was called.
    let script = "while [ ! -e \"$0\" ]; do sleep 0.02; done; exit 0";
    let mut child = Command::new("/bin/sh")
        .args(["-c", script, &asked])
        .spawn()
        .expect("a shell");
    let engine = Fake::new(move |_| {
        std::fs::write(&asked, "x").expect("mark");
        (200, json!({ "ok": true }).to_string())
    });
    let how = shutdown_engine(
        &Engine::new(engine.port, "TOK"),
        &mut child,
        Duration::from_secs(10),
    );
    assert_eq!(how, Stopped::Shutdown);
    assert_eq!(
        child.wait().expect("ended").code(),
        Some(0),
        "it exited by itself"
    );
    let seen = engine.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path.as_str()),
        ("POST", "/api/engine/shutdown")
    );
    assert_eq!(seen[0].header("x-lucid-token"), Some("TOK"));
    assert_eq!(seen[0].header("x-lucid-client"), Some("job-wake"));
}

#[test]
fn the_shutdown_passes_the_front_gate_that_asks_a_json_content_type_of_a_post() {
    let dir = Scratch::new();
    let asked = dir.path("asked");
    let script = "while [ ! -e \"$0\" ]; do sleep 0.02; done; exit 0";
    let mut child = Command::new("/bin/sh")
        .args(["-c", script, &asked])
        .spawn()
        .expect("a shell");
    let engine = Fake::new(move |seen| {
        if seen.header("content-type") != Some("application/json") {
            return (403, "forbidden".to_owned());
        }
        std::fs::write(&asked, "x").expect("mark");
        (200, json!({ "ok": true }).to_string())
    });
    let how = shutdown_engine(
        &Engine::new(engine.port, "TOK"),
        &mut child,
        Duration::from_secs(2),
    );
    assert_eq!(how, Stopped::Shutdown);
}

// An engine counts an API request with the token as its window's, unless it carries this mark
// (`isUiHeartbeat` in `desktop/job_wake.ts`).
#[test]
fn no_attach_request_counts_as_a_window_of_the_engine() {
    let engine = Fake::new(|seen| {
        if seen.path == "/api/cli/attach" {
            (404, "not found".to_owned())
        } else {
            (200, attach_reply(Kind::Headless).to_string())
        }
    });
    let (attached, _) = attach(Some(&engine.discovery(UI)), &no_start);
    attached.expect("attached").detach();
    let asked: Vec<Seen> = engine
        .seen()
        .into_iter()
        .filter(|s| s.path.ends_with("/attach"))
        .collect();
    assert_eq!(asked.len(), 3, "{asked:?}");
    for seen in asked {
        assert_eq!(seen.header("x-lucid-client"), Some("job-wake"), "{seen:?}");
    }
}

#[test]
fn an_engine_that_does_not_exit_in_time_is_killed() {
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
    let port = closed.local_addr().expect("address").port();
    drop(closed);
    let mut child = Command::new("sleep").arg("10").spawn().expect("sleep");
    let how = shutdown_engine(
        &Engine::new(port, "TOK"),
        &mut child,
        Duration::from_millis(50),
    );
    assert_eq!(how, Stopped::Killed);
    assert_eq!(
        child.wait().expect("ended").code(),
        None,
        "a signal ended it"
    );
}
