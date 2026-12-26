// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents' colors (`desktop/renderer/agents_rail_art.ts`); `lucid_art` draws the figures.

use egui::Color32;

use super::store::{AgentRecord, Theme};
use crate::areas::lucid_art::Suit;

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

impl AgentPalette {
    /// The colors a figure is drawn in.
    pub(crate) fn suit(&self) -> Suit {
        Suit {
            k: self.k,
            d: self.d,
            l: self.l,
            g: self.g,
            g2: self.g2,
        }
    }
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
