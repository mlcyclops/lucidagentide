// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Minimal Agent Client Protocol client: drives `omp acp` over stdio, newline-delimited JSON-RPC
//! 2.0 (port of `desktop/acp.ts`).
//!
//! The law of this module: a request ALWAYS settles. A dead, mute or unspawnable agent, a canceled
//! caller and a stopped client each end the wait.
//!
//! Handlers run on the thread that reads the agent, in wire order, so they must not wait for a
//! reply from this client. A request from the agent may be answered later through its
//! `Responder`.

mod error;
mod halves;
mod held;
mod log;
mod pipe;
mod process;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use lucid_base::json;
use serde_json::{Map, Value};

use crate::js;

pub use error::{AcpError, RpcError, rpc_error};
pub use halves::{Halves, PieceJoiner};
pub use held::{HeldIo, HeldSink, Trim};
pub use log::acp_log_path;

/// In UTF-16 units: the stderr kept for the exit message.
const STDERR_TAIL: usize = 4096;
/// In UTF-16 units: how much of the last stderr line the exit message quotes.
const STDERR_HINT: usize = 200;
/// How often a wait looks at its abort signal.
const ABORT_POLL: Duration = Duration::from_millis(20);

/// A poisoned lock means a holder of it panicked: there is no state to trust.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("acp lock poisoned")
}

/// What to start. `Debug` prints env var names only: the values can be secrets.
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "callers build it field by field, as the TS constructor arguments"
)]
pub struct AcpSpawn {
    /// The program, by absolute path.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its working folder.
    pub cwd: PathBuf,
    /// Variables for this child only.
    pub env: Vec<(String, String)>,
    /// Whether the child also gets this process's environment, under `env`. False: `env` is all.
    pub inherit_env: bool,
    /// Windows: start the child without a console window.
    pub windows_hide: bool,
}

impl AcpSpawn {
    /// A spawn with this process's environment and no console window.
    pub fn new(cmd: impl Into<String>, args: Vec<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            cmd: cmd.into(),
            args,
            cwd: cwd.into(),
            env: Vec::new(),
            inherit_env: true,
            windows_hide: true,
        }
    }

    /// The child's whole environment.
    fn full_env(&self) -> Vec<(OsString, OsString)> {
        let inherited = self.inherit_env.then(std::env::vars_os);
        let mut env: HashMap<OsString, OsString> = inherited.into_iter().flatten().collect();
        env.extend(
            self.env
                .iter()
                .map(|(k, v)| (OsString::from(k), OsString::from(v))),
        );
        env.into_iter().collect()
    }
}

impl fmt::Debug for AcpSpawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpSpawn")
            .field("cmd", &self.cmd)
            .field("args", &self.args.len())
            .field("cwd", &self.cwd)
            .field("env", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field("inherit_env", &self.inherit_env)
            .field("windows_hide", &self.windows_hide)
            .finish()
    }
}

/// What a sandbox makes of a spawn (`startContained`).
#[expect(clippy::exhaustive_structs, reason = "the sandbox builds it")]
pub struct ContainedSpawn {
    /// The program to run instead.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables added to this process's environment.
    pub env: Vec<(String, String)>,
    /// Run once the agent has started (its first output, or its end).
    pub release: Option<Box<dyn FnOnce() + Send>>,
}

impl fmt::Debug for ContainedSpawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainedSpawn")
            .field("cmd", &self.cmd)
            .finish_non_exhaustive()
    }
}

type NotifyHandler = Box<dyn Fn(&str, &Value) + Send + Sync>;
type RequestHandler = Box<dyn Fn(&str, &Value, Responder) + Send + Sync>;

/// The callbacks of a client.
#[expect(
    clippy::exhaustive_structs,
    reason = "callers set the fields they need over the default"
)]
pub struct Handlers {
    /// A notification from the agent (`session/update`).
    pub on_notify: NotifyHandler,
    /// The notification that follows holds a text that begins or ends in half an emoji, where its
    /// `Value` can only say U+FFFD. For a reader that joins pieces.
    pub on_halves: Box<dyn Fn(Halves) + Send + Sync>,
    /// A request from the agent (`session/request_permission`). The default REFUSES it.
    pub on_request: RequestHandler,
    /// Raw stderr, where the gate's `[BLOCKED ...]` line arrives.
    pub on_stderr: Box<dyn Fn(&str) + Send + Sync>,
    /// The agent is gone; its exit code when it has one. Called once.
    pub on_exit: Box<dyn Fn(Option<i32>) + Send + Sync>,
    /// True for an agent request a previous engine already answered (a replay brings it again).
    pub skip_request: Box<dyn Fn(&Value) -> bool + Send + Sync>,
    /// An agent request was answered.
    pub on_answered: Box<dyn Fn(&Value) + Send + Sync>,
}

impl Default for Handlers {
    fn default() -> Self {
        Self {
            on_notify: Box::new(|_, _| {}),
            on_halves: Box::new(|_| {}),
            on_request: Box::new(|_, _, responder| {
                responder.fail("this client does not handle that request");
            }),
            on_stderr: Box::new(|_| {}),
            on_exit: Box::new(|_| {}),
            skip_request: Box::new(|_| false),
            on_answered: Box::new(|_| {}),
        }
    }
}

impl fmt::Debug for Handlers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handlers").finish_non_exhaustive()
    }
}

/// Aborts the waits it was given to (TS `AbortSignal`).
#[derive(Debug, Clone, Default)]
pub struct AbortSignal(Arc<AtomicBool>);

impl AbortSignal {
    /// A signal that has not fired.
    pub fn new() -> Self {
        Self::default()
    }

    /// Fire it.
    pub fn abort(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether it fired.
    pub fn aborted(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Bounds for one request. Without one a request waits as long as the agent lives.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the two TS options")]
pub struct RequestOpts {
    /// Give up after this long. None, or zero: no bound.
    pub timeout: Option<Duration>,
    /// Give up when this fires.
    pub signal: Option<AbortSignal>,
}

type Reply = Result<Value, AcpError>;

/// A request on its way. [`wait`](Self::wait) for its reply.
#[must_use = "the reply arrives only through wait()"]
pub struct Pending {
    client: Arc<Inner>,
    id: u64,
    method: String,
    deadline: Option<(Instant, Duration)>,
    signal: Option<AbortSignal>,
    reply: Receiver<Reply>,
}

impl fmt::Debug for Pending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pending")
            .field("id", &self.id)
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

impl Pending {
    /// Block until the reply, the timeout, the abort or the end of the connection.
    ///
    /// # Errors
    /// [`AcpError`] for each way of getting no result.
    pub fn wait(self) -> Result<Value, AcpError> {
        self.settle(None)
    }

    /// As [`wait`](Self::wait), and give up as canceled once `go_on` answers false. It is asked
    /// about every 20 ms on this thread.
    ///
    /// # Errors
    /// [`AcpError`] for each way of getting no result.
    pub fn wait_while(self, mut go_on: impl FnMut() -> bool) -> Result<Value, AcpError> {
        self.settle(Some(&mut || go_on().then_some(ABORT_POLL)))
    }

    /// As [`wait`](Self::wait), for a caller with clocks of its own: `look` runs on this thread,
    /// now and again after the time it answers with. A reply, the timeout or the end of the
    /// connection ends the wait at once.
    ///
    /// # Errors
    /// [`AcpError`] for each way of getting no result.
    pub fn wait_looking(self, mut look: impl FnMut() -> Duration) -> Result<Value, AcpError> {
        self.settle(Some(&mut || Some(look())))
    }

    /// `look` says how long to sleep before it is asked again; None gives up.
    fn settle(self, mut look: Option<&mut dyn FnMut() -> Option<Duration>>) -> Reply {
        loop {
            let next = if self.signal.as_ref().is_some_and(AbortSignal::aborted) {
                None
            } else {
                // Without a look the reply or the death of the connection ends the wait.
                look.as_mut()
                    .map_or(Some(Duration::from_secs(3600)), |look| look())
            };
            let Some(mut slice) = next else {
                return self.give_up(AcpError::Canceled {
                    method: self.method.clone(),
                });
            };
            if self.signal.is_some() {
                slice = slice.min(ABORT_POLL);
            }
            if let Some((at, _)) = self.deadline {
                slice = slice.min(at.saturating_duration_since(Instant::now()));
            }
            match self.reply.recv_timeout(slice) {
                Ok(reply) => return reply,
                Err(RecvTimeoutError::Disconnected) => return Err(self.client.gone()),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((at, after)) = self.deadline
                        && Instant::now() >= at
                    {
                        return self.give_up(AcpError::TimedOut {
                            method: self.method.clone(),
                            after,
                        });
                    }
                }
            }
        }
    }

    /// End the wait with `error`, unless the reply came first.
    fn give_up(&self, error: AcpError) -> Reply {
        if self.client.state().pending.remove(&self.id).is_some() {
            return Err(error);
        }
        // Settled already: a reply is in the channel by now, the end of the connection may not be.
        self.reply
            .try_recv()
            .unwrap_or_else(|_| Err(self.client.gone()))
    }
}

/// The answer owed to a request from the agent. Dropping it unanswered sends an error: a question
/// nobody answered is never an approval.
pub struct Responder {
    client: Arc<Inner>,
    id: Value,
    answered: bool,
}

impl fmt::Debug for Responder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Responder")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Responder {
    /// The id omp gave its request, to find it when omp takes it back.
    pub fn id(&self) -> &Value {
        &self.id
    }

    /// Answer with a result. False: the connection is gone and nothing was sent.
    pub fn respond(mut self, result: Value) -> bool {
        self.send("result", result)
    }

    /// Answer with an error.
    pub fn fail(mut self, message: &str) {
        self.send_error(message);
    }

    fn send_error(&mut self, message: &str) {
        let mut error = Map::new();
        error.insert("code".into(), Value::from(-32000));
        error.insert("message".into(), Value::from(message));
        self.send("error", Value::Object(error));
    }

    fn send(&mut self, field: &str, value: Value) -> bool {
        self.answered = true;
        let mut message = Map::new();
        message.insert("jsonrpc".into(), Value::from("2.0"));
        message.insert("id".into(), self.id.clone());
        message.insert(field.into(), value);
        // A client that is gone or detached answers nothing, so the next engine still will.
        let sent = self.client.write(&Value::Object(message));
        if sent {
            (self.client.handlers.on_answered)(&self.id);
        }
        sent
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        if !self.answered {
            self.send_error("the request was not answered");
        }
    }
}

/// What waits in line while the holder connection is made again.
enum Queued {
    Write(String),
    Trim(u64),
    KeepFor(Duration),
}

/// The one agent a client gets, claimed before it is started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Agent {
    #[default]
    None,
    /// [`AcpClient::start_held`] is launching it: it may run, and nobody has a link to it yet.
    Launching,
    Taken,
}

#[derive(Default)]
struct State {
    next_id: u64,
    pending: HashMap<u64, Sender<Reply>>,
    /// Set once the agent is gone; every later request fails with it.
    dead: Option<String>,
    /// Let go of on purpose, so nobody is told the agent ended.
    detached: bool,
    /// [`AcpClient::stop`] was called, so an agent that arrives late is ended too.
    stopped: bool,
    /// The stdin writer's queue.
    writer: Option<Sender<Vec<u8>>>,
    /// Wakes the readers of the child's pipes once it goes.
    alive: Option<pipe::Alive>,
    /// The agent runs under a holder instead of as this process's child.
    held: Option<Arc<dyn HeldIo>>,
    /// `held` closed: it says nothing more, and a reconnect follows.
    link_closed: bool,
    /// Every link this client was handed whose agent may still run.
    unended: Vec<Arc<dyn HeldIo>>,
    agent: Agent,
    /// Offset one past the last held stdout byte received.
    held_end: u64,
    held_lines: pipe::Lines,
    /// Set while a call of [`HeldSink::stdout`] handles lines: the bytes of the one in hand.
    handling: Option<usize>,
    /// Sends waiting for the new holder connection.
    reconnecting: Option<Vec<Queued>>,
    /// The offset the last reconnect replayed from.
    reconnected_from: Option<u64>,
    stderr_tail: String,
    stderr_stream: pipe::Utf8Stream,
    after_start: Option<Box<dyn FnOnce() + Send>>,
}

/// What the thread that ended the connection still owes to those waiting on it.
#[must_use = "the owner and the waiting requests must be told"]
struct Ended {
    reason: String,
    waiting: Vec<Sender<Reply>>,
    detached: bool,
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl State {
    /// Mark the connection ended, for [`Inner::tell`]; None when it already was. Whoever starts,
    /// attaches or sends checks this mark under the same lock, so nothing slips in after it.
    fn end(&mut self, reason: &str) -> Option<Ended> {
        if self.dead.is_some() {
            return None;
        }
        self.dead = Some(reason.to_owned());
        self.writer = None;
        self.alive = None;
        self.reconnecting = None;
        Some(Ended {
            reason: reason.to_owned(),
            waiting: self.pending.drain().map(|(_, tx)| tx).collect(),
            detached: self.detached,
            release: if self.detached {
                None
            } else {
                self.after_start.take()
            },
        })
    }

    fn reserve_ids(&mut self, above: u64) {
        self.next_id = self.next_id.max(above.saturating_add(1));
    }
}

struct Inner {
    handlers: Handlers,
    spawn: Mutex<AcpSpawn>,
    log: Option<PathBuf>,
    state: Mutex<State>,
    /// Keeps holder sends in order. Held only around sends into the holder link; taken before
    /// `state`.
    send_order: Mutex<()>,
    /// Held from a start's check that the client lives until its child is stored, so a stop finds
    /// the child or prevents it. Taken before `state`.
    child: Mutex<Option<Child>>,
    /// What the system holds the child and all it started in.
    #[cfg(windows)]
    job: Mutex<Option<lucid_base::owned_child::Job>>,
    /// The child's tree was signaled and not seen to end.
    #[cfg(windows)]
    tree_left: AtomicBool,
    /// Said by the first stop.
    ended_before: OnceLock<bool>,
    /// Bytes queued for stdin and not yet written.
    queued: AtomicUsize,
    stopping: Mutex<Stop>,
    stop_done: Condvar,
}

#[derive(Debug, Clone, Copy)]
enum Stop {
    Idle,
    Running(ThreadId),
}

/// A connection to one agent. Clones share it. Dropping every clone does not end the agent: call
/// [`stop`](Self::stop).
#[derive(Clone)]
pub struct AcpClient {
    inner: Arc<Inner>,
}

impl fmt::Debug for AcpClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpClient")
            .field("dead", &self.is_dead())
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        locked(&self.state)
    }

    fn is_dead(&self) -> bool {
        self.state().dead.is_some()
    }

    fn gone(&self) -> AcpError {
        AcpError::Dead(
            self.state()
                .dead
                .clone()
                .unwrap_or_else(|| "acp: agent connection stopped".into()),
        )
    }

    fn log(&self, text: &[u8]) {
        if let Some(path) = &self.log {
            log::append(path, text);
        }
    }

    /// The agent is gone: tell the owner exactly once, then fail everything still waiting.
    fn die(&self, reason: &str, code: Option<i32>) {
        let ended = self.state().end(reason);
        self.tell(ended, code);
    }

    /// The second half of [`die`](Self::die), for whoever marked the end; None: somebody else did.
    fn tell(&self, ended: Option<Ended>, code: Option<i32>) {
        let Some(ended) = ended else { return };
        // Detached: the agent runs on under its holder; nobody here may act on its end.
        if !ended.detached {
            if let Some(release) = ended.release {
                release();
            }
            (self.handlers.on_exit)(code);
        }
        for tx in ended.waiting {
            // A dropped Pending has nobody to tell.
            let _ = tx.send(Err(AcpError::Dead(ended.reason.clone())));
        }
    }

    /// End the connection, and the agent when it is this process's child.
    fn abandon(&self, reason: &str) {
        let ended = self.state().end(reason);
        self.kill_child(ended);
    }

    /// The agent produced output, so it has started.
    fn started(&self) {
        let release = self.state().after_start.take();
        if let Some(release) = release {
            release();
        }
    }

    fn stderr(&self, chunk: &[u8]) {
        let text = {
            let mut state = self.state();
            let text = state.stderr_stream.push(chunk);
            state.stderr_tail.push_str(&text);
            let mut units = js::len16(&state.stderr_tail);
            let cut = state
                .stderr_tail
                .char_indices()
                .find(|(_, c)| {
                    let done = units <= STDERR_TAIL;
                    units -= if done { 0 } else { c.len_utf16() };
                    done
                })
                .map_or(state.stderr_tail.len(), |(i, _)| i);
            state.stderr_tail.drain(..cut);
            text
        };
        self.log(chunk);
        if !text.is_empty() {
            (self.handlers.on_stderr)(&text);
        }
    }

    /// The newest non-blank stderr line, clamped for an error suffix.
    fn exit_hint(&self) -> String {
        let state = self.state();
        state
            .stderr_tail
            .split('\n')
            .rev()
            .map(js::trim)
            .find(|l| !l.is_empty())
            .map(|l| js::head16(l, STDERR_HINT))
            .unwrap_or_default()
    }

    fn exited(&self, code: Option<i32>, shown: &str) {
        let hint = if code.is_some_and(|c| c != 0) {
            self.exit_hint()
        } else {
            String::new()
        };
        let suffix = if hint.is_empty() {
            String::new()
        } else {
            format!(" - last stderr: {hint}")
        };
        self.die(
            &format!("acp: agent process exited (code {shown}){suffix}"),
            code,
        );
    }

    /// One line from the agent.
    fn handle(self: &Arc<Self>, line: &str) {
        let line = js::trim(line);
        if line.is_empty() {
            return;
        }
        let mut message = match json::parse(line) {
            Ok(Value::Object(message)) => message,
            // It may be a reply, and its request must not wait for ever.
            Err(json::Error::Unheld(_)) if line.starts_with('{') => {
                self.abandon(
                    "acp: the agent sent a message nested too deep or with a number too large to read",
                );
                return;
            }
            _ => return,
        };
        let method = match message.get("method") {
            Some(Value::String(m)) if !m.is_empty() => Some(m.clone()),
            _ => None,
        };
        let answers = message.contains_key("result") || message.contains_key("error");
        match (message.remove("id"), method) {
            (Some(id), _) if answers => self.settle(&id, message),
            (Some(id), Some(method)) => {
                if (self.handlers.skip_request)(&id) {
                    return;
                }
                let params = message.remove("params").unwrap_or(Value::Null);
                let responder = Responder {
                    client: Arc::clone(self),
                    id,
                    answered: false,
                };
                (self.handlers.on_request)(&method, &params, responder);
            }
            (None, Some(method)) => {
                let params = message.remove("params").unwrap_or(Value::Null);
                if let Some(halves) = Halves::of(line) {
                    (self.handlers.on_halves)(halves);
                }
                (self.handlers.on_notify)(&method, &params);
            }
            (_, None) => {}
        }
    }

    /// The reply to one of our requests.
    fn settle(&self, id: &Value, mut message: Map<String, Value>) {
        let Some(id) = id
            .as_f64()
            .filter(|n| *n >= 0.0 && n.fract() == 0.0)
            .and_then(|n| format!("{n:.0}").parse::<u64>().ok())
        else {
            return;
        };
        // JS truthiness: `error: null` (or false, 0, "") is a success.
        let failed = match message.get("error") {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::String(s)) => !s.is_empty(),
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            Some(_) => true,
        };
        let reply = if failed {
            Err(AcpError::Agent(Box::new(rpc_error(&message["error"]))))
        } else {
            Ok(message.remove("result").unwrap_or(Value::Null))
        };
        let mut state = self.state();
        // Whoever waits for this reply may ask at once for the handled offset.
        state.handling = state.handling.map(|_| 0);
        // Sent under the lock, so a wait that gives up finds the reply or prevents it.
        if let Some(tx) = state.pending.remove(&id) {
            let _ = tx.send(reply);
        }
    }

    /// Send one message; false when the agent is gone and nothing was sent.
    fn write(&self, message: &Value) -> bool {
        let line = format!("{message}\n");
        let (held, writer) = {
            let state = self.state();
            (state.held.is_some(), state.writer.clone())
        };
        if held {
            return self.to_held(vec![Queued::Write(line)]);
        }
        let Some(writer) = writer else { return false };
        // The backlog ahead of this message, so one large prompt is never refused by itself.
        if self.queued.fetch_add(line.len(), Ordering::SeqCst) > pipe::MAX_LINE {
            self.abandon("acp: the agent stopped reading its input");
            return false;
        }
        // The writer is gone only when the agent is; the exit drains the request.
        writer.send(line.into_bytes()).is_ok()
    }
}

impl AcpClient {
    /// A client that has started nothing; everyone else gets one from
    /// [`Ready::connect`](crate::omp_start::Ready::connect). `log` is where the child's stderr is appended
    /// ([`acp_log_path`]); None writes no log.
    pub(crate) fn new(spawn: AcpSpawn, handlers: Handlers, log: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                handlers,
                spawn: Mutex::new(spawn),
                log,
                state: Mutex::new(State {
                    next_id: 1,
                    ..State::default()
                }),
                send_order: Mutex::new(()),
                child: Mutex::new(None),
                #[cfg(windows)]
                job: Mutex::new(None),
                #[cfg(windows)]
                tree_left: AtomicBool::new(false),
                ended_before: OnceLock::new(),
                queued: AtomicUsize::new(0),
                stopping: Mutex::new(Stop::Idle),
                stop_done: Condvar::new(),
            }),
        }
    }

    /// Send a request. It settles by reply, `opts`, or the end of the connection.
    pub fn request(&self, method: &str, params: Option<Value>, opts: RequestOpts) -> Pending {
        let (tx, reply) = mpsc::channel();
        let deadline = opts
            .timeout
            .filter(|t| !t.is_zero())
            .and_then(|t| Some((Instant::now().checked_add(t)?, t)));
        let mut id = 0;
        let refused = {
            let mut state = self.inner.state();
            if let Some(reason) = &state.dead {
                Some(AcpError::Dead(reason.clone()))
            } else if state.writer.is_none() && state.held.is_none() {
                Some(AcpError::NotStarted)
            } else if opts.signal.as_ref().is_some_and(AbortSignal::aborted) {
                Some(AcpError::Canceled {
                    method: method.to_owned(),
                })
            } else {
                id = state.next_id;
                state.next_id += 1;
                state.pending.insert(id, tx.clone());
                None
            }
        };
        let pending = Pending {
            client: Arc::clone(&self.inner),
            id,
            method: method.to_owned(),
            deadline,
            // A refusal is already decided; only a sent request can still be aborted.
            signal: opts.signal.filter(|_| refused.is_none()),
            reply,
        };
        if let Some(error) = refused {
            let _ = tx.send(Err(error));
        } else {
            let mut message = Map::new();
            message.insert("jsonrpc".into(), Value::from("2.0"));
            message.insert("id".into(), Value::from(id));
            message.insert("method".into(), Value::from(method));
            if let Some(params) = params {
                message.insert("params".into(), params);
            }
            self.inner.write(&Value::Object(message));
        }
        pending
    }

    /// Send a notification (`session/cancel`): no id, no reply.
    pub fn notify(&self, method: &str, params: Option<Value>) {
        let mut message = Map::new();
        message.insert("jsonrpc".into(), Value::from("2.0"));
        message.insert("method".into(), Value::from(method));
        if let Some(params) = params {
            message.insert("params".into(), params);
        }
        self.inner.write(&Value::Object(message));
    }

    /// The id the last [`request`](Self::request) used (0 before any).
    pub fn last_request_id(&self) -> u64 {
        self.inner.state().next_id - 1
    }

    /// A reattached client must never reuse an id the previous engine sent on this agent.
    pub fn reserve_ids(&self, above: u64) {
        self.inner.state().reserve_ids(above);
    }

    /// The reply to a request a PREVIOUS engine sent on this agent (a held turn in flight). It is
    /// raced only against the agent's life.
    pub fn adopt(&self, id: u64) -> Pending {
        let (tx, reply) = mpsc::channel();
        {
            let mut state = self.inner.state();
            match &state.dead {
                Some(reason) => {
                    let _ = tx.send(Err(AcpError::Dead(reason.clone())));
                }
                None => {
                    state.pending.insert(id, tx);
                }
            }
            state.reserve_ids(id);
        }
        Pending {
            client: Arc::clone(&self.inner),
            id,
            method: "adopted request".into(),
            deadline: None,
            signal: None,
            reply,
        }
    }

    /// True once the agent has exited or failed to start: nothing will answer again.
    pub fn is_dead(&self) -> bool {
        self.inner.is_dead()
    }

    /// Whether the agent had ended, or was ending, before [`stop`](Self::stop) asked it to.
    pub fn ended_before(&self) -> bool {
        self.inner.ended_before.get() == Some(&true)
    }

    /// Whether a request waits for its answer.
    pub fn is_waiting(&self) -> bool {
        !self.inner.state().pending.is_empty()
    }

    /// The child's pid (the root of the agent's process tree) while it runs.
    pub fn pid(&self) -> Option<u32> {
        let held = {
            let state = self.inner.state();
            if state.dead.is_some() {
                return None;
            }
            state.held.clone()
        };
        match held {
            Some(io) => Some(io.child_pid()),
            None => locked(&self.inner.child).as_ref().map(Child::id),
        }
    }

    /// The agent runs under a holder.
    pub fn is_held(&self) -> bool {
        self.inner.state().held.is_some()
    }

    /// Run `release` once the agent has started (its first output, or its end). On a client that
    /// ended already it runs now.
    pub fn release_after_start(&self, release: Option<Box<dyn FnOnce() + Send>>) {
        {
            let mut state = self.inner.state();
            if state.dead.is_none() || state.detached {
                state.after_start = release;
                return;
            }
        }
        if let Some(release) = release {
            release();
        }
    }
}

#[cfg(test)]
mod tests {
    mod races;
    mod ts_acp;
}
