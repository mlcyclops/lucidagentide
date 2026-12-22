// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `security` family against an in-process fake engine: wire paths, bodies, query strings and reply decoding.

#[expect(
    dead_code,
    reason = "shared fake engine; each test binary uses a subset"
)]
mod support;

use lucid_api::security::{
    AckOutcome, Archive, BlockStatus, BriefOptions, GrantMode, Replace, ReportKind,
    SecretCallResult, SecretManagerAnswer, SecurityAckInput,
};
use lucid_api::{ApiError, Client};
use serde_json::{Value, json};
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

fn envelope(data: Value) -> Reply {
    let mut body = json!({ "ok": true });
    body["data"] = data;
    Reply::Json(200, body)
}

fn block(id: &str, status: &str) -> Value {
    json!({
        "id": id, "tool": "bash", "severity": "high", "findings": "f", "reason": "r",
        "at": "2026-12-21T00:00:00Z", "status": status
    })
}

#[tokio::test]
async fn security_snapshot_decodes_live_blocks_and_sends_the_token() {
    let s = Server::start(|_| {
        envelope(json!({
            "findings": [], "unicode": [], "approvals": [], "quarantine": [],
            "promotion": [], "exports": [], "runs": [],
            "live": {
                "quarantined": [block("b1", "quarantined")],
                "approved": [], "dismissed": [], "total": 1
            }
        }))
    })
    .await;
    let snap = client(&s).security().await.expect("ok").expect("data");
    let live = snap.live.expect("live");
    assert_eq!(live.total, 1);
    assert_eq!(live.quarantined[0].id, "b1");
    assert_eq!(live.quarantined[0].status, BlockStatus::Quarantined);
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen[0].method, "GET");
    assert_eq!(seen[0].path, "/api/security");
    assert_eq!(
        seen[0].headers.get("x-lucid-token").map(String::as_str),
        Some(TOKEN)
    );
}

#[tokio::test]
async fn unknown_block_status_reads_as_unknown_not_an_error() {
    let s = Server::start(|_| envelope(block("b2", "escalated"))).await;
    let b = client(&s)
        .security_approve("b2")
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(b.status, BlockStatus::Unknown);
}

#[tokio::test]
async fn security_approve_posts_the_id_as_json() {
    let s = Server::start(|_| envelope(block("b1", "approved"))).await;
    let b = client(&s)
        .security_approve("b1")
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(b.status, BlockStatus::Approved);
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/api/security/approve");
    assert_eq!(seen[0].body, json!({ "id": "b1" }));
}

#[tokio::test]
async fn security_ack_omits_absent_fields() {
    let s = Server::start(|_| envelope(json!({ "acked": 0, "findingsSeen": 4 }))).await;
    let mut input = SecurityAckInput::default();
    input.findings = Some(true);
    let out: AckOutcome = client(&s)
        .security_ack(&input)
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(out.acked, 0);
    assert_eq!(out.findings_seen, Some(4));
    assert_eq!(s.seen.lock().unwrap()[0].body, json!({ "findings": true }));
}

#[tokio::test]
async fn sandbox_grant_add_sends_the_lowercase_mode() {
    let s =
        Server::start(|_| envelope(json!({ "added": false, "cancelled": true, "detail": "d" })))
            .await;
    client(&s)
        .sandbox_grant_add(GrantMode::Rw)
        .await
        .expect("ok");
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen[0].path, "/api/security/sandbox-grant/add");
    assert_eq!(seen[0].body, json!({ "mode": "rw" }));
}

#[tokio::test]
async fn brief_without_repos_uses_the_query_string() {
    let s = Server::start(|_| envelope(json!(null))).await;
    let opts = BriefOptions {
        role: Some("security lead"),
        save: true,
        ..BriefOptions::default()
    };
    let out = client(&s).engineering_brief(&opts).await.expect("ok");
    assert!(out.is_none());
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen[0].method, "GET");
    assert_eq!(seen[0].path, "/api/brief?role=security%20lead&save=1");
}

#[tokio::test]
async fn brief_with_a_period_posts_the_body_and_drops_absent_role() {
    let s = Server::start(|_| envelope(json!(null))).await;
    let opts = BriefOptions {
        since_days: Some(7),
        ..BriefOptions::default()
    };
    client(&s).engineering_brief(&opts).await.expect("ok");
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/api/brief");
    assert_eq!(seen[0].body, json!({ "repos": [], "sinceDays": 7 }));
}

#[tokio::test]
async fn report_query_percent_encodes_rel_and_keeps_archived() {
    let s = Server::start(|_| envelope(json!(null))).await;
    client(&s)
        .report(ReportKind::Aar, "a/b c.md", Archive::Archived)
        .await
        .expect("ok");
    let seen = s.seen.lock().unwrap();
    assert_eq!(
        seen[0].path,
        "/api/report?kind=aar&rel=a%2Fb%20c.md&archived=1"
    );
}

#[tokio::test]
async fn report_archive_posts_kind_and_rel() {
    let s = Server::start(|_| envelope(json!({ "archived": true }))).await;
    let out = client(&s)
        .report_archive(ReportKind::Brief, "x.md")
        .await
        .expect("ok")
        .expect("data");
    assert!(out.archived);
    assert_eq!(
        s.seen.lock().unwrap()[0].body,
        json!({ "kind": "brief", "rel": "x.md" })
    );
}

#[tokio::test]
async fn secret_submit_refusal_keeps_the_engine_code() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "nothing waiting", "code": "not-found" }),
        )
    })
    .await;
    let r = client(&s).secret_submit("req-1", "v", Replace::Keep).await;
    assert_eq!(
        r,
        SecretCallResult::Refused {
            error: "nothing waiting".to_owned(),
            code: "not-found".to_owned(),
        }
    );
}

#[tokio::test]
async fn secret_submit_stores_metadata_and_never_echoes_the_value() {
    let s = Server::start(|_| {
        envelope(json!({
            "stored": true, "ref": "apikey/openai", "kind": "apikey",
            "label": "OpenAI", "envName": "OPENAI_API_KEY", "last4": "9f2c",
            "value": "sk-secret"
        }))
    })
    .await;
    let reply = client(&s)
        .secret_submit("req-1", "sk-secret", Replace::Keep)
        .await;
    assert!(!format!("{reply:?}").contains("sk-secret"));
    let SecretCallResult::Stored(v) = reply else {
        panic!("expected stored");
    };
    assert_eq!(v.ref_, "apikey/openai");
    assert_eq!(v.last4.as_deref(), Some("9f2c"));
    assert_eq!(s.seen.lock().unwrap()[0].body["value"], "sk-secret");
}

#[tokio::test]
async fn secret_store_on_a_dead_engine_is_unreachable_not_a_panic() {
    let s = Server::start(|_| Reply::Close).await;
    let r = client(&s).secret_fallback_wait("req-1").await;
    assert!(matches!(
        r,
        SecretCallResult::Refused { ref code, .. } if code == "unreachable"
    ));
}

#[tokio::test]
async fn secret_manager_record_sends_the_kebab_answer_and_omits_absent_name() {
    let s = Server::start(|_| {
        envelope(json!({
            "saved": false, "recorded": true, "enterprise": false, "detail": "d"
        }))
    })
    .await;
    client(&s)
        .secret_manager_record(SecretManagerAnswer::AzureKv, None, None)
        .await
        .expect("ok");
    assert_eq!(
        s.seen.lock().unwrap()[0].body,
        json!({ "answer": "azure-kv" })
    );
}

#[tokio::test]
async fn vault_dest_returns_the_engine_envelope_even_on_refusal() {
    let s = Server::start(|_| Reply::Json(409, json!({ "ok": false, "error": "locked" }))).await;
    let env = client(&s)
        .vault_dest::<Value>("/api/vault/dest", Some(&json!({})))
        .await;
    assert!(!env.ok);
    assert_eq!(env.error.as_deref(), Some("locked"));
}

#[tokio::test]
async fn secret_cancel_is_true_only_when_the_engine_says_cancelled() {
    for cancelled in [true, false] {
        let s = Server::start(move |_| envelope(json!({ "cancelled": cancelled }))).await;
        let out = client(&s).secret_cancel("req-1").await.expect("ok");
        assert_eq!(out, cancelled);
        assert_eq!(s.paths(), ["/api/secret/cancel"]);
        assert_eq!(s.bodies("/api/secret/cancel"), [json!({ "id": "req-1" })]);
    }
}

#[tokio::test]
async fn secret_pending_skips_malformed_entries_and_reads_null_as_empty() {
    let s = Server::start(|_| envelope(json!({ "requests": [{ "id": 1 }] }))).await;
    assert_eq!(client(&s).secret_pending().await.expect("ok"), []);
    assert_eq!(s.paths(), ["/api/secret/pending"]);
    let s = Server::start(|_| envelope(json!(null))).await;
    assert_eq!(client(&s).secret_pending().await.expect("ok"), []);
}

#[tokio::test]
async fn secret_fallback_returns_the_path() {
    let s = Server::start(|_| envelope(json!({ "path": "/tmp/s.txt" }))).await;
    let f = client(&s)
        .secret_fallback("req-1", Replace::Keep)
        .await
        .expect("ok");
    assert_eq!(f.path, "/tmp/s.txt");
    assert_eq!(
        s.bodies("/api/secret/fallback"),
        [json!({ "id": "req-1", "confirmReplace": false })]
    );
}

#[tokio::test]
async fn secret_fallback_keeps_the_refusal_words_of_a_409() {
    let s = Server::start(|_| {
        Reply::Json(
            409,
            json!({ "ok": false, "error": "already open", "code": "fallback" }),
        )
    })
    .await;
    let e = client(&s).secret_fallback("req-1", Replace::Keep).await;
    assert!(matches!(e, Err(ApiError::Refused(ref m)) if m == "already open"));
}

#[tokio::test]
async fn secret_store_without_error_text_names_the_status() {
    let s = Server::start(|_| Reply::Json(500, json!({ "ok": false }))).await;
    let r = client(&s).secret_fallback_wait("req-1").await;
    assert_eq!(
        r,
        SecretCallResult::Refused {
            error: "the engine answered 500".to_owned(),
            code: "refused".to_owned(),
        }
    );
}

#[tokio::test]
async fn vault_dest_without_ok_names_the_status() {
    let s = Server::start(|_| Reply::Json(502, json!("bad gateway"))).await;
    let env = client(&s)
        .vault_dest::<Value>("/api/vault/list", None)
        .await;
    assert!(!env.ok);
    assert_eq!(env.error.as_deref(), Some("the engine answered HTTP 502"));
}

#[tokio::test]
async fn vault_dest_transport_failure_is_did_not_answer() {
    let s = Server::start(|_| Reply::Close).await;
    let env = client(&s)
        .vault_dest::<Value>("/api/vault/list", None)
        .await;
    assert_eq!(env.error.as_deref(), Some("the engine did not answer"));
}

#[tokio::test]
async fn vault_dest_converts_data_and_keeps_ok_when_it_does_not_fit() {
    let s = Server::start(|_| envelope(json!(3))).await;
    let c = client(&s);
    let fits = c.vault_dest::<u32>("/api/vault/list", None).await;
    assert_eq!((fits.ok, fits.data, fits.error), (true, Some(3), None));
    let misfit = c.vault_dest::<String>("/api/vault/list", None).await;
    assert!(misfit.ok && misfit.data.is_none() && misfit.error.is_some());
}

#[tokio::test]
async fn unknown_enum_values_are_an_error_not_a_panic_and_send_nothing() {
    let s = Server::start(|_| envelope(json!(null))).await;
    let c = client(&s);
    assert!(matches!(
        c.sandbox_grant_add(GrantMode::Unknown).await,
        Err(ApiError::Decode(_))
    ));
    assert!(matches!(
        c.report_delete(ReportKind::Unknown, "x.md").await,
        Err(ApiError::Decode(_))
    ));
    assert!(matches!(
        c.report_to_kg(ReportKind::Unknown, "x.md", "global", None)
            .await,
        Err(ApiError::Decode(_))
    ));
    assert_eq!(s.paths(), [""; 0]);
}

#[tokio::test]
async fn a_report_with_a_fractional_mtime_and_half_an_emoji_is_listed() {
    let s = Server::start(|_| {
        Reply::Stream(vec![support::Step::Raw(
            r#"{"data":[{"kind":"aar","id":"i","title":"cut \ud83d","outcome":"","role":"","updatedAt":1797906586851.4575,"rel":"r.md"}]}"#
                .to_owned(),
        )])
    })
    .await;
    let list = client(&s)
        .reports(Archive::Live)
        .await
        .expect("decoded")
        .expect("data");
    assert_eq!(list[0].title, "cut \u{fffd}");
    assert!(list[0].updated_at > 1.0);
}
