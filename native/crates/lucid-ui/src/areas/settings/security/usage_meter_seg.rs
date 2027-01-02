// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/usage_meter_seg.ts` (P-USAGE.1, ADR-0790): reads the engine's
//! per-provider view (`GET /api/usage/limits`), draws the status-bar segment ("Claude 82% · Codex
//! 40%") and its popover. Every figure and verdict is the engine's; the wording shared with
//! `desktop/usage_meter.ts` is [`lucid_models::usage_meter`]. The segment is absent until a
//! provider has reported.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Color32, Frame, Label, Margin, RichText, Sense, Ui, vec2};
use lucid_api::providers as wire;
use lucid_models::usage_meter::{
    UsageAuth, UsageLevel, UsageMeterView, UsageProviderView, UsageWindowView, WARN_AT, bar_text,
    provider_bar_text, reset_in, seen_ago,
};
use lucid_ui_kit::parts::{Button, Tone, badge};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{one_line_label, tooltip};

use super::perf_tier::Visibility;
use crate::areas::providers::local_model::commas;
use crate::areas::{AreaCtx, EngineCall};

/// Poll period (ms).
const POLL_MS: f64 = 15_000.0;
/// Poll period while the window is hidden (ms).
const HIDDEN_POLL_MS: f64 = 60_000.0;
/// `.usage-seg { max-width: 320px }`.
const SEG_MAX_W: f32 = 320.0;

type Slot = Arc<Mutex<Option<Option<UsageMeterView>>>>;

/// The meter's state (`usage_meter_seg.ts` module state).
#[derive(Debug, Default)]
pub(crate) struct UsageMeter {
    /// The last view that landed; a failed read keeps it.
    view: UsageMeterView,
    /// The popover is open.
    pub(crate) open: bool,
    inflight: Option<Slot>,
    next_at: f64,
    seen: Option<Visibility>,
}

impl UsageMeter {
    /// Lands a finished read and starts the next one when due: every 15 s, 60 s while hidden,
    /// and at once when the window comes back. Call every frame; `now` is in ms.
    pub(crate) fn poll(&mut self, ctx: &AreaCtx<'_>, now: f64, vis: Visibility) {
        let back = self.seen.replace(vis) == Some(Visibility::Hidden) && vis == Visibility::Visible;
        if let Some(slot) = &self.inflight {
            let got = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(view) = got {
                self.inflight = None;
                if let Some(view) = view {
                    self.view = view;
                    self.open &= !self.view.providers.is_empty();
                }
                self.next_at = now
                    + if vis == Visibility::Hidden {
                        HIDDEN_POLL_MS
                    } else {
                        POLL_MS
                    };
            }
        }
        if self.inflight.is_none() && (back || now >= self.next_at) {
            self.refresh(ctx);
        }
    }

    /// Reads the engine's view now.
    pub(crate) fn refresh(&mut self, ctx: &AreaCtx<'_>) {
        let slot: Slot = Arc::default();
        let sink = Arc::clone(&slot);
        self.inflight = Some(slot);
        ctx.engine().call(
            EngineCall::get("/api/usage/limits"),
            Box::new(move |r| {
                let view = r.ok().and_then(|body| parse(&body));
                *sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(view);
            }),
        );
    }

    /// How long until the next read goes out; a read in flight wakes the window itself.
    pub(crate) fn next_in(&self, now: f64) -> Duration {
        let ms = if self.inflight.is_some() {
            HIDDEN_POLL_MS
        } else {
            (self.next_at - now).max(0.0)
        };
        Duration::from_secs_f64(ms / 1000.0)
    }

    /// Whether any provider has reported, so the status bar shows the meter.
    pub(crate) fn has_readings(&self) -> bool {
        !self.view.providers.is_empty()
    }

    /// The status-bar segment: dot and text. Click, Enter or Space toggles the popover.
    /// `now` is epoch ms.
    pub(crate) fn segment_ui(&mut self, ui: &mut Ui, p: &Palette, now: f64) -> egui::Response {
        let view = &self.view;
        let level = view.level;
        let text = bar_text(view);
        let stale = view.providers.iter().all(|pr| pr.stale);
        let resp = ui
            .scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                ui.set_max_width(SEG_MAX_W.min(ui.available_width()));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    dot(ui, p, level);
                    let mut ink = level_ink(p, level)
                        .or(ui.visuals().override_text_color)
                        .unwrap_or_else(|| ui.visuals().text_color());
                    if stale {
                        ink = ink.gamma_multiply(0.7);
                    }
                    ui.add(
                        Label::new(RichText::new(text.as_str()).color(ink))
                            .truncate()
                            .selectable(false)
                            .sense(Sense::hover()),
                    );
                });
            })
            .response;
        let names: Vec<String> = view.providers.iter().map(provider_bar_text).collect();
        let name = format!(
            "Provider usage, {}. {}",
            level_text(level),
            names.join(", ")
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        let lines: Vec<String> = view
            .providers
            .iter()
            .map(|pr| {
                format!(
                    "{} ({}): {}, seen {}",
                    pr.name,
                    auth_text(pr.auth),
                    peak_words(pr),
                    seen_ago(now - pr.observed_at)
                )
            })
            .collect();
        let tip = format!(
            "Provider usage|{}. Warning at {:.0}%. Click for reset times.",
            lines.join(". "),
            WARN_AT * 100.0
        );
        let resp = tooltip(resp, &tip);
        let keyed = resp.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        if resp.clicked() || keyed {
            self.open = !self.open;
        }
        resp
    }

    /// The popover body (`paintPop`); the host places it under the segment. Returns the Refresh
    /// button. `now` is epoch ms.
    pub(crate) fn popover_ui(&self, ui: &mut Ui, p: &Palette, now: f64) -> egui::Response {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            dot(ui, p, self.view.level);
            ui.label(RichText::new("Provider usage").strong());
        });
        ui.label(headline(&self.view));
        for pr in &self.view.providers {
            provider_ui(ui, p, pr, now);
        }
        ui.label(
            RichText::new(format!(
                "Read from the rate-limit headers of your own model calls; Lucid sends no extra requests. Turns amber at {:.0}%.",
                WARN_AT * 100.0
            ))
            .small()
            .weak(),
        );
        ui.add(Button::new("Refresh").icon("refresh"))
    }
}

/// The view in an `{ ok, data }` reply; `None` when it holds none.
fn parse(body: &str) -> Option<UsageMeterView> {
    let mut reply: serde_json::Value = serde_json::from_str(body).ok()?;
    let data = reply.get_mut("data")?.take();
    let v: wire::UsageMeterView = serde_json::from_value(data).ok()?;
    Some(UsageMeterView {
        level: level_of(&v.level),
        providers: v.providers.into_iter().map(provider_of).collect(),
    })
}

fn provider_of(p: wire::UsageProviderView) -> UsageProviderView {
    UsageProviderView {
        key: p.key,
        provider: p.provider,
        name: p.name,
        auth: if p.auth == "api-key" {
            UsageAuth::ApiKey
        } else {
            UsageAuth::Subscription
        },
        model: p.model,
        observed_at: p.observed_at,
        age_ms: p.age_ms,
        stale: p.stale,
        level: level_of(&p.level),
        peak: p.peak.map(window_of),
        windows: p.windows.into_iter().map(window_of).collect(),
    }
}

fn window_of(w: wire::UsageWindowView) -> UsageWindowView {
    UsageWindowView {
        id: w.id,
        label: w.label,
        percent: w.percent,
        resets_at: w.resets_at,
        expired: w.expired,
        level: level_of(&w.level),
        limit: w.limit,
        remaining: w.remaining,
    }
}

fn level_of(s: &str) -> UsageLevel {
    match s {
        "ok" => UsageLevel::Ok,
        "warn" => UsageLevel::Warn,
        "limit" => UsageLevel::Limit,
        _ => UsageLevel::Unknown,
    }
}

/// The level in words.
fn level_text(l: UsageLevel) -> &'static str {
    match l {
        UsageLevel::Ok => "Below 80%",
        UsageLevel::Warn => "Near limit",
        UsageLevel::Limit => "At limit",
        UsageLevel::Unknown => "Not reported",
    }
}

fn auth_text(auth: UsageAuth) -> &'static str {
    match auth {
        UsageAuth::ApiKey => "API key",
        UsageAuth::Subscription => "Subscription",
    }
}

/// "5-hour 82%" or "not reported".
fn peak_words(p: &UsageProviderView) -> String {
    p.peak
        .as_ref()
        .and_then(|w| Some(format!("{} {}%", w.label, w.percent?)))
        .unwrap_or_else(|| "not reported".to_owned())
}

/// One sentence on the worst provider.
fn headline(v: &UsageMeterView) -> String {
    let Some(worst) = v
        .providers
        .iter()
        .find(|p| p.level == v.level)
        .or_else(|| v.providers.first())
    else {
        return "No provider has reported usage yet.".to_owned();
    };
    match v.level {
        UsageLevel::Limit => format!(
            "{} reports a limit reached ({}). New turns on it may wait until the reset.",
            worst.name,
            peak_words(worst)
        ),
        UsageLevel::Warn => format!("{} is near its limit ({}).", worst.name, peak_words(worst)),
        UsageLevel::Ok => "Every reported window is below 80%.".to_owned(),
        UsageLevel::Unknown => {
            "No current figure is reported. A window whose reset passed may have refilled."
                .to_owned()
        }
    }
}

/// `toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })` in the system's
/// zone, US order.
fn abs_time(ms: f64) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a saturated value is out of jiff's range and reads unknown"
    )]
    let ms = ms as i64;
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| "unknown".to_owned(),
        |t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%a %-I:%M %p")
                .to_string()
        },
    )
}

/// A count with thousands separators (`toLocaleString`).
fn grouped(x: f64) -> String {
    format!("{x:.0}")
        .parse()
        .map_or_else(|_| x.to_string(), commas)
}

fn level_color(p: &Palette, ui: &Ui, level: UsageLevel) -> Color32 {
    let token = match level {
        UsageLevel::Ok => "green",
        UsageLevel::Warn => "amber",
        UsageLevel::Limit => "red",
        UsageLevel::Unknown => "txt-4",
    };
    p.color(token).unwrap_or_else(|| ui.visuals().text_color())
}

fn dot(ui: &mut Ui, p: &Palette, level: UsageLevel) {
    let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter()
        .circle_filled(r.center(), 4.0, level_color(p, ui, level));
}

/// The text color of a warning or full figure.
fn level_ink(p: &Palette, level: UsageLevel) -> Option<Color32> {
    match level {
        UsageLevel::Warn => p.color("amber-txt"),
        UsageLevel::Limit => p.color("red-txt"),
        UsageLevel::Ok | UsageLevel::Unknown => None,
    }
}

/// One small line that never wraps.
fn line(ui: &mut Ui, text: &str) {
    ui.add(
        Label::new(RichText::new(text).small().weak())
            .truncate()
            .show_tooltip_when_elided(true),
    );
}

/// `.usage-prov`: one provider's card.
fn provider_ui(ui: &mut Ui, p: &Palette, pr: &UsageProviderView, now: f64) {
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let base = p.color("line").unwrap_or(stroke);
    let border = match pr.level {
        // `color-mix(in srgb, <level> 45%, var(--line))`.
        UsageLevel::Warn | UsageLevel::Limit => {
            base.lerp_to_gamma(level_color(p, ui, pr.level), 0.45)
        }
        UsageLevel::Ok | UsageLevel::Unknown => base,
    };
    let tone = match pr.level {
        UsageLevel::Warn => Tone::Amber,
        UsageLevel::Limit => Tone::Red,
        UsageLevel::Ok | UsageLevel::Unknown => Tone::Neutral,
    };
    Frame::new()
        .fill(p.color("bg-2").unwrap_or(ui.visuals().faint_bg_color))
        .stroke((1.0, border))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    badge(ui, level_text(pr.level), tone);
                    badge(ui, auth_text(pr.auth), Tone::Neutral);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        one_line_label(ui, &pr.name);
                    });
                });
            });
            for w in &pr.windows {
                window_ui(ui, p, w, now);
            }
            row(ui, "Model", pr.model.as_deref().unwrap_or("not reported"));
            row(ui, "Account", "not reported by the headers");
            let old = if pr.stale { ", may be out of date" } else { "" };
            row(
                ui,
                "Last seen",
                &format!("{}{old}", seen_ago(now - pr.observed_at)),
            );
        });
}

/// `.usage-win`: label and percent, bar, reset time, allowance.
fn window_ui(ui: &mut Ui, p: &Palette, w: &UsageWindowView, now: f64) {
    let pct = match w.percent {
        Some(x) => format!("{x}% used"),
        None if w.expired => "reset since, not reported".to_owned(),
        None => "not reported".to_owned(),
    };
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut pct = RichText::new(pct);
            if let Some(ink) = level_ink(p, w.level) {
                pct = pct.color(ink);
            }
            ui.add(Label::new(pct).extend());
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                one_line_label(ui, &w.label);
            });
        });
    });
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
    let sunk = p.color("bg-sunk").unwrap_or(ui.visuals().extreme_bg_color);
    ui.painter().rect_filled(bar, 3, sunk);
    // Display only, so three decimals are plenty; no lossless f64 to f32 conversion exists.
    let share: f32 = format!("{:.3}", (w.percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0))
        .parse()
        .unwrap_or(0.0);
    if share > 0.0 {
        // `.usage-bar > span` is green unless the window warns or is full.
        let level = match w.level {
            UsageLevel::Unknown => UsageLevel::Ok,
            l => l,
        };
        let mut fill = bar;
        fill.set_width(bar.width() * share);
        ui.painter().rect_filled(fill, 3, level_color(p, ui, level));
    }
    let reset = match w.resets_at {
        None => "Reset time not reported".to_owned(),
        Some(at) if w.expired => format!("Reset {}", abs_time(at)),
        Some(at) => format!("Resets {}, {}", reset_in(Some(at), now), abs_time(at)),
    };
    line(ui, &reset);
    if let (Some(left), Some(limit)) = (w.remaining, w.limit) {
        line(ui, &format!("{} of {} left", grouped(left), grouped(limit)));
    }
}

/// `.net-row`: key left, value right.
fn row(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).weak());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            one_line_label(ui, value);
        });
    });
}
