// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind the Fleet window's boards (port of `desktop/renderer/fleet_boards_view.ts`).
//!
//! An agent KEY is a local lane id or `rs:<node>:<task>` for a remote agent. "Everything" (id
//! [`EVERYTHING`]) is virtual: every live agent, never a stored board. Functions that take
//! `Option<&Board>` read `None` as Everything.

use super::js_trim;
use std::collections::HashSet;

/// The virtual board that shows every live agent.
pub(crate) const EVERYTHING: &str = "all";
/// The engine's board name cap, in characters.
pub(crate) const BOARD_NAME_MAX: usize = 40;

/// A board's layout preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardLayout {
    /// Side by side.
    Side,
    /// Grid of four.
    Grid4,
    /// Focus one.
    Focus,
    /// Free.
    Free,
}

/// The four layout presets, in menu order.
pub(crate) const BOARD_LAYOUTS: [BoardLayout; 4] = [
    BoardLayout::Side,
    BoardLayout::Grid4,
    BoardLayout::Focus,
    BoardLayout::Free,
];

impl BoardLayout {
    /// The wire id (`side`, `grid4`, `focus`, `free`).
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Grid4 => "grid4",
            Self::Focus => "focus",
            Self::Free => "free",
        }
    }

    /// The words the layout menu shows.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Side => "Side by side",
            Self::Grid4 => "Grid of four",
            Self::Focus => "Focus one",
            Self::Free => "Free",
        }
    }

    /// The layout for a wire id, or `None` for an unknown one.
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        BOARD_LAYOUTS.into_iter().find(|l| l.id() == id)
    }
}

/// One stored board, as the engine sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Board {
    /// Engine id (`b<n>`).
    pub(crate) id: String,
    /// The user's name for it.
    pub(crate) name: String,
    /// Agent keys, in the order they were added.
    pub(crate) agents: Vec<String>,
    /// Layout preset.
    pub(crate) layout: BoardLayout,
    /// Focused agent key, if any.
    pub(crate) focus: Option<String>,
}

/// A layout plus its optional focused agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LayoutState {
    /// Layout preset.
    pub(crate) layout: BoardLayout,
    /// Focused agent key, if any.
    pub(crate) focus: Option<String>,
}

/// Every stored board plus Everything's layout (`/api/fleet/boards`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BoardsView {
    /// The engine's next board number.
    pub(crate) next: u64,
    /// Stored boards, in tab order.
    pub(crate) boards: Vec<Board>,
    /// Everything's layout.
    pub(crate) everything: LayoutState,
}

/// What the "needs you" rule reads.
#[derive(Debug, Clone, Copy)]
pub(crate) enum AgentState<'a> {
    /// A local lane, by its DISPLAYED status (`status::display_status`).
    Local {
        /// Displayed status word.
        displayed: &'a str,
    },
    /// A remote lane, by its state word.
    Remote {
        /// Remote lane state.
        state: &'a str,
    },
}

/// The ONE "needs you" rule, used by Next and by the tab dots. An idle ready lane (`awaiting-input`) is NOT here.
pub(crate) fn needs_you(a: AgentState<'_>) -> bool {
    match a {
        AgentState::Local { displayed } => matches!(displayed, "needs-approval" | "likely-stuck"),
        AgentState::Remote { state } => state == "approval",
    }
}

/// A live agent: its key and whether it needs the user right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgent {
    /// Agent key.
    pub(crate) key: String,
    /// It needs the user.
    pub(crate) needs: bool,
}

/// The stored board with this id, or `None` (Everything, a removed board, no boards loaded yet).
pub(crate) fn find_board<'a>(view: Option<&'a BoardsView>, id: &str) -> Option<&'a Board> {
    view?.boards.iter().find(|b| b.id == id)
}

/// The layout a board (or Everything) is shown in, and its focus. Side by side until boards load.
pub(crate) fn board_layout_of(view: Option<&BoardsView>, id: &str) -> LayoutState {
    if let Some(b) = find_board(view, id) {
        return LayoutState {
            layout: b.layout,
            focus: b.focus.clone(),
        };
    }
    view.map_or(
        LayoutState {
            layout: BoardLayout::Side,
            focus: None,
        },
        |v| v.everything.clone(),
    )
}

/// The live agents a board shows. Everything (`None`): every live agent in `live_keys` order. A board: its live
/// agents in BOARD order, each once; agents that are not live are skipped, never invented.
pub(crate) fn agents_on(board: Option<&Board>, live_keys: &[&str]) -> Vec<String> {
    let live: HashSet<&str> = live_keys.iter().copied().collect();
    let mut seen = HashSet::new();
    let src: Vec<&str> = match board {
        None => live_keys.to_vec(),
        Some(b) => b.agents.iter().map(String::as_str).collect(),
    };
    src.into_iter()
        .filter(|k| live.contains(k) && seen.insert(*k))
        .map(str::to_owned)
        .collect()
}

/// Does any agent this board shows need the user? Drives the tab dot.
pub(crate) fn board_has_needs(board: Option<&Board>, live: &[LiveAgent]) -> bool {
    let keys: Vec<&str> = live.iter().map(|a| a.key.as_str()).collect();
    let on = agents_on(board, &keys);
    live.iter().any(|a| a.needs && on.contains(&a.key))
}

/// One jump of "Next that needs you": the agent, the board to show it on, and the round's anchor board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NextJump {
    /// Agent key.
    pub(crate) key: String,
    /// Board id to show it on ([`EVERYTHING`] included).
    pub(crate) board: String,
    /// Board the round started from.
    pub(crate) anchor: String,
}

/// The next agent that needs the user. Walk order: the anchor board's agents, the other boards in order, then
/// Everything, each agent once at its first place. A round continues while the user stays where the last jump put
/// them; a hand switch starts a fresh round. Each press takes the next needing agent after the last, wrapping.
/// The agent is shown where the user is when that view has it. `None` when nothing needs the user.
pub(crate) fn next_needing_you<'a>(
    view: Option<&'a BoardsView>,
    current_board_id: &str,
    live: &[LiveAgent],
    last_jumped: Option<&'a NextJump>,
) -> Option<NextJump> {
    if !live.iter().any(|a| a.needs) {
        return None;
    }
    let cur_board = find_board(view, current_board_id);
    let cur = cur_board.map_or(EVERYTHING, |b| b.id.as_str());
    let last = last_jumped.filter(|l| {
        l.board == cur && (l.anchor == EVERYTHING || find_board(view, &l.anchor).is_some())
    });
    let anchor = last.map_or(cur, |l| l.anchor.as_str());
    let live_keys: Vec<&str> = live.iter().map(|a| a.key.as_str()).collect();
    let mut order: Vec<(String, &str)> = Vec::new();
    let mut placed: HashSet<String> = HashSet::new();
    let mut walk = |keys: Vec<String>, board: &'a str, order: &mut Vec<(String, &'a str)>| {
        for k in keys {
            if placed.insert(k.clone()) {
                order.push((k, board));
            }
        }
    };
    // A round from Everything walks the grid's own order and never switches boards.
    if let Some(ab) = find_board(view, anchor) {
        walk(agents_on(Some(ab), &live_keys), ab.id.as_str(), &mut order);
        for b in view.map_or(&[][..], |v| &v.boards) {
            if b.id != anchor {
                walk(agents_on(Some(b), &live_keys), b.id.as_str(), &mut order);
            }
        }
    }
    walk(agents_on(None, &live_keys), EVERYTHING, &mut order);
    let needs: HashSet<&str> = live
        .iter()
        .filter(|a| a.needs)
        .map(|a| a.key.as_str())
        .collect();
    let len = order.len();
    let from = last.and_then(|l| order.iter().position(|(k, _)| *k == l.key));
    let start = from.map_or(0, |f| f + 1);
    let (key, board) = (0..len)
        .map(|step| &order[(start + step) % len])
        .find(|(k, _)| needs.contains(k.as_str()))?;
    let shown_here = cur == EVERYTHING || cur_board.is_some_and(|b| b.agents.contains(key));
    Some(NextJump {
        key: key.clone(),
        board: (if shown_here { cur } else { board }).to_owned(),
        anchor: anchor.to_owned(),
    })
}

/// One remote computer as pruning sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PruneSpoke {
    /// Node id.
    pub(crate) node: String,
    /// It is answering.
    pub(crate) answering: bool,
    /// Its task list was read in full.
    pub(crate) tasks_read: bool,
}

/// The `live` list for `/api/fleet/boards/prune`. A remote key on a board is kept unless the remote lanes were read
/// (`remote_keys` is `Some`), its computer answers, and its task list was read in full yet no longer lists it.
/// Local lanes are taken as given.
pub(crate) fn live_for_prune(
    local_ids: &[&str],
    remote_keys: Option<&[&str]>,
    spokes: &[PruneSpoke],
    on_boards: &[&str],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut set: HashSet<&str> = HashSet::new();
    for k in local_ids.iter().chain(remote_keys.unwrap_or(&[])) {
        if set.insert(k) {
            out.push((*k).to_owned());
        }
    }
    let settled: HashSet<&str> = spokes
        .iter()
        .filter(|s| s.answering && s.tasks_read)
        .map(|s| s.node.as_str())
        .collect();
    for k in on_boards {
        if set.contains(k) || !k.starts_with("rs:") {
            continue;
        }
        let node = k.split(':').nth(1).unwrap_or("");
        if (remote_keys.is_none() || !settled.contains(node)) && set.insert(k) {
            out.push((*k).to_owned());
        }
    }
    out
}

/// Why a board name would be refused, in plain words, or `None` when fine: 1-40 printable characters after
/// trimming, unique ignoring case (`except_id` may keep its own name).
pub(crate) fn board_name_problem(
    view: Option<&BoardsView>,
    name: &str,
    except_id: Option<&str>,
) -> Option<&'static str> {
    let n = js_trim(name);
    if n.is_empty() {
        return Some("Give the board a name.");
    }
    if n.chars().count() > BOARD_NAME_MAX {
        return Some("Board names can be 40 characters at most.");
    }
    if n.chars().any(char::is_control) {
        return Some("Board names cannot hold control characters.");
    }
    let low = n.to_lowercase();
    let dup = view.is_some_and(|v| {
        v.boards
            .iter()
            .any(|b| Some(b.id.as_str()) != except_id && b.name.to_lowercase() == low)
    });
    dup.then_some("Another board already has that name.")
}

/// The name a new board starts with: the lowest free `Board <n>`, ignoring case.
pub(crate) fn next_board_name(view: Option<&BoardsView>) -> String {
    let taken: HashSet<String> = view
        .map_or(&[][..], |v| &v.boards)
        .iter()
        .map(|b| b.name.to_lowercase())
        .collect();
    let mut n = 1u32;
    while taken.contains(&format!("board {n}")) {
        n += 1;
    }
    format!("Board {n}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(id: &str, name: &str, agents: &[&str]) -> Board {
        Board {
            id: id.into(),
            name: name.into(),
            agents: agents.iter().map(|s| (*s).to_owned()).collect(),
            layout: BoardLayout::Side,
            focus: None,
        }
    }
    fn view(boards: Vec<Board>) -> BoardsView {
        BoardsView {
            next: u64::try_from(boards.len()).expect("few boards") + 1,
            boards,
            everything: LayoutState {
                layout: BoardLayout::Side,
                focus: None,
            },
        }
    }
    fn agents(spec: &[(&str, bool)]) -> Vec<LiveAgent> {
        spec.iter()
            .map(|(k, n)| LiveAgent {
                key: (*k).into(),
                needs: *n,
            })
            .collect()
    }
    fn jump(key: &str, board: &str, anchor: &str) -> NextJump {
        NextJump {
            key: key.into(),
            board: board.into(),
            anchor: anchor.into(),
        }
    }

    #[test]
    fn needs_you_local_and_remote() {
        let local = |d| needs_you(AgentState::Local { displayed: d });
        assert!(local("needs-approval"));
        assert!(local("likely-stuck"));
        assert!(!local("awaiting-input"));
        assert!(!local("working"));
        assert!(!local("stopped"));
        assert!(needs_you(AgentState::Remote { state: "approval" }));
        for s in ["busy", "idle", "error", "offline", "silent", "checking"] {
            assert!(!needs_you(AgentState::Remote { state: s }));
        }
    }

    #[test]
    fn agents_on_everything_and_board() {
        assert_eq!(
            agents_on(None, &["l2", "l1", "rs:n:t"]),
            ["l2", "l1", "rs:n:t"]
        );
        let b = board("b1", "Fixes", &["rs:n:t", "gone", "l1", "l1"]);
        assert_eq!(
            agents_on(Some(&b), &["l1", "l2", "rs:n:t"]),
            ["rs:n:t", "l1"]
        );
        assert_eq!(
            agents_on(Some(&board("b2", "Empty", &[])), &["l1"]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn tab_dot() {
        let live = agents(&[("l1", false), ("l2", true)]);
        assert!(!board_has_needs(Some(&board("b1", "A", &["l1"])), &live));
        assert!(board_has_needs(Some(&board("b2", "B", &["l2"])), &live));
        assert!(!board_has_needs(
            Some(&board("b3", "C", &["gone"])),
            &agents(&[("gone", false)])
        ));
        assert!(board_has_needs(None, &live));
        assert!(!board_has_needs(None, &agents(&[("l1", false)])));
    }

    #[test]
    fn layout_of() {
        let v = BoardsView {
            next: 2,
            boards: vec![Board {
                layout: BoardLayout::Focus,
                focus: Some("l1".into()),
                ..board("b1", "A", &["l1"])
            }],
            everything: LayoutState {
                layout: BoardLayout::Grid4,
                focus: None,
            },
        };
        let st = |l, f: Option<&str>| LayoutState {
            layout: l,
            focus: f.map(Into::into),
        };
        assert_eq!(
            board_layout_of(Some(&v), "b1"),
            st(BoardLayout::Focus, Some("l1"))
        );
        assert_eq!(
            board_layout_of(Some(&v), EVERYTHING),
            st(BoardLayout::Grid4, None)
        );
        assert_eq!(
            board_layout_of(Some(&v), "b9"),
            st(BoardLayout::Grid4, None)
        );
        assert_eq!(board_layout_of(None, "b1"), st(BoardLayout::Side, None));
        assert_eq!(BoardLayout::from_id("grid4"), Some(BoardLayout::Grid4));
        let labels: Vec<&str> = BOARD_LAYOUTS.iter().map(|l| l.label()).collect();
        assert_eq!(
            labels,
            ["Side by side", "Grid of four", "Focus one", "Free"]
        );
    }

    fn nv() -> (BoardsView, Vec<LiveAgent>) {
        (
            view(vec![
                board("b1", "A", &["a1", "a2"]),
                board("b2", "B", &["b1"]),
            ]),
            agents(&[("a1", false), ("a2", true), ("b1", true), ("x", true)]),
        )
    }

    #[test]
    fn next_none_when_nothing_needs() {
        let (v, _) = nv();
        assert_eq!(
            next_needing_you(
                Some(&v),
                "b1",
                &agents(&[("a1", false), ("x", false)]),
                None
            ),
            None
        );
        assert_eq!(next_needing_you(Some(&v), "b1", &[], None), None);
    }

    #[test]
    fn next_starts_on_shown_board() {
        let (v, live) = nv();
        assert_eq!(
            next_needing_you(Some(&v), "b2", &live, None),
            Some(jump("b1", "b2", "b2"))
        );
        assert_eq!(
            next_needing_you(Some(&v), "b1", &live, None),
            Some(jump("a2", "b1", "b1"))
        );
    }

    #[test]
    fn next_walks_and_wraps() {
        let (v, live) = nv();
        let mut cur = "b1".to_owned();
        let mut last: Option<NextJump> = None;
        let mut seen = Vec::new();
        for _ in 0..5 {
            let j = next_needing_you(Some(&v), &cur, &live, last.as_ref()).expect("a jump");
            seen.push(format!("{}@{}", j.key, j.board));
            cur.clone_from(&j.board);
            last = Some(j);
        }
        assert_eq!(seen, ["a2@b1", "b1@b2", "x@all", "a2@all", "b1@all"]);
    }

    #[test]
    fn next_skips_last_unless_only() {
        let (v, _) = nv();
        let two = agents(&[("a1", true), ("a2", true)]);
        let first = next_needing_you(Some(&v), "b1", &two, None);
        assert_eq!(first.as_ref().map(|j| j.key.as_str()), Some("a1"));
        let second = next_needing_you(Some(&v), "b1", &two, first.as_ref());
        assert_eq!(second.map(|j| j.key), Some("a2".into()));
        let one = agents(&[("a1", false), ("a2", true)]);
        let only = next_needing_you(Some(&v), "b1", &one, None);
        assert_eq!(next_needing_you(Some(&v), "b1", &one, only.as_ref()), only);
    }

    #[test]
    fn next_hand_switch_restarts() {
        let (v, live) = nv();
        let j = next_needing_you(Some(&v), "b1", &live, None);
        assert_eq!(
            next_needing_you(Some(&v), "b2", &live, j.as_ref()),
            Some(jump("b1", "b2", "b2"))
        );
    }

    #[test]
    fn next_stays_on_shown_board() {
        let shared = view(vec![board("b1", "A", &["s"]), board("b2", "B", &["s"])]);
        assert_eq!(
            next_needing_you(Some(&shared), "b2", &agents(&[("s", true)]), None),
            Some(jump("s", "b2", "b2"))
        );
    }

    #[test]
    fn next_from_everything() {
        let (v, _) = nv();
        let live = agents(&[("x", true), ("b1", true), ("a2", true)]);
        assert_eq!(
            next_needing_you(Some(&v), EVERYTHING, &live, None),
            Some(jump("x", "all", "all"))
        );
    }

    #[test]
    fn next_removed_or_unloaded_board_is_everything() {
        let (v, live) = nv();
        assert_eq!(
            next_needing_you(Some(&v), "b9", &live, None).map(|j| j.board),
            Some("all".into())
        );
        assert_eq!(
            next_needing_you(None, "b1", &agents(&[("l1", true)]), None),
            Some(jump("l1", "all", "all"))
        );
    }

    #[test]
    fn next_answered_agent_drops_out() {
        let (v, _) = nv();
        let live = agents(&[("a1", false), ("a2", false), ("b1", true), ("x", true)]);
        let j = jump("a2", "b1", "b1");
        assert_eq!(
            next_needing_you(Some(&v), "b1", &live, Some(&j)).map(|j| j.key),
            Some("b1".into())
        );
    }

    const ON: [&str; 5] = ["l1", "gone", "rs:n1:t1", "rs:n1:t2", "rs:n2:t3"];
    fn spoke(node: &str, (answering, tasks_read): (bool, bool)) -> PruneSpoke {
        PruneSpoke {
            node: node.into(),
            answering,
            tasks_read,
        }
    }
    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn prune_drops_gone() {
        let live = live_for_prune(
            &["l1"],
            Some(&["rs:n1:t1"]),
            &[spoke("n1", (true, true))],
            &ON,
        );
        assert_eq!(sorted(live), ["l1", "rs:n1:t1", "rs:n2:t3"]);
    }

    #[test]
    fn prune_keeps_all_remote_when_unread() {
        assert_eq!(
            sorted(live_for_prune(&["l1"], None, &[], &ON)),
            ["l1", "rs:n1:t1", "rs:n1:t2", "rs:n2:t3"]
        );
    }

    #[test]
    fn prune_keeps_silent_computer() {
        assert_eq!(
            live_for_prune(&[], Some(&[]), &[], &["rs:n1:t1"]),
            ["rs:n1:t1"]
        );
        assert_eq!(
            live_for_prune(&[], Some(&[]), &[spoke("n1", (false, true))], &["rs:n1:t1"]),
            ["rs:n1:t1"]
        );
    }

    #[test]
    fn prune_keeps_unread_task_list() {
        let live = live_for_prune(
            &[],
            Some(&[]),
            &[spoke("n1", (true, false)), spoke("n2", (true, true))],
            &ON,
        );
        assert_eq!(sorted(live), ["rs:n1:t1", "rs:n1:t2"]);
    }

    #[test]
    fn board_names() {
        let v = view(vec![board("b1", "Fixes", &[])]);
        assert!(board_name_problem(Some(&v), "   ", None).is_some());
        assert!(board_name_problem(Some(&v), &"x".repeat(41), None).is_some());
        assert!(board_name_problem(Some(&v), &"x".repeat(40), None).is_none());
        assert!(board_name_problem(Some(&v), "a\u{7}b", None).is_some());
        assert_eq!(
            board_name_problem(Some(&v), " fixes ", None),
            Some("Another board already has that name.")
        );
        assert!(board_name_problem(Some(&v), "FIXES", Some("b1")).is_none());
        assert_eq!(next_board_name(None), "Board 1");
        let two = view(vec![
            board("b1", "board 1", &[]),
            board("b2", "Board 3", &[]),
        ]);
        assert_eq!(next_board_name(Some(&two)), "Board 2");
    }

    #[test]
    fn golden() {
        let v = view(vec![
            board("b1", "Fixes", &[]),
            board("b2", "\u{c9}t\u{c9}", &[]),
        ]);
        let mut n = 0;
        for c in crate::areas::fleet::model::golden::cases() {
            let got = match c.f.as_str() {
                "boardNameProblem" => board_name_problem(Some(&v), &c.args[0], None)
                    .unwrap_or("<none>")
                    .to_owned(),
                _ => continue,
            };
            assert_eq!(got, c.expected, "{} {:?}", c.f, c.args);
            n += 1;
        }
        assert!(n >= 5, "boards golden cases missing");
    }
}
