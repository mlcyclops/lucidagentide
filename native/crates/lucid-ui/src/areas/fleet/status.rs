// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lane status order, words and roll-up (`desktop/collab/fleet_status.ts`): the one place a lane
//! status is ordered, named and counted, shared by the grid, the pill and the orbit.

/// Attention-first order: what needs a human, then what is running, then what has settled
/// (`LANE_STATUS_ORDER`).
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

/// Per-state wording, phrased to read after a count ("2 need approval"); `None` for a status
/// this build has no words for (`LANE_STATUS_WORDS`).
pub fn status_words(status: &str) -> Option<&'static str> {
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

/// A human is blocking a lane in this state (`LANE_ATTENTION`).
pub fn is_attention(status: &str) -> bool {
    matches!(status, "needs-approval" | "awaiting-input" | "likely-stuck")
}

/// A turn is running in this state (`BUSY`).
fn is_busy(status: &str) -> bool {
    matches!(status, "working" | "starting" | "likely-stuck")
}

/// What [`display_status`] reads of a lane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusIn<'a> {
    /// The engine's status.
    pub status: &'a str,
    /// The host's `stuck` verdict (a phone guest's lane); `None` when absent.
    pub stuck: Option<bool>,
    /// `progress.liveness.state`, when the lane carries progress.
    pub liveness: Option<&'a str>,
}

impl<'a> StatusIn<'a> {
    /// A lane in `status` with no stuck verdict and no progress.
    pub fn new(status: &'a str) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }
}

/// The status a surface shows (`displayStatus`, ADR-0519): a working lane whose open call is
/// likely stuck shows as `likely-stuck`; any other lane shows its engine status.
pub fn display_status(lane: StatusIn<'_>) -> &str {
    if lane.status == "working" && (lane.stuck == Some(true) || lane.liveness == Some("stuck")) {
        "likely-stuck"
    } else {
        lane.status
    }
}

/// One state present in a snapshot (`LaneStatusCount`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatusCount {
    /// The status.
    pub status: String,
    /// How many lanes are in it.
    pub count: usize,
    /// Lane names, in snapshot order.
    pub names: Vec<String>,
    /// The state blocks on a human.
    pub attention: bool,
}

/// A fleet roll-up (`LaneRollup`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaneRollup {
    /// States present, attention-first.
    pub counts: Vec<StatusCount>,
    /// Something needs a human now.
    pub attention: bool,
    /// Something is running.
    pub busy: bool,
    /// "2 need approval, 1 working"; "" for an empty snapshot.
    pub summary: String,
    /// One line per state naming its lanes ("2 need approval: api, web").
    pub lines: Vec<String>,
}

/// What [`lane_rollup`] reads of a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RollupLane<'a> {
    /// The status, as the caller wants it counted.
    pub status: &'a str,
    /// Name; "" counts as absent.
    pub name: &'a str,
    /// Id; "" counts as absent.
    pub id: &'a str,
}

impl<'a> RollupLane<'a> {
    /// A lane for the roll-up.
    pub fn new(status: &'a str, name: &'a str, id: &'a str) -> Self {
        Self { status, name, id }
    }
}

/// Rolls a snapshot up for display (`laneRollup`). An unknown status sorts after the known ones
/// in first-seen order, keeps its raw name as its words, and never counts as attention.
pub fn lane_rollup(lanes: &[RollupLane<'_>]) -> LaneRollup {
    let mut by: Vec<(&str, Vec<String>)> = Vec::new();
    for l in lanes {
        let name = [l.name, l.id, l.status]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("");
        match by.iter_mut().find(|(s, _)| *s == l.status) {
            Some((_, v)) => v.push(name.to_owned()),
            None => by.push((l.status, vec![name.to_owned()])),
        }
    }
    let unknown = by
        .iter()
        .map(|(s, _)| *s)
        .filter(|s| !LANE_STATUS_ORDER.contains(s));
    let ordered: Vec<&str> = LANE_STATUS_ORDER.into_iter().chain(unknown).collect();
    let mut out = LaneRollup::default();
    for status in ordered {
        let Some((_, names)) = by.iter().find(|(s, _)| *s == status) else {
            continue;
        };
        let attention = is_attention(status);
        out.attention |= attention;
        out.busy |= is_busy(status);
        let words = status_words(status).unwrap_or(status);
        out.lines
            .push(format!("{} {words}: {}", names.len(), names.join(", ")));
        out.counts.push(StatusCount {
            status: status.to_owned(),
            count: names.len(),
            names: names.clone(),
            attention,
        });
    }
    out.summary = out
        .counts
        .iter()
        .map(|c| {
            format!(
                "{} {}",
                c.count,
                status_words(&c.status).unwrap_or(&c.status)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_and_stuck_shows_likely_stuck() {
        let mut l = StatusIn::new("working");
        assert_eq!(display_status(l), "working");
        l.liveness = Some("stuck");
        assert_eq!(display_status(l), "likely-stuck");
        l.liveness = None;
        l.stuck = Some(true);
        assert_eq!(display_status(l), "likely-stuck");
        l.status = "done";
        assert_eq!(display_status(l), "done", "only a working lane");
    }

    #[test]
    fn rollup_is_attention_first_and_keeps_unknown() {
        let lanes = [
            RollupLane::new("working", "api", "l1"),
            RollupLane::new("mystery", "", "l2"),
            RollupLane::new("needs-approval", "web", "l3"),
            RollupLane::new("working", "", ""),
            RollupLane::new("done", "docs", "l5"),
        ];
        let r = lane_rollup(&lanes);
        assert_eq!(r.summary, "1 need approval, 2 working, 1 done, 1 mystery");
        assert_eq!(
            r.lines,
            [
                "1 need approval: web",
                "2 working: api, working",
                "1 done: docs",
                "1 mystery: l2"
            ]
        );
        assert!(r.attention && r.busy);
        assert!(!r.counts[3].attention, "unknown is never attention");
    }

    #[test]
    fn empty_rollup() {
        let r = lane_rollup(&[]);
        assert_eq!(r, LaneRollup::default());
        let idle = lane_rollup(&[RollupLane::new("done", "a", "")]);
        assert!(!idle.attention && !idle.busy);
    }
}
