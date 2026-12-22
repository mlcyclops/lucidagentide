// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Trivia Wire" card (`secTrivia` in `desktop/renderer/app.ts`). The on switch (default off)
//! and the re-seed sources live in the original's localStorage and here in the card's memory (no
//! prefs store yet). The role comes from `/api/settings` (`state.userRole`, "developer" when
//! none). The Rust app has no selected model yet (`state.model`), so "Recycle trivia" is disabled
//! as the original's is without a model, and no generated pack can exist.

use egui::{Button, Ui};
use lucid_ui_kit::widgets::{ToastOpts, tooltip};

use super::super::fetch::{Fetch, Load, s};
use super::notifications::{group, note, switch};
use super::{Card, CardReq};
use crate::areas::AreaCtx;

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Trivia {
        settings: Fetch::new("/api/settings"),
        on: false,
        sources: [false; 3],
    })
}

#[derive(Debug)]
struct Trivia {
    settings: Fetch,
    /// `triviaEnabled` (memory, default off).
    on: bool,
    /// `triviaSources` (memory, all off): sessions, kg, codegraph.
    sources: [bool; 3],
}

impl Card for Trivia {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if switch(
            ui,
            &mut self.on,
            "Show the Trivia Wire",
            "a word-game ticker that scrolls in the status bar while the agent works, or when you're idle with work to return to. Answer with a click or the A-D keys.",
        ) {
            let (title, desc) = if self.on {
                (
                    "Trivia Wire on",
                    "It'll scroll in the status bar while the agent works or you're idle.",
                )
            } else {
                (
                    "Trivia Wire off",
                    "Hidden everywhere - switch it back on here anytime.",
                )
            };
            ctx.toast(ToastOpts::new(title, desc).timeout(2600.0));
        }
        if !self.on {
            note(
                ui,
                "Off - the ticker stays hidden until you switch it back on here. Arcade scoring and your shared LUCID points remain active.",
            );
            return;
        }
        // The role only names the pack; a failed read keeps the original's "developer" fallback.
        let role = match self.settings.poll(ctx) {
            Load::Ready(v) => v.get("data").map_or("", |d| s(d, "role")),
            _ => "",
        };
        let role = if role.is_empty() { "developer" } else { role };

        group(ui, "Personalize from your context");
        let rows: [(&str, &str); 3] = [
            (
                "Past sessions & chats",
                "Recent work: reads the titles of your recent chats in this workspace to pick topics. On-device, scanned before use.",
            ),
            (
                "Knowledge Graph",
                "Your knowledge graph: reads your saved interests & skills. Only used when your Knowledge Graph is unlocked - otherwise it contributes nothing.",
            ),
            (
                "Code graph",
                "Workspace code: reads file/symbol names from the code graph to infer your stack. Only used once the code graph has been built.",
            ),
        ];
        for (on, (label, tip)) in self.sources.iter_mut().zip(rows) {
            tooltip(ui.checkbox(on, label), tip);
        }
        let reseed = ui.add_enabled(false, Button::new("Recycle trivia"));
        tooltip(
            reseed,
            &format!(
                "Recycle the trivia: generates a fresh {role} pack with your model from the sources you've checked. Runs on your model, scanned and tool-free. Falls back to the built-in pack if it can't."
            ),
        );
        note(
            ui,
            &format!(
                "Using the built-in {role} pack. Check a source and Recycle to tailor it to your work."
            ),
        );
        note(
            ui,
            "LUCID points combine arcade and trivia earnings and are saved on this device. Recycling questions or switching packs keeps your points and trivia accuracy.",
        );
    }
}
