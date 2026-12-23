// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` card (`secProviders` in `desktop/renderer/app.ts`): the Settings-only parts.
//! "Open the Provider Hub" opens the providers area, the key custody note, the collapsible U.S.
//! frontier provider cards (the providers area's `provCard`, `accountsBlock` and sign-in flows)
//! and "Sign out of all providers".

use egui::{Color32, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, tooltip};
use serde_json::{Value, json};

use super::{Card, CardReq};
use crate::areas::providers::hub::HubSectionKey;
use crate::areas::providers::hub_ui::HubUi;
use crate::areas::settings::fetch::{Call, b};
use crate::areas::{AreaCtx, AreaId, EngineCall};

/// The reply's `data` (`{ok:true,data}`), or `None` when the engine refused.
pub(super) fn data(v: &Value) -> Option<&Value> {
    if b(v, "ok") { v.get("data") } else { None }
}

/// `keyCustodyNote`: where saved keys live, from the vault's `(state, custody)`; `None` when
/// the engine sent no vault status.
pub(super) fn custody_note(vault: Option<&(String, String)>) -> Option<(&'static str, bool)> {
    let (state, custody) = vault?;
    let custody = match custody.as_str() {
        "dpapi" => Some("Keys are encrypted by the OS vault (Windows DPAPI)."),
        "keychain" => Some("Keys are encrypted by the OS vault (macOS Keychain)."),
        "libsecret" => Some("Keys are encrypted by the OS vault (Linux Secret Service)."),
        _ => None,
    };
    Some(match (state.as_str(), custody) {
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
        signout: Call::default(),
        confirm: false,
        hub: HubUi::new(),
    })
}

#[derive(Debug)]
struct Providers {
    signout: Call,
    /// The "Sign out of all providers?" confirm is open (the original's warn toast with actions).
    confirm: bool,
    hub: HubUi,
}

impl Providers {
    fn land_signout(&mut self, ctx: &AreaCtx<'_>) {
        let Some(r) = self.signout.poll() else {
            return;
        };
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
        self.hub.invalidate();
    }
}

impl Card for Providers {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land_signout(ctx);
        self.hub.background(ctx);
    }

    // Kept while something is under way, so its answer is still reported.
    fn reopen(&mut self) -> bool {
        self.confirm = false;
        self.hub.forget_typed();
        self.signout.busy() || self.hub.pending()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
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
        self.hub
            .embed(ui, ctx, HubSectionKey::Frontier, |ui, auth| {
                if let Some((note, warn)) = custody_note(auth.vault.as_ref()) {
                    let t = RichText::new(note).size(12.0);
                    ui.label(if warn {
                        t.color(col("amber"))
                    } else {
                        t.weak()
                    });
                }
                if auth.majors.is_empty() {
                    one_line_label(ui, "couldn't read auth - is the server up to date?");
                }
            });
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
