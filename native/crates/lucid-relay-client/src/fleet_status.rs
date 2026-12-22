//! Fleet lane status roll-up: attention-first ordering and wording shared by every surface.

use std::collections::{BTreeSet, HashSet};
use std::hash::BuildHasher;

/// Attention-first order: what needs a human, then what is running, then what has settled. Every
/// roll-up walks this, so the most urgent state is always shown first.
pub const LANE_STATUS_ORDER: [&str; 8] = [
    "needs-approval",
    "awaiting-input",
    "likely-stuck",
    "working",
    "starting",
    "done",
    "error",
    "stopped",
];

/// Wording for a known status, phrased to read after a count ("2 need approval"); `None` for an
/// unknown status.
pub fn lane_status_word(status: &str) -> Option<&'static str> {
    Some(match status {
        "needs-approval" => "need approval",
        "awaiting-input" => "waiting on you",
        "likely-stuck" => "likely stuck",
        "working" => "working",
        "starting" => "starting",
        "done" => "done",
        "error" => "errored",
        "stopped" => "stopped",
        _ => return None,
    })
}

/// The states that mean a human is blocking the lane.
pub fn lane_is_attention(status: &str) -> bool {
    matches!(status, "needs-approval" | "awaiting-input" | "likely-stuck")
}

fn is_busy(status: &str) -> bool {
    matches!(status, "working" | "starting" | "likely-stuck")
}

/// The fields of a lane that decide which status a surface shows for it.
#[derive(Debug, Clone, Default)]
pub struct DisplayLane {
    /// Engine status (`working`, `done`, ...).
    pub status: String,
    /// Host-sent stuck verdict for a phone guest (TS `stuck === true`).
    pub stuck: bool,
    /// Liveness verdict from turn progress (TS `progress.liveness.state`); `"stuck"` marks a stall.
    pub liveness_state: Option<String>,
}

/// A working lane the evidence marks stuck shows as `likely-stuck`; the engine status is unchanged.
pub fn display_status(lane: &DisplayLane) -> String {
    if lane.status == "working" && (lane.stuck || lane.liveness_state.as_deref() == Some("stuck")) {
        "likely-stuck".into()
    } else {
        lane.status.clone()
    }
}

/// A lane as seen by [`newly_stuck`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckLane {
    /// Stable lane id, remembered between looks.
    pub id: String,
    /// Engine status.
    pub status: String,
    /// Liveness verdict from turn progress; `"stuck"` marks a stall.
    pub liveness_state: Option<String>,
}

/// Result of [`newly_stuck`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewlyStuck {
    /// Ids that are likely stuck now: keep this set for the next look.
    pub now: BTreeSet<String>,
    /// Lanes that became likely stuck since the last look, in snapshot order.
    pub fresh: Vec<StuckLane>,
}

/// Which lanes just became likely stuck, given the ids that were at the last look. A lane that leaves
/// the state and comes back counts again (a new stall).
pub fn newly_stuck<S: BuildHasher>(before: &HashSet<String, S>, lanes: &[StuckLane]) -> NewlyStuck {
    let mut now = BTreeSet::new();
    let mut fresh = Vec::new();
    for l in lanes {
        let d = DisplayLane {
            status: l.status.clone(),
            stuck: false,
            liveness_state: l.liveness_state.clone(),
        };
        if display_status(&d) != "likely-stuck" {
            continue;
        }
        now.insert(l.id.clone());
        if !before.contains(&l.id) {
            fresh.push(l.clone());
        }
    }
    NewlyStuck { now, fresh }
}

/// One state present in a snapshot, with the lanes in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneStatusCount {
    /// The status these lanes share.
    pub status: String,
    /// Number of lanes in this status (equals `names.len()`).
    pub count: usize,
    /// Lane names, in snapshot order, for the hover and the summary line.
    pub names: Vec<String>,
    /// This state blocks on a human: the caller may tint and animate it, and nothing else.
    pub attention: bool,
}

/// A lane snapshot rolled up for display by [`lane_rollup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneRollup {
    /// Present states in attention-first order, unknown states last.
    pub counts: Vec<LaneStatusCount>,
    /// Some lane is waiting on a human.
    pub attention: bool,
    /// Some lane has a turn running.
    pub busy: bool,
    /// One-line summary, e.g. `"2 need approval, 1 working"`.
    pub summary: String,
    /// One line per state, e.g. `"2 need approval: a, b"`.
    pub lines: Vec<String>,
}

/// A lane as seen by [`lane_rollup`].
#[derive(Debug, Clone, Default)]
pub struct RollupLane {
    /// Engine (or display) status.
    pub status: String,
    /// Display name; preferred label when non-empty.
    pub name: Option<String>,
    /// Lane id; label fallback when the name is missing or empty.
    pub id: Option<String>,
}

/// Roll a lane snapshot up for display. An unknown status is kept (after the known ones, first-seen
/// order, raw name as wording) and never counts as attention.
pub fn lane_rollup(lanes: &[RollupLane]) -> LaneRollup {
    let mut by_status: Vec<(&str, Vec<String>)> = Vec::new();
    for lane in lanes {
        // TS `lane.name || lane.id || lane.status`: empty strings are falsy.
        let name = [lane.name.as_deref(), lane.id.as_deref()]
            .into_iter()
            .flatten()
            .find(|s| !s.is_empty())
            .unwrap_or(&lane.status)
            .to_string();
        match by_status.iter_mut().find(|(s, _)| *s == lane.status) {
            Some((_, names)) => names.push(name),
            None => by_status.push((&lane.status, vec![name])),
        }
    }
    let mut ordered: Vec<&str> = LANE_STATUS_ORDER.to_vec();
    ordered.extend(
        by_status
            .iter()
            .map(|(s, _)| *s)
            .filter(|s| !LANE_STATUS_ORDER.contains(s)),
    );

    let (mut counts, mut state_lines) = (Vec::new(), Vec::new());
    let (mut attention, mut busy) = (false, false);
    for status in ordered {
        let Some((_, names)) = by_status.iter().find(|(s, _)| *s == status) else {
            continue;
        };
        let is_att = lane_is_attention(status);
        attention |= is_att;
        busy |= is_busy(status);
        let word = lane_status_word(status).unwrap_or(status);
        state_lines.push(format!("{} {}: {}", names.len(), word, names.join(", ")));
        counts.push(LaneStatusCount {
            status: status.into(),
            count: names.len(),
            names: names.clone(),
            attention: is_att,
        });
    }
    let summary = counts
        .iter()
        .map(|c| {
            format!(
                "{} {}",
                c.count,
                lane_status_word(&c.status).unwrap_or(&c.status)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    LaneRollup {
        counts,
        attention,
        busy,
        summary,
        lines: state_lines,
    }
}
