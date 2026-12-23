// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's `preview_inspect`, `preview_click` and `preview_type` (`pollPreviewInspect`): the
//! engine holds each call until the page on the Agent tab has answered it. Asked only while the
//! panel is open and that tab holds something.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::Ui;
use serde_json::{Map, Value, json};

use super::device::Device;
use crate::areas::{AreaCtx, EngineCall};

/// Between two questions to the engine.
const EVERY_S: f64 = 0.45;
/// How long a page has to answer.
const ANSWER_S: f64 = 3.0;
/// `DEVICE_NOTE`.
const NOTE: &str = "This preview can be viewed at device viewports (phone portrait/landscape, tablet landscape) via the phone icon in the preview toolbar. Use it when building or reviewing a PWA or a mobile/responsive layout.";
const NO_ANSWER: &str = "the preview didn't respond (no inspect bridge, or it's still loading)";

/// A command for the page: its id and what to do.
#[derive(Debug, PartialEq)]
pub(super) struct Command {
    pub(super) id: String,
    pub(super) command: Value,
}

impl Command {
    /// It changes the page, so the agent's screenshot is out of date.
    pub(super) fn acts(&self) -> bool {
        self.command.get("action").is_some_and(Value::is_string)
    }

    /// The fields of the `inspect` message.
    pub(super) fn message(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("id".into(), self.id.clone().into());
        m.insert("cmd".into(), self.command.clone());
        m
    }
}

/// See the module.
#[derive(Debug, Default)]
pub(super) struct Relay {
    next_at: f64,
    /// The question that is out; `Some(None)` once it was answered with nothing.
    #[expect(
        clippy::option_option,
        reason = "not asked, no answer yet, or nothing to do"
    )]
    asked: Option<Arc<Mutex<Option<Option<Command>>>>>,
    /// The command the page works on, and when to give up on it.
    waiting: Option<(Command, f64)>,
}

impl Relay {
    /// Moves on; returns a command to hand to the page now.
    pub(super) fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, device: Device) -> Option<Command> {
        let now = ui.input(|i| i.time);
        if self
            .waiting
            .as_ref()
            .is_some_and(|(_, until)| now >= *until)
        {
            self.answer(&json!({ "error": NO_ANSWER }), device, ctx);
        }
        let got = self
            .asked
            .as_ref()
            .and_then(|a| a.lock().unwrap_or_else(PoisonError::into_inner).take());
        if got.is_some() {
            self.asked = None;
        }
        if self.asked.is_none() && self.waiting.is_none() && got.is_none() && now >= self.next_at {
            self.next_at = now + EVERY_S;
            let inbox = Arc::new(Mutex::new(None));
            let to = Arc::clone(&inbox);
            ctx.engine().call(
                EngineCall::get("/api/preview/inspect/next"),
                Box::new(move |r| {
                    *to.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(r.ok().and_then(|b| read(&b)));
                }),
            );
            self.asked = Some(inbox);
        }
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(EVERY_S));
        got.flatten()
    }

    /// The page has it.
    pub(super) fn sent(&mut self, command: Command, now: f64) {
        self.waiting = Some((command, now + ANSWER_S));
    }

    /// Sends `result` for the command that waits, if it is the one with `id`. Returns whether it
    /// changed the page.
    pub(super) fn answered(
        &mut self,
        id: &str,
        result: &Value,
        device: Device,
        ctx: &AreaCtx<'_>,
    ) -> bool {
        let Some(acts) = self
            .waiting
            .as_ref()
            .filter(|(c, _)| c.id == id)
            .map(|(c, _)| c.acts())
        else {
            return false;
        };
        self.answer(result, device, ctx);
        acts
    }

    /// Answers `command` without a page.
    pub(super) fn refuse(&mut self, command: Command, device: Device, ctx: &AreaCtx<'_>) {
        self.waiting = Some((command, 0.0));
        self.answer(&json!({ "error": NO_ANSWER }), device, ctx);
    }

    fn answer(&mut self, result: &Value, device: Device, ctx: &AreaCtx<'_>) {
        let Some((command, _)) = self.waiting.take() else {
            return;
        };
        let mut result = result.clone();
        if let Some(fields) = result.as_object_mut() {
            fields.insert("viewport".into(), viewport(device));
        }
        // The tool times out by itself when this does not arrive.
        ctx.engine().call(
            EngineCall::post(
                "/api/preview/inspect/result",
                json!({ "id": command.id, "result": result }).to_string(),
            ),
            Box::new(|_| {}),
        );
    }
}

/// `currentViewportInfo`.
fn viewport(device: Device) -> Value {
    device.size().map_or_else(
        || json!({ "device": "desktop", "note": NOTE }),
        |s| json!({ "device": device.id(), "width": s.x, "height": s.y, "note": NOTE }),
    )
}

fn read(body: &str) -> Option<Command> {
    let mut reply: Value = serde_json::from_str(body).ok()?;
    let data = reply.get_mut("data")?;
    let id = data.get("id")?.as_str()?.to_owned();
    let command = data
        .get_mut("command")
        .map_or_else(|| json!({}), Value::take);
    Some(Command { id, command })
}
