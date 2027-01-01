// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_capability.test.ts` plus characterization tests (`char_*`).
use lucid_media::whisper_capability::{
    Accel, MachineSpecs, WHISPER_TIERS, WhisperCapability, WhisperTier, whisper_capability,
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

fn tier(c: &WhisperCapability, t: WhisperTier) -> &lucid_media::whisper_capability::TierCapability {
    c.tiers
        .iter()
        .find(|x| x.tier == t)
        .expect("every tier is judged")
}

#[test]
fn ts_whisper_capability_a_tiny_machine_can_still_run_the_smallest_tier() {
    let c = whisper_capability(&mac(2.0));
    assert!(c.capable);
    assert_eq!(c.recommended, Some(WhisperTier::Tiny));
    assert!(tier(&c, WhisperTier::Tiny).runnable);
    assert!(!tier(&c, WhisperTier::Small).runnable);
}

#[test]
fn ts_whisper_capability_a_very_constrained_machine_1gb_is_not_capable() {
    let c = whisper_capability(&mac(1.0));
    assert!(!c.capable);
    assert_eq!(c.recommended, None);
}

#[test]
fn ts_whisper_capability_an_8gb_machine_recommends_small_comfortable_can_run_medium_but_not_comfortably()
 {
    let c = whisper_capability(&mac(8.0));
    assert_eq!(c.recommended, Some(WhisperTier::Small));
    let medium = tier(&c, WhisperTier::Medium);
    assert!(medium.runnable);
    assert!(!medium.comfortable);
}

#[test]
fn ts_whisper_capability_a_workstation_m3_ultra_512gb_recommends_the_largest_tier() {
    let c = whisper_capability(&mac(512.0));
    assert_eq!(c.recommended, Some(WhisperTier::LargeTurbo));
    assert!(c.tiers.iter().all(|t| t.runnable && t.comfortable));
    assert!(c.summary.contains("large-turbo"));
}

#[test]
fn ts_whisper_capability_unknown_ram_0_degrades_to_not_capable_rather_than_guessing_yes() {
    assert!(!whisper_capability(&mac(0.0)).capable);
}

// ---- characterization ----

#[test]
fn char_whisper_capability_tiers_listed_in_order_with_ts_ids() {
    let c = whisper_capability(&mac(8.0));
    let got: Vec<WhisperTier> = c.tiers.iter().map(|t| t.tier).collect();
    assert_eq!(got, WHISPER_TIERS.to_vec());
    let ids: Vec<&str> = WHISPER_TIERS.iter().map(|t| t.as_str()).collect();
    assert_eq!(ids, ["tiny", "base", "small", "medium", "large-turbo"]);
    assert_eq!(
        serde_json::to_value(WhisperTier::LargeTurbo).unwrap(),
        "large-turbo"
    );
}

#[test]
fn char_whisper_capability_reason_strings() {
    let c = whisper_capability(&mac(8.0));
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "runs comfortably (~3GB+ RAM)"
    );
    assert_eq!(
        tier(&c, WhisperTier::Medium).reason,
        "runs, but tight (< ~12GB RAM)"
    );
    assert_eq!(
        tier(&c, WhisperTier::LargeTurbo).reason,
        "runs, but tight (< ~16GB RAM)"
    );
    let c = whisper_capability(&mac(3.0));
    assert_eq!(
        tier(&c, WhisperTier::Small).reason,
        "needs ~4GB+ RAM (have 3GB)"
    );
}

#[test]
fn char_whisper_capability_unknown_ram_reason_says_unknown() {
    let c = whisper_capability(&mac(0.0));
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "needs ~2GB+ RAM (have unknown)"
    );
    assert_eq!(
        c.summary,
        "This machine may be too constrained for on-device Whisper (needs ~2GB+ free RAM)."
    );
}

#[test]
fn char_whisper_capability_nan_ram_is_treated_as_zero() {
    let c = whisper_capability(&mac(f64::NAN));
    assert!(!c.capable);
    assert_eq!(c.recommended, None);
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "needs ~2GB+ RAM (have unknown)"
    );
    let c = whisper_capability(&mac(f64::INFINITY));
    assert!(!c.capable, "Number.isFinite(Infinity) is false -> 0");
}

#[test]
fn char_whisper_capability_ram_is_rounded_half_up_like_math_round() {
    // 1.5 is truthy and Math.round(1.5) = 2.
    let c = whisper_capability(&mac(1.5));
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "needs ~2GB+ RAM (have 2GB)"
    );
    // 0.4 is truthy, Math.round(0.4) = 0 -> "0GB", not "unknown".
    let c = whisper_capability(&mac(0.4));
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "needs ~2GB+ RAM (have 0GB)"
    );
    // Math.round(-2.5) = -2 (rounds toward +inf on .5), not -3.
    let c = whisper_capability(&mac(-2.5));
    assert_eq!(
        tier(&c, WhisperTier::Tiny).reason,
        "needs ~2GB+ RAM (have -2GB)"
    );
}

#[test]
fn char_whisper_capability_summary_formats() {
    assert_eq!(
        whisper_capability(&mac(15.5)).summary,
        "16GB RAM · arm64 · metal - recommended model: medium"
    );
    let mut s = mac(16.0);
    s.accel = Some(Accel::Cpu);
    s.arch = "x64".into();
    assert_eq!(
        whisper_capability(&s).summary,
        "16GB RAM · x64 - recommended model: large-turbo"
    );
    s.accel = None;
    assert_eq!(
        whisper_capability(&s).summary,
        "16GB RAM · x64 - recommended model: large-turbo"
    );
    s.accel = Some(Accel::Cuda);
    assert_eq!(
        whisper_capability(&s).summary,
        "16GB RAM · x64 · cuda - recommended model: large-turbo"
    );
}

#[test]
fn char_whisper_capability_recommendation_ladder() {
    let rec = |r: f64| whisper_capability(&mac(r)).recommended;
    assert_eq!(rec(2.5), Some(WhisperTier::Tiny)); // none comfortable -> smallest runnable
    assert_eq!(rec(3.0), Some(WhisperTier::Tiny));
    assert_eq!(rec(4.0), Some(WhisperTier::Base));
    assert_eq!(rec(6.0), Some(WhisperTier::Small));
    assert_eq!(rec(12.0), Some(WhisperTier::Medium));
    assert_eq!(rec(16.0), Some(WhisperTier::LargeTurbo));
    assert_eq!(rec(1.999), None);
}

#[test]
fn char_whisper_capability_specs_json_shape() {
    let s: MachineSpecs = serde_json::from_value(serde_json::json!({
        "arch": "x64", "platform": "linux", "totalRamGB": 8, "cpuCores": 4
    }))
    .unwrap();
    assert_eq!(s.accel, None);
    assert_eq!(s.total_ram_gb, 8.0);
    assert!(
        whisper_capability(&s).capable,
        "absent accel is cpu, 8GB capable"
    );
}
