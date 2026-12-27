// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/cui_policy.test.ts`, one test per TS test. The module is in `creator_registry`.

use lucid_policy::creator_registry::{
    CREATOR_INTEGRATIONS, CreatorCuiPosture, CreatorEndpointDef, CreatorIntegrationSpec,
    CreatorProviderId as Id, CuiPosture, CuiRefusalAudit, creator_spec, cui_provider_verdict,
    cui_refusal, gate_creator_provider, is_cui_loopback_host,
};
use serde_json::json;

fn spec(id: Id) -> &'static CreatorIntegrationSpec {
    creator_spec(id)
}

fn ep() -> CreatorEndpointDef {
    CreatorEndpointDef {
        id: "comfy".into(),
        provider_id: "comfyui".into(),
        label: "ComfyUI".into(),
        base_url: Some("http://127.0.0.1:8188".into()),
        zone: "local".into(),
        enabled: true,
        ..CreatorEndpointDef::default()
    }
}

fn at(provider: &str, base_url: &str, zone: &str) -> CreatorEndpointDef {
    CreatorEndpointDef {
        provider_id: provider.into(),
        base_url: Some(base_url.into()),
        zone: zone.into(),
        ..ep()
    }
}

fn locked(id: Id, endpoint: &CreatorEndpointDef) -> (bool, CuiPosture, String) {
    let v = cui_provider_verdict(true, spec(id), Some(endpoint));
    (v.allowed, v.posture, v.reason)
}

#[test]
fn unlocked_every_provider_is_allowed_cloud_included_with_its_catalog_posture() {
    for s in &CREATOR_INTEGRATIONS {
        let endpoint = at(s.id.as_str(), "https://example.com", "external");
        let v = cui_provider_verdict(false, s, Some(&endpoint));
        assert!(v.allowed);
        assert_eq!(v.posture, s.cui.posture);
    }
}

#[test]
fn a_cloud_provider_without_an_authorization_is_refused_with_or_without_an_endpoint() {
    let v = cui_provider_verdict(true, spec(Id::ElevenLabs), None);
    assert!(!v.allowed);
    assert_eq!(v.posture, CuiPosture::Cloud);
    assert!(v.reason.contains("no CUI authorization"));
    assert!(!locked(Id::Suno, &at("suno", "https://partner.example", "external")).0);
}

#[test]
fn an_enclave_flag_cannot_launder_a_cloud_service() {
    let endpoint = CreatorEndpointDef {
        enclave: Some(json!(true)),
        ..at("suno", "http://127.0.0.1:9000", "local")
    };
    assert!(!locked(Id::Suno, &endpoint).0);
}

#[test]
fn a_cloud_provider_with_an_authorization_string_is_allowed() {
    let with = |auth| CreatorIntegrationSpec {
        cui: CreatorCuiPosture {
            posture: CuiPosture::Cloud,
            authorization: Some(auth),
        },
        ..*spec(Id::Heygen)
    };
    let v = cui_provider_verdict(true, &with("FedRAMP Moderate ATO 2026-01"), None);
    assert!(v.allowed);
    assert_eq!(v.posture, CuiPosture::Cloud);
    assert!(v.reason.contains("FedRAMP Moderate ATO 2026-01"));
    assert!(!cui_provider_verdict(true, &with("   "), None).allowed);
}

#[test]
fn no_network_endpoint_is_allowed_in_renderer_a_child_process_or_nothing_declared() {
    let v = cui_provider_verdict(true, spec(Id::ThreeJs), None);
    assert!(v.reason.contains("sandboxed renderer"));
    assert!(cui_provider_verdict(true, spec(Id::PdfMarkup), None).allowed);
    let child = CreatorEndpointDef {
        provider_id: "hyperframes".into(),
        base_url: None,
        command: Some("/usr/bin/hyperframes".into()),
        ..ep()
    };
    let (allowed, posture, reason) = locked(Id::Hyperframes, &child);
    assert!(allowed);
    assert_eq!(posture, CuiPosture::OnDevice);
    assert!(reason.contains("child process"));
    let film = CreatorEndpointDef {
        provider_id: "openfilm".into(),
        command: Some("C:/node/node.exe".into()),
        args: Some(vec![json!("C:/of/node_modules/openfilm/bin/openfilm.mjs")]),
        ..child
    };
    let (allowed, posture, reason) = locked(Id::Openfilm, &film);
    assert!(allowed);
    assert_eq!(posture, CuiPosture::OnDevice);
    assert!(reason.contains("child process"));
    assert!(cui_provider_verdict(true, spec(Id::ComfyUi), None).allowed);
}

#[test]
fn an_endpoint_attested_as_an_enclave_is_allowed_whatever_its_zone() {
    for zone in ["local", "internal", "external"] {
        let endpoint = CreatorEndpointDef {
            enclave: Some(json!(true)),
            ..at("dgx-avatar", "http://192.0.2.8:8088", zone)
        };
        let (allowed, posture, _) = locked(Id::DgxAvatar, &endpoint);
        assert!(allowed, "{zone}");
        assert_eq!(posture, CuiPosture::Enclave);
    }
}

#[test]
fn zone_local_loopback_and_an_on_device_provider_is_allowed() {
    for url in [
        "http://127.0.0.1:8188",
        "http://localhost:8188",
        "http://[::1]:8188",
        "ws://127.8.9.10:8188/ws",
    ] {
        assert!(locked(Id::ComfyUi, &at("comfyui", url, "local")).0, "{url}");
    }
}

#[test]
fn a_loopback_endpoint_for_an_enclave_posture_provider_still_needs_the_attestation() {
    let (allowed, _, reason) = locked(Id::DgxCad, &at("dgx-cad", "http://127.0.0.1:8089", "local"));
    assert!(!allowed);
    assert!(reason.contains("must be attested as a DGX enclave host"));
}

#[test]
fn zone_local_but_a_non_loopback_host_is_refused() {
    let (allowed, _, reason) = locked(
        Id::ComfyUi,
        &at("comfyui", "http://192.168.1.20:8188", "local"),
    );
    assert!(!allowed);
    assert!(reason.contains("not a loopback address"));
    let lookalike = at("comfyui", "http://localhost.evil.example:8188", "local");
    assert!(!locked(Id::ComfyUi, &lookalike).0);
}

#[test]
fn an_internal_endpoint_that_is_not_an_enclave_is_refused() {
    let (allowed, _, reason) = locked(
        Id::ComfyUi,
        &at("comfyui", "http://gpu-box.internal:8188", "internal"),
    );
    assert!(!allowed);
    assert!(reason.contains("not attested as a DGX enclave host"));
    let loopback = at("comfyui", "http://127.0.0.1:8188", "internal");
    assert!(!locked(Id::ComfyUi, &loopback).0);
}

#[test]
fn an_external_endpoint_is_refused() {
    let (allowed, _, reason) = locked(
        Id::ComfyUi,
        &at("comfyui", "https://comfy.example.com", "external"),
    );
    assert!(!allowed);
    assert!(reason.contains("external endpoint"));
}

#[test]
fn an_unparseable_url_is_refused_never_assumed_local() {
    assert!(!locked(Id::ComfyUi, &at("comfyui", "not a url", "local")).0);
}

#[test]
fn only_literal_loopback_counts() {
    for h in [
        "localhost",
        "LOCALHOST",
        "127.0.0.1",
        "127.255.255.254",
        "[::1]",
        "::1",
    ] {
        assert!(is_cui_loopback_host(h), "{h}");
    }
    for h in [
        "127.0.0.256",
        "128.0.0.1",
        "0.0.0.0",
        "localhost.example",
        "10.0.0.1",
        "",
        "::",
    ] {
        assert!(!is_cui_loopback_host(h), "{h}");
    }
}

#[test]
fn a_refusal_is_audited_once_with_metadata_only_and_its_envelope_carries_the_verdict() {
    let mut audits: Vec<CuiRefusalAudit> = Vec::new();
    let endpoint = CreatorEndpointDef {
        id: "lab".into(),
        ..at("comfyui", "https://comfy.example.com", "external")
    };
    let v = gate_creator_provider(true, spec(Id::ComfyUi), Some(&endpoint), |e| {
        audits.push(e.clone());
        Ok::<(), ()>(())
    });
    assert!(!v.allowed);
    assert_eq!(
        audits,
        [CuiRefusalAudit {
            provider_id: Id::ComfyUi,
            endpoint_id: "lab".into(),
            reason: v.reason.clone(),
        }]
    );
    let body = cui_refusal(v.clone());
    assert!(!body.ok);
    assert!(body.error.starts_with("CUI lockdown: "));
    assert_eq!(body.data.cui, v);
}

#[test]
fn an_allowed_call_is_not_audited_and_unlocking_stops_every_refusal() {
    let mut audits = 0;
    let mut sink = |_: &CuiRefusalAudit| {
        audits += 1;
        Ok::<(), ()>(())
    };
    gate_creator_provider(true, spec(Id::ComfyUi), Some(&ep()), &mut sink);
    gate_creator_provider(false, spec(Id::ElevenLabs), None, &mut sink);
    assert_eq!(audits, 0);
}

#[test]
fn a_failing_audit_sink_never_turns_a_refusal_into_an_allow() {
    let v = gate_creator_provider(true, spec(Id::ElevenLabs), None, |_| Err("sink down"));
    assert!(!v.allowed);
}
