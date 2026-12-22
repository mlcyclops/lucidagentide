// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `personal` routes against an in-process fake engine: paths, bodies, and the wire shapes the engine answers.

#[expect(
    dead_code,
    reason = "the shared fake engine exposes helpers this file does not call"
)]
mod support;

use lucid_api::Client;
use lucid_api::personal::{
    EmbeddingsConfigView, EmbeddingsTest, ExportKind, ExportVaultOpts, ImportState,
    PassphraseStore, PersonalScope,
};
use serde_json::{Value, json};
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

fn ok(data: &Value) -> Reply {
    Reply::Json(200, json!({ "ok": true, "data": data }))
}

#[tokio::test]
async fn personal_status_decodes_the_engine_shape() {
    let s = Server::start(|_| {
        ok(&json!({
            "enabled": true, "aiExtract": false, "configured": true, "unlocked": false,
            "scope": "combined", "counts": null,
            "cuiConfigured": false, "cuiUnlocked": false, "legacyCuiInMain": 0
        }))
    })
    .await;
    let status = client(&s).personal().await.expect("status").expect("data");
    assert_eq!(
        status.scope,
        PersonalScope::Combined,
        "scope decodes from its lowercase word"
    );
    assert!(status.enabled && !status.unlocked, "flags decode as sent");
    assert!(status.counts.is_none(), "a locked store sends null counts");
    assert_eq!(
        s.paths(),
        vec!["/api/personal".to_owned()],
        "one GET to the status path"
    );
}

#[tokio::test]
async fn set_passphrase_sends_which_current_and_next() {
    let s = Server::start(|_| ok(&json!({ "ok": true }))).await;
    let out = client(&s)
        .personal_change_passphrase(PassphraseStore::Cui, "old", "new")
        .await
        .expect("change")
        .expect("data");
    assert!(out.ok, "the outcome decodes");
    let body = &s.bodies("/api/personal/passphrase")[0];
    assert_eq!(
        body,
        &json!({ "which": "cui", "current": "old", "next": "new" }),
        "the body the engine reads"
    );
}

#[tokio::test]
async fn graph_query_is_sent_only_with_a_scope() {
    let s = Server::start(|_| ok(&json!({ "nodes": [], "edges": [], "facts": [] }))).await;
    let c = client(&s);
    c.personal_graph(None).await.expect("unscoped");
    c.personal_graph(Some(PersonalScope::Cui))
        .await
        .expect("scoped");
    assert_eq!(
        s.paths(),
        vec!["/api/personal/graph", "/api/personal/graph?scope=cui"],
        "the scope query is sent only when given"
    );
}

#[tokio::test]
async fn import_status_decodes_a_finished_job() {
    let s = Server::start(|_| {
        ok(&json!({
            "jobId": "j1", "state": "cancelled", "vendor": "gemini",
            "messages": 4, "totalMessages": 9, "conversations": 1, "totalConversations": 2,
            "learned": 3, "blocked": 0, "startedAt": 1, "updatedAt": 2,
            "cancelRequestedAt": 2,
            "result": { "ok": true, "cancelled": true, "vendor": "gemini", "extractor": "heuristic" }
        }))
    })
    .await;
    let job = client(&s)
        .personal_import_status(Some("j1"))
        .await
        .expect("status")
        .expect("data");
    assert_eq!(job.state, ImportState::Cancelled, "the state decodes");
    assert_eq!(
        job.vendor.as_deref(),
        Some("gemini"),
        "an open vendor string is kept as sent"
    );
    assert!(
        job.result
            .as_ref()
            .is_some_and(|r| r.cancelled == Some(true)),
        "the result decodes"
    );
}

#[tokio::test]
async fn an_empty_job_id_sends_no_query_string_on_status() {
    let s = Server::start(|_| ok(&Value::Null)).await;
    let out = client(&s)
        .personal_import_status(Some(""))
        .await
        .expect("status");
    assert!(out.is_none(), "a null data decodes to None");
    assert_eq!(
        s.paths(),
        vec!["/api/personal/import/status".to_owned()],
        "no jobId query for an empty id"
    );
}

#[tokio::test]
async fn export_vault_sends_only_the_options_given() {
    let s = Server::start(|_| ok(&json!({ "ok": true, "entities": 2 }))).await;
    let opts: ExportVaultOpts =
        serde_json::from_value(json!({ "scopes": ["personal"], "reviewer": "alex" }))
            .expect("opts");
    client(&s)
        .personal_export_vault(&opts)
        .await
        .expect("export");
    let body = &s.bodies("/api/personal/vault")[0];
    assert_eq!(
        body,
        &json!({ "scopes": ["personal"], "reviewer": "alex" }),
        "unset options are omitted"
    );
}

#[tokio::test]
async fn exports_history_decodes_snake_case_rows() {
    let s = Server::start(|_| {
        ok(&json!([{
            "id": "e1", "kind": "cui-archive", "scopes": ["cui"], "entity_count": 1, "fact_count": 2,
            "file_count": 3, "payload_sha256": "aa", "included_cui": true, "at": "2026-12-21T00:00:00Z"
        }]))
    })
    .await;
    let rows = client(&s)
        .personal_exports()
        .await
        .expect("exports")
        .expect("data");
    assert_eq!(rows.len(), 1, "one row");
    assert_eq!(
        rows[0].kind,
        ExportKind::CuiArchive,
        "the kind decodes its hyphenated word"
    );
    assert_eq!(rows[0].fact_count, 2, "snake_case fields decode");
}

#[tokio::test]
async fn embeddings_config_round_trips_and_the_test_debug_hides_the_secret() {
    let s = Server::start(|_| ok(&json!({ "config": null, "active": false }))).await;
    let c = client(&s);
    let view: EmbeddingsConfigView = serde_json::from_value(json!({
        "enabled": true, "baseUrl": "http://x", "model": "m", "dim": 8,
        "authKind": "apikey", "headerName": "x-key", "vaultRef": null
    }))
    .expect("view");
    c.set_embeddings_config(Some(&view)).await.expect("save");
    let body = &s.bodies("/api/embeddings-config")[0];
    assert_eq!(
        body["config"]["authKind"],
        json!("apikey"),
        "the auth kind is sent as its word"
    );
    assert_eq!(
        body["config"]["baseUrl"],
        json!("http://x"),
        "fields are camelCase on the wire"
    );

    let probe: EmbeddingsTest = serde_json::from_value(
        json!({ "baseUrl": "x", "model": "m", "authKind": "none", "secret": "sk-live" }),
    )
    .expect("probe");
    let shown = format!("{probe:?}");
    assert!(
        !shown.contains("sk-live"),
        "the Debug output never prints the secret"
    );
}

#[tokio::test]
async fn relate_omits_an_absent_relation() {
    let s = Server::start(|_| ok(&json!({ "ok": true, "id": "r1" }))).await;
    client(&s)
        .personal_relate("a", "b", None)
        .await
        .expect("relate");
    let body = &s.bodies("/api/personal/relate")[0];
    assert_eq!(
        body,
        &json!({ "from": "a", "to": "b" }),
        "no relation key when None"
    );
}

#[tokio::test]
async fn a_refused_call_returns_its_error_word_not_an_err() {
    let s = Server::start(|_| ok(&json!({ "ok": false, "error": "wrong passphrase" }))).await;
    let out = client(&s)
        .personal_unlock("nope")
        .await
        .expect("transport ok")
        .expect("data");
    assert!(!out.ok, "the refusal is data");
    assert_eq!(
        out.error.as_deref(),
        Some("wrong passphrase"),
        "the error word is kept"
    );
}

#[tokio::test]
async fn memory_reads_a_cache_hit_ratio() {
    let s = Server::start(|_| {
        ok(&json!({ "session": { "path": "p", "model": "m", "turns": 1, "window": 2, "current": 1, "peak": 1, "prompts": [],
            "cache": { "read": 93, "write": 0, "fresh": 7, "hit": 0.93 }, "cost": 0.1, "started": "now" },
            "compaction": null, "budgets": null, "harness": null }))
    })
    .await;
    let m = client(&s).memory().await.expect("decoded").expect("data");
    assert!(m.session.expect("session").cache.hit > 0.9);
}

#[tokio::test]
async fn an_unknown_personal_scope_is_read_and_never_sent() {
    let s = Server::start(|_| {
        ok(&json!({
            "enabled": true, "aiExtract": false, "configured": true, "unlocked": false, "scope": "later",
            "counts": null, "cuiConfigured": false, "cuiUnlocked": false, "legacyCuiInMain": 0
        }))
    })
    .await;
    let c = client(&s);
    let status = c.personal().await.expect("status").expect("data");
    assert_eq!(status.scope, PersonalScope::Unknown);
    assert!(c.personal_graph(Some(status.scope)).await.is_err());
    assert_eq!(s.paths(), ["/api/personal"]);
}
