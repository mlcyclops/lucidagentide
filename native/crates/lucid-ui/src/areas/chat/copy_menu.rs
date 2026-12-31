// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The right-click Copy menu of the conversation (`desktop/renderer/ctxmenu.ts`, P-COPY.1): the
//! selected text, the code block under the pointer, the whole answer.
//!
//! egui drops a text selection on any press, the right one included, and tells what is selected only
//! as it settles. So while text is selected a right press on the conversation is kept from egui, and
//! "Copy" takes what egui last settled.

use egui::plugin::Plugin;
use egui::text_selection::LabelSelectionState;
use egui::{
    Context, Event, FullOutput, Id, LayerId, OutputCommand, PointerButton, Popup, Pos2, RawInput,
    Rect, Ui,
};
use lucid_ui_kit::markdown::prose::hovered_code;
use lucid_ui_kit::widgets::ctxmenu::{
    CtxItem, ReadonlyAct, ReadonlyCtxState, readonly_menu_items_for,
};
use lucid_ui_kit::widgets::menu_at;

/// What one right click offers.
#[derive(Debug)]
struct Menu {
    at: Pos2,
    selection: Option<String>,
    code: Option<String>,
    answer: Option<String>,
}

impl Menu {
    fn items(&self) -> Vec<CtxItem<ReadonlyAct>> {
        readonly_menu_items_for(ReadonlyCtxState {
            in_code: self.code.is_some(),
            has_selection: self.selection.is_some(),
            in_message: self.answer.is_some(),
        })
    }
}

/// The conversation's selection and menu, kept with the egui context.
#[derive(Debug, Default)]
struct Thread {
    /// Where the conversation was drawn, in the last pass.
    place: Option<(LayerId, Rect)>,
    /// It was drawn in this pass.
    drawn: bool,
    /// A drag or a multi-click selected text, and no press since has dropped it.
    highlighted: bool,
    /// The selected text, as egui last settled it.
    selected: String,
    /// A right press was kept from egui; its release is the click.
    held: bool,
    /// Where such a click landed, until the conversation is drawn.
    clicked: Option<Pos2>,
    /// The open menu.
    open: Option<Menu>,
    /// Menus opened so far. Each has an id of its own, so the click that opens one does not close it
    /// as the click outside the one before.
    opened: u64,
}

/// Whether the text field with the focus has text selected. A field keeps its focus through a drag on the thread,
/// so the focus alone does not say whose selection settled.
fn field_has_selection(ctx: &Context) -> bool {
    ctx.memory(egui::Memory::focused)
        .and_then(|id| egui::text_edit::TextEditState::load(ctx, id))
        .and_then(|state| state.cursor.char_range())
        .is_some_and(|range| range.primary != range.secondary)
}

fn selecting(ctx: &Context) -> bool {
    ctx.plugin::<LabelSelectionState>().lock().has_selection()
}

impl Thread {
    fn menu_id(&self) -> Id {
        Id::unique(("lucid-chat-copy-menu", self.opened))
    }

    /// Whether `at` is on the conversation, with nothing over it.
    fn covers(&self, ctx: &Context, at: Pos2) -> bool {
        self.place.is_some_and(|(layer, rect)| {
            rect.contains(at) && ctx.layer_id_at(at).is_none_or(|over| over == layer)
        })
    }
}

impl Plugin for Thread {
    fn debug_name(&self) -> &'static str {
        "lucid-chat-copy"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        input.events.retain(|e| {
            let &Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                ..
            } = e
            else {
                return true;
            };
            if pressed {
                self.held = self.highlighted && selecting(ctx) && self.covers(ctx, pos);
                !self.held
            } else if std::mem::take(&mut self.held) {
                self.clicked = Some(pos);
                false
            } else {
                true
            }
        });
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let area = self.place.map(|(_, rect)| rect);
        let inside = |at: Option<Pos2>| area.zip(at).is_some_and(|(r, at)| r.contains(at));
        let (dropped, made) = ui.input(|i| {
            let p = &i.pointer;
            let dragged = p.primary_down() && p.is_decidedly_dragging() && inside(p.press_origin());
            let multi = p.button_double_clicked(PointerButton::Primary)
                || p.button_triple_clicked(PointerButton::Primary);
            let extended = p.primary_pressed() && i.modifiers.shift;
            (
                p.primary_pressed() && !i.modifiers.shift,
                dragged || (inside(p.interact_pos()) && (multi || extended)),
            )
        });
        if dropped {
            self.highlighted = false;
            self.selected.clear();
        }
        self.highlighted |= made;
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        if !std::mem::take(&mut self.drawn) {
            self.place = None;
        }
        // A text field settles its selection the same way; that one is not the conversation's.
        if field_has_selection(ctx) {
            return;
        }
        for command in &output.platform_output.commands {
            if let OutputCommand::TextSelectionSettled(text) = command {
                self.selected.clone_from(text);
            }
        }
    }
}

/// Notes where the conversation is drawn (`ui` is its scrolled content) and takes this pass's right
/// click on it.
pub(super) fn right_click(ui: &Ui) -> Option<Pos2> {
    let ctx = ui.ctx();
    let thread = ctx.plugin_or_default::<Thread>();
    let mut thread = thread.lock();
    thread.place = Some((ui.layer_id(), ui.clip_rect()));
    thread.drawn = true;
    let at = thread.clicked.take().or_else(|| {
        ui.input(|i| {
            i.pointer
                .secondary_clicked()
                .then(|| i.pointer.interact_pos())
                .flatten()
        })
    });
    at.filter(|&at| thread.covers(ctx, at))
}

/// Opens the menu of `click` and draws the open one. `answer` is the whole reply the click landed on.
/// Call it after the conversation is drawn.
pub(super) fn show(ui: &Ui, click: Option<Pos2>, answer: Option<&str>) {
    let ctx = ui.ctx();
    let thread = ctx.plugin_or_default::<Thread>();
    let (menu, id) = {
        let mut thread = thread.lock();
        if let Some(at) = click {
            let selected = thread.highlighted && selecting(ctx);
            let menu = Menu {
                at,
                selection: (selected && !thread.selected.trim().is_empty())
                    .then(|| thread.selected.clone()),
                code: hovered_code(ctx),
                answer: answer.filter(|a| !a.is_empty()).map(str::to_owned),
            };
            if !menu.items().is_empty() {
                thread.opened += 1;
                Popup::open_id(ctx, thread.menu_id());
                thread.open = Some(menu);
            }
        }
        (thread.open.take(), thread.menu_id())
    };
    let Some(menu) = menu else { return };
    match menu_at(ctx, (id, ui.layer_id(), menu.at), &menu.items()) {
        Some(act) => {
            let text = match act {
                ReadonlyAct::Copy => menu.selection,
                ReadonlyAct::CopyCode => menu.code,
                ReadonlyAct::CopyMsg => menu.answer,
            };
            if let Some(text) = text {
                ctx.copy_text(text);
            }
        }
        None if Popup::is_id_open(ctx, id) => thread.lock().open = Some(menu),
        None => {}
    }
}
