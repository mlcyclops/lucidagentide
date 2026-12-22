// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `localProviders` card mount (`desktop/renderer/app.ts:7459`, filled by
//! `hydrateLocalProviders` at `:7769`). The list, add form, presets, discovery and key rows are
//! the providers area's local providers module; until it is mounted here, the card says where
//! they live and opens that area.

use egui::Ui;
use lucid_ui_kit::widgets::button;

use super::asksage::{Tone, note};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, AreaId};

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(LocalProviders)
}

#[derive(Debug)]
struct LocalProviders;

impl Card for LocalProviders {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        note(
            ui,
            ctx,
            Tone::Info,
            "Self-hosted endpoints (Ollama, vLLM, LM Studio, a DGX over VPN) are added, tested and keyed in the Providers area of this app.",
        );
        if button(ui, "Open Providers").clicked() {
            ctx.open(AreaId::Providers);
        }
    }
}
