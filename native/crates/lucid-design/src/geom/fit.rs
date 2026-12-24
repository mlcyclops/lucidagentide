// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

/*
Portions ported from fit-curve (https://github.com/soswow/fit-curve, src/fit-curve.js), MIT License:

The MIT License (MIT)

Copyright (c) 2014 Volker Poplawski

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

fit-curve implements: Philip J. Schneider, "An Algorithm for Automatically Fitting Digitized Curves",
Graphics Gems, Academic Press, 1990 (Graphics Gems code license:
https://github.com/erich666/GraphicsGems/blob/master/LICENSE.md: "Using the code is permitted in any
program, product, or library, non-commercial or commercial.").
*/

//! Least-squares cubic bezier fitting of a polyline, Schneider 1990 (`fit.ts`).
//!
//! The divide-and-conquer recursion runs on an explicit stack (left half first, so output order is
//! upstream's), input is capped, the split point stays strictly inside the range and a curve of zero
//! arc length keeps the chord parameter instead of producing NaN.

use crate::jsnum::hypot;
use crate::types::PathCmd;

/// Input cap; beyond it the caller should decimate first.
pub const FIT_MAX_POINTS: usize = 100_000;

/// Upstream `MaxIterations`: reparameterize attempts before splitting.
const MAX_ITERATIONS: u32 = 20;
/// Upstream `B_parts`: samples mapping relative arc length to t.
const B_PARTS: u8 = 10;
/// One entry per sample boundary.
type Distances = [f64; 11];

/// Why the points were refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FitError {
    /// Over [`FIT_MAX_POINTS`].
    #[error("fitBezier: more than {FIT_MAX_POINTS} points")]
    TooManyPoints,
    /// A NaN or infinite coordinate.
    #[error("fitBezier: every point needs finite x and y")]
    NotFinite,
}

type Point = [f64; 2];
/// A cubic: start, two controls, end.
type Bez = [Point; 4];

fn distance(a: Point, b: Point) -> f64 {
    hypot(a[0] - b[0], a[1] - b[1])
}

fn normalize([x, y]: Point) -> Point {
    let l = hypot(x, y);
    if l > 0.0 { [x / l, y / l] } else { [0.0, 0.0] }
}

fn negate([x, y]: Point) -> Point {
    [-x, -y]
}

/// `p + dir * length`.
fn along(p: Point, dir: Point, length: f64) -> Point {
    [p[0] + dir[0] * length, p[1] + dir[1] * length]
}

/// The cubic at `t`.
#[expect(clippy::many_single_char_names, reason = "the Bernstein weights")]
fn bez_q(b: &Bez, t: f64) -> Point {
    let tx = 1.0 - t;
    let (a, bb, c, d) = (tx * tx * tx, 3.0 * tx * tx * t, 3.0 * tx * t * t, t * t * t);
    std::array::from_fn(|k| a * b[0][k] + bb * b[1][k] + c * b[2][k] + d * b[3][k])
}

/// First derivative.
fn bez_q_prime(b: &Bez, t: f64) -> Point {
    let tx = 1.0 - t;
    let (a, bb, c) = (3.0 * tx * tx, 6.0 * tx * t, 3.0 * t * t);
    std::array::from_fn(|k| {
        a * (b[1][k] - b[0][k]) + bb * (b[2][k] - b[1][k]) + c * (b[3][k] - b[2][k])
    })
}

/// Second derivative.
fn bez_q_prime_prime(b: &Bez, t: f64) -> Point {
    let (a, c) = (6.0 * (1.0 - t), 6.0 * t);
    std::array::from_fn(|k| {
        a * (b[2][k] - 2.0 * b[1][k] + b[0][k]) + c * (b[3][k] - 2.0 * b[2][k] + b[1][k])
    })
}

/// Relative cumulative chord length of the points.
fn chord_length_parameterize(points: &[Point]) -> Vec<f64> {
    let mut u = Vec::with_capacity(points.len());
    let mut sum = 0.0;
    u.push(sum);
    for pair in points.windows(2) {
        sum += distance(pair[1], pair[0]);
        u.push(sum);
    }
    if sum > 0.0 {
        for v in &mut u {
            *v /= sum;
        }
    }
    u
}

/// Least-squares alpha values along the end tangents `left` and `right`.
fn generate_bezier(points: &[Point], params: &[f64], left: Point, right: Point) -> Bez {
    let first = points[0];
    let last = points[points.len() - 1];
    let [fx, fy] = first;
    let [lx, ly] = last;
    let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (u, p) in params.iter().zip(points) {
        let u = *u;
        let ux = 1.0 - u;
        let b1 = 3.0 * u * ux * ux;
        let b2 = 3.0 * ux * u * u;
        // A[i][0] = left tangent * b1, A[i][1] = right tangent * b2
        let (a0x, a0y) = (left[0] * b1, left[1] * b1);
        let (a1x, a1y) = (right[0] * b2, right[1] * b2);
        c00 += a0x * a0x + a0y * a0y;
        c01 += a0x * a1x + a0y * a1y;
        c11 += a1x * a1x + a1y * a1y;
        // tmp = point - q([first, first, last, last], u)
        let h0 = ux * ux * ux + 3.0 * ux * ux * u;
        let h1 = 3.0 * ux * u * u + u * u * u;
        let tx = p[0] - (h0 * fx + h1 * lx);
        let ty = p[1] - (h0 * fy + h1 * ly);
        x0 += a0x * tx + a0y * ty;
        x1 += a1x * tx + a1y * ty;
    }
    let c10 = c01;
    let det_c0_c1 = c00 * c11 - c10 * c01;
    let det_c0_x = c00 * x1 - c10 * x0;
    let det_x_c1 = x0 * c11 - x1 * c01;
    let (mut alpha_l, mut alpha_r) = if det_c0_c1 == 0.0 {
        (0.0, 0.0)
    } else {
        (det_x_c1 / det_c0_c1, det_c0_x / det_c0_c1)
    };
    let segment = hypot(fx - lx, fy - ly);
    let epsilon = 1.0e-6 * segment;
    if alpha_l < epsilon || alpha_r < epsilon || !alpha_l.is_finite() || !alpha_r.is_finite() {
        // Wu/Barsky heuristic: a third of the chord, subdivide further if needed
        (alpha_l, alpha_r) = (segment / 3.0, segment / 3.0);
    }
    [
        first,
        along(first, left, alpha_l),
        along(last, right, alpha_r),
        last,
    ]
}

/// One Newton-Raphson step on every parameter.
fn reparameterize(points: &[Point], bez: &Bez, params: &mut [f64]) {
    for (param, p) in params.iter_mut().zip(points) {
        let u = *param;
        let q = bez_q(bez, u);
        let [qpx, qpy] = bez_q_prime(bez, u);
        let second = bez_q_prime_prime(bez, u);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let numerator = dx * qpx + dy * qpy;
        let denominator = qpx * qpx + qpy * qpy + 2.0 * (dx * second[0] + dy * second[1]);
        let next = if denominator == 0.0 {
            u
        } else {
            u - numerator / denominator
        };
        if next.is_finite() {
            *param = next;
        }
    }
}

/// Cumulative sampled arc length of the curve, normalized to 0..1.
fn relative_distances(bez: &Bez) -> Distances {
    let mut out = Distances::default();
    let mut previous = bez[0];
    let mut sum = 0.0;
    for (i, slot) in (1..=B_PARTS).zip(out.iter_mut().skip(1)) {
        let q = bez_q(bez, f64::from(i) / f64::from(B_PARTS));
        sum += distance(q, previous);
        *slot = sum;
        previous = q;
    }
    for (i, slot) in (0..=B_PARTS).zip(out.iter_mut()) {
        *slot = if sum > 0.0 {
            *slot / sum
        } else {
            f64::from(i) / f64::from(B_PARTS)
        };
    }
    out
}

/// The t on the curve at the same relative arc length as `param` on the polyline.
fn find_t(param: f64, map: &[f64]) -> f64 {
    if param < 0.0 {
        return 0.0;
    }
    if param > 1.0 {
        return 1.0;
    }
    for (i, pair) in (1..=B_PARTS).zip(map.windows(2)) {
        let (min, max) = (pair[0], pair[1]);
        if param <= max {
            let t_min = f64::from(i - 1) / f64::from(B_PARTS);
            let t_max = f64::from(i) / f64::from(B_PARTS);
            let span = max - min;
            return if span > 0.0 {
                ((param - min) / span) * (t_max - t_min) + t_min
            } else {
                t_min
            };
        }
    }
    1.0
}

/// The largest squared distance from the points to the curve, and the index where it is.
fn max_error(points: &[Point], bez: &Bez, params: &[f64]) -> (f64, usize) {
    let map = relative_distances(bez);
    let mut worst = 0.0;
    let mut split = params.len() / 2;
    for (i, (param, p)) in params.iter().zip(points).enumerate() {
        let q = bez_q(bez, find_t(*param, &map));
        let (vx, vy) = (q[0] - p[0], q[1] - p[1]);
        let dist = vx * vx + vy * vy;
        if dist > worst {
            (worst, split) = (dist, i);
        }
    }
    (worst, split)
}

/// A range still to fit, with its end tangents.
struct Task {
    start: usize,
    end: usize,
    left: Point,
    right: Point,
}

/// Fits one curve to the points; `Err` carries the index to split at.
fn fit_one(points: &[Point], error: f64, left: Point, right: Point) -> Result<Bez, usize> {
    let u = chord_length_parameterize(points);
    let mut bez = generate_bezier(points, &u, left, right);
    let (mut worst, mut split) = max_error(points, &bez, &u);
    if worst == 0.0 || worst < error {
        return Ok(bez);
    }
    // If the error is not too large, try some reparameterization and iteration.
    if worst < error * error {
        let mut u_prime = u.clone();
        let (mut previous_error, mut previous_split) = (worst, split);
        for _ in 0..MAX_ITERATIONS {
            reparameterize(points, &bez, &mut u_prime);
            bez = generate_bezier(points, &u_prime, left, right);
            // always measured against the original chord parameters, as upstream does
            (worst, split) = max_error(points, &bez, &u);
            if worst < error {
                return Ok(bez);
            }
            if split == previous_split {
                // the fit grinds to a halt: abort and try a shorter curve
                let change = worst / previous_error;
                if change > 0.9999 && change < 1.0001 {
                    break;
                }
            }
            (previous_error, previous_split) = (worst, split);
        }
    }
    Err(split)
}

fn cubic([_, c1, c2, end]: Bez) -> PathCmd {
    PathCmd::C {
        x1: c1[0],
        y1: c1[1],
        x2: c2[0],
        y2: c2[1],
        x: end[0],
        y: end[1],
    }
}

/// Fits cubic beziers to digitized points. `max_error` is the squared distance tolerance. Returns
/// `[M, C, C, ...]`, or nothing for fewer than 2 distinct points.
///
/// # Errors
/// [`FitError`] for more than [`FIT_MAX_POINTS`] points or a coordinate that is not finite.
#[expect(
    clippy::float_cmp,
    reason = "only exactly equal neighbours are duplicates"
)]
pub fn fit_bezier(points: &[[f64; 2]], max_error: f64) -> Result<Vec<PathCmd>, FitError> {
    if points.len() > FIT_MAX_POINTS {
        return Err(FitError::TooManyPoints);
    }
    if !points.iter().flatten().all(|v| v.is_finite()) {
        return Err(FitError::NotFinite);
    }
    let mut pts = points.to_vec();
    pts.dedup_by(|a, b| a == b);
    let n = pts.len();
    if n < 2 {
        return Ok(Vec::new());
    }
    let error = if max_error.is_finite() && max_error > 0.0 {
        max_error
    } else {
        0.0
    };
    let mut out = vec![PathCmd::M {
        x: pts[0][0],
        y: pts[0][1],
    }];
    let toward = |from: Point, to: Point| normalize([to[0] - from[0], to[1] - from[1]]);
    let mut stack = vec![Task {
        start: 0,
        end: n - 1,
        left: toward(pts[0], pts[1]),
        right: toward(pts[n - 1], pts[n - 2]),
    }];
    while let Some(Task {
        start,
        end,
        left,
        right,
    }) = stack.pop()
    {
        let range = &pts[start..=end];
        let len = range.len();
        // Two points only: the heuristic.
        if len == 2 {
            let (a, b) = (range[0], range[1]);
            let dist = distance(a, b) / 3.0;
            out.push(cubic([a, along(a, left, dist), along(b, right, dist), b]));
            continue;
        }
        let split = match fit_one(range, error, left, right) {
            Ok(bez) => {
                out.push(cubic(bez));
                continue;
            }
            // kept strictly inside so both halves shrink
            Err(split) => split.clamp(1, len - 2),
        };
        let sp = start + split;
        // Tangent at the split: the line between the neighbours, or the perpendicular of the incoming
        // segment when the neighbours coincide.
        let (before, after) = (pts[sp - 1], pts[sp + 1]);
        let mut chord = [before[0] - after[0], before[1] - after[1]];
        if chord == [0.0, 0.0] {
            let (ix, iy) = (before[0] - pts[sp][0], before[1] - pts[sp][1]);
            chord = [-iy, ix];
        }
        let to = normalize(chord);
        // right half first, so the left half is fitted and emitted first
        stack.push(Task {
            start: sp,
            end,
            left: negate(to),
            right,
        });
        stack.push(Task {
            start,
            end: sp,
            left,
            right: to,
        });
    }
    Ok(out)
}
