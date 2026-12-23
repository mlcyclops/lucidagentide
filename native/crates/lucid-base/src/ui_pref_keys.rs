// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which renderer preferences the engine keeps, and what a stored one may look like (port of
//! `desktop/renderer/ui_pref_keys.ts`). The engine only bounds a value; the renderer parses it.

use serde_json::Value;

/// The preferences the engine keeps, so a launch on a new port (an empty `localStorage`) keeps
/// them too.
pub const UI_PREF_KEYS: [&str; 26] = [
    // Visualize (ADR-0697).
    "lucid.viz.v1",
    "lucid.viz.backdrop.v1",
    "lucid.viz.cast.v1",
    "lucid.viz.flyToApprovals.v1",
    "lucid.viz.ledger.v1",
    "lucid.viz.panelSize.v1",
    "lucid.viz.autoCamera",
    // Talk.
    "lucid.viz.voice.v1",
    "lucid.worlds.options.v1",
    // The Knowledge World (ADR-0705), its music, exports, fish and picture tour.
    "lucid.kgw.v1",
    "lucid.kgw.music.v1",
    "lucid.kgw.exports.v1",
    "lucid.kgw.fish.v1",
    "lucid.kgw.tour.v1",
    // First-run and suggestion memory (ADR-0698).
    "lucid.personalNudged",
    "lucid.provPromptLater",
    "lucid.suggest.enabled",
    "lucid.suggest.holiday",
    "lucid.suggest.news",
    "lucid.suggest.pin",
    // Special themes (ADR-0698).
    "lucid.season.auto",
    "lucid.season.pick",
    "lucid.season.scene",
    "lucid.season.where",
    // "Needs you" notifications; the desktop notifier reads it too (ADR-0781).
    "lucid.attention.v1",
    // Review notes not sent yet, per agent (ADR-0796).
    "lucid.reviewNotes.v1",
];

/// The longest value kept, in UTF-16 units.
pub const UI_PREF_MAX: usize = 64 * 1024;

/// Whether `key` is a kept preference.
pub fn is_ui_pref_key(key: &str) -> bool {
    UI_PREF_KEYS.contains(&key)
}

/// Whether a stored value is within [`UI_PREF_MAX`].
pub fn is_ui_pref_value(value: &str) -> bool {
    // A string never has more UTF-16 units than UTF-8 bytes.
    value.len() <= UI_PREF_MAX || value.encode_utf16().count() <= UI_PREF_MAX
}

/// The known keys with well-formed values, in [`UI_PREF_KEYS`] order; anything else reads as
/// absent.
pub fn sanitize_ui_prefs(raw: &Value) -> Vec<(&'static str, &str)> {
    UI_PREF_KEYS
        .into_iter()
        .filter_map(|key| {
            let value = raw.as_object()?.get(key)?.as_str()?;
            is_ui_pref_value(value).then_some((key, value))
        })
        .collect()
}
