// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `agents` card, "Remote agents" (`secAgents` in `desktop/renderer/app.ts`, P-AGENTFW.2,
//! ADR-0149): hermes / openclaw / ACP connections reached through the Lucid agent-firewall, with
//! Disable/Enable and Remove, and the "Add a remote agent" form.

use egui::{ComboBox, Label, RichText, Ui, vec2};
use lucid_ui_kit::widgets::{ToastOpts, button, text_field};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, ready, s};
use super::mcp::{GAP, Tone, badge, boxed, field_width, head, hint, name_node, note, on_badge};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

const KINDS: [&str; 3] = ["hermes", "openclaw", "acp"];
const PICK_W: f32 = 110.0;
const PERM_W: f32 = 160.0;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Agents {
        list: Fetch::new("/api/agents"),
        kind: KINDS[0],
        ..Agents::default()
    })
}

#[derive(Debug)]
enum Pend {
    Add(String),
    Toggle,
    Remove,
}

#[derive(Debug, Default)]
struct Agents {
    list: Fetch,
    act: Call,
    pend: Option<Pend>,
    name: String,
    kind: &'static str,
    command: String,
    args: String,
    allow: bool,
}

impl Card for Agents {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        self.landed(ctx);
        let mut act = None;
        if let Some(v) = ready(ui, self.list.poll(ctx)) {
            let agents = arr(v, "data");
            if agents.is_empty() {
                ui.label(
                    "No remote agents yet. Add a hermes/openclaw connection below - it's proxied through the Lucid security firewall.",
                );
            }
            for a in agents {
                if let Some(x) = agent_row(ui, ctx, a, &self.act) {
                    act = Some(x);
                }
            }
        }
        if self.form(ui, ctx) {
            self.add(ctx);
        }
        note(
            ui,
            "Remote agents (hermes/openclaw) are reached through the Lucid agent-firewall: every prompt is scanned before it leaves and every reply is scanned + returned as UNTRUSTED_CONTENT; the remote's permission asks default to deny. Prefer --token-file (absolute path) so no secret is stored here. See docs/AGENT-FIREWALL.md.",
        );
        match act {
            Some((id, Some(on))) => {
                self.pend = Some(Pend::Toggle);
                let body = json!({ "id": id, "enabled": on }).to_string();
                self.act
                    .send(ctx, EngineCall::post("/api/agents/toggle", body));
            }
            Some((id, None)) => {
                self.pend = Some(Pend::Remove);
                let body = json!({ "id": id }).to_string();
                self.act
                    .send(ctx, EngineCall::post("/api/agents/remove", body));
            }
            None => {}
        }
    }
}

impl Agents {
    /// Acts on a landed reply; like the original, the toast does not depend on the reply.
    fn landed(&mut self, ctx: &AreaCtx<'_>) {
        if self.act.poll().is_none() {
            return;
        }
        // `fillSec` re-renders the card, so the form resets after every action.
        self.name.clear();
        self.command.clear();
        self.args.clear();
        self.kind = KINDS[0];
        self.allow = false;
        self.list.reload(ctx);
        match self.pend.take() {
            Some(Pend::Add(name)) => {
                let who = if name.is_empty() { "Agent" } else { &name };
                let mut t = ToastOpts::new(
                    "Remote agent added",
                    format!("{who} is proxied through the Lucid firewall. The agent picks it up on your next turn."),
                )
                .timeout(5000.0);
                t.meta = Some("scanned both ways · permissions default deny".to_owned());
                ctx.toast(t);
            }
            Some(Pend::Remove) => ctx.toast(
                ToastOpts::new(
                    "Connection removed",
                    "The remote agent was removed; the agent drops it next turn.",
                )
                .timeout(3000.0),
            ),
            Some(Pend::Toggle) | None => {}
        }
    }

    fn form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        let busy = self.act.busy();
        let mut go = false;
        boxed(ui, ctx, "line-soft", |ui| {
            ui.label(RichText::new("+ Add a remote agent").strong());
            // The original's fields carry placeholders, not labels; one shared width.
            let w = field_width(ui, PICK_W);
            ui.spacing_mut().text_edit_width = w;
            ui.horizontal(|ui| {
                let r = text_field(ui, &mut self.name, "Agent name");
                hint(ui, &r, &self.name, "Name (e.g. Hermes prod)");
                let r = ComboBox::from_id_salt("agentKind")
                    .width(PICK_W - 16.0)
                    .selected_text(self.kind)
                    .show_ui(ui, |ui| {
                        for k in KINDS {
                            ui.selectable_value(&mut self.kind, k, k);
                        }
                    });
                name_node(ui, &r.response, "Agent kind");
            });
            let r = text_field(ui, &mut self.command, "Command");
            hint(
                ui,
                &r,
                &self.command,
                "Command (e.g. hermes, openclaw, uvx)",
            );
            let r = text_field(ui, &mut self.args, "Args");
            hint(
                ui,
                &r,
                &self.args,
                "Args (e.g. acp --url wss://host:18789 --token-file /abs/path)",
            );
            ui.horizontal(|ui| {
                let r = ComboBox::from_id_salt("agentPerm")
                    .width(PERM_W - 16.0)
                    .selected_text(if self.allow {
                        "permissions: allow"
                    } else {
                        "permissions: deny"
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.allow, false, "permissions: deny");
                        ui.selectable_value(&mut self.allow, true, "permissions: allow");
                    });
                name_node(ui, &r.response, "Permissions");
                go = ui
                    .add_enabled_ui(!busy, |ui| button(ui, "Connect"))
                    .inner
                    .clicked();
            });
        });
        go
    }

    fn add(&mut self, ctx: &AreaCtx<'_>) {
        let name = self.name.trim().to_owned();
        let command = self.command.trim();
        if command.is_empty() {
            ctx.toast(
                ToastOpts::new(
                    "Command required",
                    "Enter the command that starts the remote agent's ACP server (e.g. hermes acp).",
                )
                .timeout(4000.0),
            );
            return;
        }
        let body = json!({
            "name": if name.is_empty() { "Remote agent" } else { &name },
            "kind": self.kind,
            "command": command,
            "args": self.args.trim(),
            "permissionPolicy": if self.allow { "allow" } else { "deny" },
        });
        self.pend = Some(Pend::Add(name));
        self.act
            .send(ctx, EngineCall::post("/api/agents", body.to_string()));
    }
}

/// One saved connection; returns `(id, Some(enable))` for Disable/Enable, `(id, None)` for Remove.
fn agent_row(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    a: &Value,
    call: &Call,
) -> Option<(String, Option<bool>)> {
    let on = b(a, "enabled");
    let id = s(a, "id");
    let mut act = None;
    boxed(ui, ctx, "line", |ui| {
        head(
            ui,
            |ui| {
                badge(
                    ui,
                    ctx,
                    &format!("perm: {}", s(a, "permissionPolicy")),
                    Tone::Set,
                );
                on_badge(ui, ctx, a);
            },
            |ui| {
                ui.add(Label::new(RichText::new(s(a, "name")).strong()).truncate());
                badge(ui, ctx, s(a, "kind"), Tone::Set);
            },
        );
        let args: Vec<&str> = arr(a, "args").iter().filter_map(Value::as_str).collect();
        let line = format!("{} {}", s(a, "command"), args.join(" "));
        ui.add(Label::new(RichText::new(line).code()).truncate());
        ui.add_enabled_ui(!call.busy(), |ui| {
            ui.horizontal(|ui| {
                if button(ui, if on { "Disable" } else { "Enable" }).clicked() {
                    act = Some((id.to_owned(), Some(!on)));
                }
                if button(ui, "Remove").clicked() {
                    act = Some((id.to_owned(), None));
                }
            });
        });
    });
    act
}
