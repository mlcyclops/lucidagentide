// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `vault`, `vaultDest` and `vaultEnv` cards of Security & secrets (`SET_SHELL` in
//! `desktop/renderer/app.ts`): the vault area's cards, drawn under the Settings card headers.

use std::borrow::Cow;

use egui::Ui;

use super::{Card, CardReq};
use crate::areas::vault::VaultArea;
use crate::areas::vault::dest_card::DestCard;
use crate::areas::vault::env_card::EnvCard;
use crate::areas::{Area as _, AreaCtx};

/// The "Credential vault" card.
pub(super) fn credentials() -> Box<dyn Card> {
    Box::new(Credentials {
        card: VaultArea::new(),
        drawn_pass: None,
    })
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

/// Records this pass as the last one the body drew in; true after a gap (it was expanded again).
fn expanded_again(drawn_pass: &mut Option<u64>, ui: &Ui) -> bool {
    let pass = ui.ctx().cumulative_pass_nr();
    drawn_pass.replace(pass).is_some_and(|last| pass > last + 1)
}

#[derive(Debug)]
struct Credentials {
    card: VaultArea,
    drawn_pass: Option<u64>,
}

impl Card for Credentials {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if expanded_again(&mut self.drawn_pass, ui) {
            self.card.retry_failed_load(ui.ctx(), ctx.engine());
        }
        self.card.card_body(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.card.background(ctx);
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        self.card.header_sub().map(Cow::Owned)
    }

    fn reopen(&mut self) -> bool {
        self.card.is_busy()
    }
}

#[derive(Debug)]
struct Destinations {
    card: DestCard,
    drawn_pass: Option<u64>,
}

impl Card for Destinations {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if expanded_again(&mut self.drawn_pass, ui) {
            self.card.shown_again(ui, ctx);
        }
        self.card.card_body(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.card.background(ctx);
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

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.0.background(ctx);
    }

    fn reopen(&mut self) -> bool {
        self.0.is_busy()
    }
}
