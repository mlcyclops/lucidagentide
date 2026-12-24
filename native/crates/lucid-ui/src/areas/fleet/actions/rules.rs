// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pure rules behind the card actions: when a staged prompt drains (`laneDrainReady` in
//! `desktop/renderer/queue_model.ts`), the context chip (`meterBadge`, `fmtTokens`, `fmtUsd` in
//! `token_meter.ts`), the quiet and health chips and the recovery bar (`paintFrame` in
//! `fleet_grid.ts`), the drained turn's text (`maybeDrain`), the model list (`fillModelSelect`) and
//! the stage id (`stageKeyFor`, `stageSignature`, `newStageId`).

use super::super::spawn::ModelOption;
use lucid_base::number::to_fixed;
use std::fmt::Write as _;
use std::hash::{BuildHasher as _, RandomState};

/// `laneDrainReady`: an idle lane with staged prompts, no stream and no push in flight runs the next.
pub(crate) fn lane_drain_ready(s: Drain<'_>) -> bool {
    !s.streaming
        && s.queued > 0
        && !s.pushing
        && (s.status == "awaiting-input" || s.status == "done")
}

/// What [`lane_drain_ready`] reads (the TS `ctx` object).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drain<'a> {
    /// A stream is open on the lane.
    pub(crate) streaming: bool,
    /// Staged prompts.
    pub(crate) queued: usize,
    /// Engine status.
    pub(crate) status: &'a str,
    /// A Push now from this lane is in flight.
    pub(crate) pushing: bool,
}

/// What [`recovery`] reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Recover<'a> {
    /// Engine status.
    pub(crate) status: &'a str,
    /// A stream is open on the lane.
    pub(crate) streaming: bool,
    /// The lane has a last prompt.
    pub(crate) can_retry: bool,
}

/// `fmtTokens`: 1234 is "1.2k".
pub(crate) fn fmt_tokens(n: f64) -> String {
    if !n.is_finite() {
        return "not reported".to_owned();
    }
    if n < 0.0 {
        return "0".to_owned();
    }
    if n < 1000.0 {
        return format!("{}", n.round());
    }
    if n < 999_950.0 {
        return format!("{}k", to_fixed(n / 1000.0, 1));
    }
    format!("{}M", to_fixed(n / 1_000_000.0, 1))
}

/// `fmtUsd`: a charge under a cent never reads as free.
pub(crate) fn fmt_usd(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return "not reported".to_owned();
    }
    if n > 0.0 && n < 0.005 {
        return "< $0.01".to_owned();
    }
    format!("${}", to_fixed(n, 2))
}

/// The context chip: its words, palette tone, tooltip title and body. `None` (hidden) until measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsageChip {
    /// "ctx N%".
    pub(crate) text: String,
    /// Palette token: green, amber or red.
    pub(crate) tone: &'static str,
    /// Tooltip title.
    pub(crate) title: String,
    /// Tooltip body.
    pub(crate) desc: String,
}

/// `meterBadge` on the lane's measured `usage`: warn at 75%, danger at 90%.
pub(crate) fn usage_chip(used: f64, size: f64, cost: f64) -> Option<UsageChip> {
    if size <= 0.0 || !used.is_finite() || !size.is_finite() {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=100 first"
    )]
    let pct = (used / size * 100.0).round().clamp(0.0, 100.0) as u8;
    let tone = match pct {
        90.. => "red",
        75.. => "amber",
        _ => "green",
    };
    Some(UsageChip {
        text: format!("ctx {pct}%"),
        tone,
        title: format!("Context {pct}%"),
        desc: format!(
            "{} of {} tokens, {} so far. Measured by this agent, not estimated.",
            fmt_tokens(used),
            fmt_tokens(size),
            fmt_usd(cost)
        ),
    })
}

/// The "quiet" chip after 90 s of no output on a working lane: words and tooltip.
pub(crate) fn quiet_chip(
    status: &str,
    now_ms: f64,
    last_ms: f64,
    open_calls: u64,
) -> Option<(String, String)> {
    let quiet = if status == "working" {
        now_ms - last_ms
    } else {
        0.0
    };
    if quiet <= 90_000.0 {
        return None;
    }
    let m = (quiet / 60_000.0).floor();
    let secs = (quiet / 1000.0).round();
    let open = if open_calls > 0 {
        format!(
            " {open_calls} tool call{} are still out, which is why the harness is waiting rather than probing.",
            if open_calls == 1 { "" } else { "s" }
        )
    } else {
        String::new()
    };
    let text = if m >= 1.0 {
        format!("quiet {m}m")
    } else {
        format!("quiet {secs}s")
    };
    Some((
        text,
        format!(
            "Nothing has streamed for {secs}s. Long turns run to completion (no agent clock) - Cancel is yours whenever you want it.{open}"
        ),
    ))
}

/// The health chip: words and tooltip for the harness's last self-action.
pub(crate) fn health_chip(action: &str, reason: &str) -> (&'static str, String) {
    if action == "probe" {
        (
            "probed",
            format!("The harness asked this agent for a status because it went quiet: {reason}"),
        )
    } else {
        (
            "recovered",
            format!("The harness canceled and resumed this agent in place: {reason}"),
        )
    }
}

/// The recovery bar: its message and whether Retry shows. `None` hides the bar.
pub(crate) fn recovery(r: Recover<'_>) -> Option<(&'static str, bool)> {
    let Recover {
        status,
        streaming,
        can_retry,
    } = r;
    if streaming || (status != "error" && status != "stopped") {
        return None;
    }
    Some(if status == "error" {
        (
            "The agent failed. Retry re-sends the last prompt; either way its memory is carried.",
            can_retry,
        )
    } else {
        (
            "Agent stopped. Respawn revives it in place with its memory.",
            false,
        )
    })
}

/// `maybeDrain`: the drained turn's text names its images and files by count.
pub(crate) fn drained_text(text: &str, images: u64, files: u64) -> String {
    let plural = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let extras: Vec<String> = [(images, "image"), (files, "file")]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| plural(n, w))
        .collect();
    if extras.is_empty() {
        text.to_owned()
    } else {
        format!("{text} [{}]", extras.join(", "))
    }
}

/// `fillModelSelect`: the lane's current model stays an option even when the list lacks it. Each is its
/// value and its label.
pub(crate) fn model_options<'a>(
    current: &'a str,
    opts: &'a [ModelOption],
) -> Vec<(&'a str, &'a str)> {
    let missing = !current.is_empty() && !opts.iter().any(|o| o.value == current);
    missing
        .then_some((current, current))
        .into_iter()
        .chain(opts.iter().map(|o| (o.value.as_str(), o.label.as_str())))
        .collect()
}

/// A stage id and the draft it was minted for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageKey {
    /// 32 hex chars.
    pub(crate) id: String,
    /// The draft's signature.
    pub(crate) sig: String,
}

/// `newStageId`: 16 random bytes as hex.
pub(crate) fn new_stage_id() -> String {
    let mut s = String::with_capacity(32);
    for _ in 0..2 {
        let _ = write!(s, "{:016x}", RandomState::new().hash_one(0_u8));
    }
    s
}

/// `stageKeyFor`: the same draft again reuses its id, so the engine stages it once.
pub(crate) fn stage_key_for(
    prev: Option<StageKey>,
    sig: String,
    mint: impl FnOnce() -> String,
) -> StageKey {
    match prev {
        Some(p) if p.sig == sig => p,
        _ => StageKey { id: mint(), sig },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lane_drain_ready((streaming, queued, status, pushing): (bool, usize, &str, bool)) -> bool {
        super::lane_drain_ready(Drain {
            streaming,
            queued,
            status,
            pushing,
        })
    }

    fn recovery(
        (status, streaming, can_retry): (&str, bool, bool),
    ) -> Option<(&'static str, bool)> {
        super::recovery(Recover {
            status,
            streaming,
            can_retry,
        })
    }

    #[test]
    fn drain_ready_like_queue_model_test() {
        assert!(lane_drain_ready((false, 1, "done", false)));
        assert!(lane_drain_ready((false, 1, "awaiting-input", false)));
        assert!(!lane_drain_ready((false, 1, "done", true)));
        assert!(!lane_drain_ready((false, 1, "working", false)));
        assert!(!lane_drain_ready((false, 1, "needs-approval", false)));
        assert!(!lane_drain_ready((true, 1, "done", false)));
        assert!(!lane_drain_ready((false, 0, "done", false)));
    }

    #[test]
    fn tokens_and_usd_like_token_meter() {
        assert_eq!(fmt_tokens(999.0), "999");
        assert_eq!(fmt_tokens(1234.0), "1.2k");
        assert_eq!(fmt_tokens(999_999.0), "1.0M");
        // An exact tie goes up, as in the TS test (`fmtTokens(1_250_000)`).
        assert_eq!(fmt_tokens(1_250_000.0), "1.3M");
        assert_eq!(fmt_tokens(-3.0), "0");
        assert_eq!(fmt_usd(0.001), "< $0.01");
        assert_eq!(fmt_usd(0.0), "$0.00");
        assert_eq!(fmt_usd(1.5), "$1.50");
    }

    #[test]
    fn usage_tones() {
        assert_eq!(usage_chip(10.0, 0.0, 0.0), None);
        let c = usage_chip(150_000.0, 200_000.0, 0.42).expect("chip");
        assert_eq!((c.text.as_str(), c.tone), ("ctx 75%", "amber"));
        assert_eq!(
            c.desc,
            "150.0k of 200.0k tokens, $0.42 so far. Measured by this agent, not estimated."
        );
        assert_eq!(usage_chip(9.0, 10.0, 0.0).expect("chip").tone, "red");
        assert_eq!(usage_chip(1.0, 10.0, 0.0).expect("chip").tone, "green");
    }

    #[test]
    fn quiet_after_ninety_seconds() {
        assert_eq!(quiet_chip("working", 90_000.0, 0.0, 0), None);
        assert_eq!(quiet_chip("done", 500_000.0, 0.0, 0), None);
        let (t, tip) = quiet_chip("working", 185_000.0, 0.0, 1).expect("quiet");
        assert_eq!(t, "quiet 3m");
        assert!(tip.starts_with("Nothing has streamed for 185s."));
        assert!(tip.ends_with(
            "1 tool call are still out, which is why the harness is waiting rather than probing."
        ));
    }

    #[test]
    fn recovery_bar() {
        assert_eq!(recovery(("working", false, true)), None);
        assert_eq!(recovery(("error", true, true)), None);
        assert!(recovery(("error", false, true)).expect("bar").1);
        assert!(!recovery(("error", false, false)).expect("bar").1);
        assert!(!recovery(("stopped", false, true)).expect("bar").1);
    }

    #[test]
    fn drained_counts() {
        assert_eq!(drained_text("go", 0, 0), "go");
        assert_eq!(drained_text("go", 2, 1), "go [2 images, 1 file]");
        assert_eq!(drained_text("go", 0, 3), "go [3 files]");
    }

    #[test]
    fn model_keeps_current() {
        let opts = [("a", "A"), ("b", "B")].map(|(value, label)| ModelOption {
            value: value.to_owned(),
            label: label.to_owned(),
        });
        assert_eq!(model_options("b", &opts), [("a", "A"), ("b", "B")]);
        assert_eq!(
            model_options("z", &opts),
            [("z", "z"), ("a", "A"), ("b", "B")]
        );
        assert_eq!(model_options("", &opts), [("a", "A"), ("b", "B")]);
    }

    #[test]
    fn stage_key_reuse() {
        let id = new_stage_id();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        let k = stage_key_for(None, "s".into(), || "one".into());
        let same = stage_key_for(Some(k.clone()), "s".into(), || "two".into());
        assert_eq!(same.id, "one");
        assert_eq!(
            stage_key_for(Some(k), "t".into(), || "two".into()).id,
            "two"
        );
    }
}
