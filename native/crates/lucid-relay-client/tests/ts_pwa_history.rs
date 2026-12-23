// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/pwa_history.test.ts` (7 tests).

use lucid_relay_client::pwa_history::{
    HISTORY_MAX_BYTES, HISTORY_VERSION, History, parse_history, serialize_history,
};
use serde_json::{Value, json};

const ROOM: &str = "room-abc";
const NOW: i64 = 1_700_000_000_000;

fn open() -> Value {
    json!({ "cui": false, "lockdown": false })
}

fn items() -> Vec<Value> {
    vec![
        json!({ "kind": "user", "seq": 1, "text": "fix the guard" }),
        json!({ "kind": "thinking", "seq": 2, "text": "look at auth first" }),
        json!({ "kind": "tool", "seq": 2, "id": "c1", "name": "edit", "detail": "auth.ts", "path": "auth.ts", "add": 2, "del": 1, "code": { "path": "auth.ts", "oldText": "a\nb", "newText": "a\nc\nd" }, "ok": true, "elapsedMs": 900 }),
        json!({ "kind": "answer", "seq": 2, "text": "Done.", "streaming": false }),
        json!({ "kind": "fleet-lanes", "lanes": [] }),
        json!({ "kind": "user", "seq": 3, "text": "and the tests?" }),
        json!({ "kind": "answer", "seq": 4, "text": "streaming now", "streaming": true }),
        json!({ "kind": "user", "text": "local echo" }),
        json!({ "kind": "preview", "seq": 2, "image": "data:image/png;base64,AAAA", "id": "shot-0" }),
    ]
}

/// The first four items and the sixth: what survives a round trip at `since` 3.
fn settled() -> Vec<Value> {
    let all = items();
    [0, 1, 2, 3, 5].iter().map(|&i| all[i].clone()).collect()
}

fn save(items: &[Value], since: f64, posture: Option<&Value>) -> Option<String> {
    serialize_history(ROOM, items, since, posture, NOW)
}

fn back(raw: &str) -> History {
    parse_history(Some(raw), ROOM).expect("a stored envelope parses")
}

#[test]
fn ts_pwa_history_stores_nothing_unless_cui_is_explicitly_false() {
    let items = items();
    for posture in [
        json!({ "cui": true, "lockdown": false }),
        json!({ "cui": true, "lockdown": true }),
        json!({}),
        json!({ "cui": 0 }),
        json!({ "cui": "false" }),
        json!({ "cui": null }),
        json!(false),
    ] {
        assert_eq!(save(&items, 3.0, Some(&posture)), None, "{posture}");
    }
    assert_eq!(save(&items, 3.0, None), None);
    assert!(save(&items, 3.0, Some(&open())).is_some());
}

#[test]
fn ts_pwa_history_stores_nothing_without_room_cursor_or_settled_item() {
    let items = items();
    let open = open();
    assert_eq!(serialize_history("", &items, 3.0, Some(&open), NOW), None);
    assert_eq!(save(&items, 0.0, Some(&open)), None);
    assert_eq!(save(&items, f64::NAN, Some(&open)), None);
    assert_eq!(save(&items, f64::INFINITY, Some(&open)), None);
    let unjournaled = [json!({ "kind": "user", "text": "unjournaled" })];
    assert_eq!(save(&unjournaled, 3.0, Some(&open)), None);
}

#[test]
fn ts_pwa_history_round_trip_keeps_exactly_the_settled_transcript() {
    let raw = save(&items(), 3.0, Some(&open())).expect("stored");
    let env: Value = serde_json::from_str(&raw).expect("JSON");
    assert_eq!(env["v"], HISTORY_VERSION);
    assert_eq!(env["roomId"], ROOM);
    assert_eq!(env["since"], 3);
    assert_eq!(env["savedAt"], NOW);
    let back = back(&raw);
    assert!((back.since - 3.0).abs() < f64::EPSILON);
    assert_eq!(back.items, settled());
    assert!(back.items.iter().any(|i| i["kind"] == "thinking"));
    assert_eq!(back.items[2]["code"]["newText"], "a\nc\nd");
}

fn big(seq: usize) -> Value {
    let n = seq - 1;
    json!({ "kind": "tool", "seq": seq, "name": "write", "detail": format!("f{n}.ts"), "path": format!("f{n}.ts"), "add": 1, "del": 0, "code": { "path": format!("f{n}.ts"), "content": "x".repeat(16 * 1024) } })
}

#[test]
fn ts_pwa_history_sheds_code_bodies_oldest_first_until_it_fits() {
    let items: Vec<Value> = (1..=80).map(big).collect();
    let raw = save(&items, 80.0, Some(&open())).expect("stored");
    assert!(raw.len() <= HISTORY_MAX_BYTES);
    let back = back(&raw);
    assert_eq!(back.items.len(), 80);
    assert_eq!(back.items[0]["code"], json!({ "path": "f0.ts" }));
    assert_eq!(back.items[0]["add"], 1);
    let last = back.items[79]["code"]["content"].as_str().map(str::len);
    assert_eq!(last, Some(16 * 1024));
    for (i, it) in back.items.iter().enumerate() {
        assert_eq!(it["path"], format!("f{i}.ts"));
    }
}

#[test]
fn ts_pwa_history_drops_the_oldest_items_when_shedding_is_not_enough() {
    let items: Vec<Value> = (1..=3000)
        .map(|seq| json!({ "kind": "answer", "seq": seq, "text": format!("{}:{}", seq - 1, "y".repeat(1024)), "streaming": false }))
        .collect();
    let raw = save(&items, 3000.0, Some(&open())).expect("stored");
    assert!(raw.len() <= HISTORY_MAX_BYTES);
    let back = back(&raw);
    assert!(!back.items.is_empty() && back.items.len() < 3000);
    assert_eq!(back.items.last().expect("items")["seq"], 3000);
    assert_eq!(back.items[0]["seq"], 3000 - back.items.len() + 1);
}

#[test]
fn ts_pwa_history_rejects_an_envelope_it_cannot_trust() {
    let good = save(&items(), 3.0, Some(&open())).expect("stored");
    for raw in [None, Some(""), Some("{not json"), Some("42"), Some("[]")] {
        assert_eq!(parse_history(raw, ROOM), None, "{raw:?}");
    }
    assert_eq!(parse_history(Some(&good), "other-room"), None);
    assert_eq!(parse_history(Some(&good), ""), None);
    let env: Value = serde_json::from_str(&good).expect("JSON");
    for (key, value) in [
        ("v", json!(HISTORY_VERSION + 1)),
        ("items", json!({ "kind": "user" })),
        ("since", json!(0)),
        ("since", json!("3")),
    ] {
        let mut bad = env.clone();
        bad[key] = value;
        assert_eq!(parse_history(Some(&bad.to_string()), ROOM), None, "{key}");
    }
}

#[test]
fn ts_pwa_history_drops_malformed_unknown_seqless_or_newer_entries() {
    let good = save(&items(), 3.0, Some(&open())).expect("stored");
    let mut env: Value = serde_json::from_str(&good).expect("JSON");
    env["items"].as_array_mut().expect("items").extend([
        Value::Null,
        json!("string"),
        json!({ "kind": "fleet-lanes", "seq": 1, "lanes": [] }),
        json!({ "kind": "user", "text": "no seq" }),
        json!({ "kind": "user", "seq": 99, "text": "from the future" }),
        json!({ "kind": "answer", "seq": 1, "text": 7, "streaming": false }),
        json!({ "kind": "tool", "seq": 1, "name": "edit", "detail": "x", "code": "not an object" }),
        json!({ "kind": "mystery", "seq": 1, "text": "?" }),
    ]);
    assert_eq!(back(&env.to_string()).items, settled());
}

// Not in the TS file: a lone surrogate (localStorage can hold one) must not lose the whole history,
// and Debug never prints the transcript.
#[test]
fn a_lone_surrogate_does_not_reject_the_envelope() {
    let raw = r#"{"v":1,"roomId":"room-abc","since":2,"items":[{"kind":"user","seq":1,"text":"a\ud800b"},{"kind":"subagent","seq":2,"agent":"a","title":"t","count":1e400}]}"#;
    let got = back(raw);
    assert_eq!(got.items[0]["text"], "a\u{fffd}b");
    assert_eq!(got.items[1]["count"], Value::Null);
}

#[test]
fn stricter_than_the_original_an_oversized_envelope_is_not_parsed() {
    let body = r#"{"v":1,"roomId":"room-abc","since":1,"items":[]}"#;
    let at = format!("{body}{}", " ".repeat(HISTORY_MAX_BYTES - body.len()));
    assert!(parse_history(Some(&at), ROOM).is_some());
    assert_eq!(parse_history(Some(&format!("{at} ")), ROOM), None);
}

#[test]
#[ignore = "waits for the key index in lucid_policy::json (PR #1109)"]
fn an_envelope_of_many_keys_parses_in_time() {
    let mut raw = String::from(r#"{"v":1,"roomId":"room-abc","since":1,"items":[]"#);
    for i in 0.. {
        let member = format!(r#","{i}":0"#);
        if raw.len() + member.len() >= HISTORY_MAX_BYTES {
            break;
        }
        raw.push_str(&member);
    }
    raw.push('}');
    let start = std::time::Instant::now();
    assert!(parse_history(Some(&raw), ROOM).is_some());
    let took = start.elapsed();
    assert!(took.as_secs() < 5, "{took:?}");
}

#[test]
fn debug_prints_counts_not_the_transcript() {
    let raw = save(&items(), 3.0, Some(&open())).expect("stored");
    let printed = format!("{:?}", back(&raw));
    assert!(!printed.contains("guard"), "{printed}");
}
