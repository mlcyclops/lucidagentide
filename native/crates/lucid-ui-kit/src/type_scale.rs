// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The type scale of `styles.css`, as named styles. Each constant names the rules it comes from;
//! `scale_matches_styles_css` checks the ones a rule defines. Area code picks a name and adjusts it
//! (`type_scale::LABEL.weight(600.0)`), never a loose size.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Color32, Context, FontFamily, FontId, Galley, Label, Response, Ui};

use crate::fonts;

/// A CSS `line-height`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of CSS line-height forms"
)]
pub enum Line {
    /// `normal`: the font's own height (what form controls get).
    Normal,
    /// A multiple of the font size.
    Times(f32),
    /// A length in px.
    Px(f32),
}

/// One text style: everything CSS `font` and its neighbours say, in CSS px.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TypeStyle {
    /// `font-size`.
    pub size: f32,
    /// `font-weight`, 100 to 900 (Inter is a variable font: 550 and 650 are real).
    pub weight: f32,
    /// `line-height`.
    pub line: Line,
    /// `letter-spacing`.
    pub spacing: f32,
    /// `var(--mono)`: tabular, slashed-zero figures.
    pub mono: bool,
    /// `font-variant-numeric: tabular-nums` on `var(--font)`.
    pub tabular: bool,
    /// `text-transform: uppercase`.
    pub upper: bool,
}

/// `body` letter spacing: `.002em` of 15px, inherited as a length by everything but form controls.
pub(crate) const BODY_SPACING: f32 = 0.03;

/// `body` line height.
pub(crate) const BODY_LINE: Line = Line::Times(1.55);

const fn text(size: f32) -> TypeStyle {
    TypeStyle {
        size,
        weight: 400.0,
        line: BODY_LINE,
        spacing: BODY_SPACING,
        mono: false,
        tabular: false,
        upper: false,
    }
}

const fn control(size: f32, weight: f32) -> TypeStyle {
    TypeStyle {
        line: Line::Normal,
        spacing: 0.0,
        ..text(size).weight(weight)
    }
}

impl TypeStyle {
    /// Body text at `size` px: weight 400, line height 1.55.
    pub const fn new(size: f32) -> Self {
        text(size)
    }

    /// The same style at `weight`.
    #[must_use]
    pub const fn weight(mut self, weight: f32) -> Self {
        self.weight = weight;
        self
    }

    /// The same style with a line height of `times` the size.
    #[must_use]
    pub const fn line(mut self, times: f32) -> Self {
        self.line = Line::Times(times);
        self
    }

    /// The same style with `px` letter spacing.
    #[must_use]
    pub const fn spacing(mut self, px: f32) -> Self {
        self.spacing = px;
        self
    }

    /// The same style in the mono font.
    #[must_use]
    pub const fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// The same style with figures of equal width.
    #[must_use]
    pub const fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }

    /// The same style inside a button or input, where the browser resets line height and letter spacing.
    #[must_use]
    pub const fn in_control(mut self) -> Self {
        self.line = Line::Normal;
        self.spacing = 0.0;
        self
    }

    /// The same style in capitals.
    #[must_use]
    pub const fn upper(mut self) -> Self {
        self.upper = true;
        self
    }

    /// The line height in px. `Normal` rounds ascent and descent on their own, as Chromium does.
    pub fn line_px(&self) -> f32 {
        match self.line {
            Line::Normal => {
                let (up, down) = if self.mono {
                    fonts::MONO_EM
                } else {
                    fonts::SANS_EM
                };
                (up * self.size).round() + (down * self.size).round()
            }
            Line::Times(n) => n * self.size,
            Line::Px(px) => px,
        }
    }

    /// The egui format for this style.
    pub fn format(&self, ctx: &Context, color: Color32) -> TextFormat {
        let family = if self.mono {
            FontFamily::Monospace
        } else if self.tabular && fonts::installed(ctx) {
            fonts::tabular_family()
        } else {
            FontFamily::Proportional
        };
        let mut format = TextFormat::simple(FontId::new(self.size, family), color);
        // Chromium sets Inter's optical size axis to the font size (`font-optical-sizing: auto`).
        format.coords = if self.mono {
            VariationCoords::new([("wght", self.weight)])
        } else {
            VariationCoords::new([("wght", self.weight), ("opsz", self.size.clamp(14.0, 32.0))])
        };
        format.extra_letter_spacing = self.spacing;
        format.line_height = Some(self.line_px());
        format
    }

    /// `text` in this style as a layout job that wraps at `max_width`.
    pub fn job(&self, ctx: &Context, text: &str, color: Color32, max_width: f32) -> LayoutJob {
        let format = self.format(ctx, color);
        let text = if self.upper {
            text.to_uppercase()
        } else {
            text.to_owned()
        };
        let mut job = LayoutJob::single_section(text, format);
        job.wrap.max_width = max_width;
        job
    }

    /// `text` on one line, cut with an ellipsis at `max_width` (AGENTS.md invariant 11).
    pub fn one_line(
        &self,
        ctx: &Context,
        text: &str,
        color: Color32,
        max_width: f32,
    ) -> Arc<Galley> {
        let mut job = self.job(ctx, text, color, max_width);
        job.wrap = TextWrapping::truncate_at_width(max_width);
        ctx.fonts_mut(|f| f.layout_job(job))
    }

    /// `text` wrapped at `max_width`.
    pub fn wrapped(
        &self,
        ctx: &Context,
        text: &str,
        color: Color32,
        max_width: f32,
    ) -> Arc<Galley> {
        let job = self.job(ctx, text, color, max_width);
        ctx.fonts_mut(|f| f.layout_job(job))
    }

    /// A label that wraps at the room left in `ui`.
    pub fn label(&self, ui: &mut Ui, text: &str, color: Color32) -> Response {
        let job = self.job(ui.ctx(), text, color, ui.available_width());
        ui.add(Label::new(job))
    }

    /// A label that stays on one line and ellipsizes; the full text shows on hover.
    pub fn line_label(&self, ui: &mut Ui, text: &str, color: Color32) -> Response {
        let job = self.job(ui.ctx(), text, color, ui.available_width());
        ui.add(Label::new(job).truncate().show_tooltip_when_elided(true))
    }
}

/// 38px and up: the one-off hero numbers (`.about-*`, `.arcade-*`).
pub const HERO: TypeStyle = text(38.0).weight(700.0);
/// 22px: `.chip .n` figures.
pub const FIGURE: TypeStyle = text(22.0).weight(700.0).line(1.1).spacing(-0.22).mono();
/// 20px: `.oauth-code` and large headings.
pub const HEADING: TypeStyle = text(20.0).weight(700.0);
/// 18px: `.provhub-head .modal-title`.
pub const TITLE_LARGE: TypeStyle = text(18.0).weight(650.0);
/// 17px: `.modal-title`.
pub const TITLE: TypeStyle = text(17.0).weight(650.0);
/// 16px: section headings in long text.
pub const SUBTITLE: TypeStyle = text(16.0).weight(600.0);
/// 15px: `body`, the transcript and the composer.
pub const BODY: TypeStyle = text(15.0);
/// 14px: `.set-title`, `.fb-title`, panel headers.
pub const PANEL_TITLE: TypeStyle = text(14.0).weight(600.0);
/// 13.5px: `.pal-item .t`, `.fb-item`, `.prov-name`.
pub const ROW_LARGE: TypeStyle = text(13.5);
/// 13px: `.sess .t`, `.cfg-opt`, inputs.
pub const ROW: TypeStyle = text(13.0);
/// 13px at 550: a session's title.
pub const ROW_TITLE: TypeStyle = text(13.0).weight(550.0);
/// 13px bold: `.toast .h`.
pub const TOAST_TITLE: TypeStyle = text(13.0).weight(700.0);
/// 12.5px: `.modal-desc`, `.ctx-it`, notes.
pub const NOTE: TypeStyle = text(12.5);
/// 12.5px: `.ctx-it`.
pub const MENU_ITEM: TypeStyle = NOTE.spacing(0.0);
/// 12px: `#tip`, `.toast .d`, tables.
pub const SMALL: TypeStyle = text(12.0);
/// 11.5px: `.sess .m`, `.statusbar`, `.set-note`.
pub const LABEL: TypeStyle = text(11.5);
/// 11px: `.chip .l`, counts and hints.
pub const CAPTION: TypeStyle = text(11.0);
/// 10.5px: `.abadge`, `.kbd`, ids.
pub const MICRO: TypeStyle = text(10.5);
/// 10px: the smallest running text.
pub const TINY: TypeStyle = text(10.0);
/// 9.5px: tags (`.bgt-tag`, `.provhub-badge`).
pub const TAG: TypeStyle = text(9.5).weight(700.0);
/// 9px: pills inside a row (`.gov-pill`).
pub const TAG_SMALL: TypeStyle = text(9.0).weight(700.0);
/// 11px, 1.4px apart, capitals: `.side-head`.
pub const OVERLINE: TypeStyle = text(11.0).spacing(1.4).upper();
/// 10.5px, 1.3px apart, capitals: `.cfg-lbl`.
pub const OVERLINE_SMALL: TypeStyle = text(10.5).spacing(1.3).upper();
/// 11.5px semibold, natural line height: `.btn-mini`, `.seg button`.
pub const BUTTON: TypeStyle = control(11.5, 600.0);
/// 12px semibold: `.perm-btn`.
pub const BUTTON_LARGE: TypeStyle = control(12.0, 600.0);
/// 12.5px semibold: `.insp-tab`.
pub const TAB: TypeStyle = control(12.5, 600.0);
/// 13px: `.prov-key`.
pub const INPUT: TypeStyle = control(13.0, 400.0);
/// 12.5px mono at 1.5: code blocks.
pub const CODE: TypeStyle = text(12.5).line(1.5).mono();
/// 11px mono: paths, `.toast .meta`.
pub const CODE_SMALL: TypeStyle = text(11.0).mono();
/// 10.5px mono: `.ctx-it .kbd`, ids.
pub const KBD: TypeStyle = text(10.5).mono();

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{Element, type_of};

    #[test]
    fn scale_matches_styles_css() {
        for (name, style, element, rules) in [
            ("BODY", BODY, Element::Text, &["body"][..]),
            ("FIGURE", FIGURE, Element::Text, &[".chip .n"]),
            ("TITLE", TITLE, Element::Text, &[".modal-title"]),
            ("PANEL_TITLE", PANEL_TITLE, Element::Text, &[".set-title"]),
            ("ROW_LARGE", ROW_LARGE, Element::Text, &[".pal-item .t"]),
            ("ROW", ROW, Element::Text, &[".cfg-opt"]),
            ("ROW_TITLE", ROW_TITLE, Element::Text, &[".sess .t"]),
            ("TOAST_TITLE", TOAST_TITLE, Element::Text, &[".toast .h"]),
            ("NOTE", NOTE, Element::Text, &[".modal-desc"]),
            ("MENU_ITEM", MENU_ITEM, Element::Control, &[".ctx-it"]),
            ("LABEL", LABEL, Element::Text, &[".sess .m"]),
            ("CODE_SMALL", CODE_SMALL, Element::Text, &[".toast .meta"]),
            ("OVERLINE", OVERLINE, Element::Text, &[".side-head"]),
            (
                "OVERLINE_SMALL",
                OVERLINE_SMALL,
                Element::Text,
                &[".cfg-lbl"],
            ),
            ("BUTTON", BUTTON, Element::Control, &[".btn-mini"]),
            ("BUTTON", BUTTON, Element::Control, &[".seg button"]),
            (
                "BUTTON_LARGE",
                BUTTON_LARGE,
                Element::Control,
                &[".perm-btn"],
            ),
            ("TAB", TAB, Element::Control, &[".insp-tab"]),
            ("INPUT", INPUT, Element::Control, &[".prov-key"]),
        ] {
            let css = type_of(element, rules);
            assert_eq!(
                TypeStyle {
                    tabular: false,
                    ..css
                },
                TypeStyle {
                    tabular: false,
                    ..style
                },
                "{name} against {rules:?}"
            );
        }
    }

    #[test]
    fn normal_line_height_rounds_like_chromium() {
        // Inter 4.1 at 11.5px: 11.14 up and 2.77 down, 11 + 3.
        assert!((BUTTON.line_px() - 14.0).abs() < f32::EPSILON);
    }
}
