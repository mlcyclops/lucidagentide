// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Developer" card (`secDeveloper` and `crashDumpNote` in `desktop/renderer/app.ts`).
//! `GET /api/dev` says whether developer mode is on (`loadDev`); the checkbox posts
//! `{enabled}` (the engine respawns the agent on a real change), then re-reads it. The crash-dump
//! note shows when `/api/build-info` names a dump folder.

use egui::Ui;
use lucid_ui_kit::parts::NoteTone;
use lucid_ui_kit::parts::form::{Span, note_rich, toggle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::json;

use super::super::fetch::{Call, Fetch, Load, b, ready, refusal, s};
use super::super::form::{lead, marks, note};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};
use crate::old_window::{DEFAULT_ON, SETTING, is_on, why_not};

/// Before the reason the old window cannot start on this machine.
const NO_EFFECT: &str = "This switch has no effect on this machine: ";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Developer {
        dev: Fetch::new("/api/dev"),
        build: Fetch::new("/api/build-info"),
        save: Call::default(),
        asked: false,
        mode: None,
    })
}

#[derive(Debug)]
struct Developer {
    dev: Fetch,
    build: Fetch,
    save: Call,
    /// The value last posted, for the toast once the engine answers.
    asked: bool,
    /// The mode the POST reply reported (`data.developerMode`), shown until the re-read lands.
    mode: Option<bool>,
}

impl Card for Developer {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        match self.save.poll() {
            Some(Ok(v)) if b(&v, "ok") => {
                self.mode = v
                    .get("data")
                    .and_then(|d| d.get("developerMode"))
                    .and_then(serde_json::Value::as_bool);
                self.dev.reload(ctx);
                let (title, desc) = if self.asked {
                    (
                        "Developer mode on",
                        "A read-only Logs panel is now in the rail (telemetry, lineage, audit).",
                    )
                } else {
                    ("Developer mode off", "The Logs panel is hidden.")
                };
                ctx.toast(ToastOpts::new(title, desc).timeout(3000.0));
            }
            Some(r) => {
                let why = refusal(&r).unwrap_or_default();
                ctx.toast(
                    ToastOpts::new("Could not change developer mode", why)
                        .tone(ToastTone::Warn)
                        .timeout(4000.0),
                );
            }
            None => {}
        }
        let busy = self.save.busy();
        let load = self.dev.poll(ctx);
        let Some(v) = ready(ui, load) else { return };
        let mut on = self
            .mode
            .unwrap_or_else(|| v.get("data").is_some_and(|d| b(d, "enabled")));
        let about = marks(
            "reveal a read-only **Logs** panel in the rail (telemetry, run lineage, transcripts, gate-block audit) and turn on **AskSage tool-call diagnostics**. Read-only, on this machine, off by default.",
        );
        lead(ui);
        let r = ui
            .add_enabled_ui(!busy, |ui| toggle(ui, &mut on, "Developer mode", &about))
            .inner;
        if r.changed() {
            self.asked = on;
            let body = json!({ "enabled": on }).to_string();
            self.save.send(ctx, EngineCall::post("/api/dev", body));
        }
        note(
            ui,
            "Turning this on respawns the agent so the diagnostics take effect immediately, then adds a **Logs** panel to the left rail. Open it and expand **AskSage tool calls** to watch each request live.",
        );
        let mut old = is_on(None, ctx.prefs().get(SETTING).as_deref());
        let mut about = marks(
            "Worlds, games, Creator Studio, meetings, reports and other pages this app does not have yet open in the window of the earlier app, inside this one. ",
        );
        about.push(Span::T(if DEFAULT_ON {
            "On by default. "
        } else {
            "Off by default. "
        }));
        about.extend(marks("It holds from the **next start** of LUCID."));
        lead(ui);
        let r = toggle(ui, &mut old, "Open missing pages in the old window", &about);
        if let Some(why) = why_not(ui.ctx()) {
            let said = [Span::T(NO_EFFECT), Span::T(&why)];
            note_rich(ui, NoteTone::Plain, "info", &said);
        }
        if r.changed()
            && let Err(why) = ctx.prefs().set(SETTING, if old { "1" } else { "0" })
        {
            ctx.toast(
                ToastOpts::new("Could not keep the setting", why.to_string())
                    .tone(ToastTone::Danger),
            );
        }
        if let Load::Ready(v) = self.build.poll(ctx) {
            let dir = v.get("data").map_or("", |d| s(d, "crashDumpDir"));
            if !dir.is_empty() {
                note_rich(
                    ui,
                    NoteTone::Plain,
                    "info",
                    &[
                        Span::T("Crash dumps are kept in "),
                        Span::C(dir),
                        Span::T(
                            "; old ones are pruned at startup. They stay on this machine and are never uploaded, but a dump can hold prompt text and secrets that were in memory, so share one only with someone you trust.",
                        ),
                    ],
                );
            }
        }
    }
}
