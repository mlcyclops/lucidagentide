// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What earlier runs left, above the form's steps: the loop history, past After-Action Reports
//! and their viewer, stopped loops to resume, and the saved automations.

use egui::{Align, Context, Id, Key, Layout, Modifiers, RichText, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::Dialog;
use lucid_ui_kit::parts::{Button, ButtonKind, IconButton, ListRow};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, ROW_TITLE, SMALL};
use lucid_ui_kit::widgets::format::age_str;
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value as Json, json};

use super::form::{Asker, Fetch, title};
use super::wire::{self, ReportRow, Resumable, Stats};
use super::{Launch, report_ui, user_line, warn};
use crate::areas::fleet::shots::automations::{Automation, list_label, parse_list};
use crate::areas::providers::full_auto::FullAutoState;
use crate::areas::reports::{Outcome, Piece, outcome, split_outcome};
use crate::areas::{AreaCtx, EngineCall};

/// The saved automations, with what Run now needs of each.
#[derive(Debug, Default)]
struct Saved {
    list: Vec<Automation>,
    /// `(id, command, maxIters)`.
    run: Vec<(String, String, u64)>,
}

#[derive(Debug)]
struct Viewer {
    rel: String,
    badge: Option<(Outcome, String)>,
    body: Vec<Piece>,
}

const AUTO_IS_ON: &str = "Full auto is on|Each run uses every tool without asking. Click to put it back to the limits a /goal has by default.";
const AUTO_IS_OFF: &str = "Full auto is off|Each run keeps to the limits a /goal has by default. Click to let it use every tool without asking.";

/// What a press on a schedule's switch asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FullAuto {
    On,
    Off,
}

#[derive(Debug, Default)]
pub(super) struct History {
    stats: Fetch<Stats>,
    reports: Fetch<Vec<ReportRow>>,
    resumable: Fetch<Vec<Resumable>>,
    automations: Fetch<Saved>,
    viewer: Option<Viewer>,
    /// What the engine says of full auto, for the saved automations' own switch.
    pub(super) full_auto: FullAutoState,
    /// Whether the form knows the mode: nothing runs from here before.
    pub(super) mode_read: bool,
    /// The automation waiting for the risk note to be accepted.
    pub(super) wants_note: Option<(String, egui::Id)>,
    /// The user's own choice to show the loop history, over the automatic fold.
    stats_open: Option<bool>,
    /// The automation whose delete is asked about.
    removing: Option<String>,
    /// The one whose trash button gets the focus back.
    back_to: Option<String>,
}

/// `encodeURIComponent`.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            for n in [b >> 4, b & 15] {
                out.extend(char::from_digit(u32::from(n), 16).map(|c| c.to_ascii_uppercase()));
            }
        }
    }
    out
}

/// The first `max` characters.
fn head(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

fn failed(ui: &mut Ui, what: &str, why: &str) {
    SMALL.label(
        ui,
        &format!("Could not read {what}: {why}"),
        look(ui.ctx()).txt_3,
    );
}

impl History {
    pub(super) fn load(ask: &Asker, ctx: &AreaCtx<'_>) {
        ask.data(ctx, EngineCall::get("/api/goal/stats"), |f, d, _| {
            f.history.stats = Fetch::of(d, wire::stats);
        });
        ask.data(ctx, EngineCall::get("/api/goal/reports"), |f, d, _| {
            f.history.reports = Fetch::of(d, wire::reports);
        });
        ask.data(ctx, EngineCall::get("/api/goal/resumable"), |f, d, _| {
            f.history.resumable = Fetch::of(d, wire::resumable);
        });
        Self::load_automations(ask, ctx);
    }

    pub(super) fn load_automations(ask: &Asker, ctx: &AreaCtx<'_>) {
        ask.send(ctx, EngineCall::get("/api/automations"), |r| {
            let saved = r.ok().and_then(|body| {
                let list = parse_list(&body)?;
                let v: Json = serde_json::from_str(&body).ok()?;
                let run = v["data"]
                    .as_array()?
                    .iter()
                    .map(|a| {
                        let max = a["maxIters"].as_u64().unwrap_or(6);
                        (wire::text(a, "id"), wire::text(a, "command"), max)
                    })
                    .collect();
                Some(Saved { list, run })
            });
            Box::new(move |f, _| {
                f.history.automations = saved.map_or_else(
                    || Fetch::Failed("the engine did not answer".into()),
                    Fetch::Ready,
                );
            })
        });
    }

    /// Puts the automation `id` in or out of full auto; the list shows what the engine then says.
    pub(super) fn set_full_auto(ask: &Asker, ctx: &AreaCtx<'_>, id: &str, on: FullAuto) {
        let on = on == FullAuto::On;
        let body = json!({ "id": id, "on": on, "acceptRisk": true }).to_string();
        let call = EngineCall::post("/api/automations/full-auto", body);
        ask.data(ctx, call, |f, d, ctx| {
            if d.is_err() {
                warn(ctx, "Not changed", "The schedule keeps its setting.");
            }
            History::load_automations(&f.ask, ctx);
        });
    }

    pub(super) fn viewing(&self) -> bool {
        self.viewer.is_some()
    }

    /// Draws the sections; a loop to start when Resume or Run now was pressed.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether the history folds"
    )]
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        ask: &Asker,
        ctx: &AreaCtx<'_>,
        folded: bool,
        close: &mut bool,
    ) -> Option<Launch> {
        self.stats_ui(ui, folded);
        self.reports_ui(ui, ask, ctx);
        let resumed = self.resume_ui(ui);
        let run = self.automations_ui(ui, ask, ctx);
        let launch = resumed.or(run);
        *close |= launch.is_some();
        launch
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether the history folds"
    )]
    fn stats_ui(&mut self, ui: &mut Ui, folded: bool) {
        let s = match &self.stats {
            Fetch::Ready(s) if s.runs > 0 => s,
            Fetch::Failed(why) => return failed(ui, "the loop history", why),
            _ => return,
        };
        let l = look(ui.ctx());
        let open = self.stats_open.unwrap_or(!folded);
        ui.horizontal(|ui| {
            if ui.add(Button::new("Loop history").icon("graph")).clicked() {
                self.stats_open = Some(!open);
            }
            CAPTION.line_label(ui, &s.summary, l.txt_4);
        });
        if !open {
            return;
        }
        let iters = if s.avg_iters > 0.0 {
            format!("{:.1}", s.avg_iters)
        } else {
            "-".to_owned()
        };
        let dur = if s.avg_ms > 0.0 {
            wire::duration(s.avg_ms)
        } else {
            "-".to_owned()
        };
        let cells = [
            (format!("{:.0}%", s.success_rate * 100.0), "met"),
            (iters, "avg iters to win"),
            (dur, "avg duration"),
            (s.tools.to_string(), "tool calls"),
        ];
        ui.columns(4, |cols| {
            for (ui, (n, label)) in cols.iter_mut().zip(cells) {
                ui.vertical_centered(|ui| {
                    ROW_TITLE.line_label(ui, &n, l.txt);
                    CAPTION.line_label(ui, label, l.txt_4);
                });
            }
        });
        let mut mix = Vec::new();
        if s.spend > 0.0 {
            mix.push(format!("spend ${:.2}", s.spend));
        }
        mix.extend(s.by_type.iter().map(|(k, n)| format!("{k} {n}")));
        if !mix.is_empty() {
            CAPTION.label(ui, &mix.join("   "), l.txt_3);
        }
        if let Some((reason, n)) = &s.blocker {
            let times = if *n > 1 {
                format!(" \u{b7} {n}\u{d7}")
            } else {
                String::new()
            };
            let text = format!("most-common stop: {}{times}", head(reason, 90));
            CAPTION.label(ui, &text, l.txt_4);
        }
    }

    fn reports_ui(&mut self, ui: &mut Ui, ask: &Asker, ctx: &AreaCtx<'_>) {
        let reports = match &self.reports {
            Fetch::Ready(r) if !r.is_empty() => r,
            Fetch::Failed(why) => return failed(ui, "the past reports", why),
            _ => return,
        };
        let none_yet = self.stats.ready().is_none_or(|s| s.runs == 0);
        let title = format!("Past After-Action Reports \u{b7} {} saved", reports.len());
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "epoch ms"
        )]
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64);
        egui::CollapsingHeader::new(title)
            .id_salt("goal-reports")
            .default_open(none_yet)
            .show(ui, |ui| {
                for r in reports.iter().take(30) {
                    let outcome = if r.outcome.is_empty() {
                        "report"
                    } else {
                        &r.outcome
                    };
                    #[expect(
                        clippy::cast_precision_loss,
                        clippy::as_conversions,
                        reason = "epoch ms"
                    )]
                    let when = if r.at_ms > 0 {
                        age_str(Some(r.at_ms as f64), now)
                    } else {
                        String::new()
                    };
                    let row = ListRow::new(&r.goal).detail(outcome, "").trailing(&when);
                    if ui.push_id(&r.rel, |ui| ui.add(row)).inner.clicked() {
                        let path = format!("/api/goal/reports?rel={}", encode(&r.rel));
                        let rel = r.rel.clone();
                        ask.data(ctx, EngineCall::get(path), move |f, d, ctx| {
                            match d
                                .ok()
                                .and_then(|v| v["markdown"].as_str().map(str::to_owned))
                            {
                                Some(md) => {
                                    let (badge, body) = split_outcome(&md);
                                    f.history.viewer = Some(Viewer { rel, badge, body });
                                }
                                None => {
                                    warn(ctx, "Could not open", "The report file wasn't found.");
                                }
                            }
                        });
                    }
                }
            });
    }

    fn resume_ui(&self, ui: &mut Ui) -> Option<Launch> {
        let loops = match &self.resumable {
            Fetch::Ready(l) if !l.is_empty() => l,
            Fetch::Failed(why) => {
                failed(ui, "the stopped loops", why);
                return None;
            }
            _ => return None,
        };
        ROW_TITLE.line_label(ui, "Resume a stopped loop", look(ui.ctx()).txt_2);
        let mut out = None;
        for (n, r) in loops.iter().take(5).enumerate() {
            let iters = format!("{} iter", r.iterations);
            let row = ListRow::new(head(&r.goal, 64))
                .icon("refresh")
                .trailing(&iters);
            let read = self.mode_read;
            let pressed = ui.push_id(n, |ui| ui.add_enabled(read, row)).inner;
            if pressed.clicked() {
                let condition = if r.condition.is_empty() {
                    &r.goal
                } else {
                    &r.condition
                };
                let mut body = json!({
                    "goal": r.goal,
                    "condition": condition,
                    "maxIters": 6,
                    "resume": r.rel,
                });
                if !r.command.is_empty() {
                    body["command"] = r.command.as_str().into();
                }
                out = Some(Launch {
                    path: "/api/goal",
                    body,
                    line: user_line("/goal", true, &r.goal, &r.command, 6),
                    goal: r.goal.clone(),
                });
            }
        }
        out
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one row per automation, or its question"
    )]
    fn automations_ui(&mut self, ui: &mut Ui, ask: &Asker, ctx: &AreaCtx<'_>) -> Option<Launch> {
        let saved = match &self.automations {
            Fetch::Ready(s) if !s.list.is_empty() => s,
            Fetch::Failed(why) => {
                failed(ui, "the automations", why);
                return None;
            }
            _ => return None,
        };
        let l = look(ui.ctx());
        ROW_TITLE.line_label(ui, "Scheduled automations", l.txt_2);
        let write = |path: &str, body: Json| {
            let call = EngineCall::post(path, body.to_string());
            ask.data(ctx, call, |f, d, ctx| {
                if let Err(why) = d {
                    warn(ctx, "Automation not changed", why);
                }
                History::load_automations(&f.ask, ctx);
            });
        };
        let mut out = None;
        let (full, mut wants) = (self.full_auto, None);
        let mode_read = self.mode_read;
        // Escape closes the question only, not the form under it.
        if self.removing.is_some()
            && ui.memory(egui::Memory::top_modal_layer) == Some(ui.layer_id())
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.back_to = self.removing.take();
        }
        for a in &saved.list {
            ui.push_id(&a.id, |ui| {
                if self.removing.as_ref() == Some(&a.id) {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(Button::new("Cancel")).clicked() {
                                self.back_to = self.removing.take();
                            }
                            let ok = Button::new("OK").kind(ButtonKind::Danger);
                            if ui.add(ok).clicked() {
                                self.removing = None;
                                write("/api/automations/delete", json!({ "id": a.id }));
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                NOTE.line_label(ui, "Delete this automation?", l.txt);
                            });
                        });
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    let word = if a.enabled { "On" } else { "Off" };
                    let tip = if a.enabled { "Disable" } else { "Enable" };
                    if ui.add(Button::new(word).width(40.0).tip(tip)).clicked() {
                        write(
                            "/api/automations/enable",
                            json!({ "id": a.id, "enabled": !a.enabled }),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let trash = ui.add(IconButton::new("trash", "Delete"));
                        if self.back_to.as_ref() == Some(&a.id) {
                            trash.request_focus();
                            self.back_to = None;
                        }
                        if trash.clicked() {
                            self.removing = Some(a.id.clone());
                        }
                        let now = IconButton::new("bolt", "Run now");
                        if ui.add_enabled(mode_read, now).clicked() {
                            out = Some(run_now(a, &saved.run));
                        }
                        if full.allowed && !a.agent {
                            let ink = if a.full_auto { l.amber_txt } else { l.txt_3 };
                            let words = RichText::new("Full auto").color(ink);
                            let tip = if a.full_auto { AUTO_IS_ON } else { AUTO_IS_OFF };
                            let choice = egui::Button::selectable(a.full_auto, words);
                            let r = tooltip(ui.add(choice), tip);
                            if r.clicked() {
                                if a.full_auto {
                                    History::set_full_auto(ask, ctx, &a.id, FullAuto::Off);
                                } else if full.accepted {
                                    History::set_full_auto(ask, ctx, &a.id, FullAuto::On);
                                } else {
                                    wants = Some((a.id.clone(), r.id));
                                }
                            }
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            SMALL.line_label(ui, head(&a.goal, 80), l.txt);
                            let last = a.last_result.as_deref().map_or_else(
                                || " \u{b7} not run yet".to_owned(),
                                |r| format!(" \u{b7} last: {}", head(r, 60)),
                            );
                            let meta = format!("{}{last}", list_label(&a.cadence));
                            CAPTION.line_label(ui, &meta, l.txt_4);
                        });
                    });
                });
            });
        }
        if wants.is_some() {
            self.wants_note = wants;
        }
        out
    }

    /// The After-Action Report viewer over the form.
    pub(super) fn viewer(&mut self, egui: &Context) {
        let Some(v) = &self.viewer else { return };
        let mut open = true;
        let mut close = false;
        Dialog::new(Id::unique("goal-report-view"), "After-Action Report")
            .width(860.0)
            .show(egui, &mut open, |ui| {
                let l = look(ui.ctx());
                ui.horizontal(|ui| {
                    title(ui, "graph", "After-Action Report");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = ui.add(Button::new("Close")).clicked();
                    });
                });
                CAPTION.mono().line_label(ui, &v.rel, l.txt_4);
                if let Some((o, text)) = &v.badge {
                    outcome(ui, l, *o, text);
                }
                report_ui(ui, &v.body);
            });
        if !open || close {
            self.viewer = None;
        }
    }
}

/// Hands the links drawn since `before` asked to open to the shell's checked opener.
pub(super) fn open_links(ui: &Ui, ctx: &AreaCtx<'_>, before: usize) {
    let urls = ui.ctx().output_mut(|o| {
        let tail = o.commands.split_off(before.min(o.commands.len()));
        let mut urls = Vec::new();
        for c in tail {
            match c {
                egui::OutputCommand::OpenUrl(u) => urls.push(u.url),
                other => o.commands.push(other),
            }
        }
        urls
    });
    for url in urls {
        if let Err(e) = ctx.open_external(&url) {
            warn(ctx, "Link not opened", format!("{e}."));
        }
    }
}

/// Run now: the automation's own route, drawn by the same run view.
fn run_now(a: &Automation, run: &[(String, String, u64)]) -> Launch {
    let (command, max) = run
        .iter()
        .find(|(id, ..)| *id == a.id)
        .map_or(("", 6), |(_, c, m)| (c.as_str(), *m));
    Launch {
        path: "/api/automations/run",
        body: json!({ "id": a.id }),
        line: user_line("automation", false, &a.goal, command, max),
        goal: a.goal.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_path_is_encoded_and_cut_text_never_splits_a_character() {
        assert_eq!(
            encode(".omp/loops/a b&é.md"),
            ".omp%2Floops%2Fa%20b%26%C3%A9.md"
        );
        assert_eq!(head("héllo", 2), "hé");
        assert_eq!(head("hi", 9), "hi");
    }
}
