// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Brush masks, mask morphology, contours and SAM prompts (`mask.ts`).
//!
//! A mask pixel `(px, py)` covers the document point `(px + off_x + 0.5, py + off_y + 0.5)`, so strokes
//! are recorded in document coordinates and the mask can sit anywhere. Hints built here are the user's
//! own words and traces, the agent's instruction source, so text is cleaned and every list capped.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{js_max, js_min};
use crate::export::box_blur3;
use crate::jsnum::js_round;
use crate::limits::{MAX_LABEL, MAX_PATH_CMDS, MAX_POINTS_PER_STROKE, MAX_STROKES_PER_HINT};
use crate::types::{
    BrushStroke, HintIntent, MaskData, MaskHint, RasterData, Rect, StrokeMode, StrokePoint,
};
use crate::util::{clean_text, is_valid_id};

/// Widest brush.
pub const MAX_BRUSH_RADIUS: f64 = 4096.0;

/// Why a mask operation was refused. The text is the TypeScript's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MaskError {
    /// `alpha` does not hold `width * height` bytes; the field names the operand.
    #[error("{0} is malformed")]
    Malformed(&'static str),
    /// The raster does not hold 4 bytes a pixel.
    #[error("raster is malformed")]
    MalformedRaster,
    /// Radius not finite, not positive or over [`MAX_BRUSH_RADIUS`].
    #[error("brush radius must be finite, > 0 and <= {MAX_BRUSH_RADIUS}")]
    BrushRadius,
    /// Mask offset not finite.
    #[error("mask offset must be finite")]
    Offset,
    /// Feather radius not finite or negative.
    #[error("feather radius must be finite and >= 0")]
    FeatherRadius,
    /// Grow amount not finite.
    #[error("grow/shrink amount must be finite")]
    GrowAmount,
    /// Simplify tolerance not finite or negative.
    #[error("tolerance must be finite and >= 0")]
    Tolerance,
    /// Combined masks differ in size.
    #[error("masks must have the same dimensions")]
    SizeMismatch,
    /// Not a valid id.
    #[error("invalid mask id")]
    MaskId,
}

/// The size of a well formed mask.
fn dims(mask: &MaskData, what: &'static str) -> Result<(usize, usize), MaskError> {
    let area = u64::from(mask.width) * u64::from(mask.height);
    let side = |v| usize::try_from(v).map_err(|_| MaskError::Malformed(what));
    if u64::try_from(mask.alpha.len()) != Ok(area) {
        return Err(MaskError::Malformed(what));
    }
    Ok((side(mask.width)?, side(mask.height)?))
}

fn finite_point(p: &StrokePoint) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

/// Per point radius factor: pressure clamped to 0..1 when present and finite, else 1.
fn pressure(p: &StrokePoint) -> f64 {
    p.p.filter(|v| v.is_finite())
        .map_or(1.0, |v| v.clamp(0.0, 1.0))
}

/// One end of a capsule, in mask pixels.
#[derive(Clone, Copy)]
struct Dab {
    x: f64,
    y: f64,
    r: f64,
}

/// What capsules are stamped into.
struct Canvas<'a> {
    alpha: &'a mut [u8],
    width: u32,
    height: u32,
    hardness: f64,
    mode: StrokeMode,
}

impl Canvas<'_> {
    /// Stamps the segment `a`-`b` with the radius running linearly from `a.r` to `b.r`.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "bounds are clamped to the mask and coverage to 0..=255 before casting"
    )]
    #[expect(clippy::many_single_char_names, reason = "the geometry of one capsule")]
    fn capsule(&mut self, a: Dab, b: Dab) {
        let r_max = js_max(a.r, b.r);
        if r_max.is_nan() || r_max <= 0.0 {
            return;
        }
        // pixel centers are at (px + 0.5, py + 0.5) in the mask's frame
        let x0 = js_max(0.0, (js_min(a.x, b.x) - r_max - 0.5).floor());
        let x1 = js_min(
            f64::from(self.width) - 1.0,
            (js_max(a.x, b.x) + r_max - 0.5).ceil(),
        );
        let y0 = js_max(0.0, (js_min(a.y, b.y) - r_max - 0.5).floor());
        let y1 = js_min(
            f64::from(self.height) - 1.0,
            (js_max(a.y, b.y) + r_max - 0.5).ceil(),
        );
        let inside = x0 <= x1 && y0 <= y1;
        if !inside {
            return;
        }
        let (vx, vy) = (b.x - a.x, b.y - a.y);
        let len2 = vx * vx + vy * vy;
        let r_max2 = r_max * r_max;
        let stride = self.width as usize;
        for py in y0 as usize..=y1 as usize {
            let cy = py as f64 + 0.5 - a.y;
            let row = &mut self.alpha[py * stride..][..stride];
            for (px, pixel) in row
                .iter_mut()
                .enumerate()
                .take(x1 as usize + 1)
                .skip(x0 as usize)
            {
                let cx = px as f64 + 0.5 - a.x;
                let t = if len2 > 0.0 {
                    (cx * vx + cy * vy) / len2
                } else {
                    0.0
                };
                let t = t.clamp(0.0, 1.0);
                let (ex, ey) = (cx - t * vx, cy - t * vy);
                let d2 = ex * ex + ey * ey;
                if d2 >= r_max2 {
                    continue;
                }
                let r = a.r + (b.r - a.r) * t;
                let d = d2.sqrt();
                if d >= r {
                    continue;
                }
                // Falloff band: r * (1 - hardness), at least about 1 px (the whole radius when smaller).
                let band = js_min(r, js_max(r * (1.0 - self.hardness), 1.0));
                let coverage = if d <= r - band {
                    1.0
                } else {
                    let u = (r - d) / band;
                    u * u * (3.0 - 2.0 * u)
                };
                let v = js_round(coverage * 255.0) as u8;
                match self.mode {
                    StrokeMode::Add => *pixel = v.max(*pixel),
                    StrokeMode::Subtract => *pixel = (255 - v).min(*pixel),
                }
            }
        }
    }

    /// Walks the polyline, a capsule between samples spaced by at most a quarter radius (min 0.5 px).
    fn polyline(&mut self, points: &[Dab]) {
        let Some(&first) = points.first() else {
            return;
        };
        if points.len() == 1 {
            self.capsule(first, first);
            return;
        }
        let mut at = first;
        let mut carry = 0.0; // arc length since the last sample
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let length = (b.x - a.x).hypot(b.y - a.y);
            if !length.is_finite() {
                // the TypeScript never leaves this segment
                (at, carry) = (b, 0.0);
                continue;
            }
            let part = |pos: f64| if length > 0.0 { pos / length } else { 0.0 };
            let sample = |pos: f64| {
                let t = part(pos);
                Dab {
                    x: a.x + (b.x - a.x) * t,
                    y: a.y + (b.y - a.y) * t,
                    r: a.r + (b.r - a.r) * t,
                }
            };
            let mut pos = 0.0;
            loop {
                let here = a.r + (b.r - a.r) * part(pos);
                // length / 1024 bounds the work on a single huge segment with a varying radius
                let step = 0.5_f64.max(here.min(at.r) / 4.0).max(length / 1024.0);
                let need = 0.0_f64.max(step - carry);
                if pos + need > length {
                    carry += length - pos;
                    break;
                }
                pos += need;
                carry = 0.0;
                let next = sample(pos);
                self.capsule(at, next);
                at = next;
                #[expect(clippy::float_cmp, reason = "only an exactly constant radius may jump")]
                if a.r == b.r && length > 0.0 {
                    // one capsule to the last on-grid sample of this segment is exact, so jump there
                    let m = ((length - pos) / step).floor();
                    if m >= 1.0 {
                        pos += m * step;
                        let next = Dab {
                            r: a.r,
                            ..sample(pos)
                        };
                        self.capsule(at, next);
                        at = next;
                    }
                }
            }
        }
        self.capsule(at, points[points.len() - 1]);
    }
}

/// Rasterizes a brush stroke (document coordinates) into the mask. Add takes the larger coverage,
/// subtract the smaller of the old and the complement. Non-finite points are ignored.
///
/// # Errors
/// [`MaskError`] for a malformed mask, a bad radius or a non-finite offset.
pub fn rasterize_stroke(
    mask: &mut MaskData,
    stroke: &BrushStroke,
    off_x: f64,
    off_y: f64,
) -> Result<(), MaskError> {
    dims(mask, "mask")?;
    let radius = stroke.radius;
    if !radius.is_finite() || radius <= 0.0 || radius > MAX_BRUSH_RADIUS {
        return Err(MaskError::BrushRadius);
    }
    if !off_x.is_finite() || !off_y.is_finite() {
        return Err(MaskError::Offset);
    }
    let points: Vec<Dab> = stroke
        .points
        .iter()
        .filter(|p| finite_point(p))
        .map(|p| Dab {
            x: p.x - off_x,
            y: p.y - off_y,
            r: radius * pressure(p),
        })
        .collect();
    if mask.width == 0 || mask.height == 0 {
        return Ok(());
    }
    let hardness = if stroke.hardness.is_finite() {
        stroke.hardness.clamp(0.0, 1.0)
    } else {
        1.0
    };
    Canvas {
        alpha: &mut mask.alpha,
        width: mask.width,
        height: mask.height,
        hardness,
        mode: stroke.mode,
    }
    .polyline(&points);
    Ok(())
}

/// A feathered copy: three separable box blurs (a gaussian approximation) with total support `radius`.
/// Radius 0 copies.
///
/// # Errors
/// [`MaskError`] for a malformed mask or a bad radius.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
pub fn feather_mask(mask: &MaskData, radius: f64) -> Result<MaskData, MaskError> {
    let (w, h) = dims(mask, "mask")?;
    if !radius.is_finite() || radius < 0.0 {
        return Err(MaskError::FeatherRadius);
    }
    if radius == 0.0 || mask.alpha.is_empty() {
        return Ok(mask.clone());
    }
    let mut plane: Vec<f32> = mask.alpha.iter().map(|&a| f32::from(a)).collect();
    box_blur3(&mut plane, w, h, radius);
    let alpha = plane
        .iter()
        .map(|&v| js_round(v.into()).clamp(0.0, 255.0) as u8)
        .collect();
    Ok(MaskData {
        width: mask.width,
        height: mask.height,
        alpha,
    })
}

/// 1-D van Herk / Gil-Werman running max or min over a window of `2k + 1`.
struct Window {
    k: usize,
    grow: bool,
    /// Running extreme from each window's start and from its end.
    g: Vec<u8>,
    h: Vec<u8>,
}

impl Window {
    /// `px`'s sign picks max or min.
    fn new(px: f64, k: usize, longest: usize) -> Self {
        let size = (longest + 2 * k).div_ceil(2 * k + 1) * (2 * k + 1);
        Self {
            k,
            grow: px > 0.0,
            g: vec![0; size],
            h: vec![0; size],
        }
    }

    /// Filters `line` in place. Samples outside it are the identity, so borders neither grow nor erode.
    fn run(&mut self, line: &mut [u8]) {
        let (n, k, grow) = (line.len(), self.k, self.grow);
        let window = 2 * k + 1;
        let pad = if grow { 0 } else { u8::MAX };
        let total = (n + 2 * k).div_ceil(window) * window;
        let pick = |a: u8, b: u8| if grow { a.max(b) } else { a.min(b) };
        // padded sample p maps to line[p - k]
        let sample = |p: usize| {
            p.checked_sub(k)
                .and_then(|q| line.get(q))
                .copied()
                .unwrap_or(pad)
        };
        let g = &mut self.g[..total];
        let h = &mut self.h[..total];
        for (start, (g, h)) in g.chunks_mut(window).zip(h.chunks_mut(window)).enumerate() {
            let at = start * window;
            let mut run = pad;
            for (i, slot) in g.iter_mut().enumerate() {
                run = pick(run, sample(at + i));
                *slot = run;
            }
            run = pad;
            for (i, slot) in h.iter_mut().enumerate().rev() {
                run = pick(run, sample(at + i));
                *slot = run;
            }
        }
        // the window centered at x covers padded x .. x + 2k
        for (x, v) in line.iter_mut().enumerate() {
            *v = pick(self.h[x], self.g[x + 2 * k]);
        }
    }
}

/// Dilates (`px > 0`) or erodes (`px < 0`) the coverage by a square of side `2 * round(|px|) + 1`, in
/// constant time per pixel. Soft edges stay soft.
///
/// # Errors
/// [`MaskError`] for a malformed mask or a non-finite amount.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "non-negative and at most the longer side of an allocated mask"
)]
pub fn grow_shrink_mask(mask: &MaskData, px: f64) -> Result<MaskData, MaskError> {
    let (w, h) = dims(mask, "mask")?;
    if !px.is_finite() {
        return Err(MaskError::GrowAmount);
    }
    let longest = w.max(h);
    let k = px.abs().round().min(longest as f64) as usize;
    let mut out = mask.clone();
    if k == 0 || w == 0 || h == 0 {
        return Ok(out);
    }
    let mut window = Window::new(px, k, longest);
    for row in out.alpha.chunks_exact_mut(w) {
        window.run(row);
    }
    let mut column = vec![0; h];
    for x in 0..w {
        for (v, row) in column.iter_mut().zip(out.alpha.chunks_exact(w)) {
            *v = row[x];
        }
        window.run(&mut column);
        for (v, row) in column.iter().zip(out.alpha.chunks_exact_mut(w)) {
            row[x] = *v;
        }
    }
    Ok(out)
}

/// The bounding box, in mask pixels, of coverage at or above `threshold` (the TypeScript's default is 1).
///
/// # Errors
/// [`MaskError::Malformed`].
pub fn mask_bbox(mask: &MaskData, threshold: u8) -> Result<Option<Rect>, MaskError> {
    let (w, _) = dims(mask, "mask")?;
    let mut found: Option<(usize, usize, usize, usize)> = None;
    for (y, row) in mask.alpha.chunks_exact(w.max(1)).enumerate() {
        for (x, _) in row.iter().enumerate().filter(|(_, a)| **a >= threshold) {
            let b = found.get_or_insert((x, y, x, y));
            *b = (b.0.min(x), b.1, b.2.max(x), y);
        }
    }
    let f = |v: usize| u32::try_from(v).map_or(f64::MAX, f64::from);
    Ok(found.map(|(x0, y0, x1, y1)| Rect {
        x: f(x0),
        y: f(y0),
        w: f(x1 - x0 + 1),
        h: f(y1 - y0 + 1),
    }))
}

/// Pixels with coverage at or above `threshold` (the TypeScript's default is 128).
///
/// # Errors
/// [`MaskError::Malformed`].
pub fn mask_area(mask: &MaskData, threshold: u8) -> Result<usize, MaskError> {
    dims(mask, "mask")?;
    Ok(mask.alpha.iter().filter(|a| **a >= threshold).count())
}

/// The marching squares segments, from crossing to crossing, in the order they were found.
#[derive(Default)]
struct Segments {
    order: Vec<usize>,
    next: HashMap<usize, usize>,
}

impl Segments {
    fn set(&mut self, from: usize, to: usize) {
        if self.next.insert(from, to).is_none() {
            self.order.push(from);
        }
    }
}

/// The segments of every 2x2 cell of the mask padded with a zero border.
fn segments(mask: &MaskData, w: usize, h: usize, threshold: u8) -> Segments {
    let cap = MAX_PATH_CMDS * 4;
    let gw = w + 2; // padded sample columns
    // sample (i - 1, j - 1) of the mask, 0 outside it
    let inside = |i: usize, j: usize| {
        i > 0 && j > 0 && i <= w && j <= h && mask.alpha[(j - 1) * w + (i - 1)] >= threshold
    };
    // Crossing ids: between samples (i, j) and (i + 1, j) even, between (i, j) and (i, j + 1) odd.
    let across = |i: usize, j: usize| (j * gw + i) * 2;
    let down = |i: usize, j: usize| (j * gw + i) * 2 + 1;
    let mut out = Segments::default();
    for j in 0..=h {
        for i in 0..=w {
            let code = u8::from(inside(i, j)) * 8
                + u8::from(inside(i + 1, j)) * 4
                + u8::from(inside(i + 1, j + 1)) * 2
                + u8::from(inside(i, j + 1));
            if code == 0 || code == 15 {
                continue;
            }
            let (top, bottom) = (across(i, j), across(i, j + 1));
            let (left, right) = (down(i, j), down(i + 1, j));
            match code {
                1 => out.set(left, bottom),
                2 => out.set(bottom, right),
                3 => out.set(left, right),
                4 => out.set(right, top),
                5 => {
                    out.set(right, top);
                    out.set(left, bottom);
                }
                6 => out.set(bottom, top),
                7 => out.set(left, top),
                8 => out.set(top, left),
                9 => out.set(top, bottom),
                10 => {
                    out.set(top, left);
                    out.set(bottom, right);
                }
                11 => out.set(top, right),
                12 => out.set(right, left),
                13 => out.set(right, bottom),
                _ => out.set(bottom, left),
            }
            if out.order.len() > cap {
                return out;
            }
        }
    }
    out
}

/// Marching squares over the binarized mask padded with a zero border, so every contour closes. Points
/// are edge midpoints: a filled rectangle of pixels `[x0, x0 + w)` traces at `x = x0 .. x0 + w`.
/// Diagonal foreground pixels stay separate; the inside is on the right (y down); loops are ordered by
/// their first cell and only complete ones are returned, up to [`MAX_PATH_CMDS`] points.
///
/// # Errors
/// [`MaskError::Malformed`].
#[expect(clippy::many_single_char_names, reason = "sizes and cell coordinates")]
pub fn trace_contours(mask: &MaskData, threshold: u8) -> Result<Vec<Vec<[f64; 2]>>, MaskError> {
    let (w, h) = dims(mask, "mask")?;
    let Segments { order, mut next } = segments(mask, w, h, threshold);
    let gw = w + 2;
    let f = |v: usize| u32::try_from(v).map_or(f64::MAX, f64::from);
    let mut out = Vec::new();
    let mut total = 0;
    for start in order {
        if !next.contains_key(&start) {
            continue;
        }
        let mut points = Vec::new();
        let (mut at, mut closed) = (start, false);
        loop {
            let cell = at / 2;
            let (i, j) = (f(cell % gw), f(cell / gw));
            points.push(if at.is_multiple_of(2) {
                [i, j - 0.5]
            } else {
                [i - 0.5, j]
            });
            let Some(to) = next.remove(&at) else {
                break;
            };
            if to == start {
                closed = true;
                break;
            }
            at = to;
        }
        if !closed {
            continue; // cut by the segment cap
        }
        if total + points.len() > MAX_PATH_CMDS {
            break;
        }
        total += points.len();
        out.push(points);
    }
    Ok(out)
}

/// Ramer-Douglas-Peucker simplification with an explicit stack. Keeps the first and last points.
///
/// # Errors
/// [`MaskError::Tolerance`].
pub fn simplify_polyline(points: &[[f64; 2]], tolerance: f64) -> Result<Vec<[f64; 2]>, MaskError> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(MaskError::Tolerance);
    }
    let n = points.len();
    if n <= 2 {
        return Ok(points.to_vec());
    }
    let mut keep = vec![false; n];
    (keep[0], keep[n - 1]) = (true, true);
    let tolerance2 = tolerance * tolerance;
    let mut stack = vec![(0, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        if hi - lo < 2 {
            continue;
        }
        let [ax, ay] = points[lo];
        let (vx, vy) = (points[hi][0] - ax, points[hi][1] - ay);
        let len2 = vx * vx + vy * vy;
        let (mut best, mut worst) = (lo, -1.0);
        for (i, &[x, y]) in points.iter().enumerate().take(hi).skip(lo + 1) {
            let (wx, wy) = (x - ax, y - ay);
            let d2 = if len2 == 0.0 {
                wx * wx + wy * wy
            } else {
                // squared distance to the infinite line, classic RDP
                let cross = vx * wy - vy * wx;
                (cross * cross) / len2
            };
            if d2 > worst {
                (best, worst) = (i, d2);
            }
        }
        if worst > tolerance2 {
            keep[best] = true;
            stack.push((lo, best));
            stack.push((best, hi));
        }
    }
    Ok(points
        .iter()
        .zip(keep)
        .filter_map(|(p, keep)| keep.then_some(*p))
        .collect())
}

/// A raster with alpha multiplied by the mask, which sits at `(dx, dy)` in raster space; outside it the
/// alpha is 0.
///
/// # Errors
/// [`MaskError`] for a malformed mask or raster.
pub fn apply_mask(
    raster: &RasterData,
    mask: &MaskData,
    dx: i64,
    dy: i64,
) -> Result<RasterData, MaskError> {
    let (mask_w, mask_h) = dims(mask, "mask")?;
    let bytes = u64::from(raster.width)
        .checked_mul(u64::from(raster.height))
        .and_then(|a| a.checked_mul(4));
    if bytes.is_none() || u64::try_from(raster.rgba.len()).ok() != bytes {
        return Err(MaskError::MalformedRaster);
    }
    let mut out = raster.clone();
    let w = usize::try_from(raster.width).map_err(|_| MaskError::MalformedRaster)?;
    // where a raster coordinate falls in the mask
    let within = |v: usize, offset: i64, size: usize| {
        let v = i64::try_from(v).ok()?.checked_sub(offset)?;
        usize::try_from(v).ok().filter(|v| *v < size)
    };
    for (i, pixel) in out.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let coverage = within(i / w, dy, mask_h)
            .zip(within(i % w, dx, mask_w))
            .map_or(0, |(y, x)| mask.alpha[y * mask_w + x]);
        // round(a * c / 255) in integers: a tie cannot happen with an odd divisor
        let scaled = (u32::from(pixel[3]) * u32::from(coverage) + 127) / 255;
        pixel[3] = u8::try_from(scaled).unwrap_or(u8::MAX);
    }
    Ok(out)
}

/// The complement of the coverage.
///
/// # Errors
/// [`MaskError::Malformed`].
pub fn invert_mask(mask: &MaskData) -> Result<MaskData, MaskError> {
    dims(mask, "mask")?;
    Ok(MaskData {
        width: mask.width,
        height: mask.height,
        alpha: mask.alpha.iter().map(|a| 255 - a).collect(),
    })
}

/// How two masks combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed add | subtract | intersect union"
)]
pub enum MaskOp {
    /// `max(a, b)`
    Add,
    /// `min(a, 255 - b)`
    Subtract,
    /// `min(a, b)`
    Intersect,
}

/// Combines two masks of the same size.
///
/// # Errors
/// [`MaskError`] for a malformed operand or different sizes.
pub fn combine_masks(a: &MaskData, b: &MaskData, op: MaskOp) -> Result<MaskData, MaskError> {
    dims(a, "first mask")?;
    dims(b, "second mask")?;
    if (a.width, a.height) != (b.width, b.height) {
        return Err(MaskError::SizeMismatch);
    }
    let combine = |a: u8, b: u8| match op {
        MaskOp::Add => a.max(b),
        MaskOp::Subtract => a.min(255 - b),
        MaskOp::Intersect => a.min(b),
    };
    Ok(MaskData {
        width: a.width,
        height: a.height,
        alpha: a
            .alpha
            .iter()
            .zip(&b.alpha)
            .map(|(&a, &b)| combine(a, b))
            .collect(),
    })
}

/// 8 base-36 characters. A hint id has to be unique, not secret: std's hasher keys come from the OS
/// and differ for every instance.
fn random_suffix() -> String {
    RandomState::new()
        .build_hasher()
        .finish()
        .to_le_bytes()
        .iter()
        .filter_map(|b| char::from_digit(u32::from(b % 36), 36))
        .collect()
}

/// A deep copy with the caps applied: finite points only, radius in (0, 4096], hardness and pressure in
/// 0..1.
fn sanitize_strokes(strokes: &[BrushStroke]) -> Vec<BrushStroke> {
    strokes
        .iter()
        .filter(|s| s.radius.is_finite() && s.radius > 0.0)
        .filter_map(|s| {
            let points: Vec<StrokePoint> = s
                .points
                .iter()
                .filter(|p| finite_point(p))
                .take(MAX_POINTS_PER_STROKE)
                .map(|p| StrokePoint {
                    x: p.x,
                    y: p.y,
                    p: p.p.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0)),
                })
                .collect();
            let hardness = if s.hardness.is_finite() {
                s.hardness.clamp(0.0, 1.0)
            } else {
                1.0
            };
            (!points.is_empty()).then(|| BrushStroke {
                points,
                radius: s.radius.min(MAX_BRUSH_RADIUS),
                hardness,
                mode: s.mode,
            })
        })
        .take(MAX_STROKES_PER_HINT)
        .collect()
}

/// A hint from the user's strokes and label. The mask sits at `(off_x, off_y)` in document coordinates,
/// in which the bbox is reported (all zero for an empty mask).
///
/// # Errors
/// [`MaskError`] for a bad mask id, a non-finite offset or a malformed mask.
pub fn hint_from_strokes(
    mask_id: &str,
    strokes: &[BrushStroke],
    label: &str,
    intent: HintIntent,
    mask: &MaskData,
    off_x: f64,
    off_y: f64,
) -> Result<MaskHint, MaskError> {
    if !is_valid_id(mask_id) {
        return Err(MaskError::MaskId);
    }
    if !off_x.is_finite() || !off_y.is_finite() {
        return Err(MaskError::Offset);
    }
    let bbox = mask_bbox(mask, 1)?.map_or(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        },
        |b| Rect {
            x: b.x + off_x,
            y: b.y + off_y,
            ..b
        },
    );
    let area = mask_area(mask, 128)?;
    Ok(MaskHint {
        id: format!("hint_{}", random_suffix()),
        mask_id: mask_id.to_owned(),
        label: clean_text(label, MAX_LABEL),
        intent,
        strokes: sanitize_strokes(strokes),
        bbox,
        area: u32::try_from(area).map_or(f64::MAX, f64::from),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| (d.as_secs_f64() * 1000.0).floor()),
    })
}

/// SAM point and box prompts.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompts {
    /// Points of add strokes, whole numbers.
    pub positive: Vec<[f64; 2]>,
    /// Points of subtract strokes.
    pub negative: Vec<[f64; 2]>,
    /// `[x0, y0, x1, y1]`.
    pub bbox: [f64; 4],
}

/// A stroke with something to sample.
struct Usable {
    points: Vec<[f64; 2]>,
    /// Cumulative arc length at each point.
    length: Vec<f64>,
    radius: f64,
    mode: StrokeMode,
    /// Points it would take with spacing of at least its radius.
    demand: f64,
}

impl Usable {
    fn new(s: &BrushStroke) -> Option<Self> {
        let points: Vec<[f64; 2]> = s
            .points
            .iter()
            .filter(|p| finite_point(p))
            .take(MAX_POINTS_PER_STROKE)
            .map(|p| [p.x, p.y])
            .collect();
        if points.is_empty() {
            return None;
        }
        let radius = if s.radius.is_finite() && s.radius > 0.0 {
            s.radius.min(MAX_BRUSH_RADIUS)
        } else {
            0.0
        };
        let mut length = vec![0.0];
        for pair in points.windows(2) {
            let previous = length[length.len() - 1];
            length.push(previous + (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]));
        }
        let demand = (length[length.len() - 1] / radius.max(1.0)).floor() + 1.0;
        Some(Self {
            points,
            length,
            radius,
            mode: s.mode,
            demand,
        })
    }

    fn total(&self) -> f64 {
        self.length[self.length.len() - 1]
    }

    /// The point at arc length `s`, rounded.
    fn at(&self, s: f64) -> [f64; 2] {
        let (mut lo, mut hi) = (0, self.points.len() - 1);
        while hi > lo + 1 {
            let mid = lo.midpoint(hi);
            if self.length[mid] <= s {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (a, b) = (self.points[lo], self.points[hi]);
        let segment = self.length[hi] - self.length[lo];
        let t = if segment > 0.0 {
            js_min(1.0, js_max(0.0, (s - self.length[lo]) / segment))
        } else {
            0.0
        };
        std::array::from_fn(|k| js_round(a[k] + (b[k] - a[k]) * t))
    }
}

/// One point for every stroke while the budget lasts, the rest split by remaining demand.
fn allocate(strokes: &[Usable], max: usize) -> Vec<f64> {
    let mut alloc = vec![0.0; strokes.len()];
    let given_one = strokes.len().min(max);
    alloc[..given_one].fill(1.0);
    let f = |v: usize| u32::try_from(v).map_or(f64::from(u32::MAX), f64::from);
    let budget = f(max - given_one);
    let extra: f64 = strokes[..given_one].iter().map(|u| u.demand - 1.0).sum();
    if extra <= budget {
        for (a, u) in alloc.iter_mut().zip(&strokes[..given_one]) {
            *a = u.demand;
        }
    } else if budget > 0.0 {
        let mut given = 0.0;
        for (a, u) in alloc.iter_mut().zip(&strokes[..given_one]) {
            let share = ((u.demand - 1.0) * budget / extra).floor();
            *a += share;
            given += share;
        }
        for (a, u) in alloc.iter_mut().zip(&strokes[..given_one]) {
            if given < budget && *a < u.demand {
                *a += 1.0;
                given += 1.0;
            }
        }
    }
    alloc
}

/// SAM prompts from brush strokes (document coordinates). Each stroke is sampled evenly by arc length
/// with spacing of at least its radius, add strokes giving positive points and subtract strokes negative
/// ones, `max` in total (the TypeScript's default is 64). The box is the union of the add strokes grown
/// by their radius, of all strokes when none adds.
pub fn strokes_to_prompts(strokes: &[BrushStroke], max: usize) -> Prompts {
    let usable: Vec<Usable> = strokes.iter().filter_map(Usable::new).collect();
    let mut out = Prompts {
        positive: Vec::new(),
        negative: Vec::new(),
        bbox: [0.0; 4],
    };
    for (u, k) in usable.iter().zip(allocate(&usable, max)) {
        let target = match u.mode {
            StrokeMode::Add => &mut out.positive,
            StrokeMode::Subtract => &mut out.negative,
        };
        #[expect(clippy::float_cmp, reason = "a whole number of points")]
        if k == 1.0 {
            target.push(u.at(u.total() / 2.0));
        } else {
            let mut j = 0.0;
            while j < k {
                target.push(u.at(u.total() * j / (k - 1.0)));
                j += 1.0;
            }
        }
    }
    let any_add = usable.iter().any(|u| u.mode == StrokeMode::Add);
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for u in usable
        .iter()
        .filter(|u| !any_add || u.mode == StrokeMode::Add)
    {
        for &[x, y] in &u.points {
            b = [
                b[0].min(x - u.radius),
                b[1].min(y - u.radius),
                b[2].max(x + u.radius),
                b[3].max(y + u.radius),
            ];
        }
    }
    if b[0] < f64::INFINITY {
        out.bbox = [b[0].floor(), b[1].floor(), b[2].ceil(), b[3].ceil()];
    }
    out
}
