// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/rough.ts - the hand-drawn look. Pure geometry plus a seeded PRNG: no DOM, no clocks, no Math.random,
// so the same element id always produces the same bytes. Shapes are lists of cubic Beziers; a "pass" perturbs
// the anchors and control points a little and bows each stroke sideways, the way a pen wanders.

import type { Shape } from "./spec.ts";

export interface Pt { x: number; y: number }
export interface Cubic { a: Pt; b: Pt; c: Pt; d: Pt }
export interface Rect { x: number; y: number; w: number; h: number }
export type Rng = () => number;

/** Height of the elliptical cap of a cylinder (database) node. Layout reserves it, the pen draws it. */
export const CYLINDER_CAP = 10;
const KAPPA = 0.5522847498;

/** FNV-1a, 32 bit: a stable string hash for seeding. */
export function hashString(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** mulberry32: a tiny seeded PRNG returning floats in [0, 1). */
export function mulberry32(seed: number): Rng {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), a | 1);
    t = (t + Math.imul(t ^ (t >>> 7), t | 61)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** A path coordinate: one decimal, no "-0", no exponent for the sizes we draw. */
export function fmt(n: number): string {
  const r = Math.round(n * 10) / 10;
  return r === 0 ? "0" : String(r);
}

const pt = (x: number, y: number): Pt => ({ x, y });
const lerp = (p: Pt, q: Pt, t: number): Pt => ({ x: p.x + (q.x - p.x) * t, y: p.y + (q.y - p.y) * t });
const dist = (p: Pt, q: Pt): number => Math.hypot(q.x - p.x, q.y - p.y);

/** A straight stretch as a cubic. */
export function line(a: Pt, d: Pt): Cubic {
  return { a, b: lerp(a, d, 1 / 3), c: lerp(a, d, 2 / 3), d };
}

/** An S-curve from p to q whose tangents run along the layer axis (horizontal for LR, vertical for TB). */
export function sCurve(p: Pt, q: Pt, horizontal: boolean): Cubic {
  if (horizontal) {
    const m = (q.x - p.x) / 2;
    return { a: p, b: pt(p.x + m, p.y), c: pt(q.x - m, q.y), d: q };
  }
  const m = (q.y - p.y) / 2;
  return { a: p, b: pt(p.x, p.y + m), c: pt(q.x, q.y - m), d: q };
}

export function pathData(segs: readonly Cubic[], close = false): string {
  const first = segs[0];
  if (!first) return "";
  let d = `M${fmt(first.a.x)} ${fmt(first.a.y)}`;
  for (const s of segs) d += `C${fmt(s.b.x)} ${fmt(s.b.y)} ${fmt(s.c.x)} ${fmt(s.c.y)} ${fmt(s.d.x)} ${fmt(s.d.y)}`;
  return close ? `${d}Z` : d;
}

/** Sample a path into points roughly `step` px apart (used for collision checks, labels and tests). */
export function flatten(segs: readonly Cubic[], step = 10): Pt[] {
  const out: Pt[] = [];
  segs.forEach((s, i) => {
    if (i === 0) out.push(s.a);
    const len = dist(s.a, s.b) + dist(s.b, s.c) + dist(s.c, s.d);
    const n = Math.min(200, Math.max(2, Math.ceil(len / step)));
    for (let k = 1; k <= n; k++) {
      const t = k / n;
      const u = 1 - t;
      out.push({
        x: u * u * u * s.a.x + 3 * u * u * t * s.b.x + 3 * u * t * t * s.c.x + t * t * t * s.d.x,
        y: u * u * u * s.a.y + 3 * u * u * t * s.b.y + 3 * u * t * t * s.c.y + t * t * t * s.d.y,
      });
    }
  });
  return out;
}

/** The unit direction a path is travelling when it reaches its end. */
export function endTangent(segs: readonly Cubic[]): Pt {
  const s = segs[segs.length - 1];
  if (!s) return pt(1, 0);
  for (const from of [s.c, s.b, s.a]) {
    const d = dist(from, s.d);
    if (d > 0.01) return pt((s.d.x - from.x) / d, (s.d.y - from.y) / d);
  }
  return pt(1, 0);
}

/** The unit direction pointing out of a path's start (towards the tip of a start arrowhead). */
export function startTangent(segs: readonly Cubic[]): Pt {
  const s = segs[0];
  if (!s) return pt(-1, 0);
  for (const to of [s.b, s.c, s.d]) {
    const d = dist(s.a, to);
    if (d > 0.01) return pt((s.a.x - to.x) / d, (s.a.y - to.y) / d);
  }
  return pt(-1, 0);
}

/** A polyline with its corners rounded by up to `r` px, as cubics. */
export function roundedPolylineSegs(input: readonly Pt[], r: number): Cubic[] {
  const pts: Pt[] = [];
  for (const p of input) {
    const last = pts[pts.length - 1];
    if (!last || dist(last, p) > 0.01) pts.push(p);
  }
  const out: Cubic[] = [];
  const first = pts[0];
  if (!first || pts.length < 2) return out;
  let cur = first;
  for (let i = 1; i < pts.length - 1; i++) {
    const prev = pts[i - 1]!;
    const v = pts[i]!;
    const next = pts[i + 1]!;
    const lin = dist(prev, v);
    const lout = dist(v, next);
    const rr = Math.min(r, lin / 2, lout / 2);
    if (rr < 0.5) {
      out.push(line(cur, v));
      cur = v;
      continue;
    }
    const enter = lerp(v, prev, rr / lin);
    const exit = lerp(v, next, rr / lout);
    if (dist(cur, enter) > 0.01) out.push(line(cur, enter));
    out.push({ a: enter, b: lerp(enter, v, 0.55), c: lerp(exit, v, 0.55), d: exit });
    cur = exit;
  }
  const last = pts[pts.length - 1]!;
  if (dist(cur, last) > 0.01) out.push(line(cur, last));
  return out;
}

export function rectSegs(x: number, y: number, w: number, h: number, radius: number): Cubic[] {
  const r = Math.max(0, Math.min(radius, w / 2, h / 2));
  const k = r * KAPPA;
  const tl = pt(x + r, y);
  const tr = pt(x + w - r, y);
  const rt = pt(x + w, y + r);
  const rb = pt(x + w, y + h - r);
  const br = pt(x + w - r, y + h);
  const bl = pt(x + r, y + h);
  const lb = pt(x, y + h - r);
  const lt = pt(x, y + r);
  return [
    line(tl, tr),
    { a: tr, b: pt(tr.x + k, tr.y), c: pt(rt.x, rt.y - k), d: rt },
    line(rt, rb),
    { a: rb, b: pt(rb.x, rb.y + k), c: pt(br.x + k, br.y), d: br },
    line(br, bl),
    { a: bl, b: pt(bl.x - k, bl.y), c: pt(lb.x, lb.y + k), d: lb },
    line(lb, lt),
    { a: lt, b: pt(lt.x, lt.y - k), c: pt(tl.x - k, tl.y), d: tl },
  ];
}

/** One elliptical arc from parameter t0 to t1 (|t1 - t0| <= a quarter turn) as a cubic. */
function arcSeg(cx: number, cy: number, rx: number, ry: number, t0: number, t1: number): Cubic {
  const k = (4 / 3) * Math.tan((t1 - t0) / 4);
  const a = pt(cx + rx * Math.cos(t0), cy + ry * Math.sin(t0));
  const d = pt(cx + rx * Math.cos(t1), cy + ry * Math.sin(t1));
  const da = pt(-rx * Math.sin(t0), ry * Math.cos(t0));
  const dd = pt(-rx * Math.sin(t1), ry * Math.cos(t1));
  return { a, b: pt(a.x + k * da.x, a.y + k * da.y), c: pt(d.x - k * dd.x, d.y - k * dd.y), d };
}

export function ellipseSegs(cx: number, cy: number, rx: number, ry: number, theta0 = 0): Cubic[] {
  const q = Math.PI / 2;
  return [0, 1, 2, 3].map((i) => arcSeg(cx, cy, rx, ry, theta0 + i * q, theta0 + (i + 1) * q));
}

export function polygonSegs(pts: readonly Pt[]): Cubic[] {
  return pts.map((p, i) => line(p, pts[(i + 1) % pts.length]!));
}

function cylinderSegs(x: number, y: number, w: number, h: number, cap: number): { outline: Cubic[]; rim: Cubic[] } {
  const cx = x + w / 2;
  const rx = w / 2;
  const top = y + cap;
  const bot = y + h - cap;
  const q = Math.PI / 2;
  return {
    outline: [
      line(pt(x, top), pt(x, bot)),
      arcSeg(cx, bot, rx, cap, Math.PI, q),
      arcSeg(cx, bot, rx, cap, q, 0),
      line(pt(x + w, bot), pt(x + w, top)),
      arcSeg(cx, top, rx, cap, 0, -q),
      arcSeg(cx, top, rx, cap, -q, -Math.PI),
    ],
    rim: [arcSeg(cx, top, rx, cap, Math.PI, q), arcSeg(cx, top, rx, cap, q, 0)],
  };
}

function noteSegs(x: number, y: number, w: number, h: number, fold: number): { outline: Cubic[]; fold: Cubic[] } {
  const outline = polygonSegs([pt(x, y), pt(x + w - fold, y), pt(x + w, y + fold), pt(x + w, y + h), pt(x, y + h)]);
  const foldPath = [line(pt(x + w - fold, y), pt(x + w - fold, y + fold)), line(pt(x + w - fold, y + fold), pt(x + w, y + fold))];
  return { outline, fold: foldPath };
}

/**
 * One pen pass over a list of cubics: anchors drift by up to `amp` px, control points drift and are pushed to
 * one side so each stroke bows. `open` leaves the loop unclosed and lets the pen overshoot where it started.
 */
export function jitterSegs(segs: readonly Cubic[], rnd: Rng, amp: number, open: boolean): Cubic[] {
  const n = segs.length;
  if (n === 0) return [];
  const j = (scale = 1): number => (rnd() - 0.5) * 2 * amp * scale;
  const anchors: Pt[] = [];
  for (let i = 0; i < n; i++) {
    const a = segs[i]!.a;
    anchors.push(pt(a.x + j(), a.y + j()));
  }
  const last = segs[n - 1]!.d;
  anchors.push(open ? pt(last.x + j(1.4), last.y + j(1.4)) : anchors[0]!);
  return segs.map((s, i) => {
    const len = dist(s.a, s.d);
    const nx = len > 0.01 ? -(s.d.y - s.a.y) / len : 0;
    const ny = len > 0.01 ? (s.d.x - s.a.x) / len : 0;
    const bow = j(1.2) * Math.min(1, len / 40);
    return {
      a: anchors[i]!,
      b: pt(s.b.x + nx * bow + j(0.5), s.b.y + ny * bow + j(0.5)),
      c: pt(s.c.x + nx * bow + j(0.5), s.c.y + ny * bow + j(0.5)),
      d: anchors[i + 1]!,
    };
  });
}

export interface ShapeInk {
  /** The closed outline of pass one: the fill and the hachure clip. */
  fill: string;
  /** Pass one (closed) then pass two (open, overshooting): stroke both. */
  strokes: string[];
  /** Detail strokes: a cylinder rim, a note fold. */
  extra: string[];
}

/** A node outline with a deliberate hand wobble: two pen passes plus any inner detail. */
export function sketchShape(shape: Shape, r: Rect, rnd: Rng): ShapeInk {
  const { x, y, w, h } = r;
  const cx = x + w / 2;
  const cy = y + h / 2;
  let base: Cubic[];
  let extra: Cubic[][] = [];
  switch (shape) {
    case "ellipse":
      base = ellipseSegs(cx, cy, w / 2, h / 2, rnd() * 1.5);
      break;
    case "diamond":
      base = polygonSegs([pt(cx, y), pt(x + w, cy), pt(cx, y + h), pt(x, cy)]);
      break;
    case "cylinder": {
      const c = cylinderSegs(x, y, w, h, CYLINDER_CAP);
      base = c.outline;
      extra = [c.rim];
      break;
    }
    case "note": {
      const n = noteSegs(x, y, w, h, 14);
      base = n.outline;
      extra = [n.fold];
      break;
    }
    default:
      base = rectSegs(x, y, w, h, Math.min(12, h / 4));
  }
  const p1 = jitterSegs(base, rnd, 0.9, false);
  const p2 = shape === "ellipse"
    ? jitterSegs(ellipseSegs(cx, cy, w / 2, h / 2, 0.5 + rnd() * 0.9), rnd, 1.2, true)
    : jitterSegs(base, rnd, 1.3, true);
  return {
    fill: pathData(p1, true),
    strokes: [pathData(p1, true), pathData(p2, false)],
    extra: extra.map((e) => pathData(jitterSegs(e, rnd, 0.8, true), false)),
  };
}

/** One or two pen passes over an edge path; the second is only drawn for solid edges. */
export function sketchEdge(path: readonly Cubic[], rnd: Rng, twoPass: boolean): { main: string; second: string | null } {
  const main = pathData(jitterSegs(path, rnd, 0.8, true));
  const second = twoPass ? pathData(jitterSegs(path, rnd, 1.4, true)) : null;
  return { main, second };
}

/** Parallel pencil strokes across a rectangle; clip them to the shape. family 1 is "/" and -1 is "\". */
export function hatchPath(r: Rect, family: 1 | -1, gap: number, rnd: Rng): string {
  const j = (): number => (rnd() - 0.5) * 2.4;
  let d = "";
  if (family === 1) {
    for (let c = r.x + r.y; c <= r.x + r.y + r.w + r.h; c += gap) {
      d += `M${fmt(c - r.y - r.h + j())} ${fmt(r.y + r.h + j())}L${fmt(c - r.y + j())} ${fmt(r.y + j())}`;
    }
  } else {
    for (let c = r.x - r.y - r.h; c <= r.x + r.w - r.y; c += gap) {
      d += `M${fmt(c + r.y + j())} ${fmt(r.y + j())}L${fmt(c + r.y + r.h + j())} ${fmt(r.y + r.h + j())}`;
    }
  }
  return d;
}

/** A hand-drawn open arrowhead: two short strokes meeting at `tip`, `dir` being the unit direction of travel. */
export function arrowHeadPath(tip: Pt, dir: Pt, rnd: Rng, size = 12): string {
  const len = Math.hypot(dir.x, dir.y) || 1;
  const ux = dir.x / len;
  const uy = dir.y / len;
  let d = "";
  for (const side of [1, -1]) {
    const ang = side * 0.46 + (rnd() - 0.5) * 0.12;
    const l = size * (0.92 + rnd() * 0.16);
    const c = Math.cos(ang);
    const s = Math.sin(ang);
    const bx = -(ux * c - uy * s) * l;
    const by = -(ux * s + uy * c) * l;
    d += `M${fmt(tip.x + bx)} ${fmt(tip.y + by)}L${fmt(tip.x + (rnd() - 0.5) * 0.8)} ${fmt(tip.y + (rnd() - 0.5) * 0.8)}`;
  }
  return d;
}
