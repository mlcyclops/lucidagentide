// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine lifecycle of `desktop/main.ts`: spawn (`startDevServer`, :500), the nonce-checked health
//! wait (`waitForServer`, :590; `engineAnswersHealth`, :357), stop (`stopCurrentEngine`, :373),
//! restart (`restartEngineNow`, :415) and the end of a run (`endRun`, :241), behind the [`Spawner`],
//! [`EngineNet`] and [`ProcessOps`] seams so the policy is tested with fakes.
//!
//! Not here (callers own them): engine.log banner and incident records, the run ledger file, dialogs,
//! the vault shutdown request, credential env preparation.

use std::fmt::Write as _;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::leftover_reaper::{
    LeftoverTarget, ProcRow, ProcessOps, Signal, StopFate, engine_record_from_probe,
    plan_leftovers, role_of, stop_processes, strict_descendants,
};
use lucid_base::run_ledger::EngineRecord;

use super::hide_window;
use super::launch::SpawnPlan;
use super::launch_keys::Nonce;
use super::port_guard::{HealthVerdict, health_body, health_verdict};

const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// One `GET http://127.0.0.1:<port>/api/health` over a plain socket: `(res.ok, body text)`. `main.ts`
/// sends no token header on this route (`dev.ts` exempts it). `timeout` bounds the whole request, as the
/// TypeScript fetch abort does; the response is capped at [`HEALTH_MAX`] bytes.
///
/// # Errors
/// Nothing listening, a timeout, or a response that is not HTTP.
pub fn http_health(port: u16, timeout: Duration) -> io::Result<(bool, String)> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((LOOPBACK, port)), timeout)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    // One write: `write!` would send the request in pieces.
    s.write_all(format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nConnection: close\r\n\r\n").as_bytes())?;
    let deadline = Instant::now() + timeout;
    let mut raw = Vec::new();
    let mut buf = [0_u8; 4096];
    // A server that closes with unread input resets the socket; a complete response read before
    // that still counts.
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        s.set_read_timeout(Some(left))?;
        match s.read(&mut buf) {
            Ok(0) => return parse_http_response(&raw),
            Ok(n) if raw.len() + n > HEALTH_MAX => return Err(bad("health response too large")),
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return parse_http_response(&raw).map_err(|_| e),
        }
    }
}

/// Largest `/api/health` response read; the real one is well under 1 KiB.
const HEALTH_MAX: usize = 64 * 1024;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Status and body of a `Connection: close` HTTP/1.x response (Content-Length, chunked, or to EOF).
fn parse_http_response(raw: &[u8]) -> io::Result<(bool, String)> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| bad("no header end"))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let code: u16 = status_line
        .strip_prefix("HTTP/1.")
        .and_then(|r| r.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| bad("bad status line"))?;
    let header = |name: &str| {
        lines.clone().find_map(|l| {
            l.split_once(':')
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
                .map(|(_, v)| v.trim().to_owned())
        })
    };
    let body = &raw[split + 4..];
    let body = if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        dechunk(body)?
    } else if let Some(n) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body.get(..n).ok_or_else(|| bad("short body"))?.to_vec()
    } else {
        body.to_vec()
    };
    Ok((
        (200..300).contains(&code),
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

fn dechunk(mut b: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = b
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| bad("bad chunk"))?;
        let size_txt = String::from_utf8_lossy(&b[..eol]);
        let size = usize::from_str_radix(size_txt.split(';').next().unwrap_or_default().trim(), 16)
            .map_err(|_| bad("bad chunk size"))?;
        b = &b[eol + 2..];
        if size == 0 {
            return Ok(out);
        }
        out.extend_from_slice(b.get(..size).ok_or_else(|| bad("short chunk"))?);
        b = b.get(size + 2..).ok_or_else(|| bad("short chunk"))?;
    }
}

/// `portAccepting` (`desktop/main.ts:625`): does 127.0.0.1:`port` accept a TCP connection within 500ms?
pub fn port_accepting(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((LOOPBACK, port)),
        Duration::from_millis(500),
    )
    .is_ok()
}

/// `pickFreeLoopbackPort` (`desktop/main.ts:676`): bind 127.0.0.1:0, read the port, release it.
pub fn pick_free_loopback_port() -> Option<u16> {
    TcpListener::bind((LOOPBACK, 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .ok()
}

/// The network side of supervision.
pub trait EngineNet {
    /// One health GET: `(res.ok, body)`.
    ///
    /// # Errors
    /// Nothing answered (connection refused, timeout, not HTTP).
    fn health(&mut self, port: u16, timeout: Duration) -> io::Result<(bool, String)>;
    /// Does the port accept TCP connections right now?
    fn accepting(&mut self, port: u16) -> bool;
}

/// The real loopback network.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoopbackNet;

impl EngineNet for LoopbackNet {
    fn health(&mut self, port: u16, timeout: Duration) -> io::Result<(bool, String)> {
        http_health(port, timeout)
    }
    fn accepting(&mut self, port: u16) -> bool {
        port_accepting(port)
    }
}

/// `engineExit`: the engine process ended (or never started).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineExit {
    /// Exit code; None when killed by a signal or the spawn failed.
    pub code: Option<i32>,
}

/// A spawned engine process.
pub trait EngineChild {
    /// Its pid.
    fn pid(&self) -> u32;
    /// Some once it exited, None while running.
    fn try_exit(&mut self) -> Option<EngineExit>;
    /// Kill it by its handle (SIGKILL / `TerminateProcess`).
    ///
    /// # Errors
    /// The OS refused (it may already be gone).
    fn kill(&mut self) -> io::Result<()>;
    /// The last 4000 characters of its stdout and stderr (`engineTail`).
    fn tail(&self) -> String;
}

/// Starts engine processes.
pub trait Spawner {
    /// The child type.
    type Child: EngineChild;
    /// Spawn `plan`.
    ///
    /// # Errors
    /// The program could not be started.
    fn spawn(&mut self, plan: &SpawnPlan) -> io::Result<Self::Child>;
}

const TAIL_CHARS: usize = 4000;

/// `(tail + d).slice(-4000)`, counted in chars.
fn push_tail(tail: &mut String, d: &str) {
    tail.push_str(d);
    let n = tail.chars().count();
    if n > TAIL_CHARS {
        let cut = tail
            .char_indices()
            .nth(n - TAIL_CHARS)
            .map_or(0, |(i, _)| i);
        tail.drain(..cut);
    }
}

/// Spawns with `std::process`: exactly the plan's env, stdin ignored, stdout and stderr piped,
/// forwarded to this process's own streams and appended to `log` (engine.log) when given.
#[derive(Debug, Clone, Default)]
pub struct StdSpawner {
    /// engine.log, appended to (best-effort).
    pub log: Option<PathBuf>,
}

/// A child started by [`StdSpawner`].
#[derive(Debug)]
pub struct StdChild {
    child: Child,
    tail: Arc<Mutex<String>>,
}

/// Forward one child pipe to `out`, `log` and the tail until EOF.
fn pump<R: io::Read + Send + 'static, W: io::Write + 'static>(
    r: Option<R>,
    tail: Arc<Mutex<String>>,
    log: Option<PathBuf>,
    out: fn() -> W,
) {
    let Some(mut r) = r else { return };
    std::thread::spawn(move || {
        let mut file = log.and_then(|p| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .ok()
        });
        let mut buf = [0_u8; 8192];
        while let Ok(n) = r.read(&mut buf) {
            let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
                break;
            };
            let _ = out().write_all(chunk);
            if let Some(f) = file.as_mut() {
                let _ = f.write_all(chunk);
            }
            push_tail(
                &mut tail.lock().expect("engine output tail lock poisoned"),
                &String::from_utf8_lossy(chunk),
            );
        }
    });
}

impl Spawner for StdSpawner {
    type Child = StdChild;

    fn spawn(&mut self, plan: &SpawnPlan) -> io::Result<StdChild> {
        let mut cmd = Command::new(&plan.program);
        cmd.args(&plan.args)
            .current_dir(&plan.cwd)
            .env_clear()
            .envs(plan.env.vars().iter().map(|(k, v)| (k, v)));
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        let mut child = cmd.spawn()?;
        let tail = Arc::new(Mutex::new(String::new()));
        let log = self.log.clone();
        pump(
            child.stdout.take(),
            Arc::clone(&tail),
            log.clone(),
            io::stdout,
        );
        pump(child.stderr.take(), Arc::clone(&tail), log, io::stderr);
        Ok(StdChild { child, tail })
    }
}

impl EngineChild for StdChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }
    fn try_exit(&mut self) -> Option<EngineExit> {
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|s| EngineExit { code: s.code() })
    }
    fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }
    fn tail(&self) -> String {
        self.tail
            .lock()
            .expect("engine output tail lock poisoned")
            .clone()
    }
}

/// How `waitForServer` ended (`desktop/main.ts:589`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServerWait {
    /// Our engine answered with this launch's nonce.
    Ready,
    /// Something else answered; returned at once.
    Foreign(HealthVerdict),
    /// Never answered in time, or the engine exited.
    Down,
}

/// One process a stop dealt with, and its fate.
#[derive(Debug, Clone, PartialEq)]
pub struct StoppedProcess {
    /// The process, its role and why it was ours.
    pub target: LeftoverTarget,
    /// Stopped or not.
    pub fate: StopFate,
}

/// What `stopCurrentEngine` did (`desktop/main.ts:373`).
#[derive(Debug, Clone, PartialEq)]
pub struct StopReport {
    /// Every process found and its fate.
    pub processes: Vec<StoppedProcess>,
    /// Processes an engine that had already exited may have left. They still run: nothing proves
    /// that they are ours, so only the user may decide to stop them.
    pub unproven: Vec<LeftoverTarget>,
    /// Table read, engine gone, every process confirmed stopped, nothing unproven left.
    pub verified: bool,
    /// The incident event text.
    pub event: String,
    /// The engine.log lines.
    pub log: String,
}

/// Why a restart was refused or how it ended (`EngineRestartResult.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RestartReason {
    /// The run is ending: never spawn an engine it would orphan.
    Exiting,
    /// The engine answers health with this launch's nonce.
    EngineHealthy,
    /// The last restart was under a minute ago.
    RateLimited,
    /// Restarted and the new engine answered.
    Restarted,
    /// Something foreign answered on the port.
    PortForeign,
    /// The new engine did not answer in time.
    EngineDown,
}

impl RestartReason {
    /// The TypeScript string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exiting => "exiting",
            Self::EngineHealthy => "engine-healthy",
            Self::RateLimited => "rate-limited",
            Self::Restarted => "restarted",
            Self::PortForeign => "port-foreign",
            Self::EngineDown => "engine-down",
        }
    }
}

/// A restart's outcome; `events` and `stop` feed the caller's incident record.
#[derive(Debug, Clone, PartialEq)]
pub struct RestartOutcome {
    /// True only for [`RestartReason::Restarted`].
    pub ok: bool,
    /// Why.
    pub reason: RestartReason,
    /// Incident events (empty when refused).
    pub events: Vec<String>,
    /// The stop of the old engine (None when refused).
    pub stop: Option<StopReport>,
}

/// `ENGINE_RESTART_MIN_INTERVAL_MS` (`desktop/main.ts:353`).
pub const RESTART_MIN_INTERVAL: Duration = Duration::from_secs(60);
/// `waitForServer`'s default window.
pub const SERVER_WAIT: Duration = Duration::from_secs(30);

/// The incident event and engine.log lines of a stop (`desktop/main.ts:409-412`).
/// How the engine process itself ended up after a stop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EngineEnd {
    /// It had exited before the stop.
    AlreadyExited,
    /// It was running and is gone.
    Stopped,
    /// It was running and still is.
    StillRunning,
}

fn stop_texts(
    pid: u32,
    end: EngineEnd,
    processes: &[StoppedProcess],
    unproven: &[LeftoverTarget],
) -> (String, String) {
    let was_running = end != EngineEnd::AlreadyExited;
    let stopped = processes
        .iter()
        .filter(|p| p.fate == StopFate::Stopped)
        .count();
    let event = if end == EngineEnd::AlreadyExited {
        let mut event = "The engine process had already exited.".to_owned();
        if !processes.is_empty() {
            let _ = write!(
                event,
                " Stopped {stopped} of {} process(es) it left running.",
                processes.len()
            );
        }
        if !unproven.is_empty() {
            let _ = write!(
                event,
                " Left {} process(es) running that it may have started.",
                unproven.len()
            );
        }
        event
    } else if end == EngineEnd::StillRunning {
        "The engine process did not exit when stopped.".to_owned()
    } else {
        format!(
            "Stopped the engine and {} process(es) under it.",
            stopped.saturating_sub(1)
        )
    };
    let mut log = String::new();
    let lines = processes
        .iter()
        .map(|p| (p.fate.as_str(), &p.target))
        .chain(
            unproven
                .iter()
                .map(|t| ("left running, not proven ours", t)),
        );
    for (fate, t) in lines {
        let _ = writeln!(
            log,
            "- {fate}: pid {} {} ({})",
            t.row.pid, t.row.name, t.role
        );
    }
    if log.is_empty() {
        log = if was_running {
            format!("- Stopped engine pid {pid} by its process handle.\n")
        } else {
            format!(
                "- Engine pid {pid} had already exited; nothing it started was found running.\n"
            )
        };
    }
    (event, log)
}

/// [`ProcessOps`] that reaps our own child before every listing. Node reaps an exited child at once;
/// std does not, and an unreaped child stays in the table as a zombie, which would read as a survivor.
struct Reaping<'a, P, C> {
    procs: &'a mut P,
    child: Option<&'a mut C>,
}

impl<P: ProcessOps, C: EngineChild> ProcessOps for Reaping<'_, P, C> {
    fn list(&mut self, pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
        if let Some(c) = self.child.as_mut() {
            let _ = c.try_exit();
        }
        self.procs.list(pid)
    }
    fn signal(&mut self, pid: u32, sig: Signal) {
        self.procs.signal(pid, sig);
    }
    fn taskkill(&mut self, pids: &[u32]) {
        self.procs.taskkill(pids);
    }
    fn pause(&mut self, d: Duration) {
        self.procs.pause(d);
    }
    fn now(&mut self) -> Duration {
        self.procs.now()
    }
}

/// What a [`Supervisor`] runs.
#[derive(Debug, Clone)]
pub struct EngineTarget {
    /// The spawn.
    pub plan: SpawnPlan,
    /// Where the engine binds.
    pub port: u16,
    /// The nonce it must echo from `/api/health`.
    pub nonce: Nonce,
    /// `process.platform` string.
    pub platform: String,
    /// This process (never reaped).
    pub self_pid: u32,
}

/// One engine's lifecycle. `P` doubles as the clock (`now`, `pause`).
#[derive(Debug)]
pub struct Supervisor<S: Spawner, N: EngineNet, P: ProcessOps> {
    spawner: S,
    net: N,
    procs: P,
    plan: SpawnPlan,
    port: u16,
    nonce: Nonce,
    platform: String,
    self_pid: u32,
    child: Option<S::Child>,
    /// `engineExit`: Some once the current child exited or failed to spawn.
    exited: Option<EngineExit>,
    spawn_error_tail: String,
    record: Option<EngineRecord>,
    last_restart: Option<Duration>,
    ending: bool,
}

fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or_default()
        .floor()
}

impl<S: Spawner, N: EngineNet, P: ProcessOps> Supervisor<S, N, P> {
    /// A supervisor for `engine`.
    pub fn new(spawner: S, net: N, procs: P, engine: EngineTarget) -> Self {
        let EngineTarget {
            plan,
            port,
            nonce,
            platform,
            self_pid,
        } = engine;
        Self {
            spawner,
            net,
            procs,
            plan,
            port,
            nonce,
            platform,
            self_pid,
            child: None,
            exited: None,
            spawn_error_tail: String::new(),
            record: None,
            last_restart: None,
            ending: false,
        }
    }

    /// Replace the spawn plan (`main.ts` rebuilds the env on every start).
    pub fn set_plan(&mut self, plan: SpawnPlan) {
        self.plan = plan;
    }

    /// The engine record for the run ledger (`recordEngineInLedger`), once started.
    pub fn engine_record(&self) -> Option<&EngineRecord> {
        self.record.as_ref()
    }

    /// The current child's pid.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(EngineChild::pid)
    }

    /// `engineTail`: the last 4000 chars of output, or the spawn failure line.
    pub fn tail(&self) -> String {
        self.child
            .as_ref()
            .map_or_else(|| self.spawn_error_tail.clone(), EngineChild::tail)
    }

    /// `engineExit`, refreshed: Some once the current engine exited or failed to spawn.
    pub fn exit(&mut self) -> Option<EngineExit> {
        if self.exited.is_none() {
            self.exited = self.child.as_mut().and_then(EngineChild::try_exit);
        }
        self.exited
    }

    /// `startDevServer` (`desktop/main.ts:500`): spawn the plan, record it for the ledger. A spawn failure
    /// is not an error here: as `main.ts`'s `error` listener, it marks the engine exited with the
    /// message in the tail, so [`Self::wait_for_server`] returns `Down` at once.
    pub fn start(&mut self) {
        self.exited = None;
        self.spawn_error_tail.clear();
        match self.spawner.spawn(&self.plan) {
            Ok(child) => {
                let pid = child.pid();
                let cmd = self.plan.program.display().to_string();
                let spawned_at = epoch_ms();
                let row = NonZeroU32::new(pid)
                    .and_then(|p| self.procs.list(Some(p)).ok())
                    .and_then(|rows| rows.into_iter().find(|r| r.pid == pid));
                self.record = Some(engine_record_from_probe(
                    &self.platform,
                    pid,
                    row.as_ref(),
                    &cmd,
                    spawned_at,
                ));
                self.child = Some(child);
            }
            Err(e) => {
                self.child = None;
                push_tail(
                    &mut self.spawn_error_tail,
                    &format!("[engine] dev-server spawn failed: {e}\n"),
                );
                self.exited = Some(EngineExit { code: None });
            }
        }
    }

    fn verdict(&mut self, timeout: Duration) -> io::Result<HealthVerdict> {
        let (ok, text) = self.net.health(self.port, timeout)?;
        Ok(health_verdict(
            self.nonce.expose(),
            ok.then_some(&health_body(&text)),
        ))
    }

    /// `waitForServer` (`desktop/main.ts:590`): poll every 180ms until ours, foreign (at once), the
    /// engine exits, or `timeout` (default 30s) passes.
    pub fn wait_for_server(&mut self, timeout: Option<Duration>) -> ServerWait {
        let deadline = self.procs.now() + timeout.unwrap_or(SERVER_WAIT);
        while self.procs.now() < deadline {
            // ponytail: each GET is bounded by 3s (main.ts's fetch has none), so a stalled listener
            // cannot hang the wait past its deadline.
            match self.verdict(Duration::from_secs(3)) {
                Ok(HealthVerdict::Ours) => return ServerWait::Ready,
                Ok(HealthVerdict::NotReady) | Err(_) => {}
                Ok(v) => return ServerWait::Foreign(v),
            }
            if self.exit().is_some() {
                return ServerWait::Down;
            }
            self.procs.pause(Duration::from_millis(180));
        }
        ServerWait::Down
    }

    /// `engineAnswersHealth` (`desktop/main.ts:357`): one 3s probe; true only for our nonce.
    pub fn answers_health(&mut self) -> bool {
        self.verdict(Duration::from_secs(3))
            .is_ok_and(|v| v == HealthVerdict::Ours)
    }

    /// `waitPortFree` (`desktop/main.ts:283`): poll every 200ms up to `limit`; true when free.
    pub fn wait_port_free(&mut self, limit: Duration) -> bool {
        let deadline = self.procs.now() + limit;
        while self.procs.now() < deadline && self.net.accepting(self.port) {
            self.procs.pause(Duration::from_millis(200));
        }
        !self.net.accepting(self.port)
    }

    /// `stopCurrentEngine` (`desktop/main.ts:373`): stop the current engine and everything under it
    /// (walked with the creation-order check, each pid named), or, if it already exited, what the
    /// ledger record proves it left. What may be its orphan but is not proven to be keeps running and
    /// is reported. `verified` only when the table was read, the engine is gone, every process was
    /// confirmed stopped and nothing unproven is left.
    pub fn stop(&mut self) -> StopReport {
        let Some(pid) = self.pid() else {
            return StopReport {
                processes: Vec::new(),
                unproven: Vec::new(),
                verified: true,
                event: String::new(),
                log: String::new(),
            };
        };
        let was_running = self.exit().is_none();
        let mut targets: Vec<LeftoverTarget> = Vec::new();
        let mut unproven = Vec::new();
        let mut walked = false;
        if let Ok(rows) = self.procs.list(None) {
            if was_running {
                if let Some(root) = rows.iter().find(|r| r.pid == pid) {
                    targets.push(LeftoverTarget {
                        row: root.clone(),
                        role: "engine",
                        why: String::new(),
                    });
                    targets.extend(
                        strict_descendants(&rows, root, &self.platform)
                            .into_iter()
                            .map(|d| LeftoverTarget {
                                row: d.clone(),
                                role: role_of(&d.name),
                                why: String::new(),
                            }),
                    );
                    walked = true;
                }
            } else {
                if let Some(rec) = &self.record {
                    let plan =
                        plan_leftovers(&rows, Some(rec), self.self_pid, &self.platform, None);
                    (targets, unproven) = (plan.targets, plan.unproven);
                }
                walked = true;
            }
        }
        let mut processes = Vec::new();
        if !targets.is_empty() {
            let rows: Vec<_> = targets.iter().map(|t| t.row.clone()).collect();
            let mut ops = Reaping {
                procs: &mut self.procs,
                child: self.child.as_mut(),
            };
            let fates = stop_processes(&mut ops, &rows, &self.platform, None);
            processes = targets
                .into_iter()
                .map(|t| StoppedProcess {
                    fate: fates
                        .iter()
                        .find(|(p, _)| *p == t.row.pid)
                        .map_or(StopFate::StopFailed, |f| f.1),
                    target: t,
                })
                .collect();
        }
        if self.exit().is_none()
            && let Some(c) = self.child.as_mut()
        {
            let _ = c.kill();
        }
        let deadline = self.procs.now() + Duration::from_secs(5);
        while self.exit().is_none() && self.procs.now() < deadline {
            self.procs.pause(Duration::from_millis(50));
        }
        let running = self.exit().is_none();
        let (event, log) = stop_texts(
            pid,
            match (was_running, running) {
                (false, _) => EngineEnd::AlreadyExited,
                (true, true) => EngineEnd::StillRunning,
                (true, false) => EngineEnd::Stopped,
            },
            &processes,
            &unproven,
        );
        let verified = walked
            && !running
            && unproven.is_empty()
            && processes.iter().all(|p| p.fate == StopFate::Stopped);
        StopReport {
            processes,
            unproven,
            verified,
            event,
            log,
        }
    }

    /// `restartEngineNow` (`desktop/main.ts:415`): refused while ending, while our engine answers, or
    /// within a minute of the last restart; else stop, wait up to 6s for the port, start, wait.
    /// (`main.ts` shares one in-flight restart between concurrent callers; `&mut self` serializes here.)
    pub fn restart(&mut self, trigger: &str) -> RestartOutcome {
        let refused = |reason| RestartOutcome {
            ok: false,
            reason,
            events: Vec::new(),
            stop: None,
        };
        if self.ending {
            return refused(RestartReason::Exiting);
        }
        if self.answers_health() {
            return refused(RestartReason::EngineHealthy);
        }
        let now = self.procs.now();
        if self
            .last_restart
            .is_some_and(|last| now.saturating_sub(last) < RESTART_MIN_INTERVAL)
        {
            return refused(RestartReason::RateLimited);
        }
        self.last_restart = Some(now);
        let mut events = vec![format!(
            "The engine stopped answering status checks and a restart was {trigger}."
        )];
        let stop = self.stop();
        events.push(stop.event.clone());
        if !self.wait_port_free(Duration::from_secs(6)) {
            events.push(format!(
                "Port {} was still in use after the engine stopped.",
                self.port
            ));
        }
        self.start();
        let up = self.wait_for_server(None);
        let (ok, reason) = match up {
            ServerWait::Ready => (true, RestartReason::Restarted),
            ServerWait::Foreign(_) => (false, RestartReason::PortForeign),
            ServerWait::Down => (false, RestartReason::EngineDown),
        };
        events.push(match up {
            ServerWait::Ready => "The new engine answered its health check.".to_owned(),
            ServerWait::Foreign(_) => format!("Another program answered on port {}; it is not the product's engine and was not shown.", self.port),
            ServerWait::Down => "The new engine did not answer its health check in time.".to_owned(),
        });
        RestartOutcome {
            ok,
            reason,
            events,
            stop: Some(stop),
        }
    }

    /// `endRun` (`desktop/main.ts:241`) minus the vault request and the 20s race (the caller's): mark the
    /// run ending (restarts refuse from now on) and stop the engine tree. The run may be marked clean
    /// only when the report is `verified`.
    pub fn end_run(&mut self) -> StopReport {
        self.ending = true;
        self.stop()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::engine::launch::EnvPlan;

    #[derive(Debug, Default)]
    struct World {
        clock: Duration,
        rows: Vec<ProcRow>,
        alive: bool,
        exit_on_kill: bool,
        killed: u32,
    }

    type Shared = Arc<Mutex<World>>;

    fn w(s: &Shared) -> std::sync::MutexGuard<'_, World> {
        s.lock().expect("world")
    }

    #[derive(Debug)]
    struct FakeChild(Shared, u32);
    impl EngineChild for FakeChild {
        fn pid(&self) -> u32 {
            self.1
        }
        fn try_exit(&mut self) -> Option<EngineExit> {
            (!w(&self.0).alive).then_some(EngineExit { code: Some(1) })
        }
        fn kill(&mut self) -> io::Result<()> {
            let mut g = w(&self.0);
            g.killed += 1;
            if g.exit_on_kill {
                g.alive = false;
                let pid = self.1;
                g.rows.retain(|r| r.pid != pid);
            }
            Ok(())
        }
        fn tail(&self) -> String {
            "engine output".into()
        }
    }

    #[derive(Debug)]
    struct FakeSpawner(Shared, u32, Option<&'static str>);
    impl Spawner for FakeSpawner {
        type Child = FakeChild;
        fn spawn(&mut self, _plan: &SpawnPlan) -> io::Result<FakeChild> {
            if let Some(why) = self.2 {
                return Err(io::Error::new(io::ErrorKind::NotFound, why));
            }
            self.1 += 1;
            let mut g = w(&self.0);
            g.alive = true;
            let at = 1_000_000.0 + f64::from(self.1) * 10_000.0;
            g.rows.push(ProcRow {
                pid: self.1,
                ppid: 1,
                name: "bun".into(),
                exe: None,
                command: Some("/b/bun run desktop/dev.ts".into()),
                started_at: Some(at),
                cpu_ms: None,
                io_bytes: None,
            });
            g.rows.push(ProcRow {
                pid: self.1 + 500,
                ppid: self.1,
                name: "omp".into(),
                exe: None,
                command: None,
                started_at: Some(at + 1000.0),
                cpu_ms: None,
                io_bytes: None,
            });
            Ok(FakeChild(Arc::clone(&self.0), self.1))
        }
    }

    /// Scripted health answers; once exhausted, "connection refused".
    #[derive(Debug)]
    struct FakeNet(VecDeque<(bool, &'static str)>);
    impl EngineNet for FakeNet {
        fn health(&mut self, _port: u16, _t: Duration) -> io::Result<(bool, String)> {
            self.0
                .pop_front()
                .map(|(ok, b)| (ok, b.to_owned()))
                .ok_or_else(|| io::Error::from(io::ErrorKind::ConnectionRefused))
        }
        fn accepting(&mut self, _port: u16) -> bool {
            false
        }
    }

    #[derive(Debug)]
    struct FakeProcs(Shared);
    impl ProcessOps for FakeProcs {
        fn list(&mut self, _pid: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
            Ok(w(&self.0).rows.clone())
        }
        fn signal(&mut self, pid: u32, _sig: Signal) {
            let mut g = w(&self.0);
            g.rows.retain(|r| r.pid != pid);
            if pid < 500 {
                g.alive = false;
            }
        }
        fn taskkill(&mut self, _pids: &[u32]) {}
        fn pause(&mut self, d: Duration) {
            w(&self.0).clock += d;
        }
        fn now(&mut self) -> Duration {
            w(&self.0).clock
        }
    }

    const OURS: (bool, &str) = (true, r#"{"ok":true,"nonce":"n0nce"}"#);

    fn sup(
        world: &Shared,
        health: Vec<(bool, &'static str)>,
        spawn_fails: Option<&'static str>,
    ) -> Supervisor<FakeSpawner, FakeNet, FakeProcs> {
        let plan = SpawnPlan {
            program: "/b/bun".into(),
            args: vec!["run".into(), "desktop/dev.ts".into()],
            cwd: "/repo".into(),
            env: EnvPlan::default(),
            compiled: false,
        };
        Supervisor::new(
            FakeSpawner(Arc::clone(world), 0, spawn_fails),
            FakeNet(health.into()),
            FakeProcs(Arc::clone(world)),
            EngineTarget {
                plan,
                port: 5319,
                nonce: Nonce::new("n0nce".into()),
                platform: "linux".into(),
                self_pid: 4242,
            },
        )
    }

    #[test]
    fn waits_through_not_ready_until_our_nonce() {
        let world = Shared::default();
        let mut s = sup(
            &world,
            vec![
                (false, "starting"),
                (true, r#"{"ok":true,"nonce":"n0nce"}"#),
            ],
            None,
        );
        s.start();
        assert_eq!(s.pid(), Some(1));
        assert_eq!(
            s.engine_record()
                .map(|r| (r.pid, r.exe.as_str(), r.started_at)),
            Some((1, "/b/bun", 1_010_000.0))
        );
        assert_eq!(s.wait_for_server(None), ServerWait::Ready);
        assert_eq!(w(&world).clock, Duration::from_millis(180));
    }

    #[test]
    fn foreign_answer_returns_at_once_and_down_on_exit_or_timeout() {
        let world = Shared::default();
        let mut s = sup(&world, vec![(true, r#"{"ok":true,"nonce":"evil"}"#)], None);
        s.start();
        assert_eq!(
            s.wait_for_server(None),
            ServerWait::Foreign(HealthVerdict::ForeignWrongNonce)
        );
        assert_eq!(
            s.wait_for_server(Some(Duration::from_secs(1))),
            ServerWait::Down
        );
        assert!(w(&world).clock >= Duration::from_secs(1));
        w(&world).alive = false;
        let before = w(&world).clock;
        assert_eq!(s.wait_for_server(None), ServerWait::Down);
        assert_eq!(w(&world).clock, before, "a dead engine is not waited on");
    }

    #[test]
    fn spawn_failure_is_down_with_the_reason_in_the_tail() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], Some("no bun"));
        s.start();
        assert_eq!(s.wait_for_server(None), ServerWait::Down);
        assert_eq!(s.tail(), "[engine] dev-server spawn failed: no bun\n");
        assert!(s.stop().verified, "no engine was ever started");
    }

    #[test]
    fn stop_walks_the_tree_and_verifies() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start();
        let r = s.stop();
        assert!(r.verified, "{r:?}");
        assert_eq!(
            r.processes
                .iter()
                .map(|p| (p.target.row.pid, p.target.role, p.fate))
                .collect::<Vec<_>>(),
            [
                (1, "engine", StopFate::Stopped),
                (501, "agent (omp)", StopFate::Stopped)
            ]
        );
        assert_eq!(r.event, "Stopped the engine and 1 process(es) under it.");
        assert_eq!(w(&world).rows, []);
    }

    #[test]
    fn stop_of_an_exited_engine_reports_its_orphans_and_leaves_them_running() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start();
        {
            let mut g = w(&world);
            g.alive = false;
            g.rows.retain(|r| r.pid != 1);
        }
        let r = s.stop();
        assert!(!r.verified, "{r:?}");
        assert_eq!(r.processes, []);
        assert_eq!(
            r.unproven
                .iter()
                .map(|t| (t.row.pid, t.role))
                .collect::<Vec<_>>(),
            [(501, "agent (omp)")]
        );
        assert_eq!(
            r.event,
            "The engine process had already exited. Left 1 process(es) running that it may have started."
        );
        assert_eq!(
            r.log,
            "- left running, not proven ours: pid 501 omp (agent (omp))\n"
        );
        assert_eq!(w(&world).rows.len(), 1);
        assert_eq!(w(&world).killed, 0);
    }

    #[test]
    fn stop_of_an_exited_engine_that_left_nothing_is_verified() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start();
        {
            let mut g = w(&world);
            g.alive = false;
            g.rows.clear();
        }
        let r = s.stop();
        assert!(r.verified, "{r:?}");
        assert_eq!(r.event, "The engine process had already exited.");
        assert_eq!(
            r.log,
            "- Engine pid 1 had already exited; nothing it started was found running.\n"
        );
    }

    #[test]
    fn restart_gates_then_replaces_the_engine() {
        let world = Shared::default();
        let mut s = sup(
            &world,
            vec![OURS, (false, ""), OURS, (false, ""), (false, "")],
            None,
        );
        s.start();
        assert_eq!(
            s.restart("requested by the window").reason,
            RestartReason::EngineHealthy
        );
        let r = s.restart("requested by the window");
        assert!(r.ok && r.reason == RestartReason::Restarted, "{r:?}");
        assert_eq!(s.pid(), Some(2));
        assert_eq!(
            r.events.first().map(String::as_str),
            Some(
                "The engine stopped answering status checks and a restart was requested by the window."
            )
        );
        assert_eq!(s.restart("x").reason, RestartReason::RateLimited);
        w(&world).clock += RESTART_MIN_INTERVAL;
        s.end_run();
        assert_eq!(s.restart("x").reason, RestartReason::Exiting);
    }

    #[test]
    fn http_parsing() {
        let (ok, body) = parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 12\r\n\r\n{\"ok\":true}\nextra").expect("parse");
        assert!(ok);
        assert_eq!(body, "{\"ok\":true}\n");
        let (ok, body) = parse_http_response(b"HTTP/1.1 503 x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n").expect("parse");
        assert!(!ok);
        assert_eq!(body, "abcde");
        assert!(parse_http_response(b"SSH-2.0-OpenSSH\r\n\r\n").is_err());
        let mut t = "a".repeat(3999);
        push_tail(&mut t, "bcd");
        assert_eq!((t.len(), &t[3996..]), (4000, "abcd"));
    }

    #[test]
    fn real_socket_health_and_ports() {
        let l = TcpListener::bind((LOOPBACK, 0)).expect("bind");
        let port = l.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().expect("accept");
            let mut req = Vec::new();
            let mut buf = [0_u8; 256];
            while !req.ends_with(b"\r\n\r\n") {
                let n = c.read(&mut buf).expect("read");
                assert_ne!(n, 0, "request ended early");
                req.extend_from_slice(&buf[..n]);
            }
            let head = String::from_utf8_lossy(&req).into_owned();
            c.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 27\r\n\r\n{\"ok\":true,\"nonce\":\"n0nce\"}",
            )
            .expect("write");
            head
        });
        let (ok, body) = http_health(port, Duration::from_secs(2)).expect("health");
        assert!(ok);
        assert_eq!(
            health_verdict("n0nce", ok.then_some(&health_body(&body))),
            HealthVerdict::Ours
        );
        let head = server.join().expect("server");
        assert!(
            head.starts_with("GET /api/health HTTP/1.1\r\n")
                && !head.to_ascii_lowercase().contains("x-lucid-token")
        );
        assert!(pick_free_loopback_port().is_some_and(|p| p != 0));
        // A released listener can still accept: macOS sets CLOEXEC after `socket()`, so a child spawned
        // by a parallel test may hold it. A connected client's port is taken and never listens.
        let peer = TcpListener::bind((LOOPBACK, 0)).expect("bind");
        let client = TcpStream::connect(peer.local_addr().expect("addr")).expect("connect");
        assert!(!port_accepting(client.local_addr().expect("addr").port()));
    }

    /// A listener that trickles one byte at a time must not hold the check past its total timeout.
    #[test]
    fn http_health_timeout_bounds_the_whole_request() {
        let l = TcpListener::bind((LOOPBACK, 0)).expect("bind");
        let port = l.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().expect("accept");
            for _ in 0..20 {
                if c.write_all(b"H").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        let t = Instant::now();
        assert!(http_health(port, Duration::from_millis(500)).is_err());
        assert!(
            t.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t.elapsed()
        );
        server.join().expect("server");
    }

    /// Boots the real engine (`bun desktop/dev.ts`) on a free port with an isolated data root, waits for
    /// the nonce handshake, then stops it. Needs bun and the repo's `node_modules`.
    #[test]
    #[ignore = "needs bun (LUCID_TEST_BUN) and a `bun install`ed repo, which CI for the Rust workspace lacks; about 2.5s when present"]
    fn real_engine_boots_and_stops() {
        use lucid_base::leftover_reaper::SystemProcesses;
        let bun = std::env::var("LUCID_TEST_BUN").expect("LUCID_TEST_BUN");
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let data = crate::engine::discovery::temp_dir("engine").expect("tmp");
        let port = pick_free_loopback_port().expect("port");
        let nonce = Nonce::generate().expect("nonce");
        let mut env = EnvPlan::default();
        // start_qa_fleet.mjs isolation: drop LUCID_*, PI_*, OMP_*, FAKE_*; own data root and settings.
        env.extend(
            &std::env::vars()
                .filter(|(k, _)| {
                    !["LUCID_", "PI_", "OMP_", "FAKE_"]
                        .iter()
                        .any(|p| k.to_ascii_uppercase().starts_with(p))
                })
                .collect::<Vec<_>>(),
        );
        env.set("PORT", port.to_string());
        env.set("LUCID_DATA_ROOT", data.display().to_string());
        env.set(
            "LUCID_GUI_SETTINGS_FILE",
            data.join("lucid-gui.json").display().to_string(),
        );
        env.set("LUCID_JOB_OS_TASKS", "0");
        env.set("LUCID_ENGINE_NONCE", nonce.expose());
        env.set("LUCID_MAIN_PID", std::process::id().to_string());
        let plan = SpawnPlan {
            program: bun.into(),
            args: vec!["run".into(), "desktop/dev.ts".into()],
            cwd: repo,
            env,
            compiled: false,
        };
        let mut s = Supervisor::new(
            StdSpawner::default(),
            LoopbackNet,
            SystemProcesses::new("linux"),
            EngineTarget {
                plan,
                port,
                nonce,
                platform: "linux".into(),
                self_pid: std::process::id(),
            },
        );
        s.start();
        let up = s.wait_for_server(Some(Duration::from_secs(60)));
        let report = s.end_run();
        let _ = std::fs::remove_dir_all(&data);
        assert_eq!(up, ServerWait::Ready, "tail: {}", s.tail());
        assert!(report.verified, "{report:?}");
    }
}
