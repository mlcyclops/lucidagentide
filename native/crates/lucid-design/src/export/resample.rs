// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lanczos-3 resize, resize planning, unsharp mask, box blur (`resample.ts`).
//!
//! Resizing is separable (horizontal pass into an `f32` intermediate, then vertical) on premultiplied
//! color so transparent pixels never bleed dark fringes. When shrinking, the kernel is stretched by the
//! downscale factor, which makes it an area (anti-aliasing) filter instead of a point sampler.

use super::imaging::is_frame;
use super::{ExportError, dim, invalid};
use crate::jsnum::{js_round, to_u8};
use crate::limits::{MAX_RASTER_PIXELS, MAX_SIDE};
use crate::types::RasterData;
use crate::util::try_filled;

const LANCZOS_A: f64 = 3.0;

fn lanczos3(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    if x <= -LANCZOS_A || x >= LANCZOS_A {
        return 0.0;
    }
    let px = std::f64::consts::PI * x;
    (LANCZOS_A * pxfm::f_sin(px) * pxfm::f_sin(px / LANCZOS_A)) / (px * px)
}

/// One output sample: the first source sample it reads and its normalized weights.
struct Kernel {
    start: Vec<usize>,
    count: Vec<usize>,
    weights: Vec<f32>,
    taps: usize,
}

/// Normalized Lanczos-3 weights mapping `src_n` samples to `dst_n` samples (pixel centers aligned).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "sample counts are at most maxSide (65535); weights are f32 as in the TS Float32Array"
)]
fn build_weights(src_n: usize, dst_n: usize) -> Kernel {
    let scale = src_n as f64 / dst_n as f64;
    let filter_scale = scale.max(1.0);
    let support = LANCZOS_A * filter_scale;
    let taps = (support * 2.0).ceil() as usize + 1;
    let mut start = vec![0; dst_n];
    let mut count = vec![0; dst_n];
    let mut weights = vec![0.0_f32; dst_n * taps];
    for i in 0..dst_n {
        let center = (i as f64 + 0.5) * scale - 0.5;
        let lo = (center - support).ceil().max(0.0) as usize;
        let hi = (center + support).floor().min((src_n - 1) as f64) as usize;
        let row = &mut weights[i * taps..(i + 1) * taps];
        let mut n = 0;
        let mut sum = 0.0;
        for (slot, j) in row.iter_mut().zip(lo..=hi) {
            let w = lanczos3((j as f64 - center) / filter_scale);
            *slot = w as f32;
            sum += w;
            n += 1;
        }
        if sum != 0.0 {
            for slot in &mut row[..n] {
                *slot = (f64::from(*slot) / sum) as f32;
            }
        }
        start[i] = lo;
        count[i] = n;
    }
    Kernel {
        start,
        count,
        weights,
        taps,
    }
}

fn check_source(src: &RasterData) -> Result<(), ExportError> {
    if !is_frame(src) {
        return Err(invalid("source raster is malformed"));
    }
    Ok(())
}

fn check_target(w: u32, h: u32) -> Result<(), ExportError> {
    if w < 1 || h < 1 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(invalid("resize target must be integers 1..maxSide"));
    }
    if u64::from(w) * u64::from(h) > MAX_RASTER_PIXELS {
        return Err(invalid("resize target exceeds the pixel limit"));
    }
    Ok(())
}

/// Separable Lanczos-3 resample of a straight RGBA raster to `w` x `h`. Identity size returns an exact
/// copy.
///
/// # Errors
/// The source is malformed, or the target is outside `1..=maxSide` or over `maxRasterPixels`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    reason = "f64 accumulators are stored into an f32 plane, as the TS Float32Array does"
)]
pub fn resample_lanczos3(src: &RasterData, w: u32, h: u32) -> Result<RasterData, ExportError> {
    check_source(src)?;
    check_target(w, h)?;
    if src.width == w && src.height == h {
        return Ok(RasterData {
            width: w,
            height: h,
            rgba: {
                let mut rgba = Vec::new();
                rgba.try_reserve_exact(src.rgba.len())
                    .map_err(|_| ExportError::Memory)?;
                rgba.extend_from_slice(&src.rgba);
                rgba
            },
        });
    }
    let (sw, sh) = (dim(src.width), dim(src.height));
    let (dw, dh) = (dim(w), dim(h));
    // Premultiply (color scaled by alpha / 255, still in 0..255 units).
    let mut pre: Vec<f32> = try_filled(sw * sh * 4).ok_or(ExportError::Memory)?;
    for (d, s) in pre
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(src.rgba.as_chunks::<4>().0)
    {
        let a = f64::from(s[3]);
        let k = a / 255.0;
        d[0] = (f64::from(s[0]) * k) as f32;
        d[1] = (f64::from(s[1]) * k) as f32;
        d[2] = (f64::from(s[2]) * k) as f32;
        d[3] = f32::from(s[3]);
    }
    // Horizontal pass: sw x sh -> w x sh.
    let hx = build_weights(sw, dw);
    let mut mid: Vec<f32> = try_filled(dw * sh * 4).ok_or(ExportError::Memory)?;
    for (row, out) in pre.chunks_exact(sw * 4).zip(mid.chunks_exact_mut(dw * 4)) {
        for (x, d) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let weights = &hx.weights[x * hx.taps..][..hx.count[x]];
            let mut acc = [0.0_f64; 4];
            for (&wt, px) in weights
                .iter()
                .zip(row[hx.start[x] * 4..].as_chunks::<4>().0)
            {
                for (a, &v) in acc.iter_mut().zip(px) {
                    *a += f64::from(v) * f64::from(wt);
                }
            }
            for (d, a) in d.iter_mut().zip(acc) {
                *d = a as f32;
            }
        }
    }
    // Vertical pass: w x sh -> w x h, then un-premultiply and clamp.
    let vy = build_weights(sh, dh);
    let mut out: Vec<u8> = try_filled(dw * dh * 4).ok_or(ExportError::Memory)?;
    let stride = dw * 4;
    for (y, row) in out.chunks_exact_mut(stride).enumerate() {
        let weights = &vy.weights[y * vy.taps..][..vy.count[y]];
        for (x, d) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut si = vy.start[y] * stride + x * 4;
            let mut acc = [0.0_f64; 4];
            for &wt in weights {
                for (a, &v) in acc.iter_mut().zip(&mid[si..si + 4]) {
                    *a += f64::from(v) * f64::from(wt);
                }
                si += stride;
            }
            let [r, g, b, a] = acc;
            let a8 = to_u8(a);
            if a8 == 0 {
                continue; // fully transparent: leave 0,0,0,0
            }
            let inv = 255.0 / a.min(255.0);
            d.copy_from_slice(&[to_u8(r * inv), to_u8(g * inv), to_u8(b * inv), a8]);
        }
    }
    Ok(RasterData {
        width: w,
        height: h,
        rgba: out,
    })
}

/// What the user or an agent asked for. `scale` wins when given.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResizeRequest {
    /// Target width in pixels.
    pub width: Option<f64>,
    /// Target height in pixels.
    pub height: Option<f64>,
    /// Uniform factor on both sides.
    pub scale: Option<f64>,
    /// Derive the missing side from the source aspect.
    pub keep_aspect: bool,
}

/// Turn a resize request into target dimensions. With `keep_aspect` and only one of width/height, the
/// other is derived by rounding (min 1).
///
/// # Errors
/// Non-finite or non-positive numbers, sides over `maxSide`, areas over `maxRasterPixels`, or an empty
/// request. The message is shown to the user.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "both sides are integral and within 1..=maxSide by then"
)]
pub fn plan_resize(src_w: u32, src_h: u32, req: ResizeRequest) -> Result<(u32, u32), ExportError> {
    if src_w < 1 || src_h < 1 {
        return Err(invalid("source size must be positive integers"));
    }
    let (sw, sh) = (f64::from(src_w), f64::from(src_h));
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let (width, height) = if let Some(scale) = req.scale {
        if !positive(scale) {
            return Err(invalid("scale must be a finite number > 0"));
        }
        (js_round(sw * scale), js_round(sh * scale))
    } else {
        if req.width.is_some_and(|w| !positive(w)) {
            return Err(invalid("width must be a finite number > 0"));
        }
        if req.height.is_some_and(|h| !positive(h)) {
            return Err(invalid("height must be a finite number > 0"));
        }
        match (req.width, req.height) {
            (Some(w), Some(h)) => (js_round(w), js_round(h)),
            (Some(w), None) => {
                let w = js_round(w);
                let h = if req.keep_aspect {
                    js_round((w * sh) / sw)
                } else {
                    sh
                };
                (w, h)
            }
            (None, Some(h)) => {
                let h = js_round(h);
                let w = if req.keep_aspect {
                    js_round((h * sw) / sh)
                } else {
                    sw
                };
                (w, h)
            }
            (None, None) => return Err(invalid("width, height, or scale is required")),
        }
    };
    let (width, height) = (width.max(1.0), height.max(1.0));
    let max_side = f64::from(MAX_SIDE);
    if width > max_side || height > max_side {
        return Err(invalid(format!("side exceeds {MAX_SIDE}")));
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "maxRasterPixels is 2^28"
    )]
    let max_pixels = MAX_RASTER_PIXELS as f64;
    if width * height > max_pixels {
        return Err(invalid("area exceeds the pixel limit"));
    }
    Ok((width as u32, height as u32))
}

/// Sliding-window box average of `line.len()` samples (`stride` apart) with half-width `k`,
/// clamp-to-edge.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "k is at most maxSide; the plane is f32 as in the TS Float32Array"
)]
fn box_line(plane: &mut [f32], off: usize, stride: usize, k: usize, line: &mut [f32]) {
    let n = line.len();
    for (i, v) in line.iter_mut().enumerate() {
        *v = plane[off + i * stride];
    }
    let last = n - 1;
    // j in -k..=k, clamped to 0..=last.
    let mut sum: f64 = (0..=2 * k)
        .map(|j| f64::from(line[j.saturating_sub(k).min(last)]))
        .sum();
    let inv = 1.0 / (2 * k + 1) as f64;
    for i in 0..n {
        plane[off + i * stride] = (sum * inv) as f32;
        sum += f64::from(line[(i + k + 1).min(last)]) - f64::from(line[i.saturating_sub(k)]);
    }
}

/// Three passes of a separable box blur (approximates a gaussian) over a `w` x `h` float plane in place.
/// `radius` is the total support in pixels: each pass uses half-width `max(1, round(radius / 3))`.
/// Edges clamp (replicate). `radius <= 0` or NaN, and a plane smaller than `w * h`, leave it unchanged.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "k is clamped to the longer side of an in-memory plane"
)]
pub fn box_blur3(plane: &mut [f32], w: usize, h: usize, radius: f64) {
    if radius.is_nan() || radius <= 0.0 || w < 1 || h < 1 || plane.len() / w < h {
        return;
    }
    let longest = w.max(h);
    let k = js_round(radius / 3.0).max(1.0).min(longest as f64) as usize;
    let mut line = vec![0.0_f32; longest];
    for _ in 0..3 {
        for y in 0..h {
            box_line(plane, y * w, 1, k, &mut line[..w]);
        }
        for x in 0..w {
            box_line(plane, x, w, k, &mut line[..h]);
        }
    }
}

/// Unsharp mask: `out = src + amount * (src - blur(src))` on RGB (3-box blur of `radius`); alpha
/// untouched.
///
/// # Errors
/// The source is malformed, or `amount` / `radius` are not finite (`radius >= 0`).
pub fn unsharp(src: &RasterData, amount: f64, radius: f64) -> Result<RasterData, ExportError> {
    check_source(src)?;
    if !amount.is_finite() || !radius.is_finite() || radius < 0.0 {
        return Err(invalid(
            "unsharp amount and radius must be finite (radius >= 0)",
        ));
    }
    let mut out = src.rgba.clone();
    if amount != 0.0 && radius != 0.0 {
        let (w, h) = (dim(src.width), dim(src.height));
        let mut plane = vec![0.0_f32; w * h];
        for c in 0..3 {
            for (p, px) in plane.iter_mut().zip(src.rgba.as_chunks::<4>().0) {
                *p = f32::from(px[c]);
            }
            box_blur3(&mut plane, w, h, radius);
            for (i, (&blurred, px)) in plane.iter().zip(src.rgba.as_chunks::<4>().0).enumerate() {
                let v = f64::from(px[c]);
                out[i * 4 + c] = to_u8(v + amount * (v - f64::from(blurred)));
            }
        }
    }
    Ok(RasterData {
        width: src.width,
        height: src.height,
        rgba: out,
    })
}
