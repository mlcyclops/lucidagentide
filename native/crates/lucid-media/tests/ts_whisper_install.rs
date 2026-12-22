// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_install.test.ts` plus characterization tests (`char_*`).
use std::collections::HashSet;

use lucid_media::whisper_capability::{
    Accel, MachineSpecs, TierCapability, WHISPER_TIERS, WhisperCapability, whisper_capability,
};
use lucid_media::whisper_install::{
    DEFAULT_WHISPER_TIER, InstallOpts, OFFERED_TIERS, WHISPER_MODELS, WhisperTier, is_offered_tier,
    looks_like_whisper_model, offered_recommendation, plan_from_specs, plan_whisper_install,
    whisper_model, whisper_model_file_names, whisper_serve_url, whisper_server_args,
};

fn mac(total_ram_gb: f64) -> MachineSpecs {
    MachineSpecs {
        arch: "arm64".into(),
        platform: "darwin".into(),
        total_ram_gb,
        cpu_cores: 10,
        accel: Some(Accel::Metal),
    }
}

fn caps(r: f64) -> WhisperCapability {
    whisper_capability(&mac(r))
}

fn tier_opts(t: WhisperTier) -> InstallOpts<'static> {
    InstallOpts {
        tier: Some(t),
        present_models: None,
    }
}

// ---- planWhisperInstall ----

#[test]
fn ts_whisper_install_defaults_to_the_tiny_tier_when_no_tier_is_picked_cheap_no_code_start() {
    let p = plan_whisper_install(&caps(8.0), &InstallOpts::default());
    let p = p.expect("ok");
    assert_eq!(p.tier, WhisperTier::Tiny);
    assert_eq!(p.model.file_name, "ggml-tiny.en.bin");
    assert!(!p.already_installed);
}

#[test]
fn ts_whisper_install_honors_the_hardware_recommended_tier_when_passed_explicitly_small_on_8gb() {
    let c = caps(8.0);
    let p = plan_whisper_install(
        &c,
        &InstallOpts {
            tier: c.recommended,
            present_models: None,
        },
    );
    assert_eq!(p.map(|p| p.tier).ok(), Some(WhisperTier::Small));
}

#[test]
fn ts_whisper_install_marks_a_model_already_on_disk_as_installed() {
    let present: HashSet<String> = ["ggml-small.en.bin".to_string()].into();
    let p = plan_whisper_install(
        &caps(8.0),
        &InstallOpts {
            tier: Some(WhisperTier::Small),
            present_models: Some(&present),
        },
    );
    assert!(p.expect("ok").already_installed);
}

#[test]
fn ts_whisper_install_honors_an_explicit_runnable_tier_even_if_not_comfortable_small_on_4gb() {
    let p = plan_whisper_install(&caps(4.0), &tier_opts(WhisperTier::Small));
    assert_eq!(p.map(|p| p.tier).ok(), Some(WhisperTier::Small));
}

#[test]
fn ts_whisper_install_refuses_a_no_longer_offered_tier_even_when_the_hardware_could_run_it_medium_on_8gb()
 {
    let p = plan_whisper_install(&caps(8.0), &tier_opts(WhisperTier::Medium));
    let e = p.expect_err("blocked");
    assert!(e.reason.contains("no longer offered"));
}

#[test]
fn ts_whisper_install_the_default_tier_is_tiny_on_any_hardware_p_stt_6_autostart_decision_never_the_raw_capability_pick()
 {
    let p = plan_whisper_install(&caps(512.0), &InstallOpts::default());
    assert_eq!(p.map(|p| p.tier).ok(), Some(WhisperTier::Tiny));
}

#[test]
fn ts_whisper_install_offered_recommendation_nothing_larger_than_small_is_ever_recommended() {
    assert_eq!(
        OFFERED_TIERS,
        [WhisperTier::Tiny, WhisperTier::Base, WhisperTier::Small]
    );
    assert_eq!(offered_recommendation(&caps(2.0)), Some(WhisperTier::Tiny));
    assert_eq!(offered_recommendation(&caps(8.0)), Some(WhisperTier::Small));
    assert_eq!(
        offered_recommendation(&caps(512.0)),
        Some(WhisperTier::Small)
    );
    assert_eq!(offered_recommendation(&caps(1.0)), None);
}

#[test]
fn ts_whisper_install_refuses_a_tier_the_machine_cant_run_large_turbo_on_4gb() {
    let p = plan_whisper_install(&caps(4.0), &tier_opts(WhisperTier::LargeTurbo));
    assert!(p.is_err());
}

#[test]
fn ts_whisper_install_refuses_entirely_on_an_incapable_machine() {
    assert!(plan_whisper_install(&caps(1.0), &InstallOpts::default()).is_err());
}

// ---- serve wiring ----

#[test]
fn ts_whisper_install_serve_url_is_loopback_with_no_v1_the_stt_backend_appends_it() {
    assert_eq!(whisper_serve_url(9111), "http://127.0.0.1:9111");
}

#[test]
fn ts_whisper_install_spawn_argv_binds_the_model_to_loopback_on_the_port() {
    assert_eq!(
        whisper_server_args("/models/ggml-base.en.bin", 9111),
        [
            "-m",
            "/models/ggml-base.en.bin",
            "--host",
            "127.0.0.1",
            "--port",
            "9111"
        ]
    );
}

#[test]
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "TS regex is case-sensitive"
)]
fn ts_whisper_install_every_catalog_model_has_a_real_hf_url_filename() {
    // TS: /^https:\/\/huggingface\.co\/.+\.bin$/ (no regex crate: same check by hand).
    let prefix = "https://huggingface.co/";
    for m in WHISPER_TIERS.iter().map(|t| whisper_model(*t)) {
        assert!(
            m.url.starts_with(prefix) && m.url.ends_with(".bin"),
            "{}",
            m.url
        );
        assert!(m.url.len() > prefix.len() + ".bin".len(), "{}", m.url);
        assert!(m.url.ends_with(m.file_name));
    }
}

// ---- looksLikeWhisperModel ----

const BIG: u64 = 200 * 1024 * 1024;

#[test]
fn ts_whisper_install_accepts_a_plausible_binary_of_the_expected_size() {
    assert!(looks_like_whisper_model(&[0x00, 0x01], BIG, 148.0).ok);
}

#[test]
fn ts_whisper_install_rejects_an_html_error_page_saved_as_bin() {
    assert!(!looks_like_whisper_model(&[0x3c], BIG, 148.0).ok);
}

#[test]
fn ts_whisper_install_rejects_a_truncated_download_well_under_the_expected_size() {
    assert!(!looks_like_whisper_model(&[0x00], 1024, 148.0).ok);
}

// ---- characterization ----

#[test]
fn char_whisper_install_blocked_reason_strings() {
    assert_eq!(
        plan_whisper_install(&caps(1.0), &InstallOpts::default())
            .unwrap_err()
            .reason,
        "This machine can't run on-device Whisper (needs ~2GB+ free RAM)."
    );
    assert_eq!(
        plan_whisper_install(&caps(8.0), &tier_opts(WhisperTier::LargeTurbo))
            .unwrap_err()
            .reason,
        "The large-turbo model is no longer offered (slow and unstable through the local whisper server) - use tiny, base, or small."
    );
    assert_eq!(
        plan_whisper_install(&caps(3.0), &tier_opts(WhisperTier::Small))
            .unwrap_err()
            .reason,
        "The small model won't run here: needs ~4GB+ RAM (have 3GB)."
    );
}

#[test]
fn char_whisper_install_missing_tier_entry_is_insufficient_resources() {
    // A hand-built capability that omits the requested tier.
    let c = WhisperCapability {
        capable: true,
        recommended: Some(WhisperTier::Tiny),
        tiers: vec![TierCapability {
            tier: WhisperTier::Tiny,
            runnable: true,
            comfortable: true,
            reason: "x".into(),
        }],
        summary: String::new(),
    };
    assert_eq!(
        plan_whisper_install(&c, &tier_opts(WhisperTier::Base))
            .unwrap_err()
            .reason,
        "The base model won't run here: insufficient resources."
    );
}

#[test]
fn char_whisper_install_present_models_only_matches_the_planned_file() {
    let present: HashSet<String> = ["ggml-base.en.bin".to_string()].into();
    let opts = InstallOpts {
        tier: None,
        present_models: Some(&present),
    };
    assert!(
        !plan_whisper_install(&caps(8.0), &opts)
            .unwrap()
            .already_installed
    );
    let opts = InstallOpts {
        tier: Some(WhisperTier::Base),
        present_models: Some(&present),
    };
    assert!(
        plan_whisper_install(&caps(8.0), &opts)
            .unwrap()
            .already_installed
    );
}

#[test]
fn char_whisper_install_plan_from_specs_equals_capability_then_plan() {
    for r in [0.0, 1.0, 2.0, 3.0, 4.0, 8.0, 512.0] {
        for t in [None, Some(WhisperTier::Base), Some(WhisperTier::Medium)] {
            let o = InstallOpts {
                tier: t,
                present_models: None,
            };
            assert_eq!(
                plan_from_specs(&mac(r), &o),
                plan_whisper_install(&caps(r), &o)
            );
        }
    }
}

#[test]
fn char_whisper_install_offered_recommendation_ladder() {
    assert_eq!(offered_recommendation(&caps(2.5)), Some(WhisperTier::Tiny));
    assert_eq!(offered_recommendation(&caps(3.0)), Some(WhisperTier::Tiny));
    assert_eq!(offered_recommendation(&caps(4.0)), Some(WhisperTier::Base));
    assert_eq!(offered_recommendation(&caps(6.0)), Some(WhisperTier::Small));
    // Only an unoffered tier runnable (hand-built) -> None.
    let c = WhisperCapability {
        capable: true,
        recommended: Some(WhisperTier::Medium),
        tiers: vec![TierCapability {
            tier: WhisperTier::Medium,
            runnable: true,
            comfortable: true,
            reason: String::new(),
        }],
        summary: String::new(),
    };
    assert_eq!(offered_recommendation(&c), None);
}

#[test]
fn char_whisper_install_is_offered_tier_and_default() {
    assert_eq!(DEFAULT_WHISPER_TIER, WhisperTier::Tiny);
    let got: Vec<bool> = WHISPER_TIERS.iter().map(|t| is_offered_tier(*t)).collect();
    assert_eq!(got, [true, true, true, false, false]);
}

#[test]
fn char_whisper_install_catalog_lookup_and_file_names() {
    for t in WHISPER_TIERS {
        assert_eq!(whisper_model(t).tier, t);
    }
    assert_eq!(WHISPER_MODELS.len(), 5);
    assert_eq!(whisper_model(WhisperTier::LargeTurbo).approx_mb, 1620);
    assert!(whisper_model(WhisperTier::LargeTurbo).multilingual);
    assert_eq!(
        whisper_model_file_names(),
        [
            "ggml-tiny.en.bin",
            "ggml-base.en.bin",
            "ggml-small.en.bin",
            "ggml-medium.en.bin",
            "ggml-large-v3-turbo.bin"
        ]
    );
}

#[test]
fn char_whisper_install_integrity_reasons_and_floor() {
    let small = looks_like_whisper_model(&[0], 1024, 148.0);
    assert_eq!(
        small.reason,
        Some("download is far smaller than expected (incomplete or an error page)")
    );
    let json = looks_like_whisper_model(&[0x7b], BIG, 148.0);
    assert!(!json.ok);
    assert_eq!(
        json.reason,
        Some("the download looks like an HTML/JSON error page, not model weights")
    );
    assert_eq!(looks_like_whisper_model(&[0], BIG, 148.0).reason, None);
    // floor = floor(148 * 1024 * 1024 * 0.5) = 77594624, inclusive.
    assert!(!looks_like_whisper_model(&[0], 77_594_623, 148.0).ok);
    assert!(looks_like_whisper_model(&[0], 77_594_624, 148.0).ok);
    // floor never drops under 1_000_000.
    assert!(!looks_like_whisper_model(&[0], 999_999, 0.0).ok);
    assert!(looks_like_whisper_model(&[0], 1_000_000, 0.0).ok);
    // Empty head (TS head[0] undefined) passes the shape check.
    assert!(looks_like_whisper_model(&[], BIG, 148.0).ok);
    // Only the FIRST byte is inspected.
    assert!(looks_like_whisper_model(&[0x00, 0x3c], BIG, 148.0).ok);
}

#[test]
fn char_whisper_install_plan_json_shape() {
    let p = plan_whisper_install(&caps(8.0), &InstallOpts::default()).unwrap();
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["tier"], "tiny");
    assert_eq!(v["alreadyInstalled"], false);
    assert_eq!(v["model"]["fileName"], "ggml-tiny.en.bin");
    assert_eq!(v["model"]["approxMB"], 78);
}
