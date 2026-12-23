// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `vault`, `vaultDest` and `vaultEnv` cards of Security & secrets (`SET_SHELL` in
//! `desktop/renderer/app.ts`): the vault area's cards, drawn under the Settings card headers.

use std::borrow::Cow;

use egui::Ui;

use super::{Card, CardReq};
use crate::areas::AreaCtx;
use crate::areas::vault::VaultArea;
use crate::areas::vault::dest_card::DestCard;
use crate::areas::vault::env_card::EnvCard;

/// The "Credential vault" card.
pub(super) fn credentials() -> Box<dyn Card> {
    Box::new(Credentials(VaultArea::new()))
}

/// The "Vault destinations (Enterprise)" card.
pub(super) fn destinations() -> Box<dyn Card> {
    Box::new(Destinations {
        card: DestCard::new(),
        drawn_pass: None,
    })
}

/// The "Import from .env" card.
pub(super) fn env_import() -> Box<dyn Card> {
    Box::new(EnvImport(EnvCard::new()))
}

#[derive(Debug)]
struct Credentials(VaultArea);

impl Card for Credentials {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.card_body(ui, ctx);
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        self.0.header_sub().map(Cow::Owned)
    }

    fn reopen(&mut self) -> bool {
        self.0.is_busy()
    }
}

#[derive(Debug)]
struct Destinations {
    card: DestCard,
    /// The pass the body last drew in; a gap means the card was expanded again.
    drawn_pass: Option<u64>,
}

impl Card for Destinations {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.drawn_pass.is_some_and(|last| pass > last + 1) {
            self.card.shown_again(ui, ctx);
        }
        self.drawn_pass = Some(pass);
        self.card.card_body(ui, ctx);
    }

    fn reopen(&mut self) -> bool {
        self.card.is_busy()
    }
}

#[derive(Debug)]
struct EnvImport(EnvCard);

impl Card for EnvImport {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.card_body(ui, ctx);
    }

    fn reopen(&mut self) -> bool {
        self.0.is_busy()
    }
}
