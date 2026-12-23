// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! W3C Compositing and Blending Level 1 on straight RGBA8 rasters (`blend.ts`): separable modes (10.1),
//! non-separable modes through Lum / `ClipColor` / `SetSat` (10.2), the general formula
//! `Cs' = (1 - ab) * Cs + ab * B(Cb, Cs)` and source-over.

use crate::types::{BlendMode, MaskData, RasterData};
use crate::util::index;

type Rgb = [f64; 3];

fn soft_light(cb: f64, cs: f64) -> f64 {
    if cs <= 0.5 {
        return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
    }
    let d = if cb <= 0.25 {
        ((16.0 * cb - 12.0) * cb + 4.0) * cb
    } else {
        cb.sqrt()
    };
    cb + (2.0 * cs - 1.0) * (d - cb)
}

/// Multiply(Cb, 2 * Cs) or Screen(Cb, 2 * Cs - 1).
fn hard_light(cb: f64, cs: f64) -> f64 {
    if cs <= 0.5 {
        return cb * 2.0 * cs;
    }
    let s = 2.0 * cs - 1.0;
    cb + s - cb * s
}

fn color_dodge(cb: f64, cs: f64) -> f64 {
    if cb == 0.0 {
        0.0
    } else if cs >= 1.0 {
        1.0
    } else {
        (cb / (1.0 - cs)).min(1.0)
    }
}

fn color_burn(cb: f64, cs: f64) -> f64 {
    if cb >= 1.0 {
        1.0
    } else if cs <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - cb) / cs).min(1.0)
    }
}

fn lum([red, green, blue]: Rgb) -> f64 {
    0.3 * red + 0.59 * green + 0.11 * blue
}

fn min(c: Rgb) -> f64 {
    c[0].min(c[1]).min(c[2])
}

fn max(c: Rgb) -> f64 {
    c[0].max(c[1]).max(c[2])
}

/// `ClipColor` exactly per spec: the extremes are taken before either correction.
fn clip_color(mut color: Rgb) -> Rgb {
    let luma = lum(color);
    let (low, high) = (min(color), max(color));
    if low < 0.0 && luma - low > 0.0 {
        let scale = luma / (luma - low);
        color = color.map(|v| luma + (v - luma) * scale);
    }
    if high > 1.0 && high - luma > 0.0 {
        let scale = (1.0 - luma) / (high - luma);
        color = color.map(|v| luma + (v - luma) * scale);
    }
    color
}

fn set_lum(color: Rgb, luma: f64) -> Rgb {
    let shift = luma - lum(color);
    clip_color(color.map(|v| v + shift))
}

/// `SetSat`: the middle channel scaled into 0..s, the largest s, the smallest 0 (all 0 for a gray).
fn set_sat(color: Rgb, saturation: f64) -> Rgb {
    let [red, green, blue] = color;
    let (hi, mid, lo) = match (red >= green, green >= blue, red >= blue) {
        (true, true, _) => (0, 1, 2),
        (true, false, true) => (0, 2, 1),
        (true, false, false) => (2, 0, 1),
        (false, _, true) => (1, 0, 2),
        (false, true, false) => (1, 2, 0),
        (false, false, false) => (2, 1, 0),
    };
    let mut out = [0.0; 3];
    if color[hi] > color[lo] {
        out[mid] = ((color[mid] - color[lo]) * saturation) / (color[hi] - color[lo]);
        out[hi] = saturation;
    }
    out
}

fn sat(c: Rgb) -> f64 {
    max(c) - min(c)
}

type Separable = fn(f64, f64) -> f64;
type NonSeparable = fn(Rgb, Rgb) -> Rgb;

/// A mode's function, chosen once per composite rather than per pixel.
#[derive(Clone, Copy)]
enum Mix {
    Channel(Separable),
    Color(NonSeparable),
}

fn mix(mode: BlendMode) -> Mix {
    use Mix::{Channel, Color};
    match mode {
        BlendMode::Normal => Channel(|_, cs| cs),
        BlendMode::Multiply => Channel(|cb, cs| cb * cs),
        BlendMode::Screen => Channel(|cb, cs| cb + cs - cb * cs),
        BlendMode::Overlay => Channel(|cb, cs| hard_light(cs, cb)),
        BlendMode::Darken => Channel(f64::min),
        BlendMode::Lighten => Channel(f64::max),
        BlendMode::ColorDodge => Channel(color_dodge),
        BlendMode::ColorBurn => Channel(color_burn),
        BlendMode::HardLight => Channel(hard_light),
        BlendMode::SoftLight => Channel(soft_light),
        BlendMode::Difference => Channel(|cb, cs| (cb - cs).abs()),
        BlendMode::Exclusion => Channel(|cb, cs| cb + cs - 2.0 * cb * cs),
        BlendMode::Hue => Color(|cb, cs| set_lum(set_sat(cs, sat(cb)), lum(cb))),
        BlendMode::Saturation => Color(|cb, cs| set_lum(set_sat(cb, sat(cs)), lum(cb))),
        BlendMode::Color => Color(|cb, cs| set_lum(cs, lum(cb))),
        BlendMode::Luminosity => Color(|cb, cs| set_lum(cb, lum(cs))),
    }
}

/// `B(Cb, Cs)` on one channel in 0..1; `None` for the four modes that work on whole colors.
pub fn blend_channel(mode: BlendMode, cb: f64, cs: f64) -> Option<f64> {
    match mix(mode) {
        Mix::Channel(f) => Some(f(cb, cs)),
        Mix::Color(_) => None,
    }
}

/// `B(Cb, Cs)` of hue, saturation, color or luminosity; `None` for a separable mode.
pub fn blend_non_separable(mode: BlendMode, cb: [f64; 3], cs: [f64; 3]) -> Option<[f64; 3]> {
    match mix(mode) {
        Mix::Color(f) => Some(f(cb, cs)),
        Mix::Channel(_) => None,
    }
}

/// A mask and where its top left sits in destination pixels. Coverage outside it is 0.
#[derive(Debug, Clone, Copy)]
pub struct PlacedMask<'a> {
    /// Coverage.
    pub data: &'a MaskData,
    /// Left.
    pub dx: i32,
    /// Top.
    pub dy: i32,
}

/// How [`composite_into`] draws the source.
#[derive(Debug, Clone, Copy)]
pub struct CompositeOptions<'a> {
    /// Blend mode.
    pub blend: BlendMode,
    /// Clamped to 0..1; not finite is 0.
    pub opacity: f64,
    /// Source left in destination pixels.
    pub dx: i32,
    /// Source top.
    pub dy: i32,
    /// Coverage the source is multiplied by.
    pub mask: Option<PlacedMask<'a>>,
}

/// A buffer that does not match its stated size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} is malformed")]
pub struct Malformed(&'static str);

fn check(
    len: usize,
    width: u32,
    height: u32,
    channels: u64,
    what: &'static str,
) -> Result<(), Malformed> {
    let want = (u64::from(width) * u64::from(height)).checked_mul(channels);
    if want.is_some() && u64::try_from(len).ok() == want {
        Ok(())
    } else {
        Err(Malformed(what))
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255; `as` sends NaN to 0, as a Uint8ClampedArray does"
)]
fn to8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// One pixel: `alpha` is the effective source alpha, above 0.
fn over(dst: &mut [u8; 4], src: [u8; 4], alpha: f64, mix: Option<Mix>) {
    let unit = |p: [u8; 4]| [p[0], p[1], p[2]].map(|v| f64::from(v) / 255.0);
    let ab = f64::from(dst[3]) / 255.0;
    let (cs, cb) = (unit(src), unit(*dst));
    let mut mixed = cs;
    if let Some(mix) = mix.filter(|_| ab != 0.0) {
        let b = match mix {
            Mix::Channel(f) => [f(cb[0], cs[0]), f(cb[1], cs[1]), f(cb[2], cs[2])],
            Mix::Color(f) => f(cb, cs),
        };
        for i in 0..3 {
            mixed[i] = (1.0 - ab) * cs[i] + ab * b[i];
        }
    }
    // Premultiplied source-over: co = as * Cs' + ab * Cb * (1 - as); ao = as + ab * (1 - as).
    let k = ab * (1.0 - alpha);
    let ao = alpha + k;
    for i in 0..3 {
        dst[i] = to8((alpha * mixed[i] + k * cb[i]) / ao);
    }
    dst[3] = to8(ao);
}

/// The destination range `[from, to)` that a `len`-long run placed at `at` covers within `0..limit`.
fn clip(at: i32, len: u32, (from, to): (i64, i64)) -> (i64, i64) {
    let at = i64::from(at);
    (from.max(at), to.min(at + i64::from(len)))
}

/// Composites `src`, placed at (`dx`, `dy`), onto `dst` in place. The effective source alpha is
/// `srcA * opacity * mask coverage`.
///
/// # Errors
///
/// A destination, source or mask whose buffer does not match its size.
pub fn composite_into(
    dst: &mut RasterData,
    src: &RasterData,
    opts: &CompositeOptions<'_>,
) -> Result<(), Malformed> {
    check(
        dst.rgba.len(),
        dst.width,
        dst.height,
        4,
        "destination raster",
    )?;
    check(src.rgba.len(), src.width, src.height, 4, "source raster")?;
    if let Some(m) = opts.mask {
        check(m.data.alpha.len(), m.data.width, m.data.height, 1, "mask")?;
    }
    let opacity = if opts.opacity.is_finite() {
        opts.opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if opacity == 0.0 {
        return Ok(());
    }
    let mut x = clip(opts.dx, src.width, (0, i64::from(dst.width)));
    let mut y = clip(opts.dy, src.height, (0, i64::from(dst.height)));
    if let Some(m) = opts.mask {
        x = clip(m.dx, m.data.width, x);
        y = clip(m.dy, m.data.height, y);
    }
    let mix = (opts.blend != BlendMode::Normal).then(|| mix(opts.blend));
    let scale = opacity / 255.0;
    // Every offset below is inside its buffer: the ranges are clipped to all three planes.
    let run = index((x.1 - x.0).max(0));
    for row in y.0..y.1.max(y.0) {
        if run == 0 {
            break;
        }
        let d = index(row * i64::from(dst.width) + x.0) * 4;
        let s =
            index((row - i64::from(opts.dy)) * i64::from(src.width) + x.0 - i64::from(opts.dx)) * 4;
        let coverage = opts.mask.map(|m| {
            let from =
                index((row - i64::from(m.dy)) * i64::from(m.data.width) + x.0 - i64::from(m.dx));
            &m.data.alpha[from..from + run]
        });
        let (dst_row, _) = dst.rgba[d..d + run * 4].as_chunks_mut::<4>();
        let (src_row, _) = src.rgba[s..s + run * 4].as_chunks::<4>();
        for (i, (to, from)) in dst_row.iter_mut().zip(src_row).enumerate() {
            let mut alpha = f64::from(from[3]) * scale;
            if let Some(c) = coverage {
                alpha *= f64::from(c[i]) / 255.0;
            }
            if alpha > 0.0 {
                over(to, *from, alpha, mix);
            }
        }
    }
    Ok(())
}
