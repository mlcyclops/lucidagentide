// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `profile` card (`secProfile` in `desktop/renderer/app.ts`): Name and Email with Save, the
//! managed-policy and attribution notes, and the Role chips. Engine route: `GET/POST /api/settings`
//! (`desktop/dev.ts`, `settingsData`).
//!
//! Not here: "Take the tour" (the walkthrough is a shell overlay) and the immersive stage the
//! LUCID Agent role flips (the shell's); the role itself is saved.

use egui::{Id, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, text_field, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, ready, s};
use super::workspace::{data, field_row, field_width, post};
use super::{Card, CardReq};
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
    /// `settingsData` as last seen: from the fetch, then from each save's reply.
    cur: Option<Value>,
    name: String,
    email: String,
    /// The role shown as picked; the original sets it before the save answers.
    role: String,
    save: Call,
    role_call: Call,
    /// The two fields' ids, to skip a refill while the user types in one (`app.ts` 7641).
    field_ids: [Option<Id>; 2],
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            fetch: Fetch::new("/api/settings"),
            cur: None,
            name: String::new(),
            email: String::new(),
            role: String::new(),
            save: Call::default(),
            role_call: Call::default(),
            field_ids: [None; 2],
        }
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
        self.role = match s(d, "role") {
            "" => "developer".to_owned(),
            r => r.to_owned(),
        };
        self.cur = Some(d.clone());
    }
}

impl Profile {
    /// The typed values stay (`state.username = u`); only the attribution is taken. Unlike the
    /// original, which says "Saved" either way, a refused or failed save says so.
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
        if let Some(Ok(v)) = self.role_call.poll() {
            let d = data(&v).clone();
            if !d.is_null() {
                self.adopt(ui, &d);
            }
        }
        ui.spacing_mut().item_spacing.y = 8.0;

        let w = field_width(ui, 90.0);
        let (n, ()) = field_row(
            ui,
            "Name",
            w,
            |ui| text_field(ui, &mut self.name, "Name"),
            |_| {},
        );
        let mut save = false;
        let (e, ()) = field_row(
            ui,
            "Email",
            w,
            |ui| text_field(ui, &mut self.email, "Email"),
            |ui| {
                save = button(ui, "Save").clicked();
            },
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

        notes(ui, self.cur.as_ref());
        if let Some(i) = roles(ui, &self.role) {
            let (id, label, blurb) = ROLES[i];
            if self.role != id {
                id.clone_into(&mut self.role);
                self.role_call
                    .send(ctx, post("/api/settings", &json!({ "role": id })));
                ctx.toast(ToastOpts::new(format!("{label} view"), blurb).timeout(2800.0));
            }
        }
    }
}

/// The managed-policy and attribution notes.
fn notes(ui: &mut Ui, cur: Option<&Value>) {
    let att = cur
        .and_then(|c| c.get("attribution"))
        .filter(|a| a.is_object());
    if let Some(a) = att.filter(|a| b(a, "managed")) {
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
        ui.label(format!("Managed by {org}{req}{domains}."));
    }
    match att {
        Some(a) => {
            let ws = if s(a, "source") == "workstation" {
                " (this workstation - add an email above to attribute to you)"
            } else {
                ""
            };
            ui.label(format!(
                "Code activity is attributed to {}{ws}.",
                s(a, "identity")
            ));
        }
        None => {
            ui.label(
                "Your email tags how much code each model wrote, per repo (ADR-0030). Stored \
                     on this machine only.",
            );
        }
    }
}

/// The Role chips and the LUCID Agent hero; returns the clicked role's index.
fn roles(ui: &mut Ui, role: &str) -> Option<usize> {
    ui.label(RichText::new("Role").strong());
    let mut pick: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        for (i, (id, label, blurb)) in ROLES.iter().take(4).enumerate() {
            let r = ui.selectable_label(role == *id, *label);
            if tooltip(r, &format!("{label} · {blurb}")).clicked() {
                pick = Some(i);
            }
        }
    });
    let (hid, _, hblurb) = ROLES[4];
    let hero = ui.add_sized(
        [ui.available_width(), 36.0],
        egui::Button::selectable(
            role == hid,
            RichText::new("LUCID Agent   immersive stage · hands-free"),
        ),
    );
    if tooltip(hero, hblurb).clicked() {
        pick = Some(4);
    }
    ui.label(RichText::new("Shapes what you see first; nothing is ever locked away.").weak());
    pick
}
