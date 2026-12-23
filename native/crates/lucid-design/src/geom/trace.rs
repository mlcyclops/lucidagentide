// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

/*
Portions ported from imagetracerjs 1.2.6 (https://github.com/jankovicsandras/imagetracerjs,
imagetracer_v1.2.6.js) by Andras Jankovics (andras@jankovics.net), The Unlicense:

The Unlicense / PUBLIC DOMAIN

This is free and unencumbered software released into the public domain.

Anyone is free to copy, modify, publish, use, compile, sell, or
distribute this software, either in source code form or as a compiled
binary, for any purpose, commercial or non-commercial, and by any
means.

In jurisdictions that recognize copyright laws, the author or authors
of this software dedicate any and all copyright interest in the
software to the public domain. We make this dedication for the benefit
of the public at large and to the detriment of our heirs and
successors. We intend this dedication to be an overt act of
relinquishment in perpetuity of all present and future rights to this
software under copyright law.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY CLAIM, DAMAGES OR
OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.

For more information, please refer to http://unlicense.org/
*/

//! Raster to vector tracing, the imagetracerjs core with sequential layering (`trace.ts`).
//!
//! Color quantization (grid seed, rectilinear k-means, 3 cycles), then per color: edge-node layer, path
//! scan, internodes with right-angle enhancement, and line or quadratic spline fitting; holes become
//! reversed subpaths. It is deterministic, pixels with alpha below 128 are never traced, the fitting
//! recursion runs on an explicit stack and the output is capped.

#![expect(
    clippy::manual_midpoint,
    reason = "the TypeScript's `(a + b) / 2`, overflow included"
)]

use std::collections::HashMap;

use super::{js_max, js_min};
use crate::color::to_hex;
use crate::limits::{MAX_PATH_CMDS, MAX_SHAPES};
use crate::types::{PathCmd, RasterData, ShapeKind, VPaint, VShape};

/// Larger rasters must be downscaled first: tracing is O(pixels * colors).
pub const TRACE_MAX_PIXELS: u64 = 4096 * 4096;

/// Upstream `colorquantcycles`.
const QUANT_CYCLES: u8 = 3;
/// Index-grid value of the padding.
const PADDING: i16 = -1;
/// Index-grid value of transparent pixels.
const TRANSPARENT: i16 = -2;

/// Settings of [`trace_raster`]; a value that is not finite takes the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceOptions {
    /// Palette size, 2 to 64 (default 16).
    pub colors: f64,
    /// Regions under this area are dropped (default 0).
    pub min_area: f64,
    /// Line and spline error threshold, 0.01 to 20 (default 1).
    pub tolerance: f64,
}

impl Default for TraceOptions {
    fn default() -> Self {
        Self {
            colors: 16.0,
            min_area: 0.0,
            tolerance: 1.0,
        }
    }
}

/// Why a raster was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TraceError {
    /// A side is zero.
    #[error("traceRaster: invalid raster size")]
    InvalidSize,
    /// Over [`TRACE_MAX_PIXELS`].
    #[error("traceRaster: raster over {TRACE_MAX_PIXELS} pixels")]
    TooManyPixels,
    /// Fewer than 4 bytes a pixel.
    #[error("traceRaster: rgba buffer too small")]
    BufferTooSmall,
}

/// `[value next, direction next, dx, dy]` of the walk, indexed by `value * 4 + direction`.
/// Directions: 0 right, 1 up, 2 left, 3 down. A negative value marks an invalid entry.
const LOOKUP: [[i8; 4]; 64] = {
    const N: [i8; 4] = [-1, -1, -1, -1];
    [
        N,
        N,
        N,
        N, // 0 is invalid
        [0, 1, 0, -1],
        N,
        N,
        [0, 2, -1, 0],
        N,
        N,
        [0, 1, 0, -1],
        [0, 0, 1, 0],
        [0, 0, 1, 0],
        N,
        [0, 2, -1, 0],
        N,
        N,
        [0, 0, 1, 0],
        [0, 3, 0, 1],
        N,
        [13, 3, 0, 1],
        [13, 2, -1, 0],
        [7, 1, 0, -1],
        [7, 0, 1, 0],
        N,
        [0, 1, 0, -1],
        N,
        [0, 3, 0, 1],
        [0, 3, 0, 1],
        [0, 2, -1, 0],
        N,
        N,
        [0, 3, 0, 1],
        [0, 2, -1, 0],
        N,
        N,
        N,
        [0, 1, 0, -1],
        N,
        [0, 3, 0, 1],
        [11, 1, 0, -1],
        [14, 0, 1, 0],
        [14, 3, 0, 1],
        [11, 2, -1, 0],
        N,
        [0, 0, 1, 0],
        [0, 3, 0, 1],
        N,
        [0, 0, 1, 0],
        N,
        [0, 2, -1, 0],
        N,
        N,
        N,
        [0, 1, 0, -1],
        [0, 0, 1, 0],
        [0, 1, 0, -1],
        N,
        N,
        [0, 2, -1, 0],
        N,
        N,
        N,
        N, // 15 is invalid
    ]
};

type Point = [f64; 2];

/// The raster as palette indices with a one pixel padding.
struct Quantized {
    idx: Vec<i16>,
    palette: Vec<[u8; 4]>,
    counts: Vec<u64>,
}

fn pixels(rgba: &[u8]) -> &[[u8; 4]] {
    rgba.as_chunks().0
}

/// Grid sample of the palette; a transparent sample takes the next opaque pixel.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "at most 2^24 pixels and 64 colors, all non-negative and exact"
)]
fn seed_palette(
    px: &[[u8; 4]],
    w: usize,
    h: usize,
    colors: usize,
    first_opaque: usize,
) -> Vec<[u8; 4]> {
    let ni = (colors as f64).sqrt().ceil() as usize;
    let nj = colors.div_ceil(ni);
    let vx = w as f64 / (ni + 1) as f64;
    let vy = h as f64 / (nj + 1) as f64;
    (0..nj)
        .flat_map(|j| (0..ni).map(move |i| (i, j)))
        .take(colors)
        .map(|(i, j)| {
            let at = ((j + 1) as f64 * vy * w as f64 + (i + 1) as f64 * vx).floor() as usize;
            let mut p = at.min(px.len() - 1);
            if px[p][3] < 128 {
                p = px[p + 1..]
                    .iter()
                    .position(|c| c[3] >= 128)
                    .map_or(first_opaque, |q| p + 1 + q);
            }
            px[p]
        })
        .collect()
}

/// Sums of one cluster: r, g, b, a and the pixel count.
type Cluster = [u64; 5];

/// The mean color of every cluster; a starved one is re-seeded once with the worst-fit pixel.
fn update_palette(palette: &mut [[u8; 4]], acc: &[Cluster], mut reseed: Option<[u8; 4]>) {
    for (color, sums) in palette.iter_mut().zip(acc) {
        let n = sums[4];
        if n > 0 {
            *color = std::array::from_fn(|k| u8::try_from(sums[k] / n).unwrap_or(u8::MAX));
        } else if let Some(pixel) = reseed.take() {
            *color = pixel;
        }
    }
}

/// Upstream colorquantization, made deterministic. `None` when no pixel is opaque.
fn quantize(px: &[[u8; 4]], w: usize, h: usize, colors: usize) -> Option<Quantized> {
    let first_opaque = px.iter().position(|c| c[3] >= 128)?;
    let stride = w + 2;
    let mut idx = vec![PADDING; stride * (h + 2)];
    let mut palette = seed_palette(px, w, h, colors, first_opaque);
    let mut acc: Vec<Cluster> = vec![[0; 5]; colors];
    let mut far_pixel = None;
    for cycle in 0..QUANT_CYCLES {
        if cycle > 0 {
            // upstream re-seeds starved clusters with Math.random()
            let reseed = far_pixel.filter(|_| cycle < QUANT_CYCLES - 1);
            update_palette(&mut palette, &acc, reseed);
        }
        acc.fill([0; 5]);
        let mut far_distance = 0;
        far_pixel = None;
        for (y, line) in px.chunks_exact(w).enumerate() {
            let row = &mut idx[(y + 1) * stride + 1..][..w];
            for (slot, pixel) in row.iter_mut().zip(line) {
                if pixel[3] < 128 {
                    *slot = TRANSPARENT;
                    continue;
                }
                // closest palette color by rectilinear RGBA distance, the first on a tie
                let (mut best, mut best_distance, mut index) = (0, u32::MAX, 0);
                for (k, color) in (0_i16..).zip(&palette) {
                    let distance = color
                        .iter()
                        .zip(pixel)
                        .map(|(a, b)| u32::from(a.abs_diff(*b)))
                        .sum();
                    if distance < best_distance {
                        (best, best_distance, index) = (usize::from(k.unsigned_abs()), distance, k);
                    }
                }
                let sums = &mut acc[best];
                for (sum, v) in sums.iter_mut().zip(pixel) {
                    *sum += u64::from(*v);
                }
                sums[4] += 1;
                if best_distance > far_distance {
                    far_distance = best_distance;
                    far_pixel = Some(*pixel);
                }
                *slot = index;
            }
        }
    }
    Some(Quantized {
        idx,
        palette,
        counts: acc.iter().map(|c| c[4]).collect(),
    })
}

/// Edge node types of one color: 1 top left, 2 top right, 4 bottom right, 8 bottom left.
fn layering_step(idx: &[i16], stride: usize, color: i16, layer: &mut [u8]) {
    layer.fill(0);
    for (j, row) in layer.chunks_exact_mut(stride).enumerate().skip(1) {
        let above = &idx[(j - 1) * stride..][..stride];
        let here = &idx[j * stride..][..stride];
        for (i, node) in row.iter_mut().enumerate().skip(1) {
            *node = u8::from(above[i - 1] == color)
                + 2 * u8::from(above[i] == color)
                + 8 * u8::from(here[i - 1] == color)
                + 4 * u8::from(here[i] == color);
        }
    }
}

/// One closed walk.
struct ScanPath {
    points: Vec<Point>,
    /// `[min x, min y, max x, max y]`.
    bbox: [f64; 4],
    holes: Vec<usize>,
    is_hole: bool,
}

fn point_in_polygon([px, py]: Point, polygon: &[Point]) -> bool {
    let mut inside = false;
    let Some(&last) = polygon.last() else {
        return false;
    };
    let mut previous = last;
    for &[xi, yi] in polygon {
        let [xj, yj] = previous;
        if (yi > py) != (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = [xi, yi];
    }
    inside
}

/// Whether `child` lies strictly inside `parent`.
fn bbox_includes(parent: [f64; 4], child: [f64; 4]) -> bool {
    parent[0] < child[0] && parent[1] < child[1] && parent[2] > child[2] && parent[3] > child[3]
}

/// The edge-node layer and its size.
struct Layer<'a> {
    nodes: &'a mut [u8],
    width: usize,
    height: usize,
}

/// The coordinate of an edge node in raster pixels.
fn coordinate(node: usize) -> f64 {
    u32::try_from(node).map_or(f64::MAX, f64::from) - 1.0
}

/// Walks from one node, clearing what it visits. `None` when the walk breaks before closing.
#[expect(clippy::float_cmp, reason = "the coordinates are whole numbers")]
fn walk(layer: &mut Layer<'_>, mut px: usize, mut py: usize) -> (Vec<Point>, [f64; 4], bool) {
    let max_steps = 2 * layer.width * layer.height + 4;
    let start = [coordinate(px), coordinate(py)];
    let mut points = Vec::new();
    let mut bbox = [start[0], start[1], start[0], start[1]];
    let mut direction = 1;
    for _ in 0..max_steps {
        let [x, y] = [coordinate(px), coordinate(py)];
        points.push([x, y]);
        bbox = [
            bbox[0].min(x),
            bbox[1].min(y),
            bbox[2].max(x),
            bbox[3].max(y),
        ];
        // the replacement, turn and step: clear this cell, turn, walk forward
        let node = &mut layer.nodes[py * layer.width + px];
        let [value, turn, dx, dy] = LOOKUP[usize::from(*node) * 4 + direction];
        let Ok(value) = u8::try_from(value) else {
            break;
        };
        *node = value;
        direction = usize::from(turn.unsigned_abs());
        let next = px
            .checked_add_signed(isize::from(dx))
            .zip(py.checked_add_signed(isize::from(dy)));
        let Some((nx, ny)) = next.filter(|(x, y)| *x < layer.width && *y < layer.height) else {
            break;
        };
        (px, py) = (nx, ny);
        if [coordinate(px), coordinate(py)] == points[0] {
            return (points, bbox, true);
        }
    }
    (points, bbox, false)
}

/// The innermost enclosing path that is not a hole, else path 0 as upstream when it is not one.
fn parent_of(paths: &[ScanPath], start: Point, bbox: [f64; 4], outer: [f64; 4]) -> Option<usize> {
    let mut parent = None;
    let mut parent_bbox = outer;
    for (i, candidate) in paths.iter().enumerate() {
        if !candidate.is_hole
            && bbox_includes(candidate.bbox, bbox)
            && bbox_includes(parent_bbox, candidate.bbox)
            && point_in_polygon(start, &candidate.points)
        {
            parent = Some(i);
            parent_bbox = candidate.bbox;
        }
    }
    parent.or_else(|| paths.first().filter(|p| !p.is_hole).map(|_| 0))
}

/// Collects the closed paths of the layer, at most [`MAX_SHAPES`].
fn path_scan(layer: &mut Layer<'_>, path_omit: f64) -> Vec<ScanPath> {
    let mut paths: Vec<ScanPath> = Vec::new();
    let outer = [
        -1.0,
        -1.0,
        coordinate(layer.width + 2),
        coordinate(layer.height + 2),
    ];
    for j in 0..layer.height {
        for i in 0..layer.width {
            let v = layer.nodes[j * layer.width + i];
            if v != 4 && v != 11 {
                continue;
            }
            if paths.len() >= MAX_SHAPES {
                return paths;
            }
            let is_hole = v == 11;
            let (points, bbox, closed) = walk(layer, i, j);
            // broken walks and paths shorter than `path_omit` are dropped
            let length = u32::try_from(points.len()).map_or(f64::MAX, f64::from);
            if !closed || length < path_omit {
                continue;
            }
            if is_hole && let Some(parent) = parent_of(&paths, points[0], bbox, outer) {
                let index = paths.len();
                paths[parent].holes.push(index);
            }
            paths.push(ScanPath {
                points,
                bbox,
                holes: Vec::new(),
                is_hole,
            });
        }
    }
    paths
}

/// Direction of a step: 0 E, 1 SE, 2 S, 3 SW, 4 W, 5 NW, 6 N, 7 NE, 8 none.
fn direction([x1, y1]: Point, [x2, y2]: Point) -> u8 {
    let down = y1 < y2;
    let up = y1 > y2;
    let pick = |d, u, level| {
        if down {
            d
        } else if up {
            u
        } else {
            level
        }
    };
    if x1 < x2 {
        pick(1, 7, 0)
    } else if x1 > x2 {
        pick(3, 5, 4)
    } else {
        pick(2, 6, 8)
    }
}

/// The interpolated path and the direction of each of its steps.
struct Internodes {
    points: Vec<Point>,
    directions: Vec<u8>,
}

#[expect(clippy::float_cmp, reason = "the coordinates are whole numbers")]
#[expect(clippy::many_single_char_names, reason = "five points in a row")]
fn is_right_angle([a, b, c, d, e]: [Point; 5]) -> bool {
    (c[0] == a[0] && c[0] == b[0] && c[1] == d[1] && c[1] == e[1])
        || (c[1] == a[1] && c[1] == b[1] && c[0] == d[0] && c[0] == e[0])
}

fn midpoint(a: Point, b: Point) -> Point {
    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
}

/// Upstream internodes with right-angle enhancement.
fn internodes(path: &[Point]) -> Internodes {
    let n = path.len();
    let mut out = Internodes {
        points: Vec::new(),
        directions: Vec::new(),
    };
    // `offset` steps from `i`, the walk being closed
    let at = |i: usize, offset: isize| {
        let len = isize::try_from(n).unwrap_or(isize::MAX);
        let i = isize::try_from(i).unwrap_or(0);
        path[usize::try_from((i + offset).rem_euclid(len)).unwrap_or(0)]
    };
    for (i, &here) in path.iter().enumerate() {
        let mid = midpoint(here, at(i, 1));
        if is_right_angle([at(i, -2), at(i, -1), here, at(i, 1), at(i, 2)]) {
            // fix the previous direction, then add this corner point
            if let (Some(&last), Some(slot)) = (out.points.last(), out.directions.last_mut()) {
                *slot = direction(last, here);
            }
            out.points.push(here);
            out.directions.push(direction(here, mid));
        }
        let next_mid = midpoint(at(i, 1), at(i, 2));
        out.points.push(mid);
        out.directions.push(direction(mid, next_mid));
    }
    out
}

/// A straight line, or a quadratic spline when `control` is set.
#[derive(Clone, Copy)]
struct Segment {
    start: Point,
    control: Option<Point>,
    end: Point,
}

fn squared_distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])
}

fn ratio(part: usize, whole: usize) -> f64 {
    let f = |v| u32::try_from(v).map_or(f64::MAX, f64::from);
    f(part) / f(whole)
}

/// Upstream fitseq with its recursion on an explicit stack, output order kept.
#[expect(
    clippy::many_single_char_names,
    reason = "start, end, parameter and point of the spline maths"
)]
fn fit_sequence(out: &mut Vec<Segment>, path: &[Point], tolerance: f64, start: usize, end: usize) {
    let n = path.len();
    let mut stack = vec![(start, end)];
    while let Some((first, last)) = stack.pop() {
        if last >= n || first >= n {
            continue;
        }
        // steps from `first`; a sequence ending where it starts covers the whole loop
        let steps = |i: usize| (i + n - first) % n;
        let length = match steps(last) {
            0 => n,
            l => l,
        };
        let (s, e) = (path[first], path[last]);
        let line = |step: usize| {
            let t = ratio(step, 1);
            let per = |a: f64, b: f64| (b - a) / ratio(length, 1);
            [s[0] + per(s[0], e[0]) * t, s[1] + per(s[1], e[1]) * t]
        };
        let interior = || (1..length).map(|step| (first + step) % n);

        // fit a straight line on the sequence
        let (mut worst, mut worst_at, mut fits) = (0.0, first, true);
        for i in interior() {
            let d = squared_distance(path[i], line(steps(i)));
            if d > tolerance {
                fits = false;
            }
            if d > worst {
                (worst, worst_at) = (d, i);
            }
        }
        if fits {
            out.push(Segment {
                start: s,
                control: None,
                end: e,
            });
            continue;
        }

        // fit a quadratic spline through the point with the biggest error
        let t = ratio(steps(worst_at), length);
        let (t1, t2, t3) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
        let through = path[worst_at];
        let control: Point = std::array::from_fn(|k| (t1 * s[k] + t3 * e[k] - through[k]) / -t2);
        let spline_fits = interior().all(|i| {
            let t = ratio(steps(i), length);
            let (t1, t2, t3) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
            let p = std::array::from_fn(|k| t1 * s[k] + t2 * control[k] + t3 * e[k]);
            let d = squared_distance(path[i], p);
            d <= tolerance || d.is_nan()
        });
        if spline_fits {
            out.push(Segment {
                start: s,
                control: Some(control),
                end: e,
            });
            continue;
        }
        // split at the fit point; the right half is pushed first so the left one is emitted first
        stack.push((worst_at, last));
        stack.push((first, worst_at));
    }
}

/// Splits the internode path into sequences of at most 2 directions and fits each.
fn trace_path(path: &Internodes, tolerance: f64) -> Vec<Segment> {
    let mut segments = Vec::new();
    let n = path.points.len();
    if n < 2 {
        return segments;
    }
    let mut i = 0;
    while i < n {
        let first = path.directions[i];
        let mut second = None;
        let mut end = i + 1;
        while end < n - 1 {
            let d = path.directions[end];
            if d != first && second.is_some_and(|s| s != d) {
                break;
            }
            if d != first {
                second = Some(d);
            }
            end += 1;
        }
        if end >= n - 1 {
            end = 0;
        }
        fit_sequence(&mut segments, &path.points, tolerance, i, end);
        i = if end > 0 { end } else { n };
    }
    segments
}

fn polygon_area(points: &[Point]) -> f64 {
    let Some(&last) = points.last() else {
        return 0.0;
    };
    let (area, _) = points.iter().fold((0.0, last), |(a, [xj, yj]), &[xi, yi]| {
        (a + (xj * yi - xi * yj), [xi, yi])
    });
    f64::abs(area) / 2.0
}

fn line_or_curve(control: Option<Point>, [x, y]: Point) -> PathCmd {
    match control {
        Some([x1, y1]) => PathCmd::Q { x1, y1, x, y },
        None => PathCmd::L { x, y },
    }
}

/// Appends the outline as one closed subpath.
fn append_outer(d: &mut Vec<PathCmd>, segments: &[Segment]) {
    let Some(first) = segments.first() else {
        return;
    };
    let [x, y] = first.start;
    d.push(PathCmd::M { x, y });
    d.extend(segments.iter().map(|s| line_or_curve(s.control, s.end)));
    d.push(PathCmd::Z);
}

/// Appends a hole as a reversed subpath.
fn append_hole(d: &mut Vec<PathCmd>, segments: &[Segment]) {
    let Some(last) = segments.last() else {
        return;
    };
    let [x, y] = last.end;
    d.push(PathCmd::M { x, y });
    d.extend(
        segments
            .iter()
            .rev()
            .map(|s| line_or_curve(s.control, s.start)),
    );
    d.push(PathCmd::Z);
}

/// The settings clamped as the TypeScript clamps them: palette size, minimum area, tolerance.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 2..=64"
)]
fn settings(options: &TraceOptions) -> (usize, f64, f64) {
    let or = |v: f64, fallback: f64| if v.is_finite() { v } else { fallback };
    let colors = js_min(64.0, js_max(2.0, (or(options.colors, 16.0) + 0.5).floor()));
    let min_area = js_min(1e12, js_max(0.0, or(options.min_area, 0.0)));
    let tolerance = js_min(20.0, js_max(0.01, or(options.tolerance, 1.0)));
    (colors as usize, min_area, tolerance)
}

fn checked_pixels(src: &RasterData) -> Result<(usize, usize, &[[u8; 4]]), TraceError> {
    if src.width == 0 || src.height == 0 {
        return Err(TraceError::InvalidSize);
    }
    let area = u64::from(src.width) * u64::from(src.height);
    if area > TRACE_MAX_PIXELS {
        return Err(TraceError::TooManyPixels);
    }
    let size = |v: u64| usize::try_from(v).map_err(|_| TraceError::TooManyPixels);
    let rgba = src
        .rgba
        .get(..size(area * 4)?)
        .ok_or(TraceError::BufferTooSmall)?;
    Ok((
        size(src.width.into())?,
        size(src.height.into())?,
        pixels(rgba),
    ))
}

/// Traces a raster into filled vector paths in raster pixel coordinates, one shape per region with its
/// holes, ordered by palette index then scan order.
///
/// # Errors
/// [`TraceError`] for a zero side, more than [`TRACE_MAX_PIXELS`] pixels or a short buffer.
pub fn trace_raster(src: &RasterData, options: &TraceOptions) -> Result<Vec<VShape>, TraceError> {
    let (w, h, px) = checked_pixels(src)?;
    let (colors, min_area, tolerance) = settings(options);
    let Some(q) = quantize(px, w, h, colors) else {
        return Ok(Vec::new());
    };
    let (width, height) = (w + 2, h + 2);
    let mut nodes = vec![0; width * height];
    let mut shapes: Vec<VShape> = Vec::new();
    let mut total = 0;
    for ((color, rgba), count) in (0_i16..).zip(&q.palette).zip(&q.counts) {
        if *count == 0 {
            continue;
        }
        layering_step(&q.idx, width, color, &mut nodes);
        let mut layer = Layer {
            nodes: &mut nodes,
            width,
            height,
        };
        let paths = path_scan(&mut layer, min_area.floor());
        let fill = to_hex(&[rgba[0].into(), rgba[1].into(), rgba[2].into(), 255.0]);
        let mut traced = HashMap::new();
        let mut segments_of = |k: usize| -> Vec<Segment> {
            traced
                .entry(k)
                .or_insert_with(|| trace_path(&internodes(&paths[k].points), tolerance))
                .clone()
        };
        for (k, path) in paths.iter().enumerate() {
            if path.is_hole || polygon_area(&path.points) < min_area {
                continue;
            }
            let outer = segments_of(k);
            if outer.is_empty() {
                continue;
            }
            let mut d = Vec::new();
            append_outer(&mut d, &outer);
            for &hole in &path.holes {
                append_hole(&mut d, &segments_of(hole));
            }
            if shapes.len() >= MAX_SHAPES || total + d.len() > MAX_PATH_CMDS {
                return Ok(shapes);
            }
            total += d.len();
            shapes.push(VShape {
                id: format!("t{}", shapes.len()),
                kind: ShapeKind::Path,
                paint: VPaint {
                    fill: Some(fill.clone()),
                    stroke: None,
                    stroke_width: 0.0,
                    opacity: 1.0,
                    line_cap: None,
                    line_join: None,
                },
                d: Some(d),
                rect: None,
                rx: None,
                text: None,
                transform: None,
            });
        }
    }
    Ok(shapes)
}
