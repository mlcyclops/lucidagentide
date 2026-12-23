// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Export-side modules of the Design engine: resize, PNG, and the byte helpers the encoders share.
//! `assert_frame`, the PNG chunk framing and CRC-32 come from `harness/creator/imaging_core.ts`.

mod resample;

pub use resample::{ResizeRequest, box_blur3, plan_resize, resample_lanczos3, unsharp};

use crate::types::RasterData;

/// Why a resize or an encode was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ExportError {
    /// Bad input or a limit. The message is the one the TS module throws.
    #[error("{0}")]
    Invalid(String),
    /// The caller cancelled the encode.
    #[error("PNG encoding aborted")]
    Aborted,
}

fn invalid(message: impl Into<String>) -> ExportError {
    ExportError::Invalid(message.into())
}

/// `rgba` must be `width * height * 4` bytes with both sides positive.
fn assert_frame(f: &RasterData, message: &str) -> Result<(), ExportError> {
    let bytes = u64::from(f.width)
        .checked_mul(u64::from(f.height))
        .and_then(|px| px.checked_mul(4));
    if f.width == 0 || f.height == 0 || bytes != u64::try_from(f.rgba.len()).ok() {
        return Err(invalid(message));
    }
    Ok(())
}

/// JavaScript `Math.round`: halves go toward positive infinity.
fn js_round(v: f64) -> f64 {
    let floor = v.floor();
    if v - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.round` then clamp to a byte, as writing into a `Uint8ClampedArray` does. NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
fn to_u8(v: f64) -> u8 {
    js_round(v).clamp(0.0, 255.0) as u8
}

/// A pixel dimension as an index.
fn dim(v: u32) -> usize {
    usize::try_from(v).expect("usize holds a u32 on every supported target")
}
