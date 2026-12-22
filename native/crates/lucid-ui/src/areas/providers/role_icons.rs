// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Animated role glyphs for the first-run role picker (`role_icons.ts` `roleIcon`, styles.css
//! `.ri-*`, FLEET-703). Each is the TS 28x28 stroke glyph, drawn with an egui [`Painter`] and
//! animated from a time in seconds; [`Motion::Reduced`] draws the reduced-motion pose.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2, pos2};

use lucid_ui_kit::widgets::one_line_label;

use crate::areas::AreaCtx;

/// A user role, as `bridge.ts` `UserRole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    /// `developer`: code window, breathing `< >`, blinking caret.
    Developer,
    /// `security`: shield whose checkmark redraws.
    Security,
    /// `manager`: staggered bars and a drawing trend line.
    Manager,
    /// `executive`: a breathing suited bust.
    Executive,
    /// `lucid-agent`: a digital head with glyph rain.
    LucidAgent,
}

impl Role {
    /// Every role, in the TS `ICONS` order.
    pub const ALL: [Role; 5] = [
        Role::Developer,
        Role::Security,
        Role::Manager,
        Role::Executive,
        Role::LucidAgent,
    ];

    /// The display label.
    pub fn label(self) -> &'static str {
        match self {
            Role::Developer => "Developer",
            Role::Security => "Security engineer",
            Role::Manager => "Manager",
            Role::Executive => "Executive",
            Role::LucidAgent => "LUCID Agent",
        }
    }

    /// The `.role-ic.r-<role>` color token.
    pub fn color_token(self) -> &'static str {
        match self {
            Role::Developer => "accent-2",
            Role::Security => "red",
            Role::Manager => "green",
            Role::Executive => "cyan",
            Role::LucidAgent => "hero",
        }
    }
}

/// Whether glyphs animate (`prefers-reduced-motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Motion {
    /// Animate from the given time.
    Animated,
    /// The `prefers-reduced-motion: reduce` pose: no motion, everything fully drawn.
    Reduced,
}

/// Paints `role`'s glyph into `rect` (scaled from the 28x28 viewBox) in `color` at time `t`
/// seconds.
pub fn paint_role(painter: &Painter, rect: Rect, role: Role, color: Color32, t: f64, m: Motion) {
    let g = Glyph {
        painter,
        rect,
        color,
        anim: m == Motion::Animated,
        t,
    };
    match role {
        Role::Developer => g.developer(),
        Role::Security => g.security(),
        Role::Manager => g.manager(),
        Role::Executive => g.executive(),
        Role::LucidAgent => g.agent(),
    }
}

/// Allocates a `size` square and paints `role` there, requesting repaints while animated.
pub fn role_glyph(ui: &mut Ui, role: Role, color: Color32, size: f32, m: Motion) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let t = ui.input(|i| i.time);
    paint_role(ui.painter(), rect, role, color, t, m);
    if m == Motion::Animated {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }
}

/// Phase in `[0, 1)` of a `period` loop started `delay` seconds late.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a phase in 0..1"
)]
fn phase(t: f64, period: f64, delay: f64) -> f32 {
    ((t - delay) / period).rem_euclid(1.0) as f32
}

/// CSS `ease-in-out`, close enough at glyph size.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Linear keyframe lookup over `(offset, value)` pairs, eased between stops.
fn keys(p: f32, stops: &[(f32, f32)]) -> f32 {
    for w in stops.windows(2) {
        let ((a, va), (b, vb)) = (w[0], w[1]);
        if p <= b {
            return va + (vb - va) * ease((p - a) / (b - a).max(f32::EPSILON));
        }
    }
    stops.last().map_or(0.0, |s| s.1)
}

fn cubic(out: &mut Vec<Pos2>, c1: Pos2, c2: Pos2, end: Pos2) {
    let s = *out.last().unwrap_or(&c1);
    for i in 1..=12u8 {
        let u = f32::from(i) / 12.0;
        let v = 1.0 - u;
        let p = s.to_vec2() * v * v * v
            + c1.to_vec2() * 3.0 * v * v * u
            + c2.to_vec2() * 3.0 * v * u * u
            + end.to_vec2() * u * u * u;
        out.push(p.to_pos2());
    }
}

/// The first `len` viewBox units of `pts`.
fn trim(pts: &[Pos2], mut len: f32) -> Vec<Pos2> {
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        let d = w[0].distance(w[1]);
        if len <= 0.0 {
            break;
        }
        out.push(if d <= len {
            w[1]
        } else {
            w[0] + (w[1] - w[0]) * (len / d)
        });
        len -= d;
    }
    out
}

struct Glyph<'a> {
    painter: &'a Painter,
    rect: Rect,
    color: Color32,
    anim: bool,
    t: f64,
}

impl Glyph<'_> {
    fn k(&self) -> f32 {
        self.rect.width() / 28.0
    }

    fn map(&self, p: Pos2) -> Pos2 {
        self.rect.min + p.to_vec2() * self.k()
    }

    fn line(&self, pts: &[Pos2], alpha: f32, width: f32) {
        if pts.len() < 2 {
            return;
        }
        let pts: Vec<Pos2> = pts.iter().map(|p| self.map(*p)).collect();
        let color = self.color.gamma_multiply(alpha);
        let w = width * self.k();
        // Round caps: a dot at each end, only when opaque (a translucent dot would double-blend).
        if alpha >= 1.0 {
            for p in [pts[0], pts[pts.len() - 1]] {
                self.painter.circle_filled(p, w / 2.0, color);
            }
        }
        self.painter.add(Shape::line(pts, Stroke::new(w, color)));
    }

    fn path(&self, pts: &[Pos2], alpha: f32) {
        self.line(pts, alpha, 1.8);
    }

    fn developer(&self) {
        let (p, c) = (phase(self.t, 2.4, 0.0), phase(self.t, 1.1, 0.0));
        let dx = if self.anim {
            keys(p, &[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)])
        } else {
            0.0
        };
        let r = Rect::from_min_size(self.map(pos2(3.5, 5.0)), Vec2::new(21.0, 18.0) * self.k());
        let stroke = Stroke::new(1.8 * self.k(), self.color);
        self.painter.rect_stroke(
            r,
            CornerRadius::from(3.5 * self.k()),
            stroke,
            StrokeKind::Middle,
        );
        self.path(&[pos2(3.5, 9.5), pos2(24.5, 9.5)], 0.45);
        self.path(
            &[
                pos2(11.0 - dx, 13.6),
                pos2(8.6 - dx, 16.0),
                pos2(11.0 - dx, 18.4),
            ],
            1.0,
        );
        self.path(
            &[
                pos2(17.0 + dx, 13.6),
                pos2(19.4 + dx, 16.0),
                pos2(17.0 + dx, 18.4),
            ],
            1.0,
        );
        if !self.anim || c < 0.56 {
            self.path(&[pos2(13.2, 19.6), pos2(14.8, 19.6)], 1.0);
        }
    }

    fn security(&self) {
        let mut shield = vec![pos2(14.0, 3.4), pos2(22.0, 6.4), pos2(22.0, 12.4)];
        cubic(
            &mut shield,
            pos2(22.0, 17.4),
            pos2(18.6, 21.3),
            pos2(14.0, 23.4),
        );
        cubic(
            &mut shield,
            pos2(9.4, 21.3),
            pos2(6.0, 17.4),
            pos2(6.0, 12.4),
        );
        shield.extend([pos2(6.0, 6.4), pos2(14.0, 3.4)]);
        self.path(&shield, 1.0);
        let check = [pos2(10.2, 13.8), pos2(12.8, 16.4), pos2(18.0, 11.0)];
        // Quirk kept: dasharray 16 is longer than the check (~11.2), so it is fully drawn at ~70%
        // of the 0..28% ramp.
        let drawn = if self.anim {
            16.0 * keys(
                phase(self.t, 2.6, 0.0),
                &[(0.0, 0.0), (0.28, 1.0), (1.0, 1.0)],
            )
        } else {
            16.0
        };
        self.path(&trim(&check, drawn), 1.0);
    }

    fn manager(&self) {
        self.path(&[pos2(4.5, 23.0), pos2(23.5, 23.0)], 0.45);
        for (x, top, delay) in [(8.5, 17.5, 0.0), (14.0, 13.5, 0.18), (19.5, 9.5, 0.36)] {
            let s = if self.anim {
                keys(
                    phase(self.t, 2.4, delay),
                    &[(0.0, 0.55), (0.45, 1.0), (1.0, 0.55)],
                )
            } else {
                1.0
            };
            self.line(&[pos2(x, 23.0), pos2(x, 23.0 - (23.0 - top) * s)], 1.0, 2.6);
        }
        let drawn = if self.anim {
            30.0 * keys(
                phase(self.t, 2.4, 0.0),
                &[(0.0, 0.0), (0.4, 1.0), (1.0, 1.0)],
            )
        } else {
            30.0
        };
        let trend = [
            pos2(6.5, 16.5),
            pos2(11.0, 13.0),
            pos2(15.0, 15.0),
            pos2(21.5, 8.5),
        ];
        self.path(&trim(&trend, drawn), 1.0);
        self.path(
            &trim(&[pos2(18.5, 8.5), pos2(22.0, 8.5), pos2(22.0, 12.0)], drawn),
            0.9,
        );
    }

    fn executive(&self) {
        let p = phase(self.t, 3.4, 0.0);
        let breath = if self.anim {
            keys(p, &[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)])
        } else {
            0.0
        };
        let s = 1.0 + 0.035 * breath;
        let o = pos2(14.0, 22.7); // transform-origin 50% 92% of the bust's box
        let sc = |q: Pos2| o + (q - o) * s;
        let head: Vec<Pos2> = (0..=32u8)
            .map(|i| {
                let a = f32::from(i) / 32.0 * std::f32::consts::TAU;
                sc(pos2(14.0 + 3.9 * a.cos(), 8.2 + 3.9 * a.sin()))
            })
            .collect();
        self.path(&head, 1.0);
        let mut sh = vec![pos2(5.5, 24.0)];
        cubic(&mut sh, pos2(5.5, 19.1), pos2(9.3, 15.7), pos2(14.0, 15.7));
        cubic(
            &mut sh,
            pos2(18.7, 15.7),
            pos2(22.5, 19.1),
            pos2(22.5, 24.0),
        );
        self.path(&sh.into_iter().map(sc).collect::<Vec<_>>(), 1.0);
        self.path(
            &[
                sc(pos2(10.7, 16.5)),
                sc(pos2(14.0, 20.1)),
                sc(pos2(17.3, 16.6)),
            ],
            1.0,
        );
        let tie = [
            pos2(14.0, 20.1),
            pos2(12.95, 23.0),
            pos2(14.0, 24.3),
            pos2(15.05, 23.0),
        ];
        let alpha = if self.anim { 0.82 + 0.18 * breath } else { 1.0 };
        let tie = tie.iter().map(|q| self.map(sc(*q))).collect();
        self.painter.add(Shape::convex_polygon(
            tie,
            self.color.gamma_multiply(alpha),
            Stroke::NONE,
        ));
    }

    fn agent(&self) {
        let mut h = vec![pos2(14.0, 3.6)];
        cubic(&mut h, pos2(18.6, 3.6), pos2(21.6, 6.8), pos2(21.6, 11.0));
        cubic(&mut h, pos2(21.6, 13.4), pos2(20.7, 15.3), pos2(19.5, 16.8));
        h.push(pos2(18.9, 21.2));
        cubic(&mut h, pos2(18.8, 22.1), pos2(18.1, 22.7), pos2(17.2, 22.7));
        h.push(pos2(10.8, 22.7));
        cubic(&mut h, pos2(9.9, 22.7), pos2(9.2, 22.1), pos2(9.1, 21.2));
        h.push(pos2(8.5, 16.8));
        cubic(&mut h, pos2(7.3, 15.3), pos2(6.4, 13.4), pos2(6.4, 11.0));
        cubic(&mut h, pos2(6.4, 6.8), pos2(9.4, 3.6), pos2(14.0, 3.6));
        self.path(&h, 1.0);
        self.path(&[pos2(11.2, 24.7), pos2(16.8, 24.7)], 0.45);
        let streams = [
            (10.0, [(7.5, 9.3), (11.6, 12.6)], 0.0),
            (14.0, [(6.2, 8.8), (11.4, 12.2)], 0.45),
            (18.0, [(7.5, 9.3), (11.6, 12.6)], 0.9),
        ];
        for (x, segs, delay) in streams {
            let p = phase(self.t, 1.9, delay);
            let (dy, alpha) = if self.anim {
                let a = if p < 0.18 {
                    p / 0.18
                } else if p > 0.82 {
                    (1.0 - p) / 0.18
                } else {
                    1.0
                };
                (-2.5 + 8.5 * p, a)
            } else {
                (0.0, 0.8)
            };
            for (y1, y2) in segs {
                self.path(&[pos2(x, y1 + dy), pos2(x, y2 + dy)], alpha);
            }
        }
    }
}

/// Evidence screen: all five glyphs on their `.role-ic` tiles, labelled.
#[derive(Debug)]
pub struct RoleGlyphsScreen {
    /// Motion mode; tests use [`Motion::Reduced`] for stable snapshots.
    pub motion: Motion,
}

impl Default for RoleGlyphsScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl RoleGlyphsScreen {
    /// An animated screen.
    pub fn new() -> Self {
        Self {
            motion: Motion::Animated,
        }
    }

    /// Draws the five tiles in a wrapping row.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pal = ctx.palette();
        let fallback = ui.visuals().text_color();
        let tile = pal.color("bg-4").unwrap_or(ui.visuals().faint_bg_color);
        ui.heading("Choose your role");
        ui.horizontal_wrapped(|ui| {
            for role in Role::ALL {
                let color = pal
                    .color(role.color_token())
                    .or_else(|| pal.color("accent-2"))
                    .unwrap_or(fallback);
                ui.vertical(|ui| {
                    ui.set_width(96.0);
                    egui::Frame::new()
                        .fill(tile)
                        .corner_radius(11)
                        .inner_margin(8)
                        .show(ui, |ui| role_glyph(ui, role, color, 26.0, self.motion));
                    one_line_label(ui, role.label());
                });
            }
        });
    }
}
