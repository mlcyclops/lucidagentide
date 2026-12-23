// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program itself, with an engine it starts: a stand-in run by bun, which ends with its parent by the engine's
//! own rule (`desktop/parent_watch.ts`).

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use common::{AGAIN, Conn, connect, connect_when_up, repo, soon};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt as _};
use tokio::net::{TcpListener, TcpSocket};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const ENGINE: &str = r#"
const { existsSync, readFileSync, writeFileSync } = require("node:fs");
const { parentAlive, parentWatchConfig } = await import(process.argv.at(-1));
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
const last = process.env.LUCID_DATA_ROOT + "/last-pid";
const beside = existsSync(last) && alive(Number(readFileSync(last, "utf8")));
writeFileSync(last, String(process.pid));
const watch = parentWatchConfig(process.env, process.pid);
const timer = setInterval(() => {
  if (parentAlive(watch.pid, (pid) => process.kill(pid, 0))) return;
  clearInterval(timer);
  setTimeout(() => process.exit(0), Number(process.env.TEST_SLOW_END ?? 0));
}, watch.intervalMs);
const publicPort = process.env.LUCID_PUBLIC_PORT;
if (process.env.TEST_ON_TERM) process.on("SIGTERM", () => {
  writeFileSync(process.env.LUCID_DATA_ROOT + "/asked", "");
  if (process.env.TEST_ON_TERM === "end") process.exit(0);
});
if (process.env.TEST_GRANDCHILD) Bun.spawn([process.execPath, "-e", "setTimeout(() => {}, 20000)"], { stdio: ["ignore", "inherit", "ignore"] });
let printed = 0;
if (process.env.TEST_NOISE) setInterval(() => { for (let i = 0; i < 200; i++) { printed += 1000; console.log("n".repeat(999)); } }, 1);
const server = Bun.serve({ port: Number(process.env.PORT), hostname: "127.0.0.1", fetch(req) {
  if (req.headers.get("host") !== "127.0.0.1:" + publicPort) return new Response("forbidden", { status: 403 });
  const path = new URL(req.url).pathname;
  if (path === "/api/health") return Response.json({ ok: true, nonce: process.env.TEST_NONCE ?? process.env.LUCID_ENGINE_NONCE });
  if (path === "/die") process.exit(7);
  return Response.json({ env: process.env, pid: process.pid, port: server.port, cwd: process.cwd(), beside, printed });
} });
console.log("some other line");
console.log(`[engine] listening on private port ${server.port}, given out as ${publicPort}`);
console.log("a later line");
"#;

/// A temporary folder that goes with the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("lucid-engine-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A free port below the range from which the system takes ports for outgoing connections: one from that range could be
/// gone again before the program under test has it.
fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = std::process::id()
            .wrapping_mul(61)
            .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        let port = 20_000 + u16::try_from(n % 12_000).expect("small");
        // Bound and never listening. A process that another test starts at this moment holds a copy for an instant, and a
        // client could connect to a copy that listens.
        let socket = TcpSocket::new_v4().expect("a socket");
        #[cfg(unix)]
        socket.set_reuseaddr(true).expect("the program sets it too");
        if socket.bind((Ipv4Addr::LOCALHOST, port).into()).is_ok() {
            return port;
        }
    }
}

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
        let watch = repo().join("desktop").join("parent_watch.ts");
        let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
        Self::start_with(data, data, &engine, env)
    }

    fn start_with(data: &Path, folder: &Path, engine: &[&str], env: &[(&str, &str)]) -> Self {
        let mut program = Self::start_unread(data, folder, engine, env);
        program.out = collect(program.child.stdout.take().expect("piped"));
        program.log = collect(program.child.stderr.take().expect("piped"));
        program
    }

    /// With pipes for its output that nobody reads.
    fn start_unread(data: &Path, folder: &Path, engine: &[&str], env: &[(&str, &str)]) -> Self {
        common::limit_run();
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, free_port()));
        let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
        for name in [
            "LUCID_MAIN_PID",
            "LUCID_PARENT_WATCH_MS",
            "LUCID_ENGINE_NONCE",
        ] {
            child.env_remove(name);
        }
        let child = child
            .args(["--port", &addr.port().to_string(), "--engine-folder"])
            .arg(folder)
            .arg("--")
            .args(engine)
            .env("LUCID_DATA_ROOT", data)
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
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
        let mut client = connect_when_up(self.addr).await;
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

/// The address behind the front door, from an answer of the stand-in.
fn private(answer: &Value) -> SocketAddr {
    let port = answer["port"].as_u64().and_then(|p| u16::try_from(p).ok());
    (Ipv4Addr::LOCALHOST, port.expect("a port")).into()
}

async fn closed(addr: SocketAddr) {
    soon("the engine's end", async {
        while connect(addr).await.is_ok() {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
}

#[tokio::test]
async fn it_starts_the_engine_and_starts_it_again_when_it_ends() {
    let data = Folder::new();
    let given = [
        ("LUCID_MAIN_TOKEN", "SECRET-token"),
        ("LUCID_VAULT_MAIN_TOKEN", "SECRET-vault-token"),
        ("LUCID_ENGINE_NONCE", "nonce-of-the-app"),
    ];
    let mut program = Program::start(&data.0, &given);
    let public = program.addr.port().to_string();
    let (first, errors) = program.until_up().await;
    assert!(
        errors.iter().all(|e| e.contains("it is starting")),
        "{errors:?}"
    );
    let env = &first["env"];
    for (name, value) in given {
        assert_eq!(env[name], value, "handed over: {name}");
    }
    assert_eq!(env["PORT"], "0", "a port of the engine's choice");
    assert_eq!(
        env["LUCID_PUBLIC_PORT"],
        public.as_str(),
        "the port clients know"
    );
    assert_eq!(
        env["LUCID_MAIN_PID"],
        program.child.id().expect("runs").to_string(),
        "the engine ends with the front door"
    );
    assert_ne!(first["port"].to_string(), public, "a private port");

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
            connect(private(&second)).await.is_err(),
            "the engine is gone when the front door is"
        );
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
    let watch = repo().join("desktop").join("parent_watch.ts");
    let engine = ["bun", "-e", ENGINE, watch.to_str().expect("UTF-8")];
    let program = Program::start_with(&data.0, &install.0, &engine, &[]);
    let (answer, _) = program.until_up().await;
    let real = |p: &Path| p.canonicalize().expect("it is there");
    let cwd = real(Path::new(answer["cwd"].as_str().expect("text")));
    let own = std::env::current_dir().expect("a folder");
    assert_eq!(cwd, real(&install.0), "where it is installed");
    assert_ne!(cwd, real(&own), "not the folder the front door runs in");
}

#[tokio::test]
async fn the_engine_ends_with_a_killed_front_door_and_the_next_one_waits_for_that() {
    let data = Folder::new();
    let mut first = Program::start(&data.0, &[("TEST_SLOW_END", "1500")]);
    let (answer, _) = first.until_up().await;
    first.child.kill().await.expect("it can be killed");

    let second = Program::start(&data.0, &[]);
    let (next, errors) = second.until_up().await;
    assert_eq!(next["beside"], false, "two engines on one data folder");
    assert!(
        errors
            .iter()
            .any(|e| e.contains("an earlier LUCID engine still uses the data folder")),
        "{errors:?}"
    );
    closed(private(&answer)).await;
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
        let gone = connect(private(&answer)).await.is_err();
        assert!(gone, "{on_term}: it is gone");
    }
}

#[tokio::test]
async fn output_that_nobody_reads_holds_up_nothing() {
    let data = Folder::new();
    let watch = repo().join("desktop").join("parent_watch.ts");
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
    let mut child = Command::new("sh")
        .args(["-c", r#"ulimit -S -n 64 && exec "$@""#, "sh"])
        .arg(env!("CARGO_BIN_EXE_lucid-engine-rs"))
        .args(["--port", &addr.port().to_string()])
        .args(["--attach", &engine.addr.port().to_string()])
        .env_remove("LUCID_MAIN_PID")
        .kill_on_drop(true)
        .spawn()
        .expect("starts");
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
    // Taken, and nobody listens.
    let taken = TcpSocket::new_v4().expect("a socket");
    taken
        .bind((Ipv4Addr::LOCALHOST, 0).into())
        .expect("a free port");
    let port = taken.local_addr().expect("bound").port();
    for note in [
        format!(r#"{{"v":1,"port":{port},"public":5319,"nonce":"n"}}"#),
        "{".to_owned(),
    ] {
        let data = Folder::new();
        let path = data.0.join("lucid-front-door.json");
        std::fs::write(&path, &note).expect("written");
        let mut program = Program::start(&data.0, &[]);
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
    let mut parent = Command::new("bun")
        .args(["-e", "setInterval(() => {}, 1000)"])
        .kill_on_drop(true)
        .spawn()
        .expect("bun is on PATH");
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
    closed(private(&answer)).await;
}

#[tokio::test]
async fn an_engine_without_the_nonce_of_its_start_gets_nothing() {
    let data = Folder::new();
    let program = Program::start(&data.0, &[("TEST_NONCE", "another")]);
    let (body, _) = program
        .until(|code, error| code == 200 || error.contains("not the engine that was started"))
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
    let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
        .args(["--port", &addr.port().to_string()])
        .args(["--attach", &engine.addr.port().to_string()])
        .env_remove("LUCID_MAIN_PID")
        .kill_on_drop(true)
        .spawn()
        .expect("starts");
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
        let out = Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"))
            .args(args)
            .output()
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
