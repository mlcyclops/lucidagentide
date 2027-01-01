// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The hand-drawn line-icon set (`desktop/renderer/icons.ts`): 24x24, 1.6 stroke, round caps and
//! joins, `currentColor`. The glyph table is generated from the TS source by
//! `native/fixtures/lucid-ui-kit/widgets/gen.ts`.

use super::icons_table as table;

/// Glyphs that read as "do something now" (the `.ic-action` hook).
const ACTION: &[&str] = &["bolt", "spark", "refresh", "send", "plus", "download"];

/// The raw 24x24 SVG body of a glyph. Unknown names fall back to `info`, as in the original.
pub fn icon_body(name: &str) -> &'static str {
    let find = |n: &str| table::ICONS.iter().find(|(k, _)| *k == n).map(|(_, b)| *b);
    find(name).or_else(|| find("info")).unwrap_or_default()
}

/// Every glyph name, in source order.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    table::ICONS.iter().map(|(k, _)| *k)
}

/// The full `<svg>` markup of a glyph at `size` px, with an optional extra class.
pub fn icon(name: &str, size: u32, extra_class: &str) -> String {
    let hook = if ACTION.contains(&name) {
        " ic-action"
    } else {
        ""
    };
    let extra = if extra_class.is_empty() {
        String::new()
    } else {
        format!(" {extra_class}")
    };
    format!(
        "<svg class=\"ic{hook}{extra}\" viewBox=\"0 0 24 24\" width=\"{size}\" height=\"{size}\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{}</svg>",
        icon_body(name)
    )
}

/// The LUCID wordmark pi glyph used in the titlebar.
pub const PI_MARK: &str = "<svg viewBox=\"0 0 24 24\" width=\"16\" height=\"16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\"><path d=\"M5 8h14\"/><path d=\"M9 8v9\"/><path d=\"M16 8v7a2 2 0 0 0 2 2\"/></svg>";

#[cfg(test)]
mod tests {
    use super::*;

    // icons.test.ts "every literal icon("name") in the renderer names a real glyph" scans the TS
    // renderer's source; the Rust side has no callers yet, so it checks the table is complete instead.
    #[test]
    fn every_glyph_name_resolves_to_its_own_body() {
        let info = icon_body("info");
        assert!(
            icon_names()
                .filter(|n| *n != "info")
                .all(|n| icon_body(n) != info)
        );
    }

    #[test]
    fn role_kg_packs_memory_and_provider_do_not_share_the_info_glyph() {
        for n in ["package", "layers", "plug"] {
            assert_ne!(icon(n, 18, ""), icon("info", 18, ""));
        }
    }

    #[test]
    fn an_unknown_name_falls_back_to_info() {
        assert_eq!(icon_body("no-such-glyph"), icon_body("info"));
    }
}
