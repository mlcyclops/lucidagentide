// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A session in a terminal attaches to the LUCID engine and gets its engine-backed tools (port of
//! `harness/launcher/tui_attach.ts` and of `findEngine` in `harness/launcher/hub_tui.ts`).
//!
//! The program finds a running engine through its discovery file, proves it with the health check, and
//! registers itself as a client with `POST /api/cli/attach` (the engine's token in a header, this
//! process's number in the body). The engine answers with the `LUCID_*` variables of the session and with
//! what it can do; the caller picks the session's extensions from that. When no engine runs, or the one
//! that runs does not know the route, the program starts a headless engine of its own.
//!
//! A failure gives one line and no attach: the session then starts without engine-backed tools. The
//! gate and the scanner were checked before, so the session is gated either way. That holds only where
//! there is no engine the TypeScript would have joined. Where this program sees a sign of an engine it
//! does not join and cannot rule out that the TypeScript would, the session does not start: the
//! engine's tools and gates would be missing from it. Nor does it start when no engine answers and none
//! can be started, where the TypeScript starts its own, or when an own one fails on a Bun the install
//! does not bring.

use std::cell::RefCell;
use std::fmt;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flate2::read::{DeflateDecoder, MultiGzDecoder, ZlibDecoder};
use lucid_base::open_files::give_back;
use lucid_base::processes::pid_alive;
use lucid_models::engine_discovery::{
    EngineDiscovery, EngineNonceRecord, discovery_path, list_discoveries, prepare_discovery_dir,
    prune_stale_discovery, unread_discoveries, verify_discovery,
};
use serde_json::Value;

use crate::data_root::{
    engine_root_on_disk, host_platform, relative_value, root_on_disk, token_dirs,
};
use crate::job::{CLIENT, SpawnPlan, engine_spawn_here};
use crate::loopback::{Reply, Request, exchange, redirect_target, send};
use crate::repo::Env;

/// The route. An engine from before the rename knows only [`OLD_ROUTE`].
const ROUTE: &str = "/api/cli/attach";
/// The route's earlier path, tried when an engine answers 404 to [`ROUTE`].
const OLD_ROUTE: &str = "/api/tui/attach";

/// What starts each line: the TypeScript's bytes. The session puts its own prefix in their place when it
/// prints them (ADR-R012 point 10, `run::live`).
pub(crate) const PREFIX: &str = "[lucid tui]";

/// How long a started engine has to publish its discovery file.
pub const START_WAIT: Duration = Duration::from_secs(45);

/// The variable that turns the attach off, and its earlier name.
const SWITCHES: [&str; 2] = ["LUCID_CLI_ENGINE", "LUCID_TUI_ENGINE"];

/// JavaScript's `String.prototype.trim`: its white space is not Rust's (U+FEFF counts, U+0085 does not).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c| {
        matches!(
            c,
            '\t'..='\r'
                | ' '
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        )
    })
}

/// Whether the environment turns the attach off: `LUCID_CLI_ENGINE` (or the earlier `LUCID_TUI_ENGINE`)
/// is `0`, `off` or `false`. The `--no-engine` flag is the caller's.
pub fn engine_off(env: &Env) -> bool {
    SWITCHES.iter().any(|name| {
        env.get(*name).is_some_and(|v| {
            let v = js_trim(v);
            ["0", "off", "false"]
                .iter()
                .any(|off| v.eq_ignore_ascii_case(off))
        })
    })
}

/// What a search for a running engine gives: the engine, none, or why none may be started.
pub type Found = Result<Option<EngineDiscovery>, String>;

/// A verified engine in the folder `dir`, the newest first: its process is alive and it answers with its
/// nonce. A dead process number is never trusted on the answer alone, since the nonce is no secret. Its
/// file is removed only when the answer is wrong too: an engine in another process namespace runs under
/// a number that is not visible here.
///
/// # Errors
/// One sentence when, before the verified engine or without one, there is a file only this program
/// cannot read whose port answers with HTTP, or an engine that answers for a process number that is not
/// visible or with a reply only this program refuses: nothing more is sent to it, and no engine is
/// joined or started in its place.
pub fn find_engine(dir: &str) -> Found {
    match search(dir, Walk::ToVerified) {
        (_, Some(why)) => Err(why),
        (found, None) => Ok(found),
    }
}

/// How far [`search`] walks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// To the newest verified engine.
    ToVerified,
    /// Past it, over every file.
    All,
}

/// Walk the discovery files of `dir` as [`find_engine`] does: the verified engine, and why one that
/// answers cannot be used.
fn search(dir: &str, walk: Walk) -> (Option<EngineDiscovery>, Option<String>) {
    let cannot = |path: &Path, what: &str| {
        let path = path.display();
        Some(format!(
            "the engine named in {path} {what}, so no engine is started; stop that engine or remove {path}"
        ))
    };
    let dir = Path::new(dir);
    // A file that cannot be read has no date to order it by: it counts as the newest. It is a sign of an
    // engine only while something at its port speaks HTTP, or when it is too long to look for the port.
    let unread = unread_discoveries(dir);
    let mut why = unread
        .iter()
        .find(|(_, port)| port.is_none_or(answers_http))
        .and_then(|(path, _)| cannot(path, "is in a file this program cannot read"));
    let mut found = None;
    for (path, discovery) in list_discoveries(dir) {
        // Not judged, and not removed: the sentence names it.
        if unread.iter().any(|(file, _)| *file == path) {
            continue;
        }
        let alive = pid_alive(i64::from(discovery.record.pid));
        let health = if verify_discovery(&discovery.record) {
            Health::Ours
        } else {
            ask_again(&discovery.record)
        };
        let what = match health {
            Health::Ours if alive => {
                found = found.or(Some(discovery));
                if walk == Walk::ToVerified {
                    break;
                }
                continue;
            }
            Health::Ours => "answers, but its process is not visible here",
            Health::Unread => "sends a reply this program cannot read",
            Health::Other => {
                prune_stale_discovery(&path, &discovery, |_| alive);
                continue;
            }
        };
        why = cannot(&path, what);
    }
    (found, why)
}

/// Whether what listens on loopback `port` begins its answer to a health check with `HTTP/1.`, within
/// two seconds. A free port, silence and another protocol do not.
fn answers_http(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    let left = || deadline.saturating_duration_since(Instant::now());
    let ask = || -> std::io::Result<bool> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&address, left())?;
        stream.set_write_timeout(Some(left()))?;
        let request = format!(
            "GET /api/health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes())?;
        let mut start = [0_u8; 7];
        let mut got = 0;
        while got < start.len() {
            // A zero timeout is an error, which ends the wait.
            stream.set_read_timeout(Some(left()))?;
            match stream.read(&mut start[got..])? {
                0 => break,
                n => got += n,
            }
        }
        Ok(&start == b"HTTP/1.")
    };
    ask().unwrap_or(false)
}

/// What the health check says of the engine a file names.
enum Health {
    /// It answers with its nonce.
    Ours,
    /// Its reply is one the TypeScript might take and this program does not.
    Unread,
    /// Not the engine of the file.
    Other,
}

/// Ask an engine that did not prove itself once more, and judge it by this answer. The port of a
/// leftover file is often another program's by now: a redirect is followed on loopback, as `fetch`
/// does, and only the nonce at its end counts. The whole check has the TypeScript's time limit.
fn ask_again(record: &EngineNonceRecord) -> Health {
    let deadline = Instant::now() + Duration::from_secs(2);
    let (mut port, mut path) = (record.port, "/api/health".to_owned());
    // As many redirects as `fetch` follows.
    for _ in 0..=20 {
        let request = Request {
            method: "GET",
            path: &path,
            headers: &[],
            body: None,
            timeout: deadline.saturating_duration_since(Instant::now()),
        };
        let reply = match exchange(port, &request) {
            Ok(reply) => reply,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Health::Unread,
            Err(_) => return Health::Other,
        };
        if reply.ok() {
            return judge(&reply, &record.nonce);
        }
        let followed = matches!(reply.status, 301 | 302 | 303 | 307 | 308);
        let next = reply
            .location
            .filter(|_| followed)
            .and_then(|to| redirect_target(port, &path, &to));
        let Some(next) = next else {
            return Health::Other;
        };
        (port, path) = next;
    }
    Health::Other
}

/// What the body of a 2xx health reply says of the engine with `nonce`. `fetch` decodes a body that
/// was not asked for; this program joins no engine that sends one.
fn judge(reply: &Reply, nonce: &str) -> Health {
    let decoded;
    let body = match &reply.encoding {
        None => &reply.body,
        Some(encoding) => {
            let Some(bytes) = decode(encoding, &reply.body) else {
                return Health::Unread;
            };
            decoded = bytes;
            &decoded
        }
    };
    // As `res.json()` reads it.
    let text = String::from_utf8_lossy(body);
    let body = match lucid_base::json::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)) {
        Ok(body) => body,
        Err(lucid_base::json::Error::Unheld(_)) => return Health::Unread,
        Err(_) => return Health::Other,
    };
    if body.get("nonce").and_then(Value::as_str) != Some(nonce) {
        Health::Other
    } else if body.get("ok") == Some(&Value::Bool(true)) && reply.encoding.is_none() {
        Health::Ours
    } else {
        Health::Unread
    }
}

/// The most of a decoded health reply that is looked at.
const DECODED_CAP: u64 = 1024 * 1024;

/// `body` without its `Content-Encoding`, as far as it decodes. `None` for an encoding not read here
/// and for a result over [`DECODED_CAP`].
fn decode(encoding: &str, body: &[u8]) -> Option<Vec<u8>> {
    let read = |from: &mut dyn std::io::Read| {
        let mut out = Vec::new();
        // A damaged end leaves what came before it.
        let _ = from.take(DECODED_CAP + 1).read_to_end(&mut out);
        out
    };
    let out = match encoding {
        "gzip" | "x-gzip" => read(&mut MultiGzDecoder::new(body)),
        "deflate" => Some(read(&mut ZlibDecoder::new(body)))
            .filter(|out| !out.is_empty())
            .unwrap_or_else(|| read(&mut DeflateDecoder::new(body))),
        _ => return None,
    };
    u64::try_from(out.len())
        .is_ok_and(|n| n <= DECODED_CAP)
        .then_some(out)
}

/// A redirect, which `fetch` follows and this program does not.
fn redirects(status: u16) -> bool {
    (300..400).contains(&status) && status != 304
}

/// Whether a body this program cannot take as JSON could still be a JSON object to Bun.
fn may_be_an_object(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(body);
    text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_ascii_whitespace())
        .starts_with('{')
}

/// What the first of `dirs` that has something says: an engine, or why none may be joined or started.
pub(crate) fn first_engine(dirs: &[String], find: &dyn Fn(&str) -> Found) -> Found {
    for dir in dirs {
        let found = find(dir);
        if !matches!(found, Ok(None)) {
            return found;
        }
    }
    Ok(None)
}

/// An engine to attach to.
#[derive(Debug)]
#[non_exhaustive]
pub struct Attached {
    /// Its discovery file.
    pub engine: EngineDiscovery,
    /// Whether this program started it.
    pub spawned: bool,
    /// Its process, when this program started it.
    pub child: Option<Child>,
}

impl Attached {
    /// An engine that was already running.
    pub fn running(engine: EngineDiscovery) -> Self {
        Self {
            engine,
            spawned: false,
            child: None,
        }
    }

    /// An engine this program started.
    pub fn started(engine: EngineDiscovery, child: Option<Child>) -> Self {
        Self {
            engine,
            spawned: true,
            child,
        }
    }
}

/// How long [`end_child`] waits for the process it asked to end.
const END_WAIT: Duration = Duration::from_secs(10);

/// Ask a process this program started to end, wait up to [`END_WAIT`] for it, and end it by force after
/// that: none is left running, none stays in the process list.
pub(crate) fn end_child(child: &mut Child) {
    end_child_within(child, END_WAIT);
}

/// [`end_child`] with the time to wait. One that has ended is left alone: its number may be another
/// process's by now.
fn end_child_within(child: &mut Child, wait: Duration) {
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    #[cfg(unix)]
    {
        // SIGTERM, as Bun's `kill()`: the engine removes its discovery file on the way out.
        let pid = i32::try_from(child.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw);
        if let Some(pid) = pid {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
    let deadline = Instant::now() + wait;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whose discovery file counts while a started engine comes up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// Only the file of the started process.
    Child,
    /// Any verified engine's.
    Any,
}

/// Why a started engine has no discovery file.
pub(crate) enum NotUp {
    /// The process ended, with this exit code unless a signal ended it.
    Exited(Option<i32>),
    TimedOut,
    /// An engine answers that may not be joined: the sentence of [`find_engine`].
    Refused(String),
}

/// Wait until the engine `child` has published a discovery file in `dir`. There is no event to wait for:
/// the folder is read every quarter of a second. The wait ends at once when [`find_engine`] refuses.
pub(crate) fn await_engine(
    child: &mut Child,
    dir: &str,
    whose: Whose,
    within: Duration,
) -> Result<EngineDiscovery, NotUp> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        match find_engine(dir) {
            Err(why) => return Err(NotUp::Refused(why)),
            Ok(Some(engine)) if whose == Whose::Any || engine.record.pid == child.id() => {
                return Ok(engine);
            }
            Ok(_) => {}
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(NotUp::Exited(status.code()));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(NotUp::TimedOut)
}

/// The last line with text of what the engine wrote to stderr, at most 300 characters.
fn last_line(tail: &Mutex<Vec<u8>>) -> String {
    let bytes = tail.lock().map(|t| t.clone()).unwrap_or_default();
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_default()
}

/// The tail of a started engine's stderr, and the thread that reads it.
type Tail = (Arc<Mutex<Vec<u8>>>, Option<std::thread::JoinHandle<()>>);

/// Give the reader of an ended engine's stderr up to half a second to store its last words. Not a join:
/// a process the engine started may hold the pipe open.
fn settle(reader: Option<&std::thread::JoinHandle<()>>) {
    let deadline = Instant::now() + Duration::from_millis(500);
    while reader.is_some_and(|r| !r.is_finished()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Keep the last 4000 bytes of `stderr` until it closes.
fn keep_tail(mut stderr: impl std::io::Read + Send + 'static) -> Tail {
    let tail = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&tail);
    let reader = std::thread::spawn(move || {
        let mut chunk = [0_u8; 4096];
        while let Ok(n @ 1..) = stderr.read(&mut chunk) {
            let Ok(mut tail) = kept.lock() else { return };
            tail.extend_from_slice(&chunk[..n]);
            let over = tail.len().saturating_sub(4000);
            tail.drain(..over);
        }
    });
    (tail, Some(reader))
}

/// The environment of a headless engine this program starts for a session: an OS-chosen port (the
/// fixed one is usually the desktop app's), the mark that makes the engine stop once no client is
/// left (under its name and its earlier one, for an engine from before the rename), and `root` as its
/// data root when there is one.
pub fn headless_env(env: &Env, root: Option<&str>) -> Env {
    let mut env = env.clone();
    if let Some(root) = root {
        env.insert("LUCID_DATA_ROOT".to_owned(), root.to_owned());
    }
    for (name, value) in [
        ("LUCID_CLI_SPAWNED", "1"),
        ("LUCID_TUI_SPAWNED", "1"),
        ("PORT", "0"),
    ] {
        env.insert(name.to_owned(), value.to_owned());
    }
    env
}

/// Start the engine `plan` names with `env` and wait up to `within` for the discovery file of that very
/// process in the folder `dir`. A `BUN_OPTIONS` is not passed on: it could load a file into the engine.
///
/// # Errors
/// One sentence when the engine cannot be started, ends early or does not come up in time, with the
/// last line it wrote to stderr; or the sentence of [`find_engine`] when it refuses, with the started
/// engine ended.
pub fn start_headless(
    plan: &SpawnPlan,
    env: &Env,
    dir: &str,
    within: Duration,
) -> Result<Attached, String> {
    start_engine(plan, env, dir, within).map_err(|stop| match stop {
        Stop::Without(why) | Stop::Refuse(why) => why,
    })
}

/// [`start_headless`], telling a refused engine from one that did not come up.
fn start_engine(
    plan: &SpawnPlan,
    env: &Env,
    dir: &str,
    within: Duration,
) -> Result<Attached, Stop> {
    let mut child = give_back(&mut Command::new(&plan.spawn.cmd))
        .args(&plan.spawn.args)
        .current_dir(&plan.cwd)
        .env_clear()
        .envs(env)
        .env_remove("BUN_OPTIONS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Stop::Refuse(format!("the headless engine did not start: {e}{WAYS_OUT}")))?;
    let (tail, reader) = child.stderr.take().map(keep_tail).unwrap_or_default();
    let said = || {
        let line = last_line(&tail);
        if line.is_empty() {
            line
        } else {
            format!(": {line}")
        }
    };
    match await_engine(&mut child, dir, Whose::Child, within) {
        Ok(engine) => Ok(Attached::started(engine, Some(child))),
        Err(NotUp::Exited(code)) => {
            settle(reader.as_ref());
            let how = code.map_or_else(|| "by a signal".to_owned(), |c| format!("code {c}"));
            Err(not_up(
                plan,
                format!("the headless engine exited ({how}){}", said()),
            ))
        }
        Err(NotUp::TimedOut) => {
            end_child(&mut child);
            let within = within.as_secs();
            Err(not_up(
                plan,
                format!(
                    "the headless engine did not come up within {within} s{}",
                    said()
                ),
            ))
        }
        Err(NotUp::Refused(why)) => {
            end_child(&mut child);
            Err(Stop::Refuse(why))
        }
    }
}

/// What an own engine that exits or never answers means. On a program the install brings, the TypeScript
/// goes on without an engine too. A Bun named by `LUCID_BUN_BIN` or found on PATH may be one that cannot
/// run the engine while the TypeScript's can, so the session does not start.
fn not_up(plan: &SpawnPlan, why: String) -> Stop {
    if plan.shipped {
        Stop::Without(why)
    } else {
        Stop::Refuse(format!("{why}{WAYS_OUT}"))
    }
}

/// What the engine can do for a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four flags of the engine's reply"
)]
#[non_exhaustive]
pub struct Capabilities {
    /// The engine has a desktop window, so the browser tools work (`browser` on the wire).
    pub window: bool,
    /// The engine can show the dialog that takes a secret.
    pub secret_intake: bool,
    /// The engine is a Creator build.
    pub creator: bool,
    /// The code graph agent is on.
    pub code_graph: bool,
}

/// The engine's reply to the attach.
struct AttachReply {
    client_id: String,
    env: Env,
    capabilities: Capabilities,
}

/// Every variable the engine's attach route sends (`desktop/cli_attach.ts`): `MASTER_ENGINE_ENV` without
/// `CLI_DROPPED_ENV`, then the client's channel key, the name the session speaks under and the engine's
/// endpoint file. `tests/engine.rs` reads those files and fails when this list differs.
pub const REPLY_NAMES: [&str; 32] = [
    "LUCID_BROWSER_URL",
    "LUCID_CHECKIN_PEERS_URL",
    "LUCID_CHECKIN_REPLY_URL",
    "LUCID_CHECKIN_SEND_URL",
    "LUCID_CHECKOUT_GATE_URL",
    "LUCID_CHECKOUT_WRITE_URL",
    "LUCID_DESIGN_MANIFEST_URL",
    "LUCID_DESIGN_OPS_URL",
    "LUCID_DESIGN_RESULT_URL",
    "LUCID_DEV_URL",
    "LUCID_DRIFT_CALL_URL",
    "LUCID_DRIFT_LIBRARY_URL",
    "LUCID_DRIFT_STATUS_URL",
    "LUCID_FLEET_STATUS_URL",
    "LUCID_IMG2THREEJS",
    "LUCID_INTERJECT_URL",
    "LUCID_JUDGMENT_URL",
    "LUCID_KB_RETRIEVE_URL",
    "LUCID_KG_RECALL_URL",
    "LUCID_KG_RETAIN_URL",
    "LUCID_OPENFILM_JOB_URL",
    "LUCID_OPENFILM_LOOK_URL",
    "LUCID_OPENFILM_RENDER_URL",
    "LUCID_PREVIEW_ACT_URL",
    "LUCID_PREVIEW_INSPECT_URL",
    "LUCID_PREVIEW_OPEN_URL",
    "LUCID_PREVIEW_SHOT_URL",
    "LUCID_TOOL_META_URL",
    "LUCID_USAGE_REPORT_URL",
    "LUCID_LANE_CHANNEL",
    "LUCID_INTERJECT_TARGET",
    "LUCID_ENGINE_ENDPOINT",
];

/// What an older engine's attach route sends beyond [`REPLY_NAMES`] and the session needs: with the
/// address the gate asks the engine about a website, which refuses a terminal. Without it the gate
/// decides in the terminal.
pub const OLDER_REPLY_NAMES: [&str; 1] = ["LUCID_WEB_READ_URL"];

/// Read the reply. Anything off-shape is `None`, and so is a variable that is not text or whose name
/// does not start with `LUCID_` (`PATH` or the like): one such variable refuses the whole reply. Of the
/// others only those in [`REPLY_NAMES`] and [`OLDER_REPLY_NAMES`] are taken. Any other `LUCID_*` name, such as
/// one of where the scanner, Bun, omp or the data lie, is left out and never reaches omp; the session
/// keeps the rest.
fn parse_reply(v: &Value) -> Option<AttachReply> {
    let client_id = v.get("clientId")?.as_str().filter(|id| !id.is_empty())?;
    let mut env = Env::new();
    for (name, value) in v.get("env")?.as_object()? {
        if !name.starts_with("LUCID_") {
            return None;
        }
        let value = value.as_str()?;
        if REPLY_NAMES.contains(&name.as_str()) || OLDER_REPLY_NAMES.contains(&name.as_str()) {
            env.insert(name.clone(), value.to_owned());
        }
    }
    let caps = v.get("capabilities").filter(|c| c.is_object())?;
    let on = |name: &str| caps.get(name) == Some(&Value::Bool(true));
    Some(AttachReply {
        client_id: client_id.to_owned(),
        env,
        capabilities: Capabilities {
            window: on("browser"),
            secret_intake: on("secretIntake"),
            creator: on("creator"),
            code_graph: on("codeGraphAgent"),
        },
    })
}

/// What an attach needs.
#[expect(
    missing_debug_implementations,
    reason = "holds closures, which have no Debug"
)]
pub struct Attach<'a> {
    /// The number of this process, which the engine binds the client to.
    pub pid: u32,
    /// The folders a running engine is looked for in, in order.
    pub roots: &'a [String],
    /// A verified engine in one folder.
    pub find: &'a dyn Fn(&str) -> Found,
    /// Start a headless engine. `Err` holds why none came up.
    pub start: &'a dyn Fn() -> Result<Option<Attached>, String>,
}

/// A session's place at the engine.
#[non_exhaustive]
pub struct EngineAttach {
    /// The `LUCID_*` variables of the session. None of them holds a token.
    pub env: Env,
    /// What the engine can do; the caller picks the session's extensions from it.
    pub capabilities: Capabilities,
    /// What the engine's kind turns off: one line for a headless engine, none otherwise.
    pub notices: Vec<String>,
    /// On an engine with a window, the line that says the secret dialog is not in the terminal.
    pub secret_notice: Option<String>,
    at: Attached,
    route: &'static str,
    client_id: String,
    detached: bool,
}

impl fmt::Debug for EngineAttach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineAttach")
            .field("env", &self.env.keys())
            .field("capabilities", &self.capabilities)
            .field("client_id", &self.client_id)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// The headers of every attach request. The token goes in a header, never in the address.
///
/// The client header is the wake's: it is the one value an engine does not count as a sign of its
/// window. Without it a request to an engine started for a terminal, even one answered 404, holds
/// that engine up for two more minutes.
fn headers(engine: &EngineDiscovery) -> [(&str, &str); 3] {
    [
        ("content-type", "application/json"),
        ("x-lucid-token", &engine.token),
        CLIENT,
    ]
}

/// Ask the engine to register the client `pid` on one path of the route.
fn post(engine: &EngineDiscovery, pid: u32, path: &str) -> std::io::Result<Reply> {
    let body = format!("{{\"pid\":{pid}}}");
    send(
        engine.record.port,
        &Request {
            method: "POST",
            path,
            headers: &headers(engine),
            body: Some(&body),
            timeout: Duration::from_secs(5),
        },
    )
}

fn end_spawned(at: &mut Attached) {
    if at.spawned
        && let Some(child) = at.child.as_mut()
    {
        end_child(child);
    }
}

/// Why there is no attach.
enum Stop {
    /// The session starts without engine-backed tools.
    Without(String),
    /// The session does not start.
    Refuse(String),
}

/// Find a verified engine or start a headless one, register this process as its client, and return the
/// session's variables and what the engine can do. `Ok(None)` on a failure after which the session may
/// start, after one line on `stderr`. A started engine is ended again when the attach fails.
///
/// # Errors
/// One sentence, for the caller to print before it exits with code 1: an engine answered that the
/// TypeScript might attach to and this program does not.
pub fn attach_engine(
    o: &Attach<'_>,
    stderr: &mut dyn FnMut(&str),
) -> Result<Option<EngineAttach>, String> {
    report(attach(o), stderr)
}

/// What [`attach_engine`] makes of `attached`.
fn report(
    attached: Result<EngineAttach, Stop>,
    stderr: &mut dyn FnMut(&str),
) -> Result<Option<EngineAttach>, String> {
    match attached {
        Ok(attached) => Ok(Some(attached)),
        Err(Stop::Without(reason)) => {
            stderr(&format!(
                "{PREFIX} engine unavailable ({reason}); starting without engine-backed tools\n"
            ));
            Ok(None)
        }
        Err(Stop::Refuse(why)) => Err(refusal(&why)),
    }
}

/// The sentence of a session that does not start.
fn refusal(why: &str) -> String {
    format!("{PREFIX} the session does not start: {why}, or start with --no-engine")
}

fn attach(o: &Attach<'_>) -> Result<EngineAttach, Stop> {
    let mut at = match first_engine(o.roots, o.find).map_err(Stop::Refuse)? {
        Some(engine) => Attached::running(engine),
        None => (o.start)().map_err(Stop::Without)?.ok_or_else(|| {
            Stop::Without("no engine running and a headless one did not start".to_owned())
        })?,
    };
    let registered = register(o, &mut at);
    let (reply, route) = match registered {
        Ok(done) => done,
        Err(stop) => {
            end_spawned(&mut at);
            return Err(stop);
        }
    };
    let caps = reply.capabilities;
    let notices = if caps.window {
        Vec::new()
    } else {
        vec![format!(
            "{PREFIX} engine is headless: browser and request_secret tools are off\n"
        )]
    };
    let secret_notice = caps.window.then(|| {
        format!("{PREFIX} request_secret is off in the terminal: its dialog shows only in a desktop chat turn\n")
    });
    Ok(EngineAttach {
        env: reply.env,
        capabilities: caps,
        notices,
        secret_notice,
        at,
        route,
        client_id: reply.client_id,
        detached: false,
    })
}

/// Why one path of the route gave no attach.
enum NoAttach {
    /// The engine does not know the path.
    NoRoute,
    Stop(Stop),
}

/// Post the attach to `at`. Every answer of [`ROUTE`] that is no attach is followed by [`OLD_ROUTE`],
/// the one path the TypeScript asks, and that answer decides. The path of the attach comes back with it.
fn ask_paths(o: &Attach<'_>, at: &Attached) -> Result<(AttachReply, &'static str), NoAttach> {
    if let Ok(reply) = ask(o, at, ROUTE) {
        return Ok((reply, ROUTE));
    }
    Ok((ask(o, at, OLD_ROUTE)?, OLD_ROUTE))
}

/// Post the attach to `at`. A running engine that knows neither path of the route (an older install)
/// answers 404: `at` then becomes a headless engine of this program's own, and the attach is posted
/// there, unless an engine that cannot be used answers too. Any other refusal stands.
fn register(o: &Attach<'_>, at: &mut Attached) -> Result<(AttachReply, &'static str), Stop> {
    let mut asked = ask_paths(o, at);
    if matches!(asked, Err(NoAttach::NoRoute)) && !at.spawned {
        if let Some(why) = o.roots.iter().find_map(|dir| search(dir, Walk::All).1) {
            return Err(Stop::Refuse(why));
        }
        *at = (o.start)()
            .map_err(|e| Stop::Without(format!("attach failed: {e}")))?
            .ok_or_else(|| {
                Stop::Without(
                    "the running engine has no attach route and a headless one did not start"
                        .to_owned(),
                )
            })?;
        asked = ask_paths(o, at);
    }
    asked.map_err(|no| match no {
        NoAttach::NoRoute => Stop::Without("attach refused: HTTP 404".to_owned()),
        NoAttach::Stop(stop) => stop,
    })
}

/// One path's answer to the attach.
fn ask(o: &Attach<'_>, at: &Attached, path: &str) -> Result<AttachReply, NoAttach> {
    let reply = post(&at.engine, o.pid, path).map_err(|e| NoAttach::Stop(failed(o, at, &e)))?;
    if reply.status == 404 {
        return Err(NoAttach::NoRoute);
    }
    read_answer(o, at, &reply).map_err(NoAttach::Stop)
}

/// The attach in `reply`, or why it holds none.
fn read_answer(o: &Attach<'_>, at: &Attached, reply: &Reply) -> Result<AttachReply, Stop> {
    if redirects(reply.status) {
        return Err(unread(o, at, "a redirect"));
    }
    if !reply.ok() {
        let status = reply.status;
        return Err(Stop::Without(format!("attach refused: HTTP {status}")));
    }
    let Some(mut body) = reply.json() else {
        return Err(if may_be_an_object(&reply.body) {
            unread(o, at, "JSON this program does not take")
        } else {
            Stop::Without("attach failed: the engine's reply is not JSON".to_owned())
        });
    };
    if let Some(reply) = parse_reply(&body) {
        return Ok(reply);
    }
    // The TypeScript takes capabilities that are a list as "nothing is on".
    if let Some(list) = body.get_mut("capabilities").filter(|c| c.is_array()) {
        *list = Value::Object(serde_json::Map::new());
        if parse_reply(&body).is_some() {
            return Err(unread(o, at, "its capabilities as a list"));
        }
    }
    Err(Stop::Without("malformed attach reply".to_owned()))
}

/// A request that got no reply. One this program cannot read may be one the TypeScript reads.
fn failed(o: &Attach<'_>, at: &Attached, e: &std::io::Error) -> Stop {
    if e.kind() == std::io::ErrorKind::InvalidData {
        unread(o, at, &e.to_string())
    } else {
        Stop::Without(format!("attach failed: {e}"))
    }
}

/// The refusal for a reply of `at` that only this program refuses, with the engine's discovery file.
fn unread(o: &Attach<'_>, at: &Attached, what: &str) -> Stop {
    let port = at.engine.record.port;
    let file = o
        .roots
        .iter()
        .map(|dir| discovery_path(Path::new(dir), port))
        .find(|file| file.exists())
        .map_or_else(
            || format!("engine-discovery-{port}.json"),
            |file| file.display().to_string(),
        );
    Stop::Refuse(format!(
        "the engine on port {port} sends a reply this program does not accept ({what}); stop that engine or remove {file}"
    ))
}

impl EngineAttach {
    /// Leave the engine: once only, however often it is called. An engine this program started is ended
    /// only when the engine says no client is left; another session may share it. When the engine does
    /// not answer, it stops by itself once its last client's process is gone.
    pub fn detach(&mut self) {
        if self.detached {
            return;
        }
        self.detached = true;
        let body = Value::from(self.client_id.as_str()).to_string();
        let body = format!("{{\"clientId\":{body}}}");
        let reply = send(
            self.at.engine.record.port,
            &Request {
                method: "DELETE",
                path: self.route,
                headers: &headers(&self.at.engine),
                body: Some(&body),
                timeout: Duration::from_secs(3),
            },
        );
        let remaining = reply
            .ok()
            .filter(Reply::ok)
            .and_then(|r| r.json())
            .and_then(|v| v.get("remaining").and_then(Value::as_f64));
        if remaining == Some(0.0) {
            end_spawned(&mut self.at);
        }
    }
}

/// Why this program starts no headless engine: it is not an engine itself, so it needs the packaged
/// one or a Bun to run the engine's source.
const NOTHING_TO_START: &str =
    "no engine is running, and there is neither bin/lucid-engine nor a Bun to start a headless one";

/// What helps when an own engine cannot be started or does not come up.
const WAYS_OUT: &str = "; set LUCID_BUN_BIN to the absolute path of a Bun";

/// [`attach_engine`] on this machine: the engines of every data folder, each found in its token folder
/// ([`token_dirs`]), and a headless engine started from `repo` when none answers and it can publish its
/// file there. `home` is the user's home folder. For a session that wants the engine only
/// ([`engine_off`]).
///
/// # Errors
/// As [`attach_engine`], when a data folder is named without a full path
/// ([`relative_value`]: the TypeScript looks there and this program does not), when an engine of
/// its own cannot be started at all, and when one started on a Bun the install does not bring exits or
/// never answers. The session must not start.
pub fn attach_here(
    env: &Env,
    home: &str,
    repo: &str,
    stderr: &mut dyn FnMut(&str),
) -> Result<Option<EngineAttach>, String> {
    if let Some(what) = relative_value(env, host_platform(), home) {
        return Err(refusal(&format!(
            "{what} has no full path, so a running engine cannot be looked for; give it a full path"
        )));
    }
    let roots = token_dirs(env, home);
    // Why the started engine may not be joined. No session starts then, whatever the attach says.
    let refused = RefCell::new(None);
    // The TypeScript starts its engine here, so a session that cannot start one does not start.
    let cannot = |why: String| {
        refused.replace(Some(why.clone()));
        why
    };
    let start = || {
        let plan = engine_spawn_here(env, repo)
            .ok_or_else(|| cannot(format!("{NOTHING_TO_START}{WAYS_OUT}")))?;
        let root = engine_root_on_disk(env, home);
        // The started engine publishes for its data root: the one given here, else the one it has.
        let data = root.clone().or_else(|| root_on_disk(env, home));
        let data = data.ok_or_else(|| {
            cannot("no engine is started: the data folder has no full path".to_owned())
        })?;
        // The engine ends when it cannot publish its file, so none is started where it could not. The
        // session starts without its tools, as with the TypeScript, whose engine exits there.
        let dir = prepare_discovery_dir(Some(&data), Path::new(home))
            .map_err(|e| format!("no engine is started: {e}"))?;
        let env = headless_env(env, root.as_deref());
        match start_engine(&plan, &env, &dir.to_string_lossy(), START_WAIT) {
            Ok(at) => Ok(Some(at)),
            Err(Stop::Without(why)) => Err(why),
            Err(Stop::Refuse(why)) => Err(cannot(why)),
        }
    };
    let attached = attach(&Attach {
        pid: std::process::id(),
        roots: &roots,
        find: &find_engine,
        start: &start,
    });
    if let Some(why) = refused.take() {
        return Err(refusal(&why));
    }
    report(attached, stderr)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    // harness/launcher/tui_attach.test.ts A5: the variable turns the attach off. The flag is argv's.
    #[cfg(unix)]
    #[test]
    fn an_ended_process_is_waited_for_and_one_that_ignores_the_signal_is_ended_by_force() {
        let mut child = Command::new("sleep").arg("10").spawn().expect("sleep");
        let pid = i32::try_from(child.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .expect("a pid");
        end_child(&mut child);
        // A process not waited for still takes the null signal.
        assert!(
            rustix::process::test_kill_process(pid).is_err(),
            "still in the process list"
        );

        let script = "trap '' TERM; echo ready; exec sleep 10";
        let mut child = Command::new("/bin/sh")
            .args(["-c", script])
            .stdout(Stdio::piped())
            .spawn()
            .expect("a shell");
        let mut ready = [0_u8; 6];
        child
            .stdout
            .take()
            .expect("piped")
            .read_exact(&mut ready)
            .expect("ready");
        end_child_within(&mut child, Duration::from_millis(200));
        let ended = child.try_wait().expect("asked").expect("ended");
        let by = std::os::unix::process::ExitStatusExt::signal(&ended);
        assert_eq!(by, Some(libc::SIGKILL));
    }

    #[test]
    fn the_engine_is_wanted_unless_the_variable_says_otherwise() {
        assert!(!engine_off(&env(&[])));
        for name in SWITCHES {
            for off in ["0", "off", "false", " OFF ", "False"] {
                assert!(engine_off(&env(&[(name, off)])), "{name}={off:?}");
            }
            for on in ["1", "on", "", "no", "00"] {
                assert!(!engine_off(&env(&[(name, on)])), "{name}={on:?}");
            }
        }
        // Either name turns it off, whatever the other says.
        assert!(engine_off(&env(&[
            ("LUCID_CLI_ENGINE", "1"),
            ("LUCID_TUI_ENGINE", "0")
        ])));
    }

    fn reply(env: &Value, capabilities: &Value) -> Value {
        json!({ "clientId": "cli-abc123", "env": env, "capabilities": capabilities })
    }

    #[test]
    fn a_well_formed_reply_gives_the_variables_and_what_the_engine_can_do() {
        let v = reply(
            &json!({ "LUCID_LANE_CHANNEL": "k", "LUCID_INTERJECT_TARGET": "cli-abc123" }),
            &json!({ "browser": true, "secretIntake": false, "creator": 1, "codeGraphAgent": true, "more": true }),
        );
        let got = parse_reply(&v).expect("well formed");
        assert_eq!(got.client_id, "cli-abc123");
        assert_eq!(
            got.env,
            env(&[
                ("LUCID_LANE_CHANNEL", "k"),
                ("LUCID_INTERJECT_TARGET", "cli-abc123")
            ])
        );
        // Only `true` is yes.
        let want = Capabilities {
            window: true,
            secret_intake: false,
            creator: false,
            code_graph: true,
        };
        assert_eq!(got.capabilities, want);
    }

    #[test]
    fn one_bad_variable_makes_the_whole_reply_malformed() {
        let caps = json!({});
        for bad in [
            json!({ "LUCID_KB_RETRIEVE_URL": "a", "PATH": "/evil" }),
            json!({ "LUCID_KB_RETRIEVE_URL": "a", "LUCID_FLEET_STATUS_URL": 1 }),
            json!({ "LUCID_KB_RETRIEVE_URL": null }),
            json!({ "lucid_kb_retrieve_url": "a" }),
            json!({ "LD_PRELOAD": "x.so" }),
            json!(["LUCID_KB_RETRIEVE_URL"]),
            json!("LUCID_KB_RETRIEVE_URL=a"),
            Value::Null,
        ] {
            assert!(parse_reply(&reply(&bad, &caps)).is_none(), "{bad}");
        }
        assert!(parse_reply(&reply(&json!({}), &caps)).is_some());
        let both = json!({ "LUCID_KB_RETRIEVE_URL": "a", "LUCID_FLEET_STATUS_URL": "b" });
        assert!(parse_reply(&reply(&both, &caps)).is_some());
    }

    #[test]
    fn a_reply_without_its_parts_is_malformed() {
        let ok = reply(&json!({}), &json!({}));
        for (part, bad) in [
            ("clientId", json!("")),
            ("clientId", json!(7)),
            ("clientId", Value::Null),
            ("capabilities", Value::Null),
            ("capabilities", json!("all")),
            ("env", Value::Null),
        ] {
            let mut v = ok.clone();
            v[part] = bad.clone();
            assert!(parse_reply(&v).is_none(), "{part}: {bad}");
            let mut v = ok.clone();
            v.as_object_mut().expect("object").remove(part);
            assert!(parse_reply(&v).is_none(), "no {part}");
        }
        for not_object in [json!([]), json!("x"), json!(1), Value::Null] {
            assert!(parse_reply(&not_object).is_none(), "{not_object}");
        }
    }

    #[test]
    fn a_headless_engine_gets_an_own_port_its_mark_and_the_data_root() {
        let base = env(&[
            ("HOME", "/h"),
            ("PORT", "5319"),
            ("LUCID_DATA_ROOT", "/old"),
        ]);
        assert_eq!(
            headless_env(&base, Some("/app")),
            env(&[
                ("HOME", "/h"),
                ("PORT", "0"),
                ("LUCID_DATA_ROOT", "/app"),
                ("LUCID_CLI_SPAWNED", "1"),
                ("LUCID_TUI_SPAWNED", "1"),
            ])
        );
        // Without an app data root the engine keeps the root it was given.
        assert_eq!(
            headless_env(&base, None)
                .get("LUCID_DATA_ROOT")
                .map(String::as_str),
            Some("/old")
        );
    }

    #[test]
    fn a_lucid_name_the_route_does_not_send_is_left_out_and_the_rest_is_taken() {
        for name in [
            "LUCID_SCANNER_DIR",
            "LUCID_BUN_BIN",
            "LUCID_OMP_BIN",
            "LUCID_DATA_ROOT",
            "LUCID_WORKSPACE",
            "LUCID_GIT_URL",
        ] {
            let v = reply(
                &json!({ name: "/x", "LUCID_KB_RETRIEVE_URL": "a" }),
                &json!({}),
            );
            let got = parse_reply(&v).expect("the rest is used");
            assert_eq!(got.env, env(&[("LUCID_KB_RETRIEVE_URL", "a")]), "{name}");
            // As in the TypeScript, a value that is not text refuses the reply under any name.
            assert!(parse_reply(&reply(&json!({ name: 1 }), &json!({}))).is_none());
        }
    }

    #[test]
    fn the_web_read_address_of_an_older_engine_reaches_the_session() {
        let v = reply(&json!({ "LUCID_WEB_READ_URL": "u" }), &json!({}));
        let got = parse_reply(&v).expect("well formed");
        assert_eq!(got.env, env(&[("LUCID_WEB_READ_URL", "u")]));
    }

    #[test]
    fn the_switch_is_trimmed_as_javascript_trims() {
        assert!(engine_off(&env(&[("LUCID_CLI_ENGINE", "\u{feff}0")])));
        assert!(engine_off(&env(&[("LUCID_TUI_ENGINE", "off\u{2028}")])));
        // U+0085 is white space to Rust and not to JavaScript.
        assert!(!engine_off(&env(&[("LUCID_CLI_ENGINE", "0\u{85}")])));
    }

    #[test]
    fn the_last_line_is_the_last_with_text_cut_to_300_characters() {
        let tail = |text: &str| Mutex::new(text.as_bytes().to_vec());
        assert_eq!(last_line(&tail("")), "");
        assert_eq!(last_line(&tail("first\n  port busy  \n\n \n")), "port busy");
        let long = "x".repeat(400);
        assert_eq!(last_line(&tail(&long)).len(), 300);
    }
}
