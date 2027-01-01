// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.aar-viewer`: one report over the window.

use egui::{
    Align, Key, Label, Layout, PointerButton, Popup, Rect, RichText, ScrollArea, Ui, UiBuilder,
    vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, IconButton};

use super::{NOTEBOOK, ReportsArea, Saving, done, file_name, warn};
use crate::areas::AreaCtx;

impl ReportsArea {
    /// Draws the viewer; true closes it.
    pub(super) fn viewer_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        // The dialog's edge: inside it a press is not on the backdrop.
        let edge = ui.max_rect().expand(12.0);
        let inner = UiBuilder::new().max_rect(ui.max_rect().shrink(14.0));
        ui.scope_builder(inner, |ui| self.viewer_body(ui, ctx, edge))
            .inner
    }

    fn viewer_body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, edge: Rect) -> bool {
        self.copy_waiting(ui, ctx);
        let Some(viewer) = self.viewer.take() else {
            return true;
        };
        let l = look(ui.ctx());
        let (mut close, mut download, mut push) = (false, false, false);
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.add(IconButton::new("close", "Close")).clicked();
                push = ui
                    .add(
                        Button::new("KG")
                            .icon("graph")
                            .tip("Push to the knowledge graph"),
                    )
                    .clicked();
                download = ui
                    .add(Button::new(".md").icon("download").tip("Download as .md"))
                    .clicked();
                if ui
                    .add(
                        Button::new("Copy")
                            .icon("copy")
                            .tip("Copy the report markdown"),
                    )
                    .clicked()
                {
                    super::copy(ui, ctx, &viewer.markdown);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let title = RichText::new(&viewer.target.title)
                        .size(14.5)
                        .strong()
                        .color(l.txt);
                    ui.add(Label::new(title).truncate());
                });
            });
        });
        ui.add(Label::new(RichText::new(&viewer.target.rel).monospace().color(l.txt_3)).truncate());
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("For a free, natural-sounding two-host podcast, the report is copied so you can paste it in:")
                    .size(11.5)
                    .color(l.txt_2),
            );
            if ui.add(Button::new("open it in NotebookLM").kind(lucid_ui_kit::parts::ButtonKind::Link)).clicked() {
                if ctx.open_external(NOTEBOOK).is_ok() {
                    ui.ctx().copy_text(viewer.markdown.clone());
                    ctx.toast(
                        done(
                            "Report copied \u{b7} NotebookLM opened",
                            "In NotebookLM, add a source (paste the report or upload the .md), then click Audio Overview to generate a podcast.",
                        )
                        .timeout(6000.0),
                    );
                } else {
                    ctx.toast(warn("Link not opened", "Only web links open here."));
                }
            }
        });
        ui.separator();
        // The graph question finds its report in `self.viewer`.
        let target = viewer.target.clone();
        self.viewer = Some(viewer);
        self.graph_choice(ui, ctx, true);
        if let Some(viewer) = &self.viewer {
            ScrollArea::vertical()
                .id_salt(("rp-view", &target.rel))
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    viewer.body.ui(ui, ctx);
                });
            if download {
                let (name, text) = (file_name(&target.title), viewer.markdown.clone());
                self.save(name, text, Saving::Markdown, ctx);
            }
        }
        if push {
            self.push_to_graph(target, ctx);
        }
        // Esc or a press on the backdrop, unless a menu is what they close.
        let outside = ui.input(|i| {
            i.pointer.button_clicked(PointerButton::Primary)
                && i.pointer.interact_pos().is_some_and(|p| !edge.contains(p))
        });
        if close
            || (!Popup::is_any_open(ui.ctx())
                && (outside || ui.input(|i| i.key_pressed(Key::Escape))))
        {
            self.viewer = None;
            self.pick = None;
            return true;
        }
        false
    }
}
