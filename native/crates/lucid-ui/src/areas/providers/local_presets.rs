// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chips of the curated local-model presets (`localPresetChipsHtml` of `desktop/renderer/local_presets.ts`). The
//! catalog is `lucid_models::local_presets`.

use lucid_models::local_presets::LocalModelPreset;
use lucid_ui_kit::widgets::tip_text::tip_esc;

/// The quick-add strip's label.
pub const CHIPS_LABEL: &str =
    "Quick-add a model (click several to serve them behind one endpoint):";

/// A chip's text: `family · name`.
pub fn preset_chip_label(p: &LocalModelPreset) -> String {
    format!("{} \u{b7} {}", p.family, p.name)
}

/// A chip's tip value: `name|params · reasoning · vision · NK ctx. note`.
pub fn preset_chip_tip(p: &LocalModelPreset) -> String {
    const MI: u64 = 1024 * 1024;
    let ctx = if p.context_window >= MI {
        format!("{}M ctx", (p.context_window + MI / 2) / MI)
    } else {
        format!("{}K ctx", (p.context_window + 512) / 1024)
    };
    let tags = [
        p.params,
        if p.reasoning { "reasoning" } else { "" },
        if p.vision { "vision" } else { "" },
        &ctx,
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" \u{b7} ");
    format!(
        "{}|{}. {}",
        tip_esc(p.name),
        tip_esc(&tags),
        tip_esc(p.note)
    )
}
