// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::fmt::Write as _;

use lucid_relay_client::lane_transcript::LaneToolCode;
use lucid_relay_client::turn_journal::{
    JournalEvent, ToolStart, TranscriptTurn, TurnJournal, bound_transcript, clip,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A string, or `{rep, n}`.
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(_) => Some(
            v["rep"]
                .as_str()?
                .repeat(usize::try_from(v["n"].as_u64()?).ok()?),
        ),
        _ => None,
    }
}

fn seal(v: &Value) -> String {
    let s = v.to_string();
    if s.encode_utf16().count() <= 600 {
        return s;
    }
    let mut out = String::from("sha256:");
    for b in Sha256::digest(s.as_bytes()) {
        write!(out, "{b:02x}").expect("writing to a String cannot fail");
    }
    out
}

fn turns_json(turns: &[TranscriptTurn]) -> Value {
    turns.iter().map(TranscriptTurn::to_json).collect()
}

fn event(e: &Value) -> JournalEvent {
    match e["type"].as_str().expect("type") {
        "token" => JournalEvent::Token(text(&e["text"]).expect("text")),
        "thinking" => JournalEvent::Thinking(text(&e["text"]).expect("text")),
        "tool" => JournalEvent::Tool(ToolStart {
            id: text(&e["id"]),
            name: text(&e["name"]).expect("name"),
            detail: text(&e["detail"]).expect("detail"),
            code: e.get("code").map(|c| LaneToolCode {
                path: text(&c["path"]).expect("path"),
                content: text(&c["content"]),
                old_text: text(&c["oldText"]),
                new_text: text(&c["newText"]),
                patch: text(&c["patch"]),
            }),
            input: text(&e["input"]),
            intent: text(&e["intent"]),
        }),
        "tool-meta" => JournalEvent::ToolMeta {
            id: text(&e["id"]).expect("id"),
            ok: e["ok"].as_bool(),
            elapsed_ms: e["elapsedMs"].as_f64(),
        },
        "block" => JournalEvent::Block {
            reason: text(&e["reason"]).expect("reason"),
            severity: text(&e["severity"]).expect("severity"),
        },
        "done" => JournalEvent::Done {
            text: text(&e["text"]),
        },
        "no-response" => JournalEvent::NoResponse,
        _ => JournalEvent::Other,
    }
}

#[test]
fn turn_journal_matches_ts() {
    let cases = super::cases("turn_journal");
    assert!(cases.len() > 30);
    for (n, case) in cases.iter().enumerate() {
        if case["fn"] == "clip" {
            let max = usize::try_from(case["max"].as_u64().expect("max")).expect("small");
            let got = clip(case["text"].as_str().expect("text"), max);
            assert_eq!(got.as_ref(), case["output"], "case {n}");
            continue;
        }
        let max = case["maxTurns"]
            .as_u64()
            .map(|m| usize::try_from(m).expect("small"));
        let mut journal = max.map_or_else(TurnJournal::default, TurnJournal::with_max_turns);
        for (i, op) in case["ops"].as_array().expect("ops").iter().enumerate() {
            let got = match op["op"].as_str().expect("op") {
                "user" => {
                    json!(journal.user(&text(&op["text"]).expect("text"), op["from"].as_str()))
                }
                "fold" => json!(journal.fold(event(&op["event"]))),
                "since" => {
                    let r = journal.since(op["since"].as_u64());
                    json!({ "turns": seal(&turns_json(&r.turns)), "complete": r.complete, "last": journal.last_settled_seq() })
                }
                "live" => json!(seal(&journal.live().map_or(Value::Null, |t| t.to_json()))),
                "bound" => {
                    let budget =
                        usize::try_from(op["budget"].as_u64().expect("budget")).expect("small");
                    let b = bound_transcript(&journal.since(None).turns, budget);
                    json!({ "turns": seal(&turns_json(&b.turns)), "trimmed": b.trimmed })
                }
                other => panic!("unknown op {other}"),
            };
            assert_eq!(got, op["output"], "case {n} op {i}: {}", op["op"]);
        }
    }
}
