// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind the Fleet button and lane card backfill (port of `desktop/renderer/fleet_dock_model.ts`).
//!
//! 1. [`fleet_button_action`]: what a Fleet button press does, reading what is on screen first.
//! 2. Lane card backfill: [`seed_tail`] decides which transcript records are new to a card, [`pick_follows`] caps
//!    the watch streams so they never starve the status poll and the chat stream.

use super::{clip_utf16, fold_ws, js_trim};

/// The grid dock: not built, minimized to its status-bar pill, or shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GridState {
    /// Not built.
    None,
    /// Built, minimized to its pill.
    Minimized,
    /// Built and shown.
    Shown,
}

/// Which view the user pinned to open first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FleetHome {
    /// The grid.
    Grid,
    /// The orbit.
    Orbit,
}

/// What a Fleet button press does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FleetButtonAction {
    /// Bring a minimized grid back.
    RestoreGrid,
    /// Open the grid.
    OpenGrid,
    /// Close the grid.
    CloseGrid,
    /// Open the orbit.
    OpenOrbit,
    /// Close the orbit.
    CloseOrbit,
}

/// What is on screen when the Fleet button is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FleetSurfaces {
    /// The pinned view.
    pub(crate) home: FleetHome,
    /// The grid dock's state.
    pub(crate) grid: GridState,
    /// The orbit is open.
    pub(crate) orbit: bool,
}

/// A minimized grid always comes back; a shown surface toggles closed (the orbit first, it covers the grid); only
/// with nothing up does the pin choose what opens.
pub(crate) fn fleet_button_action(s: FleetSurfaces) -> FleetButtonAction {
    match (s.grid, s.orbit) {
        (GridState::Minimized, _) => FleetButtonAction::RestoreGrid,
        (_, true) => FleetButtonAction::CloseOrbit,
        (GridState::Shown, false) => FleetButtonAction::CloseGrid,
        (GridState::None, false) => match s.home {
            FleetHome::Grid => FleetButtonAction::OpenGrid,
            FleetHome::Orbit => FleetButtonAction::OpenOrbit,
        },
    }
}

/// The lane states with a turn running.
pub(crate) fn lane_busy(status: &str) -> bool {
    matches!(status, "working" | "needs-approval")
}

/// What [`should_follow`] reads about one card.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FollowState<'a> {
    /// The card is on screen.
    pub(crate) card: bool,
    /// The card owns the lane's stream itself.
    pub(crate) streaming: bool,
    /// The main composer drives the lane.
    pub(crate) promoted: bool,
    /// The lane's status word.
    pub(crate) status: &'a str,
}

/// Whether a card should hold a follow (the lane's read-only watch stream) open: on screen, not streaming itself,
/// not stopped, and promoted or busy.
pub(crate) fn should_follow(s: FollowState<'_>) -> bool {
    s.card && !s.streaming && s.status != "stopped" && (s.promoted || lane_busy(s.status))
}

/// At most this many automatic follows at once (the browser has six connections to the engine for everything).
pub(crate) const FOLLOW_MAX: usize = 2;

/// A lane that wants a follow, with what ranks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FollowCandidate {
    /// Lane id.
    pub(crate) id: String,
    /// The main composer drives it.
    pub(crate) promoted: bool,
    /// Its card is inside the dock's visible area.
    pub(crate) visible: bool,
    /// It holds a watch now (keeps it among equals).
    pub(crate) following: bool,
    /// Last activity, epoch ms.
    pub(crate) last_activity_at: i64,
}

/// Which candidates get a watch, in rank order: promoted, then visible, then already following, then most recent
/// activity; at most `cap` (use [`FOLLOW_MAX`]).
pub(crate) fn pick_follows(cands: &[FollowCandidate], cap: usize) -> Vec<String> {
    let mut rank: Vec<&FollowCandidate> = cands.iter().collect();
    rank.sort_by(|a, b| {
        b.promoted
            .cmp(&a.promoted)
            .then(b.visible.cmp(&a.visible))
            .then(b.following.cmp(&a.following))
            .then(b.last_activity_at.cmp(&a.last_activity_at))
    });
    rank.into_iter().take(cap).map(|c| c.id.clone()).collect()
}

/// A transcript or card turn's role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// The user's prompt.
    User,
    /// The agent's reply.
    Assistant,
}

impl Role {
    /// The wire word (`user`, `assistant`).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// A recorded tool call (the fields the pure rules read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeedTool {
    /// Tool name.
    pub(crate) name: String,
    /// Title the engine writes into a `[ran: ...]` line.
    pub(crate) detail: String,
}

/// One record of the engine's lane transcript (`/api/fleet/transcript`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeedRecord {
    /// Role.
    pub(crate) role: Role,
    /// Text as recorded.
    pub(crate) text: String,
    /// Tool records (empty when none).
    pub(crate) tools: Vec<SeedTool>,
    /// Error message, if the turn ended in error.
    pub(crate) error: Option<String>,
}

/// A turn already on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardTurn {
    /// Role.
    pub(crate) role: Role,
    /// Text the card shows.
    pub(crate) text: String,
    /// A followed reply folded before the card saw all of it: its text cannot identify it.
    pub(crate) partial: bool,
}

/// How many leading characters (UTF-16 units) of a turn identify it.
pub(crate) const KEY_CHARS: usize = 120;
const RAN_TITLES_MAX: usize = 40;
const RAN_TITLE_CHARS: usize = 160;
const ERROR_MARK: &str = "[turn ended in error: ";

/// `/^\[ran: [^\n]*\]$/` on one line.
fn ran_line(l: &str) -> bool {
    l.len() >= 7 && l.starts_with("[ran: ") && l.ends_with(']') && !l.contains('\n')
}

/// Removes `/\n?\[turn ended in error: [\s\S]*\]$/`.
fn strip_error_tail(s: &str) -> &str {
    match s.find(ERROR_MARK) {
        Some(i) if s.ends_with(']') && s.len() > i + ERROR_MARK.len() => {
            let start = if s[..i].ends_with('\n') { i - 1 } else { i };
            &s[..start]
        }
        _ => s,
    }
}

/// A tool title as the engine writes it into a `[ran: ...]` line: one line, whitespace folded, clipped.
pub(crate) fn ran_title(title: &str) -> String {
    clip_utf16(js_trim(&fold_ws(title)), RAN_TITLE_CHARS).to_owned()
}

/// An assistant text whose leading `[ran: ...]` block has ONE line per call (older engines wrote multi-line titles
/// raw). Unchanged when there are no titled records or the text does not start with their raw block.
pub(crate) fn fold_ran_block(text: &str, tools: &[SeedTool]) -> String {
    let titled: Vec<&SeedTool> = tools
        .iter()
        .filter(|t| !t.detail.is_empty())
        .take(RAN_TITLES_MAX)
        .collect();
    if titled.is_empty() {
        return text.to_owned();
    }
    let block = |title: &dyn Fn(&str) -> String| {
        titled.iter().fold(String::new(), |mut s, t| {
            s.push_str("[ran: ");
            s.push_str(&title(&t.detail));
            s.push_str("]\n");
            s
        })
    };
    let mut raw = block(&|d| clip_utf16(d, RAN_TITLE_CHARS).to_owned());
    // A turn with no prose was trimmed to end on its last title, without the newline.
    let rest = if let Some(r) = text.strip_prefix(raw.as_str()) {
        r
    } else {
        raw.pop();
        if text == raw {
            ""
        } else {
            return text.to_owned();
        }
    };
    let mut out = block(&ran_title);
    out.push_str(rest);
    out
}

/// An assistant text without its leading `[ran: ...]` lines, when the turn has tool records.
fn strip_ran(text: &str, tools: &[SeedTool]) -> String {
    if tools.is_empty() {
        return text.to_owned();
    }
    let folded = fold_ran_block(text, tools);
    let lines: Vec<&str> = folded.split('\n').skip_while(|l| ran_line(l)).collect();
    lines.join("\n")
}

/// An assistant record's text as the card shows it: no `[ran: ...]` prefix (chips) and no error tail.
pub(crate) fn seed_text(r: &SeedRecord) -> String {
    if r.role != Role::Assistant {
        return r.text.clone();
    }
    let text = strip_ran(&r.text, &r.tools);
    let text = if r.error.as_deref().is_some_and(|e| !e.is_empty()) {
        strip_error_tail(&text)
    } else {
        &text
    };
    js_trim(text).to_owned()
}

/// Strips one of `words`, a space, then one or more ASCII digits, from the end.
fn strip_count_word<'s>(s: &'s str, words: &[&str]) -> Option<&'s str> {
    let s = words
        .iter()
        .find_map(|w| s.strip_suffix(w))?
        .strip_suffix(' ')?;
    let d = s.trim_end_matches(|c: char| c.is_ascii_digit());
    (d.len() < s.len()).then_some(d)
}

/// Removes `/\n\[attached \d+ images?\]$/`.
fn strip_attached(s: &str) -> Option<&str> {
    strip_count_word(s.strip_suffix(']')?, &["images", "image"])?.strip_suffix("\n[attached ")
}

/// Removes `/ \[\d+ (?:images?|files?)(?:, \d+ files?)?\]$/`.
fn strip_drained(s: &str) -> Option<&str> {
    let b = s.strip_suffix(']')?;
    let head = |b: &'_ str| -> Option<usize> {
        let r = strip_count_word(b, &["images", "image", "files", "file"])?.strip_suffix(" [")?;
        Some(r.len())
    };
    let with_files = strip_count_word(b, &["files", "file"])
        .and_then(|x| x.strip_suffix(", "))
        .and_then(head);
    with_files.or_else(|| head(b)).map(|n| &s[..n])
}

/// A turn's identity for matching a card turn against a transcript record, or `None` when it has no text.
pub(crate) fn turn_key(role: Role, text: &str) -> Option<String> {
    let s: String = match role {
        Role::Assistant => {
            let kept: Vec<&str> = text.split('\n').filter(|l| !ran_line(l)).collect();
            strip_error_tail(&kept.join("\n")).to_owned()
        }
        Role::User => {
            let s = strip_attached(text).unwrap_or(text);
            strip_drained(s).unwrap_or(s).to_owned()
        }
    };
    let s = s
        .strip_suffix("\u{2026}[truncated]")
        .or_else(|| s.strip_suffix('\u{2026}'))
        .unwrap_or(&s);
    let s = clip_utf16(js_trim(&fold_ws(s)), KEY_CHARS).to_owned();
    (!s.is_empty()).then(|| format!("{}:{s}", role.as_str()))
}

/// Which transcript records are NEW to a card: the index into `seed` from which to append, or `None` when the card
/// has turns but none can be found (append nothing rather than paint a turn twice). Anchors on the card's last keyed
/// turn found in the transcript (its last occurrence whose previous turn also matches); unkeyed card turns after it
/// each skip the next record of their role.
pub(crate) fn seed_tail(local: &[CardTurn], seed: &[SeedRecord]) -> Option<usize> {
    if local.is_empty() {
        return Some(0);
    }
    let keys: Vec<Option<String>> = seed
        .iter()
        .map(|r| match r.role {
            Role::Assistant => turn_key(r.role, &strip_ran(&r.text, &r.tools)),
            Role::User => turn_key(r.role, &r.text),
        })
        .collect();
    let own: Vec<Option<String>> = local
        .iter()
        .map(|t| {
            if t.partial {
                None
            } else {
                turn_key(t.role, &t.text)
            }
        })
        .collect();
    let fits = |i: usize, j: usize| -> bool {
        i == 0
            || j == 0
            || match &own[i - 1] {
                None => seed[j - 1].role == local[i - 1].role,
                o => keys[j - 1] == *o,
            }
    };
    for i in (0..local.len()).rev() {
        let Some(key) = &own[i] else { continue };
        let mut found = None;
        for j in (0..keys.len()).rev() {
            if keys[j].as_ref() == Some(key) && fits(i, j) {
                found = Some(j);
                break;
            }
        }
        let Some(j) = found else { continue };
        let mut k = j + 1;
        for n in i + 1..local.len() {
            if own[n].is_none() && k < seed.len() && seed[k].role == local[n].role {
                k += 1;
            }
        }
        return Some(k);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act((home, grid, orbit): (FleetHome, GridState, bool)) -> FleetButtonAction {
        fleet_button_action(FleetSurfaces { home, grid, orbit })
    }

    #[test]
    fn button_minimized_comes_back() {
        use FleetHome::{Grid, Orbit};
        let m = GridState::Minimized;
        assert_eq!(act((Grid, m, false)), FleetButtonAction::RestoreGrid);
        assert_eq!(act((Orbit, m, false)), FleetButtonAction::RestoreGrid);
        assert_eq!(act((Orbit, m, true)), FleetButtonAction::RestoreGrid);
    }

    #[test]
    fn button_shown_toggles_closed() {
        use FleetHome::{Grid, Orbit};
        assert_eq!(
            act((Grid, GridState::Shown, false)),
            FleetButtonAction::CloseGrid
        );
        assert_eq!(
            act((Orbit, GridState::Shown, false)),
            FleetButtonAction::CloseGrid
        );
        assert_eq!(
            act((Orbit, GridState::None, true)),
            FleetButtonAction::CloseOrbit
        );
        assert_eq!(
            act((Grid, GridState::Shown, true)),
            FleetButtonAction::CloseOrbit
        );
        assert_eq!(
            act((Grid, GridState::None, false)),
            FleetButtonAction::OpenGrid
        );
        assert_eq!(
            act((Orbit, GridState::None, false)),
            FleetButtonAction::OpenOrbit
        );
    }

    #[test]
    fn follow_rules() {
        let base = FollowState {
            card: true,
            streaming: false,
            promoted: false,
            status: "working",
        };
        assert!(should_follow(base));
        assert!(should_follow(FollowState {
            status: "needs-approval",
            ..base
        }));
        assert!(should_follow(FollowState {
            status: "awaiting-input",
            promoted: true,
            ..base
        }));
        assert!(!should_follow(FollowState {
            streaming: true,
            ..base
        }));
        assert!(!should_follow(FollowState {
            card: false,
            ..base
        }));
        assert!(!should_follow(FollowState {
            status: "awaiting-input",
            ..base
        }));
        assert!(!should_follow(FollowState {
            status: "stopped",
            promoted: true,
            ..base
        }));
        let busy: Vec<&str> = [
            "working",
            "needs-approval",
            "awaiting-input",
            "starting",
            "error",
            "stopped",
        ]
        .into_iter()
        .filter(|s| lane_busy(s))
        .collect();
        assert_eq!(busy, ["working", "needs-approval"]);
    }

    fn c(id: &str, at: i64, (promoted, visible, following): (bool, bool, bool)) -> FollowCandidate {
        FollowCandidate {
            id: id.into(),
            promoted,
            visible,
            following,
            last_activity_at: at,
        }
    }
    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn pick_follows_cap() {
        let many: Vec<_> = (0..12)
            .map(|i| c(&format!("l{i}"), i, (false, false, false)))
            .collect();
        assert_eq!(FOLLOW_MAX, 2);
        assert_eq!(pick_follows(&many, FOLLOW_MAX).len(), 2);
        assert_eq!(pick_follows(&many, 5).len(), 5);
        assert_eq!(pick_follows(&many, 0).len(), 0);
        assert_eq!(
            pick_follows(&[c("a", 1, (false, false, false))], FOLLOW_MAX).len(),
            1
        );
    }

    #[test]
    fn pick_follows_rank() {
        let lanes = [
            c("old-visible", 1, (false, true, false)),
            c("newest", 99, (false, false, false)),
            c("promoted", 0, (true, false, false)),
            c("new-visible", 50, (false, true, false)),
        ];
        assert_eq!(pick_follows(&lanes, 1), ["promoted"]);
        assert_eq!(sorted(pick_follows(&lanes, 2)), ["new-visible", "promoted"]);
        assert_eq!(
            sorted(pick_follows(&lanes, 3)),
            ["new-visible", "old-visible", "promoted"]
        );
        let plain: Vec<_> = lanes
            .iter()
            .filter(|l| !l.visible && !l.promoted)
            .cloned()
            .collect();
        assert_eq!(pick_follows(&plain, 1), ["newest"]);
        assert_eq!(
            pick_follows(
                &[
                    c("held", 1, (false, false, true)),
                    c("fresh", 9, (false, false, false))
                ],
                1
            ),
            ["held"]
        );
        assert_eq!(
            pick_follows(
                &[
                    c("held", 1, (false, false, true)),
                    c("seen", 0, (false, true, false))
                ],
                1
            ),
            ["seen"]
        );
        let l = [
            c("a", 3, (false, false, true)),
            c("b", 2, (false, false, true)),
            c("c", 1, (false, false, false)),
        ];
        assert_eq!(sorted(pick_follows(&l, FOLLOW_MAX)), ["a", "b"]);
        assert_eq!(sorted(pick_follows(&l[1..], FOLLOW_MAX)), ["b", "c"]);
    }

    fn tool(name: &str, detail: &str) -> SeedTool {
        SeedTool {
            name: name.into(),
            detail: detail.into(),
        }
    }
    fn rec(role: Role, text: &str, tools: Vec<SeedTool>, error: Option<&str>) -> SeedRecord {
        SeedRecord {
            role,
            text: text.into(),
            tools,
            error: error.map(Into::into),
        }
    }
    const HEREDOC: &str = "$ cat > /tmp/qa.mjs <<'EOF'\nconst a = 1;\nEOF";
    fn heredoc_tools() -> Vec<SeedTool> {
        vec![
            tool("bash", "$ ls"),
            tool("bash", HEREDOC),
            tool("bash", "$ cd desktop && bun test"),
            tool("read", "Viewing activate state"),
        ]
    }
    fn old_text() -> String {
        format!(
            "[ran: $ ls]\n[ran: {HEREDOC}]\n[ran: $ cd desktop && bun test]\n[ran: Viewing activate state]\nAll four checks pass."
        )
    }

    #[test]
    fn multi_line_title_becomes_chips() {
        let t = heredoc_tools();
        assert_eq!(
            seed_text(&rec(Role::Assistant, &old_text(), t.clone(), None)),
            "All four checks pass."
        );
        let only = old_text().replace("\nAll four checks pass.", "");
        assert_eq!(seed_text(&rec(Role::Assistant, &only, t.clone(), None)), "");
        assert_eq!(
            ran_title(HEREDOC),
            "$ cat > /tmp/qa.mjs <<'EOF' const a = 1; EOF"
        );
        let mut new_text: String = t
            .iter()
            .map(|x| ["[ran: ", &ran_title(&x.detail), "]\n"].concat())
            .collect();
        new_text.push_str("All four checks pass.");
        assert_eq!(
            seed_text(&rec(Role::Assistant, &new_text, t.clone(), None)),
            "All four checks pass."
        );
        let local = [u("check it"), a("All four checks pass.")];
        let seed = [
            rec(Role::User, "check it", vec![], None),
            rec(Role::Assistant, &old_text(), t, None),
            su("next"),
        ];
        assert_eq!(seed_tail(&local, &seed), Some(2));
    }

    #[test]
    fn seed_text_and_turn_key() {
        let r = rec(
            Role::Assistant,
            "[ran: bash]\n[ran: edit app.py]\nFixed it.\n[turn ended in error: boom]",
            vec![tool("bash", "bash")],
            Some("boom"),
        );
        assert_eq!(seed_text(&r), "Fixed it.");
        assert_eq!(
            seed_text(&rec(Role::Assistant, "[ran: bash]\nHi", vec![], None)),
            "[ran: bash]\nHi"
        );
        assert_eq!(
            seed_text(&rec(Role::User, "[ran: x]", vec![], None)),
            "[ran: x]"
        );
        let k = |r, t: &str| turn_key(r, t);
        assert_eq!(
            k(Role::Assistant, "Fixed it."),
            k(
                Role::Assistant,
                "[ran: bash]\n Fixed   it.\n[turn ended in error: boom]"
            )
        );
        assert_eq!(
            k(Role::User, "look at this"),
            k(Role::User, "look at this\n[attached 2 images]")
        );
        let long = "x".repeat(200);
        assert_eq!(
            k(
                Role::User,
                &format!("{}\u{2026} [1 image, 2 files]", &long[..140])
            ),
            k(Role::User, &long)
        );
        assert_eq!(
            k(Role::Assistant, &format!("{long}\u{2026}[truncated]")),
            k(Role::Assistant, &long)
        );
        assert_ne!(k(Role::User, "hi"), k(Role::Assistant, "hi"));
        assert_eq!(k(Role::Assistant, ""), None);
        assert_eq!(k(Role::Assistant, "[turn ended in error: boom]"), None);
    }

    fn u(t: &str) -> CardTurn {
        CardTurn {
            role: Role::User,
            text: t.into(),
            partial: false,
        }
    }
    fn a(t: &str) -> CardTurn {
        CardTurn {
            role: Role::Assistant,
            text: t.into(),
            partial: false,
        }
    }
    fn ap(t: &str) -> CardTurn {
        CardTurn {
            role: Role::Assistant,
            text: t.into(),
            partial: true,
        }
    }
    fn su(t: &str) -> SeedRecord {
        rec(Role::User, t, vec![], None)
    }
    fn sa(t: &str) -> SeedRecord {
        rec(Role::Assistant, t, vec![], None)
    }

    #[test]
    fn seed_tail_cases() {
        assert_eq!(seed_tail(&[], &[su("p1"), sa("r1")]), Some(0));
        assert_eq!(seed_tail(&[], &[]), Some(0));
        assert_eq!(
            seed_tail(&[u("p1"), a("r1")], &[su("p1"), sa("[ran: bash]\nr1")]),
            Some(2)
        );
        assert_eq!(
            seed_tail(
                &[u("p1"), a("r1")],
                &[su("p1"), sa("r1"), su("p2 from another client"), sa("r2")]
            ),
            Some(2)
        );
        assert_eq!(
            seed_tail(
                &[u("p1"), a("r1"), u("p2")],
                &[su("p1"), sa("r1"), su("p2")]
            ),
            Some(3)
        );
        assert_eq!(
            seed_tail(&[u("p1"), ap("half of r1")], &[su("p1"), sa("all of r1")]),
            Some(2)
        );
        assert_eq!(
            seed_tail(
                &[u("p1"), ap("half of r1")],
                &[su("p1"), sa("all of r1"), su("p2"), sa("r2")]
            ),
            Some(2)
        );
        assert_eq!(
            seed_tail(
                &[u("p1"), a("")],
                &[su("p1"), sa("[turn ended in error: boom]"), su("p2")]
            ),
            Some(2)
        );
        let seed = [
            su("p1"),
            sa("Done."),
            su("p2 from another client"),
            sa("Done."),
        ];
        assert_eq!(seed_tail(&[u("p1"), a("Done.")], &seed), Some(2));
        assert_eq!(
            seed_tail(
                &[u("p1"), a("Done."), u("p2 from another client"), a("Done.")],
                &seed
            ),
            Some(4)
        );
        assert_eq!(
            seed_tail(
                &[u("p1"), a("r1"), u("refused prompt")],
                &[su("p1"), sa("r1"), su("p2"), sa("r2")]
            ),
            Some(2)
        );
        assert_eq!(
            seed_tail(&[u("old"), a("old reply")], &[su("p9"), sa("r9")]),
            None
        );
        assert_eq!(
            seed_tail(
                &[u("p0"), a("r0"), u("p1"), a("r1")],
                &[sa("r1"), su("p2"), sa("r2")]
            ),
            Some(1)
        );
    }

    #[test]
    fn golden() {
        let role = |s: &str| {
            if s == "user" {
                Role::User
            } else {
                Role::Assistant
            }
        };
        let mut n = 0;
        for c in crate::areas::fleet::model::golden::cases() {
            let got = match c.f.as_str() {
                "turnKey" => {
                    turn_key(role(&c.args[0]), &c.args[1]).unwrap_or_else(|| "<none>".into())
                }
                "ranTitle" => ran_title(&c.args[0]),
                "seedText" => {
                    let tools = c.args[3..].iter().map(|d| tool("t", d)).collect();
                    let err = (!c.args[2].is_empty()).then_some(c.args[2].as_str());
                    seed_text(&rec(role(&c.args[0]), &c.args[1], tools, err))
                }
                _ => continue,
            };
            assert_eq!(got, c.expected, "{} {:?}", c.f, c.args);
            n += 1;
        }
        assert!(n > 10, "dock golden cases missing");
    }
}
