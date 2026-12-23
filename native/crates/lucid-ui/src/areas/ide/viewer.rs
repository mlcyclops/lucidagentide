// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The panel body: line numbers beside read-only highlighted text, and the `Ln, Col` footer
//! (`openIde` in `desktop/renderer/ide_panel.ts:235-265`).

use std::fmt::Write as _;
use std::sync::Arc;

use egui::{FontId, Galley, RichText, TextBuffer, Ui};
use lucid_ui_kit::theme::Palette;

use super::highlight::Highlighter;
use super::lang::guess_language;
use super::theme::EditorTheme;

/// Font size from the Monaco options (`ide_panel.ts:253`).
const FONT_SIZE: f32 = 13.0;

/// The open snippet. Loading the grammars takes tens of milliseconds, so one is made on the first
/// open and reused.
#[derive(Debug)]
pub(super) struct Viewer {
    hl: Highlighter,
    title: String,
    lang: String,
    text: String,
    gutter: String,
    laid: Option<(EditorTheme, Arc<Galley>)>,
    cursor: (usize, usize),
    status: &'static str,
}

impl Viewer {
    pub(super) fn new() -> Self {
        Self {
            hl: Highlighter::new(),
            title: String::new(),
            lang: String::new(),
            text: String::new(),
            gutter: String::new(),
            laid: None,
            cursor: (1, 1),
            status: "",
        }
    }

    /// Shows `code`; `language` wins over the title's extension, like `openIde`.
    pub(super) fn open(&mut self, title: &str, code: &str, language: &str) {
        title.clone_into(&mut self.title);
        // Electron guesses an unlabelled snippet from its title and gets the language "snippet".
        self.lang = match language {
            "" if !title.contains('.') => "plaintext".to_owned(),
            "" => guess_language(title),
            tag => guess_language(tag),
        };
        // Monaco normalizes line endings; a kept `\r` would draw as a glyph.
        self.text = code.replace("\r\n", "\n");
        self.gutter.clear();
        for n in 1..=self.text.split('\n').count() {
            if n > 1 {
                self.gutter.push('\n');
            }
            let _ = write!(self.gutter, "{n}");
        }
        self.laid = None;
        self.cursor = (1, 1);
        self.status = "Read-only";
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }

    pub(super) fn lang(&self) -> &str {
        &self.lang
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn set_status(&mut self, status: &'static str) {
        self.status = status;
    }

    /// The fenced block `sendToChat` hands the composer (`ide_panel.ts:336-337`).
    pub(super) fn fenced(&self) -> String {
        let fence = if self.lang == "plaintext" {
            ""
        } else {
            &self.lang
        };
        format!("\n```{fence}\n{}\n```\n", self.text)
    }

    pub(super) fn show(&mut self, ui: &mut Ui, palette: &Palette) {
        let theme = if palette.dark {
            EditorTheme::Dark
        } else {
            EditorTheme::Light
        };
        let footer_h = ui.text_style_height(&egui::TextStyle::Small) + 12.0;
        let body_h = (ui.available_height() - footer_h).max(0.0);
        let font = FontId::monospace(FONT_SIZE);
        let Self {
            hl,
            title,
            lang,
            text,
            gutter,
            laid,
            cursor,
            status,
        } = self;
        let mut layouter = |ui: &Ui, buf: &dyn TextBuffer, _wrap: f32| {
            if let Some((t, g)) = laid.as_ref()
                && *t == theme
            {
                return Arc::clone(g);
            }
            let job = hl.layout_job(lang, theme, buf.as_str(), &font);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            *laid = Some((theme, Arc::clone(&galley)));
            galley
        };
        egui::Frame::new()
            .fill(theme.background())
            .inner_margin(4.0)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("ide-body")
                    .max_height(body_h - 8.0)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.label(
                                RichText::new(gutter.as_str())
                                    .font(font.clone())
                                    .color(theme.gutter_text()),
                            );
                            let mut view: &str = text.as_str();
                            let out = egui::TextEdit::multiline(&mut view)
                                .id_salt("ide-text")
                                .code_editor()
                                .frame(egui::Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .layouter(&mut layouter)
                                .show(ui);
                            ui.ctx().accesskit_node_builder(out.response.id, |node| {
                                node.set_label(title.as_str());
                            });
                            if let Some(r) = out.cursor_range {
                                *cursor = line_col(text, r.primary.index.0);
                            }
                        });
                    });
            });
        ui.horizontal(|ui| {
            let (l, c) = *cursor;
            ui.label(
                RichText::new(format!("Ln {l}, Col {c}"))
                    .small()
                    .monospace(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(*status).small());
            });
        });
    }
}

/// 1-based line and column of char index `at`. Columns count UTF-16 units, as Monaco does.
fn line_col(text: &str, at: usize) -> (usize, usize) {
    let (mut line, mut col) = (1, 1);
    for ch in text.chars().take(at) {
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += ch.len_utf16();
        }
    }
    (line, col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_counts_utf16_and_fence_follows_language() {
        assert_eq!(line_col("a\n\u{1f600}b", 4), (2, 4));
        let mut v = Viewer::new();
        v.open("Snippet", "x\r\ny", "");
        assert_eq!(
            (v.lang(), v.fenced().as_str()),
            ("plaintext", "\n```\nx\ny\n```\n")
        );
        v.open("Snippet \u{b7} ts", "let a", "ts");
        assert_eq!(v.fenced(), "\n```typescript\nlet a\n```\n");
    }
}
