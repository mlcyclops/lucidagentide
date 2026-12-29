// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the grid remembers across restarts, under `fleet_grid.ts`'s localStorage keys: the shown
//! board, whether the tab row is open, card order and sizes, named groups and "Group by repo".
//!
//! [`restore`] reads them once, before the first frame draws. [`remember`] runs after each frame
//! and writes only what changed: an idle frame compares each value and copies nothing.

use serde_json::Value as Json;

use super::super::Fleet;
use super::super::model::boards::EVERYTHING;
use super::super::model::groups::{LaneGroups, load_groups, prune_lanes, save_groups};
use super::layout::{LaneLayout, load_layout, save_layout};
use crate::areas::AreaCtx;

const LAYOUT_KEY: &str = "lucid.fleetLayout.v1";
const GROUPS_KEY: &str = "lucid.fleetGroups.v1";
const BY_REPO_KEY: &str = "lucid.fleetByRepo";
const BOARD_KEY: &str = "lucid.fleetBoard.v1";
const BOARDS_OPEN_KEY: &str = "lucid.fleetBoardsOpen";

/// The values the store holds, as this area last read or wrote them.
#[derive(Debug, Clone)]
pub(super) struct Saved {
    layout: LaneLayout,
    groups: LaneGroups,
    by_repo: bool,
    boards_shut: bool,
    board: String,
}

/// `loadGroups`: a corrupt or absent payload is no groups, never an error.
fn parse_groups(raw: Option<&str>) -> LaneGroups {
    let Some(p) = raw.and_then(|r| serde_json::from_str::<Json>(r).ok()) else {
        return LaneGroups::default();
    };
    let groups: Vec<&str> = p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    let by_lane: Vec<(&str, &str)> = p["byLane"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, g)| Some((id.as_str(), g.as_str()?)))
        .collect();
    let collapsed: Vec<&str> = p["collapsed"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys().map(String::as_str))
        .collect();
    load_groups(&groups, &by_lane, &collapsed)
}

/// Reads the remembered state into a new area; later calls do nothing.
pub(in crate::areas::fleet) fn restore(f: &mut Fleet, ctx: &AreaCtx<'_>) {
    if f.dock.saved.is_some() {
        return;
    }
    let prefs = ctx.prefs();
    let saved = Saved {
        layout: load_layout(prefs.get(LAYOUT_KEY).as_deref()),
        groups: parse_groups(prefs.get(GROUPS_KEY).as_deref()),
        by_repo: prefs.get(BY_REPO_KEY).as_deref() == Some("1"),
        boards_shut: prefs.get(BOARDS_OPEN_KEY).as_deref() != Some("1"),
        board: prefs
            .get(BOARD_KEY)
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| EVERYTHING.to_owned()),
    };
    f.dock.layout.clone_from(&saved.layout);
    f.dock.groups.clone_from(&saved.groups);
    f.dock.by_repo = saved.by_repo;
    f.dock.boards_shut = saved.boards_shut;
    f.current.clone_from(&saved.board);
    f.dock.saved = Some(saved);
}

/// Writes what changed this frame. A drag is written once it ends. A store that refuses leaves
/// the grid working in memory, as `storage()` does.
pub(in crate::areas::fleet) fn remember(f: &mut Fleet, ctx: &AreaCtx<'_>) {
    let d = &mut f.dock;
    let Some(saved) = d.saved.as_mut() else {
        return;
    };
    let prefs = ctx.prefs();
    let put = |key: &str, value: &str| {
        // Nothing to tell the user: the value stays in use until the app closes.
        let _ = prefs.set(key, value);
    };
    let flag = |on: bool| if on { "1" } else { "0" };
    if d.drag.is_none() && saved.layout != d.layout {
        saved.layout.clone_from(&d.layout);
        put(LAYOUT_KEY, &save_layout(&d.layout));
    }
    if saved.groups != d.groups {
        // `persistGroups`: assignments of gone lanes go, once every lane is known to be back.
        if let Some(st) = f.last.as_ref().filter(|s| !s.restoring) {
            let ids: Vec<&str> = st.lanes.iter().map(|l| l.id.as_str()).collect();
            d.groups = prune_lanes(&d.groups, &ids);
        }
        saved.groups.clone_from(&d.groups);
        put(GROUPS_KEY, &save_groups(&d.groups));
    }
    if saved.by_repo != d.by_repo {
        saved.by_repo = d.by_repo;
        put(BY_REPO_KEY, flag(d.by_repo));
    }
    if saved.boards_shut != d.boards_shut {
        saved.boards_shut = d.boards_shut;
        put(BOARDS_OPEN_KEY, flag(!d.boards_shut));
    }
    if saved.board != f.current {
        saved.board.clone_from(&f.current);
        put(BOARD_KEY, &f.current);
    }
}
