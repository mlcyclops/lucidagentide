// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `tools/sketch/layout.ts` as a report uses it: the hand font, no header, the full frame.
//! Floating point operations are in the TypeScript's order, so the coordinates are the same.

#![expect(
    clippy::many_single_char_names,
    clippy::fn_params_excessive_bools,
    clippy::too_many_lines,
    reason = "names, argument shapes and function bounds follow the TypeScript original"
)]

use std::collections::HashMap;

use super::rough::{self, CYLINDER_CAP, Cubic, Pt, Rect};
use super::spec::{Dir, Route, Shape, Spec};
use crate::js;

const FRAME_RATIO: f64 = 1.6;
const LR_BIAS: f64 = 0.1;
const MARGIN: f64 = 56.0;
const MIN_W: f64 = 720.0;
const MIN_H: f64 = 360.0;
pub(super) const TITLE_PX: f64 = 17.0;
pub(super) const SUB_PX: f64 = 12.5;
pub(super) const TITLE_LH: f64 = 21.0;
pub(super) const SUB_LH: f64 = 16.0;
pub(super) const SUB_GAP: f64 = 4.0;
const LABEL_PX: f64 = 12.0;
const LABEL_H: f64 = 22.0;
const ZONE_PX: f64 = 12.5;
const LEGEND_PX: f64 = 13.0;
const ZPAD_X: f64 = 30.0;
const ZPAD_TOP: f64 = 48.0;
const ZPAD_BOTTOM: f64 = 28.0;
const BOW: f64 = 28.0;
const DUMMY: f64 = 10.0;

/// A count as a number. Every count here is far below 2^32.
fn num(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// A whole, non-negative number as an index.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float to int cast saturates, and every caller clamps to the grid first"
)]
fn index(x: f64) -> usize {
    x as usize
}

fn add(a: f64, b: f64) -> f64 {
    a + b
}

// ---- text ----

/// Estimated advance width of `s` in the hand font.
fn text_width(s: &str, size: f64) -> f64 {
    let mut em = 0.0;
    for ch in s.chars() {
        em += if "iljtfrI.,;:'!|()[]/ -".contains(ch) {
            0.36
        } else if "mwMW@%".contains(ch) {
            0.86
        } else if ch.is_ascii_uppercase() {
            0.66
        } else if u32::from(ch) > 0x2e7f {
            1.0
        } else {
            0.54
        };
    }
    em * size * 1.05
}

/// Greedy word wrap to `max_w` px; the last line ends in an ellipsis when text is cut.
fn wrap_text(text: &str, max_w: f64, size: f64, max_lines: usize) -> Vec<String> {
    let width = |s: &str| text_width(s, size);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split(js::is_ws).filter(|w| !w.is_empty()) {
        let joined = if cur.is_empty() {
            word.to_owned()
        } else {
            format!("{cur} {word}")
        };
        if width(&joined) <= max_w {
            cur = joined;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        let mut rest = word;
        while width(rest) > max_w && rest.chars().nth(1).is_some() {
            // The longest head that fits, at least one char and never all of them.
            let mut ends = rest.char_indices().map(|(i, _)| i).skip(1);
            let mut k = ends.next().unwrap_or(rest.len());
            for next in ends {
                if width(&rest[..next]) > max_w {
                    break;
                }
                k = next;
            }
            lines.push(rest[..k].to_owned());
            rest = &rest[k..];
        }
        rest.clone_into(&mut cur);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() <= max_lines {
        return lines;
    }
    lines.truncate(max_lines);
    if let Some(slot) = lines.last_mut() {
        let mut last = slot.clone();
        while last.chars().nth(1).is_some() && width(&format!("{last}\u{2026}")) > max_w {
            last.pop();
        }
        *slot = format!("{}\u{2026}", last.trim_end_matches(js::is_ws));
    }
    lines
}

// ---- node sizes ----

#[derive(Debug)]
struct Metrics {
    w: f64,
    h: f64,
    title_lines: Vec<String>,
    sub_lines: Vec<String>,
    text_dy: f64,
}

fn ceil10(n: f64) -> f64 {
    (n / 10.0).ceil() * 10.0
}

fn measure_node(shape: Shape, title: &str, subtitle: &str) -> Metrics {
    let (wt, ws, min_w, min_h) = match shape {
        Shape::Rect => (200.0, 230.0, 150.0, 70.0),
        Shape::Ellipse => (170.0, 200.0, 150.0, 80.0),
        Shape::Diamond => (110.0, 140.0, 150.0, 100.0),
        Shape::Cylinder => (190.0, 220.0, 130.0, 86.0),
        Shape::Note => (200.0, 230.0, 140.0, 70.0),
    };
    let title_lines = wrap_text(title, wt, TITLE_PX, 2);
    let sub_lines = wrap_text(subtitle, ws, SUB_PX, 2);
    let mut tw = 0.0;
    for l in &title_lines {
        tw = js::max(tw, text_width(l, TITLE_PX));
    }
    for l in &sub_lines {
        tw = js::max(tw, text_width(l, SUB_PX));
    }
    let th = num(title_lines.len()) * TITLE_LH
        + if sub_lines.is_empty() {
            0.0
        } else {
            SUB_GAP + num(sub_lines.len()) * SUB_LH
        };
    let mut text_dy = 0.0;
    let (w, h) = match shape {
        Shape::Ellipse => (tw * 1.4 + 28.0, th * 1.4 + 20.0),
        Shape::Diamond => (tw * 2.1 + 20.0, th * 2.1 + 14.0),
        Shape::Cylinder => {
            text_dy = CYLINDER_CAP * 0.6;
            (tw + 52.0, th + 34.0 + 2.0 * CYLINDER_CAP)
        }
        Shape::Note => (tw + 46.0, th + 32.0),
        Shape::Rect => (tw + 52.0, th + 34.0),
    };
    Metrics {
        w: ceil10(js::max(w, min_w)),
        h: ceil10(js::max(h, min_h)),
        title_lines,
        sub_lines,
        text_dy,
    }
}

// ---- generic arrangement of boxes (nodes or whole zone blocks) ----

#[derive(Debug, Clone, Copy)]
struct Item {
    w: f64,
    h: f64,
}

#[derive(Debug)]
struct ItemEdge {
    a: usize,
    b: usize,
    label: f64,
    eis: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
struct Col {
    lo: f64,
    hi: f64,
}

#[derive(Debug, Clone, Copy)]
struct Ctx {
    hor: bool,
    gap_u: f64,
    gap_v: f64,
    grid_gap: f64,
    target: f64,
    stack_max: usize,
}

#[derive(Debug, Default)]
struct Arr {
    w: f64,
    h: f64,
    cx: Vec<f64>,
    cy: Vec<f64>,
    layer: Vec<f64>,
    col_lo: Vec<f64>,
    col_hi: Vec<f64>,
    mids: Vec<Vec<Pt>>,
    piece: Vec<usize>,
}

struct Grid {
    col_w: Vec<f64>,
    row_h: Vec<f64>,
    w: f64,
    h: f64,
}

fn grid_size(items: &[Item], cols: usize, gap: f64) -> Grid {
    let rows = items.len().div_ceil(cols);
    let mut col_w = vec![0.0; cols];
    let mut row_h = vec![0.0; rows];
    for (i, it) in items.iter().enumerate() {
        col_w[i % cols] = js::max(col_w[i % cols], it.w);
        row_h[i / cols] = js::max(row_h[i / cols], it.h);
    }
    let w = col_w.iter().copied().fold(0.0, add) + num(cols - 1) * gap;
    let h = row_h.iter().copied().fold(0.0, add) + num(rows - 1) * gap;
    Grid { col_w, row_h, w, h }
}

fn starts(sizes: &[f64], gap: f64) -> Vec<f64> {
    let mut acc = 0.0;
    sizes
        .iter()
        .map(|s| {
            let at = acc;
            acc += s + gap;
            at
        })
        .collect()
}

fn grid_arrange(items: &[Item], c: Ctx) -> Arr {
    let n = items.len();
    let mut out = Arr::default();
    if n == 0 {
        return out;
    }
    let mut cols = 1;
    if n <= c.stack_max {
        cols = if c.hor { 1 } else { n };
    } else {
        let mut best = f64::INFINITY;
        for k in 1..=n {
            let g = grid_size(items, k, c.grid_gap);
            let score = (g.w / g.h / c.target).ln().abs() + g.w * g.h * 1e-9;
            if score < best - 1e-9 {
                best = score;
                cols = k;
            }
        }
    }
    let g = grid_size(items, cols, c.grid_gap);
    let col_x = starts(&g.col_w, c.grid_gap);
    let row_y = starts(&g.row_h, c.grid_gap);
    for (i, it) in items.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let x = col_x[col] + g.col_w[col] / 2.0;
        let y = row_y[row] + g.row_h[row] / 2.0;
        out.cx.push(x);
        out.cy.push(y);
        out.layer.push(num(col + row));
        out.col_lo.push(if c.hor {
            x - it.w / 2.0
        } else {
            y - it.h / 2.0
        });
        out.col_hi.push(if c.hor {
            x + it.w / 2.0
        } else {
            y + it.h / 2.0
        });
    }
    out.w = g.w;
    out.h = g.h;
    out
}

/// Centers closest to `desired` that keep every neighbor at least its separation apart.
fn spread(sizes: &[f64], desired: &[f64], gap: f64) -> Vec<f64> {
    let m = desired.len();
    let mut off = vec![0.0];
    for i in 1..m {
        off.push(off[i - 1] + f64::midpoint(sizes[i - 1], sizes[i]) + gap);
    }
    // (sum, count, start)
    let mut blocks: Vec<(f64, usize, usize)> = Vec::new();
    for i in 0..m {
        blocks.push((desired[i] - off[i], 1, i));
        while blocks.len() > 1 {
            let b = blocks[blocks.len() - 1];
            let a = &blocks[blocks.len() - 2];
            if a.0 / num(a.1) <= b.0 / num(b.1) {
                break;
            }
            let at = blocks.len() - 2;
            blocks[at].0 += b.0;
            blocks[at].1 += b.1;
            blocks.pop();
        }
    }
    let mut res = vec![0.0; m];
    for (sum, n, start) in blocks {
        let mean = sum / num(n);
        for i in start..start + n {
            res[i] = mean + off[i];
        }
    }
    res
}

/// Marks the edges that close a cycle, depth first from `v`.
fn visit(v: usize, out_e: &[Vec<usize>], edges: &[ItemEdge], state: &mut [u8], back: &mut [bool]) {
    state[v] = 1;
    for &ei in &out_e[v] {
        let w = edges[ei].b;
        if state[w] == 1 {
            back[ei] = true;
        } else if state[w] == 0 {
            visit(w, out_e, edges, state, back);
        }
    }
    state[v] = 2;
}

/// The layer of every item, with the low and high end of every edge.
struct Layering {
    lo: Vec<usize>,
    hi: Vec<usize>,
    layer: Vec<usize>,
    count: usize,
}

fn layering(n: usize, edges: &[ItemEdge]) -> Layering {
    let m = edges.len();
    // 1. back edges by DFS from the sources, in input order
    let mut out_e = vec![Vec::new(); n];
    let mut has_in = vec![false; n];
    let mut connected = vec![false; n];
    for (i, e) in edges.iter().enumerate() {
        out_e[e.a].push(i);
        has_in[e.b] = true;
        connected[e.a] = true;
        connected[e.b] = true;
    }
    let mut state = vec![0u8; n];
    let mut back = vec![false; m];
    for v in 0..n {
        if !has_in[v] && state[v] == 0 {
            visit(v, &out_e, edges, &mut state, &mut back);
        }
    }
    for v in 0..n {
        if state[v] == 0 {
            visit(v, &out_e, edges, &mut state, &mut back);
        }
    }

    // 2. longest-path layers over the acyclic orientation
    let lo: Vec<usize> = edges
        .iter()
        .zip(&back)
        .map(|(e, &b)| if b { e.b } else { e.a })
        .collect();
    let hi: Vec<usize> = edges
        .iter()
        .zip(&back)
        .map(|(e, &b)| if b { e.a } else { e.b })
        .collect();
    let mut dag_out = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for i in 0..m {
        dag_out[lo[i]].push(i);
        indeg[hi[i]] += 1;
    }
    let has_pred: Vec<bool> = indeg.iter().map(|&d| d > 0).collect();
    let mut layer = vec![0usize; n];
    let mut topo: Vec<usize> = (0..n).filter(|&v| indeg[v] == 0).collect();
    let mut head = 0;
    while head < topo.len() {
        let v = topo[head];
        for &ei in &dag_out[v] {
            let w = hi[ei];
            layer[w] = layer[w].max(layer[v] + 1);
            indeg[w] -= 1;
            if indeg[w] == 0 {
                topo.push(w);
            }
        }
        head += 1;
    }
    // A source with a deep only child sits next to it.
    for &v in topo.iter().rev() {
        if has_pred[v] {
            continue;
        }
        if let Some(min) = dag_out[v].iter().map(|&ei| layer[hi[ei]]).min() {
            layer[v] = min.saturating_sub(1);
        }
    }
    let mut count = 1;
    for v in 0..n {
        if connected[v] {
            count = count.max(layer[v] + 1);
        }
    }
    let mut counts = vec![0usize; count];
    for v in 0..n {
        if connected[v] {
            counts[layer[v]] += 1;
        }
    }
    for v in 0..n {
        if connected[v] {
            continue;
        }
        let mut k = 0;
        for j in 1..count {
            if counts[j] < counts[k] {
                k = j;
            }
        }
        layer[v] = k;
        counts[k] += 1;
    }
    Layering {
        lo,
        hi,
        layer,
        count,
    }
}

/// The level graph: every item, and a dummy slot in every layer a long edge crosses.
struct Levels {
    layer_of: Vec<usize>,
    size: Vec<f64>,
    up: Vec<Vec<usize>>,
    down: Vec<Vec<usize>>,
    chain: Vec<Vec<usize>>,
}

fn levels(l: &Layering, across: &[f64]) -> Levels {
    let n = across.len();
    let mut g = Levels {
        layer_of: l.layer.clone(),
        size: across.to_vec(),
        up: vec![Vec::new(); n],
        down: vec![Vec::new(); n],
        chain: vec![Vec::new(); l.lo.len()],
    };
    for i in 0..l.lo.len() {
        let (a, b) = (l.lo[i], l.hi[i]);
        if l.layer[b] <= l.layer[a] {
            continue;
        }
        let mut prev = a;
        for layer in l.layer[a] + 1..l.layer[b] {
            let d = g.layer_of.len();
            g.layer_of.push(layer);
            g.size.push(DUMMY);
            g.up.push(Vec::new());
            g.down.push(Vec::new());
            g.down[prev].push(d);
            g.up[d].push(prev);
            g.chain[i].push(d);
            prev = d;
        }
        g.down[prev].push(b);
        g.up[b].push(prev);
    }
    g
}

fn reindex(layer: &[usize], pos: &mut [usize]) {
    for (i, &v) in layer.iter().enumerate() {
        pos[v] = i;
    }
}

/// One barycenter sweep of a layer.
fn sweep(layer: &mut [usize], neigh: &[Vec<usize>], pos: &mut [usize]) {
    let mut keyed: Vec<(f64, usize, usize)> = layer
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let ns = &neigh[v];
            let key = if ns.is_empty() {
                num(i)
            } else {
                ns.iter().map(|&x| num(pos[x])).fold(0.0, add) / num(ns.len())
            };
            (key, i, v)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (slot, k) in layer.iter_mut().zip(&keyed) {
        *slot = k.2;
    }
    reindex(layer, pos);
}

fn crossings(layers: &[Vec<usize>], down: &[Vec<usize>], pos: &[usize]) -> usize {
    let mut cnt = 0;
    for layer in layers.iter().take(layers.len().saturating_sub(1)) {
        let mut ps: Vec<(usize, usize)> = Vec::new();
        for &v in layer {
            for &w in &down[v] {
                ps.push((pos[v], pos[w]));
            }
        }
        for (i, a) in ps.iter().enumerate() {
            for b in &ps[i + 1..] {
                if (a.0 < b.0 && a.1 > b.1) || (a.0 > b.0 && a.1 < b.1) {
                    cnt += 1;
                }
            }
        }
    }
    cnt
}

/// Step 4. Order within layers: DFS pre-order, then barycenter sweeps keeping the fewest crossings.
fn order_layers(g: &Levels, count: usize) -> Vec<Vec<usize>> {
    let total = g.layer_of.len();
    let mut layers = vec![Vec::new(); count];
    let mut placed = vec![false; total];
    let mut by_layer: Vec<usize> = (0..total).collect();
    by_layer.sort_by_key(|&v| (g.layer_of[v], v));
    for v in by_layer {
        // The TypeScript's recursive pre-order, on an explicit stack.
        let mut stack = vec![v];
        while let Some(v) = stack.pop() {
            if placed[v] {
                continue;
            }
            placed[v] = true;
            layers[g.layer_of[v]].push(v);
            stack.extend(g.down[v].iter().rev().filter(|&&w| !placed[w]));
        }
    }
    let mut pos = vec![0; total];
    for l in &layers {
        reindex(l, &mut pos);
    }
    let mut best = layers.clone();
    let mut best_cross = crossings(&layers, &g.down, &pos);
    for pass in 0..16 {
        if best_cross == 0 {
            break;
        }
        if pass % 2 == 0 {
            for layer in layers.iter_mut().skip(1) {
                sweep(layer, &g.up, &mut pos);
            }
        } else {
            for k in (0..count.saturating_sub(1)).rev() {
                sweep(&mut layers[k], &g.down, &mut pos);
            }
        }
        let cc = crossings(&layers, &g.down, &pos);
        if cc < best_cross {
            best_cross = cc;
            best.clone_from(&layers);
        }
    }
    best
}

fn relax(layer: &[usize], neigh: &[Vec<usize>], size: &[f64], cv: &mut [f64], gap: f64) {
    let desired: Vec<f64> = layer
        .iter()
        .map(|&v| {
            let ns = &neigh[v];
            if ns.is_empty() {
                cv[v]
            } else {
                ns.iter().map(|&x| cv[x]).fold(0.0, add) / num(ns.len())
            }
        })
        .collect();
    let sizes: Vec<f64> = layer.iter().map(|&v| size[v]).collect();
    for (&v, at) in layer.iter().zip(spread(&sizes, &desired, gap)) {
        cv[v] = at;
    }
}

/// Step 5. Cross-axis positions: stack, then pull each layer toward its neighbors. Returns them from 0
/// up, with their extent.
fn cross_positions(g: &Levels, layers: &[Vec<usize>], gap: f64) -> (Vec<f64>, f64) {
    let total = g.layer_of.len();
    let mut cv = vec![0.0; total];
    for arr in layers {
        let mut acc = 0.0;
        let mut cen = Vec::with_capacity(arr.len());
        for (i, &v) in arr.iter().enumerate() {
            if i > 0 {
                acc += f64::midpoint(g.size[arr[i - 1]], g.size[v]) + gap;
            }
            cen.push(acc);
        }
        let mid = cen.last().copied().unwrap_or(0.0) / 2.0;
        for (&v, c) in arr.iter().zip(cen) {
            cv[v] = c - mid;
        }
    }
    let count = layers.len();
    for _ in 0..8 {
        for layer in layers.iter().skip(1) {
            relax(layer, &g.up, &g.size, &mut cv, gap);
        }
        for k in (0..count.saturating_sub(1)).rev() {
            relax(&layers[k], &g.down, &g.size, &mut cv, gap);
        }
    }
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for v in 0..total {
        min = js::min(min, cv[v] - g.size[v] / 2.0);
        max = js::max(max, cv[v] + g.size[v] / 2.0);
    }
    for c in &mut cv {
        *c -= min;
    }
    (cv, max - min)
}

fn layer_arrange(items: &[Item], edges: &[ItemEdge], c: Ctx) -> Arr {
    let n = items.len();
    let thick: Vec<f64> = items
        .iter()
        .map(|it| if c.hor { it.w } else { it.h })
        .collect();
    let across: Vec<f64> = items
        .iter()
        .map(|it| if c.hor { it.h } else { it.w })
        .collect();
    let l = layering(n, edges);
    let count = l.count;
    let g = levels(&l, &across);
    let layers = order_layers(&g, count);
    let (cv, ext_v) = cross_positions(&g, &layers, c.gap_v);

    // 6. layer-axis positions; a gap widens to fit the label sitting in it
    let mut layer_thick = vec![0.0; count];
    for v in 0..n {
        layer_thick[l.layer[v]] = js::max(layer_thick[l.layer[v]], thick[v]);
    }
    let mut need = vec![0.0; count];
    for (i, e) in edges.iter().enumerate() {
        let (a, b) = (l.layer[l.lo[i]], l.layer[l.hi[i]]);
        if e.label <= 0.0 || b <= a {
            continue;
        }
        let at = a + (b - a - 1) / 2;
        need[at] = js::max(need[at], e.label + 36.0);
    }
    let mut start = vec![0.0];
    for k in 0..count - 1 {
        start.push(start[k] + layer_thick[k] + js::max(c.gap_u, need[k]));
    }
    let ext_u = start[count - 1] + layer_thick[count - 1];

    let point = |u: f64, v: f64| {
        if c.hor {
            Pt { x: u, y: v }
        } else {
            Pt { x: v, y: u }
        }
    };
    let mut out = Arr {
        w: if c.hor { ext_u } else { ext_v },
        h: if c.hor { ext_v } else { ext_u },
        layer: l.layer.iter().map(|&x| num(x)).collect(),
        ..Arr::default()
    };
    for v in 0..n {
        let at = l.layer[v];
        let p = point(start[at] + layer_thick[at] / 2.0, cv[v]);
        out.cx.push(p.x);
        out.cy.push(p.y);
        out.col_lo.push(start[at]);
        out.col_hi.push(start[at] + layer_thick[at]);
    }
    for i in 0..edges.len() {
        let mut pts = Vec::new();
        for &d in &g.chain[i] {
            let at = g.layer_of[d];
            pts.push(point(start[at], cv[d]));
            pts.push(point(start[at] + layer_thick[at], cv[d]));
        }
        out.mids.push(pts);
        let span = l.layer[l.hi[i]].saturating_sub(l.layer[l.lo[i]]).max(1);
        out.piece.push((span - 1) / 2);
    }
    out
}

fn arrange(items: &[Item], edges: &[ItemEdge], c: Ctx) -> Arr {
    if edges.is_empty() {
        grid_arrange(items, c)
    } else {
        layer_arrange(items, edges, c)
    }
}

// ---- the whole diagram ----

#[derive(Debug)]
pub(super) struct PlacedNode {
    /// Index into the spec's nodes.
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub cx: f64,
    pub cy: f64,
    /// Reveal order for the draw-in animation.
    pub layer: f64,
    pub title_lines: Vec<String>,
    pub sub_lines: Vec<String>,
    pub text_dy: f64,
}

#[derive(Debug)]
pub(super) struct PlacedEdge {
    /// Index into the spec's edges.
    pub edge: usize,
    pub path: Vec<Cubic>,
    pub start: Pt,
    pub end: Pt,
    pub mid: Pt,
    /// Pill width when the edge has a label.
    pub label_w: Option<f64>,
    pub order: f64,
}

#[derive(Debug)]
pub(super) struct PlacedZone {
    /// Index into the spec's zones.
    pub zone: usize,
    pub rect: Rect,
}

#[derive(Debug)]
pub(super) struct Layout {
    pub width: f64,
    pub height: f64,
    pub ox: f64,
    pub oy: f64,
    pub content_w: f64,
    /// The legend's row and the x of each of its entries.
    pub legend: Option<(f64, Vec<f64>)>,
    pub nodes: Vec<PlacedNode>,
    pub edges: Vec<PlacedEdge>,
    pub zones: Vec<PlacedZone>,
    pub max_order: f64,
}

pub(super) const PILL_H: f64 = LABEL_H;

struct EInfo {
    mids: Vec<Pt>,
    piece: usize,
    src: Col,
    dst: Col,
}

struct Model<'a> {
    spec: &'a Spec,
    boxes: Vec<Metrics>,
    from: Vec<usize>,
    to: Vec<usize>,
    label_w: Vec<f64>,
    /// Node index to zone index; the first zone wins.
    zone_of: Vec<Option<usize>>,
}

struct Placement {
    dir: Dir,
    w: f64,
    h: f64,
    rect: Vec<Rect>,
    layer: Vec<f64>,
    zones: Vec<Option<Rect>>,
    einfo: Vec<Option<EInfo>>,
}

fn build_model(spec: &Spec) -> Model<'_> {
    let at: HashMap<&str, usize> = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    // `normalize_spec` only keeps edges between two different nodes it knows.
    let end = |id: &str| at.get(id).copied().unwrap_or(0);
    let mut zone_of = vec![None; spec.nodes.len()];
    for (zi, z) in spec.zones.iter().enumerate() {
        for id in &z.nodes {
            if let Some(&i) = at.get(id.as_str())
                && zone_of[i].is_none()
            {
                zone_of[i] = Some(zi);
            }
        }
    }
    Model {
        spec,
        boxes: spec
            .nodes
            .iter()
            .map(|n| measure_node(n.shape, &n.title, &n.subtitle))
            .collect(),
        from: spec.edges.iter().map(|e| end(&e.from)).collect(),
        to: spec.edges.iter().map(|e| end(&e.to)).collect(),
        label_w: spec
            .edges
            .iter()
            .map(|e| {
                if e.label.is_empty() {
                    0.0
                } else {
                    text_width(&e.label, LABEL_PX).ceil() + 22.0
                }
            })
            .collect(),
        zone_of,
    }
}

impl Model<'_> {
    /// The given edges as edges between items, one per pair of items, in order of first appearance.
    fn collect(&self, eis: &[usize], hor: bool, item_of: &dyn Fn(usize) -> usize) -> Vec<ItemEdge> {
        let mut pairs: Vec<ItemEdge> = Vec::new();
        let mut at: HashMap<(usize, usize), usize> = HashMap::new();
        for &ei in eis {
            let a = item_of(self.from[ei]);
            let b = item_of(self.to[ei]);
            let i = *at.entry((a, b)).or_insert_with(|| {
                pairs.push(ItemEdge {
                    a,
                    b,
                    label: 0.0,
                    eis: Vec::new(),
                });
                pairs.len() - 1
            });
            let ext = match self.label_w[ei] {
                w if w > 0.0 && hor => w,
                w if w > 0.0 => LABEL_H + 4.0,
                _ => 0.0,
            };
            pairs[i].label = js::max(pairs[i].label, ext);
            pairs[i].eis.push(ei);
        }
        pairs
    }
}

struct Block {
    zi: usize,
    members: Vec<usize>,
    arr: Arr,
    pairs: Vec<ItemEdge>,
    w: f64,
    h: f64,
    inner_x: f64,
}

/// What one top-level item is.
enum Kind {
    Node(usize),
    Block(usize),
}

/// Zone blocks: each zone is arranged on its own, then moves as one rectangle. The second value is
/// the edges between items of the top level.
fn zone_blocks(m: &Model<'_>, ctx: Ctx) -> (Vec<Option<Block>>, Vec<usize>) {
    let mut internal = vec![Vec::new(); m.spec.zones.len()];
    let mut outer = Vec::new();
    for ei in 0..m.from.len() {
        match m.zone_of[m.from[ei]] {
            Some(za) if m.zone_of[m.to[ei]] == Some(za) => internal[za].push(ei),
            _ => outer.push(ei),
        }
    }
    let blocks = m
        .spec
        .zones
        .iter()
        .enumerate()
        .map(|(zi, z)| {
            let members: Vec<usize> = (0..m.boxes.len())
                .filter(|&i| m.zone_of[i] == Some(zi))
                .collect();
            if members.is_empty() {
                return None;
            }
            let local: HashMap<usize, usize> = members
                .iter()
                .enumerate()
                .map(|(li, &node)| (node, li))
                .collect();
            let pairs = m.collect(&internal[zi], ctx.hor, &|node| {
                local.get(&node).copied().unwrap_or(0)
            });
            let sizes: Vec<Item> = members
                .iter()
                .map(|&i| Item {
                    w: m.boxes[i].w,
                    h: m.boxes[i].h,
                })
                .collect();
            let inner = Ctx {
                target: 1.4,
                stack_max: 4,
                ..ctx
            };
            let arr = arrange(&sizes, &pairs, inner);
            let label_min = text_width(&z.label.to_uppercase(), ZONE_PX) * 1.15 + 56.0;
            let w = js::max(arr.w + 2.0 * ZPAD_X, label_min);
            Some(Block {
                zi,
                h: arr.h + ZPAD_TOP + ZPAD_BOTTOM,
                inner_x: (w - arr.w) / 2.0,
                members,
                arr,
                pairs,
                w,
            })
        })
        .collect();
    (blocks, outer)
}

fn place_all(m: &Model<'_>, dir: Dir) -> Placement {
    let hor = dir == Dir::Lr;
    let ctx = Ctx {
        hor,
        gap_u: if hor { 120.0 } else { 92.0 },
        gap_v: if hor { 44.0 } else { 56.0 },
        grid_gap: 52.0,
        target: FRAME_RATIO,
        stack_max: 0,
    };
    let count = m.boxes.len();
    let (blocks, outer) = zone_blocks(m, ctx);

    // top level: blocks and loose nodes, in order of first appearance
    let mut items = Vec::new();
    let mut kinds = Vec::new();
    let mut item_of = vec![0; count];
    let mut block_item: HashMap<usize, usize> = HashMap::new();
    for i in 0..count {
        let block = m.zone_of[i].and_then(|zi| blocks[zi].as_ref());
        if let Some(b) = block {
            item_of[i] = *block_item.entry(b.zi).or_insert_with(|| {
                items.push(Item { w: b.w, h: b.h });
                kinds.push(Kind::Block(b.zi));
                items.len() - 1
            });
        } else {
            item_of[i] = items.len();
            items.push(Item {
                w: m.boxes[i].w,
                h: m.boxes[i].h,
            });
            kinds.push(Kind::Node(i));
        }
    }
    let outer_pairs = m.collect(&outer, hor, &|node| item_of[node]);
    let top = arrange(&items, &outer_pairs, ctx);

    let mut p = Placement {
        dir,
        w: top.w,
        h: top.h,
        rect: vec![Rect::default(); count],
        layer: vec![0.0; count],
        zones: m.spec.zones.iter().map(|_| None).collect(),
        einfo: m.from.iter().map(|_| None).collect(),
    };
    for (idx, kind) in kinds.iter().enumerate() {
        let it = items[idx];
        let ox = top.cx[idx] - it.w / 2.0;
        let oy = top.cy[idx] - it.h / 2.0;
        let b = match *kind {
            Kind::Node(node) => {
                p.rect[node] = Rect {
                    x: ox,
                    y: oy,
                    w: it.w,
                    h: it.h,
                };
                p.layer[node] = top.layer[idx];
                continue;
            }
            Kind::Block(zi) => blocks[zi].as_ref(),
        };
        if let Some(b) = b {
            place_block(m, &mut p, b, ox, oy, top.layer[idx]);
        }
    }
    for (k, pair) in outer_pairs.iter().enumerate() {
        for &ei in &pair.eis {
            p.einfo[ei] = Some(EInfo {
                mids: top.mids.get(k).cloned().unwrap_or_default(),
                piece: top.piece.get(k).copied().unwrap_or(0),
                src: Col {
                    lo: top.col_lo[pair.a],
                    hi: top.col_hi[pair.a],
                },
                dst: Col {
                    lo: top.col_lo[pair.b],
                    hi: top.col_hi[pair.b],
                },
            });
        }
    }
    p
}

fn place_block(m: &Model<'_>, p: &mut Placement, b: &Block, ox: f64, oy: f64, layer: f64) {
    p.zones[b.zi] = Some(Rect {
        x: ox,
        y: oy,
        w: b.w,
        h: b.h,
    });
    let ix = ox + b.inner_x;
    let iy = oy + ZPAD_TOP;
    for (li, &node) in b.members.iter().enumerate() {
        let bx = &m.boxes[node];
        p.rect[node] = Rect {
            x: ix + b.arr.cx[li] - bx.w / 2.0,
            y: iy + b.arr.cy[li] - bx.h / 2.0,
            w: bx.w,
            h: bx.h,
        };
        p.layer[node] = layer + b.arr.layer[li] * 0.35;
    }
    let du = if p.dir == Dir::Lr { ix } else { iy };
    for (k, pair) in b.pairs.iter().enumerate() {
        for &ei in &pair.eis {
            p.einfo[ei] = Some(EInfo {
                mids: b.arr.mids.get(k).map_or_else(Vec::new, |mids| {
                    mids.iter()
                        .map(|q| Pt {
                            x: q.x + ix,
                            y: q.y + iy,
                        })
                        .collect()
                }),
                piece: b.arr.piece.get(k).copied().unwrap_or(0),
                src: Col {
                    lo: b.arr.col_lo[pair.a] + du,
                    hi: b.arr.col_hi[pair.a] + du,
                },
                dst: Col {
                    lo: b.arr.col_lo[pair.b] + du,
                    hi: b.arr.col_hi[pair.b] + du,
                },
            });
        }
    }
}

// ---- routing ----

fn fit_score(p: &Placement) -> f64 {
    if p.w > 0.0 && p.h > 0.0 {
        (p.w / p.h / FRAME_RATIO).ln().abs()
    } else {
        0.0
    }
}

fn build_path(pts: &[Pt], route: Route, hor: bool) -> Vec<Cubic> {
    match route {
        Route::Straight => pts.windows(2).map(|w| rough::line(w[0], w[1])).collect(),
        Route::Curved => pts
            .windows(2)
            .map(|w| rough::s_curve(w[0], w[1], hor))
            .collect(),
        Route::Elbow => {
            let mut poly = vec![pts[0]];
            for w in pts.windows(2) {
                let (p, q) = (w[0], w[1]);
                if (p.x - q.x).abs() > 0.5 && (p.y - q.y).abs() > 0.5 {
                    if hor {
                        let xm = f64::midpoint(p.x, q.x);
                        poly.extend([Pt { x: xm, y: p.y }, Pt { x: xm, y: q.y }]);
                    } else {
                        let ym = f64::midpoint(p.y, q.y);
                        poly.extend([Pt { x: p.x, y: ym }, Pt { x: q.x, y: ym }]);
                    }
                }
                poly.push(q);
            }
            rough::rounded_polyline_segs(&poly, 10.0)
        }
    }
}

fn hits_node(path: &[Cubic], rects: &[Rect], a: usize, b: usize, clear: f64) -> bool {
    rough::flatten(path, 8.0).iter().any(|p| {
        rects.iter().enumerate().any(|(i, r)| {
            i != a
                && i != b
                && p.x > r.x - clear
                && p.x < r.x + r.w + clear
                && p.y > r.y - clear
                && p.y < r.y + r.h + clear
        })
    })
}

/// A binary min-heap with the TypeScript's tie order.
#[derive(Default)]
struct Heap(Vec<(f64, usize)>);

impl Heap {
    fn push(&mut self, f: f64, s: usize) {
        let mut i = self.0.len();
        self.0.push((f, s));
        while i > 0 {
            let p = (i - 1) / 2;
            if self.0[p].0 <= self.0[i].0 {
                break;
            }
            self.0.swap(p, i);
            i = p;
        }
    }

    fn pop(&mut self) -> Option<usize> {
        if self.0.is_empty() {
            return None;
        }
        let (_, top) = self.0.swap_remove(0);
        let len = self.0.len();
        let mut i = 0;
        loop {
            let l = 2 * i + 1;
            let r = l + 1;
            let mut small = i;
            if l < len && self.0[l].0 < self.0[small].0 {
                small = l;
            }
            if r < len && self.0[r].0 < self.0[small].0 {
                small = r;
            }
            if small == i {
                break;
            }
            self.0.swap(i, small);
            i = small;
        }
        Some(top)
    }
}

struct Cells {
    bounds: Rect,
    cols: usize,
    rows: usize,
}

const CS: f64 = 10.0;

impl Cells {
    fn x(&self, x: f64) -> usize {
        index(((x - self.bounds.x) / CS).floor().max(0.0)).min(self.cols - 1)
    }

    fn y(&self, y: f64) -> usize {
        index(((y - self.bounds.y) / CS).floor().max(0.0)).min(self.rows - 1)
    }
}

const fn dir_of(n: Pt) -> usize {
    if n.x.abs() > n.y.abs() {
        if n.x > 0.0 { 0 } else { 2 }
    } else if n.y > 0.0 {
        1
    } else {
        3
    }
}

/// Orthogonal A* from cell `sc` (heading `d0`) to cell `gc`: the cells of the way, start first.
fn search(
    grid: &Cells,
    blocked: &[bool],
    sc: (usize, usize),
    gc: (usize, usize),
    d0: usize,
) -> Option<Vec<usize>> {
    let (cols, rows) = (grid.cols, grid.rows);
    let states = cols * rows * 4;
    let mut g = vec![f64::INFINITY; states];
    let mut parent = vec![usize::MAX; states];
    let mut closed = vec![false; states];
    let mut heap = Heap::default();
    let h = |x: usize, y: usize| num(x.abs_diff(gc.0)) + num(y.abs_diff(gc.1));
    let first = (sc.1 * cols + sc.0) * 4 + d0;
    g[first] = 0.0;
    heap.push(h(sc.0, sc.1), first);
    while let Some(st) = heap.pop() {
        if std::mem::replace(&mut closed[st], true) {
            continue;
        }
        let cell = st / 4;
        let d = st % 4;
        let (cx, cy) = (cell % cols, cell / cols);
        if (cx, cy) == gc {
            let mut cells = Vec::new();
            let mut at = st;
            while at != usize::MAX {
                cells.push(at / 4);
                at = parent[at];
            }
            cells.reverse();
            return Some(cells);
        }
        for nd in 0..4 {
            if nd == (d + 2) % 4 {
                continue;
            }
            let (nx, ny) = match nd {
                0 if cx + 1 < cols => (cx + 1, cy),
                1 if cy + 1 < rows => (cx, cy + 1),
                2 if cx > 0 => (cx - 1, cy),
                3 if cy > 0 => (cx, cy - 1),
                _ => continue,
            };
            let nc = ny * cols + nx;
            if blocked[nc] {
                continue;
            }
            let ns = nc * 4 + nd;
            let cost = g[st] + 1.0 + if nd == d { 0.0 } else { 6.0 };
            if cost < g[ns] {
                g[ns] = cost;
                parent[ns] = st;
                heap.push(cost + h(nx, ny), ns);
            }
        }
    }
    None
}

/// A way on a coarse grid around every node but the two ends; `None` when there is none.
fn route_around(
    sp: Pt,
    sn: Pt,
    dp: Pt,
    dn: Pt,
    rects: &[Rect],
    ends: (usize, usize),
    bounds: Rect,
) -> Option<Vec<Pt>> {
    let grid = Cells {
        bounds,
        cols: index((bounds.w / CS).ceil().max(1.0)),
        rows: index((bounds.h / CS).ceil().max(1.0)),
    };
    let cols = grid.cols;
    let mut blocked = vec![false; cols * grid.rows];
    for (i, r) in rects.iter().enumerate() {
        let pad = if i == ends.0 || i == ends.1 { 0.0 } else { 4.0 };
        for y in grid.y(r.y - pad)..=grid.y(r.y + r.h + pad) {
            for x in grid.x(r.x - pad)..=grid.x(r.x + r.w + pad) {
                blocked[y * cols + x] = true;
            }
        }
    }
    let sc = (
        grid.x(sp.x + sn.x * CS * 1.5),
        grid.y(sp.y + sn.y * CS * 1.5),
    );
    let gc = (
        grid.x(dp.x + dn.x * CS * 1.5),
        grid.y(dp.y + dn.y * CS * 1.5),
    );
    blocked[sc.1 * cols + sc.0] = false;
    blocked[gc.1 * cols + gc.0] = false;
    let cells = search(&grid, &blocked, sc, gc, dir_of(sn))?;
    let mut pts = vec![sp];
    pts.extend(cells.iter().map(|&cell| Pt {
        x: bounds.x + num(cell % cols) * CS + CS / 2.0,
        y: bounds.y + num(cell / cols) * CS + CS / 2.0,
    }));
    pts.push(dp);
    Some(straighten(pts, sn, dn))
}

/// Makes every step axis aligned, then drops collinear points.
fn straighten(mut pts: Vec<Pt>, sn: Pt, dn: Pt) -> Vec<Pt> {
    let (sp, dp) = (pts[0], pts[pts.len() - 1]);
    pts[1] = if sn.x.abs() > 0.0 {
        Pt {
            x: pts[1].x,
            y: sp.y,
        }
    } else {
        Pt {
            x: sp.x,
            y: pts[1].y,
        }
    };
    let li = pts.len() - 2;
    pts[li] = if dn.x.abs() > 0.0 {
        Pt {
            x: pts[li].x,
            y: dp.y,
        }
    } else {
        Pt {
            x: dp.x,
            y: pts[li].y,
        }
    };
    let mut ortho = vec![sp];
    let mut horiz = sn.x.abs() > 0.0;
    for &q in &pts[1..] {
        let p = ortho[ortho.len() - 1];
        if (q.x - p.x).abs() > 0.5 && (q.y - p.y).abs() > 0.5 {
            ortho.push(if horiz {
                Pt { x: q.x, y: p.y }
            } else {
                Pt { x: p.x, y: q.y }
            });
        }
        ortho.push(q);
        let a = ortho[ortho.len() - 2];
        horiz = (q.x - a.x).abs() > (q.y - a.y).abs();
    }
    let mut out: Vec<Pt> = Vec::new();
    for p in ortho {
        let len = out.len();
        if let Some(&b) = out.last()
            && (b.x - p.x).abs() < 0.5
            && (b.y - p.y).abs() < 0.5
        {
            continue;
        }
        if len >= 2 {
            let (a, b) = (out[len - 2], out[len - 1]);
            if ((a.x - b.x).abs() < 0.5 && (b.x - p.x).abs() < 0.5)
                || ((a.y - b.y).abs() < 0.5 && (b.y - p.y).abs() < 0.5)
            {
                out[len - 1] = p;
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// The point half way along a polyline.
fn half_way(pts: &[Pt]) -> Pt {
    let len = |w: &[Pt]| (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
    let total = pts.windows(2).map(len).fold(0.0, add);
    let mut walked = 0.0;
    for w in pts.windows(2) {
        let seg = len(w);
        if walked + seg >= total / 2.0 {
            let t = if seg > 0.0 {
                (total / 2.0 - walked) / seg
            } else {
                0.0
            };
            return Pt {
                x: w[0].x + (w[1].x - w[0].x) * t,
                y: w[0].y + (w[1].y - w[0].y) * t,
            };
        }
        walked += seg;
    }
    pts[0]
}

fn route_edge(m: &Model<'_>, p: &Placement, ei: usize, info: &EInfo) -> PlacedEdge {
    let hor = p.dir == Dir::Lr;
    let u = |q: Pt| if hor { q.x } else { q.y };
    let v = |q: Pt| if hor { q.y } else { q.x };
    let at = |u: f64, v: f64| {
        if hor {
            Pt { x: u, y: v }
        } else {
            Pt { x: v, y: u }
        }
    };
    let port = |r: Rect, side: f64| {
        if hor {
            Pt {
                x: if side > 0.0 { r.x + r.w } else { r.x },
                y: r.y + r.h / 2.0,
            }
        } else {
            Pt {
                x: r.x + r.w / 2.0,
                y: if side > 0.0 { r.y + r.h } else { r.y },
            }
        }
    };
    let (a, b) = (m.from[ei], m.to[ei]);
    let (ra, rb) = (p.rect[a], p.rect[b]);
    let center = |r: Rect| Pt {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    };
    let sign = if u(center(rb)) >= u(center(ra)) {
        1.0
    } else {
        -1.0
    };
    let forward = sign > 0.0;
    let sp = port(ra, sign);
    let dp = port(rb, -sign);

    let mut pts = vec![sp];
    let mut gaps = Vec::new();
    let s_edge = if forward { info.src.hi } else { info.src.lo };
    if (s_edge - u(sp)).abs() > 0.5 {
        pts.push(at(s_edge, v(sp)));
    }
    let mut mids = info.mids.clone();
    if !forward {
        mids.reverse();
    }
    for (i, q) in mids.into_iter().enumerate() {
        pts.push(q);
        if i % 2 == 0 {
            gaps.push(pts.len() - 1);
        }
    }
    let d_edge = if forward { info.dst.lo } else { info.dst.hi };
    if (d_edge - u(dp)).abs() > 0.5 {
        pts.push(at(d_edge, v(dp)));
        gaps.push(pts.len() - 1);
        pts.push(dp);
    } else {
        pts.push(dp);
        gaps.push(pts.len() - 1);
    }

    let mut mid;
    if !forward && gaps.len() == 1 {
        // A feedback edge between neighbors bows aside.
        let gi = gaps[0];
        let (p0, p1) = (pts[gi - 1], pts[gi]);
        mid = at(
            f64::midpoint(u(p0), u(p1)),
            f64::midpoint(v(p0), v(p1)) + BOW,
        );
        pts.insert(gi, mid);
    } else {
        let last = gaps.len() - 1;
        let want = if forward {
            info.piece.min(last)
        } else {
            last.saturating_sub(info.piece)
        };
        let gi = gaps[want];
        let (p0, p1) = (pts[gi - 1], pts[gi]);
        mid = Pt {
            x: f64::midpoint(p0.x, p1.x),
            y: f64::midpoint(p0.y, p1.y),
        };
    }

    let edge = &m.spec.edges[ei];
    let mut path = build_path(&pts, edge.route, hor);
    if hits_node(&path, &p.rect, a, b, 3.0) {
        let bounds = Rect {
            x: -40.0,
            y: -40.0,
            w: p.w + 80.0,
            h: p.h + 80.0,
        };
        let normal = |s: f64| {
            if hor {
                Pt { x: s, y: 0.0 }
            } else {
                Pt { x: 0.0, y: s }
            }
        };
        let alt = route_around(sp, normal(sign), dp, normal(-sign), &p.rect, (a, b), bounds);
        if let Some(alt) = alt.filter(|alt| alt.len() >= 2) {
            path = rough::rounded_polyline_segs(&alt, 10.0);
            mid = half_way(&alt);
        }
    }
    PlacedEdge {
        edge: ei,
        path,
        start: sp,
        end: dp,
        mid,
        label_w: (m.label_w[ei] > 0.0).then_some(m.label_w[ei]),
        order: edge
            .step
            .map_or_else(|| js::min(p.layer[a], p.layer[b]), |s| s - 1.0),
    }
}

/// Places and routes a spec.
pub(super) fn layout_spec(spec: &Spec) -> Layout {
    let m = build_model(spec);
    let plan = match spec.direction {
        Some(dir) => place_all(&m, dir),
        None if spec.edges.is_empty() => place_all(&m, Dir::Lr),
        None => {
            let lr = place_all(&m, Dir::Lr);
            let tb = place_all(&m, Dir::Tb);
            if fit_score(&tb) + LR_BIAS < fit_score(&lr) {
                tb
            } else {
                lr
            }
        }
    };
    let edges: Vec<PlacedEdge> = plan
        .einfo
        .iter()
        .enumerate()
        .filter_map(|(ei, info)| info.as_ref().map(|info| route_edge(&m, &plan, ei, info)))
        .collect();
    let zones: Vec<PlacedZone> = plan
        .zones
        .iter()
        .enumerate()
        .filter_map(|(zi, r)| r.map(|rect| PlacedZone { zone: zi, rect }))
        .collect();
    let nodes: Vec<PlacedNode> = m
        .boxes
        .into_iter()
        .enumerate()
        .map(|(i, bx)| {
            let r = plan.rect[i];
            PlacedNode {
                index: i,
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                cx: r.x + r.w / 2.0,
                cy: r.y + r.h / 2.0,
                layer: plan.layer[i],
                title_lines: bx.title_lines,
                sub_lines: bx.sub_lines,
                text_dy: bx.text_dy,
            }
        })
        .collect();

    let mut legend_x = Vec::new();
    let mut legend_w = 0.0;
    for (_, label) in &spec.legend {
        let w = text_width(label, LEGEND_PX).ceil() + 34.0;
        legend_x.push(legend_w);
        legend_w += w + 14.0;
    }
    legend_w = js::max(0.0, legend_w - 14.0);

    // A feedback arc and its label can bow past the node boxes; the frame takes them in.
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (0.0, plan.w, 0.0, plan.h);
    let mut take = |x0: f64, x1: f64, y0: f64, y1: f64| {
        min_x = js::min(min_x, x0);
        max_x = js::max(max_x, x1);
        min_y = js::min(min_y, y0);
        max_y = js::max(max_y, y1);
    };
    for e in &edges {
        for c in &e.path {
            for p in [c.a, c.b, c.c, c.d] {
                take(p.x, p.x, p.y, p.y);
            }
        }
        if let Some(w) = e.label_w {
            take(
                e.mid.x - w / 2.0,
                e.mid.x + w / 2.0,
                e.mid.y - LABEL_H / 2.0,
                e.mid.y + LABEL_H / 2.0,
            );
        }
    }
    let span_w = max_x - min_x;
    let span_h = max_y - min_y;
    let inner_w = js::max(span_w, legend_w);
    let width = js::max(MIN_W, (inner_w + 2.0 * MARGIN).ceil());
    let legend_h = if legend_x.is_empty() { 0.0 } else { 62.0 };
    let mut height = MARGIN + span_h + legend_h + MARGIN;
    let mut extra = 0.0;
    if height < MIN_H {
        extra = (MIN_H - height) / 2.0;
        height = MIN_H;
    }
    let ox = (width - span_w) / 2.0 - min_x;
    let oy = MARGIN + extra - min_y;
    let legend_start = (width - legend_w) / 2.0;
    let max_order = edges.iter().fold(0.0, |mx, e| js::max(mx, e.order));
    Layout {
        width,
        height: height.ceil(),
        ox,
        oy,
        content_w: plan.w,
        legend: (!legend_x.is_empty()).then(|| {
            (
                oy + max_y + 44.0,
                legend_x.iter().map(|x| x + legend_start).collect(),
            )
        }),
        nodes,
        edges,
        zones,
        max_order,
    }
}
