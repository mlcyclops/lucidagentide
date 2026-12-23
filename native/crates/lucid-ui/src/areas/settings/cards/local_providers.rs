// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `localProviders` card (`desktop/renderer/app.ts:7459`, filled by `hydrateLocalProviders`
//! at `:7769`): the providers area's local providers module (list, add form, presets, discovery,
//! key rows, mailbox endpoints and the result window), mounted in the card.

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
        self.0.embed(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.0.background(ctx);
    }

    // A key being stored must still be bound to its provider after Settings was closed, so the
    // card is kept; `embed` reads the engine again when it is next drawn.
    fn reopen(&mut self) -> bool {
        true
    }
}
