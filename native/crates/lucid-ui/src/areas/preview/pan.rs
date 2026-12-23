// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pan mode (`wirePreviewPan`): a surface over the page that takes the pointer, so a drag or an
//! arrow key moves the view and nothing under it is pressed. The wheel scrolls as always.

use egui::accesskit::Role;
use egui::style::ScrollAnimation;
use egui::{CursorIcon, Key, Modifiers, Rect, Sense, Ui, Vec2, WidgetInfo, vec2};

/// Whether pan mode is on (`previewPanEnabled`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pan {
    #[default]
    Off,
    On,
    /// Escape just left it, so the Pan button takes the focus.
    Left,
}

/// How far one arrow key press moves the view.
const ARROW_STEP: f32 = 40.0;

/// Takes the arrow keys pressed since the last frame, as how far the page moves.
pub(super) fn arrows(ui: &Ui) -> Vec2 {
    ui.input_mut(|i| {
        [
            (Key::ArrowLeft, vec2(ARROW_STEP, 0.0)),
            (Key::ArrowRight, vec2(-ARROW_STEP, 0.0)),
            (Key::ArrowUp, vec2(0.0, ARROW_STEP)),
            (Key::ArrowDown, vec2(0.0, -ARROW_STEP)),
        ]
        .into_iter()
        .filter(|(key, _)| i.consume_key(Modifiers::NONE, *key))
        .fold(Vec2::ZERO, |sum, (_, step)| sum + step)
    })
}

/// Covers the visible part of the scrolled page and moves it with a drag or an arrow key. Call it
/// last inside `ScrollArea::show_viewport`, with the viewport that hands over.
pub(super) fn surface(ui: &mut Ui, viewport: Rect) {
    let id = ui.scope_id().with("lucid-preview-pan");
    let response = ui.interact(ui.clip_rect(), id, Sense::drag());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Drag to pan"));
    // A positive delta moves the page right and down, so it follows the pointer.
    let mut delta = response.drag_delta();
    if !ui.ctx().text_edit_focused() {
        delta += arrows(ui);
    }
    // Stopped at each edge, so the way back has no dead zone.
    let end = (ui.min_rect().size() - viewport.size()).max(Vec2::ZERO);
    let from = viewport.min.to_vec2();
    let delta = from - (from - delta).clamp(Vec2::ZERO, end);
    if delta != Vec2::ZERO {
        ui.scroll_with_delta_animation(delta, ScrollAnimation::none());
    }
    let cursor = if response.dragged() {
        CursorIcon::Grabbing
    } else {
        CursorIcon::Grab
    };
    response.on_hover_cursor(cursor);
}
