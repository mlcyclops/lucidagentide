// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `providers` card (`secProviders` in `desktop/renderer/app.ts`): the Settings-only parts.
//! "Open the Provider Hub" opens the providers area, the key custody note, the collapsible U.S.
//! frontier provider cards (the providers area's `provCard`, `accountsBlock` and sign-in flows)
//! and "Sign out of all providers".

use egui::{Align, Layout, Rect, Response, Sense, Ui, UiBuilder, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, note_rich, note_with, rich};
use lucid_ui_kit::parts::{Button, ButtonKind, NoteTone, empty_state, surface};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::Value;

use super::super::form::rule;
use super::{Card, CardReq};
use crate::areas::providers::hub::HubSectionKey;
use crate::areas::providers::hub_ui::{HubUi, quota_notice};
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

/// `.prov-hubopen`: the button, then what it opens, in the rest of the row.
fn hub_row(ui: &mut Ui) -> Response {
    const TEXT: &str = "All providers in one place - native logos, OAuth or API key, open-weight & regional behind an acknowledgment.";
    let button = Button::new("Open the Provider Hub")
        .icon("plug")
        .kind(ButtonKind::Ok);
    let room = ui.available_rect_before_wrap();
    let left = room.left() + button.measure(ui);
    let side = UiBuilder::new().max_rect(room.with_min_x(left + 9.0));
    let mut side = ui.new_child(side);
    // `.prov-hubopen .set-note`: 11px, without a glyph.
    let part = &look(side.ctx()).note;
    surface(&mut side, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        let ink = look(ui.ctx()).txt_3;
        rich(ui, &[Span::T(TEXT)], CAPTION.line(1.6), ink);
    });
    let height = side.min_rect().height();
    let at = Rect::from_min_size(room.min, vec2(left - room.left(), height));
    let layout = Layout::left_to_right(Align::Center);
    let mut own = ui.new_child(UiBuilder::new().max_rect(at).layout(layout));
    let pressed = own.add(button);
    ui.allocate_exact_size(vec2(room.width(), height), Sense::hover());
    pressed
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
        if hub_row(ui).clicked() {
            ctx.open(AreaId::Providers);
        }
        rule(ui);
        self.hub
            .embed(ui, ctx, HubSectionKey::Frontier, |ui, auth| {
                if let Some((text, warn)) = custody_note(auth.vault.as_ref()) {
                    let tone = if warn {
                        NoteTone::Warn
                    } else {
                        NoteTone::Plain
                    };
                    note_rich(ui, tone, "info", &[Span::T(text)]);
                }
                quota_notice(ui, ctx);
                if auth.majors.is_empty() {
                    empty_state(ui, "couldn't read auth - is the server up to date?");
                }
            });
        rule(ui);
        if self.confirm {
            let ask = [
                Span::B("Sign out of all providers?"),
                Span::T(
                    " Deletes every saved OAuth login, including any stale or orphaned ones. Your API keys are kept; you'll just reconnect providers next time you need them.",
                ),
            ];
            let (all, cancel) = note_with(ui, NoteTone::Warn, "info", &ask, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let all = Button::new("Sign out of all").kind(ButtonKind::Danger);
                    let all = ui.add(all).clicked();
                    (all, ui.add(Button::new("Cancel")).clicked())
                })
                .inner
            })
            .inner;
            if all {
                self.signout
                    .send(ctx, EngineCall::post("/api/auth/logout-all", "{}"));
            }
            if all || cancel {
                self.confirm = false;
            }
            return;
        }
        let row = egui::vec2(ui.available_width(), 26.0);
        ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
            let out = Button::new("Sign out of all providers")
                .icon("trash")
                .kind(ButtonKind::Danger);
            let r = ui.add_enabled(!self.signout.busy(), out);
            if tooltip(
                r,
                "Delete EVERY saved OAuth login - all providers, including stale or orphaned ones. Your API keys are kept. Use this to fully reset provider logins (e.g. after reinstalling).",
            )
            .clicked()
            {
                self.confirm = true;
            }
        });
    }
}
