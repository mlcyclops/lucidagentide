// MR-2a 4: the change log of a mesh (docs/multi-relay/plan-mr2a.md 4.1 to 4.7).
//
// An entry is `{origin, gen, epoch, kind, key, body}`; a batch is the entries of one save in `gen` order, ending with
// exactly one `commit`. `gen = epoch * 2^32 + n`, `n` from 1 within a term, per origin.
//
// On disk: `mesh/log/<origin>/<first gen, 20 digits>.log`, append-only, one compact JSON line per entry, each batch
// followed by its checksum line (the sha256 hex of the batch's entry lines, newlines included: the journal's
// convention), synced per batch, a new segment past `ROLL`. A torn tail (no checksum, or one that does not match) is
// cut at open: a batch is in the log whole or not at all. `mesh/log/<origin>/floor` holds the last gen pruned (4.6).
//
// The coordinator's hub saves through `LogSink` (S3's `ChangeSink`): the set scan and the state operations become one
// batch, durable here before the journal segment that names it is written. A replica `store`s what it pulls (so it can
// serve it again) and `apply`s it: docs, files and removals first (each idempotent, by hash), then the state
// operations and the two `mesh` operations as one journal segment, so the batch is applied exactly once whatever step
// a crash interrupts.

use crate::meet::log_warn;
use crate::meet_cluster::{SetFile, SetStore, MESH_TOP, TOP_FILES};
use crate::meet_hub::journal::{self, MeshMark};
use crate::meet_json::{self as pj, Obj};
use parking_lot::{Condvar, Mutex};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// The log store under the state folder.
pub const LOG_DIR: &str = "mesh/log";
/// The snapshot a healthy node serves (4.7).
pub const SNAPSHOT_STATE: &str = "mesh/snapshot/state.json";
/// Files a replica could not fetch before its batch applied (4.4 step 2).
pub const MISSING_FILE: &str = "mesh-missing.json";
/// The set listing the coordinator's sink last committed.
const SINK_LISTING: &str = "mesh/sink-listing.json";
/// A segment rolls past this size.
const ROLL: u64 = 16 << 20;
/// The store's cap (4.6): past it the oldest segments go even when a slow node has not acknowledged them.
pub const LOG_MAX: u64 = 2 << 30;
/// A segment younger than this is kept, and a node heard within it must have acknowledged it.
const KEEP_S: i64 = 24 * 3600;
/// A doc travels inline up to this size; the relay directories up to `RELAYS_INLINE`.
const DOC_INLINE: u64 = 256 << 10;
const RELAYS_INLINE: u64 = 64 << 10;
/// A file at most this large is fetched before its batch applies; larger ones are fetched in the background.
const FETCH_NOW_MAX: u64 = 16 << 20;
/// No batch served larger than this (5.2): the caller bootstraps instead.
const BATCH_HARD_MAX: usize = 64 << 20;
/// A snapshot is remade at most this often.
const SNAPSHOT_EVERY: Duration = Duration::from_secs(60);
/// How many commit times `committed_at` remembers.
const COMMITTED_KEEP: usize = 4096;
const LOW: u64 = 0xffff_ffff;

/// `epoch << 32 | n`.
pub fn gen_of(epoch: u64, n: u64) -> u64 {
    epoch << 32 | (n & LOW)
}

/// The term a gen was written in.
fn epoch_of(gen: u64) -> u64 {
    gen >> 32
}

/// Whether a batch starting at `first` is the next one after `head` (0: none yet): the next `n` within a term, or `n`
/// 1 of a later term.
fn follows(head: u64, first: u64) -> bool {
    if epoch_of(first) == epoch_of(head) {
        first == head + 1
    } else {
        epoch_of(first) > epoch_of(head) && first & LOW == 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    State,
    Doc,
    DocDel,
    File,
    FileDel,
    Epoch,
    Commit,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::State => "state",
            Kind::Doc => "doc",
            Kind::DocDel => "doc.del",
            Kind::File => "file",
            Kind::FileDel => "file.del",
            Kind::Epoch => "epoch",
            Kind::Commit => "commit",
        }
    }

    pub fn parse(word: &str) -> Option<Kind> {
        Some(match word {
            "state" => Kind::State,
            "doc" => Kind::Doc,
            "doc.del" => Kind::DocDel,
            "file" => Kind::File,
            "file.del" => Kind::FileDel,
            "epoch" => Kind::Epoch,
            "commit" => Kind::Commit,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub origin: String,
    pub gen: u64,
    pub epoch: u64,
    pub kind: Kind,
    pub key: String,
    pub body: Value,
}

impl Change {
    pub fn to_json(&self) -> Value {
        json!({"origin": self.origin, "gen": self.gen, "epoch": self.epoch, "kind": self.kind.word(), "key": self.key, "body": self.body})
    }

    /// One entry as it travels, checked: its fields and its gen within its epoch.
    pub fn from_json(v: &Value) -> Option<Change> {
        let o = v.as_object().filter(|o| o.len() == 6)?;
        let c = Change {
            origin: o.get("origin")?.as_str().filter(|s| name_ok(s))?.to_string(),
            gen: o.get("gen")?.as_u64()?,
            epoch: o.get("epoch")?.as_u64()?,
            kind: Kind::parse(o.get("kind")?.as_str()?)?,
            key: o.get("key")?.as_str()?.to_string(),
            body: o.get("body")?.clone(),
        };
        (epoch_of(c.gen) == c.epoch && c.gen & LOW != 0).then_some(c)
    }
}

/// The entries of one save, in `gen` order, ending with exactly one `commit`.
pub type Batch = Vec<Change>;

/// A batch as it travels: its entries as JSON.
pub fn batch_json(batch: &Batch) -> Value {
    Value::Array(batch.iter().map(Change::to_json).collect())
}

/// A batch from its JSON, checked (`check`).
pub fn batch_of(v: &Value) -> Result<Batch, String> {
    let batch: Batch = v.as_array().ok_or("a batch is a list")?.iter().map(Change::from_json).collect::<Option<_>>().ok_or("a malformed entry")?;
    check(&batch)?;
    Ok(batch)
}

/// One origin, one term, consecutive gens, an `epoch` entry first only, exactly one `commit`, last.
fn check(batch: &Batch) -> Result<(), String> {
    let first = batch.first().ok_or("an empty batch")?;
    for (i, c) in batch.iter().enumerate() {
        if c.origin != first.origin || c.epoch != first.epoch || c.gen != first.gen + i as u64 {
            return Err("a batch of several origins, terms or a gap".into());
        }
        if (c.kind == Kind::Commit) != (i + 1 == batch.len()) || (c.kind == Kind::Epoch && i != 0) {
            return Err("a batch out of shape (commit last and once, epoch first)".into());
        }
    }
    Ok(())
}

/// A node id as a folder name.
fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.starts_with('.') && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn sha_hex(data: &[u8]) -> String {
    crate::codec::hex(&crate::codec::sha256(data))
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

/// `path` whole: a hidden temporary file beside it, synced, renamed, the folder synced.
fn write_durable(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut fh = opts.open(&tmp)?;
    fh.write_all(data)?;
    fh.sync_all()?;
    drop(fh);
    std::fs::rename(&tmp, path)?;
    sync_dir(dir);
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// A step at which `apply` fails as if the process died there (tests only).
    static FAULT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

fn fault(_at: &'static str) -> Result<(), String> {
    #[cfg(test)]
    if FAULT.with(|f| f.get()) == Some(_at) {
        return Err(format!("injected fault at {_at}"));
    }
    Ok(())
}

// ── the store ────────────────────────────────────────────────────────────────────────────────────────────────

/// The text of one batch on disk: its entry lines and the checksum line.
fn batch_text(batch: &Batch) -> String {
    let mut text = String::new();
    for c in batch {
        text.push_str(&pj::dumps_compact(&c.to_json()));
        text.push('\n');
    }
    let sum = sha_hex(text.as_bytes());
    text.push_str(&sum);
    text.push('\n');
    text
}

/// The whole batches of a segment file, each with its size on disk, and where the last one ends (past it: torn).
fn parse_segment(data: &[u8]) -> (Vec<(Batch, usize)>, usize) {
    let (mut out, mut good, mut start, mut pos) = (Vec::new(), 0, 0, 0);
    let mut lines: Vec<Value> = Vec::new();
    while let Some(nl) = data[pos..].iter().position(|&b| b == b'\n').map(|i| pos + i) {
        let line = &data[pos..nl];
        if line.first() == Some(&b'{') {
            let Ok(v) = serde_json::from_slice::<Value>(line) else { break };
            lines.push(v);
        } else {
            if line != sha_hex(&data[start..pos]).as_bytes() {
                break;
            }
            let Ok(batch) = batch_of(&Value::Array(std::mem::take(&mut lines))) else { break };
            out.push((batch, nl + 1 - start));
            good = nl + 1;
            start = good;
        }
        pos = nl + 1;
    }
    (out, good)
}

fn segment_name(first: u64) -> String {
    format!("{first:020}.log")
}

#[derive(Clone, Debug)]
struct Seg {
    first: u64,
    last: u64,
    path: PathBuf,
    bytes: u64,
    /// The commit time (unix s) of its last batch.
    last_at: i64,
}

#[derive(Default)]
struct Origin {
    segs: Vec<Seg>,
    /// The last gen pruned (0: none): a `have` below it is gone.
    floor: u64,
}

impl Origin {
    fn head(&self) -> u64 {
        self.segs.last().map_or(self.floor, |s| s.last)
    }
}

struct Inner {
    stopping: bool,
    origins: BTreeMap<String, Origin>,
    /// (node, origin) -> (have, unix s of the request).
    acks: HashMap<(String, String), (u64, i64)>,
    committed: BTreeMap<u64, f64>,
    roll: u64,
    cap: u64,
}

/// The change log of this node: every origin's batches it holds.
pub struct Log {
    state_dir: PathBuf,
    node: String,
    inner: Mutex<Inner>,
    grew: Condvar,
}

/// Why `read` could not answer.
#[derive(Debug, PartialEq)]
pub enum ReadError {
    /// The batches after `have` were pruned (410 `snapshot-needed`); the oldest gen still held.
    Gone { oldest: u64 },
    Io(String),
}

fn commit_at(batch: &Batch) -> i64 {
    batch.last().and_then(|c| c.body.get("at")).and_then(Value::as_i64).unwrap_or(0)
}

impl Log {
    /// The log store of `state_dir` for this `node`, its torn tails cut.
    pub fn open(state_dir: &Path, node: &str) -> Result<Arc<Log>, String> {
        if !name_ok(node) {
            return Err(format!("{node} cannot name a change log"));
        }
        let root = state_dir.join(LOG_DIR);
        std::fs::create_dir_all(&root).map_err(|e| format!("cannot make {}: {e}", root.display()))?;
        let mut inner = Inner { stopping: false, origins: BTreeMap::new(), acks: HashMap::new(), committed: BTreeMap::new(), roll: ROLL, cap: LOG_MAX };
        for e in std::fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name_ok(&name) || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let dir = e.path();
            let mut o = Origin { floor: std::fs::read_to_string(dir.join("floor")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0), segs: Vec::new() };
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "log")).collect();
            files.sort();
            for path in files {
                let data = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let (batches, good) = parse_segment(&data);
                if good < data.len() {
                    log_warn(&format!("mesh.log-torn path={} cut={}", path.display(), data.len() - good));
                    let f = std::fs::OpenOptions::new().write(true).open(&path).map_err(|e| e.to_string())?;
                    f.set_len(good as u64).and_then(|()| f.sync_all()).map_err(|e| format!("cannot cut {}: {e}", path.display()))?;
                }
                let (Some((first, _)), Some((last, _))) = (batches.first(), batches.last()) else {
                    let _ = std::fs::remove_file(&path);
                    continue;
                };
                for (b, _) in &batches {
                    note_committed(&mut inner.committed, b);
                }
                o.segs.push(Seg { first: first[0].gen, last: last[last.len() - 1].gen, path, bytes: good as u64, last_at: commit_at(last) / 1000 });
            }
            inner.origins.insert(name, o);
        }
        Ok(Arc::new(Log { state_dir: state_dir.to_path_buf(), node: node.to_string(), inner: Mutex::new(inner), grew: Condvar::new() }))
    }

    pub fn node(&self) -> &str {
        &self.node
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// Per origin, the last gen held.
    pub fn heads(&self) -> BTreeMap<String, u64> {
        self.inner.lock().origins.iter().map(|(k, o)| (k.clone(), o.head())).filter(|(_, g)| *g > 0).collect()
    }

    /// The first gen of the oldest batch held for `origin` (0: none).
    pub fn oldest(&self, origin: &str) -> u64 {
        self.inner.lock().origins.get(origin).and_then(|o| o.segs.first()).map_or(0, |s| s.first)
    }

    /// This node's batch of `entries` in term `epoch` (a `commit` added), durable before it returns. Ok(None): no
    /// entries.
    pub fn append_own(&self, epoch: u64, entries: Vec<(Kind, String, Value)>) -> Result<Option<MeshMark>, String> {
        if entries.is_empty() {
            return Ok(None);
        }
        let mut inner = self.inner.lock();
        let head = inner.origins.get(&self.node).map_or(0, Origin::head);
        if epoch < epoch_of(head) || epoch > LOW {
            return Err(format!("term {epoch} is older than this log's {}", epoch_of(head)));
        }
        let first = if epoch_of(head) == epoch && head > 0 { head + 1 } else { gen_of(epoch, 1) };
        let n = entries.len();
        let mut batch: Batch = entries.into_iter().enumerate().map(|(i, (kind, key, body))| Change { origin: self.node.clone(), gen: first + i as u64, epoch, kind, key, body }).collect();
        batch.push(Change { origin: self.node.clone(), gen: first + n as u64, epoch, kind: Kind::Commit, key: String::new(), body: json!({"entries": n, "at": crate::codec::now_ms()}) });
        check(&batch)?;
        let gen = first + n as u64;
        self.write(&mut inner, &batch)?;
        Ok(Some(MeshMark { origin: self.node.clone(), gen, epoch }))
    }

    /// A batch pulled from another node, kept to serve it again. A batch already held is fine; one that does not
    /// follow the head of its origin is refused.
    pub fn store(&self, batch: &Batch) -> Result<(), String> {
        check(batch)?;
        let mut inner = self.inner.lock();
        let head = inner.origins.get(&batch[0].origin).map_or(0, Origin::head);
        let last = batch[batch.len() - 1].gen;
        if last <= head {
            return Ok(());
        }
        if !follows(head, batch[0].gen) {
            return Err(format!("a gap in {}: {} after {head}", batch[0].origin, batch[0].gen));
        }
        self.write(&mut inner, batch)
    }

    /// Append one checked batch that follows its origin's head, synced; a failed write is cut back.
    fn write(&self, inner: &mut Inner, batch: &Batch) -> Result<(), String> {
        let origin = &batch[0].origin;
        let text = batch_text(batch);
        let dir = self.state_dir.join(LOG_DIR).join(origin);
        let roll = inner.roll;
        let o = inner.origins.entry(origin.clone()).or_default();
        let fresh = o.segs.last().is_none_or(|s| s.bytes >= roll);
        let path = if fresh { dir.join(segment_name(batch[0].gen)) } else { o.segs[o.segs.len() - 1].path.clone() };
        let failed = |e: std::io::Error| format!("cannot append to {}: {e}", path.display());
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(failed)?;
        let before = f.metadata().map_err(failed)?.len();
        if let Err(e) = f.write_all(text.as_bytes()).and_then(|()| f.sync_all()) {
            let _ = f.set_len(before);
            return Err(failed(e));
        }
        if fresh {
            sync_dir(&dir);
            sync_dir(&self.state_dir.join(LOG_DIR));
        }
        let (last, at) = (batch[batch.len() - 1].gen, commit_at(batch) / 1000);
        if fresh {
            o.segs.push(Seg { first: batch[0].gen, last, path, bytes: text.len() as u64, last_at: at });
        } else if let Some(s) = o.segs.last_mut() {
            s.last = last;
            s.bytes += text.len() as u64;
            s.last_at = at;
        }
        note_committed(&mut inner.committed, batch);
        self.grew.notify_all();
        Ok(())
    }

    /// The whole batches of `origin` after `after` (a batch end), at most `max_bytes` unless the first alone is larger;
    /// `more` when more are held.
    pub fn read(&self, origin: &str, after: u64, max_bytes: usize) -> Result<(Vec<Batch>, bool), ReadError> {
        let (segs, floor) = {
            let inner = self.inner.lock();
            match inner.origins.get(origin) {
                Some(o) => (o.segs.clone(), o.floor),
                None => return Ok((Vec::new(), false)),
            }
        };
        let oldest = segs.first().map_or(floor + 1, |s| s.first);
        if after < floor {
            return Err(ReadError::Gone { oldest });
        }
        let (mut out, mut size) = (Vec::new(), 0usize);
        for s in segs.iter().filter(|s| s.last > after) {
            let data = std::fs::read(&s.path).map_err(|e| ReadError::Io(format!("cannot read {}: {e}", s.path.display())))?;
            for (batch, n) in parse_segment(&data).0.into_iter().filter(|(b, _)| b[b.len() - 1].gen > after) {
                if batch[0].gen <= after {
                    return Err(ReadError::Io(format!("{after} is not the end of a batch of {origin}")));
                }
                if out.is_empty() && n > BATCH_HARD_MAX {
                    return Err(ReadError::Gone { oldest });
                }
                if !out.is_empty() && size + n > max_bytes {
                    return Ok((out, true));
                }
                size += n;
                out.push(batch);
            }
        }
        Ok((out, false))
    }

    pub(crate) fn stop_polls(&self) {
        self.inner.lock().stopping = true;
        self.grew.notify_all();
    }

    /// Until `origin` holds batches above `after`, at most `timeout`: whether it does.
    pub fn wait(&self, origin: &str, after: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut inner = self.inner.lock();
        loop {
            if inner.origins.get(origin).map_or(0, Origin::head) > after {
                return true;
            }
            if inner.stopping || self.grew.wait_until(&mut inner, deadline).timed_out() {
                return inner.origins.get(origin).map_or(0, Origin::head) > after;
            }
        }
    }

    /// A `changes` request of `node`: it holds `origin` up to `have` (4.6, 5.2).
    pub fn note_ack(&self, node: &str, origin: &str, have: u64, at_s: i64) {
        let mut inner = self.inner.lock();
        let e = inner.acks.entry((node.to_string(), origin.to_string())).or_insert((have, at_s));
        *e = (have.max(e.0), at_s.max(e.1));
    }

    /// When (unix s) the batch ending at `gen` was committed, while remembered.
    pub fn committed_at(&self, gen: u64) -> Option<f64> {
        self.inner.lock().committed.get(&gen).copied()
    }

    /// 4.6: drop the segments every node heard in the last 24 h has acknowledged, older than 24 h and covered by the
    /// newest `snapshot` (applied vector); then, past the cap, the oldest whatever the acknowledgments. The last
    /// segment of an origin always stays (it holds the head).
    pub fn prune(&self, snapshot: &BTreeMap<String, u64>, now_s: i64) {
        let mut inner = self.inner.lock();
        let Inner { origins, acks, cap, .. } = &mut *inner;
        let mut gone: Vec<(String, Seg)> = Vec::new();
        for (name, o) in origins.iter_mut() {
            while o.segs.len() > 1 {
                let s = &o.segs[0];
                let acked = acks.iter().filter(|((_, og), (_, at))| og == name && now_s - at < KEEP_S).all(|(_, (have, _))| *have >= s.last);
                if now_s - s.last_at < KEEP_S || !acked || snapshot.get(name).is_none_or(|g| *g < s.last) {
                    break;
                }
                gone.push((name.clone(), o.segs.remove(0)));
            }
        }
        let mut total: u64 = origins.values().flat_map(|o| &o.segs).map(|s| s.bytes).sum();
        while total > *cap {
            let Some(name) = origins.iter().filter(|(_, o)| o.segs.len() > 1).min_by_key(|(_, o)| o.segs[0].last_at).map(|(k, _)| k.clone()) else { break };
            let s = origins.get_mut(&name).map(|o| o.segs.remove(0)).expect("listed");
            log_warn(&format!("mesh.log-cap origin={name} last={} bytes={}", s.last, s.bytes));
            total -= s.bytes;
            gone.push((name, s));
        }
        for (name, s) in gone {
            let o = origins.get_mut(&name).expect("listed");
            o.floor = o.floor.max(s.last);
            let dir = self.state_dir.join(LOG_DIR).join(&name);
            if let Err(e) = write_durable(&dir.join("floor"), o.floor.to_string().as_bytes()) {
                log_warn(&format!("mesh.log-floor origin={name} why={e}"));
            }
            if let Err(e) = std::fs::remove_file(&s.path) {
                log_warn(&format!("mesh.log-prune path={} why={e}", s.path.display()));
            }
        }
    }

    /// 4.7 after `install`: the log starts again at the installed state's `applied` vector. Every origin's segments
    /// move into `mesh/log-aside/<unix ms>/<origin>/`, its floor becomes `applied[origin]` (0 when absent), its
    /// acknowledgments go. Then `heads()` is `applied` (nonzero), `read(origin, applied[origin])` is empty and `store`
    /// takes the batch that follows. The floor is written before the segments move, so a crash between leaves the
    /// stale segments above it (a later `rebase` moves them).
    pub fn rebase(&self, applied: &BTreeMap<String, u64>) -> Result<(), String> {
        let mut inner = self.inner.lock();
        let names: Vec<String> = inner.origins.keys().chain(applied.keys()).filter(|o| name_ok(o)).cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let aside = self.state_dir.join("mesh/log-aside").join(crate::codec::now_ms().to_string());
        for name in names {
            let floor = applied.get(&name).copied().unwrap_or(0);
            let dir = self.state_dir.join(LOG_DIR).join(&name);
            write_durable(&dir.join("floor"), floor.to_string().as_bytes()).map_err(|e| format!("cannot rebase the log of {name}: {e}"))?;
            let o = inner.origins.entry(name.clone()).or_default();
            if !o.segs.is_empty() {
                let to = aside.join(&name);
                std::fs::create_dir_all(&to).map_err(|e| format!("cannot rebase the log of {name}: {e}"))?;
                for s in o.segs.drain(..) {
                    let target = to.join(s.path.file_name().unwrap_or_default());
                    std::fs::rename(&s.path, &target).map_err(|e| format!("cannot move {} aside: {e}", s.path.display()))?;
                }
                sync_dir(&dir);
            }
            o.floor = floor;
            inner.acks.retain(|(_, og), _| *og != name);
        }
        inner.committed.clear();
        self.grew.notify_all();
        Ok(())
    }

    #[cfg(test)]
    fn set_limits(&self, roll: u64, cap: u64) {
        let mut inner = self.inner.lock();
        inner.roll = roll;
        inner.cap = cap;
    }
}

fn note_committed(committed: &mut BTreeMap<u64, f64>, batch: &Batch) {
    committed.insert(batch[batch.len() - 1].gen, commit_at(batch) as f64 / 1000.0);
    while committed.len() > COMMITTED_KEEP {
        committed.pop_first();
    }
}

// ── the coordinator's sink (4.3) ─────────────────────────────────────────────────────────────────────────────

type Listing = BTreeMap<String, (u64, String)>;

struct SinkState {
    /// What the last batch announced of the set.
    listing: Listing,
    /// The term the last batch was written in.
    term: u64,
}

/// The coordinator's `ChangeSink`: the set scan against what it last committed, then the save's state operations, as
/// one batch of this node's origin. The first batch of a term starts with its `epoch` entry (and is made even when
/// nothing else changed, so the replicas learn the term).
pub struct LogSink {
    log: Arc<Log>,
    store: Arc<dyn SetStore>,
    epoch: Box<dyn Fn() -> u64 + Send + Sync>,
    state: Mutex<SinkState>,
}

impl LogSink {
    pub fn new(log: Arc<Log>, store: Arc<dyn SetStore>, epoch: Box<dyn Fn() -> u64 + Send + Sync>) -> LogSink {
        let listing = std::fs::read(log.state_dir.join(SINK_LISTING))
            .ok()
            .and_then(|d| serde_json::from_slice::<Value>(&d).ok())
            .and_then(|v| v.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), (v.get(0)?.as_u64()?, v.get(1)?.as_str()?.to_string())))).collect()))
            .unwrap_or_default();
        let term = log.heads().get(&log.node).map_or(0, |g| epoch_of(*g));
        LogSink { log, store, epoch, state: Mutex::new(SinkState { listing, term }) }
    }

    /// The doc and file entries that bring `was` to `now`: docs, doc removals, files, file removals.
    fn scan(&self, was: &Listing, now: &Listing) -> Vec<(Kind, String, Value)> {
        let mut out = Vec::new();
        for files in [false, true] {
            let ours = |p: &String| p.contains('/') == files;
            for (path, (size, sha)) in now.iter().filter(|(p, _)| ours(p)) {
                if was.get(path) == Some(&(*size, sha.clone())) {
                    continue;
                }
                if files {
                    out.push((Kind::File, path.clone(), json!({"size": size, "sha256": sha})));
                    continue;
                }
                let limit = if path.starts_with("relays") { RELAYS_INLINE } else { DOC_INLINE };
                match self.store.read(path).filter(|d| d.len() as u64 <= limit) {
                    Some(data) => out.push((Kind::Doc, path.clone(), json!({"size": data.len(), "sha256": sha_hex(&data), "b64": pj::b64(&data)}))),
                    None => log_warn(&format!("mesh.doc-skipped path={path} size={size}")),
                }
            }
            for path in was.keys().filter(|p| ours(p) && !now.contains_key(*p)) {
                out.push((if files { Kind::FileDel } else { Kind::DocDel }, path.clone(), Value::Null));
            }
        }
        out
    }
}

/// A state operation's key: the first two path elements joined by `/`.
fn op_key(op: &Value) -> String {
    op.get(1).and_then(Value::as_array).map(|p| p.iter().take(2).filter_map(Value::as_str).collect::<Vec<_>>().join("/")).unwrap_or_default()
}

impl journal::ChangeSink for LogSink {
    fn commit(&self, ops: &[Value]) -> Result<Option<MeshMark>, String> {
        let mut st = self.state.lock();
        let epoch = (self.epoch)();
        let now: Listing = self.store.list().into_iter().map(|f| (f.path, (f.size, f.sha256))).collect();
        let mut entries = Vec::new();
        if epoch != st.term {
            entries.push((Kind::Epoch, "epoch".to_string(), json!({"epoch": epoch, "coordinator": self.log.node, "after": self.log.heads()})));
        }
        entries.extend(self.scan(&st.listing, &now));
        entries.extend(ops.iter().map(|op| (Kind::State, op_key(op), op.clone())));
        let mark = self.log.append_own(epoch, entries)?;
        if mark.is_some() {
            if st.listing != now {
                let saved: Obj = now.iter().map(|(k, (n, h))| (k.clone(), json!([n, h]))).collect();
                if let Err(e) = write_durable(&self.log.state_dir.join(SINK_LISTING), pj::dumps_compact(&Value::Object(saved)).as_bytes()) {
                    log_warn(&format!("mesh.sink-listing why={e}"));
                }
            }
            st.listing = now;
            st.term = epoch;
        }
        Ok(mark)
    }
}

// ── applying on a replica (4.4) ──────────────────────────────────────────────────────────────────────────────

/// Where a replica fetches a file a batch announces (`GET /v1/mesh/file`): Ok(false) when the source changed.
pub trait FileSource: Send + Sync {
    fn fetch(&self, path: &str, sha256: &str, size: u64, out: &mut dyn Write) -> Result<bool, String>;
}

/// One batch applied at a time per process.
static APPLY: Mutex<()> = Mutex::new(());
static MISSING: Mutex<()> = Mutex::new(());
static RELAYS_ERROR: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(Default::default);

/// Why the last replicated relay directory was refused (status `relaysError`), None when the last one applied.
pub fn relays_error(state_dir: &Path) -> Option<String> {
    RELAYS_ERROR.lock().get(state_dir).cloned()
}

/// Apply `batch` to this node's state and set, exactly once: a batch the state already holds is a no-op; one that does
/// not follow the state's applied gen of its origin, or whose `epoch` entry's `after` is not the state's applied
/// vector, is refused (the message starts `gap`, `behind` or `ahead`, 4.5).
pub fn apply(state_dir: &Path, batch: &Batch, store: &dyn SetStore, files: &dyn FileSource, roots: &[Vec<u8>], cluster: &str, node: &str) -> Result<(), String> {
    apply_with(state_dir, batch, store, Some(files), roots, cluster, node)
}

fn apply_with(state_dir: &Path, batch: &Batch, store: &dyn SetStore, files: Option<&dyn FileSource>, roots: &[Vec<u8>], cluster: &str, node: &str) -> Result<(), String> {
    check(batch)?;
    let _held = APPLY.lock();
    let applied = journal::read_state(state_dir).map(|s| journal::applied_of(&s)).unwrap_or_default();
    let (origin, first, last, epoch) = (&batch[0].origin, batch[0].gen, batch[batch.len() - 1].gen, batch[0].epoch);
    let head = applied.get(origin).copied().unwrap_or(0);
    if last <= head {
        return Ok(());
    }
    if !follows(head, first) {
        return Err(format!("gap: {origin} {first} after {head}"));
    }
    if let Some(e) = batch.iter().find(|c| c.kind == Kind::Epoch) {
        for (o, g) in e.body.get("after").and_then(Value::as_object).into_iter().flatten() {
            let (want, have) = (g.as_u64().unwrap_or(0), applied.get(o).copied().unwrap_or(0));
            if have < want {
                return Err(format!("behind: {o} at {have}, term {epoch} starts after {want}"));
            }
            if have > want {
                return Err(format!("ahead: {o} at {have}, term {epoch} starts after {want}"));
            }
        }
    }
    let mut ops = Vec::new();
    for c in batch {
        match c.kind {
            Kind::Doc => {
                apply_doc(state_dir, c, store, roots, cluster, node)?;
                fault("doc")?;
            }
            Kind::File => {
                apply_file(state_dir, c, store, files)?;
                fault("file")?;
            }
            Kind::DocDel | Kind::FileDel => {
                store.remove(&c.key)?;
                missing_done(state_dir, &c.key);
            }
            Kind::State => ops.push(c.body.clone()),
            Kind::Epoch | Kind::Commit => {}
        }
    }
    ops.extend(journal::mesh_ops(&MeshMark { origin: origin.clone(), gen: last, epoch }));
    let state_file = state_dir.join("state.json");
    if !state_file.exists() {
        write_durable(&state_file, b"{}").map_err(|e| format!("cannot write {}: {e}", state_file.display()))?;
    }
    journal::append_ops(state_dir, ops).map_err(|e| format!("cannot apply {origin} {last}: {e}"))?;
    fault("segment")?;
    if journal::fold_due(state_dir) {
        if let Err(e) = journal::fold_files(state_dir) {
            log_warn(&format!("mesh.fold-failed why={e}"));
        }
    }
    Ok(())
}

fn body_file(c: &Change) -> Result<(u64, String), String> {
    let size = c.body.get("size").and_then(Value::as_u64).ok_or_else(|| format!("{} has no size", c.key))?;
    let sha = c.body.get("sha256").and_then(Value::as_str).ok_or_else(|| format!("{} has no sha256", c.key))?.to_string();
    Ok((size, sha))
}

fn apply_doc(state_dir: &Path, c: &Change, store: &dyn SetStore, roots: &[Vec<u8>], cluster: &str, node: &str) -> Result<(), String> {
    let (size, sha) = body_file(c)?;
    if store.hash(&c.key).as_deref() == Some(sha.as_str()) {
        return Ok(());
    }
    let data = c.body.get("b64").and_then(Value::as_str).and_then(pj::b64_strict).ok_or_else(|| format!("{} has no bytes", c.key))?;
    if data.len() as u64 != size || sha_hex(&data) != sha {
        return Err(format!("{} arrived damaged", c.key));
    }
    if c.key == "relays.json" || c.key == crate::meet_relays::V2_FILE {
        if let Err(why) = relays_ok(&c.key, &data, store, roots, cluster, node) {
            log_warn(&format!("mesh.relays-refused path={} why={}", c.key, crate::meet::kv(&why)));
            RELAYS_ERROR.lock().insert(state_dir.to_path_buf(), why);
            return Ok(());
        }
        RELAYS_ERROR.lock().remove(state_dir);
    }
    store.put(&c.key, size, &sha, &mut |w: &mut dyn Write| w.write_all(&data).map(|()| true).map_err(|e| e.to_string()))?;
    Ok(())
}

/// MR-1 `relays_ok` for both formats: signed by an org root, for this cluster, listing this node, newer than the copy
/// held; judged at its own issue time.
fn relays_ok(path: &str, data: &[u8], store: &dyn SetStore, roots: &[Vec<u8>], cluster: &str, node: &str) -> Result<(), String> {
    let wire: Value = serde_json::from_slice(data).map_err(|_| "the relay directory is not JSON".to_string())?;
    let issued = wire.get("directory").and_then(|d| d.get("issued")).and_then(Value::as_str).and_then(pj::from_iso).ok_or("the relay directory has no issue time")? as i64;
    let held: Option<(String, u64)> = store.read(path).and_then(|d| serde_json::from_slice::<Value>(&d).ok()).and_then(|w| {
        let d = w.get("directory")?;
        Some((d.get("cluster")?.as_str()?.to_string(), d.get("version")?.as_u64()?))
    });
    let held = held.as_ref().map(|(c, v)| (c.as_str(), *v));
    for root in roots {
        let got = if path == "relays.json" {
            crate::meet_relays::verify(&wire, root, held, issued).map(|d| (d.cluster, d.nodes))
        } else {
            crate::meet_relays::verify_v2(&wire, root, held, issued).map(|d| (d.cluster, d.nodes.into_iter().map(|n| n.id).collect()))
        };
        match got {
            Ok((c, _)) if c != cluster => return Err(format!("the relay directory is for the cluster {c}")),
            Ok((_, nodes)) if !nodes.iter().any(|n| n == node) => return Err(format!("the relay directory does not list this node {node}")),
            Ok(_) => return Ok(()),
            Err("sig") => continue,
            Err(code) => return Err(format!("the relay directory was refused ({code})")),
        }
    }
    Err("the relay directory is not signed by this relay's organization root".into())
}

fn apply_file(state_dir: &Path, c: &Change, store: &dyn SetStore, files: Option<&dyn FileSource>) -> Result<(), String> {
    let (size, sha) = body_file(c)?;
    if store.hash(&c.key).as_deref() == Some(sha.as_str()) {
        missing_done(state_dir, &c.key);
        return Ok(());
    }
    let wanted = SetFile { path: c.key.clone(), size, sha256: sha.clone() };
    let Some(files) = files.filter(|_| size <= FETCH_NOW_MAX) else {
        return note_missing(state_dir, wanted);
    };
    if store.put(&c.key, size, &sha, &mut |w: &mut dyn Write| files.fetch(&c.key, &sha, size, w))? {
        missing_done(state_dir, &c.key);
        Ok(())
    } else {
        // the source moved on: a later batch announces the newer bytes; until then it is missing here
        note_missing(state_dir, wanted)
    }
}

fn read_missing(state_dir: &Path) -> Vec<SetFile> {
    let Ok(data) = std::fs::read(state_dir.join(MISSING_FILE)) else { return Vec::new() };
    let Ok(Value::Array(list)) = serde_json::from_slice::<Value>(&data) else { return Vec::new() };
    list.iter()
        .filter_map(|f| Some(SetFile { path: f.get("path")?.as_str()?.to_string(), size: f.get("size")?.as_u64()?, sha256: f.get("sha256")?.as_str()?.to_string() }))
        .collect()
}

fn write_missing(state_dir: &Path, list: &[SetFile]) -> Result<(), String> {
    let v = Value::Array(list.iter().map(|f| json!({"path": f.path, "size": f.size, "sha256": f.sha256})).collect());
    write_durable(&state_dir.join(MISSING_FILE), pj::dumps_compact(&v).as_bytes()).map_err(|e| format!("cannot write {MISSING_FILE}: {e}"))
}

fn note_missing(state_dir: &Path, f: SetFile) -> Result<(), String> {
    let _held = MISSING.lock();
    let mut list = read_missing(state_dir);
    list.retain(|m| m.path != f.path);
    list.push(f);
    write_missing(state_dir, &list)
}

/// The files announced to this node it does not hold yet (status `filesMissing`), fetched in the background.
pub fn missing(state_dir: &Path) -> Vec<SetFile> {
    let _held = MISSING.lock();
    read_missing(state_dir)
}

/// `path` is no longer missing (fetched, or removed).
pub fn missing_done(state_dir: &Path, path: &str) {
    let _held = MISSING.lock();
    let mut list = read_missing(state_dir);
    let n = list.len();
    list.retain(|m| m.path != path);
    if list.len() != n {
        if let Err(e) = write_missing(state_dir, &list) {
            log_warn(&format!("mesh.missing why={e}"));
        }
    }
}

/// 4.4 at start (mesh mode, before `Hub::new`): every batch of the log store above the state's applied vector, own
/// origin included, in order (origins interleaved as their `epoch` entries require). Files not held go to `missing`.
/// How many batches applied.
pub fn recover(state_dir: &Path, log: &Log, store: &dyn SetStore, roots: &[Vec<u8>], cluster: &str, node: &str) -> Result<usize, String> {
    let applied = journal::read_state(state_dir).map(|s| journal::applied_of(&s)).unwrap_or_default();
    let mut queues: Vec<std::collections::VecDeque<Batch>> = Vec::new();
    for (origin, head) in log.heads() {
        let have = applied.get(&origin).copied().unwrap_or(0);
        if head <= have {
            continue;
        }
        let batches = match log.read(&origin, have, usize::MAX) {
            Ok((b, _)) => b,
            Err(ReadError::Gone { oldest }) => return Err(format!("the log of {origin} starts at {oldest}, the state holds {have}: a snapshot is needed")),
            Err(ReadError::Io(e)) => return Err(e),
        };
        queues.push(batches.into());
    }
    let mut done = 0;
    loop {
        let mut progressed = false;
        let mut last_err = None;
        for q in queues.iter_mut() {
            while let Some(b) = q.front() {
                match apply_with(state_dir, b, store, None, roots, cluster, node) {
                    Ok(()) => {
                        q.pop_front();
                        done += 1;
                        progressed = true;
                    }
                    Err(e) => {
                        last_err = Some(e);
                        break;
                    }
                }
            }
        }
        if queues.iter().all(|q| q.is_empty()) {
            return Ok(done);
        }
        if !progressed {
            return Err(last_err.unwrap_or_else(|| "recovery made no progress".into()));
        }
    }
}

// ── snapshot and bootstrap (4.7) ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub epoch: u64,
    pub applied: BTreeMap<String, u64>,
    /// The state (`SNAPSHOT_STATE`) first, then the set listing.
    pub files: Vec<SetFile>,
}

static SNAPSHOTS: LazyLock<Mutex<HashMap<PathBuf, (Instant, Snapshot)>>> = LazyLock::new(Default::default);

/// The state as state.json and its journal hold it, written to `SNAPSHOT_STATE` (synced), with the set listing; made at
/// most once a minute (cached).
pub fn snapshot(state_dir: &Path, store: &dyn SetStore) -> Result<Snapshot, String> {
    let mut cache = SNAPSHOTS.lock();
    if let Some((made, s)) = cache.get(state_dir) {
        if made.elapsed() < SNAPSHOT_EVERY && state_dir.join(SNAPSHOT_STATE).is_file() {
            return Ok(s.clone());
        }
    }
    let state = journal::read_state(state_dir).ok_or("no readable state.json")?;
    let applied = journal::applied_of(&state);
    let epoch = state.get(journal::MESH_KEY).and_then(|m| m.get("epoch")).and_then(Value::as_u64).unwrap_or(0);
    let data = pj::dumps(&Value::Object(state));
    write_durable(&state_dir.join(SNAPSHOT_STATE), data.as_bytes()).map_err(|e| format!("cannot write {SNAPSHOT_STATE}: {e}"))?;
    let mut files = vec![SetFile { path: SNAPSHOT_STATE.to_string(), size: data.len() as u64, sha256: sha_hex(data.as_bytes()) }];
    files.extend(store.list());
    let s = Snapshot { epoch, applied, files };
    cache.insert(state_dir.to_path_buf(), (Instant::now(), s.clone()));
    Ok(s)
}

/// The set folders a snapshot installs whole.
const SET_FOLDERS: [&str; 3] = ["files", "emoji", "photos"];

/// Install a snapshot fetched into `staged` (each listed file at its path, the state at `SNAPSHOT_STATE`): the current
/// set, state and journal moved aside into `state.before-epoch-<E>/` (the snapshot's term), the staged files renamed
/// into place, the state last. The applied vector to tail from.
pub fn install(state_dir: &Path, staged: &Path) -> Result<BTreeMap<String, u64>, String> {
    let text = std::fs::read(staged.join(SNAPSHOT_STATE)).map_err(|e| format!("no staged state: {e}"))?;
    let state = match serde_json::from_slice::<Value>(&text) {
        Ok(Value::Object(o)) => o,
        _ => return Err("the staged state is not a JSON object".into()),
    };
    let applied = journal::applied_of(&state);
    let epoch = state.get(journal::MESH_KEY).and_then(|m| m.get("epoch")).and_then(Value::as_u64).unwrap_or(0);
    let failed = |e: std::io::Error| format!("cannot install the snapshot: {e}");
    let mut name = format!("state.before-epoch-{epoch}");
    let mut i = 2;
    while std::fs::symlink_metadata(state_dir.join(&name)).is_ok() {
        name = format!("state.before-epoch-{epoch}-{i}");
        i += 1;
    }
    let aside = state_dir.join(&name);
    std::fs::create_dir_all(&aside).map_err(failed)?;
    let tops = TOP_FILES.iter().chain(MESH_TOP.iter()).copied().chain([journal::DIR]).chain(SET_FOLDERS);
    for top in tops {
        // a link moves as the link itself; nothing is followed
        if std::fs::symlink_metadata(state_dir.join(top)).is_ok() {
            std::fs::rename(state_dir.join(top), aside.join(top)).map_err(failed)?;
        }
    }
    sync_dir(state_dir);
    for top in TOP_FILES.iter().chain(MESH_TOP.iter()).filter(|n| **n != "state.json") {
        if staged.join(top).is_file() {
            std::fs::rename(staged.join(top), state_dir.join(top)).map_err(failed)?;
        }
    }
    for sub in SET_FOLDERS {
        if staged.join(sub).is_dir() {
            std::fs::rename(staged.join(sub), state_dir.join(sub)).map_err(failed)?;
        }
    }
    std::fs::rename(staged.join(SNAPSHOT_STATE), state_dir.join("state.json")).map_err(failed)?;
    sync_dir(state_dir);
    let _ = std::fs::remove_dir_all(staged);
    SNAPSHOTS.lock().remove(state_dir);
    let _ = std::fs::remove_file(state_dir.join(MISSING_FILE));
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use journal::ChangeSink;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meet-mesh-log-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shutdown_does_not_report_a_missing_mesh_batch_as_ready() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        log.stop_polls();
        let start = Instant::now();
        assert!(!log.wait("n1", 0, Duration::from_secs(25)));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The mesh set of a folder, plainly (the tests' `SetStore`).
    struct DirStore(PathBuf);

    impl SetStore for DirStore {
        fn list(&self) -> Vec<SetFile> {
            let mut out = Vec::new();
            for top in TOP_FILES.iter().chain(MESH_TOP.iter()).filter(|n| **n != "state.json") {
                if let Some(h) = self.hash(top) {
                    out.push(SetFile { path: top.to_string(), size: std::fs::metadata(self.0.join(top)).unwrap().len(), sha256: h });
                }
            }
            for sub in SET_FOLDERS {
                let mut names: Vec<String> = std::fs::read_dir(self.0.join(sub)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect();
                names.sort();
                for n in names {
                    let p = format!("{sub}/{n}");
                    out.push(SetFile { size: std::fs::metadata(self.0.join(&p)).unwrap().len(), sha256: self.hash(&p).unwrap(), path: p });
                }
            }
            out
        }
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            std::fs::read(self.0.join(path)).ok()
        }
        fn hash(&self, path: &str) -> Option<String> {
            self.read(path).map(|d| sha_hex(&d))
        }
        fn put(&self, path: &str, size: u64, sha256: &str, fill: &mut dyn FnMut(&mut dyn Write) -> Result<bool, String>) -> Result<bool, String> {
            let mut buf = Vec::new();
            if !fill(&mut buf)? {
                return Ok(false);
            }
            if buf.len() as u64 != size || sha_hex(&buf) != sha256 {
                return Err(format!("{path} arrived damaged"));
            }
            write_durable(&self.0.join(path), &buf).map_err(|e| e.to_string())?;
            Ok(true)
        }
        fn remove(&self, path: &str) -> Result<(), String> {
            let _ = std::fs::remove_file(self.0.join(path));
            Ok(())
        }
        fn open(&self, path: &str, sha256: &str) -> Option<(std::fs::File, u64)> {
            (self.hash(path)? == sha256).then(|| std::fs::File::open(self.0.join(path)).ok().map(|f| (f, 0))).flatten()
        }
    }

    /// Files fetched from another node's folder.
    struct FromDir(PathBuf);

    impl FileSource for FromDir {
        fn fetch(&self, path: &str, sha256: &str, _size: u64, out: &mut dyn Write) -> Result<bool, String> {
            let data = std::fs::read(self.0.join(path)).map_err(|e| e.to_string())?;
            if sha_hex(&data) != sha256 {
                return Ok(false);
            }
            out.write_all(&data).map_err(|e| e.to_string())?;
            Ok(true)
        }
    }

    fn state_op(path: &[&str], v: Value) -> (Kind, String, Value) {
        let op = json!(["set", path, v]);
        (Kind::State, op_key(&op), op)
    }

    fn tail_op(conv: &str, id: &str) -> (Kind, String, Value) {
        let op = json!(["tail", ["dms", conv], 0, 100, [{"id": id}]]);
        (Kind::State, op_key(&op), op)
    }

    fn all(log: &Log, origin: &str) -> Vec<Batch> {
        log.read(origin, 0, usize::MAX).unwrap().0
    }

    fn put(dir: &Path, path: &str, data: &[u8]) {
        write_durable(&dir.join(path), data).unwrap();
    }

    fn state_without_mesh(dir: &Path) -> Obj {
        let mut s = journal::read_state(dir).unwrap();
        s.shift_remove(journal::MESH_KEY);
        s
    }

    #[test]
    fn gens_grow_strictly_across_reopen_and_terms() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        let a = log.append_own(1, vec![state_op(&["prefs", "a"], json!(1))]).unwrap().unwrap();
        assert_eq!(a.gen, gen_of(1, 2), "one entry and its commit");
        drop(log);
        let log = Log::open(&dir, "n1").unwrap();
        let b = log.append_own(1, vec![state_op(&["prefs", "a"], json!(2))]).unwrap().unwrap();
        assert_eq!(b.gen, gen_of(1, 4));
        let c = log.append_own(3, vec![state_op(&["prefs", "a"], json!(3))]).unwrap().unwrap();
        assert_eq!(c.gen, gen_of(3, 2), "a later term starts at n 1");
        assert!(log.append_own(2, vec![state_op(&["prefs", "a"], json!(4))]).is_err(), "an older term is refused");
        assert_eq!(log.append_own(3, vec![]).unwrap(), None);
        let gens: Vec<u64> = all(&log, "n1").iter().flatten().map(|c| c.gen).collect();
        assert!(gens.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(log.heads()["n1"], c.gen);
        assert!(log.committed_at(c.gen).is_some());
    }

    #[test]
    fn a_torn_tail_is_cut_and_its_batch_is_absent() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        let a = log.append_own(1, vec![state_op(&["prefs", "a"], json!(1))]).unwrap().unwrap();
        log.append_own(1, vec![state_op(&["prefs", "b"], json!(2)), state_op(&["prefs", "c"], json!(3))]).unwrap();
        let seg = log.inner.lock().origins["n1"].segs[0].path.clone();
        drop(log);
        let data = std::fs::read(&seg).unwrap();
        // the second batch loses its checksum line and part of its last entry
        let cut = data.len() - 80;
        std::fs::write(&seg, &data[..cut]).unwrap();
        let log = Log::open(&dir, "n1").unwrap();
        assert_eq!(log.heads()["n1"], a.gen);
        assert_eq!(all(&log, "n1").len(), 1);
        assert_eq!(std::fs::read(&seg).unwrap().len(), batch_text(&all(&log, "n1")[0]).len(), "cut at the last whole batch");
        let next = log.append_own(1, vec![state_op(&["prefs", "d"], json!(4))]).unwrap().unwrap();
        assert_eq!(next.gen, a.gen + 2, "the torn batch's gens are given again");
        assert_eq!(all(&log, "n1").len(), 2);
    }

    #[test]
    fn read_answers_whole_batches_more_and_gone() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        log.set_limits(1, LOG_MAX);
        let marks: Vec<MeshMark> = (0..4).map(|i| log.append_own(1, vec![state_op(&["prefs", "a"], json!(i)), tail_op("c", &format!("m{i}"))]).unwrap().unwrap()).collect();
        let one = batch_text(&all(&log, "n1")[0]).len();
        let (b, more) = log.read("n1", 0, one + 1).unwrap();
        assert_eq!((b.len(), more), (1, true));
        assert_eq!(b[0].len(), 3);
        let (b, more) = log.read("n1", marks[0].gen, 1).unwrap();
        assert_eq!((b.len(), more), (1, true), "the first batch even past max_bytes");
        let (b, more) = log.read("n1", marks[1].gen, usize::MAX).unwrap();
        assert_eq!((b.len(), more), (2, false));
        assert_eq!(log.read("n1", marks[3].gen, usize::MAX).unwrap().0.len(), 0);
        assert!(matches!(log.read("n1", marks[0].gen + 1, usize::MAX), Err(ReadError::Io(_))), "not a batch end");
        log.set_limits(1, 0);
        log.prune(&BTreeMap::new(), 0);
        assert_eq!(log.oldest("n1"), marks[3].gen - 2);
        assert_eq!(log.read("n1", marks[1].gen, usize::MAX), Err(ReadError::Gone { oldest: marks[3].gen - 2 }));
        assert_eq!(log.read("n1", marks[2].gen, usize::MAX).unwrap().0.len(), 1);
        drop(log);
        let log = Log::open(&dir, "n1").unwrap();
        assert!(matches!(log.read("n1", 0, usize::MAX), Err(ReadError::Gone { .. })), "the floor survives a reopen");
        assert!(log.wait("n1", marks[2].gen, Duration::from_millis(1)));
        assert!(!log.wait("n1", marks[3].gen, Duration::from_millis(10)));
    }

    #[test]
    fn store_refuses_a_gap_and_takes_a_repeat() {
        let (a, b) = (scratch(), scratch());
        let src = Log::open(&a, "n1").unwrap();
        for i in 0..3 {
            src.append_own(1, vec![state_op(&["prefs", "a"], json!(i))]).unwrap();
        }
        src.append_own(2, vec![state_op(&["prefs", "a"], json!(9))]).unwrap();
        let batches = all(&src, "n1");
        let dst = Log::open(&b, "n2").unwrap();
        assert!(dst.store(&batches[1]).unwrap_err().starts_with("a gap"));
        dst.store(&batches[0]).unwrap();
        dst.store(&batches[0]).unwrap();
        assert!(dst.store(&batches[2]).is_err());
        dst.store(&batches[1]).unwrap();
        dst.store(&batches[2]).unwrap();
        dst.store(&batches[3]).unwrap();
        assert_eq!(dst.heads(), src.heads());
        let mut bad = batches[0].clone();
        bad.pop();
        assert!(dst.store(&bad).is_err(), "no commit");
        // a bootstrap installed a state at the second batch: the log starts again there
        let at = batches[1][batches[1].len() - 1].gen;
        let applied: BTreeMap<String, u64> = [("n1".to_string(), at)].into();
        dst.rebase(&applied).unwrap();
        assert_eq!(dst.heads(), applied);
        assert_eq!(dst.read("n1", at, usize::MAX).unwrap().0.len(), 0);
        dst.store(&batches[2]).unwrap();
        drop(dst);
        let dst = Log::open(&b, "n2").unwrap();
        assert_eq!(dst.heads()["n1"], batches[2][batches[2].len() - 1].gen, "the rebase survives a reopen");
        assert!(matches!(dst.read("n1", 0, usize::MAX), Err(ReadError::Gone { .. })));
    }

    #[test]
    fn the_sink_puts_docs_and_files_first_and_makes_no_empty_batch() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        let sink = LogSink::new(log.clone(), Arc::new(DirStore(dir.clone())), Box::new(|| 1));
        let first = sink.commit(&[]).unwrap().unwrap();
        assert_eq!(all(&log, "n1")[0][0].kind, Kind::Epoch, "the first batch of a term");
        assert_eq!(sink.commit(&[]).unwrap(), None, "nothing changed");
        put(&dir, "brand.json", b"{\"name\":\"x\"}");
        put(&dir, "files/a.bin", b"hello");
        let op = json!(["set", ["prefs", "p1"], {"x": 1}]);
        let m = sink.commit(std::slice::from_ref(&op)).unwrap().unwrap();
        assert!(m.gen > first.gen);
        let b = all(&log, "n1").pop().unwrap();
        let kinds: Vec<Kind> = b.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [Kind::Doc, Kind::File, Kind::State, Kind::Commit]);
        assert_eq!(b[0].body["b64"], json!(pj::b64(b"{\"name\":\"x\"}")));
        assert_eq!((b[2].key.as_str(), &b[2].body), ("prefs/p1", &op));
        assert_eq!(sink.commit(&[]).unwrap(), None);
        std::fs::remove_file(dir.join("brand.json")).unwrap();
        sink.commit(&[]).unwrap().unwrap();
        let b = all(&log, "n1").pop().unwrap();
        assert_eq!((b[0].kind, b[0].key.as_str()), (Kind::DocDel, "brand.json"));
        // a restarted sink remembers what it announced
        let again = LogSink::new(log.clone(), Arc::new(DirStore(dir.clone())), Box::new(|| 1));
        assert_eq!(again.commit(&[]).unwrap(), None);
    }

    /// A source node with one batch: a doc, a file and a message.
    fn source() -> (PathBuf, Batch) {
        let a = scratch();
        let log = Log::open(&a, "n1").unwrap();
        put(&a, "brand.json", b"{\"name\":\"x\"}");
        put(&a, "files/up.bin", b"bytes of an upload");
        let sink = LogSink::new(log.clone(), Arc::new(DirStore(a.clone())), Box::new(|| 1));
        let (_, k, op) = tail_op("c1", "m1");
        assert_eq!(k, "dms/c1");
        sink.commit(&[op]).unwrap().unwrap();
        (a.clone(), all(&log, "n1").pop().unwrap())
    }

    #[test]
    fn apply_is_exactly_once_across_a_crash_at_every_step() {
        let (a, batch) = source();
        for at in ["doc", "file", "segment"] {
            let b = scratch();
            put(&b, "state.json", b"{}");
            let store = DirStore(b.clone());
            FAULT.with(|f| f.set(Some(at)));
            assert!(apply(&b, &batch, &store, &FromDir(a.clone()), &[], "c", "n2").is_err(), "{at}");
            FAULT.with(|f| f.set(None));
            apply(&b, &batch, &store, &FromDir(a.clone()), &[], "c", "n2").unwrap();
            apply(&b, &batch, &store, &FromDir(a.clone()), &[], "c", "n2").unwrap();
            let s = journal::read_state(&b).unwrap();
            assert_eq!(s["dms"]["c1"], json!([{"id": "m1"}]), "{at}: the message once");
            assert_eq!(journal::applied_of(&s)["n1"], batch[batch.len() - 1].gen);
            assert_eq!(std::fs::read(b.join("files/up.bin")).unwrap(), b"bytes of an upload");
            assert_eq!(std::fs::read(b.join("brand.json")).unwrap(), b"{\"name\":\"x\"}");
        }
        let b = scratch();
        let mut skip = batch.clone();
        for c in skip.iter_mut() {
            c.gen += 5;
        }
        assert!(apply(&b, &skip, &DirStore(b.clone()), &FromDir(a.clone()), &[], "c", "n2").unwrap_err().starts_with("gap"));
    }

    #[test]
    fn an_unverified_directory_is_skipped_and_reported() {
        let b = scratch();
        put(&b, "state.json", b"{}");
        let wire = br#"{"directory":{"v":2,"issued":"2026-11-26T04:00:00Z"},"sig":"AAAA"}"#;
        let body = json!({"size": wire.len(), "sha256": sha_hex(wire), "b64": pj::b64(wire)});
        let batch = vec![
            Change { origin: "n1".into(), gen: gen_of(1, 1), epoch: 1, kind: Kind::Doc, key: crate::meet_relays::V2_FILE.into(), body },
            Change { origin: "n1".into(), gen: gen_of(1, 2), epoch: 1, kind: Kind::Commit, key: String::new(), body: json!({"entries": 1, "at": 0}) },
        ];
        apply(&b, &batch, &DirStore(b.clone()), &FromDir(b.clone()), &[], "c", "n2").unwrap();
        assert!(!b.join(crate::meet_relays::V2_FILE).exists());
        assert!(relays_error(&b).is_some());
        assert_eq!(journal::applied_of(&journal::read_state(&b).unwrap())["n1"], gen_of(1, 2), "the rest of the batch applies");
    }

    #[test]
    fn a_large_file_goes_to_missing() {
        let b = scratch();
        let big = FETCH_NOW_MAX + 1;
        let batch = vec![
            Change { origin: "n1".into(), gen: gen_of(1, 1), epoch: 1, kind: Kind::File, key: "files/big.bin".into(), body: json!({"size": big, "sha256": "ab".repeat(32)}) },
            Change { origin: "n1".into(), gen: gen_of(1, 2), epoch: 1, kind: Kind::Commit, key: String::new(), body: json!({"entries": 1, "at": 0}) },
        ];
        apply(&b, &batch, &DirStore(b.clone()), &FromDir(b.clone()), &[], "c", "n2").unwrap();
        assert_eq!(missing(&b), vec![SetFile { path: "files/big.bin".into(), size: big, sha256: "ab".repeat(32) }]);
        missing_done(&b, "files/big.bin");
        assert!(missing(&b).is_empty());
    }

    #[test]
    fn recover_brings_the_state_to_the_log_head() {
        let a = scratch();
        put(&a, "state.json", b"{}");
        let log = Log::open(&a, "n1").unwrap();
        for i in 0..3 {
            log.append_own(1, vec![tail_op("c1", &format!("m{i}"))]).unwrap();
        }
        // the first batch reached the journal, the others were logged only (a crash before their segments)
        let first = all(&log, "n1").remove(0);
        apply_with(&a, &first, &DirStore(a.clone()), None, &[], "c", "n1").unwrap();
        assert_eq!(recover(&a, &log, &DirStore(a.clone()), &[], "c", "n1").unwrap(), 2);
        let s = journal::read_state(&a).unwrap();
        assert_eq!(s["dms"]["c1"], json!([{"id": "m0"}, {"id": "m1"}, {"id": "m2"}]));
        assert_eq!(journal::applied_of(&s), log.heads());
        assert_eq!(recover(&a, &log, &DirStore(a.clone()), &[], "c", "n1").unwrap(), 0);
    }

    #[test]
    fn snapshot_install_and_tail_equal_the_source() {
        let (a, b) = (scratch(), scratch());
        put(&a, "state.json", b"{}");
        let src = Log::open(&a, "n1").unwrap();
        let sink = LogSink::new(src.clone(), Arc::new(DirStore(a.clone())), Box::new(|| 1));
        put(&a, "files/one.bin", b"one");
        let (_, _, op) = tail_op("c1", "m1");
        sink.commit(&[op]).unwrap();
        for batch in all(&src, "n1") {
            apply(&a, &batch, &DirStore(a.clone()), &FromDir(a.clone()), &[], "c", "n1").unwrap();
        }
        let snap = snapshot(&a, &DirStore(a.clone())).unwrap();
        assert_eq!(snap.files[0].path, SNAPSHOT_STATE);
        assert!(snap.files.iter().any(|f| f.path == "files/one.bin"));
        // the replica fetches every listed file into its staging folder
        put(&b, "state.json", b"{\"stale\": 1}");
        let staged = b.join("mesh/bootstrap");
        for f in &snap.files {
            put(&staged, &f.path, &std::fs::read(a.join(&f.path)).unwrap());
        }
        let applied = install(&b, &staged).unwrap();
        assert_eq!(applied, src.heads());
        assert!(b.join("state.before-epoch-1/state.json").is_file(), "the old state moved aside");
        // the tail
        let (_, _, op) = tail_op("c1", "m2");
        sink.commit(&[op]).unwrap();
        let (tail, _) = src.read("n1", applied["n1"], usize::MAX).unwrap();
        assert_eq!(tail.len(), 1);
        for batch in &tail {
            apply(&a, batch, &DirStore(a.clone()), &FromDir(a.clone()), &[], "c", "n1").unwrap();
            apply(&b, batch, &DirStore(b.clone()), &FromDir(a.clone()), &[], "c", "n2").unwrap();
        }
        assert_eq!(state_without_mesh(&a), state_without_mesh(&b));
        assert_eq!(journal::applied_of(&journal::read_state(&b).unwrap()), src.heads());
        assert_eq!(std::fs::read(b.join("files/one.bin")).unwrap(), b"one");
    }

    #[test]
    fn prune_keeps_what_a_behind_node_needs_and_respects_the_cap() {
        let dir = scratch();
        let log = Log::open(&dir, "n1").unwrap();
        log.set_limits(1, LOG_MAX);
        let marks: Vec<MeshMark> = (0..4).map(|i| log.append_own(1, vec![state_op(&["prefs", "a"], json!(i))]).unwrap().unwrap()).collect();
        let now = crate::codec::now_ms() / 1000;
        let later = now + 2 * KEEP_S;
        let covered: BTreeMap<String, u64> = [("n1".to_string(), marks[3].gen)].into();
        log.prune(&covered, now);
        assert_eq!(log.oldest("n1"), marks[0].gen - 1, "younger than 24 h");
        // n2 is behind at the first batch; n3 heard long ago does not count
        log.note_ack("n2", "n1", marks[0].gen, later - 10);
        log.note_ack("n3", "n1", 0, now - 10);
        log.prune(&BTreeMap::new(), later);
        assert_eq!(log.oldest("n1"), marks[0].gen - 1, "not covered by a snapshot");
        log.prune(&covered, later);
        assert_eq!(log.oldest("n1"), marks[1].gen - 1, "only what n2 acknowledged");
        assert!(log.read("n1", marks[0].gen, usize::MAX).is_ok(), "n2 can still tail");
        log.set_limits(1, 0);
        log.prune(&covered, later);
        assert_eq!(log.oldest("n1"), marks[3].gen - 1, "past the cap, all but the head's segment");
        assert_eq!(log.read("n1", marks[0].gen, usize::MAX), Err(ReadError::Gone { oldest: marks[3].gen - 1 }));
        assert_eq!(log.heads()["n1"], marks[3].gen);
    }
}
