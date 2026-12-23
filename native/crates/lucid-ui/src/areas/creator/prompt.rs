// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Studio's one small dialog for typed input (`app.ts` `creatorPrompt`). It collects strings and
//! hands them to an engine route that validates them: the UI is never the authority on what is
//! acceptable. A field's value never appears in `Debug`.

use std::fmt;

use egui::{Id, Key, Label, Modal, Modifiers, Response, RichText, ScrollArea, TextEdit, Ui};
use lucid_ui_kit::widgets::{button, text_field_hint};

/// Width of the dialog's content.
const WIDTH: f32 = 460.0;
/// Height the dialog keeps for its title, note and buttons.
const CHROME: f32 = 230.0;

/// How a field is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    TextArea,
    /// A checkbox whose sentence is the field's placeholder; its value is `"1"` or empty.
    Check,
}

/// One field of a [`Prompt`].
pub(super) struct Field {
    name: &'static str,
    label: &'static str,
    kind: Kind,
    value: String,
    placeholder: &'static str,
}

impl Field {
    pub(super) fn new(
        name: &'static str,
        label: &'static str,
        kind: Kind,
        value: impl Into<String>,
        placeholder: &'static str,
    ) -> Self {
        Self {
            name,
            label,
            kind,
            value: value.into(),
            placeholder,
        }
    }
}

impl fmt::Debug for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Field")
            .field("name", &self.name)
            .field("len", &self.value.len())
            .finish_non_exhaustive()
    }
}

/// What the dialog did this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Open,
    Cancelled,
    Saved,
}

/// An open dialog.
#[derive(Debug)]
pub(super) struct Prompt {
    title: String,
    note: String,
    fields: Vec<Field>,
    /// Keys the widgets of this opening, so an earlier dialog's undo history stays out of it.
    seq: u64,
    focus: bool,
}

impl Prompt {
    pub(super) fn new(title: String, note: String, fields: Vec<Field>) -> Self {
        Self {
            title,
            note,
            fields,
            seq: 0,
            focus: true,
        }
    }

    /// The same dialog keyed as opening number `seq`.
    pub(super) fn keyed(self, seq: u64) -> Self {
        Self { seq, ..self }
    }

    /// The trimmed value of field `name`, empty when there is no such field.
    pub(super) fn value(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|f| f.name == name)
            .map_or("", |f| f.value.trim())
    }

    pub(super) fn show(&mut self, ui: &Ui) -> Outcome {
        let mut out = Outcome::Open;
        let height = (ui.ctx().content_rect().height() - CHROME).max(160.0);
        let id = Id::unique(("lucid-creator-prompt", self.seq));
        let r = Modal::new(id).show(ui.ctx(), |ui| {
            ui.push_id(id, |ui| {
                ui.set_width(WIDTH);
                ui.add(Label::new(RichText::new(&self.title).heading()).truncate());
                ui.add(Label::new(RichText::new(&self.note).weak()).wrap());
                ui.add_space(6.0);
                ScrollArea::vertical()
                    .max_height(height)
                    // Full height at once: a modal sizes itself from its content, so a scroll
                    // area limited to the last frame's size would grow a step a frame.
                    .min_scrolled_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        lucid_ui_kit::clip::report_clip(ui);
                        ui.spacing_mut().text_edit_width = ui.available_width() - 8.0;
                        for (i, field) in self.fields.iter_mut().enumerate() {
                            let resp = draw(ui, field);
                            if i == 0 && self.focus {
                                resp.request_focus();
                            }
                            ui.add_space(6.0);
                        }
                    });
                self.focus = false;
                ui.horizontal(|ui| {
                    if button(ui, "Cancel").clicked() {
                        out = Outcome::Cancelled;
                    }
                    if button(ui, "Save").clicked() {
                        out = Outcome::Saved;
                    }
                });
            });
        });
        // Esc or a press outside the card cancels, and Esc goes no further than this dialog.
        let esc = r.is_top_modal
            && !r.any_popup_open
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let off_card = r.backdrop_response.clicked()
            && r.backdrop_response
                .interact_pointer_pos()
                .is_some_and(|p| !r.response.rect.contains(p));
        if esc || off_card {
            out = Outcome::Cancelled;
        }
        out
    }
}

/// One labelled field; the label is also the control's accessible name.
fn draw(ui: &mut Ui, field: &mut Field) -> Response {
    ui.add(Label::new(RichText::new(field.label).strong()).truncate());
    match field.kind {
        Kind::Text => text_field_hint(ui, &mut field.value, field.label, field.placeholder),
        Kind::TextArea => {
            let resp = ui.add(
                TextEdit::multiline(&mut field.value)
                    .hint_text(field.placeholder)
                    .desired_rows(3),
            );
            ui.ctx()
                .accesskit_node_builder(resp.id, |node| node.set_label(field.label));
            resp
        }
        Kind::Check => {
            let mut on = field.value == "1";
            let resp = ui.checkbox(&mut on, field.placeholder);
            field.value = if on { "1".into() } else { String::new() };
            resp
        }
    }
}
