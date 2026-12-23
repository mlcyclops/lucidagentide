// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `others` card (`secOthers` in `desktop/renderer/app.ts`): "More providers", the
//! third-party / non-U.S. list hidden behind a typed ACKNOWLEDGE gate. The flag lives in the
//! engine (`/api/thirdparty-ack`, `desktop/settings_store.ts`), so it stays in step with the
//! Provider Hub. The provider cards are the providers area's (`provCard`).

use egui::{Color32, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, button, one_line_label, text_field};
use serde_json::json;

use super::providers::data;
use super::{Card, CardReq};
use crate::areas::providers::hub::HubSectionKey;
use crate::areas::providers::hub_ui::HubUi;
use crate::areas::settings::fetch::{Call, Fetch, b, ready};
use crate::areas::{AreaCtx, EngineCall};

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
        hub: HubUi::new(),
        set: Call::default(),
        typed: String::new(),
        acked: None,
    })
}

#[derive(Debug)]
struct Others {
    ack: Fetch,
    hub: HubUi,
    set: Call,
    typed: String,
    /// The flag after the last set (the set reply), ahead of a reload of `ack`.
    acked: Option<bool>,
}

impl Others {
    fn land_set(&mut self, ctx: &AreaCtx<'_>) {
        let Some(r) = self.set.poll() else {
            return;
        };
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
}

impl Card for Others {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land_set(ctx);
        self.hub.background(ctx);
    }

    // Kept while something is under way, so its answer is still reported. The flag is read
    // again either way: the Provider Hub can change it.
    fn reopen(&mut self) -> bool {
        self.ack = Fetch::new(PATH);
        self.acked = None;
        self.typed.clear();
        self.hub.forget_typed();
        self.set.busy() || self.hub.pending()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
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
        self.hub.embed(ui, ctx, HubSectionKey::Open, |ui, auth| {
            if auth.others.is_empty() {
                one_line_label(ui, "none");
            }
        });
    }
}
