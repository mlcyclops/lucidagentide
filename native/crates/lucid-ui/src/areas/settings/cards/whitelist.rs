// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Network Whitelist card (`secWhitelist` and its click handlers in `desktop/renderer/app.ts`):
//! the egress posture toggles, the curated entries, the add form and the footnote. The engine
//! validates entries (`upsertEntry` in `desktop/network_whitelist.ts`); the card shows its verdict.
//!
//! Not drawn: the auth disclosure, the Rotate popover and the last-4 / rotation badges. They need
//! the credential vault, which lives in the Electron main process (`credStore`, `credList`,
//! `credRotate`), and no engine route reaches it.

use egui::{Color32, ComboBox, RichText, Ui};
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, icon_button, one_line_label, text_field, tooltip,
};
use serde_json::{Value, json};

use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, b, ready, s};
use crate::areas::{AreaCtx, EngineCall};

const LIST: &str = "/api/whitelist";
const POSTURE: &str = "/api/whitelist/posture";
const REMOVE: &str = "/api/whitelist/remove";

/// `WL_SCOPE_LABEL`.
fn scope_label(scope: &str) -> &str {
    match scope {
        "always" => "Always",
        "project" => "Project",
        "loop" => "This loop",
        other => other,
    }
}

/// `WL_SCOPE_TIP`.
fn scope_tip(scope: &str) -> &'static str {
    match scope {
        "always" => "Auto-allows in every session, everywhere.",
        "project" => "Auto-allows only while this workspace is open.",
        "loop" => "Auto-allows only during a /goal loop run.",
        _ => "",
    }
}

const SEARCH_TIP: &str = "For personal / non-enterprise use|Lets the agent search the web with the built-in search providers, no prompt each time. Enterprise users: web access is managed by your organization - contact your Support Desk to request it.";
const ALL_TIP: &str = "For personal / non-enterprise use|The agent can reach any website AND your local network (LAN) without asking. It STILL asks before a public IP address or a site on a foreign country's domain. Turn this OFF to enforce the curated whitelist below instead. Enterprise users: contact your Support Desk to request whitelisted sites.";

/// `budgetRaw ? Math.max(0, Math.floor(Number(budgetRaw))) : undefined`; a non-number is `NaN`,
/// returned as `null`, which `Whitelist::submit` refuses.
fn budget(raw: &str) -> Option<Value> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    // `Number()` also reads unsigned 0x / 0b / 0o integers; Rust floats cover the rest
    // (decimals, exponents, a sign, "Infinity" and "NaN" both end as null).
    let radix = |p: &str| {
        let (r, digits) = match p.get(..2).map(str::to_ascii_lowercase).as_deref() {
            Some("0x") => (16, &p[2..]),
            Some("0b") => (2, &p[2..]),
            Some("0o") => (8, &p[2..]),
            _ => return None,
        };
        Some(
            u64::from_str_radix(digits, r)
                .ok()
                .filter(|_| !digits.starts_with('+')),
        )
    };
    Some(match radix(t) {
        Some(Some(n)) => json!(n),
        Some(None) => Value::Null,
        None => match t.parse::<f64>() {
            Ok(n) if n.is_finite() => json!(n.floor().max(0.0)),
            // Math.max(0, -Infinity) is 0; Rust also reads "-inf", which Number() does not.
            Ok(_) if t == "-Infinity" => json!(0.0),
            _ => Value::Null,
        },
    })
}

/// Which posture toggle a call flips.
#[derive(Debug, Clone, Copy)]
enum Toggle {
    Search,
    All,
}

#[derive(Debug, Default)]
struct Form {
    pattern: String,
    ip: bool,
    internal: bool,
    scope: &'static str,
    budget: String,
}

#[derive(Debug)]
struct Whitelist {
    list: Fetch,
    posture: Fetch,
    form: Form,
    add: Call,
    /// The pattern and scope of the add in flight, for its toast.
    adding: (String, &'static str),
    toggle: Call,
    toggled: Option<(Toggle, bool)>,
    remove: Call,
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Whitelist {
        list: Fetch::new(LIST),
        posture: Fetch::new(POSTURE),
        form: Form {
            scope: "always",
            ..Form::default()
        },
        add: Call::default(),
        adding: (String::new(), "always"),
        toggle: Call::default(),
        toggled: None,
        remove: Call::default(),
    })
}

fn badge(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str, tone: &str, tip: &str) {
    let c = ctx.palette().color(tone).unwrap_or(Color32::GRAY);
    let r = ui.add(
        egui::Label::new(RichText::new(text).small().color(c))
            .truncate()
            .show_tooltip_when_elided(tip.is_empty()),
    );
    if !tip.is_empty() {
        tooltip(r, tip);
    }
}

/// `ToastOpts` with small print (the kit has no `meta` builder).
fn meta(mut t: ToastOpts, meta: &str) -> ToastOpts {
    t.meta = Some(meta.to_owned());
    t
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

impl Whitelist {
    /// `fillSec` redraws the whole card, so the form's typed values reset after every action.
    fn reset_form(&mut self) {
        self.form = Form {
            scope: "always",
            ..Form::default()
        };
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.toggle.poll() {
            // `state.posture = r`: what the toggle returned replaces the fetched one.
            if let Ok(v) = &r
                && v.get("data").is_some_and(Value::is_object)
            {
                self.posture.set(v.clone());
            }
            self.reset_form();
            // The original toasts whatever the POST returned.
            if let Some((which, on)) = self.toggled.take() {
                ctx.toast(match (which, on) {
                    (Toggle::Search, true) => ToastOpts::new("Web search on", "The agent can search the web with the built-in providers, no prompt.").timeout(2600.0),
                    (Toggle::Search, false) => ToastOpts::new("Web search off", "The agent will ask before each web search.").timeout(2600.0),
                    (Toggle::All, true) => meta(ToastOpts::new("Allow all on", "The agent can reach any site + your LAN (it still asks for public IPs and foreign-country sites).").timeout(3400.0), "applies immediately, no restart"),
                    (Toggle::All, false) => meta(ToastOpts::new("Whitelist enforced", "Only whitelisted sites auto-allow now - everything else asks first.").timeout(3400.0), "applies immediately, no restart"),
                });
            }
        }
        if let Some(r) = self.add.poll() {
            let saved = r.is_ok_and(|v| v.get("data").is_some_and(Value::is_object));
            if saved {
                let (pattern, scope) = std::mem::take(&mut self.adding);
                let scoped = if scope == "always" {
                    String::new()
                } else {
                    format!(" ({} scope)", scope_label(scope).to_lowercase())
                };
                self.reset_form();
                self.list.reload(ctx);
                // Allow-all may have been switched in another window (`app.ts:6901`).
                self.posture.reload(ctx);
                ctx.toast(meta(
                    ToastOpts::new(
                        "Added to whitelist",
                        format!("{pattern} will auto-allow{scoped}."),
                    )
                    .timeout(4200.0),
                    "under the managed ceiling · fail-closed",
                ));
            } else {
                ctx.toast(
                    ToastOpts::new("Not added", "That entry was rejected - check the pattern.")
                        .tone(ToastTone::Warn)
                        .timeout(4000.0),
                );
            }
        }
        // The original reloads and toasts "Removed" whatever the POST returned.
        if self.remove.poll().is_some() {
            self.reset_form();
            self.list.reload(ctx);
            ctx.toast(
                ToastOpts::new("Removed", "The whitelist entry was removed.").timeout(2600.0),
            );
        }
    }

    fn toggles(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Value) {
        let locked = b(p, "managedLocked");
        // Until the answer is in, the box still shows the old value: a second click would send the
        // same value again instead of taking the first one back.
        let open = !locked && !self.toggle.busy();
        let rows: [(Toggle, &str, &str, &str, &str); 2] = [
            (
                Toggle::Search,
                "allowWebSearch",
                "Allow web search",
                "Allow web search - let the agent search the web (built-in providers).",
                SEARCH_TIP,
            ),
            (
                Toggle::All,
                "allowAll",
                "Allow all websites + local LAN",
                "Allow all websites + local LAN - reach any site + your local network without asking.",
                ALL_TIP,
            ),
        ];
        for (which, key, name, text, tip) in rows {
            let row = egui::vec2(ui.available_width(), 28.0);
            ui.allocate_ui_with_layout(
                row,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let mut on = b(p, key);
                    let r = ui.add_enabled(open, egui::Checkbox::without_text(&mut on));
                    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
                    ui.add_space(2.0);
                    icon_button(ui, "i", tip);
                    one_line_label(ui, text);
                    if r.changed() {
                        let field = if matches!(which, Toggle::Search) {
                            "allowWebSearch"
                        } else {
                            "allowAll"
                        };
                        self.toggled = Some((which, on));
                        self.toggle.send(
                            ctx,
                            EngineCall::post(POSTURE, json!({ field: on }).to_string()),
                        );
                    }
                },
            );
        }
        if locked {
            note(
                ui,
                "Managed by your organization - the curated whitelist is enforced. Contact your Support Desk to request a site.",
            );
        } else {
            note(
                ui,
                "The curated whitelist below is enforced only when \"Allow all\" is off. Even with allow-all on, the agent still asks before a public IP or a foreign-country site.",
            );
        }
    }

    fn entries(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, list: &Value) {
        let entries = list
            .get("data")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        if entries.is_empty() {
            note(
                ui,
                "No whitelisted sites yet. Add a domain or IP range below - a match auto-allows the agent's network calls to it (still under any managed policy).",
            );
        }
        for e in entries {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                one_line_label(ui, s(e, "pattern"));
                ui.horizontal_wrapped(|ui| {
                    badge(ui, ctx, if s(e, "kind") == "ip" { "IP" } else { "domain" }, "accent", "");
                    let zone = s(e, "zone");
                    badge(ui, ctx, zone, if zone == "internal" { "green" } else { "accent" }, "");
                    let scope = s(e, "scope");
                    badge(ui, ctx, scope_label(scope), "green", &format!("Trust scope|{}", scope_tip(scope)));
                    if let Some(n) = e.get("callBudget").and_then(Value::as_f64) {
                        badge(ui, ctx, &format!("{n}/loop"), "accent", &format!("Call budget|Auto-allows at most {n} call(s) to this host per loop, then falls through to the gate."));
                    }
                    if let Some(a) = e.get("auth").filter(|a| a.is_object()) {
                        let user = s(a, "username");
                        let text = if user.is_empty() { s(a, "kind").to_owned() } else { format!("{} · {user}", s(a, "kind")) };
                        badge(ui, ctx, &text, "accent", &format!("Auth attached|{} · stored OS-encrypted; the whitelist keeps only a reference, never the secret.", s(a, "kind")));
                    }
                });
                let id = s(e, "id");
                if ui.add_enabled(!self.remove.busy(), egui::Button::new("Remove")).clicked() {
                    self.remove.send(ctx, EngineCall::post(REMOVE, json!({ "id": id }).to_string()));
                }
            });
        }
    }

    fn form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            one_line_label(ui, "Add to whitelist");
            let f = &mut self.form;
            ui.horizontal(|ui| {
                ui.set_width(ui.available_width());
                let r = text_field(ui, &mut f.pattern, "Pattern");
                tooltip(r, "Pattern|A domain wildcard (*.com), an exact host (api.example.com), or an IP / CIDR range (10.0.0.0/8).");
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ComboBox::from_id_salt("wlKind")
                    .selected_text(if f.ip { "IP / CIDR" } else { "Domain" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut f.ip, false, "Domain");
                        ui.selectable_value(&mut f.ip, true, "IP / CIDR");
                    })
                    .response
                    .on_hover_text("Kind: a domain pattern, or a single IP / CIDR range.");
                ComboBox::from_id_salt("wlZone")
                    .selected_text(if f.internal { "Internal" } else { "External" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut f.internal, false, "External");
                        ui.selectable_value(&mut f.internal, true, "Internal");
                    })
                    .response
                    .on_hover_text("Network zone: Internal = your intranet; External = the public internet.");
                ComboBox::from_id_salt("wlScope")
                    .selected_text(scope_label(f.scope))
                    .show_ui(ui, |ui| {
                        for sc in ["always", "project", "loop"] {
                            ui.selectable_value(&mut f.scope, sc, scope_label(sc));
                        }
                    })
                    .response
                    .on_hover_text("Trust scope: Always = every session; Project = only this workspace; This loop = only during a /goal run.");
                ui.scope(|ui| {
                    ui.set_max_width(110.0);
                    let r = text_field(ui, &mut f.budget, "Call budget");
                    tooltip(r, "Call budget|Max calls to this host per loop (enforced by the loop in P-NETWL.3).");
                });
            });
            let busy = self.add.busy();
            if ui.add_enabled_ui(!busy, |ui| button(ui, "Add")).inner.clicked() {
                self.submit(ctx);
            }
        });
    }

    fn submit(&mut self, ctx: &AreaCtx<'_>) {
        let f = &self.form;
        let pattern = f.pattern.trim();
        if pattern.is_empty() {
            ctx.toast(
                ToastOpts::new(
                    "Pattern required",
                    "Enter a domain (*.example.com) or an IP / CIDR (10.0.0.0/8).",
                )
                .tone(ToastTone::Warn)
                .timeout(3000.0),
            );
            return;
        }
        let mut body = json!({
            "kind": if f.ip { "ip" } else { "domain" },
            "pattern": pattern,
            "zone": if f.internal { "internal" } else { "external" },
            "scope": f.scope,
        });
        match budget(&f.budget) {
            // The engine reads `null` as no limit; the original's number input cannot produce it.
            Some(Value::Null) => {
                ctx.toast(
                    ToastOpts::new(
                        "Call budget is not a number",
                        "Enter a whole number, or leave it empty for no limit.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                );
                return;
            }
            Some(n) => body["callBudget"] = n,
            None => {}
        }
        self.adding = (pattern.to_owned(), f.scope);
        self.add.send(ctx, EngineCall::post(LIST, body.to_string()));
    }
}

impl Card for Whitelist {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let fetched = self.posture.poll(ctx).clone();
        let list = self.list.poll(ctx).clone();
        let Some(p) = ready(ui, &fetched).and_then(|v| v.get("data").cloned()) else {
            return;
        };
        self.toggles(ui, ctx, &p);
        ui.add_space(6.0);
        let standby = b(&p, "allowAll") && !b(&p, "managedLocked");
        ui.scope(|ui| {
            if standby {
                ui.multiply_opacity(0.55);
            }
            if let Some(v) = ready(ui, &list) {
                self.entries(ui, ctx, v);
                self.form(ui, ctx);
            }
        });
        note(
            ui,
            "A whitelist match auto-allows the agent's network calls to that site (no prompt), always under your organization's managed policy ceiling - a managed-denied host is never granted (fail-closed). Anything not whitelisted still goes through the normal per-site approval.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::budget;
    use serde_json::{Value, json};

    #[test]
    fn budget_matches_js_number() {
        assert_eq!(budget(""), None);
        assert_eq!(budget(" 5 "), Some(json!(5.0)));
        assert_eq!(budget("2.9"), Some(json!(2.0)));
        assert_eq!(budget("-3"), Some(json!(0.0)));
        assert_eq!(budget("abc"), Some(Value::Null));
        assert_eq!(budget("0x10"), Some(json!(16)));
        assert_eq!(budget("0B101"), Some(json!(5)));
        assert_eq!(budget("0o7"), Some(json!(7)));
        assert_eq!(budget("-0x10"), Some(Value::Null));
        assert_eq!(budget("0x+1"), Some(Value::Null));
        assert_eq!(budget("0x"), Some(Value::Null));
        assert_eq!(budget("\t1e2\n"), Some(json!(100.0)));
        // Expected values from bun: Math.max(0, Math.floor(Number(t))).
        assert_eq!(budget("Infinity"), Some(Value::Null));
        assert_eq!(budget("-Infinity"), Some(json!(0.0)));
        assert_eq!(budget("-inf"), Some(Value::Null));
        assert_eq!(budget("inf"), Some(Value::Null));
        assert_eq!(budget("+0x10"), Some(Value::Null));
        assert_eq!(budget("+5"), Some(json!(5.0)));
        assert_eq!(budget("1."), Some(json!(1.0)));
        assert_eq!(budget(".5"), Some(json!(0.0)));
        assert_eq!(budget("+.5"), Some(json!(0.0)));
        assert_eq!(budget("1_0"), Some(Value::Null));
    }
}
