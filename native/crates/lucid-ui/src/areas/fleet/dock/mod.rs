// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet dock's chrome and the boards write side (`desktop/renderer/fleet_grid.ts` 1040..1500):
//! minimize to a status pill and Esc, the board tab row with + Board, rename, the board menu,
//! delete with confirm, the card Boards and group menus, "Next that needs you", pruning gone
//! agents, and the layout presets (`layout.rs`, a port of `lane_layout.ts`).
//!
//! Drawing records [`Action`]s; [`apply`] sends them as the bridge does
//! (`desktop/renderer/bridge.ts` `fleetBoard*`), applying each at once as a guess the engine's
//! answer then replaces. A refused change toasts and reads the boards back on the next poll.
//! Window drag and resize of the floating dock are the shell's: here the area fills the main area.

mod layout;
mod persist;
mod ui;

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::json;

use super::model::boards::{
    BoardLayout, BoardsView, EVERYTHING, LiveAgent, NextJump, board_layout_of, find_board,
    live_for_prune, next_board_name, next_needing_you,
};
use super::model::groups::{LaneGroups, toggle_collapsed};
use super::{Fleet, wire};
use crate::areas::{AreaCtx, EngineCall};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

pub(super) use persist::{remember, restore};
pub(super) use ui::{
    HeadButton, HeadExtras, HeadPart, Place, body, group_width, head_button, head_button_width,
    head_buttons, menu_row, overlays, pill, settle, tabs,
};

/// `BOARDS_MAX`.
const BOARDS_MAX: usize = 24;
/// `BOARD_AGENTS_MAX`.
const BOARD_AGENTS_MAX: usize = 200;
/// `pruneBoards`: at most once a minute.
const PRUNE_EVERY_S: f64 = 60.0;

/// What to do once a create lands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum After {
    Nothing,
    /// `addBoard`: open the row, show the new board, start renaming it.
    ShowAndRename,
    /// `addToNewBoard`: put this agent on it.
    AddAgent(String),
}

/// A change the user asked for this frame.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    Create(After),
    Rename(String, String),
    Remove(String),
    Move(String, usize),
    Agents {
        id: String,
        add: Vec<String>,
        drop: Vec<String>,
        fail: &'static str,
    },
    Layout(BoardLayout, Option<String>),
    /// A change caught before it was sent: the toast's title and why.
    Refused(&'static str, &'static str),
}

/// An answered write: the whole new boards, or the failure toast's title.
#[derive(Debug)]
enum Reply {
    Boards(BoardsView, After),
    Failed(&'static str),
}

/// An inline board rename (`startRename`).
#[derive(Debug, Clone)]
struct Rename {
    /// Board id.
    id: String,
    /// The text typed.
    buf: String,
    /// The field wants focus this frame.
    focus: bool,
}

/// The one popover open at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Menu {
    #[default]
    None,
    /// The header's More menu.
    More,
    /// A board tab's options.
    Board(String),
    /// A board's delete confirm.
    Confirm(String),
    /// A card's Boards menu, by lane.
    CardBoards(String),
    /// A card's group menu, by lane, with the new group name typed.
    Group(String, String),
}

/// An edge or grip drag in progress.
#[derive(Debug, Clone, PartialEq)]
enum Drag {
    /// Free layout: a card's east (`true`) or south edge, from its start size.
    Free { id: String, east: bool, start: f64 },
    /// Side by side: a card's width in its row, or its row's height, from the start sizes.
    Share {
        id: String,
        east: bool,
        start: Vec<f64>,
    },
    /// A card's grip, reordering.
    Reorder(String),
}

/// The dock's own state, kept between frames.
#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
pub(super) struct Dock {
    /// Shown as the pill (`dockState.minimized`).
    minimized: bool,
    /// A text field had the focus last frame: egui takes it away on Escape before anything is drawn.
    typing: bool,
    /// The tab row is shut (the handle's arrow): shut until `lucid.fleetBoardsOpen` says "1".
    boards_shut: bool,
    /// A board being renamed inline.
    renaming: Option<Rename>,
    /// The one menu open.
    menu: Menu,
    /// How many cards the board shows (a lone card has no drag grip).
    shown: usize,
    /// Named lane groups (`lucid.fleetGroups.v1`).
    groups: LaneGroups,
    /// "Group by repo" (`lucid.fleetByRepo`).
    by_repo: bool,
    /// Card order, Free sizes, Side by side shares.
    layout: layout::LaneLayout,
    /// The last "Next that needs you" jump.
    last_jump: Option<NextJump>,
    /// The card to scroll into view this frame.
    scroll_to: Option<String>,
    /// The lane ids of a status that answered since the last prune check (`pruneBoards` runs
    /// only right after a status read, with that read's list).
    landed: Option<Vec<String>>,
    /// When boards were last pruned.
    pruned_at: Option<f64>,
    drag: Option<Drag>,
    /// What the store holds; `None` until [`persist::restore`] ran.
    saved: Option<persist::Saved>,
    /// Each card's Boards button, where its menu opens.
    card_anchor: std::collections::HashMap<String, egui::Rect>,
    actions: Vec<Action>,
    replies: Arc<Mutex<Vec<Reply>>>,
}

impl Dock {
    fn act(&mut self, a: Action) {
        self.actions.push(a);
    }
}

/// The live agents in grid order, and whether each needs the user (`liveAgents`).
pub(super) fn live_agents(f: &Fleet) -> Vec<LiveAgent> {
    use super::model::boards::{AgentState, needs_you};
    let Some(st) = &f.last else { return Vec::new() };
    let mut out: Vec<LiveAgent> = st
        .lanes
        .iter()
        .map(|l| LiveAgent {
            key: l.id.clone(),
            needs: needs_you(AgentState::Local {
                displayed: &l.shown,
            }),
        })
        .collect();
    let pos = |k: &str| f.dock.layout.order.iter().position(|x| x == k);
    out.sort_by_key(|a| pos(&a.key).unwrap_or(usize::MAX));
    out
}

/// Shows a lane the Agents rail just started (`revealFleetLane`): the dock opens, the lane joins
/// the board shown (`addToShownBoard`) and its card scrolls into view.
pub(super) fn reveal(f: &mut Fleet, lane: &str, now: f64) {
    f.dock.minimized = false;
    if let Some(b) = find_board(f.boards.as_ref(), &f.current) {
        let id = b.id.clone();
        f.dock.act(Action::Agents {
            id,
            add: vec![lane.to_owned()],
            drop: Vec::new(),
            fail: "The new agent was not added to this board",
        });
    }
    // A status asked before the spawn does not list this lane: pruning on it would drop it.
    f.dock.pruned_at = Some(now);
    f.dock.scroll_to = Some(lane.to_owned());
}

/// A status read answered with these lanes: the next prune check may use them.
pub(super) fn status_landed(f: &mut Fleet, lanes: &[super::wire::Lane]) {
    f.dock.landed = Some(lanes.iter().map(|l| l.id.clone()).collect());
}

/// Brings a minimized dock back.
pub(super) fn show(f: &mut Fleet) {
    f.dock.minimized = false;
}

/// Whether the dock is minimized to its pill.
pub(super) fn minimized(f: &Fleet) -> bool {
    f.dock.minimized
}

/// "Next that needs you" (`jumpNext`): show the board the walk picked, open the agent's collapsed
/// group, bring it up in Focus one, and scroll its card into view.
fn jump_next(f: &mut Fleet, live: &[LiveAgent]) {
    let Some(j) = next_needing_you(
        f.boards.as_ref(),
        &f.current,
        live,
        f.dock.last_jump.as_ref(),
    ) else {
        return;
    };
    f.current.clone_from(&j.board);
    let grp = f.dock.groups.group_of(&j.key).map(str::to_owned);
    if let Some(g) = grp.filter(|g| f.dock.groups.is_collapsed(g)) {
        f.dock.groups = toggle_collapsed(&f.dock.groups, &g);
    }
    let lay = board_layout_of(f.boards.as_ref(), &j.board);
    if lay.layout == BoardLayout::Focus && lay.focus.as_deref() != Some(j.key.as_str()) {
        f.dock
            .act(Action::Layout(BoardLayout::Focus, Some(j.key.clone())));
    }
    f.dock.scroll_to = Some(j.key.clone());
    f.dock.last_jump = Some(j);
}

/// Takes the boards (`setBoards`): a shown board that is gone falls back to Everything.
fn set_boards(f: &mut Fleet, b: BoardsView) {
    if f.current != EVERYTHING && find_board(Some(&b), &f.current).is_none() {
        EVERYTHING.clone_into(&mut f.current);
    }
    f.boards = Some(b);
}

/// Lands answered writes. A refusal toasts and asks the boards again on the next poll.
pub(super) fn land(f: &mut Fleet, ctx: &AreaCtx<'_>) {
    let replies = std::mem::take(
        &mut *f
            .dock
            .replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for r in replies {
        match r {
            Reply::Boards(b, after) => {
                let made = b.boards.last().map(|m| m.id.clone());
                set_boards(f, b);
                match (after, made) {
                    (After::ShowAndRename, Some(id)) => {
                        f.dock.boards_shut = false;
                        let name = find_board(f.boards.as_ref(), &id)
                            .map(|b| b.name.clone())
                            .unwrap_or_default();
                        f.current.clone_from(&id);
                        f.dock.renaming = Some(Rename {
                            id,
                            buf: name,
                            focus: true,
                        });
                    }
                    (After::AddAgent(key), Some(id)) => f.dock.act(Action::Agents {
                        id,
                        add: vec![key],
                        drop: Vec::new(),
                        fail: "The agent was not added to the board",
                    }),
                    _ => {}
                }
            }
            Reply::Failed(title) => {
                f.boards_at = None;
                ctx.toast(
                    ToastOpts::new(
                        title,
                        "The engine did not take the change. The boards reload in a moment.",
                    )
                    .tone(ToastTone::Warn),
                );
            }
        }
    }
}

/// One board write, posted as the bridge does; its answer lands through [`land`].
fn post(
    f: &Fleet,
    ctx: &AreaCtx<'_>,
    path: &str,
    body: &serde_json::Value,
    fail: &'static str,
    after: After,
) {
    let replies = Arc::clone(&f.dock.replies);
    ctx.engine().call(
        EngineCall::post(path, body.to_string()),
        Box::new(move |r| {
            let reply = match r.ok().as_deref().and_then(wire::parse_boards) {
                Some(b) => Reply::Boards(b, after),
                None => Reply::Failed(fail),
            };
            replies
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(reply);
        }),
    );
}

/// Sends this frame's actions, keeps the card order in step with the lanes, and prunes gone
/// agents off the boards at most once a minute.
pub(super) fn apply(f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
    if let Some(st) = &f.last {
        let mut ids: Vec<&str> = st.lanes.iter().map(|l| l.id.as_str()).collect();
        // While lanes are still coming back, the remembered order must not lose them: new ones
        // join it, none leaves.
        if st.restoring {
            let order = &f.dock.layout.order;
            let back: Vec<&str> = order.iter().map(String::as_str).collect();
            ids.retain(|id| !back.contains(id));
            ids.splice(0..0, back);
        }
        // Only a changed lane SET reconciles; a user's reorder is not a change.
        let order = &f.dock.layout.order;
        if order.len() != ids.len() || !ids.iter().all(|id| order.iter().any(|o| o == id)) {
            f.dock.layout = layout::reconcile(&f.dock.layout, &ids);
        }
    }
    for a in std::mem::take(&mut f.dock.actions) {
        send(f, ctx, a);
    }
    prune(f, ctx, now);
}

fn send(f: &mut Fleet, ctx: &AreaCtx<'_>, a: Action) {
    match a {
        Action::Create(after) => {
            let name = next_board_name(f.boards.as_ref());
            post(
                f,
                ctx,
                "/api/fleet/boards/create",
                &json!({ "name": name }),
                "The board was not made",
                after,
            );
        }
        Action::Rename(id, name) => {
            if let Some(b) = f
                .boards
                .as_mut()
                .and_then(|v| v.boards.iter_mut().find(|b| b.id == id))
            {
                b.name.clone_from(&name);
            }
            post(
                f,
                ctx,
                "/api/fleet/boards/rename",
                &json!({ "id": id, "name": name }),
                "The board was not renamed",
                After::Nothing,
            );
        }
        Action::Refused(title, why) => ctx.toast(ToastOpts::new(title, why).tone(ToastTone::Warn)),
        Action::Remove(id) => {
            post(
                f,
                ctx,
                "/api/fleet/boards/remove",
                &json!({ "id": id }),
                "The board was not deleted",
                After::Nothing,
            );
        }
        Action::Move(id, to) => {
            if let Some(v) = f.boards.as_mut()
                && let Some(from) = v.boards.iter().position(|b| b.id == id)
            {
                let b = v.boards.remove(from);
                v.boards.insert(to.min(v.boards.len()), b);
            }
            post(
                f,
                ctx,
                "/api/fleet/boards/move",
                &json!({ "id": id, "to": to }),
                "The board was not moved",
                After::Nothing,
            );
        }
        Action::Agents {
            id,
            add,
            drop,
            fail,
        } => {
            if let Some(b) = f
                .boards
                .as_mut()
                .and_then(|v| v.boards.iter_mut().find(|b| b.id == id))
            {
                b.agents.retain(|k| !drop.contains(k));
                for k in &add {
                    if !b.agents.contains(k) {
                        b.agents.push(k.clone());
                    }
                }
            }
            let mut body = json!({ "id": id });
            if !add.is_empty() {
                body["add"] = json!(add);
            }
            if !drop.is_empty() {
                body["drop"] = json!(drop);
            }
            post(
                f,
                ctx,
                "/api/fleet/boards/agents",
                &body,
                fail,
                After::Nothing,
            );
        }
        Action::Layout(mode, focus) => set_layout(f, ctx, mode, focus),
    }
}

/// `setBoardLayout`: the shown board's layout (and, for Focus one, which agent is large).
fn set_layout(f: &mut Fleet, ctx: &AreaCtx<'_>, mode: BoardLayout, focus: Option<String>) {
    let id =
        find_board(f.boards.as_ref(), &f.current).map_or(EVERYTHING.to_owned(), |b| b.id.clone());
    // The engine's layout write SETS the focus, so the current one rides along.
    let focus = focus.or_else(|| board_layout_of(f.boards.as_ref(), &id).focus);
    if let Some(v) = f.boards.as_mut() {
        if id == EVERYTHING {
            v.everything.layout = mode;
            v.everything.focus.clone_from(&focus);
        } else if let Some(b) = v.boards.iter_mut().find(|b| b.id == id) {
            b.layout = mode;
            b.focus.clone_from(&focus);
        }
    }
    let mut body = json!({ "id": id, "layout": mode.id() });
    if let Some(k) = focus {
        body["focus"] = json!(k);
    }
    post(
        f,
        ctx,
        "/api/fleet/boards/layout",
        &body,
        "The layout was not saved",
        After::Nothing,
    );
}

/// `pruneBoards`: after a local status read that answered, drop agents gone from every board.
/// With no remote read here, every remote key on a board is kept. Nothing is sent when nothing goes.
fn prune(f: &mut Fleet, ctx: &AreaCtx<'_>, now: f64) {
    // Only a status that answered this frame counts: a stale list would drop newer agents.
    let Some(landed) = f.dock.landed.take() else {
        return;
    };
    let Some(v) = &f.boards else {
        return;
    };
    if f.dock.pruned_at.is_some_and(|t| now - t < PRUNE_EVERY_S) {
        return;
    }
    f.dock.pruned_at = Some(now);
    let local: Vec<&str> = landed.iter().map(String::as_str).collect();
    let mut on: Vec<&str> = v
        .boards
        .iter()
        .flat_map(|b| b.agents.iter().chain(&b.focus))
        .map(String::as_str)
        .collect();
    on.extend(v.everything.focus.as_deref());
    let live = live_for_prune(&local, None, &[], &on);
    if on.iter().all(|k| live.iter().any(|l| l == k)) {
        return;
    }
    let replies = Arc::clone(&f.dock.replies);
    ctx.engine().call(
        EngineCall::post(
            "/api/fleet/boards/prune",
            json!({ "live": live }).to_string(),
        ),
        Box::new(move |r| {
            // A refused prune stays quiet, as the TS `.then(b => b && setBoards(b))` does.
            if let Some(b) = r.ok().as_deref().and_then(wire::parse_boards) {
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Reply::Boards(b, After::Nothing));
            }
        }),
    );
}
