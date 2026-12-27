// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `agents` card, "Remote agents" (`secAgents` in `desktop/renderer/app.ts`, P-AGENTFW.2,
//! ADR-0149): hermes / openclaw / ACP connections reached through the Lucid agent-firewall, with
//! Disable/Enable and Remove, and the "Add a remote agent" form.

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{ButtonKind, TextInput, Tone, badge, empty_state, keyed};
use lucid_ui_kit::type_scale::CODE_SMALL;
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, not_done, ready, refusal, s};
use super::super::form::{
    RowPress, after_last_row, bare_row, field_width, icon_btn, note_icon, on_badge, pick, prov,
    prov_head, prov_new, toggle_remove,
};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

const KINDS: [&str; 3] = ["hermes", "openclaw", "acp"];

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
        self.landed(ctx);
        let mut act = None;
        if let Some(v) = ready(ui, self.list.poll(ctx)) {
            let agents = arr(v, "data");
            if agents.is_empty() {
                empty_state(
                    ui,
                    "No remote agents yet. Add a hermes/openclaw connection below - it's proxied through the Lucid security firewall.",
                );
            }
            for a in agents {
                if let Some(x) = keyed(ui, ("agent", s(a, "id")), |ui| agent_row(ui, a, &self.act))
                {
                    act = Some(x);
                }
            }
        }
        if self.form(ui) {
            self.add(ctx);
        }
        note_icon(
            ui,
            "shield",
            "Remote agents (hermes/openclaw) are reached through the **Lucid agent-firewall**: every prompt is scanned before it leaves and every reply is scanned + returned as `UNTRUSTED_CONTENT`; the remote's permission asks default to **deny**. Prefer `--token-file` (absolute path) so no secret is stored here. See `docs/AGENT-FIREWALL.md`.",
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
    /// Acts on a landed reply. What was typed stays when the engine did not take it.
    fn landed(&mut self, ctx: &AreaCtx<'_>) {
        let Some(r) = self.act.poll() else { return };
        let pend = self.pend.take();
        if let Some(why) = refusal(&r) {
            self.list.reload(ctx);
            let title = match pend {
                Some(Pend::Add(_)) => "Remote agent not added",
                Some(Pend::Remove) => "Connection not removed",
                Some(Pend::Toggle) | None => "Connection not changed",
            };
            not_done(ctx, title, why);
            return;
        }
        // `fillSec` re-renders the card, so the form resets after every action.
        self.name.clear();
        self.command.clear();
        self.args.clear();
        self.kind = KINDS[0];
        self.allow = false;
        self.list.reload(ctx);
        match pend {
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

    fn form(&mut self, ui: &mut Ui) -> bool {
        const PICK_W: f32 = 110.0;
        const PERM_W: f32 = 160.0;
        let busy = self.act.busy();
        prov_new(ui, "Add a remote agent", |ui| {
            // The original's fields carry placeholders, not labels; one shared width.
            let w = field_width(ui, PICK_W);
            let field =
                TextInput::new(&mut self.name, "Agent name").hint("Name (e.g. Hermes prod)");
            let kinds = KINDS.map(|k| (k, k));
            let kind = self.kind;
            let (_, (_, picked)) = bare_row(
                ui,
                w,
                |ui| ui.add(field.width(w)),
                |ui| pick(ui, "Agent kind", kind, PICK_W, &kinds),
            );
            if let Some(kind) = picked {
                self.kind = kind;
            }
            let field = TextInput::new(&mut self.command, "Command")
                .hint("Command (e.g. hermes, openclaw, uvx)");
            ui.add(field.width(w));
            let field = TextInput::new(&mut self.args, "Args")
                .hint("Args (e.g. acp --url wss://host:18789 --token-file /abs/path)");
            ui.add(field.width(w));
            let policies = [
                ("deny", "permissions: deny"),
                ("allow", "permissions: allow"),
            ];
            let now = if self.allow { "allow" } else { "deny" };
            let mut picked = None;
            let (_, go) = bare_row(
                ui,
                PERM_W,
                |ui| {
                    let (r, p) = pick(ui, "Permissions", now, PERM_W, &policies);
                    picked = p;
                    r
                },
                |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        after_last_row(icon_btn(ui, "check", "Connect", ButtonKind::Ok)).clicked()
                    })
                    .inner
                },
            );
            if let Some(policy) = picked {
                self.allow = policy == "allow";
            }
            go
        })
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
fn agent_row(ui: &mut Ui, a: &Value, call: &Call) -> Option<(String, Option<bool>)> {
    prov(ui, |ui| {
        let tags = [(s(a, "kind"), Tone::Cyan)];
        prov_head(ui, None, s(a, "name"), &tags, |ui| {
            let policy = format!("perm: {}", s(a, "permissionPolicy"));
            badge(ui, &policy, Tone::Cyan);
            on_badge(ui, a);
        });
        let args: Vec<&str> = arr(a, "args").iter().filter_map(Value::as_str).collect();
        let line = format!("{} {}", s(a, "command"), args.join(" "));
        let ink = look(ui.ctx()).txt_2;
        CODE_SMALL.line_label(ui, &line, ink);
        let press = ui.add_enabled_ui(!call.busy(), |ui| toggle_remove(ui, a));
        let on = match press.inner? {
            RowPress::Toggle => Some(!b(a, "enabled")),
            RowPress::Remove => None,
        };
        Some((s(a, "id").to_owned(), on))
    })
}
