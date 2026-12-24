// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/token_meter.ts` (P-TOKENS.1): the data behind the composer's token
//! popover. Provider figures stay unknown until a `usage` event arrives; the output count is a
//! local estimate; a per-call context delta is attribution. An unreported figure renders "not
//! reported", never 0. [`meter_popover_ui`] draws the rows verbatim.

use egui::{Grid, RichText, Ui};
use lucid_base::number::to_fixed;
use lucid_ui_kit::theme::Palette;

use super::{Tone, js_num, js_round};

/// Tool rows kept.
pub const TOOLS_MAX: usize = 60;
const NOT_REPORTED: &str = "not reported";
const PROVIDER_HINT: &str = "The provider has not reported this over ACP yet, so this build is not claiming a number. Unknown is not zero.";
const ESTIMATE_HINT: &str = "Local estimate: the provider does not report per-turn output tokens on this path, so the renderer counts the streamed text itself. This is an estimate, not a provider figure.";
const HEALTH_HINT: &str =
    "How many times the harness noticed this session go quiet and checked on it for you.";
const DELTA_HINT: &str = "The duration is measured locally. The context figure is ATTRIBUTED: it is the window growth between the usage sample before this call and the one after it, not a per-call number the provider sent.";
const DELTA_NONE_HINT: &str = "No two usage samples bracket this call, so its context growth is unknown. Unknown is not zero, so this row does not claim a number.";
const MODEL_EMPTY_HINT: &str = "The usage ledger has no per-model rows yet, so this build is not claiming any spend per model.";
const MODEL_UNNAMED_HINT: &str = "The usage ledger did not name the model these figures belong to, so they cannot be attributed to one.";

/// One tool call's spend.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpend {
    /// Call id.
    pub id: String,
    /// Tool name.
    pub name: String,
    /// Title detail.
    pub detail: String,
    /// Start (ms).
    pub started_at: f64,
    /// End, once settled.
    pub ended_at: Option<f64>,
    /// Attributed context growth.
    pub ctx_delta: Option<f64>,
    /// It failed.
    pub failed: bool,
    ctx_at_start: Option<f64>,
    samples_at_start: u32,
}

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolOutcome {
    /// It succeeded (or did not say).
    Done,
    /// It failed.
    Failed,
}

/// The meter.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterState {
    /// Context fill (measured).
    pub ctx_tokens: Option<f64>,
    /// Window (measured).
    pub ctx_size: Option<f64>,
    /// Cost USD (measured).
    pub cost_usd: Option<f64>,
    /// Output estimate.
    pub out_tokens: f64,
    /// Turns.
    pub turns: u32,
    /// Tool calls.
    pub tool_calls: u32,
    /// Failed tool calls.
    pub tool_failures: u32,
    /// Health checks.
    pub health_checks: u32,
    /// Usage samples seen.
    pub usage_samples: u32,
    /// Recent calls, oldest first.
    pub tools: Vec<ToolSpend>,
    /// Start.
    pub started_at: f64,
    /// Last event.
    pub last_at: f64,
}

fn count(v: Option<f64>) -> Option<f64> {
    v.filter(|n| n.is_finite() && *n >= 0.0).map(js_round)
}

fn money(v: Option<f64>) -> Option<f64> {
    v.filter(|n| n.is_finite() && *n >= 0.0)
}

fn at(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

fn ctx_pct(used: Option<f64>, size: Option<f64>) -> Option<f64> {
    let (u, s) = (used?, size.filter(|s| *s > 0.0)?);
    Some(js_round(u / s * 100.0).clamp(0.0, 100.0))
}

fn pct_tone(pct: Option<f64>) -> Tone {
    match pct {
        Some(p) if p >= 90.0 => Tone::Bad,
        Some(p) if p >= 75.0 => Tone::Warn,
        _ => Tone::Good,
    }
}

impl MeterState {
    /// A cold meter (also the reset for a new session).
    pub fn new(now: f64) -> Self {
        let t = at(now, 0.0);
        Self {
            ctx_tokens: None,
            ctx_size: None,
            cost_usd: None,
            out_tokens: 0.0,
            turns: 0,
            tool_calls: 0,
            tool_failures: 0,
            health_checks: 0,
            usage_samples: 0,
            tools: Vec::new(),
            started_at: t,
            last_at: t,
        }
    }

    /// A `usage` event; `None` fields are absent or unusable.
    pub fn on_usage(&mut self, used: Option<f64>, size: Option<f64>, cost: Option<f64>, now: f64) {
        let (used, size, cost) = (count(used), count(size), money(cost));
        if used.is_none() && size.is_none() && cost.is_none() {
            return;
        }
        let ctx = used.or(self.ctx_tokens);
        self.ctx_tokens = ctx;
        self.ctx_size = size.or(self.ctx_size);
        self.cost_usd = cost.or(self.cost_usd);
        self.usage_samples += 1;
        if let Some(c) = ctx {
            for s in &mut self.tools {
                if s.ended_at.is_some()
                    && s.ctx_delta.is_none()
                    && let Some(start) = s.ctx_at_start
                {
                    s.ctx_delta = Some(c - start);
                }
            }
        }
        self.last_at = at(now, self.last_at);
    }

    /// A tool call started.
    pub fn on_tool_start(&mut self, id: &str, name: &str, detail: &str, now: f64) {
        let t = at(now, self.last_at);
        self.tools.push(ToolSpend {
            id: id.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            started_at: t,
            ended_at: None,
            ctx_delta: None,
            failed: false,
            ctx_at_start: self.ctx_tokens,
            samples_at_start: self.usage_samples,
        });
        if self.tools.len() > TOOLS_MAX {
            let extra = self.tools.len() - TOOLS_MAX;
            self.tools.drain(..extra);
        }
        self.tool_calls += 1;
        self.last_at = t;
    }

    /// A tool call ended; an unknown id is dropped.
    pub fn on_tool_end(&mut self, id: &str, now: f64, outcome: ToolOutcome) {
        let failed = outcome == ToolOutcome::Failed;
        let Some(i) = self
            .tools
            .iter()
            .rposition(|s| s.id == id && s.ended_at.is_none())
        else {
            return;
        };
        let t = at(now, self.last_at);
        let (ctx, samples) = (self.ctx_tokens, self.usage_samples);
        let s = &mut self.tools[i];
        s.ended_at = Some(t.max(s.started_at));
        s.failed = failed;
        if let (Some(start), Some(c)) = (s.ctx_at_start, ctx)
            && samples > s.samples_at_start
        {
            s.ctx_delta = Some(c - start);
        }
        if failed {
            self.tool_failures += 1;
        }
        self.last_at = t;
    }

    /// The cumulative local output estimate (replaces, not adds).
    pub fn on_output(&mut self, total: f64, now: f64) {
        if let Some(n) = count(Some(total)) {
            self.out_tokens = n;
            self.last_at = at(now, self.last_at);
        }
    }

    /// A harness health check.
    pub fn on_health(&mut self, now: f64) {
        self.health_checks += 1;
        self.last_at = at(now, self.last_at);
    }

    /// A turn ended.
    pub fn on_turn_end(&mut self, now: f64) {
        self.turns += 1;
        self.last_at = at(now, self.last_at);
    }
}

/// A popover row, drawn verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeterRow {
    /// Label.
    pub label: String,
    /// Value.
    pub value: String,
    /// Hover explanation (always set when unmeasured).
    pub hint: Option<&'static str>,
    /// A provider figure.
    pub measured: bool,
    /// Tone.
    pub tone: Option<Tone>,
}

/// Whether a row's figure came from the provider.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Src {
    Measured,
    Unmeasured,
}

fn row(
    label: &str,
    value: String,
    src: Src,
    hint: Option<&'static str>,
    tone: Option<Tone>,
) -> MeterRow {
    MeterRow {
        label: label.to_owned(),
        value,
        hint,
        measured: src == Src::Measured,
        tone,
    }
}

/// The headline rows.
pub fn meter_rows(m: &MeterState) -> Vec<MeterRow> {
    let pct = ctx_pct(m.ctx_tokens, m.ctx_size);
    let nr = || NOT_REPORTED.to_owned();
    let mut rows = vec![match m.ctx_tokens {
        None => row(
            "Context used",
            nr(),
            Src::Unmeasured,
            Some(PROVIDER_HINT),
            None,
        ),
        Some(c) => row(
            "Context used",
            match m.ctx_size {
                None => js_num(c),
                Some(s) => format!(
                    "{} / {}{}",
                    js_num(c),
                    js_num(s),
                    pct.map(|p| format!(" ({}%)", js_num(p)))
                        .unwrap_or_default()
                ),
            },
            Src::Measured,
            None,
            Some(pct_tone(pct)),
        ),
    }];
    rows.push(match m.ctx_size {
        None => row(
            "Context window",
            nr(),
            Src::Unmeasured,
            Some(PROVIDER_HINT),
            None,
        ),
        Some(s) => row(
            "Context window",
            fmt_tokens(Some(s)),
            Src::Measured,
            None,
            None,
        ),
    });
    rows.push(row(
        "Output (estimated)",
        if m.out_tokens > 0.0 {
            fmt_tokens(Some(m.out_tokens))
        } else {
            "none yet".to_owned()
        },
        Src::Unmeasured,
        Some(ESTIMATE_HINT),
        None,
    ));
    rows.push(match m.cost_usd {
        None => row("Cost", nr(), Src::Unmeasured, Some(PROVIDER_HINT), None),
        Some(c) => row("Cost", fmt_usd(Some(c)), Src::Measured, None, None),
    });
    rows.push(row("Turns", m.turns.to_string(), Src::Measured, None, None));
    rows.push(row(
        "Tool calls",
        if m.tool_failures > 0 {
            format!("{} ({} failed)", m.tool_calls, m.tool_failures)
        } else {
            m.tool_calls.to_string()
        },
        Src::Measured,
        None,
        Some(if m.tool_failures > 0 {
            Tone::Bad
        } else {
            Tone::Good
        }),
    ));
    rows.push(row(
        "Health checks",
        m.health_checks.to_string(),
        Src::Measured,
        Some(HEALTH_HINT),
        None,
    ));
    rows
}

fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One row per tool call, newest first.
pub fn tool_rows(m: &MeterState) -> Vec<MeterRow> {
    m.tools
        .iter()
        .rev()
        .map(|s| {
            let name = flat(&s.name);
            let name = if name.is_empty() {
                "tool".to_owned()
            } else {
                name
            };
            let detail = flat(&s.detail);
            let label = if detail.is_empty() {
                name
            } else {
                format!("{name}: {detail}")
            };
            let dur = fmt_ms(s.ended_at.map(|e| e - s.started_at));
            let ctx = s.ctx_delta.map_or_else(
                || "context growth not attributed".to_owned(),
                |d| {
                    format!(
                        "context {}{}",
                        if d < 0.0 { "-" } else { "+" },
                        fmt_tokens(Some(d.abs()))
                    )
                },
            );
            MeterRow {
                label,
                value: format!("{dur}, {ctx}"),
                hint: Some(if s.ctx_delta.is_none() {
                    DELTA_NONE_HINT
                } else {
                    DELTA_HINT
                }),
                measured: false,
                tone: Some(if s.failed { Tone::Bad } else { Tone::Good }),
            }
        })
        .collect()
}

/// A per-model rollup from `/api/usage`.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSpend {
    /// Model name ("" when unnamed).
    pub model: String,
    /// Input tokens.
    pub in_tokens: Option<f64>,
    /// Output tokens.
    pub out_tokens: Option<f64>,
    /// Cost.
    pub cost_usd: Option<f64>,
    /// Turns.
    pub turns: Option<f64>,
}

/// Per-model rows; unnamed figures are not attributed.
pub fn model_rows(spend: &[ModelSpend]) -> Vec<MeterRow> {
    if spend.is_empty() {
        return vec![row(
            "Per-model spend",
            "not recorded yet".to_owned(),
            Src::Unmeasured,
            Some(MODEL_EMPTY_HINT),
            None,
        )];
    }
    spend
        .iter()
        .map(|s| {
            let turns = count(s.turns);
            let value = format!(
                "in {}, out {}, {}, {}",
                fmt_tokens(count(s.in_tokens)),
                fmt_tokens(count(s.out_tokens)),
                fmt_usd(money(s.cost_usd)),
                turns.map_or_else(
                    || "turns not reported".to_owned(),
                    |t| format!(
                        "{} {}",
                        js_num(t),
                        if (t - 1.0).abs() < f64::EPSILON {
                            "turn"
                        } else {
                            "turns"
                        }
                    )
                )
            );
            let name = flat(&s.model);
            if name.is_empty() {
                row(
                    "unknown model",
                    value,
                    Src::Unmeasured,
                    Some(MODEL_UNNAMED_HINT),
                    None,
                )
            } else {
                row(&name, value, Src::Measured, None, None)
            }
        })
        .collect()
}

/// The button's glance state.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterBadge {
    /// Fill percent.
    pub pct: Option<f64>,
    /// Label.
    pub label: String,
    /// Tone.
    pub tone: Tone,
}

/// The badge: warn at 75%, danger at 90%.
pub fn meter_badge(m: &MeterState) -> MeterBadge {
    let pct = ctx_pct(m.ctx_tokens, m.ctx_size);
    MeterBadge {
        pct,
        label: pct.map_or_else(
            || format!("Context {NOT_REPORTED}"),
            |p| format!("Context {}%", js_num(p)),
        ),
        tone: pct_tone(pct),
    }
}

/// 1234 -> "1.2k"; `None` -> "not reported".
pub fn fmt_tokens(n: Option<f64>) -> String {
    match n {
        Some(n) if n.is_finite() => {
            if n < 0.0 {
                "0".to_owned()
            } else if n < 1000.0 {
                js_num(js_round(n))
            } else if n < 999_950.0 {
                format!("{}k", to_fixed(n / 1000.0, 1))
            } else {
                format!("{}M", to_fixed(n / 1_000_000.0, 1))
            }
        }
        _ => NOT_REPORTED.to_owned(),
    }
}

/// USD; under a cent but above zero reads "< $0.01".
pub fn fmt_usd(n: Option<f64>) -> String {
    match n {
        Some(n) if n.is_finite() && n >= 0.0 => {
            if n > 0.0 && n < 0.005 {
                "< $0.01".to_owned()
            } else {
                format!("${}", to_fixed(n, 2))
            }
        }
        _ => NOT_REPORTED.to_owned(),
    }
}

/// Duration; `None` is "running".
pub fn fmt_ms(ms: Option<f64>) -> String {
    let Some(ms) = ms else {
        return "running".to_owned();
    };
    if !ms.is_finite() || ms < 0.0 {
        return NOT_REPORTED.to_owned();
    }
    if ms < 1000.0 {
        return format!("{}ms", js_num(js_round(ms)));
    }
    if ms < 60_000.0 {
        return format!("{}s", to_fixed(ms / 1000.0, 1));
    }
    let total = js_round(ms / 1000.0);
    format!(
        "{}m {}s",
        js_num((total / 60.0).floor()),
        js_num(total % 60.0)
    )
}

/// The popover body: headline rows, then tool rows; unmeasured values are italic with their hint.
pub fn meter_popover_ui(ui: &mut Ui, p: &Palette, m: &MeterState) {
    let draw = |ui: &mut Ui, id: &str, rows: &[MeterRow]| {
        Grid::new(id)
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                for r in rows {
                    ui.add(egui::Label::new(r.label.as_str()).truncate());
                    let mut t = RichText::new(r.value.as_str());
                    if !r.measured {
                        t = t.italics();
                    }
                    if let Some(tone) = r.tone.filter(|t| *t != Tone::Good) {
                        t = t.color(tone.color(p, ui));
                    }
                    let resp = ui.add(egui::Label::new(t).truncate());
                    if let Some(h) = r.hint {
                        resp.on_hover_text(h);
                    }
                    ui.end_row();
                }
            });
    };
    draw(ui, "meter-rows", &meter_rows(m));
    let tools = tool_rows(m);
    if !tools.is_empty() {
        ui.separator();
        draw(ui, "meter-tools", &tools);
    }
}
