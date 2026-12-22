// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Fluid dictation: the utterance timing machine, transcript merge, failure wording, waveform helpers and
//! the PCM to WAV encode.
//!
//! Port of `desktop/renderer/dictation.ts` (P-STT.3, P-STT.4). Pure: the mic is driven by the view.

use std::borrow::Cow;

/// Whisper's native input sample rate.
pub const WHISPER_SAMPLE_RATE: u32 = 16_000;

/// The machine's thresholds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DictationTuning {
    /// RMS level at or above which a frame is speech.
    pub voice_level: f64,
    /// Pause that ends an utterance.
    pub flush_silence_ms: f64,
    /// Silence that ends the session.
    pub auto_stop_silence_ms: f64,
    /// Speech needed before a segment is worth flushing.
    pub min_speech_ms: f64,
    /// Longest continuous segment.
    pub max_segment_ms: f64,
}

/// The shipped thresholds.
pub const DICTATION_DEFAULTS: DictationTuning = DictationTuning {
    voice_level: 0.045,
    flush_silence_ms: 800.0,
    auto_stop_silence_ms: 3000.0,
    min_speech_ms: 300.0,
    max_segment_ms: 10_000.0,
};

/// The machine's state; `Default` is a fresh session.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DictationState {
    /// Speech in the current segment.
    pub seg_ms: f64,
    /// Continuous silence.
    pub silence_ms: f64,
    /// An utterance waits to be transcribed.
    pub pending_speech: bool,
    /// Any speech this session.
    pub ever_spoke: bool,
}

/// What the driver does after a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DictationAction {
    /// Keep going.
    Keep,
    /// Transcribe the current clip and start the next.
    Flush,
    /// End the session.
    Stop,
}

/// A transcribe result.
#[derive(Clone, Copy, Debug)]
pub struct SttResult<'a> {
    /// The transcript.
    pub text: &'a str,
    /// The backend's note.
    pub note: Option<&'a str>,
}

/// Advances the machine by `dt_ms` at audio `level`.
pub fn dictation_tick(
    s: DictationState,
    level: f64,
    dt_ms: f64,
    tune: &DictationTuning,
) -> (DictationAction, DictationState) {
    let next = |seg_ms, silence_ms, pending_speech, ever_spoke| DictationState {
        seg_ms,
        silence_ms,
        pending_speech,
        ever_spoke,
    };
    if level >= tune.voice_level {
        let seg_ms = s.seg_ms + dt_ms;
        // Very long continuous speech: flush a chunk mid-stream, keep listening.
        if seg_ms >= tune.max_segment_ms {
            return (DictationAction::Flush, next(0.0, 0.0, false, true));
        }
        return (DictationAction::Keep, next(seg_ms, 0.0, true, true));
    }
    let silence_ms = s.silence_ms + dt_ms;
    // Hands-free stop, only once the user has actually spoken.
    if s.ever_spoke && silence_ms >= tune.auto_stop_silence_ms {
        return (
            DictationAction::Stop,
            next(0.0, silence_ms, false, s.ever_spoke),
        );
    }
    // Enough speech, then a short pause: flush once per pause.
    if s.pending_speech && s.seg_ms >= tune.min_speech_ms && silence_ms >= tune.flush_silence_ms {
        return (
            DictationAction::Flush,
            next(0.0, silence_ms, false, s.ever_spoke),
        );
    }
    (DictationAction::Keep, DictationState { silence_ms, ..s })
}

/// Appends an utterance with exactly one separating space.
pub fn merge_transcript(current: &str, chunk: &str) -> String {
    let chunk = chunk.trim();
    if chunk.is_empty() {
        return current.to_owned();
    }
    let base = current.trim_end();
    if base.is_empty() {
        chunk.to_owned()
    } else {
        format!("{base} {chunk}")
    }
}

/// The warning for a failed utterance; `None` for text or genuine silence. `result` `None` means the request failed.
pub fn stt_failure_message<'a>(result: Option<&SttResult<'a>>) -> Option<&'a str> {
    let Some(r) = result else {
        return Some("The transcription request failed. Check Settings \u{2192} Voice.");
    };
    if !r.text.trim().is_empty() {
        return None;
    }
    let note = r.note?;
    if note.starts_with("Add your ElevenLabs") {
        return Some(note);
    }
    // Every backend failure note says "unavailable"; anything else is genuine silence.
    note.as_bytes()
        .windows("unavailable".len())
        .any(|w| w.eq_ignore_ascii_case(b"unavailable"))
        .then_some(
            "No speech-to-text server answered. Start Local Whisper in Settings \u{2192} Voice (Install & start), or point the Whisper URL at a running server.",
        )
}

/// Appends a level sample, keeping at most `cap`.
pub fn push_wave(hist: &mut Vec<f64>, level: f64, cap: usize) {
    hist.push(level);
    hist.drain(..hist.len().saturating_sub(cap));
}

/// Bar height fraction for a level.
pub fn wave_height(level: f64) -> f64 {
    (level.max(0.0) * 14.0).sqrt().min(1.0)
}

/// `m:ss`; negative or non-finite reads `0:00`.
pub fn wave_clock(ms: f64) -> String {
    let secs = if ms.is_finite() && ms > 0.0 {
        (ms / 1000.0).floor()
    } else {
        0.0
    };
    format!("{}:{:02}", (secs / 60.0).floor(), secs % 60.0)
}

/// Averages channels into one; a single channel is borrowed.
pub fn downmix_mono<'a>(channels: &[&'a [f32]]) -> Cow<'a, [f32]> {
    match channels {
        [] => Cow::Owned(Vec::new()),
        [mono] => Cow::Borrowed(mono),
        [first, ..] => {
            let count = f64::from(u32::try_from(channels.len()).unwrap_or(u32::MAX));
            Cow::Owned(
                (0..first.len())
                    .map(|i| {
                        let sum: f64 = channels
                            .iter()
                            .map(|c| c.get(i).map_or(0.0, |&v| f64::from(v)))
                            .sum();
                        narrow(sum / count)
                    })
                    .collect(),
            )
        }
    }
}

/// Linear resample; borrowed when nothing changes.
pub fn resample_linear(samples: &[f32], from_rate: u32, to_rate: u32) -> Cow<'_, [f32]> {
    if from_rate == to_rate || samples.is_empty() || from_rate == 0 || to_rate == 0 {
        return Cow::Borrowed(samples);
    }
    let (from, to) = (u64::from(from_rate), u64::from(to_rate));
    let len = u64::try_from(samples.len()).unwrap_or(u64::MAX);
    let out_len = ((len * to + from / 2) / from).max(1);
    let last = samples.len() - 1;
    // Integer positions: no drift over long clips.
    Cow::Owned(
        (0..out_len)
            .map(|i| {
                let pos = i * from;
                let i0 = usize::try_from(pos / to).map_or(last, |v| v.min(last));
                let i1 = (i0 + 1).min(last);
                let frac = f64::from(u32::try_from(pos % to).unwrap_or(0)) / f64::from(to_rate);
                narrow(f64::from(samples[i0]) * (1.0 - frac) + f64::from(samples[i1]) * frac)
            })
            .collect(),
    )
}

/// A 16-bit mono PCM WAV file.
pub fn encode_wav_pcm16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let data_bytes = u32::try_from(data_len).unwrap_or(u32::MAX);
    let mut wav = Vec::with_capacity(44 + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&data_bytes.saturating_add(36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&sample_rate.saturating_mul(2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        let s = f64::from(sample.clamp(-1.0, 1.0));
        let scaled = if s < 0.0 { s * 32768.0 } else { s * 32767.0 };
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "truncates toward zero like DataView.setInt16; in range after the clamp"
        )]
        let pcm = scaled as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }
    wav
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "f64 to f32 has no From; Float32Array rounds the same way"
    )]
    let out = v as f32;
    out
}
