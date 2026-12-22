// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` route family against the in-process fake engine.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "shared fake engine; each test binary uses part of it"
)]
mod support;

use lucid_api::providers::{
    AsksageUpdate, LocalModelDef, LocalProviderDef, ModelEndpointConfirm, PerCallModelSetting,
    ReceiptsPatch, ResultWindowSetting, SessionModeKind, TokenRecord, UiMode, fallback_config,
};
use lucid_api::{ApiError, Client};
use serde_json::{Value, json};
use support::{Reply, Server};

async fn engine(data: fn(&str) -> Value) -> (Server, Client) {
    let s = Server::start(move |r| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": data(&r.path), "later": 1 }),
        )
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    (s, c)
}

/// Method, path and body of every request, all accepted by the origin guard.
fn seen(s: &Server) -> Vec<(String, String, Value)> {
    s.seen
        .lock()
        .expect("log")
        .iter()
        .map(|r| {
            assert!(r.allowed, "guard refused {r:?}");
            (r.method.clone(), r.path.clone(), r.body.clone())
        })
        .collect()
}

fn get(path: &str) -> (String, String, Value) {
    ("GET".to_owned(), path.to_owned(), Value::Null)
}

fn post(path: &str, body: Value) -> (String, String, Value) {
    ("POST".to_owned(), path.to_owned(), body)
}

#[tokio::test]
async fn query_strings_are_encoded_as_the_renderer_does() {
    let (s, c) = engine(|_| Value::Null).await;
    c.net_status("a/b c&d(1)").await.expect("ok");
    c.rate_limits(true).await.expect("ok");
    c.rate_limits(false).await.expect("ok");
    c.session_mode(Some("x y")).await.expect("ok");
    c.session_mode(Some("")).await.expect("ok");
    c.oauth_login_warning("a&b").await.expect("ok");
    assert_eq!(
        seen(&s),
        [
            get("/api/net-status?model=a%2Fb%20c%26d(1)"),
            get("/api/ratelimits?force=1"),
            get("/api/ratelimits"),
            get("/api/session-mode?id=x%20y"),
            get("/api/session-mode"),
            get("/api/auth/login-warning?oauthId=a%26b"),
        ]
    );
}

#[tokio::test]
async fn optional_body_fields_are_omitted_when_absent() {
    let (s, c) = engine(|_| Value::Null).await;
    c.model_endpoint_add("e", None).await.expect("ok");
    c.model_endpoint_add(
        "e",
        Some(ModelEndpointConfirm {
            origin: "https://h",
            vault_ref: "",
        }),
    )
    .await
    .expect("ok");
    c.local_provider_discover(Some("u"), None)
        .await
        .expect("ok");
    c.local_provider_discover(None, Some("i"))
        .await
        .expect("ok");
    c.set_session_mode(SessionModeKind::Search, None)
        .await
        .expect("ok");
    c.set_session_mode(SessionModeKind::Cui, Some("s1"))
        .await
        .expect("ok");
    c.oauth_login("o", None).await.expect("ok");
    c.oauth_login("o", Some("")).await.expect("ok");
    c.apply_persona(Some("p")).await.expect("ok");
    c.apply_persona(None).await.expect("ok");
    let update = AsksageUpdate {
        base_url: Some("b".to_owned()),
        query_model: Some("m".to_owned()),
        ..AsksageUpdate::default()
    };
    c.save_asksage(&update).await.expect("ok");
    let add = "/api/model-endpoints/add";
    let discover = "/api/local-providers/discover";
    let mode = "/api/session-mode";
    let oauth = "/api/auth/oauth";
    let persona = "/api/asksage/persona";
    assert_eq!(
        seen(&s),
        [
            post(add, json!({ "id": "e" })),
            post(
                add,
                json!({ "id": "e", "confirmOrigin": "https://h", "confirmVaultRef": "" })
            ),
            post(discover, json!({ "baseUrl": "u" })),
            post(discover, json!({ "id": "i" })),
            post(mode, json!({ "mode": "search" })),
            post(mode, json!({ "mode": "cui", "id": "s1" })),
            post(oauth, json!({ "oauthId": "o" })),
            post(oauth, json!({ "oauthId": "o", "promptAnswer": "" })),
            post(persona, json!({ "id": "p" })),
            post(persona, json!({ "clear": true })),
            post("/api/asksage", json!({ "baseUrl": "b", "queryModel": "m" })),
        ]
    );
}

#[tokio::test]
async fn plain_writes_send_the_wire_names() {
    let (s, c) = engine(|_| Value::Null).await;
    c.set_result_window(ResultWindowSetting::Kb(8.0))
        .await
        .expect("ok");
    c.set_result_window(ResultWindowSetting::Omp)
        .await
        .expect("ok");
    c.set_per_call_model(PerCallModelSetting::Eval)
        .await
        .expect("ok");
    c.set_ui_mode(UiMode::Ask).await.expect("ok");
    c.account_add("p", "n", "k").await.expect("ok");
    c.account_rename("p", "a", "n").await.expect("ok");
    c.account_switch("p", "a").await.expect("ok");
    c.set_config("model", "v").await.expect("ok");
    c.local_provider_enable("i", false).await.expect("ok");
    c.local_provider_test("u").await.expect("ok");
    let mut provider = LocalProviderDef::new();
    provider.id = "lp".to_owned();
    provider.base_url = "u".to_owned();
    provider.models = vec![LocalModelDef::new("m")];
    c.local_provider_upsert(&provider).await.expect("ok");
    let bodies: Vec<Value> = seen(&s).into_iter().map(|r| r.2).collect();
    assert_eq!(
        bodies[..10],
        [
            json!({ "setting": 8.0 }),
            json!({ "setting": "omp" }),
            json!({ "setting": "eval" }),
            json!({ "uiMode": "ask" }),
            json!({ "providerId": "p", "name": "n", "key": "k" }),
            json!({ "providerId": "p", "accountId": "a", "name": "n" }),
            json!({ "providerId": "p", "accountId": "a" }),
            json!({ "configId": "model", "value": "v" }),
            json!({ "id": "i", "enabled": false }),
            json!({ "baseUrl": "u" }),
        ]
    );
    let sent = &bodies[10]["provider"];
    assert_eq!(sent["baseUrl"], "u");
    assert_eq!(sent["models"], json!([{ "id": "m" }]));
    assert_eq!(sent.get("vaultRef"), None);
}

#[tokio::test]
async fn null_data_takes_the_bridge_fallbacks() {
    let (_s, c) = engine(|_| Value::Null).await;
    assert_eq!(c.config().await.expect("ok"), fallback_config());
    assert_eq!(c.refresh_config().await.expect("ok"), fallback_config());
    assert_eq!(c.set_config("a", "b").await.expect("ok"), fallback_config());
    assert_eq!(c.chosen_model().await.expect("ok"), "");
    assert_eq!(c.last_model().await.expect("ok"), "");
    assert_eq!(c.market_auth_get().await.expect("ok"), None);
    assert_eq!(c.market_receipts().await.expect("ok"), None);
    assert!(!c.market_auth_clear().await.expect("ok"));
    assert!(matches!(
        c.local_providers_list().await,
        Err(ApiError::Refused(m)) if m == "local providers unavailable"
    ));
}

#[tokio::test]
async fn store_custody_reads_and_writes() {
    let (s, c) = engine(|p| match p {
        "/api/market/auth" => json!({ "view": null, "signedIn": true }),
        "/api/market/receipts" => json!({ "receipts": { "w1": 5 } }),
        "/api/market/auth/renew" => json!({ "status": "ok", "view":
            { "idToken": "secret-id", "expiresAt": 9, "renewable": true } }),
        _ => json!({}),
    })
    .await;
    assert_eq!(c.market_auth_get().await.expect("ok"), Some(None));
    let receipts = c.market_receipts().await.expect("ok").expect("receipts");
    assert_eq!(receipts.get("w1"), Some(&5.0));
    let mut record = TokenRecord::new("secret-id", 9.0);
    record.refresh_token = Some("secret-refresh".to_owned());
    assert!(!format!("{record:?}").contains("secret"));
    assert!(c.market_auth_put(&record).await.expect("ok"));
    let renewed = c
        .market_auth_renew("k", 1000)
        .await
        .expect("ok")
        .expect("reply");
    assert!(!format!("{renewed:?}").contains("secret"));
    let patch = ReceiptsPatch {
        set: None,
        drop: Some(vec!["w1".to_owned()]),
    };
    assert!(c.market_receipts_put(&patch).await.expect("ok"));
    let bodies: Vec<Value> = seen(&s).into_iter().skip(2).map(|r| r.2).collect();
    assert_eq!(
        bodies,
        [
            json!({ "record": { "idToken": "secret-id", "expiresAt": 9.0, "refreshToken": "secret-refresh" } }),
            json!({ "apiKey": "k", "skewMs": 1000 }),
            json!({ "drop": ["w1"] }),
        ]
    );
}

#[tokio::test]
async fn refusals_keep_or_drop_the_reason_like_the_bridge() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/market/auth" => Reply::Json(403, json!({ "ok": false, "error": "forbidden" })),
        "/api/local-providers" => Reply::Json(
            200,
            json!({ "ok": false, "error": "no", "data": { "errors": ["no"] } }),
        ),
        _ => Reply::Json(200, json!({ "ok": false, "error": "locked down" })),
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    assert!(matches!(
        c.oauth_login_accepted("g").await,
        Err(ApiError::Refused(m)) if m == "locked down"
    ));
    assert_eq!(c.oauth_login("g", None).await.expect("ok"), None);
    assert_eq!(c.account_remove("p", "a").await.expect("ok"), None);
    assert!(
        !c.market_auth_put(&TokenRecord::new("i", 1.0))
            .await
            .expect("ok")
    );
    let refused = c
        .local_provider_upsert(&LocalProviderDef::new())
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(refused.errors, Some(vec!["no".to_owned()]));
    assert_eq!(
        seen(&s)[0],
        post(
            "/api/auth/oauth",
            json!({ "oauthId": "g", "acceptRisk": true })
        )
    );
}

#[tokio::test]
async fn net_status_decodes_and_times_out() {
    let (_s, c) = engine(|_| {
        json!({ "state": "online", "target": "h", "lastMs": 3, "medianMs": null, "jitterMs": null,
            "loss": 0, "samples": 1, "stable": false, "lastOkAt": 1, "checkedAt": 1, "history": [3, null] })
    })
    .await;
    let view = c.net_status("m").await.expect("ok").expect("view");
    assert_eq!(view.history, [Some(3.0), None]);

    let s = Server::start(|_| Reply::HangHeaders).await;
    let c = Client::new(s.port, "t").expect("client");
    assert!(matches!(c.net_status("m").await, Err(ApiError::Timeout)));
}

#[tokio::test]
async fn read_shapes_decode() {
    let (_s, c) = engine(|p| match p {
        "/api/result-window" => json!({ "setting": "bogus", "model": "a/b", "contextTokens": null,
            "window": { "thresholdKb": 2, "headKb": 0.8, "tailKb": 0.8, "tailLines": 25 } }),
        "/api/accounts" => json!({ "openai": [ { "id": "key:legacy", "name": "n", "kind": "key",
            "active": true, "keyLast4": "abcd", "removable": true } ] }),
        "/api/auth" => json!({ "gateway": [], "others": [], "majors": [ { "id": "x", "name": "X",
            "env": "E", "oauthId": "x", "canOauth": true, "oauthActive": false, "keySet": true,
            "keyLast4": "abcd", "riskGated": true } ], "vault": { "custody": "keychain", "state": "ok" } }),
        "/api/modes" => json!({ "available": [ { "id": "plan", "name": "Plan", "description": null } ],
            "current": "plan" }),
        "/api/local-providers" => json!({}),
        _ => Value::Null,
    })
    .await;
    let window = c.result_window().await.expect("ok").expect("view");
    assert_eq!(window.setting, ResultWindowSetting::Auto);
    let accounts = c.accounts().await.expect("ok").expect("snapshot");
    assert_eq!(accounts["openai"][0].key_last4.as_deref(), Some("abcd"));
    let auth = c.auth().await.expect("ok").expect("auth");
    assert!(auth.majors[0].risk_gated);
    let modes = c.modes().await.expect("ok").expect("modes");
    assert_eq!(modes.ui, None);
    assert_eq!(c.local_providers_list().await.expect("ok"), []);
}

#[tokio::test]
async fn a_config_option_without_a_category_keeps_the_live_list() {
    let (_s, c) = engine(|_| json!([{ "id": "model", "name": "Model", "type": "select", "options": [{ "value": "v" }] }])).await;
    let live = c.config().await.expect("decoded");
    assert_eq!((live.len(), live[0].category.as_str()), (1, ""));
}

#[tokio::test]
async fn an_unknown_composer_mode_is_never_sent() {
    let (s, c) = engine(|_| Value::Null).await;
    assert!(matches!(
        c.set_ui_mode(UiMode::Unknown).await,
        Err(ApiError::Decode(_))
    ));
    assert_eq!(s.paths(), [""; 0]);
}
