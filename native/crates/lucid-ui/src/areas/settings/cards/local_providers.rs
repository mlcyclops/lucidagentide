// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `localProviders` card (`desktop/renderer/app.ts:7459`, filled by `hydrateLocalProviders`
//! at `:7769`): the providers area's local providers screen, drawn inside the card.

use egui::Ui;

use super::{Card, CardReq};
use crate::areas::AreaCtx;
use crate::areas::providers::local_ui::LocalScreen;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(LocalProviders(LocalScreen::new()))
}

#[derive(Debug)]
struct LocalProviders(LocalScreen);

impl Card for LocalProviders {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.0.card_body(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.0.background(ctx);
    }

    // Kept, so a key store under way still binds its provider; the list is read again.
    fn reopen(&mut self) -> bool {
        self.0.reload();
        true
    }
}
