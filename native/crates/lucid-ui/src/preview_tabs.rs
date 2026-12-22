// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Preview panel's dynamic tabs and the one previewable-kind table.
//!
//! Port of `desktop/renderer/preview_tabs.ts` and the kind table in `desktop/preview_resolve.ts`.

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

/// Extension → kind table, matching `PREVIEW_KIND_EXT` in `desktop/preview_resolve.ts`.
fn ext_to_kind(ext: &str) -> Option<PreviewKind> {
    match ext {
        "html" | "htm" => Some(PreviewKind::Html),
        "svg" => Some(PreviewKind::Svg),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico" => {
            Some(PreviewKind::Image)
        }
        "md" | "markdown" => Some(PreviewKind::Markdown),
        "txt" | "json" | "csv" | "tsv" | "log" | "yml" | "yaml" | "xml" | "toml" | "ini" => {
            Some(PreviewKind::Text)
        }
        "pdf" => Some(PreviewKind::Pdf),
        _ => None,
    }
}

/// Kinds that may open a tab on their own (not on user request).
fn is_auto_surface(kind: PreviewKind) -> bool {
    matches!(
        kind,
        PreviewKind::Html | PreviewKind::Svg | PreviewKind::Pdf
    )
}

/// Strips outer whitespace and matched quote pairs from a path string.
fn unquote(p: &str) -> String {
    let mut s = p.trim().to_owned();
    loop {
        if s.len() >= 2 {
            let first = s.chars().next().expect("non-empty string");
            let last = s.chars().last().expect("non-empty string");
            if first == '"' && last == '"'
                || first == '\'' && last == '\''
                || first == '`' && last == '`'
            {
                s = s[1..s.len() - 1].trim().to_owned();
            } else {
                break;
            }
        } else {
            break;
        }
    }
    s
}

/// The kind `path` renders as by extension, or `None`. A trailing `?query` or `#hash` and
/// surrounding whitespace are ignored; matching is case-insensitive.
pub fn preview_kind_of(path: &str) -> Option<PreviewKind> {
    let p = path.trim();
    let cut = p.find(['?', '#']).unwrap_or(p.len());
    let candidate = &p[..cut];
    let dot = candidate.rfind('.')?;
    let ext = &candidate[dot + 1..];
    ext_to_kind(&ext.to_lowercase())
}

/// [`preview_kind_of`] after stripping outer padding and matched quote pairs.
pub fn preview_path_kind(path: &str) -> Option<PreviewKind> {
    preview_kind_of(&unquote(path))
}

/// The panel can render this path at all.
pub fn is_previewable_path(path: &str) -> bool {
    preview_path_kind(path).is_some()
}

/// A lane write of this path may open a tab by itself (html, svg, pdf).
pub fn is_auto_preview_path(path: &str) -> bool {
    preview_path_kind(path).is_some_and(is_auto_surface)
}

/// The icon name for a kind.
pub fn preview_kind_icon(kind: PreviewKind) -> &'static str {
    match kind {
        PreviewKind::Html => "layout",
        PreviewKind::Svg => "pen",
        PreviewKind::Image => "eye",
        PreviewKind::Markdown => "report",
        PreviewKind::Text => "textT",
        PreviewKind::Pdf => "print",
    }
}

/// The one-word noun for a kind.
pub fn preview_kind_label(kind: Option<PreviewKind>) -> &'static str {
    match kind {
        Some(PreviewKind::Html) => "page",
        Some(PreviewKind::Svg) => "vector",
        Some(PreviewKind::Image) => "image",
        Some(PreviewKind::Markdown) => "markdown",
        Some(PreviewKind::Text) => "text",
        Some(PreviewKind::Pdf) => "PDF",
        None => "file",
    }
}

/// The id of a lane's tab.
pub fn lane_tab_id(lane_id: &str) -> String {
    format!("lane:{lane_id}")
}

/// The id of a plugin's tab.
pub fn plugin_tab_id(plugin_id: &str) -> String {
    format!("plugin:{plugin_id}")
}

/// Adds or refreshes a lane's tab in place, evicting the oldest other lane tab over the cap.
pub fn upsert_lane_tab(
    tabs: &[PreviewTab],
    lane_id: &str,
    lane_name: &str,
    path: &str,
) -> Vec<PreviewTab> {
    let id = lane_tab_id(lane_id);
    let label = lane_name.trim().to_owned();
    let label = if label.is_empty() { lane_id } else { &label };

    let at = tabs.iter().position(|t| t.id == id);
    let mut next = if let Some(i) = at {
        let mut tabs = tabs.to_vec();
        label.clone_into(&mut tabs[i].label);
        path.clone_into(&mut tabs[i].path);
        tabs
    } else {
        let mut tabs = tabs.to_vec();
        tabs.push(PreviewTab {
            id: id.clone(),
            label: label.to_owned(),
            path: path.to_owned(),
            kind: TabKind::Lane,
        });
        tabs
    };

    let mut lane_count = next.iter().filter(|t| t.kind == TabKind::Lane).count();
    if lane_count > LANE_TAB_CAP {
        next.retain(|t| {
            if t.kind == TabKind::Lane && lane_count > LANE_TAB_CAP && t.id != id {
                lane_count -= 1;
                false
            } else {
                true
            }
        });
    }

    next
}

/// Adds or refreshes a plugin's tab; `url` is its path.
pub fn upsert_plugin_tab(
    tabs: &[PreviewTab],
    plugin_id: &str,
    name: &str,
    url: &str,
) -> Vec<PreviewTab> {
    let id = plugin_tab_id(plugin_id);
    if let Some(i) = tabs.iter().position(|t| t.id == id) {
        let mut next = tabs.to_vec();
        name.clone_into(&mut next[i].label);
        url.clone_into(&mut next[i].path);
        next
    } else {
        let mut next = tabs.to_vec();
        next.push(PreviewTab {
            id,
            label: name.to_owned(),
            path: url.to_owned(),
            kind: TabKind::Plugin,
        });
        next
    }
}

/// Adds the Ask Lucid tab, or points it at a newer image.
pub fn upsert_ask_lucid_tab(tabs: &[PreviewTab], path: &str) -> Vec<PreviewTab> {
    if let Some(i) = tabs.iter().position(|t| t.id == ASK_LUCID_TAB_ID) {
        let mut next = tabs.to_vec();
        path.clone_into(&mut next[i].path);
        next
    } else {
        let mut next = tabs.to_vec();
        next.push(PreviewTab {
            id: ASK_LUCID_TAB_ID.to_owned(),
            label: "Ask Lucid".to_owned(),
            path: path.to_owned(),
            kind: TabKind::AskLucid,
        });
        next
    }
}

/// Drops a lane's tab.
pub fn remove_lane_tab(tabs: &[PreviewTab], lane_id: &str) -> Vec<PreviewTab> {
    let id = lane_tab_id(lane_id);
    tabs.iter().filter(|t| t.id != id).cloned().collect()
}
