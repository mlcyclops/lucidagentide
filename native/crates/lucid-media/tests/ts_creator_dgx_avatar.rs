// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The avatar half of `desktop/creator_dgx_clients.test.ts`, one test per TS test.

mod support;

use lucid_media::creator_dgx_avatar::{
    AvatarEngine, AvatarTimeouts, AvatarVariant, AvatarVideo, DgxAvatarClient,
    avatar_health_capabilities, build_avatar_spec, parse_avatar_health, parse_avatar_job,
    parse_avatar_templates,
};
use lucid_policy::creator_registry::CreatorCapabilityId;
use serde_json::json;
use support::http::{Http, raw, reply};

fn client(url: &str) -> DgxAvatarClient {
    DgxAvatarClient::new(url, AvatarTimeouts::default())
}

const BASE: &str = "http://127.0.0.1:8088";

#[test]
fn a_render_spec_is_validated_fail_closed_and_trimmed_to_the_contract_fields() {
    assert_eq!(
        build_avatar_spec(&json!({"engine": "wav2lip", "templatePath": "t.mp4"})),
        Err("engine must be musetalk or echomimic.".to_string())
    );
    for bad in [
        json!({"engine": "musetalk", "templatePath": " "}),
        json!({"engine": "musetalk", "templatePath": "a\nb.mp4"}),
        json!({"engine": "musetalk", "templatePath": "t.mp4", "tuning": {"steps": "20"}}),
    ] {
        assert!(build_avatar_spec(&bad).is_err(), "{bad}");
    }
    let spec = build_avatar_spec(&json!({
        "engine": "echomimic", "templatePath": "~/avatar/templates/host.mp4",
        "tuning": {"steps": 20, "guidanceScale": 2.5, "junk": 1},
        "compose": {"title": " Q3 ", "captionText": "", "other": "x"},
    }))
    .expect("a spec");
    assert_eq!(
        serde_json::to_string(&spec).expect("serializes"),
        r#"{"engine":"echomimic","templatePath":"~/avatar/templates/host.mp4","tuning":{"steps":20,"guidanceScale":2.5},"compose":{"title":"Q3"}}"#
    );
}

#[test]
fn submit_is_a_form_with_an_audio_wav_and_a_json_spec_and_a_409_says_the_queue_is_full() {
    let spec =
        build_avatar_spec(&json!({"engine": "musetalk", "templatePath": "t.mp4"})).expect("a spec");
    let mut ok = Http::new([reply(200, &json!({"jobId": "j-1"}))]);
    let id = client("http://127.0.0.1:8088/").submit(&mut ok, b"RIFF", &spec);
    assert_eq!(id, Ok("j-1".to_string()));
    let sent = &ok.seen[0];
    assert_eq!(sent.url, "http://127.0.0.1:8088/v1/jobs");
    assert_eq!(sent.method, lucid_media::creator_image::ComfyMethod::Post);
    let wav = Some(("speech.wav".to_string(), "audio/wav".to_string()));
    let text = serde_json::to_string(&spec).expect("serializes");
    assert_eq!(
        sent.form,
        [
            ("audio".to_string(), wav, b"RIFF".to_vec()),
            ("spec".to_string(), None, text.into_bytes()),
        ]
    );
    let mut busy = Http::new([reply(409, &json!({"error": "queue full"}))]);
    let error = client(BASE)
        .submit(&mut busy, &[1], &spec)
        .expect_err("refused");
    assert_eq!(error.status, Some(409));
    assert!(error.error.contains("queue is full"));
}

#[test]
fn a_dead_box_is_a_result_never_a_panic() {
    let c = client(BASE);
    let mut dead = Http::default();
    assert!(c.health(&mut dead).is_err());
    assert!(c.job(&mut dead, "j").is_err());
    assert!(c.video(&mut dead, "j", AvatarVariant::Composed).is_err());
}

#[test]
fn job_status_is_shape_checked_and_remote_text_is_bounded() {
    assert_eq!(
        parse_avatar_job(&json!({"id": "j", "state": "exploded"})),
        None
    );
    let job = parse_avatar_job(&json!({"id": "j", "state": "failed", "stage": "render",
        "message": "m", "error": "x".repeat(5000), "outputs": {"avatar": true}}))
    .expect("a job");
    assert_eq!(job.error.expect("an error").len(), 300);
    assert!(job.outputs.avatar && !job.outputs.composed);
}

#[test]
fn the_job_id_is_url_encoded_into_the_path_and_the_variant_is_fixed() {
    let mut http = Http::new([raw(200, &[0, 0, 0, 24])]);
    let video = client(BASE)
        .video(&mut http, "../x", AvatarVariant::Avatar)
        .expect("a video");
    assert_eq!(
        http.seen[0].url,
        "http://127.0.0.1:8088/v1/jobs/..%2Fx/video?variant=avatar"
    );
    assert_eq!(video.bytes, [0, 0, 0, 24]);
    assert_eq!(AvatarVideo::MIME, "video/mp4");
}

#[test]
fn char_health_templates_and_cancel_refuse_what_is_not_the_service() {
    let c = client(BASE);
    for body in [
        &b"<html>"[..],
        b"{}",
        br#"{"ok":true,"service":"dgx-cad"}"#,
        br#"{"ok":"true","service":"dgx-avatar"}"#,
    ] {
        let mut http = Http::new([raw(200, body)]);
        let error = c.health(&mut http).expect_err("refused");
        assert!(error.error.contains("not as the dgx-avatar service"));
    }
    let health = parse_avatar_health(&json!({"ok": true, "service": "dgx-avatar",
        "version": "1", "engines": {"musetalk": {"ready": true}, "echomimic": 5},
        "compose": {"ready": "yes", "detail": "no node"}}))
    .expect("health");
    assert_eq!(
        avatar_health_capabilities(&health),
        [CreatorCapabilityId::AvatarVideo]
    );
    assert_eq!(
        health.engines.echomimic.detail.as_deref(),
        Some("not reported")
    );
    let templates = parse_avatar_templates(&json!({"templates": [
        {"path": "/t/a.mp4", "sizeBytes": 3}, {"path": "a\u{1}"}, {"path": ""}, 7,
        {"path": "/t/b.mp4", "name": "B"}], "folders": ["/t", "x\n", 3]}))
    .expect("templates");
    let names: Vec<&str> = templates
        .templates
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["/t/a.mp4", "B"]);
    assert_eq!(templates.folders, ["/t"]);
    assert_eq!(parse_avatar_templates(&json!({"templates": {}})), None);
    let mut http = Http::new([
        reply(200, &json!({"ok": true})),
        reply(200, &json!({"ok": "yes"})),
        reply(500, &json!({"error": "boom"})),
    ]);
    assert_eq!(c.cancel(&mut http, "j"), Ok(true));
    assert_eq!(c.cancel(&mut http, "j"), Ok(false));
    let error = c
        .templates(&mut http, AvatarEngine::Musetalk)
        .expect_err("refused");
    assert_eq!(error.error, "the avatar service answered 500: boom");
}

#[test]
fn char_a_job_id_that_would_climb_and_a_bad_address_send_nothing() {
    let mut http = Http::new([reply(200, &json!({}))]);
    for id in ["..", ".", ""] {
        assert!(client(BASE).job(&mut http, id).is_err(), "{id}");
        assert!(client(BASE).cancel(&mut http, id).is_err(), "{id}");
        assert!(
            client(BASE)
                .video(&mut http, id, AvatarVariant::Avatar)
                .is_err()
        );
    }
    for url in ["http://u:p@h", "file:///x", ""] {
        let error = client(url).health(&mut http).expect_err("refused");
        assert!(!error.error.contains("u:p"), "{error}");
    }
    assert!(http.seen.is_empty());
}

#[test]
fn char_a_job_id_that_could_not_be_polled_is_not_accepted_from_the_service() {
    let spec =
        build_avatar_spec(&json!({"engine": "musetalk", "templatePath": "t.mp4"})).expect("a spec");
    for id in [".", "..", ""] {
        let mut http = Http::new([reply(200, &json!({"jobId": id}))]);
        let error = client(BASE)
            .submit(&mut http, b"RIFF", &spec)
            .expect_err("refused");
        assert!(error.error.contains("no usable job id"), "{id}: {error}");
    }
}

#[test]
fn char_a_reply_about_another_job_is_refused() {
    let long = "a".repeat(80);
    for (asked, answered) in [
        ("mine", "OTHER"),
        (long.as_str(), format!("{long}b").as_str()),
    ] {
        let mut http = Http::new([reply(200, &json!({"id": answered, "state": "done"}))]);
        let error = client(BASE).job(&mut http, asked).expect_err("refused");
        assert!(error.error.contains("another job"), "{}", error.error);
    }
    let mut http = Http::new([reply(200, &json!({"id": "mine", "state": "done"}))]);
    assert!(client(BASE).job(&mut http, "mine").is_ok());
}
