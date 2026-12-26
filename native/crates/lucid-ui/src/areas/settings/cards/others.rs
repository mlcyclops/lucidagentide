// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `others` card (`secOthers` in `desktop/renderer/app.ts`): "More providers", the
//! third-party / non-U.S. list hidden behind a typed ACKNOWLEDGE gate. The flag lives in the
//! engine (`/api/thirdparty-ack`, `desktop/settings_store.ts`), so it stays in step with the
//! Provider Hub. The provider cards are the providers area's (`provCard`).

use std::borrow::Cow;

use egui::Ui;
use lucid_ui_kit::parts::form::{Span, note_link};
use lucid_ui_kit::parts::{Button, NoteTone, TextInput, empty_state};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::json;

use super::super::form::{bare_row, field_width, note_icon, note_lead, trail_width};
use super::providers::data;
use super::{Card, CardReq};
use crate::areas::providers::hub::HubSectionKey;
use crate::areas::providers::hub_ui::HubUi;
use crate::areas::settings::fetch::{Call, Fetch, Load, b, not_done, ready, refusal};
use crate::areas::{AreaCtx, EngineCall};

/// The typed gate (`.china-unlock`): the field and the button, enabled only for the exact word
/// (trimmed, as the original reads it). True when the button was clicked.
pub(super) fn ack_gate(ui: &mut Ui, typed: &mut String, prompt: &str, label: &str) -> bool {
    let w = field_width(ui, trail_width(ui, &[&[("", label)]]));
    let ready = typed.trim() == "ACKNOWLEDGE";
    bare_row(
        ui,
        w,
        |ui| ui.add(TextInput::new(typed, prompt).hint(prompt).width(w)),
        |ui| ui.add_enabled(ready, Button::new(label)).clicked(),
    )
    .1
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
            None => not_done(
                ctx,
                "More providers not changed",
                refusal(&r).unwrap_or_else(|| "The engine did not confirm it.".to_owned()),
            ),
        }
        self.acked = now;
        if now.is_none() {
            // Not known: ask the engine what it has.
            self.ack.reload(ctx);
        }
        if now != Some(true) {
            self.hub.forget_typed();
        }
        self.typed.clear();
    }
}

impl Card for Others {
    fn sub(&self) -> Option<Cow<'static, str>> {
        let read = || match self.ack.state() {
            Load::Ready(v) => data(v).is_some_and(|d| b(d, "acknowledged")),
            _ => false,
        };
        self.acked
            .unwrap_or_else(read)
            .then_some(Cow::Borrowed("third-party \u{b7} non-U.S. / custom"))
    }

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
        let load = self.ack.poll(ctx).clone();
        let Some(v) = ready(ui, &load) else { return };
        let acked = self
            .acked
            .unwrap_or_else(|| data(v).is_some_and(|d| b(d, "acknowledged")));
        note_lead(ui);
        if !acked {
            note_icon(
                ui,
                "shield",
                "**Third-party models (non-U.S. / custom)** - OpenRouter, DeepSeek, Kimi/Moonshot, Groq. These route to third-party or non-U.S. servers (or aggregate many origins) with **no U.S. data-sovereignty guarantee**; review each provider's terms before use.",
            );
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
        let said = [Span::T("You acknowledged the third-party risk.")];
        if note_link(ui, NoteTone::Ok, "check", &said, "Re-lock").clicked() && !self.set.busy() {
            let body = json!({ "acknowledge": false }).to_string();
            self.set.send(ctx, EngineCall::post(PATH, body));
        }
        self.hub.embed(ui, ctx, HubSectionKey::Open, |ui, auth| {
            if auth.others.is_empty() {
                empty_state(ui, "none");
            }
        });
    }
}
