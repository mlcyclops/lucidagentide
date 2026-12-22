//! Fleet lane status roll-up: attention-first ordering and wording shared by every surface.

use std::collections::{BTreeSet, HashSet};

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

#[derive(Debug, Clone, Default)]
pub struct DisplayLane {
    pub status: String,
    pub stuck: bool,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckLane {
    pub id: String,
    pub status: String,
    pub liveness_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewlyStuck {
    pub now: BTreeSet<String>,
    pub fresh: Vec<StuckLane>,
}

/// Which lanes just became likely stuck, given the ids that were at the last look.
pub fn newly_stuck(before: &HashSet<String>, lanes: &[StuckLane]) -> NewlyStuck {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneStatusCount {
    pub status: String,
    pub count: usize,
    pub names: Vec<String>,
    pub attention: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneRollup {
    pub counts: Vec<LaneStatusCount>,
    pub attention: bool,
    pub busy: bool,
    pub summary: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RollupLane {
    pub status: String,
    pub name: Option<String>,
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

    let (mut counts, mut lines) = (Vec::new(), Vec::new());
    let (mut attention, mut busy) = (false, false);
    for status in ordered {
        let Some((_, names)) = by_status.iter().find(|(s, _)| *s == status) else {
            continue;
        };
        let is_att = lane_is_attention(status);
        attention |= is_att;
        busy |= is_busy(status);
        let word = lane_status_word(status).unwrap_or(status);
        lines.push(format!("{} {}: {}", names.len(), word, names.join(", ")));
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
        lines,
    }
}
