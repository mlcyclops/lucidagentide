// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `mcp` card, "MCP connectors" (`secMcp` in `desktop/renderer/app.ts`, P-MCP.1, ADR-0020):
//! the saved MCP servers with Disable/Enable and Remove, and the "Add an MCP server" form. Auth and
//! config only: omp owns the MCP connection. Also holds the small drawing helpers the other
//! Connectors cards share (badge, hinted field, the MCP list revision).

use egui::{
    Align, Color32, ComboBox, CornerRadius, Frame, Id, Label, Layout, Response, RichText, Stroke,
    TextStyle, Ui, vec2,
};
use lucid_ui_kit::widgets::{ToastOpts, button, one_line_label, secret_field, text_field};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, ready, s};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// Room between controls (the kit box audit's `MIN_GAP` is 6 px).
pub(super) const GAP: f32 = 8.0;
/// Width of a form field label column.
const LABEL_W: f32 = 96.0;
/// Width of the transport picker.
const PICK_W: f32 = 84.0;
/// Widest a form field grows.
const FIELD_MAX: f32 = 380.0;
/// Room for the Connect button beside the token field.
const CONNECT_W: f32 = 100.0;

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
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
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
                ui.label(
                    "No MCP servers yet. Add one below - it's handed to the agent via omp's native MCP support.",
                );
            }
            for m in servers {
                if let Some(a) = server_row(ui, ctx, m, &self.act) {
                    act = Some(a);
                }
            }
        }
        if self.form(ui, ctx) {
            self.add(ui, ctx);
        }
        note(
            ui,
            "Auth + config only - omp owns the MCP connection (ADR-0020). The token is stored on this machine (git-ignored) and sent as an Authorization: Bearer header; MCP tool output is still scanned by the security gate. Enterprise IdP sign-in (Okta / Entra / GCP WIF) lands in P-MCP.2.",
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
    /// Acts on a landed reply. The original toasts and reloads whatever the engine answered
    /// (`bridge.post` swallows failures), so a failed add still says "added": kept, flagged.
    fn landed(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if self.act.poll().is_none() {
            return;
        }
        // `fillSec` re-renders the card, so the form empties after every action.
        self.name.clear();
        self.url.clear();
        self.token.clear();
        self.sse = false;
        bump_rev(ui);
        let meta = Some("omp owns the connection · tool output is still scanned".to_owned());
        match self.pend.take() {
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
    fn form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        let busy = self.act.busy();
        let mut go = false;
        boxed(ui, ctx, "line-soft", |ui| {
            ui.label(RichText::new("+ Add an MCP server").strong());
            let w = field_width(ui, LABEL_W + CONNECT_W);
            ui.spacing_mut().text_edit_width = w;
            form_row(ui, "Name", |ui| {
                let r = text_field(ui, &mut self.name, "Name");
                hint(ui, &r, &self.name, "e.g. Linear, internal-tools");
            });
            form_row(ui, "Server URL", |ui| {
                let r = text_field(ui, &mut self.url, "Server URL");
                hint(
                    ui,
                    &r,
                    &self.url,
                    "e.g. https://mcp.example.com/mcp (or /sse)",
                );
                let r = ComboBox::from_id_salt("mcpTransport")
                    .width(PICK_W - 16.0)
                    .selected_text(if self.sse { "SSE" } else { "HTTP" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.sse, false, "HTTP");
                        ui.selectable_value(&mut self.sse, true, "SSE");
                    });
                name_node(ui, &r.response, "Transport");
            });
            form_row(ui, "Bearer token", |ui| {
                let r = secret_field(ui, &mut self.token, "Bearer token");
                hint(ui, &r, &self.token, "Optional");
                go = ui
                    .add_enabled_ui(!busy, |ui| button(ui, "Connect"))
                    .inner
                    .clicked();
            });
        });
        go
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

fn server_row(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &Value, call: &Call) -> Option<RowAct> {
    let on = b(m, "enabled");
    let id = s(m, "id");
    let mut act = None;
    boxed(ui, ctx, "line", |ui| {
        head(
            ui,
            |ui| {
                if b(m, "hasToken") {
                    badge(
                        ui,
                        ctx,
                        &format!("token ••{}", s(m, "tokenLast4")),
                        Tone::Set,
                    );
                }
                on_badge(ui, ctx, m);
            },
            |ui| {
                ui.add(Label::new(RichText::new(s(m, "name")).strong()).truncate());
                badge(ui, ctx, s(m, "transport"), Tone::Set);
            },
        );
        ui.add(Label::new(RichText::new(s(m, "url")).monospace().weak()).truncate());
        ui.add_enabled_ui(!call.busy(), |ui| {
            ui.horizontal(|ui| {
                if button(ui, if on { "Disable" } else { "Enable" }).clicked() {
                    act = Some(RowAct::Toggle(id.to_owned(), !on));
                }
                if button(ui, "Remove").clicked() {
                    act = Some(RowAct::Remove(id.to_owned()));
                }
            });
        });
    });
    act
}

// Shared by the Connectors cards.

/// The badge looks (`.abadge.ok`, `.set`, `.none`).
#[derive(Debug, Clone, Copy)]
pub(super) enum Tone {
    Ok,
    Set,
    None,
}

/// A small pill badge, never wrapping.
pub(super) fn badge(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str, tone: Tone) -> Response {
    let p = ctx.palette();
    let tok = match tone {
        Tone::Ok => "green",
        Tone::Set => "cyan",
        Tone::None => "txt-4",
    };
    let c = p.color(tok).unwrap_or(Color32::GRAY);
    let mut t = RichText::new(text).size(11.0).color(c).strong();
    if matches!(tone, Tone::Set) {
        t = t.monospace();
    }
    Frame::new()
        .fill(c.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, c.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(vec2(7.0, 1.0))
        .show(ui, |ui| ui.add(Label::new(t).extend()))
        .inner
}

/// The "on" / "off" badge.
pub(super) fn on_badge(ui: &mut Ui, ctx: &AreaCtx<'_>, row: &Value) {
    if b(row, "enabled") {
        badge(ui, ctx, "on", Tone::Ok);
    } else {
        badge(ui, ctx, "off", Tone::None);
    }
}

/// A `.prov` box (dashed in the original for the add form; a weaker line here).
pub(super) fn boxed(ui: &mut Ui, ctx: &AreaCtx<'_>, line: &str, add: impl FnOnce(&mut Ui)) {
    let p = ctx.palette();
    let line = p.color(line).unwrap_or(Color32::GRAY);
    Frame::new()
        .stroke(Stroke::new(1.0, line))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// A row header: `left` (name, ellipsized) and `right` (status badges, drawn right to left).
pub(super) fn head(ui: &mut Ui, right: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            right(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), left);
        });
    });
}

/// A labelled form row (`.prov-field`).
pub(super) fn form_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(LABEL_W, ui.spacing().interact_size.y),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_width(LABEL_W);
                one_line_label(ui, label);
            },
        );
        add(ui);
    });
}

/// One width for every stacked field: what is left after `beside` and the gaps, capped.
pub(super) fn field_width(ui: &Ui, beside: f32) -> f32 {
    (ui.available_width() - beside - 2.0 * GAP).clamp(120.0, FIELD_MAX)
}

/// Paints `text` as the placeholder of an empty field (the kit fields have none: kit candidate).
pub(super) fn hint(ui: &Ui, r: &Response, value: &str, text: &str) {
    if !value.is_empty() {
        return;
    }
    let font = TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().weak_text_color();
    let rect = r
        .rect
        .shrink2(vec2(lucid_ui_kit::widgets::field_inset(ui), 0.0));
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    ui.painter().with_clip_rect(rect).galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

/// Gives a control without its own text an accessible name.
pub(super) fn name_node(ui: &Ui, r: &Response, name: &str) {
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(name));
}

/// A `.set-note` paragraph: wraps, weaker text.
pub(super) fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak().size(12.0));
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
