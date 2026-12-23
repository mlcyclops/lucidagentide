// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The byte primitives of `harness/creator/imaging_core.ts` the encoders share: the frame invariant and
//! PNG chunk framing. CRC-32 is `flate2`'s.

use super::{ExportError, invalid};
use crate::types::RasterData;

/// The eight bytes every PNG starts with.
pub(super) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Both sides positive and `rgba` exactly `width * height * 4` bytes.
pub(super) fn is_frame(f: &RasterData) -> bool {
    let bytes = u64::from(f.width)
        .checked_mul(u64::from(f.height))
        .and_then(|px| px.checked_mul(4));
    f.width > 0 && f.height > 0 && bytes == u64::try_from(f.rgba.len()).ok()
}

/// `assertFrame`: every encoder assumes [`is_frame`].
pub(super) fn assert_frame(f: &RasterData, label: &str) -> Result<(), ExportError> {
    if f.width == 0 || f.height == 0 {
        return Err(invalid(format!(
            "{label}: width and height must be positive integers"
        )));
    }
    if !is_frame(f) {
        return Err(invalid(format!(
            "{label}: expected {} bytes of RGBA, got {}",
            u128::from(f.width) * u128::from(f.height) * 4,
            f.rgba.len()
        )));
    }
    Ok(())
}

/// Appends one chunk: length, type, data (given in parts so nothing is copied twice), CRC over type and
/// data. Callers keep the data below `u32::MAX`.
pub(super) fn push_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[&[u8]]) {
    let len: usize = data.iter().map(|d| d.len()).sum();
    let len = u32::try_from(len).expect("callers bound a chunk below 4 GiB");
    out.extend_from_slice(&len.to_be_bytes());
    let mut crc = flate2::Crc::new();
    for part in std::iter::once(&kind[..]).chain(data.iter().copied()) {
        crc.update(part);
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

/// IHDR data for 8-bit RGBA, deflate, adaptive filtering, no interlace.
pub(super) fn ihdr_rgba8(width: u32, height: u32) -> [u8; 13] {
    let mut ihdr = [0; 13];
    ihdr[..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type: truecolor with alpha
    ihdr
}
