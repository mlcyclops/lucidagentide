// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The command palette (`desktop/renderer/ui.ts` `createPalette`, P-SEARCH.1): a search field
//! over the app's actions ranked by [`rank_palette`]; arrows move, Enter opens, Escape closes,
//! Ctrl+K toggles and `/` opens it while no text field has focus.

use egui::{Button, Context, Id, Key, Modal, Modifiers, RichText, ScrollArea, TextEdit};

use super::palette_rank::{Rankable, rank_palette};

/// Width of the palette.
const WIDTH: f32 = 560.0;

/// The command palette state; call [`CommandPalette::show`] every frame.
#[derive(Debug, Default)]
pub struct CommandPalette {
    open: bool,
    query: String,
    sel: usize,
    focus: bool,
}

impl CommandPalette {
    /// Open it with an empty query and the field focused.
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            focus: true,
            ..Self::default()
        };
    }

    /// Close it.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Whether it is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Handle the open shortcuts and, while open, draw it over `items`. Returns the item the user
    /// opened (Enter or a click); the palette closes first, as in the original.
    pub fn show<'a, T: Rankable>(&mut self, ctx: &Context, items: &'a [T]) -> Option<&'a T> {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            if self.open {
                self.close();
            } else {
                self.open();
            }
        } else if !self.open
            && !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Slash))
        {
            self.open();
        }
        if !self.open {
            return None;
        }
        // Keys first: a single-line TextEdit would take Enter as "done" and drop focus.
        let (down, up, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        let mut picked = None;
        let modal = Modal::new(Id::unique("lucid-command-palette")).show(ctx, |ui| {
            ui.set_width(WIDTH);
            let field = ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("Search views, settings, sessions, agents, commands\u{2026}")
                    .desired_width(f32::INFINITY),
            );
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("Command palette search"));
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            let ranked = rank_palette(items, &self.query);
            if field.changed() {
                self.sel = 0; // Enter always takes the best match
            }
            self.sel = self.sel.min(ranked.len().saturating_sub(1));
            if down {
                self.sel = (self.sel + 1).min(ranked.len().saturating_sub(1));
            }
            if up {
                self.sel = self.sel.saturating_sub(1);
            }
            if enter {
                picked = ranked.get(self.sel).copied();
            }
            ui.separator();
            if ranked.is_empty() {
                ui.weak(format!(
                    "Nothing matches \u{201c}{}\u{201d}",
                    self.query.trim()
                ));
            }
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (i, item) in ranked.iter().enumerate() {
                    let hint = RichText::new(item.hint().unwrap_or_default()).weak();
                    let row =
                        ui.add(Button::selectable(i == self.sel, (item.title(), hint)).truncate());
                    // Only a moving pointer selects (ui.ts mousemove): a resting one must not
                    // override the keyboard.
                    if row.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        self.sel = i;
                    }
                    if row.clicked() {
                        picked = Some(*item);
                    }
                    if i == self.sel && (down || up) {
                        row.scroll_to_me(None);
                    }
                }
            });
        });
        if picked.is_some() || modal.should_close() {
            self.close();
        }
        picked
    }
}
