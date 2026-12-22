// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fleet route family against an in-process fake engine. The queue retry ladder ports `bridge.ts` `fleetQueueAdd`.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "shared fake engine; each test binary uses part of it"
)]
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_api::fleet::{
    BoardAgentsChange, BoardLayout, Flag, IncidentOutcome, InterjectResult, LaneEvent, Payload,
    ProbeRead, QueueMove, TimelineKind, probe_from,
};
use lucid_api::{CancellationToken, ChatEvent, Client};
use serde::Deserialize;
use serde_json::{Value, json};
use support::{Reply, Server, Step};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn queue_add_retries_with_the_same_stage_id_after_a_failed_attempt() {
    let calls = Arc::new(AtomicUsize::new(0));
    let s = Server::start(move |_| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Reply::Close
        } else {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "ok": true, "queued": 1 } }),
            )
        }
    })
    .await;
    let ack = client(&s)
        .fleet_queue_add(
            "lane-1",
            "hi",
            Payload {
                stage_id: Some("st-1"),
                ..Payload::default()
            },
        )
        .await
        .expect("queue");
    assert!(ack.is_some());
    let bodies = s.bodies("/api/fleet/queue");
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0]["stageId"], "st-1");
    assert_eq!(bodies[0]["stageId"], bodies[1]["stageId"]);
}

#[tokio::test]
async fn fleet_review_percent_encodes_the_lane_id() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    client(&s).fleet_review("a b/c").await.expect("review");
    assert_eq!(
        s.paths(),
        vec!["/api/fleet/review?laneId=a%20b%2Fc".to_owned()]
    );
}

#[tokio::test]
async fn fleet_demote_without_lane_sends_an_empty_body() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    client(&s).fleet_demote(None).await.expect("demote");
    assert_eq!(s.bodies("/api/fleet/demote"), vec![json!({})]);
}

#[tokio::test]
async fn interject_refusal_is_a_value_and_live_is_sent_only_when_set() {
    let s = Server::start(|_| {
        Reply::Json(
            409,
            json!({ "ok": false, "code": "busy", "reason": "lane busy" }),
        )
    })
    .await;
    let r = client(&s).interject("lane-1", "note", Flag::No).await;
    assert!(
        matches!(r, InterjectResult::Refused { ref code, .. } if code == "busy"),
        "{r:?}"
    );
    assert!(s.bodies("/api/interject")[0].get("live").is_none());
    client(&s).interject("lane-1", "note", Flag::Yes).await;
    assert_eq!(s.bodies("/api/interject")[1]["live"], json!(true));
}

fn ok(data: &Value) -> Reply {
    Reply::Json(200, json!({ "ok": true, "data": data }))
}

fn is_stage_id(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[tokio::test]
async fn queue_add_makes_one_stage_id_for_all_attempts() {
    let s = Server::start(|_| Reply::Close).await;
    let ack = client(&s)
        .fleet_queue_add("lane-1", "hi", Payload::default())
        .await
        .expect("queue");
    assert!(ack.is_none());
    let b = s.bodies("/api/fleet/queue");
    assert_eq!(b.len(), 3);
    assert!(is_stage_id(&b[0]["stageId"]), "{b:?}");
    assert!(b.iter().all(|x| x["stageId"] == b[0]["stageId"]), "{b:?}");
}

#[tokio::test]
async fn review_send_generates_an_id_and_gives_none_after_three_failures() {
    let s = Server::start(|_| Reply::Close).await;
    let ack = client(&s)
        .fleet_review_send("lane-1", &json!([]), None)
        .await
        .expect("send");
    assert!(ack.is_none());
    let b = s.bodies("/api/fleet/review/send");
    assert_eq!(b.len(), 3);
    assert!(is_stage_id(&b[0]["stageId"]), "{b:?}");
    assert_eq!(b[0]["stageId"], b[2]["stageId"]);
}

#[tokio::test]
async fn review_send_decodes_the_ack() {
    let s = Server::start(|_| ok(&json!({ "ok": true, "queued": 2, "notes": 3 }))).await;
    let ack = client(&s)
        .fleet_review_send("lane-1", &json!([{ "n": 1 }]), Some("st-9"))
        .await
        .expect("send")
        .expect("ack");
    assert_eq!((ack.ok, ack.queued, ack.notes), (true, Some(2), Some(3)));
    assert_eq!(
        s.bodies("/api/fleet/review/send"),
        vec![json!({ "laneId": "lane-1", "notes": [{ "n": 1 }], "stageId": "st-9" })]
    );
}

#[tokio::test]
async fn prompt_omits_empty_extras() {
    let s = Server::start(|_| Reply::Stream(vec![Step::Line(json!({ "type": "done" }))])).await;
    client(&s)
        .fleet_prompt(
            "lane-1",
            "hi",
            Payload {
                stage_id: Some(""),
                ..Payload::default()
            },
            |_| {},
            &CancellationToken::new(),
        )
        .await
        .expect("prompt");
    assert_eq!(
        s.bodies("/api/fleet/prompt"),
        vec![json!({ "laneId": "lane-1", "text": "hi" })]
    );
}

#[tokio::test]
async fn watch_ends_cleanly_without_a_dropped_turn_notice() {
    let s = Server::start(|_| {
        Reply::Stream(vec![Step::Line(json!({ "type": "staged", "queued": 1 }))])
    })
    .await;
    let mut events = Vec::new();
    client(&s)
        .fleet_watch("lane-1", |e| events.push(e), &CancellationToken::new())
        .await
        .expect("watch");
    let [ChatEvent::Other(v)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(
        LaneEvent::deserialize(v).expect("lane event"),
        LaneEvent::Staged { queued: 1 }
    );
}

#[tokio::test]
async fn timeline_list_builds_the_query() {
    let s = Server::start(|_| ok(&json!({ "entries": [], "total": 0, "selfTest": 4 }))).await;
    let c = client(&s);
    let page = c
        .timeline_list(5, 10, Flag::Yes, Some(TimelineKind::Lane))
        .await
        .expect("timeline")
        .expect("page");
    assert_eq!(page.self_test, 4);
    c.timeline_list(100, 0, Flag::No, None)
        .await
        .expect("timeline");
    assert_eq!(
        s.paths(),
        vec![
            "/api/timeline?limit=5&offset=10&selfTest=1&kind=lane".to_owned(),
            "/api/timeline?limit=100&offset=0".to_owned()
        ]
    );
}

#[tokio::test]
async fn request_bodies_and_queries_match_the_bridge() {
    let s = Server::start(|_| ok(&Value::Null)).await;
    let c = client(&s);
    for dir in [QueueMove::Up, QueueMove::Down] {
        c.fleet_queue_move("l", 2, dir).await.expect("move");
    }
    for force in [Flag::No, Flag::Yes] {
        c.fleet_remove("l", force).await.expect("remove");
    }
    c.fleet_board_layout("b1", BoardLayout::Grid4, None)
        .await
        .expect("layout");
    c.fleet_board_layout("b1", BoardLayout::Focus, Some("l"))
        .await
        .expect("layout");
    c.fleet_boards_prune(&["l".to_owned()])
        .await
        .expect("prune");
    let change = BoardAgentsChange {
        add: Some(vec!["l".to_owned()]),
        drop: None,
    };
    c.fleet_board_agents("b1", &change).await.expect("agents");
    c.stop_call("master").await.expect("stop");
    c.subagents(None).await.expect("subagents");
    c.subagents(Some("a b")).await.expect("subagents");
    assert_eq!(
        s.bodies("/api/fleet/queue/move"),
        vec![
            json!({ "laneId": "l", "index": 2, "dir": -1 }),
            json!({ "laneId": "l", "index": 2, "dir": 1 })
        ]
    );
    assert_eq!(
        s.bodies("/api/fleet/remove"),
        vec![
            json!({ "laneId": "l" }),
            json!({ "laneId": "l", "force": true })
        ]
    );
    assert_eq!(
        s.bodies("/api/fleet/boards/layout"),
        vec![
            json!({ "id": "b1", "layout": "grid4" }),
            json!({ "id": "b1", "layout": "focus", "focus": "l" })
        ]
    );
    assert_eq!(
        s.bodies("/api/fleet/boards/prune"),
        vec![json!({ "live": ["l"] })]
    );
    assert_eq!(
        s.bodies("/api/fleet/boards/agents"),
        vec![json!({ "id": "b1", "add": ["l"] })]
    );
    assert_eq!(
        s.bodies("/api/liveness/stop-call"),
        vec![json!({ "target": "master" })]
    );
    assert_eq!(s.count("/api/subagents"), 1);
    assert_eq!(s.count("/api/subagents?laneId=a%20b"), 1);
}

const INCIDENT: &str = "20261221T101500Z-ab12";

fn incident(kind: &str) -> Value {
    json!({
        "id": INCIDENT, "kind": kind, "outcome": "pending", "createdAt": 1, "issueTitle": "t",
        "issueBody": "b", "issueUrl": "u", "reportPath": "p", "seen": false
    })
}

#[tokio::test]
async fn incidents_drop_malformed_rows() {
    let s =
        Server::start(|_| ok(&json!([incident("unclean-shutdown"), incident("nope"), 3]))).await;
    let rows = client(&s).incidents().await.expect("incidents");
    assert_eq!(rows.len(), 1);
}

#[tokio::test]
async fn incident_update_cuts_the_note_at_300() {
    let s = Server::start(|_| ok(&incident("engine-unreachable"))).await;
    let note = "x".repeat(301);
    let got = client(&s)
        .incident_update(INCIDENT, IncidentOutcome::NotRecovered, Some(&note))
        .await
        .expect("update");
    assert!(got.is_some());
    assert_eq!(
        s.bodies("/api/incidents/update"),
        vec![json!({ "id": INCIDENT, "outcome": "not-recovered", "note": "x".repeat(300) })]
    );
}

#[tokio::test]
async fn incident_report_404_is_none_and_a_bad_id_is_never_sent() {
    let s =
        Server::start(|_| Reply::Json(404, json!({ "ok": false, "error": "no such incident" })))
            .await;
    let c = client(&s);
    assert_eq!(c.incident_report(INCIDENT).await.expect("report"), None);
    assert_eq!(c.incident_report("../x").await.expect("report"), None);
    assert!(!c.incident_seen("../x").await.expect("seen"));
    assert_eq!(s.paths().len(), 1);
}

#[tokio::test]
async fn engine_probe_reads_both_routes_and_checks_status() {
    let s = Server::start(|r| {
        if r.path == "/api/session-health" {
            ok(&json!({ "master": { "dead": true } }))
        } else {
            Reply::Json(500, json!({ "ok": false }))
        }
    })
    .await;
    let p = client(&s).engine_probe().await;
    assert!(p.engine_reachable && p.master_dead && !p.exhausted);
    assert_eq!(p.turn_running, None);
}

#[test]
fn probe_from_matches_the_typescript_goldens() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../fixtures/lucid-api/fleet/probe_from.json"
    ))
    .expect("fixtures");
    assert_eq!(cases.len(), 40);
    for case in cases {
        let health = ProbeRead::deserialize(&case["health"]).expect("health");
        let status = ProbeRead::deserialize(&case["status"]).expect("status");
        let want = Deserialize::deserialize(&case["expected"]).expect("expected");
        assert_eq!(probe_from(&health, &status), want, "{case}");
    }
}

#[test]
fn a_tool_event_keeps_status_and_duration() {
    let e = ChatEvent::from_value(
        json!({ "type": "tool", "name": "bash", "detail": "d", "status": "failed", "elapsedMs": 12.0 }),
    );
    let ChatEvent::Tool(t) = e else {
        panic!("not a tool event: {e:?}")
    };
    assert_eq!(
        (t.status.as_deref(), t.elapsed_ms),
        (Some("failed"), Some(12.0))
    );
}
