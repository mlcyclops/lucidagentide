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
fn program(data: &Path, line: Option<Value>) -> (Child, SocketAddr) {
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
    ] {
        program.env_remove(name);
    }
    program
        .args(["--port", &addr.port().to_string(), "--engine-folder"])
        .arg(data)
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

    /// `supervise` in a task of its own, which holds what it borrows, until `stopped`.
    fn supervised(
        command: EngineCommand,
        what: HandOver,
        sockets: SocketFolder,
        mut switch: OwnerSwitch,
        state: watch::Sender<EngineState>,
        stopped: oneshot::Receiver<()>,
    ) -> JoinHandle<Result<(), String>> {
        tokio::spawn(async move {
            let stop = async {
                let _ = stopped.await;
            };
            let first = FirstStart::GiveUp;
            let (old, switch) = (&mut Alone, &mut switch);
            supervise(command, first, what, sockets, old, switch, state, stop).await
        })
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
            };
            let sockets = SocketFolder::new(&data, port).expect("a folder for socket files");
            let (wanted, owners) = watch::channel(OwnerTable::embedded());
            let (switch, _served) = OwnerSwitch::new(&data, owners);
            let (state, seen) = watch::channel(EngineState::Down("it is starting".to_owned()));
            let (stop, stopped) = oneshot::channel();
            let run = supervised(command, what, sockets, switch, state, stopped);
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
            let file = self
                .data
                .join(format!("engine-discovery-{}.json", self.port));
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
}
