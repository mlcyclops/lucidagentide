// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the encoders in `harness/creator/imaging.ts` and `imaging_core.ts` (CREATOR-IMG, ADR-0291):
//! PNG, palette quantization, GIF, and sprite sheets over raw RGBA. No provider and no network. The meme
//! layout half of the TS file is not here.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use serde::Serialize;
use serde_json::json;

use crate::jsutil::{js_num, js_num_string, js_round, to_fixed};

/// Row-major RGBA, 4 bytes per pixel. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    /// Pixels per row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl fmt::Debug for RgbaFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RgbaFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("rgba_bytes", &self.rgba.len())
            .finish()
    }
}

/// Every encoder assumes this holds.
fn assert_frame(f: &RgbaFrame) -> Result<(), String> {
    if f.width == 0 || f.height == 0 {
        return Err("frame: width and height must be positive integers".to_string());
    }
    let want = u128::from(f.width) * u128::from(f.height) * 4;
    if u128::try_from(f.rgba.len()) != Ok(want) {
        return Err(format!(
            "frame: expected {want} bytes of RGBA, got {}",
            f.rgba.len()
        ));
    }
    Ok(())
}

/// A frame's side as an index.
fn side(n: u32) -> usize {
    usize::try_from(n).expect("u32 fits usize on every supported target")
}

fn size(f: &RgbaFrame) -> (u32, u32) {
    (f.width, f.height)
}

// ── PNG ──────────────────────────────────────────────────────────────────────

fn push_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) -> Result<(), String> {
    let len = u32::try_from(data.len()).map_err(|_| "that image is too large for one PNG")?;
    out.extend_from_slice(&len.to_be_bytes());
    let mut crc = flate2::Crc::new();
    for part in [&kind[..], data] {
        crc.update(part);
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&crc.sum().to_be_bytes());
    Ok(())
}

/// A true-color-with-alpha PNG: bit depth 8, color type 6, filter 0 on every scanline.
///
/// # Errors
///
/// A frame whose size and bytes disagree.
pub fn encode_png(frame: &RgbaFrame) -> Result<Vec<u8>, String> {
    assert_frame(frame)?;
    let failed = |_| "that image could not be compressed".to_string();
    let mut deflate = ZlibEncoder::new(Vec::new(), Compression::best());
    for row in frame.rgba.chunks(side(frame.width) * 4) {
        deflate.write_all(&[0]).map_err(failed)?;
        deflate.write_all(row).map_err(failed)?;
    }
    let idat = deflate.finish().map_err(failed)?;

    let mut ihdr = [0; 13];
    ihdr[..4].copy_from_slice(&frame.width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&frame.height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // truecolor with alpha

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    push_chunk(&mut out, *b"IHDR", &ihdr)?;
    push_chunk(&mut out, *b"IDAT", &idat)?;
    push_chunk(&mut out, *b"IEND", &[])?;
    Ok(out)
}

// ── palette quantization ─────────────────────────────────────────────────────

/// Frames mapped onto one palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quantized {
    /// RGB triplets, `colors * 3` bytes.
    pub palette: Vec<u8>,
    /// Palette entries, the transparent one included.
    pub colors: usize,
    /// One index per pixel, per frame.
    pub indices: Vec<Vec<u8>>,
    /// The slot for transparent pixels, when one was needed.
    pub transparent_index: Option<u8>,
    /// Every source color survived.
    pub exact: bool,
}

fn key(r: u8, g: u8, b: u8) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

/// Level `n` of 0..=5 as a channel value.
fn level(n: u8) -> u8 {
    n * 51
}

/// The closest point of the 6x6x6 cube on one channel.
fn cube(v: u8) -> u8 {
    level(u8::try_from((u16::from(v) + 25) / 51).expect("at most 5"))
}

/// The most used colors, then the 6x6x6 cube, up to `budget`.
fn folded_slots(ranked: &[u32], budget: usize) -> Vec<u32> {
    let mut chosen: Vec<u32> = ranked.iter().take(budget / 2).copied().collect();
    let mut seen: HashSet<u32> = chosen.iter().copied().collect();
    let cube_keys = (0..6_u8).flat_map(|r| {
        (0..6_u8).flat_map(move |g| (0..6_u8).map(move |b| key(level(r), level(g), level(b))))
    });
    for k in cube_keys {
        if chosen.len() >= budget {
            break;
        }
        if seen.insert(k) {
            chosen.push(k);
        }
    }
    chosen
}

/// Map every frame onto one palette of at most `max_colors` (2..=256). Exact when the colors fit, else a
/// cube plus the most frequent colors. Pixels with alpha under `alpha_cutoff` become the transparent index.
///
/// # Errors
///
/// No frames, or a frame whose size and bytes disagree.
///
/// # Panics
///
/// Not in practice: the palette holds at most 256 slots.
pub fn quantize(
    frames: &[RgbaFrame],
    max_colors: usize,
    alpha_cutoff: u8,
) -> Result<Quantized, String> {
    if frames.is_empty() {
        return Err("quantize: at least one frame is required".to_string());
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    let mut transparent = false;
    for f in frames {
        assert_frame(f)?;
        for px in f.rgba.as_chunks::<4>().0 {
            if px[3] < alpha_cutoff {
                transparent = true;
            } else {
                *counts.entry(key(px[0], px[1], px[2])).or_default() += 1;
            }
        }
    }
    let budget = max_colors.clamp(2, 256) - usize::from(transparent);
    let exact = counts.len() <= budget;
    // Most frequent first, then by value, so the palette is stable.
    let mut ranked: Vec<(u32, usize)> = counts.into_iter().collect();
    ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let ranked: Vec<u32> = ranked.into_iter().map(|(k, _)| k).collect();
    let slots = if exact {
        ranked
    } else {
        folded_slots(&ranked, budget)
    };

    let index =
        |i: usize| u8::try_from(i).expect("at most 256 slots, and 255 when one is transparent");
    let transparent_index = transparent.then(|| index(slots.len()));
    let colors = slots.len() + usize::from(transparent);
    let mut palette = vec![0; colors * 3];
    for (slot, k) in palette.as_chunks_mut::<3>().0.iter_mut().zip(&slots) {
        slot.copy_from_slice(&k.to_be_bytes()[1..]);
    }
    let by_slot: HashMap<u32, u8> = slots
        .iter()
        .enumerate()
        .map(|(i, &k)| (k, index(i)))
        .collect();
    let nearest = |r: u8, g: u8, b: u8| -> u8 {
        if let Some(&i) = by_slot
            .get(&key(r, g, b))
            .or_else(|| by_slot.get(&key(cube(r), cube(g), cube(b))))
        {
            return i;
        }
        let distance = |k: &u32| {
            let [_, kr, kg, kb] = k.to_be_bytes();
            [(kr, r), (kg, g), (kb, b)]
                .map(|(a, b)| u32::from(a.abs_diff(b)).pow(2))
                .iter()
                .sum::<u32>()
        };
        // `min_by_key` keeps the first of equal distances, as the TS loop does.
        slots
            .iter()
            .enumerate()
            .min_by_key(|(_, k)| distance(k))
            .map_or(0, |(i, _)| index(i))
    };
    let indices = frames
        .iter()
        .map(|f| {
            f.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| match transparent_index {
                    Some(t) if px[3] < alpha_cutoff => t,
                    _ => nearest(px[0], px[1], px[2]),
                })
                .collect()
        })
        .collect();
    Ok(Quantized {
        palette,
        colors,
        indices,
        transparent_index,
        exact,
    })
}

// ── GIF ──────────────────────────────────────────────────────────────────────

/// A power of two, more than twice the 4096 live entries.
const HASH_SIZE: usize = 8192;

/// The LZW code stream, least significant bit first.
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

/// Variable-width LZW as GIF defines it, as sub-blocks of at most 255 bytes and the block terminator. Every
/// symbol must be below `1 << min_code_size`, and `min_code_size` at most 8.
///
/// # Panics
///
/// `min_code_size` above 11.
pub fn lzw_encode(indices: &[u8], min_code_size: u8) -> Vec<u8> {
    assert!(min_code_size <= 11, "GIF codes are at most 12 bits");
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
        let mut h = usize::try_from(key.wrapping_mul(0x9E37_79B1) >> 19).expect("13 bits");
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
        // The decoder may widen on this last code, so widen the same way before EOI.
        if !after_clear && next == 1 << codes.size && codes.size < 12 {
            codes.size += 1;
        }
    }
    codes.emit(eoi);
    if codes.count > 0 {
        codes.raw.push(codes.bits.to_le_bytes()[0]);
    }
    let mut out = Vec::with_capacity(codes.raw.len() + codes.raw.len() / 255 + 2);
    for block in codes.raw.chunks(255) {
        out.push(u8::try_from(block.len()).expect("at most 255"));
        out.extend_from_slice(block);
    }
    out.push(0);
    out
}

/// Frame delays in ms.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum GifDelay {
    /// Every frame.
    All(f64),
    /// One each; the last repeats, and an empty list means 100.
    PerFrame(Vec<f64>),
}

/// How to encode a GIF.
#[derive(Debug, Clone, PartialEq)]
pub struct GifOptions {
    /// Frame delays, rounded to GIF's 10 ms ticks.
    pub delay: GifDelay,
    /// 0 loops forever.
    pub loop_count: f64,
    /// Palette size, 2..=256.
    pub max_colors: usize,
}

impl Default for GifOptions {
    fn default() -> Self {
        Self {
            delay: GifDelay::All(100.0),
            loop_count: 0.0,
            max_colors: 256,
        }
    }
}

/// The low 16 bits of a whole JS number, little-endian; NaN and the infinities are 0.
fn le16(n: f64) -> [u8; 2] {
    let low = if n.is_finite() {
        n.trunc().rem_euclid(65536.0)
    } else {
        0.0
    };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number in 0..65536"
    )]
    let low = low as u16;
    low.to_le_bytes()
}

/// A `GIF89a` animation with one deterministic global palette.
///
/// # Errors
///
/// No frames, frames of different sizes, or a frame whose size and bytes disagree.
///
/// # Panics
///
/// Not in practice: a GIF table has at most 256 entries.
pub fn encode_gif(frames: &[RgbaFrame], options: &GifOptions) -> Result<Vec<u8>, String> {
    let Some(first) = frames.first() else {
        return Err("encodeGif: at least one frame is required".to_string());
    };
    for f in frames {
        assert_frame(f)?;
        if size(f) != size(first) {
            return Err("encodeGif: every frame must share one size".to_string());
        }
    }
    let q = quantize(frames, options.max_colors, 128)?;
    // GIF color tables are a power of two, at least 2.
    let table_size = q.colors.next_power_of_two().max(2);
    let size_exp = u8::try_from(table_size.trailing_zeros()).expect("at most 8");
    let mut table = q.palette;
    table.resize(table_size * 3, 0);
    let min_code_size = size_exp.max(2);
    let (width, height) = (le16(f64::from(first.width)), le16(f64::from(first.height)));

    let mut out = b"GIF89a".to_vec();
    out.extend([width, height].concat());
    out.extend([0x80 | (size_exp - 1), 0, 0]);
    out.extend(table);
    out.extend(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01");
    out.extend(le16(options.loop_count.max(0.0)));
    out.push(0);
    for (i, indices) in q.indices.iter().enumerate() {
        // Keep the frame, or restore to background for transparency.
        let disposal: u8 = if q.transparent_index.is_none() { 1 } else { 2 };
        let ms = match &options.delay {
            GifDelay::All(ms) => *ms,
            GifDelay::PerFrame(each) => each.get(i).or(each.last()).copied().unwrap_or(100.0),
        };
        out.extend([
            0x21,
            0xF9,
            0x04,
            disposal << 2 | u8::from(q.transparent_index.is_some()),
        ]);
        out.extend(le16(js_round(ms / 10.0).max(0.0)));
        out.extend([q.transparent_index.unwrap_or(0), 0, 0x2C, 0, 0, 0, 0]);
        out.extend([width, height].concat());
        out.extend([0, min_code_size]);
        out.extend(lzw_encode(indices, min_code_size));
    }
    out.push(0x3B);
    Ok(out)
}

// ── sprite sheets ────────────────────────────────────────────────────────────

/// Where one frame sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SheetCell {
    /// Frame number.
    pub index: usize,
    /// Left edge.
    pub x: u64,
    /// Top edge.
    pub y: u64,
}

/// The grid of a sprite sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetLayout {
    /// Cells per row.
    pub columns: usize,
    /// Rows.
    pub rows: usize,
    /// Cell width.
    pub frame_width: u32,
    /// Cell height.
    pub frame_height: u32,
    /// Sheet width.
    pub width: u64,
    /// Sheet height.
    pub height: u64,
    /// Frames.
    pub count: usize,
    /// Every cell, in frame order.
    pub cells: Vec<SheetCell>,
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).expect("usize fits u64 on every supported target")
}

/// Grid geometry for a uniform sheet. `columns` defaults to a near-square packing.
///
/// # Errors
///
/// No frames, or a zero frame size.
pub fn sprite_sheet_layout(
    count: usize,
    frame_width: u32,
    frame_height: u32,
    columns: Option<f64>,
) -> Result<SheetLayout, String> {
    if count == 0 {
        return Err("spriteSheetLayout: count must be a positive integer".to_string());
    }
    if frame_width == 0 || frame_height == 0 {
        return Err("spriteSheetLayout: frame size must be positive".to_string());
    }
    let square = count.isqrt() + usize::from(count.isqrt().pow(2) < count);
    let columns = match columns {
        None => square,
        Some(asked) => {
            let count = u32::try_from(count).map_err(|_| "spriteSheetLayout: too many frames")?;
            let columns = asked.trunc().min(f64::from(count)).max(1.0);
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a whole number in 1..=count"
            )]
            let columns = columns as usize;
            columns
        }
    };
    let rows = count.div_ceil(columns);
    let cells = (0..count)
        .map(|i| SheetCell {
            index: i,
            x: wide(i % columns) * u64::from(frame_width),
            y: wide(i / columns) * u64::from(frame_height),
        })
        .collect();
    Ok(SheetLayout {
        columns,
        rows,
        frame_width,
        frame_height,
        width: wide(columns) * u64::from(frame_width),
        height: wide(rows) * u64::from(frame_height),
        count,
        cells,
    })
}

/// Blit frames into one sheet. Empty cells stay transparent.
///
/// # Errors
///
/// No frames, frames of different sizes, a bad frame, or a sheet too large to hold.
///
/// # Panics
///
/// Not in practice: every cell lies inside the sheet.
pub fn compose_sprite_sheet(
    frames: &[RgbaFrame],
    columns: Option<f64>,
) -> Result<(RgbaFrame, SheetLayout), String> {
    let Some(first) = frames.first() else {
        return Err("composeSpriteSheet: at least one frame is required".to_string());
    };
    for f in frames {
        assert_frame(f)?;
        if size(f) != size(first) {
            return Err("composeSpriteSheet: every frame must share one size".to_string());
        }
    }
    let layout = sprite_sheet_layout(frames.len(), first.width, first.height, columns)?;
    let too_large = || "Those frames could not be composed.".to_string();
    let width = u32::try_from(layout.width).map_err(|_| too_large())?;
    let height = u32::try_from(layout.height).map_err(|_| too_large())?;
    let bytes = side(width)
        .checked_mul(side(height))
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(too_large)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(bytes).map_err(|_| too_large())?;
    rgba.resize(bytes, 0);
    let row = side(first.width) * 4;
    for (cell, src) in layout.cells.iter().zip(frames) {
        let at = |n: u64| usize::try_from(n).expect("inside the sheet");
        for (y, line) in src.rgba.chunks_exact(row).enumerate() {
            let to = ((at(cell.y) + y) * side(width) + at(cell.x)) * 4;
            rgba[to..to + row].copy_from_slice(line);
        }
    }
    Ok((
        RgbaFrame {
            width,
            height,
            rgba,
        },
        layout,
    ))
}

/// A CSS `steps()` animation for the sheet.
pub fn sprite_css(name: &str, layout: &SheetLayout, duration_ms: f64) -> String {
    let safe = crate::jsutil::safe_name(if name.is_empty() { "sprite" } else { name });
    let cls = match safe.trim_matches('-') {
        "" => "sprite",
        trimmed => trimmed,
    };
    let secs = js_round(duration_ms) / 1000.0;
    let secs = if secs.is_nan() { secs } else { secs.max(0.05) };
    let count = layout.count;
    let mut frames = String::new();
    for (i, cell) in layout.cells.iter().enumerate() {
        let at = |n: usize| f64::from(u32::try_from(n).unwrap_or(u32::MAX));
        let percent = to_fixed(at(i) / at(count) * 100.0, 3);
        let newline = if i == 0 { "" } else { "\n" };
        write!(
            frames,
            "{newline}  {percent:.3}% {{ background-position: -{}px -{}px; }}",
            cell.x, cell.y
        )
        .expect("writing to a String cannot fail");
    }
    let (x, y) = layout.cells.first().map_or((0, 0), |c| (c.x, c.y));
    format!(
        ".{cls} {{\n  width: {}px;\n  height: {}px;\n  background-image: url(\"{cls}.png\");\n  background-repeat: no-repeat;\n  image-rendering: pixelated;\n  animation: {cls}-play {}s steps(1) infinite;\n}}\n@keyframes {cls}-play {{\n{frames}\n  100% {{ background-position: -{x}px -{y}px; }}\n}}",
        layout.frame_width,
        layout.frame_height,
        js_num_string(secs),
    )
}

/// The sidecar with frame rects and timing.
///
/// # Panics
///
/// Not in practice: a JSON value always serializes.
pub fn sheet_manifest(name: &str, layout: &SheetLayout, duration_ms: f64) -> String {
    let count = f64::from(u32::try_from(layout.count).unwrap_or(u32::MAX));
    let frames: Vec<_> = layout
        .cells
        .iter()
        .map(|c| json!({"index": c.index, "x": c.x, "y": c.y, "w": layout.frame_width, "h": layout.frame_height}))
        .collect();
    let manifest = json!({
        "name": name,
        "image": format!("{name}.png"),
        "frameWidth": layout.frame_width,
        "frameHeight": layout.frame_height,
        "columns": layout.columns,
        "rows": layout.rows,
        "count": layout.count,
        "frameDurationMs": js_num(js_round(duration_ms / count)),
        "frames": frames,
    });
    serde_json::to_string_pretty(&manifest).expect("a JSON value serializes")
}
