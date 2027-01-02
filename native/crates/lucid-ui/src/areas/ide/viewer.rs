// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The open document and its body: line numbers beside highlighted text, editable after Edit,
//! and the `Ln, Col` / status footer (`desktop/renderer/ide_panel.ts`).

use lucid_ui_kit::widgets::clipboard_menu;
use std::fmt::{self, Write as _};
use std::sync::Arc;

use egui::{Color32, FontId, Galley, RichText, TextBuffer, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::theme::Palette;

use super::highlight::Highlighter;
use super::io::Draft;
use super::lang::{LANG_EXT, guess_language};
use super::theme::EditorTheme;

/// Font size from the Monaco options (`ide_panel.ts:253`).
const FONT_SIZE: f32 = 13.0;

/// ponytail: the whole document is re-highlighted on each keystroke, so an edited text past this
/// size is drawn plain. Keep per-line parse states if large files must stay colored.
const EDIT_HIGHLIGHT_MAX: usize = 100_000;

/// The footer's status (`setStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    ReadOnly,
    Editing,
    Modified,
    Saving,
    Saved,
    Conflict,
    Blocked,
    Failed,
    TimedOut,
    Reloaded,
    ReloadFailed,
    Sent,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read-only",
            Self::Editing => "Editing",
            Self::Modified => "Modified",
            Self::Saving => "Saving\u{2026}",
            Self::Saved => "Saved",
            Self::Conflict => "Conflict",
            Self::Blocked => "Blocked by gate",
            Self::Failed => "Save failed",
            Self::TimedOut => "Save timed out",
            Self::Reloaded => "Reloaded",
            Self::ReloadFailed => "Reload failed",
            Self::Sent => "Sent to chat",
        }
    }

    fn color(self, ui: &Ui) -> Option<Color32> {
        let l = look(ui.ctx());
        match self {
            Self::Modified => Some(l.accent_2),
            Self::Saved => Some(l.green),
            Self::Conflict | Self::Blocked | Self::Failed | Self::TimedOut | Self::ReloadFailed => {
                Some(l.red)
            }
            _ => None,
        }
    }
}

/// The disk file a document is bound to, with the hash of the text it was read or written as.
pub(super) struct Binding {
    pub(super) path: String,
    pub(super) sha: Option<String>,
}

/// The open document. The text holds code, which can carry a credential: `Debug` shows sizes.
pub(super) struct Viewer {
    title: String,
    lang: String,
    text: String,
    /// The text as last read or saved.
    base: String,
    pub(super) bound: Option<Binding>,
    /// The file used `\r\n`; the editor works on `\n` and a save puts them back.
    crlf: bool,
    editing: bool,
    dirty: bool,
    gutter: String,
    lines: usize,
    laid: Option<(EditorTheme, Arc<Galley>)>,
    cursor: (usize, usize),
    status: Status,
}

impl fmt::Debug for Viewer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Viewer")
            .field("len", &self.text.len())
            .field("bound", &self.bound.is_some())
            .field("editing", &self.editing)
            .field("dirty", &self.dirty)
            .finish_non_exhaustive()
    }
}

/// Monaco's `\n`-only model, and whether the source used `\r\n`. A leading byte order mark is
/// dropped, as `getValue` leaves it out.
fn normalize(code: &str) -> (String, bool) {
    let code = code.strip_prefix('\u{feff}').unwrap_or(code);
    if code.contains("\r\n") {
        (code.replace("\r\n", "\n"), true)
    } else {
        (code.to_owned(), false)
    }
}

/// The last path component, for either separator.
pub(super) fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl Viewer {
    pub(super) fn new() -> Self {
        Self {
            title: String::new(),
            lang: String::new(),
            text: String::new(),
            base: String::new(),
            bound: None,
            crlf: false,
            editing: false,
            dirty: false,
            gutter: String::new(),
            lines: 0,
            laid: None,
            cursor: (1, 1),
            status: Status::ReadOnly,
        }
    }

    /// Shows `code` read-only; `language` wins over the title's extension, like `openIde`.
    pub(super) fn open(&mut self, title: &str, code: &str, language: &str, bound: Option<Binding>) {
        title.clone_into(&mut self.title);
        // Electron guesses an unlabelled snippet from its title and gets the language "snippet".
        self.lang = match language {
            "" if !title.contains('.') => "plaintext".to_owned(),
            "" => guess_language(title),
            tag => guess_language(tag),
        };
        (self.text, self.crlf) = normalize(code);
        self.base.clone_from(&self.text);
        self.bound = bound;
        self.editing = false;
        self.dirty = false;
        self.text_changed();
        self.cursor = (1, 1);
        self.status = Status::ReadOnly;
    }

    /// Puts back a document with unsaved text, in Edit mode.
    pub(super) fn restore(&mut self, draft: Draft) {
        self.title = draft.title;
        self.lang = draft.lang;
        self.base = draft.base;
        self.text = draft.text;
        self.crlf = draft.crlf;
        self.bound = draft.path.map(|path| Binding {
            path,
            sha: draft.sha,
        });
        self.editing = true;
        self.text_changed();
        self.settle();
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

    pub(super) fn base(&self) -> &str {
        &self.base
    }

    pub(super) fn crlf(&self) -> bool {
        self.crlf
    }

    pub(super) fn editing(&self) -> bool {
        self.editing
    }

    pub(super) fn dirty(&self) -> bool {
        self.dirty
    }

    pub(super) fn set_status(&mut self, status: Status) {
        self.status = status;
    }

    /// The footer's resting status for the mode and the dirty flag (`refreshDirty`).
    pub(super) fn settle(&mut self) {
        self.dirty = self.text != self.base;
        self.status = if self.dirty {
            Status::Modified
        } else if self.editing {
            Status::Editing
        } else {
            Status::ReadOnly
        };
    }

    /// The Edit / View button.
    pub(super) fn toggle_editing(&mut self) {
        self.editing = !self.editing;
        self.laid = None;
        self.settle();
    }

    /// Back to View, as after a discard.
    pub(super) fn stop_editing(&mut self) {
        self.editing = false;
        self.laid = None;
        self.settle();
    }

    /// `content` as written to disk, with the file's line endings.
    pub(super) fn disk_text(&self) -> String {
        if self.crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        }
    }

    /// The file was written: `sent` (with `\n` endings) is now on disk at `path`.
    pub(super) fn saved(&mut self, sent: String, path: String, sha: Option<String>) {
        base_name(&path).clone_into(&mut self.title);
        let lang = guess_language(&self.title);
        if lang != "plaintext" && lang != self.lang {
            self.lang = lang;
            self.laid = None;
        }
        self.base = sent;
        self.bound = Some(Binding { path, sha });
        self.settle();
        self.status = Status::Saved;
    }

    /// The file was read again from disk.
    pub(super) fn reloaded(&mut self, content: &str, sha: Option<String>) {
        (self.text, self.crlf) = normalize(content);
        self.base.clone_from(&self.text);
        if let Some(b) = self.bound.as_mut() {
            b.sha = sha;
        }
        self.text_changed();
        self.settle();
        self.status = Status::Reloaded;
    }

    /// The name a first save suggests (`suggestedFilename`).
    pub(super) fn suggested_name(&self) -> String {
        if let Some(b) = &self.bound {
            return base_name(&b.path).to_owned();
        }
        let ext = LANG_EXT
            .iter()
            .find(|(l, _)| *l == self.lang)
            .map_or("txt", |(_, e)| *e);
        format!("snippet.{ext}")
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

    fn text_changed(&mut self) {
        let lines = 1 + self.text.bytes().filter(|b| *b == b'\n').count();
        if lines != self.lines {
            self.lines = lines;
            self.gutter.clear();
            for n in 1..=lines {
                if n > 1 {
                    self.gutter.push('\n');
                }
                let _ = write!(self.gutter, "{n}");
            }
        }
        self.laid = None;
    }

    /// Draws the body and footer; true when the user changed the text this frame.
    pub(super) fn show(&mut self, ui: &mut Ui, palette: &Palette, hl: &Highlighter) -> bool {
        let theme = if palette.dark {
            EditorTheme::Dark
        } else {
            EditorTheme::Light
        };
        let footer_h = ui.text_style_height(&egui::TextStyle::Small) + 12.0;
        let body_h = (ui.available_height() - footer_h).max(0.0);
        let font = FontId::monospace(FONT_SIZE);
        let Self {
            title,
            lang,
            text,
            editing,
            gutter,
            laid,
            cursor,
            ..
        } = self;
        let editing = *editing;
        let lang: &str = if editing && text.len() > EDIT_HIGHLIGHT_MAX {
            "plaintext"
        } else {
            lang
        };
        let mut layouter = |ui: &Ui, buf: &dyn TextBuffer, _wrap: f32| {
            if let Some((t, g)) = laid.as_ref()
                && *t == theme
                && g.job.text == buf.as_str()
            {
                return Arc::clone(g);
            }
            let job = hl.layout_job(lang, theme, buf.as_str(), &font);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            *laid = Some((theme, Arc::clone(&galley)));
            galley
        };
        let mut changed = false;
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
                            let mut view: &str = if editing { "" } else { text.as_str() };
                            let buf: &mut dyn TextBuffer =
                                if editing { &mut *text } else { &mut view };
                            let mut out = egui::TextEdit::multiline(buf)
                                .id_salt("ide-text")
                                .code_editor()
                                .frame(egui::Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .layouter(&mut layouter)
                                .show(ui);
                            // Read-only views have no Cut or Paste to offer.
                            if editing {
                                clipboard_menu(&mut out.response, text);
                            }
                            changed = out.response.changed();
                            ui.ctx().accesskit_node_builder(out.response.id, |node| {
                                node.set_label(title.as_str());
                            });
                            if let Some(r) = out.cursor_range {
                                *cursor = line_col(text, r.primary.index.0);
                            }
                        });
                    });
            });
        if changed {
            let galley = self.laid.take();
            self.text_changed();
            self.laid = galley;
            self.settle();
        }
        ui.horizontal(|ui| {
            let (l, c) = self.cursor;
            ui.label(
                RichText::new(format!("Ln {l}, Col {c}"))
                    .small()
                    .monospace(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut status = RichText::new(self.status.label()).small();
                if let Some(c) = self.status.color(ui) {
                    status = status.color(c);
                }
                ui.label(status);
            });
        });
        changed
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
        v.open("Snippet", "x\r\ny", "", None);
        assert_eq!(
            (v.lang(), v.fenced().as_str()),
            ("plaintext", "\n```\nx\ny\n```\n")
        );
        v.open("Snippet \u{b7} ts", "let a", "ts", None);
        assert_eq!(v.fenced(), "\n```typescript\nlet a\n```\n");
        assert_eq!(v.suggested_name(), "snippet.ts");
    }

    #[test]
    fn a_crlf_file_is_written_back_with_crlf_and_keeps_its_name() {
        let mut v = Viewer::new();
        v.open("a.rs", "\u{feff}a\r\nb\r\n", "", None);
        assert_eq!((v.text(), v.disk_text().as_str()), ("a\nb\n", "a\r\nb\r\n"));
        v.saved(v.text().to_owned(), "C:\\code\\b.py".to_owned(), None);
        assert_eq!((v.title(), v.lang(), v.dirty()), ("b.py", "python", false));
    }
}
