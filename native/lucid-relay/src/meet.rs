// lucid-relay meet (ADR-0540 phase C): a drop-in for the Meeting Hub rendezvous relay `relay/meet_relay.py`. The
// same `--config relay.json` (same fields, defaults and refusals), the same `state_dir` (state.json written as
// json.dumps writes it, crl.pem with its root and signer parts, releases.json, link-reports.log), mutual TLS that
// requires a client certificate from the Meet CA and checks the CRL bundle, the identity read from the client
// certificate (CN, email SAN, device id URI, OU label), every route with the same status codes, JSON fields, error
// strings, limits and timeouts, the signer hand-off over mutual TLS, the Admin Console's routes and the same log lines
// (`%(asctime)s %(levelname)s %(message)s` on stderr). One thread per connection and one lock for all state, as the
// Python relay (ThreadingHTTPServer, Hub.cond), so a long-poll holds its connection exactly as there.
//
//   lucid-relay meet --config /etc/lucid-meet/relay.json [--verbose]

use crate::meet_console::{Console, LinkStats, LogRing};
use crate::meet_hub::{pc, Hub};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_tls::{tls_config, RefusalLog, SignerClient};
use crate::meet_x509::{der_to_pem, Cert};
use parking_lot::{Mutex, RwLock};
use rustls::ServerConfig;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub const POLL_WAIT: f64 = 25.0;
pub const BODY_MAX: usize = 64 * 1024;
pub const TEXT_MAX: usize = 4000;
pub const CAPTIONS_LIMIT_MAX: i64 = 500;
pub const LABEL_MAX: usize = 64;
pub const REASON_MAX: usize = 500;
pub const FINISH_SETUP: &str = "finish setting up this device first";
pub const DEVICE_URI_PREFIX: &str = "urn:lucid-meet:device:";
pub const SEED_URI_PREFIX: &str = "urn:lucid-meet:enroll:";
pub const CONSOLE_URI: &str = "urn:lucid-meet:console";
/// SAN URI of a bridge connector's certificate (contract BR-1): the /v1/bridge/c/* routes only, never a person.
pub const CONNECTOR_URI: &str = "urn:lucid-meet:connector";
/// AC-2b-D 8.4 (R2-L10): SAN URI of a relay's signer client certificate (`meet_pki.issue_relay_client`): Identity
/// kind `relay`, never a person on the main or guest ports.
pub const RELAY_URI: &str = "urn:lucid-meet:relay";
/// AC-2b-D 8.4 (R2-L10): what a relay or signer client certificate is told on every person route.
pub const RELAY_NOT_PERSON: &str = "relay certificates are not people";
pub const LEGACY_PREFIX: &str = "legacy-";
pub const CLIENT_FIELD_MAX: usize = 40;
pub const GATED_APPS: [&str; 3] = ["hub", "ios", "android"];
pub const UNGATED_APPS: [&str; 2] = ["bot", "console"];
pub const VERSION_EXEMPT: [&str; 2] = ["console@meet.emertins.com", "testbot@emertins.com"];
pub const SERVER_VERSION: &str = "LucidMeetRelay/5";
const IDLE_TIMEOUT: f64 = POLL_WAIT + 35.0;
/// The routes that wait up to POLL_WAIT by design (left out of SC-1 3.1 `req_p95_ms`).
const LONG_POLLS: [&str; 3] = ["/v1/inbox", "/v1/events", "/v1/lobby/wait"];
/// Pending connections the Meet listener queues. Every app request opens a fresh mutual-TLS connection, so bursts are
/// normal; std's 128 overflowed (4714 listen overflows at 1000 simulated people on 8 vCPUs). The kernel caps it at
/// net.core.somaxconn (4096 on current Linux).
const LISTEN_BACKLOG: i32 = 4096;

/// SC-1a: the default and the bounds of relay.json `max_connections` (each open connection is a thread). 20,000 holds
/// 10,000 people with their inbox long-polls, the long-polls of a call for a third of them and the requests in
/// flight (docs/sizing-sc1a.md).
pub const MAX_CONNECTIONS: usize = 20_000;
pub const MAX_CONNECTIONS_MIN: usize = 64;
pub const MAX_CONNECTIONS_MAX: usize = 1_000_000;
/// Descriptors kept for everything that is not a Meet connection (state, logs, the other ports, outbound calls).
const FDS_KEPT: u64 = 1024;
/// What a connection over the limit is told, and when to try again (seconds).
pub const BUSY_WORDS: &str = "the relay is at its connection limit; try again shortly";
const BUSY_RETRY_S: u32 = 2;
/// Connections over the limit wait here for a refusal thread; more than this are closed at once.
const REFUSE_QUEUE: usize = 256;
const REFUSE_THREADS: usize = 2;

#[path = "meet_workers.rs"]
pub(crate) mod workers;

pub(crate) fn begin_request() -> Option<workers::Active<'static>> {
    workers::REQUESTS.enter()
}

/// How long a refused connection may take for its handshake and request.
const REFUSE_TIMEOUT: Duration = Duration::from_secs(3);

/// The limit in force: relay.json's `max_connections`, and below the open-file limit (`open_files`, None where there
/// is none to read) with FDS_KEPT left for the rest.
pub fn connection_cap(max_connections: usize, open_files: Option<u64>) -> usize {
    match open_files {
        Some(n) => max_connections.min(n.saturating_sub(FDS_KEPT).max(MAX_CONNECTIONS_MIN as u64) as usize),
        None => max_connections,
    }
}

/// SC-1a: the Meet port's open connections against their limit. A connection holds a `ConnSlot` for its life.
pub struct ConnGate {
    open: std::sync::atomic::AtomicUsize,
    max: usize,
}

pub struct ConnSlot(Arc<ConnGate>);

impl Drop for ConnSlot {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::AcqRel);
    }
}

impl ConnGate {
    pub fn new(max: usize) -> Arc<ConnGate> {
        Arc::new(ConnGate { open: std::sync::atomic::AtomicUsize::new(0), max })
    }

    /// A slot while fewer than `max` are open, else None (the connection is refused).
    pub fn enter(self: &Arc<Self>) -> Option<ConnSlot> {
        if self.open.fetch_add(1, Ordering::AcqRel) >= self.max {
            self.open.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(ConnSlot(self.clone()))
    }

    pub fn open(&self) -> usize {
        self.open.load(Ordering::Acquire)
    }
}

/// A connection over the limit: the TLS handshake, its request head read, then 503 `BUSY_WORDS` with Retry-After and
/// the connection closed, all within REFUSE_TIMEOUT; an app tells "busy, try again" from a relay that is down.
fn refuse_conn(cfg: Arc<rustls::ServerConfig>, mut tcp: TcpStream) {
    let _ = tcp.set_read_timeout(Some(REFUSE_TIMEOUT));
    let _ = tcp.set_write_timeout(Some(REFUSE_TIMEOUT));
    let Ok(mut conn) = rustls::ServerConnection::new(cfg) else { return };
    let deadline = std::time::Instant::now() + REFUSE_TIMEOUT;
    while conn.is_handshaking() {
        if std::time::Instant::now() > deadline || conn.complete_io(&mut tcp).is_err() {
            return;
        }
    }
    let mut reader = BufReader::new(Tls::new(conn, tcp));
    if !matches!(read_head(&mut reader), Ok(Some(_))) {
        return;
    }
    let body = pj::dumps(&Value::Object(obj([("error", Value::from(BUSY_WORDS))])));
    let tls = reader.get_mut();
    let _ = write_response(tls, 503, "application/json", body.as_bytes(), &format!("Retry-After: {BUSY_RETRY_S}\r\nConnection: close\r\n"));
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

/// The refusal threads: connections over the limit queue for them (at most REFUSE_QUEUE; a full queue closes the
/// connection at once, so refusing never takes more than REFUSE_THREADS threads).
fn refusers(relay: &Arc<Relay>) -> std::sync::mpsc::SyncSender<TcpStream> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<TcpStream>(REFUSE_QUEUE);
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..REFUSE_THREADS {
        let (rx, relay) = (rx.clone(), relay.clone());
        std::thread::Builder::new().name("relay-refuse".into()).spawn(move || loop {
            let next = rx.lock().recv();
            let Ok(tcp) = next else { return };
            let cfg = relay.tls.read().clone();
            refuse_conn(cfg, tcp);
        }).unwrap_or_else(|e| die(&format!("cannot start refusal worker: {e}")));
    }
    tx
}

/// The Meet listener: as `TcpListener::bind` (SO_REUSEADDR on Unix, first resolved address), with `LISTEN_BACKLOG`.
fn meet_listener(host: &str, port: u16) -> std::io::Result<TcpListener> {
    use std::net::ToSocketAddrs;
    let addr = (host, port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "the host resolves to no address"))?;
    let socket = socket2::Socket::new(socket2::Domain::for_address(addr), socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.bind(&addr.into())?;
    socket.listen(LISTEN_BACKLOG)?;
    Ok(socket.into())
}

/// Raise the open-file soft limit to the hard limit; `(before, now)`. Each open connection is a descriptor and every
/// person keeps an inbox long-poll open (two in a call): systemd's default soft limit of 1024 capped a relay near 500 to
/// 1000 people. macOS refuses an unlimited soft limit, so there it settles for 65536.
#[cfg(unix)]
fn raise_open_files() -> Option<(u64, u64)> {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit and setrlimit only read and write the struct passed by pointer.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return None;
        }
        let before = lim.rlim_cur as u64;
        if lim.rlim_cur >= lim.rlim_max {
            return Some((before, before));
        }
        for want in [lim.rlim_max, lim.rlim_max.min(65536)] {
            let next = libc::rlimit { rlim_cur: want, rlim_max: lim.rlim_max };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &next) == 0 {
                return Some((before, want as u64));
            }
        }
        Some((before, before))
    }
}

#[cfg(not(unix))]
fn raise_open_files() -> Option<(u64, u64)> {
    None
}

const LINK_REPORTS_FILE: &str = "link-reports.log";
const LINK_REPORTS_BYTES: u64 = 5 * 1024 * 1024;
const LINK_REPORTS_KEEP: u32 = 4;

// ── logging ──────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug = 10,
    Info = 20,
    Warning = 30,
    Error = 40,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warning => "WARNING",
            Level::Error => "ERROR",
        }
    }
}

static VERBOSE: AtomicBool = AtomicBool::new(false);
static RING: OnceLock<Arc<LogRing>> = OnceLock::new();
static LINK_REPORTS: OnceLock<Mutex<PathBuf>> = OnceLock::new();

/// logging's asctime: `2026-11-09 12:00:00,123` (UTC).
pub fn asctime(t: f64) -> String {
    let secs = t.floor() as i64;
    let ms = ((t - t.floor()) * 1000.0) as i64;
    let (y, m, d) = pj::civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02},{ms:03}", s / 3600, s / 60 % 60, s % 60)
}

pub fn log(level: Level, msg: &str) {
    if level < Level::Info && !VERBOSE.load(Ordering::Relaxed) {
        return;
    }
    let t = pj::now();
    let line = format!("{} {} {msg}\n", asctime(t), level.name());
    let _ = std::io::stderr().lock().write_all(line.as_bytes());
    if level >= Level::Info {
        if let Some(ring) = RING.get() {
            ring.emit(t, level, msg);
        }
    }
}

pub fn log_debug(msg: &str) {
    log(Level::Debug, msg)
}
pub fn log_info(msg: &str) {
    log(Level::Info, msg)
}
pub fn log_warn(msg: &str) {
    log(Level::Warning, msg)
}
pub fn log_error(msg: &str) {
    log(Level::Error, msg)
}

/// One line of state_dir/link-reports.log (`%(asctime)s %(message)s`, rotated at LINK_REPORTS_BYTES, keeping
/// LINK_REPORTS_KEEP old files), when the relay has a state folder.
pub fn link_report(msg: &str) -> bool {
    let Some(file) = LINK_REPORTS.get() else { return false };
    let path = file.lock();
    let line = format!("{} {msg}\n", asctime(pj::now()));
    let size = std::fs::metadata(&*path).map(|m| m.len()).unwrap_or(0);
    if size > 0 && size + line.len() as u64 >= LINK_REPORTS_BYTES {
        let name = |i: u32| PathBuf::from(format!("{}.{i}", path.display()));
        let _ = std::fs::remove_file(name(LINK_REPORTS_KEEP));
        for i in (1..LINK_REPORTS_KEEP).rev() {
            let _ = std::fs::rename(name(i), name(i + 1));
        }
        let _ = std::fs::rename(&*path, name(1));
    }
    if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(&*path) {
        let _ = fh.write_all(line.as_bytes());
    }
    true
}

pub fn link_reports_on() -> bool {
    LINK_REPORTS.get().is_some()
}

// ── errors ───────────────────────────────────────────────────────────────────────────────────────────────────

/// The exceptions the Python handlers raise, by the status Handler._run gives them.
#[derive(Debug, Clone)]
pub enum E {
    /// PermissionError: 403 (the connection closes after the answer).
    Forbidden(String),
    /// Conflict: 409 (the connection closes).
    Conflict(String),
    /// A Conflict with `info` (a stale prefs `rev`): 409 with the info merged in after `error`.
    ConflictInfo(String, Obj),
    /// NotFound: 404.
    NotFound(String),
    /// Unavailable: 501.
    Unavailable(String),
    /// LookupError: 410.
    Gone(String),
    /// ValueError, TypeError: 400.
    Bad(String),
    /// UpdateRequired: 426 with its info.
    Update(Obj),
    /// A refusal with a status of its own (_FilesRefused: 411, 413, 507); `close`: the request body was left unread.
    Status(u16, String, bool),
    /// A PermissionError with `info` (_GuestsWait: a join the lobby holds): 403 with the info merged in.
    Held(String, Obj),
    /// _GuestsBusy: 429 on the guest port, with Retry-After seconds.
    Busy(String, u64),
    /// A refusal with a status and a contract `code` (API-1): `{"ok": false, "code", "error"}`.
    Coded(u16, &'static str, String),
    /// A refusal with a status and its exact JSON body, sent unchanged (AI-1 revision 6 R6.5's sealed path answers).
    Body(u16, Obj),
    /// A `Coded` refusal with more keys after `error` (SC-1c 10.2: a 503 `sfu_down` naming the call's `fallback`).
    CodedInfo(u16, &'static str, String, Obj),
    /// The client went away while its body was read: nobody to answer.
    ClientGone,
    /// Anything else: 500 (logged).
    Internal(String),
}

impl E {
    pub fn message(&self) -> String {
        match self {
            E::Forbidden(m) | E::Conflict(m) | E::NotFound(m) | E::Unavailable(m) | E::Gone(m) | E::Bad(m) | E::Internal(m) | E::Status(_, m, _) | E::Held(m, _) | E::ConflictInfo(m, _) | E::Busy(m, _) | E::Coded(_, _, m) | E::CodedInfo(_, _, m, _) => m.clone(),
            E::Update(info) => update_message(info),
            E::Body(_, body) => pj::s(body, "error"),
            E::ClientGone => String::new(),
        }
    }
}

pub type R<T> = Result<T, E>;

pub fn bad<T>(m: impl Into<String>) -> R<T> {
    Err(E::Bad(m.into()))
}
pub fn forbidden<T>(m: impl Into<String>) -> R<T> {
    Err(E::Forbidden(m.into()))
}

// ── settings ─────────────────────────────────────────────────────────────────────────────────────────────────

/// relay.json (meet_relay.Settings): the same fields and defaults; unknown fields refuse to start.
#[derive(Clone, Debug)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub cert: String,
    pub key: String,
    pub client_ca: String,
    pub crl: String,
    pub turn_secret_file: String,
    pub turn_host: String,
    pub turn_host_public: String,
    pub turn_ttl: i64,
    pub stun_urls: Vec<String>,
    pub state_dir: String,
    pub admins: Vec<String>,
    pub history_hours: f64,
    pub mail_days: f64,
    /// SC-1a: the most connections the Meet port holds at once (each is one thread; every person keeps a long-poll
    /// open, two in a call). More are answered 503 with Retry-After (`ConnGate`).
    pub max_connections: usize,
    /// Channel and group chat message retention.
    pub channel_days: f64,
    pub signer_url: String,
    pub signer_cert: String,
    pub signer_key: String,
    pub signer_ca: String,
    pub files_secret_file: String,
    pub files_base: String,
    /// AC-1 (contract 3.1): the Admin Console's own port (0 = off), the host name browsers reach it by, its publicly
    /// trusted certificate and key, the networks it answers (required when on, no default), the relay admin who
    /// signs in first (required until bootstrap), and the license file (2.4; "" = state_dir/license.lic).
    pub console_port: Value,
    pub console_public: String,
    pub console_cert: String,
    pub console_key: String,
    pub console_sources: Vec<String>,
    pub console_first_admin: String,
    /// AC-1 3.1 (R41-3): "high" for a government deployment, "standard", or "" (Standard); read only while the
    /// console is not bootstrapped.
    pub console_profile: String,
    /// AC-2a 2.2: run the console role in this process with its state in this folder ("" = off; never with
    /// console_port; refused under High).
    pub with_console: String,
    /// AC-2a 3.6: the HTTP CONNECT proxy the management channel dials through ("" = none).
    pub fleet_proxy: String,
    /// AC-2b-D 2.4, 6.3: true when the certificate, key, `client_ca`, root CRL and (with a certificate server) the
    /// signer client pair are managed through the Admin Console under `state_dir/pki/` (written by `--pki console`;
    /// never under High, 8.7).
    pub fleet_pki: bool,
    /// DOD-1 section 1: the government profile (must equal the root-signed signer policy's `government`).
    pub government: bool,
    pub license: String,
    pub files_power: Obj,
    pub min_client: Obj,
    pub version_exempt: Vec<String>,
    pub recording_enabled: bool,
    /// Explicit issuer-managed membership, keyed by the authenticated certificate principal: {id, label}.
    /// A relay address or email domain never establishes organization ownership. Admins change it at runtime
    /// (/v1/admin/organizations, kept in state.json over this).
    pub organizations: Obj,
    /// Wave 3, files kept in conversations: the largest file (MB) and every kept file together (GB) in
    /// state_dir/files.
    pub file_max_mb: i64,
    pub files_quota_gb: f64,
    /// Wave 3, lobby and guests: a second HTTPS port WITHOUT client certificates serving only the guest page (/g/)
    /// and the guest API (/g/v1/*); 0 = off (checked at start, as relay.json holds it). `guest_public` is the https
    /// origin guests open; guest_cert/guest_key a publicly trusted certificate for it ("" = the relay's own).
    pub guest_port: Value,
    pub guest_public: String,
    pub guest_cert: String,
    pub guest_key: String,
    /// Wave 3, large calls: the LiveKit media server ("" = none), its API key, the file holding its API secret, the
    /// size from which a scheduled meeting or conversation call uses it, and its cap (checked at start).
    pub sfu_url: String,
    pub sfu_api_key: String,
    pub sfu_secret_file: String,
    /// Optional PEM file of 1 to 8 CA certificates that may sign the media server's certificate ("" = none): trusted
    /// besides the public roots, or alone in the government profile (checked at start, handed to apps in grants).
    pub sfu_ca: String,
    pub sfu_threshold: Value,
    pub sfu_max: Value,
    /// SC-1b (contract SC-1 2.1 to 2.3): this relay's region ("" = "default"), each region's Redis that its media
    /// nodes join as one LiveKit cluster (`{region: {address} | {sentinel_master, sentinel_addresses}, password_file}`),
    /// how long a draining media node keeps its calls before they move (seconds), and the nodes port (0 = off) with the
    /// https address nodes reach it by. Checked at start (meet_nodes).
    pub region: String,
    pub media_pools: Obj,
    pub drain_max_s: f64,
    pub nodes_port: Value,
    pub nodes_public: String,
    /// SC-1d: `{tenant, client_id, token_file, attest_ca}` (null = none): the Azure identity the capacity controller
    /// resizes scale sets with (workload identity federation, no stored secret) and the IMDS signing chain automatic
    /// joins are checked against. Checked at start (meet_nodes, capacity_azure).
    pub azure: Value,
    /// SC-1f: `{role_arn, token_file, attest_ca, node_role}` (null = none): the AWS role the capacity controller resizes
    /// Auto Scaling groups with (AssumeRoleWithWebIdentity, no stored key), AWS's public certificates of the instance
    /// identity signature and the nodes' instance profile role, for automatic joins (capacity_aws).
    pub aws: Value,
    /// SC-1f: `{audience, service_account, token_file}` (null = none): the workload identity pool provider and the
    /// service account the capacity controller resizes managed instance groups as (no key file), also used for
    /// automatic joins (capacity_gcp).
    pub gcp: Value,
    /// PH-1 (docs/phone/contract.md section 2): phone numbers through LiveKit SIP, `{webhook_listen, webhook_from,
    /// lines, outbound_trunk, conference}` (null = off). Kept as relay.json holds it; meet_phone checks it at start.
    pub phone: Value,
    /// Bridges (contract BR-1): each organization's bridge policy {org id: policy} ("_none" for people with no
    /// organization). A missing org is off. Checked at start (meet_bridge); admins change it at runtime
    /// (/v1/admin/bridge, kept in state.json over this).
    pub bridge_policies: Obj,
    /// Chat encryption (contract CE-1 section 13): "default" or "required" (no bridgeable conversations, no bridge
    /// links, no call chat while a web guest is here), and whether a device may share message history with another
    /// device of the same person. Kept as relay.json holds them; meet_chat_e2ee checks them at start.
    pub chat_e2ee: Value,
    pub chat_history_share: Value,
    /// Parity wave A (contract PA-1 section 10): whether calls keep an attendance list for their organizers, and for
    /// how many days (0 keeps none).
    pub attendance: bool,
    pub attendance_days: i64,
    /// PA-1 section 11: the most custom emoji the relay keeps.
    pub emoji_max: i64,
    /// Parity wave B (contract PB-1 section 5): iPhone alert pushes through APNs, off by default.
    pub push: PushSettings,
    /// A T3/T4 deployment: push may not be on.
    pub enclave: bool,
    /// Parity wave C: in an enclave, the networks (CIDR) service certificates may connect from and the signer must
    /// resolve into ([] = not limited); and legal holds (PC-1 section 3), off unless set.
    pub enclave_networks: Vec<String>,
    pub legal_holds: bool,
    /// NT-1 section 3.1: false turns message previews off for everyone on this relay (no `env` or `wrap` in any push,
    /// hello's `notify_previews: false`).
    pub notify_previews: bool,
    /// AI-1 1.5: the organization size ("standard" or "enterprise") used while no license is installed ("": none,
    /// a big organization).
    pub license_edition: String,
    /// WA-1 web access (checked at start by meet_web_access): the SSO service's origin that verifies guests ("" =
    /// method none only), the operator's guest rules, the US government baseline and extra government domains, the
    /// captioner service's principal, the web port for members' browsers (0 = off) with its origin and certificate,
    /// and what the web page reads before a session (`web_sso_url`, `web_orgs`). Kept as relay.json holds them.
    pub guest_verify_url: Value,
    pub guest_rules: Value,
    pub gov_baseline: Value,
    pub gov_domains: Value,
    pub captioner_principal: Value,
    pub web_port: Value,
    pub web_public: Value,
    pub web_cert: String,
    pub web_key: String,
    pub web_sso_url: Value,
    pub web_orgs: Value,
    /// API-1 7.2: the API listener's `host:port` (None = off: the key absent or false; `true` = 0.0.0.0:9443).
    pub api_listen: Option<String>,
    /// MR-1 2.1: this relay as one node of a two-node cluster (None = a single relay as before).
    pub cluster: Option<crate::meet_cluster::ClusterSettings>,
}

/// relay.json `push`: `{enabled, team_id, key_id, key_file (the .p8, never logged), topic (the app's bundle id),
/// sandbox, voip, fcm}`. `voip`: calls ring CallKit iPhones through PushKit on `<topic>.voip` (NT-1 section 3.1).
/// The APNs keys and `fcm` are each optional: push runs with APNs, FCM or both.
#[derive(Clone, Debug, PartialEq)]
pub struct PushSettings {
    pub enabled: bool,
    pub team_id: String,
    pub key_id: String,
    pub key_file: String,
    pub topic: String,
    pub sandbox: bool,
    pub voip: bool,
    pub fcm: Option<FcmSettings>,
}

impl PushSettings {
    /// APNs is configured: team_id, key_id, key_file and topic are all set.
    pub fn apns(&self) -> bool {
        [&self.team_id, &self.key_id, &self.key_file, &self.topic].iter().all(|t| !t.is_empty())
    }
}

impl Default for PushSettings {
    fn default() -> PushSettings {
        PushSettings { enabled: false, team_id: String::new(), key_id: String::new(), key_file: String::new(), topic: String::new(), sandbox: true, voip: false, fcm: None }
    }
}

/// relay.json `push.fcm` (NT-1 revision "Android (FCM)"): `{project_id, credentials_file}`, the Firebase project and
/// its service account JSON (mode 600, never logged).
#[derive(Clone, Debug, PartialEq)]
pub struct FcmSettings {
    pub project_id: String,
    pub credentials_file: String,
}

const SETTINGS_FIELDS: [&str; 86] = [
    "max_connections", "region", "media_pools", "drain_max_s", "nodes_port", "nodes_public", "azure", "aws", "gcp",
    "guest_verify_url", "guest_rules", "gov_baseline", "gov_domains", "captioner_principal", "web_port", "web_public", "web_cert", "web_key", "web_sso_url", "web_orgs",
    "host", "port", "cert", "key", "client_ca", "crl", "turn_secret_file", "turn_host", "turn_host_public", "turn_ttl", "stun_urls", "state_dir", "admins", "history_hours", "mail_days", "channel_days", "signer_url", "signer_cert",
    "signer_key", "signer_ca", "files_secret_file", "files_base", "console_sources", "files_power", "min_client", "version_exempt", "recording_enabled", "organizations", "file_max_mb", "files_quota_gb", "guest_port",
    "guest_public", "guest_cert", "guest_key", "sfu_url", "sfu_api_key", "sfu_secret_file", "sfu_ca", "sfu_threshold", "sfu_max", "phone",
    "bridge_policies", "chat_e2ee", "chat_history_share", "attendance", "attendance_days", "emoji_max", "push", "enclave", "enclave_networks", "legal_holds", "notify_previews",
    "console_port", "console_public", "console_cert", "console_key", "console_first_admin", "console_profile", "license",
    "with_console", "fleet_proxy", "fleet_pki", "license_edition", "api_listen", "cluster", "government",
];

/// ORG_FIELD_MAX: characters of an organization id or label.
pub const ORG_FIELD_MAX: usize = 200;
pub const ORG_ENTRY: &str = "organization membership needs principal, id and label";

/// _org_entry: one organization membership {id, label} of a lower-case principal; Err (400) when it is not exactly
/// that.
pub fn org_entry(principal: &str, owner: &Value) -> R<Obj> {
    let field_ok = |v: Option<&Value>| matches!(v, Some(Value::String(t)) if !t.trim().is_empty() && t.chars().count() <= ORG_FIELD_MAX);
    let ok = !principal.is_empty() && principal == principal.to_lowercase() && owner.as_object().map(|o| o.len() == 2 && field_ok(o.get("id")) && field_ok(o.get("label"))).unwrap_or(false);
    if !ok {
        return bad(ORG_ENTRY);
    }
    Ok(obj([("id", owner["id"].clone()), ("label", owner["label"].clone())]))
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            host: "127.0.0.1".into(),
            port: 443,
            cert: "/etc/lucid-meet/relay.crt".into(),
            key: "/etc/lucid-meet/relay.key".into(),
            client_ca: "/etc/lucid-meet/ca.crt".into(),
            crl: String::new(),
            turn_secret_file: "/etc/lucid-meet/turn.secret".into(),
            turn_host: String::new(),
            turn_host_public: String::new(),
            turn_ttl: 12 * 3600,
            stun_urls: Vec::new(),
            state_dir: "/var/lib/lucid-meet".into(),
            admins: Vec::new(),
            history_hours: 168.0,
            mail_days: 30.0,
            max_connections: MAX_CONNECTIONS,
            channel_days: 365.0,
            signer_url: String::new(),
            signer_cert: String::new(),
            signer_key: String::new(),
            signer_ca: String::new(),
            files_secret_file: String::new(),
            files_base: String::new(),
            console_port: Value::from(0),
            console_public: String::new(),
            console_cert: String::new(),
            console_key: String::new(),
            console_sources: Vec::new(),
            console_first_admin: String::new(),
            console_profile: String::new(),
            with_console: String::new(),
            fleet_proxy: String::new(),
            fleet_pki: false,
            government: false,
            license: String::new(),
            files_power: Obj::new(),
            min_client: Obj::new(),
            version_exempt: VERSION_EXEMPT.iter().map(|s| s.to_string()).collect(),
            recording_enabled: true,
            organizations: Obj::new(),
            file_max_mb: 100,
            files_quota_gb: 20.0,
            guest_port: Value::from(0),
            guest_public: String::new(),
            guest_cert: String::new(),
            guest_key: String::new(),
            sfu_url: String::new(),
            sfu_api_key: String::new(),
            sfu_secret_file: String::new(),
            sfu_ca: String::new(),
            sfu_threshold: Value::from(9),
            sfu_max: Value::from(100),
            region: String::new(),
            media_pools: Obj::new(),
            drain_max_s: crate::meet_hub::nodes::DRAIN_MAX_DEFAULT,
            nodes_port: Value::from(0),
            nodes_public: String::new(),
            azure: Value::Null,
            aws: Value::Null,
            gcp: Value::Null,
            phone: Value::Null,
            bridge_policies: Obj::new(),
            chat_e2ee: Value::from("default"),
            chat_history_share: Value::Bool(true),
            attendance: true,
            attendance_days: 30,
            emoji_max: 500,
            push: PushSettings::default(),
            enclave: false,
            enclave_networks: Vec::new(),
            legal_holds: false,
            notify_previews: true,
            license_edition: String::new(),
            guest_verify_url: Value::from(""),
            guest_rules: Value::Array(Vec::new()),
            gov_baseline: Value::Bool(true),
            gov_domains: Value::Array(Vec::new()),
            captioner_principal: Value::from(""),
            web_port: Value::from(0),
            web_public: Value::from(""),
            web_cert: String::new(),
            web_key: String::new(),
            web_sso_url: Value::from(""),
            web_orgs: Value::Array(Vec::new()),
            api_listen: None,
            cluster: None,
        }
    }
}

/// Settings.__post_init__: the recording switch, the channel retention (a positive number of days) and each
/// organization membership {id, label} (1 to 200 characters, not blank) under a lower-case principal.
fn recording_settings(raw: &Obj, s: &mut Settings) -> Result<(), String> {
    match raw.get("recording_enabled") {
        None => {}
        Some(Value::Bool(b)) => s.recording_enabled = *b,
        Some(_) => return Err("recording_enabled must be true or false".into()),
    }
    if let Some(v) = raw.get("channel_days") {
        match pj::as_num(Some(v)) {
            Some(d) if d > 0.0 => s.channel_days = d,
            _ => return Err("channel_days must be a number of days".into()),
        }
    }
    let orgs = match raw.get("organizations") {
        None => return Ok(()),
        Some(Value::Object(o)) => o,
        Some(_) => return Err("organizations must map certificate principals to owners".into()),
    };
    for (principal, owner) in orgs {
        org_entry(principal, owner).map_err(|e| e.message())?;
    }
    s.organizations = orgs.clone();
    Ok(())
}

/// Parity wave A settings: `attendance` (true or false), `attendance_days` and `emoji_max` (whole numbers, 0 or
/// more).
fn parity_settings(raw: &Obj, s: &mut Settings) -> Result<(), String> {
    match raw.get("attendance") {
        None => {}
        Some(Value::Bool(b)) => s.attendance = *b,
        Some(_) => return Err("attendance must be true or false".into()),
    }
    for (key, slot) in [("attendance_days", &mut s.attendance_days), ("emoji_max", &mut s.emoji_max)] {
        if let Some(v) = raw.get(key) {
            match pj::as_int(Some(v)) {
                Some(n) if n >= 0 => *slot = n,
                _ => return Err(format!("{key} must be a whole number (0 or more)")),
            }
        }
    }
    Ok(())
}

/// Parity wave B settings (contract PB-1 section 5): `enclave` (true or false) and `push` (only its eight keys, the
/// switches true or false, `fcm` an object and the rest text; on, it needs team_id, key_id, key_file and topic for
/// APNs, `fcm` for Android, or both). Push never runs on an enclave relay (ADR-0174: never for T3/T4).
fn push_settings(raw: &Obj, s: &mut Settings) -> Result<(), String> {
    const SHAPE: &str = "push must be {enabled, team_id, key_id, key_file, topic, sandbox, voip, fcm}";
    match raw.get("notify_previews") {
        None => {}
        Some(Value::Bool(b)) => s.notify_previews = *b,
        Some(_) => return Err("notify_previews must be true or false".into()),
    }
    match raw.get("enclave") {
        None => {}
        Some(Value::Bool(b)) => s.enclave = *b,
        Some(_) => return Err("enclave must be true or false".into()),
    }
    // parity wave C: enclave_networks (only with enclave) and legal_holds
    s.enclave_networks = pc::networks(raw.get("enclave_networks"), s.enclave)?;
    match raw.get("legal_holds") {
        None => {}
        Some(Value::Bool(b)) => s.legal_holds = *b,
        Some(_) => return Err("legal_holds must be true or false".into()),
    }
    // AI-1 1.5: the organization size while no license is installed
    match raw.get("license_edition") {
        None => {}
        Some(Value::String(e)) if ["", "standard", "enterprise", "nonprofit"].contains(&e.as_str()) => s.license_edition = e.clone(),
        Some(_) => return Err("license_edition must be \"standard\", \"enterprise\", \"nonprofit\" or \"\"".into()),
    }
    if let Some(v) = raw.get("push") {
        let Value::Object(o) = v else { return Err(SHAPE.into()) };
        let p = &mut s.push;
        for (k, v) in o {
            match (k.as_str(), v) {
                ("enabled", Value::Bool(b)) => p.enabled = *b,
                ("sandbox", Value::Bool(b)) => p.sandbox = *b,
                ("voip", Value::Bool(b)) => p.voip = *b,
                ("team_id", Value::String(t)) => p.team_id = t.clone(),
                ("key_id", Value::String(t)) => p.key_id = t.clone(),
                ("key_file", Value::String(t)) => p.key_file = t.clone(),
                ("topic", Value::String(t)) => p.topic = t.clone(),
                ("fcm", v) => p.fcm = Some(fcm_settings(v)?),
                _ => return Err(SHAPE.into()),
            }
        }
        let apns_any = [&p.team_id, &p.key_id, &p.key_file, &p.topic].iter().any(|t| !t.is_empty());
        if p.enabled && !p.apns() && apns_any {
            return Err("push needs team_id, key_id, key_file and topic".into());
        }
        if p.enabled && !apns_any && p.fcm.is_none() {
            return Err("push needs team_id, key_id, key_file and topic (APNs), fcm (Android), or both".into());
        }
        if p.voip && p.topic.ends_with(".voip") {
            return Err("push.topic is the app's bundle id; the relay adds .voip for calls".into());
        }
    }
    if s.push.enabled && s.enclave {
        return Err("push cannot be enabled when enclave is true".into());
    }
    Ok(())
}

/// `push.fcm`: exactly `{project_id, credentials_file}`, both set; the project id as Firebase makes them (6 to 30
/// characters, a lower-case letter first, then lower-case letters, digits and hyphens).
fn fcm_settings(v: &Value) -> Result<FcmSettings, String> {
    const SHAPE: &str = "push.fcm must be {project_id, credentials_file}";
    let Value::Object(o) = v else { return Err(SHAPE.into()) };
    let text = |k: &str| match o.get(k) {
        Some(Value::String(t)) if !t.is_empty() => Ok(t.clone()),
        _ => Err(SHAPE.to_string()),
    };
    if o.len() != 2 {
        return Err(SHAPE.into());
    }
    let (project_id, credentials_file) = (text("project_id")?, text("credentials_file")?);
    let b = project_id.as_bytes();
    if !(6..=30).contains(&b.len()) || !b[0].is_ascii_lowercase() || !b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-') {
        return Err("push.fcm.project_id must be a Firebase project id (6 to 30 lower-case letters, digits and hyphens)".into());
    }
    Ok(FcmSettings { project_id, credentials_file })
}

impl Settings {
    pub fn load(path: &str) -> Result<Settings, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        let raw: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        let raw = raw.as_object().ok_or_else(|| format!("{path}: relay settings must be a JSON object"))?;
        if raw.contains_key("recording_organizations") {
            return Err("relay settings: recording_organizations is now called organizations; rename the key in relay.json".into());
        }
        let mut unknown: Vec<&String> = raw.keys().filter(|k| !SETTINGS_FIELDS.contains(&k.as_str())).collect();
        unknown.sort();
        if !unknown.is_empty() {
            return Err(format!("unknown relay settings: {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
        let mut s = Settings::default();
        let text = |k: &str, into: &mut String| -> Result<(), String> {
            match raw.get(k) {
                None => Ok(()),
                Some(Value::String(v)) => {
                    *into = v.clone();
                    Ok(())
                }
                Some(Value::Null) => {
                    *into = String::new();
                    Ok(())
                }
                Some(_) => Err(format!("relay settings: {k} must be text")),
            }
        };
        let list = |k: &str, into: &mut Vec<String>| -> Result<(), String> {
            match raw.get(k) {
                None => Ok(()),
                Some(Value::Array(a)) => {
                    *into = a.iter().map(pj::py_str).collect();
                    Ok(())
                }
                Some(_) => Err(format!("relay settings: {k} must be a list")),
            }
        };
        let number = |k: &str| -> Result<Option<f64>, String> {
            match raw.get(k) {
                None => Ok(None),
                Some(v) => pj::as_num(Some(v)).map(Some).ok_or_else(|| format!("relay settings: {k} must be a number")),
            }
        };
        text("host", &mut s.host)?;
        if let Some(p) = number("port")? {
            if !(0.0..=65535.0).contains(&p) {
                return Err("relay settings: port must be 0 to 65535".into());
            }
            s.port = p as u16;
        }
        text("cert", &mut s.cert)?;
        text("key", &mut s.key)?;
        text("client_ca", &mut s.client_ca)?;
        text("crl", &mut s.crl)?;
        text("turn_secret_file", &mut s.turn_secret_file)?;
        text("turn_host", &mut s.turn_host)?;
        text("turn_host_public", &mut s.turn_host_public)?;
        if let Some(t) = number("turn_ttl")? {
            s.turn_ttl = t as i64;
        }
        list("stun_urls", &mut s.stun_urls)?;
        text("state_dir", &mut s.state_dir)?;
        list("admins", &mut s.admins)?;
        if let Some(h) = number("history_hours")? {
            s.history_hours = h;
        }
        if let Some(d) = number("mail_days")? {
            s.mail_days = d;
        }
        if let Some(n) = number("max_connections")? {
            if n.fract() != 0.0 || !(MAX_CONNECTIONS_MIN as f64..=MAX_CONNECTIONS_MAX as f64).contains(&n) {
                return Err(format!("relay settings: max_connections must be a whole number from {MAX_CONNECTIONS_MIN} to {MAX_CONNECTIONS_MAX}"));
            }
            s.max_connections = n as usize;
        }
        text("signer_url", &mut s.signer_url)?;
        text("signer_cert", &mut s.signer_cert)?;
        text("signer_key", &mut s.signer_key)?;
        text("signer_ca", &mut s.signer_ca)?;
        text("files_secret_file", &mut s.files_secret_file)?;
        text("files_base", &mut s.files_base)?;
        list("console_sources", &mut s.console_sources)?;
        text("console_public", &mut s.console_public)?;
        text("console_cert", &mut s.console_cert)?;
        text("console_key", &mut s.console_key)?;
        text("console_first_admin", &mut s.console_first_admin)?;
        text("console_profile", &mut s.console_profile)?;
        if !s.console_profile.trim().is_empty() && crate::console_settings::Profile::parse(s.console_profile.trim()).is_none() {
            return Err("relay settings: console_profile must be standard or high".into());
        }
        text("license", &mut s.license)?;
        if let Some(v) = raw.get("console_port") {
            s.console_port = v.clone();
        }
        text("with_console", &mut s.with_console)?;
        text("fleet_proxy", &mut s.fleet_proxy)?;
        match raw.get("fleet_pki") {
            None | Some(Value::Null) => {}
            Some(Value::Bool(b)) => s.fleet_pki = *b,
            Some(_) => return Err("relay settings: fleet_pki must be true or false".into()),
        }
        match raw.get("government") {
            None | Some(Value::Null) => {}
            Some(Value::Bool(b)) => s.government = *b,
            Some(_) => return Err("relay settings: government must be true or false".into()),
        }
        match raw.get("files_power") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => s.files_power = o.clone(),
            Some(_) => return Err("relay settings: files_power must be an object".into()),
        }
        s.min_client = minimum(raw.get("min_client"), "min_client").map_err(|e| format!("relay settings: {e}"))?;
        match raw.get("version_exempt") {
            None => {}
            Some(Value::Array(a)) if a.iter().all(Value::is_string) => s.version_exempt = a.iter().map(pj::py_str).collect(),
            Some(_) => return Err("relay settings: version_exempt must be a list of email addresses".into()),
        }
        recording_settings(raw, &mut s)?;
        text("guest_public", &mut s.guest_public)?;
        text("guest_cert", &mut s.guest_cert)?;
        text("guest_key", &mut s.guest_key)?;
        text("sfu_url", &mut s.sfu_url)?;
        text("sfu_api_key", &mut s.sfu_api_key)?;
        text("sfu_secret_file", &mut s.sfu_secret_file)?;
        text("sfu_ca", &mut s.sfu_ca)?;
        // SC-1b: the region, its pools and the nodes port (their contents checked at start by meet_nodes)
        text("region", &mut s.region)?;
        text("nodes_public", &mut s.nodes_public)?;
        match raw.get("media_pools") {
            None | Some(Value::Null) => {}
            Some(Value::Object(o)) => s.media_pools = o.clone(),
            Some(_) => return Err("relay settings: media_pools must map region names to their Redis".into()),
        }
        if let Some(d) = number("drain_max_s")? {
            s.drain_max_s = d;
        }
        if let Some(v) = raw.get("nodes_port") {
            s.nodes_port = v.clone();
        }
        for (k, slot) in [("azure", &mut s.azure), ("aws", &mut s.aws), ("gcp", &mut s.gcp)] {
            if let Some(v) = raw.get(k) {
                *slot = v.clone();
            }
        }
        for (k, slot) in [("guest_port", &mut s.guest_port), ("sfu_threshold", &mut s.sfu_threshold), ("sfu_max", &mut s.sfu_max), ("phone", &mut s.phone), ("chat_e2ee", &mut s.chat_e2ee), ("chat_history_share", &mut s.chat_history_share)] {
            if let Some(v) = raw.get(k) {
                *slot = v.clone();
            }
        }
        // _bridge_configure checks each policy at start
        match raw.get("bridge_policies") {
            None => {}
            Some(Value::Object(o)) => s.bridge_policies = o.clone(),
            Some(_) => return Err("relay settings: bridge_policies must map organization ids to policies".into()),
        }
        // _files_configure
        if let Some(v) = raw.get("file_max_mb") {
            match pj::as_int(Some(v)) {
                Some(mb) if (1..=4096).contains(&mb) => s.file_max_mb = mb,
                _ => return Err("relay settings: file_max_mb must be a whole number of megabytes from 1 to 4096".into()),
            }
        }
        if let Some(v) = raw.get("files_quota_gb") {
            match pj::as_num(Some(v)) {
                Some(gb) if gb > 0.0 => s.files_quota_gb = gb,
                _ => return Err("relay settings: files_quota_gb must be a number of gigabytes".into()),
            }
        }
        parity_settings(raw, &mut s)?;
        push_settings(raw, &mut s)?;
        text("web_cert", &mut s.web_cert)?;
        text("web_key", &mut s.web_key)?;
        for (k, slot) in [
            ("guest_verify_url", &mut s.guest_verify_url),
            ("guest_rules", &mut s.guest_rules),
            ("gov_baseline", &mut s.gov_baseline),
            ("gov_domains", &mut s.gov_domains),
            ("captioner_principal", &mut s.captioner_principal),
            ("web_port", &mut s.web_port),
            ("web_public", &mut s.web_public),
            ("web_sso_url", &mut s.web_sso_url),
            ("web_orgs", &mut s.web_orgs),
        ] {
            if let Some(v) = raw.get(k) {
                *slot = v.clone();
            }
        }
        s.api_listen = crate::api_listener::listen_setting(raw.get("api_listen")).map_err(|e| format!("relay settings: {e}"))?;
        if let Some(v) = raw.get("cluster") {
            s.cluster = Some(crate::meet_cluster::parse(v)?);
            // the role, the replica and the moved-aside state all live in the state folder
            if s.state_dir.trim().is_empty() {
                return Err("relay settings: cluster needs state_dir".into());
            }
        }
        Ok(s)
    }
}

// ── identity ─────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub principal: String,
    pub name: String,
    pub serial: String,
    pub device: String,
    pub device_label: String,
    pub seed: bool,
    pub seed_token: String,
    pub cert_pem: String,
    /// The certificates the client presented after its leaf in its mTLS handshake, as concatenated PEM in presented
    /// order (chain_pem_of: at most CHAIN_CERTS_MAX and CHAIN_PEM_MAX, else ""). Live only.
    pub chain_pem: String,
    /// A web guest (wave 3): `guest-<16 hex>@guest.invalid`, never in the directory or presence.
    pub guest: bool,
    /// A bridge connector (SAN URI urn:lucid-meet:connector): the /v1/bridge/c/* routes only, no session; never a
    /// person.
    pub connector: bool,
    /// Parity wave C: the certificate's kind ("person", "app", "archive", "sso", "connector"), only ever from its SAN
    /// URIs, and its org URIs (an app or archive has one). AC-1: "console" is never a certificate's kind; it is the
    /// Admin Console acting for a relay admin in process (Identity::console_admin): a principal, no device, no
    /// serial, not a guest, not a seed.
    pub kind: String,
    pub orgs: Vec<String>,
    /// AC-1 2.4 seats: the client certificate's validity (seconds; 0 when not from a certificate), kept on the
    /// device record so the relay knows which devices hold a certificate that is not expired.
    pub not_before: i64,
    pub not_after: i64,
    /// API-1 3.2, 3.3: the certificate is past its `notAfter` and inside its org's grace, which ends at `grace_end`
    /// (seconds; 0 when not in grace).
    pub in_grace: bool,
    pub grace_end: i64,
}

/// AC-1 (contract 4.9, L9): the kind of the in-process Identity the Admin Console passes for a relay admin.
pub const CONSOLE_KIND: &str = "console";
/// AC-1 4.9: the in-process identity of `check_console_reader` (reads only).
pub const CONSOLE_READER_KIND: &str = "console-reader";
/// AC-1 4.9: what a device blocked by the Admin Console's admins is told.
pub const DEVICE_BLOCKED: &str = "this device is blocked on this relay by its admins";
/// A certificate with the retired console server's SAN URI never signs in (the /v1/console/* routes are gone).
pub const CONSOLE_RETIRED: &str = "this is the retired console's certificate; the relay no longer accepts it";

/// Web guests' principals: `guest-<16 hex>@guest.invalid` only.
pub const GUEST_DOMAIN: &str = "@guest.invalid";

impl Identity {
    /// An app, archive, SSO service or captioner (WA-1): never a person of the directory or presence.
    pub fn is_service(&self) -> bool {
        matches!(self.kind.as_str(), "app" | "archive" | "sso" | "captioner")
    }

    /// The Admin Console acting for a relay admin (never a certificate, never a person of presence).
    pub fn is_console(&self) -> bool {
        self.kind == CONSOLE_KIND || self.kind == CONSOLE_READER_KIND
    }

    /// The Admin Console reading for a user manager or admin (4.9 `check_console_reader`): like `console_admin`,
    /// passed to read functions only.
    pub fn console_reader(email: &str) -> Identity {
        Identity { kind: CONSOLE_READER_KIND.to_string(), ..Identity::console_admin(email) }
    }

    /// The Identity the Admin Console passes to the Hub functions for `principal` (I8): no device, serial, seed,
    /// guest or service kind, so nothing that branches on them can take it for a device.
    pub fn console_admin(principal: &str) -> Identity {
        Identity { principal: principal.trim().to_lowercase(), name: principal.trim().to_lowercase(), kind: CONSOLE_KIND.to_string(), ..Default::default() }
    }

    /// A device id of its own (not legacy, not in-process): one session and one seat.
    pub fn own_device(&self) -> bool {
        !self.device.is_empty() && !self.device.starts_with(LEGACY_PREFIX)
    }
}

/// The most certificates after the leaf a member row's `chain` carries, and its most bytes.
pub const CHAIN_CERTS_MAX: usize = 4;
pub const CHAIN_PEM_MAX: usize = 16 * 1024;

/// The PEM of the certificates a client presented after its leaf, concatenated in presented order; "" when none,
/// more than CHAIN_CERTS_MAX or longer than CHAIN_PEM_MAX. A self-issued certificate (a root some TLS stacks send
/// along) is left out: no member trusts another member's root.
pub fn chain_pem_of<'a>(certs: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut out = String::new();
    for (i, der) in certs.into_iter().enumerate() {
        if i >= CHAIN_CERTS_MAX {
            return String::new();
        }
        if crate::meet_x509::Cert::from_der(der).is_some_and(|c| c.subject == c.issuer) {
            continue;
        }
        out.push_str(&der_to_pem(der));
        if out.len() > CHAIN_PEM_MAX {
            return String::new();
        }
    }
    out
}

fn is_device_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// _uri_value: the 16 hex after `prefix` in the first URI that carries one, else "".
pub fn uri_value(uris: &[String], prefix: &str) -> String {
    uris.iter().find_map(|u| u.strip_prefix(prefix).filter(|v| is_device_id(v)).map(str::to_string)).unwrap_or_default()
}

/// API-1 3.2: what a request on a connection whose certificate is past its effective end hears.
pub const CERT_EXPIRED: &str = "the client certificate has expired";

/// API-1 3.3: `(in_grace, grace_end)` of a client certificate, re-judged on every request: rustls hands the verifier's
/// verdict to no connection, and a connection can outlive the grace (the map expires, a `grace_lower` arrives, or
/// time passes). Past `notAfter` and past the effective end it is refused as expired.
fn grace_of(cert: &Cert, source: Option<&crate::meet_tls::GraceSource>) -> R<(bool, i64)> {
    let now = pj::now() as i64;
    if now <= cert.not_after {
        return Ok((false, 0));
    }
    let end = crate::meet_tls::grace_end_with(source, cert, now);
    if now <= end {
        Ok((true, end))
    } else {
        forbidden(CERT_EXPIRED)
    }
}

/// identity_from_cert: CN and email SAN of the verified client certificate, the device from the SAN URI (label:
/// the first OU), a seed's token, or `legacy-` plus the serial's first 16 hex.
pub fn identity_from_cert(der: Option<&[u8]>) -> R<Identity> {
    identity_with_grace(der, crate::meet_tls::grace_source())
}

/// `identity_from_cert` judging expiry with this grace source.
fn identity_with_grace(der: Option<&[u8]>, source: Option<&crate::meet_tls::GraceSource>) -> R<Identity> {
    let Some(der) = der else { return forbidden("no client certificate") };
    let cert = Cert::from_der(der).ok_or_else(|| E::Forbidden("the client certificate has no name or no email".into()))?;
    let cn = cert.names.cns().last().cloned().unwrap_or_default();
    let ou = cert.names.ous().first().map(|o| pj::clip(o.trim(), LABEL_MAX)).unwrap_or_default();
    let uris = &cert.names.uris;
    // AC-2b-D 8.4 (R2-L10): a relay certificate (kind `relay`) is accepted nowhere on these ports
    if uris.iter().any(|u| u == RELAY_URI) {
        return forbidden(RELAY_NOT_PERSON);
    }
    let (kind, orgs) = pc::cert_kind(uris)?;
    if kind == CONSOLE_KIND {
        return forbidden(CONSOLE_RETIRED);
    }
    if kind == "sso" {
        // the SSO service has no email or device: it is named by its serial, sso routes only
        let name = if cn.is_empty() { "Lucid Meet SSO".to_string() } else { cn };
        let (in_grace, grace_end) = grace_of(&cert, source)?;
        return Ok(Identity {
            principal: format!("sso:{}", cert.serial),
            name: pj::clip(name.trim(), 80),
            serial: cert.serial.clone(),
            kind,
            orgs,
            not_before: cert.not_before,
            not_after: cert.not_after,
            in_grace,
            grace_end,
            ..Default::default()
        });
    }
    let emails = &cert.names.emails;
    if cn.is_empty() || emails.is_empty() {
        return forbidden("the client certificate has no name or no email");
    }
    if emails[0].trim().to_lowercase().ends_with(GUEST_DOMAIN) {
        // web guests own this domain (wave 3): a certificate may never pose as one
        return forbidden("addresses ending @guest.invalid belong to web guests");
    }
    let principal = emails[0].trim().to_lowercase();
    // an app's, an archive's or a captioner's (WA-1, named like an app) email is under apps.
    let service = match kind.as_str() {
        "app" | "captioner" => "app",
        "archive" => "archive",
        _ => "",
    };
    if pc::service_kind(&principal) != service {
        return forbidden(pc::APPS_EMAIL);
    }
    let mut who = Identity {
        principal,
        name: pj::clip(cn.trim(), 80),
        serial: cert.serial.clone(),
        connector: uris.iter().any(|u| u == CONNECTOR_URI),
        kind,
        orgs,
        not_before: cert.not_before,
        not_after: cert.not_after,
        ..Default::default()
    };
    (who.in_grace, who.grace_end) = grace_of(&cert, source)?;
    let token = uri_value(uris, SEED_URI_PREFIX);
    if !token.is_empty() {
        who.seed = true;
        who.seed_token = token;
        return Ok(who);
    }
    let device = uri_value(uris, DEVICE_URI_PREFIX);
    if !device.is_empty() {
        who.device = device;
        who.device_label = ou;
    } else if !who.serial.is_empty() {
        who.device = format!("{LEGACY_PREFIX}{}", pj::clip(&who.serial, 16));
    }
    Ok(who)
}

/// The SAN URIs of the client certificate (read from the certificate itself, so a service is confined even when
/// nothing else about it would be accepted); none without one.
pub fn cert_uris(der: Option<&[u8]>) -> Vec<String> {
    der.and_then(Cert::from_der).map(|c| c.names.uris).unwrap_or_default()
}

/// from_internet: a public internet address (ipaddress is_global), an IPv4-mapped address as its IPv4 address.
pub fn from_internet(address: &str) -> bool {
    let Ok(ip) = address.parse::<IpAddr>() else { return false };
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            let in_net = |net: [u8; 4], bits: u32| -> bool {
                let a = u32::from_be_bytes(o);
                let n = u32::from_be_bytes(net);
                let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
                a & mask == n & mask
            };
            if in_net([192, 0, 0, 9], 32) || in_net([192, 0, 0, 10], 32) {
                return true;
            }
            let private = [
                ([0, 0, 0, 0], 8),
                ([10, 0, 0, 0], 8),
                ([100, 64, 0, 0], 10),
                ([127, 0, 0, 0], 8),
                ([169, 254, 0, 0], 16),
                ([172, 16, 0, 0], 12),
                ([192, 0, 0, 0], 24),
                ([192, 0, 0, 170], 31),
                ([192, 0, 2, 0], 24),
                ([192, 168, 0, 0], 16),
                ([198, 18, 0, 0], 15),
                ([198, 51, 100, 0], 24),
                ([203, 0, 113, 0], 24),
                ([240, 0, 0, 0], 4),
                ([255, 255, 255, 255], 32),
            ];
            !private.iter().any(|(n, b)| in_net(*n, *b))
        }
        IpAddr::V6(v) => {
            let seg = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] == 0x2001 && seg[1] < 0x0200)
                || (seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0)
                || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 1)
                || (seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0xffff))
        }
    }
}

/// turn_credentials: coturn REST credentials (`use-auth-secret`), the public TURN name for an internet caller. SC-1b
/// (P27): then every TURN node of this relay's region's pool `pool` (serving ones only, least loaded first), each its
/// own entry with the same credentials (every node holds the relay's REST secret).
pub fn turn_credentials(s: &Settings, secret: &[u8], who: &Identity, client_address: &str, pool: &[String]) -> Obj {
    let expiry = pj::now().floor() as i64 + s.turn_ttl;
    let username = format!("{expiry}:{}", who.principal);
    let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let password = pj::b64(aws_lc_rs::hmac::sign(&key, username.as_bytes()).as_ref());
    let mut servers = Vec::new();
    if !s.stun_urls.is_empty() {
        servers.push(Value::Object(obj([("urls", Value::from(s.stun_urls.clone()))])));
    }
    let mut h = s.turn_host.clone();
    if !s.turn_host_public.is_empty() && from_internet(client_address) {
        h = s.turn_host_public.clone();
    }
    let mut hosts: Vec<&str> = Vec::with_capacity(pool.len() + 1);
    for host in std::iter::once(h.as_str()).chain(pool.iter().map(String::as_str)) {
        if !host.is_empty() && !hosts.iter().any(|x| x.eq_ignore_ascii_case(host)) {
            hosts.push(host);
        }
    }
    for h in hosts {
        servers.push(Value::Object(obj([
            ("urls", Value::from(vec![format!("turn:{h}:3478?transport=udp"), format!("turn:{h}:3478?transport=tcp"), format!("turns:{h}:5349?transport=tcp")])),
            ("username", Value::from(username.clone())),
            ("credential", Value::from(password.clone())),
        ])));
    }
    obj([("iceServers", Value::Array(servers)), ("expires", Value::from(expiry))])
}

// ── small checks shared by the routes ───────────────────────────────────────────────────────────────────────

pub fn principal(v: Option<&Value>) -> String {
    pj::str_or(v).trim().to_lowercase()
}

/// _serial: lower-case hex without leading zeros ("" when it is not hex).
pub fn serial(v: &str) -> String {
    let t = v.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    let t = t.replace('_', "");
    if t.is_empty() || !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    let lower = t.to_ascii_lowercase();
    let s = lower.trim_start_matches('0');
    if s.is_empty() { "0".into() } else { s.into() }
}

/// _serial of a JSON value (an int is written in hex, anything else read as hex).
pub fn serial_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) if !n.is_f64() => n.as_u64().map(|u| format!("{u:x}")).unwrap_or_default(),
        Some(Value::Bool(b)) => (*b as u8).to_string(),
        Some(other) => serial(&pj::py_str(other)),
        None => String::new(),
    }
}

pub fn room_name(v: Option<&Value>) -> R<String> {
    let room = pj::str_or(v).trim().to_lowercase();
    let b = room.as_bytes();
    let ok = !b.is_empty() && b.len() <= 40 && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-');
    if !ok {
        return bad("room names are 1 to 40 letters, digits or dashes");
    }
    Ok(room)
}

/// _text: a chat message, caption or direct message.
pub fn text(v: Option<&Value>, what: &str) -> R<String> {
    let t = pj::str_or(v).trim().to_string();
    if t.is_empty() {
        return bad("nothing to send");
    }
    if pj::char_len(&t) > TEXT_MAX {
        return bad(format!("{what} are limited to {TEXT_MAX} characters"));
    }
    Ok(t)
}

/// _number: float(value), finite.
pub fn number(v: Option<&Value>, what: &str) -> R<f64> {
    let out = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(*b as u8 as f64),
        Some(Value::String(s)) => py_float(s),
        _ => None,
    };
    match out {
        Some(x) if x.is_finite() => Ok(x),
        _ => bad(format!("{what} must be a number")),
    }
}

/// float(text) as Python reads it (surrounding white space, underscores between digits, inf and nan).
pub fn py_float(s: &str) -> Option<f64> {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    let bare = lower.trim_start_matches(['+', '-']);
    if matches!(bare, "inf" | "infinity" | "nan") {
        return Some(if bare == "nan" { f64::NAN } else if lower.starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if t.contains("__") || t.starts_with('_') || t.ends_with('_') {
        return None;
    }
    t.replace('_', "").parse::<f64>().ok().filter(|_| !t.is_empty())
}

/// int(text) as Python reads it; the ValueError text it raises.
pub fn py_int(s: &str) -> R<i64> {
    let t = s.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    let ok = !digits.is_empty() && !digits.starts_with('_') && !digits.ends_with('_') && !digits.contains("__") && digits.bytes().all(|c| c.is_ascii_digit() || c == b'_');
    if ok {
        if let Ok(n) = t.replace('_', "").parse::<i64>() {
            return Ok(n);
        }
    }
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    bad(format!("invalid literal for int() with base 10: {q}{s}{q}"))
}

/// _flag: an optional true/false field (absent or null: false).
pub fn flag(v: Option<&Value>, what: &str) -> R<bool> {
    match v {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => bad(format!("{what} must be true or false")),
    }
}

/// _weak: None when the app said nothing.
pub fn weak(v: Option<&Value>) -> R<Option<bool>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        _ => bad("weak must be true or false"),
    }
}

/// _label: a new device's label.
pub fn label(v: Option<&Value>) -> R<String> {
    let l = pj::squash(&pj::str_or(v));
    if l.is_empty() || pj::char_len(&l) > LABEL_MAX || !pj::printable(&l) {
        return bad(format!("name the new device (1 to {LABEL_MAX} characters)"));
    }
    Ok(l)
}

/// _reason: a refusal reason ("" when none was given).
pub fn reason(v: Option<&Value>) -> String {
    pj::clip(&pj::squash(&pj::str_or(v)), REASON_MAX)
}

/// _host: an own-network room's server, as an invitation carries it.
pub fn host(v: Option<&Value>) -> R<Option<Obj>> {
    let msg = "host must be {address, port, principal}";
    let h = match v {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(o)) => o,
        _ => return bad(msg),
    };
    let address = pj::str_or(h.get("address")).trim().to_string();
    let p = principal(h.get("principal"));
    let port = pj::as_int(h.get("port"));
    if address.is_empty() || pj::char_len(&address) > 255 || p.is_empty() || pj::char_len(&p) > 320 || !matches!(port, Some(n) if n > 0 && n < 65536) {
        return bad(msg);
    }
    Ok(Some(obj([("address", Value::from(address)), ("port", Value::from(port.unwrap_or(0))), ("principal", Value::from(p))])))
}

/// _client: the `{app, version, platform}` a join or hello names: short printable words, anything else dropped.
pub fn client(v: Option<&Value>) -> Obj {
    let mut out = Obj::new();
    let Some(Value::Object(o)) = v else { return out };
    for key in ["app", "version", "platform"] {
        let item = match o.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => pj::py_str(&Value::Number(n.clone())),
            _ => continue,
        };
        let t: String = pj::squash(&item).chars().filter(|c| c.is_ascii_alphanumeric() || " ._+()/-".contains(*c)).collect();
        if !t.is_empty() {
            out.insert(key.into(), Value::from(pj::clip(&t, CLIENT_FIELD_MAX)));
        }
    }
    out
}

/// version_key: the integers in a version, trailing zeros dropped; (0,) without digits.
pub fn version_key(v: &str) -> Vec<u128> {
    let mut parts: Vec<u128> = Vec::new();
    let mut cur = String::new();
    for c in v.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            parts.push(cur.parse().unwrap_or(u128::MAX));
            cur.clear();
        }
    }
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    if parts.is_empty() {
        vec![0]
    } else {
        parts
    }
}

fn version_like(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty() && b.len() <= 40 && b[0].is_ascii_digit() && b.iter().all(|c| c.is_ascii_alphanumeric() || b".+-".contains(c))
}

pub fn version_ok(t: &str) -> bool {
    version_like(t)
}

/// _minimum: `{hub, ios, android}` (each optional); {} when absent; Err names what is wrong.
pub fn minimum(entry: Option<&Value>, what: &str) -> Result<Obj, String> {
    let o = match entry {
        None | Some(Value::Null) => return Ok(Obj::new()),
        Some(Value::Object(o)) if o.is_empty() => return Ok(Obj::new()),
        Some(Value::Object(o)) => o,
        Some(_) => return Err(format!("{what} must be {{hub, ios, android}} versions, for example {{\"hub\": \"0.93.0\"}}")),
    };
    let mut out = Obj::new();
    for (app, value) in o {
        if !GATED_APPS.contains(&app.as_str()) {
            return Err(format!("{what} may only name hub, ios and android"));
        }
        if matches!(value, Value::Null) || value.as_str() == Some("") {
            continue;
        }
        let t = value.as_str().map(str::trim).unwrap_or("");
        if !version_like(t) {
            return Err(format!("{what}.{app} must look like 0.92.0"));
        }
        out.insert(app.clone(), Value::from(t));
    }
    Ok(out)
}

/// update_message: what an outdated app is told.
pub fn update_message(info: &Obj) -> String {
    let (m, c) = (pj::py_str(info.get("minimum").unwrap_or(&Value::Null)), pj::py_str(info.get("current").unwrap_or(&Value::Null)));
    if info.get("app").and_then(Value::as_str) == Some("ios") {
        return format!("Lucid Meet {m} or newer is required (this one is {c}). Update it in TestFlight.");
    }
    if info.get("app").and_then(Value::as_str) == Some("android") {
        return format!("Lucid Meet {m} or newer is required (this one is {c}). Update it from Google Play or your tester link.");
    }
    format!("Lucid Meeting Hub {m} or newer is required (this one is {c}). Update from the banner, or download it again from your invite email.")
}

/// _kv: a log line value: `-` when empty, quoted when it has spaces or quotes.
pub fn kv(v: &str) -> String {
    let t = pj::squash(v);
    if t.is_empty() {
        return "-".into();
    }
    if t.contains(' ') || t.contains('"') {
        pj::quote_text(&t)
    } else {
        t
    }
}

/// _kv of an optional JSON value.
pub fn kv_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "-".into(),
        Some(v) => kv(&pj::py_str(v)),
    }
}

pub fn key(principal: &str, device: &str) -> String {
    format!("{principal}|{device}")
}

// ── the relay server ─────────────────────────────────────────────────────────────────────────────────────────

pub struct Relay {
    pub settings: Settings,
    pub hub: Arc<Hub>,
    pub(crate) profile: Arc<pc::ProfileGate>,
    pub tls: RwLock<Arc<ServerConfig>>,
    pub files: Mutex<()>,
    pub refusals: RefusalLog,
    pub outdated_logged: Mutex<HashMap<String, f64>>,
    pub console: Console,
    pub turn_secret: Vec<u8>,
    pub last_fetch: Mutex<f64>,
    pub last_check: Mutex<f64>,
    /// Monotonic: when the signer CRL's age was last checked (PC-1).
    pub pc_last_crl_check: Mutex<f64>,
    /// AC-1: the Admin Console when `console_port` is set (contract 3.1); None when off.
    pub admin_console: OnceLock<Arc<crate::console::Console>>,
    /// AC-2a 5.7: the Lucid Admin Console link while enrolled (set once at start).
    pub fleet: OnceLock<crate::relay::FleetLink>,
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

fn usage(err: &str) -> ! {
    eprintln!("usage: lucid-relay meet [-h] --config CONFIG [--verbose]\nlucid-relay meet: error: {err}");
    std::process::exit(2);
}

/// `lucid-relay meet --config <relay.json> [--verbose]` (meet_relay.main and serve).
pub fn main(argv: &[String]) -> ! {
    // AC-1 3.2: the offline Admin Console commands, with the relay stopped
    if argv.first().map(String::as_str) == Some("console") {
        crate::console_meet::cli(&argv[1..]);
    }
    // AC-2a 5.7: `meet enroll <console URL> [...] --config <relay.json>` and `meet fleet <command> --config <relay.json>`
    if matches!(argv.first().map(String::as_str), Some("enroll" | "fleet")) {
        fleet_cli(argv);
    }
    // MR-1 2.5: `meet cluster status|promote|demote|handover --config <relay.json>`
    if argv.first().map(String::as_str) == Some("cluster") {
        crate::meet_cluster::cli(&argv[1..]);
    }
    let (mut config, mut verbose) = (None, false);
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == "-h" || a == "--help" {
            println!("usage: lucid-relay meet [-h] --config CONFIG [--verbose]\n\nLucid Meet relay: certificate-authenticated rendezvous for Meeting Hub calls.\n\noptions:\n  -h, --help       show this help message and exit\n  --config CONFIG  relay.json\n  --verbose");
            std::process::exit(0);
        } else if a == "--verbose" {
            verbose = true;
        } else if let Some(v) = a.strip_prefix("--config=") {
            config = Some(v.to_string());
        } else if a == "--config" {
            i += 1;
            config = Some(argv.get(i).cloned().unwrap_or_else(|| usage("argument --config: expected one argument")));
        } else {
            usage(&format!("unrecognized arguments: {a}"));
        }
        i += 1;
    }
    let config = config.unwrap_or_else(|| usage("the following arguments are required: --config"));
    VERBOSE.store(verbose, Ordering::Relaxed);
    let settings = Settings::load(&config).unwrap_or_else(|e| die(&e));
    serve(settings, &config)
}

/// `--config <relay.json>` (or `--config=`) out of `args`, and the rest in order.
pub(crate) fn split_config(args: &[String]) -> (Option<String>, Vec<String>) {
    let (mut config, mut rest, mut i) = (None, Vec::new(), 0);
    while i < args.len() {
        if let Some(v) = args[i].strip_prefix("--config=") {
            config = Some(v.to_string());
        } else if args[i] == "--config" {
            i += 1;
            config = args.get(i).cloned();
        } else {
            rest.push(args[i].clone());
        }
        i += 1;
    }
    (config, rest)
}

/// AC-2a 5.7: the Meeting Hub `enroll` and `fleet` commands on relay.json's state_dir. `enroll` holds `fleet.lock`
/// (it refuses while the relay runs); the `fleet` commands take it themselves where they must.
fn fleet_cli(argv: &[String]) -> ! {
    let (config, rest) = split_config(&argv[1..]);
    let config = config.unwrap_or_else(|| usage("the following arguments are required: --config"));
    // AC-2b-D 6.3 step 9: `meet enroll --deploy` writes relay.json when it is absent, so until then the state folder is
    // the default one
    let deploying = argv[0] == "enroll" && rest.iter().any(|a| a == "--deploy" || a.starts_with("--deploy="));
    let settings = match Settings::load(&config) {
        Ok(s) => s,
        Err(_) if deploying && !Path::new(&config).exists() => Settings::default(),
        Err(e) => die(&e),
    };
    if settings.state_dir.is_empty() {
        die("relay settings: state_dir is required to join a Lucid Admin Console");
    }
    let dir = PathBuf::from(&settings.state_dir);
    let product = crate::license::Product::Meet;
    // AC-2b-D 9.4: `meet fleet status --fingerprint` prints only the management fingerprint once enrolled (exit 0)
    if argv[0] == "fleet" && rest.first().map(String::as_str) == Some("status") && rest.iter().any(|a| a == "--fingerprint") {
        if let Some(fp) = crate::fleet_agent::status_fingerprint(&dir) {
            println!("{fp}");
        }
        std::process::exit(0);
    }
    if argv[0] == "enroll" {
        let lock = crate::server::fleet_lock(&dir).unwrap_or_else(|e| die(&e));
        let r = crate::fleet_agent::enroll_cli_with(product, &dir, Some(Path::new(&config)), &rest);
        drop(lock);
        match r {
            Ok(text) => {
                println!("{text}");
                std::process::exit(0)
            }
            Err(e) => die(&e),
        }
    }
    let code = crate::fleet_local::cli(product, &dir, &rest, &mut std::io::stdin().lock(), &mut std::io::stdout());
    std::process::exit(code)
}

/// AC-2a 2.2: the start checks of relay.json: `with_console` never with `console_port`, never under High; under High
/// the state folder's access (F18).
pub fn fleet_start_checks(s: &Settings) -> Result<(), String> {
    let with_console = !s.with_console.trim().is_empty();
    let console_on = pj::as_int(Some(&s.console_port)).is_some_and(|p| p != 0);
    if with_console && console_on {
        return Err(crate::server::CLI_WITH_CONSOLE_BOTH.into());
    }
    let high = s.console_profile.trim() == "high";
    let dir = (!s.state_dir.is_empty()).then(|| Path::new(&s.state_dir));
    crate::server::high_start_checks(dir, high, with_console)
}

/// AC-2a 2.1, 2.2, 5.7: at start, the console role when `with_console`, then `fleet.lock`, the headless console and
/// the agent when enrolled (or the local console is on), the participant sampler and the metrics source.
fn fleet_start(relay: &Arc<Relay>) -> Result<Option<crate::server::FleetOpened>, String> {
    let s = &relay.settings;
    let dir = (!s.state_dir.is_empty()).then(|| PathBuf::from(&s.state_dir));
    crate::meet_console::start_sampler(Arc::downgrade(relay))?;
    let weak = Arc::downgrade(relay);
    crate::fleet_probe::set_product_source(Box::new(move |_| weak.upgrade().map(|r| crate::meet_console::fleet_metrics(&r)).unwrap_or_default()));
    // SC-1 3.1: the region and its media and TURN nodes for the per-node capacity
    let weak = Arc::downgrade(relay);
    crate::fleet_probe::set_nodes_source(Box::new(move || weak.upgrade().map(|r| r.hub.capacity_region_nodes()).unwrap_or_default()));
    let Some(dir) = dir else { return Ok(None) };
    let logger = crate::console_meet::logger();
    // AC-2b-D 9.3, 8.7: the Meeting Hub fields and frames of the link (meetRoots, meetCrl, meetPki, meet-crl,
    // welcome.meetCaId, renewals)
    let fleet = Arc::new(MeetFleet::new(relay));
    {
        let mut all = MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|(d, _)| *d != dir);
        all.push((dir.clone(), fleet.clone()));
    }
    crate::fleet_agent::set_api_hooks(&dir, fleet.clone());
    crate::fleet_agent::set_meet_hooks(&dir, fleet);
    // API-1 12: the failover exporter (queues, `normal`/`failover` mode loop, this relay's spans and log events)
    crate::api_failover::start(&dir, Arc::new(MeetFailover { relay: Arc::downgrade(relay), dir: dir.clone() }), logger.clone())?;
    // API-1 9.3, 9.4: the relay's audit chains close summary minutes, write checkpoints and apply retention every 10 s
    // (with or without `api_listen`), once they are open
    let weak = Arc::downgrade(relay);
    let note = |n: &str| crate::console_meet::logger().security("api.audit.note", &crate::log::Fields::new().with("note", n), crate::log::Level::Warn);
    crate::api_resource::spawn_ticker("relay-api-audit", Box::new(move || weak.upgrade()?.api_audit()), Box::new(note))?;
    // API-1 revision 4 7.3: the relay's event chains (checkpoints, 35-day retention)
    let weak = Arc::downgrade(relay);
    crate::api_events::spawn_ticker("relay-api-events", Box::new(move || weak.upgrade()?.api_events()), Box::new(note))?;
    // API-1 revision 4 7.1: one owner of the durable call-event outbox, including the last local flush.
    let take = Arc::downgrade(&relay.hub);
    let weak = Arc::downgrade(relay);
    let pump = crate::api_event_outbox::Pump::start(
        &dir,
        move || take.upgrade().map(|hub| hub.api_take_events()).unwrap_or_default(),
        move |outbox| {
            let Some(r) = weak.upgrade() else { return Ok(0) };
            let Some(events) = r.api_events() else { return Ok(0) };
            let served = r.hub.api_hello_heads();
            outbox.deliver(|org, kind, data| {
                if served.get(org).is_none() {
                    crate::api_event_outbox::Delivery::Settled
                } else {
                    events.emit_queued(org, kind, data, pj::now() as i64)
                }
            })
        },
        |why, count| {
            let fields = crate::log::Fields::new().with("why", why).with("count", count);
            crate::console_meet::logger().security("api.events.failed", &fields, crate::log::Level::Error);
        },
    )?;
    *relay.hub.call_events.lock() = Some(pump);
    if !s.with_console.trim().is_empty() {
        let hosts: Vec<String> = [s.host.clone(), s.turn_host_public.clone(), s.console_public.clone(), s.guest_public.clone()].into_iter().filter(|h| !h.is_empty()).collect();
        crate::console_fleet::start_with_console(Path::new(s.with_console.trim()), crate::license::Product::Meet, &hosts, Some(&dir), logger.clone())?;
    }
    let local = relay.admin_console.get().cloned();
    let attach_to = Arc::downgrade(relay);
    let attach = move |c: &Arc<crate::console::Console>| {
        if let Some(r) = attach_to.upgrade() {
            crate::console_meet::attach_headless(&r, c);
        }
    };
    let opened = crate::server::fleet_open(crate::server::FleetOpen {
        product: crate::license::Product::Meet,
        state_dir: &dir,
        console: local.clone(),
        logger,
        proxy: (!s.fleet_proxy.trim().is_empty()).then(|| s.fleet_proxy.trim().to_string()),
        attach: &attach,
    })?;
    if let Some(agent) = &opened.agent {
        let book = local.or_else(|| opened.headless.clone()).ok_or("no console for the fleet link")?;
        let _ = relay.fleet.set(crate::server::fleet_link(agent.clone(), book, &dir));
    }
    Ok(Some(opened))
}

/// pc_enclave_start: PC-1 invariant 4 at start: in an enclave with `enclave_networks` the signer must resolve only
/// inside them (the relay does not start otherwise), and one line says what is refused.
fn pc_enclave_start(s: &Settings) {
    use std::net::ToSocketAddrs;
    if !s.enclave {
        return;
    }
    let nets = &s.enclave_networks;
    if !nets.is_empty() && !s.signer_url.is_empty() {
        let rest = s.signer_url.split_once("://").map(|(_, r)| r).unwrap_or(&s.signer_url);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let authority = authority.rsplit('@').next().unwrap_or_default();
        let host = match authority.strip_prefix('[') {
            Some(h) => h.split(']').next().unwrap_or_default(),
            None => authority.split(':').next().unwrap_or_default(),
        }
        .to_lowercase();
        let mut found: Vec<String> = match (host.as_str(), 0).to_socket_addrs() {
            Ok(addrs) => addrs.map(|a| a.ip().to_string()).collect(),
            Err(e) => die(&format!("enclave: the signer {host} cannot be resolved ({e})")),
        };
        found.sort();
        found.dedup();
        let outside: Vec<String> = found.into_iter().filter(|a| !pc::inside(a, nets)).collect();
        if !outside.is_empty() {
            die(&format!("enclave: the signer {host} resolves outside enclave_networks ({})", outside.join(", ")));
        }
    }
    let mut line = String::from("enclave: on; refused: bridges, bridgeable conversations, push");
    if !nets.is_empty() {
        line.push_str("; service connections limited to ");
        line.push_str(&nets.join(", "));
    }
    log_info(&line);
}

// ── AC-2b-D: the Meeting Hub side of the fleet link (9.3 frames, 8.4 renewal, 8.7 a console holding the CA) ─────

/// What the agent asks of this relay over the link (`fleet_agent::MeetHooks`), and the 8.7 state it keeps.
pub struct MeetFleet {
    relay: std::sync::Weak<Relay>,
    /// 8.7 (R2-M2, D6): this High relay's `client_ca` holds the CA the console says it holds (`welcome.meetCaId`):
    /// the console is read only (`fleet-ca-held` on every write frame).
    ca_held: AtomicBool,
    /// The console's origin while `ca_held` (the `<origin>` of `relay.fleet-ca-held`).
    origin: Mutex<String>,
    /// API-1 9.1: this relay's own audit chains, opened once it has a relay id and a vault.
    audit: Mutex<Option<Arc<crate::api_audit::ApiAudit>>>,
    /// API-1 revision 4 7.3: this relay's own event chains, opened as the audit chains are.
    events: Mutex<Option<Arc<crate::api_events::EventLog>>>,
}

/// The link of each running Meeting Hub relay by state folder (one per process; tests run several).
static MEET_FLEETS: std::sync::Mutex<Vec<(PathBuf, Arc<MeetFleet>)>> = std::sync::Mutex::new(Vec::new());

/// 13.1 `relay.fleet-ca-held`.
pub const RELAY_FLEET_CA_HELD: &str = "The Admin Console at <origin> holds the CA this High relay trusts, so it takes no changes from that console. Move this relay to a CA the console does not hold.";

impl MeetFleet {
    pub fn new(relay: &Arc<Relay>) -> MeetFleet {
        MeetFleet { relay: Arc::downgrade(relay), ca_held: AtomicBool::new(false), origin: Mutex::new(String::new()), audit: Mutex::new(None), events: Mutex::new(None) }
    }

    /// API-1 revision 4 7.3: the relay's own event chains (source = its fleet relay id), with the checkpoint and
    /// pseudonym keys its audit chains use, opened the first time they are asked for once the relay is enrolled.
    fn events(&self, r: &Relay) -> Option<Arc<crate::api_events::EventLog>> {
        let mut held = self.events.lock();
        if let Some(e) = held.as_ref() {
            return Some(e.clone());
        }
        let dir = Some(PathBuf::from(&r.settings.state_dir)).filter(|d| !d.as_os_str().is_empty())?;
        let map = crate::fleet_agent::load_link_json(&dir).ok().flatten()?;
        let relay_id = crate::fleet_agent::Link { map }.relay_id().to_string();
        if relay_id.is_empty() {
            return None;
        }
        let book = r.fleet.get().map(|f| f.book.clone()).or_else(|| r.admin_console.get().cloned())?;
        let vault: Arc<dyn crate::fleet_ca::VaultLock> = book;
        let signer = Arc::new(crate::api_checkpoint::RelayCheckpoints::new(&dir, vault.clone()));
        let keys = Arc::new(crate::api_checkpoint::RelayPseudonymKeys::new(&dir, vault));
        let events = Arc::new(crate::api_events::EventLog::open(Some(&dir), &relay_id, signer, keys, pj::now() as i64));
        *held = Some(events.clone());
        Some(events)
    }

    /// API-1 9.1: the relay's own audit chains (source = its fleet relay id), opened the first time they are asked for
    /// once the relay is enrolled (open completes uncommitted transactions and flushes the summary WAL); None before.
    fn audit(&self, r: &Relay) -> Option<Arc<crate::api_audit::ApiAudit>> {
        let mut held = self.audit.lock();
        if let Some(a) = held.as_ref() {
            return Some(a.clone());
        }
        let dir = Some(PathBuf::from(&r.settings.state_dir)).filter(|d| !d.as_os_str().is_empty())?;
        let map = crate::fleet_agent::load_link_json(&dir).ok().flatten()?;
        let relay_id = crate::fleet_agent::Link { map }.relay_id().to_string();
        if relay_id.is_empty() {
            return None;
        }
        let book = r.fleet.get().map(|f| f.book.clone()).or_else(|| r.admin_console.get().cloned())?;
        let vault: Arc<dyn crate::fleet_ca::VaultLock> = book;
        let signer = Arc::new(crate::api_checkpoint::RelayCheckpoints::new(&dir, vault.clone()));
        let keys = Arc::new(crate::api_checkpoint::RelayPseudonymKeys::new(&dir, vault));
        let audit = Arc::new(crate::api_audit::ApiAudit::open(Some(&dir), &relay_id, signer, keys, pj::now() as i64));
        *held = Some(audit.clone());
        Some(audit)
    }

    /// 8.7: whether this relay runs the High profile (its book, `console_profile`, or `profile.lock`).
    fn high(r: &Relay) -> bool {
        crate::console_settings::profile_locked() || r.settings.console_profile.trim() == "high" || r.fleet.get().is_some_and(|f| f.book.profile_high()) || r.admin_console.get().is_some_and(|c| c.profile_high())
    }

    /// 8.7: `welcome.meetCaId` on a High relay whose `client_ca` holds a self-signed certificate with that id makes the
    /// console read only and logs `fleet.ca-held` (security, error); any other `meetCaId` (or none) clears it.
    pub fn welcome_ca(&self, r: &Relay, meet_ca_id: Option<&str>) {
        let held = Self::high(r) && meet_ca_id.is_some_and(|id| crate::meet_tls::meet_root_ids(Path::new(&r.settings.client_ca)).iter().any(|m| m == id));
        let was = self.ca_held.swap(held, Ordering::SeqCst);
        if !held {
            self.origin.lock().clear();
            return;
        }
        let origin = r.fleet.get().and_then(|f| (f.managed_by)()).unwrap_or_default();
        *self.origin.lock() = origin.clone();
        if !was {
            let words = RELAY_FLEET_CA_HELD.replace("<origin>", &origin);
            let f = crate::log::Fields::new().with("origin", origin).with("caId", meet_ca_id.unwrap_or_default()).with("words", words);
            crate::console_meet::logger().security("fleet.ca-held", &f, crate::log::Level::Error);
        }
    }
}

impl crate::fleet_agent::MeetHooks for MeetFleet {
    fn meet_roots(&self) -> Vec<String> {
        self.relay.upgrade().map(|r| crate::meet_tls::meet_root_ids(Path::new(&r.settings.client_ca))).unwrap_or_default()
    }

    fn meet_crl(&self) -> Value {
        self.relay.upgrade().map(|r| crate::meet_tls::meet_crl_report(&r.settings)).unwrap_or(Value::Null)
    }

    fn meet_pki(&self) -> Value {
        self.relay.upgrade().map(|r| r.meet_pki_report()).unwrap_or(Value::Null)
    }

    fn health_facts(&self) -> serde_json::Map<String, Value> {
        let Some(r) = self.relay.upgrade() else { return serde_json::Map::new() };
        let mut m: serde_json::Map<String, Value> = r.hub.pc_health_fields().into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        m.insert("signerPolicy".into(), r.hub.pc_signer_policy_value());
        m
    }

    fn adopt_crl(&self, pem: &str) -> Result<(), String> {
        let _active = begin_request().ok_or("stopping")?;
        let r = self.relay.upgrade().ok_or("stopping")?;
        r.adopt_root_crl(pem.as_bytes()).map(|_| ())
    }

    fn welcome(&self, meet_ca_id: Option<&str>) {
        let Some(_active) = begin_request() else { return };
        if let Some(r) = self.relay.upgrade() {
            self.welcome_ca(&r, meet_ca_id);
        }
    }

    fn ca_held(&self) -> bool {
        self.ca_held.load(Ordering::SeqCst)
    }

    fn pki_switched(&self) {
        let Some(_active) = begin_request() else { return };
        if let Some(r) = self.relay.upgrade() {
            r.pki_switched();
        }
    }

    fn cluster(&self) -> Value {
        self.relay.upgrade().and_then(|r| r.hub.cluster().map(|c| c.status())).unwrap_or(Value::Null)
    }
}

/// API-1 revision 8 4.6: the application sessions, calendar blocks and out of office records of `org` clients that
/// are no longer live in the map pinned here (suspended, expired, deleted or without presence.write) stop counting.
/// Run after every pinned map and journal entry, and from the relay's upkeep (at start and every minute) so a
/// registration that simply runs out is caught too. The snapshot is taken and its lock released before the hub's
/// presence store is locked.
pub(crate) fn presence_retain(hub: &Hub, org: &str) {
    if let Some(store) = hub.api_org_snapshot(org) {
        let now = crate::codec::now_ms() / 1000;
        hub.presence_retain_clients(org, &|client: &str| crate::api_presence::writer_live(&store, org, client, now));
    }
}

/// API-1d 2.4: the API ops of the link on a Meeting Hub relay (behavior unchanged from the API part of `MeetHooks`).
impl crate::fleet_agent::ApiHooks for MeetFleet {
    fn api_heads(&self) -> Value {
        self.relay.upgrade().map(|r| r.hub.api_hello_heads()).unwrap_or_else(|| serde_json::json!({}))
    }

    fn api_request(&self, op: &str, body: &Value) -> Option<Result<Value, crate::fleet_wire::Refusal>> {
        let Some(_active) = begin_request() else {
            return Some(Err(crate::fleet_wire::Refusal::new(503, "unavailable", "relay stopping; try again shortly")));
        };
        // MR-1 2.4: a standby or fenced node takes no api map, journal entry, hold or export (it would diverge)
        let writes = matches!(op, "api-map" | "api-tighten" | "api-hold" | "api-export" | "api-export-cancel" | "api-presence-write");
        if let Some(Err((code, words))) = self.relay.upgrade().filter(|_| writes).map(|r| r.hub.cluster_writes()) {
            return Some(Err(crate::fleet_wire::Refusal::new(503, code, words)));
        }
        self.relay.upgrade().map(|r| match op {
            // API-1 revision 4 2.5, 5.1, 5.2
            "api-compliance-read" | "api-hold" | "api-hold-status" => crate::api_holds_relay::request(&r, op, body),
            // API-1 revision 4 2.5, 5.3
            "api-export" | "api-export-status" | "api-export-cancel" => crate::api_exports_relay::request(&r, op, body),
            // API-1 revision 4 13.1
            "api-directory-status" => crate::api_sso_status::request(&r, body),
            // API-1 revision 8 5: the hub's presence views and writes
            "api-presence" => crate::api_presence::ReadArgs::of(body).and_then(|a| r.hub.api_presence_read(&a.org, &a.people, a.after.as_deref(), a.limit)),
            "api-presence-write" => {
                let answer = crate::api_presence::WriteArgs::of(body).and_then(|a| {
                    // revision 8 4.6: a write the console let through before this relay applied the client's suspension
                    // (or saw its registration end) is judged against the map pinned here now, so it never outlives
                    // the cleanup; an org not served falls through to the hub's `org-not-served`
                    let now = crate::codec::now_ms() / 1000;
                    if r.hub.api_org_snapshot(&a.org).is_some_and(|store| !crate::api_presence::writer_live(&store, &a.org, &a.client_id, now)) {
                        return Err(crate::fleet_wire::Refusal::new(403, "suspended", "That client may not write presence for this organization."));
                    }
                    r.hub.api_presence_write(&a.org, &a.client_id, &a.client_name, &a.principal, &a.kind, &a.body)
                });
                // revision 8 7: the relay's families follow each write
                let (writes, sessions) = r.hub.presence_metrics();
                crate::api_catalog::counters::set_presence(writes, sessions);
                answer
            }
            _ => {
                let answer = r.hub.api_fleet_request(op, body);
                // 5.3.3: a new pin or an applied journal entry reaches the org's archive (the lock is released here)
                if answer.is_ok() && matches!(op, "api-map" | "api-tighten") {
                    let org = body.get("org").and_then(Value::as_str).unwrap_or_default();
                    crate::api_exports_relay::state_changed(&r, org);
                    presence_retain(&r.hub, org);
                }
                answer
            }
        })
    }

    /// API-1 revision 4 2.3 item 1: `archive_orgs` are the served orgs whose archive address this relay holds.
    fn api_features(&self) -> Value {
        crate::api_features::relay_answer(self.relay.upgrade().map(|r| crate::api_holds_relay::archive_orgs(&r)).unwrap_or_default())
    }

    fn api_audit(&self) -> Option<Arc<crate::api_audit::ApiAudit>> {
        let r = self.relay.upgrade()?;
        self.audit(&r)
    }

    fn api_events(&self) -> Option<Arc<crate::api_events::EventLog>> {
        let r = self.relay.upgrade()?;
        self.events(&r)
    }

    fn api_synced(&self, orgs: &[String]) {
        if let Some(r) = self.relay.upgrade() {
            r.hub.api_synced_clear(orgs);
        }
    }
}

/// API-1 12: what the relay's failover exporter (`api_failover`) reads of this relay.
struct MeetFailover {
    relay: std::sync::Weak<Relay>,
    dir: PathBuf,
}

impl crate::api_failover::RelaySide for MeetFailover {
    fn orgs(&self) -> Vec<String> {
        self.relay.upgrade().and_then(|r| r.hub.api_hello_heads().as_object().map(|o| o.keys().cloned().collect())).unwrap_or_default()
    }

    fn api_map(&self, org: &str) -> Option<(Value, Vec<crate::api_map::TightenEntry>)> {
        let store = self.relay.upgrade()?.hub.api_org_snapshot(org)?;
        let map = Value::Object(store.get(org, "")?.map().clone());
        Some((map, store.active(org).to_vec()))
    }

    fn edition(&self) -> Option<crate::api_map::Edition> {
        crate::api_map::Edition::of(self.relay.upgrade()?.hub.ai_edition().as_deref())
    }

    fn relay_id(&self) -> Option<String> {
        let map = crate::fleet_agent::load_link_json(&self.dir).ok().flatten()?;
        Some(crate::fleet_agent::Link { map }.relay_id().to_string()).filter(|id| !id.is_empty())
    }

    fn audit(&self) -> Option<Arc<crate::api_audit::ApiAudit>> {
        self.relay.upgrade()?.api_audit()
    }

    fn vault(&self) -> Option<Arc<dyn crate::fleet_ca::VaultLock>> {
        let r = self.relay.upgrade()?;
        let book = r.fleet.get().map(|f| f.book.clone()).or_else(|| r.admin_console.get().cloned())?;
        Some(book as Arc<dyn crate::fleet_ca::VaultLock>)
    }

    fn channel_up(&self) -> bool {
        crate::fleet_agent::channel_up(&self.dir)
    }

    fn caught_up(&self) -> bool {
        crate::fleet_agent::api_caught_up(&self.dir)
    }

    fn metric_rows(&self, org: &str, now: i64) -> Vec<crate::api_export::MetricRow> {
        let Some(id) = self.relay_id() else { return Vec::new() };
        crate::api_export::parse_exposition(&crate::api_listener::own_exposition(&id, crate::license::Product::Meet, org, now))
    }

    fn mode_changed(&self, org: &str, mode: &str) {
        if let (Some(r), Some(id)) = (self.relay.upgrade(), self.relay_id()) {
            r.api_event(org, "relay.mode.changed", serde_json::json!({ "relay": id, "mode": mode }));
        }
    }

    fn make_sink(&self, destination: &Value, credential: crate::api_export_wire::Credential) -> Result<Box<dyn crate::api_export_wire::Sink>, crate::api_export_wire::SinkError> {
        if destination.get("kind").and_then(Value::as_str) == Some("syslog_cef") {
            let host = self.relay.upgrade().map(|r| r.settings.host.clone()).filter(|h| !h.is_empty()).unwrap_or_else(|| gethostname::gethostname().to_string_lossy().to_ascii_lowercase());
            crate::fleet_syslog::cef_sink(destination, credential, &host, env!("CARGO_PKG_VERSION"))
        } else {
            crate::api_export_wire::sink_for(destination, credential)
        }
    }
}

/// API-1 9.2: a certificate's `cert.grace-used` entry goes into each org at most once an hour (the security line is
/// written on every request).
static GRACE_NOTED: std::sync::Mutex<Vec<(String, String, i64)>> = std::sync::Mutex::new(Vec::new());

impl Relay {
    /// API-1 9.1: this relay's own audit chains (source = its fleet relay id); None until it is enrolled with a vault
    /// (the API listener then answers 503 `audit-unavailable`).
    pub fn api_audit(&self) -> Option<Arc<crate::api_audit::ApiAudit>> {
        if self.settings.state_dir.is_empty() {
            return None;
        }
        let dir = PathBuf::from(&self.settings.state_dir);
        let fleet = MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| *d == dir).map(|(_, f)| f.clone())?;
        fleet.audit(self)
    }

    /// API-1 revision 4 7.3: this relay's own event chains; None until it is enrolled with a vault (`RR/v1/events`
    /// then answers 503).
    pub fn api_events(&self) -> Option<Arc<crate::api_events::EventLog>> {
        if self.settings.state_dir.is_empty() {
            return None;
        }
        let dir = PathBuf::from(&self.settings.state_dir);
        let fleet = MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| *d == dir).map(|(_, f)| f.clone())?;
        fleet.events(self)
    }

    /// At stop: every `RR/v1/events` long poll answers at once instead of holding its `wait`, so none outlasts the
    /// drain. Chains that were never opened stay closed.
    pub(crate) fn stop_event_polls(&self) {
        if self.settings.state_dir.is_empty() {
            return;
        }
        let dir = PathBuf::from(&self.settings.state_dir);
        let fleet = MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| *d == dir).map(|(_, f)| f.clone());
        let Some(fleet) = fleet else { return };
        let events = fleet.events.lock().clone();
        if let Some(events) = events {
            events.stop_polls();
        }
    }

    /// API-1 revision 4 7.1: one event of this relay (`kind` a registry name a relay emits, `data` its fields) for
    /// `org`, durable in the relay's event chains before Some(seq). Events never refuse what the relay does: a failure
    /// (or no chains yet) is the security line `api.events.failed` and None.
    pub fn api_event(&self, org: &str, kind: &str, data: Value) -> Option<u64> {
        let failed = |why: &str| {
            let f = crate::log::Fields::new().with("why", why);
            crate::console_meet::logger().security("api.events.failed", &f, crate::log::Level::Error);
        };
        let Some(events) = self.api_events() else {
            failed("the relay's event chains are not open");
            return None;
        };
        events.emit(org, kind, data, pj::now() as i64).map_err(|e| failed(e.code)).ok()
    }

    /// Called after request drain. Success covers only the local outbox, not chain or remote delivery.
    pub fn stop_call_events(&self, timeout: std::time::Duration) -> Result<(), String> {
        let start = std::time::Instant::now();
        let mut pump = self.hub.call_events.try_lock_for(timeout).ok_or_else(|| "the event worker did not stop in time".to_string())?;
        if let Some(worker) = pump.as_ref() {
            worker.stop(timeout.saturating_sub(start.elapsed()))?;
            *pump = None;
        }
        Ok(())
    }

    /// API-1 7.2 `v1/health`: the fleet channel to the console is welcomed and open now.
    pub fn console_connected(&self) -> bool {
        !self.settings.state_dir.is_empty() && crate::fleet_agent::channel_up(Path::new(&self.settings.state_dir))
    }

    /// API-1 3.3, 9.2: a Meet certificate admitted inside its org grace: `cert.grace-used` into each org whose grace
    /// admits it, once an hour per org and certificate. A failed append is the security line `api.audit-failed`
    /// (Meet requests are not API decisions, so they are not refused for it).
    fn api_grace_used(&self, who: &Identity) {
        let now = pj::now() as i64;
        let orgs = self.hub.api_grace_orgs(&who.kind, &who.principal, &who.orgs, now);
        for o in &orgs {
            crate::api_catalog::counters::grace_used(o, &who.kind, if who.serial.is_empty() { &who.principal } else { &who.serial }, now);
        }
        let due: Vec<String> = {
            let mut noted = GRACE_NOTED.lock().unwrap_or_else(|e| e.into_inner());
            noted.retain(|(_, _, at)| now - at < 3600);
            let due: Vec<String> = orgs.into_iter().filter(|o| !noted.iter().any(|(no, ns, _)| no == o && *ns == who.serial)).collect();
            noted.extend(due.iter().map(|o| (o.clone(), who.serial.clone(), now)));
            due
        };
        if due.is_empty() {
            return;
        }
        let mut entry = serde_json::json!({ "action": "cert.grace-used", "result": "ok", "kind": who.kind, "principal": who.principal, "until": who.grace_end });
        if !who.serial.is_empty() {
            entry["serial"] = Value::from(who.serial.clone());
        }
        if !who.device.is_empty() {
            entry["device"] = Value::from(who.device.clone());
        }
        let notes = due.into_iter().map(|o| (o, entry.clone())).collect();
        crate::fleet_agent::api_record(self.api_audit().as_deref(), notes, &crate::console_meet::logger(), now);
    }
}

impl Relay {
    /// AC-2b-D attention items on the relay's own console (and so in its `attention` frame): `profile-lock-refused`
    /// (6.4) and `sfu-ca-missing` (DOD-1: a government relay refused for a media server without `sfu_ca`) until
    /// dismissed, and `fleet-ca-held` `{origin}` (8.7) while the console holds this High relay's CA.
    pub fn deploy_attention(&self) -> Vec<Value> {
        let mut out = Vec::new();
        if self.settings.state_dir.is_empty() {
            return out;
        }
        let dir = PathBuf::from(&self.settings.state_dir);
        out.extend(crate::server::profile_lock_attention(&dir));
        out.extend(crate::meet_tls::sfu_ca_attention(&dir));
        let fleet = MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(d, _)| *d == dir).map(|(_, f)| f.clone());
        if let Some(f) = fleet.filter(|f| f.ca_held.load(Ordering::SeqCst)) {
            let origin = f.origin.lock().clone();
            out.push(serde_json::json!({"kind": "fleet-ca-held", "severity": "bad", "args": {"origin": origin}, "go": "#/overview"}));
        }
        out
    }
}

/// AC-2b-D 6.4, 8.7: the start before anything is read or opened: `profile.lock` first (refused: exit 78), a High
/// relay never with `fleet_pki` (`cli.deploy-pki-high`, exit 78), the 2.2 start checks, then `fleet.lock` and a waiting
/// handoff applied before the TLS files, `client_ca`, CRL or license are read; a `fleet_pki` relay with no
/// `pki/current/relay.crt` after that exits 78 (`cli.deploy-no-cert`). Ok(true) when the apply wrote the folder's first
/// AC-1 state (`GateConfig::audit_by_deploy`).
pub fn deploy_start(s: &Settings, lock: &Path) -> Result<bool, crate::server::StartRefused> {
    use crate::server::StartRefused;
    let dir = (!s.state_dir.is_empty()).then(|| PathBuf::from(&s.state_dir));
    let logger = crate::console_meet::logger();
    let configured = Some(s.console_profile.trim()).filter(|p| !p.is_empty());
    let locked = crate::server::profile_lock_start(lock, configured, dir.as_deref(), &logger, crate::codec::now_ms())?;
    let high = locked || configured == Some("high");
    if high && s.fleet_pki {
        return Err(StartRefused::config(crate::fleet_wire::cli_words("cli.deploy-pki-high")));
    }
    fleet_start_checks(s).map_err(|words| StartRefused { status: 1, words })?;
    let Some(dir) = dir else {
        return if s.fleet_pki { Err(StartRefused::config(crate::fleet_wire::cli_words("cli.deploy-no-cert"))) } else { Ok(false) };
    };
    let license = if s.license.trim().is_empty() { dir.join(crate::meet_license::LICENSE_FILE) } else { PathBuf::from(s.license.trim()) };
    let local = crate::fleet_agent::LocalDeploy {
        high,
        fleet_pki: s.fleet_pki,
        client_ca: Some(PathBuf::from(&s.client_ca)),
        root_path: None,
        // 6.6: an enrollment license only when none is installed (`service.why` would be `none`)
        license_in_force: std::fs::metadata(&license).is_ok_and(|m| m.len() > 0),
        license_path: Some(license),
        admins: s.admins.clone(),
    };
    let proxy = (!s.fleet_proxy.trim().is_empty()).then(|| s.fleet_proxy.trim().to_string());
    let ac1_before = crate::meet_license::has_ac1_state(&dir);
    crate::server::apply_before_listeners(crate::server::BeforeListeners { product: crate::license::Product::Meet, state_dir: &dir, logger, proxy, local }).map_err(|words| StartRefused { status: 1, words })?;
    if s.fleet_pki && !crate::fleet_agent::pki_current(&dir).join("relay.crt").exists() {
        return Err(StartRefused::config(crate::fleet_wire::cli_words("cli.deploy-no-cert")));
    }
    // the apply's headless console seals and audits even when the apply fails
    Ok(!ac1_before && crate::meet_license::has_ac1_state(&dir))
}

fn serve(settings: Settings, config: &str) -> ! {
    let audit_by_deploy = deploy_start(&settings, Path::new(crate::server::MEET_PROFILE_LOCK)).unwrap_or_else(|r| r.exit());
    // DOD-1 8, 10: a government relay starts only as a FIPS build and with a CRL source
    crate::meet_tls::government_start(&settings, cfg!(feature = "fips")).unwrap_or_else(|e| die(&e));
    // and with a media server only when relay.json sfu_ca names the roots that sign its certificate (exit 78)
    crate::meet_tls::sfu_ca_start(&settings, config, &crate::console_meet::logger(), crate::codec::now_ms()).unwrap_or_else(|r| r.exit());
    let secret = match std::fs::read(&settings.turn_secret_file) {
        Ok(b) => {
            let t = String::from_utf8_lossy(&b).trim_matches(|c: char| c.is_ascii_whitespace()).as_bytes().to_vec();
            t
        }
        Err(e) => die(&format!("cannot read the TURN secret {}: {e}", settings.turn_secret_file)),
    };
    if secret.len() < 16 {
        die("the TURN secret is missing or shorter than 16 bytes");
    }
    pc_enclave_start(&settings);
    let signer = if settings.signer_url.is_empty() {
        None
    } else {
        let ca = if settings.signer_ca.is_empty() { &settings.client_ca } else { &settings.signer_ca };
        Some(Arc::new(SignerClient::new(&settings.signer_url, &settings.signer_cert, &settings.signer_key, ca).unwrap_or_else(|e| die(&e))))
    };
    let links = Arc::new(LinkStats::new());
    let state_dir = (!settings.state_dir.is_empty()).then(|| PathBuf::from(&settings.state_dir));
    // MR-1 2.1: the node's role before anything can save or answer; MR-2a 9.2: opened before the hub, so a mesh node
    // applies what its change log holds above the state before the hub loads it
    let cluster = settings.cluster.as_ref().map(|c| crate::meet_cluster::Cluster::open(c, Path::new(&settings.state_dir)).unwrap_or_else(|e| die(&e)));
    let recovered = cluster.as_ref().filter(|c| c.is_mesh()).map(|c| crate::meet_mesh::recover_at_start(c, &settings).unwrap_or_else(|e| die(&e)));
    let hub = Arc::new(Hub::new(state_dir.clone(), &settings.admins, settings.history_hours, settings.mail_days, settings.channel_days, signer.clone(), links.clone()));
    if let Some(c) = &cluster {
        hub.set_cluster(c.clone());
    }
    // MR-2a 4.3: the mesh, and on the coordinator the change log every save commits through first
    let mesh = match (&cluster, recovered) {
        (Some(c), Some((log, fresh))) => {
            let m = crate::meet_mesh::open(c, &settings, log, hub.mesh_applied(), fresh);
            if c.role() != crate::meet_cluster::Role::Standby {
                hub.set_change_sink(crate::meet_mesh::coordinator_sink(&m, c));
            }
            Some(m)
        }
        _ => None,
    };
    {
        let mut st = hub.st.lock();
        st.recording_enabled = settings.recording_enabled;
        st.organizations = settings.organizations.clone();
    }
    // before the slices: the bridge reads the enclave
    hub.pc_configure(&settings);
    // FE-1p 2.3, 3.6: the org book and the `orgs` part (made once); a retired relay refuses relay.json `organizations`
    hub.orgs_start().unwrap_or_else(|e| die(&e));
    // SC-1b: the region and its node pools, before the media server's settings that place calls on them
    hub.nodes_configure(&settings, &secret).unwrap_or_else(|e| die(&e));
    hub.wave3_configure(&settings).unwrap_or_else(|e| die(&e));
    hub.push_configure(&settings);
    // API-1 3.3: every Meet TLS config reads the live api map store for the certificate grace; DOD-1 8: none in the
    // government profile (grace 0: an expired certificate is refused)
    if !settings.government {
        crate::meet_tls::set_grace_source(hub.api_grace_source());
    }
    let tls = tls_config(&settings).unwrap_or_else(|e| die(&e));
    let open_files = raise_open_files();
    if let Some((before, now)) = open_files {
        if now != before {
            log_info(&format!("open files: limit raised from {before} to {now}"));
        }
    }
    // SC-1a: one thread per connection, at most this many at once (the rest are refused with 503 and Retry-After)
    let conns = ConnGate::new(connection_cap(settings.max_connections, open_files.map(|(_, now)| now)));
    workers::configure(conns.max);
    log_info(&format!("connections: at most {} at once", conns.max));
    let listener = meet_listener(&settings.host, settings.port).unwrap_or_else(|e| die(&format!("cannot listen on {}:{}: {e}", settings.host, settings.port)));
    let console = Console::new(&settings, links).unwrap_or_else(|e| die(&e));
    let ring = console.ring.clone();
    let relay = Arc::new(Relay {
        settings: settings.clone(),
        profile: hub.pc_profile_gate(),
        hub: hub.clone(),
        tls: RwLock::new(tls),
        files: Mutex::new(()),
        refusals: RefusalLog::new(),
        outdated_logged: Mutex::new(HashMap::new()),
        console,
        turn_secret: secret,
        last_fetch: Mutex::new(-1e9),
        last_check: Mutex::new(-1e9),
        pc_last_crl_check: Mutex::new(-1e9),
        admin_console: OnceLock::new(),
        fleet: OnceLock::new(),
    });
    {
        // the service gate reads the relay's version minimums
        let weak = Arc::downgrade(&relay);
        hub.pc_set_minimums(Arc::new(move || weak.upgrade().map(|r| r.minimums(&r.release())).unwrap_or_default()));
    }
    relay.prepare_bundle();
    if let Some(signer) = &signer {
        let weak = Arc::downgrade(&relay);
        let hook: crate::meet_tls::OnStatus = Arc::new(move |status: &Obj| {
            if let Some(r) = weak.upgrade() {
                r.adopt_signer_root(status);
            }
        });
        *signer.on_status.lock() = Some(hook);
    }
    let _ = RING.set(ring);
    if let Some(dir) = &state_dir {
        let _ = std::fs::create_dir_all(dir);
        let _ = LINK_REPORTS.set(Mutex::new(dir.join(LINK_REPORTS_FILE)));
    }
    // AC-1 2.4: the service gate, the upgrade period, trusted time and seats, decided and written before anything is
    // answered (an unreadable meet-time.json, meet-seats.json or meet-license-state.json stops the start)
    if let Some(notice) = crate::license::dev_license_notice() {
        log_warn(notice);
    }
    let license_file = if settings.license.trim().is_empty() { state_file(&settings, crate::meet_license::LICENSE_FILE) } else { Some(PathBuf::from(settings.license.trim())) };
    let gate_cfg = crate::meet_license::GateConfig { state_dir: state_dir.clone(), license_file, client_ca: PathBuf::from(&settings.client_ca), audit_by_deploy };
    let gate = crate::meet_license::MeetGate::open(gate_cfg, &hub, crate::meet_time::clock()).unwrap_or_else(|e| die(&e));
    hub.set_gate(gate.clone());
    let gate_hub = hub.clone();
    std::thread::Builder::new()
        .name("meet-gate".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let Some(_active) = begin_request() else { return };
            // MR-1 2.4: seats change only on the node that serves people (a standby's come from the active)
            if gate_hub.serving() {
                gate.check(true);
            }
            if let Err(e) = gate.time.save() {
                log_error(&e);
            }
        })
        .unwrap_or_else(|e| die(&e.to_string()));
    // MR-1 2.3, 2.5: the peer, the witness (checked once now) and the pull and witness loops
    if let Some(c) = &cluster {
        crate::meet_cluster::start(c, &settings, &hub).unwrap_or_else(|e| die(&e));
    }
    // MR-2a 5.3: the probes, the tail of a replica, missing files and log pruning
    if let Some(m) = &mesh {
        crate::meet_mesh::start(m).unwrap_or_else(|e| die(&e));
    }
    // DOD-1 1: pc_configure checked the restored policy. Refresh synchronously before accepting
    // requests, including on a first boot with no saved signer policy. Keep upkeep and repair live.
    relay.pc_pull_policies();
    hub.start();
    // AC-1 3.1: the Admin Console on its own port and host name (nothing when console_port is 0)
    crate::console_meet::start(&relay).unwrap_or_else(|e| die(&e));
    // AC-2a 2.1, 5.7: kept for the process's life (it holds fleet.lock)
    let _fleet = fleet_start(&relay).unwrap_or_else(|e| die(&e));
    crate::meet_guest_port::start(&settings, hub.clone(), relay.turn_secret.clone()).unwrap_or_else(|e| die(&e));
    crate::meet_web_port::start(&settings, relay.clone()).unwrap_or_else(|e| die(&e));
    // API-1 7.2: the API listener (nothing without `api_listen`); the fleet link gives its relay id and sealed keys
    crate::api_listener::start(&relay).unwrap_or_else(|e| die(&e));
    // PH-1 section 4: the media server's webhooks on their own TLS listener (nothing without `phone`)
    crate::meet_hub::phone::start(&settings, hub.clone()).unwrap_or_else(|e| die(&e));
    // PH-1 revision 2 (section 10.1): voip.ms text callbacks on their own TLS listener (nothing without `phone.sms`)
    crate::meet_hub::sms::start(&settings, hub.clone()).unwrap_or_else(|e| die(&e));
    // SC-1b: node joins, health reports and drains on their own TLS listener (nothing without `nodes_port`)
    crate::meet_hub::nodes::start(&settings, hub.clone()).unwrap_or_else(|e| die(&e));
    relay.start_upkeep();
    log_info(&format!(
        "listening on {}:{} (certificate server: {})",
        settings.host,
        settings.port,
        if settings.signer_url.is_empty() { "none, the issuer's PC signs" } else { &settings.signer_url }
    ));
    let accepting = relay.clone();
    let refuse = refusers(&relay);
    let gate = conns.clone();
    std::thread::Builder::new()
        .name("relay-accept".into())
        .spawn(move || accept(accepting, listener, gate, refuse))
        .unwrap_or_else(|e| die(&e.to_string()));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| die(&e.to_string()));
    runtime.block_on(async {
        tokio::select! {
            _ = stop_signal() => {},
            _ = ROLE_RESTART.notified() => {},
        }
    });
    if let Err(e) = stop_service(relay, mesh) {
        die(&format!("relay did not stop cleanly: {e}"));
    }
    std::process::exit(0);
}

// Notify retains a permit if the role changes while the listeners are starting.
static ROLE_RESTART: tokio::sync::Notify = tokio::sync::Notify::const_new();

#[cfg(not(test))]
pub(crate) fn request_restart() {
    ROLE_RESTART.notify_one();
}

// Stay inside the service manager's 30 s limit, including a stuck filesystem.
// The supervisor remains free to report failure even if fsync never returns.
const STOP_DEADLINE: Duration = Duration::from_secs(25);
// The part of the stop kept for the final writes, whatever the requests do.
const STOP_SAVE: Duration = Duration::from_secs(8);

fn stop_service(relay: Arc<Relay>, mesh: Option<Arc<crate::meet_mesh::Mesh>>) -> Result<(), String> {
    let deadline = std::time::Instant::now() + STOP_DEADLINE;
    workers::REQUESTS.close();
    let (done, result) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new().name("relay-stop".into()).spawn(move || {
        if let Some(cluster) = relay.hub.cluster() { cluster.stop_polls(); }
        if let Some(mesh) = mesh { mesh.stop_polls(); }
        relay.hub.quiesce();
        relay.stop_event_polls();
        let _ = done.send(drain_and_save(&relay, &workers::REQUESTS, deadline - STOP_SAVE, deadline));
    }).map_err(|e| format!("cannot start shutdown worker: {e}"))?;
    result.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .map_err(|e| format!("shutdown worker: {e}"))?
}

// A request still running at `drain_until` (a long upload, a stuck client) must not cost the
// final save: the writes run after a drain timeout too, and the stop still reports the timeout.
fn drain_and_save(relay: &Relay, requests: &workers::Requests, drain_until: std::time::Instant, deadline: std::time::Instant) -> Result<(), String> {
    let drained = requests.drain(drain_until);
    if let Err(e) = &drained {
        log_warn(&format!("{e}; saving the relay's state anyway"));
    }
    // Try both independent writes. Failure of one must not skip the other.
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    let events = relay.stop_call_events(remaining.min(Duration::from_secs(5)));
    let state = relay.hub.close();
    state.and(events).and(drained)
}

#[cfg(unix)]
async fn stop_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
        std::future::pending::<()>().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => {},
        _ = int.recv() => {},
    }
}

#[cfg(not(unix))]
async fn stop_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

// ── HTTP/1.1 over the mutual-TLS connection ──────────────────────────────────────────────────────────────────

pub(crate) type Tls = rustls::StreamOwned<rustls::ServerConnection, TcpStream>;

/// A client address as the handlers name it (an IPv4-mapped IPv6 address as `::ffff:a.b.c.d`).
pub(crate) fn address_of(peer: &SocketAddr) -> String {
    match peer.ip() {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(|v4| format!("::ffff:{v4}")).unwrap_or_else(|| v6.to_string()),
        v4 => v4.to_string(),
    }
}

pub(crate) fn quiet_end(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(e.kind(), UnexpectedEof | TimedOut | WouldBlock)
}

/// The main port's limit per address (SC-5): far above the guest port's, because every app of an office or a household
/// behind one NAT address shares that address and each app holds a few connections (long polls, AI-1 r6 sealed requests
/// held up to 300 s). The limit on all connections is SC-1a's `max_connections` (ConnGate).
const MAIN_CONNECTIONS_PER_ADDRESS: usize = 1_024;

/// The main port's accept loop. One thread per connection. A connection over MAIN_CONNECTIONS_PER_ADDRESS from one
/// address (IPv6 by /64) is closed at once, before its handshake (SC-5); one over the relay's connection limit is told
/// 503 "busy" by a refusal thread (SC-1a); every handshake has a deadline (SC-5, in `serve_conn`).
fn accept(relay: Arc<Relay>, listener: TcpListener, conns: Arc<ConnGate>, refuse: std::sync::mpsc::SyncSender<TcpStream>) {
    accept_within(relay, listener, conns, refuse, crate::meet_guest_port::Slots::with_limits(usize::MAX, MAIN_CONNECTIONS_PER_ADDRESS));
}

fn accept_within(
    relay: Arc<Relay>,
    listener: TcpListener,
    conns: Arc<ConnGate>,
    refuse: std::sync::mpsc::SyncSender<TcpStream>,
    per_address: crate::meet_guest_port::Slots,
) {
    let per_address = Arc::new(per_address);
    let mut last_busy_log = f64::NEG_INFINITY;
    let mut busy_refused = 0u64;
    let mut workers = workers::Listener::default();
    while let Some(tcp) = workers.accept(&listener) {
        let Ok(peer) = tcp.peer_addr() else { continue };
        let Some(addr_slot) = crate::meet_guest_port::Slot::take(&per_address, &address_of(&peer)) else {
            relay.refusals.note(&address_of(&peer));
            drop(tcp);
            continue;
        };
        let Some((slot, worker)) = conns.enter().and_then(|slot| workers.slot(false).map(|w| (slot, w))) else {
            // SC-1a: over the limit: a refusal thread answers 503 (or, when they are all busy, it closes now)
            busy_refused += 1;
            drop(addr_slot);
            let _ = refuse.try_send(tcp);
            let now = pj::mono();
            if now - last_busy_log >= 60.0 {
                last_busy_log = now;
                log_warn(&format!("connections: at the limit of {}; refused {busy_refused} so far", conns.max));
            }
            continue;
        };
        let r = relay.clone();
        workers.spawn("relay-conn", worker, move || {
            // AC-2a 9.1 `conn_open`
            let _open = crate::fleet_probe::counters().conn_open();
            let _slots = (slot, addr_slot);
            serve_conn(r, tcp, peer)
        });
    }
}

/// A TCP stream whose reads all end by one instant: the whole TLS handshake gets HANDSHAKE_TIMEOUT, however slowly
/// its bytes arrive.
struct Until<'a>(&'a mut TcpStream, std::time::Instant);

impl Read for Until<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.1.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(left))?;
        self.0.read(buf)
    }
}

impl Write for Until<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn serve_conn(relay: Arc<Relay>, mut tcp: TcpStream, peer: SocketAddr) {
    let address = address_of(&peer);
    let idle = Duration::from_secs_f64(IDLE_TIMEOUT);
    let _ = tcp.set_write_timeout(Some(idle));
    let cfg = relay.tls.read().clone();
    let Ok(mut conn) = rustls::ServerConnection::new(cfg) else { return };
    let started = std::time::Instant::now();
    let until = started + Duration::from_secs_f64(crate::meet_guest_port::HANDSHAKE_TIMEOUT);
    while conn.is_handshaking() {
        if conn.complete_io(&mut Until(&mut tcp, until)).is_err() {
            relay.refusals.note(&address);
            return;
        }
    }
    let _ = tcp.set_read_timeout(Some(idle));
    // SC-1a round 2: the relay's side of a load test (`answered route=tls` lines)
    crate::meet_hub::lock::answered(crate::meet_hub::lock::TLS, started.elapsed());
    crate::meet_hub::lock::dialed(conn.server_name());
    let der = conn.peer_certificates().and_then(|c| c.first()).map(|c| c.to_vec());
    let chain = conn.peer_certificates().map(|c| chain_pem_of(c.iter().skip(1).map(|d| d.as_ref()))).unwrap_or_default();
    let mut reader = BufReader::new(Tls::new(conn, tcp));
    loop {
        match one_request(&relay, &mut reader, &address, der.as_deref(), &chain) {
            Ok(true) => continue,
            Ok(false) => break,
            Err(e) => {
                if !quiet_end(&e) {
                    relay.refusals.note(&address);
                }
                break;
            }
        }
    }
    let tls = reader.get_mut();
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

pub(crate) fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        301 => "Moved Permanently",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        413 => "Request Entity Too Large",
        414 => "Request-URI Too Long",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        _ => "",
    }
}

/// email.utils.formatdate(usegmt=True).
pub(crate) fn http_date() -> String {
    let secs = pj::now().floor() as i64;
    let days = secs.div_euclid(86_400);
    let (y, m, d) = pj::civil(days);
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    let t = secs.rem_euclid(86_400);
    format!("{wd}, {d:02} {mon} {y:04} {:02}:{:02}:{:02} GMT", t / 3600, t / 60 % 60, t % 60)
}

fn write_response(w: &mut impl Write, status: u16, content_type: &str, body: &[u8], extra: &str) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nServer: {SERVER_VERSION} \r\nDate: {}\r\n{extra}Content-Type: {content_type}\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n",
        reason_phrase(status),
        http_date(),
        body.len()
    );
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    w.write_all(&out)?;
    w.flush()
}

/// BaseHTTPRequestHandler.send_error's answer (HTML), the connection closing after it.
pub(crate) fn send_error(w: &mut impl Write, status: u16, message: &str) -> std::io::Result<()> {
    let body = format!(
        "<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n        <title>Error response</title>\n    </head>\n    <body>\n        <h1>Error response</h1>\n        <p>Error code: {status}</p>\n        <p>Message: {message}.</p>\n    </body>\n</html>\n"
    );
    let head = format!(
        "HTTP/1.1 {status} {}\r\nServer: {SERVER_VERSION} \r\nDate: {}\r\nConnection: close\r\nContent-Type: text/html;charset=utf-8\r\nContent-Length: {}\r\n\r\n",
        reason_phrase(status),
        http_date(),
        body.len()
    );
    w.write_all(head.as_bytes())?;
    w.write_all(body.as_bytes())?;
    w.flush()
}

pub(crate) fn read_line_limited(r: &mut impl BufRead, limit: usize) -> std::io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok((out, false));
        }
        let room = limit + 1 - out.len();
        let take = buf.len().min(room);
        if let Some(i) = buf[..take].iter().position(|&c| c == b'\n') {
            out.extend_from_slice(&buf[..=i]);
            r.consume(i + 1);
            return Ok((out, false));
        }
        out.extend_from_slice(&buf[..take]);
        r.consume(take);
        if out.len() > limit {
            return Ok((out, true));
        }
    }
}

/// %XX and `+` decoding (unquote_plus), invalid UTF-8 replaced.
fn unquote_plus(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// parse_qs: blank values dropped; the first value of a name wins when read.
pub(crate) fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter_map(|field| {
            let (k, v) = field.split_once('=')?;
            let v = unquote_plus(v);
            (!v.is_empty()).then(|| (unquote_plus(k), v))
        })
        .collect()
}

/// The head of one request as BaseHTTPRequestHandler reads it: its line, method, target, headers (names lower case)
/// and whether the connection closes after it.
pub(crate) struct Head {
    pub requestline: String,
    pub method: String,
    pub target: String,
    pub close: bool,
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    /// The path and the query (without a fragment).
    pub fn path_query(&self) -> (String, String) {
        match self.target.split_once('?') {
            Some((p, q)) => (p.to_string(), q.split('#').next().unwrap_or_default().to_string()),
            None => (self.target.split('#').next().unwrap_or_default().to_string(), String::new()),
        }
    }
}

pub(crate) fn profile_refusal() -> (u16, Obj) {
    (503, obj([("error", Value::from(crate::meet_tls::GOV_MISMATCH_WORDS))]))
}

/// One request and its answer; Ok(false) when the connection closes after it.
fn one_request(relay: &Arc<Relay>, reader: &mut BufReader<Tls>, address: &str, der: Option<&[u8]>, chain: &str) -> std::io::Result<bool> {
    let Some(head) = read_head(reader)? else { return Ok(false) };
    let Some(_active) = crate::meet::workers::admit(reader.get_mut())? else { return Ok(false) };
    if head.method != "GET" && head.method != "POST" {
        send_error(reader.get_mut(), 501, &format!("Unsupported method ({:?})", head.method))?;
        return Ok(false);
    }
    let (path, query) = head.path_query();
    // SC-1a round 2: the hub lock's times of this request count under its route, and so does its answer's time
    let route = crate::meet_hub::lock::route_of(&path);
    let _route = crate::meet_hub::lock::route_scope(route);
    let _answered = crate::meet_hub::lock::answer_timer(route);
    let mut ctx = Ctx {
        relay,
        address: address.to_string(),
        der,
        chain,
        path: path.clone(),
        query: parse_query(&query),
        content_length: head.header("content-length"),
        transfer_encoding: head.header("transfer-encoding").filter(|v| !v.is_empty()),
        reader: &mut *reader,
        body_read: false,
        close: false,
        raw: None,
        web: None,
        preset: None,
        pre: None,
    };
    let started = std::time::Instant::now();
    // SC-1a round 2: the hub's checks before the route, in one take of its lock (`Hub::precheck`)
    if path != "/healthz" && !relay.profile.blocked() {
        ctx.pre = Some(relay.hub.precheck(der));
    }
    let answer = crate::meet_routes::dispatch(&mut ctx, &head.method);
    // SC-1 3.1 `req_p95_ms`: how long requests take, long polls (which wait by design) left out
    if !LONG_POLLS.contains(&path.as_str()) {
        crate::fleet_probe::counters().request_ms(started.elapsed().as_secs_f64() * 1000.0);
    }
    let raw = ctx.raw.take();
    let (body_read, closing) = (ctx.body_read, ctx.close);
    let drained = drain_unread(reader, &head, body_read);
    let close = drained || head.close || closing;
    let requestline = &head.requestline;
    let (status, payload) = match answer {
        // A caller can delay a response by attaching an unused body to a GET.
        Some(_) if drained && path != "/healthz" && relay.profile.blocked() => profile_refusal(),
        Some(a) => a,
        None => return Ok(false),
    };
    if let Some(raw) = raw.filter(|_| status == 200) {
        // the route answered itself (raw bytes)
        let keep = send_raw(&relay.profile, reader.get_mut(), raw, &path, der);
        log_debug(&format!("{address} \"{requestline}\" {status} -"));
        return Ok(keep && !close);
    }
    let body = pj::dumps(&Value::Object(payload));
    if let Err(e) = write_response(reader.get_mut(), status, "application/json", body.as_bytes(), "") {
        if is_client_gone(&e) {
            gone(&path, der);
            return Ok(false);
        }
        return Err(e);
    }
    log_debug(&format!("{address} \"{requestline}\" {status} -"));
    Ok(!close)
}

/// A body never read (a refusal before it) is read away (up to 1 MiB) so closing does not reset the connection under
/// the answer; true when there was one (the connection then closes after the answer).
pub(crate) fn drain_unread(reader: &mut BufReader<Tls>, head: &Head, body_read: bool) -> bool {
    let length = head.header("content-length").and_then(|l| l.trim().parse::<u64>().ok()).filter(|n| *n > 0);
    let Some(n) = length.filter(|_| !body_read) else { return false };
    if n <= 1 << 20 {
        let _ = std::io::copy(&mut (&mut *reader).take(n), &mut std::io::sink());
    }
    true
}

/// read_head: a request's line and headers; None when the connection ends now (nothing came, or the error answer was
/// sent).
pub(crate) fn read_head(reader: &mut BufReader<Tls>) -> std::io::Result<Option<Head>> {
    let (raw, long) = read_line_limited(reader, 65536)?;
    if long {
        send_error(reader.get_mut(), 414, "Request-URI Too Long")?;
        return Ok(None);
    }
    if raw.is_empty() {
        return Ok(None);
    }
    let requestline: String = raw.iter().map(|&c| c as char).collect::<String>().trim_end_matches(['\r', '\n']).to_string();
    let words: Vec<&str> = requestline.split_whitespace().collect();
    if words.is_empty() {
        return Ok(None);
    }
    let mut close = true;
    let mut version = "HTTP/0.9";
    if words.len() >= 3 {
        version = words[words.len() - 1];
        let ok = version.strip_prefix("HTTP/").and_then(|v| v.split_once('.')).map(|(a, b)| (a.parse::<u32>(), b.parse::<u32>()));
        match ok {
            Some((Ok(major), Ok(minor))) => {
                if major >= 2 {
                    send_error(reader.get_mut(), 505, &format!("Invalid HTTP version ({major}.{minor})"))?;
                    return Ok(None);
                }
                if (major, minor) >= (1, 1) {
                    close = false;
                }
            }
            _ => {
                send_error(reader.get_mut(), 400, &format!("Bad request version ({version:?})"))?;
                return Ok(None);
            }
        }
    }
    if words.len() != 3 {
        send_error(reader.get_mut(), 400, &format!("Bad request syntax ({requestline:?})"))?;
        return Ok(None);
    }
    let (method, mut target) = (words[0].to_string(), words[1].to_string());
    if target.starts_with("//") {
        target = format!("/{}", target.trim_start_matches('/'));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let (line, long) = read_line_limited(reader, 65536)?;
        if long {
            send_error(reader.get_mut(), 431, "Line too long")?;
            return Ok(None);
        }
        if line.is_empty() {
            break;
        }
        let text = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if text.is_empty() {
            break;
        }
        if headers.len() >= 100 {
            send_error(reader.get_mut(), 431, "Too many headers")?;
            return Ok(None);
        }
        if let Some((k, v)) = text.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let keep_alive_ok = version >= "HTTP/1.1";
    let mut head = Head { requestline: requestline.clone(), method, target, close, headers };
    match head.header("connection").map(|v| v.to_ascii_lowercase()) {
        Some(c) if c == "close" => head.close = true,
        Some(c) if c == "keep-alive" && keep_alive_ok => head.close = false,
        _ => {}
    }
    Ok(Some(head))
}

pub(crate) fn is_client_gone(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(e.kind(), BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof | TimedOut | WouldBlock)
}

/// _gone: one INFO line for a client that went away, never a traceback.
pub fn gone(path: &str, der: Option<&[u8]>) {
    let principal = identity_from_cert(der).map(|w| w.principal).unwrap_or_else(|_| "-".into());
    log_info(&format!("client gone path={path} principal={principal}"));
}

/// Bytes `GET /v1/files/get` writes to the socket at a time (FILES_SEND).
const FILE_SEND: usize = 64 * 1024;

/// The answer of a route that sends raw bytes itself (Handler._run with a route returning None): its headers after
/// the status line, Server and Date, then the part of an open file or the bytes it sends.
pub enum Raw {
    File(RawFile),
    Bytes(Vec<(&'static str, String)>, Vec<u8>),
    /// SC-1a: bytes sent while holding room among the hello answers being written (dropped once they are).
    Held(Vec<(&'static str, String)>, Vec<u8>, crate::meet_hub::HelloPermit),
}

/// The part of an open file a raw answer sends (`GET /v1/files/get`).
pub struct RawFile {
    pub headers: Vec<(&'static str, String)>,
    pub file: std::fs::File,
    pub offset: u64,
    pub count: u64,
    /// For the log lines: the file's id and who fetched it.
    pub id: String,
    pub principal: String,
}

/// Both member ports stop a download on a profile change. Once headers are out, the only
/// safe refusal is to end the stream without the remaining bytes.
pub(crate) fn send_raw(profile: &pc::ProfileGate, w: &mut Tls, raw: Raw, path: &str, der: Option<&[u8]>) -> bool {
    if profile.blocked() {
        return false;
    }
    match raw {
        Raw::File(file) => send_file(profile, w, file, path, der),
        Raw::Bytes(headers, body) => send_bytes(profile, w, &headers, &body, path, der),
        Raw::Held(headers, body, _permit) => send_bytes(profile, w, &headers, &body, path, der),
    }
}

/// Send a raw answer held in memory; false when the connection ends after it (the client went away).
fn send_bytes(profile: &pc::ProfileGate, w: &mut Tls, headers: &[(&'static str, String)], body: &[u8], path: &str, der: Option<&[u8]>) -> bool {
    let mut head = format!("HTTP/1.1 200 {}\r\nServer: {SERVER_VERSION} \r\nDate: {}\r\n", reason_phrase(200), http_date());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let sent = (|| -> std::io::Result<bool> {
        w.write_all(head.as_bytes())?;
        for part in body.chunks(FILE_SEND) {
            if profile.blocked() {
                return Ok(false);
            }
            w.write_all(part)?;
        }
        w.flush()?;
        Ok(true)
    })();
    match sent {
        Ok(whole) => whole,
        Err(e) => {
            if is_client_gone(&e) {
                gone(path, der);
            } else {
                log_warn(&format!("{path} failed: {e}"));
            }
            false
        }
    }
}

/// Send a raw answer, FILE_SEND bytes at a time; false when the connection ends after it (a file shorter than
/// promised, or a failure once the answer has begun: no JSON error can follow).
fn send_file(profile: &pc::ProfileGate, w: &mut Tls, mut raw: RawFile, path: &str, der: Option<&[u8]>) -> bool {
    let mut head = format!("HTTP/1.1 200 {}\r\nServer: {SERVER_VERSION} \r\nDate: {}\r\n", reason_phrase(200), http_date());
    for (k, v) in &raw.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let sent = (|| -> std::io::Result<bool> {
        w.write_all(head.as_bytes())?;
        raw.file.seek(SeekFrom::Start(raw.offset))?;
        let mut buf = vec![0u8; FILE_SEND.min(raw.count as usize)];
        let mut left = raw.count;
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = raw.file.read(&mut buf[..want])?;
            if n == 0 || profile.blocked() {
                return Ok(false);
            }
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        w.flush()?;
        Ok(true)
    })();
    match sent {
        Ok(false) => false,
        Ok(true) => {
            log_info(&format!("files_get id={} principal={} offset={} bytes={}", raw.id, raw.principal, raw.offset, raw.count));
            true
        }
        Err(e) if is_client_gone(&e) => {
            gone(path, der);
            false
        }
        Err(e) => {
            log_warn(&format!("files_get id={} failed: {e}", raw.id));
            false
        }
    }
}

/// One request: the caller's address and certificate, its query and its body (read on demand).
pub struct Ctx<'a> {
    pub relay: &'a Arc<Relay>,
    pub address: String,
    pub der: Option<&'a [u8]>,
    /// The PEM of the certificates presented after the leaf in the handshake (chain_pem_of), "" when none.
    pub chain: &'a str,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub content_length: Option<String>,
    /// The Transfer-Encoding header, when the request has a non-empty one.
    pub transfer_encoding: Option<String>,
    reader: &'a mut BufReader<Tls>,
    pub body_read: bool,
    pub close: bool,
    /// Set by a route that answers raw bytes itself (its JSON answer is then not sent).
    pub raw: Option<Raw>,
    /// WA-1 web port: the session's identity (no client certificate) and the body read already for its checks.
    pub web: Option<Identity>,
    pub preset: Option<Obj>,
    /// SC-1a round 2: the hub's checks read at the start of the request (`Hub::precheck`; none on the web port).
    pub pre: Option<crate::meet_hub::Pre>,
}

impl<'a> Ctx<'a> {
    /// A request of the web port (meet_web_port): the session's identity in place of a client certificate.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn web(relay: &'a Arc<Relay>, reader: &'a mut BufReader<Tls>, head: &Head, address: &str, path: String, query: &str, who: Identity, preset: Option<Obj>) -> Ctx<'a> {
        Ctx {
            relay,
            address: address.to_string(),
            der: None,
            chain: "",
            path,
            query: parse_query(query),
            content_length: head.header("content-length"),
            transfer_encoding: head.header("transfer-encoding").filter(|v| !v.is_empty()),
            reader,
            body_read: false,
            close: false,
            raw: None,
            web: Some(who),
            preset,
            pre: None,
        }
    }
}

impl Ctx<'_> {
    /// `(query.get(name) or [default])[0]`.
    pub fn q(&self, name: &str, default: &str) -> String {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_else(|| default.to_string())
    }

    /// _who: the caller. A seed certificate may only use the routes that pass `seed_ok`.
    pub fn who(&self, seed_ok: bool) -> R<Identity> {
        if let Some(w) = &self.web {
            return Ok(w.clone());
        }
        let mut who = identity_from_cert(self.der)?;
        let denied = || self.pre.as_ref().and_then(|p| p.denied(&who.serial)).unwrap_or_else(|| self.relay.hub.is_denied(&who.serial));
        if !who.serial.is_empty() && denied() {
            return forbidden("this certificate was revoked");
        }
        // AC-1 4.9: a device blocked by the console's admins (never a revocation)
        if self.relay.hub.is_blocked(&who) {
            return forbidden(DEVICE_BLOCKED);
        }
        if who.seed && !seed_ok {
            return forbidden(FINISH_SETUP);
        }
        if who.in_grace {
            let left = (who.grace_end - pj::now() as i64).max(0) as f64 / 3600.0;
            log_warn(&format!("cert.grace-used principal={} serial={} not_after={} grace_end={} hours_left={left:.1}", who.principal, who.serial, pj::iso_utc(who.not_after), pj::iso_utc(who.grace_end)));
            self.relay.api_grace_used(&who);
        }
        if let Some(der) = self.der {
            who.cert_pem = der_to_pem(der);
            who.chain_pem = self.chain.to_string();
        }
        Ok(who)
    }

    /// _body: the JSON object a POST carries ({} without one).
    pub fn body(&mut self) -> R<Obj> {
        self.body_max(BODY_MAX)
    }

    /// _body(most): the JSON object a POST carries, of at most `most` bytes.
    pub fn body_max(&mut self, most: usize) -> R<Obj> {
        if let Some(body) = self.preset.take() {
            return Ok(body); // the web port read it already, for its stage check
        }
        let text = self.content_length.clone().unwrap_or_default();
        let length = if text.trim().is_empty() { 0 } else { py_int(&text)? };
        if length <= 0 {
            self.body_read = true;
            return Ok(Obj::new());
        }
        if length as usize > most {
            return bad("request too large");
        }
        let mut raw = vec![0u8; length as usize];
        let mut got = 0;
        while got < raw.len() {
            match self.reader.read(&mut raw[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if is_client_gone(&e) => return Err(E::ClientGone),
                Err(_) => return Err(E::ClientGone),
            }
        }
        raw.truncate(got);
        self.body_read = true;
        self.relay.profile.check()?;
        let text = std::str::from_utf8(&raw).map_err(|e| E::Bad(format!("'utf-8' codec can't decode bytes: {e}")))?;
        let data: Value = serde_json::from_str(text).map_err(|e| E::Bad(json_error(&e, text)))?;
        match data {
            Value::Object(o) => Ok(o),
            _ => bad("the body must be a JSON object"),
        }
    }

    /// `rfile.read(length)`: a raw body of exactly `length` bytes (the caller caps it); ClientGone when it ends early.
    pub fn raw_body(&mut self, length: usize) -> R<Vec<u8>> {
        self.body_read = true;
        let mut raw = vec![0u8; length];
        let mut got = 0;
        while got < length {
            match self.reader.read(&mut raw[got..]) {
                Ok(0) => return Err(E::ClientGone),
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(E::ClientGone),
            }
        }
        self.relay.profile.check()?;
        Ok(raw)
    }

    /// _gate: 426 when the caller's app is older than the minimum for it. The app is the `client` the request
    /// carries (a join), else the one its room `peer` or presence `session` said.
    pub fn gate(&self, who: &Identity, client_given: Option<&Value>, peer: &str, session: &str) -> R<()> {
        let c = match client_given {
            Some(c) => client(Some(c)),
            None => match self.pre.as_ref().and_then(|p| p.client_of(who, peer, session)).unwrap_or_else(|| self.relay.hub.client_of(who, peer, session)) {
                None => return Ok(()),
                Some(c) => client(Some(&Value::Object(c))),
            },
        };
        if let Some(info) = self.relay.outdated(who, &c) {
            self.relay.note_outdated(who, &info);
            return Err(E::Update(info));
        }
        Ok(())
    }

    /// AI-1 revision 6 R6.5: whether the caller closed its connection while its request is held open. A nonblocking
    /// look at the socket that consumes nothing: the end of the stream or a hard error is gone; nothing to read, or
    /// any data (under TLS a record, perhaps the close alert, or a next request) is alive. The socket is blocking
    /// again afterwards.
    pub(crate) fn caller_gone(&self) -> bool {
        if !self.reader.buffer().is_empty() {
            return false;
        }
        let sock = &self.reader.get_ref().sock;
        if sock.set_nonblocking(true).is_err() {
            return false;
        }
        let mut one = [0u8; 1];
        let gone = match sock.peek(&mut one) {
            Ok(n) => n == 0,
            Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted),
        };
        let _ = sock.set_nonblocking(false);
        gone
    }
}

/// json.JSONDecodeError's text for the common cases (`Expecting value: line 1 column 1 (char 0)`).
pub(crate) fn json_error(e: &serde_json::Error, text: &str) -> String {
    let (line, col) = (e.line(), e.column());
    let pos: usize = text.split_inclusive('\n').take(line.saturating_sub(1)).map(|l| l.chars().count()).sum::<usize>() + col.saturating_sub(1);
    let what = if text.trim().is_empty() || matches!(e.classify(), serde_json::error::Category::Eof) { "Expecting value" } else if e.to_string().starts_with("trailing") { "Extra data" } else { "Expecting value" };
    format!("{what}: line {line} column {} (char {pos})", col.max(1))
}

/// The answer of a route: Python's Handler._run mapping from an error to a status and a JSON payload. None when the
/// client went away (nothing is sent).
pub fn run(ctx: &mut Ctx, result: std::thread::Result<R<Obj>>) -> Option<(u16, Obj)> {
    let result = match result {
        Ok(r) => r,
        Err(p) => {
            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            Err(E::Internal(msg))
        }
    };
    let err = |m: String| obj([("error", Value::from(m))]);
    Some(match result {
        Ok(o) => (200, o),
        Err(E::ClientGone) => {
            ctx.close = true;
            gone(&ctx.path, ctx.der);
            return None;
        }
        Err(E::Update(info)) => {
            let mut o = info.clone();
            o.insert("error".into(), Value::from(update_message(&info)));
            o.insert("code".into(), Value::from("update_required"));
            (426, o)
        }
        Err(E::Forbidden(m)) => {
            ctx.close = true;
            (403, err(m))
        }
        Err(E::Conflict(m)) => {
            ctx.close = true;
            (409, err(m))
        }
        Err(E::ConflictInfo(m, info)) => {
            ctx.close = true;
            let mut o = err(m);
            o.extend(info);
            (409, o)
        }
        Err(E::Status(status, m, close)) => {
            ctx.close |= close;
            (status, err(m))
        }
        Err(E::Held(m, info)) => {
            ctx.close = true;
            let mut o = info;
            o.insert("error".into(), Value::from(m));
            (403, o)
        }
        Err(E::Busy(m, _)) => {
            ctx.close = true;
            (429, err(m))
        }
        Err(E::NotFound(m)) => (404, err(m)),
        Err(E::Coded(status, code, m)) => (status, obj([("ok", Value::Bool(false)), ("code", Value::from(code)), ("error", Value::from(m))])),
        Err(E::Body(status, body)) => (status, body),
        Err(E::CodedInfo(status, code, m, info)) => {
            let mut o = obj([("ok", Value::Bool(false)), ("code", Value::from(code)), ("error", Value::from(m))]);
            o.extend(info);
            (status, o)
        }
        Err(E::Unavailable(m)) => (501, err(m)),
        Err(E::Gone(m)) => (410, err(m)),
        Err(E::Bad(m)) => (400, err(m)),
        Err(E::Internal(m)) => {
            log_error(&format!("request failed\n{m}"));
            (500, err("the relay failed this request".into()))
        }
    })
}

/// A path under the state folder.
pub fn state_file(s: &Settings, name: &str) -> Option<PathBuf> {
    (!s.state_dir.is_empty()).then(|| Path::new(&s.state_dir).join(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// AC-2a 2.2: `with_console` never with `console_port` and never under High; both settings are known fields.
    #[test]
    fn ac2a_with_console_start_checks() {
        assert!(SETTINGS_FIELDS.contains(&"with_console") && SETTINGS_FIELDS.contains(&"fleet_proxy"));
        let mut s = Settings { with_console: "/var/lib/lucid-console".into(), console_port: Value::from(8444), ..Settings::default() };
        assert_eq!(fleet_start_checks(&s).err().as_deref(), Some(crate::server::CLI_WITH_CONSOLE_BOTH));
        s.console_port = Value::from(0);
        s.state_dir = String::new();
        assert!(fleet_start_checks(&s).is_ok());
        s.console_profile = "high".into();
        assert_eq!(fleet_start_checks(&s).err().as_deref(), Some(crate::server::CLI_WITH_CONSOLE_HIGH));
        let (config, rest) = split_config(&["https://c.example".to_string(), "--config".into(), "relay.json".into(), "--yes".into()]);
        assert_eq!((config.as_deref(), rest), (Some("relay.json"), vec!["https://c.example".to_string(), "--yes".to_string()]));
    }

    /// A request still running when the drain ends (a held poll, a long upload) does not cost the final save: the
    /// state is written, and the stop still reports the timeout.
    #[test]
    fn a_stop_saves_even_when_a_request_outlasts_the_drain() {
        let dir = std::env::temp_dir().join(format!("meet-stop-{}", pj::token_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        let relay = test_relay(Settings { state_dir: dir.to_string_lossy().into_owned(), ..Settings::default() });
        let _ = std::fs::remove_file(dir.join("state.json"));
        relay.hub.st.lock().dirty = true;
        let requests = workers::Requests::new();
        let held = requests.enter().unwrap();
        requests.close();
        let now = std::time::Instant::now();
        let stopped = drain_and_save(&relay, &requests, now + Duration::from_millis(200), now + Duration::from_secs(5));
        assert!(stopped.unwrap_err().contains("did not drain"));
        assert!(dir.join("state.json").is_file(), "the final save ran after the drain timeout");
        drop(held);
        drop(relay);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AI-1 revision 6 R6.5: a refusal with its exact body goes out unchanged, with its status, and the connection
    /// stays open; its message is the body's `error`.
    #[test]
    fn a_body_refusal_is_sent_unchanged() {
        let relay = test_relay(Settings { state_dir: String::new(), ..Settings::default() });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let conn = rustls::ServerConnection::new(relay.tls.read().clone()).unwrap();
        let mut reader = BufReader::new(Tls::new(conn, tcp));
        let head = Head { requestline: "POST /v1/ai/sealed HTTP/1.1".into(), method: "POST".into(), target: "/v1/ai/sealed".into(), close: false, headers: Vec::new() };
        let who = Identity { principal: "ann@x.org".into(), device: "0123456789abcdef".into(), kind: "person".into(), ..Default::default() };
        let mut c = Ctx::web(&relay, &mut reader, &head, "198.51.100.1", "/v1/ai/sealed".into(), "", who, Some(Obj::new()));
        let body = json!({"error": "too many AI requests in flight", "code": "deadline", "retry_after_ms": 2000}).as_object().cloned().unwrap();
        assert_eq!(E::Body(429, body.clone()).message(), "too many AI requests in flight");
        assert_eq!(run(&mut c, Ok(Err(E::Body(429, body.clone())))), Some((429, body)));
        assert!(!c.close);
        // a connection that is open with nothing to read is not gone, and stays usable
        assert!(!c.caller_gone());
        assert_eq!(reason_phrase(504), "Gateway Timeout");
    }

    /// RR-2 (SC-5): the main port closes a connection over the per-address cap at once, and one whose handshake
    /// trickles a byte at a time is closed at the handshake deadline, not kept open by the idle timeout.
    #[test]
    fn main_port_refuses_over_cap_and_slow_handshakes() {
        use std::time::Instant;
        let relay = test_relay(Settings::default());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        // the guest port's small per-address limit, so the cap is reached with few sockets (the main port's is 1,024)
        let (gate, refuse) = (ConnGate::new(MAX_CONNECTIONS), refusers(&relay));
        std::thread::spawn(move || accept_within(relay, listener, gate, refuse, crate::meet_guest_port::Slots::default()));
        let closed = |s: &mut TcpStream| {
            let mut b = [0u8; 1];
            match s.read(&mut b) {
                Ok(0) => true,
                Ok(_) => false,
                Err(e) => !matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock),
            }
        };
        let held: Vec<TcpStream> = (0..crate::meet_guest_port::CONNECTIONS_PER_ADDRESS).map(|_| TcpStream::connect(at).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        let mut extra = TcpStream::connect(at).unwrap();
        extra.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        assert!(closed(&mut extra), "a connection over the per-address cap is closed at once");
        drop(held);
        std::thread::sleep(Duration::from_millis(500));
        let mut slow = TcpStream::connect(at).unwrap();
        slow.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let started = Instant::now();
        let mut ended = None;
        // a handshake record header announcing 512 bytes, then its bytes one at a time
        let trickle = [0x16u8, 0x03, 0x01, 0x02, 0x00, 0x01];
        for i in 0..15 {
            let _ = slow.write_all(&[trickle.get(i).copied().unwrap_or(0)]);
            if closed(&mut slow) {
                ended = Some(started.elapsed());
                break;
            }
        }
        let ended = ended.expect("a trickling handshake is closed");
        assert!(ended < Duration::from_secs(20) && ended >= Duration::from_secs(8), "closed after {ended:?}");
    }

    #[test]
    fn versions_compare_as_the_updater_does() {
        assert_eq!(version_key("0.91-ausa.16"), vec![0, 91, 16]);
        assert_eq!(version_key("0.93"), version_key("0.93.0"));
        assert_eq!(version_key("x"), vec![0]);
        assert!(version_key("0.92.0") < version_key("0.93.0"));
    }

    #[test]
    fn recording_settings_are_checked_as_python_does() {
        let check = |v: Value| {
            let mut s = Settings::default();
            recording_settings(v.as_object().unwrap(), &mut s).map(|_| s)
        };
        let s = check(json!({})).unwrap();
        assert!(s.recording_enabled && s.organizations.is_empty());
        let s = check(json!({"recording_enabled": false, "organizations": {"ann@x": {"id": "org-1", "label": "Org"}}})).unwrap();
        assert!(!s.recording_enabled);
        assert_eq!(s.organizations["ann@x"], json!({"id": "org-1", "label": "Org"}));
        for wrong in [json!({"recording_enabled": 1}), json!({"recording_enabled": null})] {
            assert_eq!(check(wrong).unwrap_err(), "recording_enabled must be true or false");
        }
        assert_eq!(check(json!({"channel_days": 30})).unwrap().channel_days, 30.0);
        for wrong in [json!({"channel_days": 0}), json!({"channel_days": true}), json!({"channel_days": null}), json!({"channel_days": "365"})] {
            assert_eq!(check(wrong).unwrap_err(), "channel_days must be a number of days");
        }
        for wrong in [json!({"organizations": []}), json!({"organizations": null})] {
            assert_eq!(check(wrong).unwrap_err(), "organizations must map certificate principals to owners");
        }
        let long = "x".repeat(201);
        for owner in [json!({"Ann@x": {"id": "o", "label": "O"}}), json!({"": {"id": "o", "label": "O"}}), json!({"ann@x": {"id": "o"}}), json!({"ann@x": {"id": "o", "label": "O", "x": "y"}}), json!({"ann@x": {"id": " ", "label": "O"}}), json!({"ann@x": {"id": 1, "label": "O"}}), json!({"ann@x": {"id": long, "label": "O"}}), json!({"ann@x": "org"})] {
            assert_eq!(check(json!({"organizations": owner})).unwrap_err(), "organization membership needs principal, id and label");
        }
    }

    #[test]
    fn parity_settings_are_checked_as_python_does() {
        let check = |v: Value| {
            let mut s = Settings::default();
            parity_settings(v.as_object().unwrap(), &mut s).map(|_| s)
        };
        let s = check(json!({})).unwrap();
        assert_eq!((s.attendance, s.attendance_days, s.emoji_max), (true, 30, 500));
        let s = check(json!({"attendance": false, "attendance_days": 0, "emoji_max": 20})).unwrap();
        assert_eq!((s.attendance, s.attendance_days, s.emoji_max), (false, 0, 20));
        for wrong in [json!({"attendance": 1}), json!({"attendance": null})] {
            assert_eq!(check(wrong).unwrap_err(), "attendance must be true or false");
        }
        for wrong in [json!(-1), json!(1.5), json!(true), json!("30"), Value::Null] {
            assert_eq!(check(json!({"attendance_days": wrong})).unwrap_err(), "attendance_days must be a whole number (0 or more)");
            assert_eq!(check(json!({"emoji_max": wrong})).unwrap_err(), "emoji_max must be a whole number (0 or more)");
        }
    }

    #[test]
    fn push_settings_are_checked_as_python_does() {
        let check = |v: Value| {
            let mut s = Settings::default();
            push_settings(v.as_object().unwrap(), &mut s).map(|_| s)
        };
        let s = check(json!({})).unwrap();
        assert_eq!((s.push.clone(), s.enclave), (PushSettings::default(), false));
        assert!(s.push.sandbox && !s.push.enabled);
        let on = json!({"enabled": true, "team_id": "T", "key_id": "K", "key_file": "/k.p8", "topic": "com.x", "sandbox": false});
        let s = check(json!({"push": on})).unwrap();
        assert_eq!(s.push, PushSettings { enabled: true, team_id: "T".into(), key_id: "K".into(), key_file: "/k.p8".into(), topic: "com.x".into(), sandbox: false, voip: false, fcm: None });
        // NT-1 section 3.1: voip, with the app's bundle id as the topic; notify_previews
        let mut voip = on.clone();
        voip["voip"] = json!(true);
        assert!(check(json!({"push": voip})).unwrap().push.voip);
        voip["topic"] = json!("com.x.voip");
        assert_eq!(check(json!({"push": voip})).unwrap_err(), "push.topic is the app's bundle id; the relay adds .voip for calls");
        assert!(check(json!({})).unwrap().notify_previews);
        assert!(!check(json!({"notify_previews": false})).unwrap().notify_previews);
        for wrong in [json!(0), json!("false"), Value::Null] {
            assert_eq!(check(json!({"notify_previews": wrong})).unwrap_err(), "notify_previews must be true or false");
        }
        // off with nothing else set, or partly set, is fine
        assert!(check(json!({"push": {"enabled": false}, "enclave": true})).is_ok());
        assert!(check(json!({"push": {"topic": "com.x"}})).is_ok());
        for wrong in [json!([]), json!(null), json!({"enabled": 1}), json!({"sandbox": "yes"}), json!({"voip": "yes"}), json!({"topic": 1}), json!({"key_file": null}), json!({"url": "x"})] {
            assert_eq!(check(json!({"push": wrong})).unwrap_err(), "push must be {enabled, team_id, key_id, key_file, topic, sandbox, voip, fcm}");
        }
        for missing in ["team_id", "key_id", "key_file", "topic"] {
            let mut p = on.clone();
            p[missing] = json!("");
            assert_eq!(check(json!({"push": p})).unwrap_err(), "push needs team_id, key_id, key_file and topic");
            // a partly set APNs is refused even with FCM set
            p["fcm"] = json!({"project_id": "lucid-meet-5c92c", "credentials_file": "/etc/lucid-relay/fcm.json"});
            assert_eq!(check(json!({"push": p})).unwrap_err(), "push needs team_id, key_id, key_file and topic");
        }
        // Android (FCM): alone, or with APNs
        let fcm = json!({"project_id": "lucid-meet-5c92c", "credentials_file": "/etc/lucid-relay/fcm.json"});
        let want = FcmSettings { project_id: "lucid-meet-5c92c".into(), credentials_file: "/etc/lucid-relay/fcm.json".into() };
        let alone = check(json!({"push": {"enabled": true, "fcm": fcm}})).unwrap().push;
        assert_eq!((alone.fcm.clone(), alone.apns()), (Some(want.clone()), false));
        let mut both = on.clone();
        both["fcm"] = fcm.clone();
        let both = check(json!({"push": both})).unwrap().push;
        assert_eq!((both.fcm.clone(), both.apns()), (Some(want), true));
        assert!(check(json!({"push": on})).unwrap().push.apns());
        assert_eq!(check(json!({"push": {"enabled": true}})).unwrap_err(), "push needs team_id, key_id, key_file and topic (APNs), fcm (Android), or both");
        assert!(check(json!({"push": {"enabled": false}})).is_ok());
        for wrong in [json!(null), json!("x"), json!({}), json!({"project_id": "lucid-meet-5c92c"}), json!({"project_id": "lucid-meet-5c92c", "credentials_file": ""}), json!({"project_id": "lucid-meet-5c92c", "credentials_file": 1}), json!({"project_id": "lucid-meet-5c92c", "credentials_file": "/f", "key": "x"})] {
            assert_eq!(check(json!({"push": {"fcm": wrong}})).unwrap_err(), "push.fcm must be {project_id, credentials_file}");
        }
        for wrong in ["Lucid-meet", "1ucid-meet", "short", "lucid_meet_x", "a".repeat(31).as_str()] {
            assert_eq!(check(json!({"push": {"fcm": {"project_id": wrong, "credentials_file": "/f"}}})).unwrap_err(), "push.fcm.project_id must be a Firebase project id (6 to 30 lower-case letters, digits and hyphens)");
        }
        assert_eq!(check(json!({"push": {"enabled": true, "fcm": fcm}, "enclave": true})).unwrap_err(), "push cannot be enabled when enclave is true");
        for wrong in [json!(1), json!("true"), Value::Null] {
            assert_eq!(check(json!({"enclave": wrong})).unwrap_err(), "enclave must be true or false");
        }
        assert_eq!(check(json!({"push": on, "enclave": true})).unwrap_err(), "push cannot be enabled when enclave is true");
    }

    #[test]
    fn minimum_and_update_message() {
        assert_eq!(minimum(Some(&json!({"hub": "0.93.0", "ios": ""})), "min_client").unwrap().len(), 1);
        assert_eq!(minimum(Some(&json!({"mac": "1"})), "min_client").unwrap_err(), "min_client may only name hub, ios and android");
        assert_eq!(minimum(Some(&json!({"android": "0.99.0"})), "minimum").unwrap(), json!({"android": "0.99.0"}).as_object().unwrap().clone());
        let android = json!({"app": "android", "current": "0.98.0", "minimum": "0.99.0"});
        assert_eq!(update_message(android.as_object().unwrap()), "Lucid Meet 0.99.0 or newer is required (this one is 0.98.0). Update it from Google Play or your tester link.");
        assert_eq!(minimum(Some(&json!({"hub": "x"})), "minimum").unwrap_err(), "minimum.hub must look like 0.92.0");
        let info = json!({"app": "hub", "current": "0.92.0", "minimum": "0.93.0"});
        assert_eq!(
            update_message(info.as_object().unwrap()),
            "Lucid Meeting Hub 0.93.0 or newer is required (this one is 0.92.0). Update from the banner, or download it again from your invite email."
        );
    }

    #[test]
    fn client_fields_and_log_values() {
        let c = client(Some(&json!({"app": "hub", "version": "0.93.0 <b>", "platform": true})));
        assert_eq!(pj::dumps(&Value::Object(c)), "{\"app\": \"hub\", \"version\": \"0.93.0 b\"}");
        assert_eq!(kv(""), "-");
        assert_eq!(kv("Ann's PC"), "\"Ann's PC\"");
        assert_eq!(kv("mac"), "mac");
    }

    #[test]
    fn rooms_numbers_and_internet() {
        assert_eq!(room_name(Some(&json!(" Ops "))).unwrap(), "ops");
        assert!(room_name(Some(&json!("-x"))).is_err());
        assert_eq!(py_int(" 12 ").unwrap(), 12);
        assert_eq!(py_int("x").unwrap_err().message(), "invalid literal for int() with base 10: 'x'");
        assert!(from_internet("8.8.8.8"));
        assert!(!from_internet("10.1.2.3"));
        assert!(!from_internet("100.64.0.1"));
        assert!(from_internet("::ffff:8.8.8.8"));
        assert_eq!(serial("0A1b"), "a1b");
    }

    #[test]
    fn query_and_dates() {
        assert_eq!(parse_query("a=1&b=&c=x+y%21"), vec![("a".to_string(), "1".to_string()), ("c".to_string(), "x y!".to_string())]);
        assert_eq!(asctime(0.5), "1970-01-01 00:00:00,500");
    }

    // ── AC-2b-D (16.1 d-relay) ──

    use crate::meet_tls::testpki::{dir, Ca, Key};
    use crate::fleet_wire::cli_words;
    use crate::server::StartRefused;

    fn path(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn ac2b_fleet_pki_setting() {
        let d = dir("settings");
        let file = d.join("relay.json");
        std::fs::write(&file, r#"{"fleet_pki": true}"#).unwrap();
        assert!(Settings::load(&path(&file)).unwrap().fleet_pki);
        assert!(!Settings::default().fleet_pki);
        std::fs::write(&file, r#"{"fleet_pki": "yes"}"#).unwrap();
        assert_eq!(Settings::load(&path(&file)).unwrap_err(), "relay settings: fleet_pki must be true or false");
    }

    /// SC-1a: `max_connections` (default 20,000; 64 to 1,000,000), kept below the open-file limit.
    #[test]
    fn sc1a_max_connections_setting() {
        let d = dir("settings-conns");
        let file = d.join("relay.json");
        assert_eq!(Settings::default().max_connections, MAX_CONNECTIONS);
        std::fs::write(&file, r#"{"max_connections": 5000}"#).unwrap();
        assert_eq!(Settings::load(&path(&file)).unwrap().max_connections, 5000);
        for bad in ["63", "1000001", "100.5", "\"many\""] {
            std::fs::write(&file, format!("{{\"max_connections\": {bad}}}")).unwrap();
            assert!(Settings::load(&path(&file)).unwrap_err().contains("max_connections"), "{bad}");
        }
        assert_eq!(connection_cap(20_000, None), 20_000);
        assert_eq!(connection_cap(20_000, Some(1_048_576)), 20_000);
        assert_eq!(connection_cap(20_000, Some(8192)), 8192 - 1024);
        assert_eq!(connection_cap(20_000, Some(1024)), MAX_CONNECTIONS_MIN);
    }

    /// SC-1a: the gate holds `max` connections; one more is refused until one of them ends.
    #[test]
    fn sc1a_the_connection_gate_counts_and_frees() {
        let gate = ConnGate::new(3);
        let held: Vec<ConnSlot> = (0..3).map(|_| gate.enter().unwrap()).collect();
        assert_eq!(gate.open(), 3);
        assert!(gate.enter().is_none(), "the fourth");
        assert_eq!(gate.open(), 3, "a refusal holds nothing");
        drop(held);
        assert_eq!(gate.open(), 0);
        let again: Vec<ConnSlot> = (0..3).map(|_| gate.enter().unwrap()).collect();
        assert!(gate.enter().is_none());
        // from many threads at once: never more than max
        let gate = ConnGate::new(50);
        let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let threads: Vec<_> = (0..16)
            .map(|_| {
                let (gate, peak) = (gate.clone(), peak.clone());
                std::thread::spawn(move || {
                    for _ in 0..2000 {
                        if let Some(slot) = gate.enter() {
                            peak.fetch_max(gate.open(), Ordering::AcqRel);
                            drop(slot);
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(peak.load(Ordering::Acquire) <= 50);
        assert_eq!(gate.open(), 0);
        drop(again);
    }

    /// SC-1a: a connection over the limit completes its handshake and hears 503, the busy words and Retry-After.
    #[test]
    fn sc1a_a_refused_connection_hears_503_and_when_to_retry() {
        let (cert, key) = crate::meet_console_port::tests::self_signed("localhost");
        let cfg = crate::server::tls_config(&cert, &key).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            refuse_conn(cfg, tcp);
        });
        let mut roots = rustls::RootCertStore::empty();
        for c in rustls_pemfile::certs(&mut cert.as_bytes()) {
            roots.add(c.unwrap()).unwrap();
        }
        let client_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(crate::server::provider())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
        let tcp = TcpStream::connect(at).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(client_cfg), name).unwrap(), tcp);
        tls.write_all(b"GET /v1/inbox?session=x HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut answer = Vec::new();
        let _ = tls.read_to_end(&mut answer);
        let answer = String::from_utf8_lossy(&answer);
        assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
        assert!(answer.contains("Retry-After: 2\r\n") && answer.contains("Connection: close\r\n"), "{answer}");
        assert!(answer.ends_with(&pj::dumps(&json!({"error": BUSY_WORDS}))), "{answer}");
        server.join().unwrap();
    }

    /// MR-1 2.1: `cluster` is optional, checked key by key; unknown keys refuse the start, and it needs a state folder.
    #[test]
    fn mr1_cluster_setting() {
        let d = dir("settings-cluster");
        let file = d.join("relay.json");
        assert!(Settings::load(&path(&file).replace("relay.json", "absent.json")).is_err());
        std::fs::write(&file, "{}").unwrap();
        assert!(Settings::load(&path(&file)).unwrap().cluster.is_none());
        let pin = crate::codec::b64u(&[9u8; 32]);
        let cluster = json!({"id": "emertins-meet", "node": "lab", "role": "active", "peer": {"node": "azure", "url": "https://meet-azure.emertins.com", "spki_sha256": pin}, "client_cert": "/c.crt", "client_key": "/c.key"});
        std::fs::write(&file, json!({"cluster": cluster}).to_string()).unwrap();
        let c = Settings::load(&path(&file)).unwrap().cluster.unwrap();
        // MR-1 contract revision 2: lease_s defaults to 10 (meet_cluster.rs `whole(o, "lease_s", 10, 10, 50)`).
        assert_eq!((c.node.as_str(), c.peer_node(), c.lease_s), ("lab", "azure", 10));
        let mut extra = cluster.clone();
        extra["peers"] = json!([]);
        std::fs::write(&file, json!({"cluster": extra}).to_string()).unwrap();
        assert_eq!(Settings::load(&path(&file)).unwrap_err(), "unknown relay settings: cluster.peers");
        std::fs::write(&file, json!({"cluster": cluster, "state_dir": ""}).to_string()).unwrap();
        assert_eq!(Settings::load(&path(&file)).unwrap_err(), "relay settings: cluster needs state_dir");
    }

    /// R2-L10, D16: a relay or signer client certificate is never a person, even one that also names a person.
    #[test]
    fn ac2b_relay_certificates_are_not_people() {
        let ca = Ca::new("Lucid Meet CA");
        let k = Key::new();
        let relay = ca.leaf(&[0x31], "Lucid Meet Relay", None, &[RELAY_URI], &k, true);
        assert_eq!(identity_from_cert(Some(&relay)).unwrap_err().message(), RELAY_NOT_PERSON);
        let posing = ca.leaf(&[0x32], "Ann", Some("ann@x.org"), &[RELAY_URI, "urn:lucid-meet:device:0123456789abcdef"], &k, true);
        assert_eq!(identity_from_cert(Some(&posing)).unwrap_err().message(), RELAY_NOT_PERSON);
        let ann = ca.leaf(&[0x33], "Ann", Some("ann@x.org"), &["urn:lucid-meet:device:0123456789abcdef"], &k, true);
        let who = identity_from_cert(Some(&ann)).unwrap();
        assert_eq!((who.principal.as_str(), who.device.as_str(), who.kind.as_str()), ("ann@x.org", "0123456789abcdef", "person"));
    }

    /// API-1 3.2, 3.3: a connection admitted inside the grace is refused on its next request once the grace no longer
    /// covers now (here lowered to 0); an SSO certificate is judged alike and carries its validity.
    #[test]
    fn api1_a_connection_admitted_in_grace_is_refused_once_the_grace_is_lowered() {
        use std::sync::atomic::{AtomicI64, Ordering};
        let ca = Ca::new("Lucid Meet CA");
        let now = pj::now() as i64;
        let hours = Arc::new(AtomicI64::new(24));
        let h = hours.clone();
        let source: crate::meet_tls::GraceSource = Arc::new(move |g: &crate::meet_tls::GraceSubject, _now: i64| g.not_after + h.load(Ordering::SeqCst) * 3600);
        let ann = ca.leaf_valid(&[0x41], "Ann", Some("ann@x.org"), &["urn:lucid-meet:device:0123456789abcdef"], &Key::new(), true, now - 10 * 3600, now - 2 * 3600);
        let who = identity_with_grace(Some(&ann), Some(&source)).unwrap();
        assert!(who.in_grace);
        assert_eq!(who.grace_end, now - 2 * 3600 + 24 * 3600);
        let sso = ca.leaf_valid(&[0x42], "Lucid Meet SSO", None, &[pc::SSO_URI, "urn:lucid-meet:org:acme"], &Key::new(), true, now - 10 * 3600, now - 2 * 3600);
        let svc = identity_with_grace(Some(&sso), Some(&source)).unwrap();
        assert_eq!((svc.in_grace, svc.not_after), (true, now - 2 * 3600));
        hours.store(0, Ordering::SeqCst);
        assert_eq!(identity_with_grace(Some(&ann), Some(&source)).unwrap_err().message(), CERT_EXPIRED);
        assert_eq!(identity_with_grace(Some(&sso), Some(&source)).unwrap_err().message(), CERT_EXPIRED);
        // without a grace source an expired certificate is refused too; one in date is untouched
        assert_eq!(identity_with_grace(Some(&ann), None).unwrap_err().message(), CERT_EXPIRED);
        let fresh = ca.leaf(&[0x43], "Ann", Some("ann@x.org"), &["urn:lucid-meet:device:0123456789abcdef"], &Key::new(), true);
        let who = identity_with_grace(Some(&fresh), None).unwrap();
        assert_eq!((who.in_grace, who.grace_end), (false, 0));
    }

    /// R3-M2, D15: with `profile.lock` present (here owned by this user, not root, and writable by it: it still
    /// counts), a standard or missing profile is refused with exit 78, audited in the relay's own chain, recorded in
    /// its own file (not fleet-local.json), and raised as attention at the next start that passes until dismissed.
    #[test]
    fn ac2b_profile_lock_refuses_anything_but_high() {
        let lock = dir("lock").join("profile.lock");
        std::fs::write(&lock, "high\n").unwrap();
        assert!(crate::server::profile_lock_present(&lock));
        assert!(!crate::server::profile_lock_present(&lock.with_file_name("absent.lock")));
        for (profile, configured) in [("standard", "standard"), ("", "missing")] {
            let state = dir("lock-state");
            let s = Settings { state_dir: path(&state), console_profile: profile.into(), ..Settings::default() };
            let r = deploy_start(&s, &lock).unwrap_err();
            assert_eq!(r, StartRefused::config(cli_words("cli.profile-locked").replace("<lock path>", &lock.display().to_string()).replace("<configured>", configured)));
            assert_eq!(r.status, 78);
            let (audit, _) = crate::console_audit::Audit::open(&state, crate::codec::now_ms());
            assert!(audit.entries().iter().any(|e| e.get("action").and_then(Value::as_str) == Some("fleet.profile-locked") && e.get("detail").and_then(|d| d.get("configured")).and_then(Value::as_str) == Some(configured)));
            assert!(!state.join("fleet-local.json").exists());
            let item = crate::server::profile_lock_attention(&state).unwrap();
            assert_eq!((item["kind"].as_str(), item["args"]["configured"].as_str()), (Some("profile-lock-refused"), Some(configured)));
            assert!(crate::server::dismiss_profile_lock_refused(&state));
            assert!(crate::server::profile_lock_attention(&state).is_none());
        }
        #[cfg(unix)]
        {
            // a lock that is a link to nowhere is present too
            let link = dir("lock-link").join("profile.lock");
            std::os::unix::fs::symlink("/nonexistent/profile.lock", &link).unwrap();
            assert!(crate::server::profile_lock_present(&link));
        }
    }

    /// 6.4, 8.7: a `fleet_pki` relay without `pki/current/relay.crt` after the apply exits 78; a High one never starts.
    #[test]
    fn ac2b_fleet_pki_needs_its_certificate_and_never_runs_under_high() {
        let absent = dir("nolock").join("profile.lock");
        let state = dir("pki");
        let s = Settings { state_dir: path(&state), fleet_pki: true, ..Settings::default() };
        assert_eq!(deploy_start(&s, &absent).unwrap_err(), StartRefused::config(cli_words("cli.deploy-no-cert")));
        let high = Settings { console_profile: "high".into(), ..s.clone() };
        assert_eq!(deploy_start(&high, &absent).unwrap_err(), StartRefused::config(cli_words("cli.deploy-pki-high")));
        let current = crate::fleet_agent::pki_current(&state);
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(current.join("relay.crt"), "placed").unwrap();
        assert_eq!(deploy_start(&s, &absent), Ok(false));
        let none = Settings { state_dir: String::new(), fleet_pki: true, ..Settings::default() };
        assert_eq!(deploy_start(&none, &absent).unwrap_err().status, 78);
    }

    /// 8.7 (R2-M2, D6): a High relay whose client_ca holds the CA the console says it holds treats that console as read
    /// only and raises `fleet-ca-held`; another id, no id, or a Standard relay changes nothing.
    #[test]
    fn ac2b_a_high_relay_takes_no_writes_from_a_console_holding_its_ca() {
        use crate::fleet_agent::MeetHooks;
        let ca = Ca::new("Lucid Meet CA");
        let id = crate::license::meet_root_id(&Cert::from_der(&ca.der).unwrap().spki);
        let relay_with = |profile: &str| {
            let state = dir("held");
            std::fs::write(state.join("ca.crt"), ca.pem()).unwrap();
            let r = test_relay(Settings { state_dir: path(&state), client_ca: path(&state.join("ca.crt")), console_profile: profile.into(), ..Settings::default() });
            let f = Arc::new(MeetFleet::new(&r));
            MEET_FLEETS.lock().unwrap_or_else(|e| e.into_inner()).push((state, f.clone()));
            (r, f)
        };
        let (high, f) = relay_with("high");
        assert_eq!(f.meet_roots(), vec![id.clone()]);
        f.welcome(Some("m_00000000000000000000000000000000"));
        assert!(!f.ca_held());
        f.welcome(Some(&id));
        assert!(f.ca_held());
        assert!(high.deploy_attention().iter().any(|a| a["kind"] == "fleet-ca-held"));
        f.welcome(None);
        assert!(!f.ca_held());
        assert!(!high.deploy_attention().iter().any(|a| a["kind"] == "fleet-ca-held"));
        let (_standard, g) = relay_with("standard");
        g.welcome(Some(&id));
        assert!(!g.ca_held());
        assert!(g.meet_pki().is_null(), "meetPki is null without fleet_pki");
    }

    /// API-1 revision 8 4.6: an `api-presence-write` is judged against the map pinned on this relay now, so a client it
    /// does not hold as a live writer (here: no map names it) is refused `suspended` and stores nothing; and the
    /// retention the upkeep runs at start and every minute drops what such a client left behind.
    #[test]
    fn r8_presence_writes_and_retention_follow_the_relays_own_map() {
        use crate::fleet_agent::ApiHooks;
        const ANN: &str = "ann@acme.example";
        let r = test_relay(Settings { state_dir: path(&dir("r8-presence")), ..Settings::default() });
        r.hub.pr_test_serve("acme", ANN);
        r.hub.pc_test_holds("acme", "acme.example");
        let f = MeetFleet::new(&r);
        let ooo = || f.api_request("api-presence", &json!({"org": "acme", "people": [ANN]})).unwrap().unwrap()["presence"][0]["out_of_office"].clone();
        let write = json!({"org": "acme", "client": {"id": "c_1", "name": "Mail"}, "principal": ANN, "kind": "ooo", "body": {"on": true, "message": "Away"}});
        let refused = f.api_request("api-presence-write", &write).unwrap().unwrap_err();
        assert_eq!((refused.status, refused.code.as_str()), (403, "suspended"));
        assert_eq!(ooo(), Value::Null, "nothing stored");
        // an org this relay does not serve keeps the hub's own refusal
        let mut other = write.clone();
        other["org"] = json!("other");
        assert_eq!(f.api_request("api-presence-write", &other).unwrap().unwrap_err().code, "org-not-served");
        // a record that landed before its client stopped being live is dropped by the upkeep's retention
        r.hub.api_presence_write("acme", "c_1", "Mail", ANN, "ooo", &json!({"on": true, "message": "Away"})).unwrap();
        assert!(ooo().is_object());
        presence_retain(&r.hub, "acme");
        assert_eq!(ooo(), Value::Null);
    }
}

/// DOD-1 1: a standard relay restarted with a real root-signed government policy. Exercise each
/// listener over a disposable loopback connection, without a background service or a live signer.
#[cfg(test)]
pub(crate) mod profile_tests {
    use super::*;
    use crate::meet_tls::{client_config, https_request_via, testpki::{dir, pem, Ca, Key}, Response, GOV_MISMATCH_WORDS};
    use serde_json::json;

    pub(crate) fn signed(ca: &Ca, mut policy: Value) -> Value {
        let body = crate::meet_org_policy::signer_policy_body(policy.as_object().unwrap());
        policy["policy_sig"] = json!(pj::b64(&ca.key.sign(body.as_bytes())));
        policy
    }

    pub(crate) struct Site {
        pub relay: Arc<Relay>,
        pub client: Arc<rustls::ClientConfig>,
        ca: Ca,
    }

    impl Site {
        pub fn new() -> Self {
            let ca = Ca::new("Lucid Meet CA");
            let dir = dir("profile");
            let server = Key::new();
            let cert = ca.leaf(&[2], "localhost", None, &[], &server, false);
            let held = signed(&ca, json!({"v": 4, "government": true}));
            std::fs::write(dir.join("state.json"), json!({"ext": {"pc": {"v": 1, "signer_policy": held}}}).to_string()).unwrap();
            let file = |name: &str, data: String| {
                let path = dir.join(name);
                std::fs::write(&path, data).unwrap();
                path.to_string_lossy().into_owned()
            };
            let relay = test_relay(Settings {
                state_dir: dir.to_string_lossy().into_owned(), client_ca: file("ca.pem", ca.pem()),
                cert: file("server.pem", pem("CERTIFICATE", &cert)), key: file("server.key", server.key_pem()), ..Default::default()
            });
            relay.hub.pc_configure(&relay.settings);
            let client = client_config(Some(&relay.settings.client_ca), None).unwrap();
            Self { relay, client, ca }
        }

        pub fn set_government(&self, on: bool) {
            let policy = signed(&self.ca, json!({"v": 4, "government": on}));
            self.relay.hub.pc_take_policies(None, Some(&policy), None, None);
        }
    }

    impl Drop for Site {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.relay.settings.state_dir);
        }
    }

    pub(crate) fn request(client: &Arc<rustls::ClientConfig>, method: &str, path: &str, serve: impl FnOnce(TcpStream, SocketAddr) + Send) -> Response {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::scope(|s| {
            s.spawn(move || {
                let (tcp, peer) = listener.accept().unwrap();
                serve(tcp, peer);
            });
            let body = (method == "POST").then_some(&b"{}"[..]);
            https_request_via(client, "127.0.0.1", "localhost", port, 5.0, method, path, &[("Content-Type", "application/json".into())], body, &|_| Ok(()), 65536).unwrap()
        })
    }

    pub(crate) fn refused(answer: &Response) {
        assert_eq!(answer.status, 503);
        assert_eq!(serde_json::from_slice::<Value>(&answer.body).unwrap(), json!({"error": GOV_MISMATCH_WORDS}));
    }

    #[test]
    fn dod1_restored_profile_must_be_well_formed_and_signed_by_the_configured_root() {
        let site = Site::new();
        let s = &site.relay.settings;
        let path = Path::new(&s.state_dir).join("state.json");
        let valid = signed(&site.ca, json!({"v": 3}));
        let wrong_root = signed(&Ca::new("Other CA"), json!({"v": 3}));
        let malformed = signed(&site.ca, json!({"v": 4, "government": "false"}));
        for (held, blocked) in [(wrong_root, true), (malformed, true), (json!("damaged"), true), (valid, false)] {
            std::fs::write(&path, json!({"ext": {"pc": {"v": 1, "signer_policy": held}}}).to_string()).unwrap();
            let hub = Hub::new(Some(PathBuf::from(&s.state_dir)), &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
            hub.pc_configure(s);
            assert_eq!(hub.precheck(None).gov_mismatch, blocked);
        }
    }

    #[test]
    fn dod1_device_only_get_health_survives_a_profile_mismatch() {
        let site = Site::new();
        let s = &site.relay.settings;
        *site.relay.tls.write() = tls_config(s).unwrap();
        let device = Key::new();
        let leaf = site.ca.leaf(&[3], "Ann", Some("ann@x.org"), &["urn:lucid-meet:device:0123456789abcdef"], &device, true);
        let cert = Path::new(&s.state_dir).join("device.pem");
        let key = Path::new(&s.state_dir).join("device.key");
        std::fs::write(&cert, pem("CERTIFICATE", &leaf)).unwrap();
        std::fs::write(&key, device.key_pem()).unwrap();
        let client = client_config(Some(&s.client_ca), Some((cert.to_str().unwrap(), key.to_str().unwrap()))).unwrap();
        let call = |method, path| request(&client, method, path, |tcp, peer| serve_conn(site.relay.clone(), tcp, peer));
        assert_eq!(call("GET", "/healthz").status, 200);
        refused(&call("POST", "/healthz"));
        refused(&call("GET", "/v1/whoami"));
        refused(&call("POST", "/v1/hello"));
        site.set_government(false);
        let me = call("GET", "/v1/whoami");
        assert_eq!(me.status, 200);
        assert_eq!(serde_json::from_slice::<Value>(&me.body).unwrap()["principal"], "ann@x.org");
        site.set_government(true);
        refused(&call("GET", "/v1/whoami"));
    }
}

/// A Meeting Hub relay for tests: no listener, no signer, no gate; `s` as given plus a console certificate.
#[cfg(test)]
pub(crate) fn test_relay(s: Settings) -> Arc<Relay> {
    use crate::meet_console_port::tests::{self_signed, temp};
    let (cert, key) = self_signed("relay.example.org");
    let s = Settings { console_cert: temp("c.crt", &cert), console_key: temp("c.key", &key), ..s };
    let tls = crate::meet_tls::console_tls_config(&s).unwrap();
    let links = Arc::new(LinkStats::new());
    let dir = (!s.state_dir.is_empty()).then(|| PathBuf::from(&s.state_dir));
    let hub = Arc::new(Hub::new(dir, &s.admins, 168.0, 30.0, 365.0, None, links.clone()));
    let console = Console::new(&s, links).unwrap();
    Arc::new(Relay {
        settings: s,
        profile: hub.pc_profile_gate(),
        hub,
        tls: RwLock::new(tls),
        files: Mutex::new(()),
        refusals: RefusalLog::new(),
        outdated_logged: Mutex::new(HashMap::new()),
        console,
        turn_secret: vec![7; 16],
        last_fetch: Mutex::new(-1e9),
        last_check: Mutex::new(-1e9),
        pc_last_crl_check: Mutex::new(-1e9),
        admin_console: OnceLock::new(),
        fleet: OnceLock::new(),
    })
}
