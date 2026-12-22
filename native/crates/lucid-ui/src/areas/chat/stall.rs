// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Provider-silence wording (`stall_notice.ts`): the HUD phase while the provider is quiet, the pending-work
//! summary, the once-per-turn toast, and the phase a turn snapshot may show. Pure; times are JS-style ms.

/// One pending call as carried on the `slow` event.
#[derive(Clone, Debug, PartialEq)]
pub struct SlowPending {
    /// "subagent explore: map callers", "bash: cargo build", ...
    pub label: String,
    /// How long it has been running.
    pub elapsed_ms: f64,
}

/// The HUD phase while a fresh send waits for the agent session to exist.
pub const STARTING_AGENT_PHASE: &str = "Starting the agent\u{2026}";

/// The fields of a turn snapshot the phase label reads.
#[derive(Clone, Copy, Debug)]
pub struct SnapshotView<'a> {
    /// The turn is still running.
    pub running: bool,
    /// The agent session, once it exists.
    pub session_id: Option<&'a str>,
    /// When the turn started (epoch ms).
    pub started_at: f64,
    /// Open tool calls and subagent tasks.
    pub pending: &'a [SlowPending],
}

/// How the chat stream that carried a snapshot attached to its turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum StreamJoin {
    /// The stream opened for a fresh send.
    Fresh,
    /// The stream re-joined the turn (adopted on open, or re-attached after a drop).
    Rejoined,
}

/// The HUD phase for a turn snapshot: only a re-joined stream says "Reconnected"; a fresh send keeps
/// `current`, or names the agent start while no session exists.
#[must_use]
pub fn snapshot_phase_label(
    snapshot: &SnapshotView<'_>,
    join: StreamJoin,
    current: &str,
    now: f64,
) -> String {
    if !snapshot.pending.is_empty() {
        return slow_phase_label(now - snapshot.started_at, snapshot.pending);
    }
    if !snapshot.running {
        return "Finishing reply".to_owned();
    }
    if join == StreamJoin::Rejoined {
        return "Reconnected".to_owned();
    }
    // Quirk kept: an empty session id is falsy in JS and reads as "no session yet".
    match snapshot.session_id {
        Some(s) if !s.is_empty() => current.to_owned(),
        _ => STARTING_AGENT_PHASE.to_owned(),
    }
}

/// Whole minutes, never below 1.
fn minutes(waited_ms: f64) -> f64 {
    (waited_ms / 60_000.0).floor().max(1.0)
}

/// The HUD phase while the provider is silent; with pending work, the count makes the quiet legible.
#[must_use]
pub fn slow_phase_label(waited_ms: f64, pending: &[SlowPending]) -> String {
    let m = minutes(waited_ms);
    match pending.len() {
        0 => format!("Still waiting on the provider \u{b7} silent for {m} min"),
        n => format!(
            "Working \u{b7} waiting on {n} task{} \u{b7} quiet for {m} min",
            if n == 1 { "" } else { "s" }
        ),
    }
}

/// "Waiting on: a (12m) · b (3m) · +2 more"; `None` when nothing is tracked. Shows the first `show`.
#[must_use]
pub fn pending_summary_line(pending: &[SlowPending], show: usize) -> Option<String> {
    if pending.is_empty() {
        return None;
    }
    let mins = |ms: f64| {
        let m = (ms / 60_000.0).floor();
        if m >= 1.0 {
            format!("{m}m")
        } else {
            "<1m".to_owned()
        }
    };
    let head = pending
        .iter()
        .take(show)
        .map(|p| format!("{} ({})", p.label, mins(p.elapsed_ms)))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let rest = pending.len().saturating_sub(show);
    let more = if rest > 0 {
        format!(" \u{b7} +{rest} more")
    } else {
        String::new()
    };
    Some(format!("Waiting on: {head}{more}"))
}

/// The toast's title and description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastCopy {
    /// The toast title.
    pub title: &'static str,
    /// The toast body; may hold a second line with the pending summary.
    pub desc: String,
}

/// The once-per-turn toast explaining why the wait happens and the one way out (Stop).
#[must_use]
pub fn slow_toast_copy(waited_ms: f64, pending: &[SlowPending]) -> ToastCopy {
    let m = minutes(waited_ms);
    let busy = !pending.is_empty();
    let tail = pending_summary_line(pending, 3).map_or_else(String::new, |t| format!("\n{t}"));
    let why = if busy {
        "The turn is waiting on running tasks and will take as long as the work needs - it is not stuck."
    } else {
        "Models can be overloaded at peak times; the turn waits as long as it takes so you never lose your place in the queue."
    };
    ToastCopy {
        title: if busy {
            "Long-running work in progress"
        } else {
            "The provider is slow to respond"
        },
        desc: format!("Nothing received for {m} min. {why} Stop cancels it.{tail}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value as Json;

    fn pending() -> Vec<SlowPending> {
        vec![
            SlowPending {
                label: "subagent explore: map callers".into(),
                elapsed_ms: 12.0 * 60_000.0,
            },
            SlowPending {
                label: "bash: cargo build".into(),
                elapsed_ms: 3.0 * 60_000.0,
            },
        ]
    }

    #[test]
    fn slow_phase_minutes() {
        assert_eq!(
            slow_phase_label(120_000.0, &[]),
            "Still waiting on the provider \u{b7} silent for 2 min"
        );
        assert!(slow_phase_label(45_000.0, &[]).contains("1 min"));
        assert_eq!(
            slow_phase_label(240_000.0, &pending()),
            "Working \u{b7} waiting on 2 tasks \u{b7} quiet for 4 min"
        );
        assert!(slow_phase_label(120_000.0, &pending()[..1]).contains("1 task \u{b7}"));
    }

    #[test]
    fn snapshot_phase() {
        const T0: f64 = 1_000_000.0;
        let p = pending();
        let running = SnapshotView {
            running: true,
            session_id: Some("s1"),
            started_at: T0,
            pending: &[],
        };
        let cur = "Sizing up the problem\u{2026}";
        let (fresh, rejoined) = (StreamJoin::Fresh, StreamJoin::Rejoined);
        assert_eq!(snapshot_phase_label(&running, fresh, cur, T0), cur);
        let no_session = SnapshotView {
            session_id: None,
            ..running
        };
        assert_eq!(
            snapshot_phase_label(&no_session, fresh, cur, T0),
            STARTING_AGENT_PHASE
        );
        assert_eq!(
            snapshot_phase_label(&running, rejoined, "[connection to the engine dropped]", T0),
            "Reconnected"
        );
        assert_eq!(
            snapshot_phase_label(&no_session, rejoined, "x", T0),
            "Reconnected"
        );
        for join in [fresh, rejoined] {
            let busy = SnapshotView {
                pending: &p,
                ..running
            };
            assert_eq!(
                snapshot_phase_label(&busy, join, "x", T0 + 240_000.0),
                "Working \u{b7} waiting on 2 tasks \u{b7} quiet for 4 min"
            );
            let done = SnapshotView {
                running: false,
                ..running
            };
            assert_eq!(
                snapshot_phase_label(&done, join, "x", T0),
                "Finishing reply"
            );
        }
    }

    #[test]
    fn pending_summary() {
        let line = pending_summary_line(&pending(), 3).expect("line");
        assert!(line.contains("subagent explore: map callers (12m)"));
        assert!(line.contains("bash: cargo build (3m)"));
        let mut many = pending();
        many.push(SlowPending {
            label: "read: a".into(),
            elapsed_ms: 30_000.0,
        });
        many.push(SlowPending {
            label: "read: b".into(),
            elapsed_ms: 10_000.0,
        });
        let line = pending_summary_line(&many, 3).expect("line");
        assert!(line.contains("(<1m)"));
        assert!(line.contains("+1 more"));
        assert_eq!(pending_summary_line(&[], 3), None);
    }

    #[test]
    fn toast_copy() {
        let c = slow_toast_copy(120_000.0, &[]);
        assert!(!c.desc.contains("10 minute") && !c.desc.contains("ten minute"));
        assert!(c.desc.contains("waits as long as it takes"));
        assert!(c.desc.contains("Stop cancels"));
        let c = slow_toast_copy(240_000.0, &pending());
        assert_eq!(c.title, "Long-running work in progress");
        assert!(c.desc.contains("not stuck"));
        assert!(
            c.desc
                .contains("Waiting on: subagent explore: map callers (12m)")
        );
    }

    // Golden pairs from the real TS module: native/fixtures/lucid-ui/chat/gen_stall.ts.
    #[test]
    fn golden_fixture() {
        let g = serde_json::from_str::<Json>(include_str!(
            "../../../../../fixtures/lucid-ui/chat/stall.json"
        ))
        .expect("fixture parses");
        for c in g.as_array().expect("cases") {
            let num = |obj: &Json, key: &str| obj.get(key).and_then(Json::as_f64).expect("number");
            let text =
                |obj: &Json, key: &str| obj.get(key).and_then(Json::as_str).map(str::to_owned);
            let pending: Vec<SlowPending> = c
                .get("pending")
                .and_then(Json::as_array)
                .expect("pending")
                .iter()
                .map(|p| SlowPending {
                    label: text(p, "label").expect("label"),
                    elapsed_ms: num(p, "elapsedMs"),
                })
                .collect();
            let waited = num(c, "waited");
            assert_eq!(Some(slow_phase_label(waited, &pending)), text(c, "phase"));
            assert_eq!(pending_summary_line(&pending, 3), text(c, "summary"));
            let toast = c.get("toast").expect("toast");
            let got = slow_toast_copy(waited, &pending);
            assert_eq!(Some(got.title.to_owned()), text(toast, "title"));
            assert_eq!(Some(got.desc), text(toast, "desc"));
        }
    }
}
