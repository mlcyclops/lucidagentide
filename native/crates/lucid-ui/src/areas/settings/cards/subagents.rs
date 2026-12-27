// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `subagents` card, "Per-call model choice" (`secSubagents`, `desktop/renderer/app.ts:6607`,
//! handler `:20414`). Reads and writes `/api/per-call-model` (`dev.ts:4248`); the server clamps
//! (gateway lockdown, org model policy) and the card shows its answer.

use egui::Ui;
use lucid_ui_kit::parts::NoteTone;
use lucid_ui_kit::parts::form::{Span, note_rich};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::form::{note, note_lead};
use super::asksage::{data, select};
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const MODES: [(&str, &str); 3] = [
    ("off", "Off - subagents use their role's model (default)"),
    ("eval", "Only in eval agents"),
    ("on", "On - the agent picks per subagent"),
];

const ABOUT: &str = "When the agent starts a **subagent** (a helper that takes one slice of the work), \
it normally runs on the model its role is set to. Turn this on to let the agent pick the model for \
each subagent it starts, for example a fast model for a quick search and a strong one for a hard \
review. It can only pick models you already have set up. The agent cannot turn this on itself.";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Subagents {
        view: Fetch::new("/api/per-call-model"),
        latest: None,
        set: Call::default(),
    })
}

#[derive(Debug)]
struct Subagents {
    view: Fetch,
    latest: Option<Value>,
    set: Call,
}

impl Card for Subagents {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.set.poll() {
            match r.ok().as_ref().and_then(data) {
                Some(next) => {
                    let clamped = next.get("clamp").is_some_and(|c| !c.is_null());
                    let desc = if clamped {
                        "Saved, but it stays off while the limit above applies."
                    } else {
                        "The agent restarts with it; fleet agents take it at their next start."
                    };
                    ctx.toast(
                        ToastOpts::new(
                            format!("Per-call model choice: {}", s(next, "effective")),
                            desc,
                        )
                        .timeout(4000.0),
                    );
                    self.latest = Some(next.clone());
                }
                None => ctx.toast(
                    ToastOpts::new(
                        "Couldn't save per-call model choice",
                        "The engine didn't answer; the previous setting stands.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                ),
            }
        }
        note_lead(ui);
        note(ui, ABOUT);
        let fetched = ready(ui, self.view.poll(ctx)).cloned();
        let Some(v) = self
            .latest
            .clone()
            .or_else(|| fetched.as_ref().and_then(data).cloned())
        else {
            if fetched.is_some() {
                note(ui, "The engine did not report the per-call model choice.");
            }
            return;
        };
        let stored = Some(s(&v, "stored"))
            .filter(|x| !x.is_empty())
            .unwrap_or("off");
        let clamp = s(&v, "clamp");
        let locked = v.get("clamp").is_some_and(|c| !c.is_null());
        let pick = ui
            .add_enabled_ui(!locked && !self.set.busy(), |ui| {
                select(ui, "Subagents may pick their model", stored, &MODES)
            })
            .inner;
        if let Some(mode) = pick {
            self.set.send(
                ctx,
                EngineCall::post(
                    "/api/per-call-model",
                    json!({ "setting": mode }).to_string(),
                ),
            );
        }
        match clamp {
            "asksage-lockdown" => {
                note_rich(
                    ui,
                    NoteTone::Plain,
                    "shield",
                    &[
                        Span::B("AskSage lockdown is on:"),
                        Span::T(" subagents use the models LUCID gives them. Your saved choice ("),
                        Span::B(stored),
                        Span::T(") is kept and takes effect again when lockdown is turned off."),
                    ],
                );
            }
            "org-model-policy" => {
                note_rich(
                    ui,
                    NoteTone::Plain,
                    "shield",
                    &[
                        Span::B("Your organization limits which models can be used,"),
                        Span::T(" so subagents cannot pick their own. Your saved choice ("),
                        Span::B(stored),
                        Span::T(") is kept."),
                    ],
                );
            }
            _ => {}
        }
        let effective = Some(s(&v, "effective"))
            .filter(|x| !x.is_empty())
            .unwrap_or("off");
        let end = if locked { " (clamped)." } else { "." };
        let told = [Span::T("omp is told "), Span::B(effective), Span::T(end)];
        note_rich(ui, NoteTone::Plain, "check", &told);
    }
}
