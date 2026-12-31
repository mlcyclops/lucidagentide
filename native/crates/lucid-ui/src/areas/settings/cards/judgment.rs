// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `judgment` card (`secJudgment`, `desktop/renderer/app.ts:6573`, handlers `:20405` and
//! `:20514`): the `typesafe` key row, the backend select, the lockdown note, what
//! omp is told and the banned local judges with "Ask them again". Reads and writes
//! `/api/judgment` and `/api/judgment/bans/reset` (`dev.ts:4233`, `:4259`); the server clamps.

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, note_rich, note_with};
use lucid_ui_kit::parts::{ButtonKind, NoteTone, Tone, badge};
use lucid_ui_kit::type_scale::{CAPTION, LABEL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::form::{icon_btn, marks, note};
use super::asksage::{KeyRow, data, ready_data, select};
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, arr, b, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const MODES: [(&str, &str); 4] = [
    ("none", "None - no judge model (default)"),
    (
        "auto",
        "Auto - Jev if a TypeSafe key is saved, else your models",
    ),
    ("typesafe", "Jev (TypeSafe) - always try Jev first"),
    ("llm", "Your models - local providers, then the chat model"),
];

const ABOUT: &str = "**Judgments** are the small typed questions LUCID's agent loop asks about its own \
work (the per-turn thinking-effort pick under Thinking: Auto, the unexpected-stop check, the agent's \
own `judge()` calls). They are **off by default**: with **None** no separate judge model is consulted, and the \
one pick omp cannot skip (the effort pick) is answered by the chat model already in use. Opt in to \
route them to **Jev** (TypeSafe's hosted System One model, built for exactly this) or to your own models: \
your local providers first, then the chat model. A local model that fails more than once is not asked \
again until you reset it here.";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Judgment {
        auth: Fetch::new("/api/auth"),
        view: Fetch::new("/api/judgment"),
        latest: None,
        key: KeyRow::default(),
        set: Call::default(),
        reset: Call::default(),
    })
}

#[derive(Debug)]
struct Judgment {
    auth: Fetch,
    view: Fetch,
    /// The server's answer to the last change, newer than `view`.
    latest: Option<Value>,
    key: KeyRow,
    set: Call,
    reset: Call,
}

impl Judgment {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if self.key.land(ctx) {
            // A saved or cleared key changes the chain (`typesafeKeySet`).
            self.auth.reload(ctx);
            self.latest = None;
            self.view.reload(ctx);
        }
        if let Some(r) = self.set.poll() {
            match r.ok().as_ref().and_then(data) {
                Some(next) => {
                    let desc = if b(next, "clamped") {
                        "Saved, but AskSage lockdown pins judgments to the chat model until it is turned off."
                    } else if arr(next, "chain").is_empty() {
                        "No judge model: the chat model answers the one pick omp cannot skip."
                    } else {
                        "The agent restarts with it; the next turn uses it."
                    };
                    ctx.toast(
                        ToastOpts::new(format!("Judgment backend: {}", s(next, "effective")), desc)
                            .timeout(4000.0),
                    );
                    self.latest = Some(next.clone());
                }
                None => ctx.toast(
                    ToastOpts::new(
                        "Couldn't save judgment backend",
                        "The engine didn't answer; the previous setting stands.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                ),
            }
        }
        if let Some(r) = self.reset.poll() {
            match r.ok().as_ref().and_then(data) {
                Some(next) => {
                    ctx.toast(
                        ToastOpts::new(
                            "Local judges reset",
                            "They are asked again from the next agent start.",
                        )
                        .timeout(4000.0),
                    );
                    self.latest = Some(next.clone());
                }
                None => ctx.toast(
                    ToastOpts::new(
                        "Couldn't reset",
                        "The engine didn't answer; the bans stand.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                ),
            }
        }
    }
}

impl Card for Judgment {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    // Kept while a key is being saved, so its answer is still told.
    fn reopen(&mut self) -> bool {
        self.key.reopen()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let ts = ready_data(self.auth.poll(ctx))
            .and_then(|a| arr(a, "others").iter().find(|p| s(p, "id") == "typesafe"))
            .cloned();
        if let Some(p) = ts {
            self.key.ui(ui, ctx, &p);
        }
        note(ui, ABOUT);
        let fetched = ready(ui, self.view.poll(ctx)).cloned();
        let Some(j) = self
            .latest
            .clone()
            .or_else(|| fetched.as_ref().and_then(data).cloned())
        else {
            if fetched.is_some() {
                note(ui, "The engine did not report the judgment backend.");
            }
            return;
        };
        let stored = Some(s(&j, "stored"))
            .filter(|x| !x.is_empty())
            .unwrap_or("none");
        let locked = b(&j, "locked");
        let clamped = b(&j, "clamped");
        let pick = ui
            .add_enabled_ui(!locked && !self.set.busy(), |ui| {
                select(ui, "Judgment backend", stored, &MODES)
            })
            .inner;
        if let Some(mode) = pick {
            self.set.send(
                ctx,
                EngineCall::post("/api/judgment", json!({ "mode": mode }).to_string()),
            );
        }
        if locked && clamped {
            note_rich(
                ui,
                NoteTone::Plain,
                "shield",
                &[
                    Span::B("AskSage lockdown is on:"),
                    Span::T(" judgments are pinned to the "),
                    Span::B("chat model"),
                    Span::T(
                        " (your gov-routed models). A judgment carries conversation text and tool output to the judge, so TypeSafe's public endpoint is CUI backflow under lockdown. Your saved choice (",
                    ),
                    Span::B(stored),
                    Span::T(") is kept and takes effect again when lockdown is turned off."),
                ],
            );
        }
        let chain: Vec<&str> = arr(&j, "chain").iter().filter_map(Value::as_str).collect();
        let effective = Some(s(&j, "effective"))
            .filter(|x| !x.is_empty())
            .unwrap_or("none");
        let clamp = if clamped {
            " (clamped by lockdown)"
        } else {
            ""
        };
        let clamp = [Span::T(clamp), Span::T(": judge chain ")];
        let mut told = vec![Span::T("omp is told "), Span::B(effective)];
        told.extend(clamp);
        if chain.is_empty() {
            told.push(Span::B("no judge model"));
        }
        for (i, m) in chain.iter().enumerate() {
            if i > 0 {
                told.push(Span::T(" -> "));
            }
            told.push(Span::C(m));
        }
        told.push(Span::T(
            ". Changing the backend restarts the agent; the next turn uses it.",
        ));
        note_rich(ui, NoteTone::Plain, "check", &told);
        let bans = arr(&j, "bans");
        if !bans.is_empty() {
            let busy = self.reset.busy();
            if ban_note(ui, bans, busy) {
                self.reset
                    .send(ctx, EngineCall::post("/api/judgment/bans/reset", "{}"));
            }
        }
    }
}

/// The models no longer asked, one line each, with "Ask them again"; true when it was pressed.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether a reset is under way"
)]
fn ban_note(ui: &mut Ui, bans: &[Value], busy: bool) -> bool {
    let head = marks(
        "**Not asked any more** (a local model that failed more than once, or a model your account cannot call):",
    );
    note_with(ui, NoteTone::Warn, "info", &head, |ui| {
        let l = look(ui.ctx());
        for ban in bans {
            let n = ban.get("failures").and_then(Value::as_u64).unwrap_or(0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                CAPTION.mono().line_label(ui, s(ban, "label"), l.accent_2);
                badge(ui, &format!("{n} failed"), Tone::Amber);
                LABEL.line_label(ui, s(ban, "lastError"), l.txt_3);
            });
        }
        ui.add_space(2.0);
        ui.add_enabled_ui(!busy, |ui| {
            icon_btn(ui, "refresh", "Ask them again", ButtonKind::Default)
                .on_hover_text(
                    "Forget these failures. The models are asked again from the next agent start.",
                )
                .clicked()
        })
        .inner
    })
    .inner
}
