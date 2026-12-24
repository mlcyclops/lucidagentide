// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `compression` card, "Token compression" (`secCompression`, `desktop/renderer/app.ts:6478`,
//! toggle handler `:20675`): the headroom toggle with its `running · :<port>` badge when headroom
//! is installed, else the install hint. Reads and writes `/api/headroom` (`dev.ts:7129`).

use egui::Ui;
use lucid_ui_kit::parts::form::{Span, note_rich, toggle};
use lucid_ui_kit::parts::{NoteTone, Tone, badge};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value, json};

use super::super::form::lead;
use super::asksage::data;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, b, not_done, ready, refusal, s};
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
            self.st.reload(ctx);
            let refused = refusal(&r);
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
            if let Some(why) = refused {
                not_done(ctx, "Compression not changed", why);
            } else {
                ctx.toast(ToastOpts::new(title, desc).timeout(2800.0));
            }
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
            let busy = self.set.busy();
            let about = [Span::T("fewer tokens before they reach the model.")];
            lead(ui);
            let resp = ui
                .add_enabled_ui(!busy, |ui| {
                    toggle(ui, &mut on, "Compress context with headroom", &about)
                })
                .inner;
            if resp.changed() {
                self.want = on;
                let body = json!({ "enabled": on }).to_string();
                self.set.send(ctx, EngineCall::post("/api/headroom", body));
            }
            if b(hr, "running") {
                badge(ui, &format!("running · :{}", port(hr)), Tone::Green);
            }
            let version = hr
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("installed");
            note_rich(
                ui,
                NoteTone::Plain,
                "info",
                &[
                    Span::T("Runs entirely on your machine ("),
                    Span::T(version),
                    Span::T(
                        "). Request-routing + a gov-deployment security review are next - see ADR-0008.",
                    ),
                ],
            );
        } else {
            let hint = hr.map(|hr| s(hr, "installHint")).filter(|h| !h.is_empty());
            let hint = hint.unwrap_or("pip install headroom-ai[proxy]");
            note_rich(
                ui,
                NoteTone::Plain,
                "info",
                &[
                    Span::T("Optional: install "),
                    Span::B("headroom"),
                    Span::T(" to compress context on-device (60-95% fewer tokens). Run "),
                    Span::C(hint),
                    Span::T(", then this toggle appears."),
                ],
            );
        }
    }
}

fn port(st: &Value) -> String {
    st.get("port").map_or_else(String::new, ToString::to_string)
}
