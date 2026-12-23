// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

/*
Portions ported from perfect-freehand (https://github.com/steveruizok/perfect-freehand,
packages/perfect-freehand/src: getStroke.ts, getStrokePoints.ts, getStrokeOutlinePoints.ts,
getStrokeRadius.ts, simulatePressure.ts, vec.ts, constants.ts, types.ts), MIT License:

MIT License

Copyright (c) 2021 Stephen Ruiz Ltd

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/

//! Pressure-sensitive freehand stroke outlines, perfect-freehand (`freehand.ts`).
//!
//! The algorithm is upstream's. Input is capped at [`MAX_POINTS_PER_STROKE`] and every coordinate must
//! be finite, the start cap is skipped when no right-side point exists, and [`stroke_to_path`] turns
//! the outline into path commands.

#![expect(
    clippy::manual_midpoint,
    reason = "the TypeScript's `(a + b) / 2`, overflow included"
)]

use std::f64::consts::PI;

use super::{js_max, js_min};
use crate::jsnum::hypot;
use crate::limits::{MAX_PATH_CMDS, MAX_POINTS_PER_STROKE};
use crate::types::PathCmd;

const RATE_OF_PRESSURE_CHANGE: f64 = 0.275;
/// PI with a tiny offset, as upstream, against rendering artifacts.
const FIXED_PI: f64 = PI + 0.0001;
const START_CAP_SEGMENTS: f64 = 13.0;
const END_CAP_SEGMENTS: f64 = 29.0;
const CORNER_CAP_SEGMENTS: f64 = 13.0;
const END_NOISE_THRESHOLD: f64 = 3.0;
const MIN_STREAMLINE_T: f64 = 0.15;
const STREAMLINE_T_RANGE: f64 = 0.85;
const MIN_RADIUS: f64 = 0.01;
const DEFAULT_FIRST_PRESSURE: f64 = 0.25;
const DEFAULT_PRESSURE: f64 = 0.5;
const UNIT_OFFSET: Vec2 = [1.0, 1.0];

type Vec2 = [f64; 2];

/// Maps a pressure or a taper distance in 0..1.
pub type Easing = fn(f64) -> f64;

/// Why a stroke was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FreehandError {
    /// Over [`MAX_POINTS_PER_STROKE`].
    #[error("freehand: more than {MAX_POINTS_PER_STROKE} points")]
    TooManyPoints,
    /// A NaN or infinite coordinate.
    #[error("freehand: every point needs finite x and y")]
    NotFinite,
    /// The path of an outline would pass [`MAX_PATH_CMDS`].
    #[error("strokeToPath: outline exceeds maxPathCmds")]
    OutlineTooLong,
}

/// How a stroke end tapers.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "the closed boolean | number union")]
pub enum Taper {
    /// `false` or absent.
    Off,
    /// `true`: over the longer of the size and the stroke.
    Full,
    /// Over this distance.
    Length(f64),
}

/// Options of one end of a stroke.
#[derive(Debug, Clone, Copy)]
pub struct CapOptions {
    /// Round (true) or flat end.
    pub cap: bool,
    /// Taper of this end.
    pub taper: Taper,
    /// Easing of the taper; the default differs between the two ends.
    pub easing: Option<Easing>,
}

impl Default for CapOptions {
    fn default() -> Self {
        Self {
            cap: true,
            taper: Taper::Off,
            easing: None,
        }
    }
}

/// The options of [`get_stroke`]; `Default` is upstream's.
#[derive(Debug, Clone, Copy)]
pub struct StrokeOptions {
    /// Diameter of the stroke.
    pub size: f64,
    /// Effect of pressure on the size.
    pub thinning: f64,
    /// Softening of the outline edges.
    pub smoothing: f64,
    /// Smoothing of the input path.
    pub streamline: f64,
    /// Applied to every pressure.
    pub easing: Easing,
    /// Derive the pressure from the velocity.
    pub simulate_pressure: bool,
    /// The start of the stroke.
    pub start: CapOptions,
    /// The end of the stroke.
    pub end: CapOptions,
    /// Whether the stroke is complete.
    pub last: bool,
}

impl Default for StrokeOptions {
    fn default() -> Self {
        Self {
            size: 16.0,
            thinning: 0.5,
            smoothing: 0.5,
            streamline: 0.5,
            easing: |t| t,
            simulate_pressure: true,
            start: CapOptions::default(),
            end: CapOptions::default(),
            last: false,
        }
    }
}

/// One input sample. The TypeScript's `[x, y]` form has no pressure; its `{x, y}` form is
/// `pressure: Some(0.5)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputPoint {
    /// Document x.
    pub x: f64,
    /// Document y.
    pub y: f64,
    /// Pen pressure; negative and non-finite values count as absent.
    pub pressure: Option<f64>,
}

impl InputPoint {
    /// A sample without pressure.
    pub const fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            pressure: None,
        }
    }
}

/// A smoothed sample, the input of [`get_stroke_outline_points`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokePoint {
    /// Position.
    pub point: [f64; 2],
    /// Pressure.
    pub pressure: f64,
    /// From the previous point.
    pub distance: f64,
    /// Unit vector towards the previous point.
    pub vector: [f64; 2],
    /// Length of the stroke up to here.
    pub running_length: f64,
}

fn neg([x, y]: Vec2) -> Vec2 {
    [-x, -y]
}
fn add(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: Vec2, n: f64) -> Vec2 {
    [a[0] * n, a[1] * n]
}
fn per(a: Vec2) -> Vec2 {
    [a[1], -a[0]]
}
fn dpr(a: Vec2, b: Vec2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn dist2(a: Vec2, b: Vec2) -> f64 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy
}
fn uni(a: Vec2) -> Vec2 {
    let len = hypot(a[0], a[1]);
    [a[0] / len, a[1] / len]
}
fn dist(a: Vec2, b: Vec2) -> f64 {
    hypot(a[1] - b[1], a[0] - b[0])
}
/// `a` rotated about `c` by `r` radians.
fn rot_around(a: Vec2, c: Vec2, r: f64) -> Vec2 {
    let (sin, cos) = (pxfm::f_sin(r), pxfm::f_cos(r));
    let (px, py) = (a[0] - c[0], a[1] - c[1]);
    [px * cos - py * sin + c[0], px * sin + py * cos + c[1]]
}
fn lrp(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    add(a, mul(sub(b, a), t))
}
/// `a` moved in the direction `b` by `c`.
fn prj(a: Vec2, b: Vec2, c: f64) -> Vec2 {
    add(a, mul(b, c))
}

/// JavaScript truthiness of a number.
fn truthy(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

fn stroke_radius(size: f64, thinning: f64, pressure: f64, easing: Easing) -> f64 {
    size * easing(0.5 - thinning * (0.5 - pressure))
}

/// Pressure from the distance between points relative to the stroke size.
fn simulate_pressure(previous: f64, distance: f64, size: f64) -> f64 {
    let sp = js_min(1.0, distance / size);
    let rp = js_min(1.0, 1.0 - sp);
    js_min(
        1.0,
        previous + (rp - previous) * (sp * RATE_OF_PRESSURE_CHANGE),
    )
}

/// A position and the pressure it came with.
type Sample = (Vec2, Option<f64>);

/// The input as samples; 2 points are interpolated to 5 and 1 point gets a neighbour.
fn samples(points: &[InputPoint]) -> Result<Vec<Sample>, FreehandError> {
    let mut pts = points
        .iter()
        .map(|p| {
            if p.x.is_finite() && p.y.is_finite() {
                Ok(([p.x, p.y], p.pressure.filter(|v| v.is_finite())))
            } else {
                Err(FreehandError::NotFinite)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Extra points between two, against "dash" lines for strokes with tapered ends.
    if let [(first, _), (last, _)] = pts[..] {
        pts.pop();
        pts.extend((1..5_u8).map(|i| (lrp(first, last, f64::from(i) / 4.0), None)));
    }
    if let [(only, pressure)] = pts[..] {
        pts.push((add(only, UNIT_OFFSET), pressure));
    }
    Ok(pts)
}

/// The smoothed points of a stroke, with pressure, vector, distance and running length.
///
/// # Errors
/// [`FreehandError`] for too many points or a coordinate that is not finite.
#[expect(
    clippy::float_cmp,
    reason = "only a point exactly on the previous one is skipped"
)]
pub fn get_stroke_points(
    points: &[InputPoint],
    options: &StrokeOptions,
) -> Result<Vec<StrokePoint>, FreehandError> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    if points.len() > MAX_POINTS_PER_STROKE {
        return Err(FreehandError::TooManyPoints);
    }
    // Interpolation level between points.
    let t = MIN_STREAMLINE_T + (1.0 - options.streamline) * STREAMLINE_T_RANGE;
    let pts = samples(points)?;
    let usable = |p: Option<f64>, default| p.filter(|v| *v >= 0.0).unwrap_or(default);

    let mut previous = StrokePoint {
        point: pts[0].0,
        pressure: usable(pts[0].1, DEFAULT_FIRST_PRESSURE),
        vector: UNIT_OFFSET,
        distance: 0.0,
        running_length: 0.0,
    };
    let mut out = vec![previous];
    let mut reached_minimum_length = false;
    let mut running_length = 0.0;
    let max = pts.len() - 1;

    for (i, (input, pressure)) in pts.iter().enumerate().skip(1) {
        let point = if options.last && i == max {
            *input // the last point of a completed stroke is the actual input point
        } else {
            lrp(previous.point, *input, t) // otherwise streamline toward it
        };
        if previous.point == point {
            continue;
        }
        let distance = dist(point, previous.point);
        running_length += distance;
        // At the start, wait until the line is a certain length, to avoid noise.
        if i < max && !reached_minimum_length {
            if running_length < options.size {
                continue;
            }
            reached_minimum_length = true;
        }
        previous = StrokePoint {
            point,
            pressure: usable(*pressure, DEFAULT_PRESSURE),
            vector: uni(sub(previous.point, point)),
            distance,
            running_length,
        };
        out.push(previous);
    }
    out[0].vector = out.get(1).map_or([0.0, 0.0], |p| p.vector);
    Ok(out)
}

/// A dot for very short strokes.
fn draw_dot(center: Vec2, radius: f64) -> Vec<Vec2> {
    let offset = add(center, [1.0, 1.0]);
    let start = prj(center, uni(per(sub(center, offset))), -radius);
    steps(START_CAP_SEGMENTS, |t| t <= 1.0)
        .map(|t| rot_around(start, center, FIXED_PI * 2.0 * t))
        .collect()
}

/// `for (let t = 1 / n; keep(t); t += 1 / n)`, the accumulated floats included.
fn steps(n: f64, keep: impl Fn(f64) -> bool) -> impl Iterator<Item = f64> {
    let step = 1.0 / n;
    std::iter::successors(Some(step), move |t| Some(t + step)).take_while(move |t| keep(*t))
}

/// Taper distance of one end.
fn taper_distance(taper: Taper, size: f64, total: f64) -> f64 {
    match taper {
        Taper::Off => 0.0,
        Taper::Full => js_max(size, total),
        Taper::Length(v) => v,
    }
}

/// Pressure averaged over the first few points, against "fat starts".
fn initial_pressure(points: &[StrokePoint], options: &StrokeOptions) -> f64 {
    points.iter().take(10).fold(points[0].pressure, |acc, p| {
        let pressure = if options.simulate_pressure {
            simulate_pressure(acc, p.distance, options.size)
        } else {
            p.pressure
        };
        (acc + pressure) / 2.0
    })
}

/// The two sides of the outline and the radii the caps need.
struct Sides {
    left: Vec<Vec2>,
    right: Vec<Vec2>,
    first_radius: Option<f64>,
    radius: f64,
}

impl Sides {
    /// A half turn on each side about a sharp corner; returns the last point of each side.
    fn corner(&mut self, point: Vec2, offset: Vec2) -> (Vec2, Vec2) {
        let step = 1.0 / CORNER_CAP_SEGMENTS;
        let (mut left, mut right) = (point, point);
        let mut t = 0.0;
        while t <= 1.0 {
            left = rot_around(sub(point, offset), point, FIXED_PI * t);
            self.left.push(left);
            right = rot_around(add(point, offset), point, FIXED_PI * -t);
            self.right.push(right);
            t += step;
        }
        (left, right)
    }
}

fn sides(points: &[StrokePoint], options: &StrokeOptions, tapers: (f64, f64)) -> Sides {
    let size = options.size;
    let (taper_start, taper_end) = tapers;
    let start_ease = options.start.easing.unwrap_or(|t| t * (2.0 - t));
    let end_ease = options.end.easing.unwrap_or(|t| {
        let t = t - 1.0;
        t * t * t + 1.0
    });
    let last = points[points.len() - 1];
    let total = last.running_length;
    // The minimum allowed distance between points, squared.
    let min_distance = (size * options.smoothing) * (size * options.smoothing);

    let mut out = Sides {
        left: Vec::new(),
        right: Vec::new(),
        first_radius: None,
        radius: stroke_radius(size, options.thinning, last.pressure, options.easing),
    };
    let mut previous_pressure = initial_pressure(points, options);
    let mut previous_vector = points[0].vector;
    let mut previous_left = points[0].point;
    let mut previous_right = previous_left;
    let mut previous_was_corner = false;

    for (i, sp) in points.iter().enumerate() {
        let StrokePoint {
            mut pressure,
            point,
            vector,
            distance,
            running_length,
        } = *sp;
        let is_last = i == points.len() - 1;
        // Removes noise from the end of the line.
        if !is_last && total - running_length < END_NOISE_THRESHOLD {
            continue;
        }
        if truthy(options.thinning) {
            if options.simulate_pressure {
                pressure = simulate_pressure(previous_pressure, distance, size);
            }
            out.radius = stroke_radius(size, options.thinning, pressure, options.easing);
        } else {
            out.radius = size / 2.0;
        }
        out.first_radius.get_or_insert(out.radius);

        // Tapering: the smaller of the start and end strengths.
        let start_strength = if running_length < taper_start {
            start_ease(running_length / taper_start)
        } else {
            1.0
        };
        let end_strength = if total - running_length < taper_end {
            end_ease((total - running_length) / taper_end)
        } else {
            1.0
        };
        out.radius = js_max(
            MIN_RADIUS,
            out.radius * js_min(start_strength, end_strength),
        );
        let radius = out.radius;

        // Sharp corners: past a right angle, draw a cap at the current point.
        let next_vector = points.get(i + 1).unwrap_or(sp).vector;
        let next_dpr = if is_last {
            1.0
        } else {
            dpr(vector, next_vector)
        };
        let is_corner = dpr(vector, previous_vector) < 0.0 && !previous_was_corner;
        let next_is_corner = next_dpr < 0.0;

        if is_corner || next_is_corner {
            (previous_left, previous_right) = out.corner(point, mul(per(previous_vector), radius));
            if next_is_corner {
                previous_was_corner = true;
            }
            continue;
        }
        previous_was_corner = false;

        if is_last {
            let offset = mul(per(vector), radius);
            out.left.push(sub(point, offset));
            out.right.push(add(point, offset));
            continue;
        }

        // Regular points: project to either side; keep when far enough from the previous side point.
        let offset = mul(per(lrp(next_vector, vector, next_dpr)), radius);
        let left = sub(point, offset);
        if i <= 1 || dist2(previous_left, left) > min_distance {
            out.left.push(left);
            previous_left = left;
        }
        let right = add(point, offset);
        if i <= 1 || dist2(previous_right, right) > min_distance {
            out.right.push(right);
            previous_right = right;
        }
        previous_pressure = pressure;
        previous_vector = vector;
    }
    out
}

/// The outline polygon of smoothed stroke points.
pub fn get_stroke_outline_points(points: &[StrokePoint], options: &StrokeOptions) -> Vec<[f64; 2]> {
    let size = options.size;
    // Nothing to do with no points or a size that is not positive.
    if points.is_empty() || size.is_nan() || size <= 0.0 {
        return Vec::new();
    }
    let last = points[points.len() - 1];
    let total = last.running_length;
    let taper_start = taper_distance(options.start.taper, size, total);
    let taper_end = taper_distance(options.end.taper, size, total);
    let Sides {
        left,
        mut right,
        first_radius,
        radius,
    } = sides(points, options, (taper_start, taper_end));

    // Caps: tapered lines have none, very short lines may become dots.
    let first_point = points[0].point;
    if points.len() == 1 {
        if !(truthy(taper_start) || truthy(taper_end)) || options.last {
            let dot = first_radius.filter(|r| truthy(*r)).unwrap_or(radius);
            return draw_dot(first_point, dot);
        }
        right.reverse();
        return [left, right].concat();
    }
    let mut start_cap = Vec::new();
    if truthy(taper_start) {
        // a tapered start has no cap
    } else if options.start.cap {
        if let Some(&r0) = right.first() {
            start_cap.extend(
                steps(START_CAP_SEGMENTS, |t| t <= 1.0)
                    .map(|t| rot_around(r0, first_point, FIXED_PI * t)),
            );
        }
    } else if let (Some(&l0), Some(&r0)) = (left.first(), right.first()) {
        // flat, with squared-off edges
        let corners = sub(l0, r0);
        let a = mul(corners, 0.5);
        let b = mul(corners, 0.51);
        start_cap = vec![
            sub(first_point, a),
            sub(first_point, b),
            add(first_point, b),
            add(first_point, a),
        ];
    }

    let direction = per(neg(last.vector));
    let end_cap = if truthy(taper_end) {
        vec![last.point]
    } else if options.end.cap {
        // round: 1.5 turns, to handle sharp end turns
        let start = prj(last.point, direction, radius);
        steps(END_CAP_SEGMENTS, |t| t < 1.0)
            .map(|t| rot_around(start, last.point, FIXED_PI * 3.0 * t))
            .collect()
    } else {
        vec![
            add(last.point, mul(direction, radius)),
            add(last.point, mul(direction, radius * 0.99)),
            sub(last.point, mul(direction, radius * 0.99)),
            sub(last.point, mul(direction, radius)),
        ]
    };

    // Winding order: left side, end cap, right side back, start cap.
    right.reverse();
    [left, end_cap, right, start_cap].concat()
}

/// The polygon surrounding the input points.
///
/// # Errors
/// As [`get_stroke_points`].
pub fn get_stroke(
    points: &[InputPoint],
    options: &StrokeOptions,
) -> Result<Vec<[f64; 2]>, FreehandError> {
    let smoothed = get_stroke_points(points, options)?;
    Ok(get_stroke_outline_points(&smoothed, options))
}

/// A closed smooth path through an outline: M at the first point, then one Q per point with that point
/// as control and the midpoint to the next (wrapping) as anchor, then Z. Non-finite points are skipped;
/// an empty outline gives an empty path.
///
/// # Errors
/// [`FreehandError::OutlineTooLong`] past [`MAX_PATH_CMDS`] commands.
pub fn stroke_to_path(outline: &[[f64; 2]]) -> Result<Vec<PathCmd>, FreehandError> {
    let pts: Vec<Vec2> = outline
        .iter()
        .copied()
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .collect();
    let Some(&[x, y]) = pts.first() else {
        return Ok(Vec::new());
    };
    if pts.len() + 2 > MAX_PATH_CMDS {
        return Err(FreehandError::OutlineTooLong);
    }
    let mut cmds = Vec::with_capacity(pts.len() + 2);
    cmds.push(PathCmd::M { x, y });
    let next = pts.iter().cycle().skip(1);
    cmds.extend(pts.iter().zip(next).map(|(a, b)| PathCmd::Q {
        x1: a[0],
        y1: a[1],
        x: (a[0] + b[0]) / 2.0,
        y: (a[1] + b[1]) / 2.0,
    }));
    cmds.push(PathCmd::Z);
    Ok(cmds)
}
