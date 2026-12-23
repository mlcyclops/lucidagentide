// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the inspector and the status bar read and draw: the Memory tab, the metric
//! tiles, the usage meter and the budget warnings. The shell owns one [`Panels`]; it is no area.
//!
//! Each route is read only while something on screen (or a budget warning) needs it.

mod draw;
mod feed;
mod memory;
mod status;
mod tiles;

use std::collections::HashSet;
use std::time::Duration;

use egui::{Context, Ui};
use jiff::tz::TimeZone;
use lucid_api::app::CodeActivity;
use lucid_api::personal::MemoryBudget;
use lucid_api::providers::{Budget, RateLimits, UsageLedger, UsageMeterView};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::age_str;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts};
use serde_json::{Value, json};

use self::feed::Feed;
use self::memory::Snapshot;
pub(crate) use self::tiles::{Tile, widest};
use crate::areas::settings::security::budget_gate::{AuthGroups, ProviderAuth};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// The renderer's refresh beat.
const BEAT_S: f64 = 4.0;
const USAGE_S: f64 = 15.0;
const HIDDEN_USAGE_S: f64 = 60.0;
const BUDGET_S: f64 = 300.0;

/// What is on screen that needs reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    /// The collapsed rail with its tiles.
    pub(crate) rail: bool,
    /// The Memory tab.
    pub(crate) memory: bool,
}

/// What a press asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Do {
    CountLines,
    RefreshBudget,
    RefreshUsage,
    Probe(bool),
}

/// Epoch milliseconds of a timestamp.
fn millis(t: jiff::Timestamp) -> f64 {
    memory::count(u64::try_from(t.as_millisecond()).unwrap_or(0))
}

fn zoned(ms: f64, zone: &TimeZone) -> Option<jiff::Zoned> {
    if !ms.is_finite() {
        return None;
    }
    let t: jiff::Timestamp = format!("{:.0}", (ms / 1000.0).floor())
        .parse::<i64>()
        .ok()
        .and_then(|s| jiff::Timestamp::from_second(s).ok())?;
    Some(t.to_zoned(zone.clone()))
}

/// `new Date(ms).toLocaleString()`.
fn local_time(ms: f64, zone: &TimeZone) -> String {
    zoned(ms, zone).map_or_else(
        || "unknown".to_owned(),
        |z| z.strftime("%-m/%-d/%Y, %-I:%M:%S %p").to_string(),
    )
}

/// "Tue 3:00 PM".
fn short_time(ms: f64, zone: &TimeZone) -> String {
    zoned(ms, zone).map_or_else(
        || "unknown".to_owned(),
        |z| z.strftime("%a %-I:%M %p").to_string(),
    )
}

/// `relTime`: how long ago.
fn ago(ms: f64) -> String {
    lucid_models::usage_meter::seen_ago(ms.max(0.0))
}

/// Ids and whether a key is set; nothing else of `/api/auth` is kept.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the signature of a feed parser"
)]
fn parse_auth(v: Value) -> Option<AuthGroups> {
    if !v.is_object() {
        return None;
    }
    let group = |k: &str| -> Vec<ProviderAuth> {
        v[k].as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|p| {
                Some(ProviderAuth {
                    id: p["id"].as_str()?.to_owned(),
                    key_set: p["keySet"].as_bool()?,
                })
            })
            .collect()
    };
    Some(AuthGroups {
        gateway: group("gateway"),
        majors: group("majors"),
        others: group("others"),
    })
}

fn typed<T: serde::de::DeserializeOwned>(v: Value) -> Option<T> {
    serde_json::from_value(v).ok()
}

/// `/api/budget` rows as the snapshot's, leaving out rows with no used figure.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the signature of a feed parser"
)]
fn parse_budget(v: Value) -> Option<Vec<MemoryBudget>> {
    let rows: Vec<Budget> = typed(v.clone())?;
    let kept: Vec<Value> = v
        .as_array()?
        .iter()
        .zip(&rows)
        .filter(|(_, r)| r.used.is_some())
        .map(|(row, r)| {
            let mut row = row.clone();
            row["status"] = json!(r.status.as_deref().unwrap_or_default());
            row["resetsAt"] = json!(
                r.resets_at
                    .filter(|a| *a >= 0.0)
                    .and_then(|a| format!("{a:.0}").parse::<u64>().ok())
            );
            row
        })
        .collect();
    typed(Value::Array(kept))
}

/// The budget rows in force: `/api/budget`'s when newer than the snapshot's.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller holds as a bool"
)]
fn rows_of<'a>(
    newer: bool,
    memory: &'a Feed<Snapshot>,
    budget: &'a Feed<Vec<MemoryBudget>>,
) -> &'a [MemoryBudget] {
    let read = budget.value.as_deref().unwrap_or_default();
    match memory.value.as_ref().map(|m| &m.budgets) {
        Some(Ok(Some(rows))) if !newer => rows,
        _ => read,
    }
}

/// The inspector's data and what of it is folded open.
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent on/off states")]
pub(crate) struct Panels {
    memory: Feed<Snapshot>,
    ledger: Feed<UsageLedger>,
    code: Feed<CodeActivity>,
    usage: Feed<UsageMeterView>,
    budget: Feed<Vec<MemoryBudget>>,
    auth: Feed<AuthGroups>,
    limits: Feed<RateLimits>,
    probe: Feed<()>,
    /// The budget rows of `/api/budget` are newer than the snapshot's.
    budget_newer: bool,
    open: HashSet<&'static str>,
    usage_open: bool,
    reveal_ai: bool,
    counting: bool,
    /// A press asked for the budget: say how it went.
    manual: bool,
    warned: HashSet<String>,
    toasts: Vec<ToastOpts>,
    seen: tiles::Seen,
    shown: Shown,
    hidden: bool,
    next: [f64; 3],
    pinned_ms: Option<f64>,
    now_ms: f64,
    zone: TimeZone,
}

/// The beats of `next`.
const MAIN: usize = 0;
const METER: usize = 1;
const QUOTA: usize = 2;

impl Default for Panels {
    fn default() -> Self {
        Self {
            memory: Feed::new("/api/memory", memory::parse),
            ledger: Feed::new("/api/usage", typed),
            code: Feed::new("/api/code-activity", typed),
            usage: Feed::new("/api/usage/limits", typed),
            budget: Feed::new("/api/budget", parse_budget),
            auth: Feed::new("/api/auth", parse_auth),
            limits: Feed::new("/api/ratelimits", typed),
            probe: Feed::new("/api/ratelimits", |_| Some(())),
            budget_newer: false,
            // `OPEN` (app.ts:478); the Security sections are the Security panel's.
            open: HashSet::from(["mem.context", "mem.cache"]),
            usage_open: false,
            reveal_ai: false,
            counting: false,
            manual: false,
            warned: HashSet::new(),
            toasts: Vec::new(),
            seen: tiles::Seen::default(),
            shown: Shown::default(),
            hidden: false,
            next: [0.0; 3],
            pinned_ms: None,
            now_ms: 0.0,
            zone: TimeZone::system(),
        }
    }
}

impl Panels {
    /// Holds the wall clock at `epoch_ms`, in UTC, for pictures and tests.
    pub(crate) fn pin_clock(&mut self, epoch_ms: i64) {
        self.pinned_ms = u64::try_from(epoch_ms).ok().map(memory::count);
        self.zone = TimeZone::UTC;
    }

    /// Context tokens in use and the window's size, `None` before a session has any.
    pub(crate) fn context_fill(&self) -> Option<(f64, f64)> {
        self.memory.value.as_ref()?.fill
    }

    /// The command palette's "Open AI-authored code ledger".
    pub(crate) fn show_ai_code(&mut self) {
        self.open.insert("mem.ailoc");
        self.reveal_ai = true;
    }

    fn budget_rows(&self) -> &[MemoryBudget] {
        rows_of(self.budget_newer, &self.memory, &self.budget)
    }

    pub(crate) fn on_event(&mut self, event: &ShellEvent) {
        // A turn moves the budget: re-read it now.
        if *event == ShellEvent::TurnEnded {
            self.next[QUOTA] = 0.0;
        }
    }

    /// Toasts "budget almost spent" once per window at 90% of a live one, and re-arms under 80%.
    fn warn(&mut self) {
        let now = self.now_ms;
        let mut said = Vec::new();
        let rows = self.budget_rows().to_vec();
        for b in rows {
            let resets = b.resets_at.map(memory::count);
            if b.used >= 0.9 && resets.is_some_and(|r| r > now) && !self.warned.contains(&b.label) {
                said.push(
                    ToastOpts::new(
                        format!("{} budget almost spent", b.label),
                        format!(
                            "You're at {:.0}% of your {} budget. New turns may stall until it resets {}.",
                            b.used * 100.0,
                            b.label,
                            age_str(resets, now)
                        ),
                    )
                    .action(ToastAction::new("OK"))
                    .timeout(9000.0),
                );
                self.warned.insert(b.label);
            } else if b.used < 0.8 {
                self.warned.remove(&b.label);
            }
        }
        self.toasts.extend(said);
    }

    fn land(&mut self, now: f64) {
        if self.memory.land(now) == Some(true) {
            self.budget_newer = false;
            self.warn();
        }
        if let Some(ok) = self.budget.land(now) {
            if ok {
                self.budget_newer = true;
                self.warn();
            }
            if std::mem::take(&mut self.manual) {
                let got = ok && !self.budget_rows().is_empty();
                let (title, desc) = if got {
                    (
                        "Usage cache re-read",
                        "Cached reports loaded. Sample time is unknown; confirm current allowance on the provider's usage page.",
                    )
                } else {
                    (
                        "Usage unavailable",
                        "No usage report returned. This does not mean zero usage or unlimited allowance.",
                    )
                };
                self.toasts.push(
                    ToastOpts::new(title, desc)
                        .action(ToastAction::new("OK"))
                        .timeout(2200.0),
                );
            }
        }
        if let Some(ok) = self.code.land(now)
            && std::mem::take(&mut self.counting)
            && !ok
        {
            self.toasts.push(
                ToastOpts::new("Lines not counted", "The engine did not return a count.")
                    .timeout(4000.0),
            );
        }
        if let Some(ok) = self.probe.land(now) {
            if !ok {
                self.toasts.push(
                    ToastOpts::new(
                        "Live probe not changed",
                        "The engine did not accept the change.",
                    )
                    .timeout(4000.0),
                );
            }
            // Either way the box follows what the engine now says.
            self.next[QUOTA] = 0.0;
        }
        self.ledger.land(now);
        self.usage.land(now);
        self.auth.land(now);
        self.limits.land(now);
    }

    /// Lands replies and starts the reads that are due.
    pub(crate) fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, shown: Shown) {
        let now = ctx.time();
        let egui = ui.ctx();
        self.now_ms = self
            .pinned_ms
            .unwrap_or_else(|| millis(jiff::Timestamp::now()));
        let hidden = egui.input(|i| i.viewport().minimized == Some(true));
        let came_back = std::mem::replace(&mut self.hidden, hidden) && !hidden;
        if came_back {
            self.next = [0.0; 3];
        }
        // A tab just opened reads at once.
        if shown.memory && !self.shown.memory {
            self.next[MAIN] = 0.0;
            self.next[QUOTA] = 0.0;
        }
        if shown.rail && !self.shown.rail {
            self.code.ask(ctx);
        }
        self.shown = shown;
        self.land(now);
        if ctx.engine().is_running() {
            self.ask_due(ctx, now);
            self.land(now);
            let wait = self.next[MAIN].min(self.next[METER]).min(self.next[QUOTA]) - now;
            egui.request_repaint_after(Duration::from_secs_f64(wait.max(0.25)));
        }
        self.flush(ctx, egui);
    }

    fn flush(&mut self, ctx: &AreaCtx<'_>, egui: &Context) {
        if !self.toasts.is_empty() {
            egui.request_repaint();
        }
        for t in self.toasts.drain(..) {
            ctx.toast(t);
        }
    }

    fn ask_due(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        let shown = self.shown;
        if now >= self.next[MAIN] {
            self.next[MAIN] = now + BEAT_S;
            self.memory.ask(ctx);
            if shown.memory {
                self.ledger.ask(ctx);
                // The cached count; git runs only when the lines tile is pressed.
                self.code.ask(ctx);
            }
        }
        if now >= self.next[METER] {
            self.next[METER] = now + if self.hidden { HIDDEN_USAGE_S } else { USAGE_S };
            self.usage.ask(ctx);
        }
        if now >= self.next[QUOTA] {
            self.next[QUOTA] = now + BUDGET_S;
            self.budget.ask(ctx);
            self.auth.ask(ctx);
            if shown.memory {
                self.limits.ask(ctx);
            }
        }
    }

    /// Carries out a press.
    pub(crate) fn act(&mut self, what: Do, ctx: &AreaCtx<'_>, egui: &Context) {
        match what {
            Do::CountLines => {
                if !self.counting {
                    self.counting = true;
                    self.code
                        .send(ctx, EngineCall::get("/api/code-activity?count=1"));
                }
            }
            Do::RefreshBudget => {
                self.manual = true;
                self.budget.ask(ctx);
                self.auth.ask(ctx);
                self.limits
                    .send(ctx, EngineCall::get("/api/ratelimits?force=1"));
                self.next[QUOTA] = ctx.time() + BUDGET_S;
            }
            Do::RefreshUsage => {
                self.usage.ask(ctx);
                self.next[METER] = ctx.time() + USAGE_S;
            }
            Do::Probe(on) => {
                self.probe.send(
                    ctx,
                    EngineCall::post("/api/ratelimits", json!({ "enabled": on }).to_string()),
                );
            }
        }
        egui.request_repaint();
    }

    /// The Memory tab.
    pub(crate) fn tab_ui(&mut self, ui: &mut Ui, p: &Palette, model: &str) -> Vec<Do> {
        let mut acts = Vec::new();
        self.memory_tab(ui, p, model, &mut acts);
        acts
    }
}
