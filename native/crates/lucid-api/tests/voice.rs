// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `voice` route family against an in-process fake engine. Covers the calls with a request shape or a reply
//! shape the Rust side must get right: query strings, the TTS `note` branch, the Whisper action refusal, and the
//! Meetings pairing token.

#[allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test binary uses a subset of the fake engine"
)]
mod support;

use lucid_api::Client;
use lucid_api::voice::{MeetingsQuery, SttProvider, TtsProvider, VoiceSettingsPatch};
use serde_json::json;
use support::{Reply, Server};

const TOKEN: &str = "t0k3n";

fn client(s: &Server) -> Client {
    Client::new(s.port, TOKEN).expect("client")
}

#[tokio::test]
async fn voice_settings_read_and_patch_send_only_the_set_fields() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/voice-settings" if r.method == "GET" => Reply::Json(
            200,
            json!({ "ok": true, "data": {
                "sttProvider": "whisper", "sttUrl": "http://127.0.0.1:8081",
                "ttsProvider": "dots-tts", "ttsVoice": "v1", "ttsAutoSpeak": true
            } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "sttProvider": "elevenlabs",
            "sttUrl": "", "ttsProvider": "elevenlabs" } }),
        ),
    })
    .await;
    let c = client(&s);
    let v = c.voice_settings().await.expect("read").expect("data");
    assert_eq!(v.stt_provider, SttProvider::Whisper);
    assert_eq!(v.tts_provider, TtsProvider::DotsTts);
    assert!(v.tts_auto_speak);
    assert!(!v.tts_conversation, "omitted bool reads as its default");

    let patch = VoiceSettingsPatch {
        stt_provider: Some(SttProvider::Elevenlabs),
        ..VoiceSettingsPatch::new()
    };
    c.set_voice_settings(&patch).await.expect("patch");
    let body = s.bodies("/api/voice-settings").pop().expect("patch body");
    assert_eq!(body, json!({ "sttProvider": "elevenlabs" }));
}

#[tokio::test]
async fn an_unknown_engine_reads_as_unknown_and_is_sent_back_as_unknown() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": { "sttProvider": "future",
            "sttUrl": "", "ttsProvider": "future" } }),
        )
    })
    .await;
    let c = client(&s);
    let v = c.voice_settings().await.expect("read").expect("data");
    assert_eq!(v.stt_provider, SttProvider::Unknown);
    let before = s.count("/api/voice-settings");
    assert_eq!(v.tts_provider, TtsProvider::Unknown);
    let patch = VoiceSettingsPatch {
        tts_provider: Some(TtsProvider::Unknown),
        ..VoiceSettingsPatch::new()
    };
    c.set_voice_settings(&patch)
        .await
        .expect("sent, never a panic");
    assert_eq!(s.count("/api/voice-settings"), before + 1);
    assert_eq!(
        s.bodies("/api/voice-settings")[before]["ttsProvider"],
        "unknown"
    );
}

#[tokio::test]
async fn voices_sends_the_provider_query_only_when_given() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "provider": "dots-tts", "engines": [], "voices": [], "favorites": [],
        "selected": "", "autoSpeak": false, "conversation": false } }),
        )
    })
    .await;
    let c = client(&s);
    let v = c
        .voices(Some("dots-tts"))
        .await
        .expect("voices")
        .expect("data");
    assert_eq!(v.provider, TtsProvider::DotsTts);
    c.voices(None).await.expect("no provider");
    assert_eq!(
        s.paths(),
        vec!["/api/voices?provider=dots-tts", "/api/voices"]
    );
}

#[tokio::test]
async fn speak_returns_audio_or_the_note_that_says_why_not() {
    let s = Server::start(|r| match r.body.get("text").and_then(|t| t.as_str()) {
        Some("hi") => Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "audioB64": "QUJD", "mime": "audio/wav", "note": "" } }),
        ),
        Some("locked") => Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "audioB64": null, "mime": "audio/mpeg", "note": "CUI lockdown", "blocked": true } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "audioB64": null, "mime": "audio/mpeg", "note": "nothing to speak" } }),
        ),
    })
    .await;
    let c = client(&s);
    let ok = c
        .speak("hi", Some("v1"), None)
        .await
        .expect("speak")
        .expect("data");
    assert_eq!(ok.audio_b64.as_deref(), Some("QUJD"));
    assert!(!ok.blocked);
    let locked = c
        .speak("locked", None, None)
        .await
        .expect("speak")
        .expect("data");
    assert_eq!(locked.audio_b64, None);
    assert!(locked.blocked);
    assert_eq!(locked.note, "CUI lockdown");
    let empty = c
        .speak("  ", None, None)
        .await
        .expect("speak")
        .expect("data");
    assert_eq!(empty.note, "nothing to speak");
    assert!(!empty.blocked, "absent blocked reads as not blocked");
    assert_eq!(
        s.bodies("/api/tts/speak")[0],
        json!({ "text": "hi", "voiceId": "v1" }),
        "unset provider is left out"
    );
}

#[tokio::test]
async fn transcribe_sends_the_clip_and_reads_the_transcript_note() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "text": "", "note": "whisper not running" } }),
        )
    })
    .await;
    let t = client(&s)
        .transcribe("QUJD", "audio/webm", None)
        .await
        .expect("transcribe")
        .expect("data");
    assert_eq!(t.text, "");
    assert_eq!(t.note.as_deref(), Some("whisper not running"));
    assert_eq!(
        s.bodies("/api/transcribe")[0],
        json!({ "audioB64": "QUJD", "mime": "audio/webm" })
    );
}

#[tokio::test]
async fn a_refused_whisper_install_arrives_as_ok_false_with_reason_not_as_an_error() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "ok": false, "tier": "large", "reason": "remove-only tier" } }),
        )
    })
    .await;
    let a = client(&s)
        .whisper_install(Some("large"))
        .await
        .expect("install")
        .expect("data");
    assert!(!a.ok);
    assert_eq!(a.reason.as_deref(), Some("remove-only tier"));
    assert_eq!(
        s.bodies("/api/whisper/install")[0],
        json!({ "tier": "large" })
    );
}

#[tokio::test]
async fn whisper_stop_sends_an_empty_body_and_status_reads_the_install_phase() {
    let s = Server::start(|r| match r.path.as_str() {
        "/api/whisper/status" => Reply::Json(
            200,
            json!({ "ok": true, "data": {
            "capable": true, "summary": "ready", "binAvailable": true, "binHint": "",
            "running": false, "port": 8081, "tiers": [
                { "tier": "tiny", "label": "Tiny", "runnable": true, "installed": false,
                  "offered": true, "reason": "", "approxMB": 75.0, "diskMB": null } ],
            "install": { "active": true, "tier": "tiny", "fraction": 0.5, "phase": "downloading",
                "reason": null } } }),
        ),
        _ => Reply::Json(
            200,
            json!({ "ok": true, "data": { "ok": true, "tier": null } }),
        ),
    })
    .await;
    let c = client(&s);
    let st = c.whisper_status().await.expect("status").expect("data");
    assert!(st.capable);
    assert_eq!(st.tiers[0].approx_mb, 75.0);
    assert_eq!(
        st.install.phase,
        lucid_api::voice::InstallPhase::Downloading
    );
    let stop = c.whisper_stop().await.expect("stop").expect("data");
    assert!(stop.ok);
    assert_eq!(s.bodies("/api/whisper/stop")[0], json!({}));
}

#[tokio::test]
async fn meetings_sends_only_the_set_query_fields() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "installed": true, "paired": true, "locked": false, "total": 0,
        "limit": 50, "offset": 0, "rows": [], "openTodos": null, "upcoming": null,
        "error": null, "dashboardUrl": null } }),
        )
    })
    .await;
    let c = client(&s);
    c.meetings(&MeetingsQuery::default()).await.expect("bare");
    c.meetings(&MeetingsQuery {
        limit: Some(10),
        offset: Some(20),
        q: Some("budget & plan".into()),
    })
    .await
    .expect("filtered");
    c.meetings(&MeetingsQuery {
        q: Some(String::new()),
        ..MeetingsQuery::default()
    })
    .await
    .expect("empty q");
    assert_eq!(
        s.paths(),
        vec![
            "/api/meetings",
            "/api/meetings?limit=10&offset=20&q=budget%20%26%20plan",
            "/api/meetings",
        ]
    );
}

#[tokio::test]
async fn meeting_detail_percent_encodes_the_file_name() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "ok": true, "locked": false, "meeting": null, "error": null } }),
        )
    })
    .await;
    client(&s)
        .meeting_detail("2026-12-01 standup#1.enc")
        .await
        .expect("detail");
    assert_eq!(
        s.paths(),
        vec!["/api/meetings/detail?file=2026-12-01%20standup%231.enc"]
    );
}

#[tokio::test]
async fn meetings_pair_returns_the_token_once_and_debug_never_prints_it() {
    let s = Server::start(|_| {
        Reply::Json(
            200,
            json!({ "ok": true, "data": {
        "ok": true, "error": null, "token": "SECRET-BEARER", "vaultRef": "meetings/hub" } }),
        )
    })
    .await;
    let p = client(&s)
        .meetings_pair("123456")
        .await
        .expect("pair")
        .expect("data");
    assert_eq!(p.token, "SECRET-BEARER");
    assert_eq!(p.vault_ref, "meetings/hub");
    let dbg = format!("{p:?}");
    assert!(!dbg.contains("SECRET-BEARER"), "{dbg}");
    assert!(dbg.contains("<redacted>"), "{dbg}");
    assert_eq!(
        s.bodies("/api/meetings/pair")[0],
        json!({ "code": "123456" })
    );
}
