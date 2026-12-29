// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One hands-free dictation session (`dictation_mic.ts`): microphone samples in, clips to
//! transcribe out. The timing rules are [`crate::dictation`].

use std::fmt;

use egui::{Color32, Sense, Ui, pos2, vec2};
use lucid_audio::Recording;
use lucid_ui_kit::look::look;
use lucid_ui_kit::type_scale::CAPTION;

use crate::dictation::{
    DICTATION_DEFAULTS, DictationAction, DictationState, WHISPER_SAMPLE_RATE, dictation_tick,
    encode_wav_pcm16, push_wave, resample_linear, wave_clock, wave_height,
};

/// One look at the level.
const TICK_MS: f64 = 50.0;
/// One waveform bar.
const BAR_MS: f64 = 100.0;
/// Bars kept.
const BARS: usize = 60;
/// Silence kept ahead of the first word of a clip, so the word's start is not lost.
const LEAD_S: usize = 1;

/// A microphone that is listening.
pub(crate) struct Session {
    mic: Box<dyn Recording>,
    state: DictationState,
    /// Samples not yet given to a tick.
    rest: Vec<f32>,
    /// The clip being heard.
    segment: Vec<f32>,
    voiced: bool,
    wave: Vec<f64>,
    peak: f64,
    bar_ms: f64,
    elapsed_ms: f64,
}

impl fmt::Debug for Session {
    /// What was said stays out of logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("elapsed_ms", &self.elapsed_ms)
            .finish_non_exhaustive()
    }
}

/// What a [`Session::poll`] heard.
#[derive(Debug, Default)]
pub(crate) struct Heard {
    /// WAV files to transcribe, oldest first.
    pub clips: Vec<Vec<u8>>,
    /// A long silence ended the session.
    pub silent: bool,
}

impl Session {
    pub(crate) fn new(mic: Box<dyn Recording>) -> Self {
        Self {
            mic,
            state: DictationState::default(),
            rest: Vec::new(),
            segment: Vec::new(),
            voiced: false,
            wave: Vec::new(),
            peak: 0.0,
            bar_ms: 0.0,
            elapsed_ms: 0.0,
        }
    }

    /// Takes what the microphone heard since the last call.
    pub(crate) fn poll(&mut self) -> Heard {
        let mut heard = Heard::default();
        let rate = usize::try_from(self.mic.rate()).unwrap_or(usize::MAX);
        let tick = (rate / 20).max(1);
        self.rest.append(&mut self.mic.take());
        let mut used = 0;
        while self.rest.len() - used >= tick {
            let frame = &self.rest[used..used + tick];
            used += tick;
            let level = rms(frame);
            self.segment.extend_from_slice(frame);
            self.voiced |= level >= DICTATION_DEFAULTS.voice_level;
            if !self.voiced {
                let keep = rate.saturating_mul(LEAD_S);
                self.segment
                    .drain(..self.segment.len().saturating_sub(keep));
            }
            self.elapsed_ms += TICK_MS;
            self.peak = self.peak.max(level);
            self.bar_ms += TICK_MS;
            if self.bar_ms >= BAR_MS {
                push_wave(&mut self.wave, self.peak, BARS);
                (self.peak, self.bar_ms) = (0.0, 0.0);
            }
            let (action, next) = dictation_tick(self.state, level, TICK_MS, &DICTATION_DEFAULTS);
            self.state = next;
            match action {
                DictationAction::Flush => heard.clips.extend(self.cut()),
                DictationAction::Stop => {
                    heard.silent = true;
                    heard.clips.extend(self.cut());
                    break;
                }
                _ => {}
            }
        }
        self.rest.drain(..used);
        heard
    }

    /// Ends the session and releases the microphone: the last clip, if anyone spoke in it.
    pub(crate) fn finish(mut self) -> Option<Vec<u8>> {
        self.cut()
    }

    /// The clip heard so far as a 16 kHz WAV; `None` when it holds no speech.
    fn cut(&mut self) -> Option<Vec<u8>> {
        let segment = std::mem::take(&mut self.segment);
        std::mem::take(&mut self.voiced).then(|| {
            let samples = resample_linear(&segment, self.mic.rate(), WHISPER_SAMPLE_RATE);
            encode_wav_pcm16(&samples, WHISPER_SAMPLE_RATE)
        })
    }

    /// `.mic-wave`: scrolling bars, red at speech level, and the elapsed clock.
    pub(crate) fn wave_ui(&self, ui: &mut Ui) {
        let l = look(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(vec2(96.0, 26.0), Sense::hover());
        let mut x = rect.right() - 2.0;
        for level in self.wave.iter().rev() {
            if x < rect.left() {
                break;
            }
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "a bar height in 0..=24 points"
            )]
            let h = (wave_height(*level) as f32 * 24.0).max(2.0);
            let color: Color32 = if *level >= DICTATION_DEFAULTS.voice_level {
                l.red
            } else {
                l.txt_4
            };
            ui.painter().vline(
                x,
                rect.center().y - h / 2.0..=rect.center().y + h / 2.0,
                (2.0, color),
            );
            x -= 3.0;
        }
        ui.painter().hline(
            rect.x_range(),
            pos2(rect.left(), rect.bottom()).y,
            (1.0, l.line),
        );
        CAPTION.line_label(ui, &wave_clock(self.elapsed_ms), l.txt_3);
    }
}

fn rms(frame: &[f32]) -> f64 {
    let sum: f64 = frame.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    (sum / f64::from(u32::try_from(frame.len()).unwrap_or(u32::MAX))).sqrt()
}
