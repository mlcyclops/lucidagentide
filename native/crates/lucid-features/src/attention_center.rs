// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The engine's "Needs you" inbox (port of `desktop/attention_center.ts`, P-ATTN.1, ADR-0781). One
//! open item per lane, at most [`ATTENTION_MAX_ITEMS`], oldest dropped first. A lane that leaves the
//! fleet takes its item with it; an ack ends it.
//!
//! With a file (P-PERSIST.1, ADR-0796) the items, the sequence and the epoch are saved on every change
//! and read back on start. Restored items wait for [`AttentionCenter::fleet_loaded`] before a missing
//! lane drops them. A missing, unreadable or malformed file starts empty. The file holds lane ids and
//! names, kinds and times only, in the TS engine's format.
//!
//! There is no timer: the owner calls [`AttentionCenter::observe`] every [`ATTENTION_TICK_MS`].

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_policy::json::Value;
use serde::Serialize;

use crate::attention::{
    AttentionEvent, AttentionKind, AttentionLane, AttentionSnapshot, attention_transitions,
};

/// Open items kept.
pub const ATTENTION_MAX_ITEMS: usize = 50;
/// The saved inbox's name under the engine data root.
pub const ATTENTION_FILE: &str = "attention-inbox.json";
/// How often the engine looks at the fleet, ms.
pub const ATTENTION_TICK_MS: u64 = 1500;
const FILE_VERSION: u8 = 1;
/// A file larger than this is not read (the bounded inbox is a few KB).
const MAX_FILE_BYTES: usize = 256 * 1024;
/// UTF-16 units of a lane id or name.
const NAME_MAX: usize = 200;
/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// An open item: the event plus a sequence number (the notifier's "seen up to" mark).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the TS item shape")]
pub struct AttentionItem {
    /// What happened.
    #[serde(flatten)]
    pub event: AttentionEvent,
    /// Position in this inbox's sequence.
    pub seq: u64,
}

/// What `/api/attention` reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AttentionView {
    /// Newest first.
    pub items: Vec<AttentionItem>,
    /// How many.
    pub unread: usize,
    /// Identifies this inbox's sequence; a saved inbox keeps it across restarts.
    pub epoch: String,
}

/// A saved inbox as read back: newest first, bounded, at most one item per lane.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SavedInbox {
    /// See [`AttentionView::epoch`].
    pub epoch: String,
    /// The last sequence number used.
    pub seq: u64,
    /// The open items.
    pub items: Vec<AttentionItem>,
}

fn safe_integer(v: Option<&Value>) -> Option<u64> {
    let n = v.and_then(Value::as_f64)?;
    if n.fract() != 0.0 || !(0.0..=MAX_SAFE_INTEGER).contains(&n) {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative integer below 2^53 converts exactly"
    )]
    Some(n as u64)
}

fn saved_item(x: &Value) -> Option<AttentionItem> {
    let text = |k| x.get(k).and_then(Value::as_str);
    let lane_id = text("lane_id")?;
    if lane_id.is_empty() || lucid_session::util::len_utf16(lane_id) > NAME_MAX {
        return None;
    }
    let lane_name = lucid_session::util::slice_utf16(text("lane_name")?, NAME_MAX);
    let kind = AttentionKind::parse(text("kind")?)?;
    let at = x
        .get("at")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())?;
    let Some(Value::Bool(notify)) = x.get("notify") else {
        return None;
    };
    let seq = safe_integer(x.get("seq")).filter(|s| *s >= 1)?;
    Some(AttentionItem {
        event: AttentionEvent {
            lane_id: lane_id.to_owned(),
            lane_name: lane_name.to_owned(),
            kind,
            at,
            notify: *notify,
        },
        seq,
    })
}

/// A saved inbox's JSON text, read leniently. `None` for anything that is not a version 1 inbox; a
/// malformed item alone is skipped.
#[must_use]
pub fn parse_attention_inbox(text: &str, max: usize) -> Option<SavedInbox> {
    let raw = Value::parse(text).ok()?;
    if raw.get("v").and_then(Value::as_f64) != Some(f64::from(FILE_VERSION)) {
        return None;
    }
    let epoch = raw.get("epoch").and_then(Value::as_str)?;
    let in_alphabet = |b: u8| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-';
    if !(1..=40).contains(&epoch.len()) || !epoch.bytes().all(in_alphabet) {
        return None;
    }
    let Some(Value::Array(list)) = raw.get("items") else {
        return None;
    };
    let mut valid: Vec<AttentionItem> = list.iter().filter_map(saved_item).collect();
    valid.sort_by_key(|i| std::cmp::Reverse(i.seq));
    let mut lanes = HashSet::new();
    // One item per lane: its newest.
    valid.retain(|i| lanes.len() < max && lanes.insert(i.event.lane_id.clone()));
    let top = valid.first().map_or(0, |i| i.seq);
    let seq = safe_integer(raw.get("seq")).map_or(top, |s| s.max(top));
    Some(SavedInbox {
        epoch: epoch.to_owned(),
        seq,
        items: valid,
    })
}

/// Reads the saved inbox: `None` when it is missing, too large, not a regular file or unreadable.
#[must_use]
pub fn load_attention_inbox(file: &Path, max: usize) -> Option<SavedInbox> {
    let text = crate::state_file::read_capped(file, MAX_FILE_BYTES).ok()?;
    parse_attention_inbox(&text, max)
}

/// The engine's clock: epoch ms.
pub type Clock = Box<dyn Fn() -> f64 + Send>;

/// How to build an [`AttentionCenter`].
#[derive(Default)]
#[expect(clippy::exhaustive_structs, reason = "the TS constructor options")]
pub struct AttentionCenterOptions {
    /// Defaults to the system clock.
    pub now: Option<Clock>,
    /// Defaults to [`ATTENTION_MAX_ITEMS`].
    pub max: Option<usize>,
    /// Where the inbox is saved; `None` keeps it in memory.
    pub file: Option<PathBuf>,
}

impl fmt::Debug for AttentionCenterOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttentionCenterOptions")
            .field("max", &self.max)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

fn system_now() -> f64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (since.as_secs_f64() * 1000.0).floor()
}

/// `Number.prototype.toString(36)` of a whole number.
fn base36(mut n: u128) -> String {
    let mut digits = Vec::new();
    loop {
        let d = u32::try_from(n % 36).unwrap_or(0);
        digits.push(char::from_digit(d, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// `<start>-<6 random base 36 digits>`.
fn new_epoch(started_at: f64) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "epoch ms; a negative or endless clock reads as 0 or the maximum"
    )]
    let start = base36(started_at as u128);
    let random = uuid::Uuid::new_v4().as_u128() % 36_u128.pow(6);
    format!("{start}-{:0>6}", base36(random))
}

/// The inbox. One owner calls it; share it behind a `Mutex`.
pub struct AttentionCenter {
    now: Clock,
    max: usize,
    started_at: f64,
    epoch: String,
    file: Option<PathBuf>,
    snap: AttentionSnapshot,
    /// Newest first.
    items: Vec<AttentionItem>,
    seq: u64,
    /// Restored items wait for the fleet to come back before a missing lane drops them.
    awaiting_fleet: bool,
}

impl fmt::Debug for AttentionCenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttentionCenter")
            .field("epoch", &self.epoch)
            .field("seq", &self.seq)
            .field("items", &self.items)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize)]
struct SavedFile<'a> {
    v: u8,
    epoch: &'a str,
    seq: u64,
    items: &'a [AttentionItem],
}

impl AttentionCenter {
    /// An inbox, with the saved one read back when there is a file.
    #[must_use]
    pub fn new(options: AttentionCenterOptions) -> Self {
        let now = options.now.unwrap_or_else(|| Box::new(system_now));
        let max = options.max.unwrap_or(ATTENTION_MAX_ITEMS);
        let started_at = now();
        let saved = options
            .file
            .as_deref()
            .and_then(|f| load_attention_inbox(f, max));
        let (epoch, seq, items) = match saved {
            Some(s) => (s.epoch, s.seq, s.items),
            None => (new_epoch(started_at), 0, Vec::new()),
        };
        Self {
            now,
            max,
            started_at,
            epoch,
            file: options.file,
            snap: AttentionSnapshot::default(),
            awaiting_fleet: !items.is_empty(),
            items,
            seq,
        }
    }

    /// One look at the fleet: the events it raised, already in the inbox and saved.
    pub fn observe(&mut self, lanes: &[AttentionLane]) -> Vec<AttentionEvent> {
        let t = attention_transitions(&self.snap, lanes, (self.now)(), Some(self.started_at));
        self.snap = t.next;
        let mut changed = !self.awaiting_fleet
            && self.drop_missing(&lanes.iter().map(|l| l.id.as_str()).collect());
        for ev in &t.events {
            self.items.retain(|i| i.event.lane_id != ev.lane_id);
            self.seq = self.seq.saturating_add(1);
            let item = AttentionItem {
                event: ev.clone(),
                seq: self.seq,
            };
            self.items.insert(0, item);
            changed = true;
        }
        self.items.truncate(self.max);
        if changed {
            self.save();
        }
        t.events
    }

    /// The engine finished bringing back the lanes of its previous run: restored items of lanes that
    /// did not come back are dropped, and from here on a lane that leaves takes its item along.
    pub fn fleet_loaded(&mut self, lane_ids: &[&str]) {
        self.awaiting_fleet = false;
        if self.drop_missing(&lane_ids.iter().copied().collect()) {
            self.save();
        }
    }

    /// Ends the open item of one lane, or every item for `None`. Returns how many ended.
    pub fn ack(&mut self, lane_id: Option<&str>) -> usize {
        let before = self.items.len();
        match lane_id {
            None => self.items.clear(),
            Some(id) => self.items.retain(|i| i.event.lane_id != id),
        }
        let ended = before - self.items.len();
        if ended > 0 {
            self.save();
        }
        ended
    }

    /// The open items.
    #[must_use]
    pub fn view(&self) -> AttentionView {
        AttentionView {
            items: self.items.clone(),
            unread: self.items.len(),
            epoch: self.epoch.clone(),
        }
    }

    fn drop_missing(&mut self, present: &HashSet<&str>) -> bool {
        let before = self.items.len();
        self.items
            .retain(|i| present.contains(i.event.lane_id.as_str()));
        self.items.len() != before
    }

    /// The inbox keeps working in memory when a write fails; the next change writes again.
    fn save(&self) {
        let Some(file) = &self.file else { return };
        let saved = SavedFile {
            v: FILE_VERSION,
            epoch: &self.epoch,
            seq: self.seq,
            items: &self.items,
        };
        let Ok(mut text) = serde_json::to_string(&saved) else {
            return;
        };
        text.push('\n');
        if let Some(dir) = file.parent()
            && std::fs::create_dir_all(dir).is_err()
        {
            return;
        }
        let _ = lucid_base::atomic_file::write_atomic(file, text.as_bytes());
    }
}
