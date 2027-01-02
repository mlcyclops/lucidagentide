// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `tools/sketch/rough.ts`: the hand-drawn look, from a seeded generator, so the same
//! element id always gives the same bytes. The order of the random draws is the TypeScript's.

#![expect(
    clippy::many_single_char_names,
    clippy::fn_params_excessive_bools,
    reason = "names, argument shapes and function bounds follow the TypeScript original"
)]

use std::f64::consts::PI;
use std::fmt::Write as _;

use super::spec::Shape;
use crate::js;

#[derive(Debug, Clone, Copy)]
pub(super) struct Pt {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Cubic {
    pub a: Pt,
    pub b: Pt,
    pub c: Pt,
    pub d: Pt,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Height of the elliptical cap of a cylinder node.
pub(super) const CYLINDER_CAP: f64 = 10.0;
const KAPPA: f64 = 0.552_284_749_8;

/// FNV-1a, 32 bit, over UTF-16 code units.
pub(super) fn hash_string(s: &str) -> u32 {
    s.encode_utf16().fold(0x811c_9dc5, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    })
}

/// mulberry32: floats in [0, 1).
#[derive(Debug)]
pub(super) struct Rng(pub u32);

impl Rng {
    pub(super) fn next(&mut self) -> f64 {
        let a = self.0.wrapping_add(0x6d2b_79f5);
        self.0 = a;
        let mut t = (a ^ (a >> 15)).wrapping_mul(a | 1);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// A path coordinate: one decimal, no `-0`.
pub(super) fn fmt(n: f64) -> String {
    let r = js::round(n * 10.0) / 10.0;
    js::number_to_string(r)
}

const fn pt(x: f64, y: f64) -> Pt {
    Pt { x, y }
}

fn lerp(p: Pt, q: Pt, t: f64) -> Pt {
    pt(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t)
}

fn dist(p: Pt, q: Pt) -> f64 {
    (q.x - p.x).hypot(q.y - p.y)
}

/// A straight stretch as a cubic.
pub(super) fn line(a: Pt, d: Pt) -> Cubic {
    Cubic {
        a,
        b: lerp(a, d, 1.0 / 3.0),
        c: lerp(a, d, 2.0 / 3.0),
        d,
    }
}

/// An S-curve from p to q whose tangents run along the layer axis.
pub(super) fn s_curve(p: Pt, q: Pt, horizontal: bool) -> Cubic {
    if horizontal {
        let m = (q.x - p.x) / 2.0;
        return Cubic {
            a: p,
            b: pt(p.x + m, p.y),
            c: pt(q.x - m, q.y),
            d: q,
        };
    }
    let m = (q.y - p.y) / 2.0;
    Cubic {
        a: p,
        b: pt(p.x, p.y + m),
        c: pt(q.x, q.y - m),
        d: q,
    }
}

pub(super) fn path_data(segs: &[Cubic], close: bool) -> String {
    let Some(first) = segs.first() else {
        return String::new();
    };
    let mut d = format!("M{} {}", fmt(first.a.x), fmt(first.a.y));
    for s in segs {
        // Writing to a String cannot fail.
        let _ = write!(
            d,
            "C{} {} {} {} {} {}",
            fmt(s.b.x),
            fmt(s.b.y),
            fmt(s.c.x),
            fmt(s.c.y),
            fmt(s.d.x),
            fmt(s.d.y)
        );
    }
    if close {
        d.push('Z');
    }
    d
}

/// Points roughly `step` px apart.
pub(super) fn flatten(segs: &[Cubic], step: f64) -> Vec<Pt> {
    let mut out = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        if i == 0 {
            out.push(s.a);
        }
        let len = dist(s.a, s.b) + dist(s.b, s.c) + dist(s.c, s.d);
        let n = js::min(200.0, js::max(2.0, (len / step).ceil()));
        let mut k = 1.0;
        while k <= n {
            let t = k / n;
            let u = 1.0 - t;
            out.push(pt(
                u * u * u * s.a.x
                    + 3.0 * u * u * t * s.b.x
                    + 3.0 * u * t * t * s.c.x
                    + t * t * t * s.d.x,
                u * u * u * s.a.y
                    + 3.0 * u * u * t * s.b.y
                    + 3.0 * u * t * t * s.c.y
                    + t * t * t * s.d.y,
            ));
            k += 1.0;
        }
    }
    out
}

/// The unit direction a path travels when it reaches its end.
pub(super) fn end_tangent(segs: &[Cubic]) -> Pt {
    let Some(s) = segs.last() else {
        return pt(1.0, 0.0);
    };
    for from in [s.c, s.b, s.a] {
        let d = dist(from, s.d);
        if d > 0.01 {
            return pt((s.d.x - from.x) / d, (s.d.y - from.y) / d);
        }
    }
    pt(1.0, 0.0)
}

/// The unit direction pointing out of a path's start.
pub(super) fn start_tangent(segs: &[Cubic]) -> Pt {
    let Some(s) = segs.first() else {
        return pt(-1.0, 0.0);
    };
    for to in [s.b, s.c, s.d] {
        let d = dist(s.a, to);
        if d > 0.01 {
            return pt((s.a.x - to.x) / d, (s.a.y - to.y) / d);
        }
    }
    pt(-1.0, 0.0)
}

/// A polyline with its corners rounded by up to `r` px.
pub(super) fn rounded_polyline_segs(input: &[Pt], r: f64) -> Vec<Cubic> {
    let mut pts: Vec<Pt> = Vec::new();
    for &p in input {
        if pts.last().is_none_or(|&last| dist(last, p) > 0.01) {
            pts.push(p);
        }
    }
    let mut out = Vec::new();
    if pts.len() < 2 {
        return out;
    }
    let mut cur = pts[0];
    for i in 1..pts.len() - 1 {
        let (prev, v, next) = (pts[i - 1], pts[i], pts[i + 1]);
        let lin = dist(prev, v);
        let lout = dist(v, next);
        let rr = js::min(js::min(r, lin / 2.0), lout / 2.0);
        if rr < 0.5 {
            out.push(line(cur, v));
            cur = v;
            continue;
        }
        let enter = lerp(v, prev, rr / lin);
        let exit = lerp(v, next, rr / lout);
        if dist(cur, enter) > 0.01 {
            out.push(line(cur, enter));
        }
        out.push(Cubic {
            a: enter,
            b: lerp(enter, v, 0.55),
            c: lerp(exit, v, 0.55),
            d: exit,
        });
        cur = exit;
    }
    let last = pts[pts.len() - 1];
    if dist(cur, last) > 0.01 {
        out.push(line(cur, last));
    }
    out
}

pub(super) fn rect_segs(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Vec<Cubic> {
    let r = js::max(0.0, js::min(js::min(radius, w / 2.0), h / 2.0));
    let k = r * KAPPA;
    let tl = pt(x + r, y);
    let tr = pt(x + w - r, y);
    let rt = pt(x + w, y + r);
    let rb = pt(x + w, y + h - r);
    let br = pt(x + w - r, y + h);
    let bl = pt(x + r, y + h);
    let lb = pt(x, y + h - r);
    let lt = pt(x, y + r);
    vec![
        line(tl, tr),
        Cubic {
            a: tr,
            b: pt(tr.x + k, tr.y),
            c: pt(rt.x, rt.y - k),
            d: rt,
        },
        line(rt, rb),
        Cubic {
            a: rb,
            b: pt(rb.x, rb.y + k),
            c: pt(br.x + k, br.y),
            d: br,
        },
        line(br, bl),
        Cubic {
            a: bl,
            b: pt(bl.x - k, bl.y),
            c: pt(lb.x, lb.y + k),
            d: lb,
        },
        line(lb, lt),
        Cubic {
            a: lt,
            b: pt(lt.x, lt.y - k),
            c: pt(tl.x - k, tl.y),
            d: tl,
        },
    ]
}

/// One elliptical arc (at most a quarter turn) as a cubic.
fn arc_seg(cx: f64, cy: f64, rx: f64, ry: f64, t0: f64, t1: f64) -> Cubic {
    let k = (4.0 / 3.0) * ((t1 - t0) / 4.0).tan();
    let a = pt(cx + rx * t0.cos(), cy + ry * t0.sin());
    let d = pt(cx + rx * t1.cos(), cy + ry * t1.sin());
    let da = pt(-rx * t0.sin(), ry * t0.cos());
    let dd = pt(-rx * t1.sin(), ry * t1.cos());
    Cubic {
        a,
        b: pt(a.x + k * da.x, a.y + k * da.y),
        c: pt(d.x - k * dd.x, d.y - k * dd.y),
        d,
    }
}

fn ellipse_segs(cx: f64, cy: f64, rx: f64, ry: f64, theta0: f64) -> Vec<Cubic> {
    let q = PI / 2.0;
    [0.0, 1.0, 2.0, 3.0]
        .into_iter()
        .map(|i| arc_seg(cx, cy, rx, ry, theta0 + i * q, theta0 + (i + 1.0) * q))
        .collect()
}

fn polygon_segs(pts: &[Pt]) -> Vec<Cubic> {
    pts.iter()
        .enumerate()
        .map(|(i, &p)| line(p, pts[(i + 1) % pts.len()]))
        .collect()
}

/// The outline and the rim.
fn cylinder_segs(x: f64, y: f64, w: f64, h: f64, cap: f64) -> (Vec<Cubic>, Vec<Cubic>) {
    let cx = x + w / 2.0;
    let rx = w / 2.0;
    let top = y + cap;
    let bot = y + h - cap;
    let q = PI / 2.0;
    (
        vec![
            line(pt(x, top), pt(x, bot)),
            arc_seg(cx, bot, rx, cap, PI, q),
            arc_seg(cx, bot, rx, cap, q, 0.0),
            line(pt(x + w, bot), pt(x + w, top)),
            arc_seg(cx, top, rx, cap, 0.0, -q),
            arc_seg(cx, top, rx, cap, -q, -PI),
        ],
        vec![
            arc_seg(cx, top, rx, cap, PI, q),
            arc_seg(cx, top, rx, cap, q, 0.0),
        ],
    )
}

/// The outline and the fold.
fn note_segs(x: f64, y: f64, w: f64, h: f64, fold: f64) -> (Vec<Cubic>, Vec<Cubic>) {
    let outline = polygon_segs(&[
        pt(x, y),
        pt(x + w - fold, y),
        pt(x + w, y + fold),
        pt(x + w, y + h),
        pt(x, y + h),
    ]);
    let fold_path = vec![
        line(pt(x + w - fold, y), pt(x + w - fold, y + fold)),
        line(pt(x + w - fold, y + fold), pt(x + w, y + fold)),
    ];
    (outline, fold_path)
}

/// One pen pass: anchors drift by up to `amp` px, control points drift and bow to one side.
pub(super) fn jitter_segs(segs: &[Cubic], rnd: &mut Rng, amp: f64, open: bool) -> Vec<Cubic> {
    let n = segs.len();
    if n == 0 {
        return Vec::new();
    }
    let mut j = |scale: f64| (rnd.next() - 0.5) * 2.0 * amp * scale;
    let mut anchors: Vec<Pt> = Vec::with_capacity(n + 1);
    for s in segs {
        let x = s.a.x + j(1.0);
        let y = s.a.y + j(1.0);
        anchors.push(pt(x, y));
    }
    let last = segs[n - 1].d;
    if open {
        let x = last.x + j(1.4);
        let y = last.y + j(1.4);
        anchors.push(pt(x, y));
    } else {
        anchors.push(anchors[0]);
    }
    segs.iter()
        .enumerate()
        .map(|(i, s)| {
            let len = dist(s.a, s.d);
            let nx = if len > 0.01 {
                -(s.d.y - s.a.y) / len
            } else {
                0.0
            };
            let ny = if len > 0.01 {
                (s.d.x - s.a.x) / len
            } else {
                0.0
            };
            let bow = j(1.2) * js::min(1.0, len / 40.0);
            let bx = s.b.x + nx * bow + j(0.5);
            let by = s.b.y + ny * bow + j(0.5);
            let cx = s.c.x + nx * bow + j(0.5);
            let cy = s.c.y + ny * bow + j(0.5);
            Cubic {
                a: anchors[i],
                b: pt(bx, by),
                c: pt(cx, cy),
                d: anchors[i + 1],
            }
        })
        .collect()
}

#[derive(Debug)]
pub(super) struct ShapeInk {
    /// The closed outline of pass one: the fill, the hachure clip and the first stroke.
    pub fill: String,
    /// Pass two (open, overshooting).
    pub second: String,
    /// Detail strokes: a cylinder rim, a note fold.
    pub extra: Option<String>,
}

/// A node outline with a deliberate hand wobble.
pub(super) fn sketch_shape(shape: Shape, r: Rect, rnd: &mut Rng) -> ShapeInk {
    let Rect { x, y, w, h } = r;
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let mut extra = None;
    let base = match shape {
        Shape::Ellipse => {
            let theta = rnd.next() * 1.5;
            ellipse_segs(cx, cy, w / 2.0, h / 2.0, theta)
        }
        Shape::Diamond => polygon_segs(&[pt(cx, y), pt(x + w, cy), pt(cx, y + h), pt(x, cy)]),
        Shape::Cylinder => {
            let (outline, rim) = cylinder_segs(x, y, w, h, CYLINDER_CAP);
            extra = Some(rim);
            outline
        }
        Shape::Note => {
            let (outline, fold) = note_segs(x, y, w, h, 14.0);
            extra = Some(fold);
            outline
        }
        Shape::Rect => rect_segs(x, y, w, h, js::min(12.0, h / 4.0)),
    };
    let p1 = jitter_segs(&base, rnd, 0.9, false);
    let p2 = if shape == Shape::Ellipse {
        let theta = 0.5 + rnd.next() * 0.9;
        let again = ellipse_segs(cx, cy, w / 2.0, h / 2.0, theta);
        jitter_segs(&again, rnd, 1.2, true)
    } else {
        jitter_segs(&base, rnd, 1.3, true)
    };
    ShapeInk {
        fill: path_data(&p1, true),
        second: path_data(&p2, false),
        extra: extra.map(|e| path_data(&jitter_segs(&e, rnd, 0.8, true), false)),
    }
}

/// One or two pen passes over an edge path; the second only for solid edges.
pub(super) fn sketch_edge(
    path: &[Cubic],
    rnd: &mut Rng,
    two_pass: bool,
) -> (String, Option<String>) {
    let main = path_data(&jitter_segs(path, rnd, 0.8, true), false);
    let second = two_pass.then(|| path_data(&jitter_segs(path, rnd, 1.4, true), false));
    (main, second)
}

/// Parallel pencil strokes across a rectangle. `forward` is "/", else "\".
pub(super) fn hatch_path(r: Rect, forward: bool, gap: f64, rnd: &mut Rng) -> String {
    let mut j = || (rnd.next() - 0.5) * 2.4;
    let mut d = String::new();
    let (mut c, end) = if forward {
        (r.x + r.y, r.x + r.y + r.w + r.h)
    } else {
        (r.x - r.y - r.h, r.x + r.w - r.y)
    };
    while c <= end {
        let (x1, y1, x2, y2) = if forward {
            let x1 = c - r.y - r.h + j();
            let y1 = r.y + r.h + j();
            let x2 = c - r.y + j();
            (x1, y1, x2, r.y + j())
        } else {
            let x1 = c + r.y + j();
            let y1 = r.y + j();
            let x2 = c + r.y + r.h + j();
            (x1, y1, x2, r.y + r.h + j())
        };
        // Writing to a String cannot fail.
        let _ = write!(d, "M{} {}L{} {}", fmt(x1), fmt(y1), fmt(x2), fmt(y2));
        c += gap;
    }
    d
}

/// A hand-drawn open arrowhead, `dir` being the unit direction of travel.
pub(super) fn arrow_head_path(tip: Pt, dir: Pt, rnd: &mut Rng) -> String {
    let size = 12.0;
    let len = match dir.x.hypot(dir.y) {
        l if l == 0.0 || l.is_nan() => 1.0,
        l => l,
    };
    let ux = dir.x / len;
    let uy = dir.y / len;
    let mut d = String::new();
    for side in [1.0, -1.0] {
        let ang = side * 0.46 + (rnd.next() - 0.5) * 0.12;
        let l = size * (0.92 + rnd.next() * 0.16);
        let c = ang.cos();
        let s = ang.sin();
        let bx = -(ux * c - uy * s) * l;
        let by = -(ux * s + uy * c) * l;
        let x2 = tip.x + (rnd.next() - 0.5) * 0.8;
        let y2 = tip.y + (rnd.next() - 0.5) * 0.8;
        // Writing to a String cannot fail.
        let _ = write!(
            d,
            "M{} {}L{} {}",
            fmt(tip.x + bx),
            fmt(tip.y + by),
            fmt(x2),
            fmt(y2)
        );
    }
    d
}
