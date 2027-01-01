// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The status bar (`.statusbar`, `renderStatus`): the context ring, the network segment, the
//! usage meter, and room at the right for what is minimized.

use std::f32::consts::{FRAC_PI_2, TAU};

use egui::{
    Align, FontId, Layout, Rect, Role, Sense, Shape, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::{fmt_num, load_color, pct};
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::{Popover, tooltip};

use super::Shell;
use super::paint::{self, color};
use crate::areas::AreaCtx;
use crate::areas::settings::security::net_monitor::{NetPopAction, Probe};
use crate::areas::settings::security::net_status::OsNet;
use crate::areas::settings::security::perf_tier::Visibility;

/// `.statusbar`: 30 high, `padding: 0 14px; gap: 16px`.
pub(super) const HEIGHT: f32 = 30.0;
/// A `.seg`: 17 px of content, `padding: 2px`, the border.
const SEG_H: f32 = 23.0;

/// `.seg`: the bordered pill a segment sits in.
fn segment(ui: &Ui, p: &Palette, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, 9, color(p, "bg-2"));
    paint::border(painter, rect, 9, color(p, "line"));
}

/// `.ctx-ring`: the used share of the context window.
fn ring(ui: &Ui, p: &Palette, center: egui::Pos2, share: f64) {
    // `r="8"` and `stroke-width: 2.6` of a 22 unit box drawn 17 px wide.
    let unit = 17.0 / 22.0;
    let (r, w) = (8.0 * unit, 2.6 * unit);
    let painter = ui.painter();
    painter.circle_stroke(center, r, Stroke::new(w, color(p, "line-strong")));
    let turn = f32::from(pct(share)) / 100.0 * TAU;
    if turn > 0.0 {
        let points = (0..=48_u8)
            .map(|i| {
                let a = turn * f32::from(i) / 48.0 - FRAC_PI_2;
                center + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        let ink = color(p, load_color(share));
        painter.add(Shape::line(points, Stroke::new(w, ink)));
    }
}

impl Shell {
    pub(super) fn status(&mut self, ui: &mut Ui, p: &'static Palette, now_ms: i64) {
        let bar = ui.max_rect();
        let painter = ui.painter();
        let (top, bottom) = bar.split_top_bottom_at_y(bar.top() + bar.height() * 0.6);
        let [a, b, c] = ["sb-1", "sb-2", "sb-3"].map(|t| color(p, t));
        paint::gradient(painter, top, 0.0, a, b);
        paint::gradient(painter, bottom, 0.0, b, c);
        painter.hline(
            bar.x_range(),
            bar.top() + 0.5,
            Stroke::new(1.0, color(p, "line-soft")),
        );
        let row = UiBuilder::new()
            .max_rect(bar.shrink2(vec2(14.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(row, |ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            self.context_segment(ui, p);
            self.network_segment(ui, p);
            self.usage_segment(ui, p, now_ms);
            // `.share-dock-pill`: what is minimized, at the right end.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                for area in self.areas.iter_mut().rev() {
                    area.status_ui(ui, &ctx);
                }
            });
        });
    }

    fn context_segment(&self, ui: &mut Ui, p: &Palette) {
        let fill = self.frame.context_fill();
        let (used, of) = fill.unwrap_or((0.0, 0.0));
        let share = if of > 0.0 { used / of } else { 0.0 };
        let percent = format!("{}%", pct(share));
        let ink = color(p, "txt-2");
        let text = paint::line(ui, &percent, FontId::monospace(11.5), ink, 0.0, 60.0);
        let size = vec2(3.0 + 17.0 + 6.0 + text.size().x + 6.0, SEG_H);
        let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
        r.widget_info(|| {
            WidgetInfo::labeled(Role::Label, true, format!("Context window: {percent} used"))
        });
        segment(ui, p, rect);
        let y = rect.center().y;
        ring(ui, p, pos2(rect.left() + 11.5, y), share);
        paint::put(ui.painter(), rect.left() + 26.0, y, text);
        let live = if self.frame.context_is_live() {
            " · live this session"
        } else {
            ""
        };
        let tip = if fill.is_some() {
            format!(
                "Context window|{} / {} tokens used ({percent}){live}",
                fmt_num(used),
                fmt_num(of)
            )
        } else {
            "Context window|No session has reported its size yet.".to_owned()
        };
        tooltip(r, &tip);
    }

    fn network_segment(&mut self, ui: &mut Ui, p: &'static Palette) {
        let net = self.frame.net();
        let rect = button_segment(ui, p, |ui| net.segment_ui(ui, p, OsNet::Online));
        let mut open = net.open;
        let act = Popover::new("lucid-net-pop")
            .prefer(Side::Above)
            .show(ui.ctx(), rect, &mut open, |ui| {
                ui.set_width(320.0);
                net.popover_ui(ui, p, OsNet::Online)
            })
            .flatten();
        net.open = open;
        match act {
            Some(NetPopAction::CheckNow) => {
                let now = ui.input(|i| i.time) * 1000.0;
                let model = self.frame.model().0.to_owned();
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
                self.frame.net().poll(
                    &ctx,
                    &model,
                    now,
                    Visibility::Visible,
                    OsNet::Online,
                    Probe::Now,
                );
            }
            Some(NetPopAction::ClearHeld) => net.clear_held(),
            _ => {}
        }
    }

    /// Absent until a provider has reported.
    fn usage_segment(&mut self, ui: &mut Ui, p: &'static Palette, now_ms: i64) {
        let meter = self.frame.usage();
        if !meter.has_readings() {
            return;
        }
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "epoch ms is exact in f64"
        )]
        let now = now_ms as f64;
        let was_open = meter.open;
        let mut segment = None;
        let rect = button_segment(ui, p, |ui| {
            let r = meter.segment_ui(ui, p, now);
            segment = Some(r.id);
            r
        });
        let shown = meter.open;
        let mut open = shown;
        let refresh = Popover::new("lucid-usage-pop")
            .prefer(Side::Above)
            // `.popover { width: 366px }`.
            .width(366.0)
            .show(ui.ctx(), rect, &mut open, |ui| meter.popover_ui(ui, p, now));
        meter.open = open;
        // The keyboard goes into the card as it opens, and back to the segment when a key
        // closed it. A press elsewhere keeps the focus where it went.
        if !was_open
            && open
            && let Some(r) = &refresh
        {
            r.request_focus();
        }
        let pressed = ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
        if shown
            && !open
            && !pressed
            && let Some(id) = segment
        {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let again = refresh.is_some_and(|r| r.clicked());
        if again {
            let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
            meter.refresh(&ctx);
        }
    }
}

/// `.seg.seg-btn`: draws the pill behind what `add` puts in it, and returns the pill's place.
fn button_segment(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> egui::Response) -> Rect {
    let ground = ui.painter().add(Shape::Noop);
    let pad = 5.0;
    ui.add_space(pad);
    ui.style_mut()
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(11.5));
    ui.visuals_mut().override_text_color = Some(color(p, "txt-3"));
    let r = add(ui);
    // The pill reaches `pad` past its content on both sides.
    ui.add_space(pad);
    let rect = Rect::from_center_size(r.rect.center(), vec2(r.rect.width() + 2.0 * pad, SEG_H));
    let fill = color(p, if r.hovered() { "bg-3" } else { "bg-2" });
    ui.painter().set(
        ground,
        egui::epaint::RectShape::new(
            rect,
            6,
            fill,
            Stroke::new(1.0, color(p, "line")),
            egui::StrokeKind::Inside,
        ),
    );
    if r.has_focus() {
        paint::focus_ring(ui.painter(), p, rect, 6);
    }
    rect
}
