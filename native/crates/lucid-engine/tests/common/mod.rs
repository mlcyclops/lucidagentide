// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A small engine for the tests: raw sockets, so a test sees every byte and decides when each one moves.

#![allow(
    dead_code,
    clippy::allow_attributes,
    clippy::missing_assert_message,
    reason = "each test file uses its own part of this module"
)]

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

use lucid_base::short_folder::ShortFolder;
use lucid_engine::engine::{Engine, EngineState, Identity};
use lucid_engine::owners::OwnerTable;
use lucid_engine::proof::{CHALLENGE_HEADER, Secret};
use lucid_engine::proxy::{FrontDoor, Limits};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

/// Far longer than anything here takes. It only turns a hang into a failure.
pub(crate) const HANG: Duration = Duration::from_secs(30);

pub(crate) async fn soon<T>(what: &str, f: impl Future<Output = T>) -> T {
    timeout(HANG, f)
        .await
        .unwrap_or_else(|_| panic!("still waiting: {what}"))
}

/// Connections that one test program may open or accept, tries included. A loop that runs wild fails here and does not
/// fill the connection table of the machine it runs on.
const MOST_CONNECTIONS: usize = 4_000;
/// Between two tries to reach a program that is starting or ending.
pub(crate) const AGAIN: Duration = Duration::from_millis(20);

/// How long one test program may run. A thread ends it then, also when the program hangs where no test can see it.
const LONGEST_RUN: Duration = Duration::from_secs(600);

/// Starts the clock for [`LONGEST_RUN`].
pub(crate) fn limit_run() {
    static CLOCK: std::sync::Once = std::sync::Once::new();
    CLOCK.call_once(|| {
        std::thread::spawn(|| {
            std::thread::sleep(LONGEST_RUN);
            // The exit code of a program that ran out of time, as `timeout` has it.
            std::process::exit(124);
        });
    });
}

fn count_connection() {
    static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
    limit_run();
    let before = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
    assert!(
        before < MOST_CONNECTIONS,
        "more than {MOST_CONNECTIONS} connections"
    );
}

/// The one way in which the tests connect.
pub(crate) async fn connect(addr: SocketAddr) -> std::io::Result<TcpStream> {
    count_connection();
    TcpStream::connect(addr).await
}

/// Connects to a program that may still be starting.
pub(crate) async fn connect_when_up(addr: SocketAddr) -> Conn {
    soon("the program to listen", async {
        loop {
            if let Ok(stream) = connect(addr).await {
                return Conn::new(stream);
            }
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await
}

/// One connection, on either side, with what was read past the last message.
pub(crate) struct Conn {
    pub(crate) stream: TcpStream,
    pub(crate) rest: Vec<u8>,
}

impl Conn {
    pub(crate) async fn open(addr: SocketAddr) -> Self {
        Self::new(connect(addr).await.expect("connects"))
    }

    pub(crate) fn new(stream: TcpStream) -> Self {
        // A socket file has no such setting.
        let _ = stream.set_nodelay(true);
        Self {
            stream,
            rest: Vec::new(),
        }
    }

    pub(crate) async fn send(&mut self, bytes: impl AsRef<[u8]>) {
        self.stream
            .write_all(bytes.as_ref())
            .await
            .expect("the other side reads");
    }

    /// More bytes, or false at the end of the connection (an abrupt end counts as well).
    pub(crate) async fn more(&mut self) -> bool {
        matches!(self.stream.read_buf(&mut self.rest).await, Ok(n) if n > 0)
    }

    /// Reads up to and with `end`. None when the connection ends first.
    pub(crate) async fn until(&mut self, end: &[u8]) -> Option<Vec<u8>> {
        loop {
            if let Some(at) = self.rest.windows(end.len()).position(|w| w == end) {
                let tail = self.rest.split_off(at + end.len());
                return Some(std::mem::replace(&mut self.rest, tail));
            }
            if !self.more().await {
                return None;
            }
        }
    }

    /// A message head, with its empty line.
    pub(crate) async fn head(&mut self) -> Option<String> {
        let head = self.until(b"\r\n\r\n").await?;
        Some(String::from_utf8(head).expect("ASCII head"))
    }

    pub(crate) async fn exactly(&mut self, n: usize) -> Vec<u8> {
        while self.rest.len() < n {
            assert!(self.more().await, "the connection ended early");
        }
        let tail = self.rest.split_off(n);
        std::mem::replace(&mut self.rest, tail)
    }

    /// The body `head` announces, with chunks put together.
    pub(crate) async fn body(&mut self, head: &str) -> Vec<u8> {
        if header(head, "transfer-encoding").is_some_and(|v| v.contains("chunked")) {
            let mut body = Vec::new();
            loop {
                let size = self.until(b"\r\n").await.expect("a chunk size");
                let size = std::str::from_utf8(&size).expect("ASCII").trim().to_owned();
                let size = usize::from_str_radix(&size, 16).expect("hex");
                let chunk = self.exactly(size + 2).await;
                if size == 0 {
                    return body;
                }
                body.extend_from_slice(&chunk[..size]);
            }
        }
        let n = header(head, "content-length").map_or(0, |v| v.parse().expect("a length"));
        self.exactly(n).await
    }

    /// Everything until the other side closes.
    pub(crate) async fn rest_of_it(&mut self) -> Vec<u8> {
        while self.more().await {}
        std::mem::take(&mut self.rest)
    }

    /// Sends a request and reads the reply: status, head, body.
    pub(crate) async fn ask(&mut self, request: impl AsRef<[u8]>) -> (u16, String, Vec<u8>) {
        self.send(request).await;
        let head = soon("a reply", self.head()).await.expect("a reply");
        let body = soon("a reply body", self.body(&head)).await;
        (status(&head), head, body)
    }
}

pub(crate) fn status(head: &str) -> u16 {
    head.split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("a status line")
}

pub(crate) fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .filter_map(|l| l.split_once(": "))
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

/// A stand-in for the engine, run by bun. It ends with its parent by the engine's own rule (`desktop/parent_watch.ts`).
pub(crate) const ENGINE: &str = r#"
const { appendFileSync, existsSync, readFileSync, writeFileSync } = require("node:fs");
const { parentAlive, parentWatchConfig } = await import(process.argv.at(-1) + "/parent_watch.ts");
const { engineProof, takeHandoff } = await import(process.argv.at(-1) + "/engine_handoff.ts");
if (process.env.TEST_FAIL) { console.error("a reason of its own"); process.exit(3); }
const line = await takeHandoff();
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
const last = process.env.LUCID_DATA_ROOT + "/last-pid";
const beside = existsSync(last) && alive(Number(readFileSync(last, "utf8")));
writeFileSync(last, String(process.pid));
// An engine of a release that knows no owners takes no locks.
let owns = null;
if (!process.env.TEST_NO_LOCKS) {
  const owners = await import(process.argv.at(-1) + "/engine_owners.ts");
  owners.takeOwners(line.owners, owners.readOwnerTable(process.argv.at(-1) + "/.."));
  await owners.takeGroups(process.env.LUCID_DATA_ROOT, line.publicPort, 5000);
  owns = owners.takenGroups();
}
const watch = parentWatchConfig(process.env, process.pid);
const timer = setInterval(() => {
  if (parentAlive(watch.pid, (pid) => process.kill(pid, 0))) return;
  clearInterval(timer);
  setTimeout(() => process.exit(0), Number(process.env.TEST_SLOW_END ?? 0));
}, watch.intervalMs);
const { publicPort, engineSocket } = line;
if (process.env.TEST_ON_TERM) process.on("SIGTERM", () => {
  writeFileSync(process.env.LUCID_DATA_ROOT + "/asked", "");
  if (process.env.TEST_ON_TERM === "end") process.exit(0);
});
if (process.env.TEST_GRANDCHILD) Bun.spawn([process.execPath, "-e", "setTimeout(() => {}, 20000)"], { stdio: ["ignore", "inherit", "ignore"] });
let printed = 0;
// Its own end, for a test program that was killed: sooner when it also burns a core.
setTimeout(() => process.exit(1), process.env.TEST_NOISE ? 90_000 : 600_000).unref();
if (process.env.TEST_NOISE) setInterval(() => { for (let i = 0; i < 200; i++) { printed += 1000; console.log("n".repeat(999)); } }, 1);
Bun.serve({ unix: engineSocket, fetch(req) {
  if (req.headers.get("host") !== "127.0.0.1:" + publicPort) return new Response("forbidden", { status: 403 });
  const path = new URL(req.url).pathname;
  if (path === "/api/health") return Response.json({ ok: true, nonce: process.env.TEST_NONCE ?? process.env.LUCID_ENGINE_NONCE,
    owns, proof: engineProof(process.env.TEST_SECRET ?? line.engineSecret, req.headers.get("x-lucid-challenge")) });
  if (path === "/die") process.exit(7);
  if (path === "/say") { console.error("a line of its own\n[front-door] the TypeScript engine z"); return Response.json({}); }
  if (path === "/count") { // Every request that arrives is written down before it is answered.
    appendFileSync(process.env.LUCID_DATA_ROOT + "/arrived", new URL(req.url).search + "\n");
    return Bun.sleep(5).then(() => Response.json({ pid: process.pid }));
  }
  return Response.json({ env: process.env, pid: process.pid, line, cwd: process.cwd(), beside, printed });
} });
console.log("some other line");
console.log("a later line");
"#;

/// A port that nobody listens on, below the range from which the system takes ports for outgoing connections: one from
/// that range could be gone again before the program under test has it.
pub(crate) fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = std::process::id()
            .wrapping_mul(61)
            .wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        let port = 20_000 + u16::try_from(n % 12_000).expect("small");
        if is_free(port) {
            return port;
        }
    }
}

/// Asked without taking it. macOS marks a new socket as not to be inherited only in a second step: a program that another
/// test starts in between would keep the socket, and the port with it, for as long as it runs.
#[cfg(unix)]
pub(crate) fn is_free(port: u16) -> bool {
    std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err()
}

/// Taken for a moment: nothing is inherited here, and a refused connection takes two seconds.
#[cfg(windows)]
pub(crate) fn is_free(port: u16) -> bool {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// A temporary folder that goes with the test. Its name holds a letter that is not ASCII, as a user's name may, and its
/// path is short: the folder for temporary files can take all that a socket file's path may have.
pub(crate) struct Folder(
    pub(crate) PathBuf,
    #[expect(dead_code, reason = "removes it")] ShortFolder,
);

impl Folder {
    pub(crate) fn new() -> Self {
        let short = ShortFolder::new().expect("a temporary folder");
        let path = short.path().join("té");
        std::fs::create_dir(&path).expect("a temporary folder");
        Self(path, short)
    }
}

/// Listens on a socket file. The connections come out as those of a port do, which they are to everything here.
pub(crate) fn listen_on_file(path: &Path) -> std::io::Result<mpsc::UnboundedReceiver<TcpStream>> {
    use socket2::{Domain, SockAddr, Socket, Type};
    let listener = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    listener.bind(&SockAddr::unix(path)?)?;
    listener.listen(64)?;
    let (taken, connections) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Handle::current();
    // tokio has no socket files on Windows. The thread ends with the test program.
    std::thread::spawn(move || {
        while let Ok((socket, _)) = listener.accept() {
            socket.set_nonblocking(true).expect("a socket");
            let _runtime = runtime.enter();
            let Ok(stream) = TcpStream::from_std(socket.into()) else {
                return;
            };
            if taken.send(stream).is_err() {
                return;
            }
        }
    });
    Ok(connections)
}

/// The small engine: `serve` gets each connection. The connection counts as open until `serve` returns.
pub(crate) struct SmallEngine {
    pub(crate) addr: SocketAddr,
    pub(crate) accepted: Arc<AtomicUsize>,
    pub(crate) open: watch::Receiver<usize>,
}

impl SmallEngine {
    pub(crate) async fn start<F, Fut>(serve: F) -> Self
    where
        F: Fn(Conn) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
        Self::on(listener.expect("binds"), serve)
    }

    /// One whose connections hold little that has not been read.
    pub(crate) fn narrow<F, Fut>(serve: F) -> Self
    where
        F: Fn(Conn) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
        socket
            .set_recv_buffer_size(16 * 1024)
            .expect("a small buffer");
        socket.bind((Ipv4Addr::LOCALHOST, 0).into()).expect("binds");
        Self::on(socket.listen(64).expect("listens"), serve)
    }

    /// How much the system takes for such an engine that reads nothing. It differs from machine to machine.
    pub(crate) async fn narrow_takes() -> usize {
        let engine = Self::narrow(|unread| async move {
            let _unread = unread;
            std::future::pending::<()>().await;
        });
        let mut client = Conn::open(engine.addr).await;
        // Large pieces, as the front door writes them: the system takes more of those than of small ones.
        let block = vec![0; 512 * 1024];
        let mut taken = 0;
        while let Ok(sent) = timeout(Duration::from_millis(300), client.stream.write(&block)).await
        {
            taken += sent.expect("the engine is there");
        }
        taken
    }

    /// One on a socket file. It has no address.
    pub(crate) fn on_file<F, Fut>(path: &Path, serve: F) -> Self
    where
        F: Fn(Conn) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let connections = listen_on_file(path).expect("listens");
        Self::with(SocketAddr::from(([0, 0, 0, 0], 0)), connections, serve)
    }

    fn on<F, Fut>(listener: TcpListener, serve: F) -> Self
    where
        F: Fn(Conn) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let addr = listener.local_addr().expect("bound");
        let (taken, connections) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if taken.send(stream).is_err() {
                    return;
                }
            }
        });
        Self::with(addr, connections, serve)
    }

    fn with<F, Fut>(
        addr: SocketAddr,
        mut connections: mpsc::UnboundedReceiver<TcpStream>,
        serve: F,
    ) -> Self
    where
        F: Fn(Conn) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let accepted = Arc::new(AtomicUsize::new(0));
        let (count, open) = watch::channel(0);
        let count = Arc::new(count);
        let seen = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Some(stream) = connections.recv().await {
                count_connection();
                seen.fetch_add(1, Ordering::SeqCst);
                count.send_modify(|n| *n += 1);
                let (count, serving) = (Arc::clone(&count), serve(Conn::new(stream)));
                tokio::spawn(async move {
                    serving.await;
                    count.send_modify(|n| *n -= 1);
                });
            }
        });
        Self {
            addr,
            accepted,
            open,
        }
    }

    pub(crate) fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }

    pub(crate) async fn all_closed(&mut self) {
        let closed = self.open.wait_for(|n| *n == 0);
        let _ = soon("the engine's connections to close", closed)
            .await
            .expect("the engine runs");
    }
}

/// An engine that proves itself.
pub(crate) fn who() -> Identity {
    Identity {
        public_port: 1,
        nonce: "n".into(),
        secret: Some(Secret::new().expect("random bytes")),
    }
}

/// Answers the question at the start of a connection as the engine `who` does. False when it ends before that.
pub(crate) async fn prove(c: &mut Conn, who: &Identity) -> bool {
    let Some(head) = c.head().await else {
        return false;
    };
    let challenge = header(&head, CHALLENGE_HEADER).expect("a question comes first");
    let proof = who.secret.as_ref().expect("a secret").answer(challenge);
    let body = serde_json::json!({ "ok": true, "nonce": &*who.nonce, "proof": proof }).to_string();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    c.stream.write_all(reply.as_bytes()).await.is_ok()
}

/// An engine that takes requests and is not watched.
pub(crate) fn up(addr: SocketAddr) -> EngineState {
    EngineState::Up(Engine::attached(addr))
}

/// A front door in this process.
pub(crate) struct Door {
    pub(crate) addr: SocketAddr,
    /// `127.0.0.1:<public port>`.
    pub(crate) host: String,
    /// Kept so the door keeps its state; a test may change it.
    pub(crate) engine: watch::Sender<EngineState>,
}

pub(crate) async fn door(engine: EngineState, owners: OwnerTable, limits: Limits) -> Door {
    door_with(engine, owners, limits, |door| door).await
}

/// A front door in this process, made ready by `ready`.
pub(crate) async fn door_with(
    engine: EngineState,
    owners: OwnerTable,
    limits: Limits,
    ready: impl FnOnce(FrontDoor) -> FrontDoor,
) -> Door {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("binds");
    let addr = listener.local_addr().expect("bound");
    let (engine, state) = watch::channel(engine);
    let (_, owners) = watch::channel(owners);
    tokio::spawn(ready(FrontDoor::new(addr.port(), state, owners, limits)).serve(listener));
    Door {
        addr,
        host: addr.to_string(),
        engine,
    }
}

pub(crate) async fn door_to(engine: SocketAddr) -> Door {
    door(up(engine), OwnerTable::embedded(), Limits::default()).await
}

/// `folder` as it stands inside a JSON text.
pub(crate) fn in_json(folder: &std::path::Path) -> String {
    let quoted = serde_json::json!(folder).to_string();
    quoted.trim_matches('"').to_owned()
}

/// The repository root.
pub(crate) fn repo() -> std::path::PathBuf {
    // Not `canonicalize`: on Windows that gives a form that bun does not take as a folder.
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = here.ancestors().nth(3).expect("three folders up");
    repo.to_owned()
}

/// Every `/api/...` path that the engine's sources name as a whole string, without the tests.
pub(crate) fn api_routes() -> Vec<String> {
    fn walk(dir: &std::path::Path, out: &mut std::collections::BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).expect("a folder").flatten() {
            let (path, name) = (
                entry.path(),
                entry.file_name().to_string_lossy().into_owned(),
            );
            if path.is_dir() {
                if !["node_modules", "renderer", "scripts", "build", "release"]
                    .contains(&name.as_str())
                {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "ts") && !name.contains(".test.") {
                let text = std::fs::read_to_string(&path).expect("UTF-8 source");
                for part in text.split('"').filter(|p| p.starts_with("/api/")) {
                    if part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b))
                    {
                        out.insert(part.to_owned());
                    }
                }
            }
        }
    }
    let mut out = std::collections::BTreeSet::new();
    walk(&repo().join("desktop"), &mut out);
    out.into_iter().collect()
}

/// Signs `input.text` with the Ed25519 test key of `desktop/fixtures/skill_manifest_v1.json` and gives the signature
/// and that key as a list of trusted keys.
pub(crate) const SIGN: &str = r#"
const { createPrivateKey, sign } = require("node:crypto");
const { text } = await Bun.stdin.json();
const [key] = (await Bun.file("desktop/fixtures/skill_manifest_v1.json").json()).examples;
const secret = createPrivateKey({ key: Buffer.from(key.privateKeyPkcs8, "base64"), type: "pkcs8", format: "der" });
console.log(JSON.stringify({ signature: sign(null, Buffer.from(text), secret).toString("base64"),
  keys: JSON.stringify([{ id: key.keyId, spki: key.publicKeySpki }]) }));
"#;

/// Runs `script` in bun with `input` as JSON on its standard input and gives the JSON it prints.
pub(crate) fn bun(script: &str, input: &serde_json::Value) -> serde_json::Value {
    bun_with(script, input, &[])
}

/// [`bun`] for a script whose modules find their files from the home folder.
#[allow(dead_code, reason = "not every test binary uses it")]
pub(crate) fn bun_at(home: &Path, script: &str, input: &serde_json::Value) -> serde_json::Value {
    let home = home.to_str().expect("text");
    bun_with(script, input, &[("HOME", home), ("USERPROFILE", home)])
}

fn bun_with(script: &str, input: &serde_json::Value, env: &[(&str, &str)]) -> serde_json::Value {
    use std::io::Write as _;
    limit_run();
    let mut command = std::process::Command::new("bun");
    // A terminal of LUCID hands on the folders of the LUCID that runs: a script would change the user's settings there.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("LUCID_") {
            command.env_remove(name);
        }
    }
    let mut child = command
        .args(["-e", script])
        .current_dir(repo())
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("bun is on PATH");
    let mut stdin = child.stdin.take().expect("piped");
    stdin
        .write_all(input.to_string().as_bytes())
        .expect("bun reads its input");
    drop(stdin);
    let out = child.wait_with_output().expect("bun ends");
    assert!(out.status.success(), "bun failed: {}", out.status);
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
}
