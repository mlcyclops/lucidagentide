// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A lane's progress as the card shows it: the `progress` and `waiting` fields of `LaneView`, and the pure half of
//! `paintProgress` and `paintRing` (`desktop/renderer/fleet_grid.ts`) with `progressLine`, `agedProgress`
//! (`desktop/turn_progress.ts`) and `ringView` (`status_prefs.ts`).
//!
//! The settings behind them (`statusDetail`, `statusEta`, `statusRing`) are not ported yet, so their defaults
//! hold: quiet detail, no estimate, ring on. With the estimate off every surface reads the no-history shape
//! (`withoutEstimate`), so no percent or time left is ever shown.

use serde_json::Value as Json;

use super::transcript::human_ms;

/// `STREAMING_MS`: a signal younger than this is "just now".
const STREAMING_MS: u64 = 5_000;
/// The wait pill's tooltip.
const WAIT_TIP: &str =
    "Another worker's running turn is editing this file; the write goes through when it ends.";
/// The button the ring's tooltip names.
const RESTART: &str = "Restart this agent";

/// The "Show status detail" setting (`statusDetail`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Detail {
    /// The quiet default: only what the user must know.
    Quiet,
    /// The whole strip.
    Full,
}

/// The engine's progress sample for a lane (`ProgressView`), the fields the card reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    /// Turn run time, ms.
    pub(crate) elapsed_ms: u64,
    /// Ms since the last streamed event.
    pub(crate) last_signal_ms: u64,
    /// Calls settled plus calls open.
    pub(crate) steps: u64,
    /// `liveness.state`.
    pub(crate) state: String,
    /// `liveness.label`.
    pub(crate) label: String,
    /// `liveness.detail`.
    pub(crate) detail: String,
    /// `liveness.flatMs` is set: an open call with no activity yet.
    pub(crate) flat: bool,
    /// `liveness.canStopCall`.
    pub(crate) can_stop_call: bool,
}

/// A write waiting for another worker's file (`WaitView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wait {
    /// The other worker's name.
    pub(crate) on: String,
    /// The file.
    pub(crate) file: String,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a ms count; `as` saturates and maps NaN to 0"
)]
fn ms(v: &Json, k: &str) -> u64 {
    v.get(k).and_then(Json::as_f64).unwrap_or(0.0).max(0.0) as u64
}

fn s(v: &Json, k: &str) -> String {
    v.get(k).and_then(Json::as_str).unwrap_or("").to_owned()
}

/// Reads `LaneView.progress`.
pub(crate) fn parse_progress(lane: &Json) -> Option<Progress> {
    let p = lane.get("progress")?;
    let l = p.get("liveness")?;
    let len = |k: &str| p.get(k).and_then(Json::as_array).map_or(0, Vec::len);
    Some(Progress {
        elapsed_ms: ms(p, "elapsedMs"),
        last_signal_ms: ms(p, "lastSignalMs"),
        steps: ms(p, "stepsDone") + u64::try_from(len("stepsOpen")).unwrap_or(0),
        state: s(l, "state"),
        label: s(l, "label"),
        detail: s(l, "detail"),
        flat: l.get("flatMs").and_then(Json::as_f64).is_some(),
        can_stop_call: l.get("canStopCall").and_then(Json::as_bool) == Some(true),
    })
}

/// Reads `LaneView.waiting`.
pub(crate) fn parse_wait(lane: &Json) -> Option<Wait> {
    let w = lane.get("waiting")?;
    Some(Wait {
        on: s(w.get("on")?, "name"),
        file: s(w, "file"),
    })
}

impl Progress {
    fn running(&self) -> bool {
        self.state != "idle" && self.state != "dead"
    }

    /// `agedProgress`: the sample aged by `age_ms` of local time so the words keep moving between polls; a
    /// settled or dead worker is returned as is (its clock stopped).
    pub(crate) fn aged(&self, age_ms: u64) -> Self {
        let mut p = self.clone();
        if p.running() {
            p.elapsed_ms += age_ms;
            p.last_signal_ms += age_ms;
        }
        p
    }

    /// `progressLine` with the estimate off: "42 s \u{b7} step 4".
    pub(crate) fn line(&self) -> String {
        let t = human_ms(self.elapsed_ms);
        if self.steps > 0 {
            format!("{t} \u{b7} step {}", self.steps)
        } else {
            t
        }
    }
}

/// What the strip shows (`paintProgress`), decided without drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Strip {
    /// The progress line; empty while waiting.
    pub(crate) est: String,
    /// The bar runs indeterminate (full detail only: no percent exists with the estimate off).
    pub(crate) indeterminate: bool,
    /// The pill, when shown: its state word, text and tooltip.
    pub(crate) pill: Option<(String, String, String)>,
    /// "signal just now" / "last signal 12 s ago", or empty.
    pub(crate) signal: String,
    /// "Restart this agent" shows (shown disabled here; respawn is a card action).
    pub(crate) restart: bool,
    /// "Stop command" shows.
    pub(crate) stop_call: bool,
    /// "Waiting for X to finish with F".
    pub(crate) wait: Option<String>,
}

/// `paintProgress`: `None` when the strip is hidden. `detail` is the "Full detail" setting.
pub(crate) fn strip(p: Option<&Progress>, w: Option<&Wait>, detail: Detail) -> Option<Strip> {
    let full = detail == Detail::Full;
    let urgent = p.is_some_and(|p| p.state == "dead" || p.state == "stuck");
    let flat = !urgent && p.is_some_and(|p| p.flat);
    if (p.is_none() && w.is_none()) || (!full && !urgent && !flat && w.is_none()) {
        return None;
    }
    let wait = w.map(|w| format!("Waiting for {} to finish with {}", w.on, w.file));
    let Some(p) = p else {
        return Some(Strip {
            est: String::new(),
            indeterminate: false,
            pill: full.then(|| ("waiting".into(), "waiting for a file".into(), String::new())),
            signal: String::new(),
            restart: false,
            stop_call: false,
            wait,
        });
    };
    let running = p.running();
    let pill_shown = full || urgent || flat;
    let pill = pill_shown.then(|| {
        if w.is_some() {
            (
                "waiting".into(),
                "waiting for a file".into(),
                WAIT_TIP.into(),
            )
        } else if flat {
            ("flat".into(), p.label.clone(), p.detail.clone())
        } else {
            (p.state.clone(), p.label.clone(), p.detail.clone())
        }
    });
    // `.lane-progress.quiet` hides the bar, the progress line and the signal (styles.css `.quiet`).
    let signal = if full && running && w.is_none() {
        if p.last_signal_ms < STREAMING_MS {
            "signal just now".into()
        } else {
            format!("last signal {} ago", human_ms(p.last_signal_ms))
        }
    } else {
        String::new()
    };
    Some(Strip {
        est: if full && w.is_none() {
            p.line()
        } else {
            String::new()
        },
        indeterminate: full && running && w.is_none(),
        pill,
        signal,
        restart: urgent,
        stop_call: p.state == "stuck" && p.can_stop_call,
        wait,
    })
}

/// `ringView` with the estimate off: red for a gone process or a likely-stuck call, else an empty running ring.
/// `None` while idle (the ring hides).
pub(crate) fn ring(p: Option<&Progress>) -> Option<(bool, String)> {
    let p = p.filter(|p| p.state != "idle")?;
    let steps = if p.steps > 0 {
        format!(", step {}", p.steps)
    } else {
        String::new()
    };
    let sofar = format!("{} so far{steps}.", human_ms(p.elapsed_ms));
    Some(match p.state.as_str() {
        "dead" => {
            let ran = if p.elapsed_ms > 0 {
                format!(" {sofar}")
            } else {
                String::new()
            };
            (
                true,
                format!(
                    "Progress: stopped|The agent process exited. Use {RESTART} below; the conversation is kept.{ran}"
                ),
            )
        }
        "stuck" => (
            true,
            format!(
                "Progress: likely stuck|The running tool call is {}. Use Stop command or {RESTART} below; LUCID will not stop it on its own. {sofar}",
                p.label
            ),
        ),
        _ => (
            false,
            format!(
                "Progress|Working. This machine has not finished enough turns yet to show how far along a turn is; the ring fills in once it has. {sofar}"
            ),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(state: &str) -> Progress {
        Progress {
            elapsed_ms: 42_000,
            last_signal_ms: 12_000,
            steps: 4,
            state: state.into(),
            label: format!("{state} label"),
            detail: "d".into(),
            ..Progress::default()
        }
    }

    #[test]
    fn quiet_strip_hides_unless_urgent_flat_or_waiting() {
        assert!(strip(Some(&p("working")), None, Detail::Quiet).is_none());
        assert!(strip(None, None, Detail::Full).is_none());
        let dead = strip(Some(&p("dead")), None, Detail::Quiet).expect("shown");
        assert!(dead.restart && dead.signal.is_empty());
        assert_eq!(dead.pill.as_ref().map(|x| x.0.as_str()), Some("dead"));
        let mut f = p("working");
        f.flat = true;
        let flat = strip(Some(&f), None, Detail::Quiet).expect("shown");
        assert_eq!(flat.pill.map(|x| x.0), Some("flat".into()));
        assert!(
            flat.signal.is_empty() && flat.est.is_empty(),
            "quiet hides them"
        );
        let w = Wait {
            on: "docs".into(),
            file: "a.ts".into(),
        };
        let waiting = strip(Some(&p("working")), Some(&w), Detail::Quiet).expect("shown");
        assert_eq!(
            waiting.wait.as_deref(),
            Some("Waiting for docs to finish with a.ts")
        );
        assert!(waiting.pill.is_none() && waiting.est.is_empty());
        let mut stuck = p("stuck");
        stuck.can_stop_call = true;
        assert!(
            strip(Some(&stuck), None, Detail::Quiet)
                .expect("shown")
                .stop_call
        );
    }

    #[test]
    fn full_detail_shows_everything() {
        let s = strip(Some(&p("working")), None, Detail::Full).expect("shown");
        assert!(s.indeterminate);
        assert_eq!(s.signal, "last signal 12 s ago");
        assert_eq!(s.est, "42 s \u{b7} step 4");
        assert_eq!(s.pill.map(|x| x.1), Some("working label".into()));
    }

    #[test]
    fn ring_tones() {
        assert!(ring(Some(&p("idle"))).is_none());
        assert!(ring(None).is_none());
        assert!(ring(Some(&p("dead"))).expect("ring").0);
        let (red, tip) = ring(Some(&p("working"))).expect("ring");
        assert!(!red && tip.ends_with("42 s so far, step 4."));
        assert_eq!(p("working").aged(3000).elapsed_ms, 45_000);
        assert_eq!(p("dead").aged(3000).elapsed_ms, 42_000);
    }

    #[test]
    fn parses_wire() {
        let v: Json = serde_json::from_str(r#"{"progress":{"elapsedMs":5000,"lastSignalMs":1,"stepsDone":2,"stepsOpen":[{}],"liveness":{"state":"working","label":"waiting on bash","detail":"x","flatMs":90000}},"waiting":{"on":{"name":"docs"},"file":"a.ts"}}"#).expect("json");
        let p = parse_progress(&v).expect("p");
        assert_eq!((p.steps, p.flat), (3, true));
        assert_eq!(parse_wait(&v).map(|w| w.on), Some("docs".into()));
    }
}
