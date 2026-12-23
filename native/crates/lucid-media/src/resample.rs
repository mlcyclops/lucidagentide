// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/voice/resample.ts` (ADR-0432): the scratch resampler that builds a speech model's
//! input. Windowed sinc (Blackman), low-passed at 95% of the smaller Nyquist.

use std::f64::consts::PI;
use std::fmt;

use crate::jsutil::js_round;

/// Taps on each side of the centre at unity ratio; scaled by from/to when downsampling.
const HALF_TAPS: f64 = 32.0;
/// Kernel table points per input sample.
const KERNEL_RES: f64 = 128.0;
/// Largest from/to accepted. The kernel grows with it; a WAV header can claim 4 GHz.
const MAX_STEP: f64 = 1024.0;
/// Longest output accepted (2.3 hours at 16 kHz). A WAV header can claim 1 Hz.
pub const MAX_RESAMPLED_SAMPLES: usize = 1 << 27;

/// Why a buffer could not be converted.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum ResampleError {
    /// A rate is zero, negative or not finite.
    Rates {
        /// Source rate.
        from: f64,
        /// Target rate.
        to: f64,
    },
    /// The ratio or the output is beyond [`MAX_RESAMPLED_SAMPLES`] or the largest kernel.
    TooLarge,
    /// PCM with zero channels.
    Channels,
}

impl fmt::Display for ResampleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rates { from, to } => write!(
                f,
                "resample rates must be positive finite numbers; got {from} -> {to}"
            ),
            Self::TooLarge => f.write_str("that resample is too large to run"),
            Self::Channels => {
                f.write_str("pcm16ToMonoFloat: channels must be a positive integer; got 0")
            }
        }
    }
}

impl std::error::Error for ResampleError {}

fn blackman_sinc(x: f64, cutoff: f64, half_taps: f64) -> f64 {
    let w = 0.42 + 0.5 * (PI * x / half_taps).cos() + 0.08 * (2.0 * PI * x / half_taps).cos();
    let y = 2.0 * cutoff * x;
    let sinc = if y == 0.0 {
        1.0
    } else {
        (PI * y).sin() / (PI * y)
    };
    2.0 * cutoff * sinc * w
}

/// Resample mono float PCM between positive rates. Equal rates return a copy. The output holds
/// `round(n * to / from)` samples.
///
/// # Errors
/// [`ResampleError`] for a bad rate, or a ratio or length too large to run.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "indices are checked against MAX_RESAMPLED_SAMPLES and MAX_STEP first; audio math is f64"
)]
pub fn resample_linear_pcm(input: &[f32], from: f64, to: f64) -> Result<Vec<f32>, ResampleError> {
    if !(from > 0.0 && to > 0.0 && from.is_finite() && to.is_finite()) {
        return Err(ResampleError::Rates { from, to });
    }
    #[expect(clippy::float_cmp, reason = "TS copies only on exactly equal rates")]
    if from == to {
        return Ok(input.to_vec());
    }
    let n = input.len();
    let out_len = js_round(n as f64 * to / from);
    let step = from / to; // input samples per output sample
    if out_len > MAX_RESAMPLED_SAMPLES as f64 || step > MAX_STEP {
        return Err(ResampleError::TooLarge);
    }
    let out_len = out_len as usize;
    let mut out = vec![0.0_f32; out_len];
    if n == 0 || out_len == 0 {
        return Ok(out);
    }
    let half_taps = if step > 1.0 {
        (HALF_TAPS * step).ceil()
    } else {
        HALF_TAPS
    };
    let cutoff = (from.min(to) / 2.0) * 0.95 / from; // cycles per input sample

    // Kernel for |x| in [0, half_taps] plus one guard point, which stays zero.
    let table_len = (half_taps * KERNEL_RES) as usize + 2;
    let mut table = vec![0.0_f64; table_len];
    for (i, slot) in table.iter_mut().take(table_len - 1).enumerate() {
        *slot = blackman_sinc(i as f64 / KERNEL_RES, cutoff, half_taps);
    }

    for (index, slot) in out.iter_mut().enumerate() {
        let time = index as f64 * step;
        let first = (time - half_taps).ceil().max(0.0) as usize;
        let last = (time + half_taps).floor().min((n - 1) as f64) as usize;
        let mut acc = 0.0;
        let mut weight_sum = 0.0;
        for (at, &sample) in input.iter().enumerate().take(last + 1).skip(first) {
            let point = (at as f64 - time).abs() * KERNEL_RES;
            let row = point as usize;
            let low = table[row];
            let weight = low + (table[row + 1] - low) * (point - row as f64);
            acc += f64::from(sample) * weight;
            weight_sum += weight;
        }
        *slot = if weight_sum == 0.0 {
            0.0
        } else {
            (acc / weight_sum) as f32
        };
    }
    Ok(out)
}

/// Interleaved 16-bit little-endian PCM to mono float in [-1, 1], channels averaged. A trailing partial
/// frame is dropped.
///
/// # Errors
/// [`ResampleError::Channels`] when `channels` is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a frame sum of at most 65535 i16 values is exact in f64; the result is an f32 sample"
)]
pub fn pcm16_to_mono_float(data: &[u8], channels: u16) -> Result<Vec<f32>, ResampleError> {
    if channels == 0 {
        return Err(ResampleError::Channels);
    }
    let scale = 1.0 / (32768.0 * f64::from(channels));
    Ok(data
        .chunks_exact(2 * usize::from(channels))
        .map(|frame| {
            let sum: i64 = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&s| i64::from(i16::from_le_bytes(s)))
                .sum();
            (sum as f64 * scale) as f32
        })
        .collect())
}
