// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The knowledge family against an in-process fake engine.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test binary uses part of the shared fake engine"
)]
mod support;

use lucid_api::knowledge::*;
use lucid_api::{ApiError, Client};
use serde_json::{Value, json};
use support::{Reply, Server};

const TOKEN: &str = "test-token";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn kb_graph_and_page_encode_query_and_omit_kg_id_when_none() {
    let s = Server::start(|r| {
        if r.path.starts_with("/api/kb/page") {
            Reply::Json(200, json!({ "ok": true, "data": {
                "page_id": "p 1", "kind": "concept", "slug": "s", "title": "T", "body_md": "b",
                "trust_label": "trusted", "classification": "u", "created_at": "c", "updated_at": "u", "extra": 1 } }))
        } else {
            Reply::Json(200, json!({ "ok": true, "data": {
                "kgId": "k", "pages": [], "links": [{ "link_id": "l", "from_page_id": "a", "to_page_id": "b", "relation": "r" }],
                "totalPages": 3, "totalLinks": 1 } }))
        }
    })
    .await;
    let c = client(&s);
    let g = c.kb_graph(None).await.expect("answered").expect("data");
    assert_eq!(
        (g.kg_id.as_str(), g.total_pages, g.links.len()),
        ("k", 3, 1)
    );
    c.kb_graph(Some("a b/é")).await.expect("answered");
    let p = c
        .kb_page("k&1", "p 1")
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(p.page_id, "p 1");
    assert_eq!(
        s.paths(),
        [
            "/api/kb/graph",
            "/api/kb/graph?kgId=a%20b%2F%C3%A9",
            "/api/kb/page?kgId=k%261&pageId=p%201",
        ]
    );
}

#[tokio::test]
async fn kb_graph_refusal_reads_as_none() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "Unknown knowledge graph.", "data": null }),
        )
    })
    .await;
    assert_eq!(
        client(&s).kb_graph(Some("x")).await.expect("answered"),
        None
    );
}

#[tokio::test]
async fn kb_counts_keeps_only_numbers_and_needs_an_object() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/kb/counts" => Reply::Json(
            200,
            json!({ "ok": true, "data": { "pages": { "a": 3, "b": "7", "c": null, "d": 1.5 } } }),
        ),
        _ => Reply::Json(200, json!({ "ok": true, "data": { "pages": 5 } })),
    })
    .await;
    let c = client(&s);
    let got = c.kb_counts().await.expect("answered").expect("counts");
    assert_eq!(
        got.into_iter().collect::<Vec<_>>(),
        [("a".to_owned(), 3.0), ("d".to_owned(), 1.5)]
    );
    assert_eq!(s.paths(), ["/api/kb/counts"]);

    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "pages": 5 } }))).await;
    assert_eq!(client(&s).kb_counts().await.expect("answered"), None);
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": {} }))).await;
    assert_eq!(client(&s).kb_counts().await.expect("answered"), None);
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "pages": {} } }))).await;
    assert_eq!(
        client(&s)
            .kb_counts()
            .await
            .expect("answered")
            .map(|m| m.len()),
        Some(0)
    );
}

#[tokio::test]
async fn kb_ingest_status_query_and_cancel_body() {
    let s = Server::start(|r| {
        if r.path.starts_with("/api/kb/ingest-batch/status") {
            Reply::Json(200, json!({ "ok": true, "data": {
                "jobId": "j1", "state": "done", "kgId": "k", "kgName": "K", "documents": 2, "totalDocuments": 2,
                "pagesCompiled": 4, "pagesQuarantined": 0, "documentsQuarantined": 0, "errored": 0,
                "startedAt": 1, "updatedAt": 2, "result": { "kind": "obsidian", "vendor": null, "links": 3 } } }))
        } else {
            Reply::Json(200, json!({ "ok": true, "data": { "ok": false } }))
        }
    })
    .await;
    let c = client(&s);
    let j = c
        .kb_ingest_status(Some("j 1"))
        .await
        .expect("answered")
        .expect("job");
    assert_eq!(j.state, KbIngestJobState::Done);
    let r = j.result.expect("result");
    assert_eq!(
        (r.kind, r.vendor, r.links),
        (Some(KbSourceKind::Obsidian), None, Some(3))
    );
    c.kb_ingest_status(None).await.expect("answered");
    c.kb_ingest_status(Some("")).await.expect("answered");
    assert_eq!(
        s.paths()[..3],
        [
            "/api/kb/ingest-batch/status?jobId=j%201",
            "/api/kb/ingest-batch/status",
            "/api/kb/ingest-batch/status",
        ]
    );
    let none = c
        .kb_ingest_cancel(None)
        .await
        .expect("answered")
        .expect("data");
    assert!(!none.ok);
    c.kb_ingest_cancel(Some("j1")).await.expect("answered");
    assert_eq!(
        s.bodies("/api/kb/ingest-batch/cancel"),
        [json!({}), json!({ "jobId": "j1" })]
    );
}

#[tokio::test]
async fn kb_ingest_batch_and_pack_export_send_only_set_fields() {
    let s = Server::start(|req| match req.path.as_str() {
        "/api/kb/ingest-batch" => Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": true, "jobId": "j", "kgId": "k", "kgName": "N" } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "error": "kgId and dest are required" } }),
        ),
    })
    .await;
    let c = client(&s);
    let mut batch = KbIngestBatchInput::new("/notes");
    let started = c
        .kb_ingest_batch(&batch)
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(started.job_id.as_deref(), Some("j"));
    batch.name = Some("Mine".to_owned());
    c.kb_ingest_batch(&batch).await.expect("answered");
    assert_eq!(
        s.bodies("/api/kb/ingest-batch"),
        [
            json!({ "path": "/notes" }),
            json!({ "path": "/notes", "name": "Mine" })
        ]
    );
    let mut export = KbPackExportInput::new("k", "/out");
    export.author = Some("me".to_owned());
    let r = c
        .kb_pack_export(&export)
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("kgId and dest are required"))
    );
    assert_eq!(
        s.bodies("/api/kb/pack/export"),
        [json!({ "kgId": "k", "dest": "/out", "author": "me" })]
    );
}

#[tokio::test]
async fn kb_create_keeps_the_list_with_a_validation_error() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "kgs": [{ "kg_id": "k", "name": "K", "read_only": false, "source_kind": "manual", "provenance": "x" }],
            "activeId": null, "error": "Name taken." } }))
    })
    .await;
    let l = client(&s)
        .kb_create("K")
        .await
        .expect("answered")
        .expect("list");
    assert_eq!(
        (l.kgs.len(), l.active_id, l.error.as_deref()),
        (1, None, Some("Name taken."))
    );
    assert_eq!(s.bodies("/api/kb/create"), [json!({ "name": "K" })]);
}

#[tokio::test]
async fn kb_retrieve_sends_mode_and_reads_unknown_store() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "mode": "hybrid", "wrapped": "w", "items": [
            { "store": "graph", "citation": "c", "title": "t", "text": "x", "score": 0.5, "trustLabel": "u" } ] } }))
    })
    .await;
    let r = client(&s)
        .kb_retrieve("q", KbRetrieveMode::Compiled)
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(
        (r.mode, r.items[0].store),
        (KbRetrieveMode::Hybrid, KbItemStore::Unknown)
    );
    assert_eq!(
        s.bodies("/api/kb/retrieve"),
        [json!({ "query": "q", "mode": "compiled" })]
    );
}

#[tokio::test]
async fn code_graph_sends_the_level_in_the_query_and_decodes_the_view() {
    let s = Server::start(|seen| {
        assert_eq!(seen.method, "GET");
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "level": "symbol", "ingested": true, "root": "/w", "fileCount": 2,
                "symbolCount": 3, "edgeCount": 1, "updatedAt": 5, "extra": 1,
                "nodes": [{ "id": "a", "name": "f", "kind": "function", "trust": "trusted", "count": 1 }],
                "edges": [{ "from": "a", "to": "b", "relation": "calls" }] } }),
        )
    })
    .await;
    let g = client(&s)
        .code_graph(CodeGraphLevel::Symbol)
        .await
        .expect("graph")
        .expect("data");
    assert_eq!(s.paths(), ["/api/codegraph?level=symbol"]);
    assert_eq!(g.level, CodeGraphLevel::Symbol);
    assert_eq!(
        (g.symbol_count, g.nodes.len(), g.edges[0].relation.as_str()),
        (3, 1, "calls")
    );
}

#[tokio::test]
async fn code_graph_ingest_posts_the_level() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    assert_eq!(
        client(&s)
            .code_graph_ingest(CodeGraphLevel::File)
            .await
            .expect("ingest"),
        None
    );
    assert_eq!(s.bodies("/api/codegraph"), [json!({ "level": "file" })]);
}

#[tokio::test]
async fn buddy_suggest_omits_unset_fields_and_keeps_a_refusal_reply() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "bad", "data": { "ok": false, "error": "bad", "doing": "", "ideas": [], "withheld": false } }),
        )
    })
    .await;
    let r = client(&s)
        .buddy_suggest(&BuddyRequest::new(BuddySurface::Main))
        .await
        .expect("buddy")
        .expect("data");
    assert_eq!(
        s.bodies("/api/buddy/suggest"),
        [json!({ "surface": "main" })]
    );
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("bad"));
}

#[tokio::test]
async fn agent_talk_falls_back_to_the_no_answer_reply_without_data() {
    let s = Server::start(|_| Reply::Json(500, json!({ "ok": false }))).await;
    let mut target = TalkTarget::new(TalkTargetKind::Lane, "Builder");
    target.lane_id = Some("l1".to_owned());
    let mut req = TalkRequest::new("what now?", target);
    req.history.push(TalkTurn::new(TalkRole::User, "hi"));
    let r = client(&s).agent_talk(&req).await.expect("talk");
    assert_eq!(r, TalkReply::no_answer());
    assert_eq!(
        s.bodies("/api/agent-talk"),
        [
            json!({ "text": "what now?", "history": [{ "role": "user", "text": "hi" }],
            "target": { "kind": "lane", "name": "Builder", "laneId": "l1" } })
        ]
    );
}

#[tokio::test]
async fn agent_talk_decodes_actions() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": true, "reply": "on it", "actionsDropped": 1, "withheld": false,
                "actions": [{ "id": "x", "kind": "prompt_lane", "label": "Send", "why": "w", "risk": "write",
                    "params": { "laneId": "l1", "text": "go" } }] } }),
        )
    })
    .await;
    let r = client(&s)
        .agent_talk(&TalkRequest::new(
            "q",
            TalkTarget::new(TalkTargetKind::Main, "Main"),
        ))
        .await
        .expect("talk");
    assert_eq!((r.reply.as_deref(), r.actions_dropped), (Some("on it"), 1));
    assert_eq!(r.actions[0].params["laneId"], "l1");
}

#[tokio::test]
async fn worlds_list_is_empty_without_worlds() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": {} }))).await;
    assert_eq!(client(&s).worlds_list().await.expect("list"), Vec::new());
}

#[tokio::test]
async fn world_import_sends_bytes_and_the_encoded_filename() {
    let s = Server::start(|seen| {
        assert_eq!(seen.headers.get("x-lucid-filename").map(String::as_str), Some("my%20world.zip"));
        assert_eq!(seen.headers.get("content-type").map(String::as_str), Some("application/json"));
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "world": { "id": "world-x", "version": "1.0.0", "name": "X",
                "module": "/worlds/world-x/1.0.0/world.js", "apiVersion": 1, "installedAt": "2026-01-01" } } }),
        )
    })
    .await;
    let r = client(&s)
        .world_import(b"PK\x03\x04".to_vec(), "my world.zip")
        .await
        .expect("import");
    assert!(r.ok);
    assert_eq!(r.world.expect("world").id, "world-x");
    assert_eq!(s.paths(), ["/api/worlds/import"]);
}

#[tokio::test]
async fn world_import_words_a_reasonless_refusal_with_the_status() {
    let s = Server::start(|_| Reply::Json(413, json!({ "ok": false }))).await;
    let r = client(&s)
        .world_import(vec![1, 2], "w.zip")
        .await
        .expect("import");
    assert_eq!(
        (r.ok, r.error.as_deref()),
        (false, Some("the engine answered 413"))
    );
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "not signed" }))).await;
    let r = client(&s)
        .world_import(vec![1], "w.zip")
        .await
        .expect("import");
    assert_eq!(r.error.as_deref(), Some("not signed"));
}

#[test]
fn world_export_url_encodes_and_adds_the_token_only_when_set() {
    assert_eq!(
        world_export_url("world x/1", ""),
        "/api/worlds/export?id=world%20x%2F1"
    );
    assert_eq!(
        world_export_url("w", "a+b&c"),
        "/api/worlds/export?id=w&t=a%2Bb%26c"
    );
}

#[tokio::test]
async fn world_uninstall_reads_the_inner_ok() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": false, "error": "that world is not installed" } }),
        )
    })
    .await;
    assert!(
        !client(&s)
            .world_uninstall("world-x")
            .await
            .expect("uninstall")
    );
    assert_eq!(
        s.bodies("/api/worlds/uninstall"),
        [json!({ "id": "world-x" })]
    );
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "ok": true } }))).await;
    assert!(
        client(&s)
            .world_uninstall("world-x")
            .await
            .expect("uninstall")
    );
}

#[tokio::test]
async fn world_update_notices_drop_non_strings_and_read_missing_as_none() {
    let s = Server::start(|seen| {
        if seen.method == "POST" {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "announced": ["a@1", 3, "b@2"] } }),
            )
        } else {
            Reply::Json(200, json!({ "ok": true, "data": { "announced": "nope" } }))
        }
    })
    .await;
    let c = client(&s);
    assert_eq!(c.world_update_notices().await.expect("get"), None);
    assert_eq!(
        c.set_world_update_notices(&["a@1".to_owned()])
            .await
            .expect("set"),
        Some(vec!["a@1".to_owned(), "b@2".to_owned()])
    );
    assert_eq!(
        s.bodies("/api/worlds/update-notices"),
        [json!(null), json!({ "announced": ["a@1"] })]
    );
}

fn asset_json() -> Value {
    json!({ "id": "0123456789abcdef01234567.png", "kind": "image", "name": "a b.png", "mime": "image/png", "bytes": 3, "createdAt": "2026-12-21T00:00:00Z", "origin": "painted", "extra": 1 })
}

#[tokio::test]
async fn kgw_draft_leaves_out_unset_fields_and_refine_sends_the_draft_back() {
    let draft = json!({ "kgId": "kg1", "kgName": "World", "goal": "g", "pages": [{ "slug": "s", "kind": "concept", "title": "T", "body_md": "b" }],
        "links": [{ "from": "s", "to": "p9", "relation": "uses" }], "questions": [], "withheld": [] });
    let d2 = draft.clone();
    let s = Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": d2 }))).await;
    let c = client(&s);
    let got = c.kgw_draft(None, "g", None).await.expect("draft");
    assert_eq!(got.kg_id, "kg1");
    assert_eq!(got.pages[0].kind, DraftPageKind::Concept);
    c.kgw_refine(Some("kg1"), &got, "more")
        .await
        .expect("refined");
    assert_eq!(s.bodies("/api/kgw/draft")[0], json!({ "goal": "g" }));
    assert_eq!(
        s.bodies("/api/kgw/draft/refine")[0],
        json!({ "kgId": "kg1", "draft": draft, "instruction": "more" })
    );
}

#[tokio::test]
async fn kgw_commit_refusal_keeps_the_engine_words() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "That draft could not be read. Start it again.", "data": null }))).await;
    let c = client(&s);
    let draft: KgDraft = serde_json::from_value(json!({ "kgId": "k", "kgName": "n", "goal": "", "pages": [], "links": [], "questions": [], "withheld": [] })).expect("draft");
    let err = c.kgw_commit(None, &draft).await.expect_err("refused");
    assert!(
        matches!(err, ApiError::Refused(ref e) if e == "That draft could not be read. Start it again.")
    );
    assert_eq!(
        s.bodies("/api/kgw/draft/commit")[0],
        json!({ "draft": { "kgId": "k", "kgName": "n", "goal": "", "pages": [], "links": [], "questions": [], "withheld": [] } })
    );
}

#[tokio::test]
async fn kgw_commit_view_reads_page_ids() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "pageIds": { "s": "p1" }, "links": 2, "quarantined": ["q"], "kgId": "k", "kgName": "n" } }))).await;
    let draft: KgDraft = serde_json::from_value(json!({ "kgId": "k", "kgName": "n", "goal": "", "pages": [], "links": [], "questions": [], "withheld": [] })).expect("draft");
    let v = client(&s)
        .kgw_commit(Some("k"), &draft)
        .await
        .expect("committed");
    assert_eq!(v.page_ids.get("s").map(String::as_str), Some("p1"));
    assert_eq!(v.links, 2);
}

#[tokio::test]
async fn kgw_asset_upload_sends_kind_encoded_name_and_origin_headers_and_unwraps_the_asset() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "asset": asset_json() } }),
        )
    })
    .await;
    let c = client(&s);
    let got = c
        .kgw_asset_upload(
            b"{}".to_vec(),
            KgwAssetKind::Image,
            "a b/é.png",
            Some(KgwUploadOrigin::Painted),
        )
        .await
        .expect("stored");
    assert_eq!(got.kind, KgwAssetKind::Image);
    assert_eq!(got.origin, Some(KgwAssetOrigin::Painted));
    c.kgw_asset_upload(b"{}".to_vec(), KgwAssetKind::Audio, "x", None)
        .await
        .expect("stored");
    let seen = s.seen.lock().expect("log").clone();
    assert!(
        seen.iter()
            .all(|r| r.allowed && r.path == "/api/kgw/asset" && r.method == "POST")
    );
    assert_eq!(
        seen[0].headers.get("x-kgw-kind").map(String::as_str),
        Some("image")
    );
    assert_eq!(
        seen[0].headers.get("x-lucid-filename").map(String::as_str),
        Some("a%20b%2F%C3%A9.png")
    );
    assert_eq!(
        seen[0].headers.get("x-kgw-origin").map(String::as_str),
        Some("painted")
    );
    assert_eq!(seen[0].body, json!({}));
    assert_eq!(
        seen[1].headers.get("x-kgw-kind").map(String::as_str),
        Some("audio")
    );
    assert!(!seen[1].headers.contains_key("x-kgw-origin"));
}

#[tokio::test]
async fn kgw_assets_filters_by_kind_and_reads_a_missing_list_as_empty() {
    let s = Server::start(|r| {
        if r.path.contains("kind=") {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "assets": [asset_json()] } }),
            )
        } else {
            Reply::Json(200, json!({ "ok": true, "data": { "assets": "nope" } }))
        }
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.kgw_assets(Some(KgwAssetKind::Audio))
            .await
            .expect("listed")
            .len(),
        1
    );
    assert_eq!(c.kgw_assets(None).await.expect("listed"), Vec::new());
    assert_eq!(
        s.paths(),
        vec![
            "/api/kgw/assets?kind=audio".to_owned(),
            "/api/kgw/assets".to_owned()
        ]
    );
}

#[test]
fn kgw_asset_url_encodes_id_and_adds_the_token_only_when_set() {
    assert_eq!(
        kgw_asset_url("a b&c.png", ""),
        "/api/kgw/asset?id=a%20b%26c.png"
    );
    assert_eq!(
        kgw_asset_url("x.png", "t+/k"),
        "/api/kgw/asset?id=x.png&t=t%2B%2Fk"
    );
    assert_eq!(
        kgw_asset_url("(ok)!*~'", "z"),
        "/api/kgw/asset?id=(ok)!*~'&t=z"
    );
}

#[tokio::test]
async fn kgw_asset_remove_and_music_post_their_bodies() {
    let s = Server::start(|r| {
        if r.path == "/api/kgw/music" {
            Reply::Json(200, json!({ "ok": true, "data": { "asset": asset_json() } }))
        } else {
            Reply::Json(200, json!({ "ok": false, "error": "That image or song is not in the world.", "data": null }))
        }
    })
    .await;
    let c = client(&s);
    let err = c.kgw_asset_remove("gone.png").await.expect_err("refused");
    assert!(
        matches!(err, ApiError::Refused(ref e) if e == "That image or song is not in the world.")
    );
    assert_eq!(
        c.kgw_music("calm", 30.0, Toggle::On)
            .await
            .expect("composed")
            .id,
        "0123456789abcdef01234567.png"
    );
    assert_eq!(
        s.bodies("/api/kgw/asset/remove")[0],
        json!({ "id": "gone.png" })
    );
    assert_eq!(
        s.bodies("/api/kgw/music")[0],
        json!({ "prompt": "calm", "seconds": 30.0, "instrumental": true })
    );
}

#[tokio::test]
async fn kgw_chat_file_sends_the_encoded_name_and_an_ok_without_data_is_no_answer() {
    let s = Server::start(|r| {
        if r.headers.get("x-lucid-filename").map(String::as_str) == Some("chat%20export.zip") {
            Reply::Json(200, json!({ "ok": true, "data": { "path": "/tmp/x.zip" } }))
        } else {
            Reply::Json(200, json!({ "ok": true, "data": null }))
        }
    })
    .await;
    let c = client(&s);
    assert_eq!(
        c.kgw_chat_file(b"{}".to_vec(), "chat export.zip")
            .await
            .expect("saved")
            .path,
        "/tmp/x.zip"
    );
    let err = c
        .kgw_chat_file(b"{}".to_vec(), "other.zip")
        .await
        .expect_err("no answer");
    assert!(
        matches!(err, ApiError::Refused(ref e) if e == "The engine did not answer. Try again in a moment.")
    );
    assert!(
        s.seen
            .lock()
            .expect("log")
            .iter()
            .all(|r| r.allowed && r.path == "/api/kgw/chat-file")
    );
}

#[tokio::test]
async fn kgw_system_reads_mem_free_mb_and_an_unknown_level() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "level": "melting", "cpuBusyPct": null, "memFreeMB": 512 } }))).await;
    let v = client(&s)
        .kgw_system()
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(v.level, SystemLevel::Unknown);
    assert_eq!(v.cpu_busy_pct, None);
    assert!((v.mem_free_mb - 512.0).abs() < f64::EPSILON);
}

#[tokio::test]
async fn kgw_groom_start_sends_the_tagged_source_and_returns_the_job() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "jobId": "g1" } }))).await;
    let req = KgwGroomStart {
        source: KgwGroomSource::Kg { kg_id: "k2".into() },
        kg_id: "k1".into(),
        depth: KgwGroomDepth::Deep,
        reason: KgwGroomReason::Rod,
    };
    let r = client(&s).kgw_groom_start(&req).await.expect("answered");
    assert_eq!(
        r,
        KgwGroomStarted::Started {
            job_id: "g1".into()
        }
    );
    assert_eq!(
        s.bodies("/api/kgw/groom"),
        vec![
            json!({ "source": { "kind": "kg", "kgId": "k2" }, "kgId": "k1", "depth": "deep", "reason": "rod" })
        ]
    );
}

#[tokio::test]
async fn kgw_groom_start_refusal_is_a_value() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "Lucid is already grooming.", "data": null }),
        )
    })
    .await;
    let req = KgwGroomStart {
        source: KgwGroomSource::Folder { path: "/d".into() },
        kg_id: "k1".into(),
        depth: KgwGroomDepth::Standard,
        reason: KgwGroomReason::Manual,
    };
    let r = client(&s).kgw_groom_start(&req).await.expect("answered");
    assert_eq!(
        r,
        KgwGroomStarted::Error("Lucid is already grooming.".into())
    );
    assert_eq!(
        s.bodies("/api/kgw/groom")[0]["source"],
        json!({ "kind": "folder", "path": "/d" })
    );
}

#[tokio::test]
async fn kgw_groom_status_encodes_the_job_and_decodes_the_view() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "jobId": "a b/c", "state": "running", "phase": "thinking", "docs": 3, "total": 40,
            "found": { "links": 1, "facts": 2, "pages": 0 }, "withheld": 1,
            "startedAt": 1_700_000_000_000_u64, "etaSec": null, "error": null, "extra": 1
        } }),
        )
    })
    .await;
    let v = client(&s)
        .kgw_groom_status("a b/c")
        .await
        .expect("answered")
        .expect("view");
    assert_eq!(
        s.paths(),
        vec!["/api/kgw/groom/status?job=a%20b%2Fc".to_owned()]
    );
    assert_eq!(
        (v.state, v.phase, v.docs, v.found.facts),
        (KgwGroomState::Running, KgwGroomPhase::Thinking, 3, 2)
    );
    assert_eq!((v.eta_sec, v.error), (None, None));
}

#[tokio::test]
async fn kgw_groom_cancel_is_true_only_on_data_ok_true() {
    let s = Server::start(|seen| {
        let ok = seen.body["jobId"] == "g1";
        Reply::Json(200, json!({ "ok": true, "data": { "ok": ok } }))
    })
    .await;
    let c = client(&s);
    assert!(c.kgw_groom_cancel("g1").await.expect("answered"));
    assert!(!c.kgw_groom_cancel("g2").await.expect("answered"));
    assert_eq!(
        s.bodies("/api/kgw/groom/cancel"),
        vec![json!({ "jobId": "g1" }), json!({ "jobId": "g2" })]
    );
    let n = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    assert!(!client(&n).kgw_groom_cancel("g1").await.expect("answered"));
}

#[tokio::test]
async fn kgw_groom_result_decodes_the_proposals() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "jobId": "g1", "kgId": "k1", "kgName": "Mine", "source": "folder /d",
            "links": [{ "id": "l1", "from": { "id": "p1", "title": "A" }, "to": { "id": "p2", "title": "B" },
                        "relation": "uses", "why": "w", "cite": "c" }],
            "facts": [{ "id": "f1", "statement": "s", "why": "w", "cite": "c" }],
            "pages": [{ "id": "n1", "title": "T", "summary": "S", "why": "w", "cite": "c", "links": ["p1"] }],
            "withheld": 2
        } }))
    })
    .await;
    let p = client(&s)
        .kgw_groom_result("g1")
        .await
        .expect("answered")
        .expect("proposals");
    assert_eq!(s.paths(), vec!["/api/kgw/groom/result?job=g1".to_owned()]);
    assert_eq!(
        (
            p.kg_name.as_str(),
            p.links[0].to.title.as_str(),
            p.pages[0].links.len(),
            p.withheld
        ),
        ("Mine", "B", 1, 2)
    );
}

#[tokio::test]
async fn kgw_groom_commit_returns_counts_or_the_refusal() {
    let s = Server::start(|seen| {
        if seen.body["jobId"] == "g1" {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "links": 1, "facts": 0, "pages": 2 } }),
            )
        } else {
            Reply::Json(
                200,
                json!({ "ok": false, "error": "Those finds are gone.", "data": null }),
            )
        }
    })
    .await;
    let c = client(&s);
    let accept = vec!["l1".to_owned(), "n1".to_owned()];
    match c.kgw_groom_commit("g1", &accept).await.expect("answered") {
        KgwGroomCommitted::Committed(v) => assert_eq!((v.links, v.facts, v.pages), (1, 0, 2)),
        other => panic!("expected counts, got {other:?}"),
    }
    assert_eq!(
        c.kgw_groom_commit("g9", &[]).await.expect("answered"),
        KgwGroomCommitted::Error("Those finds are gone.".into())
    );
    assert_eq!(
        s.bodies("/api/kgw/groom/commit"),
        vec![
            json!({ "jobId": "g1", "accept": ["l1", "n1"] }),
            json!({ "jobId": "g9", "accept": [] })
        ]
    );
}

#[tokio::test]
async fn kb_page_reads_the_raw_duckdb_timestamp() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "page_id": "p", "kind": "concept", "slug": "s", "title": "T", "body_md": "b",
            "trust_label": "trusted", "classification": "u",
            "created_at": { "micros": 1_797_888_427_327_827_i64 }, "updated_at": { "micros": 0 } } }))
    })
    .await;
    let p = client(&s)
        .kb_page("k", "p")
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(p.created_at, "2026-12-21T21:27:07.327Z");
    assert_eq!(p.updated_at, "1970-01-01T00:00:00.000Z");
}
