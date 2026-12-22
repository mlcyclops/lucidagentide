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

use lucid_api::Client;
use lucid_api::fleet::{Flag, Interject};
use serde_json::json;
use support::{Reply, Server};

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
        .fleet_queue_add("lane-1", "hi", &[], &[], Some("st-1"))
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
        matches!(r, Interject::Refused { ref code, .. } if code == "busy"),
        "{r:?}"
    );
    assert!(s.bodies("/api/interject")[0].get("live").is_none());
    client(&s).interject("lane-1", "note", Flag::Yes).await;
    assert_eq!(s.bodies("/api/interject")[1]["live"], json!(true));
}
