// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_features::attention::{
    AttentionEvent, AttentionKind, AttentionLane, AttentionSnapshot, attention_age, attention_text,
    attention_transitions, parse_attention_prefs, serialize_attention_prefs,
};
use lucid_features::attention_center::{
    AttentionCenter, AttentionCenterOptions, parse_attention_inbox,
};
use serde_json::{Value, json};

use crate::check;

fn lane(v: &Value) -> AttentionLane {
    let text = |k: &str| v[k].as_str().expect("text").to_owned();
    AttentionLane {
        id: text("id"),
        name: text("name"),
        status: text("status"),
        turns: v["turns"].as_u64().expect("turns"),
        created_at: v["createdAt"].as_f64(),
        liveness_state: v["progress"]["liveness"]["state"]
            .as_str()
            .map(str::to_owned),
        stuck: v["stuck"] == true,
    }
}

fn lanes(v: &Value) -> Vec<AttentionLane> {
    v.as_array().expect("lanes").iter().map(lane).collect()
}

fn num(x: &Value) -> usize {
    usize::try_from(x.as_u64().expect("a count")).expect("fits")
}

fn transitions(i: &Value) -> Value {
    let baseline = i["baselineBefore"].as_f64();
    let mut snap = AttentionSnapshot::default();
    let mut at = 1000.0;
    let mut out = Vec::new();
    for look in i["looks"].as_array().expect("looks") {
        let r = attention_transitions(&snap, &lanes(look), at, baseline);
        at += 1.0;
        snap = r.next;
        let seen: Vec<Value> = snap
            .lanes
            .iter()
            .map(|(id, l)| json!([id, l.status, l.turns]))
            .collect();
        let mut stuck: Vec<&String> = snap.stuck.iter().collect();
        stuck.sort();
        out.push(json!({ "events": r.events, "lanes": seen, "stuck": stuck }));
    }
    Value::Array(out)
}

fn inbox(i: &Value) -> Value {
    let text = i[0].as_str().expect("text");
    parse_attention_inbox(text, num(&i[1])).map_or(
        Value::Null,
        |s| json!({ "epoch": s.epoch, "seq": s.seq, "items": s.items }),
    )
}

fn center(i: &Value) -> Value {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("lucid-attn-diff-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    let file = dir.join("attention-inbox.json");
    std::fs::write(&file, i["saved"].as_str().expect("saved")).expect("written");
    let now = Arc::new(AtomicU64::new(1000));
    let clock = Arc::clone(&now);
    let mut c = AttentionCenter::new(AttentionCenterOptions {
        now: Some(Box::new(move || {
            f64::from(u32::try_from(clock.load(Ordering::SeqCst)).expect("a test time"))
        })),
        max: Some(num(&i["max"])),
        file: Some(file.clone()),
    });
    let mut out = Vec::new();
    for op in i["ops"].as_array().expect("ops") {
        now.fetch_add(1, Ordering::SeqCst);
        let mut ended = 0;
        if let Some(look) = op.get("observe") {
            c.observe(&lanes(look));
        } else if let Some(ids) = op["fleetLoaded"].as_array() {
            let ids: Vec<&str> = ids.iter().map(|v| v.as_str().expect("id")).collect();
            c.fleet_loaded(&ids);
        } else {
            ended = c.ack(op["ack"].as_str());
        }
        let text = std::fs::read_to_string(&file).expect("saved");
        out.push(json!({ "ended": ended, "file": text }));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Value::Array(out)
}

pub(crate) fn run(m: &Value) {
    check(m, "transitions", transitions);
    check(m, "prefs", |i| {
        json!(serialize_attention_prefs(&parse_attention_prefs(i)))
    });
    check(m, "wording", |i| {
        let ev = AttentionEvent {
            lane_id: "a".into(),
            lane_name: i[1].as_str().expect("name").into(),
            kind: AttentionKind::parse(i[0].as_str().expect("kind")).expect("known"),
            at: 0.0,
            notify: true,
        };
        let (title, body) = attention_text(&ev);
        let age = attention_age(
            1_000_000_000.0 - i[2].as_f64().expect("age") * 1000.0,
            1_000_000_000.0,
        );
        json!({ "title": title, "body": body, "age": age })
    });
    check(m, "inbox", inbox);
    check(m, "center", center);
}
