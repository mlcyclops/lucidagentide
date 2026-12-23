// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Memory tab (`memoryHtml`, `ledgerSplit`, `aiLocBody`, `budgetBody` in app.ts).

use std::collections::BTreeMap;

use egui::{Checkbox, Ui};
use lucid_api::personal::MemoryBudget;
use lucid_api::personal::{MemoryHarness, MemorySession};
use lucid_api::providers::{ModelUsage, RateLimits};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::{age_str, fmt_num, fmt_usd, good_color, load_color};
use lucid_ui_kit::widgets::{button, tooltip};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::draw::{
    Cell, Col, accordion, card, chip, empty, gauge, line, mono, prose, skeleton, spark, table, text,
};
use super::{Do, Panels};
use crate::areas::providers::picker::clean_model_name;
use crate::areas::settings::security::budget_gate::{budget_window_state, provider_keywords};

/// A part of the snapshot: `Err` when the engine sent something that cannot be read, so it
/// never reads as "none".
type Part<T> = Result<Option<T>, ()>;

fn part<T: DeserializeOwned>(data: &mut Value, key: &str) -> Part<T> {
    match data.get_mut(key).map(Value::take) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v).map(Some).map_err(|_| ()),
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct AiTotals {
    added: f64,
    removed: f64,
    edits: f64,
    models: u64,
    repos: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AiRow {
    model: String,
    added: f64,
    removed: f64,
    #[serde(default)]
    edits: f64,
    #[serde(default)]
    repo: String,
    #[serde(default)]
    identity: String,
    #[serde(default)]
    identity_source: String,
}

/// `AiLocSummaryShape` of `desktop/ailoc_read.ts`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AiLoc {
    totals: AiTotals,
    by_model: Vec<AiRow>,
    rows: Vec<AiRow>,
    identities: Vec<String>,
}

/// `GET /api/memory`, part by part.
#[derive(Debug)]
pub(super) struct Snapshot {
    pub(super) session: Part<MemorySession>,
    compaction: Part<BTreeMap<String, String>>,
    pub(super) budgets: Part<Vec<MemoryBudget>>,
    harness: Part<MemoryHarness>,
    ai: Part<AiLoc>,
    /// Context tokens in use and the window's size, when the session reports both.
    pub(super) fill: Option<(f64, f64)>,
}

pub(super) fn parse(mut data: Value) -> Option<Snapshot> {
    if !data.is_object() {
        return None;
    }
    let fill = data.get("session").and_then(|s| {
        let n = |k: &str| s.get(k).and_then(Value::as_f64);
        Some((n("current")?, n("window").filter(|w| *w > 0.0)?))
    });
    Some(Snapshot {
        fill,
        session: part(&mut data, "session"),
        compaction: part(&mut data, "compaction"),
        budgets: part(&mut data, "budgets"),
        harness: part(&mut data, "harness"),
        ai: part(&mut data, "aiLoc"),
    })
}

/// A count as a float, for display.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "token counts stay far below 2^52"
)]
pub(super) fn count(n: u64) -> f64 {
    n as f64
}

fn percent(f: f64) -> String {
    format!("{:.0}%", f * 100.0)
}

/// `loadColor`/`goodColor` answer `var(--x)`; the token is `x`.
pub(super) fn token(var: &'static str) -> &'static str {
    var.trim_start_matches("var(--").trim_end_matches(')')
}

/// `cleanModelName(prettyModel(id))`: the id without its provider.
fn model_name(id: &str) -> &str {
    clean_model_name(id.rsplit('/').next().unwrap_or(id))
}

fn unreadable(ui: &mut Ui, p: &Palette, what: &str) {
    empty(
        ui,
        p,
        &format!("The engine sent {what} this version cannot read."),
    );
}

const MODEL_COLS: &[Col] = &[
    ("model", 2.6, false),
    ("turns", 1.0, true),
    ("tokens", 1.2, true),
    ("cost", 1.2, true),
    ("saved", 1.2, true),
    ("cache", 1.0, true),
];

fn model_row(m: &ModelUsage) -> Vec<Cell> {
    let saved = if m.savings > 0.0 {
        fmt_usd(m.savings)
    } else {
        "-".to_owned()
    };
    vec![
        (model_name(&m.model).to_owned(), "txt-2"),
        (m.turns.to_string(), "txt-2"),
        (fmt_num(m.tokens.total), "txt-2"),
        (fmt_usd(m.cost.total), "txt-2"),
        (saved, "txt-2"),
        (percent(m.cache_hit_rate), "txt-2"),
    ]
}

/// A label at the left, a figure at the right (`.lc-row`).
fn ledger_row(ui: &mut Ui, p: &Palette, name: &str, value: &str, ink: &str, badge: Option<&str>) {
    ui.horizontal(|ui| {
        line(ui, text(p, name, 12.0, "txt-3"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(b) = badge {
                line(ui, text(p, b, 10.0, "green").strong());
            }
            line(ui, mono(p, value, 13.0, ink).strong());
        });
    });
}

impl Panels {
    /// The cross-model ledger: the card and the top model always, the rest folded.
    fn ledger(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(led) = self.ledger.value.as_ref() else {
            if self.ledger.failed {
                empty(ui, p, "The engine did not return the cost ledger.");
            }
            return;
        };
        let Some(first) = led.models.first() else {
            return;
        };
        let t = &led.totals;
        let full = t.cost + t.savings;
        let saved = if full > 0.0 { t.savings / full } else { 0.0 };
        card(ui, p, "bg-2", |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ledger_row(ui, p, "spend · all models", &fmt_usd(t.cost), "txt", None);
            ledger_row(
                ui,
                p,
                "est. cache savings",
                &fmt_usd(t.savings),
                "green",
                Some(&format!("{} off full price", percent(saved))),
            );
            ledger_row(
                ui,
                p,
                "cache hit-rate",
                &percent(t.cache_hit_rate),
                token(good_color(t.cache_hit_rate)),
                None,
            );
            // ADR-0030: repo activity, not AI authorship. Nothing without a count.
            if let Some(ca) = self.code.value.as_ref().filter(|c| c.totals.files > 0) {
                let files = ca.totals.files;
                ledger_row(
                    ui,
                    p,
                    &format!("workspace activity · {}", ca.month),
                    &format!(
                        "+{} / -{}",
                        fmt_num(count(ca.totals.added)),
                        fmt_num(count(ca.totals.deleted))
                    ),
                    "txt",
                    Some(&format!(
                        "{} file{}",
                        fmt_num(count(files)),
                        if files == 1 { "" } else { "s" }
                    )),
                );
            }
            ui.separator();
            let local = led.by_source.local.cost;
            let source = if local > 0.0 {
                format!("local {}", fmt_usd(local))
            } else {
                "all provider/subscription".to_owned()
            };
            let foot = format!(
                "{} tokens · {} turns · {} models · {} sessions · {source}",
                fmt_num(t.tokens),
                t.turns,
                led.models.len(),
                t.sessions
            );
            prose(ui, p, &foot, 10.5, "txt-3");
            if led.truncated {
                let warn = format!("showing the {} most recent sessions", led.files);
                prose(ui, p, &warn, 10.5, "amber");
            }
        });
        table(ui, p, MODEL_COLS, &[model_row(first)]);
        if led.models.len() > 1 {
            let more = led.models.len() - 1;
            let rows: Vec<_> = led.models[1..].iter().map(model_row).collect();
            accordion(
                ui,
                p,
                &mut self.open,
                "mem.ledger",
                (
                    "Cost & savings ledger",
                    &format!("{more} more models"),
                    Some(&more.to_string()),
                ),
                |ui| table(ui, p, MODEL_COLS, &rows),
            );
        }
    }

    fn ai_code(&mut self, ui: &mut Ui, p: &Palette) {
        let Some(ai) = self.memory.value.as_ref().map(|m| &m.ai) else {
            return;
        };
        let (sub, count_badge) = match ai {
            Ok(Some(a)) => (
                format!(
                    "+{} / \u{2212}{} lines",
                    fmt_num(a.totals.added),
                    fmt_num(a.totals.removed)
                ),
                Some(a.totals.models.to_string()),
            ),
            Ok(None) => ("none yet".to_owned(), None),
            Err(()) => ("unreadable".to_owned(), None),
        };
        let head = accordion(
            ui,
            p,
            &mut self.open,
            "mem.ailoc",
            ("AI-authored code", &sub, count_badge.as_deref()),
            |ui| match ai {
                Ok(Some(a)) => ai_body(ui, p, a),
                Ok(None) => empty(
                    ui,
                    p,
                    "No AI-authored lines recorded yet - they'll appear here, per model and repo, as the agent edits files through the gate.",
                ),
                Err(()) => unreadable(ui, p, "an AI-authored code record"),
            },
        );
        if std::mem::take(&mut self.reveal_ai) {
            head.scroll_to_me(Some(egui::Align::TOP));
        }
    }

    fn session(&mut self, ui: &mut Ui, p: &Palette, s: &MemorySession) {
        let window = count(s.window);
        let of = |n: u64| {
            if window > 0.0 { count(n) / window } else { 0.0 }
        };
        let used = |n: u64| format!("{} / {}", fmt_num(count(n)), fmt_num(window));
        let sub = format!("{} · {} turns", s.model, s.turns);
        accordion(
            ui,
            p,
            &mut self.open,
            "mem.context",
            ("Context window", &sub, None),
            |ui| {
                gauge(
                    ui,
                    p,
                    "current",
                    of(s.current),
                    token(load_color(of(s.current))),
                    &used(s.current),
                );
                gauge(
                    ui,
                    p,
                    "peak",
                    of(s.peak),
                    token(load_color(of(s.peak))),
                    &used(s.peak),
                );
                let turns: Vec<f64> = s.prompts.iter().map(|n| count(*n)).collect();
                spark(ui, p, &turns);
                line(ui, text(p, "prompt tokens per turn", 11.5, "txt-3"));
            },
        );
        let c = &s.cache;
        accordion(
            ui,
            p,
            &mut self.open,
            "mem.cache",
            (
                "Prompt-cache savings",
                "more reuse = lower token cost",
                None,
            ),
            |ui| {
                gauge(ui, p, "cached input", c.hit, token(good_color(c.hit)), "");
                ui.horizontal_wrapped(|ui| {
                    for (name, value, tip) in [
                        (
                            "cached",
                            fmt_num(count(c.read)),
                            "Input tokens served from cache, billed at ~10% of full price",
                        ),
                        (
                            "cache-build",
                            fmt_num(count(c.write)),
                            "New tokens written into the cache (full price once, then reused)",
                        ),
                        (
                            "full-price",
                            fmt_num(count(c.fresh)),
                            "Uncached input, billed at full price",
                        ),
                        ("spend", fmt_usd(s.cost), ""),
                    ] {
                        let r = chip(ui, p, name, &value, "txt");
                        if !tip.is_empty() {
                            tooltip(r, tip);
                        }
                    }
                });
            },
        );
    }

    fn budgets(&mut self, ui: &mut Ui, p: &Palette, model: &str, acts: &mut Vec<Do>) {
        // A manual or five-minute read of `/api/budget` overrides the snapshot's until it polls again.
        let rows = super::rows_of(self.budget_newer, &self.memory, &self.budget);
        if rows.is_empty() {
            return;
        }
        let keywords = provider_keywords(model);
        let now = self.now_ms;
        let zone = self.zone.clone();
        let probed = self.limits.value.as_ref();
        let probe_failed = self.limits.failed;
        let budget_failed = self.budget.failed;
        accordion(
            ui,
            p,
            &mut self.open,
            "mem.budget",
            (
                "Provider budget",
                "usage for your current model",
                Some(&rows.len().to_string()),
            ),
            |ui| {
                ui.horizontal(|ui| {
                    if button(ui, "Refresh")
                        .on_hover_text("Re-check provider usage now")
                        .clicked()
                    {
                        acts.push(Do::RefreshBudget);
                    }
                    line(ui, text(p, "re-read cache every 5 min", 10.5, "txt-4"));
                });
                if budget_failed {
                    prose(
                        ui,
                        p,
                        "The last re-read failed. These are earlier figures.",
                        11.0,
                        "amber",
                    );
                }
                card(ui, p, "bg-2", |ui| {
                    prose(
                        ui,
                        p,
                        "Subscription plan: unknown. Reports are cached; sample time and account identity are not supplied. Remaining is estimated from cached usage, not a live balance. A passed reset does not confirm replenishment. Check the provider's usage page for current allowance.",
                        11.5,
                        "txt-3",
                    );
                });
                let active = |label: &str| {
                    let l = label.to_lowercase();
                    keywords.iter().any(|k| l.contains(k.as_str()))
                };
                for b in rows {
                    budget_card(ui, p, b, active(&b.label), now, &zone);
                }
                live_limits(ui, p, probed, probe_failed, now, acts);
            },
        );
    }

    /// The whole tab.
    pub(super) fn memory_tab(&mut self, ui: &mut Ui, p: &Palette, model: &str, acts: &mut Vec<Do>) {
        ui.spacing_mut().item_spacing.y = 10.0;
        if self.memory.value.is_none() && self.ledger.value.is_none() {
            if self.memory.failed {
                empty(
                    ui,
                    p,
                    "The engine did not answer. Memory will be read again.",
                );
            } else {
                skeleton(ui, p);
            }
            return;
        }
        if self.memory.failed {
            line(
                ui,
                text(
                    p,
                    "The engine did not answer. These are earlier figures.",
                    11.0,
                    "amber",
                ),
            );
        }
        self.ledger(ui, p);
        self.ai_code(ui, p);
        let Some(snapshot) = self.memory.value.take() else {
            empty(ui, p, "The engine did not return the session.");
            return;
        };
        match &snapshot.session {
            Ok(Some(s)) => self.session(ui, p, s),
            Ok(None)
                if self
                    .ledger
                    .value
                    .as_ref()
                    .is_none_or(|l| l.models.is_empty()) =>
            {
                empty(
                    ui,
                    p,
                    "No omp session transcript yet - launch omp and send a message.",
                );
            }
            Ok(None) => {}
            Err(()) => unreadable(ui, p, "a session"),
        }
        self.compaction(ui, p, &snapshot.compaction);
        // `budgets` reads the snapshot again.
        self.memory.value = Some(snapshot);
        self.budgets(ui, p, model, acts);
        if self
            .memory
            .value
            .as_ref()
            .is_some_and(|m| m.budgets.is_err())
        {
            unreadable(ui, p, "a provider budget");
        }
        if let Some(m) = self.memory.value.take() {
            self.layers(ui, p, &m.harness);
            self.memory.value = Some(m);
        }
    }

    fn compaction(&mut self, ui: &mut Ui, p: &Palette, part: &Part<BTreeMap<String, String>>) {
        match part {
            Ok(Some(c)) => {
                let rows: Vec<Vec<Cell>> = c
                    .iter()
                    .map(|(k, v)| vec![(k.clone(), "txt-2"), (v.clone(), "txt-2")])
                    .collect();
                accordion(
                    ui,
                    p,
                    &mut self.open,
                    "mem.compaction",
                    ("Compaction policy", "keeps context bounded", None),
                    |ui| {
                        table(
                            ui,
                            p,
                            &[("setting", 1.0, false), ("value", 1.0, false)],
                            &rows,
                        );
                    },
                );
            }
            Ok(None) => {}
            Err(()) => unreadable(ui, p, "a compaction policy"),
        }
    }

    fn layers(&mut self, ui: &mut Ui, p: &Palette, part: &Part<MemoryHarness>) {
        match part {
            Ok(Some(h)) => {
                accordion(
                    ui,
                    p,
                    &mut self.open,
                    "mem.layers",
                    ("Memory layers", "working · archive · semantic", None),
                    |ui| layers_body(ui, p, h),
                );
            }
            Ok(None) => empty(
                ui,
                p,
                "No harness memory yet - the memory layers fill in once the security gate records activity in a session.",
            ),
            Err(()) => unreadable(ui, p, "memory layers"),
        }
    }
}

fn layers_body(ui: &mut Ui, p: &Palette, h: &MemoryHarness) {
    let layers: Vec<Vec<Cell>> = h
        .layers
        .iter()
        .map(|l| {
            vec![
                (l.layer.clone(), "txt-2"),
                (l.rows.clone(), "txt-2"),
                (l.detail.clone(), "txt-2"),
            ]
        })
        .collect();
    table(
        ui,
        p,
        &[
            ("layer", 1.0, false),
            ("rows", 0.8, false),
            ("detail", 2.2, false),
        ],
        &layers,
    );
    ui.horizontal_wrapped(|ui| {
        chip(ui, p, "promoted", &h.gate.promoted.to_string(), "green");
        chip(ui, p, "blocked", &h.gate.blocked.to_string(), "red");
    });
    if h.facts.is_empty() {
        return;
    }
    let facts: Vec<Vec<Cell>> = h
        .facts
        .iter()
        .map(|f| {
            let ink = match f.trust_label.as_str() {
                "trusted" => "green-txt",
                "untrusted" => "blue-txt",
                "suspicious" => "amber-txt",
                "quarantined" => "red-txt",
                _ => "txt-2",
            };
            vec![
                (f.entity.clone(), "txt-2"),
                (f.statement.clone(), "txt-2"),
                (f.trust_label.clone(), ink),
            ]
        })
        .collect();
    table(
        ui,
        p,
        &[
            ("entity", 1.0, false),
            ("statement", 2.4, false),
            ("trust", 1.0, false),
        ],
        &facts,
    );
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller holds as a bool"
)]
fn budget_card(
    ui: &mut Ui,
    p: &Palette,
    b: &MemoryBudget,
    on: bool,
    now: f64,
    zone: &jiff::tz::TimeZone,
) {
    let w = budget_window_state(b.used, b.resets_at.map(count), now);
    let used = if (0.0..=1.0).contains(&b.used) {
        percent(b.used)
    } else {
        "unknown".to_owned()
    };
    let left = w
        .remaining_percent
        .map_or_else(|| "unknown".to_owned(), |r| format!("about {r:.0}%"));
    let reset = w.resets_at.map_or_else(
        || "unknown".to_owned(),
        |at| {
            let when = super::local_time(at, zone);
            if w.expired {
                format!("{when} (passed; replenishment not confirmed)")
            } else {
                format!("{when} ({})", age_str(Some(at), now))
            }
        },
    );
    card(ui, p, if on { "bg-3" } else { "bg-2" }, |ui| {
        if on {
            line(ui, text(p, "CURRENT MODEL", 9.5, "accent-2").strong())
                .on_hover_text("Provider for your current model");
        }
        line(ui, text(p, b.label.clone(), 12.0, "txt").strong());
        line(
            ui,
            text(
                p,
                format!("Cached used: {used} · Estimated remaining: {left}"),
                11.5,
                "txt-2",
            ),
        );
        let status = if b.status.is_empty() {
            "unknown"
        } else {
            &b.status
        };
        line(ui, text(p, format!("Status: {status}"), 11.5, "txt-3"));
        line(
            ui,
            text(p, format!("Reported reset: {reset}"), 11.5, "txt-3"),
        );
    });
}

/// The opt-in live API-key readings and their switch.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller holds as a bool"
)]
fn live_limits(
    ui: &mut Ui,
    p: &Palette,
    probed: Option<&RateLimits>,
    failed: bool,
    now: f64,
    acts: &mut Vec<Do>,
) {
    for l in probed.map_or(&[][..], |r| &r.limits) {
        line(ui, text(p, "API KEY · LIVE", 9.5, "cyan").strong())
            .on_hover_text("Live from the provider's rate-limit headers (API key)");
        let value = format!(
            "{} left · resets {}",
            fmt_num(l.remaining),
            age_str(l.resets_at, now)
        );
        gauge(ui, p, &l.label, l.used, token(load_color(l.used)), "");
        line(ui, text(p, value, 11.0, "txt-4"));
    }
    if failed {
        prose(
            ui,
            p,
            "The engine did not answer about the live probe.",
            11.0,
            "amber",
        );
    }
    // The box shows what the engine holds; without its answer there is none to show.
    if let Some(r) = probed {
        let mut on = r.enabled;
        let resp = ui.add(Checkbox::new(
            &mut on,
            text(p, "Live API-key probe", 11.5, "txt-2"),
        ));
        let resp = tooltip(
            resp,
            "Live rate-limit probe|For providers set with an API KEY (Anthropic / OpenAI), read the real remaining limit from response headers. Off by default - each check makes one tiny request (a token or two). Your OAuth 5-hour window is already shown above and has no header to probe.",
        );
        if resp.changed() {
            acts.push(Do::Probe(on));
        }
    }
}

fn ai_body(ui: &mut Ui, p: &Palette, a: &AiLoc) {
    let t = &a.totals;
    ui.horizontal_wrapped(|ui| {
        let added = format!("+{}", fmt_num(t.added));
        tooltip(
            chip(ui, p, "added", &added, "green"),
            "Lines the AI authored (across all recorded edits)",
        );
        let removed = format!("\u{2212}{}", fmt_num(t.removed));
        tooltip(
            chip(ui, p, "removed", &removed, "red"),
            "Lines the AI removed",
        );
        chip(ui, p, "edits", &fmt_num(t.edits), "txt");
        let s = |n: u64| if n == 1 { "" } else { "s" };
        let spread = format!(
            "{} model{} · {} repo{}",
            t.models,
            s(t.models),
            t.repos,
            s(t.repos)
        );
        chip(ui, p, &spread, "", "txt");
    });
    let who = match a.identities.as_slice() {
        [one] => format!("attributed to {one}"),
        many => format!("{} contributors", many.len()),
    };
    line(ui, text(p, who, 11.5, "txt-3")).on_hover_text("The attribution identity (corporate email, or the workstation-name fallback). ADR-0030/0031.");
    let models: Vec<Vec<Cell>> = a
        .by_model
        .iter()
        .map(|m| {
            vec![
                (model_name(&m.model).to_owned(), "txt-2"),
                (format!("+{}", fmt_num(m.added)), "green"),
                (format!("\u{2212}{}", fmt_num(m.removed)), "red"),
                (fmt_num(m.edits), "txt-2"),
            ]
        })
        .collect();
    table(
        ui,
        p,
        &[
            ("model", 2.5, false),
            ("added", 1.0, true),
            ("removed", 1.0, true),
            ("edits", 0.8, true),
        ],
        &models,
    );
    if !a.rows.is_empty() {
        repo_table(ui, p, &a.rows);
    }
}

/// The top twelve rows by repo, model and identity; the repo's full path on hover.
fn repo_table(ui: &mut Ui, p: &Palette, all: &[AiRow]) {
    line(ui, text(p, "by repo · identity", 11.5, "txt-3"));
    // One table per row would lose the columns; the repo's full path rides on its own line's hover.
    let rows: Vec<Vec<Cell>> = all
        .iter()
        .take(12)
        .map(|r| {
            let base = r
                .repo
                .split(['/', '\\'])
                .rfind(|s| !s.is_empty())
                .unwrap_or(&r.repo);
            let who = if r.identity_source == "workstation" {
                format!("{} (workstation)", r.identity)
            } else {
                r.identity.clone()
            };
            vec![
                (base.to_owned(), "txt-2"),
                (model_name(&r.model).to_owned(), "txt-2"),
                (who, "txt-2"),
                (
                    format!("+{} \u{2212}{}", fmt_num(r.added), fmt_num(r.removed)),
                    "txt-2",
                ),
            ]
        })
        .collect();
    let top = ui.cursor().top();
    table(
        ui,
        p,
        &[
            ("repo", 1.3, false),
            ("model", 1.3, false),
            ("who", 1.6, false),
            ("+/\u{2212}", 1.1, true),
        ],
        &rows,
    );
    // The full path, over the repo cell.
    let mut y = top + 22.0;
    for (i, r) in all.iter().take(12).enumerate() {
        let cell = egui::Rect::from_min_size(
            egui::pos2(ui.min_rect().left(), y),
            egui::vec2(ui.available_width() * 0.24, 26.0),
        );
        ui.interact(
            cell,
            ui.scope_id().with(("ailoc-repo", i)),
            egui::Sense::hover(),
        )
        .on_hover_text(&r.repo);
        y += 26.0;
    }
}
