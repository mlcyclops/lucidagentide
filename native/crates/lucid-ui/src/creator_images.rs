// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Studio Images pane's texts and enablement.
//!
//! Port of the pure half of `desktop/renderer/creator_images.ts` (CREATOR-IMG, ADR-0291).

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

/// `0 KB`, `512 KB`, `1.5 MB`, `48 MB`.
pub fn fmt_bytes(bytes: u64) -> String {
    todo!()
}

/// The human name of an artifact kind; an unknown kind is shown as it is.
pub fn kind_label(kind: &str) -> &str {
    todo!()
}

/// An artifact card's size chip: pixels when both are known, else bytes.
pub fn size_label(width: u32, height: u32, bytes: u64) -> String {
    todo!()
}

/// `1 sidecar` / `2 sidecars`; `None` for zero.
pub fn sidecar_label(count: usize) -> Option<String> {
    todo!()
}

/// A model dropdown entry: the kind is named unless it is a checkpoint.
pub fn model_option_label(id: &str, kind: &str) -> String {
    todo!()
}

/// The pane's one honest line about what is configured; a provider `note` wins.
pub fn status_line(endpoint: &str, models: usize, note: &str) -> String {
    todo!()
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
    todo!()
}

/// The selection count line.
pub fn selection_label(selected: usize) -> String {
    todo!()
}
