// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `harness/voice/resample.test.ts`.
use lucid_media::resample::{MAX_RESAMPLED_SAMPLES, pcm16_to_mono_float, resample_linear_pcm};

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "small test signal"
)]
fn tone(hz: f64, rate: f64, seconds: f64) -> Vec<f32> {
    let n = (rate * seconds).round() as usize;
    (0..n)
        .map(|i| (0.8 * (std::f64::consts::TAU * hz * i as f64 / rate).sin()) as f32)
        .collect()
}

fn zero_crossings(x: &[f32]) -> u32 {
    u32::try_from(
        x.windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count(),
    )
    .expect("small")
}

fn rms(x: &[f32]) -> f64 {
    let e: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (e / f64::from(u32::try_from(x.len().max(1)).expect("small"))).sqrt()
}

#[test]
fn ts_resample_24k_tone_to_16k_keeps_frequency_and_amplitude() {
    let input = tone(1000.0, 24000.0, 1.0);
    let out = resample_linear_pcm(&input, 24000.0, 16000.0).expect("resample");
    assert_eq!(out.len(), 16000);
    let crossings = f64::from(zero_crossings(&out[1600..14400]));
    assert!((crossings - 1600.0).abs() / 1600.0 <= 0.02, "{crossings}");
    let ratio = rms(&out[1600..14400]) / rms(&input[2400..21600]);
    assert!(ratio > 0.97 && ratio < 1.03, "{ratio}");
}

#[test]
fn ts_resample_a_tone_above_the_target_nyquist_is_attenuated_by_40_db() {
    let input = tone(10000.0, 24000.0, 1.0);
    let out = resample_linear_pcm(&input, 24000.0, 16000.0).expect("resample");
    let in_db = 20.0 * rms(&input[2400..21600]).log10();
    let out_db = 20.0 * (rms(&out[1600..14400]) + 1e-12).log10();
    assert!(in_db - out_db >= 40.0, "{}", in_db - out_db);
}

#[test]
fn ts_resample_48k_to_16k_decimates_a_2khz_tone_cleanly() {
    let out = resample_linear_pcm(&tone(2000.0, 48000.0, 0.5), 48000.0, 16000.0).expect("resample");
    assert_eq!(out.len(), 8000);
    let crossings = f64::from(zero_crossings(&out[800..7200]));
    assert!((crossings - 1600.0).abs() / 1600.0 <= 0.02, "{crossings}");
}

#[test]
fn ts_resample_equal_rates_return_a_copy() {
    let input = tone(440.0, 16000.0, 0.1);
    let out = resample_linear_pcm(&input, 16000.0, 16000.0).expect("resample");
    assert_ne!(out.as_ptr(), input.as_ptr());
    assert_eq!(out, input);
}

#[test]
fn ts_resample_empty_input_and_absurd_rates() {
    let empty = resample_linear_pcm(&[], 48000.0, 16000.0).expect("empty");
    assert_eq!(empty, Vec::<f32>::new());
    for (from, to) in [
        (0.0, 16000.0),
        (16000.0, f64::NAN),
        (-1.0, 16000.0),
        (f64::INFINITY, 1.0),
    ] {
        let err = resample_linear_pcm(&[0.0; 10], from, to).expect_err("refused");
        assert!(err.to_string().contains("positive"), "{err}");
    }
}

#[test]
fn ts_resample_48k_stereo_pcm16_to_mono_float_averages_and_scales() {
    let mut bytes = Vec::new();
    for (l, r) in [(16384_i16, -16384_i16), (32767, 32767), (-32768, 0)] {
        bytes.extend_from_slice(&l.to_le_bytes());
        bytes.extend_from_slice(&r.to_le_bytes());
    }
    bytes.push(0);
    let mono = pcm16_to_mono_float(&bytes, 2).expect("mono");
    assert_eq!(mono.len(), 3);
    assert!(mono[0].abs() < 1e-6);
    assert!((mono[1] - 32767.0 / 32768.0).abs() < 1e-6);
    assert!((mono[2] + 0.5).abs() < 1e-6);
    assert_eq!(
        pcm16_to_mono_float(&bytes[4..12], 2).expect("view"),
        mono[1..3]
    );
    assert_eq!(pcm16_to_mono_float(&bytes, 1).expect("mono").len(), 6);
    let err = pcm16_to_mono_float(&bytes, 0).expect_err("zero channels");
    assert!(err.to_string().contains("channels"), "{err}");
}

#[test]
fn char_resample_a_hostile_wav_rate_is_refused_before_allocating() {
    // A WAV header can claim 4294967295 Hz (a 9 GB kernel table) or 1 Hz (a huge output).
    for (from, to) in [(4_294_967_295.0, 16000.0), (1.0, 16000.0)] {
        assert!(
            resample_linear_pcm(&vec![0.0; 100_000], from, to).is_err(),
            "{from}"
        );
    }
    const { assert!(MAX_RESAMPLED_SAMPLES >= 16000 * 3600) }; // an hour of speech still fits
}
