// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/netdiag.ts`: the developer-mode watcher that records loopback listeners, connections,
//! DNS names and callback-port probes, so an OAuth `localhost` failure is captured when it happens.
//!
//! Pure diagnostics: it never binds, blocks or changes anything. It runs the platform's read-only tools
//! (`netstat`, `tasklist` and the DNS cache on Windows; `lsof` on macOS and Linux) and makes a throwaway
//! TCP connect per callback port.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::support::{is_js_space, js_trim, system_clock};

/// `DEFAULT_CALLBACK_PORTS`: `OpenAI` Codex, Anthropic Claude, Google Gemini CLI.
pub const DEFAULT_CALLBACK_PORTS: [u16; 3] = [1455, 54545, 8085];
const MAX_EVENTS: usize = 400;
const VIEW_EVENTS: usize = 200;
const MAX_DNS: usize = 100;
const INTERVAL: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_millis(600);
/// Bounds on one tool run (stricter than the original).
const TOOL_TIMEOUT: Duration = Duration::from_secs(15);
const TOOL_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// One tick's capture: the sockets (`None` for no capture) and the raw resolver-cache lines.
type Sample = (Option<Snapshot>, Vec<String>);

/// One socket the OS tool reported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct NetSocket {
    /// `TCP` or `UDP`.
    pub proto: String,
    /// Local address.
    pub local: String,
    /// Remote address, "" for none.
    pub foreign: String,
    /// Socket state, "" for UDP.
    pub state: String,
    /// Owning process id.
    pub pid: String,
    /// Owning process name.
    pub proc: String,
    /// Local port; `None` where the TS has `NaN`.
    pub port: Option<i64>,
    /// Either end is loopback.
    pub loopback: bool,
}

impl NetSocket {
    /// The TS JSON shape.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "proto": self.proto, "local": self.local, "foreign": self.foreign, "state": self.state,
            "pid": self.pid, "proc": self.proc, "port": self.port, "loopback": self.loopback,
        })
    }

    fn summary(&self) -> String {
        let line = format!(
            "{} {} {} {}",
            self.proto, self.local, self.foreign, self.state
        );
        js_trim(&line).to_owned()
    }
}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum NetEventKind {
    /// A new listening socket.
    Listener,
    /// Any other new socket.
    Open,
    /// A socket went away.
    Close,
    /// A callback port changed state.
    Probe,
}

impl NetEventKind {
    /// The TS `kind` string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Listener => "listener",
            Self::Open => "open",
            Self::Close => "close",
            Self::Probe => "probe",
        }
    }
}

/// One watcher event.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct NetEvent {
    /// Epoch milliseconds.
    pub at: i64,
    /// Event kind.
    pub kind: NetEventKind,
    /// What happened.
    pub text: String,
    /// The port.
    pub port: Option<i64>,
    /// The process, for socket events.
    pub proc: Option<String>,
    /// A likely OAuth callback server, set on new sockets.
    pub candidate: Option<bool>,
}

impl NetEvent {
    /// The TS JSON shape: absent `proc` and `candidate` are omitted.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut v = json!({"at": self.at, "kind": self.kind.as_str(), "text": self.text, "port": self.port});
        if let Some(proc) = &self.proc {
            v["proc"] = json!(proc);
        }
        if let Some(candidate) = self.candidate {
            v["candidate"] = json!(candidate);
        }
        v
    }
}

/// The answer of one port probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ProbeState {
    /// Something accepted the connection.
    Open,
    /// Refused or failed.
    Closed,
    /// No answer in time.
    Timeout,
}

impl ProbeState {
    /// The TS `state` string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Timeout => "timeout",
        }
    }
}

/// One probed port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct NetProbe {
    /// The port.
    pub port: u16,
    /// The result.
    pub state: ProbeState,
}

/// The watcher as `/api/dev` reports it (`NetDiagView`). `Debug` prints the number of DNS names only.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct NetDiagView {
    /// The watcher runs.
    pub watching: bool,
    /// Node's `process.platform` name.
    pub platform: &'static str,
    /// This platform can be watched.
    pub supported: bool,
    /// Probed ports.
    pub ports: Vec<u16>,
    /// Latest probe answers.
    pub probes: Vec<NetProbe>,
    /// Listening sockets by port.
    pub listeners: Vec<NetSocket>,
    /// Other TCP sockets.
    pub connections: Vec<NetSocket>,
    /// DNS names seen.
    pub dns: Vec<String>,
    /// The newest events.
    pub events: Vec<NetEvent>,
    /// Start time, epoch milliseconds.
    pub started_at: Option<i64>,
}

impl std::fmt::Debug for NetDiagView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The resolver cache is the list of hosts the person visited.
        f.debug_struct("NetDiagView")
            .field("watching", &self.watching)
            .field("platform", &self.platform)
            .field("supported", &self.supported)
            .field("ports", &self.ports)
            .field("probes", &self.probes)
            .field("listeners", &self.listeners)
            .field("connections", &self.connections)
            .field("dns_len", &self.dns.len())
            .field("events", &self.events)
            .field("started_at", &self.started_at)
            .finish()
    }
}

impl NetDiagView {
    /// The TS JSON shape.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "watching": self.watching,
            "platform": self.platform,
            "supported": self.supported,
            "ports": self.ports,
            "probes": self.probes.iter().map(|p| json!({"port": p.port, "state": p.state.as_str()})).collect::<Vec<_>>(),
            "listeners": self.listeners.iter().map(NetSocket::to_json).collect::<Vec<_>>(),
            "connections": self.connections.iter().map(NetSocket::to_json).collect::<Vec<_>>(),
            "dns": self.dns,
            "events": self.events.iter().map(NetEvent::to_json).collect::<Vec<_>>(),
            "startedAt": self.started_at,
        })
    }
}

/// JS `parseInt(s, 10)`, saturating where JS keeps a float.
fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(is_js_space);
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let mut digits = s.bytes().take_while(u8::is_ascii_digit).peekable();
    digits.peek()?;
    let n = digits.fold(0_i64, |n, d| {
        n.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    });
    Some(if negative { -n } else { n })
}

/// `portOf`: the number after the last `:`.
#[must_use]
pub fn port_of(addr: &str) -> Option<i64> {
    addr.rsplit_once(':').and_then(|(_, port)| parse_int(port))
}

/// `isLoopback`.
#[must_use]
pub fn is_loopback(addr: &str) -> bool {
    let a = addr.to_lowercase();
    a.starts_with("127.")
        || a.starts_with("[::1]")
        || a.contains("127.0.0.1")
        || a.contains("[::1]")
}

/// JS `raw.trim().split(/\s+/)`, without the lone "" of a blank line.
fn columns(raw: &str) -> Vec<&str> {
    raw.split(is_js_space).filter(|c| !c.is_empty()).collect()
}

/// `parseNetstatLine`: one `netstat -ano` row (Windows); `None` for headers and other protocols.
#[must_use]
pub fn parse_netstat_line(raw: &str, proc_for: impl FnOnce(&str) -> String) -> Option<NetSocket> {
    let t = columns(raw);
    let proto = *t.first()?;
    if proto != "TCP" && proto != "UDP" {
        return None;
    }
    let tcp = proto == "TCP";
    let at = |i: usize| t.get(i).copied().unwrap_or("");
    let (local, foreign) = (at(1), at(2));
    let state = if tcp { at(3) } else { "" };
    let pid = at(if tcp { 4 } else { 3 });
    Some(NetSocket {
        proto: proto.to_owned(),
        local: local.to_owned(),
        foreign: foreign.to_owned(),
        state: state.to_owned(),
        pid: pid.to_owned(),
        proc: proc_for(pid),
        port: port_of(local),
        loopback: is_loopback(local) || is_loopback(foreign),
    })
}

/// The first `\(([A-Z_]+)\)` in `raw`.
fn lsof_state(raw: &str) -> Option<&str> {
    raw.split('(').skip(1).find_map(|rest| {
        let (inside, _) = rest.split_once(')')?;
        (!inside.is_empty() && inside.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
            .then_some(inside)
    })
}

/// `parseLsofLine`: one `lsof -nP -iTCP` row (macOS, Linux); `None` for the header and short lines.
#[must_use]
pub fn parse_lsof_line(raw: &str) -> Option<NetSocket> {
    let t = columns(raw);
    if t.len() < 9 || t[0] == "COMMAND" {
        return None;
    }
    let (proc, pid, addr) = (t[0], t[1], t[8]);
    let state = match lsof_state(raw) {
        Some("LISTEN") => "LISTENING",
        Some(other) => other,
        None => "",
    };
    let mut ends = addr.split("->");
    let local = ends.next().unwrap_or(addr);
    let foreign = ends.next().unwrap_or("");
    Some(NetSocket {
        proto: "TCP".to_owned(),
        local: local.to_owned(),
        foreign: foreign.to_owned(),
        state: state.to_owned(),
        pid: pid.to_owned(),
        proc: proc.to_owned(),
        port: port_of(local),
        loopback: is_loopback(local) || is_loopback(foreign),
    })
}

/// `parseTasklistCsv`: PID to image name from `tasklist /fo csv /nh`.
#[must_use]
pub fn parse_tasklist_csv(out: &str) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for line in out.split('\n') {
        // The text between each successive pair of quotes.
        let mut quoted = line.split('"').skip(1).step_by(2);
        let pairs = line.matches('"').count() / 2;
        if pairs < 2 {
            continue;
        }
        if let (Some(name), Some(pid)) = (quoted.next(), quoted.next())
            && !pid.is_empty()
        {
            names.insert(pid.to_owned(), name.to_owned());
        }
    }
    names
}

/// `socketKey`.
#[must_use]
pub fn socket_key(s: &NetSocket) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        s.proto, s.local, s.foreign, s.state, s.pid
    )
}

/// The TS `Map<key, NetSocket>`: insertion order, a repeated key replaces in place.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    sockets: Vec<NetSocket>,
    index: HashMap<String, usize>,
}

impl Snapshot {
    /// `map.set(socketKey(s), s)`.
    pub fn insert(&mut self, s: NetSocket) {
        match self.index.entry(socket_key(&s)) {
            std::collections::hash_map::Entry::Occupied(e) => self.sockets[*e.get()] = s,
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(self.sockets.len());
                self.sockets.push(s);
            }
        }
    }

    /// The sockets whose key `other` does not have.
    fn not_in<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = &'a NetSocket> {
        self.sockets
            .iter()
            .filter(|s| !other.index.contains_key(&socket_key(s)))
    }
}

impl FromIterator<NetSocket> for Snapshot {
    fn from_iter<I: IntoIterator<Item = NetSocket>>(iter: I) -> Self {
        let mut snapshot = Self::default();
        for s in iter {
            snapshot.insert(s);
        }
        snapshot
    }
}

/// `diffSockets`: new sockets, then closed ones. A new listener on a watched or loopback port is a
/// callback candidate.
#[must_use]
pub fn diff_sockets(prev: &Snapshot, cur: &Snapshot, at: i64, ports: &[u16]) -> Vec<NetEvent> {
    let event = |kind, s: &NetSocket, candidate| NetEvent {
        at,
        kind,
        text: s.summary(),
        port: s.port,
        proc: Some(s.proc.clone()),
        candidate,
    };
    let opened = cur.not_in(prev).map(|s| {
        let listener = s.state == "LISTENING";
        let watched = s
            .port
            .is_some_and(|p| ports.iter().any(|w| i64::from(*w) == p));
        let kind = if listener {
            NetEventKind::Listener
        } else {
            NetEventKind::Open
        };
        event(kind, s, Some(listener && (watched || s.loopback)))
    });
    let closed = prev
        .not_in(cur)
        .map(|s| event(NetEventKind::Close, s, None));
    opened.chain(closed).collect()
}

/// `relevant`: loopback traffic and every listener (a callback server may bind `0.0.0.0` or `[::]`).
#[must_use]
pub fn relevant(s: &NetSocket) -> bool {
    s.loopback || s.state == "LISTENING"
}

fn drop_oldest<T>(list: &mut Vec<T>, keep: usize) {
    list.drain(..list.len().saturating_sub(keep));
}

/// What the ticks have recorded since the watch started. `Debug` prints no DNS names.
#[derive(Default)]
pub struct WatchLog {
    prev: Snapshot,
    events: Vec<NetEvent>,
    probes: Vec<NetProbe>,
    dns: Vec<String>,
    dns_seen: HashSet<String>,
    ticked: bool,
}

impl std::fmt::Debug for WatchLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchLog")
            .field("prev", &self.prev)
            .field("events", &self.events)
            .field("probes", &self.probes)
            .field("dns_len", &self.dns.len())
            .field("ticked", &self.ticked)
            .finish_non_exhaustive()
    }
}

impl WatchLog {
    /// Fold one tick in (the body of the TS `runTick`). `sockets` is `None` when the capture ran past a
    /// bound of the tool run: the last snapshot stays. `dns` holds raw resolver-cache lines.
    pub fn record(
        &mut self,
        at: i64,
        probes: Vec<NetProbe>,
        sockets: Option<Snapshot>,
        dns: Vec<String>,
        ports: &[u16],
    ) {
        for p in &probes {
            let before = self.probes.iter().find(|x| x.port == p.port);
            if let Some(before) = before
                && before.state != p.state
            {
                self.events.push(NetEvent {
                    at,
                    kind: NetEventKind::Probe,
                    text: format!(
                        "probe 127.0.0.1:{} {} -> {}",
                        p.port,
                        before.state.as_str(),
                        p.state.as_str()
                    ),
                    port: Some(i64::from(p.port)),
                    proc: None,
                    candidate: None,
                });
            }
        }
        self.probes = probes;
        if let Some(cur) = sockets {
            // The first capture is the baseline, so nothing reads as new.
            if self.ticked {
                self.events
                    .extend(diff_sockets(&self.prev, &cur, at, ports));
            }
            self.prev = cur;
            self.ticked = true;
        }
        for line in dns {
            let name = js_trim(&line);
            if !name.is_empty() && !self.dns_seen.contains(name) {
                self.dns_seen.insert(name.to_owned());
                self.dns.push(name.to_owned());
            }
        }
        drop_oldest(&mut self.dns, MAX_DNS);
        drop_oldest(&mut self.events, MAX_EVENTS);
    }

    /// Every kept event, oldest first.
    #[must_use]
    pub fn events(&self) -> &[NetEvent] {
        &self.events
    }

    /// The kept DNS names.
    #[must_use]
    pub fn dns(&self) -> &[String] {
        &self.dns
    }

    /// Listening sockets of the last snapshot, by port (a port-less one last).
    #[must_use]
    pub fn listeners(&self) -> Vec<&NetSocket> {
        let mut list: Vec<&NetSocket> = self
            .prev
            .sockets
            .iter()
            .filter(|s| s.state == "LISTENING")
            .collect();
        list.sort_by_key(|s| (s.port.is_none(), s.port));
        list
    }

    /// The other TCP sockets of the last snapshot.
    #[must_use]
    pub fn connections(&self) -> Vec<&NetSocket> {
        self.prev
            .sockets
            .iter()
            .filter(|s| s.state != "LISTENING" && s.proto == "TCP")
            .collect()
    }
}

/// Run a read-only OS tool with no window and no input. "" when it cannot start (as the TS), `None` when
/// it ran past `timeout` or its output reached `max` bytes: a cut capture would read as closed sockets.
fn tool_output(program: &str, args: &[&str], timeout: Duration, max: u64) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = cmd.spawn() else {
        return Some(String::new());
    };
    let (tx, rx) = mpsc::channel();
    let pipe = child.stdout.take();
    // Detached on purpose: if something else still holds the pipe after the kill, nobody waits for it.
    let reader = std::thread::Builder::new().spawn(move || {
        let mut out = Vec::new();
        if let Some(pipe) = pipe {
            // A read error keeps what arrived. Dropping the pipe at the cap stops the child.
            let _ = pipe.take(max).read_to_end(&mut out);
        }
        let _ = tx.send(out);
    });
    let out = reader.ok().and_then(|_| rx.recv_timeout(timeout).ok());
    // Its exit status is not used, so end it now instead of waiting on it.
    let _ = child.kill();
    let _ = child.wait();
    let out = out?;
    if u64::try_from(out.len()).is_ok_and(|n| n >= max) {
        return None;
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(windows)]
mod os {
    use std::collections::HashMap;

    use super::{
        Snapshot, TOOL_MAX_BYTES, TOOL_TIMEOUT, parse_netstat_line, parse_tasklist_csv, relevant,
        tool_output,
    };

    fn env() -> HashMap<String, String> {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect()
    }

    fn run(program: &str, args: &[&str]) -> Option<String> {
        tool_output(program, args, TOOL_TIMEOUT, TOOL_MAX_BYTES)
    }

    /// PID names and the resolver cache, refreshed every third tick.
    #[derive(Default)]
    pub(super) struct Os {
        pid_names: HashMap<String, String>,
        tick: u64,
    }

    impl Os {
        /// The sockets and the new resolver-cache lines of one tick.
        pub(super) fn sample(&mut self) -> (Option<Snapshot>, Vec<String>) {
            use lucid_base::exe_path::{powershell_exe, system32_exe};
            let env = env();
            let third = self.tick.is_multiple_of(3);
            self.tick += 1;
            if third
                && let Some(csv) = run(&system32_exe("tasklist.exe", &env), &["/fo", "csv", "/nh"])
            {
                self.pid_names = parse_tasklist_csv(&csv);
            }
            let sockets = run(&system32_exe("NETSTAT.EXE", &env), &["-ano"]).map(|out| {
                out.lines()
                    .filter_map(|line| {
                        parse_netstat_line(line, |pid| {
                            self.pid_names.get(pid).cloned().unwrap_or_else(|| {
                                if pid == "0" {
                                    "System".to_owned()
                                } else {
                                    format!("pid {pid}")
                                }
                            })
                        })
                    })
                    .filter(relevant)
                    .collect()
            });
            let dns = third
                .then(|| {
                    run(
                        &powershell_exe(&env),
                        &[
                            "-NoProfile",
                            "-Command",
                            "Get-DnsClientCache | Select-Object -ExpandProperty Entry -Unique",
                        ],
                    )
                })
                .flatten()
                .map(|out| out.lines().map(str::to_owned).collect())
                .unwrap_or_default();
            (sockets, dns)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod os {
    use std::collections::HashMap;

    use lucid_base::exe_path::{is_executable, require_program};

    use super::{Snapshot, TOOL_MAX_BYTES, TOOL_TIMEOUT, parse_lsof_line, relevant, tool_output};

    /// The sockets the `lsof` found on `env`'s PATH reports.
    pub(super) fn lsof_sockets(env: &HashMap<String, String>) -> Option<Snapshot> {
        let platform = if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        // PATH's absolute entries only (ADR-0833); no lsof reads as no sockets.
        let out = match require_program("lsof", env, platform, is_executable) {
            Ok(lsof) => tool_output(&lsof, &["-nP", "-iTCP"], TOOL_TIMEOUT, TOOL_MAX_BYTES),
            Err(_) => Some(String::new()),
        };
        out.map(|out| {
            out.lines()
                .filter_map(parse_lsof_line)
                .filter(relevant)
                .collect()
        })
    }

    #[derive(Default)]
    pub(super) struct Os {}

    impl Os {
        /// The sockets of one tick; no resolver cache here.
        #[expect(
            clippy::unused_self,
            reason = "the Windows twin keeps state between ticks"
        )]
        pub(super) fn sample(&mut self) -> (Option<Snapshot>, Vec<String>) {
            let env: HashMap<String, String> = std::env::var_os("PATH")
                .and_then(|p| p.into_string().ok())
                .map(|p| ("PATH".to_owned(), p))
                .into_iter()
                .collect();
            (lsof_sockets(&env), Vec::new())
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod os {
    #[derive(Default)]
    pub(super) struct Os {}

    impl Os {
        #[expect(
            clippy::unused_self,
            reason = "never runs: the platform is unsupported"
        )]
        pub(super) fn sample(&mut self) -> (Option<super::Snapshot>, Vec<String>) {
            (None, Vec::new())
        }
    }
}

/// `probe`: is anything listening on `127.0.0.1:port` (like `nc -z`).
#[must_use]
pub fn probe(port: u16) -> ProbeState {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match TcpStream::connect_timeout(&addr, PROBE_TIMEOUT) {
        Ok(_) => ProbeState::Open,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => ProbeState::Timeout,
        Err(_) => ProbeState::Closed,
    }
}

/// `netdiagSupported`.
#[must_use]
pub fn netdiag_supported() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // Every write leaves the data whole, so a panicked tick does not spoil it.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Running {
    /// Dropping it ends the thread.
    _stop: mpsc::Sender<()>,
    started_at: i64,
}

/// The background watcher (the module state of `netdiag.ts`). Dropping it stops it.
#[derive(Default)]
pub struct NetDiagWatcher {
    log: Arc<Mutex<WatchLog>>,
    /// `None` until a caller widens the set.
    ports: Arc<Mutex<Option<Vec<u16>>>>,
    running: Option<Running>,
}

impl std::fmt::Debug for NetDiagWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetDiagWatcher")
            .field("watching", &self.running.is_some())
            .finish_non_exhaustive()
    }
}

fn watched(ports: &Mutex<Option<Vec<u16>>>) -> Vec<u16> {
    lock(ports)
        .clone()
        .unwrap_or_else(|| DEFAULT_CALLBACK_PORTS.to_vec())
}

impl NetDiagWatcher {
    /// `startNetdiagWatch`: probe the defaults plus `ports` and start ticking. On a running watcher it only
    /// retargets the probes and keeps the history.
    pub fn start(&mut self, ports: Option<&[u16]>) {
        let mut os = os::Os::default();
        self.start_with(ports, INTERVAL, move || os.sample());
    }

    /// The sampling loop behind `start`, with the capture and the tick interval passed in.
    fn start_with(
        &mut self,
        ports: Option<&[u16]>,
        interval: Duration,
        mut sample: impl FnMut() -> Sample + Send + 'static,
    ) {
        if let Some(extra) = ports.filter(|p| !p.is_empty()) {
            let mut set = DEFAULT_CALLBACK_PORTS.to_vec();
            for p in extra {
                if !set.contains(p) {
                    set.push(*p);
                }
            }
            *lock(&self.ports) = Some(set);
        }
        if self.running.is_some() || !netdiag_supported() {
            return;
        }
        // A fresh log: a tick still running from before a stop writes into the old one.
        self.log = Arc::default();
        let (log, ports) = (Arc::clone(&self.log), Arc::clone(&self.ports));
        let (stop, stopped) = mpsc::channel::<()>();
        let clock = system_clock();
        let started_at = clock();
        let spawned = std::thread::Builder::new()
            .name("netdiag".into())
            .spawn(move || {
                loop {
                    let at = clock();
                    let ports = watched(&ports);
                    let probes = ports
                        .iter()
                        .map(|&port| NetProbe {
                            port,
                            state: probe(port),
                        })
                        .collect();
                    let (sockets, dns) = sample();
                    lock(&log).record(at, probes, sockets, dns, &ports);
                    if stopped.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            });
        // No thread, no watch: the view says so.
        self.running = spawned.ok().map(|_| Running {
            _stop: stop,
            started_at,
        });
    }

    /// `stopNetdiagWatch`. What was recorded stays readable.
    pub fn stop(&mut self) {
        self.running = None;
    }

    /// `ensureNetdiagWatch`: start unless already running.
    pub fn ensure(&mut self, ports: Option<&[u16]>) {
        if self.running.is_none() {
            self.start(ports);
        }
    }

    /// `netdiagView`.
    #[must_use]
    pub fn view(&self) -> NetDiagView {
        let ports = watched(&self.ports);
        let log = lock(&self.log);
        let newest = log.events.len().saturating_sub(VIEW_EVENTS);
        NetDiagView {
            watching: self.running.is_some(),
            platform: platform(),
            supported: netdiag_supported(),
            ports,
            probes: log.probes.clone(),
            listeners: log.listeners().into_iter().cloned().collect(),
            connections: log.connections().into_iter().cloned().collect(),
            dns: log.dns.clone(),
            events: log.events[newest..].to_vec(),
            started_at: self.running.as_ref().map(|r| r.started_at),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const SH: &str = "/bin/sh";

    #[test]
    fn a_tool_that_overruns_is_killed_and_reports_nothing() {
        let started = std::time::Instant::now();
        let out = tool_output(
            SH,
            &["-c", "exec sleep 30"],
            Duration::from_millis(100),
            100,
        );
        assert_eq!(out, None);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn output_that_reaches_the_cap_is_no_capture() {
        let out = tool_output(
            SH,
            &["-c", "printf 'one\\ntwo\\nthree\\n'"],
            Duration::from_secs(10),
            10,
        );
        assert_eq!(out, None);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn the_sampler_asks_lsof_for_tcp_and_keeps_the_relevant_rows() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/netdiag_bin");
        let env = HashMap::from([("PATH".to_owned(), dir.to_owned())]);
        let got = os::lsof_sockets(&env).expect("a capture");
        let locals: Vec<&str> = got.sockets.iter().map(|s| s.local.as_str()).collect();
        // The public established row is neither loopback nor a listener.
        assert_eq!(locals, ["*:8080", "127.0.0.1:1455"]);
    }

    fn listeners_from(first: u16, count: u16) -> Snapshot {
        (first..first + count)
            .filter_map(|p| {
                parse_lsof_line(&format!("x 1 u 1u IPv4 0 0t0 TCP 127.0.0.1:{p} (LISTEN)"))
            })
            .collect()
    }

    fn socket_events(view: &NetDiagView) -> Vec<(NetEventKind, Option<i64>)> {
        view.events
            .iter()
            .filter(|e| e.kind != NetEventKind::Probe)
            .map(|e| (e.kind, e.port))
            .collect()
    }

    #[test]
    fn a_view_past_its_event_cap_keeps_the_newest() {
        let w = NetDiagWatcher::default();
        lock(&w.log).record(1, Vec::new(), Some(Snapshot::default()), Vec::new(), &[]);
        lock(&w.log).record(
            2,
            Vec::new(),
            Some(listeners_from(1000, 250)),
            Vec::new(),
            &[],
        );
        let events = w.view().events;
        assert_eq!(events.len(), VIEW_EVENTS);
        assert_eq!(events.first().and_then(|e| e.port), Some(1050));
        assert_eq!(events.last().and_then(|e| e.port), Some(1249));
    }

    /// A sampler the test drives one tick at a time: it reports on `asked`, then waits for the answer. The
    /// next report proves the last answer was recorded, so nothing here sleeps.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn scripted() -> (
        mpsc::Receiver<()>,
        mpsc::Sender<Snapshot>,
        impl FnMut() -> Sample + Send + 'static,
    ) {
        let (ask, asked) = mpsc::sync_channel(0);
        let (answer, answers) = mpsc::channel();
        let sample = move || {
            let _ = ask.send(());
            (answers.recv().ok(), Vec::new())
        };
        (asked, answer, sample)
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn the_sampling_loop_records_stops_and_restarts() {
        let wait = Duration::from_secs(10);
        let tick = Duration::from_millis(1);
        let mut w = NetDiagWatcher::default();

        let (asked, answer, sample) = scripted();
        w.start_with(None, tick, sample);
        asked.recv_timeout(wait).expect("tick 1");
        answer.send(Snapshot::default()).expect("running");
        asked.recv_timeout(wait).expect("tick 2");
        answer.send(listeners_from(1455, 1)).expect("running");
        asked.recv_timeout(wait).expect("tick 3");
        let view = w.view();
        assert_eq!(socket_events(&view), [(NetEventKind::Listener, Some(1455))]);
        assert_eq!(view.listeners.len(), 1);
        let probed: Vec<u16> = view.probes.iter().map(|p| p.port).collect();
        assert_eq!(probed, view.ports);

        // The tick in flight finishes, then the thread ends and drops the sampler.
        w.stop();
        answer.send(Snapshot::default()).expect("running");
        assert_eq!(
            asked.recv_timeout(wait),
            Err(RecvTimeoutError::Disconnected)
        );

        let (asked, answer, sample) = scripted();
        w.start_with(None, tick, sample);
        let fresh = w.view();
        assert_eq!((fresh.events, fresh.listeners), (Vec::new(), Vec::new()));
        asked.recv_timeout(wait).expect("tick 1 again");
        answer.send(listeners_from(7000, 1)).expect("running");
        asked.recv_timeout(wait).expect("tick 2 again");
        // The first capture after a restart is a silent baseline.
        assert_eq!(socket_events(&w.view()), []);
        assert_eq!(w.view().listeners.len(), 1);
    }

    #[test]
    fn a_tool_that_cannot_start_reads_as_empty() {
        let out = tool_output("/nonexistent/lsof", &[], Duration::from_secs(1), 10);
        assert_eq!(out.as_deref(), Some(""));
    }
}
