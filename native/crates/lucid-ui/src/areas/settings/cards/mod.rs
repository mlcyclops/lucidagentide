// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Card bodies, one file per card (`SET_SHELL` in `desktop/renderer/app.ts`). A card whose port
//! has not landed shows one honest line instead of the original's loading skeleton.

use std::borrow::Cow;

use egui::{RichText, Ui};
use lucid_ui_kit::theme::THEMES;
use lucid_ui_kit::widgets::one_line_label;

use super::SettingsArea;
use crate::areas::AreaCtx;

mod settings_layout;

/// Draws the body of card `sec`.
pub(super) fn body(area: &mut SettingsArea, ui: &mut Ui, _ctx: &AreaCtx<'_>, sec: &str) {
    if sec == "settingsLayout" {
        settings_layout::body(area, ui);
    } else {
        one_line_label(ui, "This card is not ported to the Rust app yet.");
        ui.label(RichText::new("Use the Electron app to change it.").weak());
    }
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
        "subagents" => "Per-call model choice",
        "judgment" => "None by default \u{b7} Jev \u{b7} your models",
        "compression" => "headroom \u{b7} on-device \u{b7} opt-in",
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
            "show \u{b7} off \u{b7} sometimes \u{b7} always \u{b7} size \u{b7} suggestions \u{b7} sight"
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
