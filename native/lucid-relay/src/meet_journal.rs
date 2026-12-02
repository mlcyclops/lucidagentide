// SC-1a (docs/capacity/contract-sc1-scale-out.md section 9): incremental, crash-safe saves. state.json stays the
// whole state in the form the Python reference relay and older relays read. Once it is larger than SMALL, a save
// writes only what changed since the save before, as one journal segment `journal/<seq>.json`:
//
//   {"v":1,"base":"<sha256 of the state.json text it follows, 16 hex>","seq":N,"ops":[...]}\n<sha256 of that line>\n
//
// with the operations `["set", path, value]`, `["del", path]` and, for a conversation's messages,
// `["tail", path, drop, keep, [messages]]` (the list becomes list[drop..drop + keep] followed by the messages). A
// segment is written to a hidden temporary file, synced, renamed and its folder synced, so a crash leaves either the
// whole segment or none; its checksum catches a file system that lost the tail of one anyway. Loading reads
// state.json, then applies the segments of its base in order from 1 and stops at the first missing or damaged one
// (moved aside as `.<name>.bad`). state.json is written whole again (and the segments removed) at the first save after
// a start, when the segments since it reach half its size, and at a clean stop; so a relay moved to another
// implementation after a clean stop finds everything in state.json. When the segments reach half its size, the save
// writes its segment and then folds the files (state.json with the segments applied, `Hub::fold_journal`) without
// the hub's lock; only a state below SMALL, the first save after a start, one after a failed write and a clean stop
// copy the state under the lock.
//
// What changed is found without copying the state: the object sections are compared by a 64-bit hash of each entry
// (`ext` down to its slices' entries' entries) with what was saved; the conversation sections (`Kept`) remember which
// conversations were touched, and only those are hashed, message by message, so a new message costs one message, not
// its conversation. An MR-1 standby copies `journal/` with the replica set (meet_cluster.rs SET_DIRS).

use super::*;
use std::hash::Hasher;
use std::path::Path;

/// The journal's folder in the state folder.
pub const DIR: &str = "journal";
/// state.json up to this size is written whole at every save, as before the journal (SC-1a round 2: 256 KiB, not 4
/// MiB; copying a 4 MiB state under the hub's lock held every request for tens of milliseconds every 2 s).
const SMALL: usize = 256 << 10;
/// state.json is written whole again once the segments since it reach 1 / COMPACT_SHARE of its size.
const COMPACT_SHARE: usize = 2;
/// How deep `ext` is compared: ext -> slice -> key -> entry.
const EXT_DEPTH: usize = 2;
/// The sections kept as conversations (`Kept`), as state.json names them.
const LISTS: [&str; 4] = ["dms", "invites", "rooms", "channel_messages"];

// ── conversations that know what changed ─────────────────────────────────────────────────────────────────────

/// A section of conversations (conversation -> messages) that records which conversations a caller could have
/// changed: every way to change it goes through these methods; reading goes through `Deref`.
#[derive(Default)]
pub struct Kept {
    map: Lines,
    touched: HashSet<String>,
    all: bool,
}

impl std::ops::Deref for Kept {
    type Target = Lines;
    fn deref(&self) -> &Lines {
        &self.map
    }
}

impl Kept {
    pub fn new(map: Lines) -> Kept {
        Kept { map, touched: HashSet::new(), all: false }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Vec<Obj>> {
        let found = self.map.get_mut(key);
        if found.is_some() {
            self.touched.insert(key.to_string());
        }
        found
    }

    pub fn entry(&mut self, key: String) -> indexmap::map::Entry<'_, String, Vec<Obj>> {
        self.touched.insert(key.clone());
        self.map.entry(key)
    }

    pub fn insert(&mut self, key: String, list: Vec<Obj>) -> Option<Vec<Obj>> {
        self.touched.insert(key.clone());
        self.map.insert(key, list)
    }

    pub fn shift_remove(&mut self, key: &str) -> Option<Vec<Obj>> {
        self.touched.insert(key.to_string());
        self.map.shift_remove(key)
    }

    pub fn values_mut(&mut self) -> indexmap::map::ValuesMut<'_, String, Vec<Obj>> {
        self.all = true;
        self.map.values_mut()
    }

    pub fn retain(&mut self, keep: impl FnMut(&String, &mut Vec<Obj>) -> bool) {
        self.all = true;
        self.map.retain(keep);
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.all = true;
        self.map.clear();
    }

    /// The conversations touched since the last call (all of them, and the ones gone, after a whole-section change),
    /// in the section's order, the ones gone first.
    fn take_touched(&mut self, saved: &HashMap<String, Vec<u64>>) -> Vec<String> {
        let mut keys: Vec<String> = if std::mem::take(&mut self.all) {
            self.touched.clear();
            saved.keys().filter(|k| !self.map.contains_key(k.as_str())).cloned().chain(self.map.keys().cloned()).collect()
        } else {
            std::mem::take(&mut self.touched).into_iter().collect()
        };
        keys.sort_by_key(|k| self.map.get_index_of(k.as_str()).map_or(0, |i| i + 1));
        keys
    }

    fn forget_touched(&mut self) {
        self.touched.clear();
        self.all = false;
    }
}

/// SC-1a round 3: an object section (person -> entry: `directory`, `read`, `receipts`) that records which entries a
/// caller could have changed, as `Kept` does for conversations, so a save hashes those entries, not every person's,
/// under the hub's lock. Every way to change it goes through these methods; reading goes through `Deref`.
#[derive(Default)]
pub struct KeptObj {
    map: Obj,
    touched: HashSet<String>,
    all: bool,
}

impl std::ops::Deref for KeptObj {
    type Target = Obj;
    fn deref(&self) -> &Obj {
        &self.map
    }
}

impl<'a> IntoIterator for &'a KeptObj {
    type Item = (&'a String, &'a Value);
    type IntoIter = serde_json::map::Iter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.map.iter()
    }
}

impl KeptObj {
    pub fn new(map: Obj) -> KeptObj {
        KeptObj { map, touched: HashSet::new(), all: false }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        let found = self.map.get_mut(key);
        if found.is_some() {
            self.touched.insert(key.to_string());
        }
        found
    }

    pub fn insert(&mut self, key: String, v: Value) -> Option<Value> {
        self.touched.insert(key.clone());
        self.map.insert(key, v)
    }

    /// The object at `key` (made, or made an object, when it is not one), as `obj_mut` gives it.
    pub fn obj_mut(&mut self, key: &str) -> &mut Obj {
        self.touched.insert(key.to_string());
        obj_mut(&mut self.map, key)
    }

    pub fn shift_remove(&mut self, key: &str) -> Option<Value> {
        self.touched.insert(key.to_string());
        self.map.shift_remove(key)
    }

    pub fn values_mut(&mut self) -> serde_json::map::ValuesMut<'_> {
        self.all = true;
        self.map.values_mut()
    }

    pub fn retain(&mut self, keep: impl FnMut(&String, &mut Value) -> bool) {
        self.all = true;
        self.map.retain(keep);
    }

    fn forget_touched(&mut self) {
        self.touched.clear();
        self.all = false;
    }
}

/// The operations that make the saved `marks` of a `KeptObj` section at `name` hold it: every entry after a whole-
/// section change, else only the touched ones (each compared by its hash, so an untouched entry costs nothing).
fn diff_kept(name: &str, marks: &mut HashMap<String, Mark>, kept: &mut KeptObj, ops: &mut Vec<Value>) {
    let mut path = vec![name.to_string()];
    if kept.all {
        diff_obj(&mut path, marks, &kept.map, 0, ops);
    } else {
        let mut keys: Vec<String> = kept.touched.drain().collect();
        keys.sort();
        for k in keys {
            match kept.map.get(&k) {
                Some(v) => diff_entry(&mut path, marks, &k, v, 0, ops),
                None => {
                    if marks.remove(&k).is_some() {
                        path.push(k);
                        ops.push(Value::Array(vec![Value::from("del"), path_value(&path)]));
                        path.pop();
                    }
                }
            }
        }
    }
    kept.forget_touched();
}

// ── hashing ──────────────────────────────────────────────────────────────────────────────────────────────────

fn hash_into(v: &Value, h: &mut std::collections::hash_map::DefaultHasher) {
    match v {
        Value::Null => h.write_u8(0),
        Value::Bool(b) => h.write_u8(if *b { 2 } else { 1 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                h.write_u8(3);
                h.write_i64(i);
            } else if let Some(u) = n.as_u64() {
                h.write_u8(4);
                h.write_u64(u);
            } else {
                h.write_u8(5);
                h.write_u64(n.as_f64().unwrap_or(0.0).to_bits());
            }
        }
        Value::String(s) => {
            h.write_u8(6);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        Value::Array(a) => {
            h.write_u8(7);
            h.write_usize(a.len());
            for x in a {
                hash_into(x, h);
            }
        }
        Value::Object(o) => hash_obj_into(o, h),
    }
}

fn hash_obj_into(o: &Obj, h: &mut std::collections::hash_map::DefaultHasher) {
    h.write_u8(8);
    h.write_usize(o.len());
    for (k, x) in o {
        h.write_usize(k.len());
        h.write(k.as_bytes());
        hash_into(x, h);
    }
}

fn hash(v: &Value) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hash_into(v, &mut h);
    h.finish()
}

fn hash_obj(o: &Obj) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hash_obj_into(o, &mut h);
    h.finish()
}

// ── what was saved ───────────────────────────────────────────────────────────────────────────────────────────

/// What a saved entry held: its hash, or (an object compared deeper) its entries'.
enum Mark {
    Leaf(u64),
    Node(HashMap<String, Mark>),
}

fn marks_of(o: &Obj, depth: usize) -> HashMap<String, Mark> {
    o.iter()
        .map(|(k, v)| {
            let m = match v {
                Value::Object(inner) if depth > 0 => Mark::Node(marks_of(inner, depth - 1)),
                _ => Mark::Leaf(hash(v)),
            };
            (k.clone(), m)
        })
        .collect()
}

fn path_value(path: &[String]) -> Value {
    Value::Array(path.iter().map(|p| Value::from(p.as_str())).collect())
}

/// The operations that make `marks` (one object of the saved state, at `path`) hold `o`, compared `depth` levels below
/// its entries; `marks` follows.
fn diff_obj(path: &mut Vec<String>, marks: &mut HashMap<String, Mark>, o: &Obj, depth: usize, ops: &mut Vec<Value>) {
    let gone: Vec<String> = marks.keys().filter(|k| !o.contains_key(k.as_str())).cloned().collect();
    for k in gone {
        marks.remove(&k);
        path.push(k);
        ops.push(Value::Array(vec![Value::from("del"), path_value(path)]));
        path.pop();
    }
    for (k, v) in o {
        diff_entry(path, marks, k, v, depth, ops);
    }
}

fn diff_entry(path: &mut Vec<String>, marks: &mut HashMap<String, Mark>, key: &str, v: &Value, depth: usize, ops: &mut Vec<Value>) {
    path.push(key.to_string());
    match (v, marks.get_mut(key)) {
        (Value::Object(o), Some(Mark::Node(inner))) if depth > 0 => diff_obj(path, inner, o, depth - 1, ops),
        (Value::Object(o), _) if depth > 0 => {
            ops.push(Value::Array(vec![Value::from("set"), path_value(path), v.clone()]));
            marks.insert(key.to_string(), Mark::Node(marks_of(o, depth - 1)));
        }
        (_, old) => {
            let h = hash(v);
            if !matches!(old, Some(Mark::Leaf(was)) if *was == h) {
                ops.push(Value::Array(vec![Value::from("set"), path_value(path), v.clone()]));
                marks.insert(key.to_string(), Mark::Leaf(h));
            }
        }
    }
    path.pop();
}

/// The operation that makes the saved messages of conversation `key` (their hashes `saved`) `now`, if any.
fn diff_list(section: &str, key: &str, now: Option<&Vec<Obj>>, saved: &mut HashMap<String, Vec<u64>>, ops: &mut Vec<Value>) {
    let path = path_value(&[section.to_string(), key.to_string()]);
    let Some(list) = now else {
        if saved.remove(key).is_some() {
            ops.push(Value::Array(vec![Value::from("del"), path]));
        }
        return;
    };
    let hashes: Vec<u64> = list.iter().map(hash_obj).collect();
    let whole = || Value::Array(list.iter().cloned().map(Value::Object).collect());
    match saved.get(key) {
        None => ops.push(Value::Array(vec![Value::from("set"), path, whole()])),
        Some(old) if *old == hashes => {}
        Some(old) => {
            // the saved list from `drop` on, as long as it matches the start of the new one, stays; the rest is new
            let drop = hashes.first().map_or(old.len(), |h| old.iter().position(|x| x == h).unwrap_or(old.len()));
            let keep = old[drop..].iter().zip(&hashes).take_while(|(a, b)| a == b).count();
            if keep == 0 {
                ops.push(Value::Array(vec![Value::from("set"), path, whole()]));
            } else {
                let add = Value::Array(list[keep..].iter().cloned().map(Value::Object).collect());
                ops.push(Value::Array(vec![Value::from("tail"), path, Value::from(drop), Value::from(keep), add]));
            }
        }
    }
    saved.insert(key.to_string(), hashes);
}

/// What state.json and the segments since it hold (one per relay, behind the hub's save lock).
#[derive(Default)]
pub struct Journal {
    /// The marks below describe what is on disk (false at start and after a failed write: the next save writes
    /// state.json whole).
    ready: bool,
    /// The sha256 (16 hex) of state.json's text, the last segment's number, state.json's size and the segments'.
    base: String,
    seq: u64,
    snap_bytes: usize,
    journal_bytes: usize,
    nodes: HashMap<String, HashMap<String, Mark>>,
    lists: HashMap<String, HashMap<String, Vec<u64>>>,
    /// Tests: the size below which state.json is written whole (None: SMALL), and the segments' size that makes the
    /// next save whole (None: 1 / COMPACT_SHARE of state.json).
    pub(super) small: Option<usize>,
    pub(super) compact: Option<usize>,
}

impl Journal {
    /// Whether this save writes state.json whole.
    pub(super) fn whole(&self) -> bool {
        !self.ready || self.snap_bytes < self.small.unwrap_or(SMALL) || self.journal_bytes > self.compact.unwrap_or(self.snap_bytes / COMPACT_SHARE)
    }

    /// SC-1a round 2: the marks are sound and state.json is past SMALL, and only the segments' size asks for it whole:
    /// the save folds the files (`Hub::fold_journal`) instead of copying the state under the hub's lock.
    pub(super) fn fold_due(&self) -> bool {
        self.ready && self.snap_bytes >= self.small.unwrap_or(SMALL) && self.journal_bytes > self.compact.unwrap_or(self.snap_bytes / COMPACT_SHARE)
    }

    /// Segments were written since state.json.
    pub(super) fn has_segments(&self) -> bool {
        self.seq > 0
    }

    /// How many segments were written since state.json.
    pub(super) fn segments(&self) -> u64 {
        self.seq
    }

    /// state.json was just written whole as `text` (the state `value`): the marks start again from it.
    pub(super) fn rebase(&mut self, text: &str, value: &Value) {
        self.base = base_of(text.as_bytes());
        self.seq = 0;
        self.snap_bytes = text.len();
        self.journal_bytes = 0;
        self.nodes.clear();
        self.lists.clear();
        if let Value::Object(o) = value {
            for (name, v) in o {
                match v {
                    Value::Object(section) if LISTS.contains(&name.as_str()) => {
                        let saved = section.iter().map(|(k, list)| (k.clone(), list.as_array().map(|a| a.iter().map(|m| m.as_object().map_or(0, hash_obj)).collect()).unwrap_or_default())).collect();
                        self.lists.insert(name.clone(), saved);
                    }
                    Value::Object(section) => {
                        self.nodes.insert(name.clone(), marks_of(section, if name == "ext" { EXT_DEPTH } else { 0 }));
                    }
                    _ => {}
                }
            }
        }
        self.ready = true;
    }

    /// A write failed: the next save writes state.json whole.
    pub(super) fn broken(&mut self) {
        self.ready = false;
    }

    /// One segment of `bytes` was written.
    pub(super) fn appended(&mut self, bytes: usize) {
        self.seq += 1;
        self.journal_bytes += bytes;
    }

    pub(super) fn next_seq(&self) -> u64 {
        self.seq + 1
    }

    pub(super) fn base(&self) -> &str {
        &self.base
    }
}

impl State {
    /// A whole save is being made: what was touched is in it.
    pub(super) fn journal_forget(&mut self) {
        for kept in [&mut self.dms, &mut self.invites, &mut self.rooms, &mut self.channel_msgs] {
            kept.forget_touched();
        }
        for kept in [&mut self.directory, &mut self.read, &mut self.receipts] {
            kept.forget_touched();
        }
    }

    /// SC-1a: what changed since the save `j` describes, as journal operations (its marks follow them).
    pub(super) fn journal_delta(&mut self, j: &mut Journal) -> Vec<Value> {
        let mut ops = Vec::new();
        // SC-1a round 3: the per-person sections hash only what was touched since the last save
        for (name, kept) in [("directory", &mut self.directory), ("read", &mut self.read), ("receipts", &mut self.receipts)] {
            diff_kept(name, j.nodes.entry(name.to_string()).or_default(), kept, &mut ops);
        }
        let sections: [(&str, &Obj); 17] = [
            ("left", &self.left),
            ("renewals", &self.renewals),
            ("renewed", &self.renewed),
            ("enrollments", &self.enrollments),
            ("consumed_seeds", &self.consumed_seeds),
            ("seed_requests", &self.seed_requests),
            ("seeded", &self.seeded),
            ("denied", &self.denied),
            ("organizations", &self.org_edits),
            ("status", &self.statuses),
            ("meetings", &self.meetings),
            ("channels", &self.channels),
            ("channel_read", &self.channel_read),
            ("prefs", &self.prefs),
            ("emoji", &self.emoji),
            ("attendance", &self.attendance),
            ("push_tokens", &self.push_tokens),
        ];
        for (name, o) in sections {
            let marks = j.nodes.entry(name.to_string()).or_default();
            diff_obj(&mut vec![name.to_string()], marks, o, 0, &mut ops);
        }
        // `ext` as `pr_ext` writes it (the API presence stores in its `presence` slice), compared without a copy
        let marks = j.nodes.entry("ext".to_string()).or_default();
        let presence = (!self.presence.is_empty()).then(|| Value::Object(self.presence.iter().map(|(p, k)| (p.clone(), k.value())).collect()));
        let present = |k: &str| if k == PR_EXT { presence.is_some() } else { self.ext.contains_key(k) };
        let gone: Vec<String> = marks.keys().filter(|k| !present(k)).cloned().collect();
        for k in gone {
            marks.remove(&k);
            ops.push(Value::Array(vec![Value::from("del"), path_value(&["ext".to_string(), k])]));
        }
        let mut path = vec!["ext".to_string()];
        for (k, v) in self.ext.iter().filter(|(k, _)| k.as_str() != PR_EXT) {
            diff_entry(&mut path, marks, k, v, EXT_DEPTH, &mut ops);
        }
        if let Some(p) = &presence {
            diff_entry(&mut path, marks, PR_EXT, p, EXT_DEPTH, &mut ops);
        }
        for (name, kept) in [("dms", &mut self.dms), ("invites", &mut self.invites), ("rooms", &mut self.rooms), ("channel_messages", &mut self.channel_msgs)] {
            let saved = j.lists.entry(name.to_string()).or_default();
            for key in kept.take_touched(saved) {
                diff_list(name, &key, kept.get(&key), saved, &mut ops);
            }
        }
        ops
    }
}

// ── segments on disk ─────────────────────────────────────────────────────────────────────────────────────────

/// The base a segment names: the sha256 (16 hex) of the state.json text it follows.
fn base_of(text: &[u8]) -> String {
    crate::codec::hex(&crate::codec::sha256(text))[..16].to_string()
}

fn segment_name(seq: u64) -> String {
    format!("{seq:010}.json")
}

/// Write segment `seq` (its operations after the state.json of `base`): a hidden temporary file, synced, renamed, the
/// folder synced. Its size in bytes.
pub(super) fn write_segment(state_dir: &Path, base: &str, seq: u64, ops: Vec<Value>) -> std::io::Result<usize> {
    let body = pj::dumps_compact(&Value::Object(obj([("v", Value::from(1)), ("base", Value::from(base)), ("seq", Value::from(seq)), ("ops", Value::Array(ops))])));
    let sum = crate::codec::hex(&crate::codec::sha256(body.as_bytes()));
    let text = format!("{body}\n{sum}\n");
    let dir = state_dir.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let name = segment_name(seq);
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut fh = opts.open(&tmp)?;
    fh.write_all(text.as_bytes())?;
    fh.sync_all()?;
    drop(fh);
    std::fs::rename(&tmp, dir.join(&name))?;
    sync_dir(&dir);
    Ok(text.len())
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

/// After state.json was written whole: every segment (and leftover temporary file) goes.
pub(super) fn clear_segments(state_dir: &Path) {
    let dir = state_dir.join(DIR);
    let Ok(names) = std::fs::read_dir(&dir) else { return };
    for e in names.flatten() {
        if e.file_type().is_ok_and(|t| t.is_file()) {
            if let Err(err) = std::fs::remove_file(e.path()) {
                log_warn(&format!("journal: cannot remove {}: {err}", e.path().display()));
            }
        }
    }
    sync_dir(&dir);
}

/// The operations of one segment file, checked: its checksum, its base and its number.
fn read_segment(text: &[u8], base: &str, seq: u64) -> Result<Vec<Value>, String> {
    let text = std::str::from_utf8(text).map_err(|_| "not UTF-8".to_string())?;
    let (body, sum) = text.strip_suffix('\n').and_then(|t| t.rsplit_once('\n')).ok_or("incomplete")?;
    if crate::codec::hex(&crate::codec::sha256(body.as_bytes())) != sum {
        return Err("its checksum does not match (written only in part)".into());
    }
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if v.get("v").and_then(Value::as_i64) != Some(1) || v.get("base").and_then(Value::as_str) != Some(base) || v.get("seq").and_then(Value::as_u64) != Some(seq) {
        return Err("another version, base or number".into());
    }
    match v.get("ops") {
        Some(Value::Array(ops)) => Ok(ops.clone()),
        _ => Err("no operations".into()),
    }
}

fn path_of(v: Option<&Value>) -> Option<Vec<&str>> {
    let p: Vec<&str> = v?.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
    (!p.is_empty()).then_some(p)
}

/// The object at `path` (made when missing or not an object).
fn walk<'a>(state: &'a mut Obj, path: &[&str]) -> &'a mut Obj {
    let mut at = state;
    for k in path {
        at = obj_mut(at, k);
    }
    at
}

/// One operation, checked: (kind, path, the rest).
fn op_parts(op: &Value) -> Option<(&str, Vec<&str>)> {
    let kind = op.get(0)?.as_str()?;
    let path = path_of(op.get(1))?;
    let shaped = match kind {
        "set" => op.get(2).is_some(),
        "del" => true,
        "tail" => op.get(2).is_some_and(Value::is_u64) && op.get(3).is_some_and(Value::is_u64) && op.get(4).is_some_and(Value::is_array),
        _ => false,
    };
    shaped.then_some((kind, path))
}

/// One checked operation (`op_parts`) onto the state as state.json holds it.
fn apply(state: &mut Obj, op: &Value) {
    let Some((kind, path)) = op_parts(op) else { return };
    let Some((last, parents)) = path.split_last() else { return };
    let parent = walk(state, parents);
    match kind {
        "set" => {
            parent.insert(last.to_string(), op[2].clone());
        }
        "del" => {
            parent.shift_remove(*last);
        }
        _ => {
            let (drop, keep) = (op[2].as_u64().unwrap_or(0) as usize, op[3].as_u64().unwrap_or(0) as usize);
            let old = parent.get(*last).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            let from = drop.min(old.len());
            let to = from.saturating_add(keep).min(old.len());
            let mut list: Vec<Value> = old[from..to].to_vec();
            list.extend(op[4].as_array().into_iter().flatten().cloned());
            parent.insert(last.to_string(), Value::Array(list));
        }
    }
}

/// What replaying the journal did.
#[derive(Debug, Default, PartialEq)]
pub struct Replayed {
    pub segments: u64,
    /// A segment that could not be applied (the replay stopped there): its name and why.
    pub stopped: Option<(String, String)>,
}

/// Apply to `state` (state.json's `text`, parsed) the segments that follow it, in order. `aside`: move a damaged
/// segment out of the way (`.<name>.bad`); a reader that only looks leaves the folder as it is.
pub fn replay(state_dir: &Path, text: &[u8], state: &mut Obj, aside: bool) -> Replayed {
    let base = base_of(text);
    let dir = state_dir.join(DIR);
    let mut out = Replayed::default();
    for seq in 1.. {
        let name = segment_name(seq);
        let path = dir.join(&name);
        let Ok(data) = std::fs::read(&path) else { break };
        // a segment applies whole or not at all: every operation is checked before the first is applied
        let applied = read_segment(&data, &base, seq).and_then(|ops| {
            if !ops.iter().all(|op| op_parts(op).is_some()) {
                return Err("a malformed operation".into());
            }
            for op in &ops {
                apply(state, op);
            }
            Ok(())
        });
        if let Err(why) = applied {
            if aside {
                let _ = std::fs::rename(&path, dir.join(format!(".{name}.bad")));
            }
            out.stopped = Some((name, why));
            break;
        }
        out.segments = seq;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn who(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), kind: "person".into(), ..Default::default() }
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meet-journal-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A hub on `dir` that writes the journal for any state (state.json whole only at its first save; `compact`: the
    /// segments' size that writes it whole again, None for half of state.json).
    fn hub_with(dir: &Path, compact: Option<usize>) -> Hub {
        let h = Hub::new(Some(dir.to_path_buf()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        h.journal_limits(0, compact);
        // the slices a load makes sound (its prune), so a relay that loads this state compares equal
        h.st.lock().prune(pj::now());
        h
    }

    fn hub_on(dir: &Path) -> Hub {
        hub_with(dir, Some(usize::MAX))
    }

    fn message(id: &str, text: &str) -> Obj {
        obj([("id", json!(id)), ("from", json!("ann@x")), ("to", json!("ben@x")), ("ts", json!(pj::now())), ("text", json!(text))])
    }

    fn say(h: &Hub, id: &str, text: &str) {
        let mut st = h.st.lock();
        st.dms.entry(conv("ann@x", "ben@x")).or_default().push(message(id, text));
        st.dirty = true;
    }

    fn segments(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir.join(DIR)).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    /// The sections (and `ext` slices) where two state.json texts differ, with both values cut short.
    fn differ(a: &str, b: &str) -> Vec<String> {
        let (a, b): (Value, Value) = (serde_json::from_str(a).unwrap(), serde_json::from_str(b).unwrap());
        let mut out = Vec::new();
        for (k, va) in a.as_object().unwrap() {
            let vb = &b[k];
            if va == vb {
                continue;
            }
            let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
            match (va, vb) {
                (Value::Object(x), Value::Object(y)) => {
                    for (s, sx) in x {
                        if y.get(s) != Some(sx) {
                            out.push(format!("{k}.{s}: {} vs {}", short(sx), y.get(s).map(short).unwrap_or_default()));
                        }
                    }
                    for s in y.keys().filter(|s| !x.contains_key(*s)) {
                        out.push(format!("{k}.{s}: only in the second"));
                    }
                }
                _ => out.push(format!("{k}: {} vs {}", short(va), short(vb))),
            }
        }
        out
    }

    fn ops_of(dir: &Path, name: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(dir.join(DIR).join(name)).unwrap();
        let body: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        body["ops"].as_array().unwrap().clone()
    }

    /// After the first (whole) save, each save writes only what changed: a new person's entry, a new conversation
    /// whole, then one more message as a `tail` of one message; state.json is not touched.
    #[test]
    fn a_save_writes_only_what_changed() {
        let dir = scratch();
        let h = hub_on(&dir);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        let whole = std::fs::read(dir.join(STATE_FILE)).unwrap();
        assert!(segments(&dir).is_empty());
        h.hello(&who("ben@x", "bbbbbbbbbbbbbbbb"), "", &Obj::new()).unwrap();
        say(&h, "m1", "one");
        h.save_synced().unwrap();
        assert_eq!(std::fs::read(dir.join(STATE_FILE)).unwrap(), whole, "state.json stays as it was");
        assert_eq!(segments(&dir), ["0000000001.json"]);
        let ops = ops_of(&dir, "0000000001.json");
        let paths: Vec<Value> = ops.iter().map(|o| o[1].clone()).collect();
        assert!(paths.contains(&json!(["directory", "ben@x"])), "{paths:?}");
        assert!(paths.contains(&json!(["dms", "ann@x ben@x"])), "{paths:?}");
        assert!(!paths.contains(&json!(["directory", "ann@x"])), "an unchanged person is not written: {paths:?}");
        say(&h, "m2", "two");
        h.save_synced().unwrap();
        let ops = ops_of(&dir, "0000000002.json");
        assert_eq!(ops, [json!(["tail", ["dms", "ann@x ben@x"], 0, 1, [Value::Object(h.st.lock().dms["ann@x ben@x"][1].clone())]])]);
        // nothing changed: no segment
        h.save_synced().unwrap();
        assert_eq!(segments(&dir).len(), 2);
        // a fresh relay reads the same state, and so does a reader outside it
        let text = std::fs::read(dir.join(STATE_FILE)).unwrap();
        let mut parsed = match serde_json::from_slice::<Value>(&text).unwrap() {
            Value::Object(o) => o,
            _ => unreachable!(),
        };
        assert_eq!(replay(&dir, &text, &mut parsed, false), Replayed { segments: 2, stopped: None });
        let again = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        let now = h.st.lock().snapshot();
        assert_eq!(differ(&again.st.lock().snapshot(), &now), Vec::<String>::new());
        assert_eq!(differ(&pj::dumps(&Value::Object(read_state(&dir).unwrap())), &now), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A crash while a segment was being written: a segment that lost its tail and a temporary file are left. The
    /// relay starts from state.json and the whole segments before it, sets the damaged one aside, and its first save
    /// writes state.json whole and clears the journal.
    #[test]
    fn a_crash_mid_write_replays_the_whole_segments_only() {
        let dir = scratch();
        let h = hub_on(&dir);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        say(&h, "m1", "one");
        h.save_synced().unwrap();
        say(&h, "m2", "two");
        h.save_synced().unwrap();
        let kept = h.st.lock().snapshot();
        say(&h, "m3", "three");
        h.save_synced().unwrap();
        drop(h);
        // the third segment lost its last bytes; a fourth never got past its temporary file
        let third = dir.join(DIR).join("0000000003.json");
        let data = std::fs::read(&third).unwrap();
        std::fs::write(&third, &data[..data.len() / 2]).unwrap();
        std::fs::write(dir.join(DIR).join(".0000000004.json.tmp"), b"{\"v\":1,").unwrap();
        let restarted = hub_on(&dir);
        assert_eq!(differ(&restarted.st.lock().snapshot(), &kept), Vec::<String>::new(), "the state the second segment left");
        assert!(dir.join(DIR).join(".0000000003.json.bad").exists());
        assert!(restarted.st.lock().dirty, "folded into state.json by the first save");
        restarted.save_synced().unwrap();
        assert!(segments(&dir).is_empty(), "{:?}", segments(&dir));
        let text = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        assert_eq!(differ(&text, &kept), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A segment from before the last whole save (its base is another state.json) is never applied.
    #[test]
    fn a_segment_of_another_base_is_ignored() {
        let dir = scratch();
        let h = hub_on(&dir);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        say(&h, "m1", "one");
        h.save_synced().unwrap();
        let stale = std::fs::read(dir.join(DIR).join("0000000001.json")).unwrap();
        // a clean stop writes state.json whole and clears the journal
        h.close();
        assert!(segments(&dir).is_empty());
        let closed = std::fs::read_to_string(dir.join(STATE_FILE)).unwrap();
        // a stale segment copied back (a standby that pulled in between) changes nothing
        say(&h, "m2", "two");
        std::fs::write(dir.join(DIR).join("0000000001.json"), stale).unwrap();
        let mut state = match serde_json::from_str::<Value>(&closed).unwrap() {
            Value::Object(o) => o,
            _ => unreachable!(),
        };
        let replayed = replay(&dir, closed.as_bytes(), &mut state, false);
        assert_eq!((replayed.segments, replayed.stopped.map(|s| s.0)), (0, Some("0000000001.json".to_string())));
        assert_eq!(Value::Object(state), serde_json::from_str::<Value>(&closed).unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Once the segments reach half of state.json's size, the next save writes it whole again; deep `ext` changes
    /// are written at their own entry.
    #[test]
    fn the_journal_is_compacted_and_ext_is_compared_deep() {
        let dir = scratch();
        let h = hub_with(&dir, None);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        {
            let mut st = h.st.lock();
            let big: Obj = (0..200).map(|i| (format!("k{i}"), json!("x".repeat(40)))).collect();
            st.ext.insert("slice".into(), json!({"part": big}));
            st.dirty = true;
        }
        h.save_synced().unwrap();
        let size = std::fs::metadata(dir.join(STATE_FILE)).unwrap().len() as usize;
        {
            let mut st = h.st.lock();
            st.ext["slice"]["part"]["k7"] = json!("changed");
            st.dirty = true;
        }
        h.save_synced().unwrap();
        assert_eq!(ops_of(&dir, "0000000001.json"), [json!(["set", ["ext", "slice", "part", "k7"], "changed"])]);
        let mut n = 0;
        while !segments(&dir).is_empty() && n < 1000 {
            say(&h, &format!("m{n}"), &"y".repeat(200));
            h.save_synced().unwrap();
            n += 1;
        }
        assert!(segments(&dir).is_empty() && n > 1 && n < 1000, "compacted after {n} saves");
        assert!(std::fs::metadata(dir.join(STATE_FILE)).unwrap().len() as usize > size);
        let again = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        assert_eq!(differ(&again.st.lock().snapshot(), &h.st.lock().snapshot()), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The operations replay as a save made them: a list's tail, a delete, a set under a missing parent.
    #[test]
    fn operations_apply_to_the_state_json_form() {
        let mut state = match json!({"dms": {"a b": [1, 2, 3]}, "directory": {"x": {"name": "X"}}}) {
            Value::Object(o) => o,
            _ => unreachable!(),
        };
        for op in [json!(["tail", ["dms", "a b"], 1, 2, [4]]), json!(["del", ["directory", "x"]]), json!(["set", ["ext", "s", "k"], 5])] {
            assert!(op_parts(&op).is_some());
            apply(&mut state, &op);
        }
        assert_eq!(Value::Object(state), json!({"dms": {"a b": [2, 3, 4]}, "directory": {}, "ext": {"s": {"k": 5}}}));
        for bad in [json!(["tail", ["dms"], "1", 2, []]), json!(["set", []]), json!(["put", ["a"], 1]), json!("set")] {
            assert!(op_parts(&bad).is_none(), "{bad}");
        }
    }
}

/// state.json with its journal applied: the state the last save left (None when there is no readable state.json).
/// For readers outside the running relay (the operator's commands).
pub fn read_state(state_dir: &Path) -> Option<Obj> {
    let text = std::fs::read(state_dir.join(STATE_FILE)).ok()?;
    let mut state = match serde_json::from_slice::<Value>(&text).ok()? {
        Value::Object(o) => o,
        _ => return None,
    };
    replay(state_dir, &text, &mut state, false);
    Some(state)
}
