// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The status bar's usage meter and budget pill (`usage_meter_seg.ts`, `renderStatus`).

use egui::{
    Color32, CornerRadius, CursorIcon, FontId, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    pos2, vec2,
};
use jiff::tz::TimeZone;
use lucid_api::providers::{UsageMeterView, UsageProviderView, UsageWindowView};
use lucid_models::usage_meter::{BAR_PROVIDERS, WARN_AT, reset_in, seen_ago};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::load_color;
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::{Popover, button, tooltip};

use super::draw::{card, color, line, narrow, prose, text};
use super::memory::token;
use super::{Do, Panels};
use crate::areas::settings::security::budget_gate::provider_has_api_key;
use crate::areas::settings::security::usage_meter_seg::{
    UsageLevel, UsageProvider, auth_text, headline, level_text, peak_words,
};

fn level(word: &str) -> UsageLevel {
    match word {
        "ok" => UsageLevel::Ok,
        "warn" => UsageLevel::Warn,
        "limit" => UsageLevel::Limit,
        _ => UsageLevel::Unknown,
    }
}

fn level_ink(l: UsageLevel) -> &'static str {
    match l {
        UsageLevel::Ok => "green",
        UsageLevel::Warn => "amber",
        UsageLevel::Limit => "red",
        _ => "txt-4",
    }
}

fn judged(p: &UsageProviderView) -> UsageProvider {
    UsageProvider {
        name: p.name.clone(),
        level: level(&p.level),
        peak: p.peak.as_ref().and_then(|w| {
            let pct = w.percent?.round();
            Some((w.label.clone(), format!("{pct:.0}").parse().ok()?))
        }),
    }
}

/// "Claude 82%", or "Claude not reported". The engine's percent keeps its one cut decimal.
fn bar_part(p: &UsageProviderView) -> String {
    match p.peak.as_ref().and_then(|w| w.percent) {
        Some(n) => format!("{} {n}%", p.name),
        None => format!("{} not reported", p.name),
    }
}

/// The two most used providers, then "+N" (`barText`).
fn bar_text(v: &UsageMeterView) -> String {
    let head = v
        .providers
        .iter()
        .take(BAR_PROVIDERS)
        .map(bar_part)
        .collect::<Vec<_>>()
        .join(" · ");
    match v.providers.len().checked_sub(BAR_PROVIDERS) {
        Some(more) if more > 0 => format!("{head} +{more}"),
        _ => head,
    }
}

/// `.seg.seg-btn`: a segment that can be pressed. `said` is its accessible name.
fn segment(
    ui: &mut Ui,
    p: &Palette,
    said: &str,
    shown: &str,
    ink: &str,
    dot: Option<&str>,
    edge: &str,
) -> egui::Response {
    let galley = {
        let mut job = egui::text::LayoutJob::single_section(
            shown.to_owned(),
            egui::TextFormat::simple(FontId::proportional(11.5), color(p, ink)),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(290.0);
        ui.painter().layout_job(job)
    };
    let lead = if dot.is_some() { 14.0 } else { 0.0 };
    let (rect, r) =
        ui.allocate_exact_size(vec2(galley.size().x + lead + 14.0, 23.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, said));
    let painter = ui.painter();
    painter.rect(
        rect,
        6,
        color(p, if r.hovered() { "bg-3" } else { "bg-2" }),
        Stroke::new(1.0, color(p, edge)),
        StrokeKind::Inside,
    );
    if let Some(d) = dot {
        painter.circle_filled(pos2(rect.left() + 10.0, rect.center().y), 4.0, color(p, d));
    }
    let at = pos2(
        rect.left() + 7.0 + lead,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(at, galley, Color32::PLACEHOLDER);
    if r.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(2.0, color(p, "accent-2")),
            StrokeKind::Outside,
        );
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}

fn window_ui(ui: &mut Ui, p: &Palette, w: &UsageWindowView, now: f64, zone: &TimeZone) {
    let lvl = level(&w.level);
    let pct = match w.percent {
        Some(n) => format!("{n}% used"),
        None if w.expired => "reset since, not reported".to_owned(),
        None => "not reported".to_owned(),
    };
    let reset = match w.resets_at {
        None => "Reset time not reported".to_owned(),
        Some(at) if w.expired => format!("Reset {}", super::short_time(at, zone)),
        Some(at) => format!(
            "Resets {}, {}",
            reset_in(Some(at), now),
            super::short_time(at, zone)
        ),
    };
    ui.horizontal(|ui| {
        line(ui, text(p, w.label.clone(), 12.0, "txt-2"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ink = match lvl {
                UsageLevel::Warn => "amber-txt",
                UsageLevel::Limit => "red-txt",
                _ => "txt-2",
            };
            line(ui, text(p, pct, 12.0, ink));
        });
    });
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
    ui.painter().rect_filled(bar, 3, color(p, "bg-sunk"));
    let share = narrow(w.percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
    if share > 0.0 {
        let ink = match lvl {
            UsageLevel::Warn => "amber",
            UsageLevel::Limit => "red",
            _ => "green",
        };
        ui.painter().rect_filled(
            bar.with_max_x(bar.left() + bar.width() * share),
            3,
            color(p, ink),
        );
    }
    line(ui, text(p, reset, 11.5, "txt-4"));
    if let (Some(left), Some(limit)) = (w.remaining, w.limit) {
        line(
            ui,
            text(
                p,
                format!("{} of {} left", grouped(left), grouped(limit)),
                11.5,
                "txt-4",
            ),
        );
    }
}

/// `toLocaleString` of a whole number: thousands separated by commas.
fn grouped(n: f64) -> String {
    let digits = format!("{n:.0}");
    let (sign, digits) = digits.split_at(usize::from(digits.starts_with('-')));
    let mut out = sign.to_owned();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn provider_ui(ui: &mut Ui, p: &Palette, pr: &UsageProviderView, now: f64, zone: &TimeZone) {
    ui.spacing_mut().item_spacing.y = 4.0;
    let lvl = level(&pr.level);
    ui.horizontal(|ui| {
        line(ui, text(p, pr.name.clone(), 12.5, "txt").strong());
        line(ui, text(p, auth_text(&pr.auth), 10.5, "txt-3"));
        line(ui, text(p, level_text(lvl), 10.5, level_ink(lvl)));
    });
    for w in &pr.windows {
        window_ui(ui, p, w, now, zone);
    }
    let seen = format!(
        "{}{}",
        seen_ago(now - pr.observed_at),
        if pr.stale { ", may be out of date" } else { "" }
    );
    for (k, val) in [
        ("Model", pr.model.as_deref().unwrap_or("not reported")),
        ("Account", "not reported by the headers"),
        ("Last seen", seen.as_str()),
    ] {
        line(ui, text(p, format!("{k}: {val}"), 11.5, "txt-3"));
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller holds as a bool"
)]
fn popover_body(
    ui: &mut Ui,
    p: &Palette,
    v: &UsageMeterView,
    now: f64,
    zone: &TimeZone,
    failed: bool,
) -> Option<Do> {
    ui.spacing_mut().item_spacing.y = 6.0;
    line(ui, text(p, "Provider usage", 13.0, "txt").strong());
    let judged: Vec<UsageProvider> = v.providers.iter().map(judged).collect();
    prose(ui, p, &headline(&judged, level(&v.level)), 12.0, "txt-2");
    if failed {
        prose(
            ui,
            p,
            "The engine did not answer. These are earlier figures.",
            11.5,
            "amber",
        );
    }
    for pr in &v.providers {
        card(ui, p, "bg-2", |ui| provider_ui(ui, p, pr, now, zone));
    }
    let note = format!(
        "Read from the rate-limit headers of your own model calls; Lucid sends no extra requests. Turns amber at {:.0}%.",
        WARN_AT * 100.0
    );
    prose(ui, p, &note, 11.5, "txt-4");
    button(ui, "Refresh").clicked().then_some(Do::RefreshUsage)
}

impl Panels {
    /// The middle group of the status bar: the usage meter once a provider has reported, else the
    /// cached budget pill of an API-key provider.
    pub(crate) fn status_ui(
        &mut self,
        ui: &mut Ui,
        p: &'static Palette,
        model: &str,
    ) -> Option<Do> {
        let now = self.now_ms;
        let mut act = None;
        let meter = self
            .usage
            .value
            .as_ref()
            .filter(|v| !v.providers.is_empty());
        if let Some(v) = meter {
            let lvl = level(&v.level);
            let stale = self.usage.failed || v.providers.iter().all(|pr| pr.stale);
            let shown = bar_text(v);
            let said = format!(
                "Provider usage, {}. {shown}{}",
                level_text(lvl),
                if stale { ", may be out of date" } else { "" }
            );
            let ink = match lvl {
                _ if stale => "txt-4",
                UsageLevel::Warn => "amber-txt",
                UsageLevel::Limit => "red-txt",
                _ => "txt-2",
            };
            let r = segment(ui, p, &said, &shown, ink, Some(level_ink(lvl)), "line");
            if r.clicked() {
                self.usage_open = !self.usage_open;
            }
            let rect = r.rect;
            let lines: Vec<String> = v
                .providers
                .iter()
                .map(|pr| {
                    format!(
                        "{} ({}): {}, seen {}",
                        pr.name,
                        auth_text(&pr.auth),
                        peak_words(&judged(pr)),
                        seen_ago(now - pr.observed_at)
                    )
                })
                .collect();
            if !self.usage_open {
                tooltip(
                    r,
                    &format!(
                        "Provider usage|{}. Warning at {:.0}%. Click for reset times.",
                        lines.join(". "),
                        WARN_AT * 100.0
                    ),
                );
            }
            let (zone, failed) = (&self.zone, self.usage.failed);
            act = Popover::new("lucid-usage-pop")
                .prefer(Side::Above)
                .width(350.0)
                .show(ui.ctx(), rect, &mut self.usage_open, |ui| {
                    popover_body(ui, p, v, now, zone, failed)
                })
                .flatten();
        } else {
            self.usage_open = false;
            if let Some(b) = self
                .budget_rows()
                .first()
                .filter(|_| provider_has_api_key(self.auth.value.as_ref(), model))
            {
                let pct = (b.used * 100.0).round();
                let shown = format!("{} {pct:.0}%", b.label);
                let said = format!("{} cached usage {pct:.0}%", b.label);
                let tip = format!(
                    "{} cached usage|Last reported subscription usage, not API-key billing or live rate-limit headers. Sample time and account identity are unknown. Click to re-read the cache; confirm current allowance on the provider usage page.",
                    b.label
                );
                let r = segment(
                    ui,
                    p,
                    &said,
                    &shown,
                    token(load_color(b.used)),
                    None,
                    if b.used >= 0.9 { "amber" } else { "line" },
                );
                if tooltip(r, &tip).clicked() {
                    act = Some(Do::RefreshBudget);
                }
            }
        }
        act
    }
}
