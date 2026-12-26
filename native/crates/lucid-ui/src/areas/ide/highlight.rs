// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! syntect highlighting of a document (ADR-R003).

use std::sync::LazyLock;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};
use syntect::highlighting::{
    Color, HighlightIterator, HighlightState, Highlighter as SynHighlighter, Theme,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use super::lang::{LANG_EXT, guess_language};
use super::theme::EditorTheme;

/// The one highlighter of the app. Loading the grammars takes tens of milliseconds, so it is
/// made on the first use and kept.
pub(super) static SHARED: LazyLock<Highlighter> = LazyLock::new(Highlighter::new);

/// The colored job of a written file's content (`colorizeCode`): the language comes from the
/// file name `path`.
pub(crate) fn colorize(
    path: &str,
    visuals: &egui::Visuals,
    text: &str,
    font: &FontId,
) -> LayoutJob {
    let theme = if visuals.dark_mode {
        EditorTheme::Dark
    } else {
        EditorTheme::Light
    };
    SHARED.layout_job(&guess_language(path), theme, text, font)
}

/// The loaded grammars and themes. Load once per app; loading takes tens of milliseconds.
#[derive(Debug)]
pub(super) struct Highlighter {
    syntaxes: SyntaxSet,
    /// Dark, then light.
    themes: [Theme; 2],
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl Highlighter {
    /// Load the `two-face` syntax set (syntect defaults plus bat's extra grammars, which add
    /// TypeScript, TOML and others) and build the two Monaco-palette themes.
    pub(super) fn new() -> Self {
        Self {
            syntaxes: two_face::syntax::extra_newlines(),
            themes: [
                EditorTheme::Dark.syntect_theme(),
                EditorTheme::Light.syntect_theme(),
            ],
        }
    }

    /// The grammar for a Monaco language id, or plain text when none matches.
    fn syntax_for(&self, lang: &str) -> &SyntaxReference {
        let token = match lang {
            "plaintext" => return self.syntaxes.find_syntax_plain_text(),
            "diff" => "diff",
            "dockerfile" => "Dockerfile",
            "scss" => "scss",
            "less" => "less",
            other => LANG_EXT
                .iter()
                .find(|(l, _)| *l == other)
                .map_or(other, |(_, e)| *e),
        };
        self.syntaxes
            .find_syntax_by_token(token)
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text())
    }

    fn theme(&self, theme: EditorTheme) -> &Theme {
        match theme {
            EditorTheme::Dark => &self.themes[0],
            EditorTheme::Light => &self.themes[1],
        }
    }
}

impl Highlighter {
    /// Colors `text` as `lang`: one section per highlighted span, no wrap. A grammar error leaves
    /// its line plain: coloring is cosmetic, so a bad regex in a grammar must never hide text.
    pub(super) fn layout_job(
        &self,
        lang: &str,
        theme: EditorTheme,
        text: &str,
        font: &FontId,
    ) -> LayoutJob {
        let syn = SynHighlighter::new(self.theme(theme));
        let mut parse = ParseState::new(self.syntax_for(lang));
        let mut state = HighlightState::new(&syn, ScopeStack::new());
        let mut job = LayoutJob::default();
        let mut push = |piece: &str, c: Color| {
            let color = Color32::from_rgb(c.r, c.g, c.b);
            job.append(piece, 0.0, TextFormat::simple(font.clone(), color));
        };
        for line in LinesWithEndings::from(text) {
            match parse.parse_line(line, &self.syntaxes) {
                Ok(ops) => {
                    for (style, piece) in HighlightIterator::new(&mut state, &ops, line, &syn) {
                        push(piece, style.foreground);
                    }
                }
                Err(_) => push(line, syn.get_default().foreground),
            }
        }
        job.wrap.max_width = f32::INFINITY;
        job
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color_of(job: &LayoutJob, needle: &str) -> Color32 {
        let at = job.text.find(needle).expect("needle");
        job.sections
            .iter()
            .find(|s| s.byte_range.start.0 <= at && at < s.byte_range.end.0)
            .expect("section")
            .format
            .color
    }

    #[test]
    fn typescript_and_diff_are_colored_and_text_is_kept() {
        let hl = Highlighter::new();
        let font = FontId::monospace(13.0);
        let src = "const s = \"a\"; // c\n";
        let job = hl.layout_job("typescript", EditorTheme::Dark, src, &font);
        assert_eq!(job.text, src);
        assert_eq!(color_of(&job, "const"), Color32::from_rgb(0x56, 0x9c, 0xd6));
        assert_eq!(color_of(&job, "\"a\""), Color32::from_rgb(0xce, 0x91, 0x78));
        assert_eq!(color_of(&job, "// c"), Color32::from_rgb(0x6a, 0x99, 0x55));
        let light = hl.layout_job("typescript", EditorTheme::Light, src, &font);
        assert_eq!(color_of(&light, "const"), Color32::from_rgb(0, 0, 0xff));
        assert_ne!(hl.syntax_for("diff").name, "Plain Text");
    }
}
