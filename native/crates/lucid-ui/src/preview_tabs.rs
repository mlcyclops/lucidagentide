// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's dynamic tabs and the one previewable-kind table.
//!
//! Port of `desktop/renderer/preview_tabs.ts` and the kind table in `desktop/preview_resolve.ts`.

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

/// At most this many lane tabs; past it the oldest lane tab is evicted.
pub const LANE_TAB_CAP: usize = 8;

/// The one Ask Lucid tab's id.
pub const ASK_LUCID_TAB_ID: &str = "asklucid";

/// What the panel can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreviewKind {
    /// `html`, `htm`.
    Html,
    /// `svg`.
    Svg,
    /// Raster images and icons.
    Image,
    /// `md`, `markdown`.
    Markdown,
    /// Text and data files.
    Text,
    /// `pdf`.
    Pdf,
}

/// Who owns a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabKind {
    /// The user's fixed tab.
    Yours,
    /// The agent's fixed tab.
    Agent,
    /// One fleet lane's tab.
    Lane,
    /// A running plugin's tab.
    Plugin,
    /// The Ask Lucid tab.
    AskLucid,
}

/// One tab in the strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTab {
    /// Stable tab id.
    pub id: String,
    /// Label.
    pub label: String,
    /// File path or URL.
    pub path: String,
    /// Owner.
    pub kind: TabKind,
}

/// The kind `path` renders as by extension, or `None`. A trailing `?query` or `#hash` and
/// surrounding whitespace are ignored; matching is case-insensitive.
pub fn preview_kind_of(path: &str) -> Option<PreviewKind> {
    todo!()
}

/// [`preview_kind_of`] after stripping outer padding and matched quote pairs.
pub fn preview_path_kind(path: &str) -> Option<PreviewKind> {
    todo!()
}

/// The panel can render this path at all.
pub fn is_previewable_path(path: &str) -> bool {
    todo!()
}

/// A lane write of this path may open a tab by itself (html, svg, pdf).
pub fn is_auto_preview_path(path: &str) -> bool {
    todo!()
}

/// The icon name for a kind.
pub fn preview_kind_icon(kind: PreviewKind) -> &'static str {
    todo!()
}

/// The one-word noun for a kind.
pub fn preview_kind_label(kind: Option<PreviewKind>) -> &'static str {
    todo!()
}

/// The id of a lane's tab.
pub fn lane_tab_id(lane_id: &str) -> String {
    todo!()
}

/// The id of a plugin's tab.
pub fn plugin_tab_id(plugin_id: &str) -> String {
    todo!()
}

/// Adds or refreshes a lane's tab in place, evicting the oldest other lane tab over the cap.
pub fn upsert_lane_tab(
    tabs: &[PreviewTab],
    lane_id: &str,
    lane_name: &str,
    path: &str,
) -> Vec<PreviewTab> {
    todo!()
}

/// Adds or refreshes a plugin's tab; `url` is its path.
pub fn upsert_plugin_tab(
    tabs: &[PreviewTab],
    plugin_id: &str,
    name: &str,
    url: &str,
) -> Vec<PreviewTab> {
    todo!()
}

/// Adds the Ask Lucid tab, or points it at a newer image.
pub fn upsert_ask_lucid_tab(tabs: &[PreviewTab], path: &str) -> Vec<PreviewTab> {
    todo!()
}

/// Drops a lane's tab.
pub fn remove_lane_tab(tabs: &[PreviewTab], lane_id: &str) -> Vec<PreviewTab> {
    todo!()
}
