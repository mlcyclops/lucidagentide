// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Header-only image identification and the decode budget check (`sniff.ts`). Runs before any decoder
//! sees untrusted bytes: magic numbers and the few header fields with dimensions and frame counts, never
//! pixels. Every read is bounds-checked, every walk is bounded in bytes and steps, and nothing panics.

use crate::limits::{MAX_FRAMES, MAX_GIF_FRAMES, MAX_SIDE};

const PNG_MAX_CHUNKS: usize = 64;
const PNG_MAX_SCAN: usize = 1 << 20;
const JPEG_MAX_SEGMENTS: usize = 4096;
const GIF_MAX_SCAN: usize = 64 << 20;
const WEBP_MAX_SCAN: usize = 64 << 20;
const SVG_SCAN: usize = 4096;

/// What the magic bytes say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SniffFormat {
    /// PNG or APNG.
    Png,
    /// JPEG.
    Jpeg,
    /// `GIF87a` or `GIF89a`.
    Gif,
    /// WebP.
    Webp,
    /// Windows bitmap.
    Bmp,
    /// PSD or PSB.
    Psd,
    /// Something that starts like SVG.
    Svg,
    /// Anything else: refused.
    #[default]
    Unknown,
}

impl SniffFormat {
    /// The TypeScript name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
            Self::Psd => "psd",
            Self::Svg => "svg",
            Self::Unknown => "unknown",
        }
    }
}

/// What a header declares. A field is absent when the header is truncated or does not carry it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sniff {
    /// The format.
    pub format: SniffFormat,
    /// Declared width; a bitmap can declare a negative one.
    pub width: Option<i64>,
    /// Declared height.
    pub height: Option<i64>,
    /// Frames of an animation.
    pub frames: Option<u32>,
}

/// `N` bytes at `o`, if the input reaches that far.
fn at<const N: usize>(b: &[u8], o: usize) -> Option<[u8; N]> {
    b.get(o..)?.first_chunk().copied()
}

fn u16be(b: &[u8], o: usize) -> Option<u16> {
    at(b, o).map(u16::from_be_bytes)
}
fn u16le(b: &[u8], o: usize) -> Option<u16> {
    at(b, o).map(u16::from_le_bytes)
}
fn u32be(b: &[u8], o: usize) -> Option<u32> {
    at(b, o).map(u32::from_be_bytes)
}
fn u32le(b: &[u8], o: usize) -> Option<u32> {
    at(b, o).map(u32::from_le_bytes)
}
fn i32le(b: &[u8], o: usize) -> Option<i32> {
    at(b, o).map(i32::from_le_bytes)
}

fn has(b: &[u8], o: usize, s: &[u8]) -> bool {
    b.get(o..).is_some_and(|rest| rest.starts_with(s))
}

fn has_ci(b: &[u8], o: usize, s: &[u8]) -> bool {
    b.get(o..)
        .and_then(|rest| rest.get(..s.len()))
        .is_some_and(|head| head.eq_ignore_ascii_case(s))
}

/// A `u32` length as an offset step; past `usize` it ends any walk anyway.
fn step(len: u32) -> usize {
    usize::try_from(len).unwrap_or(usize::MAX)
}

fn png(b: &[u8], out: &mut Sniff) {
    if b.len() < 24 || !has(b, 12, b"IHDR") {
        return;
    }
    out.width = u32be(b, 16).map(i64::from);
    out.height = u32be(b, 20).map(i64::from);
    let mut off: usize = 8;
    let limit = b.len().min(PNG_MAX_SCAN);
    for _ in 0..PNG_MAX_CHUNKS {
        if off.saturating_add(8) > limit {
            break;
        }
        let Some(len) = u32be(b, off) else { break };
        if has(b, off + 4, b"IDAT") {
            break;
        }
        if has(b, off + 4, b"acTL") {
            // The frame count and the plays count.
            if len >= 8 && off + 16 <= b.len() {
                out.frames = u32be(b, off + 8).filter(|&f| f >= 1);
            }
            break;
        }
        off = off.saturating_add(step(len)).saturating_add(12);
    }
}

fn is_sof(marker: u8) -> bool {
    matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
}

fn jpeg(b: &[u8], out: &mut Sniff) {
    let mut off = 2;
    for _ in 0..JPEG_MAX_SEGMENTS {
        if b.get(off) != Some(&0xFF) {
            return;
        }
        // The marker prefix plus fill bytes.
        while b.get(off) == Some(&0xFF) {
            off += 1;
        }
        let Some(&marker) = b.get(off) else { return };
        off += 1;
        match marker {
            // Standalone: no length.
            0xD0..=0xD8 | 0x01 => continue,
            // End of image, or a scan before any frame header: give up.
            0xD9 | 0xDA => return,
            _ => {}
        }
        let Some(len) = u16be(b, off).filter(|&len| len >= 2) else {
            return;
        };
        if is_sof(marker) {
            if off + 7 <= b.len() {
                out.height = u16be(b, off + 3).map(i64::from);
                out.width = u16be(b, off + 5).map(i64::from);
            }
            return;
        }
        off += usize::from(len);
    }
}

/// Bytes of the color table a GIF packed field announces.
fn color_table(packed: u8) -> usize {
    if packed & 0x80 == 0 {
        0
    } else {
        3 * (2 << (packed & 7))
    }
}

fn gif(b: &[u8], out: &mut Sniff) {
    if b.len() < 13 {
        return;
    }
    out.width = u16le(b, 6).map(i64::from);
    out.height = u16le(b, 8).map(i64::from);
    let limit = b.len().min(GIF_MAX_SCAN);
    let b = &b[..limit];
    let mut off = 13 + color_table(b[10]);
    let mut frames = 0;
    while let Some(&tag) = b.get(off) {
        match tag {
            0x2C => {
                frames += 1;
                if frames > MAX_GIF_FRAMES || off + 10 > limit {
                    break;
                }
                // Image descriptor, its color table, and the LZW minimum code size.
                off += 11 + color_table(b[off + 9]);
            }
            // Extension introducer and label.
            0x21 => off += 2,
            // The trailer 0x3B, or garbage.
            _ => break,
        }
        // The data sub-blocks up to the block terminator.
        while let Some(&n) = b.get(off) {
            off += 1;
            if n == 0 {
                break;
            }
            off += usize::from(n);
        }
    }
    out.frames = u32::try_from(frames).ok().filter(|&f| f > 0);
}

/// 24-bit little-endian, stored as one less than the size.
fn size24(b: &[u8], o: usize) -> Option<i64> {
    let [lo, mid, hi] = at(b, o)?;
    Some(i64::from(u32::from_le_bytes([lo, mid, hi, 0])) + 1)
}

fn webp(b: &[u8], out: &mut Sniff) {
    const DATA: usize = 20;
    if b.len() < DATA {
        return;
    }
    if has(b, 12, b"VP8 ") {
        if b.len() >= DATA + 10 && has(b, DATA + 3, &[0x9D, 0x01, 0x2A]) {
            out.width = u16le(b, DATA + 6).map(|v| i64::from(v & 0x3FFF));
            out.height = u16le(b, DATA + 8).map(|v| i64::from(v & 0x3FFF));
        }
    } else if has(b, 12, b"VP8L") {
        if b.get(DATA) == Some(&0x2F)
            && let Some(bits) = u32le(b, DATA + 1)
        {
            out.width = Some(i64::from(bits & 0x3FFF) + 1);
            out.height = Some(i64::from((bits >> 14) & 0x3FFF) + 1);
        }
    } else if has(b, 12, b"VP8X") && b.len() >= DATA + 10 {
        out.width = size24(b, DATA + 4);
        out.height = size24(b, DATA + 7);
        if b[DATA] & 0x02 != 0 {
            let limit = b.len().min(WEBP_MAX_SCAN);
            let mut off: usize = 12;
            let mut frames = 0;
            while off.saturating_add(8) <= limit && frames <= MAX_FRAMES {
                frames += usize::from(has(b, off, b"ANMF"));
                let Some(size) = u32le(b, off + 4) else { break };
                off = off
                    .saturating_add(8)
                    .saturating_add(step(size))
                    .saturating_add(step(size & 1));
            }
            out.frames = u32::try_from(frames).ok().filter(|&f| f > 0);
        }
    }
}

fn bmp(b: &[u8], out: &mut Sniff) {
    let Some(header) = u32le(b, 14) else { return };
    if header == 12 {
        if b.len() >= 22 {
            out.width = u16le(b, 18).map(i64::from);
            out.height = u16le(b, 20).map(i64::from);
        }
    } else if b.len() >= 26 {
        out.width = i32le(b, 18).map(i64::from);
        // Negative means top-down.
        out.height = i32le(b, 22).map(|h| i64::from(h).abs());
    }
}

fn looks_svg(b: &[u8]) -> bool {
    let limit = b.len().min(SVG_SCAN);
    let mut o = if has(b, 0, &[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    while o < limit && matches!(b[o], b' ' | b'\t' | b'\n' | b'\r') {
        o += 1;
    }
    if !has_ci(b, o, b"<?xml") && !has_ci(b, o, b"<svg") && !has(b, o, b"<!--") {
        return false;
    }
    b.get(o..limit)
        .is_some_and(|head| head.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg")))
}

/// Identifies an image from its header bytes. Never decodes.
pub fn sniff_image(b: &[u8]) -> Sniff {
    let mut out = Sniff::default();
    let (format, read): (SniffFormat, fn(&[u8], &mut Sniff)) =
        if b.starts_with(b"\x89PNG\r\n\x1a\n") {
            (SniffFormat::Png, png)
        } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
            (SniffFormat::Jpeg, jpeg)
        } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            (SniffFormat::Gif, gif)
        } else if b.starts_with(b"RIFF") && has(b, 8, b"WEBP") {
            (SniffFormat::Webp, webp)
        } else if b.starts_with(b"BM") && b.len() >= 14 {
            (SniffFormat::Bmp, bmp)
        } else if b.starts_with(b"8BPS") && matches!(u16be(b, 4), Some(1 | 2)) {
            (SniffFormat::Psd, |b, out| {
                if b.len() >= 22 {
                    out.height = u32be(b, 14).map(i64::from);
                    out.width = u32be(b, 18).map(i64::from);
                }
            })
        } else if looks_svg(b) {
            (SniffFormat::Svg, |_, _| {})
        } else {
            return out;
        };
    out.format = format;
    read(b, &mut out);
    out
}

/// Why an image may not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(String);

/// Passes when the image may be decoded within `max_pixels`, counting every frame. SVG has no dimensions
/// to check: it is sanitized and rasterized at a size the caller chooses.
///
/// # Errors
///
/// An unknown format, missing, non-positive or over-size dimensions, or too many pixels (the
/// decompression-bomb guard).
pub fn check_decode_budget(info: &Sniff, max_pixels: u64) -> Result<(), Refused> {
    let format = info.format.as_str();
    match info.format {
        SniffFormat::Unknown => return Err(Refused("unrecognized image format".to_owned())),
        SniffFormat::Svg => return Ok(()),
        _ => {}
    }
    let (Some(width), Some(height)) = (info.width, info.height) else {
        return Err(Refused(format!(
            "{format} header is truncated or malformed: dimensions unavailable"
        )));
    };
    if width <= 0 || height <= 0 {
        return Err(Refused(format!(
            "{format} declares invalid dimensions {width}x{height}"
        )));
    }
    let side = i64::from(MAX_SIDE);
    if width > side || height > side {
        return Err(Refused(format!(
            "{format} is {width}x{height}, over the {MAX_SIDE} px side limit"
        )));
    }
    let frames = info.frames.unwrap_or(1).max(1);
    // Both sides are in 1..=65535 and frames is a u32, so this stays below 2^64.
    let total = width.unsigned_abs() * height.unsigned_abs() * u64::from(frames);
    if total > max_pixels {
        let by = if frames > 1 {
            format!(" x {frames} frames")
        } else {
            String::new()
        };
        return Err(Refused(format!(
            "{format} needs {total} pixels ({width}x{height}{by}), over the {max_pixels} pixel budget"
        )));
    }
    Ok(())
}
