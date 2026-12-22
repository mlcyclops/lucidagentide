// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The read side of the fleet routes: `GET /api/fleet/status` (`FleetStatusView`, `LaneView` in
//! `desktop/renderer/bridge.ts`) and `GET /api/fleet/boards` (`Boards` in
//! `desktop/fleet_boards.ts`), each wrapped in the engine's `{ ok, data }` envelope
//! (`desktop/dev.ts`). Only the fields the grid draws are read.

use super::json::Json;
use super::model::boards::{Board, BoardLayout, BoardsView, LayoutState};
use super::status::{StatusIn, display_status};

/// A pending approval on a lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Approval {
    /// What the agent asks to do.
    pub(crate) summary: String,
    /// The ask kind.
    pub(crate) kind: String,
}

/// One lane (`LaneView`), as the grid draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lane {
    /// Lane id.
    pub(crate) id: String,
    /// Display name; may be empty.
    pub(crate) name: String,
    /// Working folder.
    pub(crate) cwd: String,
    /// The codebase chip's words (`spokeRepo(v).name`).
    pub(crate) chip: String,
    /// The engine's status.
    pub(crate) status: String,
    /// The status shown ([`display_status`]).
    pub(crate) shown: String,
    /// Turns run.
    pub(crate) turns: u64,
    /// In-place revivals.
    pub(crate) respawns: u64,
    /// The pending approval, if the engine reports one.
    pub(crate) approval: Option<Approval>,
}

/// Sustained-pressure evidence (`FleetStatusView.resources`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Resources {
    /// CPU percent, `None` when unknown.
    pub(crate) cpu_pct: Option<f64>,
    /// Memory percent, `None` when unknown.
    pub(crate) mem_pct: Option<f64>,
    /// The pressure line, percent.
    pub(crate) pressure_pct: f64,
    /// How long pressure must hold before a new lane is refused, ms.
    pub(crate) sustain_ms: f64,
    /// Unbroken ms of CPU over the line.
    pub(crate) cpu_hot_ms: f64,
    /// Unbroken ms of memory over the line.
    pub(crate) mem_hot_ms: f64,
}

/// One answered status poll.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FleetStatus {
    /// Lanes, in engine order.
    pub(crate) lanes: Vec<Lane>,
    /// Headroom.
    pub(crate) resources: Resources,
}

/// The `data` of an `{ ok: true, data }` reply; `None` for anything else.
fn data(body: &str) -> Option<Json> {
    let mut v = Json::parse(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    let Json::Obj(m) = &mut v else { return None };
    // The last duplicate wins, as `JSON.parse` and `Json::get` read it.
    let i = m.iter().rposition(|(k, _)| k == "data")?;
    Some(m.swap_remove(i).1)
}

fn num(v: &Json, key: &str) -> f64 {
    v.get(key).and_then(Json::as_f64).unwrap_or(0.0)
}

/// A JSON count as `u64`: negatives and fractions round toward zero (counts are whole).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "`as` saturates and maps NaN to 0, which is what a count wants"
)]
fn count(v: &Json, key: &str) -> u64 {
    num(v, key).max(0.0) as u64
}

/// The last path segment, trailing separators dropped (`baseName`); the path itself when that is
/// empty.
pub(crate) fn base_name(p: &str) -> &str {
    p.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(p)
}

/// `spokeRepo(v).name` (`desktop/renderer/spoke_repo.ts`): the push target's repo, else the probed
/// repo's name, else the folder's base name.
fn chip_name(v: &Json) -> String {
    let repo = v.get("repo").and_then(|r| r.get("repo"));
    let push = repo.and_then(|r| r.get("push"));
    if let Some(p) = push
        && !p.str_of("host").is_empty()
        && !p.str_of("repo").is_empty()
    {
        return p.str_of("repo").to_owned();
    }
    match repo.map(|r| r.str_of("name")) {
        Some(n) if !n.is_empty() => n.to_owned(),
        _ => base_name(v.str_of("cwd")).to_owned(),
    }
}

fn lane(v: &Json) -> Lane {
    let status = v.str_of("status");
    let shown = display_status(StatusIn {
        status,
        stuck: v.get("stuck").and_then(Json::as_bool),
        liveness: v
            .get("progress")
            .and_then(|p| p.get("liveness"))
            .and_then(|l| l.get("state"))
            .and_then(Json::as_str),
        ..StatusIn::new(status)
    })
    .to_owned();
    Lane {
        id: v.str_of("id").to_owned(),
        name: v.str_of("name").to_owned(),
        cwd: v.str_of("cwd").to_owned(),
        chip: chip_name(v),
        status: status.to_owned(),
        shown,
        turns: count(v, "turns"),
        respawns: count(v, "respawns"),
        approval: v.get("pendingApproval").map(|a| Approval {
            summary: a.str_of("summary").to_owned(),
            kind: a.str_of("kind").to_owned(),
        }),
    }
}

/// Parses a `/api/fleet/status` reply; `None` when the engine did not answer `ok`.
pub(crate) fn parse_status(body: &str) -> Option<FleetStatus> {
    let d = data(body)?;
    let r = d.get("resources")?;
    Some(FleetStatus {
        lanes: d.get("lanes")?.items().iter().map(lane).collect(),
        resources: Resources {
            cpu_pct: r.get("cpuPct").and_then(Json::as_f64),
            mem_pct: r.get("memPct").and_then(Json::as_f64),
            pressure_pct: num(r, "pressurePct"),
            sustain_ms: num(r, "sustainMs"),
            cpu_hot_ms: num(r, "cpuHotMs"),
            mem_hot_ms: num(r, "memHotMs"),
        },
    })
}

fn layout(v: &Json) -> LayoutState {
    let id = v.str_of("layout");
    LayoutState {
        layout: BoardLayout::from_id(id).unwrap_or(BoardLayout::Side),
        focus: v.get("focus").and_then(Json::as_str).map(str::to_owned),
    }
}

/// Parses a `/api/fleet/boards` reply; `None` when the engine did not answer `ok`.
pub(crate) fn parse_boards(body: &str) -> Option<BoardsView> {
    let d = data(body)?;
    let boards = d
        .get("boards")?
        .items()
        .iter()
        .map(|b| {
            let LayoutState { layout, focus } = layout(b);
            Board {
                id: b.str_of("id").to_owned(),
                name: b.str_of("name").to_owned(),
                agents: b
                    .get("agents")
                    .map(Json::items)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Json::as_str)
                    .map(str::to_owned)
                    .collect(),
                layout,
                focus,
            }
        })
        .collect();
    Some(BoardsView {
        next: count(&d, "next"),
        boards,
        everything: d.get("everything").map_or(
            LayoutState {
                layout: BoardLayout::Side,
                focus: None,
            },
            layout,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_lanes_and_stuck() {
        let s = parse_status(include_str!(
            "../../../../../fixtures/lucid-ui/fleet/status_populated.json"
        ))
        .expect("ok");
        assert_eq!(s.lanes.len(), 6);
        let stuck = s.lanes.iter().find(|l| l.id == "lane-4").expect("lane-4");
        assert_eq!(
            (stuck.status.as_str(), stuck.shown.as_str()),
            ("working", "likely-stuck")
        );
        let ask = s.lanes.iter().find(|l| l.approval.is_some()).expect("ask");
        assert_eq!(ask.shown, "needs-approval");
        assert_eq!(s.resources.cpu_pct, Some(93.4));
        assert_eq!(s.resources.mem_pct, None);
    }

    #[test]
    fn base_name_like_ts() {
        assert_eq!(base_name("/home/a/web/"), "web");
        assert_eq!(base_name("C:\\work\\tools"), "tools");
        assert_eq!(base_name("/"), "/");
        assert_eq!(base_name(""), "");
        let v = Json::parse(r#"{"cwd":"/x/y","repo":{"repo":{"name":"lucid","push":{"host":"github.com","repo":"lucidagentide"}}}}"#).expect("ok");
        assert_eq!(chip_name(&v), "lucidagentide");
    }

    #[test]
    fn not_ok_is_none() {
        assert!(parse_status(r#"{"ok":false,"error":"x"}"#).is_none());
        assert!(parse_status("nope").is_none());
        assert!(parse_boards(r#"{"ok":true,"data":{}}"#).is_none());
    }

    #[test]
    fn boards_read() {
        let b = parse_boards(include_str!(
            "../../../../../fixtures/lucid-ui/fleet/boards_two.json"
        ))
        .expect("ok");
        assert_eq!(b.boards.len(), 2);
        assert_eq!(b.boards[0].name, "Backend");
        assert_eq!(b.boards[0].agents, ["lane-1", "lane-4"]);
        assert_eq!(b.boards[1].layout, BoardLayout::Grid4);
    }
}
