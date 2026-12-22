// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Studio Images pane's texts and enablement.
//!
//! Port of the pure half of `desktop/renderer/creator_images.ts` (CREATOR-IMG, ADR-0291).

/// `0 KB`, `512 KB`, `1.5 MB`, `48 MB`.
pub fn fmt_bytes(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    if bytes == 0 {
        "0 KB".to_owned()
    } else if bytes < 900 * 1024 {
        format!("{} KB", ((bytes + 512) / 1024).max(1))
    } else if bytes >= 10 * MB {
        format!("{} MB", bytes.saturating_add(MB / 2) / MB)
    } else {
        let tenths = (bytes * 10 + MB / 2) / MB;
        match tenths % 10 {
            0 => format!("{} MB", tenths / 10),
            rest => format!("{}.{rest} MB", tenths / 10),
        }
    }
}

/// The human name of an artifact kind; an unknown kind is shown as it is.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "image" => "generated",
        "sheet" => "sprite sheet",
        other => other,
    }
}

/// An artifact card's size chip: pixels when both are known, else bytes.
pub fn size_label(width: u32, height: u32, bytes: u64) -> String {
    if width > 0 && height > 0 {
        format!("{width}x{height}")
    } else {
        fmt_bytes(bytes)
    }
}

/// `1 sidecar` / `2 sidecars`; `None` for zero.
pub fn sidecar_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 sidecar".to_owned()),
        n => Some(format!("{n} sidecars")),
    }
}

/// A model dropdown entry: the kind is named unless it is a checkpoint.
pub fn model_option_label(id: &str, kind: &str) -> String {
    if kind == "checkpoint" {
        id.to_owned()
    } else {
        format!("{id} ({kind})")
    }
}

/// The pane's one honest line about what is configured; a provider `note` wins.
pub fn status_line(endpoint: &str, models: usize, note: &str) -> String {
    if !note.is_empty() {
        return note.to_owned();
    }
    if endpoint.is_empty() {
        return "No image provider is connected. The sprite sheet, GIF, and meme builders below still work."
            .to_owned();
    }
    match models {
        0 => format!("Connected to {endpoint}."),
        1 => format!("Connected to {endpoint} - 1 model discovered."),
        n => format!("Connected to {endpoint} - {n} models discovered."),
    }
}

/// A provider-free builder button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Builder {
    /// Sprite sheet.
    Sheet,
    /// Animated GIF.
    Gif,
    /// Meme.
    Meme,
    /// Clear selection.
    Clear,
}

/// Whether a builder button is enabled with `selected` artifacts.
pub fn builder_enabled(builder: Builder, selected: usize) -> bool {
    let needed = match builder {
        Builder::Sheet | Builder::Gif => 2,
        Builder::Meme | Builder::Clear => 1,
    };
    selected >= needed
}

/// The selection count line.
pub fn selection_label(selected: usize) -> String {
    if selected == 0 {
        "select artifacts below".to_owned()
    } else {
        format!("{selected} selected")
    }
}
