// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The inspector (`.inspector`): the narrow metrics rail it starts as, and the panel with the
//! Security and Memory tabs it opens into.

use egui::{
    CursorIcon, FontId, Frame, Id, Label, Panel, Rect, RichText, Role, ScrollArea, Sense, Stroke,
    Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;

use super::frame::{INSPECTOR_W, Inspector, Tab};
use super::paint::{self, color};
use super::sidebar::{Drag, resizer};
use super::titlebar::{Look, QUIET, icon_button};
use super::{Shell, places, signals, slot};
use crate::areas::inspector::{Do, Panels, Shown, Tile, widest};
use crate::areas::{AreaCtx, AreaId};

/// `.inspector.rail .metrics-rail`: `padding: 8px 6px 8px 13px`, tiles at least 48 wide, at most
/// 168 in all.
const RAIL_PAD: (f32, f32) = (13.0, 6.0);
const RAIL_W: (f32, f32) = (54.0, 168.0);
/// `.metrics-rail` `gap`.
const TILE_GAP: f32 = 7.0;
/// `.insp-tab`.
const TAB_H: f32 = 32.0;

impl Shell {
    /// Opens the inspector on `tab`, or folds it when that tab is open. A side panel in its
    /// place closes, as `closeDockedViews` does.
    pub(super) fn inspect(&mut self, tab: Tab) {
        let open = Inspector::Open(tab);
        let covered = self.nav != super::Nav::default();
        self.nav = self.nav.to_chat();
        self.frame.inspector = if self.frame.inspector == open && !covered {
            Inspector::Rail(tab)
        } else {
            open
        };
    }

    /// Draws the inspector at the right edge of `ui`.
    pub(super) fn inspector(&mut self, ui: &mut Ui, p: &'static Palette) -> Rect {
        let open = matches!(self.frame.inspector, Inspector::Open(_));
        let tiles = if open {
            Vec::new()
        } else {
            let now = ui.input(|i| i.time);
            self.panels.tiles(self.frame.security_data(), now)
        };
        let width = if open {
            // Never so wide that the chat disappears in a small window.
            let room = ui.available_width() - 320.0;
            self.frame.inspector_w.min(room.max(INSPECTOR_W.1))
        } else {
            // `.rail-head`: two buttons side by side.
            let widest = widest(ui, &tiles).max(56.0);
            (widest + 14.0 + RAIL_PAD.0 + RAIL_PAD.1).clamp(RAIL_W.0, RAIL_W.1)
        };
        Panel::right("lucid-inspector")
            .frame(Frame::new().fill(color(p, "bg-1")))
            .exact_size(width.ceil())
            .resizable(false)
            .show(ui, |ui| {
                let all = ui.max_rect();
                ui.painter().vline(
                    all.left() + 0.5,
                    all.y_range(),
                    Stroke::new(1.0, color(p, "line-soft")),
                );
                if open {
                    self.panel(ui, p, all);
                } else {
                    self.metrics(ui, p, all, &tiles);
                }
            })
            .response
            .rect
    }

    /// Which of the inspector's parts are on screen.
    pub(super) fn inspector_shows(&self) -> Shown {
        let side = places::form(self.nav.main()) != places::Form::Center
            && self.nav.main() != AreaId::Chat;
        let open = |tab| !side && self.frame.inspector == Inspector::Open(tab);
        Shown {
            rail: !side && matches!(self.frame.inspector, Inspector::Rail(_)),
            memory: open(Tab::Memory),
        }
    }

    /// Carries out a press in the inspector or the status bar.
    pub(super) fn panel_act(&mut self, ui: &Ui, p: &'static Palette, act: Do) {
        let ctx =
            AreaCtx::new(p, &self.requests, self.engine.as_ref()).with_time(ui.input(|i| i.time));
        self.panels.act(act, &ctx, ui.ctx());
    }

    fn metrics(&mut self, ui: &mut Ui, p: &'static Palette, all: Rect, tiles: &[Tile]) {
        let agents = signals::agents_view(ui.ctx());
        let inner = Rect::from_min_max(
            // `.metrics-rail` has 8 px and `.rail` 10.
            all.min + vec2(RAIL_PAD.0, 18.0),
            all.max - vec2(RAIL_PAD.1, 18.0),
        );
        // The Fleet area draws the Agents toggle in the head and, when it is on, the Agents.
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                .with_prefs(self.prefs.as_ref())
                .with_time(ui.input(|i| i.time));
            self.areas[slot(AreaId::Fleet)].metrics_ui(ui, &ctx);
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            if !ui.rect_contains_pointer(all) {
                ui.multiply_opacity(0.55);
            }
            ui.spacing_mut().item_spacing.y = TILE_GAP;
            let (row, _) = ui.allocate_exact_size(vec2(inner.width(), 30.0), Sense::hover());
            let at = Rect::from_center_size(row.center() - vec2(19.0, 0.0), vec2(32.0, 30.0));
            let look = Look {
                glyph: 16.0,
                radius: 8,
                ink: ("txt-3", "accent-2"),
                fill: (Some("bg-2"), "bg-3"),
            };
            let expand = icon_button(
                ui,
                p,
                (at, at),
                "expand",
                "Expand panel",
                "Expand panel",
                look,
            );
            paint::border(ui.painter(), at, 8, color(p, "line"));
            if expand.clicked() {
                self.frame.inspector = Inspector::Open(self.frame.inspector.tab());
            }
            if agents {
                return;
            }
            ScrollArea::vertical()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink(false)
                .show(ui, |ui| {
                    lucid_ui_kit::clip::report_clip(ui);
                    let act = Panels::tiles_ui(ui, p, tiles);
                    let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                        .with_prefs(self.prefs.as_ref())
                        .with_time(ui.input(|i| i.time));
                    for a in self.areas.iter_mut().filter(|a| a.id() != AreaId::Fleet) {
                        a.metrics_ui(ui, &ctx);
                    }
                    if let Some(act) = act {
                        self.panels.act(act, &ctx, ui.ctx());
                    }
                });
        });
    }

    fn panel(&mut self, ui: &mut Ui, p: &'static Palette, all: Rect) {
        self.tabs(ui, p, all);
        let body = Rect::from_min_max(all.min + vec2(12.0, 54.0), all.max - vec2(12.0, 0.0));
        let tab = self.frame.inspector.tab();
        let (model, _) = self.frame.model_id();
        let mut acts = Vec::new();
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            // One scroll position per tab, kept across repaints.
            ScrollArea::vertical()
                .id_salt(("lucid-inspector-body", tab == Tab::Memory))
                .auto_shrink(false)
                .show(ui, |ui| {
                    lucid_ui_kit::clip::report_clip(ui);
                    match tab {
                        Tab::Security => {
                            let what = "The Security panel is not in this version yet. The gate itself works: it scans and blocks in the engine.";
                            ui.add(Label::new(RichText::new(what).size(12.5).color(color(p, "txt-3"))).wrap());
                        }
                        Tab::Memory => acts = self.panels.tab_ui(ui, p, &model),
                    }
                    ui.add_space(16.0);
                });
        });
        for act in acts {
            self.panel_act(ui, p, act);
        }
        let edge = Rect::from_min_size(all.min, vec2(6.0, all.height()));
        match resizer(ui, p, edge, "Resize inspector") {
            Some(Drag::To(x)) => {
                let (_, min, max) = INSPECTOR_W;
                self.frame.inspector_w = (all.right() - x).clamp(min, max);
                ui.ctx().request_repaint();
            }
            Some(Drag::Done) => self.frame.keep_widths(self.prefs.as_ref()),
            None => {}
        }
    }

    /// `.insp-tabs`: `padding: 11px 11px 7px; gap: 3px`, and the collapse button.
    fn tabs(&mut self, ui: &Ui, p: &Palette, all: Rect) {
        let row = Rect::from_min_size(all.min + vec2(11.0, 11.0), vec2(all.width() - 22.0, TAB_H));
        let fold =
            Rect::from_center_size(pos2(row.right() - 14.0, row.center().y), vec2(28.0, 28.0));
        let w = (fold.left() - row.left() - 9.0) / 2.0;
        for (i, (tab, icon, name, tint)) in [
            (Tab::Security, "shield", "Security", "accent-2"),
            (Tab::Memory, "layers", "Memory", "cyan"),
        ]
        .into_iter()
        .enumerate()
        {
            let left = row.left() + if i == 0 { 0.0 } else { w + 6.0 };
            let rect = Rect::from_min_size(pos2(left, row.top()), vec2(w, TAB_H));
            let on = self.frame.inspector.tab() == tab;
            let r = ui.interact(rect, Id::unique(("lucid-insp-tab", name)), Sense::click());
            let label = format!("{name} tab");
            r.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &label));
            let hot = r.hovered();
            let painter = ui.painter();
            if on {
                paint::gradient(painter, rect, 9.0, color(p, "bg-3"), color(p, "bg-2"));
                paint::border(painter, rect, 9, color(p, "line"));
                // `::after`: from 24% to 76%, glowing.
                let bar = Rect::from_min_max(
                    pos2(rect.left() + w * 0.24, rect.bottom() - 1.0),
                    pos2(rect.right() - w * 0.24, rect.bottom() + 1.0),
                );
                paint::shadow(painter, bar, 1, (0, 8, 0.0), paint::alpha(p, tint, 0.6));
                painter.rect_filled(bar, 1, paint::alpha(p, tint, 0.85));
            } else if hot {
                painter.rect_filled(rect, 9, color(p, "bg-2"));
            }
            let ink = color(
                p,
                if on {
                    tint
                } else if hot {
                    "txt-2"
                } else {
                    "txt-3"
                },
            );
            let font = FontId::proportional(12.5);
            let text = paint::line(ui, name, font, ink, 0.0, w - 40.0);
            let x = rect.center().x - f32::midpoint(22.0, text.size().x);
            paint::icon(painter, pos2(x + 7.5, rect.center().y), 15.0, icon, ink);
            paint::put(painter, x + 22.0, rect.center().y, text);
            if r.has_focus() {
                paint::focus_ring(painter, p, rect, 9);
            }
            if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.frame.inspector = Inspector::Open(tab);
            }
        }
        let look = Look {
            glyph: 16.0,
            radius: 7,
            fill: (None, "bg-2"),
            ..QUIET
        };
        if icon_button(
            ui,
            p,
            (fold, fold),
            "collapse",
            "Collapse to metrics",
            "Collapse to metrics|Slide into a live quick-metrics rail",
            look,
        )
        .clicked()
        {
            self.frame.inspector = Inspector::Rail(self.frame.inspector.tab());
        }
    }
}
