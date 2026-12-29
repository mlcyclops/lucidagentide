// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Single-line text fields with the right-click Cut, Copy, Paste, Select all menu
//! (`desktop/renderer/ctxmenu.ts` `installTextContextMenu`, P-SECACK.1). The selection keeping is
//! the tl187-dgx-loader `ui/textmenu.rs` pattern.

use std::ops::Range;

use egui::text::{CCursor, CCursorRange};
use egui::{
    Button, Context, FontFamily, FontId, Frame, Id, PointerButton, Response, Shape, TextEdit, Ui,
    ViewportCommand, vec2,
};

use crate::look::{Part, enabled, look};
use crate::parts::{context_menu, frame_field, menu_item};
use crate::type_scale::{INPUT, TypeStyle};

use super::ctxmenu::{CtxAction, CtxTargetState, menu_items_for, splice_text};

/// A single-line text field with the clipboard context menu. `name` is its accessible name (the
/// visible label a screen reader announces).
pub fn text_field(ui: &mut Ui, value: &mut String, name: &str) -> Response {
    field(ui, value, name, "", Kind::Plain)
}

/// [`text_field`] with `placeholder` drawn while it is empty (the HTML `placeholder`). The
/// accessible name stays `name`: a placeholder is never the label.
pub fn text_field_hint(ui: &mut Ui, value: &mut String, name: &str, placeholder: &str) -> Response {
    field(ui, value, name, placeholder, Kind::Plain)
}

/// [`secret_field`] with `placeholder` drawn while it is empty. The placeholder is not masked.
pub fn secret_field_hint(
    ui: &mut Ui,
    value: &mut String,
    name: &str,
    placeholder: &str,
) -> Response {
    field(ui, value, name, placeholder, Kind::Secret)
}

/// A password field: masked, and its menu never enables Cut or Copy.
pub fn secret_field(ui: &mut Ui, value: &mut String, name: &str) -> Response {
    field(ui, value, name, "", Kind::Secret)
}

/// The id of the text field `name` in `ui`, the same whatever is drawn before it. egui numbers a
/// field that has none by the widgets in front of it, so it loses the focus, and the keys that
/// follow, as soon as one more of them shows. Two fields of one name in one scope are told apart
/// only by the order they are drawn in, so each row of a list needs a scope of its own (`push_id`
/// with the row's key).
pub fn field_id(ui: &Ui, name: &str) -> Id {
    let id = ui.scope_id().with(("lucid-field", name));
    let pass = ui.ctx().cumulative_pass_nr();
    let nth = ui.data_mut(|d| {
        let seen = d.get_temp_mut_or_default::<(u64, u32)>(id);
        *seen = (pass, if seen.0 == pass { seen.1 + 1 } else { 1 });
        seen.1
    });
    if nth == 1 { id } else { id.with(nth) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Plain,
    /// A password: masked, no Cut or Copy.
    Secret,
}

/// One single-line field; the kit's inputs and the functions above draw through it. Its `Debug` names its kind
/// and the length of its text.
pub(crate) struct Field<'a> {
    value: &'a mut String,
    name: &'a str,
    pub(crate) placeholder: &'a str,
    pub(crate) kind: Kind,
    pub(crate) mono: bool,
    pub(crate) width: Option<f32>,
    /// Its text, when it is not the 13px of `.prov-key`.
    pub(crate) text: TypeStyle,
}

impl std::fmt::Debug for Field<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("len", &self.value.len())
            .finish_non_exhaustive()
    }
}

impl<'a> Field<'a> {
    pub(crate) fn new(value: &'a mut String, name: &'a str) -> Self {
        Self {
            value,
            name,
            placeholder: "",
            kind: Kind::Plain,
            mono: false,
            width: None,
            text: INPUT,
        }
    }

    /// egui's stock text edit.
    fn show_stock(self, ui: &mut Ui) -> Response {
        let edit = TextEdit::singleline(self.value)
            .id(field_id(ui, self.name))
            .hint_text(self.placeholder)
            .password(self.kind == Kind::Secret);
        let resp = ui.add(edit);
        finish(ui, resp, self.value, self.name, self.kind)
    }

    /// The field in `part`'s box, with `lead` px kept free before the text.
    pub(crate) fn show_boxed(self, ui: &mut Ui, part: &Part, lead: f32) -> Response {
        let l = look(ui.ctx());
        let style = if self.mono {
            self.text.mono()
        } else {
            self.text
        };
        let slot = ui.painter().add(Shape::Noop);
        let mut margin = part.margin();
        let width = self.width.unwrap_or_else(|| ui.available_width());
        let family = if self.mono {
            FontFamily::Monospace
        } else {
            FontFamily::Proportional
        };
        margin.left = margin.left.saturating_add(crate::look::px_i8(lead));
        let hint = style.job(ui.ctx(), self.placeholder, l.txt_4, f32::INFINITY);
        let edit = TextEdit::singleline(self.value)
            .id(field_id(ui, self.name))
            .frame(Frame::NONE.inner_margin(margin))
            .font(FontId::new(style.size, family))
            .text_color(part.rest.text)
            .hint_text(hint)
            .align(egui::Align2::LEFT_CENTER)
            .min_size(vec2(width, part.outer_height(style.line_px())))
            .desired_width(width - margin.sum().x)
            .password(self.kind == Kind::Secret);
        let resp = ui.add(edit);
        frame_field(ui, slot, resp.rect, &resp, part);
        finish(ui, resp, self.value, self.name, self.kind)
    }
}

/// How far a text field's text starts from its left edge, for a hint painted over an empty one.
pub fn field_inset(ui: &Ui) -> f32 {
    look(ui.ctx()).input.margin().leftf()
}

fn field(ui: &mut Ui, value: &mut String, name: &str, placeholder: &str, kind: Kind) -> Response {
    let field = Field {
        placeholder,
        kind,
        ..Field::new(value, name)
    };
    if enabled(ui.ctx()) {
        let part = &look(ui.ctx()).input;
        // egui's stock field stops at `text_edit_width`; screens laid out around it keep that.
        let width = ui.spacing().text_edit_width.min(ui.available_width());
        Field {
            width: Some(width),
            ..field
        }
        .show_boxed(ui, part, 0.0)
    } else {
        field.show_stock(ui)
    }
}

/// The accessible name, the undo rules and the clipboard menu.
fn finish(ui: &Ui, mut resp: Response, value: &mut String, name: &str, kind: Kind) -> Response {
    ui.ctx()
        .accesskit_node_builder(resp.id, |node| node.set_label(name));
    let pass = ui.ctx().cumulative_pass_nr();
    let last = ui.data_mut(|d| {
        std::mem::replace(
            d.get_temp_mut_or_default::<u64>(resp.id.with("drawn")),
            pass,
        )
    });
    // A field that was away may show another record now: Ctrl+Z must not bring the old one's
    // text into it. And a secret keeps no undo history, so it cannot bring back a wiped passphrase.
    if (kind == Kind::Secret || pass > last + 1)
        && let Some(mut state) = TextEdit::load_state(ui.ctx(), resp.id)
    {
        state.clear_undoer();
        TextEdit::store_state(ui.ctx(), resp.id, state);
    }
    if resp.enabled() && menu(&resp, value, kind) {
        resp.mark_changed();
    }
    resp
}

/// The field's selection as a non-empty char range.
fn selection(ctx: &Context, id: Id) -> Option<Range<usize>> {
    let r = TextEdit::load_state(ctx, id)?
        .cursor
        .char_range()?
        .as_sorted_char_range();
    let r = usize::from(r.start)..usize::from(r.end);
    (!r.is_empty()).then_some(r)
}

fn set_cursor(ctx: &Context, id: Id, range: CCursorRange) {
    if let Some(mut state) = TextEdit::load_state(ctx, id) {
        state.cursor.set_char_range(Some(range));
        TextEdit::store_state(ctx, id, state);
    }
}

/// egui's `TextEdit` moves the caret on any press, so a right-click would drop the selection
/// before Cut or Copy could act. Remember it while no right-click is under way and put it back
/// when the menu opens on a point inside it, as Chromium keeps it.
fn keep_selection(resp: &Response) {
    let ctx = &resp.ctx;
    let key = resp.id.with("lucid-textmenu-selection");
    if resp.secondary_clicked() {
        let saved = ctx
            .data(|d| d.get_temp::<Option<Range<usize>>>(key))
            .flatten();
        let at = TextEdit::load_state(ctx, resp.id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| usize::from(r.primary.index));
        if let (Some(r), Some(at)) = (saved, at)
            && r.start <= at
            && at <= r.end
        {
            set_cursor(
                ctx,
                resp.id,
                CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end)),
            );
        }
    } else if !ctx.input(|i| {
        i.pointer.button_down(PointerButton::Secondary)
            || i.pointer.button_released(PointerButton::Secondary)
    }) {
        let sel = selection(ctx, resp.id);
        ctx.data_mut(|d| d.insert_temp(key, sel));
    }
}

/// Attach the menu; true when it changed the text.
fn menu(resp: &Response, value: &mut String, kind: Kind) -> bool {
    keep_selection(resp);
    let ctx = resp.ctx.clone();
    let id = resp.id;
    let mut changed = false;
    let kit = enabled(&ctx);
    let mut body = |ui: &mut Ui| {
        let sel = selection(&ctx, id);
        let state = CtxTargetState {
            editable: true,
            has_selection: sel.is_some(),
            secret: kind == Kind::Secret,
        };
        let picked = menu_items_for(state).into_iter().find(|it| {
            if kit {
                return menu_item(ui, it.enabled, it.label, it.kbd).clicked();
            }
            ui.add_enabled(it.enabled, Button::new(it.label).shortcut_text(it.kbd))
                .clicked()
        });
        let Some(it) = picked else { return };
        let selected = || {
            sel.clone().map(|r| {
                value
                    .chars()
                    .skip(r.start)
                    .take(r.len())
                    .collect::<String>()
            })
        };
        match it.act {
            CtxAction::Cut => {
                if let (Some(r), Some(text)) = (sel.clone(), selected()) {
                    ctx.copy_text(text);
                    let cut = splice_text(value, r.start, r.end, "");
                    *value = cut.value;
                    set_cursor(&ctx, id, CCursorRange::one(CCursor::new(cut.caret)));
                    changed = true;
                }
            }
            CtxAction::Copy => {
                if let Some(text) = selected() {
                    ctx.copy_text(text);
                }
            }
            CtxAction::Paste => {
                // The platform answers with a paste event the focused field takes next frame, as Ctrl+V.
                ctx.memory_mut(|m| m.request_focus(id));
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            CtxAction::SelectAll => {
                ctx.memory_mut(|m| m.request_focus(id));
                set_cursor(&ctx, id, CCursorRange::select_all_str(value));
            }
        }
        ui.close();
    };
    if kit {
        context_menu(resp, body);
    } else {
        resp.context_menu(&mut body);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_text_names_kind_and_length() {
        for kind in [Kind::Plain, Kind::Secret] {
            let mut text = "sk-live-0042".to_owned();
            let mut field = Field::new(&mut text, "Key");
            field.kind = kind;
            let shown = format!("{field:?}");
            assert!(!shown.contains("0042"), "{shown}");
            assert!(shown.contains(&format!("{kind:?}")), "{shown}");
            assert!(shown.contains("len: 12"), "{shown}");
        }
    }
}
