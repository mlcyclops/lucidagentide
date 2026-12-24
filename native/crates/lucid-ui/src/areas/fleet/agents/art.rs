// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents view's art as simple vector glyphs (`desktop/renderer/agents_rail_art.ts`).
//!
//! Deliberate: the TS draws an SVG glass brick with a detailed chibi Lucid and CSS loops (typing
//! hands, breathing, glances). Here one painter draws a rounded brick in the Agent's colors with
//! a Lucid head (headband, face window) and a body: closed eyes and folded hands when idle, open
//! eyes over a keyboard when working. Nothing moves.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};

use super::store::{AgentRecord, Theme};

/// What the Lucid is doing (`ArtState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtState {
    /// Meditating.
    Idle,
    /// Typing.
    Work,
}

/// The five palette colors (`AgentPalette`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AgentPalette {
    /// The palette's shown name.
    pub(crate) name: String,
    /// Gi.
    pub(crate) k: Color32,
    /// Gi shadow.
    pub(crate) d: Color32,
    /// Gi highlight.
    pub(crate) l: Color32,
    /// Accent.
    pub(crate) g: Color32,
    /// Accent shade.
    pub(crate) g2: Color32,
    /// The hue slider position.
    pub(crate) hue: u16,
}

/// Skin (`MASCOT_PALETTE.S`).
const SKIN: Color32 = Color32::from_rgb(0xee, 0xc3, 0x9a);
/// Outline (`MASCOT_PALETTE.k`).
const INK: Color32 = Color32::from_rgb(0x10, 0x16, 0x1d);

/// The slider hue of each preset (`THEME_HUES`).
pub(crate) fn theme_hue(t: Theme) -> u16 {
    match t {
        Theme::Lucid => 145,
        Theme::Ember => 21,
        Theme::Glacier => 191,
        Theme::Orchid => 288,
        Theme::Solar => 50,
        Theme::Stealth => 150,
    }
}

const fn rgb(v: u32) -> Color32 {
    let [_, r, g, b] = v.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

/// A mascot theme's palette (`themePalette`, colors from `MASCOT_THEMES`).
pub(crate) fn theme_palette(t: Theme) -> AgentPalette {
    let (name, gi, shade, light, accent, accent2) = match t {
        Theme::Lucid => (
            "Lucid", 0x22_3140, 0x18_232e, 0x3d_5a73, 0x41_ff8b, 0x1e_8f52,
        ),
        Theme::Ember => (
            "Ember", 0x49_2a32, 0x2c_1b28, 0x87_504b, 0xff_9354, 0xa9_4732,
        ),
        Theme::Glacier => (
            "Glacier", 0x24_465e, 0x17_2e43, 0x52_7f99, 0x75_e8ff, 0x29_87ab,
        ),
        Theme::Orchid => (
            "Orchid", 0x45_305e, 0x2a_203e, 0x79_5791, 0xec_9cff, 0x98_4faa,
        ),
        Theme::Solar => (
            "Solar", 0x4b_3d29, 0x2f_281d, 0x88_7046, 0xff_e56b, 0xaf_802d,
        ),
        Theme::Stealth => (
            "Stealth", 0x30_3b47, 0x20_2833, 0x59_6e7e, 0xbd_dbcc, 0x57_7b71,
        ),
    };
    AgentPalette {
        name: name.to_owned(),
        k: rgb(gi),
        d: rgb(shade),
        l: rgb(light),
        g: rgb(accent),
        g2: rgb(accent2),
        hue: theme_hue(t),
    }
}

/// `hsl(h s% l%)` as a color.
pub(in super::super) fn hsl(hue: u16, sat: f32, light: f32) -> Color32 {
    // The CSS formula: f(n) = l - a * max(-1, min(k - 3, 9 - k, 1)), k = (n + h / 30) mod 12.
    let amp = sat * light.min(1.0 - light);
    let chan = |n: f32| {
        let k = (n + f32::from(hue) / 30.0) % 12.0;
        let v = light - amp * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "v is in 0..=1, so the rounded byte fits"
        )]
        let byte = (v * 255.0).round() as u8;
        byte
    };
    Color32::from_rgb(chan(0.0), chan(8.0), chan(4.0))
}

/// A custom hue's palette (`huePalette`). The degree sign is kept from the TS name.
pub(crate) fn hue_palette(hue: u16) -> AgentPalette {
    let hue = hue % 360;
    AgentPalette {
        name: format!("Custom {hue}\u{b0}"),
        k: hsl(hue, 0.30, 0.21),
        d: hsl(hue, 0.30, 0.14),
        l: hsl(hue, 0.28, 0.36),
        g: hsl(hue, 1.0, 0.63),
        g2: hsl(hue, 0.64, 0.34),
        hue,
    }
}

/// The record's palette (`paletteOf`).
pub(crate) fn palette_of(a: &AgentRecord) -> AgentPalette {
    a.theme.map_or_else(|| hue_palette(a.hue), theme_palette)
}

/// Draws the Lucid head in `r` (square-ish), eyes open or closed.
fn head(p: &Painter, r: Rect, pal: &AgentPalette, st: ArtState) {
    let u = r.width() / 20.0;
    let at = |x: f32, y: f32| pos2(r.left() + x * u, r.top() + y * u);
    let skull = Rect::from_min_max(at(1.0, 0.0), at(19.0, 17.0));
    p.rect_filled(skull, CornerRadius::same(7), pal.k);
    p.rect_stroke(
        skull,
        CornerRadius::same(7),
        Stroke::new(1.0, INK),
        StrokeKind::Inside,
    );
    p.rect_filled(Rect::from_min_max(at(1.4, 5.0), at(18.6, 7.6)), 0, pal.g);
    p.rect_filled(Rect::from_min_max(at(18.2, 4.6), at(21.0, 6.6)), 1, pal.g2);
    let face = Rect::from_min_max(at(3.0, 8.4), at(17.0, 13.4));
    p.rect_filled(face, CornerRadius::same(3), SKIN);
    for cx in [7.0, 13.0] {
        if st == ArtState::Work {
            p.circle_filled(at(cx, 10.9), 1.3 * u, Color32::WHITE);
            p.circle_filled(at(cx, 11.0), 0.8 * u, INK);
        } else {
            p.line_segment(
                [at(cx - 1.6, 10.9), at(cx + 1.6, 10.9)],
                Stroke::new(1.2, INK),
            );
        }
    }
}

/// The brick and seated Lucid (`agentArt`): typing at work, meditating when idle.
pub(crate) fn agent_art(p: &Painter, r: Rect, pal: &AgentPalette, st: ArtState) {
    let brick = CornerRadius::same(7);
    p.rect_filled(r, brick, pal.k.gamma_multiply(0.45));
    p.rect_stroke(r, brick, Stroke::new(1.0, pal.l), StrokeKind::Inside);
    p.rect_filled(
        Rect::from_min_size(r.left_top() + vec2(4.0, 3.0), vec2(r.width() - 8.0, 3.0)),
        1,
        pal.l.gamma_multiply(0.6),
    );
    let s = r.height() * 0.5;
    let head_r = Rect::from_min_size(
        pos2(r.center().x - s / 2.0, r.top() + 4.0),
        vec2(s, s * 0.9),
    );
    let body = Rect::from_min_max(
        pos2(head_r.left() + s * 0.12, head_r.bottom() - 1.0),
        pos2(head_r.right() - s * 0.12, r.bottom() - 4.0),
    );
    p.rect_filled(body, CornerRadius::same(3), pal.d);
    let belt = Rect::from_min_size(pos2(body.left(), body.center().y), vec2(body.width(), 2.0));
    p.rect_filled(belt, 0, pal.g);
    if st == ArtState::Work {
        let kb = Rect::from_center_size(
            pos2(r.center().x, body.bottom() - 2.0),
            vec2(body.width() + 6.0, 4.0),
        );
        p.rect_filled(kb, 1, INK);
        for dx in [-0.25_f32, 0.25] {
            p.circle_filled(pos2(kb.center().x + dx * kb.width(), kb.top()), 1.8, SKIN);
        }
    } else {
        p.circle_filled(pos2(body.center().x, body.bottom() - 3.0), 2.2, SKIN);
    }
    head(p, head_r, pal, st);
}

/// The rail toggle's mini Lucid bust in the brand palette (`toggleArt`).
pub(crate) fn toggle_art(p: &Painter, center: Pos2, size: f32) {
    let pal = theme_palette(Theme::Lucid);
    let r = Rect::from_center_size(center, vec2(size, size));
    let shoulders = Rect::from_min_max(pos2(r.left() + 3.0, r.bottom() - 6.0), r.right_bottom());
    p.rect_filled(
        shoulders.shrink2(vec2(1.0, 0.0)),
        CornerRadius::same(3),
        pal.d,
    );
    head(
        p,
        Rect::from_min_size(r.left_top() + vec2(2.0, 0.0), vec2(size - 4.0, size - 6.0)),
        &pal,
        ArtState::Work,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_from_themes_or_clamped_hue() {
        assert_eq!(
            theme_palette(Theme::Lucid).g,
            Color32::from_rgb(0x41, 0xff, 0x8b)
        );
        assert_eq!(hue_palette(330 + 360).hue, 330);
        assert_eq!(hue_palette(200).name, "Custom 200\u{b0}");
        // hsl(200 100% 63%) is #42c0ff in CSS.
        let g = hue_palette(200).g;
        assert!(
            g.r().abs_diff(0x42) <= 1 && g.g().abs_diff(0xc0) <= 1 && g.b() == 0xff,
            "{g:?}"
        );
        let e = theme_palette(Theme::Ember);
        assert_eq!((e.k, e.g2), (rgb(0x49_2a32), rgb(0xa9_4732)));
    }
}
