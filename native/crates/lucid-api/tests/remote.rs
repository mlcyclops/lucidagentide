// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `remote` route family against an in-process fake engine. Each case pins a behavior the bridge had:
//! refusal envelopes, null payloads, NDJSON frames for `collabJoin`, and the body and query shapes.

mod support;

use lucid_api::remote::{ChromeLoad, CollabGuestFrame, EditAccess, RelayServe};
use lucid_api::{ApiError, CancellationToken, Client};
use serde_json::{Value, json};
use support::{Reply, Server, Step};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn browser_shot_is_none_until_a_shot_exists() {
    let s = Server::start(|seen| match seen.path.as_str() {
        "/api/browser/shot" => Reply::Json(200, json!({ "ok": false, "error": "no shot yet" })),
        _ => Reply::Json(404, json!({ "ok": false })),
    })
    .await;
    assert_eq!(client(&s).browser_shot().await.expect("shot"), None);
}

#[tokio::test]
async fn browser_stop_and_close_hit_the_same_route() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "closed": true } })))
        .await;
    let c = client(&s);
    c.browser_close().await.expect("close");
    c.browser_stop().await.expect("stop");
    assert_eq!(s.count("/api/browser/close"), 2);
}

#[tokio::test]
async fn relay_install_refusal_surfaces_the_engine_reason() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "the launcher is not gated" }),
        )
    })
    .await;
    let err = client(&s)
        .browser_relay_install(ChromeLoad::Load)
        .await
        .expect_err("refused");
    assert!(matches!(err, ApiError::Refused(m) if m == "the launcher is not gated"));
    assert_eq!(
        s.bodies("/api/browser-relay/install")[0],
        json!({ "loadIntoChrome": true })
    );
}

#[tokio::test]
async fn collab_start_refusal_is_an_error_not_an_ok_false_value() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "no relay is configured" }),
        )
    })
    .await;
    let err = client(&s)
        .collab_start(EditAccess::Edit, &["m1".to_owned()])
        .await
        .expect_err("refused");
    assert!(matches!(err, ApiError::Refused(m) if m == "no relay is configured"));
    assert_eq!(
        s.bodies("/api/collab/start")[0],
        json!({ "allowEdit": true, "favModels": ["m1"] })
    );
}

#[tokio::test]
async fn collab_status_null_payload_is_none() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    assert!(client(&s).collab_status().await.expect("status").is_none());
}

#[tokio::test]
async fn guest_prompt_sends_images_only_when_given() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "sent": true } }))).await;
    let c = client(&s);
    c.collab_guest_send_prompt("hi", &[]).await.expect("send");
    c.collab_guest_send_prompt("hi", &["data:image/png;base64,AA".to_owned()])
        .await
        .expect("send");
    let bodies = s.bodies("/api/collab/guest-prompt");
    assert_eq!(bodies[0], json!({ "text": "hi" }));
    assert_eq!(
        bodies[1],
        json!({ "text": "hi", "images": ["data:image/png;base64,AA"] })
    );
}

#[tokio::test]
async fn collab_join_skips_pings_and_unknown_kinds_and_decodes_frames() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            Step::Line(json!({ "type": "ping" })),
            Step::Line(json!({ "kind": "welcome", "header": { "sessionId": "s1", "title": "t", "model": "m", "hostName": "h", "startedAt": 1 }, "transcript": [{ "role": "user", "text": "a" }], "participants": [], "readOnly": true })),
            Step::Line(json!({ "kind": "mystery" })),
            Step::Line(json!({ "kind": "state", "participants": [], "model": "m2", "contextPct": 12.5 })),
            Step::Line(json!({ "kind": "notice", "message": "connection lost", "redialing": true })),
            Step::Line(json!({ "kind": "end", "reason": "host ended the session" })),
        ])
    })
    .await;
    let mut frames: Vec<CollabGuestFrame> = Vec::new();
    client(&s)
        .collab_join(
            "lucid://join",
            |f| frames.push(f),
            &CancellationToken::new(),
        )
        .await
        .expect("join");
    assert_eq!(frames.len(), 4);
    assert!(matches!(
        &frames[0],
        CollabGuestFrame::Welcome {
            read_only: true,
            ..
        }
    ));
    assert!(matches!(&frames[1], CollabGuestFrame::State { model, .. } if model == "m2"));
    assert!(
        matches!(&frames[2], CollabGuestFrame::Notice { message, redialing: true } if message == "connection lost")
    );
    assert!(
        matches!(&frames[3], CollabGuestFrame::End { reason } if reason == "host ended the session")
    );
}

#[tokio::test]
async fn collab_join_policy_refusal_before_any_frame_is_refused() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "that invite link is malformed" }),
        )
    })
    .await;
    let mut n = 0;
    let err = client(&s)
        .collab_join("junk", |_| n += 1, &CancellationToken::new())
        .await
        .expect_err("refused");
    assert_eq!(n, 0);
    assert!(matches!(err, ApiError::Refused(m) if m == "that invite link is malformed"));
}

#[tokio::test]
async fn remote_spoke_status_encodes_the_node_and_recall_drops_an_empty_task() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "ok": true } }))).await;
    let c = client(&s);
    c.remote_spoke_status("gpu box/1").await.expect("status");
    c.remote_spoke_recall("gpu box/1", Some(""), Some(7))
        .await
        .expect("recall");
    assert_eq!(s.paths()[0], "/api/remote-spokes/status?node=gpu%20box%2F1");
    assert_eq!(
        s.bodies("/api/remote-spokes/recall")[0],
        json!({ "node": "gpu box/1", "since": 7 })
    );
}

#[tokio::test]
async fn remote_spoke_act_posts_to_the_op_route() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "error": "denied" } }),
        )
    })
    .await;
    let v: Option<Value> = client(&s)
        .remote_spoke_act("approve", &json!({ "id": 3 }))
        .await
        .expect("act");
    assert_eq!(v, Some(json!({ "ok": false, "error": "denied" })));
    assert_eq!(
        s.bodies("/api/remote-spokes/approve")[0],
        json!({ "id": 3 })
    );
}

#[tokio::test]
async fn authorize_connect_accepts_ok_without_data_and_surfaces_the_reason() {
    let s = Server::start(|seen| {
        if seen.body["endpoint"] == "wss://good" {
            Reply::Json(200, json!({ "ok": true }))
        } else {
            Reply::Json(200, json!({ "ok": false, "error": "relay not allowed" }))
        }
    })
    .await;
    let c = client(&s);
    c.collab_authorize_connect("wss://good")
        .await
        .expect("allowed");
    let err = c
        .collab_authorize_connect("wss://bad")
        .await
        .expect_err("refused");
    assert!(matches!(err, ApiError::Refused(m) if m == "relay not allowed"));
    assert_eq!(
        s.bodies("/api/collab/authorize-connect")[0],
        json!({ "endpoint": "wss://good" })
    );
}

#[tokio::test]
async fn audit_ignores_the_reply() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false }))).await;
    client(&s)
        .collab_audit("guest_joined", &json!({ "roomId": "r" }))
        .await
        .expect("fire and forget");
    assert_eq!(
        s.bodies("/api/collab/audit")[0],
        json!({ "action": "guest_joined", "meta": { "roomId": "r" } })
    );
}

#[tokio::test]
async fn relay_status_decodes_camel_case_policy() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "supported": true, "platform": "linux", "hostName": "h", "registered": true,
                "manifestPath": "/m", "launcherPath": "/l", "launcherTarget": ["omp"], "launcherGated": true,
                "allowedExtensionIds": ["id"], "extensionDir": "/e", "extensionId": "id",
                "extensionIdAllowed": true, "extensionInstalled": false, "endpoints": [],
                "policy": { "mode": "auto", "extensionDir": "/p", "managed": true },
                "state": "needs-repair", "problems": [],
            } }),
        )
    })
    .await;
    let v = client(&s)
        .browser_relay_status()
        .await
        .expect("status")
        .expect("data");
    assert_eq!(v.policy.extension_dir.as_deref(), Some("/p"));
    assert_eq!(v.extension.extension_dir, "/e");
}

#[tokio::test]
async fn browser_status_without_active_is_none_and_redefaults_fields() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": {} }))).await;
    assert_eq!(client(&s).browser_status().await.expect("status"), None);

    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "active": true, "title": 3, "startedAt": null } }),
        )
    })
    .await;
    let v = client(&s)
        .browser_status()
        .await
        .expect("status")
        .expect("data");
    assert!(v.active);
    assert_eq!((v.title.as_str(), v.started_at, v.shots), ("", None, 0));
}

#[tokio::test]
async fn relay_patches_omit_absent_keys() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "relay": null, "running": false, "managed": { "locked": false, "allowServe": true, "org": null } } }),
        )
    })
    .await;
    let c = client(&s);
    c.collab_set_relay(None, Some(true)).await.expect("set");
    c.collab_relay_serve(RelayServe::Stop, None, None)
        .await
        .expect("serve");
    assert_eq!(
        s.bodies("/api/collab/relay")[0],
        json!({ "publicOptIn": true })
    );
    assert_eq!(
        s.bodies("/api/collab/relay/serve")[0],
        json!({ "enabled": false })
    );
}

#[tokio::test]
async fn posts_carry_the_token_and_use_the_right_method() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "closed": true } })))
        .await;
    client(&s).browser_close().await.expect("close");
    let seen = s.seen.lock().expect("fake engine").clone();
    assert_eq!(seen[0].method, "POST");
    assert_eq!(
        seen[0].headers.get("x-lucid-token").map(String::as_str),
        Some(TOKEN)
    );
    assert!(seen[0].allowed);
}

#[tokio::test]
async fn a_dropped_socket_is_a_transport_error() {
    let s = Server::start(|_| Reply::Close).await;
    let err = client(&s).browser_status().await.expect_err("dropped");
    assert!(
        matches!(err, ApiError::Transport(_) | ApiError::Timeout),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_torn_join_stream_stops_without_inventing_a_frame() {
    let s = Server::start(|_| {
        Reply::Stream(vec![
            Step::Raw("{\"kind\":\"end\",\"reason\":".to_owned()),
            Step::Die,
        ])
    })
    .await;
    let mut n = 0;
    let _ = client(&s)
        .collab_join("lucid://join", |_| n += 1, &CancellationToken::new())
        .await;
    assert_eq!(n, 0);
}

#[tokio::test]
async fn a_hung_engine_keeps_the_call_pending() {
    let s = Server::start(|_| Reply::HangHeaders).await;
    let pending = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        client(&s).browser_status(),
    )
    .await;
    assert!(
        pending.is_err(),
        "the call returned while the engine never answered"
    );
}

#[tokio::test]
async fn cancelling_a_join_stops_the_stream_without_error() {
    let s = Server::start(|_| Reply::Stream(vec![Step::Sleep(5_000)])).await;
    let stop = CancellationToken::new();
    let trigger = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        trigger.cancel();
    });
    let mut n = 0;
    client(&s)
        .collab_join("lucid://join", |_| n += 1, &stop)
        .await
        .expect("cancelled join is not an error");
    assert_eq!(n, 0);
}

#[tokio::test]
async fn stop_ends_a_join_that_is_still_waiting_for_headers() {
    let s = Server::start(|_| Reply::HangHeaders).await;
    let stop = CancellationToken::new();
    let c = client(&s);
    let join = c.collab_join("link", |_| {}, &stop);
    let cancel = async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        stop.cancel();
    };
    let done = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::join!(join, cancel).0
    })
    .await;
    assert!(matches!(done, Ok(Ok(()))), "{done:?}");
}
