// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings link: the TypeScript engine is started as the owner of `lucid-gui.json`
//! (`docs/parity/settings-path.md`), and this program sends it what a group changes. Most tests use a stand-in for the
//! engine. The ignored ones start the real `desktop/dev.ts` with `real_settings.ts` before it, so they need bun and
//! `bun install` in the root and in `desktop/`:
//!
//! ```text
//! cargo test -p lucid-engine --test settings_link -- --include-ignored
//! ```

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::process::Stdio;

use common::{
    AGAIN, ENGINE, Folder, SmallEngine, connect_when_up, free_port, header, prove, repo, soon, who,
};
use lucid_engine::engine::{Engine, EngineState};
use lucid_engine::settings_link::{ChangeError, SettingsLink};
use lucid_engine::workspace::settings_file;
use lucid_settings::change::Object;
use lucid_settings::sender::NotSaved;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};

const TOKEN: &str = "settings-token-of-this-test-0123456789abcdef";

fn set(key: &'static str, value: &'static str) -> impl FnOnce(&mut Object) + Send + 'static {
    move |settings| {
        settings.insert(key.to_owned(), json!(value));
    }
}

/// `lucid-engine-rs` on a data folder of its own, in front of the stand-in engine, told `line`.
/// It gives the settings to the engine.
fn program(data: &Path, line: Option<Value>) -> (Child, SocketAddr) {
    let owners = data.join("owners.json");
    std::fs::write(&owners, r#"{ "settings": "typescript" }"#).expect("written");
    program_with(data, line, &["--owners", owners.to_str().expect("UTF-8")])
}

fn program_with(data: &Path, line: Option<Value>, args: &[&str]) -> (Child, SocketAddr) {
    common::limit_run();
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
    let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
    for name in [
        "LUCID_MAIN_PID",
        "LUCID_PARENT_WATCH_MS",
        "LUCID_ENGINE_NONCE",
        "LUCID_ENGINE_HANDOFF",
        "LUCID_SETTINGS_ROLE",
        "LUCID_WHISPER_PORT",
        "LUCID_LANE_HOLDERS",
        "LUCID_ENGINE_VAULT_DIR",
    ] {
        program.env_remove(name);
    }
    program
        .args(["--port", &addr.port().to_string(), "--engine-folder"])
        .arg(data)
        .args(args)
        .args(["--", "bun", "-e", ENGINE])
        .arg(repo().join("desktop"))
        .env("LUCID_DATA_ROOT", data)
        // Never the helper or the locks of whoever runs the tests.
        .env("OMP_DAEMON_DIR", data)
        .env("HOME", data.join("home"))
        .env("USERPROFILE", data.join("home"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if line.is_some() {
        program
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            .stdin(Stdio::piped());
    }
    let mut child = program.spawn().expect("starts");
    if let (Some(line), Some(mut input)) = (line, child.stdin.take()) {
        let line = format!("{line}\n");
        tokio::spawn(async move { input.write_all(line.as_bytes()).await });
    }
    (child, addr)
}

/// A program that owns the settings, told a line as the app tells it.
fn door(data: &Path) -> (Child, SocketAddr) {
    let line = json!({ "v": 1, "mainToken": "ui".repeat(32), "settingsToken": TOKEN });
    program_with(data, Some(line), &[])
}

/// The answer of the program at `addr`, once it serves the route.
async fn answer(addr: SocketAddr, method: &str, path: &str, body: &Value) -> Value {
    let ui = "ui".repeat(32);
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {ui}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    soon("an answer of the route", async {
        loop {
            let mut client = connect_when_up(addr).await;
            let (status, _, answer) = client.ask(&request).await;
            // 502 and 503: the program or its engine is not up yet.
            if ![502, 503].contains(&status) {
                return serde_json::from_slice(&answer).unwrap_or_else(|_| {
                    panic!("{path}: {status} {}", String::from_utf8_lossy(&answer))
                });
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await
}

/// Two LUCIDs on one data folder: each program adds entries of its own, and neither writes over what the other added.
#[tokio::test(flavor = "multi_thread")]
async fn two_programs_on_one_folder_save_at_the_same_time() {
    const EACH: usize = 25;
    let data = Folder::new();
    let (_one, one) = door(&data.0);
    let (_two, two) = door(&data.0);
    for addr in [one, two] {
        answer(addr, "GET", "/api/mcp", &Value::Null).await;
    }
    let adds = |addr: SocketAddr, of: &'static str| async move {
        for n in 0..EACH {
            let body = json!({ "name": format!("{of} {n}"), "url": "https://mcp.example/" });
            let said = answer(addr, "POST", "/api/mcp", &body).await;
            assert_eq!(said["ok"], true, "{of} {n}: {said}");
        }
    };
    tokio::join!(adds(one, "one"), adds(two, "two"));
    for addr in [one, two] {
        let list = answer(addr, "GET", "/api/mcp", &Value::Null).await;
        let names = list["data"].as_array().expect("a list");
        assert_eq!(names.len(), 2 * EACH, "{list}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_settings_file_another_program_holds_is_not_written_and_is_after() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let data = Folder::new();
    let (_program, addr) = door(&data.0);
    let ann = json!({ "username": "Ann" });
    let bob = json!({ "username": "Bob" });
    let said = answer(addr, "POST", "/api/settings", &ann).await;
    assert_eq!(said["ok"], true, "{said}");
    let file = data.0.join("lucid-gui.json");
    let before = std::fs::read(&file).expect("there");

    // Shared with nobody, as an editor or a scanner may hold it.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .expect("held");
    let said = answer(addr, "POST", "/api/settings", &bob).await;
    assert_eq!(said["ok"], false, "{said}");
    let error = said["error"].as_str().expect("an error");
    assert!(error.starts_with("Nothing was saved"), "{error}");
    drop(held);
    assert_eq!(std::fs::read(&file).expect("there"), before, "whole");

    let said = answer(addr, "POST", "/api/settings", &bob).await;
    assert_eq!(said["ok"], true, "{said}");
    let after: Value = serde_json::from_slice(&std::fs::read(&file).expect("there")).expect("JSON");
    assert_eq!(after["username"], "Bob");
}

/// Every file below `folder` that can be read, with its bytes.
#[cfg(windows)]
fn files_below(folder: &Path, into: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
    for entry in std::fs::read_dir(folder).expect("a folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_below(&path, into);
        } else if let Ok(bytes) = std::fs::read(&path) {
            into.push((path, bytes));
        }
    }
}

/// A master key that DPAPI cannot open: no secret is taken, other settings are saved, and no secret is in a file.
#[cfg(windows)]
#[tokio::test]
async fn a_damaged_master_key_refuses_a_secret_and_not_a_setting() {
    const FIRST: &str = "sk-made-up-first-0123456789";
    const SECOND: &str = "sk-made-up-second-0123456789";
    let put =
        |value: &str, name: &str| json!({ "value": value, "kind": "apikey", "envName": name });

    let data = Folder::new();
    let (mut program, addr) = door(&data.0);
    let said = answer(addr, "POST", "/api/vault/put", &put(FIRST, "FIRST_KEY")).await;
    assert_eq!(said["ok"], true, "{said}");
    program.kill().await.expect("ends");
    // The vault of an app that names no settings file is beside where that file always was.
    let master = data.0.join("home/.omp/lucid-engine-vault/master.dpapi");
    assert!(master.is_file(), "the key is kept by DPAPI");
    std::fs::write(&master, b"not a DPAPI blob").expect("damaged");

    let (mut program, addr) = door(&data.0);
    let said = answer(addr, "POST", "/api/vault/put", &put(SECOND, "SECOND_KEY")).await;
    assert_eq!(said["ok"], false, "{said}");
    assert!(!said.to_string().contains(SECOND), "{said}");
    let said = answer(addr, "POST", "/api/settings", &json!({ "username": "Bob" })).await;
    assert_eq!(said["ok"], true, "{said}");
    program.kill().await.expect("ends");

    let mut files = Vec::new();
    files_below(&data.0, &mut files);
    let has = |bytes: &[u8], text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(
        files
            .iter()
            .any(|(path, bytes)| path.ends_with("lucid-gui.json") && has(bytes, "Bob")),
        "the setting is stored"
    );
    for (path, bytes) in &files {
        assert!(
            !has(bytes, FIRST) && !has(bytes, SECOND),
            "{}",
            path.display()
        );
    }
    assert_eq!(
        std::fs::read(&master).expect("there"),
        b"not a DPAPI blob",
        "left for the user"
    );
}

/// What the stand-in engine behind `addr` was given: its environment, its start line and its process.
async fn engine_behind(addr: SocketAddr, pid_before: u64) -> Value {
    soon("the engine", async {
        loop {
            let mut client = connect_when_up(addr).await;
            let request = format!("GET /env HTTP/1.1\r\nHost: {addr}\r\n\r\n");
            let (code, _, body) = client.ask(request).await;
            if code == 200 {
                let body: Value = serde_json::from_slice(&body).expect("JSON");
                if body["pid"].as_u64() != Some(pid_before) {
                    return body;
                }
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await
}

fn settings_token(engine: &Value) -> String {
    assert_eq!(
        engine["env"]["LUCID_SETTINGS_ROLE"], "owner",
        "it owns the file"
    );
    assert_eq!(
        engine["env"]["LUCID_SETTINGS_TOKEN"],
        Value::Null,
        "the token is on the line only"
    );
    let token = engine["line"]["settingsToken"].as_str().expect("a token");
    token.to_owned()
}

fn is_made(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

#[tokio::test]
async fn without_a_line_the_engine_owns_the_settings_with_one_token_for_the_run() {
    let data = Folder::new();
    let (_program, addr) = program(&data.0, None);
    let first = engine_behind(addr, 0).await;
    let token = settings_token(&first);
    assert!(is_made(&token), "a random one");
    // The next engine of this run takes the same changes.
    let mut client = connect_when_up(addr).await;
    let die = format!("GET /die HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    client.send(die).await;
    let second = engine_behind(addr, first["pid"].as_u64().expect("a pid")).await;
    assert_eq!(settings_token(&second), token);
}

#[tokio::test]
async fn the_engine_gets_the_token_of_the_app_or_one_made_for_the_run() {
    let ui = "ui".repeat(32);
    let data = Folder::new();
    let line = json!({ "v": 1, "mainToken": ui, "settingsToken": TOKEN });
    let (_first, addr) = program(&data.0, Some(line));
    assert_eq!(settings_token(&engine_behind(addr, 0).await), TOKEN);

    // As the app tells it today.
    let data = Folder::new();
    let line = json!({ "v": 1, "mainToken": ui, "vaultToken": "v".repeat(64) });
    let (_second, addr) = program(&data.0, Some(line));
    let token = settings_token(&engine_behind(addr, 0).await);
    assert!(is_made(&token), "a random one");
    assert_ne!(token, ui);
}

/// With the table as it is this program owns the settings: it starts from the file of an older LUCID before its engine
/// runs, and the engine, which has the token, sends it what it wants changed.
#[tokio::test]
async fn the_engine_sends_its_changes_to_this_program() {
    let data = Folder::new();
    let old = data.0.join("home").join(".omp").join("lucid-gui.json");
    std::fs::create_dir_all(old.parent().expect("a folder")).expect("made");
    std::fs::write(&old, r#"{ "theme": "old" }"#).expect("written");
    let line = json!({ "v": 1, "mainToken": "ui".repeat(32), "settingsToken": TOKEN });
    let (_program, addr) = program_with(&data.0, Some(line), &[]);
    let engine = engine_behind(addr, 0).await;
    let env = &engine["env"];
    assert_eq!(env["LUCID_SETTINGS_ROLE"], "sender");
    let at = format!("http://{addr}/internal/settings/change");
    assert_eq!(env["LUCID_SETTINGS_OWNER_URL"], *at);
    assert_eq!(env["LUCID_SETTINGS_TOKEN"], Value::Null, "on the line only");
    assert_eq!(engine["line"]["settingsToken"], TOKEN);
    let file = data.0.join("lucid-gui.json");
    let read = || -> Value {
        serde_json::from_slice(&std::fs::read(&file).expect("there")).expect("JSON")
    };
    assert_eq!(read()["theme"], "old");

    let until = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis()
        + 20_000;
    let change = |id: &str, old: &str, new: &str| {
        json!({ "v": 1, "id": id, "expires": until, "changes": [{ "path": ["theme"], "from": old, "to": new }] })
            .to_string()
    };
    let first = change("m-0123456789abcdef01", "old", "new");
    for (method, path, token, body, code) in [
        ("POST", "change", "wrong", &*first, 403),
        ("GET", "change", TOKEN, "", 405),
        ("POST", "other", TOKEN, &*first, 403),
        ("POST", "change", TOKEN, "{", 400),
        ("POST", "change", TOKEN, &*first, 200),
        // The same message once more, and one that is built on an old value.
        ("POST", "change", TOKEN, &*first, 200),
        (
            "POST",
            "change",
            TOKEN,
            &*change("m-0123456789abcdef02", "old", "x"),
            409,
        ),
    ] {
        let mut client = connect_when_up(addr).await;
        let length = body.len();
        let request = format!(
            "{method} /internal/settings/{path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-internal: {token}\r\n\
             Content-Type: application/json\r\nContent-Length: {length}\r\n\r\n{body}"
        );
        let (status, _, answer) = client.ask(request).await;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        assert_eq!(status, code, "{method} {path} {body}: {answer}");
    }
    assert_eq!(read()["theme"], "new");
    let kept: Value = serde_json::from_slice(&std::fs::read(&old).expect("there")).expect("JSON");
    assert_eq!(kept["theme"], "old", "the old file stays");
}

#[test]
fn the_settings_file_is_where_the_engine_has_it() {
    let base = std::env::temp_dir().join("lucid-settings-file");
    let (home, folder) = (base.join("home"), base.join("engine"));
    let legacy = home.join(".omp").join("lucid-gui.json");
    let at = |vars: &[(&str, &Path)]| {
        settings_file(&home, &folder, |name| {
            let value = vars.iter().find(|(n, _)| *n == name)?.1;
            Some(value.as_os_str().to_owned())
        })
    };
    assert_eq!(at(&[]), legacy);
    let (explicit, data) = (base.join("own.json"), base.join("data"));
    let vars = [
        ("LUCID_GUI_SETTINGS_FILE", &*explicit),
        ("LUCID_DATA_ROOT", &*data),
    ];
    assert_eq!(at(&vars), explicit);
    assert_eq!(
        at(&[("LUCID_DATA_ROOT", &data)]),
        data.join("lucid-gui.json")
    );
    // The engine's process folder is where a relative path starts.
    assert_eq!(
        at(&[("LUCID_GUI_SETTINGS_FILE", Path::new("gui.json"))]),
        folder.join("gui.json")
    );
    // An empty one does not count; a data root that is relative or that the contained agent may write does not either.
    let inside = home.join(".omp").join("data");
    for data_root in [Path::new("data"), &inside] {
        let vars = [
            ("LUCID_GUI_SETTINGS_FILE", Path::new("")),
            ("LUCID_DATA_ROOT", data_root),
        ];
        assert_eq!(at(&vars), legacy, "{}", data_root.display());
    }
}

/// What the stand-in for the engine does with a change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Does {
    Confirms,
    /// Reads it and closes.
    SaysNothing,
    /// Reads it and stays silent.
    Hangs,
    /// Answers the question at the start with a secret that is not the engine's.
    NotTheEngine,
    /// The socket's listener is not the engine that was started. Whatever reaches it is noted.
    IsAnotherProcess,
    /// Its supervisor says it does not run. Whatever reaches it is noted.
    HasEnded,
}

/// An engine on a socket file, proven as one that was started, and the link to it.
struct StandIn {
    link: SettingsLink,
    engine: watch::Sender<EngineState>,
    /// The head and the body of each request after the question at the start.
    got: mpsc::UnboundedReceiver<(String, Value)>,
    _served: SmallEngine,
    _folder: Folder,
}

fn stand_in(does: Does) -> StandIn {
    let folder = Folder::new();
    let (file, socket) = (folder.0.join("gui.json"), folder.0.join("s.sock"));
    std::fs::write(&file, r#"{ "theme": "start" }"#).expect("written");
    let identity = who();
    let (taken, got) = mpsc::unbounded_channel();
    let served = SmallEngine::on_file(&socket, {
        let identity = identity.clone();
        move |mut c| {
            let (identity, taken) = (identity.clone(), taken.clone());
            async move {
                if matches!(does, Does::IsAnotherProcess | Does::HasEnded) {
                    if c.more().await {
                        let _ = taken.send((String::new(), Value::Null));
                    }
                    return;
                }
                let secret_of = if does == Does::NotTheEngine {
                    who()
                } else {
                    identity
                };
                if !prove(&mut c, &secret_of).await {
                    return;
                }
                let Some(head) = c.head().await else {
                    return;
                };
                let body = serde_json::from_slice(&c.body(&head).await).expect("JSON");
                let _ = taken.send((head, body));
                if does == Does::Hangs {
                    std::future::pending::<()>().await;
                }
                if does == Does::Confirms {
                    let answer = r#"{"v":1,"result":"done"}"#;
                    let length = answer.len();
                    c.send(format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{answer}"
                    ))
                    .await;
                }
            }
        }
    });
    let other = u32::from(does == Does::IsAnotherProcess);
    let (engine, mut lifeline) = Engine::started(&socket, std::process::id() + other, identity);
    tokio::spawn(async move {
        while let Some(yes) = lifeline.asked().await {
            // Dropping it says no.
            if does != Does::HasEnded {
                let _ = yes.send(());
            }
        }
    });
    let (engine, state) = watch::channel(EngineState::Up(engine));
    StandIn {
        link: SettingsLink::new(state, TOKEN, file),
        engine,
        got,
        _served: served,
        _folder: folder,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_goes_to_the_proven_engine_as_the_protocol_says() {
    let mut engine = stand_in(Does::Confirms);
    let change = engine.link.change(set("sttUrl", "http://127.0.0.1:9111"));
    soon("the owner", change).await.expect("confirmed");
    let (head, body) = engine.got.try_recv().expect("one request");
    assert!(
        head.starts_with("POST /internal/settings/change HTTP/1.1\r\n"),
        "{head}"
    );
    assert_eq!(header(&head, "host"), Some("127.0.0.1:1"));
    assert_eq!(header(&head, "content-type"), Some("application/json"));
    assert_eq!(header(&head, "x-lucid-internal"), Some(TOKEN));
    assert_eq!(body["v"], 1);
    assert_eq!(
        body["changes"],
        json!([{ "path": ["sttUrl"], "to": "http://127.0.0.1:9111" }])
    );
    // What changes nothing is not sent.
    let change = engine.link.change(set("theme", "start"));
    soon("nothing to do", change)
        .await
        .expect("nothing to save");
    engine.got.try_recv().expect_err("no second request");
    // A note is confirmed to nobody: the whole edit is refused, and nothing of it is sent.
    let change = engine.link.change(|settings| {
        set("sttUrl", "http://127.0.0.1:1")(settings);
        set("lastModel", "a-model")(settings);
    });
    let why = soon("the refusal", change).await.expect_err("a note");
    assert!(matches!(why, ChangeError::Note("lastModel")), "{why:?}");
    engine.got.try_recv().expect_err("nothing was sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_without_an_answer_is_unconfirmed() {
    let mut engine = stand_in(Does::SaysNothing);
    let change = engine.link.change(set("sttUrl", "http://127.0.0.1:9111"));
    let why = soon("the end of the tries", change)
        .await
        .expect_err("no answer");
    assert!(
        matches!(why, ChangeError::NotSaved(NotSaved::Unconfirmed)),
        "{why:?}"
    );
    assert_eq!(
        why.to_string(),
        "LUCID could not confirm that the setting was saved. Check the current value."
    );
    let (_, first) = engine.got.try_recv().expect("it went out");
    let (_, second) = engine.got.try_recv().expect("and again");
    assert_eq!(second["id"], first["id"], "the same message");
}

/// The time of a try ends it, after the message has gone out: it may have been written.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_an_engine_reads_and_never_answers_is_unconfirmed() {
    let mut engine = stand_in(Does::Hangs);
    let change = engine.link.change(set("sttUrl", "http://127.0.0.1:9111"));
    let why = soon("the end of the try", change)
        .await
        .expect_err("no answer");
    assert!(
        matches!(why, ChangeError::NotSaved(NotSaved::Unconfirmed)),
        "{why:?}"
    );
    engine.got.try_recv().expect("it went out");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_while_no_proven_engine_is_up() {
    let mut imposter = stand_in(Does::NotTheEngine);
    let mut down = stand_in(Does::Confirms);
    down.engine
        .send_replace(EngineState::Down("it is starting".to_owned()));
    let mut another_process = stand_in(Does::IsAnotherProcess);
    let mut ended = stand_in(Does::HasEnded);
    let (at_imposter, at_none, at_another, at_ended) = soon("the end of the tries", async {
        tokio::join!(
            imposter.link.change(set("sttUrl", "a")),
            down.link.change(set("sttUrl", "a")),
            another_process.link.change(set("sttUrl", "a")),
            ended.link.change(set("sttUrl", "a")),
        )
    })
    .await;
    for why in [at_imposter, at_none, at_another, at_ended] {
        let why = why.expect_err("not sent");
        assert!(
            matches!(why, ChangeError::NotSaved(NotSaved::NotSaved)),
            "{why:?}"
        );
        assert_eq!(why.to_string(), "The setting was not saved. Try again.");
    }
    imposter
        .got
        .try_recv()
        .expect_err("it got the question and no more");
    down.got.try_recv().expect_err("nothing reached it");
    // Not even the question.
    another_process
        .got
        .try_recv()
        .expect_err("another process than the engine");
    ended
        .got
        .try_recv()
        .expect_err("its supervisor says it has ended");
}

/// The real engine, started by the supervisor on a home and a data folder of its own.
#[cfg(unix)]
mod real {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::PathBuf;
    use std::time::Duration;

    use lucid_engine::engine::{EngineCommand, FirstStart, HandOver, supervise};
    use lucid_engine::link::SocketFolder;
    use lucid_engine::old_engine::{InTheWay, OldEngine};
    use lucid_engine::owner_switch::OwnerSwitch;
    use lucid_engine::owners::OwnerTable;
    use lucid_engine::start_line::Told;
    use lucid_models::engine_discovery::{discovery_dir, discovery_path};
    use tokio::sync::oneshot;
    use tokio::task::JoinHandle;

    use super::*;

    /// A start of `desktop/dev.ts` takes seconds, on a loaded machine many.
    const START: Duration = Duration::from_secs(120);

    /// No earlier engine: the folder is new. The test takes no lock in the folder of whoever runs it.
    struct Alone;

    impl OldEngine for Alone {
        fn in_the_way(&mut self) -> impl Future<Output = Option<InTheWay>> + Send {
            std::future::ready(None)
        }

        fn started(&mut self, _socket: &Path) -> io::Result<()> {
            Ok(())
        }

        fn ended(&mut self) {}
    }

    struct Real {
        link: SettingsLink,
        file: PathBuf,
        data: PathBuf,
        port: u16,
        state: watch::Receiver<EngineState>,
        stop: oneshot::Sender<()>,
        run: JoinHandle<Result<(), String>>,
        _wanted: watch::Sender<OwnerTable>,
        _folder: Folder,
    }

    impl Real {
        #[expect(clippy::too_many_lines, reason = "one setup, read from top to bottom")]
        async fn start() -> Self {
            common::limit_run();
            let folder = Folder::new();
            let [home, data, ws] = ["home", "data", "ws"].map(|name| {
                let path = folder.0.join(name);
                std::fs::create_dir(&path).expect("a folder");
                path
            });
            let file = data.join("gui.json");
            // A key that the file holds itself, as on a machine without a key store, stays where it is.
            let settings =
                json!({ "workspace": ws, "theme": "start", "keys": { "A_KEY": "plain" } });
            std::fs::write(&file, settings.to_string()).expect("written");
            let vars = [
                ("HOME", home.clone().into_os_string()),
                ("USERPROFILE", home.clone().into_os_string()),
                ("LUCID_DATA_ROOT", data.clone().into_os_string()),
                ("LUCID_GUI_SETTINGS_FILE", file.clone().into_os_string()),
                ("LUCID_OMP_BIN", "/bin/false".into()),
                ("LUCID_JOB_OS_TASKS", "0".into()),
            ];
            // `env` becomes the engine: same process. Nothing of whoever runs the test reaches it.
            let mut args: Vec<OsString> = std::env::vars_os()
                .filter_map(|(name, _)| name.into_string().ok())
                .filter(|name| {
                    let theirs = ["LUCID_", "PI_", "OMP_"]
                        .iter()
                        .any(|p| name.starts_with(p));
                    theirs || name == "PORT"
                })
                .flat_map(|name| ["-u".into(), name.into()])
                .collect();
            args.extend(vars.iter().map(|(name, value)| {
                let mut both = OsString::from(format!("{name}="));
                both.push(value);
                both
            }));
            let engine = repo().join("native/crates/lucid-engine/tests/real_settings.ts");
            args.push(std::env::var_os("BUN").unwrap_or_else(|| "bun".into()));
            args.extend([
                "--preload".into(),
                engine.into_os_string(),
                repo().join("desktop/dev.ts").into_os_string(),
            ]);
            let command = EngineCommand {
                program: "env".into(),
                args,
                folder: repo(),
            };
            let port = free_port();
            let what = HandOver {
                public_port: port,
                nonce: "nonce-of-this-test".to_owned(),
                told: Told {
                    main_token: "m".repeat(64),
                    settings_token: Some(TOKEN.to_owned()),
                    ..Told::default()
                },
                internal_token: None,
                chat: std::sync::Arc::default(),
                personal_key: None,
            };
            let sockets = SocketFolder::new(&data, port).expect("a folder for socket files");
            let table = OwnerTable::embedded().with_owners(r#"{ "settings": "typescript" }"#);
            let (wanted, owners) = watch::channel(table.expect("owners"));
            let (mut switch, _served) = OwnerSwitch::new(&data, owners);
            let (state, seen) = watch::channel(EngineState::Down("it is starting".to_owned()));
            let (stop, stopped) = oneshot::channel();
            let run = tokio::spawn(async move {
                let stop = async {
                    let _ = stopped.await;
                };
                supervise(
                    command,
                    FirstStart::GiveUp,
                    what,
                    sockets,
                    &mut Alone,
                    &mut switch,
                    state,
                    stop,
                )
                .await
            });
            let path = settings_file(&home, &repo(), |name| {
                let value = &vars.iter().find(|(n, _)| *n == name)?.1;
                Some(value.clone())
            });
            assert_eq!(path, file, "the file the engine has");
            let mut up = seen.clone();
            let started = up.wait_for(|s| matches!(s, EngineState::Up(_)));
            drop(
                tokio::time::timeout(START, started)
                    .await
                    .expect("it starts in time")
                    .expect("it starts"),
            );
            Self {
                link: SettingsLink::new(seen.clone(), TOKEN, path),
                file,
                data,
                port,
                state: seen,
                stop,
                run,
                _wanted: wanted,
                _folder: folder,
            }
        }

        fn read(path: &Path) -> Value {
            serde_json::from_slice(&std::fs::read(path).expect("there")).expect("JSON")
        }

        fn settings(&self) -> Value {
            Self::read(&self.file)
        }

        /// The generation before.
        fn before(&self) -> Value {
            let mut name = self.file.clone().into_os_string();
            name.push(".bak");
            Self::read(Path::new(&name))
        }

        /// The process of the engine that published itself last, once that is not `not`.
        async fn pid(&self, not: u64) -> u64 {
            let folder = discovery_dir(self.data.to_str(), &self.data.with_file_name("home"));
            let file = discovery_path(&folder, self.port);
            tokio::time::timeout(START, async {
                loop {
                    let pid = std::fs::read(&file)
                        .ok()
                        .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
                        .and_then(|found| found["pid"].as_u64());
                    if let Some(pid) = pid.filter(|pid| *pid != not) {
                        return pid;
                    }
                    tokio::time::sleep(AGAIN).await;
                }
            })
            .await
            .expect("an engine publishes itself")
        }

        async fn stop(self) {
            let _ = self.stop.send(());
            soon("the engine's end", self.run)
                .await
                .expect("supervise ends")
                .expect("it had started");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts desktop/dev.ts: needs bun install in the root and in desktop/"]
    async fn the_real_engine_confirms_a_change_and_refuses_one_built_on_an_old_value() {
        let engine = Real::start().await;
        engine
            .link
            .change(|settings| {
                settings.insert("sttUrl".to_owned(), json!("http://127.0.0.1:9111"));
                settings.insert("reportRepos".to_owned(), json!(["/a/repo"]));
            })
            .await
            .expect("confirmed");
        let file = engine.settings();
        assert_eq!(file["sttUrl"], "http://127.0.0.1:9111");
        assert_eq!(file["reportRepos"], json!(["/a/repo"]));
        assert_eq!(file["theme"], "start");
        assert_eq!(file["keys"], json!({ "A_KEY": "plain" }));
        assert_eq!(engine.before()["sttUrl"], Value::Null);

        // The owner writes by rename, so a write gives the file another number.
        let written = std::fs::metadata(&engine.file).expect("there").ino();
        engine
            .link
            .change(set("sttUrl", "http://127.0.0.1:9111"))
            .await
            .expect("nothing to save");
        assert_eq!(
            std::fs::metadata(&engine.file).expect("there").ino(),
            written
        );

        let file = engine.file.clone();
        let refused = engine
            .link
            .change(move |settings| {
                // Somebody changes it after this program has read it.
                let mut elsewhere = Real::read(&file);
                elsewhere["sttUrl"] = json!("http://127.0.0.1:1");
                std::fs::write(&file, elsewhere.to_string()).expect("written");
                set("sttUrl", "http://127.0.0.1:2")(settings);
            })
            .await
            .expect_err("built on a value that is gone");
        assert!(
            matches!(refused, ChangeError::NotSaved(NotSaved::Changed)),
            "{refused:?}"
        );
        assert_eq!(
            refused.to_string(),
            "The setting was not saved: it was changed elsewhere. Check the current value."
        );
        assert_eq!(engine.settings()["sttUrl"], "http://127.0.0.1:1");
        engine.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts desktop/dev.ts: needs bun install in the root and in desktop/"]
    async fn a_restart_of_the_real_engine_in_the_middle_writes_the_change_once() {
        let mut engine = Real::start().await;
        engine
            .link
            .change(set("sttUrl", "http://127.0.0.1:1"))
            .await
            .expect("confirmed");
        let first = engine.pid(0).await;
        let die = engine.data.join("die-after-the-change");
        std::fs::write(&die, "").expect("written");
        engine
            .link
            .change(set("sttUrl", "http://127.0.0.1:2"))
            .await
            .expect("confirmed by the next engine");
        assert!(!die.exists(), "the engine ended after it had written");
        let second = engine.pid(first).await;
        let got = std::fs::read_to_string(engine.data.join("changes")).expect("noted");
        let got: Vec<Vec<&str>> = got.lines().map(|l| l.split(' ').collect()).collect();
        let [_, died, again] = &got[..] else {
            panic!("one change before, then one that was sent twice: {got:?}");
        };
        assert_eq!(died[0], first.to_string());
        assert_eq!(again[0], second.to_string());
        assert_eq!(again[1..], [died[1], "200"], "the same message, confirmed");
        assert_eq!(engine.settings()["sttUrl"], "http://127.0.0.1:2");
        // A second write would have put the new value here as well.
        assert_eq!(engine.before()["sttUrl"], "http://127.0.0.1:1");
        drop(
            soon(
                "the next engine",
                engine.state.wait_for(|s| matches!(s, EngineState::Up(_))),
            )
            .await
            .expect("supervise runs"),
        );
        engine.stop().await;
    }

    /// Asks the program at `addr` until the engine behind it is up, and gives the `data` of the answer.
    async fn told(addr: SocketAddr, method: &str, path: &str, body: &str) -> Value {
        let ui = "ui".repeat(32);
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {ui}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        tokio::time::timeout(START, async {
            loop {
                let mut client = connect_when_up(addr).await;
                let (status, _, answer) = client.ask(&request).await;
                if status == 200 {
                    let answer: Value = serde_json::from_slice(&answer).expect("JSON");
                    assert_eq!(answer["ok"], true, "{path}: {answer}");
                    return answer["data"].clone();
                }
                let answer = String::from_utf8_lossy(&answer);
                assert!([502, 503].contains(&status), "{path}: {status} {answer}");
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await
        .expect("an answer in time")
    }

    /// The program with the real engine: each answers its routes on one settings file that this program writes, and
    /// after a change of owners that the engine writes.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts desktop/dev.ts: needs bun install in the root and in desktop/"]
    async fn this_program_and_the_real_engine_change_one_file() {
        let folder = Folder::new();
        let base = std::fs::canonicalize(&folder.0).expect("real");
        let [data, one, two] = ["data", "one", "two"].map(|name| {
            let path = base.join(name);
            std::fs::create_dir(&path).expect("a folder");
            path
        });
        let old = base.join("home/.omp/lucid-gui.json");
        std::fs::create_dir_all(old.parent().expect("a folder")).expect("made");
        let settings = json!({ "workspace": one, "theme": "start" });
        std::fs::write(&old, settings.to_string()).expect("written");
        let owners = base.join("owners.json");
        std::fs::write(&owners, "{}").expect("written");
        common::limit_run();
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
        let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if ["LUCID_", "PI_", "OMP_"]
                .iter()
                .any(|p| name.starts_with(p))
            {
                program.env_remove(name);
            }
        }
        let mut program = program
            .args(["--port", &addr.port().to_string(), "--engine-folder"])
            .arg(repo())
            .arg("--owners")
            .arg(&owners)
            .args(["--", "bun", "--preload"])
            .arg(repo().join("desktop/scripts/settings_no_key_store.ts"))
            .arg(repo().join("desktop/dev.ts"))
            .env("LUCID_DATA_ROOT", &data)
            .env("LUCID_OMP_BIN", "/bin/false")
            .env("LUCID_JOB_OS_TASKS", "0")
            .env("LUCID_ENGINE_HANDOFF", "stdin")
            .env("HOME", base.join("home"))
            // No key store of this machine for this program either.
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
        let line = json!({ "v": 1, "mainToken": "ui".repeat(32), "settingsToken": TOKEN });
        let mut input = program.stdin.take().expect("piped");
        let sent = input.write_all(format!("{line}\n").as_bytes()).await;
        sent.expect("told");

        let file = data.join("lucid-gui.json");
        // The engine changes a setting, which this program writes.
        let body = json!({ "path": two }).to_string();
        let answer = told(addr, "POST", "/api/workspace", &body).await;
        assert_eq!(answer["current"], json!(two), "{answer}");
        let now = Real::read(&file);
        assert_eq!(
            (&now["workspace"], &now["theme"]),
            (&json!(two), &json!("start"))
        );
        // This program changes one, and the engine, which answers the lent route, has it.
        told(addr, "POST", "/api/ratelimits", r#"{ "enabled": true }"#).await;
        assert_eq!(Real::read(&file)["rateLimitProbe"], true);
        let seen = told(addr, "GET", "/api/ratelimits", "").await;
        assert_eq!(seen["enabled"], true, "{seen}");
        let first = told(addr, "GET", "/api/settings", "").await;

        // The engine owns them again: the same file, and the same answer.
        std::fs::write(&owners, r#"{ "settings": "typescript" }"#).expect("written");
        input.write_all(b"owners\n").await.expect("told");
        soon("the locks to be the engine's", async {
            while !free_lock(&data) {
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
        let second = told(addr, "GET", "/api/settings", "").await;
        assert_eq!(second, first);
        told(addr, "POST", "/api/ratelimits", r#"{ "enabled": false }"#).await;
        assert_ne!(Real::read(&file)["rateLimitProbe"], true);
        assert_eq!(Real::read(&old), settings, "the old file stays as it was");
        program.kill().await.expect("ends");
    }

    /// Whether no `lucid-engine-rs` has the group `settings` on `data`.
    fn free_lock(data: &Path) -> bool {
        lucid_base::common_lock::group_lock(data, "settings", Duration::ZERO)
            .expect("a lock file")
            .is_some()
    }
}
