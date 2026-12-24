// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The unlisted `asksageQuota` strip above Providers (`secAsksageQuota` and `quotaDisplay`,
//! `desktop/renderer/app.ts:5265` and `:6475`): drawn only once the gov gateway is configured,
//! it reads `/api/asksage/tokens` (`dev.ts:6388`) into the monthly token usage strip.

use egui::{Layout, Sense, Stroke, StrokeKind, Ui, Vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::info_dot;
use lucid_ui_kit::parts::surface;
use lucid_ui_kit::type_scale::{NOTE, SMALL};
use lucid_ui_kit::widgets::format::fmt_num;
use serde_json::Value;

use super::asksage::{asksage_key_gen, ready_data};
use super::{Card, CardReq};
use crate::areas::AreaCtx;
use crate::areas::settings::fetch::{Fetch, Load, b, ready};

const TIP: &str = "Live from the AskSage Civ API. Used = this account's usage this month; the \
                   allowance is used + tokens remaining (the remaining figure already accounts for \
                   both your limit and your organization's pool). Replenishes on the 1st.";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Quota {
        cfg: Fetch::new("/api/asksage"),
        tokens: Fetch::new("/api/asksage/tokens"),
        seen: 0,
    })
}

#[derive(Debug)]
struct Quota {
    cfg: Fetch,
    tokens: Fetch,
    /// The key generation last read.
    seen: u64,
}

/// `quotaDisplay`'s percent: `min(100, used / limit * 100)`, 0 without a limit.
pub(super) fn quota_pct(used: f64, limit: f64) -> f64 {
    if limit > 0.0 {
        (used / limit * 100.0).min(100.0)
    } else {
        0.0
    }
}

/// `pct` (0 to 100) as a pixel factor.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a clamped percent fits f32"
)]
fn pct_f32(pct: f64) -> f32 {
    pct.clamp(0.0, 100.0) as f32
}

/// The bar's color token: green up to 50 %, amber to 90 %, red above.
pub(super) fn quota_color(pct: f64) -> &'static str {
    if pct > 90.0 {
        "red"
    } else if pct > 50.0 {
        "amber"
    } else {
        "green"
    }
}

impl Card for Quota {
    // Always "shown": the strip has no header, and `ui` draws nothing until the gateway is
    // configured. The check lives in `ui` because the key generation is in the egui context.
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let g = asksage_key_gen(ui.ctx());
        if g != self.seen {
            self.seen = g;
            self.cfg.reload(ctx);
            self.tokens = Fetch::new("/api/asksage/tokens");
        }
        if !ready_data(self.cfg.poll(ctx)).is_some_and(|a| b(a, "configured")) {
            return;
        }
        let load = self.tokens.poll(ctx);
        if let Load::Failed(_) = load {
            ready(ui, load);
            return;
        }
        let t = ready_data(load).cloned();
        let l = look(ui.ctx());
        surface(ui, &l.allowance, &l.allowance.rest, |ui| {
            const TITLE: &str = "AskSage Monthly Token Usage";
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);
            let head = NOTE.weight(600.0);
            let Some(t) = t else {
                // `!t`: the line stays while the gateway answers null (kept from the original).
                head.line_label(ui, TITLE, l.txt);
                SMALL.line_label(ui, "reading usage from the gov gateway…", l.txt_2);
                return;
            };
            let num = |k: &str| t.get(k).and_then(Value::as_f64);
            let used = num("used").unwrap_or(0.0);
            let limit = num("limit").unwrap_or(0.0);
            let pct = quota_pct(used, limit);
            let row = Vec2::new(ui.available_width(), 20.0);
            ui.allocate_ui_with_layout(row, Layout::right_to_left(egui::Align::Center), |ui| {
                let figure = format!("{} / {}", fmt_num(used), fmt_num(limit));
                NOTE.weight(600.0).mono().line_label(ui, &figure, l.txt_2);
                ui.with_layout(Layout::left_to_right(egui::Align::Center), |ui| {
                    head.line_label(ui, TITLE, l.txt);
                    info_dot(ui, &format!("{TITLE}|{TIP}"));
                });
            });
            // `.aq-bar`.
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), Sense::hover());
            let painter = ui.painter();
            let edge = Stroke::new(1.0, l.line_soft);
            painter.rect(rect, 6.0, l.bg_sunk, edge, StrokeKind::Inside);
            let color = match quota_color(pct) {
                "red" => l.red,
                "amber" => l.amber,
                _ => l.green,
            };
            let mut bar = rect.shrink(1.0);
            bar.set_width(bar.width() * pct_f32(pct) / 100.0);
            painter.rect_filled(bar, 5.0, color);
            let mut line = format!("{}% used", (pct + 0.5).floor());
            if let Some(r) = num("remaining") {
                line.push_str(" · ");
                line.push_str(&fmt_num(r));
                line.push_str(" left");
            }
            SMALL.line_label(ui, &line, l.txt_2);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{quota_color, quota_pct};

    #[test]
    fn ramp_matches_quota_display() {
        assert_eq!(quota_color(quota_pct(50.0, 100.0)), "green");
        assert_eq!(quota_color(quota_pct(51.0, 100.0)), "amber");
        assert_eq!(quota_color(quota_pct(90.0, 100.0)), "amber");
        assert_eq!(quota_color(quota_pct(91.0, 100.0)), "red");
        assert_eq!(quota_color(quota_pct(500.0, 100.0)), "red");
        assert_eq!(quota_pct(10.0, 0.0), 0.0);
    }
}
