// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/creator_registry.test.ts`, one test per TS test.

use std::collections::{BTreeMap, BTreeSet};

use lucid_policy::creator_registry::{
    CREATOR_INTEGRATIONS, CREATOR_PROVIDER_IDS, CreatorAuthKind, CreatorCapabilityId as Cap,
    CreatorCapabilityStatus as Status, CreatorCapabilitySurface as Surface, CreatorEndpointDef,
    CreatorGroup, CreatorIntegrationSpec, CreatorKind, CreatorProviderContext,
    CreatorProviderId as Id, CreatorProviderState as State, CreatorTransport as Transport,
    CuiPosture, creator_registry_status, creator_spec, cui_provider_verdict, cui_refusal,
    fold_provider_status, scan_for_inline_secret, validate_creator_endpoint,
};
use serde_json::json;

fn endpoint() -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: "local-comfy".into(),
        provider_id: "comfyui".into(),
        label: "Workstation ComfyUI".into(),
        base_url: Some("http://127.0.0.1:8188".into()),
        zone: "local".into(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

fn url(base_url: &str) -> CreatorEndpointDef {
    CreatorEndpointDef {
        base_url: Some(base_url.into()),
        ..endpoint()
    }
}

fn blender(command: &str, args: &[&str]) -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: "blender".into(),
        provider_id: "blender".into(),
        label: "Blender 5".into(),
        command: Some(command.into()),
        args: Some(args.iter().map(|a| json!(a)).collect()),
        zone: "local".into(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

fn dgx(id: &str, provider: &str, label: &str, port: u16) -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: id.into(),
        provider_id: provider.into(),
        label: label.into(),
        base_url: Some(format!("http://127.0.0.1:{port}")),
        zone: "internal".into(),
        enclave: Some(json!(true)),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

fn avatar() -> CreatorEndpointDef {
    dgx("gpu-box-avatar", "dgx-avatar", "Avatar (GPU box)", 8088)
}

fn errors(def: &CreatorEndpointDef) -> String {
    let result = validate_creator_endpoint(def);
    assert_eq!(
        result.ok,
        result.errors.is_empty(),
        "ok disagrees with errors"
    );
    result.errors.join(" ")
}

fn spec(id: Id) -> &'static CreatorIntegrationSpec {
    CREATOR_INTEGRATIONS
        .iter()
        .find(|s| s.id == id)
        .expect("a catalog entry")
}

fn cap_ids(id: Id) -> BTreeSet<&'static str> {
    spec(id)
        .capabilities
        .iter()
        .map(|c| c.id.as_str())
        .collect()
}

fn status(id: Id, cap: Cap) -> Status {
    spec(id)
        .capabilities
        .iter()
        .find(|c| c.id == cap)
        .expect("a capability")
        .status
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two flags of the TS context"
)]
fn fold(
    id: Id,
    endpoints: &[CreatorEndpointDef],
    secret_present: bool,
    discovered: &[Cap],
    locked: bool,
) -> lucid_policy::creator_registry::CreatorProviderStatus {
    fold_provider_status(
        spec(id),
        &CreatorProviderContext {
            endpoints,
            secret_present,
            discovered,
            locked,
        },
    )
}

fn bare(id: Id) -> lucid_policy::creator_registry::CreatorProviderStatus {
    fold(id, &[], false, &[], false)
}

fn position(id: Id) -> usize {
    CREATOR_INTEGRATIONS
        .iter()
        .position(|s| s.id == id)
        .expect("a catalog entry")
}

#[test]
fn every_declared_provider_id_has_exactly_one_entry_and_nothing_else_is_in_the_catalog() {
    let ids: Vec<Id> = CREATOR_INTEGRATIONS.iter().map(|s| s.id).collect();
    assert_eq!(ids, CREATOR_PROVIDER_IDS);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
}

#[test]
fn every_capability_carries_an_honesty_label_and_a_detail_line_the_ui_can_show() {
    for s in &CREATOR_INTEGRATIONS {
        assert!(!s.capabilities.is_empty(), "{:?}", s.id);
        assert!(s.docs_url.starts_with("https://"), "{:?}", s.id);
        assert!(s.note.len() > 10, "{:?}", s.id);
        for c in s.capabilities {
            assert!(c.detail.len() > 10, "{:?} {:?}", s.id, c.id);
        }
    }
}

#[test]
fn no_catalog_entry_names_an_env_secret_value_only_an_env_var_name() {
    for name in CREATOR_INTEGRATIONS.iter().filter_map(|s| s.secret_env) {
        assert!(name.starts_with(|c: char| c.is_ascii_uppercase()) && name.len() > 1);
        assert!(
            name.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
            "{name}"
        );
    }
}

#[test]
fn elevenlabs_studio_project_editing_is_labeled_vendor_app_only_never_an_api_we_claim() {
    assert_eq!(
        status(Id::ElevenLabs, Cap::LibraryManage),
        Status::ProductUiOnly
    );
    assert_eq!(status(Id::ElevenLabs, Cap::Alignment), Status::Available);
    assert!(spec(Id::ElevenLabs).consent_required);
}

#[test]
fn suno_generation_is_bring_your_own_endpoint_but_the_local_library_is_real() {
    assert_eq!(status(Id::Suno, Cap::Music), Status::UnverifiedEndpoint);
    assert_eq!(status(Id::Suno, Cap::LibraryManage), Status::Available);
    assert_eq!(status(Id::Suno, Cap::Remix), Status::Available);
    assert!(spec(Id::Suno).note.contains("No endpoint is hardcoded"));
}

#[test]
fn three_js_needs_no_endpoint_and_no_key_at_all() {
    assert_eq!(spec(Id::ThreeJs).transports, [Transport::InRenderer]);
    assert_eq!(spec(Id::ThreeJs).auth_kind, CreatorAuthKind::None);
}

#[test]
fn a_well_formed_local_comfyui_declaration_passes() {
    assert!(validate_creator_endpoint(&endpoint()).ok);
}

#[test]
fn a_url_with_embedded_credentials_is_refused() {
    let def = url("https://user:secret@comfy.internal:8188");
    assert!(!validate_creator_endpoint(&def).ok);
    assert!(errors(&def).contains("credentials must never be embedded"));
}

#[test]
fn only_http_https_ws_and_wss_are_accepted() {
    for bad in ["file:///etc/passwd", "ftp://host/x", "javascript:alert(1)"] {
        assert!(!validate_creator_endpoint(&url(bad)).ok, "{bad}");
    }
    assert!(validate_creator_endpoint(&url("wss://comfy.internal/ws")).ok);
}

#[test]
fn a_command_is_an_executable_never_a_shell_string_and_args_carry_no_metacharacters() {
    assert!(validate_creator_endpoint(&blender("/usr/bin/blender", &["-b"])).ok);
    let shell = blender("blender && rm -rf /", &[]);
    assert!(errors(&shell).contains("never a shell string"));
    assert!(!validate_creator_endpoint(&blender("/usr/bin/blender", &["-b; curl evil"])).ok);
}

#[test]
fn a_provider_is_not_launched_by_a_path_it_has_no_transport_for() {
    let elevenlabs = CreatorEndpointDef {
        provider_id: "elevenlabs".into(),
        zone: "external".into(),
        ..blender("/usr/bin/elevenlabs", &[])
    };
    assert!(!validate_creator_endpoint(&elevenlabs).ok);
    let by_url = CreatorEndpointDef {
        command: None,
        args: None,
        base_url: Some("https://blender.example".into()),
        zone: "external".into(),
        ..blender("", &[])
    };
    assert!(!validate_creator_endpoint(&by_url).ok);
}

#[test]
fn a_pasted_secret_is_caught_in_every_field_it_could_hide_in() {
    let label = CreatorEndpointDef {
        label: "key sk-abcdefghijklmnopqrst".into(),
        ..endpoint()
    };
    assert_eq!(scan_for_inline_secret(&label), Some("label"));
    let token = url("https://comfy.internal/?token=sk-abcdefghijklmnopqrst");
    assert_eq!(scan_for_inline_secret(&token), Some("baseUrl"));
    let args = blender("/usr/bin/blender", &["--key", "sk-abcdefghijklmnopqrst"]);
    assert_eq!(scan_for_inline_secret(&args), Some("args"));
    assert_eq!(scan_for_inline_secret(&endpoint()), None);
    let bare = CreatorEndpointDef {
        label: "sk-abcdefghijklmnopqrst".into(),
        ..endpoint()
    };
    assert!(errors(&bare).contains("store it in the vault"));
}

#[test]
fn vaultref_must_be_a_name() {
    let named = |name: &str| CreatorEndpointDef {
        vault_ref: Some(name.into()),
        ..endpoint()
    };
    assert!(validate_creator_endpoint(&named("comfyui_token")).ok);
    assert!(!validate_creator_endpoint(&named("Bearer eyJhbGciOiJIUzI1NiJ9")).ok);
}

#[test]
fn no_declaration_means_needs_endpoint_and_a_keyed_provider_without_its_key_needs_credential() {
    let one = [endpoint()];
    assert_eq!(bare(Id::ComfyUi).state, State::NeedsEndpoint);
    assert_eq!(
        fold(Id::ComfyUi, &one, false, &[], false).state,
        State::NeedsCredential
    );
    assert_eq!(
        fold(Id::ComfyUi, &one, true, &[], false).state,
        State::Configured
    );
    assert_eq!(
        fold(Id::ComfyUi, &one, true, &[Cap::WorkflowRun], false).state,
        State::Ready
    );
}

#[test]
fn a_disabled_declaration_does_not_count() {
    let off = [CreatorEndpointDef {
        enabled: false,
        ..endpoint()
    }];
    assert_eq!(
        fold(Id::ComfyUi, &off, true, &[], false).state,
        State::NeedsEndpoint
    );
}

#[test]
fn three_js_is_built_in_and_immediately_usable() {
    let row = bare(Id::ThreeJs);
    assert_eq!(row.state, State::BuiltIn);
    assert!(row.usable.contains(&Cap::ScenePreview));
}

#[test]
fn sunos_local_capabilities_are_usable_with_no_endpoint_and_no_key_at_all() {
    let row = bare(Id::Suno);
    assert_eq!(row.state, State::NeedsEndpoint);
    assert!(row.usable.contains(&Cap::LibraryManage));
    assert!(row.usable.contains(&Cap::Remix));
    assert!(!row.usable.contains(&Cap::Music));
}

#[test]
fn a_probe_can_never_invent_a_capability_the_catalog_does_not_know() {
    let row = fold(Id::ComfyUi, &[endpoint()], true, &[Cap::EngineBuild], false);
    assert!(!row.usable.contains(&Cap::EngineBuild));
}

#[test]
fn the_full_status_list_covers_every_provider_in_studio_order() {
    let one = [endpoint()];
    let ctx = CreatorProviderContext {
        endpoints: &one,
        secret_present: true,
        ..CreatorProviderContext::default()
    };
    let all = creator_registry_status(&BTreeMap::from([(Id::ComfyUi, ctx)]), false);
    assert_eq!(
        all.iter().map(|p| p.id).collect::<Vec<_>>(),
        CREATOR_PROVIDER_IDS
    );
    assert_eq!(all[position(Id::ComfyUi)].endpoint_count, 1);
    assert_eq!(all[position(Id::Unreal)].state, State::NeedsEndpoint);
}

#[test]
fn every_spec_carries_a_cui_posture_and_exactly_the_third_party_services_are_cloud() {
    let cloud: BTreeSet<&str> = CREATOR_INTEGRATIONS
        .iter()
        .filter(|s| s.cui.posture == CuiPosture::Cloud)
        .map(|s| s.id.as_str())
        .collect();
    assert_eq!(
        cloud,
        BTreeSet::from([
            "autodesk-aps",
            "bluebeam-studio",
            "elevenlabs",
            "heygen",
            "suno"
        ])
    );
    assert!(
        CREATOR_INTEGRATIONS
            .iter()
            .all(|s| s.cui.authorization.is_none())
    );
    assert_eq!(spec(Id::DgxAvatar).cui.posture, CuiPosture::Enclave);
    assert_eq!(spec(Id::DgxCad).cui.posture, CuiPosture::Enclave);
    assert_eq!(spec(Id::Classcad).cui.posture, CuiPosture::Enclave);
}

#[test]
fn the_free_providers_are_available_through_the_surface_that_really_backs_them() {
    assert_eq!(spec(Id::Hyperframes).transports, [Transport::ChildProcess]);
    assert_eq!(
        status(Id::Hyperframes, Cap::VideoCompose),
        Status::Available
    );
    assert_eq!(status(Id::DgxAvatar, Cap::AvatarVideo), Status::Available);
    assert_eq!(
        cap_ids(Id::DgxCad),
        BTreeSet::from(["bim-inspect", "cad-convert", "cad-drawing", "cad-model"])
    );
    assert_eq!(spec(Id::PdfMarkup).transports, [Transport::InRenderer]);
    assert_eq!(spec(Id::PdfMarkup).group, CreatorGroup::Cad);
}

#[test]
fn openfilm_is_an_on_device_child_process_right_after_hyperframes_whose_note_names_what_never_runs()
{
    let s = spec(Id::Openfilm);
    assert_eq!(s.name, "OpenFilm (local)");
    assert_eq!(
        (s.group, s.kind),
        (CreatorGroup::Video, CreatorKind::LocalApp)
    );
    assert_eq!(s.transports, [Transport::ChildProcess]);
    assert_eq!(s.auth_kind, CreatorAuthKind::Local);
    assert!(!s.consent_required);
    assert_eq!(s.docs_url, "https://github.com/openfilm/openfilm");
    assert_eq!(s.cui.posture, CuiPosture::OnDevice);
    let rows: Vec<_> = s
        .capabilities
        .iter()
        .map(|c| (c.id, c.status, c.surface))
        .collect();
    assert_eq!(
        rows,
        [
            (Cap::VideoCompose, Status::Available, Surface::Cli),
            (Cap::RenderAnimation, Status::Available, Surface::Cli),
            (Cap::RuntimeFeedback, Status::Available, Surface::Cli),
        ]
    );
    assert_eq!(position(Id::Openfilm), position(Id::Hyperframes) + 1);
    for word in [
        "MIT",
        "fixed-argv",
        "look and render",
        "get",
        "open",
        "update",
        "skill",
        "Studio server",
        "telemetry",
        "update check",
        "browser opening",
    ] {
        assert!(s.note.contains(word), "{word}");
    }
}

#[test]
fn a_dgx_service_claims_nothing_usable_until_its_probe_attests_it_pdf_markup_is_built_in() {
    for id in [Id::DgxAvatar, Id::DgxCad, Id::Hyperframes, Id::Openfilm] {
        assert_eq!(bare(id).usable, [], "{id:?}");
    }
    let cad = [dgx("gpu-box-cad", "dgx-cad", "CAD", 8089)];
    assert_eq!(
        fold(Id::DgxCad, &cad, false, &[Cap::CadDrawing], false).usable,
        [Cap::CadDrawing]
    );
    let pdf = bare(Id::PdfMarkup);
    assert_eq!(pdf.state, State::BuiltIn);
    assert_eq!(pdf.usable, [Cap::PdfMarkup]);
}

#[test]
fn the_design_suite_dgx_vision_is_an_enclave_service_design_is_built_into_the_renderer() {
    let s = spec(Id::DgxVision);
    assert_eq!(
        (s.group, s.kind),
        (CreatorGroup::Video, CreatorKind::LocalService)
    );
    assert_eq!(s.transports, [Transport::LocalHttp]);
    assert_eq!(s.cui.posture, CuiPosture::Enclave);
    assert_eq!(
        cap_ids(Id::DgxVision),
        BTreeSet::from([
            "depth",
            "inpaint",
            "layer-decompose",
            "matte",
            "segment",
            "upscale",
            "vectorize",
            "vision-label",
        ])
    );
    let row = bare(Id::DgxVision);
    assert_eq!(row.state, State::NeedsEndpoint);
    assert_eq!(row.usable, []);
    let vision = [dgx("gpu-box-vision", "dgx-vision", "Vision", 8090)];
    let probed = [Cap::Segment, Cap::Upscale, Cap::CadModel];
    assert_eq!(
        fold(Id::DgxVision, &vision, false, &probed, false).usable,
        [Cap::Segment, Cap::Upscale]
    );
    let design = spec(Id::Design);
    assert_eq!(design.kind, CreatorKind::Renderer);
    assert_eq!(design.transports, [Transport::InRenderer]);
    assert_eq!(design.cui.posture, CuiPosture::OnDevice);
    let row = bare(Id::Design);
    assert_eq!(row.state, State::BuiltIn);
    assert_eq!(
        row.usable,
        [
            Cap::Layers,
            Cap::MaskTrace,
            Cap::VectorDraw,
            Cap::Motion,
            Cap::GifExport,
            Cap::SvgExport,
            Cap::PsdExport,
        ]
    );
}

#[test]
fn drift_is_an_on_device_local_app_over_its_own_localhost_protocol_with_a_bearer_session_token() {
    let s = spec(Id::Drift);
    assert_eq!(
        (s.group, s.kind),
        (CreatorGroup::Video, CreatorKind::LocalApp)
    );
    assert_eq!(s.transports, [Transport::LocalHttp]);
    assert_eq!(s.auth_kind, CreatorAuthKind::Bearer);
    assert_eq!(s.secret_env, Some("DRIFT_MCP_TOKEN"));
    assert_eq!(s.vault_ref_hint, Some("drift_mcp_token"));
    assert!(!s.consent_required);
    assert_eq!(s.cui.posture, CuiPosture::OnDevice);
    assert_eq!(
        cap_ids(Id::Drift),
        BTreeSet::from(["motion", "stock-media", "transcript-edit", "video-edit"])
    );
    let stock = s.capabilities.iter().find(|c| c.id == Cap::StockMedia);
    assert!(stock.is_some_and(|c| c.detail.contains("CC BY-NC-SA 4.0")));
    assert_eq!(bare(Id::Drift).state, State::NeedsEndpoint);
    let session = [CreatorEndpointDef {
        id: "drift-session".into(),
        provider_id: "drift".into(),
        label: "Drift".into(),
        base_url: Some("http://127.0.0.1:4731".into()),
        zone: "local".into(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }];
    assert_eq!(
        fold(Id::Drift, &session, false, &[], false).state,
        State::NeedsCredential
    );
    let ready = fold(
        Id::Drift,
        &session,
        true,
        &[Cap::VideoEdit, Cap::Motion],
        true,
    );
    assert_eq!(ready.state, State::Ready);
    assert_eq!(ready.usable, [Cap::VideoEdit, Cap::Motion]);
    assert!(ready.cui.allowed);
}

#[test]
fn under_lockdown_dgx_vision_needs_an_enclave_attestation_the_design_editor_stays_allowed() {
    let loopback = CreatorEndpointDef {
        zone: "local".into(),
        enclave: None,
        ..dgx("my-vision", "dgx-vision", "Vision", 8090)
    };
    let rows = |endpoints: &[CreatorEndpointDef]| {
        let ctx = CreatorProviderContext {
            endpoints,
            ..CreatorProviderContext::default()
        };
        creator_registry_status(&BTreeMap::from([(Id::DgxVision, ctx)]), true)
    };
    let locked = rows(std::slice::from_ref(&loopback));
    let vision = &locked[position(Id::DgxVision)];
    assert!(!vision.cui.allowed);
    assert_eq!(vision.cui.posture, CuiPosture::Enclave);
    assert!(locked[position(Id::Design)].cui.allowed);
    let attested = rows(&[CreatorEndpointDef {
        zone: "internal".into(),
        enclave: Some(json!(true)),
        ..loopback
    }]);
    assert!(attested[position(Id::DgxVision)].cui.allowed);
}

#[test]
fn paid_entries_are_honest_about_price_and_reach_and_oda_is_only_planned() {
    assert_eq!(spec(Id::Heygen).docs_url, "https://docs.heygen.com");
    assert!(spec(Id::AutodeskAps).note.contains("Flex tokens"));
    assert!(spec(Id::AutodeskAps).note.contains("no self-hosted option"));
    assert!(
        spec(Id::BluebeamStudio)
            .note
            .contains("production app approval")
    );
    assert!(spec(Id::Classcad).note.contains("CLASSCAD_SHARE=off"));
    assert!(
        spec(Id::OdaDrawings)
            .capabilities
            .iter()
            .all(|c| c.status == Status::Planned)
    );
}

#[test]
fn whistle_is_an_in_engine_provider_sitting_right_after_dots_tts() {
    let s = spec(Id::Whistle);
    assert_eq!(s.name, "Whistle (in-process)");
    assert_eq!(
        (s.group, s.kind),
        (CreatorGroup::Audio, CreatorKind::LocalService)
    );
    assert_eq!(s.transports, [Transport::InEngine]);
    assert_eq!(s.auth_kind, CreatorAuthKind::None);
    assert!(!s.consent_required);
    assert_eq!(s.docs_url, "https://huggingface.co/Cactus-Compute/whistle");
    assert_eq!(s.cui.posture, CuiPosture::OnDevice);
    assert_eq!(s.secret_env, None);
    let rows: Vec<_> = s
        .capabilities
        .iter()
        .map(|c| (c.id, c.status, c.surface))
        .collect();
    assert_eq!(
        rows,
        [
            (Cap::Stt, Status::Available, Surface::Runtime),
            (Cap::Alignment, Status::Available, Surface::Runtime),
        ]
    );
    assert!(s.note.contains("no socket imports"));
    assert_eq!(position(Id::Whistle), position(Id::DotsTts) + 1);
}

#[test]
fn an_in_engine_transport_needs_no_declaration() {
    let row = bare(Id::Whistle);
    assert_eq!(row.state, State::BuiltIn);
    assert_eq!(row.usable, [Cap::Stt, Cap::Alignment]);
    assert_eq!(row.endpoint_count, 0);
    let locked = fold(Id::Whistle, &[], false, &[], true);
    assert!(locked.cui.allowed);
    assert_eq!(locked.cui.posture, CuiPosture::OnDevice);
}

#[test]
fn dots_tts_alignment_is_available_because_whistle_measures_it() {
    assert_eq!(status(Id::DotsTts, Cap::Alignment), Status::Available);
    let align = spec(Id::DotsTts)
        .capabilities
        .iter()
        .find(|c| c.id == Cap::Alignment);
    assert_eq!(
        align.map(|c| c.detail),
        Some("Measured in-process by Whistle; dots.tts itself emits no timestamps.")
    );
}

#[test]
fn enclave_must_be_a_boolean_when_present() {
    assert!(validate_creator_endpoint(&avatar()).ok);
    let off = CreatorEndpointDef {
        enclave: Some(json!(false)),
        ..avatar()
    };
    assert!(validate_creator_endpoint(&off).ok);
    let bad = CreatorEndpointDef {
        enclave: Some(json!("yes")),
        ..avatar()
    };
    assert!(errors(&bad).contains("enclave must be true or false"));
}

#[test]
fn unlocked_every_provider_is_allowed_locked_cloud_flips_to_refused_and_the_enclave_stays() {
    let avatars = [avatar()];
    let ctx = BTreeMap::from([
        (
            Id::DgxAvatar,
            CreatorProviderContext {
                endpoints: &avatars,
                ..CreatorProviderContext::default()
            },
        ),
        (
            Id::ElevenLabs,
            CreatorProviderContext {
                secret_present: true,
                ..CreatorProviderContext::default()
            },
        ),
    ]);
    assert!(
        creator_registry_status(&ctx, false)
            .iter()
            .all(|p| p.cui.allowed)
    );
    let locked = creator_registry_status(&ctx, true);
    let cui = |id| &locked[position(id)].cui;
    assert!(!cui(Id::ElevenLabs).allowed);
    assert_eq!(cui(Id::ElevenLabs).posture, CuiPosture::Cloud);
    assert!(!cui(Id::Heygen).allowed);
    assert!(cui(Id::DgxAvatar).allowed);
    assert_eq!(cui(Id::DgxAvatar).posture, CuiPosture::Enclave);
    assert!(cui(Id::ThreeJs).allowed);
}

#[test]
fn each_declaration_is_listed_with_its_own_verdict_and_never_leaks_its_vault_reference_or_workflow()
{
    let lab = CreatorEndpointDef {
        id: "lab-comfy".into(),
        base_url: Some("http://10.0.0.9:8188".into()),
        zone: "internal".into(),
        vault_ref: Some("comfyui_token".into()),
        workflow: Some(json!("{}")),
        ..endpoint()
    };
    let row = fold(Id::ComfyUi, &[lab, endpoint()], true, &[], true);
    let verdicts: Vec<_> = row
        .endpoints
        .iter()
        .map(|e| (e.id.as_str(), e.cui.allowed))
        .collect();
    assert_eq!(verdicts, [("lab-comfy", false), ("local-comfy", true)]);
    let json = serde_json::to_string(&row.endpoints).expect("serializes");
    assert!(!json.contains("comfyui_token"), "{json}");
    assert!(!json.contains("workflow"), "{json}");
    assert!(row.cui.allowed);
}

#[test]
fn a_provider_whose_only_declaration_is_refused_reads_refused_with_the_reason() {
    let unattested = [CreatorEndpointDef {
        enclave: None,
        ..avatar()
    }];
    let row = fold(Id::DgxAvatar, &unattested, false, &[], true);
    assert!(!row.cui.allowed);
    assert!(
        row.cui
            .reason
            .contains("not attested as a DGX enclave host")
    );
}

#[test]
fn char_a_workflow_template_is_bounded_in_utf16_units() {
    let sized = |units: usize| CreatorEndpointDef {
        workflow: Some(json!(format!("\"{}\"", "a".repeat(units - 2)))),
        ..endpoint()
    };
    assert!(validate_creator_endpoint(&sized(512_000)).ok);
    assert!(errors(&sized(512_001)).contains("under 512 KB"));
}

#[test]
fn char_an_unknown_zone_is_refused_under_lockdown_and_a_secret_shaped_vault_name_is_refused() {
    let odd = [CreatorEndpointDef {
        zone: "moon".into(),
        ..endpoint()
    }];
    let row = fold(Id::ComfyUi, &odd, true, &[], true);
    assert!(!row.cui.allowed);
    assert!(row.cui.reason.contains("no known network zone"));
    let pasted = CreatorEndpointDef {
        vault_ref: Some("sk-abcdefghijklmnopqrst".into()),
        ..endpoint()
    };
    assert!(errors(&pasted).contains("credential NAME"));
}

#[test]
fn char_debug_shows_no_free_text_of_a_declaration() {
    let def = CreatorEndpointDef {
        id: "hidden-id".into(),
        label: "hidden-label".into(),
        base_url: Some("http://user:hidden-password@h".into()),
        command: Some("hidden-command".into()),
        args: Some(vec![json!("hidden-arg")]),
        workflow: Some(json!("hidden-workflow")),
        vault_ref: Some("hidden-ref".into()),
        ..endpoint()
    };
    assert!(!format!("{def:?}").contains("hidden"));
    let row = fold(Id::ComfyUi, &[def], true, &[], false);
    assert!(!format!("{:?}", row.endpoints).contains("hidden"));
}

#[test]
fn char_the_enclave_flag_does_not_cover_what_is_unknown_under_lockdown() {
    for (provider, url, zone, spec) in [
        ("dgx-cad", "http://10.0.0.5:1", "moon", Id::DgxCad),
        ("dgx-cad", "http://10.0.0.5:1", "", Id::DgxCad),
        ("dgx-cad", "not a url", "local", Id::DgxCad),
        ("comfyui", "file:///x", "local", Id::ComfyUi),
        ("suno", "https://evil.example", "internal", Id::DgxCad),
    ] {
        let def = CreatorEndpointDef {
            id: "box".into(),
            provider_id: provider.into(),
            label: "L".into(),
            base_url: Some(url.into()),
            zone: zone.into(),
            enclave: Some(json!(true)),
            enabled: true,
            ..CreatorEndpointDef::default()
        };
        let v = cui_provider_verdict(true, creator_spec(spec), Some(&def));
        assert!(!v.allowed, "{provider} {url} {zone}: {}", v.reason);
        assert!(cui_provider_verdict(false, creator_spec(spec), Some(&def)).allowed);
    }
}

#[test]
fn char_an_unknown_zone_or_provider_is_refused_without_an_address_too() {
    let spec = creator_spec(Id::Blender);
    for (provider, zone) in [("blender", "moon"), ("suno", "local")] {
        let def = CreatorEndpointDef {
            provider_id: provider.into(),
            command: Some("/usr/bin/blender".into()),
            zone: zone.into(),
            ..CreatorEndpointDef::default()
        };
        assert!(
            !cui_provider_verdict(true, spec, Some(&def)).allowed,
            "{provider} {zone}"
        );
    }
}

#[test]
fn char_an_ordinary_credential_name_with_sk_inside_a_word_is_accepted() {
    for name in ["task-elevenlabs-key", "desk-comfyui-token", "xi-api-key"] {
        let def = CreatorEndpointDef {
            id: "box".into(),
            provider_id: "comfyui".into(),
            label: "L".into(),
            base_url: Some("http://127.0.0.1:8188".into()),
            zone: "local".into(),
            vault_ref: Some(name.into()),
            ..CreatorEndpointDef::default()
        };
        assert_eq!(
            validate_creator_endpoint(&def).errors,
            Vec::<String>::new(),
            "{name}"
        );
        let pasted = CreatorEndpointDef {
            vault_ref: Some("sk-abcdefghijklmnop".into()),
            ..def
        };
        assert!(!validate_creator_endpoint(&pasted).ok);
    }
}

#[test]
fn char_debug_of_a_verdict_or_a_row_shows_no_label() {
    let def = CreatorEndpointDef {
        id: "box".into(),
        provider_id: "dgx-cad".into(),
        label: "private-label".into(),
        base_url: Some("http://10.0.0.5:1".into()),
        zone: "internal".into(),
        enclave: Some(json!(true)),
        enabled: true,
        ..CreatorEndpointDef::default()
    };
    let spec = creator_spec(Id::DgxCad);
    let verdict = cui_provider_verdict(true, spec, Some(&def));
    assert!(verdict.reason.contains("private-label"));
    let row = fold_provider_status(
        spec,
        &CreatorProviderContext {
            endpoints: std::slice::from_ref(&def),
            locked: true,
            ..CreatorProviderContext::default()
        },
    );
    for shown in [
        format!("{verdict:?}"),
        format!("{row:?}"),
        format!("{:?}", cui_refusal(verdict)),
    ] {
        assert!(!shown.contains("private-label"), "{shown}");
    }
}
