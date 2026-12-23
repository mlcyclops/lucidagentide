// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tool-result window, sized to the chat model (port of `desktop/result_window.ts`, ADR-0579,
//! and its writer `desktop/result_window_overlay.ts`).
//!
//! One tool result may take one sixteenth of the context window: at about 4 bytes per token that is
//! `tokens / 4` bytes. From 204,800 tokens up the rule reaches omp's own 50 KB default and LUCID
//! writes nothing. Only a model served by a Local Provider has a window this module trusts.

use std::io;
use std::path::Path;

use serde_json::Value;

use crate::local_providers::LocalProviderDef;

/// What the user chose: size the window to the model, leave omp's default, or a fixed size in KB.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum ResultWindowSetting {
    /// Size the window to the model.
    #[default]
    Auto,
    /// Leave omp's default.
    Omp,
    /// A fixed threshold in KB.
    Kb(f64),
}

/// The fixed thresholds the Settings control offers, in KB.
pub const RESULT_WINDOW_FIXED_KB: [f64; 5] = [2.0, 4.0, 8.0, 16.0, 32.0];
/// omp's own `tools.artifactSpillThreshold` default, in KB. At or above it there is no overlay.
pub const OMP_DEFAULT_THRESHOLD_KB: f64 = 50.0;
/// The smallest window LUCID sets; below it a result's head and tail stop being useful.
pub const MIN_THRESHOLD_KB: f64 = 2.0;
/// The context window omp is told for a local model that declares none.
pub const DEFAULT_LOCAL_CONTEXT_TOKENS: f64 = 8192.0;

/// The omp spill settings LUCID writes. Sizes in KB, as omp's settings take them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct ResultWindow {
    /// `tools.artifactSpillThreshold`.
    pub threshold_kb: f64,
    /// `tools.artifactHeadBytes`.
    pub head_kb: f64,
    /// `tools.artifactTailBytes`.
    pub tail_kb: f64,
    /// `tools.artifactTailLines`.
    pub tail_lines: f64,
}

/// A stored or posted value as a setting; anything unrecognized is [`ResultWindowSetting::Auto`].
pub fn parse_result_window_setting(v: &Value) -> ResultWindowSetting {
    if v.as_str() == Some("omp") {
        return ResultWindowSetting::Omp;
    }
    match v.as_f64() {
        Some(kb) if (1.0..=OMP_DEFAULT_THRESHOLD_KB).contains(&kb) => ResultWindowSetting::Kb(kb),
        _ => ResultWindowSetting::Auto,
    }
}

/// JS `Math.round`: halves go up.
fn round(n: f64) -> f64 {
    let floor = n.floor();
    if n - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// The spill threshold in KB for a window of `tokens`, in half-KB steps, never under
/// [`MIN_THRESHOLD_KB`] and never over omp's default.
pub fn threshold_kb_for_context(tokens: f64) -> f64 {
    if !tokens.is_finite() || tokens <= 0.0 {
        return MIN_THRESHOLD_KB;
    }
    let kb = (tokens / 4.0 / 1024.0 * 2.0).floor() / 2.0;
    kb.clamp(MIN_THRESHOLD_KB, OMP_DEFAULT_THRESHOLD_KB)
}

/// Head, tail and line budget for a threshold, in omp's own proportions (20 KB head, 20 KB tail and
/// 500 tail lines at the 50 KB default).
pub fn window_for_threshold(threshold_kb: f64) -> ResultWindow {
    let share = round(threshold_kb * 0.4 * 10.0) / 10.0;
    ResultWindow {
        threshold_kb,
        head_kb: share,
        tail_kb: share,
        tail_lines: round(500.0 * share / 20.0).max(25.0),
    }
}

/// The window to write, or None to leave omp's default. `context_tokens` is the chat model's context
/// window when LUCID knows it.
pub fn resolve_result_window(
    setting: ResultWindowSetting,
    context_tokens: Option<f64>,
) -> Option<ResultWindow> {
    let kb = match setting {
        ResultWindowSetting::Omp => return None,
        ResultWindowSetting::Kb(kb) => kb,
        ResultWindowSetting::Auto => threshold_kb_for_context(context_tokens?),
    };
    (kb < OMP_DEFAULT_THRESHOLD_KB).then(|| window_for_threshold(kb))
}

/// The context window of `chat_model` (`provider/model`) when an enabled Local Provider serves it,
/// else None. A model with no declared window gets the default omp is given for it.
pub fn chat_model_context_window(chat_model: &str, providers: &[LocalProviderDef]) -> Option<f64> {
    let (provider, model) = chat_model.split_once('/').filter(|(p, _)| !p.is_empty())?;
    providers
        .iter()
        .filter(|p| p.enabled && p.omp_provider == provider)
        .find_map(|p| p.models.iter().find(|m| m.id == model))
        .map(|m| {
            m.context_window
                .filter(|w| *w > 0.0)
                .unwrap_or(DEFAULT_LOCAL_CONTEXT_TOKENS)
        })
}

/// The omp `--config` overlay body. With no window it is an empty map, so a window written by an
/// earlier spawn never lingers.
pub fn result_window_overlay_yaml(win: Option<&ResultWindow>) -> String {
    let head = "# Written by LUCID at every omp spawn (P-CTX.2b). Do not edit: the chat model and Settings decide it.\n";
    match win {
        None => format!("{head}{{}}\n"),
        Some(w) => format!(
            "{head}tools:\n  artifactSpillThreshold: {}\n  artifactHeadBytes: {}\n  artifactTailBytes: {}\n  artifactTailLines: {}\n",
            w.threshold_kb, w.head_kb, w.tail_kb, w.tail_lines
        ),
    }
}

/// Write the overlay through one descriptor (`result_window_overlay.ts`).
///
/// # Errors
/// Any I/O error; the caller must then refuse the spawn.
pub fn write_result_window_overlay(path: &Path, win: Option<&ResultWindow>) -> io::Result<()> {
    std::fs::write(path, result_window_overlay_yaml(win))
}

/// `toFixed(1)`: an exact tie (`x.25`, `x.75`) goes up, where `{:.1}` would round to even.
fn fixed1(n: f64) -> String {
    let quarters = n * 4.0;
    let tie = quarters.fract() == 0.0 && (quarters / 2.0).fract() != 0.0;
    format!("{:.1}", if tie { n + 0.01 } else { n })
}

/// A byte count for a person: `812 B`, `3.7 KB`, `2.1 MB`.
pub fn human_bytes(n: f64) -> String {
    const KB: f64 = 1024.0;
    if !n.is_finite() || n < 0.0 {
        "0 B".to_owned()
    } else if n < KB {
        format!("{} B", round(n))
    } else if n < KB * KB {
        format!("{} KB", fixed1(n / KB))
    } else {
        format!("{} MB", fixed1(n / (KB * KB)))
    }
}

/// How much of one tool result the model was shown, and where the rest is.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "a plain value, as the TS object")]
pub struct ResultSpill {
    /// Size of the whole result.
    pub stored_bytes: f64,
    /// Size of the head and tail view the model received.
    pub shown_bytes: f64,
    /// omp's session artifact id holding the whole result, when it was saved.
    pub artifact_id: Option<String>,
}

/// omp's spill metadata on a settled tool call's `rawOutput` (`details.meta.truncation`). None when
/// the result was not cut or the two sizes are not sane.
pub fn spill_from_raw_output(raw_output: &Value) -> Option<ResultSpill> {
    let t = raw_output.get("details")?.get("meta")?.get("truncation")?;
    let stored = t.get("totalBytes")?.as_f64()?;
    let shown = t.get("outputBytes")?.as_f64()?;
    if !stored.is_finite() || !shown.is_finite() || stored <= 0.0 || shown < 0.0 || shown > stored {
        return None;
    }
    let artifact_id = t
        .get("artifactId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned);
    Some(ResultSpill {
        stored_bytes: stored,
        shown_bytes: shown,
        artifact_id,
    })
}
