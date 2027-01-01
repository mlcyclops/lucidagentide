// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Pre-Flight Audit (`openPreflight`): design the loop before running it. The engine scores
//! readiness and writes the Loop Design; this asks the questions and shows the answer.

use egui::{Align, Context, Id, Layout, TextEdit, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::{self, Doc, prose::Ends};
use lucid_ui_kit::parts::Dialog;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, ROW_TITLE};
use lucid_ui_kit::widgets::clipboard_menu;
use serde_json::json;

use super::super::transcript::prose;
use super::form::{Asker, Fetch, Unread, select, title};
use super::warn;
use super::wire::{self, Audit, Choice};
use crate::areas::{AreaCtx, EngineCall};

const FIELDS: [(&str, &str, &str); 6] = [
    (
        "doneDefinition",
        "Definition of done",
        "What does 'done' look like, concretely?",
    ),
    (
        "command",
        "Verification command",
        "npm test && npm run lint",
    ),
    ("nonGoals", "Non-goals", "What must it NOT do?"),
    (
        "risks",
        "Risky / off-limits",
        "auth, payments, secrets, infra\u{2026}",
    ),
    (
        "feedback",
        "User / product-owner feedback",
        "What does the product owner want?",
    ),
    (
        "engineerNotes",
        "Engineer notes",
        "Constraints, gotchas, the right approach\u{2026}",
    ),
];

#[derive(Debug, Default)]
struct Report {
    audit: Audit,
    body: Doc,
}

#[derive(Debug)]
pub(super) struct Preflight {
    scopes: Vec<Choice>,
    scope: String,
    goal: String,
    fields: [String; 6],
    result: Option<Fetch<Report>>,
}

pub(super) enum Step {
    Open,
    Closed,
    Adopt {
        goal: String,
        command: String,
        criteria: String,
    },
}

impl Preflight {
    pub(super) fn open(goal: &str, command: &str, ask: &Asker, ctx: &AreaCtx<'_>) -> Self {
        ask.data(ctx, EngineCall::get("/api/goal/scopes"), |f, d, _| {
            // A failed read leaves "current workspace", which needs none.
            if let (Ok(v), Some(p)) = (d, f.preflight_mut()) {
                let (scopes, picked) = wire::scopes(&v);
                p.scopes = scopes;
                p.scope = picked;
            }
        });
        let mut fields: [String; 6] = Default::default();
        command.trim().clone_into(&mut fields[1]);
        Self {
            scopes: vec![Choice {
                value: "workspace".into(),
                label: "current workspace".into(),
            }],
            scope: "workspace".into(),
            goal: goal.trim().to_owned(),
            fields,
            result: None,
        }
    }

    fn run(&mut self, form_max: u64, form_budget: f64, ask: &Asker, ctx: &AreaCtx<'_>) {
        let goal = self.goal.trim();
        if goal.is_empty() {
            warn(
                ctx,
                "Add an objective",
                "Describe what the loop should accomplish.",
            );
            return;
        }
        let mut body = json!({
            "goal": goal,
            "scope": self.scope,
            "budgetUsd": form_budget,
            "maxIters": form_max,
            "checkerIsCheap": true,
        });
        for ((key, ..), value) in FIELDS.iter().zip(&self.fields) {
            if !value.trim().is_empty() {
                body[*key] = value.trim().into();
            }
        }
        self.result = Some(Fetch::Loading);
        let call = EngineCall::post("/api/goal/preflight", body.to_string());
        ask.data(ctx, call, |f, d, _| {
            let done = Fetch::of(d, |v| {
                let audit = wire::audit(v)?;
                let body = markdown::parse(&audit.report);
                Some(Report { audit, body })
            });
            if let Some(p) = f.preflight_mut() {
                p.result = Some(done);
            }
        });
    }

    pub(super) fn show(
        &mut self,
        egui: &Context,
        max_budget: Result<(u64, f64), Unread>,
        ask: &Asker,
        ctx: &AreaCtx<'_>,
    ) -> Step {
        let mut open = true;
        let mut step = Step::Open;
        lucid_ui_kit::parts::ask_question(egui);
        Dialog::new(Id::unique("goal-preflight"), "Pre-Flight Audit")
            .width(640.0)
            .show(egui, &mut open, |ui| {
                step = self.body(ui, max_budget, ask, ctx);
            });
        if open { step } else { Step::Closed }
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        max_budget: Result<(u64, f64), Unread>,
        ask: &Asker,
        ctx: &AreaCtx<'_>,
    ) -> Step {
        let l = look(ui.ctx());
        let mut step = Step::Open;
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.horizontal(|ui| {
            title(ui, "shield", "Pre-Flight Audit");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Button::new("Close")).clicked() {
                    step = Step::Closed;
                }
            });
        });
        NOTE.label(ui, "Design the loop before you build it - scope it, answer a few questions, fold in user/engineer feedback and past-run history, then adopt a readiness-scored Loop Design as your goal.", l.txt_3);
        ROW_TITLE.line_label(ui, "Scope (where the loop runs)", l.txt_2);
        let width = ui.available_width() - 20.0;
        select(ui, "Scope", &mut self.scope, &self.scopes, width);
        let field = |ui: &mut Ui, name: &str, hint: &str, value: &mut String| {
            ROW_TITLE.line_label(ui, name, l.txt_2);
            let mut r = ui.add(
                TextEdit::multiline(value)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            );
            clipboard_menu(&mut r, value);
            ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
        };
        field(
            ui,
            "Objective",
            "What should the loop accomplish?",
            &mut self.goal,
        );
        for ((_, name, hint), value) in FIELDS.iter().zip(&mut self.fields) {
            field(ui, name, hint, value);
        }
        match &self.result {
            Some(Fetch::Loading) => {
                NOTE.label(ui, "Auditing\u{2026} interviewing the checker model and scoring readiness against past runs.", l.txt_3);
            }
            Some(Fetch::Failed(why)) => {
                NOTE.label(
                    ui,
                    &format!("Audit failed - check the model/connection and try again. {why}"),
                    l.amber,
                );
            }
            Some(Fetch::Ready(r)) => {
                let a = &r.audit;
                let color = match a.level.as_str() {
                    "L3" => l.green,
                    "L2" => l.txt,
                    _ => l.amber,
                };
                ROW_TITLE.label(ui, &a.summary, color);
                if a.prior.0 > 0 {
                    let s = if a.prior.0 == 1 { "" } else { "s" };
                    let text = format!(
                        "{} prior run{s} on record, {} relevant",
                        a.prior.0, a.prior.1
                    );
                    CAPTION.line_label(ui, &text, l.txt_4);
                }
                prose(ui, &r.body, Ends::Trim);
                if !a.path.is_empty() {
                    CAPTION
                        .mono()
                        .line_label(ui, &format!("saved {}", a.path), l.txt_4);
                }
                if ui
                    .add(
                        Button::new("Adopt as goal")
                            .icon("check")
                            .kind(ButtonKind::Ok),
                    )
                    .clicked()
                {
                    step = Step::Adopt {
                        goal: a.matured_goal.clone(),
                        command: self.fields[1].trim().to_owned(),
                        criteria: a.criteria.clone(),
                    };
                }
            }
            None => {}
        }
        let label = match self.result {
            None => "Run Pre-Flight Audit",
            Some(Fetch::Loading) => return step,
            Some(_) => "Re-run",
        };
        if ui
            .add(Button::new(label).icon("bolt").kind(ButtonKind::Ok))
            .clicked()
        {
            match max_budget {
                Ok((max, budget)) => self.run(max, budget, ask, ctx),
                Err((title, words)) => warn(ctx, title, words),
            }
        }
        step
    }
}
