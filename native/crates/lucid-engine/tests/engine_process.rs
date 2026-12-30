// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program itself, with an engine it starts: a stand-in run by bun, which ends with its parent by the engine's
//! own rule (`desktop/parent_watch.ts`).

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{
    AGAIN, Conn, ENGINE, Folder, connect, connect_when_up, free_port, listen_on_file, repo, soon,
};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

type Text = Arc<Mutex<Vec<u8>>>;

fn collect(mut from: impl AsyncRead + Unpin + Send + 'static) -> Text {
    let text = Text::default();
    let sink = Arc::clone(&text);
    tokio::spawn(async move {
        let mut buf = Vec::new();
        while matches!(from.read_buf(&mut buf).await, Ok(n) if n > 0) {
            sink.lock().await.append(&mut buf);
        }
    });
    text
}

struct Program {
    child: Child,
    addr: SocketAddr,
    out: Text,
    log: Text,
}

impl Program {
    /// A front door on `data` with the stand-in engine, and `env` on top.
    fn start(data: &Path, env: &[(&str, &str)]) -> Self {
        let watch = repo().join("desktop");
        let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
        Self::start_with(data, data, &engine, env)
    }

    /// One the app starts: with this line on its standard input.
    fn start_told(data: &Path, line: &str, env: &[(&str, &str)]) -> Self {
        let watch = repo().join("desktop");
        let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
        Self::spawn(free_port(), data, data, &engine, env, Some(line), &[]).read()
    }

    /// One the app starts, with `args` before the engine's folder.
    #[cfg(unix)]
    fn start_told_with(data: &Path, line: &str, env: &[(&str, &str)], args: &[&str]) -> Self {
        let watch = repo().join("desktop");
        let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
        Self::spawn(free_port(), data, data, &engine, env, Some(line), args).read()
    }

    /// One on this port. Its engine runs in a folder that is there, which `data` need not be.
    fn start_on(port: u16, data: &Path, line: Option<&str>, env: &[(&str, &str)]) -> Self {
        let (watch, folder) = (repo().join("desktop"), std::env::temp_dir());
        let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
        Self::spawn(port, data, &folder, &engine, env, line, &[]).read()
    }

    fn start_with(data: &Path, folder: &Path, engine: &[&str], env: &[(&str, &str)]) -> Self {
        Self::start_unread(data, folder, engine, env).read()
    }

    fn read(mut self) -> Self {
        let program = &mut self;
        program.out = collect(program.child.stdout.take().expect("piped"));
        program.log = collect(program.child.stderr.take().expect("piped"));
        self
    }

    /// With pipes for its output that nobody reads.
    fn start_unread(data: &Path, folder: &Path, engine: &[&str], env: &[(&str, &str)]) -> Self {
        Self::spawn(free_port(), data, folder, engine, env, None, &[])
    }

    fn spawn(
        port: u16,
        data: &Path,
        folder: &Path,
        engine: &[&str],
        env: &[(&str, &str)],
        line: Option<&str>,
        args: &[&str],
    ) -> Self {
        common::limit_run();
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
        for name in [
            "LUCID_MAIN_PID",
            "LUCID_PARENT_WATCH_MS",
            "LUCID_ENGINE_NONCE",
            "LUCID_MAIN_TOKEN",
            "LUCID_VAULT_MAIN_TOKEN",
            "LUCID_SETTINGS_TOKEN",
            "LUCID_ENGINE_HANDOFF",
            "LUCID_WHISPER_PORT",
            "LUCID_LANE_HOLDERS",
        ] {
            child.env_remove(name);
        }
        child.stdin(Stdio::null());
        if line.is_some() {
            child
                .env("LUCID_ENGINE_HANDOFF", "stdin")
                .stdin(Stdio::piped());
        }
        child
            .args(["--port", &addr.port().to_string()])
            .args(args)
            .arg("--engine-folder")
            .arg(folder)
            .arg("--")
            .args(engine)
            .env("LUCID_DATA_ROOT", data)
            // Never the helper of whoever runs the tests.
            .env("OMP_DAEMON_DIR", data)
            // It has a lock in the user's folder.
            .env("HOME", data.join("home"))
            .env("USERPROFILE", data.join("home"))
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = child.spawn().expect("starts");
        if let (Some(line), Some(mut input)) = (line, child.stdin.take()) {
            let line = format!("{line}\n");
            tokio::spawn(async move { input.write_all(line.as_bytes()).await });
        }
        Self {
            child,
            addr,
            out: Text::default(),
            log: Text::default(),
        }
    }

    /// Tells it to end, and waits for that.
    #[cfg(unix)]
    async fn stop(&mut self) {
        use rustix::process::{Pid, Signal, kill_process};
        let pid = self
            .child
            .id()
            .and_then(|id| Pid::from_raw(id.cast_signed()));
        kill_process(pid.expect("runs"), Signal::TERM).expect("it can be told to end");
        let status = soon("the end", self.child.wait()).await.expect("ends");
        assert!(status.success(), "{status}");
    }

    async fn ask(&self, target: &str) -> (u16, Value) {
        // One that has given up says why, and nobody waits for it.
        let gave_up = async {
            loop {
                let log = String::from_utf8_lossy(&self.log.lock().await).into_owned();
                assert!(!log.contains("cannot start: "), "{log}");
                tokio::time::sleep(AGAIN).await;
            }
        };
        let mut client = tokio::select! {
            client = connect_when_up(self.addr) => client,
            () = gave_up => unreachable!("it goes on or fails"),
        };
        let (code, _, body) = client
            .ask(format!(
                "POST {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: SECRET-header\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n\"SECRET-body\"",
                self.addr
            ))
            .await;
        (code, serde_json::from_slice(&body).expect("JSON"))
    }

    /// Asks until `done`; gives that answer, and the errors on the way.
    async fn until(&self, done: impl Fn(u16, &str) -> bool) -> (Value, Vec<String>) {
        let mut errors = Vec::new();
        let body = soon("the answer", async {
            loop {
                let (code, body) = self.ask("/env?t=SECRET-query").await;
                let error = body["error"].as_str().unwrap_or_default().to_owned();
                if done(code, &error) {
                    return body;
                }
                // 502 from an engine that is about to end.
                assert!([502, 503].contains(&code), "{body}");
                errors.push(error);
                tokio::time::sleep(AGAIN).await;
            }
        })
        .await;
        (body, errors)
    }

    async fn until_up(&self) -> (Value, Vec<String>) {
        self.until(|code, _| code == 200).await
    }
}

/// The socket file behind the front door, from an answer of the stand-in.
fn behind(answer: &Value) -> &Path {
    Path::new(answer["line"]["engineSocket"].as_str().expect("a path"))
}

/// Whether somebody listens on a socket file.
fn listens(file: &Path) -> bool {
    use socket2::{Domain, SockAddr, Socket, Type};
    let socket = Socket::new(Domain::UNIX, Type::STREAM, None).expect("a socket");
    let file = SockAddr::unix(file).expect("a path");
    socket.connect(&file).is_ok()
}

async fn closed(file: &Path) {
    soon("the engine's end", async {
        while listens(file) {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
}

/// omp's helper in `folder`, with one language server that has two users at the first look and one fewer at each later
/// one, down to `stay`. Gives what it is asked to stop.
#[cfg(unix)]
fn omp_helper(folder: &Path, stay: i32) -> std::sync::mpsc::Receiver<Value> {
    use std::io::{BufRead as _, BufReader, Write as _};
    std::fs::write(folder.join("token"), "0".repeat(64)).expect("written");
    let listener = std::os::unix::net::UnixListener::bind(folder.join("daemon.sock"));
    let listener = listener.expect("free");
    let (tell, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        let lines = BufReader::new(stream.try_clone().expect("the same")).lines();
        let mut leases = 2;
        for line in lines.map_while(Result::ok) {
            let request: Value = serde_json::from_str(&line).expect("JSON");
            let answer = match request["op"].as_str() {
                None => serde_json::json!({ "v": 1, "daemon": {} }),
                Some("list") => {
                    leases = (leases - 1).max(stay);
                    let unit = serde_json::json!({
                        "id": "lsp", "generation": "1", "state": "ready", "leases": leases,
                        "policy": { "hold": "leases" },
                    });
                    serde_json::json!({ "id": request["id"], "ok": true, "result": { "units": [unit] } })
                }
                Some(_) => {
                    let _ = tell.send(request);
                    return;
                }
            };
            writeln!(stream, "{answer}").expect("sent");
        }
    });
    stopped
}

#[tokio::test]
async fn it_starts_the_engine_and_starts_it_again_when_it_ends() {
    let data = Folder::new();
    let given = [
        (
            "LUCID_MAIN_TOKEN",
            "mainToken",
            "SECRET-main-token-of-this-start-0",
        ),
        (
            "LUCID_VAULT_MAIN_TOKEN",
            "vaultToken",
            "SECRET-vault-token-of-this-start",
        ),
        (
            "LUCID_SETTINGS_TOKEN",
            "settingsToken",
            "SECRET-settings-token-for-changes",
        ),
    ];
    let mut line = serde_json::json!({ "v": 1, "credentials": { "LUCID_A": "SECRET-credential" } });
    for (_, field, value) in given {
        line[field] = value.into();
    }
    // Tokens in its environment are not read, and do not reach the engine.
    let mut env = given
        .map(|(name, _, _)| (name, "SECRET-of-the-environment-0000000"))
        .to_vec();
    env.push(("LUCID_ENGINE_NONCE", "nonce-of-the-app"));
    let mut program = Program::start_told(&data.0, &line.to_string(), &env);
    let public = program.addr.port().to_string();
    let (first, errors) = program.until_up().await;
    assert!(
        errors.iter().all(|e| e.contains("it is starting")),
        "{errors:?}"
    );
    let (env, line) = (&first["env"], &first["line"]);
    assert_eq!(line["credentials"]["LUCID_A"], "SECRET-credential");
    for (name, field, value) in given {
        assert_eq!(line[field], value, "handed over: {field}");
        assert_eq!(env[name], Value::Null, "not in its environment: {name}");
    }
    let secret = env.as_object().expect("an environment").values();
    let secret = secret
        .filter_map(Value::as_str)
        .find(|v| v.contains("SECRET"));
    assert_eq!(secret, None, "under no other name either");
    assert_eq!(env["LUCID_ENGINE_NONCE"], "nonce-of-the-app");
    assert_eq!(
        line["publicPort"].to_string(),
        public,
        "the port clients know"
    );
    let folder = data.0.join(format!("engine-socket-{public}"));
    assert_eq!(behind(&first).parent(), Some(folder.as_path()));
    assert_eq!(
        env["LUCID_MAIN_PID"],
        program.child.id().expect("runs").to_string(),
        "the engine ends with the front door"
    );

    // The request that ends the engine is not repeated: the next engine would end as well.
    let (code, body) = program.ask("/die?t=SECRET-query").await;
    assert_eq!(
        (code, &body["code"]),
        (502, &Value::from("engine_no_answer")),
        "{body}"
    );
    let (second, errors) = program.until_up().await;
    assert_ne!(second["pid"], first["pid"], "a new engine");
    assert_eq!(second["beside"], false, "never beside the old one");
    assert_ne!(behind(&second), behind(&first), "another socket file");
    assert_eq!(second["line"]["mainToken"], first["line"]["mainToken"]);
    assert_ne!(
        second["line"]["engineSecret"], first["line"]["engineSecret"],
        "each start has its own secret"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("it ended with") && e.contains('7')),
        "the error names the reason: {errors:?}"
    );

    // An orderly end takes the engine along.
    #[cfg(unix)]
    {
        program.stop().await;
        assert!(
            !listens(behind(&second)),
            "the engine is gone when the front door is"
        );
        assert!(!behind(&second).exists(), "and so is its file");
    }
    let _ = program.child.kill().await;

    let log = String::from_utf8(program.log.lock().await.clone()).expect("UTF-8");
    let out = String::from_utf8(program.out.lock().await.clone()).expect("UTF-8");
    assert!(log.contains("POST /die: "), "{log}");
    assert!(
        out.contains("some other line") && out.contains("a later line"),
        "{out}"
    );
    for text in [&log, &out] {
        for never in ["SECRET", "nonce-of-the-app", &public] {
            assert!(!text.contains(never), "{never} was printed: {text}");
        }
    }
}

#[tokio::test]
async fn the_engine_runs_in_its_own_folder() {
    let (data, install) = (Folder::new(), Folder::new());
    let watch = repo().join("desktop");
    let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
    let program = Program::start_with(&data.0, &install.0, &engine, &[]);
    let (answer, _) = program.until_up().await;
    let real = |p: &Path| p.canonicalize().expect("it is there");
    let cwd = real(Path::new(answer["cwd"].as_str().expect("text")));
    let own = std::env::current_dir().expect("a folder");
    assert_eq!(cwd, real(&install.0), "where it is installed");
    assert_ne!(cwd, real(&own), "not the folder the front door runs in");
}

/// The group `bundled` comes from `desktop/` in the engine's folder, for the UI token of the start line.
#[tokio::test]
async fn the_guides_come_from_the_desktop_folder_of_the_engine() {
    let (data, install) = (Folder::new(), Folder::new());
    let guide = install.0.join("desktop/renderer/guides/openai_plans.html");
    std::fs::create_dir_all(guide.parent().expect("a folder")).expect("a folder");
    std::fs::write(&guide, "guide").expect("written");
    let watch = repo().join("desktop");
    let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
    let program = Program::spawn(
        free_port(),
        &data.0,
        &install.0,
        &engine,
        &[],
        Some(LINE),
        &[],
    )
    .read();
    program.until_up().await;
    let mut client = Conn::open(program.addr).await;
    let ask = |token: &str| {
        format!(
            "GET /api/guides HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n\r\n",
            program.addr
        )
    };
    let (code, _, body) = client.ask(ask("SECRET-main-token-of-this-start-0")).await;
    let body: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(code, 200, "{body}");
    let path = body["data"]["openai"].as_str().expect("the guide");
    assert_eq!(Path::new(path), guide);
    assert_eq!(client.ask(ask("SECRET-header")).await.0, 403);
}

#[tokio::test]
async fn the_engine_ends_with_a_killed_front_door_and_the_next_one_waits_for_that() {
    let data = Folder::new();
    let mut first = Program::start(&data.0, &[("TEST_SLOW_END", "1500")]);
    let (answer, _) = first.until_up().await;
    first.child.kill().await.expect("it can be killed");

    let second = Program::start_on(first.addr.port(), &data.0, None, &[]);
    let (next, errors) = second.until_up().await;
    assert_eq!(next["beside"], false, "two engines on one data folder");
    assert!(
        errors
            .iter()
            .any(|e| e.contains("an earlier LUCID engine still uses the data folder")),
        "{errors:?}"
    );
    closed(behind(&answer)).await;
}

/// Both ways to end an engine: it is asked, and killed only when it does not listen.
#[cfg(unix)]
#[tokio::test]
async fn the_engine_is_asked_to_end_and_killed_when_it_does_not() {
    for on_term in ["end", "ignore"] {
        let data = Folder::new();
        let mut program = Program::start(&data.0, &[("TEST_ON_TERM", on_term)]);
        let (answer, _) = program.until_up().await;
        program.stop().await;
        assert!(data.0.join("asked").exists(), "{on_term}: it was asked");
        assert!(!listens(behind(&answer)), "{on_term}: it is gone");
    }
}

#[tokio::test]
async fn output_that_nobody_reads_holds_up_nothing() {
    let data = Folder::new();
    let watch = repo().join("desktop");
    let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
    let noise = [("TEST_NOISE", "1")];
    let mut program = Program::start_unread(&data.0, &data.0, &engine, &noise);
    program.until_up().await;
    // Its own log as well: each of these is a line.
    let long = "x".repeat(5000);
    for _ in 0..500 {
        let request = format!(
            "GET http://a/{long} HTTP/1.1\r\nHost: {}\r\n\r\n",
            program.addr
        );
        let mut client = Conn::open(program.addr).await;
        assert_eq!(client.ask(request).await.0, 400);
    }
    // Far more than all the buffers on the way hold, so the engine's output is still being read.
    soon("the engine's output", async {
        loop {
            let (code, body) = program.ask("/env").await;
            assert_eq!(code, 200, "{body}");
            if body["printed"].as_u64().expect("a number") > 20_000_000 {
                return;
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    #[cfg(unix)]
    program.stop().await;
    let _ = program.child.kill().await;
}

/// More connections than the limit on open files allows that it was started with.
#[cfg(unix)]
#[tokio::test]
async fn it_may_open_as_many_files_as_its_connections_need() {
    let engine = common::SmallEngine::start(|mut c| async move {
        c.head().await;
        c.send("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n")
            .await;
        c.rest_of_it().await;
    })
    .await;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
    let mut child = Command::new("sh");
    child
        .args(["-c", r#"ulimit -S -n 64 && exec "$@""#, "sh"])
        .arg(env!("CARGO_BIN_EXE_lucid-engine-rs"))
        .args(["--port", &addr.port().to_string()])
        .args(["--attach", &engine.addr.port().to_string()])
        .env_remove("LUCID_MAIN_PID")
        .kill_on_drop(true);
    let mut child = child.spawn().expect("starts");
    let mut open = Vec::new();
    while open.len() < 50 {
        let mut client = connect_when_up(addr).await;
        let request = format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        client.send(request).await;
        let head = soon("a stream", client.head()).await.expect("a stream");
        assert_eq!(common::status(&head), 200, "stream {}", open.len());
        open.push(client);
    }
    child.kill().await.expect("it can be killed");
}

#[tokio::test]
async fn it_listens_on_this_machine_only() {
    let data = Folder::new();
    let program = Program::start(&data.0, &[]);
    program.until_up().await;
    // The address this machine has in its network, if any. Nothing is sent.
    let route = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    });
    let mut others = vec![std::net::IpAddr::from([127, 0, 0, 2])];
    others.extend(route.ok().map(|a| a.ip()));
    for ip in others {
        let there = connect((ip, program.addr.port()).into());
        let there = tokio::time::timeout(Duration::from_secs(2), there).await;
        assert!(!matches!(there, Ok(Ok(_))), "reachable on {ip}");
    }
}

/// The note of an engine that is gone, and one that nobody can read.
#[tokio::test]
async fn a_note_without_an_engine_holds_up_nothing() {
    for whole in [true, false] {
        let (data, port) = (Folder::new(), free_port());
        let gone = data.0.join("gone.sock");
        let note = serde_json::json!({ "v": 1, "socket": gone, "public": 5319, "nonce": "n" });
        let note = if whole {
            note.to_string()
        } else {
            "{".to_owned()
        };
        let path = data.0.join(format!("lucid-front-door-{port}.json"));
        std::fs::write(&path, &note).expect("written");
        let mut program = Program::start_on(port, &data.0, None, &[]);
        program.until_up().await;
        let now = std::fs::read_to_string(&path).expect("the new engine's note");
        assert_ne!(now, note, "it names the engine that runs");
        // An orderly end takes the note along.
        #[cfg(unix)]
        {
            program.stop().await;
            assert!(!path.exists(), "nothing is left to ask for");
        }
        let _ = program.child.kill().await;
    }
}

#[tokio::test]
async fn it_ends_with_the_program_that_started_it() {
    let data = Folder::new();
    let mut parent = Command::new("bun");
    parent
        .args(["-e", "setTimeout(() => {}, 600_000)"])
        .kill_on_drop(true);
    let mut parent = parent.spawn().expect("starts");
    let pid = parent.id().expect("runs").to_string();
    let env = [
        ("LUCID_MAIN_PID", pid.as_str()),
        ("LUCID_PARENT_WATCH_MS", "100"),
        // A program of the engine's that outlives it for 20 s and keeps its output open.
        ("TEST_GRANDCHILD", "1"),
    ];
    let mut program = Program::start(&data.0, &env);
    let (answer, _) = program.until_up().await;
    let began = std::time::Instant::now();
    parent.kill().await.expect("it can be killed");
    let status = soon("the end", program.child.wait()).await.expect("ends");
    assert!(status.success(), "{status}");
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "it waits for nobody"
    );
    closed(behind(&answer)).await;
}

#[cfg(unix)]
#[tokio::test]
async fn after_a_killed_app_it_settles_omps_helper() {
    let data = Folder::new();
    let stopped = omp_helper(&data.0, 0);
    let mut parent = Command::new("bun");
    parent
        .args(["-e", "setInterval(() => {}, 1000)"])
        .kill_on_drop(true);
    let mut parent = parent.spawn().expect("starts");
    let pid = parent.id().expect("runs").to_string();
    let mut program = Program::start(&data.0, &[("LUCID_MAIN_PID", pid.as_str())]);
    program.until_up().await;
    assert!(stopped.try_recv().is_err(), "nothing while the app runs");
    parent.kill().await.expect("it can be killed");
    soon("the end", program.child.wait()).await.expect("ends");
    let asked = stopped.try_recv().expect("it was asked");
    assert_eq!(
        (&asked["op"], &asked["unit"]),
        (&"stop".into(), &"lsp".into())
    );
}

/// A `git` that takes 8 s, found before any other, and a session in a repository under the home folder, so that a count
/// of the code activity is under way for that long. Gives `PATH` with it in front.
#[cfg(unix)]
fn slow_git(data: &Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let (repo, bin) = (data.join("home/repo"), data.join("bin"));
    let sessions = data.join("home/.omp/agent/sessions/w");
    for folder in [&repo.join(".git"), &bin, &sessions] {
        std::fs::create_dir_all(folder).expect("made");
    }
    let session = serde_json::json!({ "type": "session", "cwd": repo });
    std::fs::write(sessions.join("1.jsonl"), format!("{session}\n")).expect("written");
    let git = bin.join("git");
    std::fs::write(&git, "#!/bin/sh\nsleep 8\nexit 1\n").expect("written");
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = std::env::var("PATH").expect("PATH");
    format!("{}:{path}", bin.to_str().expect("UTF-8"))
}

/// The app was killed while a request still writes: the locks of its groups and of its port stay with the program until it
/// has ended.
#[cfg(unix)]
#[tokio::test]
async fn after_a_killed_app_its_locks_are_held_until_the_program_has_ended() {
    let data = Folder::new();
    // The language server keeps a user, so the program stays a while after its engine.
    let _stopped = omp_helper(&data.0, 1);
    let path = slow_git(&data.0);
    let owners = data.0.join("owners.json");
    std::fs::write(&owners, r#"{ "usage": "rust" }"#).expect("written");
    let mut parent = Command::new("bun");
    parent
        .args(["-e", "setInterval(() => {}, 1000)"])
        .kill_on_drop(true);
    let mut parent = parent.spawn().expect("starts");
    let pid = parent.id().expect("runs").to_string();
    let env = [("LUCID_MAIN_PID", pid.as_str()), ("PATH", path.as_str())];
    let desktop = repo().join("desktop");
    let engine = ["bun", "-e", ENGINE, desktop.to_str().expect("UTF-8")];
    let port = free_port();
    let args = ["--owners", owners.to_str().expect("UTF-8")];
    let folder = std::env::temp_dir();
    let mut program =
        Program::spawn(port, &data.0, &folder, &engine, &env, Some(LINE), &args).read();
    program.until_up().await;
    let mut client = connect_when_up(program.addr).await;
    client
        .send(format!(
            "GET /api/code-activity?count=1 HTTP/1.1\r\nHost: {}\r\nx-lucid-token: SECRET-main-token-of-this-start-0\r\n\r\n",
            program.addr
        ))
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let locks = ["usage".to_owned(), format!("front-door-{port}")];
    let free = |group: &str| {
        let lock = lucid_base::common_lock::group_lock(&data.0, group, Duration::ZERO);
        lock.expect("a lock file").is_some()
    };
    assert!(!free(&locks[0]) && !free(&locks[1]), "held while it runs");
    let began = std::time::Instant::now();
    parent.kill().await.expect("it can be killed");
    soon("the end", async {
        while program.child.try_wait().expect("asked").is_none() {
            if let Some(group) = locks.iter().find(|group| free(group)) {
                // The system lets go of a lock just before the end of its process is seen.
                let ended = tokio::time::timeout(Duration::from_millis(500), program.child.wait());
                assert!(
                    ended.await.is_ok(),
                    "{group} is free and the program runs on"
                );
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    let stayed = began.elapsed();
    assert!(stayed > Duration::from_secs(1), "{stayed:?}");
}

#[tokio::test]
async fn an_engine_without_the_nonce_or_the_secret_of_its_start_gets_nothing() {
    for other in ["TEST_NONCE", "TEST_SECRET"] {
        let data = Folder::new();
        let program = Program::start(&data.0, &[(other, "another")]);
        let (body, _) = program
            .until(|code, error| code == 200 || error.contains("not the engine that was started"))
            .await;
        assert_eq!(body["code"], "engine_down", "{other}: {body}");
    }
}

#[tokio::test]
async fn an_engine_that_does_not_hold_its_groups_gets_nothing() {
    let data = Folder::new();
    let _held = lucid_base::common_lock::group_lock(&data.0, "center", Duration::ZERO)
        .expect("a lock")
        .expect("free");
    let program = Program::start(&data.0, &[("TEST_NO_LOCKS", "1")]);
    let (body, _) = program
        .until(|code, error| code == 200 || error.contains("from different releases"))
        .await;
    assert_eq!(body["code"], "engine_down", "{body}");
}

#[tokio::test]
async fn an_engine_that_cannot_start_is_named_as_the_reason() {
    let data = Folder::new();
    let program = Program::start_with(&data.0, &data.0, &["lucid-no-such-program"], &[]);
    let (body, _) = program
        .until(|_, error| error.contains("it could not be started"))
        .await;
    assert_eq!(body["code"], "engine_down", "{body}");
}

#[tokio::test]
async fn an_engine_of_somebody_else_is_used_only_when_told_to() {
    let engine = common::SmallEngine::start(|mut c| async move {
        while c.head().await.is_some() {
            c.send("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .await;
        }
    })
    .await;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
    let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
    child
        .args(["--port", &addr.port().to_string()])
        .args(["--attach", &engine.addr.port().to_string()])
        .env_remove("LUCID_MAIN_PID")
        .kill_on_drop(true);
    let mut child = child.spawn().expect("starts");
    let request = format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    let (code, _, _) = connect_when_up(addr).await.ask(request).await;
    assert_eq!(code, 200, "it was told to");
    child.kill().await.expect("it can be killed");
}

#[tokio::test]
async fn a_taken_port_and_wrong_arguments_stop_the_start() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("binds");
    let port = taken.local_addr().expect("bound").port().to_string();
    let run = async |args: &[&str]| {
        let mut program = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
        program.args(args).stderr(Stdio::piped());
        let out = program
            .spawn()
            .expect("starts")
            .wait_with_output()
            .await
            .expect("runs");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.code(), error)
    };
    // The app reads 48 as "the port is taken".
    let (code, error) = run(&["--port", &port, "--attach", "1"]).await;
    assert_eq!(code, Some(48), "{error}");
    let folder = repo();
    let folder = folder.to_str().expect("UTF-8");
    for args in [
        &[][..],
        &["--port", "0", "--attach", "1"],
        &["--port", "5"],
        &["--port", "5", "--engine-folder", folder],
        &["--port", "5", "--engine-folder", folder, "--"],
        &["--port", "5", "--", "bun"],
        &["--port", "5", "--engine-folder", "desktop", "--", "bun"],
        &["--port", "5", "--engine-folder", folder, "--", "./engine"],
        &[
            "--port",
            "5",
            "--engine-folder",
            folder,
            "--attach",
            "1",
            "--",
            "bun",
        ],
        &["--what", "1"],
    ] {
        let (code, error) = run(args).await;
        assert_eq!(code, Some(1), "{args:?}");
        assert!(error.contains("usage:"), "{error}");
    }
}

const LINE: &str = r#"{"v":1,"mainToken":"SECRET-main-token-of-this-start-0"}"#;

/// Waits for the end of a front door that gives up, and gives its code and its log.
async fn gives_up(program: &mut Program) -> (Option<i32>, String) {
    let status = soon("the end", program.child.wait()).await.expect("ends");
    let log = soon("the reason", async {
        loop {
            let log = String::from_utf8_lossy(&program.log.lock().await).into_owned();
            if log.contains("cannot start: ") && log.ends_with('\n') {
                return log;
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    (status.code(), log)
}

#[tokio::test]
async fn a_line_that_does_not_fit_stops_the_start() {
    let data = Folder::new();
    for (line, reason) in [
        ("SECRET", "not a JSON object"),
        (
            r#"{"v":1,"mainToken":"SECRET-too-short"}"#,
            "mainToken is missing",
        ),
        (
            r#"{"v":1,"mainToken":"SECRET-main-token-of-this-start-0","vaultToken":"SECRET with spaces, long enough otherwise"}"#,
            "vaultToken is missing",
        ),
    ] {
        let mut program = Program::start_told(&data.0, line, &[]);
        let (code, log) = gives_up(&mut program).await;
        assert_eq!(code, Some(1), "{log}");
        assert!(log.contains(reason) && !log.contains("SECRET"), "{log}");
    }
    assert!(!data.0.join("last-pid").exists(), "no engine was started");
}

/// The app's user is told at once, and not after half a minute of tries.
#[tokio::test]
async fn an_app_is_told_when_the_first_start_fails() {
    let data = Folder::new();
    let mut program = Program::start_told(&data.0, LINE, &[("TEST_FAIL", "1")]);
    let (code, log) = gives_up(&mut program).await;
    assert_eq!(code, Some(1), "{log}");
    // What the engine wrote is on the standard output, and the standard error holds the front door's own lines only.
    let said = "a reason of its own";
    let out = soon("the engine's line", async {
        loop {
            let out = String::from_utf8_lossy(&program.out.lock().await).into_owned();
            if out.contains(said) {
                return out;
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    assert!(!log.contains(said), "{out}\n{log}");
    assert!(log.lines().all(|l| l.starts_with("[front-door] ")), "{log}");
    assert!(
        log.contains("cannot start: it ended with") && log.contains('3'),
        "{log}"
    );
    assert_eq!(log.matches("the TypeScript engine starts").count(), 1);
}

/// Two front doors on one data folder and two ports, as two LUCIDs are: each has an engine and files of its own, and
/// what exists only once stays with the first.
#[tokio::test]
async fn front_doors_on_two_ports_share_a_data_folder() {
    let data = Folder::new();
    let first = Program::start_told(&data.0, LINE, &[]);
    let (answer, _) = first.until_up().await;
    let second = Program::start_told(&data.0, LINE, &[]);
    let (other, _) = second.until_up().await;
    assert_ne!(other["pid"], answer["pid"], "an engine of its own");
    assert_ne!(behind(&other).parent(), behind(&answer).parent());
    let note = |door: &Program| {
        let name = format!("lucid-front-door-{}.json", door.addr.port());
        std::fs::read_to_string(data.0.join(name)).expect("its note")
    };
    assert_ne!(note(&first), note(&second));
    let (env, others) = (&answer["env"], &other["env"]);
    assert_eq!(env["LUCID_LANE_HOLDERS"], Value::Null);
    assert_eq!(env["LUCID_WHISPER_PORT"], Value::Null);
    assert_eq!(others["LUCID_LANE_HOLDERS"], "0", "the first one has them");
    let port = others["LUCID_WHISPER_PORT"].as_str().expect("a port");
    assert!(
        port != "9111" && port.parse::<u16>().is_ok_and(|p| p > 0),
        "{port}"
    );
    let (after, _) = first.until_up().await;
    assert_eq!(after["pid"], answer["pid"], "the first one is untouched");
    assert!(behind(&after).exists(), "with its socket file");
}

/// The agents of the folder stay with the LUCID that has them, also after it ended: they wait for its next start. The one
/// beside it, whose engine starts anew meanwhile, does not take them.
#[tokio::test]
async fn an_engine_that_starts_again_takes_no_agents_of_another_lucid() {
    let data = Folder::new();
    let holders = |answer: &Value| answer["env"]["LUCID_LANE_HOLDERS"].clone();
    let mut first = Program::start(&data.0, &[]);
    let (had, _) = first.until_up().await;
    assert_eq!(holders(&had), Value::Null);
    // Its own engine keeps them when it starts again.
    first.ask("/die").await;
    let (had, _) = first.until_up().await;
    assert_eq!(holders(&had), Value::Null);
    let second = Program::start(&data.0, &[]);
    let (before, _) = second.until_up().await;
    assert_eq!(holders(&before), "0");
    first.child.kill().await.expect("it ends");
    second.ask("/die").await;
    let (after, _) = second.until_up().await;
    assert_ne!(after["pid"], before["pid"]);
    assert_eq!(holders(&after), "0");
    let back = Program::start(&data.0, &[]);
    let (back, _) = back.until_up().await;
    assert_eq!(holders(&back), Value::Null, "the next start has them");
}

/// Many started in one moment.
#[tokio::test]
async fn many_front_doors_at_once_each_start_an_engine() {
    let data = Folder::new();
    let doors: Vec<_> = (0..5).map(|_| Program::start(&data.0, &[])).collect();
    let mut engines = std::collections::HashSet::new();
    let mut with_holders = 0;
    for door in &doors {
        let (answer, _) = door.until_up().await;
        engines.insert(answer["pid"].to_string());
        with_holders += usize::from(answer["env"]["LUCID_LANE_HOLDERS"].is_null());
    }
    assert_eq!((engines.len(), with_holders), (doors.len(), 1));
}

/// The lock of a port, held by this test as by another LUCID.
fn hold(data: &Path, port: u16) -> lucid_base::common_lock::FileLock {
    let lock =
        lucid_base::common_lock::group_lock(data, &format!("front-door-{port}"), Duration::ZERO);
    lock.expect("a lock").expect("it is free")
}

#[tokio::test]
async fn a_start_waits_for_another_lucid_on_its_port_and_names_it() {
    let (data, port) = (Folder::new(), free_port());
    let lock = hold(&data.0, port);
    let mut program = Program::start_on(port, &data.0, Some(LINE), &[]);
    let named = format!("another LUCID on port {port} uses the data folder");
    program
        .until(|_, error| error.contains(&named) && error.contains("close it to go on here"))
        .await;
    drop(lock);
    program.until_up().await;
    let _ = program.child.kill().await;

    let (data, port) = (Folder::new(), free_port());
    let _lock = hold(&data.0, port);
    let mut program = Program::start_on(port, &data.0, Some(LINE), &[]);
    let (code, log) = gives_up(&mut program).await;
    assert_eq!(code, Some(1), "{log}");
    let named = format!("another LUCID on port {port} uses the data folder");
    assert!(log.contains(&named), "{log}");
    assert!(log.contains("; close it, and then try again"), "{log}");
    assert!(!log.contains("the TypeScript engine starts"), "{log}");
}

/// Waiting would not help, so it does not.
#[tokio::test]
async fn a_data_folder_that_cannot_be_used_ends_the_start_at_once() {
    let place = Folder::new();
    let file = place.0.join("file");
    std::fs::write(&file, "").expect("written");
    let port = free_port();
    let locked = place.0.join("locked");
    // A folder where the lock file belongs.
    let in_the_way = locked.join(format!("locks/front-door-{port}.lock"));
    std::fs::create_dir_all(in_the_way).expect("a folder");
    for (data, why) in [
        (file.join("data"), "cannot be made"),
        (locked, "cannot be locked"),
    ] {
        let mut program = Program::start_on(port, &data, Some(LINE), &[]);
        let (code, log) = gives_up(&mut program).await;
        assert_eq!(code, Some(1), "{log}");
        assert!(log.contains(why), "{log}");
        assert!(log.contains(data.to_str().expect("UTF-8")), "{log}");
        assert!(!log.contains("waiting: "), "at once: {log}");
    }
}

/// What a program got that took the engine's place.
#[derive(Default)]
struct Taken {
    seen: AtomicUsize,
    places: AtomicUsize,
    connections: AtomicUsize,
    bytes: AtomicUsize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    EngineEnded,
    AtOnce,
}

/// A program of the same user that listens on every socket file of an engine it finds, in place of the engine.
fn take_every_place(folder: &Path, when: When) -> Arc<Taken> {
    let taken = Arc::<Taken>::default();
    let (folder, all) = (folder.to_owned(), Arc::clone(&taken));
    tokio::spawn(async move {
        // Every file it has seen, also one that is gone again, and whether it took it.
        let mut seen: Vec<(PathBuf, bool)> = Vec::new();
        loop {
            tokio::time::sleep(Duration::from_millis(1)).await;
            let files = std::fs::read_dir(&folder).into_iter().flatten().flatten();
            for file in files.map(|f| f.path()) {
                if seen.iter().all(|(known, _)| *known != file) {
                    seen.push((file, false));
                    all.seen.fetch_add(1, Ordering::SeqCst);
                }
            }
            for (file, mine) in &mut seen {
                if *mine || (when == When::EngineEnded && listens(file)) {
                    continue;
                }
                let _ = std::fs::remove_file(&*file);
                let Ok(mut connections) = listen_on_file(file) else {
                    continue;
                };
                *mine = true;
                all.places.fetch_add(1, Ordering::SeqCst);
                let all = Arc::clone(&all);
                tokio::spawn(async move {
                    while let Some(stream) = connections.recv().await {
                        all.connections.fetch_add(1, Ordering::SeqCst);
                        let all = Arc::clone(&all);
                        tokio::spawn(async move {
                            let got = Conn::new(stream).rest_of_it().await.len();
                            all.bytes.fetch_add(got, Ordering::SeqCst);
                        });
                    }
                });
            }
        }
    });
    taken
}

#[tokio::test]
async fn a_program_that_takes_the_engines_place_gets_nothing() {
    for when in [When::EngineEnded, When::AtOnce] {
        let data = Folder::new();
        let mut program = Program::start(&data.0, &[]);
        program.until_up().await;
        let taken = take_every_place(
            &data
                .0
                .join(format!("engine-socket-{}", program.addr.port())),
            when,
        );
        let of = |n: &AtomicUsize| n.load(Ordering::SeqCst);
        if when == When::EngineEnded {
            soon("the file to be seen", async {
                while of(&taken.seen) == 0 {
                    tokio::time::sleep(AGAIN).await;
                }
            })
            .await;
            let (code, body) = program.ask("/die").await;
            assert_eq!(code, 502, "{body}");
        } else {
            soon("the place to be taken", async {
                while of(&taken.places) == 0 {
                    tokio::time::sleep(AGAIN).await;
                }
            })
            .await;
        }
        let began = std::time::Instant::now();
        while began.elapsed() < Duration::from_secs(3) {
            // Several at once: one of them has a kept connection, the others need new ones.
            let ask = || program.ask("/env?t=SECRET-query");
            for (code, body) in <[_; 3]>::from(tokio::join!(ask(), ask(), ask())) {
                assert!([200, 502, 503].contains(&code), "{body}");
            }
            tokio::time::sleep(AGAIN).await;
        }
        assert!(of(&taken.places) > 0, "{when:?}: it took a place");
        assert_eq!(of(&taken.bytes), 0, "{when:?}: it got something");
        if when == When::AtOnce {
            assert!(of(&taken.connections) > 0, "it was connected to");
        }
        let _ = program.child.kill().await;
    }
}

/// A whisper-server it started ends with it. The server is a stand-in on a free port, so nothing that runs here is reaped.
#[cfg(unix)]
#[tokio::test]
async fn the_whisper_server_it_started_ends_with_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let data = Folder::new();
    let whisper = data.0.join("home/.omp/whisper");
    std::fs::create_dir_all(&whisper).expect("made");
    std::fs::write(whisper.join("ggml-tiny.en.bin"), "w").expect("written");
    let (script, pid_file) = (data.0.join("server.ts"), data.0.join("server.pid"));
    std::fs::write(
        &script,
        r#"const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
           Bun.serve({ hostname: "127.0.0.1", port, fetch: () => Response.json({ status: "ok" }) });"#,
    )
    .expect("written");
    let server = data.0.join("whisper-server");
    std::fs::write(
        &server,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec bun '{}' \"$@\"\n",
            pid_file.display(),
            script.display()
        ),
    )
    .expect("written");
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755))
        .expect("made runnable");
    let owners = data.0.join("owners.json");
    std::fs::write(&owners, r#"{"voice":"rust"}"#).expect("written");
    let port = free_port().to_string();
    let env = [
        ("LUCID_WHISPER_BIN", server.to_str().expect("UTF-8")),
        ("LUCID_WHISPER_PORT", port.as_str()),
    ];
    let mut program = Program::start_told_with(
        &data.0,
        LINE,
        &env,
        &["--owners", owners.to_str().expect("UTF-8")],
    );
    program.until_up().await;
    let mut client = connect_when_up(program.addr).await;
    let (code, _, body) = soon(
        "the start",
        client.ask(format!(
            "POST /api/whisper/start HTTP/1.1\r\nHost: {}\r\nx-lucid-token: SECRET-main-token-of-this-start-0\r\n\
             Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}",
            program.addr
        )),
    )
    .await;
    let answer: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!((code, &answer["ok"]), (200, &Value::Bool(true)), "{answer}");
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("the server says its process id")
        .trim()
        .parse()
        .expect("a number");
    let alive = || {
        rustix::process::test_kill_process(
            rustix::process::Pid::from_raw(pid).expect("a process id"),
        )
        .is_ok()
    };
    assert!(alive(), "the server runs");
    program.stop().await;
    soon("the end of the server", async {
        while alive() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
}
