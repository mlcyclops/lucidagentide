// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Program code for omp that LUCID does not use (`desktop/renderer/left_out.ts`): one note per set
//! of files, and a section of the Skills directory that lists them. The engine finds the files and
//! remembers which the user was told about.

use std::sync::{Arc, Mutex};

use egui::{Align, Color32, Label, RichText, Ui};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};

use super::json::{Value, envelope_data, str_or_empty};
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// Seconds until the engine is asked again after a call that failed.
const RETRY_S: f64 = 5.0;
/// Failed calls before it is left at that.
const TRIES: u32 = 24;

/// One file or folder omp itself would load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    kind: &'static str,
    name: String,
    folder: String,
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "hook" => "Hook",
        "tool" => "Custom tool",
        "command" => "Program command",
        "plugin" => "omp plugin",
        _ => "Extension",
    }
}

fn items(v: &Value) -> Vec<Item> {
    v.get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let path = str_or_empty(x, "path");
            let cut = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
            Item {
                kind: kind_label(&str_or_empty(x, "kind")),
                name: path[cut..].to_owned(),
                folder: path[..cut].to_owned(),
            }
        })
        .collect()
}

/// The engine's answer, once it came.
type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// The list and the note.
#[derive(Debug, Default)]
pub(crate) struct LeftOut {
    pub(crate) items: Vec<Item>,
    /// The answer in flight.
    reply: Option<Slot>,
    /// Asked for while an answer was in flight.
    again: bool,
    asked: bool,
    retry_at: Option<f64>,
    failed: u32,
    show: Option<ToastAction>,
    /// The user asked for the list, and it has not been scrolled to yet.
    pub(crate) reveal: bool,
    close: Option<ToastAction>,
}

impl LeftOut {
    /// Asks the engine.
    pub(crate) fn ask(&mut self, ctx: &AreaCtx<'_>) {
        self.asked = true;
        self.retry_at = None;
        if self.reply.is_some() {
            self.again = true;
            return;
        }
        let slot = Slot::default();
        self.reply = Some(Arc::clone(&slot));
        ctx.engine().call(
            EngineCall::get("/api/left-out"),
            Box::new(move |r| {
                *slot.lock().expect("reply lock poisoned") = Some(r);
            }),
        );
    }

    /// Runs once a frame. True when the user asked for the list.
    pub(crate) fn tick(&mut self, ctx: &AreaCtx<'_>) -> bool {
        if !self.asked || self.retry_at.is_some_and(|t| ctx.time() >= t) {
            self.ask(ctx);
        }
        let landed = self
            .reply
            .as_ref()
            .and_then(|r| r.lock().expect("reply lock poisoned").take());
        if let Some(r) = landed {
            self.reply = None;
            self.land(r.ok().and_then(|b| envelope_data(&b)), ctx);
            if std::mem::take(&mut self.again) {
                self.ask(ctx);
            }
        }
        if self.close.as_ref().is_some_and(ToastAction::take_press) {
            self.close = None;
        }
        let asked = self.show.as_ref().is_some_and(ToastAction::take_press);
        self.reveal |= asked;
        asked
    }

    fn land(&mut self, data: Option<Value>, ctx: &AreaCtx<'_>) {
        let Some(data) = data else {
            self.failed += 1;
            self.retry_at = (self.failed < TRIES).then(|| ctx.time() + RETRY_S);
            return;
        };
        self.failed = 0;
        self.items = items(&data);
        let Some(note) = data.get("note").and_then(Value::as_str) else {
            return;
        };
        let show = ToastAction::new("Show the list");
        let close = ToastAction::new("OK");
        // It stays until the user answers it.
        ctx.toast(
            ToastOpts::new("Not used in LUCID", note)
                .tone(ToastTone::Warn)
                .key("left-out")
                .action(show.clone())
                .action(close.clone()),
        );
        (self.show, self.close) = (Some(show), Some(close));
        ctx.engine().call(
            EngineCall::post("/api/left-out", "{}"),
            Box::new(|_| {}), // not kept: the note shows again next time
        );
    }
}

/// The section of the directory; nothing when there is nothing to list. A row keeps one line, the
/// name first; the tooltip has the whole path.
pub(crate) fn section(ui: &mut Ui, ctx: &AreaCtx<'_>, left_out: &LeftOut) {
    let items = &left_out.items;
    if items.is_empty() {
        return;
    }
    let muted = ctx.palette().color("txt-3").unwrap_or(Color32::GRAY);
    let head = ui.horizontal(|ui| {
        ui.label(RichText::new("Not used in LUCID").strong());
        ui.label(RichText::new(items.len().to_string()).small().color(muted));
    });
    if left_out.reveal {
        head.response.scroll_to_me(Some(Align::TOP));
    }
    ui.label(
        RichText::new("LUCID runs only its own program code in the agent. These files work in omp itself. An omp plugin from npm stays out whole, with its skills, text commands and agents; so do skills in a folder that extensions: names. Your other skills and text commands work here too.")
            .small()
            .color(muted),
    );
    for x in items {
        ui.horizontal(|ui| {
            ui.label(RichText::new(x.kind).small().color(muted));
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() * 0.5);
                ui.add(Label::new(RichText::new(&x.name).strong()).truncate());
            });
            let folder = ui.add(
                Label::new(RichText::new(&x.folder).small().color(muted))
                    .truncate()
                    .show_tooltip_when_elided(false),
            );
            folder.on_hover_text(format!("{}{}", x.folder, x.name));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_split_into_its_folder_and_its_name() {
        let v = serde_json::json!({ "items": [
            { "kind": "tool", "path": "/p/.omp/tools/t.js" },
            { "kind": "plugin", "path": "C:\\u\\p" },
            { "kind": "hook", "path": "bare" },
        ] });
        let got: Vec<_> = items(&v)
            .into_iter()
            .map(|x| (x.kind, x.folder, x.name))
            .collect();
        let row = |k, f: &str, n: &str| (k, f.to_owned(), n.to_owned());
        assert_eq!(
            got,
            [
                row("Custom tool", "/p/.omp/tools/", "t.js"),
                row("omp plugin", "C:\\u\\", "p"),
                row("Hook", "", "bare"),
            ]
        );
        assert_eq!(items(&Value::Null).len(), 0);
    }
}
