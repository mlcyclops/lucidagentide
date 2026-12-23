// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Security & secrets cards the `vault` area implements: Credential vault, Vault destinations
//! and Import from .env (`vault_settings.ts`, `vault_dest_ui.ts`, `vault_env_panel.ts`). The cards
//! here only place them under a Settings header.

use std::borrow::Cow;

use egui::Ui;

use super::{Card, CardReq};
use crate::areas::AreaCtx;
use crate::areas::vault::VaultArea;
use crate::areas::vault::dest_card::DestCard;
use crate::areas::vault::env_card::EnvCard;

/// Creates the `vault` card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Vault(VaultArea::new()))
}

/// Creates the `vaultDest` card.
pub(in crate::areas::settings) fn create_dest() -> Box<dyn Card> {
    Box::new(Dest(DestCard::new()))
}

/// Creates the `vaultEnv` card.
pub(in crate::areas::settings) fn create_env() -> Box<dyn Card> {
    Box::new(Env(EnvCard::new()))
}

#[derive(Debug)]
struct Vault(VaultArea);

impl Card for Vault {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.embed(ui, ctx);
    }

    /// Reads the list while the card is still closed, for the header's count.
    fn shown(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
        self.0.warm(ui.ctx(), ctx);
        true
    }

    // Kept while a call is under way, so its answer is still reported.
    fn reopen(&mut self) -> bool {
        self.0.pending()
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        self.0.count_line().map(Cow::Owned)
    }
}

#[derive(Debug)]
struct Dest(DestCard);

impl Card for Dest {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.embed(ui, ctx);
    }

    fn reopen(&mut self) -> bool {
        self.0.pending()
    }
}

#[derive(Debug)]
struct Env(EnvCard);

impl Card for Env {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.embed(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.0.background(ctx);
    }

    fn reopen(&mut self) -> bool {
        self.0.pending()
    }
}
