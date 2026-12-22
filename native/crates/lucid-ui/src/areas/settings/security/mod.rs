// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Security, status-bar and inspector panels that live outside the Settings overlay but share its
//! engine plumbing: the pure logic of the renderer modules named in each submodule, plus egui
//! widgets a host surface (the Security rail, the status bar, the composer, the KG canvas) mounts.
//!
//! Every module is a port of one `desktop/renderer/*.ts` file and keeps its quirks; the goldens in
//! `native/fixtures/lucid-ui/settings/secpanels/` hold the TypeScript's own answers.

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Ui};
use lucid_ui_kit::theme::Palette;
use serde_json::Value;

pub mod budget_gate;
pub mod config_warm;
pub mod gov_onboarding;
pub mod gpu_probe;
pub mod net_monitor;
pub mod net_status;
pub mod perf_tier;
pub mod personal_stats;
pub mod sandbox_panel;
pub mod sec_review;
pub mod system_guard;
pub mod token_meter;
pub mod usage_meter_seg;

/// How a pill, a row or a dot reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// Green: isolated, healthy, measured.
    Good,
    /// Amber: degraded, disclosed, near a limit.
    Warn,
    /// Red: blocked, offline, failed.
    Bad,
    /// Grey: informational, idle.
    Muted,
}

impl Tone {
    /// The tone's color in `p` (the `green` / `amber` / `red` tokens; muted is the weak text color).
    pub fn color(self, p: &Palette, ui: &Ui) -> Color32 {
        let token = match self {
            Self::Good => "green",
            Self::Warn => "amber",
            Self::Bad => "red",
            Self::Muted => return ui.visuals().weak_text_color(),
        };
        p.color(token).unwrap_or_else(|| ui.visuals().text_color())
    }
}

/// A small rounded label (`.pill`): one line, never wraps.
pub fn pill(ui: &mut Ui, p: &Palette, tone: Tone, text: &str) {
    let c = tone.color(p, ui);
    Frame::new()
        .stroke((1.0, c))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).small().color(c))
                    .truncate()
                    .selectable(false),
            );
        });
}

/// The `data` of an engine envelope (`{ ok, data }`), or the value itself when it has none.
pub fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(v)
}

/// `Math.round` (ties toward +infinity), on f64 so no cast is needed.
pub fn js_round(x: f64) -> f64 {
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `Number.prototype.toFixed(digits)`: ties round up like JavaScript, not to even.
pub fn to_fixed(x: f64, digits: usize) -> String {
    // The extra digits make an exact decimal tie visible as a trailing 5 followed by zeros.
    let wide = format!("{x:.*}", digits + 20);
    let (head, tail) = wide.split_at(wide.len() - 20);
    let up = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') && x >= 0.0;
    if !up {
        return format!("{x:.digits$}");
    }
    // Ties: step one unit in the last kept place away from zero.
    let unit = 10f64.powi(-i32::try_from(digits).unwrap_or(0));
    let head_v: f64 = head.parse().unwrap_or(x);
    format!("{:.digits$}", head_v + unit)
}

/// A number the way JavaScript's `String(n)` writes it for the values these panels show.
pub fn js_num(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    format!("{x}")
}

/// ASCII word character, the `\w` of a JavaScript regex.
fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Whether `hay[at..at + len]` sits on word boundaries at both ends.
pub(crate) fn bounded(hay: &[u8], at: usize, len: usize) -> bool {
    let before = at == 0 || !word(hay[at - 1]);
    let end = at + len;
    let after = end >= hay.len() || !word(hay[end]);
    before && after
}

/// `\bneedle\b` in `hay` (both ASCII lowercase).
pub(crate) fn has_word(hay: &str, needle: &str) -> bool {
    let h = hay.as_bytes();
    hay.match_indices(needle)
        .any(|(i, _)| bounded(h, i, needle.len()))
}

/// `hay.to_lowercase()` contains any of `needles`.
pub(crate) fn has_any(hay_lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| hay_lower.contains(n))
}

#[cfg(test)]
mod tests {
    use super::{js_round, to_fixed};

    #[test]
    fn rounding_matches_javascript() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(84.0, 1), "84.0");
    }
}
