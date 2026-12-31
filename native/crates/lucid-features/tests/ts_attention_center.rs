// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/attention_center.test.ts` (P-ATTN.1, P-PERSIST.1): the "Needs you" inbox and its saved file.
//! The five "attention routes" tests there cover `attention_routes.ts`, which is not ported.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_features::attention::{AttentionKind, AttentionLane};
use lucid_features::attention_center::{
    AttentionCenter, AttentionCenterOptions, load_attention_inbox, parse_attention_inbox,
};
use serde_json::{Value, json};

const T0: u64 = 5_000_000;

fn lane(id: &str, status: &str) -> AttentionLane {
    AttentionLane {
        id: id.into(),
        name: format!("Agent {}", &id[id.len() - 1..]),
        status: status.into(),
        turns: 1,
        created_at: Some(ms(T0 + 1)),
        ..AttentionLane::default()
    }
}

fn old(id: &str, status: &str, created_at: u64) -> AttentionLane {
    AttentionLane {
        created_at: Some(ms(created_at)),
        ..lane(id, status)
    }
}

fn ms(t: u64) -> f64 {
    f64::from(u32::try_from(t).expect("a test time"))
}

/// An inbox whose clock the test moves.
struct Clocked {
    c: AttentionCenter,
    now: Arc<AtomicU64>,
}

impl Clocked {
    fn new(max: Option<usize>) -> Self {
        Self::at(T0, max, None)
    }

    fn at(start: u64, max: Option<usize>, file: Option<PathBuf>) -> Self {
        let now = Arc::new(AtomicU64::new(start));
        let clock = Arc::clone(&now);
        let c = AttentionCenter::new(AttentionCenterOptions {
            now: Some(Box::new(move || ms(clock.load(Ordering::SeqCst)))),
            max,
            file,
        });
        Self { c, now }
    }

    fn tick(&self) {
        self.now.fetch_add(1000, Ordering::SeqCst);
    }

    fn observe(&mut self, lanes: &[AttentionLane]) {
        self.tick();
        self.c.observe(lanes);
    }

    fn said(&self) -> Vec<String> {
        self.c
            .view()
            .items
            .iter()
            .map(|i| format!("{}:{}", i.event.lane_id, i.event.kind.as_str()))
            .collect()
    }

    fn lanes(&self) -> Vec<String> {
        self.c
            .view()
            .items
            .iter()
            .map(|i| i.event.lane_id.clone())
            .collect()
    }
}

const A: &str = "lane-0000000a";
const B: &str = "lane-0000000b";
const C: &str = "lane-0000000c";
const D: &str = "lane-0000000d";

#[test]
fn keeps_one_open_item_per_lane_newest_first() {
    let mut c = Clocked::new(None);
    let done = |id| AttentionLane {
        turns: 1,
        ..lane(id, "done")
    };
    c.observe(&[lane(A, "needs-approval"), lane(B, "working")]);
    c.observe(&[lane(A, "working"), done(B)]);
    c.observe(&[done(A), done(B)]);
    assert_eq!(c.said(), [format!("{A}:done"), format!("{B}:done")]);
    let v = c.c.view();
    assert_eq!(v.unread, 2);
    assert!(v.items[0].seq > v.items[1].seq);
}

#[test]
fn is_bounded_dropping_the_oldest() {
    let mut c = Clocked::new(Some(3));
    let mut live = Vec::new();
    for n in 1..=5 {
        live.push(lane(&format!("lane-0000000{n}"), "needs-approval"));
        c.observe(&live);
    }
    assert_eq!(
        c.lanes(),
        ["lane-00000005", "lane-00000004", "lane-00000003"]
    );
}

#[test]
fn drops_the_item_of_a_lane_that_left_the_fleet() {
    let mut c = Clocked::new(None);
    c.observe(&[lane(A, "needs-approval"), lane(B, "needs-approval")]);
    c.observe(&[lane(B, "needs-approval")]);
    assert_eq!(c.lanes(), [B]);
}

#[test]
fn acks_one_lane_or_everything() {
    let mut c = Clocked::new(None);
    c.observe(&[lane(A, "awaiting-input"), lane(B, "needs-approval")]);
    assert_eq!(c.c.ack(Some(A)), 1);
    assert_eq!(c.c.ack(Some(A)), 0);
    assert_eq!(c.c.view().unread, 1);
    assert_eq!(c.c.ack(None), 1);
    let v = c.c.view();
    assert_eq!((v.items.len(), v.unread), (0, 0));
}

#[test]
fn treats_lanes_that_predate_it_as_a_baseline() {
    let mut c = Clocked::new(None);
    c.observe(&[old(A, "awaiting-input", T0 - 60_000)]);
    assert_eq!(c.c.view().unread, 0);
    c.observe(&[old(A, "needs-approval", T0 - 60_000)]);
    let kinds: Vec<_> = c.c.view().items.iter().map(|i| i.event.kind).collect();
    assert_eq!(kinds, [AttentionKind::NeedsApproval]);
}

/// A directory that is removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-attn-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("data").join("attention-inbox.json")
    }

    fn write(&self, text: &str) {
        std::fs::create_dir_all(self.0.join("data")).expect("data dir");
        std::fs::write(self.file(), text).expect("written");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn saved(dir: &TempDir, now: u64, max: Option<usize>) -> Clocked {
    Clocked::at(now, max, Some(dir.file()))
}

#[test]
fn round_trips_items_epoch_and_sequence_across_a_restart_and_saves_acks() {
    let dir = TempDir::new();
    let mut first = saved(&dir, T0, None);
    first.c.observe(&[
        lane(A, "needs-approval"),
        lane(B, "awaiting-input"),
        lane(C, "awaiting-input"),
    ]);
    assert_eq!(first.c.ack(Some(C)), 1);
    let before = first.c.view();

    let mut second = saved(&dir, T0 + 60_000, None);
    assert_eq!(second.c.view(), before);
    let mut ids = second.lanes();
    ids.sort();
    assert_eq!(ids, [A, B]);
    // The sequence continues, so a notifier that outlived the engine sees only the new item as new.
    let restored = before.items.iter().map(|i| i.seq).max().expect("items");
    second.c.fleet_loaded(&[A, B, D]);
    second.c.observe(&[
        old(A, "needs-approval", T0),
        old(B, "awaiting-input", T0),
        old(D, "needs-approval", T0 + 60_001),
    ]);
    let view = second.c.view();
    let d = view
        .items
        .iter()
        .find(|i| i.event.lane_id == D)
        .expect("the new lane");
    assert!(d.seq > restored);
    assert_eq!(view.epoch, before.epoch);
    second.c.ack(None);
    assert_eq!(saved(&dir, T0 + 120_000, None).c.view().items, []);
}

#[test]
fn keeps_restored_items_until_the_fleet_is_back() {
    let dir = TempDir::new();
    saved(&dir, T0, None)
        .c
        .observe(&[lane(A, "needs-approval"), lane(B, "needs-approval")]);
    let mut after = saved(&dir, T0 + 60_000, None);
    after.c.observe(&[]); // the engine's first look, before any lane came back
    assert_eq!(after.c.view().unread, 2);
    after.c.fleet_loaded(&[B]);
    assert_eq!(after.lanes(), [B]);
    assert_eq!(saved(&dir, T0 + 120_000, None).lanes(), [B]);
}

#[test]
fn starts_empty_from_a_missing_corrupted_oversized_or_other_version_file() {
    let dir = TempDir::new();
    assert_eq!(saved(&dir, T0, None).c.view().items, []);
    let huge = "x".repeat(300 * 1024);
    for bad in [
        "{not json",
        "null",
        "[]",
        r#"{"v":2,"epoch":"x","seq":1,"items":[]}"#,
        r#"{"v":1,"epoch":"BAD EPOCH!","seq":1,"items":[]}"#,
        &huge,
    ] {
        dir.write(bad);
        assert_eq!(load_attention_inbox(&dir.file(), 50), None, "{}", bad.len());
        let v = saved(&dir, T0, None).c.view();
        assert_eq!((v.items.len(), v.unread), (0, 0));
    }
    assert_eq!(load_attention_inbox(&dir.0.join("missing.json"), 50), None);
}

fn good(n: u64, lane_n: u64) -> Value {
    json!({ "lane_id": format!("lane-{lane_n:08}"), "lane_name": "Agent", "kind": "needs-approval", "at": T0 + n, "notify": true, "seq": n })
}

fn with(mut v: Value, key: &str, to: Value) -> Value {
    v[key] = to;
    v
}

#[test]
fn skips_malformed_items_and_bounds_what_it_reads() {
    let dir = TempDir::new();
    let mut items: Vec<Value> = (1..=12).map(|n| good(n, n)).collect();
    items.extend([
        with(good(13, 13), "kind", json!("exploded")),
        with(good(14, 14), "seq", json!(-1)),
        with(good(15, 15), "lane_id", json!(7)),
        json!("junk"),
        Value::Null,
        good(16, 12),
    ]);
    dir.write(&json!({ "v": 1, "epoch": "abc-123", "seq": 99, "items": items }).to_string());
    let v = saved(&dir, T0, Some(5)).c.view();
    // lane 12 appears once, its newest item
    assert_eq!(
        v.items.iter().map(|i| i.seq).collect::<Vec<_>>(),
        [16, 11, 10, 9, 8]
    );
    assert_eq!(v.epoch, "abc-123");
    assert_eq!(
        load_attention_inbox(&dir.file(), 5).map(|s| s.seq),
        Some(99)
    );
}

#[test]
fn writes_nothing_but_lane_ids_names_kinds_and_times() {
    let dir = TempDir::new();
    saved(&dir, T0, None)
        .c
        .observe(&[lane(A, "needs-approval")]);
    let text = std::fs::read_to_string(dir.file()).expect("saved");
    let raw: Value = serde_json::from_str(&text).expect("json");
    let keys: Vec<&str> = raw["items"][0]
        .as_object()
        .expect("an item")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["lane_id", "lane_name", "kind", "at", "notify", "seq"]
    );
}

// Not in the TS tests: the file is the TS engine's byte for byte, and a parsed value reads as JavaScript
// reads it.
#[test]
fn writes_the_bytes_javascript_writes() {
    let dir = TempDir::new();
    saved(&dir, T0, None).c.observe(&[AttentionLane {
        name: "q\"\\\n\u{1}\u{7f}\u{2028}é🦀".into(),
        ..lane(A, "needs-approval")
    }]);
    let text = std::fs::read_to_string(dir.file()).expect("saved");
    let epoch = load_attention_inbox(&dir.file(), 50).expect("parses").epoch;
    let want = format!(
        "{{\"v\":1,\"epoch\":\"{epoch}\",\"seq\":1,\"items\":[{{\"lane_id\":\"{A}\",\"lane_name\":\"q\\\"\\\\\\n\\u0001\u{7f}\u{2028}é🦀\",\"kind\":\"needs-approval\",\"at\":{T0},\"notify\":true,\"seq\":1}}]}}\n"
    );
    assert_eq!(text, want);
    let (start, random) = epoch.split_once('-').expect("start-random");
    assert_eq!(u64::from_str_radix(start, 36), Ok(T0));
    assert_eq!(random.len(), 6);
}

#[test]
fn a_half_emoji_or_an_endless_number_does_not_lose_the_whole_inbox() {
    let item = |name: &str, at: &str, seq: u32| {
        format!(
            r#"{{"lane_id":"l{seq}","lane_name":"{name}","kind":"done","at":{at},"notify":true,"seq":{seq}}}"#
        )
    };
    let text = format!(
        r#"{{"v":1,"epoch":"e","seq":2.5,"items":[{},{}]}}"#,
        item(r"a\ud800", "5", 1),
        item("b", "1e999", 2),
    );
    let inbox = parse_attention_inbox(&text, 50).expect("read");
    assert_eq!(inbox.seq, 1);
    let names: Vec<&str> = inbox
        .items
        .iter()
        .map(|i| i.event.lane_name.as_str())
        .collect();
    assert_eq!(names, ["a\u{fffd}"]);
    // A name is cut at 200 UTF-16 units and a half pair is not kept.
    let long = format!("{}🦀", "x".repeat(199));
    let text = format!(r#"{{"v":1,"epoch":"e","items":[{}]}}"#, item(&long, "5", 1));
    let inbox = parse_attention_inbox(&text, 50).expect("read");
    assert_eq!(inbox.items[0].event.lane_name, "x".repeat(199));
}
