// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Detects when the agent is looking at or testing the live preview, for UI glow only.

/// A kind of preview activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum PreviewActivityKind {
    /// Opening a page.
    Open,
    /// Taking a screenshot.
    Screenshot,
    /// Inspecting the page.
    Inspect,
    /// Acting on the page.
    Act,
}

/// The user-facing pill label for a kind.
pub fn preview_activity_label_for(kind: PreviewActivityKind) -> &'static str {
    match kind {
        PreviewActivityKind::Open => "Opening the preview",
        PreviewActivityKind::Screenshot => "Reviewing the preview",
        PreviewActivityKind::Inspect => "Inspecting the preview",
        PreviewActivityKind::Act => "Testing the preview",
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `\bw\b` for a `w` that starts and ends with a word character.
pub(crate) fn has_word(t: &str, w: &str) -> bool {
    let b = t.as_bytes();
    t.match_indices(w).any(|(i, _)| {
        (i == 0 || !is_word(b[i - 1])) && b.get(i + w.len()).is_none_or(|&c| !is_word(c))
    })
}

/// A short label for a preview tool-call title, or `None` when it is not preview activity.
pub fn preview_activity_label(title_or_kind: &str) -> Option<&'static str> {
    use PreviewActivityKind::{Act, Inspect, Open, Screenshot};
    let t = title_or_kind.to_lowercase();
    let any = |ps: &[&str]| ps.iter().any(|p| t.contains(p));
    let kind = if has_word(&t, "preview_screenshot")
        || any(&[
            "screenshot of the preview",
            "screenshot of the current preview",
            "reviewing the preview",
        ]) {
        Screenshot
    } else if has_word(&t, "preview_inspect")
        || any(&[
            "inspect the preview",
            "inspect the dom",
            "inspecting the preview",
            "inspecting the dom",
        ])
    {
        Inspect
    } else if [
        "preview_click",
        "preview_type",
        "preview_fill",
        "preview_press",
        "preview_scroll",
    ]
    .iter()
    .any(|w| has_word(&t, w))
        || any(&["testing the preview", "testing the ui"])
    {
        Act
    } else if has_word(&t, "preview_open") {
        Open
    } else {
        return None;
    };
    Some(preview_activity_label_for(kind))
}

/// Whether a title or kind is any preview activity.
pub fn is_preview_activity(title_or_kind: &str) -> bool {
    preview_activity_label(title_or_kind).is_some()
}
