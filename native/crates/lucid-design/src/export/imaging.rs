// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The byte primitives of `harness/creator/imaging_core.ts` the encoders share: the frame invariant and
//! PNG chunk framing and GIF LZW. CRC-32 is `flate2`'s.

use super::{ExportError, invalid};
use crate::types::RasterData;
use crate::util::ByteWriter;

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

/// A power of two, more than twice the 4096 live entries, so linear probing stays short.
const HASH_SIZE: usize = 8192;

/// The LZW code stream being packed, least significant bit first.
struct Codes {
    raw: Vec<u8>,
    bits: u32,
    count: u8,
    size: u8,
}

impl Codes {
    fn emit(&mut self, code: u16) {
        self.bits |= u32::from(code) << self.count;
        self.count += self.size;
        while self.count >= 8 {
            self.raw.push(self.bits.to_le_bytes()[0]);
            self.bits >>= 8;
            self.count -= 8;
        }
    }
}

/// Variable-width LZW as GIF defines it, written as sub-blocks of at most 255 bytes and the block
/// terminator. Codes are keyed `prefix << 8 | symbol` in an open-addressing table, the table resets with
/// a CLEAR code at 4096 entries, and the code width grows once the next code would not fit the decoder
/// (which lags one entry behind). Every symbol must be below `1 << min_code_size`.
pub(super) fn lzw_encode(indices: &[u8], min_code_size: u8, out: &mut ByteWriter) {
    let clear = 1_u16 << min_code_size;
    let eoi = clear + 1;
    let mut next = eoi + 1;
    let mut table: Vec<Option<(u32, u16)>> = vec![None; HASH_SIZE];
    let mut codes = Codes {
        raw: Vec::new(),
        bits: 0,
        count: 0,
        size: min_code_size + 1,
    };
    codes.emit(clear);
    let mut prefix: Option<u16> = None;
    // No data code since the last CLEAR: the decoder adds no entry for the first one.
    let mut after_clear = true;
    for &symbol in indices {
        let Some(head) = prefix else {
            prefix = Some(u16::from(symbol));
            continue;
        };
        let key = u32::from(head) << 8 | u32::from(symbol);
        let mixed = key.wrapping_mul(0x9E37_79B1) >> 19;
        let mut h = usize::try_from(mixed).expect("13 bits");
        let mut found = None;
        while let Some((k, code)) = table[h] {
            if k == key {
                found = Some(code);
                break;
            }
            h = (h + 1) & (HASH_SIZE - 1);
        }
        if found.is_some() {
            prefix = found;
            continue;
        }
        codes.emit(head);
        after_clear = false;
        if next < 4096 {
            table[h] = Some((key, next));
            next += 1;
            if next > 1 << codes.size && codes.size < 12 {
                codes.size += 1;
            }
        } else {
            codes.emit(clear);
            codes.size = min_code_size + 1;
            next = eoi + 1;
            table.fill(None);
            after_clear = true;
        }
        prefix = Some(u16::from(symbol));
    }
    if let Some(last) = prefix {
        codes.emit(last);
        // Reading this last code the decoder adds the entry the encoder already holds (unless it is the
        // first code after a CLEAR), so it may widen before EOI; widen the same way.
        if !after_clear && next == 1 << codes.size && codes.size < 12 {
            codes.size += 1;
        }
    }
    codes.emit(eoi);
    if codes.count > 0 {
        codes.raw.push(codes.bits.to_le_bytes()[0]);
    }
    for block in codes.raw.chunks(255) {
        out.u8(u8::try_from(block.len()).expect("at most 255"));
        out.bytes(block);
    }
    out.u8(0);
}
