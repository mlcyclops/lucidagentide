// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header HUD's words and tones (`paintHeadroom` in `desktop/renderer/fleet_grid.ts`): two
//! live percents and, while one is over the line, how long it has held there.

use super::wire::Resources;

/// Bar color, the CSS custom property it maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// `--green`: under the line.
    Green,
    /// `--amber`: at or over the line, not yet sustained.
    Amber,
    /// `--red`: held over the line for the sustain window.
    Red,
}

impl Tone {
    /// The palette token.
    pub(crate) fn token(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Amber => "amber",
            Self::Red => "red",
        }
    }
}

/// The "held for" chip of a meter over the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hot {
    /// `12s/30s`.
    pub(crate) text: String,
    /// Held for the whole sustain window: the refusal.
    pub(crate) over: bool,
    /// Tooltip.
    pub(crate) tip: String,
}

/// One meter (CPU or MEM).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Meter {
    /// `CPU` or `MEM`.
    pub(crate) label: &'static str,
    /// Percent 0..=100; `None` shows `--` and an empty bar.
    pub(crate) pct: Option<u8>,
    /// Fill color.
    pub(crate) tone: Tone,
    /// Present when the value is at or over the line.
    pub(crate) hot: Option<Hot>,
}

/// JavaScript `Math.round`: halves round up.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// A number as JavaScript prints it in a template (`90`, `90.5`).
pub(crate) fn js_num(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{x:.0}")
    } else {
        format!("{x}")
    }
}

/// The sustain window in whole seconds, at least 1.
fn sustain_s(r: &Resources) -> f64 {
    js_round(r.sustain_ms / 1000.0).max(1.0)
}

fn meter(r: &Resources, label: &'static str, v: Option<f64>, held: f64) -> Meter {
    let Some(v) = v else {
        return Meter {
            label,
            pct: None,
            tone: Tone::Green,
            hot: None,
        };
    };
    let line = r.pressure_pct;
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=100 and whole first"
    )]
    let p = js_round(v).clamp(0.0, 100.0) as u8;
    // PORT-QUIRK: `over` reads only the held time, so a sustain window of 0 ms paints every
    // known meter red even under the line (held 0 >= 0). Kept as the TS does.
    let over = held >= r.sustain_ms;
    let tone = if over {
        Tone::Red
    } else if f64::from(p) >= line {
        Tone::Amber
    } else {
        Tone::Green
    };
    let held_s = js_num(js_round(held / 1000.0));
    let sus = js_num(sustain_s(r));
    let hot = (f64::from(p) >= line).then(|| Hot {
        text: format!("{held_s}s/{sus}s"),
        over,
        tip: format!(
            "{label} has held {}%+ for {held_s}s. New agents are refused at {sus}s.",
            js_num(line)
        ),
    });
    Meter {
        label,
        pct: Some(p),
        tone,
        hot,
    }
}

/// The CPU and MEM meters.
pub(crate) fn meters(r: &Resources) -> [Meter; 2] {
    [
        meter(r, "CPU", r.cpu_pct, r.cpu_hot_ms),
        meter(r, "MEM", r.mem_pct, r.mem_hot_ms),
    ]
}

/// The agent count chip and its tooltip.
pub(crate) fn lanes_chip(r: &Resources, count: usize) -> (String, String) {
    let s = if count == 1 { "" } else { "s" };
    (
        format!("{count} agent{s}"),
        format!(
            "Agents running|There is no cap: a new agent is refused only while CPU or memory stays at or above {}% for {}s straight, so a burst never blocks you.",
            js_num(r.pressure_pct),
            js_num(sustain_s(r))
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(cpu: Option<f64>, cpu_hot: f64) -> Resources {
        Resources {
            cpu_pct: cpu,
            mem_pct: Some(40.5),
            pressure_pct: 90.0,
            sustain_ms: 30_000.0,
            cpu_hot_ms: cpu_hot,
            mem_hot_ms: 0.0,
        }
    }

    #[test]
    fn burst_is_amber_with_held_time() {
        let [cpu, mem] = meters(&res(Some(93.4), 12_400.0));
        assert_eq!((cpu.pct, cpu.tone), (Some(93), Tone::Amber));
        let hot = cpu.hot.expect("hot");
        assert_eq!(hot.text, "12s/30s");
        assert!(!hot.over);
        assert_eq!(
            hot.tip,
            "CPU has held 90%+ for 12s. New agents are refused at 30s."
        );
        assert_eq!((mem.pct, mem.tone, mem.hot), (Some(41), Tone::Green, None));
    }

    #[test]
    fn sustained_is_red_and_unknown_is_blank() {
        let [cpu, _] = meters(&res(Some(150.0), 31_000.0));
        assert_eq!((cpu.pct, cpu.tone), (Some(100), Tone::Red));
        assert_eq!(cpu.hot.expect("hot").text, "31s/30s");
        let [cpu, _] = meters(&res(None, 0.0));
        assert_eq!((cpu.pct, cpu.hot), (None, None));
    }

    #[test]
    fn zero_sustain_quirk_paints_red() {
        let mut r = res(Some(10.0), 0.0);
        r.sustain_ms = 0.0;
        assert_eq!(meters(&r)[0].tone, Tone::Red);
    }

    #[test]
    fn agent_count_words() {
        let r = res(None, 0.0);
        assert_eq!(lanes_chip(&r, 1).0, "1 agent");
        assert_eq!(lanes_chip(&r, 0).0, "0 agents");
        assert!(
            lanes_chip(&r, 2)
                .1
                .contains("at or above 90% for 30s straight")
        );
    }
}
