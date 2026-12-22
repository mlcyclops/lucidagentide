// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sessions family against the in-process fake engine: the ask stream (`askLucidStream` in
//! `desktop/renderer/bridge.ts`) and the session-switch 409 handling (`postSessionSwitch`).

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "shared fake engine; each test binary uses part of it"
)]
mod support;

use std::sync::{Arc, Mutex};

use lucid_api::Client;
use lucid_api::sessions::{AskTurn, ExportScope, Force, Images, Lanes, SessionSwitch};
use serde_json::json;
use support::{Reply, Server, Step};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

fn history() -> Vec<AskTurn> {
    Vec::new()
}

#[tokio::test]
async fn ask_stream_reports_phases_then_the_reply() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            Step::Line(json!({ "type": "phase", "phase": "thinking", "model": "m1" })),
            Step::Line(json!({ "type": "phase", "phase": "answer" })),
            Step::Line(json!({ "type": "reply", "data": { "ok": true, "reply": "hi" } })),
        ])
    })
    .await;
    let mut phases: Vec<(String, Option<String>)> = Vec::new();
    let got = client(&s)
        .ask_lucid_stream("hello", &history(), &json!({ "mode": "x" }), |p, m| {
            phases.push((p.to_owned(), m.map(str::to_owned)));
        })
        .await
        .expect("answered");
    let reply = got.expect("a reply line");
    assert!(reply.ok);
    assert_eq!(reply.reply.as_deref(), Some("hi"));
    assert_eq!(
        phases,
        vec![
            ("thinking".to_owned(), Some("m1".to_owned())),
            ("answer".to_owned(), None),
        ]
    );
    let bodies = s.bodies("/api/ask-lucid");
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["stream"], json!(true));
    assert_eq!(bodies[0]["text"], json!("hello"));
    assert_eq!(bodies[0]["mode"], json!("x"), "extras spread at top level");
}

#[tokio::test]
async fn ask_stream_reads_a_json_refusal_as_its_data() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "reply": "", "error": "nope" } }),
        )
    })
    .await;
    let seen = Arc::new(Mutex::new(0_u32));
    let counter = Arc::clone(&seen);
    let got = client(&s)
        .ask_lucid_stream("hello", &history(), &json!({}), move |_, _| {
            *counter.lock().expect("count") += 1;
        })
        .await
        .expect("answered")
        .expect("refusal data");
    assert!(!got.ok);
    assert_eq!(got.error.as_deref(), Some("nope"));
    assert_eq!(
        *seen.lock().expect("count"),
        0,
        "no phases on a JSON answer"
    );
}

#[tokio::test]
async fn ask_stream_is_none_on_a_non_2xx_status() {
    let s = Server::start(|_| Reply::Json(500, json!({ "ok": false, "error": "boom" }))).await;
    let got = client(&s)
        .ask_lucid_stream("hello", &history(), &json!({}), |_, _| {})
        .await
        .expect("answered");
    assert!(got.is_none());
}

#[tokio::test]
async fn a_lane_hold_409_is_held_even_when_forced() {
    let s = Server::start(|_| {
        Reply::Json(
            409,
            json!({ "ok": false, "heldBy": { "laneId": "L1", "name": "Lane 1" } }),
        )
    })
    .await;
    let got = client(&s)
        .resume_session("s1", Force::Stop)
        .await
        .expect("answered");
    match got {
        SessionSwitch::Held(h) => {
            assert_eq!(h.lane_id, "L1");
            assert_eq!(h.name, "Lane 1");
        }
        other => panic!("expected Held, got {other:?}"),
    }
    let bodies = s.bodies("/api/session/load");
    assert_eq!(
        bodies[0]["force"],
        json!(true),
        "force is sent, yet the hold stands"
    );
}

#[tokio::test]
async fn a_busy_409_keeps_the_session_id_and_defaults_the_reason() {
    let s =
        Server::start(|_| Reply::Json(409, json!({ "ok": false, "busy": "", "sessionId": "s9" })))
            .await;
    let got = client(&s)
        .new_session(Force::Refuse)
        .await
        .expect("answered");
    match got {
        SessionSwitch::Busy { busy, session_id } => {
            assert_eq!(busy, "Main is busy");
            assert_eq!(session_id.as_deref(), Some("s9"));
        }
        other => panic!("expected Busy, got {other:?}"),
    }
}

#[tokio::test]
async fn a_2xx_switch_is_switched() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true }))).await;
    let got = client(&s)
        .resume_session("s1", Force::Refuse)
        .await
        .expect("answered");
    assert!(matches!(got, SessionSwitch::Switched), "got {got:?}");
}

#[tokio::test]
async fn transfer_info_reads_session_counts() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "project": "p", "sessions": 3,
                "lanes": [{ "id": "L1", "name": "Lane 1", "sessions": 2 }],
            } }),
        )
    })
    .await;
    let info = client(&s)
        .history_transfer_info()
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(info.sessions, 3);
    assert_eq!(info.lanes[0].sessions, 2);
}

#[tokio::test]
async fn an_export_refusal_is_visible() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "ok": false, "stage": "scanner", "error": "Nothing was exported",
                "exported": 0, "blocked": 0,
                "report": [{ "id": "s1", "title": "", "status": "skipped", "reason": "no messages" }],
            } }),
        )
    })
    .await;
    let got = client(&s)
        .export_history(&ExportScope::Project, None, Images::Omit)
        .await
        .expect("answered")
        .expect("data");
    assert!(!got.ok);
    assert_eq!(got.stage, "scanner");
    assert_eq!(got.error.as_deref(), Some("Nothing was exported"));
    assert_eq!(got.report[0].status, "skipped");
    assert_eq!(
        s.bodies("/api/sessions/export")[0],
        json!({ "scope": { "kind": "project" }, "marking": null, "includeImages": false })
    );
}

#[tokio::test]
async fn an_import_reads_ids_failures_and_the_export_time() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "ok": true, "stage": "ok",
                "imported": ["a"], "skipped": ["b"], "conflicts": ["c"],
                "blocked": [{ "id": "d", "reason": "hidden characters" }],
                "failed": [{ "id": "e", "reason": "disk" }],
                "project": "p", "marking": "", "createdAt": "2026-01-02T03:04:05.000Z",
            } }),
        )
    })
    .await;
    let got = client(&s)
        .import_history("{}\n")
        .await
        .expect("answered")
        .expect("data");
    assert!(got.ok);
    assert_eq!(got.imported, ["a"]);
    assert_eq!(got.skipped, ["b"]);
    assert_eq!(got.conflicts, ["c"]);
    assert_eq!(got.blocked[0].id, "d");
    assert_eq!(got.failed[0].reason, "disk");
    assert_eq!(got.created_at.as_deref(), Some("2026-01-02T03:04:05.000Z"));
    assert_eq!(
        s.bodies("/api/sessions/import")[0],
        json!({ "file": "{}\n" })
    );
}

#[tokio::test]
async fn a_bare_session_array_is_the_chat_list() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "data": [{ "id": "s1", "title": "t", "updatedAt": 1, "turns": 2 }] }),
        )
    })
    .await;
    let got = client(&s)
        .sessions(Lanes::WithLanes)
        .await
        .expect("answered")
        .expect("list");
    assert_eq!(got.sessions[0].id, "s1");
    assert!(got.ingest.is_empty());
    assert_eq!(s.count("/api/sessions?spokes=1"), 1);
}

#[tokio::test]
async fn null_session_data_is_an_empty_list_unless_404() {
    for (status, listed) in [(200, true), (500, true), (404, false)] {
        let s =
            Server::start(move |_| Reply::Json(status, json!({ "ok": false, "data": null }))).await;
        let got = client(&s)
            .sessions(Lanes::MainOnly)
            .await
            .expect("answered");
        assert_eq!(got.is_some(), listed, "status {status}");
        if let Some(list) = got {
            assert!(list.sessions.is_empty() && list.ingest.is_empty());
        }
    }
}

#[tokio::test]
async fn ask_stream_reads_a_last_line_without_a_newline() {
    let s = Server::start(|_| {
        Reply::Stream(vec![Step::Raw(
            json!({ "type": "reply", "data": { "ok": true, "reply": "tail" } }).to_string(),
        )])
    })
    .await;
    let got = client(&s)
        .ask_lucid_stream("hello", &history(), &json!({}), |_, _| {})
        .await
        .expect("answered")
        .expect("the unterminated reply");
    assert_eq!(got.reply.as_deref(), Some("tail"));
}

#[tokio::test]
async fn an_ask_reply_and_a_resumed_transcript_keep_every_field() {
    let s = Server::start(|r| {
        if r.path.starts_with("/api/session?") {
            Reply::Json(200, json!({ "data": { "messages": [{ "role": "user", "text": "q", "turn": 1 }], "total": 2,
                "userTotal": 1, "steps": [{ "turn": 1 }] } }))
        } else {
            Reply::Json(200, json!({ "data": { "ok": true, "reply": "a", "withheld": ["screen"], "followups": ["next?"] } }))
        }
    })
    .await;
    let c = client(&s);
    let a = c
        .ask_lucid("q", &history(), &json!({}))
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(a.withheld, ["screen"]);
    assert_eq!(a.rest["followups"][0], "next?");
    let p = c
        .session_messages("id", 0)
        .await
        .expect("answered")
        .expect("page");
    assert_eq!(
        (p.messages[0].turn, p.user_total, p.steps.len()),
        (Some(1), Some(1), 1)
    );
}
