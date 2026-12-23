// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a probe proved (`creator_studio.ts` `probeLineHtml`, `app.ts` `runCreatorProbe`). The words
//! of each answer are the engine's; this side adds the state's name and the answer's age.

use egui::{Label, RichText, Ui};
use lucid_api::creator::ProbeResultView;

use crate::areas::AreaCtx;

const NOT_PROBED: &str = "Not probed yet. Probe to find out what this install can actually do.";

/// `PROBE_LABEL`; an unknown state is shown as sent.
fn state_label(state: &str) -> &str {
    match state {
        "ready" => "proven",
        "unauthorized" => "credential refused",
        "unreachable" => "no answer",
        "not-installed" => "not on disk",
        "no-capabilities" => "nothing proven",
        "skipped" => "not probed",
        other => other,
    }
}

/// `fmtAgo`: how long before `now` (both epoch ms) the answer arrived.
pub(super) fn ago(at: f64, now: f64) -> String {
    let ms = now - at;
    if !at.is_finite() || at <= 0.0 {
        return "never".into();
    }
    if ms < 1000.0 {
        return "just now".into();
    }
    let seconds = (ms / 1000.0).round();
    if seconds < 60.0 {
        return format!("{seconds}s ago");
    }
    let minutes = (seconds / 60.0).round();
    if minutes < 60.0 {
        format!("{minutes}m ago")
    } else {
        format!("{}h ago", (minutes / 60.0).round())
    }
}

/// The probe line of one provider row.
pub(super) fn line(ui: &mut Ui, ctx: &AreaCtx<'_>, probe: Option<&ProbeResultView>, now: f64) {
    let Some(probe) = probe else {
        ui.add(Label::new(RichText::new(NOT_PROBED).small().weak()).wrap());
        return;
    };
    let token = match probe.state.as_str() {
        "ready" => "green-txt",
        "unauthorized" => "red-txt",
        "skipped" => "txt-3",
        _ => "amber-txt",
    };
    let tone = ctx
        .palette()
        .color(token)
        .unwrap_or_else(|| ui.visuals().text_color());
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(state_label(&probe.state))
                .strong()
                .color(tone),
        );
        let mut age = ago(probe.at, now);
        if probe.latency_ms != 0.0 {
            age = format!("{age} \u{b7} {}ms", probe.latency_ms);
        }
        ui.label(RichText::new(age).weak());
    });
    ui.add(Label::new(RichText::new(&probe.detail).small()).wrap());
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ages_read_as_fmt_ago() {
        let now = 10_000_000.0;
        for (back, want) in [
            (0.0, "just now"),
            (999.0, "just now"),
            (1_000.0, "1s ago"),
            (59_400.0, "59s ago"),
            (59_500.0, "1m ago"),
            (3_569_000.0, "59m ago"),
            (3_600_000.0, "1h ago"),
            (5_400_000.0, "2h ago"),
        ] {
            assert_eq!(ago(now - back, now), want, "{back}");
        }
        assert_eq!(ago(0.0, now), "never");
    }
}
