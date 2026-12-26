// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Provider budget" section of the Memory panel (`budgetBody`, `refreshBudget`, app.ts): omp's
//! cached reports, their Refresh, and the opt-in probe of the live API-key rate limits.
//!
//! The probe is what the engine says it is: a switch the engine did not confirm keeps its old
//! state, and a state that could not be read is said to be unknown.

use egui::{Frame, Margin, RichText, Stroke, Ui, vec2};
use lucid_ui_kit::parts::form::{Span, check, note_rich};
use lucid_ui_kit::parts::{Button, IconButton, IconButtonKind, NoteTone, Tone, badge};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::age_str;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::draw::{Gauge, Ramp, gauge};
use super::figures::{num, short};
use super::{Read, UNREADABLE, unknown};
use crate::areas::providers::budgets::{Budget, cached_row};
use crate::areas::settings::fetch::{Call, not_done, refusal, s};
use crate::areas::settings::security::budget_gate::provider_keywords;
use crate::areas::{AreaCtx, EngineCall};
use crate::shell::frame::Frame as ShellFrame;
use crate::shell::paint::color;
use crate::shell::security::{cut, rule};

const REPORTS: &str = "/api/budget";
const LIMITS: &str = "/api/ratelimits";
/// Measures now instead of answering from the engine's five-minute cache.
const LIMITS_NOW: &str = "/api/ratelimits?force=1";
/// `BUDGET_POLL_MS`.
const EVERY_SECS: f64 = 300.0;

const PROBE_TIP: &str = "Live rate-limit probe|For providers set with an API KEY (Anthropic / \
    OpenAI), read the real remaining limit from response headers. Off by default - each check \
    makes one tiny request (a token or two). Your OAuth 5-hour window is already shown above and \
    has no header to probe.";

/// What the engine last said about the live probe.
#[derive(Debug, Default)]
enum Limits {
    #[default]
    Unread,
    Off,
    On(Vec<Value>),
    Failed(String),
}

/// What the user asked the probe to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    On,
    Off,
}

impl Wanted {
    fn of(on: &Value) -> Option<Self> {
        Some(if on.as_bool()? { Self::On } else { Self::Off })
    }
}

/// The section's own reads and actions; the reports come with the memory snapshot.
#[derive(Debug, Default)]
pub(super) struct BudgetBox {
    /// The Refresh of the cached reports.
    reports: Call,
    probe: Call,
    /// When the probe was last asked for, in egui time.
    asked: Option<f64>,
    limits: Limits,
    switch: Call,
    wanted: Option<Wanted>,
}

/// The state in a `GET /api/ratelimits` reply.
fn limits_of(reply: Result<Value, String>) -> Limits {
    if let Some(why) = refusal(&reply) {
        return Limits::Failed(why);
    }
    let data = reply
        .ok()
        .and_then(|mut v| v.get_mut("data").map(Value::take));
    let Some(mut data) = data else {
        return Limits::Failed(UNREADABLE.to_owned());
    };
    let rows = data.get_mut("limits").map(Value::take);
    match (Wanted::of(&data["enabled"]), rows) {
        (Some(Wanted::On), Some(Value::Array(rows))) => Limits::On(rows),
        (Some(Wanted::Off), _) => Limits::Off,
        _ => Limits::Failed(UNREADABLE.to_owned()),
    }
}

/// What a press on Refresh ended with; `None` when the reports could not be read.
fn reports_toast(reports: Option<&Value>) -> ToastOpts {
    let toast = match reports {
        Some(Value::Array(rows)) if !rows.is_empty() => ToastOpts::new(
            "Usage cache re-read",
            "Cached reports loaded. Sample time is unknown; confirm current allowance on the provider's usage page.",
        ),
        Some(Value::Array(_) | Value::Null) => ToastOpts::new(
            "Usage unavailable",
            "No usage report returned. This does not mean zero usage or unlimited allowance.",
        ),
        _ => ToastOpts::new(
            "Usage unavailable",
            "The engine could not read the usage reports. The figures shown are from before.",
        )
        .tone(ToastTone::Danger),
    };
    toast.timeout(2200.0)
}

fn switched_toast(now: Wanted) -> ToastOpts {
    match now {
        Wanted::On => ToastOpts::new(
            "Live probe on",
            "Reading API-key rate-limit headers every 5 min (one tiny request per keyed provider).",
        ),
        Wanted::Off => ToastOpts::new(
            "Live probe off",
            "Stopped probing provider rate-limit headers.",
        ),
    }
    .timeout(3000.0)
}

/// What the section shows.
pub(super) struct Reports<'a> {
    pub(super) rows: &'a [Budget],
    /// The selected model, whose provider is marked.
    pub(super) model: &'a str,
    pub(super) now_ms: f64,
}

impl BudgetBox {
    /// Lands the answers. Call it whether or not the section is open.
    pub(super) fn land(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, frame: &mut ShellFrame) {
        if let Some(reply) = self.reports.poll() {
            let rows = reply
                .ok()
                .filter(|v| v["ok"] == true)
                .and_then(|mut v| v.get_mut("data").map(Value::take));
            ctx.toast(reports_toast(rows.as_ref()));
            if let Some(rows @ Value::Array(_)) = rows {
                frame.set_budgets(rows);
            }
        }
        if let Some(reply) = self.probe.poll() {
            self.limits = limits_of(reply);
        }
        if let Some(reply) = self.switch.poll()
            && let Some(wanted) = self.wanted.take()
        {
            self.switched(ui, ctx, wanted, &reply);
        }
    }

    fn switched(
        &mut self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        wanted: Wanted,
        reply: &Result<Value, String>,
    ) {
        // What `switch_only` left of the reply.
        let now = match (refusal(reply), reply) {
            (None, Ok(v)) => Wanted::of(&v["data"]["rateLimitProbe"]),
            _ => None,
        };
        if now == Some(wanted) {
            self.limits = match wanted {
                Wanted::On => Limits::On(Vec::new()),
                Wanted::Off => Limits::Off,
            };
            ctx.toast(switched_toast(wanted));
            self.refresh(ui, ctx);
        } else {
            let why = refusal(reply).unwrap_or_else(|| "The engine did not confirm it.".to_owned());
            not_done(ctx, "Could not change the live probe", why);
            self.ask(ui, ctx, LIMITS);
        }
    }

    /// `refreshBudget(true)`.
    fn refresh(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        self.reports.send(ctx, EngineCall::get(REPORTS));
        self.ask(ui, ctx, LIMITS_NOW);
    }

    fn ask(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, path: &str) {
        self.asked = Some(ui.input(|i| i.time));
        self.probe.send(ctx, EngineCall::get(path));
        ui.ctx().request_repaint();
    }

    /// The open section. The probe is read when it is first shown, then every five minutes.
    pub(super) fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, shown: &Reports<'_>) {
        let now = ui.input(|i| i.time);
        let due = self.asked.is_none_or(|at| now - at >= EVERY_SECS);
        if due && !self.probe.busy() && !self.switch.busy() {
            self.ask(ui, ctx, LIMITS);
        }
        let p = ctx.palette();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let refresh = Button::new("Refresh")
                .icon("refresh")
                .tip("Re-check provider usage now");
            if ui.add_enabled(!self.reports.busy(), refresh).clicked() {
                self.refresh(ui, ctx);
            }
            let note = RichText::new("re-read cache every 5 min").size(10.5);
            cut(ui, note.color(color(p, "txt-4")));
        });
        note_rich(
            ui,
            NoteTone::Plain,
            "",
            &[
                Span::T("Subscription plan: "),
                Span::B("unknown"),
                Span::T(
                    ". Reports are cached; sample time and account identity are not supplied. Remaining is estimated from cached usage, not a live balance. A passed reset does not confirm replenishment. Check the provider's usage page for current allowance.",
                ),
            ],
        );
        let keywords = provider_keywords(shown.model);
        let current = |label: &str| {
            let label = label.to_lowercase();
            keywords.iter().any(|k| label.contains(k.as_str()))
        };
        for report in shown.rows {
            if current(&report.label) {
                marked(ui, p, |ui| {
                    tooltip(
                        badge(ui, "current model", Tone::Accent),
                        "Provider for your current model",
                    );
                    cached_row(ui, report, shown.now_ms);
                });
            } else {
                cached_row(ui, report, shown.now_ms);
            }
        }
        if let Limits::On(rows) = &self.limits {
            for limit in rows {
                if current(s(limit, "label")) {
                    marked(ui, p, |ui| live_limit(ui, p, limit, shown.now_ms));
                } else {
                    live_limit(ui, p, limit, shown.now_ms);
                }
            }
        }
        self.probe_switch(ui, ctx);
    }

    fn probe_switch(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let p = ctx.palette();
        rule(ui, color(p, "line-soft"));
        let mut on = match &self.limits {
            Limits::Unread => {
                cut(ui, RichText::new("Reading the live API-key probe"));
                return;
            }
            Limits::Failed(why) => {
                unknown(ui, "The state of the live API-key probe is unknown.", why);
                return;
            }
            Limits::Off => false,
            Limits::On(_) => true,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
            let name = "Live API-key probe";
            let pressed = ui
                .add_enabled_ui(!self.switch.busy(), |ui| check(ui, &mut on, name, name))
                .inner
                .changed();
            if pressed {
                self.wanted = Some(if on { Wanted::On } else { Wanted::Off });
                let body = json!({ "enabled": on }).to_string();
                let ask = EngineCall::post(LIMITS, body);
                self.switch.send_keeping(ctx, ask, switch_only);
                ui.ctx().request_repaint();
            }
            let info = IconButton::new("info", PROBE_TIP)
                .kind(IconButtonKind::Ghost)
                .glyph_size(11.0);
            ui.add(info);
        });
    }
}

/// `.bgt.on`: what belongs to the provider of the current model.
fn marked(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui)) {
    let tint = color(p, "accent-dim");
    Frame::new()
        .fill(tint)
        .stroke(Stroke::new(1.0, tint))
        .corner_radius(9)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// One limit read from a provider's response headers.
fn live_limit(ui: &mut Ui, p: &Palette, limit: &Value, now_ms: f64) {
    tooltip(
        badge(ui, "API key \u{b7} live", Tone::Cyan),
        "Live from the provider's rate-limit headers (API key)",
    );
    gauge(
        ui,
        p,
        &Gauge {
            label: s(limit, "label"),
            share: num(limit, "used"),
            value: "",
            ramp: Ramp::Load,
        },
    );
    let left = short(num(limit, "remaining"));
    let resets = age_str(num(limit, "resetsAt"), now_ms);
    let text = format!("{left} left \u{b7} resets {resets}");
    let text = RichText::new(text).monospace().size(11.5);
    cut(ui, text.color(color(p, "txt-4")));
}

/// The answer to the probe switch holds the engine's whole settings, keys included: this takes
/// whether it worked, why not, and the switch, and nothing else is kept.
fn switch_only(reply: &Value) -> Value {
    json!({
        "ok": reply["ok"].as_bool(),
        "error": reply["error"].as_str(),
        "data": { "rateLimitProbe": reply["data"]["rateLimitProbe"].as_bool() },
    })
}

/// The reports in the snapshot, or that they could not be read; `None` when there are none.
pub(super) fn reports_in(snapshot: &Value) -> Option<Read<'_>> {
    match snapshot.get("budgets") {
        Some(Value::Null) => None,
        Some(Value::Array(rows)) if rows.is_empty() => None,
        Some(rows @ Value::Array(_)) => Some(Read::Ready(rows)),
        _ => Some(Read::Failed(UNREADABLE)),
    }
}
