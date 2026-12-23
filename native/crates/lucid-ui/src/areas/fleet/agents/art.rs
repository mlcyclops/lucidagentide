// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents view's art as simple vector glyphs (`desktop/renderer/agents_rail_art.ts`).
//!
//! Deliberate: the TS draws an SVG glass brick with a detailed chibi Lucid and CSS loops (typing
//! hands, breathing, glances). Here one painter draws a rounded brick in the Agent's colors with
//! a Lucid head (headband, face window) and a body: closed eyes and folded hands when idle, open
//! eyes over a keyboard when working. Nothing moves.

use egui::{Color32, Painter, Pos2, Rect, vec2};
use lucid_ui_kit::paint::{mix, paint_art};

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

/// The art's `.agr-lu` rules, in the Agent's colors.
fn colors(pal: &AgentPalette) -> String {
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let toward = |c: Color32, share: f32, to: Color32| hex(mix(c, share, to));
    let (k, d, l, g, g2) = (hex(pal.k), hex(pal.d), hex(pal.l), hex(pal.g), hex(pal.g2));
    let hi = toward(pal.g, 0.62, Color32::WHITE);
    let mid = toward(pal.g, 0.58, pal.k);
    let shade = toward(pal.g2, 0.70, Color32::BLACK);
    let trim = toward(pal.g, 0.55, Color32::WHITE);
    let keys = toward(pal.g, 0.22, Color32::from_rgb(0x0a, 0x0e, 0x12));
    format!(
        "<style>.agr-fK{{fill:{k}}}.agr-fD{{fill:{d}}}.agr-fG{{fill:{g}}}.agr-fg{{fill:{g2}}}\
        .agr-fS{{fill:#eec39a}}.agr-fs{{fill:#d8a377}}.agr-fW{{fill:#f4f7f5}}.agr-fB{{fill:#0a0e12}}\
        .agr-sk{{stroke:#10161d;stroke-width:.9;stroke-linejoin:round}}\
        .agr-sk2{{stroke:#10161d;stroke-width:.6}}.agr-sk3{{stroke:#10161d;stroke-width:.5}}\
        .agr-sD{{fill:none;stroke:{d};stroke-width:.9;stroke-linecap:round}}\
        .agr-sL{{fill:none;stroke:{l};stroke-width:.9;stroke-linecap:round}}.agr-sheen{{stroke-width:1.6}}\
        .agr-sB{{fill:none;stroke:#0a0e12;stroke-width:.85;stroke-linecap:round}}\
        .agr-kb-b{{fill:{keys};stroke:{g};stroke-width:.45}}.agr-kb-k{{fill:{g}}}.agr-bit{{opacity:0}}\
        .agr-bkHi{{stop-color:{hi};stop-opacity:.72}}.agr-bkMid{{stop-color:{mid};stop-opacity:.5}}\
        .agr-bkSh{{stop-color:{shade};stop-opacity:.8}}\
        .agr-bk-trim{{fill:none;stroke:{trim};stroke-opacity:.75;stroke-width:.8}}\
        .agr-glow0{{stop-color:{g};stop-opacity:.42}}.agr-glow1{{stop-color:{g};stop-opacity:0}}\
        .spw-floor{{fill:{g};opacity:.22}}</style>"
    )
}

/// `svg` with `style` as its first child.
fn styled(svg: &str, style: &str) -> String {
    let tag = svg
        .find("<svg")
        .and_then(|i| svg[i..].find('>').map(|n| i + n + 1));
    let (open, rest) = svg.split_at(tag.unwrap_or(0));
    [open, style, rest].concat()
}

/// `agentArt`: the glass brick with its Lucid, typing at work, meditating when idle. `r` is 54 by 40.
pub(crate) fn agent_art(p: &Painter, r: Rect, pal: &AgentPalette, st: ArtState) {
    let work = st == ArtState::Work;
    paint_art(p, r, (work, pal.k, pal.l, pal.g), || {
        let (svg, eyes) = if work {
            (
                include_str!("art/work.svg"),
                "<style>.agr-ec{opacity:0}</style>",
            )
        } else {
            (
                include_str!("art/idle.svg"),
                "<style>.agr-eyes{opacity:0}</style>",
            )
        };
        styled(svg, &(colors(pal) + eyes))
    });
}

/// The rail toggle's mini Lucid bust in the brand palette (`toggleArt`).
pub(crate) fn toggle_art(p: &Painter, center: Pos2, size: f32) {
    let r = Rect::from_center_size(center, vec2(size, size));
    paint_art(p, r, "agr-toggle", || {
        let hidden = "<style>.agr-tb-happy,.agr-tb-spark{opacity:0}</style>";
        styled(include_str!("art/toggle.svg"), hidden)
    });
}

/// `lucidWalkerArt`: the standing Lucid, 40 by 48, `swing` (-1 to 1) through his stride; `left` is the way
/// he is drawn, else he is mirrored.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
pub(in super::super) fn walker_art(
    p: &Painter,
    r: Rect,
    pal: &AgentPalette,
    swing: f32,
    left: bool,
) {
    // Eight steps each way: smooth at his size, and few pictures to keep.
    let step = (swing * 8.0).round();
    paint_art(p, r, ("walker", pal.k, pal.g, step.to_bits(), left), || {
        let t = step / 8.0;
        let mut svg = styled(
            include_str!("art/walker.svg"),
            &(colors(pal) + "<style>.agr-ec{opacity:0}</style>"),
        );
        for (part, turn, x, y) in [
            ("spw-legL", 16.0, 16.9, 32.0),
            ("spw-legR", -16.0, 23.1, 32.0),
            ("spw-armL", -14.0, 13.6, 23.2),
            ("spw-armR", 14.0, 26.4, 23.2),
        ] {
            let from = format!("<g class=\"{part}\"");
            let to = format!("{from} transform=\"rotate({} {x} {y})\"", turn * t);
            svg = svg.replacen(&from, &to, 1);
        }
        if !left {
            svg = svg
                .replacen(
                    "<ellipse class=\"spw-floor\"",
                    "<g transform=\"translate(40 0) scale(-1 1)\"><ellipse class=\"spw-floor\"",
                    1,
                )
                .replace("</svg>", "</g></svg>");
        }
        svg
    });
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
