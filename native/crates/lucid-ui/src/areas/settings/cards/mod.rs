// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Card bodies, one file per card (`SET_SHELL` in `desktop/renderer/app.ts`). Each ported card is
//! a [`Card`] created on first draw by [`create`]; a card whose port has not landed shows one
//! honest line instead of the original's loading skeleton.

use std::borrow::Cow;

use egui::{RichText, Ui};
use lucid_ui_kit::theme::THEMES;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, one_line_label};

use crate::areas::AreaCtx;
use crate::old_window::{Place, button_to};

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
mod folder_browser;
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
mod vault;
mod voice;
mod whitelist;
mod working_status;
mod workspace;

pub(super) use settings_layout::draw as settings_layout;

/// Keeps a choice the original keeps in localStorage; says so when it could not be written.
pub(in crate::areas::settings) fn keep(ctx: &AreaCtx<'_>, key: &str, value: &str) {
    if let Err(why) = ctx.prefs().set(key, value) {
        ctx.toast(
            ToastOpts::new("Could not save the setting", why.to_string())
                .tone(ToastTone::Warn)
                .timeout(4000.0),
        );
    }
}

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
    fn shown(&mut self, _ui: &Ui, _ctx: &AreaCtx<'_>) -> bool {
        true
    }

    /// Whether the card opens by itself, asked until it answers. `None` while that is not known.
    fn starts_open(&self) -> Option<bool> {
        None
    }

    /// Runs every frame, drawn or not: lands a reply whose next call must not wait for the card
    /// to be on screen.
    fn background(&mut self, _ctx: &AreaCtx<'_>) {}

    /// Settings was opened again. `false` drops the card, so it re-reads the engine; a card with a
    /// call still under way, or with something typed that stays, returns `true`.
    fn reopen(&mut self) -> bool {
        false
    }

    /// The header's muted text when it differs from [`header_sub`] (a count, a name, a state).
    fn sub(&self) -> Option<Cow<'static, str>> {
        None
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
        "vault" => vault::credentials(),
        "vaultDest" => vault::destinations(),
        "vaultEnv" => vault::env_import(),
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
        // settingsLayout is drawn from the area's own state.
        _ => return None,
    })
}

/// The body of a card that is not ported yet.
pub(super) fn not_ported(ui: &mut Ui, ctx: &AreaCtx<'_>, title: &str, sec: &str) {
    if ctx.old_window() {
        one_line_label(ui, "This card opens in the old window.");
        button_to(
            ui,
            ctx,
            &format!("Open {title}"),
            Place::setting(title, sec),
        );
        return;
    }
    one_line_label(ui, "This card is not ported to the Rust app yet.");
    ui.label(RichText::new("Use the Electron app to change it.").weak());
}

/// The muted text after a card's title as the original first paints it (`setCard`/`setSkel` in
/// `SET_SHELL`, `desktop/renderer/app.ts`). It is not the search table's `sub`, which is written
/// for matching. Cards whose header changes at run time override it once their port lands.
pub(super) fn header_sub(sec: &str) -> Cow<'static, str> {
    Cow::Borrowed(match sec {
        "overview" => "click a tile to open its card",
        "workspace" => "folder \u{b7} clone \u{b7} git",
        "personal" => "private \u{b7} encrypted \u{b7} opt-in",
        "providers" => "U.S. frontier \u{b7} key or OAuth",
        "asksage" => "accredited proxy",
        "localProviders" => "self-hosted \u{b7} Ollama \u{b7} vLLM \u{b7} VPN",
        "others" => "acknowledge to reveal",
        "subagents" => "Per-call model choice",
        "judgment" => "None by default \u{b7} Jev \u{b7} your models",
        "compression" => "on-device \u{b7} opt-in",
        "mcpQuick" => "official MCP servers",
        "mcp" => "model context protocol",
        "agents" => "hermes \u{b7} openclaw \u{b7} ACP firewall",
        "browserRelay" => "per-user host \u{b7} port assigned by the OS",
        "embeddings" => "knowledge RAG \u{b7} your own embeddings",
        "vault" => "names only \u{b7} encrypted backup",
        "vaultDest" => "Azure Key Vault \u{b7} backup \u{b7} restore",
        "vaultEnv" => "workspace secrets \u{b7} names only",
        "whitelist" => "domains \u{b7} IPs \u{b7} trust-scoped",
        "voice" => "TTS \u{b7} STT \u{b7} ElevenLabs",
        "theme" => {
            // `secTheme`: the picker's theme count (special palettes excluded).
            let n = THEMES.iter().filter(|t| !t.special).count();
            return Cow::Owned(format!("{n} themes \u{b7} light & dark"));
        }
        "appearance" => "personalize \u{b7} 25% opacity",
        "chatScroll" => "follow \u{b7} agent switching",
        "workingStatus" => "one line \u{b7} details \u{b7} estimate",
        "notifications" => "needs you \u{b7} sound \u{b7} per kind",
        "miniLucid" => {
            "show \u{b7} off \u{b7} sometimes \u{b7} always \u{b7} size \u{b7} suggestions"
        }
        "floatingAgents" => "buddies \u{b7} ideas after each turn",
        // `secTrivia` while off, the default; the trivia port adds " · on-device" once on.
        "trivia" => "status-bar game",
        "settingsLayout" => "window or side panel",
        "developer" => "logs \u{b7} diagnostics",
        // profile, others and sovereignty first paint with no sub.
        _ => "",
    })
}

#[cfg(test)]
mod tests {
    use super::header_sub;

    #[test]
    fn header_sub_is_the_cards_own_not_the_search_text() {
        assert_eq!(header_sub("profile"), "");
        assert_eq!(
            header_sub("judgment"),
            "None by default \u{b7} Jev \u{b7} your models"
        );
        assert!(header_sub("theme").ends_with(" themes \u{b7} light & dark"));
    }
}
