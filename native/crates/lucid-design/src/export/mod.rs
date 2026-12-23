// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The codec side of the Design engine: resize, the PNG, APNG, GIF, PSD and SVG writers, SVG import, and
//! the byte helpers the encoders share.
//! `imaging` holds what they take from `harness/creator/imaging_core.ts`.

mod apng;
mod gif;
mod imaging;
mod png_stream;
mod psd;
mod resample;
mod svg_export;
mod svg_import;

pub use apng::{Delays, encode_apng, encode_png};
pub use gif::{
    GifDither, GifOptions, GifPaletteMode, QuantizeResult, encode_animated_gif, quantize_rgba,
};
pub use png_stream::{IDAT_MAX_BYTES, PNG_STREAM_MAX_PIXELS, PngOptions, encode_png_tiled};
pub use psd::{PSB_MAX_SIDE, PSD_MAX_SIDE, PsdOptions, pack_bits, write_psd};
pub use resample::{ResizeRequest, box_blur3, plan_resize, resample_lanczos3, unsharp};
pub use svg_export::{SvgOptions, export_svg};
pub use svg_import::{
    SVG_IMPORT_MAX_DEPTH, SVG_IMPORT_MAX_NODES, SvgImportResult, SvgNode, parse_transform,
    svg_nodes_to_shapes,
};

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
