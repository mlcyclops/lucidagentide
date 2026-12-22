// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `compression` card, "Token compression" (`secCompression`, `desktop/renderer/app.ts:6478`,
//! toggle handler `:20675`): the headroom toggle with its "running · :<port>" badge when headroom
//! is installed, else the install hint. Reads and writes `/api/headroom` (`dev.ts:7129`).

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value, json};

use super::asksage::{Tone, data, note, tok};
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, b, ready, s};
use crate::areas::{AreaCtx, EngineCall};

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Compression {
        st: Fetch::new("/api/headroom"),
        set: Call::default(),
        want: false,
    })
}

#[derive(Debug)]
struct Compression {
    st: Fetch,
    set: Call,
    /// The value sent while the call is in flight.
    want: bool,
}

impl Card for Compression {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.set.poll() {
            // `app.ts:20678`: the toast is shown whatever the reply (a failed POST still reads
            // "Compression on"); kept.
            let st = r.ok();
            let st = st.as_ref().and_then(data);
            let desc = if !self.want {
                "headroom proxy stopped.".to_owned()
            } else if let Some(st) = st.filter(|st| b(st, "running")) {
                format!("headroom proxy running on :{}.", port(st))
            } else {
                "headroom enabled - proxy will start.".to_owned()
            };
            let title = if self.want {
                "Compression on"
            } else {
                "Compression off"
            };
            ctx.toast(ToastOpts::new(title, desc).timeout(2800.0));
            self.st.reload(ctx);
        }
        let Some(v) = ready(ui, self.st.poll(ctx)).cloned() else {
            return;
        };
        let hr = data(&v);
        if let Some(hr) = hr.filter(|hr| b(hr, "installed")) {
            let mut on = if self.set.busy() {
                self.want
            } else {
                b(hr, "enabled")
            };
            ui.horizontal(|ui| {
                let resp = ui.add_enabled(
                    !self.set.busy(),
                    egui::Checkbox::new(&mut on, "Compress context with headroom"),
                );
                if resp.changed() {
                    self.want = on;
                    self.set.send(
                        ctx,
                        EngineCall::post("/api/headroom", json!({ "enabled": on }).to_string()),
                    );
                }
                if b(hr, "running") {
                    let green = tok(ctx, "green", ui.visuals().text_color());
                    ui.label(
                        RichText::new(format!("running · :{}", port(hr)))
                            .color(green)
                            .small(),
                    );
                }
            });
            ui.label("Fewer tokens before they reach the model.");
            let version = hr
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("installed");
            note(
                ui,
                ctx,
                Tone::Info,
                &format!(
                    "Runs entirely on your machine ({version}). Request-routing + a gov-deployment security review are next - see ADR-0008."
                ),
            );
        } else {
            let hint = hr.map(|hr| s(hr, "installHint")).filter(|h| !h.is_empty());
            let hint = hint.unwrap_or("pip install headroom-ai[proxy]");
            note(
                ui,
                ctx,
                Tone::Info,
                "Optional: install headroom to compress context on-device (60-95% fewer tokens). Run this, then this toggle appears:",
            );
            ui.label(RichText::new(hint).code());
        }
    }
}

fn port(st: &Value) -> String {
    st.get("port").map_or_else(String::new, ToString::to_string)
}
