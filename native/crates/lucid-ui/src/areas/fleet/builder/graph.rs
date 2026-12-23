// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The workflow canvas (`mountGraph` in `desktop/renderer/graph.ts` over `kg_ops.ts`): steps are dots in the
//! color of their kind, held apart by the original's forces and joined by curves. The layout settles before
//! it is drawn. A step can be dragged, the ground pans, the wheel zooms, a double click fits it all again.

use std::collections::HashMap;

use egui::epaint::QuadraticBezierShape;
use egui::{
    Color32, CursorIcon, Id, Pos2, Rect, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{
    BoxShadow, Gradient, GradientShape, RadialSize, alpha, box_shadows, fill_rect,
};
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::tooltip;

/// Frames a cold layout, and one that took a new step in, settle for.
const SETTLE: u16 = 480;
const RESETTLE: u16 = 160;

/// One step.
pub(super) struct Node<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub kind: &'a str,
    /// Its outgoing edges in words, for the tip.
    pub next: String,
    /// It is open at the side, or picked to connect from.
    pub on: bool,
}

/// Where the steps stand and how the canvas looks at them.
#[derive(Debug, Default)]
pub(super) struct Graph {
    at: HashMap<String, Vec2>,
    /// The steps and edges `at` was settled for.
    shape: (Vec<String>, Vec<(usize, usize)>),
    /// Scale and offset, once the user panned or zoomed; it fits itself until then.
    view: Option<(f32, Vec2)>,
}

struct Body {
    p: Vec2,
    v: Vec2,
    r: f32,
}

/// `kindColor` for a kind outside the knowledge graph's own.
fn kind_color(kind: &str) -> Color32 {
    const PALETTE: [u32; 12] = [
        0x46_c8dc, 0x7e_f0a8, 0x5e_8df2, 0xe8_b23c, 0xe0_7bf0, 0xf3_b8ff, 0x84_e3a6, 0xf0_8a5d,
        0x9b_d2e0, 0xc3_e86b, 0xff_9db0, 0xb3_9cff,
    ];
    let hash = kind
        .encode_utf16()
        .fold(0_u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c)));
    let [_, r, g, b] = PALETTE[usize::try_from(hash % 12).unwrap_or(0)].to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn small(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

/// `seedOrder`: linked steps first, each beside the ones it leads to.
fn seed_order(n: usize, springs: &[(usize, usize)], degree: &[usize]) -> Vec<usize> {
    let mut busiest: Vec<usize> = (0..n).collect();
    busiest.sort_by_key(|i| (std::cmp::Reverse(degree[*i]), *i));
    let mut seen = vec![false; n];
    let mut out = Vec::with_capacity(n);
    for &root in busiest.iter().filter(|i| degree[**i] > 0) {
        if std::mem::replace(&mut seen[root], true) {
            continue;
        }
        let mut head = out.len();
        out.push(root);
        while let Some(&u) = out.get(head) {
            head += 1;
            for &(a, b) in springs {
                let v = if a == u {
                    b
                } else if b == u {
                    a
                } else {
                    continue;
                };
                if !std::mem::replace(&mut seen[v], true) {
                    out.push(v);
                }
            }
        }
    }
    out.extend(busiest.into_iter().filter(|i| !seen[*i]));
    out
}

/// `stepForces` around the origin; the sum of the squared speeds.
fn step(bodies: &mut [Body], springs: &[(usize, usize)], linked: &[bool], frame: u16) -> f32 {
    for i in 0..bodies.len() {
        for j in i + 1..bodies.len() {
            let d = bodies[i].p - bodies[j].p;
            let d2 = d.length_sq().max(36.0);
            let dist = d2.sqrt();
            let overlap = (bodies[i].r + bodies[j].r + 6.0 - dist).max(0.0);
            let push = d / dist * (3000.0 / d2 + overlap * 0.35);
            bodies[i].v += push;
            bodies[j].v -= push;
        }
    }
    for &(a, b) in springs {
        let d = bodies[b].p - bodies[a].p;
        let dist = d.length().max(0.01);
        let pull = d / dist * ((dist - 72.0 - bodies[a].r - bodies[b].r) * 0.03);
        bodies[a].v += pull;
        bodies[b].v -= pull;
    }
    let damp = if frame < 120 { 0.86 } else { 0.8 };
    let mut kinetic = 0.0;
    for (n, linked) in bodies.iter_mut().zip(linked) {
        let pull = if *linked || springs.is_empty() {
            0.0025
        } else {
            0.01
        };
        n.v = (n.v - n.p * pull) * damp;
        n.v = n.v.normalized() * n.v.length().min(24.0);
        n.p += n.v;
        kinetic += n.v.length_sq();
    }
    kinetic
}

impl Graph {
    /// Brings the layout in line with the steps and edges; steps that stood somewhere start there.
    fn settle(&mut self, nodes: &[Node<'_>], springs: &[(usize, usize)], degree: &[usize]) {
        let ids: Vec<String> = nodes.iter().map(|n| n.id.to_owned()).collect();
        if self.shape.0 == ids && self.shape.1 == springs {
            return;
        }
        let cold = !ids.iter().any(|id| self.at.contains_key(id));
        let mut rank = vec![0; ids.len()];
        for (k, i) in seed_order(ids.len(), springs, degree)
            .into_iter()
            .enumerate()
        {
            rank[i] = k;
        }
        let mut bodies: Vec<Body> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                // `spiralPoint`: a sunflower, tighter around the middle for a step that joins.
                let k = small(rank[i]);
                let turn = k * std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
                let out = if cold { 34.0 } else { 20.0 } * (k + 0.5).sqrt();
                let seed = Vec2::angled(turn) * out;
                Body {
                    p: self.at.get(id).copied().unwrap_or(seed),
                    v: Vec2::ZERO,
                    r: radius(degree[i]),
                }
            })
            .collect();
        let linked: Vec<bool> = degree.iter().map(|d| *d > 0).collect();
        let first = if cold { 0 } else { SETTLE - RESETTLE };
        for (ran, frame) in (first..SETTLE).enumerate() {
            let kinetic = step(&mut bodies, springs, &linked, frame);
            if ran >= 30 && kinetic < small(bodies.len()) * 0.02 {
                break;
            }
        }
        self.at = ids
            .iter()
            .cloned()
            .zip(bodies.into_iter().map(|b| b.p))
            .collect();
        self.shape = (ids, springs.to_vec());
    }

    /// `fitTransform` over `robustBox`: every step with its label in sight.
    fn fit(&self, size: Vec2, most: f32) -> (f32, Vec2) {
        let mut all = Rect::NOTHING;
        for p in self.at.values() {
            all.extend_with(p.to_pos2());
        }
        if !all.is_finite() {
            return (1.0, Vec2::ZERO);
        }
        let all = all.expand(most + 24.0);
        let room = size - Vec2::splat(70.0);
        let scale = (room / all.size()).min_elem().clamp(0.05, 1.5);
        (scale, -all.center().to_vec2() * scale)
    }

    /// Draws the canvas over `rect`; the id of the step pressed.
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        nodes: &[Node<'_>],
        edges: &[(usize, usize)],
        connecting: Option<usize>,
    ) -> Option<String> {
        let mut degree = vec![0_usize; nodes.len()];
        for &(a, b) in edges {
            degree[a] += 1;
            degree[b] += 1;
        }
        self.settle(nodes, edges, &degree);
        let ground = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let mut painter = ui.painter_at(rect);
        paint_ground(&painter, rect);
        let most = degree.iter().map(|d| radius(*d)).fold(0.0, f32::max);
        let (mut scale, mut off) = self.view.unwrap_or_else(|| self.fit(rect.size(), most));
        if ground.dragged() {
            off += ground.drag_delta();
            self.view = Some((scale, off));
        }
        if ground.double_clicked() {
            self.view = None;
        }
        if let Some(q) = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|_| ground.contains_pointer())
        {
            let dy = ui.input(|i| i.smooth_scroll_delta().y);
            if dy != 0.0 {
                let from = q - rect.center();
                let next = (scale * (dy * 0.0015).exp()).clamp(0.3, 3.0);
                off = from - (from - off) * (next / scale);
                scale = next;
                self.view = Some((scale, off));
            }
        }
        let on = |p: Vec2| rect.center() + off + p * scale;
        let at: Vec<Pos2> = nodes.iter().map(|n| on(self.at[n.id])).collect();
        for &(a, b) in edges {
            edge(&painter, at[a], at[b], radius(degree[b]) * scale, scale);
        }
        if let (Some(i), Some(q)) = (connecting, ui.ctx().pointer_hover_pos()) {
            let line = Stroke::new(1.5, look(ui.ctx()).accent);
            painter.extend(Shape::dashed_line(&[at[i], q], line, 5.0, 4.0));
        }
        let mut pressed = None;
        for (i, n) in nodes.iter().enumerate() {
            // `zoomLod`: a dot never shrinks past what can be pressed.
            let r = radius(degree[i]) * scale * (0.55 / scale).clamp(1.0, 2.2);
            let spot = Rect::from_center_size(at[i], Vec2::splat(2.0 * r));
            if !rect.intersects(spot) {
                continue;
            }
            let id = Id::unique(("ab-node", n.id));
            let resp = ui.interact(spot, id, Sense::click_and_drag());
            resp.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, n.on, format!("Step {}", n.label))
            });
            if resp.dragged()
                && let Some(p) = self.at.get_mut(n.id)
            {
                *p += resp.drag_delta() / scale;
                // It stays under the pointer, so the view may not fit itself around it.
                self.view = Some((scale, off));
            }
            let lit = n.on || resp.hovered() || resp.has_focus();
            dot(&mut painter, at[i], r, n, lit, scale);
            if resp.has_focus() {
                let ring = Stroke::new(2.0, look(ui.ctx()).accent);
                painter.circle_stroke(at[i], r + 4.0, ring);
            }
            if resp.clicked() {
                pressed = Some(n.id.to_owned());
            }
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if !n.next.is_empty() {
                tooltip(resp, &format!("{}|{}", n.label, n.next));
            }
        }
        pressed
    }
}

fn radius(degree: usize) -> f32 {
    7.0 + (small(degree) * 2.5).min(15.0)
}

/// `.kg-canvas` and its vignette.
fn paint_ground(p: &egui::Painter, rect: Rect) {
    let l = look(p.ctx());
    let round = |share: Vec2, center: Vec2, stops: Vec<(f32, Color32)>| Gradient {
        shape: GradientShape::Radial {
            size: RadialSize::Share(share),
            center,
        },
        stops,
    };
    let ground = vec![(0.0, l.bg_kg), (0.42, l.bg_1), (1.0, l.bg_0)];
    let ground = round(vec2(1.2, 0.9), vec2(0.5, 0.34), ground);
    fill_rect(p, rect, 0.0, &ground.into());
    let shade = if l.dark { Color32::BLACK } else { l.txt };
    let shade = vec![
        (0.58, Color32::TRANSPARENT),
        (1.0, alpha(shade, if l.dark { 0.32 } else { 0.05 })),
    ];
    let shade = round(vec2(1.3, 1.0), vec2(0.5, 0.42), shade);
    fill_rect(p, rect, 0.0, &shade.into());
}

/// `.kg-edge`: a curve bent to one side, with an arrow on its way. The original shows the way with dots that
/// run along it.
fn edge(p: &egui::Painter, a: Pos2, b: Pos2, gap: f32, scale: f32) {
    let l = look(p.ctx());
    let d = b - a;
    let len = d.length().max(1.0);
    let side = vec2(-d.y, d.x) / len;
    let mid = a + d / 2.0 + side * (len * 0.16).min(46.0 * scale);
    let ink = alpha(l.line_strong, 0.32);
    p.add(QuadraticBezierShape::from_points_stroke(
        [a, mid, b],
        false,
        Color32::TRANSPARENT,
        Stroke::new(1.1, ink),
    ));
    let way = (b - mid).normalized();
    let tip = b - way * (gap + 3.0);
    let wing = vec2(-way.y, way.x) * 3.0;
    let foot = tip - way * 6.0;
    p.add(Shape::convex_polygon(
        vec![tip, foot + wing, foot - wing],
        l.txt_4,
        Stroke::NONE,
    ));
}

/// `.kg-node`: the dot with its glow, its label over it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn dot(p: &mut egui::Painter, c: Pos2, r: f32, n: &Node<'_>, lit: bool, scale: f32) {
    let l = look(p.ctx());
    let ink = kind_color(n.kind);
    let glow = BoxShadow {
        offset: Vec2::ZERO,
        blur: 4.8 * scale,
        spread: 0.0,
        color: alpha(ink, 0.7),
        inset: false,
    };
    let face = Rect::from_center_size(c, Vec2::splat(2.0 * r));
    box_shadows(p, face, r, [glow].iter());
    p.circle_filled(c, r, ink);
    let edge = if n.on {
        Stroke::new(2.5 * scale, l.txt)
    } else if lit {
        Stroke::new(1.5 * scale, l.txt_2)
    } else {
        Stroke::new(1.5 * scale, l.bg_0)
    };
    p.rect_stroke(face, r, edge, StrokeKind::Middle);
    let size = 9.5 * scale * (1.0 / scale).clamp(1.0, 2.6);
    let style = TypeStyle::new((size * 2.0).round() / 2.0);
    let words = if n.label.chars().count() > 22 {
        let cut: String = n.label.chars().take(21).collect();
        cut + "\u{2026}"
    } else {
        n.label.to_owned()
    };
    let ink = if lit { l.txt } else { l.txt_2 };
    let g = style.one_line(p.ctx(), &words, ink, f32::INFINITY);
    let at = pos2(c.x - g.size().x / 2.0, c.y - r - 3.0 * scale - g.size().y);
    // `paint-order: stroke`: the ground's color 1.5 px around every letter.
    let halo = style.one_line(p.ctx(), &words, l.bg_0, f32::INFINITY);
    for i in 0_u8..8 {
        let around = Vec2::angled(f32::from(i) * std::f32::consts::FRAC_PI_4) * 1.5 * scale;
        p.galley(at + around, halo.clone(), l.bg_0);
    }
    p.galley(at, g, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes<'a>(ids: &[&'a str]) -> Vec<Node<'a>> {
        ids.iter()
            .map(|id| Node {
                id,
                label: id,
                kind: "prompt",
                next: String::new(),
                on: false,
            })
            .collect()
    }

    #[test]
    fn a_layout_settles_apart_and_keeps_its_places() {
        let mut g = Graph::default();
        let edges = [(0, 1), (1, 2), (1, 3)];
        g.settle(&nodes(&["a", "b", "c", "d"]), &edges, &[1, 3, 1, 1]);
        let all: Vec<Vec2> = g.at.values().copied().collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!((*a - *b).length() > 40.0, "{a:?} on {b:?}");
            }
        }
        let before = g.at.clone();
        g.settle(&nodes(&["a", "b", "c", "d"]), &edges, &[1, 3, 1, 1]);
        assert_eq!(g.at, before, "the same workflow does not move");
        let (scale, _) = g.fit(vec2(374.0, 700.0), 14.5);
        assert!((0.05..=1.5).contains(&scale));
    }

    #[test]
    fn kinds_have_the_original_colors() {
        // `kindColor("prompt")` in graph.ts.
        assert_eq!(kind_color("prompt"), Color32::from_rgb(0x9b, 0xd2, 0xe0));
    }
}
