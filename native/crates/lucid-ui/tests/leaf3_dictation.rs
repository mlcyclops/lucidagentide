// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `dictation.test.ts`.

use std::borrow::Cow;

use lucid_ui::dictation::{
    DICTATION_DEFAULTS, DictationAction, DictationState, SttResult, WHISPER_SAMPLE_RATE,
    dictation_tick, downmix_mono, encode_wav_pcm16, merge_transcript, push_wave, resample_linear,
    stt_failure_message, wave_clock, wave_height,
};

const LOUD: f64 = 0.2;
const QUIET: f64 = 0.0;

fn drive(mut s: DictationState, level: f64, ms: u32) -> (DictationState, Vec<DictationAction>) {
    let mut actions = Vec::new();
    for _ in (0..ms).step_by(100) {
        let (action, next) = dictation_tick(s, level, 100.0, &DICTATION_DEFAULTS);
        s = next;
        if action != DictationAction::Keep {
            actions.push(action);
        }
    }
    (s, actions)
}

#[test]
fn merge_uses_one_space() {
    assert_eq!(
        merge_transcript("Fix the auth guard", "and run the tests."),
        "Fix the auth guard and run the tests."
    );
    assert_eq!(merge_transcript("", "Hello there."), "Hello there.");
    assert_eq!(merge_transcript("keep me", "   "), "keep me");
    assert_eq!(merge_transcript("keep me \n", " go "), "keep me go");
    assert_eq!(merge_transcript("  ", "go"), "go");
}

#[test]
fn one_flush_per_utterance() {
    let (s, _) = drive(DictationState::default(), LOUD, 1000);
    let (_, actions) = drive(s, QUIET, 800);
    assert_eq!(actions, [DictationAction::Flush]);
}

#[test]
fn a_blip_is_ignored() {
    let (s, _) = drive(DictationState::default(), LOUD, 100);
    assert_eq!(drive(s, QUIET, 800).1.len(), 0);
}

#[test]
fn flushes_then_stops_after_long_silence() {
    let (s, _) = drive(DictationState::default(), LOUD, 600);
    let (end, actions) = drive(s, QUIET, 3000);
    assert_eq!(actions, [DictationAction::Flush, DictationAction::Stop]);
    assert_eq!(
        end,
        DictationState {
            seg_ms: 0.0,
            silence_ms: 3000.0,
            pending_speech: false,
            ever_spoke: true
        }
    );
}

#[test]
fn never_stops_before_the_first_word() {
    assert_eq!(drive(DictationState::default(), QUIET, 9000).1.len(), 0);
}

#[test]
fn long_speech_flushes_mid_stream() {
    let (s, actions) = drive(DictationState::default(), LOUD, 10_000);
    assert_eq!(actions, [DictationAction::Flush]);
    assert_eq!(
        s,
        DictationState {
            ever_spoke: true,
            ..DictationState::default()
        }
    );
}

#[test]
fn failures_are_named_silence_is_not() {
    let msg = |text, note| stt_failure_message(Some(&SttResult { text, note }));
    assert_eq!(
        stt_failure_message(None),
        Some("The transcription request failed. Check Settings \u{2192} Voice.")
    );
    let server = "No speech-to-text server answered. Start Local Whisper in Settings \u{2192} Voice (Install & start), or point the Whisper URL at a running server.";
    assert_eq!(
        msg("", Some("whisper.cpp STT unavailable (Unable to connect)")),
        Some(server)
    );
    assert_eq!(
        msg("", Some("STT Unavailable (fetch failed)")),
        Some(server)
    );
    let key =
        "Add your ElevenLabs API key (Settings \u{2192} Voice), or switch STT to offline Whisper.";
    assert_eq!(msg("", Some(key)), Some(key));
    assert_eq!(msg("hello world", Some("STT unavailable")), None);
    assert_eq!(
        msg("   ", Some("transcribed 2000 bytes via http://x/inference")),
        None
    );
    assert_eq!(msg("", None), None);
}

#[test]
fn waveform_helpers() {
    let mut h = Vec::new();
    for i in 0..7 {
        push_wave(&mut h, f64::from(i), 5);
    }
    assert_eq!(h, [2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(wave_height(0.0), 0.0);
    assert_eq!(wave_height(-1.0), 0.0);
    assert_eq!(wave_height(0.5), 1.0);
    assert!(wave_height(0.02) < wave_height(DICTATION_DEFAULTS.voice_level));
    assert!(wave_height(DICTATION_DEFAULTS.voice_level) > 0.5);
    assert_eq!(wave_clock(0.0), "0:00");
    assert_eq!(wave_clock(4_300.0), "0:04");
    assert_eq!(wave_clock(65_000.0), "1:05");
    assert_eq!(wave_clock(3_600_000.0), "60:00");
    assert_eq!(wave_clock(-50.0), "0:00");
    assert_eq!(wave_clock(f64::NAN), "0:00");
    assert_eq!(wave_clock(f64::INFINITY), "0:00");
}

#[test]
fn downmix_averages_and_borrows_mono() {
    assert_eq!(downmix_mono(&[]).len(), 0);
    let mono = [0.1, 0.2];
    assert!(matches!(downmix_mono(&[&mono]), Cow::Borrowed(b) if b.as_ptr() == mono.as_ptr()));
    assert_eq!(
        downmix_mono(&[&[1.0, 0.0, -1.0], &[0.0, 0.0, 1.0]]).as_ref(),
        [0.5, 0.0, 0.0]
    );
    assert_eq!(downmix_mono(&[&[1.0, 1.0], &[1.0]]).as_ref(), [1.0, 0.5]);
}

#[test]
fn resample_is_linear() {
    let s = [0.0, 0.5, 1.0, 0.5];
    assert!(matches!(
        resample_linear(&s, 16_000, 16_000),
        Cow::Borrowed(_)
    ));
    assert!(matches!(resample_linear(&s, 0, 16_000), Cow::Borrowed(_)));
    assert!(matches!(resample_linear(&s, 16_000, 0), Cow::Borrowed(_)));
    assert_eq!(resample_linear(&[], 48_000, 16_000).len(), 0);
    assert_eq!(resample_linear(&[0.0; 48], 48_000, 16_000).len(), 16);
    assert_eq!(
        resample_linear(&[0.0, 1.0], 1000, 2000).as_ref(),
        [0.0, 0.5, 1.0, 1.0]
    );
    assert_eq!(resample_linear(&[0.5], 48_000, 8_000).len(), 1);
}

#[test]
fn wav_header_and_clamped_samples() {
    let wav = encode_wav_pcm16(&[0.0, 1.0, -1.0, 2.0, -2.0], WHISPER_SAMPLE_RATE);
    let mut expected = Vec::new();
    expected.extend_from_slice(b"RIFF");
    expected.extend_from_slice(&46u32.to_le_bytes());
    expected.extend_from_slice(b"WAVEfmt ");
    expected.extend_from_slice(&16u32.to_le_bytes());
    expected.extend_from_slice(&1u16.to_le_bytes());
    expected.extend_from_slice(&1u16.to_le_bytes());
    expected.extend_from_slice(&16_000u32.to_le_bytes());
    expected.extend_from_slice(&32_000u32.to_le_bytes());
    expected.extend_from_slice(&2u16.to_le_bytes());
    expected.extend_from_slice(&16u16.to_le_bytes());
    expected.extend_from_slice(b"data");
    expected.extend_from_slice(&10u32.to_le_bytes());
    for s in [0i16, i16::MAX, i16::MIN, i16::MAX, i16::MIN] {
        expected.extend_from_slice(&s.to_le_bytes());
    }
    assert_eq!(wav, expected);
}
