// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The bundled fonts: Inter for `--font` and Cascadia Mono for `--mono` (`fonts/README.md` says why).
//! egui's own fonts stay behind them for the symbols neither has.

use std::sync::Arc;

use egui::{Context, FontData, FontDefinitions, FontFamily, Id};

/// Inter's ascent and descent, in em (`hhea`).
pub(crate) const SANS_EM: (f32, f32) = (1984.0 / 2048.0, 494.0 / 2048.0);
/// Cascadia Mono's ascent and descent, in em (`hhea`).
pub(crate) const MONO_EM: (f32, f32) = (1900.0 / 2048.0, 480.0 / 2048.0);

const INTER: &str = "Inter";
const INTER_TABULAR: &str = "Lucid Tabular Figures";
const CASCADIA: &str = "Cascadia Mono";
const CASCADIA_ZERO: &str = "Lucid Mono Zero";

/// Inter with figures of equal width (`font-variant-numeric: tabular-nums`). Bound by [`install`].
pub(crate) fn tabular_family() -> FontFamily {
    FontFamily::Name("lucid-tabular".into())
}

/// The kit's font set: egui's defaults with Inter and Cascadia Mono in front.
///
/// egui cannot switch OpenType features on, so the two figure sets CSS asks for by feature (`tnum`
/// on Inter, `zero` on the mono font) are small faces that hold only those glyphs and come first.
pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    for (name, bytes) in [
        (INTER, &include_bytes!("../fonts/InterVariable.ttf")[..]),
        (
            INTER_TABULAR,
            &include_bytes!("../fonts/LucidTabularFigures.ttf")[..],
        ),
        (CASCADIA, &include_bytes!("../fonts/CascadiaMono.ttf")[..]),
        (
            CASCADIA_ZERO,
            &include_bytes!("../fonts/LucidMonoZero.ttf")[..],
        ),
    ] {
        defs.font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    let own = |s: &[&str]| s.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let sans = defs.families.entry(FontFamily::Proportional).or_default();
    sans.splice(0..0, own(&[INTER]));
    let mut tabular = own(&[INTER_TABULAR]);
    tabular.extend(sans.iter().cloned());
    defs.families
        .entry(FontFamily::Monospace)
        .or_default()
        .splice(0..0, own(&[CASCADIA_ZERO, CASCADIA, INTER]));
    defs.families.insert(tabular_family(), tabular);
    defs
}

fn installed_id() -> Id {
    Id::unique("lucid-ui-kit-fonts")
}

/// Whether [`install`] ran and the fonts are live (they load at the start of the next pass).
pub fn installed(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(installed_id()))
        .is_some_and(|pass| ctx.cumulative_pass_nr() > pass)
}

/// Installs the kit's fonts in `ctx`. Calling it again does nothing.
pub fn install(ctx: &Context) {
    if ctx.data(|d| d.get_temp::<u64>(installed_id())).is_some() {
        return;
    }
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(installed_id(), pass));
    ctx.set_fonts(definitions());
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(name: &str) -> Arc<FontData> {
        Arc::clone(&definitions().font_data[name])
    }

    #[test]
    fn the_variable_axes_cover_the_weights_styles_css_uses() {
        for (name, tag, lo, hi) in [
            (INTER, "wght", 400.0, 800.0),
            (INTER, "opsz", 14.0, 32.0),
            (CASCADIA, "wght", 400.0, 700.0),
            (INTER_TABULAR, "wght", 400.0, 800.0),
            (CASCADIA_ZERO, "wght", 400.0, 700.0),
        ] {
            let axes = face(name).variation_axes();
            let axis = axes
                .iter()
                .find(|a| a.tag.to_string() == tag)
                .unwrap_or_else(|| panic!("{name} has no {tag} axis"));
            assert!(
                axis.range.min <= lo && axis.range.max >= hi,
                "{name} {tag}: {:?}",
                axis.range
            );
        }
    }

    #[test]
    fn egui_symbols_stay_behind_the_kit_fonts() {
        let defs = definitions();
        let own = FontDefinitions::default();
        for (family, names) in &own.families {
            assert!(defs.families[family].ends_with(names), "{family:?}");
        }
    }
}
