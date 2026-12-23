// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! SVG path data: parse, serialize, bounds and transform (`path.ts`).
//!
//! [`parse_path_data`] is a single-pass scanner for the SVG 2 path grammar, linear in the input. Its
//! output is absolute M/L/C/Q/Z only (H/V become L, S becomes C, T becomes Q, A becomes cubics), so
//! every consumer handles five commands. [`serialize_path`] emits only `[MLCQZ0-9 .-e]`, which the SVG
//! export relies on to inline it into an attribute.

#![expect(
    clippy::manual_midpoint,
    reason = "the TypeScript's `(a + b) / 2`, overflow included"
)]

use std::f64::consts::PI;

use super::js_max;
use crate::limits::MAX_PATH_CMDS;
use crate::types::{PathCmd, Rect};

/// Path data longer than this many UTF-16 units is refused before scanning.
pub const MAX_PATH_DATA_LENGTH: usize = 4 * 1024 * 1024;

/// SVG `matrix(a b c d e f)`: `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
pub type Matrix2D = [f64; 6];

pub(crate) const IDENTITY: Matrix2D = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The matrix that applies `b`, then `a`.
pub(crate) fn multiply(a: &Matrix2D, b: &Matrix2D) -> Matrix2D {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// Why path data was refused. The text is the TypeScript's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PathError {
    /// Over [`MAX_PATH_DATA_LENGTH`].
    #[error("path data too long")]
    TooLong,
    /// Malformed at a position. Everything before it is ASCII, so the byte offset is the UTF-16 offset.
    #[error("{message} at offset {offset}")]
    At {
        /// What is wrong.
        message: &'static str,
        /// Where.
        offset: usize,
    },
}

const fn at(message: &'static str, offset: usize) -> PathError {
    PathError::At { message, offset }
}

/// The byte at `i`, or 0 past the end (0 is no part of the grammar).
fn byte(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

pub(crate) const fn is_wsp(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// Whether `c` can begin a number token.
const fn starts_number(c: u8) -> bool {
    matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.')
}

/// Skips digits from `j`; returns the new position and how many there were.
fn digits(s: &[u8], mut j: usize) -> (usize, usize) {
    let start = j;
    while byte(s, j).is_ascii_digit() {
        j += 1;
    }
    (j, j - start)
}

/// The end of the SVG number starting at byte `i`, or `None` when no valid number starts there.
/// Grammar: `sign? (digits ('.' digits?)? | '.' digits) ([eE] sign? digits)?`. A dangling exponent
/// marker is left unconsumed, so the caller rejects it as a stray character.
pub fn scan_number_end(s: &str, i: usize) -> Option<usize> {
    let s = s.as_bytes();
    let sign = usize::from(matches!(byte(s, i), b'+' | b'-'));
    let (mut j, mut count) = digits(s, i + sign);
    if byte(s, j) == b'.' {
        let (end, more) = digits(s, j + 1);
        j = end;
        count += more;
    }
    if count == 0 {
        return None;
    }
    if matches!(byte(s, j), b'e' | b'E') {
        let k = j + 1 + usize::from(matches!(byte(s, j + 1), b'+' | b'-'));
        let (end, exponent) = digits(s, k);
        if exponent > 0 {
            j = end;
        }
    }
    Some(j)
}

/// Arguments of a command letter (lowercase), `None` for anything else.
const fn arg_count(lower: u8) -> Option<usize> {
    match lower {
        b'm' | b'l' | b't' => Some(2),
        b'h' | b'v' => Some(1),
        b'c' => Some(6),
        b's' | b'q' => Some(4),
        b'a' => Some(7),
        b'z' => Some(0),
        _ => None,
    }
}

fn vec_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    pxfm::f_atan2(ux * vy - uy * vx, ux * vx + uy * vy)
}

/// The endpoint form of one elliptical arc.
struct Arc {
    from: (f64, f64),
    rx: f64,
    ry: f64,
    angle_deg: f64,
    large: bool,
    sweep: bool,
    to: (f64, f64),
}

/// Appends cubics approximating an arc (SVG 2 implementation notes B.2.4), at most 90 degrees each.
/// Degenerate cases follow the spec: same endpoints give nothing, a zero radius gives a line.
#[expect(
    clippy::float_cmp,
    reason = "the spec's degenerate cases are exact equality"
)]
fn arc_to_cubics(out: &mut Vec<PathCmd>, arc: &Arc) {
    let (x1, y1) = arc.from;
    let (x2, y2) = arc.to;
    if x1 == x2 && y1 == y2 {
        return;
    }
    let mut rx = arc.rx.abs();
    let mut ry = arc.ry.abs();
    if rx == 0.0 || ry == 0.0 {
        out.push(PathCmd::L { x: x2, y: y2 });
        return;
    }
    let phi = ((arc.angle_deg % 360.0) * PI) / 180.0;
    let cos_p = pxfm::f_cos(phi);
    let sin_p = pxfm::f_sin(phi);
    // F.6.5.1: move the origin to the midpoint and rotate.
    let dx2 = (x1 - x2) / 2.0;
    let dy2 = (y1 - y2) / 2.0;
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;
    // F.6.6.2: radii correction.
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    // F.6.5.2: center in the rotated frame.
    let (rx2, ry2, x1p2, y1p2) = (rx * rx, ry * ry, x1p * x1p, y1p * y1p);
    let den = rx2 * y1p2 + ry2 * x1p2;
    let mut coef = if den == 0.0 {
        0.0
    } else {
        js_max(0.0, (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2) / den).sqrt()
    };
    if arc.large == arc.sweep {
        coef = -coef;
    }
    let cxp = (coef * rx * y1p) / ry;
    let cyp = (-coef * ry * x1p) / rx;
    // F.6.5.3: center in user space.
    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) / 2.0;
    // F.6.5.5 and F.6.5.6: start angle and sweep extent.
    let (ux, uy) = ((x1p - cxp) / rx, (y1p - cyp) / ry);
    let (vx, vy) = ((-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut d_theta = vec_angle(ux, uy, vx, vy);
    if !arc.sweep && d_theta > 0.0 {
        d_theta -= 2.0 * PI;
    } else if arc.sweep && d_theta < 0.0 {
        d_theta += 2.0 * PI;
    }
    if !cx.is_finite() || !cy.is_finite() || !d_theta.is_finite() {
        out.push(PathCmd::L { x: x2, y: y2 });
        return;
    }
    let segments = (d_theta.abs() / (PI / 2.0) - 1e-9).ceil().max(1.0);
    let delta = d_theta / segments;
    let k = (4.0 / 3.0) * pxfm::f_tan(delta / 4.0);
    // unit-circle point (u, v) -> user space
    let px = |u: f64, v: f64| cx + rx * cos_p * u - ry * sin_p * v;
    let py = |u: f64, v: f64| cy + rx * sin_p * u + ry * cos_p * v;
    let mut t1 = theta1;
    let (mut cos1, mut sin1) = (pxfm::f_cos(t1), pxfm::f_sin(t1));
    let mut s = 0.0;
    while s < segments {
        let t2 = t1 + delta;
        let (cos2, sin2) = (pxfm::f_cos(t2), pxfm::f_sin(t2));
        let (ax, ay) = (cos1 - k * sin1, sin1 + k * cos1);
        let (bx, by) = (cos2 + k * sin2, sin2 - k * cos2);
        s += 1.0;
        let last = s >= segments;
        out.push(PathCmd::C {
            x1: px(ax, ay),
            y1: py(ax, ay),
            x2: px(bx, by),
            y2: py(bx, by),
            x: if last { x2 } else { px(cos2, sin2) },
            y: if last { y2 } else { py(cos2, sin2) },
        });
        (t1, cos1, sin1) = (t2, cos2, sin2);
    }
}

/// Whether every coordinate of the command is finite.
pub fn cmd_is_finite(cmd: &PathCmd) -> bool {
    let all = |v: &[f64]| v.iter().all(|n| n.is_finite());
    match *cmd {
        PathCmd::M { x, y } | PathCmd::L { x, y } => all(&[x, y]),
        PathCmd::C {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => all(&[x1, y1, x2, y2, x, y]),
        PathCmd::Q { x1, y1, x, y } => all(&[x1, y1, x, y]),
        PathCmd::Z => true,
    }
}

/// The scanner state of [`parse_path_data`].
#[derive(Default)]
struct Pen {
    /// Current point.
    cx: f64,
    cy: f64,
    /// Subpath start.
    sx: f64,
    sy: f64,
    /// Last second cubic control, read when the previous command was C or S.
    lcx: f64,
    lcy: f64,
    /// Last quadratic control, read when the previous command was Q or T.
    lqx: f64,
    lqy: f64,
    /// Previous command letter, uppercase; 0 at the start.
    prev: u8,
}

impl Pen {
    /// Applies one argument group of the uppercase command `up`, `(ox, oy)` being the relative origin.
    fn apply(&mut self, up: u8, values: &[f64; 7], (ox, oy): (f64, f64), out: &mut Vec<PathCmd>) {
        match up {
            b'M' => {
                (self.cx, self.cy) = (values[0] + ox, values[1] + oy);
                (self.sx, self.sy) = (self.cx, self.cy);
                out.push(PathCmd::M {
                    x: self.cx,
                    y: self.cy,
                });
            }
            b'L' | b'H' | b'V' => {
                match up {
                    b'H' => self.cx = values[0] + ox,
                    b'V' => self.cy = values[0] + oy,
                    _ => (self.cx, self.cy) = (values[0] + ox, values[1] + oy),
                }
                out.push(PathCmd::L {
                    x: self.cx,
                    y: self.cy,
                });
            }
            b'C' | b'S' => {
                let (x1, y1, rest) = if up == b'C' {
                    (values[0] + ox, values[1] + oy, 2)
                } else if matches!(self.prev, b'C' | b'S') {
                    (2.0 * self.cx - self.lcx, 2.0 * self.cy - self.lcy, 0)
                } else {
                    (self.cx, self.cy, 0)
                };
                let (x2, y2) = (values[rest] + ox, values[rest + 1] + oy);
                (self.cx, self.cy) = (values[rest + 2] + ox, values[rest + 3] + oy);
                out.push(PathCmd::C {
                    x1,
                    y1,
                    x2,
                    y2,
                    x: self.cx,
                    y: self.cy,
                });
                (self.lcx, self.lcy) = (x2, y2);
            }
            b'Q' | b'T' => {
                let (x1, y1, rest) = if up == b'Q' {
                    (values[0] + ox, values[1] + oy, 2)
                } else if matches!(self.prev, b'Q' | b'T') {
                    (2.0 * self.cx - self.lqx, 2.0 * self.cy - self.lqy, 0)
                } else {
                    (self.cx, self.cy, 0)
                };
                (self.cx, self.cy) = (values[rest] + ox, values[rest + 1] + oy);
                out.push(PathCmd::Q {
                    x1,
                    y1,
                    x: self.cx,
                    y: self.cy,
                });
                (self.lqx, self.lqy) = (x1, y1);
            }
            // `arg_count` admits no other letter: this is A.
            _ => {
                let to = (values[5] + ox, values[6] + oy);
                let arc = Arc {
                    from: (self.cx, self.cy),
                    rx: values[0],
                    ry: values[1],
                    angle_deg: values[2],
                    large: values[3] > 0.0,
                    sweep: values[4] > 0.0,
                    to,
                };
                arc_to_cubics(out, &arc);
                (self.cx, self.cy) = to;
            }
        }
    }
}

fn skip_wsp(d: &[u8], i: &mut usize) {
    while is_wsp(byte(d, *i)) {
        *i += 1;
    }
}

/// Skips comma-wsp; true when a comma was consumed.
fn skip_comma_wsp(d: &[u8], i: &mut usize) -> bool {
    skip_wsp(d, i);
    let comma = byte(d, *i) == b',';
    if comma {
        *i += 1;
        skip_wsp(d, i);
    }
    comma
}

/// Reads one group of `argc` arguments of the command `lower`.
fn read_group(
    d: &str,
    i: &mut usize,
    lower: u8,
    argc: usize,
    values: &mut [f64; 7],
) -> Result<(), PathError> {
    let bytes = d.as_bytes();
    for (a, arg) in values.iter_mut().take(argc).enumerate() {
        if a > 0 {
            skip_comma_wsp(bytes, i);
        }
        if *i >= bytes.len() {
            return Err(at("missing arguments", *i));
        }
        if lower == b'a' && (a == 3 || a == 4) {
            *arg = match bytes[*i] {
                b'0' => 0.0,
                b'1' => 1.0,
                _ => return Err(at("invalid arc flag", *i)),
            };
            *i += 1;
            continue;
        }
        let end = scan_number_end(d, *i).ok_or_else(|| at("expected number", *i))?;
        let v = d.get(*i..end).and_then(|n| n.parse::<f64>().ok());
        *arg = v
            .filter(|v| v.is_finite())
            .ok_or_else(|| at("non-finite number", *i))?;
        *i = end;
    }
    Ok(())
}

/// Parses SVG path data into absolute M/L/C/Q/Z commands. Empty or whitespace-only input yields none.
///
/// # Errors
/// [`PathError`] for data that is too long, breaks the grammar, leaves the finite range or expands to
/// more than [`MAX_PATH_CMDS`] commands.
pub fn parse_path_data(d: &str) -> Result<Vec<PathCmd>, PathError> {
    // A UTF-8 string has at least as many bytes as UTF-16 units, so the short case needs no count.
    if d.len() > MAX_PATH_DATA_LENGTH && d.encode_utf16().count() > MAX_PATH_DATA_LENGTH {
        return Err(PathError::TooLong);
    }
    let bytes = d.as_bytes();
    let mut cmds = Vec::new();
    let mut values = [0.0; 7];
    let mut pen = Pen::default();
    let mut i = 0;

    skip_wsp(bytes, &mut i);
    while i < bytes.len() {
        let cmd_at = i;
        let code = bytes[i];
        let lower = code | 0x20;
        let argc = arg_count(lower)
            .filter(|_| code.is_ascii_alphabetic())
            .ok_or_else(|| at("unexpected character", cmd_at))?;
        if pen.prev == 0 && lower != b'm' {
            return Err(at("path must start with M", cmd_at));
        }
        let relative = code.is_ascii_lowercase();
        i += 1;
        skip_wsp(bytes, &mut i);
        if argc == 0 {
            cmds.push(PathCmd::Z);
            (pen.cx, pen.cy, pen.prev) = (pen.sx, pen.sy, b'Z');
            if cmds.len() > MAX_PATH_CMDS {
                return Err(at("too many path commands", cmd_at));
            }
            continue;
        }
        let mut up = code.to_ascii_uppercase();
        loop {
            read_group(d, &mut i, lower, argc, &mut values)?;
            let before = cmds.len();
            let origin = if relative {
                (pen.cx, pen.cy)
            } else {
                (0.0, 0.0)
            };
            pen.apply(up, &values, origin, &mut cmds);
            // Finite inputs can still overflow (relative offsets, S/T reflection, arc centers).
            if !cmds[before..].iter().all(cmd_is_finite) {
                return Err(at("non-finite coordinate", cmd_at));
            }
            if cmds.len() > MAX_PATH_CMDS {
                return Err(at("too many path commands", cmd_at));
            }
            pen.prev = up;
            if up == b'M' {
                up = b'L'; // extra M pairs are implicit L
            }
            let comma = skip_comma_wsp(bytes, &mut i);
            if starts_number(byte(bytes, i)) {
                continue;
            }
            if comma {
                return Err(at("dangling comma", i));
            }
            break;
        }
    }
    Ok(cmds)
}

/// `Number.prototype.toFixed` for a finite `|v| < 1e21`. Rust rounds an exact tie to even, JavaScript
/// away from zero; a tie at `p` decimals is exactly when `v * 2^(p+1)` is an odd integer.
fn to_fixed(v: f64, p: usize) -> String {
    let scaled = v * f64::from(1_u32 << (p + 1));
    if (scaled % 2.0).abs() < 1.0 || scaled.fract() != 0.0 {
        return format!("{v:.p$}");
    }
    // `p + 1` decimals print a tie exactly, ending in 5: drop it and carry one up.
    let mut s = format!("{:.*}", p + 1, v.abs()).into_bytes();
    s.pop();
    if s.last() == Some(&b'.') {
        s.pop();
    }
    let mut k = s.len();
    loop {
        if k == 0 {
            s.insert(0, b'1');
            break;
        }
        k -= 1;
        match s[k] {
            b'.' => {}
            b'9' => s[k] = b'0',
            _ => {
                s[k] += 1;
                break;
            }
        }
    }
    let sign = if v < 0.0 { "-" } else { "" };
    format!("{sign}{}", String::from_utf8_lossy(&s))
}

/// A number with at most `precision` (capped at 20) decimals: trailing zeros trimmed, never `-0`, NaN,
/// Infinity (non-finite gives `0`) or a `+` sign.
pub fn format_path_number(v: f64, precision: usize) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    // toFixed switches to exponent notation here; JavaScript's `e+` loses the `+`, as Rust writes it.
    if v.abs() >= 1e21 {
        return format!("{v:e}");
    }
    let mut s = to_fixed(v, precision.min(20));
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s == "-0" {
        return "0".to_owned();
    }
    s
}

/// Serializes to SVG path data: `M x y`, `L x y`, `C ...`, `Q ...`, `Z`, space separated. The
/// TypeScript's default precision is 3.
pub fn serialize_path(cmds: &[PathCmd], precision: usize) -> String {
    let mut out = String::new();
    for cmd in cmds {
        let (letter, values): (char, &[f64]) = match *cmd {
            PathCmd::M { x, y } => ('M', &[x, y]),
            PathCmd::L { x, y } => ('L', &[x, y]),
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => ('C', &[x1, y1, x2, y2, x, y]),
            PathCmd::Q { x1, y1, x, y } => ('Q', &[x1, y1, x, y]),
            PathCmd::Z => ('Z', &[]),
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(letter);
        for v in values {
            out.push(' ');
            out.push_str(&format_path_number(*v, precision));
        }
    }
    out
}

/// Bounds under construction.
#[derive(Default)]
struct Bounds(Option<(f64, f64, f64, f64)>);

impl Bounds {
    fn add(&mut self, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        let b = self.0.get_or_insert((x, y, x, y));
        b.0 = b.0.min(x);
        b.1 = b.1.min(y);
        b.2 = b.2.max(x);
        b.3 = b.3.max(y);
    }
}

fn cubic_at(p: [f64; 4], t: f64) -> f64 {
    let mt = 1.0 - t;
    mt * mt * mt * p[0] + 3.0 * mt * mt * t * p[1] + 3.0 * mt * t * t * p[2] + t * t * t * p[3]
}

fn quad_at(p: [f64; 3], t: f64) -> f64 {
    let mt = 1.0 - t;
    mt * mt * p[0] + 2.0 * mt * t * p[1] + t * t * p[2]
}

fn in_open_unit(t: f64) -> Option<f64> {
    (t > 0.0 && t < 1.0).then_some(t)
}

/// Parameters in (0, 1) where the cubic's derivative on one axis is zero (at most 2).
fn cubic_extrema([p0, p1, p2, p3]: [f64; 4]) -> [Option<f64>; 2] {
    const EPS: f64 = 1e-12;
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    if a.abs() < EPS {
        let t = (b.abs() > EPS).then(|| -c / b);
        return [t.and_then(in_open_unit), None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    let sq = disc.sqrt();
    [
        in_open_unit((-b + sq) / (2.0 * a)),
        in_open_unit((-b - sq) / (2.0 * a)),
    ]
}

/// Tight bounding box of the path, bezier extrema included. An empty path gives `{0, 0, 0, 0}`.
pub fn path_bbox(cmds: &[PathCmd]) -> Rect {
    let mut b = Bounds::default();
    let (mut cx, mut cy, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
    for cmd in cmds {
        match *cmd {
            PathCmd::M { x, y } => {
                (cx, cy, sx, sy) = (x, y, x, y);
                b.add(x, y);
            }
            PathCmd::L { x, y } => {
                b.add(cx, cy);
                (cx, cy) = (x, y);
                b.add(x, y);
            }
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                b.add(cx, cy);
                b.add(x, y);
                let (px, py) = ([cx, x1, x2, x], [cy, y1, y2, y]);
                for t in cubic_extrema(px)
                    .into_iter()
                    .chain(cubic_extrema(py))
                    .flatten()
                {
                    b.add(cubic_at(px, t), cubic_at(py, t));
                }
                (cx, cy) = (x, y);
            }
            PathCmd::Q { x1, y1, x, y } => {
                b.add(cx, cy);
                b.add(x, y);
                let (px, py) = ([cx, x1, x], [cy, y1, y]);
                for [p0, p1, p2] in [px, py] {
                    let den = p0 - 2.0 * p1 + p2;
                    let t = (den != 0.0).then(|| (p0 - p1) / den);
                    if let Some(t) = t.and_then(in_open_unit) {
                        b.add(quad_at(px, t), quad_at(py, t));
                    }
                }
                (cx, cy) = (x, y);
            }
            PathCmd::Z => (cx, cy) = (sx, sy),
        }
    }
    let (x0, y0, x1, y1) = b.0.unwrap_or_default();
    Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// Applies an SVG matrix to every point, anchors and controls.
#[expect(
    clippy::many_single_char_names,
    reason = "the letters of the SVG matrix"
)]
pub fn transform_path(cmds: &[PathCmd], m: &Matrix2D) -> Vec<PathCmd> {
    let [a, b, c, d, e, f] = *m;
    let t = |x: f64, y: f64| (a * x + c * y + e, b * x + d * y + f);
    cmds.iter()
        .map(|cmd| match *cmd {
            PathCmd::M { x, y } => {
                let (x, y) = t(x, y);
                PathCmd::M { x, y }
            }
            PathCmd::L { x, y } => {
                let (x, y) = t(x, y);
                PathCmd::L { x, y }
            }
            PathCmd::C {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => {
                let (x1, y1) = t(x1, y1);
                let (x2, y2) = t(x2, y2);
                let (x, y) = t(x, y);
                PathCmd::C {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                }
            }
            PathCmd::Q { x1, y1, x, y } => {
                let (x1, y1) = t(x1, y1);
                let (x, y) = t(x, y);
                PathCmd::Q { x1, y1, x, y }
            }
            PathCmd::Z => PathCmd::Z,
        })
        .collect()
}
