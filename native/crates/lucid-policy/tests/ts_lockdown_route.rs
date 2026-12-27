// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/lockdown_route.test.ts`.

use lucid_policy::lockdown_route::*;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture fields positionally"
)]
fn p(omp: &str, enabled: bool, enclave: Option<bool>, base: Option<&str>) -> EnclaveProviderRef {
    EnclaveProviderRef {
        omp_provider: omp.to_string(),
        enabled,
        enclave,
        base_url: base.map(str::to_string),
    }
}

fn dgx() -> EnclaveProviderRef {
    p(
        "dgx-spark",
        true,
        Some(true),
        Some("http://192.0.2.21:8000/v1"),
    )
}
fn ollama() -> EnclaveProviderRef {
    p(
        "ollama-local",
        true,
        None,
        Some("http://localhost:11434/v1"),
    )
}
fn dgx_off() -> EnclaveProviderRef {
    p(
        "dgx-off",
        false,
        Some(true),
        Some("http://10.0.0.99:8000/v1"),
    )
}
fn providers() -> Vec<EnclaveProviderRef> {
    vec![dgx(), ollama(), dgx_off()]
}

/// `a` contains `x` then later `y` (stands in for a TS regex /x.*y/).
fn ordered(s: &str, x: &str, y: &str) -> bool {
    s.find(x).is_some_and(|i| s[i + x.len()..].contains(y))
}

fn routable(model: &str) -> bool {
    let ps = providers();
    is_lockdown_routable(model, &enclave_provider_set(Some(&ps), false))
}

#[test]
fn ts_lockdown_route_only_enabled_and_enclave_attested_providers_count_a_garbled_attestation_never_does()
 {
    // TS garbled = enclave: "true" (a string). Rust types cannot hold that; closest = not literally Some(true).
    let mut ps = providers();
    ps.push(p("dgx-str", true, None, None));
    let set = enclave_provider_set(Some(&ps), false);
    assert_eq!(
        set.iter().map(String::as_str).collect::<Vec<_>>(),
        vec!["dgx-spark"]
    );
    assert_eq!(enclave_provider_set(None, false).len(), 0);
}

#[test]
fn ts_lockdown_route_under_the_org_managed_lock_a_user_attestation_never_widens_it_no_enclave_providers_no_enclave_hosts()
 {
    let ps = providers();
    assert_eq!(enclave_provider_set(Some(&ps), true).len(), 0);
    assert_eq!(enclave_host_set(Some(&ps), true).len(), 0);
    assert!(!is_lockdown_routable(
        "dgx-spark/glm-5.3-flash",
        &enclave_provider_set(Some(&ps), true)
    ));
    assert!(is_lockdown_routable(
        "asksage-openai/gpt-5.6-luna",
        &enclave_provider_set(Some(&ps), true)
    ));
}

#[test]
fn ts_lockdown_route_asksage_gov_route_allowed() {
    assert!(routable("asksage-openai/gpt-5.6-luna"));
}
#[test]
fn ts_lockdown_route_asksage_rag_route_allowed() {
    assert!(routable("asksage-query/rag"));
}
#[test]
fn ts_lockdown_route_enabled_enclave_local_provider_allowed() {
    assert!(routable("dgx-spark/glm-5.3-flash"));
}
#[test]
fn ts_lockdown_route_non_enclave_local_provider_loopback_ollama_refused() {
    assert!(!routable("ollama-local/llama3.1:8b"));
}
#[test]
fn ts_lockdown_route_disabled_enclave_provider_refused() {
    assert!(!routable("dgx-off/glm-5.3-flash"));
}
#[test]
fn ts_lockdown_route_direct_cloud_anthropic_refused() {
    assert!(!routable("anthropic/claude-opus-4-8"));
}
#[test]
fn ts_lockdown_route_direct_cloud_openai_codex_refused() {
    assert!(!routable("openai-codex/gpt-5.5"));
}
#[test]
fn ts_lockdown_route_local_id_that_merely_contains_asksage_refused() {
    assert!(!routable("ollama-local/asksage-clone"));
}
#[test]
fn ts_lockdown_route_bare_id_with_no_provider_refused() {
    assert!(!routable("glm-5.3-flash"));
}
#[test]
fn ts_lockdown_route_empty_refused() {
    assert!(!routable(""));
}

#[test]
fn ts_lockdown_route_with_no_enclave_providers_declared_only_asksage_passes() {
    assert!(!is_lockdown_routable(
        "dgx-spark/glm-5.3-flash",
        &std::collections::BTreeSet::default()
    ));
    assert!(is_lockdown_routable(
        "asksage-openai/gpt-5.6-luna",
        &std::collections::BTreeSet::default()
    ));
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture fields positionally"
)]
fn toggle(
    enable: bool,
    asksage: bool,
    ps: Vec<EnclaveProviderRef>,
    managed: bool,
) -> LockdownToggleDecision {
    lockdown_toggle_decision(LockdownToggleInput {
        enable,
        asksage_configured: asksage,
        providers: Some(ps),
        managed_locked: managed,
    })
}

#[test]
fn ts_lockdown_route_turning_lockdown_off_is_always_allowed() {
    assert_eq!(
        toggle(false, false, vec![], false),
        LockdownToggleDecision {
            ok: true,
            reason: None
        }
    );
}
#[test]
fn ts_lockdown_route_on_with_asksage_configured_is_allowed() {
    assert!(toggle(true, true, vec![], false).ok);
}
#[test]
fn ts_lockdown_route_on_with_no_asksage_but_an_enabled_enclave_provider_is_allowed() {
    assert!(toggle(true, false, vec![dgx()], false).ok);
}
#[test]
fn ts_lockdown_route_on_with_neither_only_a_plain_local_box_or_a_disabled_enclave_box_is_refused_naming_both_options()
 {
    let d = toggle(true, false, vec![ollama(), dgx_off()], false);
    assert!(!d.ok);
    let r = d.reason.unwrap();
    assert!(r.contains("AskSage"));
    assert!(r.contains("DGX enclave"));
}
#[test]
fn ts_lockdown_route_under_the_org_managed_lock_an_enclave_provider_does_not_satisfy_the_guard_only_asksage_does()
 {
    let d = toggle(true, false, vec![dgx()], true);
    assert!(!d.ok);
    assert!(d.reason.unwrap().contains("organization"));
    assert!(toggle(true, true, vec![], true).ok);
}

macro_rules! hosts {
    () => {
        enclave_host_set(Some(&providers()), false)
    };
}

#[test]
fn ts_lockdown_route_lock_off_every_engine_passes_cloud_included() {
    let h = hosts!();
    assert!(lockdown_voice_verdict(false, VoiceKind::Tts, "elevenlabs", None, &h).allowed);
}
#[test]
fn ts_lockdown_route_lock_on_elevenlabs_tts_openai_tts_and_elevenlabs_stt_are_refused_with_a_specific_reason()
 {
    let h = hosts!();
    let el = lockdown_voice_verdict(true, VoiceKind::Tts, "elevenlabs", None, &h);
    assert!(!el.allowed);
    assert!(ordered(&el.reason, "ElevenLabs", "not CUI-authorized"));
    let oa = lockdown_voice_verdict(
        true,
        VoiceKind::Tts,
        "openai-tts",
        Some("https://api.openai.com"),
        &h,
    );
    assert!(!oa.allowed);
    assert!(oa.reason.contains("OpenAI TTS"));
    let scribe = lockdown_voice_verdict(true, VoiceKind::Stt, "elevenlabs", None, &h);
    assert!(!scribe.allowed);
    assert!(scribe.reason.contains("audio"));
    assert!(scribe.reason.contains("Whisper"));
}
#[test]
fn ts_lockdown_route_lock_on_elevenlabs_music_is_refused_and_names_the_prompt_lock_off_it_passes_kg7()
 {
    let h = hosts!();
    let m = lockdown_voice_verdict(true, VoiceKind::Music, "elevenlabs", None, &h);
    assert!(!m.allowed);
    assert!(m.reason.contains("music prompt"));
    assert!(m.reason.contains("no local engine"));
    assert!(lockdown_voice_verdict(false, VoiceKind::Music, "elevenlabs", None, &h).allowed);
}
#[test]
fn ts_lockdown_route_lock_on_loopback_whisper_kokoro_and_an_enclave_host_dots_tts_still_work() {
    let h = hosts!();
    assert!(
        lockdown_voice_verdict(
            true,
            VoiceKind::Stt,
            "whisper",
            Some("http://localhost:9000"),
            &h
        )
        .allowed
    );
    assert!(
        lockdown_voice_verdict(
            true,
            VoiceKind::Tts,
            "local-tts",
            Some("http://127.0.0.1:8880"),
            &h
        )
        .allowed
    );
    assert!(
        lockdown_voice_verdict(
            true,
            VoiceKind::Tts,
            "dots-tts",
            Some("http://192.0.2.21:8084"),
            &h
        )
        .allowed
    );
    assert!(
        lockdown_voice_verdict(
            true,
            VoiceKind::Tts,
            "dots-tts",
            Some("http://[::1]:8084"),
            &h
        )
        .allowed
    );
}
#[test]
fn ts_lockdown_route_lock_on_whistle_runs_in_process_with_no_url_at_all_so_it_is_allowed_by_construction_adr_0432()
 {
    let h = hosts!();
    assert_eq!(
        lockdown_voice_verdict(true, VoiceKind::Stt, "whistle", None, &h),
        VoiceVerdict {
            allowed: true,
            reason: String::new()
        }
    );
}
#[test]
fn ts_lockdown_route_lock_on_a_local_engine_pointed_at_a_public_host_or_an_unknown_engine_is_refused_fail_closed()
 {
    let h = hosts!();
    assert!(
        !lockdown_voice_verdict(
            true,
            VoiceKind::Stt,
            "whisper",
            Some("https://stt.example.com"),
            &h
        )
        .allowed
    );
    assert!(
        !lockdown_voice_verdict(true, VoiceKind::Stt, "whisper", Some("not a url"), &h).allowed
    );
    assert!(
        !lockdown_voice_verdict(
            true,
            VoiceKind::Tts,
            "mystery-tts",
            Some("http://localhost:1"),
            &h
        )
        .allowed
    );
}

#[test]
fn ts_lockdown_route_under_the_org_managed_lock_only_loopback_is_exempt_the_enclave_host_is_not() {
    let managed = enclave_host_set(Some(&providers()), true);
    assert!(lockdown_egress_exempt(
        Some("http://127.0.0.1:8088/health"),
        &managed
    ));
    assert!(!lockdown_egress_exempt(
        Some("http://192.0.2.21:8000/v1/models"),
        &managed
    ));
}
#[test]
fn ts_lockdown_route_loopback_and_enabled_enclave_hosts_are_not_public_egress() {
    let h = hosts!();
    assert!(lockdown_egress_exempt(Some("http://localhost:5173/"), &h));
    assert!(lockdown_egress_exempt(
        Some("http://127.0.0.1:8088/health"),
        &h
    ));
    assert!(lockdown_egress_exempt(
        Some("http://192.0.2.21:8000/v1/models"),
        &h
    ));
}
#[test]
fn ts_lockdown_route_public_hosts_a_disabled_enclave_host_a_non_enclave_lan_host_and_non_url_targets_stay_blocked()
 {
    let h = hosts!();
    assert!(!lockdown_egress_exempt(Some("https://example.com/"), &h));
    assert!(!lockdown_egress_exempt(Some("http://10.0.0.99:8000/"), &h));
    assert!(!lockdown_egress_exempt(Some("http://192.168.1.50/"), &h));
    assert!(!lockdown_egress_exempt(Some("localhost docs"), &h));
    assert!(!lockdown_egress_exempt(None, &h));
}

#[test]
fn ts_lockdown_route_google_ai_ultra_models_are_neither_asksage_routed_nor_enclave_served() {
    for m in [
        "google-ai-ultra/gemini-4-neon",
        "google-ai-ultra/gemini-4-carbon",
        "google-ai-ultra/gemini-4-hydrogen",
        "google-ai-ultra/gemini-3.5-flash-lite",
    ] {
        assert!(!is_asksage_routed(m));
        assert!(!is_lockdown_routable(
            m,
            &std::collections::BTreeSet::default()
        ));
    }
}
