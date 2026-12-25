// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `mcp` card, "MCP connectors" (`secMcp` in `desktop/renderer/app.ts`, P-MCP.1, ADR-0020):
//! the saved MCP servers with Disable/Enable and Remove, and the "Add an MCP server" form. Auth and
//! config only: omp owns the MCP connection. Also holds the revision of that list, which the
//! Quick connect card shares.

use egui::{Id, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{ButtonKind, TextInput, Tone, badge, empty_state, keyed};
use lucid_ui_kit::type_scale::LABEL;
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, not_done, ready, refusal, s};
use super::super::form::{
    RowPress, after_last_row, field_row, field_width, fill_btn, note, on_badge, pick, prov,
    prov_head, prov_new, toggle_remove, trail_width,
};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Mcp {
        list: Fetch::new("/api/mcp"),
        ..Mcp::default()
    })
}

/// What the action in flight was, for the toast its reply brings.
#[derive(Debug)]
enum Pend {
    Add(String),
    Toggle,
    Remove,
}

#[derive(Default)]
struct Mcp {
    list: Fetch,
    act: Call,
    pend: Option<Pend>,
    seen_rev: Option<u64>,
    name: String,
    url: String,
    sse: bool,
    token: String,
}

/// Hand-written so the typed bearer token never reaches a log.
impl std::fmt::Debug for Mcp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mcp")
            .field("list", &self.list)
            .field("pend", &self.pend)
            .field("name", &self.name)
            .field("url", &self.url)
            .field("sse", &self.sse)
            .field(
                "token",
                &if self.token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .finish_non_exhaustive()
    }
}

impl Card for Mcp {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        // Quick connect adds servers too: follow the shared revision (`hydrateMcp` refills both).
        let rev = rev(ui);
        if self.seen_rev.is_some_and(|r| r != rev) {
            self.list.reload(ctx);
        }
        self.seen_rev = Some(rev);
        self.landed(ui, ctx);
        let mut act = None;
        if let Some(v) = ready(ui, self.list.poll(ctx)) {
            let servers = arr(v, "data");
            if servers.is_empty() {
                empty_state(
                    ui,
                    "No MCP servers yet. Add one below - it's handed to the agent via omp's native MCP support.",
                );
            }
            for m in servers {
                if let Some(a) = keyed(ui, ("mcp", s(m, "id"), s(m, "name")), |ui| {
                    server_row(ui, m, &self.act)
                }) {
                    act = Some(a);
                }
            }
        }
        if self.form(ui) {
            self.add(ui, ctx);
        }
        note(
            ui,
            "Auth + config only - **omp owns the MCP connection** (ADR-0020). The token is stored on this machine (git-ignored) and sent as an `Authorization: Bearer` header; MCP tool output is still scanned by the security gate. Enterprise IdP sign-in (Okta / Entra / GCP WIF) lands in P-MCP.2.",
        );
        match act {
            Some(RowAct::Toggle(id, on)) => {
                self.pend = Some(Pend::Toggle);
                let body = json!({ "id": id, "enabled": on }).to_string();
                self.act
                    .send(ctx, EngineCall::post("/api/mcp/toggle", body));
            }
            Some(RowAct::Remove(id)) => {
                self.pend = Some(Pend::Remove);
                let body = json!({ "id": id }).to_string();
                self.act
                    .send(ctx, EngineCall::post("/api/mcp/remove", body));
            }
            None => {}
        }
    }
}

impl Mcp {
    /// Acts on a landed reply. What was typed stays when the engine did not take it.
    fn landed(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Some(r) = self.act.poll() else { return };
        let pend = self.pend.take();
        bump_rev(ui);
        if let Some(why) = refusal(&r) {
            let title = match pend {
                Some(Pend::Add(_)) => "MCP connector not added",
                Some(Pend::Remove) => "Connector not removed",
                Some(Pend::Toggle) | None => "Connector not changed",
            };
            not_done(ctx, title, why);
            return;
        }
        // `fillSec` re-renders the card, so the form empties after every action.
        self.name.clear();
        self.url.clear();
        self.token.clear();
        self.sse = false;
        let meta = Some("omp owns the connection · tool output is still scanned".to_owned());
        match pend {
            Some(Pend::Add(name)) => {
                let who = if name.is_empty() { "Server" } else { &name };
                let mut t = ToastOpts::new(
                    "MCP connector added",
                    format!("{who} is configured - the agent picks it up on your next turn."),
                )
                .timeout(5000.0);
                t.meta = meta;
                ctx.toast(t);
            }
            Some(Pend::Remove) => ctx.toast(
                ToastOpts::new(
                    "Connector removed",
                    "The MCP server was removed; the agent drops it on the next turn.",
                )
                .timeout(3000.0),
            ),
            Some(Pend::Toggle) | None => {}
        }
    }

    /// The dashed "Add an MCP server" box; true when Connect was pressed.
    fn form(&mut self, ui: &mut Ui) -> bool {
        const PICK_W: f32 = 84.0;
        let busy = self.act.busy();
        prov_new(ui, "Add an MCP server", |ui| {
            let trail = trail_width(ui, &[&[("check", "Connect")]]).max(PICK_W);
            let w = field_width(ui, trail);
            let field = TextInput::new(&mut self.name, "Name").hint("e.g. Linear, internal-tools");
            field_row(ui, "Name", w, |ui| ui.add(field.width(w)), |_| {});
            let field = TextInput::new(&mut self.url, "Server URL")
                .hint("e.g. https://mcp.example.com/mcp (or /sse)");
            let kinds = [("http", "HTTP"), ("sse", "SSE")];
            let now = if self.sse { "sse" } else { "http" };
            let (_, (_, picked)) = field_row(
                ui,
                "Server URL",
                w,
                |ui| ui.add(field.width(w)),
                |ui| pick(ui, "Transport", now, trail, &kinds),
            );
            if let Some(kind) = picked {
                self.sse = kind == "sse";
            }
            let field = TextInput::new(&mut self.token, "Bearer token")
                .hint("Optional")
                .secret();
            field_row(
                ui,
                "Bearer token",
                w,
                |ui| ui.add(field.width(w)),
                |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        after_last_row(fill_btn(ui, "check", "Connect", ButtonKind::Ok)).clicked()
                    })
                    .inner
                },
            )
            .1
        })
    }

    fn add(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let name = self.name.trim().to_owned();
        let url = self.url.trim();
        if url.is_empty() {
            ctx.toast(
                ToastOpts::new("URL required", "Enter the MCP server's URL.").timeout(3000.0),
            );
            return;
        }
        let token = self.token.trim();
        let mut body = json!({
            "name": if name.is_empty() { "MCP server" } else { &name },
            "url": url,
            "transport": if self.sse { "sse" } else { "http" },
        });
        if !token.is_empty() {
            body["token"] = Value::from(token);
        }
        self.pend = Some(Pend::Add(name));
        self.act
            .send(ctx, EngineCall::post("/api/mcp", body.to_string()));
        ui.ctx().request_repaint();
    }
}

enum RowAct {
    Toggle(String, bool),
    Remove(String),
}

fn server_row(ui: &mut Ui, m: &Value, call: &Call) -> Option<RowAct> {
    prov(ui, |ui| {
        let tags = [(s(m, "transport"), Tone::Cyan)];
        prov_head(ui, None, s(m, "name"), &tags, |ui| {
            if b(m, "hasToken") {
                let token = format!("token ••{}", s(m, "tokenLast4"));
                badge(ui, &token, Tone::Cyan);
            }
            on_badge(ui, m);
        });
        let ink = look(ui.ctx()).txt_3;
        LABEL.mono().line_label(ui, s(m, "url"), ink);
        let press = ui.add_enabled_ui(!call.busy(), |ui| toggle_remove(ui, m));
        let id = s(m, "id").to_owned();
        Some(match press.inner? {
            RowPress::Toggle => RowAct::Toggle(id, !b(m, "enabled")),
            RowPress::Remove => RowAct::Remove(id),
        })
    })
}

fn rev_id() -> Id {
    Id::NULL.with("settings-mcp-list-rev")
}

/// The MCP server list's revision: bumped after every change, so both MCP cards reload.
pub(super) fn rev(ui: &Ui) -> u64 {
    ui.ctx().data(|d| d.get_temp(rev_id())).unwrap_or(0)
}

/// Marks the MCP server list changed.
pub(super) fn bump_rev(ui: &Ui) {
    ui.ctx().data_mut(|d| {
        let r: &mut u64 = d.get_temp_mut_or_default(rev_id());
        *r += 1;
    });
}

#[cfg(test)]
mod tests {
    use super::Mcp;

    #[test]
    fn debug_redacts_the_token() {
        let m = Mcp {
            token: "sk-live-1234".to_owned(),
            url: "https://mcp.example.com".to_owned(),
            ..Mcp::default()
        };
        let d = format!("{m:?}");
        assert!(!d.contains("sk-live-1234"), "{d}");
        assert!(
            d.contains("<redacted>") && d.contains("mcp.example.com"),
            "{d}"
        );
    }
}
