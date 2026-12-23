// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/creator_probe.test.ts`, one test per TS test.

mod support;

use std::ffi::OsString;
use std::io;

use lucid_media::creator_drift::{DriftSession, DriftSessionState, drift_session_endpoint_def};
use lucid_media::creator_image::{ComfyRequest, ComfyResponse, ComfyTransport};
use lucid_media::creator_probe::{
    PROBE_STALE_MS, ProbeCache, ProbeFreshness, ProbeHost, ProbeResult, ProbeState,
    WhistleProbeAnswer, WhistleState, attest_comfy_capabilities, attest_eleven_capabilities,
    probe_built_in, probe_comfyui, probe_elevenlabs, probe_executable, probe_freshness,
    probe_http_service, probe_provider, probe_whistle,
};
use lucid_policy::creator_registry::{
    CreatorCapabilityId as Cap, CreatorEndpointDef, CreatorProviderContext,
    CreatorProviderId as Id, CreatorProviderState, creator_spec, fold_provider_status,
};
use serde_json::{Value, json};
use support::http::{Http, Sent, raw, reply};

type Answer = Box<dyn FnMut(&Sent) -> io::Result<ComfyResponse>>;
type Exec = Box<dyn FnMut(&[String]) -> Result<String, String>>;

/// The TS `deps()`: every part answers something harmless until a test changes it.
struct Fake {
    answer: Answer,
    sent: Vec<Sent>,
    exec: Exec,
    ran: Vec<Vec<String>>,
    exists: fn(&str) -> bool,
    secret: fn(Id) -> &'static str,
    session: Option<DriftSessionState>,
    whistle: Option<Result<WhistleProbeAnswer, String>>,
    clock: i64,
}

fn deps() -> Fake {
    Fake {
        answer: Box::new(|_| reply(200, &json!({}))),
        sent: Vec::new(),
        exec: Box::new(|_| Ok(String::new())),
        ran: Vec::new(),
        exists: |_| true,
        secret: |_| "",
        session: None,
        whistle: None,
        clock: 1_000_000,
    }
}

impl Fake {
    fn answering(mut self, status: u16, body: Value) -> Self {
        self.answer = Box::new(move |_| reply(status, &body));
        self
    }
    fn dead(mut self) -> Self {
        self.answer = Box::new(|_| Err(io::ErrorKind::ConnectionRefused.into()));
        self
    }
    fn printing(mut self, out: &'static str) -> Self {
        self.exec = Box::new(move |_| Ok(out.to_string()));
        self
    }
}

impl ComfyTransport for Fake {
    fn send(&mut self, request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
        let mut one = Http::default();
        let _ = one.send(request);
        let sent = one.seen.pop().expect("one request");
        let answer = (self.answer)(&sent);
        self.sent.push(sent);
        answer
    }
}

impl ProbeHost for Fake {
    fn exec(&mut self, argv: &[String]) -> Result<String, String> {
        self.ran.push(argv.to_vec());
        (self.exec)(argv)
    }
    fn exists(&self, path: &str) -> bool {
        (self.exists)(path)
    }
    fn now(&mut self) -> i64 {
        self.clock += 10;
        self.clock
    }
    fn secret(&mut self, provider: Id) -> String {
        (self.secret)(provider).to_string()
    }
    fn drift_session(&mut self) -> Option<DriftSessionState> {
        self.session.clone()
    }
    fn whistle(&mut self) -> Option<Result<WhistleProbeAnswer, String>> {
        self.whistle.clone()
    }
    fn platform(&self) -> &'static str {
        "win32"
    }
    fn env(&self) -> &[(OsString, OsString)] {
        &[]
    }
    fn timeout_ms(&self) -> u64 {
        500
    }
}

fn ep() -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: "comfy-local".into(),
        provider_id: "comfyui".into(),
        label: "Workstation ComfyUI".into(),
        base_url: Some("http://127.0.0.1:8188".into()),
        zone: "local".into(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

fn service(provider: &str, base_url: &str) -> CreatorEndpointDef {
    CreatorEndpointDef {
        provider_id: provider.into(),
        base_url: Some(base_url.into()),
        ..ep()
    }
}

fn program(provider: &str, command: &str, args: &[&str]) -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: provider.into(),
        provider_id: provider.into(),
        base_url: None,
        command: Some(command.into()),
        args: Some(args.iter().map(|a| json!(a)).collect()),
        ..ep()
    }
}

#[test]
fn a_capability_is_attested_only_when_the_node_that_does_it_is_installed() {
    let mut all =
        attest_comfy_capabilities(&json!({"KSampler": {}, "SaveImage": {}, "LoadImage": {}}));
    all.sort_by_key(|c| c.as_str());
    assert_eq!(
        all,
        [
            Cap::AssetImport,
            Cap::Image,
            Cap::RuntimeFeedback,
            Cap::WorkflowRun
        ]
    );
    let has = |info: Value, cap| attest_comfy_capabilities(&info).contains(&cap);
    assert!(!has(json!({"KSampler": {}, "SaveImage": {}}), Cap::Video));
    assert!(has(
        json!({"KSampler": {}, "VHS_VideoCombine": {}}),
        Cap::Video
    ));
    assert!(has(json!({"SaveGLB": {}}), Cap::Model3d));
}

#[test]
fn an_unknown_or_empty_payload_attests_nothing() {
    for info in [Value::Null, json!({}), json!("nodes"), json!(["SaveImage"])] {
        assert_eq!(attest_comfy_capabilities(&info), [], "{info}");
    }
}

#[test]
fn a_reachable_install_reports_its_node_count_and_what_it_proved() {
    let mut d = deps().answering(
        200,
        json!({"KSampler": {}, "SaveImage": {}, "VHS_VideoCombine": {}}),
    );
    let r = probe_comfyui(&mut d, &ep());
    assert_eq!(r.state, ProbeState::Ready);
    assert!(r.attested.contains(&Cap::Video));
    assert!(r.detail.contains("3 nodes installed"));
    assert!(r.latency_ms >= 0);
    assert_eq!(d.sent[0].url, "http://127.0.0.1:8188/object_info");
}

#[test]
fn a_server_with_nodes_but_no_output_node_is_no_capabilities_not_ready() {
    let r = probe_comfyui(
        &mut deps().answering(200, json!({"SomeCustomNode": {}})),
        &ep(),
    );
    assert_eq!(r.state, ProbeState::NoCapabilities);
    assert_eq!(r.attested, []);
}

#[test]
fn a_sampler_with_no_save_node_is_not_ready_either() {
    let info = json!({"KSampler": {}, "SomeCustomNode": {}});
    let r = probe_comfyui(&mut deps().answering(200, info), &ep());
    assert_eq!(r.state, ProbeState::NoCapabilities);
    assert_eq!(r.attested, []);
    assert!(r.detail.contains("OUTPUT"));
}

#[test]
fn an_output_node_alone_is_enough_and_the_enablers_come_along() {
    let info = json!({"SaveImage": {}, "KSampler": {}});
    let r = probe_comfyui(&mut deps().answering(200, info), &ep());
    assert_eq!(r.state, ProbeState::Ready);
    assert!(r.attested.contains(&Cap::Image));
    assert!(r.attested.contains(&Cap::WorkflowRun));
}

#[test]
fn a_401_is_unauthorized_a_dead_socket_is_unreachable() {
    let state = |mut d: Fake| probe_comfyui(&mut d, &ep()).state;
    assert_eq!(
        state(deps().answering(401, json!({}))),
        ProbeState::Unauthorized
    );
    assert_eq!(state(deps().dead()), ProbeState::Unreachable);
    assert_eq!(
        state(deps().answering(500, json!({}))),
        ProbeState::Unreachable
    );
}

#[test]
fn a_declaration_with_no_base_url_is_skipped_not_failed() {
    let bare = CreatorEndpointDef {
        base_url: None,
        ..ep()
    };
    assert_eq!(probe_comfyui(&mut deps(), &bare).state, ProbeState::Skipped);
}

#[test]
fn flags_map_to_capabilities_and_tts_implies_streaming_plus_alignment() {
    let caps = attest_eleven_capabilities(&json!([{"model_id": "eleven_turbo_v2_5",
        "can_do_text_to_speech": true, "can_do_voice_conversion": true}]));
    for cap in [Cap::Tts, Cap::Dubbing, Cap::StreamingAudio, Cap::Alignment] {
        assert!(caps.contains(&cap), "{cap:?}");
    }
}

#[test]
fn a_flag_nobody_set_attests_nothing() {
    let off = json!([{"model_id": "x", "can_do_text_to_speech": false}]);
    assert_eq!(attest_eleven_capabilities(&off), []);
    assert_eq!(attest_eleven_capabilities(&Value::Null), []);
}

#[test]
fn no_key_means_skipped_a_probe_never_invents_a_credential() {
    let mut d = deps();
    let r = probe_elevenlabs(&mut d);
    assert_eq!(r.state, ProbeState::Skipped);
    assert!(r.detail.contains("No ElevenLabs API key"));
    assert!(d.sent.is_empty());
}

#[test]
fn the_key_rides_the_xi_api_key_header_and_never_the_url() {
    let mut d = deps().answering(
        200,
        json!([{"model_id": "eleven_turbo_v2_5", "can_do_text_to_speech": true}]),
    );
    d.secret = |_| "xi-secret-value";
    let r = probe_elevenlabs(&mut d);
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(d.sent[0].header("xi-api-key"), Some("xi-secret-value"));
    assert!(!d.sent[0].url.contains("xi-secret-value"));
    assert!(!r.detail.contains("xi-secret-value"));
}

#[test]
fn a_rejected_key_is_unauthorized() {
    let mut d = deps().answering(401, json!({"detail": "unauthorized"}));
    d.secret = |_| "bad";
    let r = probe_elevenlabs(&mut d);
    assert_eq!(r.state, ProbeState::Unauthorized);
    assert!(r.detail.contains("refused that API key"));
}

#[test]
fn dots_tts_answering_attests_tts() {
    let mut d = deps().answering(200, json!({"data": []}));
    let e = service("dots-tts", "http://127.0.0.1:8010");
    let r = probe_http_service(
        &mut d,
        Id::DotsTts,
        &e,
        &["/v1/models", "/health", "/"],
        &[Cap::Tts],
    );
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.attested, [Cap::Tts]);
}

#[test]
fn a_suno_partner_endpoint_that_answers_is_ready_with_no_capability_claimed() {
    let mut d = deps().answering(200, json!({}));
    let e = service("suno", "https://partner.example");
    let r = probe_http_service(&mut d, Id::Suno, &e, &["/v1/models", "/health", "/"], &[]);
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.attested, []);
    assert!(r.detail.contains("Reachability is all this proves"));
}

#[test]
fn every_path_failing_is_one_unreachable_answer() {
    let mut d = deps().answering(404, json!({}));
    let e = service("dots-tts", "http://127.0.0.1:8188");
    let r = probe_http_service(
        &mut d,
        Id::DotsTts,
        &e,
        &["/v1/models", "/health", "/"],
        &[],
    );
    assert_eq!(r.state, ProbeState::Unreachable);
    assert_eq!(d.sent.len(), 3);
    assert!(r.detail.contains("404"));
}

#[test]
fn a_present_executable_is_ready_and_its_version_line_is_captured() {
    let mut d = deps().printing("Blender 5.2.1\n");
    let e = program("blender", "/usr/bin/blender", &[]);
    let r = probe_executable(
        &mut d,
        Id::Blender,
        &e,
        Some(&["--version"]),
        &[Cap::RenderStill],
    );
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.version, "Blender 5.2.1");
    assert_eq!(r.attested, [Cap::RenderStill]);
}

#[test]
fn a_missing_executable_is_not_installed_not_unreachable() {
    let mut d = deps();
    d.exists = |_| false;
    let e = program("blender", "/usr/bin/blender", &[]);
    let r = probe_executable(&mut d, Id::Blender, &e, None, &[Cap::RenderStill]);
    assert_eq!(r.state, ProbeState::NotInstalled);
    assert_eq!(r.attested, []);
}

#[test]
fn a_tool_that_refuses_version_is_still_installed() {
    let mut d = deps();
    d.exec = Box::new(|_| Err("exit 1".to_string()));
    let e = program("unreal", "/opt/UE/UnrealEditor-Cmd", &[]);
    let r = probe_executable(
        &mut d,
        Id::Unreal,
        &e,
        Some(&["-version"]),
        &[Cap::EngineBuild],
    );
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.version, "");
    assert_eq!(r.attested, [Cap::EngineBuild]);
}

#[test]
fn three_js_is_ready_by_construction() {
    let r = probe_built_in(&mut deps(), Id::ThreeJs, &[Cap::ScenePreview]);
    assert_eq!(r.state, ProbeState::Ready);
    assert!(r.detail.contains("no endpoint, no credential, no network"));
}

#[test]
fn no_checker_at_all_is_not_installed_never_a_pretended_ready() {
    let r = probe_provider(&mut deps(), Id::Whistle, &[]);
    assert_eq!(r.provider_id, Id::Whistle);
    assert_eq!(r.state, ProbeState::NotInstalled);
    assert_eq!(r.detail, "Whistle assets are not staged on this engine.");
    assert_eq!((r.attested.len(), r.version.as_str()), (0, ""));
}

fn whistled(answer: Result<(WhistleState, &str, &str), &str>) -> ProbeResult {
    let mut d = deps();
    d.whistle = Some(
        answer
            .map(|(state, detail, version)| WhistleProbeAnswer {
                state,
                detail: detail.into(),
                version: version.into(),
            })
            .map_err(str::to_string),
    );
    probe_whistle(&mut d)
}

#[test]
fn ready_attests_stt_and_alignment_with_the_version_the_engine_reported() {
    let r = whistled(Ok((
        WhistleState::Ready,
        "transcribed 1 s of silence to empty text",
        "whistle b6e02f048568",
    )));
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.attested, [Cap::Stt, Cap::Alignment]);
    assert_eq!(r.version, "whistle b6e02f048568");
    assert!(r.latency_ms >= 0);
    let row = fold_provider_status(
        creator_spec(Id::Whistle),
        &CreatorProviderContext {
            discovered: &r.attested,
            ..CreatorProviderContext::default()
        },
    );
    assert_eq!(row.usable, [Cap::Stt, Cap::Alignment]);
}

#[test]
fn a_hash_mismatch_or_a_dead_worker_is_unreachable_with_the_reason_verbatim() {
    let reason = "whistle.cact: sha256 mismatch (got 000000000000, pinned b6e02f048568)";
    let r = whistled(Ok((WhistleState::Unreachable, reason, "")));
    assert_eq!(
        (r.state, r.detail.as_str(), r.attested.len()),
        (ProbeState::Unreachable, reason, 0)
    );
    let why = "needle.wasm: download failed (HTTP 503)";
    let r = whistled(Ok((WhistleState::NotInstalled, why, "")));
    assert_eq!(
        (r.state, r.detail.as_str(), r.attested.len()),
        (ProbeState::NotInstalled, why, 0)
    );
}

#[test]
fn a_checker_that_fails_is_unreachable() {
    let r = whistled(Err("Whistle worker exited (code 1)"));
    assert_eq!(r.state, ProbeState::Unreachable);
    assert_eq!(r.detail, "Whistle worker exited (code 1)");
    assert_eq!(r.attested, []);
}

#[test]
fn each_provider_gets_its_adapter_and_no_declaration_is_skipped_honestly() {
    let mut d = deps();
    assert_eq!(
        probe_provider(&mut d, Id::ThreeJs, &[]).state,
        ProbeState::Ready
    );
    assert_eq!(
        probe_provider(&mut d, Id::ComfyUi, &[]).state,
        ProbeState::Skipped
    );
    let suno = probe_provider(&mut d, Id::Suno, &[]);
    assert!(suno.detail.contains("local library works without one"));
    assert_eq!(
        probe_provider(&mut d, Id::Blender, &[]).state,
        ProbeState::Skipped
    );
}

#[test]
fn freshness_is_three_states_and_an_expired_answer_is_not_trusted() {
    assert_eq!(probe_freshness(1000, 1000), ProbeFreshness::Fresh);
    assert_eq!(probe_freshness(1000, 1000 + 200_000), ProbeFreshness::Stale);
    assert_eq!(
        probe_freshness(1000, 1000 + PROBE_STALE_MS),
        ProbeFreshness::Expired
    );
    assert_eq!(probe_freshness(0, 5), ProbeFreshness::Expired);
}

#[test]
fn the_cache_only_hands_over_attested_capabilities_from_a_ready_unexpired_probe() {
    let mut cache = ProbeCache::default();
    let ready = ProbeResult {
        provider_id: Id::ComfyUi,
        state: ProbeState::Ready,
        at: 1000,
        latency_ms: 5,
        detail: String::new(),
        attested: vec![Cap::Image, Cap::WorkflowRun],
        version: String::new(),
    };
    cache.set(ready.clone());
    assert_eq!(
        cache.discovered(Id::ComfyUi, 1500),
        Some(&[Cap::Image, Cap::WorkflowRun][..])
    );
    assert_eq!(cache.discovered(Id::ComfyUi, 1000 + PROBE_STALE_MS), None);
    cache.set(ProbeResult {
        state: ProbeState::Unreachable,
        attested: Vec::new(),
        ..ready
    });
    assert_eq!(cache.discovered(Id::ComfyUi, 1500), None);
    assert_eq!(cache.discovered(Id::Blender, 1500), None);
    assert_eq!(cache.all().len(), 1);
}

#[test]
fn a_ready_probe_turns_registry_state_from_configured_into_ready() {
    let endpoints = [ep()];
    let fold = |discovered: &[Cap]| {
        fold_provider_status(
            creator_spec(Id::ComfyUi),
            &CreatorProviderContext {
                endpoints: &endpoints,
                secret_present: true,
                discovered,
                locked: false,
            },
        )
    };
    assert_eq!(fold(&[]).state, CreatorProviderState::Configured);
    let after = fold(&[Cap::Image, Cap::WorkflowRun]);
    assert_eq!(after.state, CreatorProviderState::Ready);
    assert!(after.usable.contains(&Cap::Image));
    assert!(!after.usable.contains(&Cap::Video));
}

fn avatar_ep() -> CreatorEndpointDef {
    service("dgx-avatar", "http://127.0.0.1:8088")
}

fn cad_ep() -> CreatorEndpointDef {
    service("dgx-cad", "http://127.0.0.1:8089")
}

#[test]
fn dgx_avatar_attests_avatar_video_only_when_an_engine_is_ready() {
    let health = json!({"ok": true, "service": "dgx-avatar", "version": "1.0.0",
        "engines": {"musetalk": {"ready": true}, "echomimic": {"ready": false, "detail": "weights missing"}},
        "compose": {"ready": false, "detail": "no chromium"}});
    let mut d = deps().answering(200, health.clone());
    let r = probe_provider(&mut d, Id::DgxAvatar, &[avatar_ep()]);
    assert_eq!(d.sent[0].url, "http://127.0.0.1:8088/health");
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.attested, [Cap::AvatarVideo]);
    assert!(r.detail.contains("weights missing"));
    let mut idle = health;
    idle["engines"] = json!({"musetalk": {"ready": false}, "echomimic": {"ready": false}});
    let none = probe_provider(
        &mut deps().answering(200, idle),
        Id::DgxAvatar,
        &[avatar_ep()],
    );
    assert_eq!(none.state, ProbeState::NoCapabilities);
    assert_eq!(none.attested, []);
}

#[test]
fn a_health_from_some_other_service_attests_nothing() {
    let mut d = deps().answering(200, json!({"ok": true, "service": "dgx-cad"}));
    let r = probe_provider(&mut d, Id::DgxAvatar, &[avatar_ep()]);
    assert_eq!(r.state, ProbeState::NoCapabilities);
    assert_eq!(r.attested, []);
}

#[test]
fn dgx_cad_maps_each_library_to_its_capability_and_names_what_is_absent() {
    let health = json!({"ok": true, "service": "dgx-cad", "version": "0.3",
        "capabilities": {"model": true, "dxf": true, "ifc": false, "dwg": false},
        "detail": {"ifc": "ifcopenshell not importable"}});
    let r = probe_provider(&mut deps().answering(200, health), Id::DgxCad, &[cad_ep()]);
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.attested, [Cap::CadModel, Cap::CadDrawing]);
    assert!(r.detail.contains("ifcopenshell not importable"));
}

#[test]
fn dgx_vision_attests_only_what_health_reports_and_names_models_that_are_not_ready() {
    let vision = service("dgx-vision", "http://127.0.0.1:8090/");
    let health = json!({"ok": true, "service": "dgx-vision", "version": "0.1.0",
        "capabilities": {"segment": true, "decompose": false, "generative_decompose": true,
            "matte": true, "inpaint": false, "upscale": true, "depth": false, "label": true,
            "vectorize": true},
        "models": {"sam2": {"ready": true, "detail": ""},
            "depth": {"ready": false, "detail": "sha256 mismatch"},
            "../x": {"ready": false, "detail": "ignored"}}});
    let mut d = deps().answering(200, health.clone());
    let ask = [vision];
    let r = probe_provider(&mut d, Id::DgxVision, &ask);
    assert_eq!(d.sent[0].url, "http://127.0.0.1:8090/health");
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(
        r.attested,
        [
            Cap::Segment,
            Cap::LayerDecompose,
            Cap::Matte,
            Cap::Upscale,
            Cap::VisionLabel,
            Cap::Vectorize
        ]
    );
    assert!(r.detail.contains("depth (sha256 mismatch)"));
    assert!(!r.detail.contains("../x"));
    let mut other = health;
    other["service"] = json!("dgx-cad");
    let other = probe_provider(&mut deps().answering(200, other), Id::DgxVision, &ask);
    assert_eq!(other.state, ProbeState::NoCapabilities);
    assert_eq!(other.attested, []);
    let skipped = probe_provider(&mut deps(), Id::DgxVision, &[]);
    assert_eq!(skipped.state, ProbeState::Skipped);
}

#[test]
fn the_design_editor_is_built_into_the_renderer_and_needs_no_endpoint() {
    let mut d = deps().dead();
    let r = probe_provider(&mut d, Id::Design, &[]);
    assert_eq!(r.state, ProbeState::Ready);
    assert!(r.attested.contains(&Cap::MaskTrace));
    assert!(d.sent.is_empty());
}

#[test]
fn a_dead_tunnel_is_unreachable_and_says_where_to_look() {
    let r = probe_provider(&mut deps().dead(), Id::DgxCad, &[cad_ep()]);
    assert_eq!(r.state, ProbeState::Unreachable);
    assert!(r.detail.contains("SSH forward"));
}

#[test]
fn hyperframes_is_probed_with_version_on_the_declared_launcher_and_a_shim_is_refused() {
    let cli = "C:/hf/node_modules/hyperframes/dist/cli.js";
    let mut d = deps().printing("0.8.115\n");
    let node = program("hyperframes", "C:/node/node.exe", &[cli]);
    let r = probe_provider(&mut d, Id::Hyperframes, &[node]);
    assert_eq!(d.ran, [vec!["C:/node/node.exe", cli, "--version"]]);
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.version, "0.8.115");
    assert!(r.attested.contains(&Cap::VideoCompose));
    let shim = program(
        "hyperframes",
        "C:/hf/node_modules/.bin/hyperframes.cmd",
        &[],
    );
    let shim = probe_provider(&mut d, Id::Hyperframes, &[shim]);
    assert_eq!(shim.state, ProbeState::NotInstalled);
    assert_eq!(d.ran.len(), 1);
}

#[test]
fn openfilm_is_probed_with_version_shims_npx_and_refused_subcommands_never_run() {
    let cli = "C:/of/node_modules/openfilm/bin/openfilm.mjs";
    let mut d = deps().printing("0.2.5\n");
    let node = program("openfilm", "C:/node/node.exe", &[cli]);
    let r = probe_provider(&mut d, Id::Openfilm, &[node]);
    assert_eq!(d.ran, [vec!["C:/node/node.exe", cli, "--version"]]);
    assert_eq!(r.state, ProbeState::Ready);
    assert_eq!(r.version, "0.2.5");
    let mut attested: Vec<&str> = r.attested.iter().map(|c| c.as_str()).collect();
    attested.sort_unstable();
    assert_eq!(
        attested,
        ["render-animation", "runtime-feedback", "video-compose"]
    );
    for bad in [
        program("openfilm", "C:/of/node_modules/.bin/openfilm.cmd", &[]),
        program("openfilm", "C:/node/npx.exe", &["openfilm"]),
        program("openfilm", "C:/node/node.exe", &[cli, "GET"]),
    ] {
        let r = probe_provider(&mut d, Id::Openfilm, &[bad]);
        assert_eq!(r.state, ProbeState::NotInstalled);
    }
    assert_eq!(d.ran.len(), 1);
    assert_eq!(
        probe_provider(&mut d, Id::Openfilm, &[]).state,
        ProbeState::Skipped
    );
}

#[test]
fn paid_catalog_entries_are_never_called_and_pdf_markup_is_built_in() {
    let mut d = deps();
    d.secret = |_| "a-key-that-is-present";
    for id in [
        Id::Heygen,
        Id::AutodeskAps,
        Id::BluebeamStudio,
        Id::Classcad,
        Id::OdaDrawings,
    ] {
        assert_eq!(probe_provider(&mut d, id, &[]).state, ProbeState::Skipped);
    }
    assert!(d.sent.is_empty());
    assert_eq!(
        probe_provider(&mut d, Id::PdfMarkup, &[]).attested,
        [Cap::PdfMarkup]
    );
}

const TOKEN: &str = "hex-token-never-shown";
const SESSION_PATH: &str = "C:\\Users\\operator/drift/mcp-session.json";

fn session() -> DriftSession {
    DriftSession {
        port: 4731,
        url: "http://127.0.0.1:4731/mcp".into(),
        token: TOKEN.into(),
        pid: 5152,
    }
}

fn with_session(mut d: Fake, session: Option<DriftSession>) -> Fake {
    let error = if session.is_some() { "" } else { "ENOENT" };
    d.session = Some(DriftSessionState {
        path: SESSION_PATH.into(),
        session,
        error: error.into(),
    });
    d
}

/// Answers `initialize`, then `market_status` with `body`.
fn rpc(mut d: Fake, body: Value) -> Fake {
    d.answer = Box::new(move |sent| {
        if sent.json()["method"] == "initialize" {
            reply(
                200,
                &json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": "2025-03-26",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "drift", "version": "0.7.3"}}}),
            )
        } else {
            reply(
                200,
                &json!({"jsonrpc": "2.0", "id": 2, "result": {
                    "content": [{"type": "text", "text": body.to_string()}], "isError": false}}),
            )
        }
    });
    d
}

const EXE: &str = "C:\\Program Files\\Drift\\drift.exe";

#[test]
fn no_session_and_no_executable_is_not_installed_naming_where_it_looked() {
    let mut d = with_session(deps(), None);
    d.exists = |_| false;
    let r = probe_provider(&mut d, Id::Drift, &[]);
    assert_eq!(r.state, ProbeState::NotInstalled);
    assert!(r.detail.contains(EXE));
    assert!(d.sent.is_empty());
}

#[test]
fn the_executable_without_a_session_is_unreachable_with_the_agent_access_steps() {
    let mut d = with_session(deps(), None);
    d.exists = |p| p == EXE;
    let r = probe_provider(&mut d, Id::Drift, &[]);
    assert_eq!(r.state, ProbeState::Unreachable);
    assert!(r.detail.contains(&format!(
        "Drift is installed ({EXE}) but Agent access is off"
    )));
    assert!(r.detail.contains("Settings -> Agent access -> On"));
}

#[test]
fn a_401_from_drift_is_unauthorized_and_never_echoes_the_token() {
    let mut d = with_session(
        deps().answering(401, json!({"error": "unauthorized"})),
        Some(session()),
    );
    let r = probe_provider(&mut d, Id::Drift, &[]);
    assert_eq!(r.state, ProbeState::Unauthorized);
    assert!(r.detail.contains(SESSION_PATH));
    assert!(
        !serde_json::to_string(&r)
            .expect("serializes")
            .contains(TOKEN)
    );
}

#[test]
fn a_dead_port_from_a_session_file_says_the_file_may_be_stale() {
    let mut d = with_session(deps().dead(), Some(session()));
    let r = probe_provider(&mut d, Id::Drift, &[]);
    assert_eq!(r.state, ProbeState::Unreachable);
    assert!(r.detail.contains("stale"));
    assert!(r.detail.contains("Agent access"));
}

#[test]
fn initialize_ok_is_ready_stock_media_only_when_the_market_is_configured() {
    let probe = |body| {
        let mut d = with_session(rpc(deps(), body), Some(session()));
        probe_provider(&mut d, Id::Drift, &[])
    };
    let ready = probe(json!({"ok": true, "configured": false}));
    assert_eq!(ready.state, ProbeState::Ready);
    assert_eq!(ready.version, "0.7.3");
    assert_eq!(
        ready.attested,
        [Cap::VideoEdit, Cap::Motion, Cap::TranscriptEdit]
    );
    assert!(
        !serde_json::to_string(&ready)
            .expect("serializes")
            .contains(TOKEN)
    );
    let market = probe(json!({"ok": true, "configured": true}));
    assert_eq!(
        market.attested,
        [
            Cap::VideoEdit,
            Cap::Motion,
            Cap::TranscriptEdit,
            Cap::StockMedia
        ]
    );
    let down = probe(json!({"ok": false, "error": "market_unavailable"}));
    assert!(!down.attested.contains(&Cap::StockMedia));
}

#[test]
fn a_declared_headless_endpoint_uses_the_declared_token_and_needs_one() {
    let headless = CreatorEndpointDef {
        id: "drift-headless".into(),
        vault_ref: Some("drift_mcp_token".into()),
        ..service("drift", "http://127.0.0.1:4800")
    };
    let ask = [headless];
    let mut d = with_session(
        rpc(deps(), json!({"ok": true, "configured": false})),
        Some(session()),
    );
    d.secret = |id| {
        if id == Id::Drift {
            "declared-token"
        } else {
            ""
        }
    };
    let r = probe_provider(&mut d, Id::Drift, &ask);
    assert_eq!(r.state, ProbeState::Ready);
    assert!(r.detail.contains("http://127.0.0.1:4800"));
    assert_eq!(
        d.sent[0].header("authorization"),
        Some("Bearer declared-token")
    );
    let none = probe_provider(&mut rpc(deps(), json!({})), Id::Drift, &ask);
    assert_eq!(none.state, ProbeState::Unauthorized);
    assert!(none.detail.contains("DRIFT_MCP_TOKEN"));
}

#[test]
fn the_synthesized_session_endpoint_probes_as_the_session() {
    let ask = [drift_session_endpoint_def(&session())];
    let ok = rpc(deps(), json!({"ok": true, "configured": false}));
    let mut d = with_session(ok, Some(session()));
    let ready = probe_provider(&mut d, Id::Drift, &ask);
    assert_eq!(ready.state, ProbeState::Ready);
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(d.sent[0].header("authorization"), Some(bearer.as_str()));
    assert!(ready.detail.contains("Agent access session"));
    assert!(!ready.detail.contains("declared endpoint"));
    let mut d = with_session(deps().dead(), Some(session()));
    assert!(
        probe_provider(&mut d, Id::Drift, &ask)
            .detail
            .contains("stale")
    );
}

#[test]
fn char_a_redirect_or_a_non_json_answer_attests_nothing_and_credentials_are_not_shown() {
    let mut d = deps().answering(302, json!({}));
    let e = service("dots-tts", "http://127.0.0.1:1");
    let r = probe_http_service(&mut d, Id::DotsTts, &e, &["/"], &[Cap::Tts]);
    assert_eq!(r.state, ProbeState::Unreachable);
    assert_eq!(r.attested, []);
    let mut d = deps();
    d.answer = Box::new(|_| raw(200, b"<html>"));
    assert_eq!(probe_comfyui(&mut d, &ep()).state, ProbeState::Unreachable);
    let mut d = deps();
    let r = probe_comfyui(&mut d, &service("comfyui", "http://user:hidden@h"));
    assert_eq!(r.state, ProbeState::Unreachable);
    assert!(!r.detail.contains("hidden"));
    assert!(d.sent.is_empty());
}
