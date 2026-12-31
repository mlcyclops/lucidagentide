// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Network Whitelist card (`secWhitelist` and its click handlers in `desktop/renderer/app.ts`):
//! the egress posture toggles, the curated entries, the add form and the footnote. The engine
//! validates entries (`upsertEntry` in `desktop/network_whitelist.ts`); the card shows its verdict.
//!
//! Not drawn: the auth disclosure, the Rotate popover and the last-4 / rotation badges. They need
//! the credential vault, which lives in the Electron main process (`credStore`, `credList`,
//! `credRotate`), and no engine route reaches it.

use crate::areas::settings::form::{after_last_row, clicked_once};
use egui::Ui;
use lucid_ui_kit::parts::form::{Span, info_dot, note_rich, toggle};
use lucid_ui_kit::parts::{
    ButtonKind, NoteTone, TextInput, Tone, badge, badge_icon, empty_state, keyed,
};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::form::{
    COL_GAP, icon_btn, note, note_icon, pick, prov, prov_head, prov_new, rule, said_as,
};
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, b, not_done, ready, refusal, s};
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

/// `ToastOpts` with small print (the kit has no `meta` builder).
fn meta(mut t: ToastOpts, meta: &str) -> ToastOpts {
    t.meta = Some(meta.to_owned());
    t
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
            let refused = refusal(&r);
            let now = r
                .ok()
                .filter(|v| v.get("data").is_some_and(Value::is_object));
            self.reset_form();
            let toggled = self.toggled.take();
            if let Some(v) = now.as_ref().filter(|_| refused.is_none()) {
                self.posture.set(v.clone());
            }
            if refused.is_some() || now.is_none() {
                let why = refused.unwrap_or_else(|| "The engine did not confirm it.".to_owned());
                not_done(ctx, "Not changed", why);
                self.posture.reload(ctx);
            } else if let Some((which, on)) = toggled {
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
        if let Some(r) = self.remove.poll() {
            self.list.reload(ctx);
            if let Some(why) = refusal(&r) {
                not_done(ctx, "Not removed", why);
            } else {
                self.reset_form();
                ctx.toast(
                    ToastOpts::new("Removed", "The whitelist entry was removed.").timeout(2600.0),
                );
            }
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
                "let the agent search the web (built-in providers).",
                SEARCH_TIP,
            ),
            (
                Toggle::All,
                "allowAll",
                "Allow all websites + local LAN",
                "reach any site + your local network without asking.",
                ALL_TIP,
            ),
        ];
        for (i, (which, key, name, text, tip)) in rows.into_iter().enumerate() {
            // Each switch keeps its own margin; the rows are 8px apart.
            ui.add_space(if i == 0 { 10.0 } else { 8.0 });
            let mut on = b(p, key);
            let flipped = ui
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let width = ui.available_width() - 26.0;
                    let r = ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
                        ui.set_width(width);
                        if !open {
                            ui.disable();
                        }
                        toggle(ui, &mut on, name, &[Span::T(text)])
                    });
                    info_dot(ui, tip);
                    r.inner.changed()
                })
                .inner;
            if flipped {
                self.toggled = Some((which, on));
                let body = json!({ key: on }).to_string();
                self.toggle.send(ctx, EngineCall::post(POSTURE, body));
            }
        }
        if locked {
            note_icon(
                ui,
                "shield",
                "Managed by your organization - the curated whitelist is enforced. Contact your **Support Desk** to request a site.",
            );
        } else {
            note(
                ui,
                "The curated whitelist below is **enforced only when \"Allow all\" is off**. Even with allow-all on, the agent still asks before a public IP or a foreign-country site.",
            );
        }
        rule(ui);
    }

    fn entries(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        list: &Value,
        store_unread: Option<&[&str]>,
    ) {
        let Some(entries) = list.get("data").and_then(Value::as_array) else {
            let spans = [Span::T("Your saved network list could not be read.")];
            note_rich(ui, NoteTone::Warn, "shield", &spans);
            return;
        };
        // Beside the unreadable note, "none yet" would be a false statement.
        if entries.is_empty() && store_unread.is_none() {
            empty_state(
                ui,
                "No whitelisted sites yet. Add a domain or IP range below - a match auto-allows the agent's network calls to it (still under any managed policy).",
            );
        }
        for e in entries {
            keyed(ui, ("wl", s(e, "id")), |ui| {
                prov(ui, |ui| {
                    let zone = s(e, "zone");
                    let zone_tone = if zone == "internal" {
                        Tone::Green
                    } else {
                        Tone::Cyan
                    };
                    let kind = if s(e, "kind") == "ip" { "IP" } else { "domain" };
                    let tags = [(kind, Tone::Cyan), (zone, zone_tone)];
                    prov_head(ui, None, s(e, "pattern"), &tags, |_| {});
                    ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    let scope = s(e, "scope");
                    let r = badge(ui, scope_label(scope), Tone::Green);
                    tooltip(r, &format!("Trust scope|{}", scope_tip(scope)));
                    if let Some(n) = e.get("callBudget").and_then(Value::as_f64) {
                        let r = badge(ui, &format!("{n}/loop"), Tone::Cyan);
                        tooltip(r, &format!("Call budget|Auto-allows at most {n} call(s) to this host per loop, then falls through to the gate."));
                    }
                    if let Some(a) = e.get("auth").filter(|a| a.is_object()) {
                        let (kind, user) = (s(a, "kind"), s(a, "username"));
                        let text = if user.is_empty() { kind.to_owned() } else { format!("{kind} · {user}") };
                        let r = badge_icon(ui, "shield", &text, Tone::Cyan);
                        tooltip(r, &format!("Auth attached|{kind} · stored OS-encrypted; the whitelist keeps only a reference, never the secret."));
                    }
                });
                    let gone = ui.add_enabled_ui(!self.remove.busy(), |ui| {
                        let away = icon_btn(ui, "close", "Remove", ButtonKind::Danger);
                        clicked_once(&said_as(away, format!("Remove {}", s(e, "pattern"))))
                    });
                    if gone.inner {
                        let body = json!({ "id": s(e, "id") }).to_string();
                        self.remove.send(ctx, EngineCall::post(REMOVE, body));
                    }
                });
            });
        }
    }

    fn form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let busy = self.add.busy();
        let f = &mut self.form;
        let go = prov_new(ui, "Add to whitelist", |ui| {
            let full = ui.available_width();
            let field = TextInput::new(&mut f.pattern, "Pattern")
                .hint("*.example.com  ·  api.example.com  ·  10.0.0.0/8");
            tooltip(
                ui.add(field.width(full)),
                "Pattern|A domain wildcard (*.com), an exact host (api.example.com), or an IP / CIDR range (10.0.0.0/8).",
            );
            // `.wl-controls`: two columns.
            let half = (full - COL_GAP) / 2.0;
            ui.horizontal(|ui| {
                let kinds = [("domain", "Domain"), ("ip", "IP / CIDR")];
                let now = if f.ip { "ip" } else { "domain" };
                let (r, picked) = pick(ui, "Kind", now, half, &kinds);
                tooltip(r, "Kind|A domain pattern, or a single IP / CIDR range.");
                if let Some(kind) = picked {
                    f.ip = kind == "ip";
                }
                let zones = [("external", "External"), ("internal", "Internal")];
                let now = if f.internal { "internal" } else { "external" };
                let (r, picked) = pick(ui, "Network zone", now, half, &zones);
                tooltip(
                    r,
                    "Network zone|Internal = your intranet; External = the public internet.",
                );
                if let Some(zone) = picked {
                    f.internal = zone == "internal";
                }
            });
            ui.horizontal(|ui| {
                let scopes = ["always", "project", "loop"].map(|x| (x, scope_label(x)));
                let (r, picked) = pick(ui, "Trust scope", f.scope, half, &scopes);
                tooltip(r, "Trust scope|Always = every session; Project = only this workspace; This loop = only during a /goal run.");
                if let Some(scope) = picked {
                    f.scope = scope;
                }
                let field = TextInput::new(&mut f.budget, "Call budget").hint("calls/loop");
                tooltip(ui.add(field.width(half)), "Call budget|Max calls to this host per loop (enforced by the loop in P-NETWL.3).");
            });
            ui.add_enabled_ui(!busy, |ui| {
                after_last_row(icon_btn(ui, "check", "Add", ButtonKind::Ok)).clicked()
            })
            .inner
        });
        if go {
            self.submit(ctx);
        }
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

/// The posture's `unreadable` (ADR-0843): `None` when the store was read. A value that is no list
/// still counts as unread, with no file to name.
fn unreadable(posture: &Value) -> Option<Vec<&str>> {
    match posture.get("unreadable")? {
        Value::Null => None,
        Value::Array(a) if a.is_empty() => None,
        v => Some(
            v.as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default(),
        ),
    }
}

fn unreadable_note(ui: &mut Ui, files: &[&str]) {
    let mut spans = vec![Span::T(
        "Your saved network list could not be read, so every site asks first.",
    )];
    if !files.is_empty() {
        spans.push(Span::T(if files.len() > 1 {
            " Files: "
        } else {
            " File: "
        }));
        for (i, f) in files.iter().enumerate() {
            if i > 0 {
                spans.push(Span::T(", "));
            }
            spans.push(Span::C(f));
        }
    }
    note_rich(ui, NoteTone::Warn, "shield", &spans);
}

impl Card for Whitelist {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let fetched = self.posture.poll(ctx).clone();
        let list = self.list.poll(ctx).clone();
        let Some(p) = ready(ui, &fetched).and_then(|v| v.get("data").cloned()) else {
            return;
        };
        let store_unread = unreadable(&p);
        if let Some(files) = &store_unread {
            unreadable_note(ui, files);
        }
        self.toggles(ui, ctx, &p);
        let standby = b(&p, "allowAll") && !b(&p, "managedLocked");
        ui.scope(|ui| {
            if standby {
                ui.multiply_opacity(0.55);
            }
            if let Some(v) = ready(ui, &list) {
                self.entries(ui, ctx, v, store_unread.as_deref());
                self.form(ui, ctx);
            }
        });
        note(
            ui,
            "A whitelist match **auto-allows** the agent's network calls to that site (no prompt), **always under your organization's managed policy ceiling** - a managed-denied host is never granted (fail-closed). Anything not whitelisted still goes through the normal per-site approval.",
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
