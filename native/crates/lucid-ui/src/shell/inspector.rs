// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The inspector (`.inspector`): the narrow metrics rail it starts as, and the panel with the
//! Security and Memory tabs it opens into.

use egui::{
    CursorIcon, FontId, Frame, Id, Label, Panel, Rect, RichText, Role, ScrollArea, Sense, Stroke,
    Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;

use super::frame::{INSPECTOR_W, Inspector, Tab, Tile};
use super::paint::{self, color};
use super::sidebar::{Drag, resizer};
use super::titlebar::{Look, QUIET, icon_button};
use super::{Shell, signals, slot};
use crate::areas::{AreaCtx, AreaId};
use crate::old_window::{self, Offered, Place};

/// `.inspector.rail .metrics-rail`: `padding: 8px 6px 8px 13px`, tiles at least 48 wide, at most
/// 168 in all.
const RAIL_PAD: (f32, f32) = (13.0, 6.0);
const RAIL_W: (f32, f32) = (54.0, 168.0);
/// `.tile`: 9 + 15 + 3 + 11 + 8 and its border.
const TILE_H: f32 = 48.0;
const TILE_GAP: f32 = 7.0;
/// `.insp-tab`.
const TAB_H: f32 = 32.0;

fn number_line(ui: &Ui, t: &Tile, ink: egui::Color32) -> std::sync::Arc<egui::Galley> {
    paint::line(ui, &t.value, FontId::monospace(15.0), ink, -0.3, 120.0)
}

fn label_line(ui: &Ui, t: &Tile, ink: egui::Color32) -> std::sync::Arc<egui::Galley> {
    let text = t.label.to_uppercase();
    paint::line(ui, &text, FontId::proportional(7.5), ink, 0.4, 120.0)
}

/// `.tile`: the number over its label.
fn tile(ui: &mut Ui, p: &Palette, t: &Tile) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), TILE_H), Sense::hover());
    resp.widget_info(|| {
        WidgetInfo::labeled(Role::Label, true, format!("{}: {}", t.label, t.value))
    });
    let painter = ui.painter();
    let accent = t.alert.map(|a| color(p, a));
    if let Some(a) = accent {
        paint::shadow(painter, rect, 12, (0, 20, 7.0), a.gamma_multiply(0.65));
    }
    paint::shadow(
        painter,
        rect,
        12,
        (2, 6, 4.0),
        paint::alpha(p, "sh-rgb", 0.5),
    );
    paint::gradient(painter, rect, 12.0, color(p, "bg-3"), color(p, "bg-2"));
    let line = color(p, "line");
    let edge = match accent {
        Some(a) => paint::mix(a, 0.42, line),
        None if resp.hovered() => paint::mix(color(p, "accent-2"), 0.34, line),
        None => line,
    };
    paint::border(painter, rect, 12, edge);
    let number = number_line(ui, t, accent.unwrap_or(color(p, "txt")));
    let label = label_line(ui, t, color(p, "txt-3"));
    let middle = |w: f32| rect.center().x - w / 2.0;
    paint::put(painter, middle(number.size().x), rect.top() + 18.0, number);
    paint::put(painter, middle(label.size().x), rect.bottom() - 14.0, label);
    tooltip(resp, t.tip);
}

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
        let tiles = if open { Vec::new() } else { self.frame.tiles() };
        let width = if open {
            // Never so wide that the chat disappears in a small window.
            let room = ui.available_width() - 320.0;
            self.frame.inspector_w.min(room.max(INSPECTOR_W.1))
        } else {
            let plain = egui::Color32::PLACEHOLDER;
            let widest = tiles
                .iter()
                .map(|t| {
                    let n = number_line(ui, t, plain).size().x;
                    n.max(label_line(ui, t, plain).size().x)
                })
                // `.rail-head`: two buttons side by side.
                .fold(56.0, f32::max);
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
                    for t in tiles {
                        tile(ui, p, t);
                    }
                    let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                        .with_prefs(self.prefs.as_ref());
                    for a in self.areas.iter_mut().filter(|a| a.id() != AreaId::Fleet) {
                        a.metrics_ui(ui, &ctx);
                    }
                });
        });
    }

    fn panel(&mut self, ui: &mut Ui, p: &'static Palette, all: Rect) {
        self.tabs(ui, p, all);
        let body = Rect::from_min_max(all.min + vec2(12.0, 54.0), all.max - vec2(12.0, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt("lucid-inspector-body")
                .auto_shrink(false)
                .show(ui, |ui| {
                    lucid_ui_kit::clip::report_clip(ui);
                    let tab = self.frame.inspector.tab();
                    if old_window::offered(ui.ctx()) == Offered::Yes {
                        let (title, at) = match tab {
                            Tab::Security => ("Security", "security"),
                            Tab::Memory => ("Memory & context", "memory"),
                        };
                        if ui.button(format!("Open {title}")).clicked() {
                            self.open_old(ui.ctx(), Place::new(title, at));
                        }
                        ui.add_space(8.0);
                    }
                    let what = match tab {
                        Tab::Security => {
                            "The Security panel is not in this version yet. The gate itself works: it scans and blocks in the engine."
                        }
                        Tab::Memory => {
                            "The Memory panel is not in this version yet. The narrow rail shows its figures."
                        }
                    };
                    ui.add(Label::new(RichText::new(what).size(12.5).color(color(p, "txt-3"))).wrap());
                    ui.add_space(16.0);
                });
        });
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
