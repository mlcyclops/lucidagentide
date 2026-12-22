// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` card (`secProviders` in `desktop/renderer/app.ts`): the Settings-only parts.
//! "Open the Provider Hub" opens the providers area, the key custody note, one summary line per
//! U.S. frontier provider (name and `provStatusBadges`) and "Sign out of all providers". The
//! per-provider config body (`provCard`, `accountsBlock`, sign-in flows) is the providers area
//! module's; this card mounts it once that lands.

use egui::{Color32, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, tooltip};
use serde_json::{Value, json};

use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, arr, b, ready, s};
use crate::areas::{AreaCtx, AreaId, EngineCall};

/// The reply's `data` (`{ok:true,data}`), or `None` when the engine refused.
pub(super) fn data(v: &Value) -> Option<&Value> {
    if b(v, "ok") { v.get("data") } else { None }
}

/// `provStatusBadges`: the status words of one provider, each with whether it is the ok tone.
pub(super) fn status_badges(p: &Value) -> Vec<(String, bool)> {
    let fields_set = arr(p, "fields").iter().any(|f| b(f, "set"));
    let (oauth, key) = (b(p, "oauthActive"), b(p, "keySet"));
    let mut out = Vec::new();
    if oauth {
        out.push(("OAuth active".to_owned(), true));
    }
    if key {
        out.push((format!("key \u{2022}\u{2022}{}", s(p, "keyLast4")), true));
    }
    if !key && fields_set {
        out.push(("configured".to_owned(), true));
    }
    if !oauth && !key && !fields_set {
        out.push(("not set".to_owned(), false));
    }
    out
}

/// One provider as a single summary line: name, then its status badges.
pub(super) fn summary_row(ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Value) {
    let pal = ctx.palette();
    let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
    ui.horizontal(|ui| {
        let badges = status_badges(p);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (t, ok) in badges.iter().rev() {
                ui.label(RichText::new(t.as_str()).size(11.0).color(col(if *ok {
                    "green"
                } else {
                    "txt-3"
                })));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                one_line_label(ui, s(p, "name"));
            });
        });
    });
}

/// `keyCustodyNote`: where saved keys live, or `None` when the engine sent no vault status.
pub(super) fn custody_note(vault: Option<&Value>) -> Option<(&'static str, bool)> {
    let v = vault.filter(|v| v.is_object())?;
    let custody = match s(v, "custody") {
        "dpapi" => Some("Keys are encrypted by the OS vault (Windows DPAPI)."),
        "keychain" => Some("Keys are encrypted by the OS vault (macOS Keychain)."),
        "libsecret" => Some("Keys are encrypted by the OS vault (Linux Secret Service)."),
        _ => None,
    };
    Some(match (s(v, "state"), custody) {
        ("unreadable", _) => (
            "Saved keys could not be decrypted on this account. Re-enter them to store them again.",
            true,
        ),
        ("ok", Some(c)) => (c, false),
        _ => (
            "No OS vault on this system: keys are kept in a user-only file.",
            false,
        ),
    })
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Providers {
        auth: Fetch::new("/api/auth"),
        signout: Call::default(),
        confirm: false,
    })
}

#[derive(Debug)]
struct Providers {
    auth: Fetch,
    signout: Call,
    /// The "Sign out of all providers?" confirm is open (the original's warn toast with actions).
    confirm: bool,
}

impl Card for Providers {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.signout.poll() {
            match r.as_ref().ok().and_then(data) {
                Some(_) => ctx.toast(
                    ToastOpts::new("Signed out of all providers", "All OAuth logins cleared.")
                        .timeout(3000.0),
                ),
                None => ctx.toast(
                    ToastOpts::new(
                        "Sign-out did not finish",
                        "The engine did not clear the logins. Try again in a moment.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4200.0),
                ),
            }
            self.auth.reload(ctx);
        }
        let pal = ctx.palette();
        let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
        ui.horizontal(|ui| {
            if button(ui, "Open the Provider Hub").clicked() {
                ctx.open(AreaId::Providers);
            }
        });
        ui.label(
            RichText::new(
                "All providers in one place - native logos, OAuth or API key, open-weight & regional behind an acknowledgment.",
            )
            .weak(),
        );
        ui.add_space(6.0);
        let load = self.auth.poll(ctx).clone();
        if let Some(v) = ready(ui, &load) {
            let snap = data(v);
            if let Some((note, warn)) = custody_note(snap.and_then(|d| d.get("vault"))) {
                let t = RichText::new(note).size(12.0);
                ui.label(if warn {
                    t.color(col("amber"))
                } else {
                    t.weak()
                });
            }
            let majors = snap.map_or(&[][..], |d| arr(d, "majors"));
            if majors.is_empty() {
                one_line_label(ui, "couldn't read auth - is the server up to date?");
            }
            for p in majors {
                summary_row(ui, ctx, p);
            }
        }
        ui.add_space(6.0);
        if self.confirm {
            ui.label(RichText::new("Sign out of all providers?").strong());
            ui.label("Deletes every saved OAuth login, including any stale or orphaned ones. Your API keys are kept; you'll just reconnect providers next time you need them.");
            ui.horizontal(|ui| {
                if button(ui, "Sign out of all").clicked() {
                    self.confirm = false;
                    self.signout.send(
                        ctx,
                        EngineCall::post("/api/auth/logout-all", json!({}).to_string()),
                    );
                }
                if button(ui, "Cancel").clicked() {
                    self.confirm = false;
                }
            });
        } else {
            let busy = self.signout.busy();
            let r = ui.add_enabled(!busy, egui::Button::new("Sign out of all providers"));
            if tooltip(
                r,
                "Delete EVERY saved OAuth login - all providers, including stale or orphaned ones. Your API keys are kept. Use this to fully reset provider logins (e.g. after reinstalling).",
            )
            .clicked()
            {
                self.confirm = true;
            }
        }
    }
}
