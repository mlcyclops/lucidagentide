// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CSS painting the frame needs and egui has no word for: gradients, box shadows, `color-mix`,
//! letter spacing and the SVG glyphs.
//!
//! ponytail: private stand-ins until the kit's parts land (branch `port/visual-kit`); then this
//! file goes and its callers use the kit.

use std::sync::Arc;

use egui::epaint::{Mesh, Shadow};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, CornerRadius, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
    TextFormat, Ui, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::icons::icon_body;

/// `var(--token)`.
pub(super) fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// `rgb(var(--token) / alpha)`.
pub(super) fn alpha(p: &Palette, token: &str, a: f32) -> Color32 {
    color(p, token).gamma_multiply(a)
}

/// `color-mix(in srgb, a share, b)` of two opaque colors.
pub(super) fn mix(a: Color32, share: f32, b: Color32) -> Color32 {
    b.lerp_to_gamma(a, share)
}

/// `linear-gradient(180deg, top, bottom)` in a rounded box.
pub(super) fn gradient(painter: &Painter, rect: Rect, radius: f32, top: Color32, bottom: Color32) {
    // The color is linear in y, so a fan over the outline shows it exactly.
    let mut outline = Vec::new();
    rounded(&mut outline, rect, radius.min(rect.height() / 2.0));
    let mut mesh = Mesh::default();
    let at = |p: Pos2| top.lerp_to_gamma(bottom, (p.y - rect.top()) / rect.height().max(1.0));
    mesh.colored_vertex(rect.center(), at(rect.center()));
    let mut n = 0_u32;
    for p in outline {
        mesh.colored_vertex(p, at(p));
        n += 1;
    }
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(Shape::mesh(mesh));
}

fn rounded(out: &mut Vec<Pos2>, rect: Rect, r: f32) {
    if r <= 0.0 {
        out.extend([
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ]);
        return;
    }
    let inner = rect.shrink(r);
    for (corner, start) in [
        (inner.right_top(), 270.0_f32),
        (inner.right_bottom(), 0.0),
        (inner.left_bottom(), 90.0),
        (inner.left_top(), 180.0),
    ] {
        for step in 0..=8_u8 {
            let a = (start + f32::from(step) * 11.25).to_radians();
            out.push(corner + vec2(a.cos(), a.sin()) * r);
        }
    }
}

/// `linear-gradient(90deg, ...)` as a one-pixel line: transparent at both ends.
pub(super) fn hairline(painter: &Painter, rect: Rect, inset: f32, tint: Color32) {
    let xs = [
        rect.left(),
        rect.left() + rect.width() * inset,
        rect.right() - rect.width() * inset,
        rect.right(),
    ];
    let mut mesh = Mesh::default();
    for (i, x) in xs.into_iter().enumerate() {
        let c = if i == 0 || i == 3 {
            Color32::TRANSPARENT
        } else {
            tint
        };
        mesh.colored_vertex(pos2(x, rect.top()), c);
        mesh.colored_vertex(pos2(x, rect.top() + 1.0), c);
    }
    for i in [0, 2, 4] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 2, i + 3);
    }
    painter.add(Shape::mesh(mesh));
}

/// `box-shadow: 0 y blur color`. egui has no negative spread; the box shrinks by it instead.
pub(super) fn shadow(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    (y, blur, shrink): (i8, u8, f32),
    color: Color32,
) {
    let shadow = Shadow {
        offset: [0, y],
        blur,
        spread: 0,
        color,
    };
    painter.add(shadow.as_shape(rect.shrink(shrink), CornerRadius::same(radius)));
}

/// `border: 1px solid`.
pub(super) fn border(painter: &Painter, rect: Rect, radius: u8, color: Color32) {
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
}

/// The raised pill of the title bar (`.titlebar .tb-chip`, `.model-badge`).
pub(super) fn pill(painter: &Painter, p: &Palette, rect: Rect, hot: bool) {
    let r = rect.height() / 2.0;
    let radius = 14;
    shadow(painter, rect, radius, (2, 6, 1.0), alpha(p, "sh-rgb", 0.32));
    gradient(painter, rect, r, color(p, "bg-3"), color(p, "bg-2"));
    let line = if hot { "line-strong" } else { "line" };
    border(painter, rect, radius, color(p, line));
}

/// `:focus-visible`: `--ring`.
pub(super) fn focus_ring(painter: &Painter, p: &Palette, rect: Rect, radius: u8) {
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(2.0, color(p, "accent-2")),
        StrokeKind::Outside,
    );
}

/// One line of text, cut with an ellipsis at `max_w`, with CSS `letter-spacing`.
pub(super) fn line(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    spacing: f32,
    max_w: f32,
) -> Arc<Galley> {
    let mut format = TextFormat::simple(font, color);
    format.extra_letter_spacing = spacing;
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(max_w.max(0.0));
    ui.painter().layout_job(job)
}

/// Paints `galley` centered on `y` from `x`.
pub(super) fn put(painter: &Painter, x: f32, y: f32, galley: Arc<Galley>) {
    let at = pos2(x, y - galley.size().y / 2.0);
    painter.galley(at, galley, Color32::PLACEHOLDER);
}

/// The glyph `name` of `icons.ts` in a `size` square around `center`.
pub(super) fn icon(painter: &Painter, center: Pos2, size: f32, name: &str, color: Color32) {
    svg(painter, center, size, icon_body(name), color, 1.6);
}

/// The body of a 24 x 24 SVG with round caps.
pub(super) fn svg(
    painter: &Painter,
    center: Pos2,
    size: f32,
    body: &str,
    color: Color32,
    width: f32,
) {
    let unit = size / 24.0;
    let min = center - vec2(size, size) / 2.0;
    let at = |p: Pos2| min + p.to_vec2() * unit;
    let stroke = Stroke::new(width * unit, color);
    for el in body.split('<').skip(1) {
        let num = |name: &str| attr(el, name).and_then(|v| v.parse::<f32>().ok());
        let filled = attr(el, "fill").is_some_and(|f| f != "none");
        let stroked = attr(el, "stroke") != Some("none");
        let faint = attr(
            el,
            if filled {
                "fill-opacity"
            } else {
                "stroke-opacity"
            },
        )
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1.0);
        let ink = color.gamma_multiply(faint);
        if el.starts_with("path") {
            for (points, closed) in outline(attr(el, "d").unwrap_or_default()) {
                let points: Vec<Pos2> = points.into_iter().map(at).collect();
                if filled {
                    painter.add(Shape::convex_polygon(points.clone(), ink, Stroke::NONE));
                }
                if !stroked {
                    continue;
                }
                let line = Stroke::new(stroke.width, ink);
                if closed {
                    painter.add(Shape::closed_line(points, line));
                } else {
                    for cap in [points.first(), points.last()].into_iter().flatten() {
                        painter.circle_filled(*cap, stroke.width / 2.0, ink);
                    }
                    painter.add(Shape::line(points, line));
                }
            }
        } else if el.starts_with("circle") || el.starts_with("ellipse") {
            let c = at(pos2(
                num("cx").unwrap_or_default(),
                num("cy").unwrap_or_default(),
            ));
            let r = num("r").or(num("rx")).unwrap_or_default();
            let radius = vec2(r, num("ry").unwrap_or(r)) * unit;
            if filled {
                painter.add(Shape::ellipse_filled(c, radius, ink));
            }
            if stroked {
                let line = Stroke::new(stroke.width, ink);
                painter.add(Shape::ellipse_stroke(c, radius, line));
            }
        } else if el.starts_with("rect") {
            let from = pos2(num("x").unwrap_or_default(), num("y").unwrap_or_default());
            let size = vec2(
                num("width").unwrap_or_default(),
                num("height").unwrap_or_default(),
            );
            let box_ = Rect::from_min_max(at(from), at(from + size));
            let radius = num("rx").unwrap_or_default() * unit;
            if filled {
                painter.rect_filled(box_, radius, ink);
            }
            if stroked {
                let line = Stroke::new(stroke.width, ink);
                painter.rect_stroke(box_, radius, line, StrokeKind::Middle);
            }
        }
    }
}

/// The value of ` name="..."` (either quote) in an element.
fn attr<'a>(el: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=");
    let rest = &el[el.find(&key)? + key.len()..];
    let quote = rest.chars().next()?;
    rest[1..].split(quote).next()
}

/// Reads path data.
struct Data<'a>(&'a str);

impl Data<'_> {
    fn skip(&mut self) {
        self.0 = self.0.trim_start_matches([' ', ',', '\n']);
    }

    fn command(&mut self) -> Option<char> {
        self.skip();
        let c = self.0.chars().next().filter(char::is_ascii_alphabetic)?;
        self.0 = &self.0[1..];
        Some(c)
    }

    fn number(&mut self) -> f32 {
        self.skip();
        let mut dot = false;
        let end = self
            .0
            .char_indices()
            .find(|&(i, c)| match c {
                '-' | '+' => i > 0,
                '.' => std::mem::replace(&mut dot, true),
                c => !c.is_ascii_digit(),
            })
            .map_or(self.0.len(), |(i, _)| i);
        let (n, rest) = self.0.split_at(end);
        self.0 = rest;
        n.parse().unwrap_or_default()
    }

    /// An arc flag: one digit, which may touch the next number.
    fn flag(&mut self) -> bool {
        self.skip();
        let on = self.0.starts_with('1');
        self.0 = self.0.get(1..).unwrap_or_default();
        on
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.0.is_empty()
    }
}

/// The subpaths of SVG path data as polylines, and whether each is closed.
fn outline(d: &str) -> Vec<(Vec<Pos2>, bool)> {
    const STEPS: u8 = 10;
    let mut data = Data(d);
    let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
    let mut now = Pos2::ZERO;
    let mut start = Pos2::ZERO;
    // The last control point, for S and T.
    let mut control = None;
    let mut cmd = 'M';
    while !data.done() {
        if let Some(c) = data.command() {
            cmd = c;
        } else if data
            .0
            .starts_with(|c: char| !c.is_ascii_digit() && !"+-.".contains(c))
        {
            break; // not path data
        }
        let base = if cmd.is_ascii_lowercase() {
            now.to_vec2()
        } else {
            vec2(0.0, 0.0)
        };
        let point = |data: &mut Data<'_>| pos2(data.number(), data.number()) + base;
        let mut curve = None;
        match cmd.to_ascii_uppercase() {
            'M' => {
                now = point(&mut data);
                start = now;
                out.push((vec![now], false));
                cmd = if cmd == 'm' { 'l' } else { 'L' };
                continue;
            }
            'Z' => {
                if let Some(last) = out.last_mut() {
                    last.1 = true;
                }
                now = start;
                continue;
            }
            'H' => now.x = data.number() + base.x,
            'V' => now.y = data.number() + base.y,
            'C' => {
                let (a, b, to) = (point(&mut data), point(&mut data), point(&mut data));
                curve = Some((a, b, to));
            }
            'S' => {
                let a = now + (now - control.unwrap_or(now));
                let (b, to) = (point(&mut data), point(&mut data));
                curve = Some((a, b, to));
            }
            'A' => {
                let (rx, ry) = (data.number(), data.number());
                let _tilt = data.number(); // every glyph's arc is a circle's
                let (large, sweep) = (data.flag(), data.flag());
                let to = point(&mut data);
                let path = arc(now, to, rx.min(ry), large == sweep, sweep);
                push(&mut out, now, start).extend(path);
                now = to;
                control = None;
                continue;
            }
            _ => now = point(&mut data),
        }
        let from = push(&mut out, now, start);
        if let Some((a, b, to)) = curve {
            let p0 = now;
            for i in 1..=STEPS {
                let t = f32::from(i) / f32::from(STEPS);
                let u = 1.0 - t;
                from.push(
                    (p0.to_vec2() * u * u * u
                        + a.to_vec2() * 3.0 * u * u * t
                        + b.to_vec2() * 3.0 * u * t * t
                        + to.to_vec2() * t * t * t)
                        .to_pos2(),
                );
            }
            now = to;
            control = Some(b);
        } else {
            from.push(now);
            control = None;
        }
    }
    out
}

/// The open subpath, or a new one at `start` when the last was closed.
fn push(out: &mut Vec<(Vec<Pos2>, bool)>, _now: Pos2, start: Pos2) -> &mut Vec<Pos2> {
    if out.last().is_none_or(|(_, closed)| *closed) {
        out.push((vec![start], false));
    }
    let last = out.len() - 1;
    &mut out[last].0
}

/// Points of the circle arc from `from` to `to`; `left` puts the center left of the chord.
fn arc(from: Pos2, to: Pos2, r: f32, left: bool, sweep: bool) -> Vec<Pos2> {
    use std::f32::consts::TAU;
    const STEPS: u8 = 14;
    let half = (to - from) / 2.0;
    let r = r.max(half.length());
    let up = (r * r - half.length_sq()).max(0.0).sqrt();
    let side = vec2(-half.y, half.x).normalized() * up;
    let center = from + half + if left { -side } else { side };
    let angle = |p: Pos2| (p - center).angle();
    let (a, mut b) = (angle(from), angle(to));
    if sweep && b < a {
        b += TAU;
    } else if !sweep && b > a {
        b -= TAU;
    }
    (1..=STEPS)
        .map(|i| {
            let t = a + (b - a) * f32::from(i) / f32::from(STEPS);
            center + vec2(t.cos(), t.sin()) * r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::widgets::icons::icon_names;

    use super::*;

    fn near(a: Pos2, b: Pos2) -> bool {
        a.distance(b) < 0.02
    }

    #[test]
    fn path_data_reads_packed_numbers_flags_and_repeats() {
        let p = outline("M18.4 3.1l.62 1.46 1.46.62z");
        assert_eq!(p.len(), 1);
        assert!(p[0].1, "closed");
        assert!(near(p[0].0[2], pos2(20.48, 5.18)), "{:?}", p[0].0);
        // `a2 2 0 0 0 2 2`: a quarter circle around (18, 15).
        let p = outline("M16 8v7a2 2 0 0 0 2 2");
        let last = *p[0].0.last().expect("points");
        assert!(near(last, pos2(18.0, 17.0)), "{last:?}");
        let center = pos2(18.0, 15.0);
        for q in &p[0].0[2..] {
            assert!((q.distance(center) - 2.0).abs() < 0.02, "{q:?}");
        }
    }

    /// Every glyph stays in its 24 x 24 box, so none is misread.
    #[test]
    fn every_glyph_stays_in_its_box() {
        let view = Rect::from_min_size(Pos2::ZERO, vec2(24.0, 24.0));
        for name in icon_names() {
            for el in icon_body(name).split('<').filter(|e| e.starts_with("path")) {
                for (points, _) in outline(attr(el, "d").expect("path data")) {
                    for p in points {
                        assert!(view.contains(p), "{name}: {p:?} in {el}");
                    }
                }
            }
        }
    }
}
