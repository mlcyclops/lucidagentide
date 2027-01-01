// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The creator family against the in-process fake engine: request paths and bodies, status handling, refusals, decoding.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "shared fake engine; each test binary uses part of it"
)]
mod support;

use lucid_api::creator::*;
use lucid_api::{ApiError, Client};
use serde_json::{Value, json};
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn g1_image_models_and_edit() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/image/models" => Reply::Json(200, json!({ "ok": true, "data": { "options": [{ "id": "m", "label": "M", "provider": "openai", "why": "w", "recommended": true, "extra": 1 }], "blocked": "CUI" } })),
        _ => Reply::Json(200, json!({ "ok": true, "data": { "ok": false, "error": "no key" } })),
    })
    .await;
    let c = client(&s);
    let m = c.image_models().await.expect("answered").expect("data");
    assert_eq!(m.options[0].id, "m");
    assert_eq!(m.blocked.as_deref(), Some("CUI"));
    let req = ImageEditRequest {
        model_id: "m".into(),
        prompt: "p".into(),
        image: ImageEditInput {
            data: "AA==".into(),
            mime_type: "image/png".into(),
        },
    };
    let v = c.image_edit(&req).await.expect("answered").expect("data");
    assert!(matches!(v, ImageEditView::Failed { ref error, .. } if error == "no key"));
    assert_eq!(
        s.bodies("/api/image/edit")[0],
        json!({ "modelId": "m", "prompt": "p", "image": { "data": "AA==", "mimeType": "image/png" } })
    );
}

#[tokio::test]
async fn g1_save_edited_image_as_encodes_path_and_reads_refusal_text() {
    let s = Server::start(|_| Reply::Json(404, json!("gone"))).await;
    let c = client(&s);
    let e = c
        .save_edited_image_as("a b/c&d.png")
        .await
        .expect_err("404");
    assert!(matches!(e, ApiError::Refused(ref t) if t == "\"gone\""));
    assert_eq!(
        s.paths(),
        vec!["/api/image/edited?path=a%20b%2Fc%26d.png".to_owned()]
    );
}

#[tokio::test]
async fn g1_figma_import_omits_empty_pat_and_reads_error_in_data() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "x", "data": { "error": "x" } }),
        )
    })
    .await;
    let c = client(&s);
    let r = c
        .figma_import("u", Some(""))
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(r.error.as_deref(), Some("x"));
    c.figma_import("u", Some("p")).await.expect("answered");
    let b = s.bodies("/api/figma/import");
    assert_eq!(b[0], json!({ "fileUrl": "u" }));
    assert_eq!(b[1], json!({ "fileUrl": "u", "pat": "p" }));
}

#[tokio::test]
#[expect(
    clippy::many_single_char_names,
    reason = "fixture bindings mirror the TS test names"
)]
async fn g1_design_doc_and_editor() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/design" => Reply::Json(200, json!({ "ok": true, "data": { "exists": false, "path": "/w/DESIGN.md", "name": "DESIGN.md", "content": "" } })),
        "/api/editor/file" => Reply::Json(200, json!({ "ok": true, "data": { "ok": true, "path": "/w/a", "content": "hi", "mtime": 1.5, "sha256": "s" } })),
        _ => Reply::Json(200, json!({ "ok": true, "data": { "ok": false, "conflict": true, "currentSha": "z" } })),
    })
    .await;
    let c = client(&s);
    let d = c.design_doc().await.expect("answered").expect("data");
    assert!(!d.exists);
    assert_eq!(d.name.as_deref(), Some("DESIGN.md"));
    let r = c
        .editor_read("/w/a")
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(r.sha256.as_deref(), Some("s"));
    assert_eq!(s.bodies("/api/editor/file")[0], json!({ "path": "/w/a" }));
    let w = c
        .editor_save(&EditorSave {
            path: "/w/a".into(),
            content: "x".into(),
            base_sha: Some("s".into()),
            overwrite: None,
        })
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(w.conflict, Some(true));
    assert_eq!(w.current_sha.as_deref(), Some("z"));
    assert_eq!(
        s.bodies("/api/editor/save")[0],
        json!({ "path": "/w/a", "content": "x", "baseSha": "s" })
    );
}

fn g2_studio() -> Value {
    json!({
        "providers": [{
            "id": "suno", "name": "Suno", "group": "audio", "state": "ready", "transports": ["http"],
            "consentRequired": false, "docsUrl": "", "note": "", "endpointCount": 0, "usable": [],
            "capabilities": [], "extra": 1
        }],
        "tracks": [],
        "stats": { "tracks": 0, "remixes": 0, "reviewed": 0, "bytes": 0, "origins": {} },
        "cui": { "lockdown": true }
    })
}

#[tokio::test]
async fn g2_creator_resources_fresh_query() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": {
            "targets": [], "history": [{ "at": 1, "cpuPct": 5, "memPct": null, "gpuPct": null, "vramPct": null }],
            "admission": { "ok": true, "reason": "", "cpuPct": null, "memPct": null, "gpuPct": null, "vramPct": null,
                "cpuHotMs": 0, "memHotMs": 0, "gpuHotMs": 0, "pressurePct": 90, "sustainMs": 5000, "gpuEvidenceMissing": true },
            "policy": { "pressurePct": 90, "warmPct": 70, "sustainMs": 5000 }
        }}))
    })
    .await;
    let c = client(&s);
    let v = c.creator_resources(true).await.expect("ok").expect("data");
    assert!(v.admission.ok);
    assert_eq!(v.history[0].cpu_pct, Some(5.0));
    c.creator_resources(false).await.expect("ok");
    assert_eq!(
        s.paths(),
        ["/api/creator/resources?fresh=1", "/api/creator/resources"]
    );
}

#[tokio::test]
async fn g2_creator_library_keeps_refusal_and_gates_view() {
    let s = Server::start(|seen| {
        if seen.body["op"] == "remove" {
            Reply::Json(400, json!({ "ok": false, "error": "no such track" }))
        } else {
            Reply::Json(200, json!({ "ok": true, "data": g2_studio() }))
        }
    })
    .await;
    let c = client(&s);
    let mut op = CreatorLibraryOp::new(CreatorLibraryOpKind::Update);
    op.id = Some("t1".into());
    op.rating = Some(None);
    let r = c.creator_library(&op).await.expect("ok");
    assert!(r.ok);
    assert!(r.view.expect("view").cui.expect("cui").lockdown);
    let r = c
        .creator_library(&CreatorLibraryOp::new(CreatorLibraryOpKind::Remove))
        .await
        .expect("ok");
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("no such track"));
    assert!(r.view.is_none());
    assert_eq!(
        s.bodies("/api/creator/library"),
        [
            json!({ "op": "update", "id": "t1", "rating": null }),
            json!({ "op": "remove" })
        ]
    );
}

#[tokio::test]
async fn g2_creator_track_audio_encodes_id_and_defaults_title() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "audioB64": "AAA=", "mime": "audio/mpeg" } }),
        )
    })
    .await;
    let c = client(&s);
    let t = c
        .creator_track_audio("a b/é&")
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(t.audio_b64, "AAA=");
    assert_eq!(t.title, "");
    assert_eq!(s.paths(), ["/api/creator/track?id=a%20b%2F%C3%A9%26"]);
}

#[tokio::test]
async fn g2_creator_endpoint_and_target_send_only_set_fields() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true }))).await;
    let c = client(&s);
    let decl = json!({ "id": "dgx", "baseUrl": "http://x" });
    let a = c
        .creator_endpoint(decl.as_object(), None)
        .await
        .expect("ok");
    assert!(a.ok);
    c.creator_target(None, Some("box")).await.expect("ok");
    assert_eq!(
        s.bodies("/api/creator/endpoint"),
        [json!({ "endpoint": decl })]
    );
    assert_eq!(
        s.bodies("/api/creator/target"),
        [json!({ "remove": "box" })]
    );
}

#[tokio::test]
async fn g2_creator_probe_reads_registry_and_empty_body() {
    let s = Server::start(|seen| {
        if seen.body.get("providerId").is_some() {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "registry": g2_studio() } }),
            )
        } else {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "registry": { "providers": "bad" } } }),
            )
        }
    })
    .await;
    let c = client(&s);
    let r = c.creator_probe(Some("suno")).await.expect("ok");
    assert_eq!(r.registry.expect("registry").providers[0].id, "suno");
    let r = c.creator_probe(Some("")).await.expect("ok");
    assert!(r.ok);
    assert!(r.registry.is_none());
    assert_eq!(
        s.bodies("/api/creator/probe"),
        [json!({ "providerId": "suno" }), json!({})]
    );
}

#[tokio::test]
async fn g2_creator_cancel_job_reads_refusal_without_status_check() {
    let s =
        Server::start(|_| Reply::Json(409, json!({ "ok": false, "error": "already done" }))).await;
    let a = client(&s).creator_cancel_job("j1").await.expect("ok");
    assert!(!a.ok);
    assert_eq!(a.error.as_deref(), Some("already done"));
    assert_eq!(s.bodies("/api/creator/jobs"), [json!({ "cancel": "j1" })]);
}

#[tokio::test]
async fn g2_creator_models_defaults_endpoint_and_note() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "models": [{ "id": "sdxl", "kind": "checkpoint", "node": "spark" }] } }))
    })
    .await;
    let m = client(&s)
        .creator_models()
        .await
        .expect("ok")
        .expect("data");
    assert_eq!(m.models[0].id, "sdxl");
    assert_eq!(m.endpoint, "");
    assert_eq!(m.note, "");
    assert_eq!(s.paths(), ["/api/creator/models"]);
}

fn g3_artifact(id: &str) -> Value {
    json!({ "id": id, "kind": "image", "file": format!("{id}.png"), "mime": "image/png", "bytes": 10, "sha256": "ab",
        "createdAt": 1_700_000_000_000_u64, "width": 2, "height": 3, "source": "local", "prompt": "", "model": "", "sidecars": [], "extra": 1 })
}

fn g3_client(s: &Server) -> Client {
    Client::new(s.port, "t0k3n").expect("client")
}

#[tokio::test]
async fn g3_generate_image_sends_only_set_fields_and_reads_produced() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "produced": [g3_artifact("a1")], "jobs": [] } }),
        )
    })
    .await;
    let mut input = CreatorGenerateInput::new("a cat");
    input.width = Some(512);
    let got = g3_client(&s)
        .creator_generate_image(&input)
        .await
        .expect("answered")
        .expect("produced");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "a1");
    assert_eq!(got[0].height, 3);
    assert_eq!(
        s.bodies("/api/creator/image"),
        vec![json!({ "prompt": "a cat", "width": 512 })]
    );
}

#[tokio::test]
async fn g3_generate_image_refusal_keeps_reason_and_ignores_job_data() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "GPU busy", "data": { "jobs": [] } }),
        )
    })
    .await;
    let e = g3_client(&s)
        .creator_generate_image(&CreatorGenerateInput::new("x"))
        .await
        .expect_err("refused");
    assert!(matches!(e, ApiError::Refused(m) if m == "GPU busy"));
}

#[tokio::test]
async fn g3_artifacts_lists_and_missing_list_is_none() {
    let s = Server::start(|seen| {
        if seen.path == "/api/creator/artifacts" {
            Reply::Json(200, json!({ "ok": true, "data": { "artifacts": [g3_artifact("a"), g3_artifact("b")] } }))
        } else {
            Reply::Json(200, json!({ "ok": false, "error": "no" }))
        }
    })
    .await;
    let c = g3_client(&s);
    let list = c
        .creator_artifacts()
        .await
        .expect("answered")
        .expect("list");
    assert_eq!(
        list.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let none = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "Creator image tools are only in the Creator build." }),
        )
    })
    .await;
    assert_eq!(
        g3_client(&none)
            .creator_artifacts()
            .await
            .expect("answered"),
        None
    );
}

#[tokio::test]
async fn g3_artifact_data_encodes_id_as_encode_uri_component() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "artifact": g3_artifact("a b"), "dataUrl": "data:image/png;base64,AA==" } }))
    })
    .await;
    let got = g3_client(&s)
        .creator_artifact_data("a b/&é(x)")
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(got.data_url, "data:image/png;base64,AA==");
    assert_eq!(got.artifact.id, "a b");
    assert_eq!(
        s.paths(),
        ["/api/creator/artifacts?id=a%20b%2F%26%C3%A9(x)"]
    );
    let refused = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "That artifact is not in the library." }),
        )
    })
    .await;
    assert_eq!(
        g3_client(&refused)
            .creator_artifact_data("z")
            .await
            .expect("answered"),
        None
    );
}

#[tokio::test]
async fn g3_store_artifact_sends_body_and_reads_artifact() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "artifact": g3_artifact("s1"), "artifacts": [] } }),
        )
    })
    .await;
    let mut input =
        CreatorStoreArtifactInput::new("meme", "data:image/png;base64,AA==", 4, 5, "markup");
    input.prompt = Some("p".to_owned());
    let got = g3_client(&s)
        .creator_store_artifact(&input)
        .await
        .expect("answered")
        .expect("artifact");
    assert_eq!(got.id, "s1");
    assert_eq!(
        s.bodies("/api/creator/artifact"),
        vec![
            json!({ "kind": "meme", "dataUrl": "data:image/png;base64,AA==", "width": 4, "height": 5, "source": "markup", "prompt": "p" })
        ]
    );
}

#[tokio::test]
async fn g3_build_sheet_reads_css_and_manifest() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "artifact": g3_artifact("sh"), "css": ".a{}", "manifest": "{}", "artifacts": [] } }))
    })
    .await;
    let mut input = CreatorSheetInput::new(vec![WireFrameView::new(1, 1, "AAAA")]);
    input.columns = Some(4);
    let got = g3_client(&s)
        .creator_build_sheet(&input)
        .await
        .expect("answered")
        .expect("data");
    assert_eq!(got.css.as_deref(), Some(".a{}"));
    assert_eq!(got.manifest.as_deref(), Some("{}"));
    assert_eq!(got.artifact.map(|a| a.id), Some("sh".to_owned()));
    assert_eq!(
        s.bodies("/api/creator/sheet"),
        vec![json!({ "frames": [{ "width": 1, "height": 1, "rgbaB64": "AAAA" }], "columns": 4 })]
    );
}

#[tokio::test]
async fn g3_build_gif_sends_delay_list_and_loop() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "artifact": g3_artifact("g") } }),
        )
    })
    .await;
    let mut input = CreatorGifInput::new(vec![WireFrameView::new(1, 1, "AAAA")]);
    input.delay_ms = Some(GifDelay::Each(vec![50, 70]));
    input.loop_count = Some(2);
    let got = g3_client(&s)
        .creator_build_gif(&input)
        .await
        .expect("answered");
    assert_eq!(got.map(|a| a.id), Some("g".to_owned()));
    assert_eq!(
        s.bodies("/api/creator/gif"),
        vec![
            json!({ "frames": [{ "width": 1, "height": 1, "rgbaB64": "AAAA" }], "delayMs": [50, 70], "loop": 2 })
        ]
    );
}

#[tokio::test]
async fn g3_build_gif_refusal_without_error_has_a_reason() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false }))).await;
    let e = g3_client(&s)
        .creator_build_gif(&CreatorGifInput::new(Vec::new()))
        .await
        .expect_err("refused");
    assert!(matches!(e, ApiError::Refused(m) if !m.is_empty()));
}

fn g3_session() -> Value {
    json!({ "trackId": "t1", "title": "Song", "doc": { "items": [], "clips": [], "sampleRate": 48000, "more": true },
        "note": "derived", "peaks": [0.5], "audioB64": "AA==", "mime": "audio/wav", "durationMs": 1000,
        "sources": [{ "id": "t0", "title": "Old", "durationMs": null }] })
}

#[tokio::test]
async fn g3_editor_open_reads_top_level_session() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "session": g3_session() }))).await;
    let got = g3_client(&s)
        .creator_editor_open("t1", None, Some(200))
        .await
        .expect("session");
    assert_eq!(got.track_id, "t1");
    assert_eq!(got.doc["sampleRate"], 48000);
    assert_eq!(got.sources[0].duration_ms, None);
    assert_eq!(
        s.bodies("/api/creator/editor/open"),
        vec![json!({ "trackId": "t1", "buckets": 200 })]
    );
}

#[tokio::test]
async fn g3_editor_open_gate_refuses_a_half_document() {
    let mut bad = g3_session();
    bad["doc"] = json!({ "items": [], "sampleRate": 48000 });
    let s = Server::start(move |_| Reply::Json(200, json!({ "ok": true, "session": bad.clone() })))
        .await;
    let e = g3_client(&s)
        .creator_editor_open("t1", Some("words"), None)
        .await
        .expect_err("gated");
    assert!(
        matches!(e, ApiError::Refused(m) if m == "The editor answered with a session this build cannot read.")
    );
    let refused = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "That container is not decodable." }),
        )
    })
    .await;
    let e = g3_client(&refused)
        .creator_editor_open("t1", None, None)
        .await
        .expect_err("refused");
    assert!(matches!(e, ApiError::Refused(m) if m == "That container is not decodable."));
}

#[tokio::test]
async fn g3_editor_save_reads_top_level_track_id() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "trackId": "t2" }))).await;
    let doc = json!({ "items": [], "clips": [], "sampleRate": 44100 });
    let got = g3_client(&s)
        .creator_editor_save("t1", &doc, "Edit", None)
        .await
        .expect("saved");
    assert_eq!(got.as_deref(), Some("t2"));
    assert_eq!(
        s.bodies("/api/creator/editor/save"),
        vec![json!({ "trackId": "t1", "doc": doc, "title": "Edit" })]
    );
}

fn g3_align() -> Value {
    json!({ "trackId": "t1", "items": [{ "id": "w1" }], "note": "measured", "alignedBy": { "provider": "whistle", "modelSha256": "ff" },
        "matched": 3, "interpolated": 1, "transcript": "hi", "language": "en", "windows": 2, "jobId": "j1" })
}

#[tokio::test]
async fn g3_editor_align_reads_data_and_gates_it() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": g3_align() }))).await;
    let got = g3_client(&s)
        .creator_editor_align("t1", None, Some("en"))
        .await
        .expect("aligned");
    assert_eq!(got.aligned_by.provider, "whistle");
    assert_eq!(got.job_id, "j1");
    assert_eq!(got.items.len(), 1);
    assert_eq!(
        s.bodies("/api/creator/align"),
        vec![json!({ "trackId": "t1", "language": "en" })]
    );

    let mut bad = g3_align();
    bad["alignedBy"] = json!({ "provider": "whistle" });
    let gated =
        Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": bad.clone() }))).await;
    let e = g3_client(&gated)
        .creator_editor_align("t1", None, None)
        .await
        .expect_err("gated");
    assert!(
        matches!(e, ApiError::Refused(m) if m == "Whistle answered with an alignment this build cannot read.")
    );

    let silent =
        Server::start(|_| Reply::Json(200, json!({ "ok": false, "data": { "jobId": "j" } }))).await;
    let e = g3_client(&silent)
        .creator_editor_align("t1", None, None)
        .await
        .expect_err("refused");
    assert!(matches!(e, ApiError::Refused(m) if m == "Whistle refused without a reason."));
}

#[tokio::test]
async fn g4_mixer_tracks_refuses_half_format() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "tracks": [], "sampleRate": 48000 } }),
        )
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    assert!(c.creator_mixer_tracks().await.expect("call").is_none());
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "tracks": [
            { "id": "a", "title": "A", "mime": "audio/wav", "durationMs": null, "sampleRate": 48000, "channels": 2 }
        ] } }))
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let got = c
        .creator_mixer_tracks()
        .await
        .expect("call")
        .expect("payload");
    assert_eq!(got.tracks[0].duration_ms, None);
    assert_eq!(s.paths(), vec!["/api/creator/mixer/tracks"]);
}

#[tokio::test]
async fn g4_mixer_render_refusal_and_unreadable() {
    let s = Server::start(|r| {
        if r.body["title"] == "bad" {
            Reply::Json(200, json!({ "ok": false }))
        } else {
            Reply::Json(200, json!({ "ok": true, "trackId": "t1", "peak": 0.5 }))
        }
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let graph = json!({ "tracks": [] });
    let mut req = MixerRenderRequest {
        graph: &graph,
        title: "bad",
        prompt: None,
        primary_track_id: "p",
        apply_headroom: Some(true),
    };
    let r = c.creator_mixer_render(&req).await.expect("call");
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The mixer refused the render and did not say why.")
    );
    req.title = "ok";
    let r = c.creator_mixer_render(&req).await.expect("call");
    assert_eq!(
        r.error.as_deref(),
        Some("The mixer answered with a report this build cannot read.")
    );
    assert_eq!(
        s.bodies("/api/creator/mixer/render")[0],
        json!({ "graph": { "tracks": [] }, "title": "bad", "primaryTrackId": "p", "applyHeadroom": true })
    );
}

#[tokio::test]
async fn g4_mixer_render_report() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "trackId": "t1", "peak": 0.5, "clipped": 0, "headroomApplied": 0.8 }))
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let graph = json!({});
    let r = c
        .creator_mixer_render(&MixerRenderRequest {
            graph: &graph,
            title: "x",
            prompt: Some("p"),
            primary_track_id: "a",
            apply_headroom: None,
        })
        .await
        .expect("call");
    assert!(r.ok);
    assert_eq!(r.track_id.as_deref(), Some("t1"));
    assert_eq!(r.headroom_applied, Some(0.8));
}

#[tokio::test]
async fn g4_render_without_run_keeps_error() {
    let s = Server::start(|r| {
        if r.body["kind"] == "image" {
            Reply::Json(200, json!({ "ok": false, "error": "No ComfyUI endpoint" }))
        } else {
            Reply::Json(
                200,
                json!({ "ok": false, "error": "boom", "data": { "run": RUN.clone() } }),
            )
        }
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_render(&CreatorRenderRequest {
            kind: "image",
            prompt: "cat",
            seed: Some(7),
            ..Default::default()
        })
        .await
        .expect("call");
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("No ComfyUI endpoint"));
    assert!(r.run.is_none());
    assert_eq!(
        s.bodies("/api/creator/render")[0],
        json!({ "kind": "image", "prompt": "cat", "seed": 7 })
    );
    let r = c
        .creator_render(&CreatorRenderRequest {
            kind: "video",
            prompt: "",
            ..Default::default()
        })
        .await
        .expect("call");
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("boom"));
    assert_eq!(r.run, Some(RUN.clone()));
}

static RUN: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
    json!({ "ok": false, "error": "boom", "jobId": "j", "promptId": "p", "stage": "queue", "kind": "image", "note": "",
        "media": [{ "id": "m", "file": "f", "mime": "image/png", "bytes": 3, "sha256": "s", "kind": "image", "prompt": "", "model": "x", "scanned": "clean" }],
        "refused": [{ "filename": "a", "reason": "r" }], "unresolved": ["u"] })
});

#[tokio::test]
async fn g4_render_refuses_a_malformed_run() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "run": { "state": "failed" } } }),
        )
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_render(&CreatorRenderRequest {
            kind: "image",
            prompt: "cat",
            ..Default::default()
        })
        .await
        .expect("call");
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The render service answered with a run this build cannot read.")
    );
    assert!(r.run.is_none());
}

#[tokio::test]
async fn g4_avatar_templates_query() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "templates": [{ "path": "/a.mp4", "name": "a", "sizeBytes": 3 }], "folders": ["/t"] } }))
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_avatar_templates("ep 1", AvatarEngine::Musetalk)
        .await;
    assert!(r.ok);
    assert_eq!(r.data.expect("data").templates[0].name, "a");
    let p = &s.paths()[0];
    assert!(
        p.starts_with("/api/creator/avatar/templates?endpointId=ep"),
        "{p}"
    );
    assert!(p.ends_with("&engine=musetalk"), "{p}");
}

#[tokio::test]
async fn g4_avatar_job_unreadable() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "state": "done" } })))
        .await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c.creator_avatar_job("j1").await;
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The engine answered with a payload this build cannot read.")
    );
    assert_eq!(s.paths(), vec!["/api/creator/avatar/job?jobId=j1"]);
}

#[tokio::test]
async fn g4_hyperframes_render_body_and_refusal() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "no project" }))).await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_hyperframes_render(&HyperframesRenderInput {
            project_dir: "/p".into(),
            format: Some(HyperframesFormat::Webm),
            quality: None,
        })
        .await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("no project"));
    assert_eq!(
        s.bodies("/api/creator/hyperframes/render")[0],
        json!({ "projectDir": "/p", "format": "webm" })
    );
}

#[tokio::test]
async fn g4_openfilm_render_and_job() {
    let s = Server::start(|r| {
        if r.path == "/api/creator/openfilm/render" {
            Reply::Json(200, json!({ "ok": true, "data": { "jobId": "f1", "note": "queued" } }))
        } else {
            Reply::Json(200, json!({ "ok": true, "data": {
                "jobId": "f1", "kind": "look", "state": "done", "error": "", "artifacts": ["a1"],
                "look": { "ok": true, "exitCode": null, "head": "fine", "errors": [], "warnings": [], "passed": ["x"], "notes": [], "sheets": ["s1"] }
            } }))
        }
    })
    .await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_openfilm_render(&OpenfilmRenderInput {
            project_dir: "/f".into(),
            four_k: Some(true),
            ..Default::default()
        })
        .await;
    assert_eq!(r.data.expect("data").job_id, "f1");
    assert_eq!(
        s.bodies("/api/creator/openfilm/render")[0],
        json!({ "projectDir": "/f", "fourK": true })
    );
    let j = c.creator_openfilm_job("f1").await.data.expect("job");
    assert_eq!(j.state, OpenfilmJobState::Done);
    assert_eq!(j.look.expect("look").sheets, vec!["s1"]);
    assert_eq!(s.paths()[1], "/api/creator/openfilm/job?jobId=f1");
}

#[tokio::test]
async fn g4_openfilm_look_unreachable() {
    let s = Server::start(|_| Reply::Close).await;
    let c = Client::new(s.port, "t").expect("client");
    let r = c
        .creator_openfilm_look(&OpenfilmLookInput {
            project_dir: "/f".into(),
            range: Some([1.0, 2.0]),
            ..Default::default()
        })
        .await;
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The OpenFilm runner did not answer.")
    );
}

#[tokio::test]
#[expect(
    clippy::many_single_char_names,
    reason = "fixture bindings mirror the TS test names"
)]
async fn g5_drift_status_since_query_and_decode() {
    let data = json!({
        "installed": true, "exePath": "C:/drift.exe",
        "session": { "path": "s.json", "present": true, "port": 7000, "pid": 9, "error": "" },
        "endpoint": { "id": "drift", "label": "Drift", "baseUrl": "http://127.0.0.1:7000", "source": "session",
            "cui": { "posture": "open", "allowed": true, "reason": "" } },
        "lockdown": false, "probe": null, "version": "1.2",
        "activity": [{ "seq": 4, "at": 1, "source": "agent", "tool": "inspect", "ok": true, "summary": "s",
            "undoable": false, "revision": null }]
    });
    let s =
        Server::start(move |_| Reply::Json(200, json!({ "ok": true, "data": data.clone() }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let a = c.creator_drift_status(None).await;
    let b = c.creator_drift_status(Some(4)).await;
    assert_eq!(
        s.paths(),
        vec![
            "/api/creator/drift/status".to_owned(),
            "/api/creator/drift/status?since=4".to_owned()
        ]
    );
    let d = a.data.expect("status");
    assert!(b.ok);
    assert_eq!(d.activity[0].source, DriftActivitySource::Agent);
    assert_eq!(
        d.endpoint.expect("endpoint").base_url,
        "http://127.0.0.1:7000"
    );
}

#[tokio::test]
async fn g5_drift_call_default_args_and_refusal() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": false, "error": "Drift is locked down.",
            "data": { "cui": { "posture": "cui", "allowed": false, "reason": "lockdown" } } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.creator_drift_call("inspect", None).await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("Drift is locked down."));
    assert!(r.cui.is_some_and(|v| !v.allowed));
    assert_eq!(
        s.bodies("/api/creator/drift/call"),
        vec![json!({ "tool": "inspect", "args": {} })]
    );
}

#[tokio::test]
async fn g5_drift_call_unreachable_words() {
    let s = Server::start(|_| Reply::Close).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c
        .creator_drift_call("inspect", Some(&json!({ "clips": true })))
        .await;
    assert_eq!(
        r.error.as_deref(),
        Some("Drift did not answer. In Drift: Settings -> Agent access -> On, then Refresh.")
    );
}

#[tokio::test]
async fn g5_drift_library_omits_absent_fields() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": false, "error": "no" }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let _ = c
        .creator_drift_library(&DriftLibraryInput::new("C:/out.mp4"))
        .await;
    assert_eq!(
        s.bodies("/api/creator/drift/library"),
        vec![json!({ "path": "C:/out.mp4" })]
    );
}

#[tokio::test]
async fn g5_cad_inspect_query_bytes_and_kind() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "kind": "step", "solids": 2,
            "bbox": { "min": [0, 0, 0], "max": [1, 2, 3] }, "svg": "<svg/>" } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c
        .creator_cad_inspect("dgx cad", "a&b.step", b"{\"x\":1}".to_vec())
        .await;
    assert_eq!(
        s.paths(),
        vec!["/api/creator/cad/inspect?endpointId=dgx%20cad&name=a%26b.step".to_owned()]
    );
    assert_eq!(
        s.bodies("/api/creator/cad/inspect?endpointId=dgx%20cad&name=a%26b.step"),
        vec![json!({ "x": 1 })]
    );
    assert!(matches!(r.data, Some(CadInspectView::Step { .. })));
}

#[tokio::test]
async fn g5_cad_inspect_unknown_kind_is_unreadable() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "kind": "obj" } }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.creator_cad_inspect("e", "a.obj", Vec::new()).await;
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The engine answered with a payload this build cannot read.")
    );
}

#[tokio::test]
async fn g5_cad_model_approval_flow() {
    let s = Server::start(|seen| {
        if seen.body.get("approved").is_some() {
            Reply::Json(200, json!({ "ok": true, "data": { "jobId": "j1",
                "result": { "ok": true, "artifacts": [{ "id": "a1", "name": "p.step", "kind": "step", "bytes": 10 }], "log": "" } } }))
        } else {
            Reply::Json(200, json!({ "ok": false, "error": "Approve the run.", "data": { "needsApproval": true } }))
        }
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let mut input = CadModelInput::new("e", "cq", vec![CadOutput::Step, CadOutput::Stl]);
    let first = c.creator_cad_model(&input).await;
    assert!(!first.ok && first.needs_approval);
    input.approved = true;
    let second = c.creator_cad_model(&input).await;
    let d = second.data.expect("reply");
    assert_eq!(d.job_id.as_deref(), Some("j1"));
    assert_eq!(d.result.artifacts[0].id, "a1");
    assert_eq!(
        s.bodies("/api/creator/cad/model"),
        vec![
            json!({ "endpointId": "e", "script": "cq", "outputs": ["step", "stl"] }),
            json!({ "endpointId": "e", "script": "cq", "outputs": ["step", "stl"], "approved": true }),
        ]
    );
}

// The fake engine answers JSON only, so the file branch (bytes + content-disposition) is not covered here.
#[tokio::test]
async fn g5_cad_artifact_json_is_refusal() {
    let s = Server::start(|seen| {
        if seen.path.contains("id=a1") {
            Reply::Json(
                200,
                json!({ "ok": false, "error": "No DGX CAD endpoint is declared." }),
            )
        } else {
            Reply::Json(200, json!({ "ok": false }))
        }
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.creator_cad_artifact("e 1", "a1").await;
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("No DGX CAD endpoint is declared."));
    let r2 = c.creator_cad_artifact("e", "a2").await;
    assert_eq!(r2.error.as_deref(), Some("The CAD artifact was refused."));
    assert_eq!(
        s.paths()[0],
        "/api/creator/cad/artifact?endpointId=e%201&id=a1"
    );
}

#[tokio::test]
async fn g5_import_mailbox_empty_body() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": true, "data": { "imported": ["dgx"], "rejected": [{ "file": "x.json", "reason": "bad" }] } }))
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.creator_import_mailbox().await;
    let d = r.data.expect("import");
    assert_eq!(d.imported, vec!["dgx".to_owned()]);
    assert_eq!(d.rejected[0].reason, "bad");
    assert_eq!(
        s.bodies("/api/creator/endpoint/import-mailbox"),
        vec![json!({})]
    );
}

#[tokio::test]
async fn g5_design_push_state_body() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "savedAt": 5, "latestSeq": 2, "dropped": 0 } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let mut input = DesignStateInput::new(json!({ "id": "d1" }), json!({ "layers": [] }));
    input.thumb_b64 = Some("AA".to_owned());
    let r = c.design_push_state(&input).await;
    assert_eq!(r.data.expect("ack").latest_seq, 2.0);
    assert_eq!(
        s.bodies("/api/creator/design/state"),
        vec![json!({ "doc": { "id": "d1" }, "manifest": { "layers": [] }, "thumbB64": "AA" })]
    );
}

#[tokio::test]
async fn g5_design_pull_ops_query_and_gate() {
    let s = Server::start(|seen| {
        let n = if seen.path.ends_with("since=0") {
            1
        } else {
            201
        };
        let ops: Vec<_> = (0..n).map(|i| json!({ "op": i })).collect();
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "latest": 3,
            "ops": [{ "seq": 3, "at": 1, "ops": ops, "source": "agent", "docId": "d1" }] } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let ok = c.design_pull_ops(0).await;
    assert_eq!(ok.data.expect("pull").ops[0].doc_id, "d1");
    let big = c.design_pull_ops(7).await;
    assert!(!big.ok);
    assert_eq!(
        s.paths(),
        vec![
            "/api/creator/design/ops?since=0".to_owned(),
            "/api/creator/design/ops?since=7".to_owned()
        ]
    );
}

#[tokio::test]
async fn g5_design_ack_ops_body() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "acked": 3 } }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c
        .design_ack_ops(&DesignOpsAck::new(3, 2, vec!["bad op".to_owned()]))
        .await;
    assert_eq!(r.data, Some(json!({ "acked": 3 })));
    assert_eq!(
        s.bodies("/api/creator/design/ops/ack"),
        vec![json!({ "seq": 3, "applied": 2, "errors": ["bad op"] })]
    );
}

#[tokio::test]
async fn g5_design_export_shapes_and_gate() {
    let s = Server::start(|seen| {
        if seen.body["kind"] == "hyperframes" {
            Reply::Json(
                200,
                json!({ "ok": true, "data": { "projectDir": "/tmp/p" } }),
            )
        } else {
            Reply::Json(200, json!({ "ok": true, "data": {} }))
        }
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let file = c
        .design_export(&DesignExportInput::File {
            kind: DesignExportKind::Png,
            name: "a".to_owned(),
            data_b64: "AA".to_owned(),
        })
        .await;
    assert!(!file.ok, "neither artifact nor projectDir is unreadable");
    let hf = c
        .design_export(&DesignExportInput::Hyperframes {
            name: "p".to_owned(),
            files: vec![DesignExportFile::new("index.html", "AA")],
        })
        .await;
    assert_eq!(
        hf.data.expect("export").project_dir.as_deref(),
        Some("/tmp/p")
    );
    assert_eq!(
        s.bodies("/api/creator/design/export"),
        vec![
            json!({ "kind": "png", "name": "a", "dataB64": "AA" }),
            json!({ "kind": "hyperframes", "name": "p", "files": [{ "path": "index.html", "dataB64": "AA" }] }),
        ]
    );
}

// CreatorCall fields assumed from G2: ok: bool, error: Option<String>, data: Option<T>.

#[tokio::test]
async fn g6_vision_call_posts_op_path_and_body() {
    let s =
        Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": { "masks": [1] } }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let body =
        json!({ "image": "data:image/png;base64,AA", "endpointId": "dgx1", "points": [[1, 2]] });
    let r = c.vision_call(VisionOp::Segment, &body).await;
    assert!(r.ok);
    assert_eq!(r.data, Some(json!({ "masks": [1] })));
    assert_eq!(s.paths(), vec!["/api/creator/vision/segment".to_owned()]);
    assert_eq!(s.bodies("/api/creator/vision/segment"), vec![body]);
}

#[tokio::test]
async fn g6_vision_call_job_op_and_refusal() {
    let s = Server::start(|seen| {
        if seen.path.ends_with("/upscale") {
            Reply::Json(200, json!({ "ok": true, "data": { "jobId": "j1" } }))
        } else {
            Reply::Json(
                200,
                json!({ "ok": false, "error": "Unknown vision operation." }),
            )
        }
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let up = c
        .vision_call(VisionOp::Upscale, &json!({ "scale": 2 }))
        .await;
    assert_eq!(up.data, Some(json!({ "jobId": "j1" })));
    let no = c.vision_call(VisionOp::Vectorize, &json!({})).await;
    assert!(!no.ok);
    assert_eq!(no.error.as_deref(), Some("Unknown vision operation."));
}

#[tokio::test]
async fn g6_vision_call_null_data_is_unreadable() {
    let s = Server::start(|_| Reply::Json(200, json!({ "ok": true, "data": null }))).await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.vision_call(VisionOp::Depth, &json!({})).await;
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("The engine answered with a payload this build cannot read.")
    );
}

#[tokio::test]
async fn g6_vision_job_query_and_decode() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "state": "running", "progress": 0.5, "message": "x" } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    let r = c.vision_job("a/b c").await;
    assert!(r.ok);
    let d = r.data.expect("status");
    assert_eq!(d.state, "running");
    assert_eq!(d.progress, Some(0.5));
    assert_eq!(d.message.as_deref(), Some("x"));
    assert_eq!(
        s.paths(),
        vec!["/api/creator/vision/job?jobId=a%2Fb%20c".to_owned()]
    );
}

#[tokio::test]
async fn g6_vision_job_gate_and_unreachable() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "state": "x".repeat(33) } }),
        )
    })
    .await;
    let c = Client::new(s.port, TOKEN).expect("client");
    assert!(!c.vision_job("j").await.ok);
    let dead = Server::start(|_| Reply::Close).await;
    let c = Client::new(dead.port, TOKEN).expect("client");
    let r = c.vision_job("j").await;
    assert_eq!(
        r.error.as_deref(),
        Some("The DGX vision route did not answer.")
    );
}

#[tokio::test]
async fn creator_models_under_lockdown_says_why() {
    let s = Server::start(|_| {
        Reply::Json(200, json!({ "ok": false, "error": "blocked by lockdown", "data": { "cui": { "allowed": false } } }))
    })
    .await;
    let e = client(&s).creator_models().await;
    assert!(
        matches!(e, Err(ApiError::Refused(ref m)) if m == "blocked by lockdown"),
        "{e:?}"
    );
}
