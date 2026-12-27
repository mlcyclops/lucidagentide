// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `skills` route family against the in-process fake engine.

#[expect(dead_code, reason = "shared fake engine; this file uses a subset")]
mod support;

use lucid_api::Client;
use lucid_api::skills::{
    EgressPostureUpdate, PluginActionView, PluginGate, PluginInstallView, PluginStartView,
    SkillActivationSource, SkillRoot, SkillView, TrustLabel, WhitelistEntryPatch, WhitelistKind,
};
use serde_json::{Value, json};
use support::{Reply, Server};

fn client(server: &Server) -> Client {
    Client::new(server.port, "test-token").expect("client")
}

#[tokio::test]
async fn skills_list_decodes_roots_and_unknown_trust_labels() {
    let server = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": [{
                "name": "a", "description": "d", "source": "s", "root": "plugin",
                "trust": "weird", "invocation": "/a", "removable": false, "scanned": null
            }] }),
        )
    })
    .await;
    let rows: Vec<SkillView> = client(&server).skills().await.expect("ok").expect("data");
    assert_eq!(rows[0].root, SkillRoot::Plugin);
    assert_eq!(rows[0].trust, TrustLabel::Unknown);
}

#[tokio::test]
async fn whitelist_list_falls_back_to_empty_without_data() {
    let server = Server::start(|_| Reply::Json(200, json!({ "ok": true }))).await;
    let rows = client(&server).whitelist_list().await.expect("ok");
    assert_eq!(rows.len(), 0);
}

#[tokio::test]
async fn whitelist_posture_fallback_is_permissive_and_unmanaged() {
    let server = Server::start(|_| Reply::Json(200, json!({ "ok": true }))).await;
    let p = client(&server).whitelist_posture().await.expect("ok");
    assert!(p.allow_all && p.allow_web_search && !p.managed_locked);
}

#[tokio::test]
async fn whitelist_patch_sends_explicit_null_and_omits_absent_fields() {
    let server = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    let mut patch = WhitelistEntryPatch::default();
    patch.id = Some("wl_1".into());
    patch.kind = Some(WhitelistKind::Domain);
    patch.project = Some(None);
    client(&server).whitelist_upsert(&patch).await.expect("ok");
    let body = &server.bodies("/api/whitelist")[0];
    assert_eq!(body["project"], Value::Null);
    assert_eq!(body["kind"], "domain");
    assert!(body.get("pattern").is_none());
    assert!(body.get("callBudget").is_none());
}

#[tokio::test]
async fn posture_update_sends_only_set_toggles() {
    let server = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    let mut update = EgressPostureUpdate::default();
    update.allow_all = Some(false);
    client(&server)
        .set_whitelist_posture(&update)
        .await
        .expect("ok");
    assert_eq!(
        server.bodies("/api/whitelist/posture")[0],
        json!({ "allowAll": false })
    );
}

#[tokio::test]
async fn plugin_install_refusal_carries_gate_and_reason() {
    let server = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "gate": "signature", "reason": "bad sig", "logPath": "/tmp/l" } }),
        )
    })
    .await;
    let r = client(&server)
        .plugins_install_offered("addon")
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(
        r,
        PluginInstallView::Refused {
            gate: PluginGate::Signature,
            reason: "bad sig".into(),
            log_path: Some("/tmp/l".into()),
        }
    );
}

#[tokio::test]
async fn plugin_install_ok_without_id_is_a_decode_error() {
    let server = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": true, "version": "1" } }),
        )
    })
    .await;
    assert!(
        client(&server)
            .plugins_install_offered("addon")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn plugin_start_and_stop_decode_their_results() {
    let server = Server::start(|seen| match seen.path.as_str() {
        "/api/plugins/start" => Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": true, "url": "http://127.0.0.1:9/" } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "error": "not running" } }),
        ),
    })
    .await;
    let c = client(&server);
    assert_eq!(
        c.plugins_start("p").await.expect("ok").expect("data"),
        PluginStartView::Started {
            url: "http://127.0.0.1:9/".into()
        }
    );
    assert_eq!(
        c.plugins_stop("p").await.expect("ok").expect("data"),
        PluginActionView::Failed {
            error: "not running".into()
        }
    );
}

#[tokio::test]
async fn uninstall_sends_keep_data_as_given() {
    let server =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "ok": true } }))).await;
    client(&server)
        .plugins_uninstall("p", false)
        .await
        .expect("ok");
    assert_eq!(
        server.bodies("/api/plugins/uninstall")[0]["keepData"],
        false
    );
}

#[tokio::test]
async fn license_id_is_percent_encoded_like_encode_uri_component() {
    let server =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "ok": false } }))).await;
    client(&server).plugins_license("a b&c").await.expect("ok");
    assert_eq!(
        server.paths(),
        vec!["/api/plugins/license?id=a%20b%26c".to_string()]
    );
}

#[tokio::test]
async fn restore_without_id_sends_empty_body() {
    let server = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "items": [], "needsRestore": [], "repairs": [] } }),
        )
    })
    .await;
    client(&server).plugins_restore(None).await.expect("ok");
    assert_eq!(server.bodies("/api/plugins/restore")[0], json!({}));
}

#[tokio::test]
async fn activation_source_and_studio_window_wire_strings() {
    let server = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": {} }))).await;
    let c = client(&server);
    c.skill_activated("/x", "x", SkillActivationSource::Task)
        .await
        .expect("ok");
    c.clear_active_skill().await.expect("ok");
    assert_eq!(server.bodies("/api/skill/activated")[0]["source"], "task");
    assert_eq!(server.bodies("/api/skill")[0], json!({ "clear": true }));
}

#[tokio::test]
async fn save_native_skill_overrides_blocks_on_refusal_and_keeps_the_engine_words() {
    let s = Server::start(|r| {
        if r.body["overrides"]["bad"] == true {
            Reply::Json(400, json!({ "ok": false, "error": "unknown skill bad" }))
        } else if r.body["overrides"]["quiet"] == true {
            Reply::Json(500, json!({ "ok": true }))
        } else {
            Reply::Json(200, json!({ "ok": true }))
        }
    })
    .await;
    let c = client(&s);
    let one = |k: &str| std::collections::BTreeMap::from([(k.to_owned(), true)]);
    c.save_native_skill_overrides(&one("good"))
        .await
        .expect("saved");
    assert_eq!(
        s.bodies("/api/skills")[0],
        json!({ "overrides": { "good": true } })
    );
    let e = c
        .save_native_skill_overrides(&one("bad"))
        .await
        .expect_err("refused");
    assert_eq!(e.to_string(), "unknown skill bad");
    let e = c
        .save_native_skill_overrides(&one("quiet"))
        .await
        .expect_err("non-2xx");
    assert_eq!(e.to_string(), "Could not save native skill settings");
}
