// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `profile` card (`secProfile` in `desktop/renderer/app.ts`): Name and Email with Save, the
//! managed-policy and attribution notes, and the Role chips. Engine route: `GET/POST /api/settings`
//! (`desktop/dev.ts`, `settingsData`).
//!
//! Not here: "Take the tour" (the walkthrough is a shell overlay) and the immersive stage the
//! LUCID Agent role flips (the shell's); the role itself is saved.

use egui::{Id, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Chip, Span, note_rich};
use lucid_ui_kit::parts::{ButtonKind, NoteTone, TextInput};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, not_done, ready, refusal, s};
use super::super::form::{field_row, field_width, icon_btn, note, trail_width};
use super::workspace::{data, post};
use super::{Card, CardReq, Policy, policy_notes};
use crate::areas::AreaCtx;

/// `ROLE_META` (`desktop/renderer/tour.ts`): id, label, blurb. The last is the hero.
const ROLES: [(&str, &str, &str); 5] = [
    (
        "developer",
        "Developer",
        "Flow-state telemetry. Security stays out of the way until something blocks.",
    ),
    (
        "security",
        "Security engineer",
        "Quarantine, findings, approvals, and the audit sink - always up front.",
    ),
    (
        "manager",
        "Manager",
        "Spend, savings, and loop throughput. Security as a rollup, not raw noise.",
    ),
    (
        "executive",
        "Executive",
        "A few reassurance signals and the engineering brief. Nothing operational.",
    ),
    (
        "lucid-agent",
        "LUCID Agent",
        "Hands-free conversation with LUCID itself - rails away, voice in, the stage on.",
    ),
];

/// The glyphs of [`ROLES`] (`ROLE_META[..].icon`).
const ROLE_ICONS: [&str; 5] = ["command", "shield", "graph", "eye", "spark"];

/// `isValidEmail` (`desktop/renderer/app.ts`): `/^[^\s@]+@[^\s@]+\.[^\s@]+$/` on the trimmed text.
fn is_valid_email(s: &str) -> bool {
    let s = s.trim();
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    let mut parts = s.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    // A dot with something on both sides of it, anywhere in the domain.
    !local.is_empty()
        && domain
            .char_indices()
            .any(|(i, c)| c == '.' && i > 0 && i + 1 < domain.len())
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Profile::default())
}

#[derive(Debug)]
struct Profile {
    fetch: Fetch,
    managed: Fetch,
    /// `settingsData` as last seen: from the fetch, then from each save's reply.
    cur: Option<Value>,
    name: String,
    email: String,
    /// The role shown as picked; the original sets it before the save answers.
    role: String,
    save: Call,
    role_call: Call,
    /// The role `role_call` asked for, by its place in [`ROLES`].
    asked_role: Option<usize>,
    /// The two fields' ids, to skip a refill while the user types in one (`app.ts` 7641).
    field_ids: [Option<Id>; 2],
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            fetch: Fetch::new("/api/settings"),
            managed: Fetch::new("/api/managed"),
            cur: None,
            name: String::new(),
            email: String::new(),
            role: String::new(),
            save: Call::default(),
            role_call: Call::default(),
            asked_role: None,
            field_ids: [None; 2],
        }
    }
}

/// The role of `settingsData`; without one it is the developer's.
fn role_of(d: &Value) -> String {
    match s(d, "role") {
        "" => "developer".to_owned(),
        r => r.to_owned(),
    }
}

impl Profile {
    fn typing(&self, ui: &Ui) -> bool {
        self.field_ids
            .iter()
            .flatten()
            .any(|id| ui.memory(|m| m.has_focus(*id)))
    }

    /// Takes a fresh `settingsData`; the fields refill only while neither has focus.
    fn adopt(&mut self, ui: &Ui, d: &Value) {
        if !self.typing(ui) {
            s(d, "username").clone_into(&mut self.name);
            s(d, "email").clone_into(&mut self.email);
        }
        self.role = role_of(d);
        self.cur = Some(d.clone());
    }
}

impl Profile {
    /// The typed values stay (`state.username = u`); only the attribution is taken. A refused or failed save says so.
    fn saved(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let refused = match &r {
            Ok(v) if b(v, "ok") => None,
            Ok(v) => Some(s(v, "error").to_owned()),
            Err(e) => Some(e.clone()),
        };
        let att = r.ok().and_then(|v| data(&v).get("attribution").cloned());
        if let (Some(cur), Some(att)) = (self.cur.as_mut(), att) {
            cur["attribution"] = att;
        }
        if let Some(why) = refused {
            let why = if why.is_empty() {
                "The engine did not confirm it.".to_owned()
            } else {
                why
            };
            ctx.toast(
                ToastOpts::new("Not saved", why)
                    .tone(ToastTone::Danger)
                    .timeout(6000.0),
            );
            return;
        }
        let u = self.name.trim();
        let who = if u.is_empty() {
            " there".to_owned()
        } else {
            format!(", {u}")
        };
        let id = self
            .cur
            .as_ref()
            .map(|c| s(&c["attribution"], "identity"))
            .filter(|i| !i.is_empty())
            .map_or_else(String::new, |i| format!(" Attributed to {i}."));
        ctx.toast(ToastOpts::new("Saved", format!("Hi{who}.{id}")).timeout(2400.0));
    }
}

impl Card for Profile {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if self.cur.is_none() {
            let load = self.fetch.poll(ctx);
            let Some(v) = ready(ui, load) else {
                return;
            };
            let d = data(v).clone();
            self.adopt(ui, &d);
        }
        if let Some(r) = self.save.poll() {
            self.saved(ctx, r);
        }
        if let Some(r) = self.role_call.poll() {
            let asked = self.asked_role.take();
            if let Some(why) = refusal(&r) {
                if let Some(cur) = &self.cur {
                    self.role = role_of(cur);
                }
                not_done(ctx, "View not changed", why);
            } else {
                if let Some(d) = r.ok().map(|v| data(&v).clone()).filter(|d| !d.is_null()) {
                    self.adopt(ui, &d);
                }
                if let Some((_, label, blurb)) = asked.and_then(|i| ROLES.get(i)) {
                    ctx.toast(ToastOpts::new(format!("{label} view"), *blurb).timeout(2800.0));
                }
            }
        }
        let w = field_width(ui, trail_width(ui, &[&[("check", "Save")]]));
        let name = TextInput::new(&mut self.name, "Name")
            .hint("e.g. Ada Lovelace")
            .width(w);
        let (n, ()) = field_row(ui, "Name", w, |ui| ui.add(name), |_| {});
        let email = TextInput::new(&mut self.email, "Email")
            .hint("Optional, for code-activity attribution")
            .width(w);
        let (e, save) = field_row(
            ui,
            "Email",
            w,
            |ui| ui.add(email),
            |ui| icon_btn(ui, "check", "Save", ButtonKind::Ok).clicked(),
        );
        self.field_ids = [Some(n.id), Some(e.id)];
        if save {
            let u = self.name.trim().to_owned();
            let em = self.email.trim().to_owned();
            if !em.is_empty() && !is_valid_email(&em) {
                ctx.toast(
                    ToastOpts::new(
                        "Check the email",
                        "That doesn't look like a valid email address.",
                    )
                    .timeout(3000.0),
                );
            } else {
                self.name.clone_from(&u);
                self.email.clone_from(&em);
                self.save.send(
                    ctx,
                    post("/api/settings", &json!({ "username": u, "email": em })),
                );
            }
        }

        let policy = policy_notes(ui, ctx, self.managed.poll(ctx));
        notes(ui, self.cur.as_ref(), policy);
        if let Some(i) = roles(ui, &self.role) {
            let id = ROLES[i].0;
            if self.role != id {
                id.clone_into(&mut self.role);
                self.role_call
                    .send(ctx, post("/api/settings", &json!({ "role": id })));
                self.asked_role = Some(i);
            }
        }
    }
}

/// The managed-policy and attribution notes.
fn notes(ui: &mut Ui, cur: Option<&Value>, policy: Policy) {
    let att = cur
        .and_then(|c| c.get("attribution"))
        .filter(|a| a.is_object());
    // The strictest settings' organization is nobody's: no "Managed by" beside the damage.
    let managed = att.filter(|a| policy != Policy::Damaged && b(a, "managed"));
    if let Some(a) = managed {
        let org = match s(a, "orgName") {
            "" => "your organization",
            o => o,
        };
        let req = if b(a, "requireEmail") {
            " - a corporate email is required"
        } else {
            ""
        };
        let domains: Vec<String> = arr(a, "allowedDomains")
            .iter()
            .filter_map(Value::as_str)
            .map(|d| format!("@{d}"))
            .collect();
        let domains = if domains.is_empty() {
            String::new()
        } else {
            format!(" ({})", domains.join(", "))
        };
        let rest = format!("{req}{domains}.");
        let spans = [Span::T("Managed by "), Span::B(org), Span::T(&rest)];
        note_rich(ui, NoteTone::Plain, "shield", &spans);
    }
    match att {
        Some(a) => {
            let ws = if s(a, "source") == "workstation" {
                " (this workstation - add an email above to attribute to you)"
            } else {
                ""
            };
            let (tone, icon) = if s(a, "source") == "email" {
                (NoteTone::Ok, "check")
            } else {
                (NoteTone::Plain, "info")
            };
            let who = Span::B(s(a, "identity"));
            let spans = [
                Span::T("Code activity is attributed to "),
                who,
                Span::T(ws),
                Span::T("."),
            ];
            note_rich(ui, tone, icon, &spans);
        }
        None => note(
            ui,
            "Your email tags how much code each model wrote, per repo (ADR-0030). Stored on this machine only.",
        ),
    }
}

/// The Role chips and the LUCID Agent hero; returns the clicked role's index.
fn roles(ui: &mut Ui, role: &str) -> Option<usize> {
    let l = look(ui.ctx());
    CAPTION.weight(600.0).line_label(ui, "Role", l.txt_4);
    let mut pick: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for (i, (id, label, blurb)) in ROLES.iter().take(4).enumerate() {
            let chip = Chip::new(&l.role, label)
                .icon(ROLE_ICONS[i], 13.0)
                .selected(role == *id);
            let r = ui.add(chip);
            if tooltip(r, &format!("{label} · {blurb}")).clicked() {
                pick = Some(i);
            }
        }
    });
    // `.role-seg-row { margin-bottom: 7px }`.
    ui.add_space(7.0);
    let (hid, label, hblurb) = ROLES[4];
    let hero = Chip::new(&l.role_hero, label)
        .icon(ROLE_ICONS[4], 14.0)
        .rest("immersive stage · hands-free")
        .width(ui.available_width())
        .selected(role == hid);
    if tooltip(ui.add(hero), hblurb).clicked() {
        pick = Some(4);
    }
    note(
        ui,
        "Shapes what you see first; nothing is ever locked away.",
    );
    pick
}
