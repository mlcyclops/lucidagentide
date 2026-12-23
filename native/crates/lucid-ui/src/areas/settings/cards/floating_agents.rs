// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Floating Agents" card (`secFloatingAgents` in `desktop/renderer/app.ts`). Both switches
//! default on (`readBuddySettings`); the original keeps them in localStorage
//! (`lucid.buddies.settings.v1`), here they live in the card's memory (no prefs store yet).

use egui::Ui;

use super::super::form::{lead, note};
use super::notifications::switch;
use super::{Card, CardReq};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(FloatingAgents {
        show: true,
        auto: true,
    })
}

#[derive(Debug)]
struct FloatingAgents {
    show: bool,
    auto: bool,
}

impl Card for FloatingAgents {
    fn reopen(&mut self) -> bool {
        true
    }

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        lead(ui);
        switch(
            ui,
            &mut self.show,
            "Show floating Agents",
            "a small Agent in its folder's color floats over the main composer, each Fleet card and each agent in Agent Worlds. Drag it anywhere; a double-click puts it back. Click it for ideas.",
        );
        switch(
            ui,
            &mut self.auto,
            "Suggest ideas after each turn",
            "when an agent finishes a turn, its buddy asks for a few ideas on its own, at most every 3 minutes per agent.",
        );
        note(
            ui,
            "Ideas come from a smaller model and cost a little each time they are made.",
        );
    }
}
