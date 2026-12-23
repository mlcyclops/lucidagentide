// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Animated `GIF89a` encoder with its own color quantizer (`gif.ts`).
//!
//! One `NETSCAPE2.0` loop extension, one Graphic Control Extension per frame, no comment or other
//! application extensions, no metadata.
//!
//! Quantizer: when the opaque pixels hold at most the color budget, the palette is those exact colors.
//! Otherwise Heckbert median cut over a 5-5-5 histogram, each step splitting the box with the largest sum
//! of squared error at the axis position that minimizes the two halves' summed squared error, followed by
//! Lloyd refinement passes over the histogram bins. Deterministic: ties resolve to the lower index.
//!
//! Frame diffing: the encoder tracks the composited canvas, which after every frame equals that frame's
//! quantized pixels. Frame 0 is a full-canvas write. For frame i > 0:
//! - a pixel turning transparent where the canvas is opaque cannot be expressed with disposal 1, so the
//!   previous frame is rewritten with disposal 2 and its rect widened over every opaque canvas pixel, and
//!   frame i writes the bounding rect of its own opaque pixels (a 1x1 transparent frame when none);
//! - otherwise frame i writes the bounding rect of the changed pixels with disposal 1, unchanged pixels
//!   inside it as the transparent index;
//! - a frame identical to the canvas adds its delay to the previous one.
//!
//! If frame 0 has transparent pixels the last frame gets disposal 2 too, so a looping decoder restarts
//! from a clear canvas.
//!
//! Delays are centiseconds; below 20 ms is written as 2 cs, because browsers treat less as 100 ms.

use std::rc::Rc;

use super::apng::{Delays, check_animation_frames, frame_delays};
use super::imaging::lzw_encode;
use super::{ExportError, dim, invalid};
use crate::jsnum::{js_round, to_u8};
use crate::limits::MAX_GIF_FRAMES;
use crate::types::RasterData;
use crate::util::ByteWriter;
use std::borrow::Borrow;

const BINS: usize = 32_768;
/// A power of two, more than twice 256 keys.
const EXACT_HASH: usize = 1024;
const LLOYD_PASSES: usize = 3;
const BAYER4: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
const DEFAULT_TRANSPARENT_BELOW: f64 = 128.0;

/// How colors that are not in the palette are spread. An exact palette is never dithered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the TypeScript union"
)]
pub enum GifDither {
    /// Nearest palette color.
    None,
    /// Serpentine error diffusion.
    FloydSteinberg,
    /// Ordered 4x4 Bayer matrix.
    Bayer4,
}

/// One color table for the file, or one per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set of the TypeScript union"
)]
pub enum GifPaletteMode {
    /// One global table built from every frame.
    Global,
    /// A local table per frame.
    PerFrame,
}

/// How [`encode_animated_gif`] writes the frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GifOptions<'a> {
    /// Frame delays in ms.
    pub delays: Delays<'a>,
    /// `NETSCAPE2.0` repeat count: 0 = forever, rounded and clamped to `0..=65535`.
    pub loop_count: f64,
    /// Dithering.
    pub dither: GifDither,
    /// Color table placement.
    pub palette: GifPaletteMode,
    /// Pixels with alpha below this are fully transparent, the rest opaque. Default 128.
    pub transparent_below: Option<f64>,
}

/// A palette built from RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuantizeResult {
    /// RGB triplets, `colors * 3` bytes. The transparent slot, if any, is the last and reads 0, 0, 0.
    pub palette: Vec<u8>,
    /// Entries in the palette.
    pub colors: usize,
    /// The slot of the transparent pixels.
    pub transparent_index: Option<u8>,
    /// Every opaque input color is in the palette verbatim.
    pub exact: bool,
}

/// The 5-5-5 histogram bin of a color.
fn bin_of(r: u8, g: u8, b: u8) -> usize {
    usize::from(r >> 3) << 10 | usize::from(g >> 3) << 5 | usize::from(b >> 3)
}

/// An open-addressing set of 24-bit colors, each mapped to a palette slot.
struct ColorTable {
    keys: Vec<Option<u32>>,
    slots: Vec<u8>,
}

impl ColorTable {
    fn new() -> Self {
        Self {
            keys: vec![None; EXACT_HASH],
            slots: vec![0; EXACT_HASH],
        }
    }

    /// The position of `key`, or of the empty entry where it goes. The table never fills: at most 256
    /// keys go into 1024 entries.
    fn probe(&self, key: u32) -> usize {
        let top10 = key.wrapping_mul(0x9E37_79B1) >> 22;
        let mut h = usize::try_from(top10).expect("ten bits");
        while self.keys[h].is_some_and(|k| k != key) {
            h = (h + 1) & (EXACT_HASH - 1);
        }
        h
    }
}

fn color_key(r: u8, g: u8, b: u8) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

/// Count, channel sums and sum of squares of a set of pixels.
#[derive(Clone, Copy, Default)]
struct Moments {
    n: f64,
    r: f64,
    g: f64,
    b: f64,
    q: f64,
}

impl Moments {
    fn add(&mut self, o: &Self) {
        self.n += o.n;
        self.r += o.r;
        self.g += o.g;
        self.b += o.b;
        self.q += o.q;
    }

    fn minus(&self, o: &Self) -> Self {
        Self {
            n: self.n - o.n,
            r: self.r - o.r,
            g: self.g - o.g,
            b: self.b - o.b,
            q: self.q - o.q,
        }
    }

    /// Sum of squared error about the mean.
    fn sse(&self) -> f64 {
        if self.n > 0.0 {
            self.q - (self.r * self.r + self.g * self.g + self.b * self.b) / self.n
        } else {
            0.0
        }
    }
}

/// A box of histogram bins with inclusive bounds per axis.
#[derive(Clone, Copy)]
struct Cube {
    lo: [usize; 3],
    hi: [usize; 3],
    sum: Moments,
    sse: f64,
    /// Best split: the axis and the last bin coordinate of the low half. `None` = unsplittable.
    cut: Option<(usize, usize)>,
}

fn make_cube(hist: &[Moments], lo: [usize; 3], hi: [usize; 3]) -> Cube {
    // Per-axis marginals.
    let mut marg = [[Moments::default(); 32]; 3];
    let mut sum = Moments::default();
    for r in lo[0]..=hi[0] {
        for g in lo[1]..=hi[1] {
            for b in lo[2]..=hi[2] {
                let bin = &hist[r << 10 | g << 5 | b];
                if bin.n == 0.0 {
                    continue;
                }
                sum.add(bin);
                marg[0][r].add(bin);
                marg[1][g].add(bin);
                marg[2][b].add(bin);
            }
        }
    }
    let mut cut = None;
    let mut best = f64::INFINITY;
    for (axis, m) in marg.iter().enumerate() {
        let mut low = Moments::default();
        for (t, plane) in m.iter().enumerate().take(hi[axis]).skip(lo[axis]) {
            low.add(plane);
            if low.n <= 0.0 || sum.n - low.n <= 0.0 {
                continue;
            }
            let cost = low.sse() + sum.minus(&low).sse();
            if cost < best {
                best = cost;
                cut = Some((axis, t));
            }
        }
    }
    Cube {
        lo,
        hi,
        sum,
        sse: sum.sse(),
        cut,
    }
}

/// Index of the nearest of `colors` to `c`; the first wins a tie.
fn nearest(colors: &[[f64; 3]], c: [f64; 3]) -> usize {
    let mut best = 0;
    let mut distance = f64::INFINITY;
    for (i, p) in colors.iter().enumerate() {
        let (dr, dg, db) = (p[0] - c[0], p[1] - c[1], p[2] - c[2]);
        let d = dr * dr + dg * dg + db * db;
        if d < distance {
            distance = d;
            best = i;
        }
    }
    best
}

/// Median cut (variance split) to at most `k` boxes, then Lloyd refinement. RGB as floats.
fn median_cut(hist: &[Moments], k: usize) -> Vec<[f64; 3]> {
    let mut cubes = vec![make_cube(hist, [0; 3], [31; 3])];
    if cubes[0].sum.n == 0.0 {
        return Vec::new();
    }
    while cubes.len() < k {
        let mut pick = None;
        let mut best = -1.0;
        for (i, c) in cubes.iter().enumerate() {
            if let Some(cut) = c.cut
                && c.sse > best
            {
                best = c.sse;
                pick = Some((i, cut));
            }
        }
        let Some((i, (axis, at))) = pick else { break };
        let Cube { lo, hi, .. } = cubes[i];
        let (mut low_hi, mut high_lo) = (hi, lo);
        low_hi[axis] = at;
        high_lo[axis] = at + 1;
        cubes[i] = make_cube(hist, lo, low_hi);
        cubes.push(make_cube(hist, high_lo, hi));
    }
    let mut pal: Vec<[f64; 3]> = cubes
        .iter()
        .map(|c| [c.sum.r / c.sum.n, c.sum.g / c.sum.n, c.sum.b / c.sum.n])
        .collect();
    // Lloyd refinement over the non-empty bins, each weighted by its pixel count (via its sums).
    let live: Vec<&Moments> = hist.iter().filter(|m| m.n > 0.0).collect();
    let mut acc = vec![Moments::default(); pal.len()];
    for _ in 0..LLOYD_PASSES {
        acc.fill(Moments::default());
        for m in &live {
            acc[nearest(&pal, [m.r / m.n, m.g / m.n, m.b / m.n])].add(m);
        }
        for (p, a) in pal.iter_mut().zip(&acc) {
            if a.n > 0.0 {
                *p = [a.r / a.n, a.g / a.n, a.b / a.n];
            }
        }
    }
    pal
}

/// Builds a palette of at most `max_colors` (2..=256) entries for the RGBA buffers. Pixels with alpha
/// below `transparent_below` are transparent: not counted as colors and, when any exist, given the last
/// slot, which leaves `max_colors - 1` for opaque colors.
///
/// # Errors
/// `max_colors` outside 2..=256 or a non-finite threshold.
///
/// # Panics
/// Never: the transparent slot fits a byte because the opaque colors leave room for it.
pub fn quantize_rgba(
    pixels: &[&[u8]],
    max_colors: usize,
    transparent_below: f64,
) -> Result<QuantizeResult, ExportError> {
    if !(2..=256).contains(&max_colors) {
        return Err(invalid(
            "quantizeRgba: maxColors must be an integer in 2..256",
        ));
    }
    if !transparent_below.is_finite() {
        return Err(invalid("quantizeRgba: transparentBelow must be finite"));
    }
    let mut hist = vec![Moments::default(); BINS];
    let mut table = ColorTable::new();
    let mut distinct: Vec<[u8; 3]> = Vec::with_capacity(max_colors);
    let (mut overflow, mut has_transparent) = (false, false);
    for buf in pixels {
        for &[r, g, b, a] in buf.as_chunks::<4>().0 {
            if f64::from(a) < transparent_below {
                has_transparent = true;
                continue;
            }
            let (fr, fg, fb) = (f64::from(r), f64::from(g), f64::from(b));
            hist[bin_of(r, g, b)].add(&Moments {
                n: 1.0,
                r: fr,
                g: fg,
                b: fb,
                q: fr * fr + fg * fg + fb * fb,
            });
            if overflow {
                continue;
            }
            let key = color_key(r, g, b);
            let h = table.probe(key);
            if table.keys[h].is_none() {
                if distinct.len() == max_colors {
                    overflow = true;
                } else {
                    table.keys[h] = Some(key);
                    distinct.push([r, g, b]);
                }
            }
        }
    }
    let budget = if has_transparent {
        max_colors - 1
    } else {
        max_colors
    };
    let exact = !overflow && distinct.len() <= budget;
    let mut palette: Vec<u8> = if exact {
        distinct.concat()
    } else {
        // Means of 0..=255 values: in range.
        median_cut(&hist, budget)
            .iter()
            .flat_map(|c| c.map(to_u8))
            .collect()
    };
    let mut colors = palette.len() / 3;
    let mut transparent_index = None;
    if has_transparent {
        transparent_index = Some(u8::try_from(colors).expect("budget leaves a slot below 256"));
        palette.extend_from_slice(&[0; 3]);
        colors += 1;
    }
    Ok(QuantizeResult {
        palette,
        colors,
        transparent_index,
        exact,
    })
}

/// Nearest palette entry among the opaque entries. Exact palettes resolve through a 24-bit hash,
/// everything else through a 5-5-5 cache filled by an exact search on the first miss per bin.
struct PaletteMapper {
    opaque: Vec<[f64; 3]>,
    cache: Vec<Option<u8>>,
    exact: Option<ColorTable>,
}

impl PaletteMapper {
    /// Maps onto the opaque entries of `q`, never the transparent slot.
    fn new(q: &QuantizeResult) -> Self {
        let opaque = q.transparent_index.map_or(q.colors, usize::from);
        let triplets = q.palette[..opaque * 3].as_chunks::<3>().0;
        let exact = q.exact.then(|| {
            let mut table = ColorTable::new();
            for (i, &[r, g, b]) in triplets.iter().enumerate() {
                let key = color_key(r, g, b);
                let h = table.probe(key);
                if table.keys[h].is_none() {
                    table.keys[h] = Some(key);
                    table.slots[h] = u8::try_from(i).expect("at most 256 entries");
                }
            }
            table
        });
        Self {
            opaque: triplets.iter().map(|c| c.map(f64::from)).collect(),
            cache: vec![None; BINS],
            exact,
        }
    }

    fn lookup(&mut self, r: u8, g: u8, b: u8) -> u8 {
        if let Some(table) = &self.exact {
            let h = table.probe(color_key(r, g, b));
            if table.keys[h].is_some() {
                return table.slots[h];
            }
        }
        let bin = bin_of(r, g, b);
        if let Some(i) = self.cache[bin] {
            return i;
        }
        let i = nearest(&self.opaque, [r, g, b].map(f64::from));
        let i = u8::try_from(i).expect("at most 256 entries");
        self.cache[bin] = Some(i);
        i
    }
}

/// A palette ready for encoding, with a transparent slot whenever there is room for one.
struct Palette {
    rgb: Vec<u8>,
    colors: usize,
    transparent: Option<u8>,
    exact: bool,
}

impl Palette {
    fn color(&self, i: u8) -> &[u8] {
        &self.rgb[usize::from(i) * 3..][..3]
    }
}

fn build_palette(bufs: &[&[u8]], tb: f64) -> Result<(Rc<Palette>, PaletteMapper), ExportError> {
    let quantized = quantize_rgba(bufs, 256, tb)?;
    let mapper = PaletteMapper::new(&quantized);
    let QuantizeResult {
        mut palette,
        mut colors,
        transparent_index,
        exact,
    } = quantized;
    // Reserve a transparent slot even without transparency: diff frames write unchanged pixels with it.
    let transparent = transparent_index.or_else(|| {
        let slot = u8::try_from(colors).ok()?;
        palette.extend_from_slice(&[0; 3]);
        colors += 1;
        Some(slot)
    });
    let built = Palette {
        rgb: palette,
        colors,
        transparent,
        exact,
    };
    Ok((Rc::new(built), mapper))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the error rows are f32, as the TS Float32Array"
)]
fn diffuse(row: &mut [f32], at: usize, error: [f64; 3], share: f64) {
    for (v, e) in row[at..at + 3].iter_mut().zip(error) {
        *v = (f64::from(*v) + e * share) as f32;
    }
}

/// Maps one frame to palette indices with the asked dithering. An exact palette already has every color,
/// so dithering could only add noise.
#[expect(
    clippy::many_single_char_names,
    reason = "r, g, b, x, y and w are the pixel names"
)]
fn map_frame(
    rgba: &[u8],
    w: usize,
    p: &Palette,
    mapper: &mut PaletteMapper,
    tb: f64,
    dither: GifDither,
) -> Vec<u8> {
    let t = p.transparent.unwrap_or(0);
    let pixels = rgba.as_chunks::<4>().0;
    let clear = |px: &[u8; 4]| f64::from(px[3]) < tb;
    match if p.exact { GifDither::None } else { dither } {
        GifDither::None => pixels
            .iter()
            .map(|px| {
                if clear(px) {
                    t
                } else {
                    mapper.lookup(px[0], px[1], px[2])
                }
            })
            .collect(),
        GifDither::Bayer4 => {
            let opaque = p.transparent.map_or(p.colors, usize::from);
            let opaque = f64::from(u32::try_from(opaque).expect("at most 256"));
            let spread = 255.0 / pxfm::f_cbrt(opaque.max(2.0));
            pixels
                .iter()
                .enumerate()
                .map(|(i, px)| {
                    if clear(px) {
                        return t;
                    }
                    let cell = BAYER4[((i / w) & 3) << 2 | ((i % w) & 3)];
                    let off = ((f64::from(cell) + 0.5) / 16.0 - 0.5) * spread;
                    let [r, g, b] = [px[0], px[1], px[2]].map(|v| to_u8(f64::from(v) + off));
                    mapper.lookup(r, g, b)
                })
                .collect()
        }
        GifDither::FloydSteinberg => {
            // Serpentine. The error rows carry one padding pixel on each side.
            let mut out = vec![0; pixels.len()];
            let mut cur = vec![0.0_f32; (w + 2) * 3];
            let mut next = vec![0.0_f32; (w + 2) * 3];
            for (y, (row, indices)) in pixels.chunks(w).zip(out.chunks_mut(w)).enumerate() {
                let forward = y % 2 == 0;
                for k in 0..w {
                    let x = if forward { k } else { w - 1 - k };
                    let px = &row[x];
                    if clear(px) {
                        indices[x] = t;
                        continue;
                    }
                    let e = (x + 1) * 3;
                    let [r, g, b] = [0, 1, 2]
                        .map(|c| (f64::from(px[c]) + f64::from(cur[e + c])).clamp(0.0, 255.0));
                    let idx = mapper.lookup(to_u8(r), to_u8(g), to_u8(b));
                    indices[x] = idx;
                    let chosen = p.color(idx);
                    let error = [
                        r - f64::from(chosen[0]),
                        g - f64::from(chosen[1]),
                        b - f64::from(chosen[2]),
                    ];
                    let (ahead, behind) = if forward {
                        (e + 3, e - 3)
                    } else {
                        (e - 3, e + 3)
                    };
                    diffuse(&mut cur, ahead, error, 0.4375);
                    diffuse(&mut next, behind, error, 0.1875);
                    diffuse(&mut next, e, error, 0.3125);
                    diffuse(&mut next, ahead, error, 0.0625);
                }
                std::mem::swap(&mut cur, &mut next);
                next.fill(0.0);
            }
            out
        }
    }
}

struct Frame {
    indices: Vec<u8>,
    palette: Rc<Palette>,
}

impl Frame {
    fn is_transparent(&self, px: usize) -> bool {
        self.palette.transparent == Some(self.indices[px])
    }
}

/// `x0, y0, x1, y1`, the last two exclusive.
type Bounds = [usize; 4];

/// A frame whose rect and disposal can still change.
struct Pending {
    frame: Rc<Frame>,
    /// Canvas before this frame (`None` = clear), to write unchanged pixels as transparent.
    before: Option<Rc<Frame>>,
    bounds: Bounds,
    disposal: u8,
    delay_ms: f64,
}

/// Pixel `px` shows the same opaque color in both frames.
fn same_opaque(a: &Frame, b: &Frame, px: usize, mode: GifPaletteMode) -> bool {
    let (ia, ib) = (a.indices[px], b.indices[px]);
    if mode == GifPaletteMode::Global {
        return ia == ib && !a.is_transparent(px);
    }
    !a.is_transparent(px) && !b.is_transparent(px) && a.palette.color(ia) == b.palette.color(ib)
}

/// Bounding rect of the pixels `keep` picks.
fn bounds_of(w: usize, h: usize, keep: impl Fn(usize) -> bool) -> Option<Bounds> {
    let mut bounds: Option<Bounds> = None;
    for y in 0..h {
        for x in (0..w).filter(|x| keep(y * w + x)) {
            let b = bounds.get_or_insert([x, y, x + 1, y + 1]);
            *b = [b[0].min(x), b[1], b[2].max(x + 1), y + 1];
        }
    }
    bounds
}

#[expect(
    clippy::many_single_char_names,
    reason = "frame, width, height and two rects"
)]
fn widen_to_opaque(f: &mut Pending, w: usize, h: usize) {
    let Some(r) = bounds_of(w, h, |px| !f.frame.is_transparent(px)) else {
        return;
    };
    let b = f.bounds;
    f.bounds = [
        b[0].min(r[0]),
        b[1].min(r[1]),
        b[2].max(r[2]),
        b[3].max(r[3]),
    ];
}

/// Color table size as a power of two exponent, at least 1.
fn table_bits(colors: usize) -> u8 {
    let mut bits = 1;
    while 1 << bits < colors {
        bits += 1;
    }
    bits
}

fn write_table(out: &mut ByteWriter, p: &Palette, bits: u8) {
    out.bytes(&p.rgb[..p.colors * 3]);
    for _ in p.colors * 3..(1 << bits) * 3 {
        out.u8(0);
    }
}

fn le16(v: usize) -> u16 {
    u16::try_from(v).expect("frame sides are at most 65535")
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a non-negative number of centiseconds clamped to 16 bits"
)]
fn emit_frame(out: &mut ByteWriter, f: &Pending, w: usize, mode: GifPaletteMode) {
    let p = &f.frame.palette;
    let ticks = if f.delay_ms < 20.0 {
        2
    } else {
        js_round(f.delay_ms / 10.0).min(f64::from(u16::MAX)) as u16
    };
    out.bytes(&[0x21, 0xf9, 4]);
    out.u8(f.disposal << 2 | u8::from(p.transparent.is_some()));
    out.u16le(ticks);
    out.u8(p.transparent.unwrap_or(0));
    out.u8(0);
    let [x0, y0, x1, y1] = f.bounds;
    let bits = table_bits(p.colors);
    out.u8(0x2c);
    for v in [x0, y0, x1 - x0, y1 - y0] {
        out.u16le(le16(v));
    }
    match mode {
        GifPaletteMode::Global => out.u8(0),
        GifPaletteMode::PerFrame => {
            out.u8(0x80 | (bits - 1));
            write_table(out, p, bits);
        }
    }
    let mut sub = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        for px in y * w + x0..y * w + x1 {
            let unchanged = f
                .before
                .as_ref()
                .is_some_and(|before| same_opaque(before, &f.frame, px, mode));
            sub.push(match p.transparent {
                Some(t) if unchanged => t,
                _ => f.frame.indices[px],
            });
        }
    }
    let min_code = bits.max(2);
    out.u8(min_code);
    lzw_encode(&sub, min_code, out);
}

/// What frame `next` changes on the canvas `prev`.
enum Change {
    /// A pixel turns transparent, which disposal 1 cannot express.
    Clears,
    /// The same picture.
    Nothing,
    Within(Bounds),
}

fn change(prev: &Frame, next: &Frame, w: usize, h: usize, mode: GifPaletteMode) -> Change {
    if (0..w * h).any(|px| next.is_transparent(px) && !prev.is_transparent(px)) {
        return Change::Clears;
    }
    let changed = |px| !next.is_transparent(px) && !same_opaque(prev, next, px, mode);
    bounds_of(w, h, changed).map_or(Change::Nothing, Change::Within)
}

/// Encodes an animated `GIF89a`. All frames share one size (1..=65535 a side), 1..=`MAX_GIF_FRAMES`
/// frames, `frames * w * h <= 4 * MAX_RASTER_PIXELS`. With at most 255 distinct opaque colors (256
/// without transparency) the output is lossless.
///
/// # Errors
/// No frames, too many, unequal or malformed frames, over the pixel budget, a bad delay, loop count or
/// threshold.
///
/// # Panics
/// Never: every side is at most `MAX_SIDE` (65535) once the frames are checked.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 16 bits first"
)]
pub fn encode_animated_gif(
    frames: &[impl Borrow<RasterData>],
    opts: GifOptions<'_>,
) -> Result<Vec<u8>, ExportError> {
    let (width, height) = check_animation_frames(frames, MAX_GIF_FRAMES, "encodeAnimatedGif")?;
    let delays = frame_delays(opts.delays, frames.len(), "encodeAnimatedGif")?;
    if !opts.loop_count.is_finite() {
        return Err(invalid("encodeAnimatedGif: loop must be a finite number"));
    }
    let tb = opts.transparent_below.unwrap_or(DEFAULT_TRANSPARENT_BELOW);
    if !tb.is_finite() {
        return Err(invalid(
            "encodeAnimatedGif: transparentBelow must be finite",
        ));
    }
    let tb = tb.clamp(0.0, 256.0);
    let loop_count = js_round(opts.loop_count).clamp(0.0, f64::from(u16::MAX)) as u16;
    let mode = opts.palette;
    let (w, h) = (dim(width), dim(height));

    let guess = (w * h).saturating_mul(frames.len()) / 4;
    let mut out = ByteWriter::with_capacity(guess.clamp(1024, 1 << 24));
    out.ascii("GIF89a");
    out.u16le(le16(w));
    out.u16le(le16(h));
    let mut global = None;
    if mode == GifPaletteMode::Global {
        let bufs: Vec<&[u8]> = frames
            .iter()
            .map(|f| Borrow::<RasterData>::borrow(f).rgba.as_slice())
            .collect();
        let (palette, mapper) = build_palette(&bufs, tb)?;
        let bits = table_bits(palette.colors);
        // Global table, color resolution 8, background index 0, no pixel aspect.
        out.bytes(&[0xf0 | (bits - 1), 0, 0]);
        write_table(&mut out, &palette, bits);
        global = Some((palette, mapper));
    } else {
        out.bytes(&[0x70, 0, 0]);
    }
    out.bytes(&[0x21, 0xff, 11]);
    out.ascii("NETSCAPE2.0");
    out.bytes(&[3, 1]);
    out.u16le(loop_count);
    out.u8(0);

    // The frame the canvas shows, and the one not yet written.
    let mut shown: Option<(Rc<Frame>, Pending)> = None;
    let mut emitted = false;
    let mut first_has_transparency = false;
    for (source, delay_ms) in frames.iter().zip(delays) {
        let source: &RasterData = source.borrow();
        let (palette, indices) = if let Some((palette, mapper)) = &mut global {
            let indices = map_frame(&source.rgba, w, palette, mapper, tb, opts.dither);
            (Rc::clone(palette), indices)
        } else {
            let (palette, mut mapper) = build_palette(&[&source.rgba], tb)?;
            let indices = map_frame(&source.rgba, w, &palette, &mut mapper, tb, opts.dither);
            (palette, indices)
        };
        let frame = Rc::new(Frame { indices, palette });
        let full = |before, bounds| Pending {
            frame: Rc::clone(&frame),
            before,
            bounds,
            disposal: 1,
            delay_ms,
        };
        let Some((prev, mut pending)) = shown.take() else {
            first_has_transparency = (0..w * h).any(|px| frame.is_transparent(px));
            let pending = full(None, [0, 0, w, h]);
            shown = Some((frame, pending));
            continue;
        };
        let next = match change(&prev, &frame, w, h, mode) {
            Change::Nothing => {
                pending.delay_ms += delay_ms;
                shown = Some((prev, pending));
                continue;
            }
            Change::Clears => {
                pending.disposal = 2;
                widen_to_opaque(&mut pending, w, h);
                let own = bounds_of(w, h, |px| !frame.is_transparent(px));
                full(None, own.unwrap_or([0, 0, 1, 1]))
            }
            Change::Within(bounds) => full(Some(prev), bounds),
        };
        emit_frame(&mut out, &pending, w, mode);
        emitted = true;
        shown = Some((frame, next));
    }
    if let Some((_, mut pending)) = shown {
        if first_has_transparency && emitted {
            pending.disposal = 2;
            widen_to_opaque(&mut pending, w, h);
        }
        emit_frame(&mut out, &pending, w, mode);
    }
    out.u8(0x3b);
    Ok(out.finish())
}
