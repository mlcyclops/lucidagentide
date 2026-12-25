// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The footer of a settled turn that used tools (app.ts `appendRunReport`): its steps and files, and
//! "Generate engineering report", which sends what was observed to `/api/eval/report` and offers the
//! saved report.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align, Color32, Layout, Role, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::hairline;
use lucid_ui_kit::type_scale::{MICRO, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value as Json, json};

use super::answer::{ToolOutcome, tool_chip};
use super::hud::Hud;
use super::transcript::{AssistantTurn, ToolStep};
use super::views::common::{PartSize, named, part_button, text_width};
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

const LABEL: &str = "Generate engineering report";
/// `.runmeta`.
const META: TypeStyle = MICRO.line(1.68).spacing(0.2).mono();

/// Where one turn's report stands.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum State {
    #[default]
    Offered,
    Writing,
    /// Saved under this name.
    Ready(String),
    /// Being read for the editor.
    Opening(String),
}

/// What an engine reply left for the next frame.
#[derive(Debug)]
enum Landed {
    Saved(Option<String>),
    Read(Option<String>),
}

/// The report of one turn.
#[derive(Debug, Default)]
pub(super) struct Report {
    state: State,
    inbox: Arc<Mutex<Vec<Landed>>>,
}

/// A tool call of the turn that failed or did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) tool: String,
    pub(super) reason: String,
    pub(super) command: Option<String>,
}

fn diff(step: &ToolStep) -> Option<super::answer::Diffstat> {
    tool_chip(
        &step.kind,
        &step.detail,
        step.code.as_ref(),
        ToolOutcome::Ran,
    )
    .diffstat
}

fn path(step: &ToolStep) -> Option<&str> {
    step.code.as_ref()?.path.as_deref()
}

/// "\u{b7} 12 steps \u{b7} 3 files": the files are those a call changed.
pub(super) fn meta(tools: &[ToolStep]) -> String {
    let files: HashSet<&str> = tools
        .iter()
        .filter(|t| diff(t).is_some())
        .filter_map(path)
        .collect();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let (n, f) = (tools.len(), files.len());
    format!("\u{b7} {n} step{} \u{b7} {f} file{}", s(n), s(f))
}

/// The body of `POST /api/eval/report`: only what this turn observed.
fn body(
    run: &str,
    turn: &AssistantTurn,
    hud: &Hud,
    model: &str,
    failures: &[Failure],
    agents: usize,
) -> Json {
    let tools: Vec<Json> = turn
        .tools()
        .iter()
        .map(|t| {
            let d = diff(t);
            let mut v = json!({ "name": t.name, "kind": t.kind });
            if let Some(p) = path(t) {
                v["path"] = p.into();
            }
            if let Some(d) = d {
                v["add"] = d.add.into();
                v["del"] = d.del.into();
            }
            if !t.detail.is_empty() {
                v["detail"] = t.detail.as_str().into();
            }
            if let Some(ok) = t.ok {
                v["ok"] = ok.into();
            }
            v
        })
        .collect();
    let failures: Vec<Json> = failures
        .iter()
        .map(|f| json!({ "tool": f.tool, "reason": f.reason, "cmd": f.command }))
        .collect();
    let (context, out, cost) = hud.usage();
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "a token count stays far below 2^52"
    )]
    let total = context + out as f64;
    json!({
        "runId": run,
        "model": if model.is_empty() { "model" } else { model },
        "ctxTokens": context,
        "outputTokens": out,
        "totalTokens": total,
        "costUsd": cost,
        "tools": tools,
        "failures": failures,
        "subagents": agents,
    })
}

/// What the footer knows of its turn besides the turn itself.
pub(super) struct Run<'a> {
    pub(super) id: String,
    pub(super) model: &'a str,
    pub(super) failures: &'a [Failure],
    pub(super) agents: usize,
    pub(super) hud: &'a Hud,
}

impl Report {
    /// Takes in what the engine answered. Called for every turn, drawn or not: the user may have scrolled
    /// away from the turn whose report was asked for.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) {
        if !matches!(self.state, State::Writing | State::Opening(_)) {
            return;
        }
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for l in landed {
            match (l, std::mem::take(&mut self.state)) {
                (Landed::Saved(Some(rel)), _) => self.state = State::Ready(rel),
                (Landed::Saved(None), _) => ctx.toast(
                    ToastOpts::new(
                        "Could not generate report",
                        "The Model-Evaluation report couldn't be saved.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(2800.0),
                ),
                (Landed::Read(text), State::Opening(rel) | State::Ready(rel)) => {
                    self.state = State::Ready(rel);
                    match text {
                        Some(text) => ctx.raise(ShellEvent::OpenInIde {
                            title: "Engineering report".to_owned(),
                            code: text,
                            language: "markdown".to_owned(),
                        }),
                        None => ctx.toast(
                            ToastOpts::new("Could not open", "The report file wasn't found.")
                                .tone(ToastTone::Warn)
                                .timeout(2400.0),
                        ),
                    }
                }
                (Landed::Read(_), was) => self.state = was,
            }
        }
    }

    fn generate(&mut self, turn: &AssistantTurn, run: &Run<'_>, ctx: &AreaCtx<'_>) {
        self.state = State::Writing;
        let body = body(&run.id, turn, run.hud, run.model, run.failures, run.agents);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post("/api/eval/report", body.to_string()),
            Box::new(move |reply| {
                let rel = reply
                    .ok()
                    .and_then(|b| serde_json::from_str::<Json>(&b).ok())
                    .and_then(|v| v["data"]["rel"].as_str().map(str::to_owned))
                    .filter(|r| !r.is_empty());
                land(&inbox, Landed::Saved(rel));
            }),
        );
    }

    fn open(&mut self, rel: String, ctx: &AreaCtx<'_>) {
        let query = format!("/api/report?kind=brief&rel={}", encoded(&rel));
        self.state = State::Opening(rel);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(query),
            Box::new(move |reply| {
                let text = reply
                    .ok()
                    .and_then(|b| serde_json::from_str::<Json>(&b).ok())
                    .and_then(|v| v["data"]["markdown"].as_str().map(str::to_owned));
                land(&inbox, Landed::Read(text));
            }),
        );
    }

    /// `.runfoot`: a rule, the run's figures at the left, the report at the right. The button drops under
    /// the figures where the window has no room for both.
    pub(super) fn ui(
        &mut self,
        ui: &mut Ui,
        turn: &AssistantTurn,
        run: &Run<'_>,
        ctx: &AreaCtx<'_>,
    ) {
        let l = look(ui.ctx());
        ui.add_space(12.0);
        let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        hairline(ui.painter(), rule, l.line_soft);
        ui.add_space(9.0);
        let meta = meta(turn.tools());
        let part = &l.report;
        // `font: inherit` on the button: the message's line height.
        let mut part = part.clone();
        part.text = part.text.line(1.68).spacing(0.07);
        let h = part.height();
        let label = match &self.state {
            State::Offered => LABEL,
            State::Writing => "Generating\u{2026}",
            State::Ready(_) => "Open report",
            State::Opening(_) => "Opening\u{2026}",
        };
        let figures = text_width(ui, META, &meta);
        let button = text_width(ui, part.text, label) + part.margin().sum().x + 19.0;
        let ready = "Run report ready:";
        let ready_w = match &self.state {
            State::Ready(_) | State::Opening(_) => text_width(ui, part.text, ready) + 10.0,
            _ => 0.0,
        };
        let both = figures + 10.0 + ready_w + button <= ui.available_width();
        let line = |ui: &mut Ui, layout: Layout, add: &mut dyn FnMut(&mut Ui)| {
            let size = vec2(ui.available_width(), h);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                ui.set_min_size(size);
                add(ui);
            });
        };
        let mut pressed = false;
        let mut report = |ui: &mut Ui| {
            let busy = matches!(self.state, State::Writing | State::Opening(_));
            let icon = Some((if busy { "refresh" } else { "report" }, 13.0));
            ui.add_enabled_ui(!busy, |ui| {
                pressed = part_button(ui, &part, icon, label, PartSize::Fit).clicked();
            });
            if ready_w > 0.0 {
                ui.add_space(10.0);
                words(ui, part.text, ready, l.txt_3);
            }
        };
        if both {
            line(ui, Layout::left_to_right(Align::Center), &mut |ui| {
                words(ui, META, &meta, l.txt_4);
                ui.with_layout(Layout::right_to_left(Align::Center), &mut report);
            });
        } else {
            words(ui, META, &meta, l.txt_4);
            ui.add_space(6.0);
            line(ui, Layout::right_to_left(Align::Center), &mut report);
        }
        if pressed {
            match self.state.clone() {
                State::Offered => self.generate(turn, run, ctx),
                State::Ready(rel) => self.open(rel, ctx),
                State::Writing | State::Opening(_) => {}
            }
        }
    }
}

fn land(inbox: &Mutex<Vec<Landed>>, l: Landed) {
    inbox.lock().unwrap_or_else(PoisonError::into_inner).push(l);
}

fn words(ui: &mut Ui, style: TypeStyle, text: &str, color: Color32) {
    let g = style.one_line(ui.ctx(), text, color, ui.available_width());
    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::hover());
    named(&r, Role::Label, text);
    ui.painter().galley(rect.min, g, color);
}

/// `encodeURIComponent` for a file name.
fn encoded(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::answer::ChipCode;
    use super::*;

    #[test]
    fn files_are_the_ones_a_call_changed() {
        let mut a = ToolStep::new(None, "edit", "a.ts", None, None);
        a.code = Some(ChipCode {
            path: Some("a.ts".to_owned()),
            old_text: Some("x\n".to_owned()),
            new_text: Some("y\n".to_owned()),
            ..ChipCode::default()
        });
        let read = ToolStep::new(None, "read", "b.ts", None, None);
        assert_eq!(meta(&[a.clone(), a, read]), "\u{b7} 3 steps \u{b7} 1 file");
    }

    #[test]
    fn a_file_name_is_escaped_in_the_query() {
        assert_eq!(encoded("a b/\u{e9}.md"), "a%20b%2F%C3%A9.md");
    }
}
