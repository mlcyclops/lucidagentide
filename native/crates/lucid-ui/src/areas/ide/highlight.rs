// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! syntect highlighting with an incremental per-line cache.
//!
//! Monaco tokenizes lazily per line and re-tokenizes only from the edited line onward. This does
//! the same: each cached line keeps the parser state at its start and end, an edit re-highlights
//! from the first changed line and stops as soon as an unchanged line starts in the same state
//! it had before, so a keystroke in a 20,000-line file costs one or a few lines of parsing.

use std::ops::Range;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};
use syntect::highlighting::{
    HighlightIterator, HighlightState, Highlighter as SynHighlighter, Style, Theme,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use super::lang::LANG_EXT;
use super::theme::EditorTheme;

/// The loaded grammars and themes. Load once per app; loading takes tens of milliseconds.
#[derive(Debug)]
pub struct Highlighter {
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
    pub fn new() -> Self {
        Self {
            syntaxes: two_face::syntax::extra_newlines(),
            themes: [
                EditorTheme::Dark.syntect_theme(),
                EditorTheme::Light.syntect_theme(),
            ],
        }
    }

    /// The grammar for a Monaco language id, or plain text when none matches.
    pub(super) fn syntax_for(&self, lang: &str) -> &SyntaxReference {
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

    /// Name of the grammar used for `lang` (for tests and the report).
    pub fn syntax_name(&self, lang: &str) -> &str {
        &self.syntax_for(lang).name
    }

    fn theme(&self, theme: EditorTheme) -> &Theme {
        match theme {
            EditorTheme::Dark => &self.themes[0],
            EditorTheme::Light => &self.themes[1],
        }
    }
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    start: (ParseState, HighlightState),
    end: (ParseState, HighlightState),
    spans: Vec<(Range<usize>, Style)>,
}

/// Highlighted lines of one document, kept in step with its text by [`LineCache::update`].
#[derive(Debug, Default)]
pub(super) struct LineCache {
    key: Option<(String, EditorTheme)>,
    lines: Vec<Line>,
}

impl LineCache {
    /// Bring the cache in line with `text`. Returns how many lines were parsed.
    pub(super) fn update(
        &mut self,
        hl: &Highlighter,
        lang: &str,
        theme: EditorTheme,
        text: &str,
    ) -> usize {
        let key = (lang.to_owned(), theme);
        if self.key.as_ref() != Some(&key) {
            self.lines.clear();
            self.key = Some(key);
        }
        let syntax = hl.syntax_for(lang);
        let syn_hl = SynHighlighter::new(hl.theme(theme));
        let new: Vec<&str> = LinesWithEndings::from(text).collect();

        let mut old = std::mem::take(&mut self.lines);
        let prefix = old
            .iter()
            .zip(&new)
            .take_while(|(o, n)| o.text == **n)
            .count();
        let room = old.len().min(new.len()) - prefix;
        let suffix = (1..=room)
            .take_while(|k| old[old.len() - k].text == new[new.len() - k])
            .count();
        let mut tail = old.split_off(old.len() - suffix);
        old.truncate(prefix);
        let tail_start = new.len() - suffix;

        let mut state = old.last().map_or_else(
            || {
                (
                    ParseState::new(syntax),
                    HighlightState::new(&syn_hl, ScopeStack::new()),
                )
            },
            |l| l.end.clone(),
        );
        let mut out = old;
        let mut parsed = 0;
        for (idx, line) in new.iter().enumerate().skip(prefix) {
            if idx >= tail_start {
                let t = idx - tail_start;
                if tail[t].start == state {
                    out.extend(tail.drain(t..));
                    break;
                }
            }
            let start = state.clone();
            let spans = highlight_line(&mut state, &syn_hl, &hl.syntaxes, line);
            parsed += 1;
            out.push(Line {
                text: (*line).to_owned(),
                start,
                end: state.clone(),
                spans,
            });
        }
        self.lines = out;
        parsed
    }

    /// Build the egui layout job for the cached text: one section per highlighted span, no wrap.
    pub(super) fn layout_job(&self, font: &FontId) -> LayoutJob {
        let mut job = LayoutJob::default();
        for line in &self.lines {
            for (range, style) in &line.spans {
                let c = style.foreground;
                job.append(
                    &line.text[range.clone()],
                    0.0,
                    TextFormat::simple(font.clone(), Color32::from_rgb(c.r, c.g, c.b)),
                );
            }
        }
        job.wrap.max_width = f32::INFINITY;
        job
    }

    /// Foreground color of the first span covering `needle` on line `line` (0-based), for tests.
    #[cfg(test)]
    pub(super) fn color_of(&self, line: usize, needle: &str) -> Option<Color32> {
        let l = self.lines.get(line)?;
        let at = l.text.find(needle)?;
        l.spans
            .iter()
            .find(|(r, _)| r.contains(&at))
            .map(|(_, s)| Color32::from_rgb(s.foreground.r, s.foreground.g, s.foreground.b))
    }
}

/// Highlight one line, advancing `state`. A grammar error leaves the line in one plain span:
/// coloring is cosmetic, so a bad regex in a grammar must never hide text.
fn highlight_line(
    state: &mut (ParseState, HighlightState),
    syn_hl: &SynHighlighter<'_>,
    syntaxes: &SyntaxSet,
    line: &str,
) -> Vec<(Range<usize>, Style)> {
    let Ok(ops) = state.0.parse_line(line, syntaxes) else {
        return vec![(0..line.len(), syn_hl.get_default())];
    };
    let mut at = 0;
    HighlightIterator::new(&mut state.1, &ops, line, syn_hl)
        .map(|(style, piece)| {
            let r = at..at + piece.len();
            at = r.end;
            (r, style)
        })
        .collect()
}
