// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Card bodies, one file per card (`SET_SHELL` in `desktop/renderer/app.ts`). Each ported card is
//! a [`Card`] created on first draw by [`create`]; a card whose port has not landed shows one
//! honest line instead of the original's loading skeleton.

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::one_line_label;

use crate::areas::AreaCtx;

mod agents;
mod appearance;
mod asksage;
mod asksage_quota;
mod browser_relay;
mod chat_scroll;
mod compression;
mod developer;
mod embeddings;
mod floating_agents;
mod judgment;
mod local_providers;
mod mcp;
mod mcp_quick;
mod mini_lucid;
mod notifications;
mod others;
mod overview;
mod personal;
mod profile;
mod providers;
mod settings_layout;
mod sovereignty;
mod subagents;
mod theme;
mod trivia;
mod voice;
mod whitelist;
mod working_status;
mod workspace;

pub(super) use settings_layout::draw as settings_layout;

/// What a card may ask of the Settings area while it draws.
#[derive(Debug, Default)]
pub(in crate::areas::settings) struct CardReq {
    /// Deep link to another card or category (`openSettingsTo`), acted on after the frame.
    pub(in crate::areas::settings) jump: Option<&'static str>,
}

/// A ported card's body and its own state (fetches, form fields).
pub(in crate::areas::settings) trait Card: std::fmt::Debug {
    /// Draws the body under the card header. Runs only while the card is open, except for
    /// cards that are never collapsible (the Overview).
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, req: &mut CardReq);

    /// `setCard(..., collapsible)`: false draws the header as a plain title, body always shown.
    fn collapsible(&self) -> bool {
        true
    }

    /// Whether the card is drawn at all (the original leaves some cards empty, for example the
    /// restricted-origin card when no such models exist). Called every frame before drawing.
    fn shown(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        true
    }
}

/// The card for `sec`, if its port has landed.
pub(super) fn create(sec: &str) -> Option<Box<dyn Card>> {
    Some(match sec {
        "overview" => overview::create(),
        "workspace" => workspace::create(),
        "profile" => profile::create(),
        "personal" => personal::create(),
        "providers" => providers::create(),
        "asksage" => asksage::create(),
        "asksageQuota" => asksage_quota::create(),
        "localProviders" => local_providers::create(),
        "others" => others::create(),
        "sovereignty" => sovereignty::create(),
        "subagents" => subagents::create(),
        "judgment" => judgment::create(),
        "compression" => compression::create(),
        "mcpQuick" => mcp_quick::create(),
        "mcp" => mcp::create(),
        "agents" => agents::create(),
        "browserRelay" => browser_relay::create(),
        "embeddings" => embeddings::create(),
        "whitelist" => whitelist::create(),
        "voice" => voice::create(),
        "theme" => theme::create(),
        "appearance" => appearance::create(),
        "chatScroll" => chat_scroll::create(),
        "workingStatus" => working_status::create(),
        "notifications" => notifications::create(),
        "miniLucid" => mini_lucid::create(),
        "floatingAgents" => floating_agents::create(),
        "trivia" => trivia::create(),
        "developer" => developer::create(),
        // vault, vaultDest, vaultEnv: the vault area module ports them; settingsLayout is drawn
        // from the area's own state.
        _ => return None,
    })
}

/// The body of a card that is not ported yet.
pub(super) fn not_ported(ui: &mut Ui) {
    one_line_label(ui, "This card is not ported to the Rust app yet.");
    ui.label(RichText::new("Use the Electron app to change it.").weak());
}
