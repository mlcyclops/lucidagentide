// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Memory panel of the inspector (`memoryHtml`, app.ts): the cost and savings ledger over all
//! sessions, the code the AI wrote, this session's context window and prompt cache, the
//! compaction policy, the provider budgets and the memory layers.
//!
//! The snapshot is the one the frame already reads for the rail and the status bar
//! ([`super::frame`]). The ledger (`GET /api/usage`) and the month's git activity
//! (`GET /api/code-activity`) are read on the same beat, and only while the panel is drawn.
//! A read that failed says so and shows no figures.

mod budget;
mod draw;
pub(super) mod figures;

use std::collections::BTreeMap;

use egui::{Label, RichText, Ui, vec2};
use lucid_ui_kit::parts::{Tone, empty_state, fact, fact_toned, section_sub};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value, json};

use self::budget::{BudgetBox, Reports, reports_in};
use self::draw::{Gauge, Ramp, ai_loc_body, gauge, ledger_card, ledger_table, spark};
use self::figures::{
    AiLoc, UNKNOWN, added, ai_loc, ledger_row, loc_model_row, loc_repo_row, num, plain, removed,
    share, short, usd,
};
use super::frame::Frame;
use super::security::{Cell, Col, Width, cut, table};
use crate::areas::AreaCtx;
use crate::areas::providers::budgets::budgets_of;
use crate::areas::settings::fetch::{Fetch, Load, arr, b, s};

/// The sections open until the user folds them (`OPEN`, app.ts).
const OPEN: [&str; 2] = ["mem.context", "mem.cache"];
/// How many rows the "by repo" table shows.
const REPO_ROWS: usize = 12;

const UNREADABLE: &str = "The engine sent a reply LUCID could not read.";
const NO_SESSION: &str = "No omp session yet - launch omp and send a message.";
const NO_TRANSCRIPT: &str = "No omp session transcript yet - launch omp and send a message.";
const NO_CODE: &str = "No AI-authored lines recorded yet - they'll appear here, per model and \
    repo, as the agent edits files through the gate.";
const NO_LAYERS: &str = "No harness memory yet - the memory layers fill in once the security gate \
    records activity in a session.";

/// What a read holds.
#[derive(Debug, Clone, Copy)]
enum Read<'a> {
    Waiting,
    /// The call failed, or the engine refused it; why.
    Failed(&'a str),
    /// The reply's `data`.
    Ready(&'a Value),
}

fn read(load: &Load) -> Read<'_> {
    match load {
        Load::Idle | Load::Loading => Read::Waiting,
        Load::Failed(why) => Read::Failed(why),
        Load::Ready(v) => match v.get("data") {
            Some(d) if b(v, "ok") => Read::Ready(d),
            _ => Read::Failed(match s(v, "error") {
                "" => UNREADABLE,
                why => why,
            }),
        },
    }
}

/// Says that `what` is not known, and why.
fn unknown(ui: &mut Ui, what: &str, why: &str) {
    cut(ui, RichText::new(what));
    ui.add(Label::new(RichText::new(why).weak()).wrap());
}

/// What the user opened and closed.
#[derive(Debug, Default)]
struct Folds(BTreeMap<&'static str, bool>);

impl Folds {
    /// An accordion (`.acc`) with its title, the quiet line beside it and its count.
    fn section(
        &mut self,
        ui: &mut Ui,
        id: &'static str,
        (title, sub, count): (&str, &str, &str),
        body: impl FnOnce(&mut Ui),
    ) {
        let mut open = self
            .0
            .get(id)
            .copied()
            .unwrap_or_else(|| OPEN.contains(&id));
        let was = open;
        ui.push_id(id, |ui| {
            section_sub(ui, title, sub, count, &mut open, |ui| {
                // The kit's section body has no gaps of its own.
                ui.spacing_mut().item_spacing.y = 6.0;
                body(ui);
            });
        });
        if open != was {
            self.0.insert(id, open);
        }
        ui.add_space(4.0);
    }
}

/// The panel's state: its own reads, the budget actions and what the user folded.
#[derive(Debug)]
pub(super) struct MemoryPanel {
    ledger: Fetch,
    activity: Fetch,
    /// The refresh beat the two reads above are from.
    beat: Option<u64>,
    budget: BudgetBox,
    folds: Folds,
}

impl Default for MemoryPanel {
    fn default() -> Self {
        Self {
            ledger: Fetch::new("/api/usage"),
            activity: Fetch::new("/api/code-activity"),
            beat: None,
            budget: BudgetBox::default(),
            folds: Folds::default(),
        }
    }
}

impl MemoryPanel {
    /// Lands replies, reads what is due and draws the panel.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, frame: &mut Frame) {
        self.budget.land(ui, ctx, frame);
        frame.memory.poll(ctx);
        let due = self.beat.replace(frame.beat()) != Some(frame.beat());
        for own in [&mut self.ledger, &mut self.activity] {
            // A read in flight is never replaced.
            if due && !own.pending() && *own.state() != Load::Idle {
                own.reload(ctx);
            }
            own.poll(ctx);
        }

        let ledger = self.ledger(ui, ctx, frame);
        match read(frame.memory.state()) {
            Read::Waiting => cut(ui, RichText::new("Reading the current state")),
            Read::Failed(why) => unknown(ui, "Memory state is unknown.", why),
            Read::Ready(Value::Null) => {
                if ledger == Ledger::Nothing {
                    empty_state(ui, NO_SESSION);
                }
            }
            Read::Ready(d) if d.is_object() => self.snapshot(ui, ctx, frame, (d, ledger)),
            Read::Ready(_) => unknown(ui, "Memory state is unknown.", UNREADABLE),
        }
    }

    /// The ledger over all sessions: its card and top model, the other models folded away.
    fn ledger(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, frame: &Frame) -> Ledger {
        let p = ctx.palette();
        let ledger = match read(self.ledger.state()) {
            Read::Waiting => {
                cut(ui, RichText::new("Reading the cost ledger"));
                return Ledger::Nothing;
            }
            Read::Failed(why) => {
                unknown(ui, "Cost ledger is unknown.", why);
                ui.add_space(4.0);
                return Ledger::Nothing;
            }
            Read::Ready(d) => d,
        };
        let Some(models) = ledger["models"].as_array() else {
            unknown(ui, "Cost ledger is unknown.", UNREADABLE);
            ui.add_space(4.0);
            return Ledger::Nothing;
        };
        if models.is_empty() {
            return Ledger::Nothing;
        }
        let rows: Vec<_> = models
            .iter()
            .map(|m| ledger_row(m, &frame.model_label(s(m, "model"))))
            .collect();
        let (first, rest) = rows.split_at(1);
        ledger_card(ui, p, ledger, &read(self.activity.state()));
        ui.add_space(4.0);
        ledger_table(ui, p, first);
        ui.add_space(4.0);
        if !rest.is_empty() {
            let count = rest.len().to_string();
            let sub = format!("{count} more models");
            self.folds.section(
                ui,
                "mem.ledger",
                ("Cost & savings ledger", &sub, &count),
                |ui| ledger_table(ui, p, rest),
            );
        }
        Ledger::Shown
    }

    /// Everything the snapshot `d` holds.
    fn snapshot(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        frame: &Frame,
        (d, ledger): (&Value, Ledger),
    ) {
        let p = ctx.palette();
        self.code(ui, p, frame, d);
        match d.get("session") {
            Some(session) if session.is_object() => self.session(ui, p, session),
            Some(Value::Null) => {
                if ledger == Ledger::Nothing {
                    empty_state(ui, NO_TRANSCRIPT);
                    ui.add_space(4.0);
                }
            }
            _ => unknown(ui, "This session's figures are unknown.", UNREADABLE),
        }
        self.compaction(ui, p, d.get("compaction"));
        match reports_in(d) {
            Some(Read::Ready(_)) => {
                let rows = budgets_of(d).unwrap_or_default();
                let shown = Reports {
                    rows: &rows,
                    model: frame.model().0,
                    now_ms: jiff::Timestamp::now().as_duration().as_secs_f64() * 1000.0,
                };
                let count = rows.len().to_string();
                let head = (
                    "Provider budget",
                    "usage for your current model",
                    count.as_str(),
                );
                let budget = &mut self.budget;
                self.folds
                    .section(ui, "mem.budget", head, |ui| budget.body(ui, ctx, &shown));
            }
            Some(Read::Failed(why)) => unknown(ui, "Provider budget is unknown.", why),
            Some(Read::Waiting) | None => {}
        }
        self.layers(ui, p, d.get("harness"));
    }

    /// The lines the AI wrote, always listed so that the section never vanishes (ADR-0095).
    fn code(&mut self, ui: &mut Ui, p: &Palette, frame: &Frame, d: &Value) {
        const TITLE: &str = "AI-authored code";
        const ID: &str = "mem.ailoc";
        let loc = match ai_loc(d) {
            AiLoc::Nothing => {
                self.folds.section(ui, ID, (TITLE, "none yet", ""), |ui| {
                    empty_state(ui, NO_CODE);
                });
                return;
            }
            AiLoc::Unknown => {
                self.folds.section(ui, ID, (TITLE, "unknown", ""), |ui| {
                    unknown(ui, "The recorded lines are unknown.", UNREADABLE);
                });
                return;
            }
            AiLoc::Recorded(loc) => loc,
        };
        let totals = &loc["totals"];
        let sub = format!(
            "{} / {} lines",
            added(totals, "added"),
            removed(totals, "removed")
        );
        let count = plain(num(totals, "models"));
        self.folds.section(ui, ID, (TITLE, &sub, &count), |ui| {
            let label = |row: &Value| frame.model_label(s(row, "model"));
            let models: Vec<_> = arr(loc, "byModel")
                .iter()
                .map(|row| loc_model_row(row, &label(row)))
                .collect();
            let repos: Vec<_> = arr(loc, "rows")
                .iter()
                .take(REPO_ROWS)
                .map(|row| loc_repo_row(row, &label(row)))
                .collect();
            ai_loc_body(ui, p, loc, (&models, &repos));
        });
    }

    /// How full the context window is, and what the prompt cache spared.
    fn session(&mut self, ui: &mut Ui, p: &Palette, session: &Value) {
        let of = |key: &str| num(session, key);
        let model = match s(session, "model") {
            "" => UNKNOWN,
            model => model,
        };
        let sub = format!("{model} \u{b7} {} turns", plain(of("turns")));
        self.folds
            .section(ui, "mem.context", ("Context window", &sub, ""), |ui| {
                for label in ["current", "peak"] {
                    let value = format!("{} / {}", short(of(label)), short(of("window")));
                    let row = Gauge {
                        label,
                        share: share(of(label), of("window")),
                        value: &value,
                        ramp: Ramp::Load,
                    };
                    gauge(ui, p, &row);
                }
                let prompts: Option<Vec<f64>> = session["prompts"]
                    .as_array()
                    .and_then(|a| a.iter().map(Value::as_f64).collect());
                match prompts {
                    Some(prompts) => spark(ui, p, &prompts),
                    None => cut(ui, RichText::new("The turns could not be read.")),
                }
                let what = RichText::new("prompt tokens per turn").size(11.5);
                cut(ui, what.color(super::paint::color(p, "txt-2")));
            });

        let cache = &session["cache"];
        let head = ("Prompt-cache savings", "more reuse = lower token cost", "");
        self.folds.section(ui, "mem.cache", head, |ui| {
            let row = Gauge {
                label: "cached input",
                share: num(cache, "hit"),
                value: "",
                ramp: Ramp::Good,
            };
            gauge(ui, p, &row);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
                for (label, key, tip) in [
                    (
                        "cached",
                        "read",
                        "Input tokens served from cache, billed at ~10% of full price",
                    ),
                    (
                        "cache-build",
                        "write",
                        "New tokens written into the cache (full price once, then reused)",
                    ),
                    (
                        "full-price",
                        "fresh",
                        "Uncached input, billed at full price",
                    ),
                ] {
                    tooltip(fact(ui, label, &short(num(cache, key))), tip);
                }
                fact(ui, "spend", &usd(of("cost")));
            });
        });
    }

    fn compaction(&mut self, ui: &mut Ui, p: &Palette, policy: Option<&Value>) {
        let policy = match policy {
            Some(Value::Object(policy)) => policy,
            Some(Value::Null) => return,
            _ => return unknown(ui, "Compaction policy is unknown.", UNREADABLE),
        };
        let rows: Vec<_> = policy
            .iter()
            .map(|(setting, value)| json!({ "setting": setting, "value": value }))
            .collect();
        let head = ("Compaction policy", "keeps context bounded", "");
        self.folds.section(ui, "mem.compaction", head, |ui| {
            let cols = [
                Col::new("setting", "setting", Width::Flex),
                Col::new("value", "value", Width::Flex).cell(Cell::Mono),
            ];
            table(ui, p, &cols, &rows.iter().collect::<Vec<_>>(), "no rows");
        });
    }

    fn layers(&mut self, ui: &mut Ui, p: &Palette, harness: Option<&Value>) {
        let harness = match harness {
            Some(Value::Null) => {
                empty_state(ui, NO_LAYERS);
                return;
            }
            Some(harness) if harness.is_object() => harness,
            _ => return unknown(ui, "Memory layers are unknown.", UNREADABLE),
        };
        let head = (
            "Memory layers",
            "working \u{b7} archive \u{b7} semantic",
            "",
        );
        self.folds.section(ui, "mem.layers", head, |ui| {
            let Some(layers) = harness["layers"].as_array() else {
                return unknown(ui, "Memory layers are unknown.", UNREADABLE);
            };
            let cols = [
                Col::new("layer", "layer", Width::Flex),
                Col::new("rows", "rows", Width::Flex).cell(Cell::Mono),
                Col::new("detail", "detail", Width::Share(1.6)),
            ];
            table(ui, p, &cols, &layers.iter().collect::<Vec<_>>(), "no rows");
            let gate = &harness["gate"];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
                let of = |key: &str| plain(num(gate, key));
                fact_toned(ui, "promoted", &of("promoted"), Tone::Green);
                fact_toned(ui, "blocked", &of("blocked"), Tone::Red);
            });
            let facts = arr(harness, "facts");
            if !facts.is_empty() {
                let cols = [
                    Col::new("entity", "entity", Width::Flex),
                    Col::new("statement", "statement", Width::Share(1.6)),
                    Col::pill("trust_label", "trust", 94.0),
                ];
                table(ui, p, &cols, &facts.iter().collect::<Vec<_>>(), "no rows");
            }
        });
    }
}

/// Whether the ledger has something to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ledger {
    Nothing,
    Shown,
}
