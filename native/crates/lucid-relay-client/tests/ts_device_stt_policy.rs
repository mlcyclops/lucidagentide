//! Port of `desktop/collab/device_stt_policy.test.ts`.
use lucid_relay_client::device_stt_policy::{
    HostPosture, LocalStatus, SttCapability, SttDecision, decide_stt_mode, is_strict,
};

const STRICT: HostPosture = HostPosture {
    cui: true,
    lockdown: true,
};
const OPEN: HostPosture = HostPosture {
    cui: false,
    lockdown: false,
};
const CUI_ONLY: HostPosture = HostPosture {
    cui: true,
    lockdown: false,
};
const LOCKDOWN_ONLY: HostPosture = HostPosture {
    cui: false,
    lockdown: true,
};

/// The one user-facing string a decision carries, whichever field it lives in.
fn message(d: &SttDecision) -> &str {
    match d {
        SttDecision::Host { reason } => reason,
        SttDecision::DeviceCloud { warn } => warn,
        SttDecision::DeviceLocal { note } | SttDecision::InstallFirst { note } => note,
        other => panic!("unmapped decision {other:?}"),
    }
}

/// `cap({...})` defaults: supported, provable, available.
fn cap(status: LocalStatus) -> SttCapability {
    SttCapability {
        supported: true,
        local_provable: true,
        local_status: status,
        reason: None,
    }
}

fn unprovable(status: LocalStatus) -> SttCapability {
    SttCapability {
        local_provable: false,
        ..cap(status)
    }
}

fn unsupported(reason: Option<&str>) -> SttCapability {
    SttCapability {
        supported: false,
        local_provable: false,
        local_status: LocalStatus::Unknown,
        reason: reason.map(String::from),
    }
}

#[test]
fn ts_device_stt_policy_explains_an_installed_ios_home_screen_app_and_points_at_hold_to_talk() {
    let d = decide_stt_mode(&unsupported(Some("installed-pwa-ios")), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("home screen"));
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_explains_a_non_safari_ios_browser() {
    let d = decide_stt_mode(&unsupported(Some("ios-webkit")), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("iPhone and iPad"));
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_explains_a_browser_with_no_speech_api() {
    let d = decide_stt_mode(&unsupported(Some("no-api")), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("no speech recognition"));
}

#[test]
fn ts_device_stt_policy_explains_a_failed_availability_probe_without_proving_anything() {
    let d = decide_stt_mode(&unsupported(Some("probe-failed")), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("could not confirm"));
}

#[test]
fn ts_device_stt_policy_inlines_a_free_text_reason_that_reads_as_prose() {
    let d = decide_stt_mode(
        &unsupported(Some("the microphone permission was denied")),
        OPEN,
    );
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("the microphone permission was denied"));
}

#[test]
fn ts_device_stt_policy_swallows_an_unknown_one_word_token_rather_than_leaking_jargon_into_the_phone_ui()
 {
    let d = decide_stt_mode(&unsupported(Some("some-future-token")), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(!message(&d).contains("some-future-token"));
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_still_explains_itself_with_no_reason_at_all() {
    let d = decide_stt_mode(&unsupported(None), OPEN);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_refuses_under_a_strict_posture_too_and_never_claims_the_phone_could_do_it()
{
    let d = decide_stt_mode(&unsupported(Some("no-api")), STRICT);
    assert_eq!(d.mode(), "host");
}

#[test]
fn ts_device_stt_policy_is_allowed_under_a_strict_cui_posture_because_the_audio_never_leaves_the_phone()
 {
    let d = decide_stt_mode(&cap(LocalStatus::Available), STRICT);
    assert_eq!(d.mode(), "device-local");
    assert!(message(&d).contains("never leaves your phone"));
}

#[test]
fn ts_device_stt_policy_is_allowed_with_an_open_posture() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Available), OPEN).mode(),
        "device-local"
    );
}

#[test]
fn ts_device_stt_policy_is_allowed_with_only_half_of_the_strict_guarantee_set() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Available), CUI_ONLY).mode(),
        "device-local"
    );
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Available), LOCKDOWN_ONLY).mode(),
        "device-local"
    );
}

#[test]
fn ts_device_stt_policy_is_not_believed_when_nothing_could_have_proven_it_fail_closed() {
    assert_eq!(
        decide_stt_mode(&unprovable(LocalStatus::Available), STRICT).mode(),
        "host"
    );
    assert_eq!(
        decide_stt_mode(&unprovable(LocalStatus::Available), OPEN).mode(),
        "device-cloud"
    );
}

#[test]
fn ts_device_stt_policy_offers_the_install_for_a_downloadable_pack_under_a_strict_posture() {
    let d = decide_stt_mode(&cap(LocalStatus::Downloadable), STRICT);
    assert_eq!(d.mode(), "install-first");
    assert!(message(&d).contains("Install the on-device language pack"));
}

#[test]
fn ts_device_stt_policy_offers_the_install_for_a_downloadable_pack_with_an_open_posture() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Downloadable), OPEN).mode(),
        "install-first"
    );
}

#[test]
fn ts_device_stt_policy_waits_out_an_in_flight_download_under_a_strict_posture() {
    let d = decide_stt_mode(&cap(LocalStatus::Downloading), STRICT);
    assert_eq!(d.mode(), "install-first");
    assert!(message(&d).contains("still downloading"));
}

#[test]
fn ts_device_stt_policy_waits_out_an_in_flight_download_with_an_open_posture() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Downloading), OPEN).mode(),
        "install-first"
    );
}

#[test]
fn ts_device_stt_policy_needs_a_provable_source_for_the_install_offer_too() {
    assert_eq!(
        decide_stt_mode(&unprovable(LocalStatus::Downloadable), STRICT).mode(),
        "host"
    );
    assert_eq!(
        decide_stt_mode(&unprovable(LocalStatus::Downloading), STRICT).mode(),
        "host"
    );
}

#[test]
fn ts_device_stt_policy_names_cui_and_lockdown_when_the_browser_cannot_prove_on_device_recognition()
{
    let d = decide_stt_mode(&unprovable(LocalStatus::Unknown), STRICT);
    assert_eq!(d.mode(), "host");
    assert!(message(&d).contains("CUI"));
    assert!(message(&d).contains("lockdown"));
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_refuses_a_provably_unavailable_on_device_pack() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Unavailable), STRICT).mode(),
        "host"
    );
}

#[test]
fn ts_device_stt_policy_refuses_an_unanswered_availability_probe() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Unknown), STRICT).mode(),
        "host"
    );
}

#[test]
fn ts_device_stt_policy_warns_that_the_audio_leaves_the_phone_when_local_is_not_provable() {
    let d = decide_stt_mode(&unprovable(LocalStatus::Unknown), OPEN);
    assert_eq!(d.mode(), "device-cloud");
    assert!(message(&d).contains("browser vendor"));
    assert!(message(&d).contains("leaves the phone"));
    assert!(message(&d).contains("hold the mic button"));
}

#[test]
fn ts_device_stt_policy_warns_for_a_provably_unavailable_pack_outside_a_strict_session() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Unavailable), OPEN).mode(),
        "device-cloud"
    );
}

#[test]
fn ts_device_stt_policy_is_reachable_with_only_one_half_of_the_strict_guarantee_set() {
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Unknown), CUI_ONLY).mode(),
        "device-cloud"
    );
    assert_eq!(
        decide_stt_mode(&cap(LocalStatus::Unknown), LOCKDOWN_ONLY).mode(),
        "device-cloud"
    );
}

#[test]
fn ts_device_stt_policy_is_never_reachable_under_a_strict_posture_for_any_capability_shape() {
    let shapes = [
        cap(LocalStatus::Available),
        cap(LocalStatus::Downloadable),
        cap(LocalStatus::Downloading),
        cap(LocalStatus::Unavailable),
        cap(LocalStatus::Unknown),
        unprovable(LocalStatus::Available),
        unprovable(LocalStatus::Unknown),
        unsupported(Some("no-api")),
    ];
    for c in &shapes {
        assert_ne!(decide_stt_mode(c, STRICT).mode(), "device-cloud", "{c:?}");
    }
}

#[test]
fn ts_device_stt_policy_is_true_only_when_a_cui_session_and_lockdown_are_both_set() {
    assert!(is_strict(HostPosture {
        cui: true,
        lockdown: true
    }));
    assert!(!is_strict(HostPosture {
        cui: true,
        lockdown: false
    }));
    assert!(!is_strict(HostPosture {
        cui: false,
        lockdown: true
    }));
    assert!(!is_strict(HostPosture {
        cui: false,
        lockdown: false
    }));
}

const POSTURES: [HostPosture; 4] = [STRICT, OPEN, CUI_ONLY, LOCKDOWN_ONLY];

fn caps() -> Vec<SttCapability> {
    vec![
        cap(LocalStatus::Available),
        cap(LocalStatus::Downloadable),
        cap(LocalStatus::Downloading),
        cap(LocalStatus::Unavailable),
        cap(LocalStatus::Unknown),
        unprovable(LocalStatus::Available),
        unprovable(LocalStatus::Unknown),
        unsupported(Some("installed-pwa-ios")),
        unsupported(Some("ios-webkit")),
        unsupported(Some("no-api")),
        unsupported(Some("probe-failed")),
        unsupported(Some("some-future-token")),
        unsupported(None),
    ]
}

#[test]
fn ts_device_stt_policy_never_contains_an_em_dash() {
    for c in caps() {
        for p in POSTURES {
            assert!(!message(&decide_stt_mode(&c, p)).contains('\u{2014}'));
        }
    }
}

#[test]
fn ts_device_stt_policy_is_always_a_non_empty_sentence() {
    for c in caps() {
        for p in POSTURES {
            let d = decide_stt_mode(&c, p);
            let m = message(&d);
            // TS `length` counts UTF-16 units; this copy is ASCII, so bytes equal units.
            assert!(m.encode_utf16().count() > 20);
            assert!(m.ends_with('.'));
        }
    }
}
