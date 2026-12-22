// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `others` card (`secOthers` in `desktop/renderer/app.ts`): "More providers", the
//! third-party / non-U.S. list hidden behind a typed ACKNOWLEDGE gate. The flag lives in the
//! engine (`/api/thirdparty-ack`, `desktop/settings_store.ts`), so it stays in step with the
//! Provider Hub. Each provider is one summary line; its config body is the providers area's
//! `provCard`.

use egui::{Color32, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, button, one_line_label, text_field};
use serde_json::json;

use super::providers::{data, summary_row};
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, Load, arr, b, ready, s};
use crate::areas::{AreaCtx, EngineCall};

/// Voice and judgment providers ride the `others` plumbing but have their own cards
/// (`HUB_NON_MODEL_EXCLUDE`).
const NON_MODEL: [&str; 2] = ["elevenlabs", "typesafe"];

/// The typed gate (`.china-unlock`): the prompt line, the field and the button, enabled only for
/// the exact word (trimmed, as the original reads it). True when the button was clicked.
pub(super) fn ack_gate(ui: &mut Ui, typed: &mut String, prompt: &str, label: &str) -> bool {
    one_line_label(ui, prompt);
    let mut go = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().text_edit_width = 220.0;
        text_field(ui, typed, prompt);
        go = ui
            .add_enabled(typed.trim() == "ACKNOWLEDGE", egui::Button::new(label))
            .clicked();
    });
    go
}

/// The engine-held acknowledgment flag.
const PATH: &str = "/api/thirdparty-ack";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Others {
        ack: Fetch::new(PATH),
        auth: Fetch::new("/api/auth"),
        set: Call::default(),
        typed: String::new(),
        acked: None,
    })
}

#[derive(Debug)]
struct Others {
    ack: Fetch,
    auth: Fetch,
    set: Call,
    typed: String,
    /// The flag after the last set (the set reply), ahead of a reload of `ack`.
    acked: Option<bool>,
}

impl Card for Others {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.set.poll() {
            let now = r.as_ref().ok().and_then(data).map(|d| b(d, "acknowledged"));
            match now {
                Some(true) => ctx.toast(
                    ToastOpts::new(
                        "More providers revealed",
                        "Third-party / non-U.S. providers are now listed. You accepted the data risk.",
                    )
                    .timeout(3600.0),
                ),
                Some(false) => ctx.toast(
                    ToastOpts::new(
                        "Re-locked",
                        "Third-party providers are hidden again behind the acknowledgment.",
                    )
                    .timeout(2600.0),
                ),
                None => {}
            }
            // `!!(await bridge.setThirdPartyAck(..))?.acknowledged`: no answer reads as locked.
            self.acked = Some(now.unwrap_or(false));
            self.typed.clear();
        }
        let pal = ctx.palette();
        let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
        let load = self.ack.poll(ctx).clone();
        let Some(v) = ready(ui, &load) else { return };
        let acked = self
            .acked
            .unwrap_or_else(|| data(v).is_some_and(|d| b(d, "acknowledged")));
        if !acked {
            ui.label(
                RichText::new(
                    "Third-party models (non-U.S. / custom) - OpenRouter, DeepSeek, Kimi/Moonshot, Groq. These route to third-party or non-U.S. servers (or aggregate many origins) with no U.S. data-sovereignty guarantee; review each provider's terms before use.",
                )
                .color(col("red")),
            );
            ui.add_space(6.0);
            if ack_gate(ui, &mut self.typed, "Type ACKNOWLEDGE to reveal", "Reveal")
                && !self.set.busy()
            {
                self.set.send(
                    ctx,
                    EngineCall::post(PATH, json!({ "acknowledge": true }).to_string()),
                );
            }
            return;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("You acknowledged the third-party risk.").color(col("green")));
            if button(ui, "Re-lock").clicked() && !self.set.busy() {
                self.set.send(
                    ctx,
                    EngineCall::post(PATH, json!({ "acknowledge": false }).to_string()),
                );
            }
        });
        ui.add_space(6.0);
        let auth = self.auth.poll(ctx).clone();
        if let Load::Ready(a) = &auth {
            let list: Vec<_> = data(a)
                .map_or(&[][..], |d| arr(d, "others"))
                .iter()
                .filter(|p| !NON_MODEL.contains(&s(p, "id")))
                .collect();
            if list.is_empty() {
                one_line_label(ui, "none");
            }
            for p in list {
                summary_row(ui, ctx, p);
            }
        } else {
            ready(ui, &auth);
        }
    }
}
