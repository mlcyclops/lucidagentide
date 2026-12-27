// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two editor themes. `ide_panel.ts:22-31` registers exactly two Monaco themes
//! (`lucid-dark` on `vs-dark`, `lucid-light` on `vs`) and `theme.ts` folds the seven app themes
//! onto them; this keeps the same two.
//!
//! Token colors are Monaco's `vs-dark` / `vs` palette, mapped onto Sublime-syntax scopes. Monaco's
//! Monarch grammars leave plain identifiers, function names and parameters uncolored, so this
//! does too.

use std::str::FromStr;

use egui::Color32;
use syntect::highlighting::{
    Color, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings,
};

/// Editor theme, the port of Monaco's `lucid-dark` / `lucid-light`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum EditorTheme {
    /// `lucid-dark`: background `#0b0e14` (`--bg-editor`).
    #[default]
    Dark,
    /// `lucid-light`: background `#ffffff`.
    Light,
}

/// Sublime-syntax scope selectors in palette order.
const SCOPES: [&str; 8] = [
    "comment, punctuation.definition.comment",
    "string, markup.inline.raw, markup.raw",
    "constant.numeric",
    "keyword, storage, constant.language, markup.heading, punctuation.definition.heading",
    "keyword.operator",
    "entity.name.type, entity.name.class, support.type, entity.other.inherited-class",
    "support.type.property-name, meta.mapping.key string",
    "markup.bold, markup.italic",
];

/// `vs-dark` colors for [`SCOPES`], then the default foreground.
const DARK: [u32; 9] = [
    0x6A_99_55, 0xCE_91_78, 0xB5_CE_A8, 0x56_9C_D6, 0xD4_D4_D4, 0x4E_C9_B0, 0x9C_DC_FE, 0xD7_BA_7D,
    0xD4_D4_D4,
];
/// `vs` colors for [`SCOPES`], then the default foreground.
const LIGHT: [u32; 9] = [
    0x00_80_00, 0xA3_15_15, 0x09_86_58, 0x00_00_FF, 0x00_00_00, 0x26_7F_99, 0x04_51_A5, 0x80_00_00,
    0x00_00_00,
];

fn rgb(c: u32) -> Color {
    let [_, r, g, b] = c.to_be_bytes();
    Color { r, g, b, a: 0xFF }
}

impl EditorTheme {
    /// Editor and gutter background (`editor.background`, `editorGutter.background`).
    pub(super) fn background(self) -> Color32 {
        match self {
            Self::Dark => Color32::from_rgb(0x0b, 0x0e, 0x14),
            Self::Light => Color32::WHITE,
        }
    }

    /// Line-number color, Monaco's `vs-dark` / `vs` defaults.
    pub(super) fn gutter_text(self) -> Color32 {
        match self {
            Self::Dark => Color32::from_rgb(0x85, 0x85, 0x85),
            Self::Light => Color32::from_rgb(0x23, 0x78, 0x93),
        }
    }

    /// The syntect theme with Monaco's token palette.
    pub(super) fn syntect_theme(self) -> Theme {
        let palette = match self {
            Self::Dark => DARK,
            Self::Light => LIGHT,
        };
        let scopes = SCOPES
            .iter()
            .zip(palette)
            .map(|(sel, c)| ThemeItem {
                scope: ScopeSelectors::from_str(sel).expect("selectors above are valid"),
                style: StyleModifier {
                    foreground: Some(rgb(c)),
                    ..StyleModifier::default()
                },
            })
            .collect();
        Theme {
            settings: ThemeSettings {
                foreground: Some(rgb(palette[8])),
                ..ThemeSettings::default()
            },
            scopes,
            ..Theme::default()
        }
    }
}
