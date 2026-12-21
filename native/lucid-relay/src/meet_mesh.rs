// MR-2a 5 (docs/multi-relay/plan-mr2a.md): the mesh transport of a `cluster.mode = "mesh"` node.
//
// Relays reach each other over mutual TLS on the main port with their relay-client certificates. The callee pins the
// caller by the SHA-256 of its certificate's key against the held v2 directory (`relays-v2.json`): an unknown pin,
// the node's own pin or no directory and the route does not exist (404); a node the relay book refuses gets 403
// `over-license`. Every authenticated call, either direction, refused ones too, is "heard" for relay counting.
//
//   GET /v1/mesh/changes?from=<origin>&have=<gen>&wait=<0..25>   whole batches of `from` above `have` (long poll);
//                                                                 the caller's acknowledgment and heartbeat
//   GET /v1/mesh/status                                          role, epoch, coordinator, applied, heads, heard
//   GET /v1/mesh/snapshot                                        the applied vector and the set listing (caught up)
//   GET /v1/mesh/file?path=<path>&sha256=<hex>                   the bytes at that hash (409 when changed)
//
// A replica tails the coordinator's origin (long poll, then at once again), stores every batch in its own log and
// applies it (meet_mesh_log.rs). A batch whose term starts after more than the replica holds is preceded by a catch-up
// of the missing origins from any node; one that starts below what it holds (writes nobody adopted), a 410 and a
// fresh node bootstrap from a snapshot. The coordinator commits every save through the log (`CoordSink`), tracks the
// acknowledgments for the majority fence (6.3) and merges what the nodes it probes heard (7.1).

use crate::meet::{kv, log_error, log_info, log_warn, Settings};
use crate::meet_cluster::{Answer, Candidate, Cluster, HttpsPeer, MeshView, Role, SetStore, MESH_TOP, TOP_FILES};
use crate::meet_hub::journal::{ChangeSink, MeshMark};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_mesh_log::{self as mlog, Batch, Kind, Log, LogSink, ReadError};
use crate::meet_relays::MeshNode;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const ROUTES: [&str; 4] = ["/v1/mesh/changes", "/v1/mesh/status", "/v1/mesh/snapshot", "/v1/mesh/file"];
/// 5.2: the longest long poll.
const WAIT_MAX: u64 = 25;
/// 5.2: a `changes` answer holds whole batches up to this size (one larger batch alone).
const CHANGES_MAX: usize = 16 << 20;
/// What a JSON answer may be: a `changes` answer whose one batch is at the 64 MiB hard cap, base64 and quoting included.
const ANSWER_MAX: usize = 96 << 20;
/// 5.3: probe timeouts.
const PROBE_TIMEOUT: f64 = 3.0;
/// 5.3: every node but the coordinator is probed this often.
const PROBE_ALL: Duration = Duration::from_secs(30);
/// The missing-file fetch and log pruning run this often.
const MISSING_EVERY: Duration = Duration::from_secs(30);
const PRUNE_EVERY: Duration = Duration::from_secs(600);
/// The largest file a snapshot may list (the relay keeps files of at most 4 GiB).
const FILE_MAX: u64 = 5 << 30;
const BOOTSTRAP_DIR: &str = "mesh/bootstrap";
const OVER_WORDS: &str = "This relay is refused from the mesh: the Meeting Hub license covers fewer relays.";

/// A 403 is the relay book's refusal only with its code: a node not (yet, or no longer) in mesh mode answers a relay
/// certificate 403 on every route, and that must not stop this replica for good (live test 2026-12-04).
fn over_license(answer: &Value) -> bool {
    answer.get("code").and_then(Value::as_str) == Some("over-license")
}
const SET_FOLDERS: [&str; 3] = ["files", "emoji", "photos"];

fn now_ms() -> i64 {
    crate::codec::now_ms() as i64
}

fn now_s() -> i64 {
    pj::now() as i64
}

fn json_answer(status: u16, body: Value) -> Answer {
    Answer::Json(status, body.as_object().cloned().unwrap_or_default())
}

fn not_found() -> Answer {
    Answer::Json(404, obj([("error", Value::from("unknown path"))]))
}

/// Exit 0 for systemd to start the relay in its new role (tests only log it).
fn restart(why: &str) {
    log_warn(&format!("mesh.restart why={}", kv(why)));
    #[cfg(not(test))]
    crate::meet::request_restart();
}

/// The directory node a client certificate is, by its key pin (none without a held v2 directory).
pub fn caller(state_dir: &Path, der: Option<&[u8]>) -> Option<MeshNode> {
    let cert = crate::meet_x509::Cert::from_der(der?)?;
    let pin = crate::codec::b64u(&crate::codec::sha256(&cert.spki));
    let d = crate::meet_relays::mesh(state_dir)?;
    crate::meet_relays::node_of_pin(&d, &pin).cloned()
}

/// A path a snapshot or a file request may name: the snapshot's state, a top-level doc of the set (not `state.json`),
/// or one file directly in `files/`, `emoji/`, `photos/`.
fn set_path(path: &str) -> bool {
    if path == mlog::SNAPSHOT_STATE {
        return true;
    }
    if TOP_FILES.iter().chain(MESH_TOP.iter()).any(|t| *t == path && *t != "state.json") {
        return true;
    }
    let Some((sub, name)) = path.split_once('/') else { return false };
    SET_FOLDERS.contains(&sub) && !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']) && name != ".."
}

fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Writes into a file, refusing more than `limit` bytes, hashing as it goes.
struct HashFile {
    file: std::fs::File,
    ctx: aws_lc_rs::digest::Context,
    n: u64,
    limit: u64,
}

impl HashFile {
    fn new(file: std::fs::File, limit: u64) -> HashFile {
        HashFile { file, ctx: aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256), n: 0, limit }
    }

    fn finish(self) -> (std::fs::File, u64, String) {
        (self.file, self.n, crate::codec::hex(self.ctx.finish().as_ref()))
    }
}

impl Write for HashFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.n + buf.len() as u64 > self.limit {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "longer than its declared size"));
        }
        let k = self.file.write(buf)?;
        self.ctx.update(&buf[..k]);
        self.n += k as u64;
        Ok(k)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Counts what passes, so a failed fetch that wrote nothing can be asked of another node.
struct Counted<'a> {
    out: &'a mut dyn Write,
    n: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let k = self.out.write(buf)?;
        self.n += k as u64;
        Ok(k)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

fn hash_file(path: &Path) -> Option<(String, u64)> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut buf = vec![0u8; 64 << 10];
    let mut n = 0u64;
    loop {
        let k = std::io::Read::read(&mut f, &mut buf).ok()?;
        if k == 0 {
            break;
        }
        ctx.update(&buf[..k]);
        n += k as u64;
    }
    Some((crate::codec::hex(ctx.finish().as_ref()), n))
}

// ── reaching a node ──────────────────────────────────────────────────────────────────────────────────────────

/// One node of the mesh as this node reaches it.
pub trait MeshPeer: Send + Sync {
    /// One GET of a mesh route answered with JSON: its status and body.
    fn get(&self, path: &str, query: &[(&str, String)], timeout: f64) -> Result<(u16, Value), String>;
    /// `GET /v1/mesh/file` streamed into `out` (which refuses more than `size` bytes): the status.
    fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<u16, String>;
}

/// A node over mutual TLS: `HttpsPeer`'s client certificate, trust anchor and streaming, the node's `server` as the TLS
/// name and `address` as the connect target.
pub struct HttpsMeshPeer {
    peer: HttpsPeer,
    client_ca: String,
    cert: String,
    key: String,
    host: String,
    port: u16,
    address: String,
    cfg: Mutex<Option<Arc<rustls::ClientConfig>>>,
}

impl HttpsMeshPeer {
    pub fn new(s: &Settings, c: &crate::meet_cluster::ClusterSettings, n: &MeshNode) -> HttpsMeshPeer {
        HttpsMeshPeer {
            peer: HttpsPeer::to_node(s, c, &n.server, n.port, &n.address),
            client_ca: s.client_ca.clone(),
            cert: c.client_cert.clone(),
            key: c.client_key.clone(),
            host: n.server.clone(),
            port: n.port,
            address: if n.address.is_empty() { n.server.clone() } else { n.address.clone() },
            cfg: Mutex::new(None),
        }
    }

    fn config(&self) -> Result<Arc<rustls::ClientConfig>, String> {
        let mut held = self.cfg.lock();
        if let Some(cfg) = held.as_ref() {
            return Ok(cfg.clone());
        }
        let cfg = crate::meet_tls::client_config(Some(&self.client_ca), Some((&self.cert, &self.key))).map_err(|e| format!("the cluster client certificate does not load: {e}"))?;
        *held = Some(cfg.clone());
        Ok(cfg)
    }
}

fn target(path: &str, query: &[(&str, String)]) -> String {
    let q: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
    if q.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", q.join("&"))
    }
}

impl MeshPeer for HttpsMeshPeer {
    fn get(&self, path: &str, query: &[(&str, String)], timeout: f64) -> Result<(u16, Value), String> {
        let cfg = self.config()?;
        let r = crate::meet_tls::https_request_via(&cfg, &self.address, &self.host, self.port, timeout, "GET", &target(path, query), &[], None, &|_| Ok(()), ANSWER_MAX)
            .map_err(|e| format!("the relay {} did not answer ({})", self.host, e.unwrap_or_else(|w| w)))?;
        let v: Value = serde_json::from_slice(&r.body).map_err(|_| format!("the relay {} answered HTTP {} without JSON", self.host, r.status))?;
        Ok((r.status, v))
    }

    fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<u16, String> {
        self.peer.stream(&target("/v1/mesh/file", &[("path", path.to_string()), ("sha256", sha256.to_string())]), size, out)
    }
}

pub(crate) type Connect = Box<dyn Fn(&MeshNode) -> Arc<dyn MeshPeer> + Send + Sync>;

// ── the mesh of this node ────────────────────────────────────────────────────────────────────────────────────

/// The last status a node answered.
#[derive(Clone)]
struct Seen {
    /// This cluster's monotonic seconds.
    at: f64,
    wall: i64,
    status: Value,
}

#[derive(Default)]
struct View {
    coordinator: Option<String>,
    /// When the coordinator last answered (this cluster's clock).
    heard: Option<f64>,
    /// The coordinator's head of its own origin, as last seen.
    head: u64,
    seen: BTreeMap<String, Seen>,
    /// The nodes that answered the latest 6.2 probe (`MeshView::probe`).
    responders: Vec<String>,
    /// When this replica last applied a batch.
    applied_at: Option<i64>,
    pull_error: Option<String>,
    /// The relay book refuses this node (a node answered 403).
    refused: bool,
}

/// Why one pull did not apply.
#[derive(Debug)]
enum PullErr {
    /// 410, or the state holds writes no term adopted: bootstrap.
    Snapshot(String),
    /// The term starts after more than this node holds: the origins to catch up to.
    Behind(BTreeMap<String, u64>),
    Refused,
    Other(String),
}

impl PullErr {
    fn words(&self) -> String {
        match self {
            PullErr::Snapshot(w) | PullErr::Other(w) => w.clone(),
            PullErr::Behind(after) => format!("behind the start of the term ({})", pj::dumps_compact(&json!(after))),
            PullErr::Refused => OVER_WORDS.to_string(),
        }
    }
}

pub struct Mesh {
    cluster: Weak<Cluster>,
    node: String,
    id: String,
    dir: PathBuf,
    lease_s: u64,
    log: Arc<Log>,
    roots: Vec<Vec<u8>>,
    connect: Connect,
    /// The directory version the peers were made for, and the peers.
    peers: Mutex<(u64, HashMap<String, Arc<dyn MeshPeer>>)>,
    /// Per origin, the last gen the state on disk holds.
    applied: Mutex<BTreeMap<String, u64>>,
    /// The state holds nothing replicated yet (a new node, or one whose set was moved aside): bootstrap first.
    fresh: AtomicBool,
    /// One pull, apply or bootstrap at a time.
    sync: Mutex<()>,
    view: Mutex<View>,
    /// The highest `have` of this node's own origin each node acknowledged.
    acks: Mutex<HashMap<String, u64>>,
    /// This node's batches not yet acknowledged by a majority: (gen, committed at, this cluster's clock).
    commits: Mutex<VecDeque<(u64, f64)>>,
    handing: AtomicBool,
}

impl Mesh {
    pub(crate) fn stop_polls(&self) {
        self.log.stop_polls();
    }

    pub(crate) fn new(c: &Arc<Cluster>, log: Arc<Log>, roots: Vec<Vec<u8>>, connect: Connect, applied: BTreeMap<String, u64>, fresh: bool) -> Arc<Mesh> {
        Arc::new(Mesh {
            cluster: Arc::downgrade(c),
            node: c.cfg.node.clone(),
            id: c.cfg.id.clone(),
            dir: c.dir.clone(),
            lease_s: c.cfg.lease_s,
            log,
            roots,
            connect,
            peers: Mutex::new((0, HashMap::new())),
            fresh: AtomicBool::new(fresh || applied.is_empty()),
            applied: Mutex::new(applied),
            sync: Mutex::new(()),
            view: Mutex::new(View::default()),
            acks: Mutex::new(HashMap::new()),
            commits: Mutex::new(VecDeque::new()),
            handing: AtomicBool::new(false),
        })
    }

    fn cluster(&self) -> Result<Arc<Cluster>, String> {
        self.cluster.upgrade().ok_or_else(|| "the cluster node is gone".to_string())
    }

    fn now(&self) -> f64 {
        self.cluster.upgrade().map_or_else(pj::mono, |c| c.now())
    }

    fn role(&self) -> Role {
        self.cluster.upgrade().map_or(Role::Standby, |c| c.role())
    }

    fn tick_s(&self) -> f64 {
        (self.lease_s / 3).max(2) as f64
    }

    fn directory(&self) -> Option<crate::meet_relays::MeshDirectory> {
        crate::meet_relays::mesh(&self.dir)
    }

    fn peer(&self, node: &str) -> Option<Arc<dyn MeshPeer>> {
        let d = self.directory()?;
        let mut held = self.peers.lock();
        if held.0 != d.version {
            let map = d.nodes.iter().filter(|n| n.id != self.node).map(|n| (n.id.clone(), (self.connect)(n))).collect();
            *held = (d.version, map);
        }
        held.1.get(node).cloned()
    }

    /// The other nodes of the directory: the coordinator first, then by priority and id.
    fn others(&self) -> Vec<MeshNode> {
        let Some(d) = self.directory() else { return Vec::new() };
        let coord = self.view.lock().coordinator.clone();
        let mut nodes: Vec<MeshNode> = d.nodes.into_iter().filter(|n| n.id != self.node).collect();
        nodes.sort_by(|a, b| (Some(&b.id) == coord.as_ref()).cmp(&(Some(&a.id) == coord.as_ref())).then(a.priority.cmp(&b.priority)).then_with(|| a.id.cmp(&b.id)));
        nodes
    }

    pub fn applied(&self) -> BTreeMap<String, u64> {
        self.applied.lock().clone()
    }

    fn coordinator_name(&self) -> Option<String> {
        if matches!(self.role(), Role::Active | Role::Fenced) {
            return Some(self.node.clone());
        }
        self.view.lock().coordinator.clone()
    }

    /// 4.7: this node's applied gen of the coordinator's origin is the coordinator's head as last seen.
    fn caught_up(&self) -> bool {
        if matches!(self.role(), Role::Active | Role::Fenced) {
            return true;
        }
        if self.fresh.load(Ordering::SeqCst) {
            return false;
        }
        let v = self.view.lock();
        let Some(coord) = v.coordinator.clone() else { return false };
        self.applied.lock().get(&coord).copied().unwrap_or(0) >= v.head
    }

    fn refused_here(&self) -> bool {
        self.view.lock().refused || crate::meet_relay_count::refused(&self.dir).contains(&self.node)
    }

    fn heard(&self, node: &str) {
        crate::meet_relay_count::note_heard(&self.dir, node, now_ms());
    }

    // ── the routes (5.2) ──

    fn changes(&self, caller: &str, q: &dyn Fn(&str) -> String) -> Answer {
        let from = q("from");
        if !crate::meet_cluster::word_ok(&from) {
            return json_answer(400, json!({"ok": false, "error": "from must name a node"}));
        }
        let have = q("have").parse::<u64>().unwrap_or(0);
        let wait = q("wait").parse::<u64>().unwrap_or(0).min(WAIT_MAX);
        self.log.note_ack(caller, &from, have, now_s());
        if from == self.node {
            let mut acks = self.acks.lock();
            let e = acks.entry(caller.to_string()).or_insert(0);
            *e = (*e).max(have);
        }
        if wait > 0 {
            self.log.wait(&from, have, Duration::from_secs(wait));
        }
        match self.log.read(&from, have, CHANGES_MAX) {
            Err(ReadError::Gone { oldest }) => json_answer(410, json!({"ok": false, "code": "snapshot-needed", "oldest": oldest, "error": "the changes after this gen are no longer held; bootstrap from a snapshot"})),
            Err(ReadError::Io(e)) => json_answer(500, json!({"ok": false, "error": e})),
            Ok((batches, more)) => {
                let head = self.log.heads().get(&from).copied().unwrap_or(0);
                let epoch = self.cluster.upgrade().map_or(0, |c| c.epoch());
                json_answer(
                    200,
                    json!({"ok": true, "cluster": self.id, "node": self.node, "epoch": epoch, "origin": from, "head": head,
                           "batches": batches.iter().map(mlog::batch_json).collect::<Vec<_>>(), "more": more}),
                )
            }
        }
    }

    /// `GET /v1/mesh/status` (5.2).
    pub fn status_body(&self) -> Obj {
        let c = self.cluster.upgrade();
        let now = self.now();
        let coordinator = self.coordinator_name();
        let age = if coordinator.as_deref() == Some(self.node.as_str()) { Some(0.0) } else { self.view.lock().heard.map(|h| (now - h).max(0.0)) };
        let heard: BTreeMap<String, i64> = crate::meet_relay_count::heard(&self.dir).into_iter().map(|(k, ms)| (k, ms / 1000)).collect();
        obj([
            ("ok", Value::Bool(true)),
            ("cluster", Value::from(self.id.clone())),
            ("node", Value::from(self.node.clone())),
            ("mode", Value::from("mesh")),
            ("role", Value::from(c.as_ref().map_or("standby", |c| c.role().word()))),
            ("epoch", Value::from(c.as_ref().map_or(0, |c| c.epoch()))),
            ("coordinator", coordinator.map_or(Value::Null, Value::from)),
            ("applied", json!(self.applied())),
            ("heads", json!(self.log.heads())),
            ("heard", json!(heard)),
            ("caughtUp", Value::Bool(self.caught_up())),
            ("eligible", Value::Bool(self.eligible())),
            ("coordinatorAgeS", age.map_or(Value::Null, Value::from)),
            ("handoverTo", c.as_ref().and_then(|c| c.handover_target()).map_or(Value::Null, Value::from)),
            ("at", Value::from(now_s())),
        ])
    }

    fn snapshot_answer(&self) -> Answer {
        if !self.caught_up() {
            return json_answer(503, json!({"ok": false, "code": "not-caught-up", "error": "this relay has not caught up with the coordinator"}));
        }
        let store = match self.cluster() {
            Ok(c) => c,
            Err(e) => return json_answer(503, json!({"ok": false, "error": e})),
        };
        match mlog::snapshot(&self.dir, &*store) {
            Ok(s) => json_answer(
                200,
                json!({"ok": true, "cluster": self.id, "node": self.node, "epoch": s.epoch, "applied": s.applied,
                       "files": s.files.iter().map(|f| json!({"path": f.path, "size": f.size, "sha256": f.sha256})).collect::<Vec<_>>()}),
            ),
            Err(e) => json_answer(500, json!({"ok": false, "error": e})),
        }
    }

    fn file_answer(&self, path: &str, sha256: &str) -> Answer {
        if !set_path(path) {
            return not_found();
        }
        let changed = || json_answer(409, json!({"ok": false, "error": "the file changed since it was listed"}));
        if path == mlog::SNAPSHOT_STATE {
            let full = self.dir.join(path);
            return match hash_file(&full) {
                Some((h, _)) if h == sha256 => match std::fs::File::open(&full).and_then(|f| f.metadata().map(|m| (f, m.len()))) {
                    Ok((f, n)) => Answer::File(f, n),
                    Err(_) => changed(),
                },
                _ => changed(),
            };
        }
        match self.cluster().ok().and_then(|c| c.set_store().open(path, sha256)) {
            Some((f, n)) => Answer::File(f, n),
            None => changed(),
        }
    }

    // ── pulling (4.4, 4.5, 4.7) ──

    /// One batch into the log and the state, exactly once.
    fn take(&self, batch: &Batch, source: &str) -> Result<(), PullErr> {
        let c = self.cluster().map_err(PullErr::Other)?;
        let _held = self.sync.lock();
        self.log.store(batch).map_err(PullErr::Other)?;
        let files = Fetch { mesh: self, first: source.to_string() };
        if let Err(e) = mlog::apply(&self.dir, batch, c.set_store(), &files, &self.roots, &self.id, &self.node) {
            if e.starts_with("ahead") {
                return Err(PullErr::Snapshot(e));
            }
            if e.starts_with("behind") {
                let after = batch.iter().find(|c| c.kind == Kind::Epoch).and_then(|c| c.body.get("after")).and_then(Value::as_object);
                let after = after.map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect()).unwrap_or_default();
                return Err(PullErr::Behind(after));
            }
            return Err(PullErr::Other(e));
        }
        let (origin, last) = (batch[0].origin.clone(), batch[batch.len() - 1].gen);
        {
            let mut a = self.applied.lock();
            let e = a.entry(origin).or_insert(0);
            *e = (*e).max(last);
        }
        let mut v = self.view.lock();
        v.applied_at = Some(now_s());
        if let Some(coord) = batch.iter().find(|c| c.kind == Kind::Epoch).and_then(|c| c.body.get("coordinator")).and_then(Value::as_str) {
            if coord != self.node {
                v.coordinator = Some(coord.to_string());
            }
        }
        Ok(())
    }

    /// One `changes` request of `origin` to `node` from `have`, its batches taken up to `upto` (a term's `after`).
    pub(crate) fn pull_from(&self, node: &str, origin: &str, have: u64, wait: u64, upto: Option<u64>) -> Result<usize, String> {
        self.pull_from_raw(node, origin, have, wait, upto).map_err(|e| e.words())
    }

    fn pull_from_raw(&self, node: &str, origin: &str, have: u64, wait: u64, upto: Option<u64>) -> Result<usize, PullErr> {
        let peer = self.peer(node).ok_or_else(|| PullErr::Other(format!("the relay {node} is not in the mesh directory")))?;
        let (status, v) = peer.get("/v1/mesh/changes", &[("from", origin.to_string()), ("have", have.to_string()), ("wait", wait.to_string())], wait as f64 + 20.0).map_err(PullErr::Other)?;
        let _active = crate::meet::begin_request().ok_or_else(|| PullErr::Other("relay stopping".into()))?;
        self.heard(node);
        match status {
            200 => {}
            410 => return Err(PullErr::Snapshot(format!("the relay {node} no longer holds the changes of {origin} after {have}"))),
            403 if over_license(&v) => {
                self.view.lock().refused = true;
                return Err(PullErr::Refused);
            }
            _ => return Err(PullErr::Other(format!("the relay {node} answered HTTP {status}: {}", v.get("error").and_then(Value::as_str).unwrap_or("")))),
        }
        self.view.lock().refused = false;
        if v.get("cluster").and_then(Value::as_str) != Some(self.id.as_str()) {
            return Err(PullErr::Other(format!("the relay {node} answers for another cluster")));
        }
        let head = v.get("head").and_then(Value::as_u64).unwrap_or(0);
        {
            let mut view = self.view.lock();
            if view.coordinator.as_deref() == Some(node) && origin == node {
                view.heard = Some(self.now());
                view.head = view.head.max(head);
            }
        }
        let mut n = 0;
        for b in v.get("batches").and_then(Value::as_array).into_iter().flatten() {
            let batch = mlog::batch_of(b).map_err(|e| PullErr::Other(format!("the relay {node} sent a bad batch: {e}")))?;
            if batch[0].origin != origin {
                return Err(PullErr::Other(format!("the relay {node} sent a batch of another origin")));
            }
            if upto.is_some_and(|u| batch[batch.len() - 1].gen > u) {
                break;
            }
            self.take(&batch, node)?;
            n += 1;
        }
        Ok(n)
    }

    /// 4.5 behind: every origin of `after` brought up to exactly its gen, from any node.
    fn catch_origins(&self, after: &BTreeMap<String, u64>) -> Result<(), String> {
        for (origin, want) in after {
            let mut tries = 0;
            loop {
                let have = self.applied.lock().get(origin).copied().unwrap_or(0);
                if have >= *want {
                    break;
                }
                tries += 1;
                if tries > 64 {
                    return Err(format!("could not catch up {origin} to {want}"));
                }
                let mut order: Vec<String> = self.others().into_iter().map(|n| n.id).collect();
                if let Some(i) = order.iter().position(|n| n == origin) {
                    let o = order.remove(i);
                    order.insert(0, o);
                }
                let mut moved = false;
                let mut last = format!("no relay holds the changes of {origin} up to {want}");
                for node in order {
                    match self.pull_from_raw(&node, origin, have, 0, Some(*want)) {
                        Ok(k) if k > 0 => {
                            moved = true;
                            break;
                        }
                        Ok(_) => {}
                        Err(e) => last = e.words(),
                    }
                }
                if !moved {
                    return Err(last);
                }
            }
        }
        Ok(())
    }

    /// One step of the tail (5.3): the coordinator's origin from the coordinator, catching up or bootstrapping as the
    /// answer requires. Ok: the batches applied.
    pub(crate) fn pull_once(&self, wait: u64) -> Result<usize, String> {
        if self.role() != Role::Standby {
            return Ok(0);
        }
        if self.refused_here() {
            return Err(OVER_WORDS.to_string());
        }
        let coord = self.view.lock().coordinator.clone().ok_or("no coordinator is known yet")?;
        if self.fresh.load(Ordering::SeqCst) {
            self.bootstrap()?;
        }
        for _ in 0..4 {
            let have = self.applied.lock().get(&coord).copied().unwrap_or(0);
            match self.pull_from_raw(&coord, &coord, have, wait, None) {
                Ok(n) => return Ok(n),
                Err(PullErr::Behind(after)) => self.catch_origins(&after)?,
                Err(PullErr::Snapshot(why)) => {
                    log_warn(&format!("mesh.bootstrap-needed why={}", kv(&why)));
                    self.bootstrap()?;
                }
                Err(e) => return Err(e.words()),
            }
        }
        Err("the pull did not settle".into())
    }

    /// 4.7: a snapshot of any healthy node (the coordinator first), its files fetched and checked, installed (the
    /// current set moved aside), the log rebased on it.
    pub(crate) fn bootstrap(&self) -> Result<(), String> {
        let mut last = "no relay of the mesh answers".to_string();
        for n in self.others() {
            match self.bootstrap_from(&n.id) {
                Ok(()) => return Ok(()),
                Err(e) => last = e,
            }
        }
        Err(format!("cannot bootstrap: {last}"))
    }

    fn bootstrap_from(&self, node: &str) -> Result<(), String> {
        let peer = self.peer(node).ok_or_else(|| format!("the relay {node} is not in the mesh directory"))?;
        let (status, v) = peer.get("/v1/mesh/snapshot", &[], 30.0)?;
        self.heard(node);
        if status != 200 || v.get("cluster").and_then(Value::as_str) != Some(self.id.as_str()) {
            return Err(format!("the relay {node} gave no snapshot (HTTP {status})"));
        }
        let files = v.get("files").and_then(Value::as_array).ok_or_else(|| format!("the snapshot of {node} lists no files"))?;
        let staged = self.dir.join(BOOTSTRAP_DIR);
        let _ = std::fs::remove_dir_all(&staged);
        let mut has_state = false;
        for f in files {
            let (Some(path), Some(size), Some(sha)) = (f.get("path").and_then(Value::as_str), f.get("size").and_then(Value::as_u64), f.get("sha256").and_then(Value::as_str)) else {
                return Err(format!("the snapshot of {node} lists a malformed file"));
            };
            if !set_path(path) || size > FILE_MAX {
                return Err(format!("the snapshot of {node} lists {path}, outside the mesh set"));
            }
            has_state |= path == mlog::SNAPSHOT_STATE;
            let to = staged.join(path);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot stage {path}: {e}"))?;
            }
            let file = std::fs::File::create(&to).map_err(|e| format!("cannot stage {path}: {e}"))?;
            let mut sink = HashFile::new(file, size);
            match peer.file(path, sha, size, &mut sink)? {
                200 => {}
                code => return Err(format!("the relay {node} answered HTTP {code} for {path}")),
            }
            let (file, n, hash) = sink.finish();
            if n != size || hash != sha {
                return Err(format!("{path} arrived damaged"));
            }
            file.sync_all().map_err(|e| format!("cannot stage {path}: {e}"))?;
        }
        if !has_state {
            return Err(format!("the snapshot of {node} has no state"));
        }
        let _active = crate::meet::begin_request().ok_or("relay stopping")?;
        let _held = self.sync.lock();
        let applied = mlog::install(&self.dir, &staged)?;
        self.log.rebase(&applied)?;
        *self.applied.lock() = applied.clone();
        self.fresh.store(false, Ordering::SeqCst);
        self.view.lock().applied_at = Some(now_s());
        log_info(&format!("mesh.bootstrapped from={node} applied={}", pj::dumps_compact(&json!(applied))));
        Ok(())
    }

    /// Files announced to this node but not fetched (larger than 16 MiB, or gone at the source meanwhile).
    pub(crate) fn fetch_missing(&self) {
        let Ok(c) = self.cluster() else { return };
        for f in mlog::missing(&self.dir) {
            let src = Fetch { mesh: self, first: self.view.lock().coordinator.clone().unwrap_or_default() };
            match c.set_store().put(&f.path, f.size, &f.sha256, &mut |w: &mut dyn Write| mlog::FileSource::fetch(&src, &f.path, &f.sha256, f.size, w)) {
                Ok(true) => mlog::missing_done(&self.dir, &f.path),
                Ok(false) => {}
                Err(e) => log_warn(&format!("mesh.missing-failed path={} why={}", kv(&f.path), kv(&e))),
            }
        }
    }

    // ── the coordinator (4.3, 6.3) ──

    fn committed(&self, mark: &MeshMark) {
        {
            let mut a = self.applied.lock();
            a.insert(mark.origin.clone(), mark.gen);
        }
        self.commits.lock().push_back((mark.gen, self.now()));
    }

    // ── probes (5.3) ──

    fn probe_node(&self, n: &MeshNode) -> Option<Value> {
        let peer = self.peer(&n.id)?;
        let got = peer.get("/v1/mesh/status", &[], PROBE_TIMEOUT);
        let (status, v) = got.ok()?;
        self.heard(&n.id);
        if status == 403 && over_license(&v) {
            self.view.lock().refused = true;
            return None;
        }
        if status != 200 || v.get("node").and_then(Value::as_str) != Some(n.id.as_str()) || v.get("cluster").and_then(Value::as_str) != Some(self.id.as_str()) {
            return None;
        }
        // every node holds the replicated relay book: a node that answers does not refuse this one (any more)
        self.view.lock().refused = false;
        let now = self.now();
        let own_epoch = self.cluster.upgrade().map_or(0, |c| c.epoch());
        // A fenced coordinator still leads its term: it fenced for want of acknowledgments (6.3) and unfences only when
        // the replicas tail it again, so they follow it as they follow an active one.
        let active = matches!(v.get("role").and_then(Value::as_str), Some("active" | "fenced")) && v.get("epoch").and_then(Value::as_u64).unwrap_or(0) >= own_epoch;
        {
            let mut view = self.view.lock();
            view.seen.insert(n.id.clone(), Seen { at: now, wall: now_s(), status: v.clone() });
            if active {
                view.coordinator = Some(n.id.clone());
                view.heard = Some(now);
                view.head = view.head.max(v.get("heads").and_then(|h| h.get(&n.id)).and_then(Value::as_u64).unwrap_or(0));
            } else if view.coordinator.is_none() {
                view.coordinator = v.get("coordinator").and_then(Value::as_str).filter(|c| *c != self.node).map(str::to_string);
            }
        }
        // 7.1: the coordinator merges what every node it probes heard
        if self.role() == Role::Active {
            let reported: BTreeMap<String, i64> = v.get("heard").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, s)| Some((k.clone(), s.as_i64()? * 1000))).collect();
            crate::meet_relay_count::merge_heard(&self.dir, &reported);
        }
        // 6.7 handover: the coordinator names this node; it takes the lease the coordinator releases
        if active && v.get("handoverTo").and_then(Value::as_str) == Some(self.node.as_str()) && self.role() == Role::Standby && !self.handing.swap(true, Ordering::SeqCst) {
            let epoch = v.get("epoch").and_then(Value::as_u64).unwrap_or(0);
            if let Some(c) = self.cluster.upgrade() {
                log_info(&format!("mesh.handover-target node={} from={} epoch={epoch}", self.node, n.id));
                match c.handover_take(epoch) {
                    Ok(_) => restart("the coordinator handed over"),
                    Err(e) => {
                        log_error(&format!("cluster.promote-failed why={}", kv(&e)));
                        self.handing.store(false, Ordering::SeqCst);
                    }
                }
            }
        }
        Some(v)
    }

    /// One probe round: the coordinator (every node while none is known, while the known one is silent, or with `all`).
    pub(crate) fn probe_round(&self, all: bool) -> Vec<(MeshNode, Value)> {
        let coord = self.coordinator_name();
        // A replica must find a new coordinator well within lease_s: one its replicas do not tail fences for want of
        // acknowledgments (6.3). So while the known coordinator is silent for two ticks, every node is asked.
        let silent = coord.as_deref() != Some(self.node.as_str()) && self.view.lock().heard.is_none_or(|h| self.now() - h > 2.0 * self.tick_s());
        let all = all || silent;
        let nodes: Vec<MeshNode> = self.others().into_iter().filter(|n| all || coord.is_none() || coord.as_deref() == Some(n.id.as_str())).collect();
        std::thread::scope(|s| {
            let hs: Vec<_> = nodes.into_iter().map(|n| s.spawn(move || self.probe_node(&n).map(|v| (n, v)))).collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        })
    }
}

/// Where `apply` fetches a file: the node that sent the batch first, then the others; a node that failed before
/// writing a byte hands over to the next.
struct Fetch<'a> {
    mesh: &'a Mesh,
    first: String,
}

impl mlog::FileSource for Fetch<'_> {
    fn fetch(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<bool, String> {
        let mut order: Vec<String> = self.mesh.others().into_iter().map(|n| n.id).collect();
        if let Some(i) = order.iter().position(|n| *n == self.first) {
            let o = order.remove(i);
            order.insert(0, o);
        }
        let (mut changed, mut last) = (false, format!("no relay holds {path}"));
        for node in order {
            let Some(peer) = self.mesh.peer(&node) else { continue };
            let mut counted = Counted { out: &mut *out, n: 0 };
            let got = peer.file(path, sha256, size, &mut counted);
            let wrote = counted.n;
            match got {
                Ok(200) => {
                    self.mesh.heard(&node);
                    return Ok(true);
                }
                Ok(409) if wrote == 0 => {
                    self.mesh.heard(&node);
                    changed = true;
                }
                Ok(code) if wrote == 0 => last = format!("the relay {node} answered HTTP {code} for {path}"),
                Err(e) if wrote == 0 => last = e,
                Ok(code) => return Err(format!("the relay {node} answered HTTP {code} for {path}")),
                Err(e) => return Err(e),
            }
        }
        if changed {
            Ok(false)
        } else {
            Err(last)
        }
    }
}

impl MeshView for Mesh {
    fn route(&self, method: &str, path: &str, query: &[(String, String)], der: Option<&[u8]>) -> Option<Answer> {
        if !path.starts_with("/v1/mesh/") {
            return None;
        }
        // 5.1: only the other nodes of the held v2 directory; anyone else finds no route
        let Some(from) = caller(&self.dir, der).filter(|n| n.id != self.node) else { return Some(not_found()) };
        if method != "GET" || !ROUTES.contains(&path) {
            return Some(not_found());
        }
        self.heard(&from.id);
        if crate::meet_relay_count::refused(&self.dir).contains(&from.id) {
            return Some(json_answer(403, json!({"ok": false, "code": "over-license", "error": OVER_WORDS})));
        }
        let q = |k: &str| query.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        Some(match path {
            "/v1/mesh/changes" => self.changes(&from.id, &q),
            "/v1/mesh/status" => Answer::Json(200, self.status_body()),
            "/v1/mesh/snapshot" => self.snapshot_answer(),
            _ => self.file_answer(&q("path"), &q("sha256")),
        })
    }

    fn coordinator(&self) -> Option<String> {
        self.view.lock().coordinator.clone()
    }

    fn coordinator_heard(&self) -> Option<f64> {
        self.view.lock().heard
    }

    fn eligible(&self) -> bool {
        let Some(d) = self.directory() else { return false };
        if !d.nodes.iter().any(|n| n.id == self.node) {
            return false;
        }
        // 3.2: with a client (v1) directory held, only its nodes may coordinate
        let held = crate::meet_relays::get(&self.dir);
        if let Some(wire) = held.get("directory").filter(|w| w.is_object()) {
            if !crate::meet_relays::routes(wire).iter().any(|r| r.id == self.node) {
                return false;
            }
        }
        !self.refused_here() && !self.fresh.load(Ordering::SeqCst) && !self.applied.lock().is_empty()
    }

    fn probe(&self) -> (usize, usize, Vec<Candidate>, bool) {
        let Some(d) = self.directory() else { return (1, 1, Vec::new(), false) };
        let refused = crate::meet_relay_count::refused(&self.dir);
        let coord = self.view.lock().coordinator.clone().unwrap_or_default();
        let answers = self.probe_round(true);
        self.view.lock().responders = answers.iter().map(|(n, _)| n.id.clone()).collect();
        let priority = |id: &str| d.nodes.iter().find(|n| n.id == id).map_or(u64::MAX, |n| n.priority);
        let mut candidates = Vec::new();
        if self.eligible() {
            candidates.push(Candidate { node: self.node.clone(), applied: self.applied.lock().get(&coord).copied().unwrap_or(0), priority: priority(&self.node) });
        }
        let window = 2.0 * self.tick_s();
        let mut heard = false;
        for (n, v) in &answers {
            heard |= v.get("role").and_then(Value::as_str) == Some("active") || v.get("coordinatorAgeS").and_then(Value::as_f64).is_some_and(|a| a <= window);
            if v.get("eligible") == Some(&Value::Bool(true)) && !refused.contains(&n.id) {
                let applied = v.get("applied").and_then(|a| a.get(&coord)).and_then(Value::as_u64).unwrap_or(0);
                candidates.push(Candidate { node: n.id.clone(), applied, priority: n.priority });
            }
        }
        (answers.len() + 1, d.nodes.len().max(1), candidates, heard)
    }

    fn unacked_age(&self) -> Option<f64> {
        let size = self.directory().map_or(1, |d| d.nodes.len());
        if size < 3 || self.role() == Role::Standby {
            return None;
        }
        let majority = size / 2 + 1;
        let acks = self.acks.lock().clone();
        let mut commits = self.commits.lock();
        while let Some((gen, _)) = commits.front() {
            if acks.values().filter(|have| **have >= *gen).count() + 1 >= majority {
                commits.pop_front();
            } else {
                break;
            }
        }
        commits.front().map(|(_, at)| (self.now() - at).max(0.0))
    }

    fn catch_up(&self, budget: Duration) -> Result<BTreeMap<String, u64>, String> {
        let deadline = Instant::now() + budget;
        let Some(coord) = self.view.lock().coordinator.clone() else { return Ok(self.applied()) };
        // 6.2 step 5: only the responders of the latest probe, never the coordinator being replaced (its cached status
        // may name batches no one else holds; those are the writes of the lease window, lost by design)
        let mut failed: Vec<String> = Vec::new();
        let mut last_err = None;
        loop {
            let have = self.applied.lock().get(&coord).copied().unwrap_or(0);
            let best = {
                let v = self.view.lock();
                v.responders
                    .iter()
                    .filter(|n| **n != coord && **n != self.node && !failed.contains(n))
                    .filter_map(|n| {
                        let st = &v.seen.get(n)?.status;
                        let applied = st.get("applied").and_then(|a| a.get(&coord)).and_then(Value::as_u64).unwrap_or(0);
                        let head = st.get("heads").and_then(|h| h.get(&coord)).and_then(Value::as_u64).unwrap_or(0);
                        Some((n.clone(), applied.max(head)))
                    })
                    .filter(|(_, g)| *g > have)
                    .max_by_key(|(_, g)| *g)
            };
            let Some((node, head)) = best else {
                // nobody that answers is ahead: caught up, unless the only ones ahead failed
                return match last_err {
                    Some(e) => Err(e),
                    None => Ok(self.applied()),
                };
            };
            if Instant::now() >= deadline {
                return Err(format!("caught up {coord} to {have} of {head} within {} s", budget.as_secs_f64()));
            }
            match self.pull_from_raw(&node, &coord, have, 0, None) {
                Ok(0) => failed.push(node),
                Ok(_) => {}
                Err(PullErr::Behind(after)) => self.catch_origins(&after)?,
                Err(e) => {
                    last_err = Some(e.words());
                    failed.push(node);
                }
            }
        }
    }

    fn rejoin_keeps_state(&self, epoch: u64) -> bool {
        let own = self.log.heads().get(&self.node).copied().unwrap_or(0);
        if own == 0 {
            return true;
        }
        let start = mlog::gen_of(epoch, 0);
        // the node that coordinates the term holds its `epoch` entry first
        for n in self.others() {
            let Some(peer) = self.peer(&n.id) else { continue };
            let Ok((200, v)) = peer.get("/v1/mesh/changes", &[("from", n.id.clone()), ("have", start.to_string()), ("wait", "0".into())], PROBE_TIMEOUT) else { continue };
            self.heard(&n.id);
            let first = v.get("batches").and_then(|b| b.get(0)).and_then(|b| b.get(0));
            let Some(e) = first.filter(|e| e.get("kind").and_then(Value::as_str) == Some("epoch")) else { continue };
            if e.get("body").and_then(|b| b.get("epoch")).and_then(Value::as_u64) != Some(epoch) {
                continue;
            }
            let after = e.get("body").and_then(|b| b.get("after")).and_then(|a| a.get(&self.node)).and_then(Value::as_u64).unwrap_or(0);
            return own <= after;
        }
        false
    }

    fn handover_acked(&self, to: &str) -> bool {
        let head = self.log.heads().get(&self.node).copied().unwrap_or(0);
        self.acks.lock().get(to).is_some_and(|have| *have >= head)
    }

    fn status(&self) -> Obj {
        let coord = self.coordinator_name();
        let applied = self.applied();
        let heads = self.log.heads();
        let generation = coord.as_ref().and_then(|c| applied.get(c).copied());
        let lag = if matches!(self.role(), Role::Active | Role::Fenced) {
            Some(self.unacked_age().unwrap_or(0.0).round() as i64)
        } else {
            self.view.lock().applied_at.map(|at| (now_s() - at).max(0))
        };
        let refused = crate::meet_relay_count::refused(&self.dir);
        let d = self.directory();
        let caught_up = self.caught_up();
        let v = self.view.lock();
        let head = coord.as_ref().map_or(0, |c| if *c == self.node { heads.get(c).copied().unwrap_or(0) } else { v.head });
        let peers: Vec<Value> = d
            .iter()
            .flat_map(|d| d.nodes.iter())
            .filter(|n| n.id != self.node)
            .take(crate::meet_relays::NODES_MAX)
            .map(|n| {
                let s = v.seen.get(&n.id);
                let st = s.map(|s| &s.status);
                let their = coord.as_ref().and_then(|c| st.and_then(|st| st.get("applied")).and_then(|a| a.get(c)).and_then(Value::as_u64));
                json!({"node": n.id, "region": n.region, "role": st.and_then(|s| s.get("role")).cloned().unwrap_or(Value::Null),
                       "epoch": st.and_then(|s| s.get("epoch")).cloned().unwrap_or(Value::Null), "heardAt": s.map(|s| s.wall),
                       "applied": their, "lagGen": their.map(|g| head.saturating_sub(g)), "refused": refused.contains(&n.id)})
            })
            .collect();
        obj([
            ("generation", json!(generation)),
            ("lagS", json!(lag)),
            ("meshDirectoryVersion", json!(d.as_ref().map(|d| d.version))),
            ("applied", json!(applied)),
            ("heads", json!(heads)),
            ("peers", Value::Array(peers)),
            ("filesMissing", Value::from(mlog::missing(&self.dir).len())),
            ("pullError", json!(v.pull_error)),
            ("relaysError", json!(mlog::relays_error(&self.dir))),
            ("caughtUp", Value::Bool(caught_up)),
        ])
    }
}

/// The coordinator's save hook: the change log's sink, the batch recorded for the majority fence.
struct CoordSink {
    inner: LogSink,
    mesh: Weak<Mesh>,
}

impl ChangeSink for CoordSink {
    fn commit(&self, ops: &[Value]) -> Result<Option<MeshMark>, String> {
        let r = self.inner.commit(ops);
        if let (Ok(Some(mark)), Some(m)) = (&r, self.mesh.upgrade()) {
            m.committed(mark);
        }
        r
    }
}

/// 4.3: the sink a coordinator's hub saves through (`Hub::set_change_sink`). A coordinator that steps down restarts
/// (6.7), so the sink lives exactly as long as its term.
pub fn coordinator_sink(m: &Arc<Mesh>, c: &Arc<Cluster>) -> Arc<dyn ChangeSink> {
    let e = c.clone();
    let store: Arc<dyn SetStore> = c.clone();
    Arc::new(CoordSink { inner: LogSink::new(m.log.clone(), store, Box::new(move || e.epoch())), mesh: Arc::downgrade(m) })
}

// ── start (9.2: Cluster::open -> Log::open, recover -> Hub::new -> sink -> meet_cluster::start -> meet_mesh::start) ──

/// Before `Hub::new`: the log store, and every batch it holds above the state applied (4.4). A replica whose state
/// is gone (new, or moved aside) applies nothing: its log is rebased to empty and it bootstraps. Ok(true): bootstrap.
pub fn recover_at_start(c: &Cluster, s: &Settings) -> Result<(Arc<Log>, bool), String> {
    let log = Log::open(&c.dir, &c.cfg.node)?;
    let has_state = c.dir.join("state.json").is_file();
    if c.role() == Role::Standby && !has_state {
        log.rebase(&BTreeMap::new())?;
        return Ok((log, true));
    }
    let roots = crate::meet_cluster::org_roots(&s.client_ca);
    match mlog::recover(&c.dir, &log, c.set_store(), &roots, &c.cfg.id, &c.cfg.node) {
        Ok(0) => {}
        Ok(n) => log_info(&format!("mesh.recovered batches={n}")),
        Err(e) if c.role() == Role::Standby => {
            log_warn(&format!("mesh.recover-failed why={}; bootstrapping", kv(&e)));
            return Ok((log, true));
        }
        Err(e) => return Err(format!("the change log cannot be applied: {e}")),
    }
    // A replica whose state names more than its own log holds got that state outside the mesh (a pair-mode copy of a
    // state that once had a mesh mark). Pulling on from it would skip what changed outside every batch: bootstrap.
    if c.role() == Role::Standby {
        let applied = crate::meet_hub::journal::read_state(&c.dir).map(|st| crate::meet_hub::journal::applied_of(&st)).unwrap_or_default();
        let heads = log.heads();
        if let Some((origin, gen)) = applied.iter().find(|(o, g)| heads.get(*o).copied().unwrap_or(0) < **g) {
            log_warn(&format!("mesh.unlogged-state origin={origin} applied={gen} logged={}; bootstrapping", heads.get(origin).copied().unwrap_or(0)));
            log.rebase(&BTreeMap::new())?;
            return Ok((log, true));
        }
    }
    Ok((log, false))
}

/// After `Hub::new`: the mesh of this node, set on the cluster (before `meet_cluster::start`, whose first witness
/// round may ask it).
pub fn open(c: &Arc<Cluster>, s: &Settings, log: Arc<Log>, applied: BTreeMap<String, u64>, fresh: bool) -> Arc<Mesh> {
    let (settings, cfg) = (s.clone(), c.cfg.clone());
    let connect: Connect = Box::new(move |n: &MeshNode| Arc::new(HttpsMeshPeer::new(&settings, &cfg, n)) as Arc<dyn MeshPeer>);
    let m = Mesh::new(c, log, crate::meet_cluster::org_roots(&s.client_ca), connect, applied, fresh);
    match crate::meet_relays::mesh(&c.dir) {
        Some(d) if d.nodes.iter().any(|n| n.id == c.cfg.node) => {}
        _ => log_warn(&format!(
            "mesh.no-directory node={} role={}: no held v2 relay directory lists this relay; {}",
            c.cfg.node,
            c.role().word(),
            if c.role() == Role::Standby { "it refuses people and waits for one" } else { "it serves alone" }
        )),
    }
    c.set_mesh(m.clone());
    m
}

/// The loops: probes every tick (every node every 30 s), the tail on a replica, missing files and log pruning.
pub fn start(m: &Arc<Mesh>) -> Result<(), String> {
    let p = m.clone();
    std::thread::Builder::new()
        .name("relay-mesh-probe".into())
        .spawn(move || {
            let mut all_at: Option<Instant> = None;
            let (mut missing_at, mut prune_at) = (Instant::now(), Instant::now());
            loop {
                let Some(active) = crate::meet::begin_request() else { return };
                let all = all_at.is_none_or(|t| t.elapsed() >= PROBE_ALL);
                if all {
                    all_at = Some(Instant::now());
                }
                p.probe_round(all);
                if missing_at.elapsed() >= MISSING_EVERY {
                    missing_at = Instant::now();
                    p.fetch_missing();
                }
                if prune_at.elapsed() >= PRUNE_EVERY {
                    prune_at = Instant::now();
                    if p.caught_up() {
                        p.log.prune(&p.applied(), now_s());
                    }
                }
                drop(active);
                std::thread::sleep(Duration::from_secs_f64(p.tick_s()));
            }
        })
        .map_err(|e| e.to_string())?;
    let t = m.clone();
    std::thread::Builder::new()
        .name("relay-mesh-pull".into())
        .spawn(move || loop {
            if t.role() != Role::Standby || t.view.lock().coordinator.is_none() {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            let r = t.pull_once(WAIT_MAX);
            let mut v = t.view.lock();
            match r {
                Ok(_) => v.pull_error = None,
                Err(e) => {
                    if v.pull_error.as_deref() != Some(e.as_str()) {
                        log_warn(&format!("mesh.pull-failed why={}", kv(&e)));
                    }
                    let refused = e == OVER_WORDS;
                    v.pull_error = Some(e);
                    drop(v);
                    std::thread::sleep(Duration::from_secs(if refused { 30 } else { 5 }));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Reaches another node's `route()` in process, presenting this node's client certificate.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;

    /// The meshes of a test, by node id.
    pub(crate) type Net = Arc<Mutex<HashMap<String, Arc<Mesh>>>>;

    pub(crate) struct LocalMeshPeer {
        pub net: Net,
        pub to: String,
        pub der: Vec<u8>,
        /// Cut off: every call fails.
        pub down: Arc<AtomicBool>,
    }

    impl LocalMeshPeer {
        fn target(&self) -> Result<Arc<Mesh>, String> {
            if self.down.load(Ordering::SeqCst) {
                return Err(format!("the relay {} did not answer", self.to));
            }
            self.net.lock().get(&self.to).cloned().ok_or_else(|| format!("the relay {} did not answer", self.to))
        }
    }

    impl MeshPeer for LocalMeshPeer {
        fn get(&self, path: &str, query: &[(&str, String)], _timeout: f64) -> Result<(u16, Value), String> {
            let q: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            match self.target()?.route("GET", path, &q, Some(&self.der)) {
                Some(Answer::Json(status, o)) => Ok((status, Value::Object(o))),
                Some(Answer::File(..)) => Err("a file where JSON was asked".into()),
                None => Ok((404, json!({"error": "unknown path"}))),
            }
        }

        fn file(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<u16, String> {
            let q = vec![("path".to_string(), path.to_string()), ("sha256".to_string(), sha256.to_string())];
            match self.target()?.route("GET", "/v1/mesh/file", &q, Some(&self.der)) {
                Some(Answer::File(mut f, n)) => {
                    if n != size {
                        return Err("the answer is not the bytes listed".into());
                    }
                    std::io::copy(&mut f, out).map_err(|e| e.to_string())?;
                    Ok(200)
                }
                Some(Answer::Json(status, _)) => Ok(status),
                None => Ok(404),
            }
        }
    }

    /// The connector of a node presenting `der`, reaching the meshes of `net`; `down` cuts this node off.
    pub(crate) fn connect(net: Net, der: Vec<u8>, down: Arc<AtomicBool>) -> Connect {
        Box::new(move |n: &MeshNode| Arc::new(LocalMeshPeer { net: net.clone(), to: n.id.clone(), der: der.clone(), down: down.clone() }) as Arc<dyn MeshPeer>)
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{connect, Net};
    use super::*;
    use crate::console_webauthn::testkit::{test_root_der, test_root_key};
    use crate::meet_cluster::{ClusterSettings, Topology};
    use crate::meet_hub::journal;
    use crate::meet_tls::testpki::{Ca, Key};
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::{Signature, SigningKey};

    const ID: &str = "emertins-meet";

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("meet-mesh-{name}-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn pin(der: &[u8]) -> String {
        crate::codec::b64u(&crate::codec::sha256(&crate::meet_x509::Cert::from_der(der).unwrap().spki))
    }

    fn sign_v2(directory: Value, key: &SigningKey) -> Value {
        let sig: Signature = key.sign(&crate::meet_relays::signed_bytes_v2(&directory).unwrap());
        json!({"directory": directory, "sig": pj::b64(sig.to_der().as_bytes())})
    }

    fn directory(version: u64, nodes: &[(&str, &str, u64)]) -> Value {
        let nodes: Vec<Value> = nodes
            .iter()
            .map(|(id, pin, prio)| json!({"id": id, "server": format!("{id}.emertins.com"), "port": 443, "region": "home", "priority": prio, "spki_sha256": pin}))
            .collect();
        sign_v2(
            json!({"v": 2, "typ": "lucid-meet-relay-directory", "cluster": ID, "version": version, "issued": "2026-11-26T04:00:00Z", "expires": "2027-11-26T04:00:00Z", "nodes": nodes}),
            &test_root_key(),
        )
    }

    /// A replica whose state names a gen its own log never held (a pair-mode copy of a state that once had a mesh mark)
    /// bootstraps at start instead of pulling on from that gen, which would skip what changed outside every batch.
    #[test]
    fn a_replica_whose_state_was_copied_outside_the_mesh_bootstraps_at_start() {
        let dir = scratch("unlogged");
        let applied: BTreeMap<String, u64> = [("a".to_string(), mlog::gen_of(10, 33))].into();
        std::fs::write(dir.join("state.json"), json!({"v": 2, "mesh": {"applied": applied, "epoch": 10}}).to_string()).unwrap();
        let cfg = ClusterSettings {
            id: ID.into(),
            node: "b".into(),
            role: Role::Standby,
            topology: Topology::Mesh,
            client_cert: "/c.crt".into(),
            client_key: "/c.key".into(),
            witness_file: String::new(),
            lease_s: 10,
            promote_after_s: 15,
            auto_promote: true,
        };
        let c = Cluster::open(&cfg, &dir).unwrap();
        let (log, bootstrap) = recover_at_start(&c, &Settings::default()).unwrap();
        assert!(bootstrap, "the copied state is not trusted");
        assert!(log.heads().is_empty());
        // what a bootstrap leaves: the log rebased on the installed state, which the next start trusts
        log.rebase(&applied).unwrap();
        drop(log);
        let (_, bootstrap) = recover_at_start(&c, &Settings::default()).unwrap();
        assert!(!bootstrap, "a log that holds the state's gens is trusted");
        let _ = std::fs::remove_dir_all(dir);
    }

    struct Node {
        c: Arc<Cluster>,
        m: Arc<Mesh>,
        dir: PathBuf,
        down: Arc<AtomicBool>,
    }

    struct World {
        net: Net,
        nodes: BTreeMap<String, Node>,
        ders: BTreeMap<String, Vec<u8>>,
        ca: Ca,
    }

    impl World {
        /// Nodes `(id, role)`, priorities 10, 20, 30..., one signed v2 directory with their pins in every state folder.
        fn new(spec: &[(&str, Role)]) -> World {
            let ca = Ca::new("Relay Client CA");
            let ders: BTreeMap<String, Vec<u8>> = spec.iter().enumerate().map(|(i, (id, _))| (id.to_string(), ca.leaf(&[0x40 + i as u8], &format!("relay-{id}"), None, &[], &Key::new(), true))).collect();
            let pins: Vec<(String, String, u64)> = spec.iter().enumerate().map(|(i, (id, _))| (id.to_string(), pin(&ders[*id]), 10 * (i as u64 + 1))).collect();
            let wire = directory(1, &pins.iter().map(|(a, b, p)| (a.as_str(), b.as_str(), *p)).collect::<Vec<_>>());
            let net: Net = Arc::new(Mutex::new(HashMap::new()));
            let mut nodes = BTreeMap::new();
            for (id, role) in spec {
                let dir = scratch(id);
                std::fs::write(dir.join(crate::meet_relays::V2_FILE), wire.to_string()).unwrap();
                let cfg = ClusterSettings {
                    id: ID.into(),
                    node: id.to_string(),
                    role: *role,
                    topology: Topology::Mesh,
                    client_cert: "/c.crt".into(),
                    client_key: "/c.key".into(),
                    witness_file: String::new(),
                    lease_s: 10,
                    promote_after_s: 15,
                    auto_promote: true,
                };
                let c = Cluster::open(&cfg, &dir).unwrap();
                let log = Log::open(&dir, id).unwrap();
                let down = Arc::new(AtomicBool::new(false));
                let m = Mesh::new(&c, log, vec![test_root_der()], connect(net.clone(), ders[*id].clone(), down.clone()), BTreeMap::new(), *role == Role::Standby);
                c.set_mesh(m.clone());
                net.lock().insert(id.to_string(), m.clone());
                nodes.insert(id.to_string(), Node { c, m, dir, down });
            }
            World { net, nodes, ders, ca }
        }

        fn n(&self, id: &str) -> &Node {
            &self.nodes[id]
        }

        /// What a coordinator's save does: the batch through its sink, then the state segment naming it.
        fn commit(&self, id: &str, ops: Vec<Value>) -> MeshMark {
            let n = self.n(id);
            let sink = coordinator_sink(&n.m, &n.c);
            let mark = sink.commit(&ops).unwrap().expect("a batch");
            write_state(&n.dir, ops, &mark);
            mark
        }

        /// GET a mesh route of `on` as `der`.
        fn get(&self, on: &str, der: Option<&[u8]>, path: &str, query: &[(&str, &str)]) -> (u16, Value) {
            let q: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            match self.n(on).m.route("GET", path, &q, der) {
                Some(Answer::Json(s, o)) => (s, Value::Object(o)),
                Some(Answer::File(_, n)) => (200, json!({"file": n})),
                None => (0, Value::Null),
            }
        }
    }

    fn write_state(dir: &Path, mut ops: Vec<Value>, mark: &MeshMark) {
        if !dir.join("state.json").exists() {
            std::fs::write(dir.join("state.json"), "{}").unwrap();
        }
        ops.extend(journal::mesh_ops(mark));
        journal::append_ops(dir, ops).unwrap();
    }

    fn set(who: &str, v: i64) -> Value {
        json!(["set", ["prefs", who], {"v": v}])
    }

    fn prefs(dir: &Path) -> Value {
        Value::Object(journal::read_state(dir).unwrap()).get("prefs").cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn mesh_routes_exist_only_for_other_directory_nodes() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby), ("c", Role::Standby)]);
        let stranger = w.ca.leaf(&[0x7f], "relay-x", None, &[], &Key::new(), true);
        let person = Ca::new("Lucid Meet CA").leaf(&[0x7e], "Ann", Some("ann@x.org"), &[], &Key::new(), true);
        let own = w.ders["a"].clone();
        for path in ROUTES {
            for der in [Some(stranger.as_slice()), Some(person.as_slice()), Some(own.as_slice()), None] {
                assert_eq!(w.get("a", der, path, &[]).0, 404, "{path}");
            }
            assert_ne!(w.get("a", Some(&w.ders["b"]), path, &[("from", "a"), ("path", "files/x"), ("sha256", "00")]).0, 404, "{path}");
        }
        assert_eq!(w.get("a", Some(&w.ders["b"]), "/v1/mesh/other", &[]).0, 404);
        assert!(w.n("a").m.route("GET", "/v1/other", &[], Some(&w.ders["b"])).is_none());
        // the relay book refuses c: 403, and c is still heard (it stays counted)
        std::fs::write(w.n("a").dir.join(crate::meet_relay_count::BOOK_FILE), r#"{"v":1,"used":3,"licensed":2,"nodes":{},"clock":null,"refused":["c"]}"#).unwrap();
        let (status, body) = w.get("a", Some(&w.ders["c"]), "/v1/mesh/status", &[]);
        assert_eq!((status, body["code"].as_str()), (403, Some("over-license")));
        assert!(crate::meet_relay_count::heard(&w.n("a").dir).contains_key("c"));
        // the refused node learns it and stops tailing
        w.n("c").m.view.lock().coordinator = Some("a".into());
        w.n("c").m.fresh.store(false, Ordering::SeqCst);
        assert!(w.n("c").m.pull_once(0).is_err());
        assert!(w.n("c").m.refused_here() && !w.n("c").m.eligible());
    }

    #[test]
    fn changes_long_polls_wakes_on_commit_and_acks_feed_the_fence() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby), ("c", Role::Standby)]);
        let (a, bder) = (w.n("a").m.clone(), w.ders["b"].clone());
        let t = Instant::now();
        let poll = std::thread::spawn(move || {
            let q = vec![("from".to_string(), "a".to_string()), ("have".to_string(), "0".to_string()), ("wait".to_string(), "10".to_string())];
            match a.route("GET", "/v1/mesh/changes", &q, Some(&bder)) {
                Some(Answer::Json(200, o)) => Value::Object(o),
                _ => Value::Null,
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        let mark = w.commit("a", vec![set("ann", 1)]);
        let got = poll.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(5), "woken by the commit");
        assert_eq!(got["batches"].as_array().unwrap().len(), 1);
        assert_eq!(got["head"], mark.gen);
        // three nodes: the batch waits for a majority (a and one more)
        assert!(w.n("a").m.unacked_age().is_some());
        w.get("a", Some(&w.ders["b"]), "/v1/mesh/changes", &[("from", "a"), ("have", &mark.gen.to_string())]);
        assert_eq!(w.n("a").m.unacked_age(), None);
        // handover_acked follows the same acknowledgments
        assert!(w.n("a").m.handover_acked("b") && !w.n("a").m.handover_acked("c"));
    }

    /// Live test 2026-12-04: a 403 from a node that was briefly back in pair mode (a relay certificate is refused on
    /// every route there) stopped a replica for good. Only the coded refusal counts, and an answering node clears it.
    #[test]
    fn a_403_without_the_refusal_code_does_not_stop_a_replica() {
        assert!(over_license(&json!({"ok": false, "code": "over-license"})));
        assert!(!over_license(&json!({"error": "a relay certificate is accepted on no route of the main port"})));
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby)]);
        let mark = w.commit("a", vec![set("ann", 1)]);
        let b = &w.n("b").m;
        b.fresh.store(false, Ordering::SeqCst);
        b.view.lock().refused = true;
        assert_eq!(b.pull_once(0).unwrap_err(), OVER_WORDS);
        b.probe_round(true);
        assert!(!b.refused_here(), "the coordinator answered: nothing refuses b");
        assert_eq!(b.pull_once(0).unwrap(), 1);
        assert_eq!(b.applied()["a"], mark.gen);
    }

    #[test]
    fn a_replica_applies_in_order_and_refuses_a_gap() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby)]);
        let m1 = w.commit("a", vec![set("ann", 1)]);
        let m2 = w.commit("a", vec![set("ann", 2), set("bob", 1)]);
        let (batches, _) = w.n("a").m.log.read("a", 0, usize::MAX).unwrap();
        let b = &w.n("b").m;
        assert!(matches!(b.take(&batches[1], "a"), Err(PullErr::Other(e)) if e.contains("gap")));
        b.view.lock().coordinator = Some("a".into());
        b.fresh.store(false, Ordering::SeqCst);
        assert_eq!(b.pull_once(0).unwrap(), 2);
        assert_eq!(b.applied()["a"], m2.gen);
        assert_eq!(w.n("b").m.log.heads()["a"], m2.gen);
        assert_eq!(prefs(&w.n("b").dir), json!({"ann": {"v": 2}, "bob": {"v": 1}}));
        assert!(m1.gen < m2.gen);
        // nothing new: an empty answer
        assert_eq!(b.pull_once(0).unwrap(), 0);
    }

    #[test]
    fn a_term_behind_is_caught_up_from_a_third_node_and_ahead_bootstraps() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Active), ("c", Role::Standby)]);
        let a1 = w.commit("a", vec![set("ann", 1)]);
        let a2 = w.commit("a", vec![set("ann", 2)]);
        let (b, c) = (w.n("b").m.clone(), w.n("c").m.clone());
        // b holds both batches of a, c only the first
        assert_eq!(b.pull_from("a", "a", 0, 0, None).unwrap(), 2);
        assert_eq!(c.pull_from("a", "a", 0, 0, Some(a1.gen)).unwrap(), 1);
        // b coordinates term 2 after {a: a2}; a is gone
        let sink = LogSink::new(b.log.clone(), w.n("b").c.clone(), Box::new(|| 2));
        let bm = sink.commit(&[set("bob", 1)]).unwrap().unwrap();
        write_state(&w.n("b").dir, vec![set("bob", 1)], &bm);
        w.n("a").down.store(true, Ordering::SeqCst);
        c.view.lock().coordinator = Some("b".into());
        c.fresh.store(false, Ordering::SeqCst);
        assert!(c.pull_once(0).unwrap() >= 1);
        assert_eq!(c.applied(), BTreeMap::from([("a".to_string(), a2.gen), ("b".to_string(), bm.gen)]));
        assert_eq!(prefs(&w.n("c").dir), json!({"ann": {"v": 2}, "bob": {"v": 1}}));

        // a node ahead of the term's `after` (it holds a write nobody adopted) moves aside and bootstraps
        let w = World::new(&[("a", Role::Active), ("b", Role::Active), ("c", Role::Standby)]);
        let a1 = w.commit("a", vec![set("ann", 1)]);
        let _a2 = w.commit("a", vec![set("ann", 2)]);
        let (b, c) = (w.n("b").m.clone(), w.n("c").m.clone());
        assert_eq!(b.pull_from("a", "a", 0, 0, Some(a1.gen)).unwrap(), 1);
        assert_eq!(c.pull_from("a", "a", 0, 0, None).unwrap(), 2);
        let sink = LogSink::new(b.log.clone(), w.n("b").c.clone(), Box::new(|| 2));
        let bm = sink.commit(&[set("bob", 1)]).unwrap().unwrap();
        write_state(&w.n("b").dir, vec![set("bob", 1)], &bm);
        w.net.lock().remove("a");
        c.view.lock().coordinator = Some("b".into());
        c.fresh.store(false, Ordering::SeqCst);
        // b, the coordinator of term 2, serves the snapshot
        c.pull_once(0).unwrap();
        assert_eq!(c.applied(), BTreeMap::from([("a".to_string(), a1.gen), ("b".to_string(), bm.gen)]));
        assert_eq!(prefs(&w.n("c").dir), json!({"ann": {"v": 1}, "bob": {"v": 1}}));
        assert_eq!(c.log.heads(), c.applied(), "the log follows the snapshot");
        let aside = std::fs::read_dir(&w.n("c").dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("state.before-epoch-"));
        assert!(aside, "the unadopted state is kept aside");
    }

    #[test]
    fn a_replica_refuses_people_naming_the_coordinator_and_reports_its_status() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby), ("c", Role::Standby)]);
        let m = w.commit("a", vec![set("ann", 1)]);
        let b = &w.n("b");
        b.m.probe_round(true);
        assert_eq!(b.m.coordinator().as_deref(), Some("a"));
        let (status, body) = b.c.refusal("GET", "/v1/me").unwrap();
        assert_eq!((status, body["code"].as_str(), body["active"].as_str()), (503, Some("standby"), Some("a")));
        b.m.bootstrap().unwrap();
        assert_eq!(b.m.pull_once(0).unwrap(), 0);
        assert_eq!(b.m.applied()["a"], m.gen);
        let s = b.c.status();
        for k in ["ok", "cluster", "node", "mode", "role", "epoch", "coordinator", "generation", "lagS", "witness", "autoPromote", "directoryVersion", "directoryExpires", "meshDirectoryVersion", "applied", "peers", "filesMissing", "pullError", "relaysError"] {
            assert!(s.get(k).is_some(), "{k}");
        }
        assert_eq!((s["mode"].as_str(), s["role"].as_str(), s["coordinator"].as_str(), s["generation"].as_u64()), (Some("mesh"), Some("standby"), Some("a"), Some(m.gen)));
        assert_eq!(s["meshDirectoryVersion"], 1);
        let peers = s["peers"].as_array().unwrap();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers.iter().find(|p| p["node"] == "a").unwrap()["lagGen"], 0);
        let (st, mesh) = w.get("a", Some(&w.ders["b"]), "/v1/mesh/status", &[]);
        assert_eq!((st, mesh["role"].as_str(), mesh["coordinator"].as_str(), mesh["caughtUp"].as_bool()), (200, Some("active"), Some("a"), Some(true)));
        assert!(mesh["heard"].get("b").is_some());
        assert!(b.m.eligible());
    }

    #[test]
    fn catch_up_uses_the_freshest_responder_never_the_silent_coordinator() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby), ("c", Role::Standby)]);
        let a1 = w.commit("a", vec![set("ann", 1)]);
        let a2 = w.commit("a", vec![set("ann", 2)]);
        let a3 = w.commit("a", vec![set("ann", 3)]);
        let (b, c) = (w.n("b").m.clone(), w.n("c").m.clone());
        assert_eq!(b.pull_from("a", "a", 0, 0, Some(a2.gen)).unwrap(), 2);
        assert_eq!(c.pull_from("a", "a", 0, 0, Some(a1.gen)).unwrap(), 1);
        // c saw a with its head at a3, then a died: only b answers
        c.probe();
        assert_eq!(c.coordinator().as_deref(), Some("a"));
        assert_eq!(c.view.lock().seen["a"].status["heads"]["a"], a3.gen);
        w.net.lock().remove("a");
        let (responders, _, _, _) = c.probe();
        assert_eq!(responders, 2);
        let applied = c.catch_up(Duration::from_secs(5)).unwrap();
        assert_eq!(applied["a"], a2.gen, "up to the best responder; a3 was only on the dead coordinator");
        assert_eq!(prefs(&w.n("c").dir), json!({"ann": {"v": 2}}));
    }

    #[test]
    fn a_new_directory_on_the_coordinator_reaches_replicas_and_adds_a_pin() {
        let w = World::new(&[("a", Role::Active), ("b", Role::Standby)]);
        let d_der = w.ca.leaf(&[0x60], "relay-d", None, &[], &Key::new(), true);
        assert_eq!(w.get("b", Some(&d_der), "/v1/mesh/status", &[]).0, 404);
        let v2 = directory(2, &[("a", &pin(&w.ders["a"]), 10), ("b", &pin(&w.ders["b"]), 20), ("d", &pin(&d_der), 30)]);
        std::fs::write(w.n("a").dir.join(crate::meet_relays::V2_FILE), v2.to_string()).unwrap();
        let mark = w.commit("a", Vec::new());
        let b = &w.n("b").m;
        b.view.lock().coordinator = Some("a".into());
        b.fresh.store(false, Ordering::SeqCst);
        b.pull_once(0).unwrap();
        assert_eq!(b.applied()["a"], mark.gen);
        assert_eq!(crate::meet_relays::mesh(&w.n("b").dir).unwrap().version, 2);
        assert_eq!(mlog::relays_error(&w.n("b").dir), None);
        assert_eq!(w.get("b", Some(&d_der), "/v1/mesh/status", &[]).0, 200);
    }
}
