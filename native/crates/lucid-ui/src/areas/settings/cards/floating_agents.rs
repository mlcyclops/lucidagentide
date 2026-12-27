// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Floating Agents" card (`secFloatingAgents` in `desktop/renderer/app.ts`). Both switches
//! default on (`readBuddySettings`) and are kept in the UI preferences under the original's key.

use egui::Ui;
use serde_json::{Value, json};

use super::super::form::{lead, note};
use super::notifications::switch;
use super::{Card, CardReq, keep};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(FloatingAgents)
}

/// `agent_buddy.ts`: `{show, auto}`.
const KEY: &str = "lucid.buddies.settings.v1";

#[derive(Debug)]
struct FloatingAgents;

impl Card for FloatingAgents {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        let kept: Value = ctx
            .prefs()
            .get(KEY)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        // Off only on an explicit false.
        let mut show = kept["show"] != false;
        let mut auto = kept["auto"] != false;
        lead(ui);
        let mut flipped = switch(
            ui,
            &mut show,
            "Show floating Agents",
            "a small Agent in its folder's color floats over the main composer, each Fleet card and each agent in Agent Worlds. Drag it anywhere; a double-click puts it back. Click it for ideas.",
        );
        flipped |= switch(
            ui,
            &mut auto,
            "Suggest ideas after each turn",
            "when an agent finishes a turn, its buddy asks for a few ideas on its own, at most every 3 minutes per agent.",
        );
        if flipped {
            keep(ctx, KEY, &json!({ "show": show, "auto": auto }).to_string());
        }
        note(
            ui,
            "Ideas come from a smaller model and cost a little each time they are made.",
        );
    }
}
