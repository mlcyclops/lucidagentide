// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `lane_transcript`: runs the Rust port on every fixture input.
use lucid_relay_client::answer_chips::ToolOutcome;
use lucid_relay_client::lane_transcript::{
    LaneChipBody, LaneRole, LaneToolCode, LaneToolRow, LaneToolStatus, LaneTurnRow, LiveTurn,
    lane_chip, lane_chip_body, lane_tool_doing, mint_id, settle_tool_row, transcript_copy_text,
    turn_copy_text, turn_reply_text,
};
use serde_json::{Value, json};

fn text(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().map(str::to_owned)
}

fn tool(v: &Value) -> LaneToolRow {
    LaneToolRow {
        id: text(v, "id").expect("id"),
        name: text(v, "name").expect("name"),
        detail: text(v, "detail").expect("detail"),
        code: v.get("code").map(|c| LaneToolCode {
            path: text(c, "path").expect("path"),
            content: text(c, "content"),
            old_text: text(c, "oldText"),
            new_text: text(c, "newText"),
            patch: text(c, "patch"),
        }),
        input: text(v, "input"),
        intent: text(v, "intent"),
        status: (v["status"] == "failed").then_some(LaneToolStatus::Failed),
        ..LaneToolRow::default()
    }
}

fn tools(v: &Value) -> Vec<LaneToolRow> {
    v.as_array().expect("tools").iter().map(tool).collect()
}

fn turn(v: &Value) -> LaneTurnRow {
    LaneTurnRow {
        id: text(v, "id").expect("id"),
        role: if v["role"] == "user" {
            LaneRole::User
        } else {
            LaneRole::Assistant
        },
        text: text(v, "text").expect("text"),
        thinking: text(v, "thinking"),
        tools: tools(&v["tools"]),
        error: text(v, "error"),
        images: v["images"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| i.as_str().expect("url").to_owned())
            .collect(),
    }
}

fn row_output(t: &LaneToolRow) -> Value {
    let c = lane_chip(t);
    let mut chip = super::answer_chips::chip_json(&c.chip);
    chip["hasBody"] = json!(c.has_body);
    let body = match lane_chip_body(t) {
        None => Value::Null,
        Some(LaneChipBody::Diff { rows }) => {
            let rows: Vec<Value> = rows
                .iter()
                .map(|r| json!({"type": r.kind.as_str(), "text": r.text}))
                .collect();
            json!({"kind": "diff", "rows": rows})
        }
        Some(LaneChipBody::Input { text }) => json!({"kind": "input", "text": text}),
        Some(LaneChipBody::Detail { text }) => json!({"kind": "detail", "text": text}),
    };
    let copy = turn_copy_text(&LaneTurnRow {
        id: "t".into(),
        role: LaneRole::Assistant,
        text: String::new(),
        thinking: None,
        tools: vec![t.clone()],
        error: None,
        images: Vec::new(),
    });
    json!({"chip": chip, "body": body, "doing": lane_tool_doing(t), "copy": copy})
}

fn settle(input: &Value) -> Value {
    let row = |call_id: Option<&str>| LaneToolRow {
        call_id: call_id.map(str::to_owned),
        ..LaneToolRow::default()
    };
    let mut rows = [row(None), row(Some("a")), row(Some("b")), row(Some("a"))];
    rows[1].status = Some(LaneToolStatus::Open);
    rows[2].elapsed_ms = Some(9.0);
    let outcome = if input[1] == "done" {
        ToolOutcome::Ran
    } else {
        ToolOutcome::Failed
    };
    let found = settle_tool_row(
        &mut rows,
        input[0].as_str().expect("call id"),
        outcome,
        input[2].as_f64(),
    );
    let rows: Vec<Value> = rows
        .iter()
        .map(|r| {
            let status = r.status.map(|s| match s {
                LaneToolStatus::Open => "open",
                LaneToolStatus::Done => "done",
                LaneToolStatus::Failed => "failed",
            });
            // The fixture writes whole milliseconds as integers.
            let ms = r
                .elapsed_ms
                .map(|ms| format!("{ms}").parse::<i64>().expect("whole"));
            json!([status, ms])
        })
        .collect();
    json!({"found": found, "rows": rows})
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fixture case names its fn");
        let input = &c["input"];
        let got = match f {
            "mintId" => json!(mint_id(
                input[0].as_str().expect("prefix"),
                input[1].as_f64().expect("seq")
            )),
            "row" => row_output(&tool(input)),
            "transcript" => {
                let turns: Vec<LaneTurnRow> = input["turns"]
                    .as_array()
                    .expect("turns")
                    .iter()
                    .map(turn)
                    .collect();
                let live = input["live"].as_object().map(|_| {
                    let v = &input["live"];
                    (
                        text(v, "text").expect("text"),
                        text(v, "thinking"),
                        tools(&v["tools"]),
                    )
                });
                let live = live.as_ref().map(|(text, thinking, tools)| LiveTurn {
                    text,
                    thinking: thinking.as_deref(),
                    tools,
                });
                json!({
                    "all": transcript_copy_text(&turns, live.as_ref()),
                    "turns": turns.iter().map(turn_copy_text).collect::<Vec<_>>(),
                    "replies": turns.iter().map(turn_reply_text).collect::<Vec<_>>(),
                })
            }
            "settle" => settle(input),
            other => panic!("lane_transcript case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "lane_transcript {f} case {i}");
    }
}
