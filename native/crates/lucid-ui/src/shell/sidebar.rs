// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sessions sidebar (`.sidebar`): the repository area in the frame, resizable and collapsible.

use egui::{CursorIcon, Frame, Id, Margin, Panel, Rect, Sense, Stroke, Ui, vec2};
use lucid_ui_kit::theme::Palette;

use super::frame::SIDEBAR_W;
use super::paint::{self, color};
use super::{Shell, slot};
use crate::areas::{AreaCtx, AreaId};

/// `.resizer`.
const HANDLE_W: f32 = 6.0;

/// What a [`resizer`] says: the pointer's x while it is dragged, then the release.
pub(super) enum Drag {
    To(f32),
    Done,
}

/// `.resizer`: a 6 px strip on a panel's edge.
pub(super) fn resizer(ui: &Ui, p: &Palette, edge: Rect, name: &str) -> Option<Drag> {
    let r = ui
        .interact(edge, Id::unique(name), Sense::drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_role(egui::accesskit::Role::Splitter);
        n.set_label(name);
    });
    if r.hovered() || r.dragged() {
        let share = if r.dragged() { 0.30 } else { 0.14 };
        let glow = color(p, "accent").gamma_multiply(share);
        ui.painter().rect_filled(edge, 0, glow);
    }
    if r.dragged() {
        return r.interact_pointer_pos().map(|at| Drag::To(at.x));
    }
    r.drag_stopped().then_some(Drag::Done)
}

impl Shell {
    /// `toggleSidebar()`.
    pub(super) fn toggle_sidebar(&mut self) {
        let open = !self.frame.sidebar.open;
        // His own press: the panel stays as he leaves it.
        if self.ask_side == super::AskSide::TookSidebar {
            self.ask_side = super::AskSide::Docked;
        }
        self.frame.show_sidebar(open, self.prefs.as_ref());
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui, p: &'static Palette) -> Option<Rect> {
        if !self.frame.sidebar.open {
            return None;
        }
        let bg = color(p, "bg-1");
        let shown = Panel::left("lucid-sidebar")
            .frame(Frame::NONE)
            .exact_size(self.frame.sidebar.width)
            .resizable(false)
            .show(ui, |ui| {
                let side = ui.max_rect();
                let low = paint::mix(bg, 0.92, color(p, "bg-0"));
                paint::gradient(ui.painter(), side, 0.0, bg, low);
                ui.painter().vline(
                    side.right() - 0.5,
                    side.y_range(),
                    Stroke::new(1.0, color(p, "line-soft")),
                );
                Frame::new()
                    .inner_margin(Margin {
                        left: 8,
                        right: 8,
                        top: 10,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                            .with_prefs(self.prefs.as_ref());
                        self.areas[slot(AreaId::RepoGit)].ui(ui, &ctx);
                    });
                let edge = Rect::from_min_size(
                    side.right_top() - vec2(HANDLE_W, 0.0),
                    vec2(HANDLE_W, side.height()),
                );
                match resizer(ui, p, edge, "Resize sessions panel") {
                    Some(Drag::To(x)) => {
                        let (_, min, max) = SIDEBAR_W;
                        self.frame.sidebar.width = (x - side.left()).clamp(min, max);
                        ui.ctx().request_repaint();
                    }
                    Some(Drag::Done) => self.frame.keep_widths(self.prefs.as_ref()),
                    None => {}
                }
            });
        Some(shown.response.rect)
    }
}
