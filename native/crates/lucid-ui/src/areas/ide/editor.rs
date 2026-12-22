// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The editor widget: header (title, language, Edit/View), gutter plus highlighted text, footer
//! (`Ln, Col` and status). Behavior follows `openIde`, `setReadOnly` and `refreshDirty` in
//! `desktop/renderer/ide_panel.ts:205-265`.

use std::sync::Arc;

use egui::text::CCursorRange;
use egui::{FontId, Galley, RichText, TextBuffer, Ui};

use super::highlight::{Highlighter, LineCache};
use super::lang::guess_language;
use super::theme::EditorTheme;

/// Font size and line height from the Monaco options (`ide_panel.ts:253`).
const FONT_SIZE: f32 = 13.0;

/// Footer status, the text `refreshDirty` sets (`ide_panel.ts:211`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    /// Opened, not in edit mode.
    ReadOnly,
    /// In edit mode, text equals what was opened.
    Editing,
    /// In edit mode, text differs from what was opened.
    Modified,
}

impl Status {
    /// The footer text the TypeScript shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Editing => "Editing",
            Self::Modified => "Modified",
        }
    }
}

/// One open document in the IDE panel.
#[derive(Debug)]
pub struct CodeEditor {
    title: String,
    lang: String,
    base: String,
    text: String,
    read_only: bool,
    /// Editor theme in force.
    pub theme: EditorTheme,
    cache: LineCache,
    laid: Option<(String, EditorTheme, Arc<Galley>)>,
    gutter: (usize, String),
    cursor: (usize, usize),
    last_parsed: usize,
}

impl CodeEditor {
    /// Open `code` read-only, like `openIde`. `language` wins over the title's extension.
    pub fn open(title: &str, code: &str, language: Option<&str>) -> Self {
        Self {
            title: title.to_owned(),
            lang: guess_language(language.unwrap_or(title)),
            base: code.to_owned(),
            text: code.to_owned(),
            read_only: true,
            theme: EditorTheme::default(),
            cache: LineCache::default(),
            laid: None,
            gutter: (0, String::new()),
            cursor: (1, 1),
            last_parsed: 0,
        }
    }

    /// Current text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Monaco language id in use.
    pub fn language(&self) -> &str {
        &self.lang
    }

    /// Whether edits are refused.
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    /// Switch between View and Edit, the Edit/View button (`setReadOnly(!doc.readOnly)`).
    pub fn toggle_read_only(&mut self) {
        self.read_only = !self.read_only;
    }

    /// `dirty` as `refreshDirty` computes it: never dirty while read-only.
    pub fn dirty(&self) -> bool {
        !self.read_only && self.text != self.base
    }

    /// Footer status.
    pub fn status(&self) -> Status {
        if self.dirty() {
            Status::Modified
        } else if self.read_only {
            Status::ReadOnly
        } else {
            Status::Editing
        }
    }

    /// 1-based cursor line and column. Columns count chars; Monaco counts UTF-16 units, so the
    /// two differ after an astral-plane character (emoji).
    pub fn cursor(&self) -> (usize, usize) {
        self.cursor
    }

    /// Lines the highlighter parsed during the last relayout (incremental-cache metric).
    pub fn last_parsed_lines(&self) -> usize {
        self.last_parsed
    }

    /// Draw the panel into `ui`.
    pub fn show(&mut self, ui: &mut Ui, hl: &Highlighter) {
        let bg = self.theme.background();
        let mut title_id = egui::Id::NULL;
        ui.horizontal(|ui| {
            title_id = ui.label(RichText::new(&self.title).strong()).id;
            if self.lang != "plaintext" {
                ui.label(RichText::new(self.lang.to_uppercase()).small().weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.read_only { "Edit" } else { "View" };
                if ui.button(label).clicked() {
                    self.toggle_read_only();
                }
            });
        });
        let footer_h = ui.text_style_height(&egui::TextStyle::Small) + 8.0;
        let body_h = (ui.available_height() - footer_h).max(0.0);
        let font = FontId::monospace(FONT_SIZE);

        let lines = self.text.bytes().filter(|b| *b == b'\n').count() + 1;
        if self.gutter.0 != lines {
            let mut s = String::with_capacity(lines * 6);
            for n in 1..=lines {
                if n > 1 {
                    s.push('\n');
                }
                s.push_str(&n.to_string());
            }
            self.gutter = (lines, s);
        }

        let Self {
            text,
            read_only,
            lang,
            theme,
            cache,
            laid,
            gutter,
            last_parsed,
            ..
        } = self;
        let theme = *theme;
        let mut layouter = |ui: &Ui, buf: &dyn TextBuffer, _wrap: f32| {
            let s = buf.as_str();
            if let Some((t, th, g)) = laid.as_ref()
                && t == s
                && *th == theme
            {
                return Arc::clone(g);
            }
            *last_parsed = cache.update(hl, lang, theme, s);
            let galley = ui.fonts_mut(|f| f.layout_job(cache.layout_job(&font)));
            *laid = Some((s.to_owned(), theme, Arc::clone(&galley)));
            galley
        };

        let mut range = None;
        egui::Frame::new().fill(bg).show(ui, |ui| {
            ui.set_min_height(body_h);
            egui::ScrollArea::both()
                .id_salt("ide-body")
                .max_height(body_h)
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.label(
                            RichText::new(&gutter.1)
                                .font(FontId::monospace(FONT_SIZE))
                                .color(theme.gutter_text()),
                        );
                        range = if *read_only {
                            let mut view: &str = text.as_str();
                            edit(ui, &mut view, title_id, &mut layouter)
                        } else {
                            edit(ui, text, title_id, &mut layouter)
                        };
                    });
                });
        });
        if let Some(r) = range {
            self.cursor = line_col(&self.text, r.primary.index.0);
        }

        ui.horizontal(|ui| {
            let (l, c) = self.cursor;
            ui.label(
                RichText::new(format!("Ln {l}, Col {c}"))
                    .small()
                    .monospace(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(self.status().label()).small());
            });
        });
    }
}

fn edit(
    ui: &mut Ui,
    buf: &mut dyn TextBuffer,
    title_id: egui::Id,
    layouter: &mut dyn FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<Galley>,
) -> Option<CCursorRange> {
    let out = egui::TextEdit::multiline(buf)
        .id_salt("ide-text")
        .code_editor()
        .frame(egui::Frame::NONE)
        .desired_width(f32::INFINITY)
        .lock_focus(true)
        .layouter(layouter)
        .show(ui);
    // Accessible name: the document title (Monaco exposes the editor as a labelled textbox).
    let _named = (*out.response).clone().labelled_by(title_id);
    out.cursor_range
}

/// 1-based line and column of char index `at` in `text`.
fn line_col(text: &str, at: usize) -> (usize, usize) {
    let (mut line, mut col) = (1, 1);
    for ch in text.chars().take(at) {
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}
