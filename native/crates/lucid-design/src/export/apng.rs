// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Animated PNG and single-frame PNG encoders (`apng.ts`).
//!
//! Layout per the APNG specification (PNG 3rd edition): signature, IHDR, acTL, then fcTL + IDAT for frame
//! 0 (the default image is frame 0), then fcTL + fdAT for every later frame, then IEND. Sequence numbers
//! run across fcTL and fdAT in file order. Every frame is full canvas with `dispose_op` NONE and
//! `blend_op` SOURCE, so no compositing state carries between frames. No metadata chunks.

use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::imaging::{PNG_SIGNATURE, assert_frame, ihdr_rgba8, push_chunk};
use super::png_stream::{PngOptions, encode_png_tiled, filter_rows};
use super::{ExportError, dim, invalid};
use crate::jsnum::js_round;
use crate::limits::{MAX_FRAMES, MAX_RASTER_PIXELS, MAX_SIDE};
use crate::types::RasterData;
use std::borrow::Borrow;

/// The longest chunk the PNG specification allows.
const MAX_CHUNK_BYTES: usize = 0x7fff_ffff;

/// Frame delays in milliseconds: one value for every frame, or one per frame.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the TypeScript `number | number[]`, closed"
)]
pub enum Delays<'a> {
    /// The same delay for every frame.
    All(f64),
    /// One delay per frame.
    PerFrame(&'a [f64]),
}

/// Validates a frame list shared by the animated encoders: count, equal size, side limit and the total
/// pixel budget (`frames * w * h <= 4 * maxRasterPixels`). Returns the common size.
pub(super) fn check_animation_frames(
    frames: &[impl Borrow<RasterData>],
    max_frames: usize,
    label: &str,
) -> Result<(u32, u32), ExportError> {
    let Some(first) = frames.first() else {
        return Err(invalid(format!("{label}: at least one frame is required")));
    };
    let first: &RasterData = first.borrow();
    if frames.len() > max_frames {
        return Err(invalid(format!(
            "{label}: {} frames exceeds the {max_frames} frame limit",
            frames.len()
        )));
    }
    assert_frame(first, &format!("{label} frame 0"))?;
    let (w, h) = (first.width, first.height);
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(invalid(format!(
            "{label}: {w}x{h} exceeds the {MAX_SIDE} px side limit"
        )));
    }
    for (i, f) in frames.iter().enumerate().skip(1) {
        let f: &RasterData = f.borrow();
        assert_frame(f, &format!("{label} frame {i}"))?;
        if f.width != w || f.height != h {
            return Err(invalid(format!(
                "{label}: frame {i} is {}x{}, frame 0 is {w}x{h}; all frames must match",
                f.width, f.height
            )));
        }
    }
    let count = u128::try_from(frames.len()).unwrap_or(u128::MAX);
    let budget = MAX_RASTER_PIXELS * 4;
    if (u128::from(w) * u128::from(h)).saturating_mul(count) > u128::from(budget) {
        return Err(invalid(format!(
            "{label}: {} frames of {w}x{h} exceed the {budget} total pixel budget",
            frames.len()
        )));
    }
    Ok((w, h))
}

/// Per-frame delays in ms; each finite and `>= 0`.
pub(super) fn frame_delays(
    delays: Delays<'_>,
    n: usize,
    label: &str,
) -> Result<Vec<f64>, ExportError> {
    let out = match delays {
        Delays::All(d) => vec![d; n],
        Delays::PerFrame(d) if d.len() == n => d.to_vec(),
        Delays::PerFrame(d) => {
            return Err(invalid(format!(
                "{label}: delayMs has {} entries for {n} frames",
                d.len()
            )));
        }
    };
    if out.iter().any(|d| !d.is_finite() || *d < 0.0) {
        return Err(invalid(format!("{label}: delayMs must be finite and >= 0")));
    }
    Ok(out)
}

/// fcTL delay as a fraction: milliseconds (denominator 1000) when they fit 16 bits, else centiseconds.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a finite, non-negative delay, clamped to 16 bits"
)]
fn delay_fraction(ms: f64) -> (u16, u16) {
    let r = js_round(ms);
    if r <= f64::from(u16::MAX) {
        (r as u16, 1000)
    } else {
        (js_round(ms / 10.0).min(f64::from(u16::MAX)) as u16, 100)
    }
}

/// fcTL data for a full-canvas frame: offsets, `dispose_op` NONE and `blend_op` SOURCE stay 0.
fn frame_control(seq: u32, w: u32, h: u32, ms: f64) -> [u8; 26] {
    let mut b = [0; 26];
    b[..4].copy_from_slice(&seq.to_be_bytes());
    b[4..8].copy_from_slice(&w.to_be_bytes());
    b[8..12].copy_from_slice(&h.to_be_bytes());
    let (num, den) = delay_fraction(ms);
    b[20..22].copy_from_slice(&num.to_be_bytes());
    b[22..24].copy_from_slice(&den.to_be_bytes());
    b
}

/// Encodes an APNG. `loop_count` is acTL `num_plays` (0 = forever, rounded and clamped to
/// `0..2^31-1`).
///
/// # Errors
/// No frames, more than `MAX_FRAMES`, unequal or malformed frames, over the pixel budget, a bad delay or
/// a non-finite loop count.
///
/// # Panics
/// Never: there are at most `MAX_FRAMES` frames.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..2^31-1 first"
)]
pub fn encode_apng(
    frames: &[impl Borrow<RasterData>],
    delays: Delays<'_>,
    loop_count: f64,
) -> Result<Vec<u8>, ExportError> {
    let (w, h) = check_animation_frames(frames, MAX_FRAMES, "encodeApng")?;
    let delays = frame_delays(delays, frames.len(), "encodeApng")?;
    if !loop_count.is_finite() {
        return Err(invalid("encodeApng: loop must be a finite number"));
    }
    let plays = js_round(loop_count).clamp(0.0, f64::from(i32::MAX)) as u32;
    let count = u32::try_from(frames.len()).expect("at most MAX_FRAMES");

    let mut png = PNG_SIGNATURE.to_vec();
    push_chunk(&mut png, *b"IHDR", &[&ihdr_rgba8(w, h)]);
    push_chunk(
        &mut png,
        *b"acTL",
        &[&count.to_be_bytes(), &plays.to_be_bytes()],
    );
    let row_bytes = dim(w) * 4;
    let zero = vec![0; row_bytes];
    let mut filtered = Vec::new();
    let mut seq = 0_u32;
    for (i, (frame, ms)) in frames.iter().zip(delays).enumerate() {
        let frame: &RasterData = frame.borrow();
        push_chunk(&mut png, *b"fcTL", &[&frame_control(seq, w, h, ms)]);
        seq += 1;
        filter_rows(&frame.rgba, row_bytes, &zero, &mut filtered);
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        let z = zlib
            .write_all(&filtered)
            .and_then(|()| zlib.finish())
            .map_err(|e| invalid(format!("encodeApng: deflate failed: {e}")))?;
        if z.len() > MAX_CHUNK_BYTES - 4 {
            return Err(invalid("encodeApng: frame exceeds the PNG chunk limit"));
        }
        if i == 0 {
            push_chunk(&mut png, *b"IDAT", &[&z]);
        } else {
            push_chunk(&mut png, *b"fdAT", &[&seq.to_be_bytes(), &z]);
            seq += 1;
        }
    }
    push_chunk(&mut png, *b"IEND", &[]);
    Ok(png)
}

/// Single-frame RGBA8 PNG through the strip encoder.
///
/// # Errors
/// A malformed raster, more than `MAX_RASTER_PIXELS`, or a side over `MAX_SIDE`.
pub fn encode_png(raster: &RasterData) -> Result<Vec<u8>, ExportError> {
    assert_frame(raster, "encodePngAsync")?;
    if u64::from(raster.width) * u64::from(raster.height) > MAX_RASTER_PIXELS {
        return Err(invalid(format!(
            "encodePngAsync: {}x{} exceeds the {MAX_RASTER_PIXELS} pixel limit",
            raster.width, raster.height
        )));
    }
    let row_bytes = dim(raster.width) * 4;
    encode_png_tiled(
        raster.width,
        raster.height,
        |y0, rows| &raster.rgba[dim(y0) * row_bytes..dim(y0 + rows) * row_bytes],
        PngOptions::default(),
    )
}
