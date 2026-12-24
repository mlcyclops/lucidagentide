// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine lifecycle of `desktop/main.ts`: spawn (`startDevServer`, :500), the nonce-checked health
//! wait (`waitForServer`, :590; `engineAnswersHealth`, :357), stop (`stopCurrentEngine`, :373),
//! restart (`restartEngineNow`, :415) and the end of a run (`endRun`, :241), behind the [`Spawner`],
//! [`EngineNet`] and [`ProcessOps`] seams so the policy is tested with fakes.
//!
//! Whose a process is, what a stop ends and what it only reports: `lucid_base::leftover_reaper`. While
//! an engine runs, [`Supervisor::observe`] writes its helpers down, so that a stop can name those that
//! it can no longer trace to the engine. They stay on that list, over restarts and through the run
//! ledger, until a listing shows that they are gone. Stricter than the original: on Windows the job of
//! a running engine has a veto, a process it does not hold is reported and not ended.
//!
//! # Time
//!
//! A process list that never answers must not hold anything up, so each job has one budget for all it
//! asks and waits for: [`START_BUDGET`] for the recovery and the first look at the new engine,
//! [`RESTART_STOP_BUDGET`] for the stop in a restart, [`QUIT_BUDGET`] from the moment the app closes until
//! its engine is stopped. When the budget of a stop runs out, the engine itself is killed by its
//! handle, which needs no list, and the stop is not `verified`. A restart gives up between its steps
//! once the run is ending; the quit waits for the step in progress out of its own budget.
//!
//! Not here (callers own them): engine.log banner and incident records, the run ledger file, dialogs,
//! the vault's part of the end of a run, credential env preparation.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::leftover_reaper::{
    ChildRecord, EngineVerdict, LeftoverPlan, LeftoverTarget, ProcRow, ProcessOps, QUERY_LIMIT,
    Signal, StopFate, current_engine_targets, engine_record_from_probe, held_lanes, list_until,
    may_be_same, plan_leftovers, recorded_alive, role_of, stop_processes,
};
use lucid_base::owned_child::OwnedChild;
use lucid_base::run_ledger::EngineRecord;

use super::js::iso_from_ms;
use super::launch::SpawnPlan;
use super::launch_keys::Nonce;
use super::port_guard::{HealthVerdict, health_body, health_verdict};

const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// One `GET http://127.0.0.1:<port>/api/health` over a plain socket: `(res.ok, body text)`. `main.ts`
/// sends no token header on this route (`dev.ts` exempts it). `timeout` bounds the whole request, as the
/// TypeScript fetch abort does; the response is capped at `HEALTH_MAX` bytes.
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
    /// Which processes of `rows`, a listing just taken, the system itself counts as this engine's: its
    /// process group or job, the engine included. `None` when the system cannot tell.
    fn members(&self, rows: &[ProcRow]) -> Option<HashSet<u32>>;
    /// The last 4000 characters of its stdout and stderr (`engineTail`).
    fn tail(&self) -> String;
    /// The last whole lines of its stderr alone.
    fn stderr_lines(&self) -> String;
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

/// As [`push_tail`], and a line that loses its beginning goes as a whole, so that every line there is a whole one.
fn push_lines(tail: &mut String, d: &str) {
    let whole = tail.len() + d.len();
    push_tail(tail, d);
    if tail.len() < whole {
        let cut = tail.find('\n').map_or(tail.len(), |at| at + 1);
        tail.drain(..cut);
    }
}

/// Spawns with `std::process`: exactly the plan's env, its line on stdin or stdin ignored, stdout and stderr piped,
/// forwarded to this process's own streams and appended to `log` (engine.log) when given.
#[derive(Debug, Clone, Default)]
pub struct StdSpawner {
    /// engine.log, appended to (best-effort).
    pub log: Option<PathBuf>,
    /// The output of the child it started last.
    pub output: LatestOutput,
}

/// The end of the output of the child that a [`StdSpawner`] started last, for a thread that must not wait for the
/// supervisor.
#[derive(Debug, Clone, Default)]
pub struct LatestOutput(Arc<Mutex<Arc<Mutex<String>>>>);

impl LatestOutput {
    /// What `look` makes of it.
    ///
    /// # Panics
    /// A thread panicked while it held the output.
    pub fn read<T>(&self, look: impl FnOnce(&str) -> T) -> T {
        let tail = Arc::clone(&self.0.lock().expect("engine output lock poisoned"));
        let tail = tail.lock().expect("engine output tail lock poisoned");
        look(&tail)
    }
}

/// Adds a dated section to engine.log. Best-effort, as the engine's own output is.
pub fn append_log(path: &Path, what: &str, lines: &str) {
    let at = iso_from_ms(epoch_ms()).unwrap_or_default();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path);
    if let Ok(mut f) = file {
        let _ = f.write_all(format!("\n--- {at} {what} ---\n{lines}").as_bytes());
    }
}

/// A child started by [`StdSpawner`].
#[derive(Debug)]
pub struct StdChild {
    child: OwnedChild,
    tail: Arc<Mutex<String>>,
    stderr: Arc<Mutex<String>>,
}

/// Forward one child pipe to `out`, `log` and the tail until EOF, and to `own`, which holds this pipe alone.
fn pump<R: io::Read + Send + 'static, W: io::Write + 'static>(
    r: Option<R>,
    tail: Arc<Mutex<String>>,
    own: Option<Arc<Mutex<String>>>,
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
            let text = String::from_utf8_lossy(chunk);
            push_tail(
                &mut tail.lock().expect("engine output tail lock poisoned"),
                &text,
            );
            if let Some(own) = &own {
                push_lines(
                    &mut own.lock().expect("engine output tail lock poisoned"),
                    &text,
                );
            }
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
        cmd.stdin(
            plan.line
                .as_ref()
                .map_or_else(Stdio::null, |_| Stdio::piped()),
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        let mut child = OwnedChild::spawn(&mut cmd)?;
        if let Some((line, mut stdin)) = plan.line.as_ref().zip(child.take_stdin()) {
            // It fits in the pipe, so this waits for nobody. A program that has ended already says why itself.
            let _ = stdin.write_all(line.expose().as_bytes());
        }
        let tail = Arc::new(Mutex::new(String::new()));
        *self.output.0.lock().expect("engine output lock poisoned") = Arc::clone(&tail);
        let log = self.log.clone();
        let stderr = Arc::new(Mutex::new(String::new()));
        pump(
            child.take_stdout(),
            Arc::clone(&tail),
            None,
            log.clone(),
            io::stdout,
        );
        pump(
            child.take_stderr(),
            Arc::clone(&tail),
            Some(Arc::clone(&stderr)),
            log,
            io::stderr,
        );
        Ok(StdChild {
            child,
            tail,
            stderr,
        })
    }
}

impl EngineChild for StdChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }
    fn try_exit(&mut self) -> Option<EngineExit> {
        let exit = self.child.try_exit().ok().flatten();
        exit.map(|code| EngineExit { code })
    }
    fn kill(&mut self) -> io::Result<()> {
        self.child.kill()
    }
    fn members(&self, rows: &[ProcRow]) -> Option<HashSet<u32>> {
        self.child.members(rows)
    }
    fn tail(&self) -> String {
        self.tail
            .lock()
            .expect("engine output tail lock poisoned")
            .clone()
    }
    fn stderr_lines(&self) -> String {
        self.stderr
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
    /// Every process the stop set out to end, and its fate.
    pub processes: Vec<StoppedProcess>,
    /// What may be the engine's or an earlier engine's and was left running: only the user may decide
    /// to end it.
    pub unproven: Vec<LeftoverTarget>,
    /// The process list was read before and after, the engine is gone, all of `processes` are
    /// confirmed stopped and `unproven` is empty.
    pub verified: bool,
    /// The process list did not tell what the engine had started.
    pub unchecked: bool,
    /// The incident event text.
    pub event: String,
    /// The engine.log lines.
    pub log: String,
}

impl StopReport {
    /// Everything that may still run: what could not be ended and what was left alone.
    pub fn left(&self) -> impl Iterator<Item = &LeftoverTarget> {
        let failed = |p: &&StoppedProcess| p.fate == StopFate::StopFailed;
        let failed = self.processes.iter().filter(failed).map(|p| &p.target);
        failed.chain(&self.unproven)
    }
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
/// All the process queries and stopping of one start of the app.
pub const START_BUDGET: Duration = Duration::from_secs(10);
/// The stop inside a restart.
pub const RESTART_STOP_BUDGET: Duration = Duration::from_secs(10);
/// From the moment the app closes until its engine is stopped (`END_RUN_MS`, `desktop/main.ts`).
pub const QUIT_BUDGET: Duration = Duration::from_secs(20);
/// The part of a stop's budget kept for killing the engine by its handle.
const LAST_RESORT: Duration = Duration::from_secs(1);

/// What the run ledger holds about engines, for the caller to save.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recorded {
    /// The current engine.
    pub engine: Option<EngineRecord>,
    /// Earlier engines that are not known to be gone.
    pub earlier: Vec<EngineRecord>,
    /// Helpers that ran when last seen.
    pub children: Vec<ChildRecord>,
}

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

/// The incident event and engine.log lines of a stop (`desktop/main.ts:409-412`). `unseen` is why what the
/// engine had started could not be checked, if so.
fn stop_texts(
    pid: Option<u32>,
    end: EngineEnd,
    processes: &[StoppedProcess],
    unproven: &[LeftoverTarget],
    unseen: Option<&str>,
) -> (String, String) {
    let stopped = processes
        .iter()
        .filter(|p| p.fate == StopFate::Stopped)
        .count();
    let mut event = match (pid, end) {
        (None, _) => "No engine was running.".to_owned(),
        (_, EngineEnd::AlreadyExited) => "The engine process had already exited.".to_owned(),
        (_, EngineEnd::StillRunning) => "The engine process did not exit when stopped.".to_owned(),
        (_, EngineEnd::Stopped) => format!(
            "Stopped the engine and {} process(es) under it.",
            stopped.saturating_sub(1)
        ),
    };
    if !unproven.is_empty() {
        let _ = write!(
            event,
            " Left {} process(es) running that it may have started.",
            unproven.len()
        );
    }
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
    if let Some(pid) = pid
        && processes.is_empty()
    {
        let line = match end {
            EngineEnd::AlreadyExited => format!("- Engine pid {pid} had already exited.\n"),
            EngineEnd::Stopped => format!("- Stopped engine pid {pid} by its process handle.\n"),
            EngineEnd::StillRunning => format!("- Engine pid {pid} is still running.\n"),
        };
        log.insert_str(0, &line);
    }
    if let Some(why) = unseen {
        event.push_str(" What it had started could not be fully checked.");
        let _ = writeln!(
            log,
            "- Could not check what the engine had started ({why})."
        );
    } else if unproven.is_empty() {
        log.push_str("- No other process known to be the engine's is running.\n");
    }
    (event, log)
}

/// [`ProcessOps`] that leaves our own engine out of a listing once it has exited. It is not reaped, so
/// it can stay in the table as a zombie, which would read as a survivor.
struct Engineless<'a, P, C> {
    procs: &'a mut P,
    child: Option<&'a mut C>,
}

impl<P: ProcessOps, C: EngineChild> ProcessOps for Engineless<'_, P, C> {
    fn list(&mut self, pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
        let mut rows = self.procs.list(pid, limit)?;
        if let Some(c) = self.child.as_mut()
            && c.try_exit().is_some()
        {
            let engine = c.pid();
            rows.retain(|r| r.pid != engine);
        }
        Ok(rows)
    }
    fn signal(&mut self, row: &ProcRow, sig: Signal) {
        self.procs.signal(row, sig);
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
    /// Set once the run is ending: from then on no engine is started. Shared with the window.
    pub ending: Arc<AtomicBool>,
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
    /// Earlier engines that are not known to be gone.
    earlier: Vec<EngineRecord>,
    /// Helpers of this run's engines that ran at the last look.
    known: Vec<ProcRow>,
    /// Helpers named by an earlier run's ledger, not looked for yet.
    carried: Vec<ChildRecord>,
    /// A stop could not read the process list, so what that engine left is not known any more.
    blind: bool,
    last_restart: Option<Duration>,
    ending: Arc<AtomicBool>,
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
            ending,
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
            earlier: Vec::new(),
            known: Vec::new(),
            carried: Vec::new(),
            blind: false,
            last_restart: None,
            ending,
        }
    }

    /// Replace the spawn plan (`main.ts` rebuilds the env on every start).
    pub fn set_plan(&mut self, plan: SpawnPlan) {
        self.plan = plan;
    }

    /// Takes over what an earlier run left unsettled: engines not known to be gone, and helpers.
    pub fn carry(&mut self, earlier: Vec<EngineRecord>, children: Vec<ChildRecord>) {
        self.earlier.extend(earlier);
        self.carried.extend(children);
    }

    /// What the run ledger should say now (`recordEngineInLedger`).
    pub fn recorded(&self) -> Recorded {
        let known = self.known.iter().map(|r| ChildRecord {
            pid: r.pid,
            started_at: r.started_at,
            name: r.name.clone(),
        });
        Recorded {
            engine: self.record.clone(),
            earlier: self.earlier.clone(),
            children: known.chain(self.carried.iter().cloned()).collect(),
        }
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

    /// The last whole lines that the front door wrote itself: its stderr, which holds nothing of the engine's. Empty
    /// without a front door, where that stream is the engine's.
    pub fn door_lines(&self) -> String {
        match &self.child {
            Some(child) if self.plan.line.is_some() => child.stderr_lines(),
            _ => String::new(),
        }
    }

    /// `engineExit`, refreshed: Some once the current engine exited or failed to spawn.
    pub fn exit(&mut self) -> Option<EngineExit> {
        if self.exited.is_none() {
            self.exited = self.child.as_mut().and_then(EngineChild::try_exit);
        }
        self.exited
    }

    fn is_ending(&self) -> bool {
        self.ending.load(Ordering::SeqCst)
    }

    /// `startDevServer` (`desktop/main.ts:500`): spawn the plan, record it for the ledger. `save` gets the
    /// record at once, with the spawn time, and again when the process list has given the system's own
    /// start time, looked for at most `budget`. A spawn failure is not an error here: as `main.ts`'s
    /// `error` listener, it marks the engine exited with the message in the tail, so
    /// [`Self::wait_for_server`] returns `Down` at once.
    pub fn start(&mut self, budget: Duration, save: &mut dyn FnMut(Recorded)) {
        if self.child.is_some() && self.exit().is_none() {
            // It could not be stopped. Its record goes on, so that a later look or run can settle it.
            self.earlier.extend(self.record.take());
        }
        self.record = None;
        self.exited = None;
        self.spawn_error_tail.clear();
        match self.spawner.spawn(&self.plan) {
            Ok(child) => {
                let pid = child.pid();
                let cmd = self.plan.program.display().to_string();
                let at = epoch_ms();
                self.child = Some(child);
                let provisional = engine_record_from_probe(&self.platform, pid, None, &cmd, at);
                self.record = Some(provisional);
                save(self.recorded());
                let end = self.procs.now() + budget;
                let row = NonZeroU32::new(pid)
                    .and_then(|p| list_until(&mut self.procs, Some(p), end).ok())
                    .and_then(|rows| rows.into_iter().find(|r| r.pid == pid));
                if row.is_some() {
                    let record =
                        engine_record_from_probe(&self.platform, pid, row.as_ref(), &cmd, at);
                    self.record = Some(record);
                    save(self.recorded());
                }
            }
            Err(e) => {
                self.child = None;
                push_tail(
                    &mut self.spawn_error_tail,
                    &format!("[engine] dev-server spawn failed: {e}\n"),
                );
                self.exited = Some(EngineExit { code: None });
                save(self.recorded());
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
    /// engine exits, the run ends, or `timeout` (default 30s) passes.
    pub fn wait_for_server(&mut self, timeout: Option<Duration>) -> ServerWait {
        let deadline = self.procs.now() + timeout.unwrap_or(SERVER_WAIT);
        while self.procs.now() < deadline && !self.is_ending() {
            // ponytail: each GET is bounded by 3s, so that the wait keeps its deadline.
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

    /// `waitPortFree` (`desktop/main.ts:283`): poll every 200ms up to `limit` or the end of the run; true
    /// when free.
    pub fn wait_port_free(&mut self, limit: Duration) -> bool {
        let deadline = self.procs.now() + limit;
        while self.procs.now() < deadline && !self.is_ending() && self.net.accepting(self.port) {
            self.procs.pause(Duration::from_millis(200));
        }
        !self.net.accepting(self.port)
    }

    /// One listing of the whole table, without our engine once that has exited.
    fn table(&mut self, end: Duration) -> io::Result<Vec<ProcRow>> {
        let mut ops = Engineless {
            procs: &mut self.procs,
            child: self.child.as_mut(),
        };
        list_until(&mut ops, None, end)
    }

    fn members(&self, rows: &[ProcRow]) -> Option<HashSet<u32>> {
        self.child.as_ref()?.members(rows)
    }

    /// Brings the lists of helpers and earlier engines up to date with `rows`, a listing just taken, and
    /// returns what it shows of the current engine ([`current_engine_targets`]).
    fn note(&mut self, rows: &[ProcRow]) -> (LeftoverPlan, bool) {
        let at = epoch_ms();
        let running = self.pid().filter(|_| self.exit().is_none());
        let (self_pid, platform) = (self.self_pid, self.platform.as_str());
        let record = self.record.as_ref();
        let now = current_engine_targets(rows, running, record, self_pid, platform, at);
        self.known.retain_mut(|k| {
            let row = rows.iter().find(|r| r.pid == k.pid);
            let alive = row.filter(|r| may_be_same(k, r));
            if let Some(r) = alive {
                k.clone_from(r);
            }
            alive.is_some()
        });
        self.earlier.retain(|e| {
            let plan = plan_leftovers(rows, Some(e), self_pid, platform, None, at);
            plan.engine_verdict == EngineVerdict::AliveOurs
        });
        let carried = recorded_alive(rows, &std::mem::take(&mut self.carried), self_pid);
        let plan = now.0.targets.iter().chain(&now.0.unproven);
        let mut found: Vec<&ProcRow> = plan.chain(&carried).map(|t| &t.row).collect();
        let members = self.members(rows).unwrap_or_default();
        let held = held_lanes(rows);
        let member = |r: &&ProcRow| members.contains(&r.pid) && !held.contains(&r.pid);
        found.extend(rows.iter().filter(member));
        for r in found {
            let own = r.pid == self_pid || Some(r.pid) == self.pid();
            if !own && !self.known.iter().any(|k| k.pid == r.pid) {
                self.known.push(r.clone());
            }
        }
        now
    }

    /// Looks once at what the engine has started and remembers it. Returns the listing, or `None` when
    /// it could not be read.
    pub fn observe(&mut self) -> Option<Vec<ProcRow>> {
        let end = self.procs.now() + QUERY_LIMIT;
        let rows = self.table(end).ok()?;
        self.note(&rows);
        Some(rows)
    }

    /// Ends `targets` and tells their fates.
    fn end_all(&mut self, targets: Vec<LeftoverTarget>, end: Duration) -> Vec<StoppedProcess> {
        let mut ops = Engineless {
            procs: &mut self.procs,
            child: self.child.as_mut(),
        };
        let rows: Vec<ProcRow> = targets.iter().map(|t| t.row.clone()).collect();
        let fates = stop_processes(&mut ops, &rows, &self.platform, None, end);
        let pairs = targets.into_iter().zip(fates);
        pairs
            .map(|(target, (_, fate))| StoppedProcess { target, fate })
            .collect()
    }

    /// `stopCurrentEngine` (`desktop/main.ts:373`): stop the current engine and what is proven to be its
    /// own, and report what else may be, in at most `budget`. The rules are
    /// `lucid_base::leftover_reaper`'s.
    pub fn stop(&mut self, budget: Duration) -> StopReport {
        if self.child.is_none() && !self.blind && self.recorded() == Recorded::default() {
            return StopReport {
                processes: Vec::new(),
                unproven: Vec::new(),
                verified: true,
                unchecked: false,
                event: String::new(),
                log: String::new(),
            };
        }
        let last = self.procs.now() + budget;
        let end = last.saturating_sub(LAST_RESORT);
        let mut processes = Vec::new();
        let mut unseen = None;
        let before = self.table(end);
        // Asked after the listing, so that an engine that is not in it counts as exited.
        let was_running = self.child.is_some() && self.exit().is_none();
        match before {
            Err(e) => unseen = Some(e.to_string()),
            Ok(rows) => {
                let (mut plan, walked) = self.note(&rows);
                if was_running && !walked {
                    unseen = Some("the process list does not show the engine's start".to_owned());
                }
                // Stricter than the original: on Windows the engine's job has a veto. What it does
                // not hold is on the list of helpers by now, so it is reported and left running.
                if self.platform == "win32"
                    && let Some(members) = self.members(&rows)
                {
                    plan.targets.retain(|t| members.contains(&t.row.pid));
                }
                processes = self.end_all(plan.targets, end);
            }
        }
        if self.child.is_some() && self.exit().is_none() {
            if let Some(c) = self.child.as_mut() {
                // A refusal shows below: it is still running.
                let _ = c.kill();
            }
            while self.exit().is_none() && self.procs.now() < last {
                self.procs.pause(Duration::from_millis(50));
            }
        }
        // What is left now: the lists as the last complete listing leaves them. After a failure asking
        // again would only spend the time that is left. A second look, because a short-lived helper ends
        // by itself.
        for wait in [Duration::ZERO, Duration::from_millis(500)] {
            if unseen.is_some() || (!wait.is_zero() && self.known.is_empty()) {
                break;
            }
            self.procs.pause(wait);
            match self.table(end) {
                Ok(rows) => {
                    self.note(&rows);
                    if self.child.is_some() && self.members(&rows).is_none() {
                        let why = "the system does not say which processes are its own";
                        unseen = Some(why.to_owned());
                    }
                }
                Err(e) => unseen = Some(e.to_string()),
            }
        }
        self.blind |= unseen.is_some();
        let was = if was_running {
            EngineEnd::Stopped
        } else {
            EngineEnd::AlreadyExited
        };
        self.report(was, processes, unseen.as_deref())
    }

    /// The report of a stop, from the lists as they are now. `was` is how the engine ends if it is not
    /// running any more.
    fn report(
        &mut self,
        was: EngineEnd,
        mut processes: Vec<StoppedProcess>,
        unseen: Option<&str>,
    ) -> StopReport {
        let running = self.child.is_some() && self.exit().is_none();
        if !running {
            // Its handle knows better than a listing, and it may have taken the last resort.
            let engine = self.pid();
            let own = processes
                .iter_mut()
                .filter(|p| Some(p.target.row.pid) == engine);
            own.for_each(|p| p.fate = StopFate::Stopped);
        }
        let listed = |pid: u32| processes.iter().any(|p| p.target.row.pid == pid);
        let known = self.known.iter().filter(|r| !listed(r.pid));
        let mut unproven: Vec<LeftoverTarget> = known
            .map(|r| LeftoverTarget {
                row: r.clone(),
                role: role_of(&r.name),
                why: "was seen as a helper of the engine".to_owned(),
            })
            .collect();
        for e in &self.earlier {
            let pid = u32::try_from(e.pid).unwrap_or(0);
            if !unproven.iter().any(|t| t.row.pid == pid) {
                let name = e.exe.rsplit(['\\', '/']).next().unwrap_or(&e.exe);
                unproven.push(LeftoverTarget {
                    row: ProcRow {
                        pid,
                        ppid: 0,
                        name: name.to_owned(),
                        exe: None,
                        command: None,
                        argv0: None,
                        started_at: Some(e.started_at),
                        start_ticks: None,
                        holder: false,
                        cpu_ms: None,
                        io_bytes: None,
                    },
                    role: "engine",
                    why: "an earlier engine that could not be stopped".to_owned(),
                });
            }
        }
        let end = if running {
            EngineEnd::StillRunning
        } else {
            was
        };
        let (event, log) = stop_texts(self.pid(), end, &processes, &unproven, unseen);
        let verified = !self.blind
            && !running
            && unproven.is_empty()
            && processes.iter().all(|p| p.fate == StopFate::Stopped);
        StopReport {
            processes,
            unproven,
            verified,
            unchecked: unseen.is_some(),
            event,
            log,
        }
    }

    /// `restartEngineNow` (`desktop/main.ts:415`): refused while ending, while our engine answers, or
    /// within a minute of the last restart; else stop, wait up to 6s for the port, start, wait. Gives up
    /// between two steps once the run is ending. `save` is [`Self::start`]'s.
    /// (`main.ts` shares one in-flight restart between concurrent callers; `&mut self` serializes here.)
    pub fn restart(&mut self, trigger: &str, save: &mut dyn FnMut(Recorded)) -> RestartOutcome {
        let refused = |reason| RestartOutcome {
            ok: false,
            reason,
            events: Vec::new(),
            stop: None,
        };
        if self.is_ending() {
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
        let stop = self.stop(RESTART_STOP_BUDGET);
        events.push(stop.event.clone());
        if !self.wait_port_free(Duration::from_secs(6)) {
            events.push(format!(
                "Port {} was still in use after the engine stopped.",
                self.port
            ));
        }
        let mut up = ServerWait::Down;
        if !self.is_ending() {
            self.start(QUERY_LIMIT, save);
            up = self.wait_for_server(None);
        }
        let (ok, reason) = match up {
            ServerWait::Ready => (true, RestartReason::Restarted),
            ServerWait::Foreign(_) => (false, RestartReason::PortForeign),
            ServerWait::Down if self.is_ending() => (false, RestartReason::Exiting),
            ServerWait::Down => (false, RestartReason::EngineDown),
        };
        events.push(match up {
            ServerWait::Ready => "The new engine answered its health check.".to_owned(),
            ServerWait::Foreign(_) => format!("Another program answered on port {}; it is not the product's engine and was not shown.", self.port),
            ServerWait::Down if self.is_ending() => "The app closed before the restart was done.".to_owned(),
            ServerWait::Down => "The new engine did not answer its health check in time.".to_owned(),
        });
        RestartOutcome {
            ok,
            reason,
            events,
            stop: Some(stop),
        }
    }

    /// The engine part of `endRun` (`desktop/main.ts:241`): mark the run ending (restarts refuse from
    /// now on) and stop the engine in at most `budget`. The run may be marked clean only when the report
    /// is `verified`.
    pub fn end_run(&mut self, budget: Duration) -> StopReport {
        self.ending.store(true, Ordering::SeqCst);
        self.stop(budget)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::engine::launch::EnvPlan;

    /// A fake machine. What `spawn` starts: an engine, and an agent under it 400 pids up.
    #[derive(Debug, Default)]
    struct World {
        clock: Duration,
        rows: Vec<ProcRow>,
        alive: bool,
        killed: u32,
        /// The engine's group or job; `None` when the system cannot tell.
        group: Option<HashSet<u32>>,
        /// How many more listings are answered before they hang for all the time they are given.
        answers: Option<u32>,
        /// Starts in the engine's group when the engine is asked to end.
        on_term: Option<ProcRow>,
        /// Set when the engine is asked to end: the window closes at that moment.
        closes: Option<Arc<AtomicBool>>,
        /// A helper that ignores every signal.
        stubborn: Option<u32>,
        /// The engine ignores signals and kills.
        immortal: bool,
        /// A helper that ends by itself within half a second.
        short_lived: Option<u32>,
    }

    fn row(pid: u32, parent: u32, name: &str, started_at: f64) -> ProcRow {
        ProcRow {
            pid,
            ppid: parent,
            name: name.into(),
            exe: None,
            command: None,
            argv0: None,
            started_at: Some(started_at),
            start_ticks: None,
            holder: false,
            cpu_ms: None,
            io_bytes: None,
        }
    }

    impl World {
        /// The engine ends by itself; as on a real system its children get another parent.
        fn crash(&mut self) {
            self.alive = false;
            self.rows.retain(|r| r.pid >= 500);
            for r in self.rows.iter_mut().filter(|r| r.ppid < 500) {
                r.ppid = 9999;
            }
        }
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
            if !g.immortal {
                g.crash();
            }
            Ok(())
        }
        fn members(&self, _rows: &[ProcRow]) -> Option<HashSet<u32>> {
            w(&self.0).group.clone()
        }
        fn tail(&self) -> String {
            "engine output".into()
        }
        fn stderr_lines(&self) -> String {
            "[front-door] the TypeScript engine is down: said by the door\n".into()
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
            let at = 1_000_000.0 + f64::from(self.1 - 100) * 10_000.0;
            let engine = ProcRow {
                command: Some("/b/bun run desktop/dev.ts".into()),
                ..row(self.1, 1, "bun", at)
            };
            g.rows.push(engine);
            g.rows.push(row(self.1 + 400, self.1, "omp", at + 1000.0));
            g.group = Some([self.1, self.1 + 400].into());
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
        fn list(&mut self, _pid: Option<NonZeroU32>, limit: Duration) -> io::Result<Vec<ProcRow>> {
            let mut g = w(&self.0);
            match &mut g.answers {
                Some(0) => {
                    g.clock += limit;
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Some(n) => *n -= 1,
                None => {}
            }
            Ok(g.rows.clone())
        }
        fn signal(&mut self, row: &ProcRow, _sig: Signal) {
            let mut g = w(&self.0);
            if g.stubborn == Some(row.pid) {
            } else if row.pid >= 500 {
                g.rows.retain(|r| r.pid != row.pid);
            } else if !g.immortal {
                g.crash();
                if let Some(ending) = &g.closes {
                    ending.store(true, Ordering::SeqCst);
                }
                if let Some(late) = g.on_term.take() {
                    g.group.get_or_insert_default().insert(late.pid);
                    g.rows.push(late);
                }
            }
        }
        fn pause(&mut self, d: Duration) {
            let mut g = w(&self.0);
            g.clock += d;
            if d >= Duration::from_millis(500)
                && let Some(pid) = g.short_lived.take()
            {
                g.rows.retain(|r| r.pid != pid);
            }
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
            line: None,
        };
        Supervisor::new(
            FakeSpawner(Arc::clone(world), 100, spawn_fails),
            FakeNet(health.into()),
            FakeProcs(Arc::clone(world)),
            EngineTarget {
                plan,
                port: 5319,
                nonce: Nonce::new("n0nce".into()),
                platform: "linux".into(),
                self_pid: 4242,
                ending: Arc::default(),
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
        let mut saved = Vec::new();
        s.start(QUERY_LIMIT, &mut |r| saved.push(r.engine.expect("engine")));
        assert_eq!(s.pid(), Some(101));
        let saved: Vec<_> = saved.iter().map(|r| (r.pid, r.exe.as_str())).collect();
        assert_eq!(
            saved,
            [(101, "/b/bun"), (101, "/b/bun")],
            "at once, then exact"
        );
        let record = s.recorded().engine.expect("engine");
        #[expect(clippy::float_cmp, reason = "copied, not computed")]
        let exact = record.started_at == 1_010_000.0;
        assert!(exact, "{record:?}");
        assert_eq!(s.wait_for_server(None), ServerWait::Ready);
        assert_eq!(w(&world).clock, Duration::from_millis(180));
    }

    #[test]
    fn foreign_answer_returns_at_once_and_down_on_exit_or_timeout() {
        let world = Shared::default();
        let mut s = sup(&world, vec![(true, r#"{"ok":true,"nonce":"evil"}"#)], None);
        s.start(QUERY_LIMIT, &mut |_| {});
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
        s.start(QUERY_LIMIT, &mut |_| {});
        assert_eq!(s.wait_for_server(None), ServerWait::Down);
        assert_eq!(s.tail(), "[engine] dev-server spawn failed: no bun\n");
        assert!(s.stop(QUIT_BUDGET).verified, "no engine was ever started");
    }

    /// Without a front door that stream is the engine's, and nothing in it counts.
    #[test]
    fn only_a_front_door_has_lines_of_its_own() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        assert_eq!(s.door_lines(), "");
    }

    #[test]
    fn stop_walks_the_tree_and_verifies() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        let r = s.stop(QUIT_BUDGET);
        assert!(r.verified, "{r:?}");
        assert_eq!(
            r.processes
                .iter()
                .map(|p| (p.target.row.pid, p.target.role, p.fate))
                .collect::<Vec<_>>(),
            [
                (101, "engine", StopFate::Stopped),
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
        s.start(QUERY_LIMIT, &mut |_| {});
        w(&world).crash();
        let r = s.stop(QUIT_BUDGET);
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
            "- Engine pid 101 had already exited.\n- left running, not proven ours: pid 501 omp (agent (omp))\n"
        );
        assert_eq!(w(&world).rows.len(), 1);
        assert_eq!(w(&world).killed, 0);
    }

    #[test]
    fn stop_of_an_exited_engine_that_left_nothing_is_verified() {
        let world = Shared::default();
        let mut s = sup(&world, vec![], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        {
            let mut g = w(&world);
            g.alive = false;
            g.rows.clear();
        }
        let r = s.stop(QUIT_BUDGET);
        assert!(r.verified, "{r:?}");
        assert_eq!(r.event, "The engine process had already exited.");
        assert_eq!(
            r.log,
            "- Engine pid 101 had already exited.\n- No other process known to be the engine's is running.\n"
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
        s.start(QUERY_LIMIT, &mut |_| {});
        assert_eq!(
            s.restart("requested by the window", &mut |_| {}).reason,
            RestartReason::EngineHealthy
        );
        let r = s.restart("requested by the window", &mut |_| {});
        assert!(r.ok && r.reason == RestartReason::Restarted, "{r:?}");
        assert_eq!(s.pid(), Some(102));
        assert_eq!(
            r.events.first().map(String::as_str),
            Some(
                "The engine stopped answering status checks and a restart was requested by the window."
            )
        );
        assert_eq!(
            s.restart("x", &mut |_| {}).reason,
            RestartReason::RateLimited
        );
        w(&world).clock += RESTART_MIN_INTERVAL;
        s.end_run(QUIT_BUDGET);
        assert_eq!(s.restart("x", &mut |_| {}).reason, RestartReason::Exiting);
    }

    fn left(r: &StopReport) -> Vec<u32> {
        r.unproven.iter().map(|t| t.row.pid).collect()
    }

    fn started(world: &Shared) -> Supervisor<FakeSpawner, FakeNet, FakeProcs> {
        let mut s = sup(world, vec![], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        s
    }

    /// What the engine started on its way out is reported by the group alone, so a stop without one is
    /// never verified.
    #[test]
    fn without_a_group_or_job_a_stop_is_not_verified() {
        for platform in ["win32", "linux"] {
            let world = Shared::default();
            let mut s = started(&world);
            s.platform = platform.into();
            w(&world).group = None;
            let r = s.stop(QUIT_BUDGET);
            assert_eq!((r.processes.len(), left(&r)), (2, vec![]), "{platform}");
            assert_eq!((r.verified, r.unchecked), (false, true), "{platform}");
            assert!(r.log.contains("does not say"), "{platform}: {}", r.log);
        }
    }

    #[test]
    fn this_process_and_what_it_started_are_never_ended() {
        let world = Shared::default();
        let mut s = started(&world);
        w(&world).rows.extend([
            row(4242, 1, "lucid-app", 2_000_000.0),
            row(4243, 4242, "helper", 2_000_001.0),
        ]);
        let r = s.stop(QUIT_BUDGET);
        let rows: Vec<u32> = w(&world).rows.iter().map(|r| r.pid).collect();
        assert_eq!(rows, [4242, 4243], "{r:?}");
    }

    #[test]
    fn a_held_lane_is_neither_ended_nor_reported() {
        let world = Shared::default();
        let mut s = started(&world);
        {
            let mut g = w(&world);
            let holder = ProcRow {
                holder: true,
                ..row(700, 1, "lucid-holder", 2_000_000.0)
            };
            g.rows.extend([holder, row(701, 700, "omp", 2_000_001.0)]);
            g.group.get_or_insert_default().extend([700, 701]);
        }
        let r = s.stop(QUIT_BUDGET);
        assert!(r.verified && r.unproven.is_empty(), "{r:?}");
        assert_eq!(w(&world).rows.len(), 2);
    }

    #[test]
    fn members_of_the_group_without_a_link_to_the_engine_are_only_reported() {
        let world = Shared::default();
        let mut s = started(&world);
        {
            let mut g = w(&world);
            g.rows.push(row(800, 9999, "browser", 1_500_000.0));
            g.group.get_or_insert_default().insert(800);
            // Joins while the engine is on its way out.
            g.on_term = Some(row(900, 800, "late", 3_000_000.0));
        }
        let r = s.stop(QUIT_BUDGET);
        let ended: Vec<u32> = r.processes.iter().map(|p| p.target.row.pid).collect();
        assert_eq!(ended, [101, 501]);
        assert_eq!((left(&r), r.verified), (vec![800, 900], false));
        assert_eq!(w(&world).rows.len(), 2);
        assert!(
            r.event
                .ends_with("Left 2 process(es) running that it may have started.")
        );
    }

    #[test]
    fn a_helper_whose_pid_has_a_new_owner_is_off_the_list() {
        let world = Shared::default();
        let mut s = started(&world);
        assert!(s.observe().is_some());
        assert_eq!(s.recorded().children.len(), 1);
        w(&world).crash();
        w(&world).group = Some(HashSet::new());
        w(&world).rows = vec![row(501, 1, "vim", 3_000_000.0)];
        let r = s.stop(QUIT_BUDGET);
        assert!(r.verified && r.unproven.is_empty(), "{r:?}");
    }

    /// The helper left the group and lost its parent, but was seen before that.
    #[test]
    fn a_recorded_helper_is_reported_after_it_left_the_engine() {
        let world = Shared::default();
        let mut s = started(&world);
        assert!(s.observe().is_some());
        w(&world).crash();
        w(&world).group = Some(HashSet::new());
        let r = s.stop(QUIT_BUDGET);
        assert_eq!((left(&r), r.verified), (vec![501], false));
        assert_eq!(s.recorded().children.len(), 1);
        w(&world).rows.clear();
        assert!(s.stop(QUIT_BUDGET).verified, "it has gone since");
    }

    #[test]
    fn a_helper_that_does_not_go_is_named_and_not_verified() {
        let world = Shared::default();
        let mut s = started(&world);
        w(&world).stubborn = Some(501);
        let r = s.stop(QUIT_BUDGET);
        assert!(!r.verified && r.unproven.is_empty(), "{r:?}");
        assert_eq!(r.left().map(|t| t.row.pid).collect::<Vec<_>>(), [501]);
        assert!(r.log.contains("stop-failed: pid 501 omp"), "{}", r.log);
    }

    #[test]
    fn a_process_without_a_start_time_is_reported_and_never_signalled() {
        for unknown in [101, 501] {
            let world = Shared::default();
            let mut s = started(&world);
            for r in w(&world).rows.iter_mut().filter(|r| r.pid == unknown) {
                r.started_at = None;
            }
            let r = s.stop(QUIT_BUDGET);
            assert_eq!((left(&r), r.verified), (vec![501], false), "{unknown}");
            assert_eq!(w(&world).rows.len(), 1, "{unknown}");
            // Without its start time even the engine is ended by its handle only.
            let engine_by_signal = r.processes.iter().any(|p| p.target.row.pid == 101);
            assert_eq!(engine_by_signal, unknown == 501);
            assert_eq!(w(&world).killed, u32::from(unknown == 101));
            assert_eq!(r.unchecked, unknown == 101);
        }
    }

    #[test]
    fn a_restart_does_not_forget_what_the_stop_before_it_left() {
        let world = Shared::default();
        let mut s = sup(&world, vec![(false, ""), OURS], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        w(&world).crash();
        let mut saved = Vec::new();
        let r = s.restart("asked for", &mut |r| saved.push(r));
        assert!(r.ok, "{r:?}");
        assert_eq!(left(&r.stop.expect("stop")), [501]);
        let first = saved.first().expect("saved at the spawn");
        assert_eq!(first.engine.as_ref().map(|e| e.pid), Some(102));
        assert_eq!(first.children.first().map(|c| c.pid), Some(501));
        let r = s.end_run(QUIT_BUDGET);
        assert_eq!((left(&r), r.verified), (vec![501], false));
    }

    #[test]
    fn an_engine_that_does_not_go_stays_on_record() {
        let world = Shared::default();
        let mut s = started(&world);
        w(&world).immortal = true;
        let r = s.stop(QUIT_BUDGET);
        assert!(!r.verified && r.event.contains("did not exit"), "{r:?}");
        assert!(w(&world).clock <= QUIT_BUDGET, "{:?}", w(&world).clock);
        s.start(QUERY_LIMIT, &mut |_| {});
        let r = s.recorded();
        assert_eq!(r.earlier.iter().map(|e| e.pid).collect::<Vec<_>>(), [101]);
        w(&world).immortal = false;
        w(&world).group = Some(HashSet::new());
        let r = s.stop(QUIT_BUDGET);
        assert!(!r.verified, "{r:?}");
    }

    /// Whatever the process list does, a job is over within its budget and never `verified`.
    #[test]
    fn a_process_list_that_never_answers_holds_nothing_up() {
        for answers in [0, 1, 2, 3] {
            let world = Shared::default();
            let mut s = started(&world);
            w(&world).answers = Some(answers);
            let before = w(&world).clock;
            let r = s.end_run(QUIT_BUDGET);
            let took = w(&world).clock.saturating_sub(before);
            assert!(took <= QUIT_BUDGET, "{answers}: {took:?}");
            assert!(!r.verified, "{answers}: {r:?}");
            assert!(!w(&world).alive, "{answers}: the engine still runs");
            assert!(r.log.contains("Could not check"), "{answers}: {}", r.log);
            // Not known then, not known later.
            w(&world).answers = None;
            assert!(!s.stop(QUIT_BUDGET).verified, "{answers}");
        }
        let world = Shared::default();
        w(&world).answers = Some(0);
        let mut s = sup(&world, vec![], None);
        let mut saved = 0;
        s.start(Duration::from_secs(2), &mut |_| saved += 1);
        assert_eq!((saved, w(&world).clock), (1, Duration::from_secs(2)));
    }

    #[test]
    fn a_restart_gives_up_when_the_app_closes() {
        let world = Shared::default();
        let mut s = sup(&world, vec![(false, "")], None);
        s.start(QUERY_LIMIT, &mut |_| {});
        w(&world).closes = Some(Arc::clone(&s.ending));
        let r = s.restart("asked for", &mut |_| panic!("started an engine"));
        assert_eq!(r.reason, RestartReason::Exiting);
        assert!(r.stop.is_some_and(|r| r.verified));
        assert!(!w(&world).alive);
    }

    /// Stricter than the original: on Windows a process the engine's job does not hold is not ended,
    /// whatever its parent pid says. Without a job, and elsewhere, the parent pids decide.
    #[test]
    fn on_windows_only_what_the_job_holds_is_ended() {
        for (platform, job, ended, spared) in [
            ("win32", true, vec![101, 501], vec![600, 601]),
            ("win32", false, vec![101, 501, 600, 601], vec![]),
            ("linux", true, vec![101, 501, 600, 601], vec![]),
        ] {
            let world = Shared::default();
            let mut s = started(&world);
            s.platform = platform.into();
            {
                let mut g = w(&world);
                g.rows.extend([
                    row(600, 101, "explorer.exe", 1_010_500.0),
                    row(601, 600, "WINWORD.EXE", 1_010_600.0),
                ]);
                if !job {
                    g.group = None;
                }
            }
            let r = s.stop(QUIT_BUDGET);
            let got: Vec<u32> = r.processes.iter().map(|p| p.target.row.pid).collect();
            assert_eq!(got, ended, "{platform} {job}");
            assert_eq!(left(&r), spared, "{platform} {job}");
            assert_eq!(r.verified, job && spared.is_empty(), "{platform} {job}");
            let alive: Vec<u32> = w(&world).rows.iter().map(|r| r.pid).collect();
            assert_eq!(alive, spared, "{platform} {job}");
        }
    }

    /// No group and no earlier look name the orphan: the handle says the engine has exited, so it is
    /// looked for as the ledger describes it.
    #[test]
    fn the_orphan_of_an_exited_engine_is_found_by_its_record() {
        let world = Shared::default();
        let mut s = started(&world);
        {
            let mut g = w(&world);
            g.alive = false;
            g.rows.retain(|r| r.pid != 101);
            g.group = Some(HashSet::new());
        }
        let r = s.stop(QUIT_BUDGET);
        assert_eq!((left(&r), r.verified), (vec![501], false), "{r:?}");
    }

    /// An exited engine that is not reaped is still in the table. It is no process to stop.
    #[test]
    fn an_exited_engine_still_in_the_table_is_no_target() {
        let world = Shared::default();
        let mut s = started(&world);
        {
            let mut g = w(&world);
            g.alive = false;
            g.rows.retain(|r| r.pid == 101);
        }
        let r = s.stop(QUIT_BUDGET);
        assert_eq!((r.processes.len(), r.verified), (0, true), "{r:?}");
    }

    #[test]
    fn a_helper_that_ends_between_the_two_looks_is_not_named() {
        let world = Shared::default();
        let mut s = started(&world);
        {
            let mut g = w(&world);
            g.on_term = Some(row(900, 800, "short", 3_000_000.0));
            g.short_lived = Some(900);
        }
        let r = s.stop(QUIT_BUDGET);
        assert!(r.verified && r.unproven.is_empty(), "{r:?}");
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
        let mut lines = format!("cut\n{}\n", "a".repeat(3990));
        push_lines(&mut lines, "whole\n");
        assert_eq!(lines, format!("{}\nwhole\n", "a".repeat(3990)));
        push_lines(&mut lines, &"b".repeat(5000));
        assert_eq!(lines, "", "a line without its beginning is not kept");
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
            // 30 s of trickle, far past the limit below; the loop ends when the check hangs up.
            for _ in 0..200 {
                if c.write_all(b"H").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        let t = Instant::now();
        assert!(http_health(port, Duration::from_millis(500)).is_err());
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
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
            line: None,
        };
        let mut s = Supervisor::new(
            StdSpawner::default(),
            LoopbackNet,
            SystemProcesses::new(),
            EngineTarget {
                plan,
                port,
                nonce,
                platform: "linux".into(),
                self_pid: std::process::id(),
                ending: Arc::default(),
            },
        );
        s.start(QUERY_LIMIT, &mut |_| {});
        let up = s.wait_for_server(Some(Duration::from_secs(60)));
        let report = s.end_run(QUIT_BUDGET);
        let _ = std::fs::remove_dir_all(&data);
        assert_eq!(up, ServerWait::Ready, "tail: {}", s.tail());
        assert!(report.verified, "{report:?}");
    }

    /// Real processes, all of them started by these tests; a helper that a stop leaves running is
    /// ended by the test.
    #[cfg(unix)]
    mod real {
        use lucid_base::leftover_reaper::SystemProcesses;
        use lucid_base::processes::has_ended;

        use super::*;

        type Real = Supervisor<StdSpawner, LoopbackNet, SystemProcesses>;

        /// A supervisor that runs `script` with sh as the engine, not started yet.
        fn over(procs: SystemProcesses, script: &str) -> Real {
            let platform = if cfg!(target_os = "macos") {
                "darwin"
            } else {
                "linux"
            };
            let mut env = EnvPlan::default();
            env.set("PATH", std::env::var("PATH").expect("PATH"));
            let plan = SpawnPlan {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                cwd: std::env::temp_dir(),
                env,
                compiled: false,
                line: None,
            };
            Supervisor::new(
                StdSpawner::default(),
                LoopbackNet,
                procs,
                EngineTarget {
                    plan,
                    port: 1,
                    nonce: Nonce::new("n0nce".into()),
                    platform: platform.into(),
                    self_pid: std::process::id(),
                    ending: Arc::default(),
                },
            )
        }

        /// Runs `script` with sh as the engine, until `ready` helpers called sleep are there.
        fn engine(script: &str, ready: usize) -> Real {
            let mut s = over(SystemProcesses::new(), script);
            s.start(QUERY_LIMIT, &mut |_| {});
            let started = Instant::now();
            loop {
                assert!(s.observe().is_some(), "listed");
                let helpers = s.known.iter().filter(|r| r.name == "sleep");
                if helpers.count() >= ready {
                    return s;
                }
                assert!(started.elapsed() < Duration::from_secs(20), "no helper");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// Ends a helper that a stop left running.
        fn end_helper(s: &mut Real, helper: &ProcRow) {
            let end = s.procs.now() + QUERY_LIMIT;
            let helper = std::slice::from_ref(helper);
            let gone = stop_processes(&mut s.procs, helper, "linux", None, end);
            assert!(
                matches!(gone.as_slice(), [(_, StopFate::Stopped)]),
                "it ran on"
            );
        }

        fn wait_exit(s: &mut Real) {
            let started = Instant::now();
            while s.exit().is_none() {
                assert!(started.elapsed() < Duration::from_secs(20), "never ended");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// Ends the one helper that `r` names, which must still run, then sees a verified stop.
        fn settle(mut s: Real, r: &StopReport) {
            assert!(!r.verified, "{r:?}");
            let [helper] = r.unproven.as_slice() else {
                panic!("one helper is left: {r:?}")
            };
            assert_eq!(helper.row.name, "sleep");
            assert!(r.log.contains(&format!("pid {}", helper.row.pid)));
            end_helper(&mut s, &helper.row);
            assert!(s.stop(QUIT_BUDGET).verified);
        }

        #[test]
        fn a_crashed_engine_leaves_a_helper_that_is_reported() {
            let mut s = engine("sleep 60 >/dev/null 2>&1 & sleep 0.5; exit 1", 1);
            wait_exit(&mut s);
            let r = s.stop(QUIT_BUDGET);
            assert_eq!(r.processes, []);
            settle(s, &r);
        }

        #[test]
        fn a_helper_started_while_the_engine_stops_is_reported() {
            // Longer than one look at a full process table takes, which leaves out what ends meanwhile.
            let script = "trap 'sleep 61 >/dev/null 2>&1 & exit 0' TERM; i=0; while [ $((i+=1)) -le 90 ]; do sleep 1; done";
            let mut s = engine(script, 1);
            let r = s.stop(QUIT_BUDGET);
            settle(s, &r);
        }

        #[test]
        fn a_helper_whose_parent_had_exited_is_reported() {
            // Busy without a child, which would be a second helper. It ends by itself if nobody stops it.
            let script =
                "sh -c 'sleep 62 >/dev/null 2>&1 &'; exec bash -c 'read -t 90 x < /dev/zero'";
            let mut s = engine(script, 1);
            let r = s.stop(QUIT_BUDGET);
            settle(s, &r);
        }

        /// Job control gives the helper a process group of its own, as `detached` does.
        #[test]
        fn a_helper_that_left_the_group_is_reported_once_it_was_seen() {
            let script = "sh -c 'set -m; sleep 63 >/dev/null 2>&1 & sleep 1'; exit 1";
            let mut s = engine(script, 1);
            assert!(s.observe().is_some());
            wait_exit(&mut s);
            let r = s.stop(QUIT_BUDGET);
            settle(s, &r);
        }

        /// The system does not answer who runs.
        fn hangs(_: Option<NonZeroU32>) -> io::Result<Vec<ProcRow>> {
            loop {
                std::thread::park();
            }
        }

        #[test]
        fn a_quit_ends_the_engine_in_time_when_the_process_list_does_not_answer() {
            let mut s = over(SystemProcesses::reading(hangs), "exec sleep 65");
            s.start(Duration::ZERO, &mut |_| {});
            let pid = s.pid().expect("an engine");
            let from = Instant::now();
            let r = s.end_run(QUIT_BUDGET);
            assert!(from.elapsed() < QUIT_BUDGET, "{:?}", from.elapsed());
            assert!(s.exit().is_some() && has_ended(pid.into()), "it runs on");
            assert!(r.unchecked && !r.verified, "{r:?}");
        }

        #[test]
        fn a_restart_does_not_wait_for_a_process_list_that_does_not_answer() {
            let dir = crate::engine::discovery::temp_dir("restart").expect("tmp");
            let first = dir.join("first");
            // The second engine ends at once, so that nobody waits for its answer.
            let script = format!(
                "[ -e {0} ] && exit 3; : > {0}; exec sleep 66",
                first.display()
            );
            let mut s = over(SystemProcesses::reading(hangs), &script);
            // From here on a list waits.
            s.start(Duration::from_millis(100), &mut |_| {});
            let old = s.pid().expect("an engine");
            let from = Instant::now();
            while !first.exists() {
                assert!(from.elapsed() < Duration::from_secs(20), "never ran");
                std::thread::sleep(Duration::from_millis(10));
            }
            let from = Instant::now();
            assert!(s.observe().is_none());
            let r = s.restart("requested", &mut |_| {});
            assert!(from.elapsed() < QUERY_LIMIT, "{:?}", from.elapsed());
            assert_eq!(r.reason, RestartReason::EngineDown);
            assert!(has_ended(old.into()), "the first engine runs on");
            assert_ne!(s.pid(), Some(old));
            assert_eq!(s.exit(), Some(EngineExit { code: Some(3) }));
            std::fs::remove_dir_all(&dir).expect("clean up");
        }
    }
}
