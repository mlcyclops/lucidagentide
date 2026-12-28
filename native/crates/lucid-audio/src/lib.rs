// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-audio`: playback of synthesized speech and microphone capture.
//!
//! Replaces the `<audio>` element and `getUserMedia` of `desktop/renderer/speech_queue.ts` and
//! `dictation_mic.ts`. Nothing is opened until [`Audio::play`] or [`Audio::record`] is called, and
//! dropping the returned handle releases the device.
//!
//! ponytail: no echo cancellation, noise suppression or gain control (the browser did those);
//! add a processing crate here if a speaker-to-mic loop shows up in conversation mode.

use std::fmt;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use rodio::source::EmptyCallback;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source as _};

/// Why a device could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioError {
    /// There is no such device on this machine.
    NoDevice,
    /// The device exists and could not be opened (for a microphone: permission or in use).
    Blocked(String),
    /// The audio bytes could not be decoded.
    Decode(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDevice => f.write_str("no audio device"),
            Self::Blocked(e) => write!(f, "the audio device could not be opened: {e}"),
            Self::Decode(e) => write!(f, "the audio could not be decoded: {e}"),
        }
    }
}

impl std::error::Error for AudioError {}

/// Called once when a clip reaches its end, from the audio thread.
pub type Done = Box<dyn Fn() + Send>;

/// A clip that is playing; dropping it stops the sound and releases the output device.
pub trait Playing: fmt::Debug {}

/// An open microphone; dropping it releases the device.
pub trait Recording: fmt::Debug {
    /// The mono samples heard since the last call.
    fn take(&mut self) -> Vec<f32>;
    /// Samples per second of [`Recording::take`].
    fn rate(&self) -> u32;
}

/// The sound card. Tests pass their own.
pub trait Audio: fmt::Debug {
    /// Plays one MP3 or WAV clip.
    ///
    /// # Errors
    ///
    /// When no output device opens or the bytes do not decode.
    fn play(&self, clip: Vec<u8>, done: Done) -> Result<Box<dyn Playing>, AudioError>;

    /// Opens the default microphone.
    ///
    /// # Errors
    ///
    /// When there is none, or it cannot be opened.
    fn record(&self) -> Result<Box<dyn Recording>, AudioError>;
}

/// The default devices of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl Audio for System {
    fn play(&self, clip: Vec<u8>, done: Done) -> Result<Box<dyn Playing>, AudioError> {
        let source =
            Decoder::new(Cursor::new(clip)).map_err(|e| AudioError::Decode(e.to_string()))?;
        let mut sink = DeviceSinkBuilder::open_default_sink()
            .map_err(|e| AudioError::Blocked(e.to_string()))?;
        sink.log_on_drop(false);
        let player = Player::connect_new(sink.mixer());
        player.append(source);
        player.append(EmptyCallback::new(done));
        Ok(Box::new(SystemPlaying {
            _player: player,
            _sink: sink,
        }))
    }

    fn record(&self) -> Result<Box<dyn Recording>, AudioError> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (into, halt) = (Arc::clone(&heard), Arc::clone(&stop));
        // The stream is not `Send` on every platform, so the thread that opens it also reads it.
        std::thread::Builder::new()
            .name("lucid-mic".to_owned())
            .spawn(move || capture(&ready_tx, &into, &halt))
            .map_err(|e| AudioError::Blocked(e.to_string()))?;
        let rate = ready_rx
            .recv()
            .map_err(|_| AudioError::Blocked("the capture thread ended".to_owned()))??;
        Ok(Box::new(SystemRecording { heard, stop, rate }))
    }
}

struct SystemPlaying {
    // Field order: the player goes before the stream it feeds.
    _player: Player,
    _sink: MixerDeviceSink,
}

impl fmt::Debug for SystemPlaying {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SystemPlaying")
    }
}

impl Playing for SystemPlaying {}

#[derive(Debug)]
struct SystemRecording {
    heard: Arc<Mutex<Vec<f32>>>,
    stop: Arc<AtomicBool>,
    rate: u32,
}

impl Recording for SystemRecording {
    fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut *self.heard.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn rate(&self) -> u32 {
        self.rate
    }
}

impl Drop for SystemRecording {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Reads the default microphone into `into` until `stop`; reports the sample rate, or why not.
fn capture(
    ready: &mpsc::Sender<Result<u32, AudioError>>,
    into: &Mutex<Vec<f32>>,
    stop: &AtomicBool,
) {
    use rodio::microphone::MicrophoneBuilder;
    let opened = MicrophoneBuilder::new()
        .default_device()
        .map_err(|_| AudioError::NoDevice)
        .and_then(|b| {
            b.default_config()
                .map_err(|e| AudioError::Blocked(e.to_string()))
        })
        .and_then(|b| {
            b.open_stream()
                .map_err(|e| AudioError::Blocked(e.to_string()))
        });
    let mic = match opened {
        Ok(mic) => mic,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let channels = usize::from(mic.channels().get());
    if ready.send(Ok(mic.sample_rate().get())).is_err() {
        return;
    }
    // About 10 ms between two looks at `stop`.
    let block = channels * usize::try_from(mic.sample_rate().get() / 100).unwrap_or(480);
    let mut mic = mic;
    let mut frames = Vec::with_capacity(block);
    while !stop.load(Ordering::Acquire) {
        frames.clear();
        frames.extend(mic.by_ref().take(block));
        if frames.is_empty() {
            return; // the device went away
        }
        let mono = mix_down(&frames, channels);
        into.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(mono);
    }
}

/// Interleaved frames averaged to one channel.
fn mix_down(frames: &[f32], channels: usize) -> impl Iterator<Item = f32> {
    let n = channels.max(1);
    let inverse = 1.0 / f32::from(u16::try_from(n).unwrap_or(u16::MAX));
    frames
        .chunks_exact(n)
        .map(move |f| f.iter().sum::<f32>() * inverse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames_are_averaged_and_a_half_frame_is_left_out() {
        let mono: Vec<f32> = mix_down(&[1.0, 0.0, -1.0, -1.0, 0.5], 2).collect();
        assert_eq!(mono, [0.5, -1.0]);
    }

    #[test]
    fn bytes_that_are_no_clip_are_refused_before_a_device_is_opened() {
        let got = System.play(b"not audio".to_vec(), Box::new(|| {}));
        assert!(matches!(got, Err(AudioError::Decode(_))), "{got:?}");
    }
}
