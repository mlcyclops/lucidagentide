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
// conversations were touched. Bounded appends hash just the new tail. Any other mutation invalidates that shortcut
// for the conversation. An MR-1 standby copies `journal/` with the replica set (meet_cluster.rs SET_DIRS).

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
    /// Some(n): n bounded appends only. None: arbitrary edits, including through a mutable borrow.
    touched: HashMap<String, Option<usize>>,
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
        Kept { map, ..Self::default() }
    }

    /// The retained prefix is a suffix of the last save. Never expose a mutable borrow on this path.
    pub(super) fn append(&mut self, key: &str, line: Obj, limit: usize) {
        if !self.all {
            match self.touched.get_mut(key) {
                Some(Some(n)) => *n += 1,
                Some(None) => {}
                None => {
                    self.touched.insert(key.to_string(), Some(1));
                }
            }
        }
        let lines = match self.map.get_mut(key) {
            Some(lines) => lines,
            None => self.map.entry(key.to_string()).or_default(),
        };
        if lines.len() >= limit {
            lines.drain(..lines.len() + 1 - limit);
        }
        lines.push(line);
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Vec<Obj>> {
        let found = self.map.get_mut(key);
        if found.is_some() {
            self.touched.insert(key.to_string(), None);
        }
        found
    }

    pub fn entry(&mut self, key: String) -> indexmap::map::Entry<'_, String, Vec<Obj>> {
        self.touched.insert(key.clone(), None);
        self.map.entry(key)
    }

    pub fn insert(&mut self, key: String, list: Vec<Obj>) -> Option<Vec<Obj>> {
        self.touched.insert(key.clone(), None);
        self.map.insert(key, list)
    }

    pub fn shift_remove(&mut self, key: &str) -> Option<Vec<Obj>> {
        self.touched.insert(key.to_string(), None);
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
    fn take_touched(&mut self, saved: &ListMarks) -> Vec<(String, Option<usize>)> {
        let mut keys: Vec<_> = if std::mem::take(&mut self.all) {
            self.touched.clear();
            saved.keys().filter(|k| !self.map.contains_key(k.as_str())).chain(self.map.keys()).map(|k| (k.clone(), None)).collect()
        } else {
            self.touched.drain().collect()
        };
        keys.sort_by_key(|(k, _)| self.map.get_index_of(k.as_str()).map_or(0, |i| i + 1));
        keys
    }

    fn forget_touched(&mut self) {
        self.touched.clear();
        self.all = false;
    }

    fn touch_all(&mut self) {
        self.all = true;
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

    fn touch_all(&mut self) {
        self.all = true;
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

type ListMarks = HashMap<String, VecDeque<u64>>;

/// The operation that makes the saved messages of conversation `key` (their hashes `saved`) `now`, if any.
fn diff_list(section: &str, key: &str, now: Option<&Vec<Obj>>, appended: Option<usize>, saved: &mut ListMarks, ops: &mut Vec<Value>) {
    let path = Value::Array(vec![Value::from(section), Value::from(key)]);
    let Some(list) = now else {
        if saved.remove(key).is_some() {
            ops.push(Value::Array(vec![Value::from("del"), path]));
        }
        return;
    };
    // A new conversation or full turnover needs a set. Otherwise pop only the evicted hashes,
    // without hashing or moving any of the retained prefix under the hub lock.
    if let (Some(n), Some(old)) = (appended, saved.get_mut(key)) {
        let keep = list.len().saturating_sub(n);
        if keep > 0 {
            let drop = old.len() - keep;
            old.drain(..drop);
            old.extend(list[keep..].iter().map(hash_obj));
            let add = Value::Array(list[keep..].iter().cloned().map(Value::Object).collect());
            ops.push(Value::Array(vec![Value::from("tail"), path, Value::from(drop), Value::from(keep), add]));
            return;
        }
    }
    let hashes: VecDeque<u64> = list.iter().map(hash_obj).collect();
    let whole = || Value::Array(list.iter().cloned().map(Value::Object).collect());
    match saved.get(key) {
        None => ops.push(Value::Array(vec![Value::from("set"), path, whole()])),
        Some(old) if *old == hashes => {}
        Some(old) => {
            // the saved list from `drop` on, as long as it matches the start of the new one, stays; the rest is new
            let drop = hashes.front().map_or(old.len(), |h| old.iter().position(|x| x == h).unwrap_or(old.len()));
            let keep = old.iter().skip(drop).zip(&hashes).take_while(|(a, b)| a == b).count();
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
    lists: HashMap<String, ListMarks>,
    /// Tests: the size below which state.json is written whole (None: SMALL), and the segments' size that makes the
    /// next save whole (None: 1 / COMPACT_SHARE of state.json).
    pub(super) small: Option<usize>,
    pub(super) compact: Option<usize>,
    /// MR-2a 4.2: operations the change log refused (`ChangeSink::commit` failed), committed first at the next save.
    pending: Vec<Value>,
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
        self.mark_all(value);
        self.ready = true;
    }

    /// MR-2a 4.4: the marks describe `value` (the state on disk after recovery, which the change log holds), so the
    /// next delta is relative to it; what is on disk is not described (a first save still writes state.json whole).
    pub(super) fn prime(&mut self, value: &Value) {
        self.mark_all(value);
    }

    /// The marks of every section of `value` (state.json's form), `mesh` left out (never diffed).
    fn mark_all(&mut self, value: &Value) {
        self.nodes.clear();
        self.lists.clear();
        if let Value::Object(o) = value {
            for (name, v) in o.iter().filter(|(name, _)| name.as_str() != MESH_KEY) {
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
    }

    /// MR-2a 4.2: the operations a failed commit left, to go first in this save's batch.
    pub(super) fn take_pending(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.pending)
    }

    /// MR-2a 4.2: the change log refused `ops`; they go first at the next save (the marks already follow them).
    pub(super) fn keep_pending(&mut self, ops: Vec<Value>) {
        self.pending = ops;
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

    /// MR-2a 4.4: the marks were primed from another value than the one in memory: the next delta compares every
    /// entry of the kept sections, not only the touched ones.
    pub(super) fn journal_touch_all(&mut self) {
        for kept in [&mut self.dms, &mut self.invites, &mut self.rooms, &mut self.channel_msgs] {
            kept.touch_all();
        }
        for kept in [&mut self.directory, &mut self.read, &mut self.receipts] {
            kept.touch_all();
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
        if !self.admission_floors.is_empty() {
            let marks = j.nodes.entry("admission_floors".to_string()).or_default();
            diff_obj(&mut vec!["admission_floors".to_string()], marks, &self.admission_floors, 0, &mut ops);
        } else if j.nodes.remove("admission_floors").is_some() {
            ops.push(Value::Array(vec![Value::from("del"), path_value(&["admission_floors".to_string()])]));
        }
        // FE-1p 2.3 `orgs` (MR-2a S3: the change log may not miss a key), compared field by field; gone as a whole
        match self.orgs.as_ref().map(|o| o.to_value(true)) {
            Some(Value::Object(o)) => {
                let marks = j.nodes.entry("orgs".to_string()).or_default();
                diff_obj(&mut vec!["orgs".to_string()], marks, &o, 0, &mut ops);
            }
            _ => {
                if j.nodes.remove("orgs").is_some() {
                    ops.push(Value::Array(vec![Value::from("del"), path_value(&["orgs".to_string()])]));
                }
            }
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
            for (key, appended) in kept.take_touched(saved) {
                diff_list(name, &key, kept.get(&key), appended, saved, &mut ops);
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

    #[test]
    fn room_wait_cutoff_survives_journal_restart_without_changing_the_past_visit() {
        let dir = scratch();
        let h = hub_on(&dir);
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let join = |hub: &Hub, who: &Identity| hub.join("ops", who, "", false, None).unwrap();
        let a = pj::text_of(&join(&h, &ann), "peer");
        let b = pj::text_of(&join(&h, &ben), "peer");
        h.leave(&b, &ben).unwrap();
        h.save_synced().unwrap();
        h.recording(&a, &ann, Some(&json!(true)), Some(&json!(true)), None).unwrap();
        assert_eq!(h.recording(&a, &ann, Some(&json!(true)), None, None).unwrap()["on"], true);
        let held = join(&h, &ben);
        assert_eq!(held["admission_pending"], true);
        h.caption(&a, &ann, "held", None, None, None).unwrap();
        h.save_synced().unwrap();
        assert_eq!(join(&hub_on(&dir), &ben)["missed"]["lines"], json!([]));
        h.leave(&pj::text_of(&held, "peer"), &ben).unwrap();
        h.caption(&a, &ann, "after", None, None, None).unwrap();
        h.save_synced().unwrap();
        let again = hub_on(&dir);
        let back = join(&again, &ben);
        assert_eq!(back["missed"]["lines"].as_array().unwrap().len(), 1);
        assert_eq!(back["missed"]["lines"][0]["text"], "after");
        again.leave(&pj::text_of(&back, "peer"), &ben).unwrap();
        again.save_synced().unwrap();
        assert!(!read_state(&dir).unwrap().contains_key("admission_floors"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Check both retention boundaries, then edit retained rows on either side of an append. Dropping
    /// a prefix must not shift the journal's hashes out of alignment, lose edits, or revive removed rows.
    #[test]
    fn room_append_and_rollover_replay_exactly_even_with_interleaved_edits() {
        for size in [100, ROOM_LOG_KEEP] {
            let h = Hub::new(None, &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
            let mut st = h.st.lock();
            let row = |n: usize| obj([("kind", json!("chat")), ("id", json!(n)), ("text", json!("words"))]);
            for i in 0..size {
                st.room_log("ops", &mut row(i));
            }
            let base = st.snapshot_value();
            let mut j = Journal::default();
            j.prime(&base);
            st.journal_forget();
            let mut saved = as_obj_of(base);
            for step in 0..4 {
                if step == 1 {
                    st.rooms.get_mut("ops").unwrap()[4].insert("text".into(), json!("edited first"));
                }
                st.room_log("ops", &mut row(size + step * 2));
                st.room_log("ops", &mut row(size + step * 2 + 1));
                if step == 2 {
                    st.rooms.get_mut("ops").unwrap()[9].insert("text".into(), json!("edited last"));
                }
                let ops = st.journal_delta(&mut j);
                if step == 0 || step == 3 {
                    let drop = if size == ROOM_LOG_KEEP { 2 } else { 0 };
                    let list = &st.rooms["ops"];
                    let keep = list.len() - 2;
                    assert!(ops.contains(&json!(["tail", ["rooms", "ops"], drop, keep, &list[keep..]])));
                }
                for op in &ops {
                    assert!(apply_op(&mut saved, op));
                }
                assert_eq!(saved["rooms"], st.snapshot_value()["rooms"]);
            }
            // Retention or a replacement invalidates every fast path, even if an append follows.
            st.rooms.retain(|_, lines| {
                lines.drain(..lines.len() - 1);
                true
            });
            st.room_log("ops", &mut row(size + 9));
            for op in st.journal_delta(&mut j) {
                assert!(apply_op(&mut saved, &op));
            }
            assert_eq!(saved["rooms"], st.snapshot_value()["rooms"]);
        }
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
        h.quiesce();
        h.close().unwrap();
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

    // ── MR-2a S3: the save hook ──────────────────────────────────────────────────────────────────────────────

    /// A change log that records every batch (gens 1, 2, ... of origin `n1`, epoch 1), or refuses while `fail`.
    #[derive(Default)]
    struct Rec {
        batches: Mutex<Vec<Vec<Value>>>,
        fail: AtomicBool,
    }

    impl ChangeSink for Rec {
        fn commit(&self, ops: &[Value]) -> Result<Option<MeshMark>, String> {
            if self.fail.load(Ordering::Relaxed) {
                return Err("the log is down".into());
            }
            if ops.is_empty() {
                return Ok(None);
            }
            let mut b = self.batches.lock();
            b.push(ops.to_vec());
            Ok(Some(MeshMark { origin: "n1".into(), gen: b.len() as u64, epoch: 1 }))
        }
    }

    fn sink_on(h: &Hub) -> Arc<Rec> {
        let rec = Arc::new(Rec::default());
        h.set_change_sink(rec.clone());
        rec
    }

    /// A change log whose first commit lets a message in, as a request does between a save's batch and its write.
    #[derive(Default)]
    struct Racing {
        hub: Mutex<Option<Arc<Hub>>>,
        batches: Mutex<Vec<Vec<Value>>>,
    }

    impl ChangeSink for Racing {
        fn commit(&self, ops: &[Value]) -> Result<Option<MeshMark>, String> {
            if ops.is_empty() {
                return Ok(None);
            }
            let gen = {
                let mut b = self.batches.lock();
                b.push(ops.to_vec());
                b.len() as u64
            };
            if let Some(h) = self.hub.lock().take() {
                say(&h, "late", "between the batch and the write");
            }
            Ok(Some(MeshMark { origin: "n1".into(), gen, epoch: 1 }))
        }
    }

    /// A message that lands while a whole save commits its batch is in no batch yet: it goes in the next one. Before,
    /// the whole write took it into state.json and the marks, so no batch ever carried it to a replica.
    #[test]
    fn a_write_during_a_whole_saves_commit_goes_in_the_next_batch() {
        let dir = scratch();
        let h = Arc::new(hub_with(&dir, None));
        let sink = Arc::new(Racing::default());
        *sink.hub.lock() = Some(h.clone());
        h.set_change_sink(sink.clone());
        say(&h, "early", "before the save");
        h.save_as(true, false).unwrap();
        h.save_synced().unwrap();
        let batches = sink.batches.lock().clone();
        let holds = |b: &[Value], id: &str| b.iter().any(|op| op.to_string().contains(&format!("\"id\":\"{id}\"")));
        assert!(holds(&batches[0], "early") && !holds(&batches[0], "late"), "{:?}", batches[0]);
        assert_eq!(batches.len(), 2, "the late message makes a second batch");
        assert!(holds(&batches[1], "late"), "{:?}", batches[1]);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn as_obj_of(v: Value) -> Obj {
        match v {
            Value::Object(o) => o,
            _ => unreachable!(),
        }
    }

    fn without_mesh(mut o: Obj) -> Obj {
        o.shift_remove(MESH_KEY);
        o
    }

    /// Step `i` of a scripted mix of writes over every kind of section.
    fn script(h: &Hub, i: usize) {
        if i % 7 == 0 {
            h.hello(&who(&format!("p{i}@x"), &format!("{i:016}")), "", &Obj::new()).unwrap();
        }
        say(h, &format!("m{i}"), &format!("message {i}"));
        let mut st = h.st.lock();
        if i % 3 == 0 {
            st.channels.insert("c1".into(), json!({"name": "c1", "at": i}));
            st.channel_msgs.entry("c1".into()).or_default().push(message(&format!("c{i}"), "in the channel"));
        }
        if i % 4 == 0 {
            st.read.insert("ann@x".into(), json!({"ann@x ben@x": i}));
            st.channel_read.insert("ann@x".into(), json!({"c1": i}));
        }
        st.receipts.insert("ben@x".into(), json!({"m": i}));
        st.prefs.insert("ann@x".into(), json!({"theme": i % 2}));
        st.emoji.insert(format!("e{}", i % 3), json!({"by": "ann@x", "at": i}));
        if i % 9 == 0 {
            st.emoji.shift_remove("e0");
        }
        st.push_tokens.insert("ann@x".into(), json!([format!("tok{}", i % 5)]));
        st.ext.insert("wa".into(), json!({"k": {"n": i, "fixed": "x"}}));
        if i < 30 {
            st.ext.insert("phone".into(), json!({"line": {"at": i}}));
        } else {
            st.ext.shift_remove("phone");
        }
        match i {
            5 => st.orgs = Some(OrgsPart::migrating(1_796_100_000, vec!["ann@x".into()])),
            20 => st.orgs = Some(OrgsPart::signed(1_796_100_000, 1_796_200_000)),
            25 => {
                st.directory.shift_remove("p7@x");
            }
            40 => st.dms.retain(|_, list| {
                let cut = list.len().saturating_sub(3);
                list.drain(..cut);
                true
            }),
            45 => {
                st.channel_msgs.shift_remove("c1");
            }
            _ => {}
        }
        st.dirty = true;
    }

    /// (a) Replay equivalence: the batches a hub commits over 50 saves (segments, folds and whole writes in between),
    /// applied with `apply_op` to the first snapshot, give its state at the end; the state on disk names the last.
    #[test]
    fn the_committed_batches_replay_to_the_hubs_state() {
        let dir = scratch();
        let h = hub_with(&dir, Some(2_000));
        let rec = sink_on(&h);
        let mut state = as_obj_of(h.st.lock().snapshot_value());
        for i in 0..50 {
            script(&h, i);
            if i % 10 == 9 {
                h.save_as(true, false).unwrap();
            } else {
                h.save_synced().unwrap();
            }
        }
        let batches = rec.batches.lock().clone();
        assert_eq!(batches.len(), 50, "one batch per save that changed something");
        for op in batches.iter().flatten() {
            assert!(apply_op(&mut state, op), "{op}");
        }
        let now = without_mesh(as_obj_of(h.st.lock().snapshot_value()));
        assert_eq!(differ(&pj::dumps(&Value::Object(state)), &pj::dumps(&Value::Object(now))), Vec::<String>::new());
        let want: std::collections::BTreeMap<String, u64> = [("n1".to_string(), 50)].into();
        assert_eq!(h.mesh_applied(), want);
        // what is on disk (state.json and its segments) is what was committed, and names the last batch; compared as
        // written, not through `Hub::load`, which drops the script's synthetic channels, prefs, emoji and push tokens
        // (not valid entries of their kind) and reads receipt times as floats, exactly as it does in MR-1
        let on_disk = read_state(&dir).unwrap();
        assert_eq!(applied_of(&on_disk), want);
        let now = as_obj_of(h.st.lock().snapshot_value());
        assert_eq!(differ(&pj::dumps(&Value::Object(on_disk)), &pj::dumps(&Value::Object(now))), Vec::<String>::new());
        let again = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        assert_eq!(again.mesh_applied(), want);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (b) Every top-level key of state.json is covered by `journal_delta`: a state with every section filled, diffed
    /// against nothing, rebuilds whole; and an `orgs` change alone makes an operation.
    #[test]
    fn every_state_json_key_is_in_the_delta() {
        let dir = scratch();
        let h = hub_on(&dir);
        for i in 0..10 {
            script(&h, i);
        }
        {
            let mut guard = h.st.lock();
            let st = &mut *guard;
            let one = || json!({"x": 1});
            for o in [&mut st.left, &mut st.renewals, &mut st.renewed, &mut st.enrollments, &mut st.seed_requests, &mut st.seeded, &mut st.denied, &mut st.org_edits, &mut st.statuses, &mut st.meetings, &mut st.attendance] {
                o.insert("k@x".into(), one());
            }
            st.consumed_seeds.insert("seed".into(), json!(1.5));
            st.invites.insert("i1".into(), vec![message("i1", "invite")]);
            st.rooms.insert("r1".into(), vec![message("r1", "room")]);
        }
        let snapshot = without_mesh(as_obj_of(h.st.lock().snapshot_value()));
        for (k, v) in &snapshot {
            assert!(k == "v" || v.as_object().is_some_and(|o| !o.is_empty()), "the test fills every section: {k} is empty");
        }
        let mut j = Journal::default();
        let ops = {
            let mut st = h.st.lock();
            st.journal_touch_all();
            st.journal_delta(&mut j)
        };
        let mut rebuilt = obj([("v", Value::from(2))]);
        for op in &ops {
            assert!(apply_op(&mut rebuilt, op), "{op}");
        }
        assert_eq!(differ(&pj::dumps(&Value::Object(rebuilt)), &pj::dumps(&Value::Object(snapshot))), Vec::<String>::new());
        // an `orgs` change alone (MR-1 mode too) is a segment of its own
        h.save_synced().unwrap();
        assert!(segments(&dir).is_empty());
        {
            let mut st = h.st.lock();
            st.orgs = Some(OrgsPart::signed(1_796_100_000, 1_796_300_000));
            st.dirty = true;
        }
        h.save_synced().unwrap();
        let ops = ops_of(&dir, "0000000001.json");
        assert!(!ops.is_empty() && ops.iter().all(|o| o[1][0] == json!("orgs")), "{ops:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (c) A refused commit keeps the operations: nothing is written, and the next save commits them first.
    #[test]
    fn a_refused_commit_is_committed_first_at_the_next_save() {
        let dir = scratch();
        let h = hub_on(&dir);
        let rec = sink_on(&h);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        rec.fail.store(true, Ordering::Relaxed);
        say(&h, "m1", "one");
        assert!(h.save_synced().is_err());
        assert!(segments(&dir).is_empty(), "nothing written before the log has it");
        assert!(h.st.lock().dirty);
        rec.fail.store(false, Ordering::Relaxed);
        say(&h, "m2", "two");
        h.save_synced().unwrap();
        let batches = rec.batches.lock().clone();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[1].len(), 2, "{:?}", batches[1]);
        assert_eq!((&batches[1][0][0], &batches[1][1][0]), (&json!("set"), &json!("tail")));
        // the segment holds the batch and its mark
        let ops = ops_of(&dir, "0000000001.json");
        assert_eq!(ops.len(), 4);
        assert_eq!(ops[2..], mesh_ops(&MeshMark { origin: "n1".into(), gen: 2, epoch: 1 }));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (d) A crash after the log append, before the segment: the batch appended with `append_ops` (recovery) is all
    /// the reloaded hub needs.
    #[test]
    fn a_crash_between_log_and_segment_loses_nothing() {
        let dir = scratch();
        let h = hub_on(&dir);
        let rec = sink_on(&h);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        say(&h, "m1", "one");
        let _ = std::fs::remove_dir_all(dir.join(DIR));
        std::fs::write(dir.join(DIR), b"").unwrap();
        assert!(h.save_synced().is_err(), "the segment cannot be written");
        let batch = rec.batches.lock().last().cloned().unwrap();
        drop(h);
        std::fs::remove_file(dir.join(DIR)).unwrap();
        let mark = MeshMark { origin: "n1".into(), gen: 2, epoch: 1 };
        let mut ops = batch;
        ops.extend(mesh_ops(&mark));
        assert_eq!(append_ops(&dir, ops).unwrap(), 1);
        let again = Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        assert_eq!(again.st.lock().dms["ann@x ben@x"].len(), 1);
        assert_eq!(again.mesh_applied(), std::collections::BTreeMap::from([("n1".to_string(), 2)]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (e) A `tail` batch appended with `append_ops` applies once however often the state is read; a damaged segment
    /// is set aside and the next batch takes its place; `fold_files` keeps the state.
    #[test]
    fn appended_batches_apply_exactly_once() {
        let dir = scratch();
        std::fs::write(dir.join(STATE_FILE), pj::dumps(&json!({"v": 2, "dms": {"a b": [{"id": "1"}]}}))).unwrap();
        let mark = |gen| MeshMark { origin: "n1".into(), gen, epoch: 1 };
        let batch = |id: &str, gen| {
            let mut ops = vec![json!(["tail", ["dms", "a b"], 0, 9, [{"id": id}]])];
            ops.extend(mesh_ops(&mark(gen)));
            ops
        };
        assert_eq!(append_ops(&dir, batch("2", 5)).unwrap(), 1);
        for _ in 0..2 {
            let state = read_state(&dir).unwrap();
            assert_eq!(state["dms"]["a b"], json!([{"id": "1"}, {"id": "2"}]));
            assert_eq!(applied_of(&state), std::collections::BTreeMap::from([("n1".to_string(), 5)]));
        }
        // a segment cut short (a crash mid write) is set aside, and a later stale one removed
        std::fs::write(dir.join(DIR).join("0000000002.json"), b"{\"v\":1,").unwrap();
        std::fs::write(dir.join(DIR).join("0000000003.json"), b"stale").unwrap();
        assert_eq!(append_ops(&dir, batch("3", 6)).unwrap(), 2);
        assert!(!dir.join(DIR).join("0000000003.json").exists());
        let state = read_state(&dir).unwrap();
        assert_eq!(state["dms"]["a b"], json!([{"id": "1"}, {"id": "2"}, {"id": "3"}]));
        assert_eq!(applied_of(&state), std::collections::BTreeMap::from([("n1".to_string(), 6)]));
        assert!(fold_due(&dir));
        fold_files(&dir).unwrap();
        assert!(!fold_due(&dir));
        assert_eq!(read_state(&dir).unwrap(), state);
        assert!(segments(&dir).iter().all(|n| n.starts_with('.')), "{:?}", segments(&dir));
        // a malformed operation is refused whole
        assert_eq!(append_ops(&dir, vec![json!(["put", ["a"], 1])]).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert!(!apply_op(&mut Obj::new(), &json!(["set", []])));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (f) Without a sink nothing of the mesh is written.
    #[test]
    fn without_a_sink_state_json_has_no_mesh_part() {
        let dir = scratch();
        let h = hub_on(&dir);
        h.hello(&who("ann@x", "aaaaaaaaaaaaaaaa"), "", &Obj::new()).unwrap();
        h.save_synced().unwrap();
        say(&h, "m1", "one");
        h.save_synced().unwrap();
        assert!(ops_of(&dir, "0000000001.json").iter().all(|o| o[1][0] != json!(MESH_KEY)));
        assert!(read_state(&dir).unwrap().get(MESH_KEY).is_none());
        assert!(h.mesh_applied().is_empty());
        let _ = std::fs::remove_dir_all(dir);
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

// ── MR-2a: the change log's side of the journal (docs/multi-relay/plan-mr2a.md 4.2 to 4.4) ───────────────────

/// state.json's top-level part naming the change-log batches the state holds: `{"applied": {origin: gen}, "epoch": n}`.
pub const MESH_KEY: &str = "mesh";

/// A batch made durable in the change log: its origin, its (last) gen and the term it was written in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshMark {
    pub origin: String,
    pub gen: u64,
    pub epoch: u64,
}

/// The mesh coordinator's change log, as the hub's save sees it.
pub trait ChangeSink: Send + Sync {
    /// Under the hub's save lock, every save tick: this save's state operations (maybe none). Ok(Some) once the batch
    /// is durable in the change log; Ok(None) when nothing changed anywhere; Err keeps `ops` pending.
    fn commit(&self, ops: &[Value]) -> Result<Option<MeshMark>, String>;
}

/// The two operations that record `mark` in the state, written in the same segment (or whole write) as its batch.
pub fn mesh_ops(mark: &MeshMark) -> [Value; 2] {
    [
        Value::Array(vec![Value::from("set"), Value::Array(vec![Value::from(MESH_KEY), Value::from("applied"), Value::from(mark.origin.as_str())]), Value::from(mark.gen)]),
        Value::Array(vec![Value::from("set"), Value::Array(vec![Value::from(MESH_KEY), Value::from("epoch")]), Value::from(mark.epoch)]),
    ]
}

/// The state's `mesh` part after `mesh_ops(mark)`.
pub(super) fn note_mark(mesh: &mut Obj, mark: &MeshMark) {
    obj_mut(mesh, "applied").insert(mark.origin.clone(), Value::from(mark.gen));
    mesh.insert("epoch".into(), Value::from(mark.epoch));
}

/// Per origin, the last gen a `mesh` part says the state holds.
pub(super) fn applied_in(mesh: &Obj) -> std::collections::BTreeMap<String, u64> {
    let Some(Value::Object(applied)) = mesh.get("applied") else { return Default::default() };
    applied.iter().filter_map(|(origin, g)| Some((origin.clone(), g.as_u64()?))).collect()
}

/// Per origin, the last gen `state` (state.json's form) holds; empty when it has no `mesh` part.
pub fn applied_of(state: &Obj) -> std::collections::BTreeMap<String, u64> {
    match state.get(MESH_KEY) {
        Some(Value::Object(mesh)) => applied_in(mesh),
        _ => Default::default(),
    }
}

/// One operation onto `state` (state.json's form), checked: false (nothing applied) when it is malformed.
pub fn apply_op(state: &mut Obj, op: &Value) -> bool {
    if op_parts(op).is_none() {
        return false;
    }
    apply(state, op);
    true
}

/// The segments of the current state.json that `replay` would apply: the number after the last one. A damaged segment
/// is moved aside and every segment after it removed (none of them would ever apply), so the next one takes its place.
fn next_segment(state_dir: &Path, base: &str) -> u64 {
    let dir = state_dir.join(DIR);
    for seq in 1.. {
        let name = segment_name(seq);
        let path = dir.join(&name);
        let Ok(data) = std::fs::read(&path) else { return seq };
        if read_segment(&data, base, seq).is_err() {
            let _ = std::fs::rename(&path, dir.join(format!(".{name}.bad")));
            for later in seq + 1.. {
                if std::fs::remove_file(dir.join(segment_name(later))).is_err() {
                    break;
                }
            }
            return seq;
        }
    }
    unreachable!()
}

/// MR-2a 4.4: a replica's batch (its `state` operations and the two `mesh_ops`) as one segment after the current
/// state.json, so a crash leaves it applied whole or not at all. Its number.
pub fn append_ops(state_dir: &Path, ops: Vec<Value>) -> std::io::Result<u64> {
    if !ops.iter().all(|op| op_parts(op).is_some()) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a malformed operation"));
    }
    let base = base_of(&std::fs::read(state_dir.join(STATE_FILE))?);
    let seq = next_segment(state_dir, &base);
    write_segment(state_dir, &base, seq, ops)?;
    Ok(seq)
}

/// state.json made whole from itself and its segments (`expect`: how many there must be), the segments cleared: the
/// new text and value. The one fold, for the hub (under its save lock) and a replica (under its apply lock).
pub(super) fn fold(state_dir: &Path, expect: Option<u64>) -> Result<(String, Value), String> {
    let path = state_dir.join(STATE_FILE);
    let text = std::fs::read(&path).map_err(|e| e.to_string())?;
    let mut state = match serde_json::from_slice::<Value>(&text) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return Err("not a JSON object".into()),
        Err(e) => return Err(e.to_string()),
    };
    let replayed = replay(state_dir, &text, &mut state, false);
    if let Some((name, why)) = replayed.stopped {
        return Err(format!("{name}: {why}"));
    }
    if let Some(n) = expect.filter(|n| *n != replayed.segments) {
        return Err(format!("{} segments on disk, {n} written", replayed.segments));
    }
    let value = Value::Object(state);
    let data = pj::dumps(&value);
    Hub::write_whole(&path, &data).map_err(|e| e.to_string())?;
    clear_segments(state_dir);
    Ok((data, value))
}

/// MR-2a 4.4: state.json whole from itself and its segments (a replica's fold).
pub fn fold_files(state_dir: &Path) -> Result<(), String> {
    fold(state_dir, None).map(drop)
}

/// MR-2a 4.4: the segments since state.json reach 1 / COMPACT_SHARE of its size (a replica folds then).
pub fn fold_due(state_dir: &Path) -> bool {
    let Ok(snap) = std::fs::metadata(state_dir.join(STATE_FILE)) else { return false };
    let segments: u64 = std::fs::read_dir(state_dir.join(DIR))
        .map(|names| names.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
        .unwrap_or(0);
    segments > 0 && segments > snap.len() / COMPACT_SHARE as u64
}
