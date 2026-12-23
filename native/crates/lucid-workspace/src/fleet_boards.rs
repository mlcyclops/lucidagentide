// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/fleet_boards.ts` (P-FLEET-BOARDS.1, ADR-0601): the Fleet window's boards, owned
//! by the engine. A board is a named set of agents with a layout. An agent key is a local lane id, or
//! `rs:<node>:<task>` for an agent on another computer, and one agent may sit on several boards.
//! "Everything" (id `all`) is virtual, so only its layout and focus are stored.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use lucid_base::atomic_file::{with_retry, write_atomic};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::fsread::read_text;
use crate::js::{js_trim, parse_json_lenient};

/// How a board lays its agents out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum BoardLayout {
    /// `side`.
    #[default]
    Side,
    /// `grid4`.
    Grid4,
    /// `focus`.
    Focus,
    /// `free`.
    Free,
}

impl BoardLayout {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "side" => Some(Self::Side),
            "grid4" => Some(Self::Grid4),
            "focus" => Some(Self::Focus),
            "free" => Some(Self::Free),
            _ => None,
        }
    }
}

/// A named set of agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct Board {
    /// `b<n>`.
    pub id: String,
    /// Trimmed, unique ignoring case.
    pub name: String,
    /// Agent keys in order.
    pub agents: Vec<String>,
    /// Layout.
    pub layout: BoardLayout,
    /// An agent of this board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
}

/// The stored part of the virtual "Everything" board.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct Everything {
    /// Layout.
    pub layout: BoardLayout,
    /// Any agent key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
}

/// The file format version, serialized as `1`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a unit marker")]
pub struct V1;

impl Serialize for V1 {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(1)
    }
}

/// Every board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct Boards {
    /// Format version.
    pub v: V1,
    /// The next board id number; only climbs.
    pub next: u64,
    /// The boards in order.
    pub boards: Vec<Board>,
    /// The "Everything" board.
    pub everything: Everything,
}

impl Default for Boards {
    /// The empty store (TS `emptyBoards`).
    fn default() -> Self {
        Self {
            v: V1,
            next: 1,
            boards: Vec::new(),
            everything: Everything::default(),
        }
    }
}

/// The id of the virtual board of every live agent.
pub const EVERYTHING_ID: &str = "all";
/// Most boards.
pub const MAX_BOARDS: usize = 24;
/// Most agents on one board.
pub const MAX_BOARD_AGENTS: usize = 200;
/// Longest board name, in characters.
pub const MAX_BOARD_NAME: usize = 40;
/// Longer than any lane id or `rs:<node>:<task>` key, in UTF-16 units.
const MAX_AGENT_KEY: usize = 256;
/// The stored file's name.
pub const BOARDS_FILE: &str = "fleet-boards.json";
/// Far above what the caps allow (about 4 MB).
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// Why a change or a request was refused. `Display` is the text shown to the user.
#[derive(Debug)]
#[non_exhaustive]
pub enum BoardsError {
    /// Blank name.
    NoName,
    /// Name over [`MAX_BOARD_NAME`].
    NameTooLong,
    /// Control or separator characters in a name.
    NameUnprintable,
    /// Another board has this name.
    NameTaken(String),
    /// Already [`MAX_BOARDS`].
    TooManyBoards,
    /// Unknown board id.
    NoBoard,
    /// A move target that is not an integer.
    BadPlace,
    /// A key that is not an agent key.
    NotAnAgent,
    /// Over [`MAX_BOARD_AGENTS`] on a board.
    TooManyAgents,
    /// Unknown layout.
    BadLayout,
    /// The file exists but is not a v1 store; it is left as it is.
    Unreadable,
    /// The request body is not an object.
    BodyNotObject,
    /// The body's `id` is not a board id.
    BadBoardId,
    /// The named body field is not an array.
    NotAList(&'static str),
    /// The named body field holds too many keys.
    ListTooLong(&'static str),
    /// The named body field holds a non-key.
    BadKey(&'static str),
    /// The file could not be read or written.
    Io(io::Error),
}

impl std::fmt::Display for BoardsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoName => f.write_str("Give the board a name."),
            Self::NameTooLong => write!(
                f,
                "A board name can be at most {MAX_BOARD_NAME} characters."
            ),
            Self::NameUnprintable => {
                f.write_str("A board name can only use letters, numbers, spaces and symbols.")
            }
            Self::NameTaken(name) => write!(f, "There is already a board named \"{name}\"."),
            Self::TooManyBoards => write!(
                f,
                "You can have at most {MAX_BOARDS} boards. Remove one to make room."
            ),
            Self::NoBoard => f.write_str("That board no longer exists."),
            Self::BadPlace => f.write_str("Pick a place in the board list to move it to."),
            Self::NotAnAgent => f.write_str("One of those is not an agent."),
            Self::TooManyAgents => write!(f, "A board can hold at most {MAX_BOARD_AGENTS} agents."),
            Self::BadLayout => f.write_str("That layout is not one of side, grid4, focus or free."),
            Self::Unreadable => write!(
                f,
                "Your boards file ({BOARDS_FILE}) could not be read, so no change was saved. It was left as it is; fix or move it, then try again."
            ),
            Self::BodyNotObject => f.write_str("The request must be an object."),
            Self::BadBoardId => f.write_str("id must be a board id."),
            Self::NotAList(field) => write!(f, "{field} must be a list of agent keys."),
            Self::ListTooLong(field) => {
                write!(f, "{field} can hold {MAX_BOARD_AGENTS} agents at most.")
            }
            Self::BadKey(field) => write!(f, "{field} holds something that is not an agent key."),
            Self::Io(e) => write!(f, "{BOARDS_FILE}: {e}"),
        }
    }
}

impl std::error::Error for BoardsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for BoardsError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Control characters and the line and paragraph separators (`\p{Cc}\p{Zl}\p{Zp}`).
fn unprintable(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Whether `key` can name an agent.
pub fn is_agent_key(key: &str) -> bool {
    !key.is_empty() && key.encode_utf16().count() <= MAX_AGENT_KEY && !key.contains(unprintable)
}

/// `^b[1-9]\d{0,8}$`, giving the number.
fn board_number(id: &str) -> Option<u64> {
    let digits = id.strip_prefix('b')?;
    let shaped =
        digits.len() <= 9 && !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit());
    if shaped { digits.parse().ok() } else { None }
}

/// The trimmed name, or why it cannot be one. Length counts characters.
fn check_name(raw: &str) -> Result<&str, BoardsError> {
    let name = js_trim(raw);
    if name.is_empty() {
        return Err(BoardsError::NoName);
    }
    if name.chars().count() > MAX_BOARD_NAME {
        return Err(BoardsError::NameTooLong);
    }
    if name.contains(unprintable) {
        return Err(BoardsError::NameUnprintable);
    }
    Ok(name)
}

fn name_taken(boards: &[Board], name: &str, except: Option<&str>) -> bool {
    let key = name.to_lowercase();
    boards
        .iter()
        .any(|b| Some(b.id.as_str()) != except && b.name.to_lowercase() == key)
}

fn with_board(
    s: &Boards,
    id: &str,
    change: impl FnOnce(&mut Board) -> Result<(), BoardsError>,
) -> Result<Boards, BoardsError> {
    let mut out = s.clone();
    let board = out
        .boards
        .iter_mut()
        .find(|b| b.id == id)
        .ok_or(BoardsError::NoBoard)?;
    change(board)?;
    drop_stray_focus(board);
    Ok(out)
}

/// A board's focus is kept only while that agent is on it.
fn drop_stray_focus(board: &mut Board) {
    if board
        .focus
        .as_ref()
        .is_some_and(|f| !board.agents.contains(f))
    {
        board.focus = None;
    }
}

/// A new, empty board at the end of the list.
///
/// # Errors
///
/// Too many boards, a bad name or a taken one.
pub fn create_board(s: &Boards, raw_name: &str) -> Result<Boards, BoardsError> {
    if s.boards.len() >= MAX_BOARDS {
        return Err(BoardsError::TooManyBoards);
    }
    let name = check_name(raw_name)?;
    if name_taken(&s.boards, name, None) {
        return Err(BoardsError::NameTaken(name.to_owned()));
    }
    let mut out = s.clone();
    out.boards.push(Board {
        id: format!("b{}", s.next),
        name: name.to_owned(),
        agents: Vec::new(),
        layout: BoardLayout::Side,
        focus: None,
    });
    out.next += 1;
    Ok(out)
}

/// Renames a board; it may change only the case of its own name.
///
/// # Errors
///
/// A bad or taken name, or an unknown board.
pub fn rename_board(s: &Boards, id: &str, raw_name: &str) -> Result<Boards, BoardsError> {
    let name = check_name(raw_name)?;
    if name_taken(&s.boards, name, Some(id)) {
        return Err(BoardsError::NameTaken(name.to_owned()));
    }
    with_board(s, id, |b| {
        name.clone_into(&mut b.name);
        Ok(())
    })
}

/// Removes only the board; its agents keep running and stay elsewhere.
///
/// # Errors
///
/// An unknown board.
pub fn remove_board(s: &Boards, id: &str) -> Result<Boards, BoardsError> {
    let mut out = s.clone();
    out.boards.retain(|b| b.id != id);
    if out.boards.len() == s.boards.len() {
        return Err(BoardsError::NoBoard);
    }
    Ok(out)
}

/// Moves a board to index `to` (a request number); a position past either end lands at that end.
///
/// # Errors
///
/// `to` is not an integer, or an unknown board.
pub fn move_board(s: &Boards, id: &str, to: f64) -> Result<Boards, BoardsError> {
    if !to.is_finite() || to.fract() != 0.0 {
        return Err(BoardsError::BadPlace);
    }
    let from = s
        .boards
        .iter()
        .position(|b| b.id == id)
        .ok_or(BoardsError::NoBoard)?;
    let mut out = s.clone();
    let board = out.boards.remove(from);
    // The number of indexes below `to` is `to` clamped to the list.
    let at = out
        .boards
        .iter()
        .zip(0u32..)
        .take_while(|&(_, i)| f64::from(i) < to)
        .count();
    out.boards.insert(at, board);
    Ok(out)
}

/// Adds agents to a board, in order, skipping ones already on it.
///
/// # Errors
///
/// A key that is not an agent key, an unknown board, or too many agents.
pub fn add_agents(s: &Boards, id: &str, keys: &[impl AsRef<str>]) -> Result<Boards, BoardsError> {
    if !keys.iter().all(|k| is_agent_key(k.as_ref())) {
        return Err(BoardsError::NotAnAgent);
    }
    with_board(s, id, |b| {
        let mut on_board: HashSet<String> = b.agents.iter().cloned().collect();
        for key in keys {
            if on_board.insert(key.as_ref().to_owned()) {
                b.agents.push(key.as_ref().to_owned());
                if b.agents.len() > MAX_BOARD_AGENTS {
                    return Err(BoardsError::TooManyAgents);
                }
            }
        }
        Ok(())
    })
}

/// Takes agents off a board (they keep running). A focus on one of them is dropped.
///
/// # Errors
///
/// An unknown board.
pub fn drop_agents(s: &Boards, id: &str, keys: &[impl AsRef<str>]) -> Result<Boards, BoardsError> {
    let gone: HashSet<&str> = keys.iter().map(AsRef::as_ref).collect();
    with_board(s, id, |b| {
        b.agents.retain(|k| !gone.contains(k.as_str()));
        Ok(())
    })
}

/// Sets a board's (or Everything's) layout. A focus not on the board is dropped; Everything holds
/// every live agent, so any agent key may be its focus.
///
/// # Errors
///
/// An unknown layout or board.
pub fn set_layout(
    s: &Boards,
    id: &str,
    layout: &str,
    focus: Option<&str>,
) -> Result<Boards, BoardsError> {
    let layout = BoardLayout::from_name(layout).ok_or(BoardsError::BadLayout)?;
    if id == EVERYTHING_ID {
        let mut out = s.clone();
        out.everything = Everything {
            layout,
            focus: focus.filter(|f| is_agent_key(f)).map(str::to_owned),
        };
        return Ok(out);
    }
    with_board(s, id, |b| {
        b.layout = layout;
        b.focus = focus.map(str::to_owned);
        Ok(())
    })
}

/// Forgets agents that are no longer live: off every board, and off every focus.
pub fn prune_boards(s: &Boards, live: &[impl AsRef<str>]) -> Boards {
    let alive: HashSet<&str> = live.iter().map(AsRef::as_ref).collect();
    let mut out = s.clone();
    for b in &mut out.boards {
        b.agents.retain(|k| alive.contains(k.as_str()));
        drop_stray_focus(b);
    }
    out.everything.focus = out.everything.focus.filter(|f| alive.contains(f.as_str()));
    out
}

// ── request bodies ─────────────────────────────────────────────────────────────────────────────

/// The body of `/api/fleet/boards/agents`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct AgentsBody {
    /// Board id.
    pub id: String,
    /// Keys to add.
    pub add: Vec<String>,
    /// Keys to drop.
    pub drop: Vec<String>,
}

fn strings_that_are_keys(list: &[Value], field: &'static str) -> Result<Vec<String>, BoardsError> {
    list.iter()
        .map(|v| {
            v.as_str()
                .filter(|k| is_agent_key(k))
                .map(str::to_owned)
                .ok_or(BoardsError::BadKey(field))
        })
        .collect()
}

/// An optional list of agent keys: absent is empty; anything else must be an array of valid keys.
fn key_list(body: &Map<String, Value>, field: &'static str) -> Result<Vec<String>, BoardsError> {
    let Some(v) = body.get(field) else {
        return Ok(Vec::new());
    };
    let list = v.as_array().ok_or(BoardsError::NotAList(field))?;
    if list.len() > MAX_BOARD_AGENTS {
        return Err(BoardsError::ListTooLong(field));
    }
    strings_that_are_keys(list, field)
}

/// Checks an agents request in full before the store is touched, so a swap never commits its drops
/// without its adds.
///
/// # Errors
///
/// Any bad id, list or key.
pub fn parse_agents_body(body: &Value) -> Result<AgentsBody, BoardsError> {
    let body = body.as_object().ok_or(BoardsError::BodyNotObject)?;
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| board_number(id).is_some())
        .ok_or(BoardsError::BadBoardId)?;
    Ok(AgentsBody {
        id: id.to_owned(),
        add: key_list(body, "add")?,
        drop: key_list(body, "drop")?,
    })
}

/// The `live` list of a prune request. Pruning drops every key not in it, so a missing or malformed
/// list is refused, never read as "none live".
///
/// # Errors
///
/// Not an object, or `live` is not a list of agent keys.
pub fn parse_prune_body(body: &Value) -> Result<Vec<String>, BoardsError> {
    let body = body.as_object().ok_or(BoardsError::BodyNotObject)?;
    let list = body
        .get("live")
        .and_then(Value::as_array)
        .ok_or(BoardsError::NotAList("live"))?;
    strings_that_are_keys(list, "live")
}

// ── the stored file ────────────────────────────────────────────────────────────────────────────

/// `Number.isSafeInteger(v) && v >= 1`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "guarded to an exact integer below 2^53"
)]
fn safe_positive(v: Option<&Value>) -> Option<u64> {
    let n = v?.as_f64()?;
    (n.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as u64)
}

fn is_v1(input: &Value) -> bool {
    input.get("v").and_then(Value::as_f64) == Some(1.0)
}

fn layout_of(record: &Value) -> Option<BoardLayout> {
    BoardLayout::from_name(record.get("layout")?.as_str()?)
}

fn parse_board(item: &Value) -> Option<(u64, Board)> {
    let id = item.get("id")?.as_str()?;
    let number = board_number(id)?;
    let name = item.get("name")?.as_str()?;
    if check_name(name).ok() != Some(name) {
        return None;
    }
    let layout = layout_of(item)?;
    let mut seen = HashSet::new();
    let agents = item
        .get("agents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| is_agent_key(k) && seen.insert(*k))
        .take(MAX_BOARD_AGENTS)
        .map(str::to_owned)
        .collect();
    let mut board = Board {
        id: id.to_owned(),
        name: name.to_owned(),
        agents,
        layout,
        focus: item.get("focus").and_then(Value::as_str).map(str::to_owned),
    };
    drop_stray_focus(&mut board);
    Some((number, board))
}

/// Strict read of a stored file: anything that is not a v1 object is the empty default; a board that
/// breaks a rule is dropped; bad agent keys and unknown fields are dropped; `next` is raised past
/// every kept id so a new board never reuses one.
pub fn parse_boards(input: &Value) -> Boards {
    let mut out = Boards::default();
    if !is_v1(input) {
        return out;
    }
    let mut next = safe_positive(input.get("next")).unwrap_or(1);
    let mut ids = HashSet::new();
    let items = input.get("boards").and_then(Value::as_array);
    for (number, board) in items.into_iter().flatten().filter_map(parse_board) {
        if out.boards.len() >= MAX_BOARDS {
            break;
        }
        if name_taken(&out.boards, &board.name, None) || !ids.insert(number) {
            continue;
        }
        next = next.max(number + 1);
        out.boards.push(board);
    }
    out.next = next;
    if let Some(all) = input.get("everything")
        && let Some(layout) = layout_of(all)
    {
        let focus = all.get("focus").and_then(Value::as_str);
        out.everything = Everything {
            layout,
            focus: focus.filter(|f| is_agent_key(f)).map(str::to_owned),
        };
    }
    out
}

/// `JSON.stringify(boards, null, 2)`.
fn serialize(boards: &Boards) -> Result<String, BoardsError> {
    serde_json::to_string_pretty(boards).map_err(|e| BoardsError::Io(e.into()))
}

/// Held across read, change and write, so two updates in this process never interleave, whichever
/// store they go through. Two processes on one data root: the last writer wins.
static UPDATES: Mutex<()> = Mutex::new(());

/// `fleet-boards.json` under the data root. All calls block.
#[derive(Debug)]
pub struct BoardsStore {
    dir: PathBuf,
}

impl BoardsStore {
    /// The store in `dir`; nothing is touched yet.
    pub fn open(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// The stored boards, or `None` when the file exists but is not a v1 store. Only a missing file
    /// is an empty store; any other read failure is an error, so nothing is ever written over a file
    /// that could not be read.
    fn load(&self) -> Result<Option<Boards>, BoardsError> {
        let path = self.dir.join(BOARDS_FILE);
        let text = match with_retry(|| read_text(&path, MAX_FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Some(Boards::default())),
            Err(e) => return Err(e.into()),
        };
        Ok(parse_json_lenient(&text)
            .filter(is_v1)
            .map(|raw| parse_boards(&raw)))
    }

    /// The stored boards; a missing file, or one that cannot be understood, reads as the empty
    /// default.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be read.
    pub fn read(&self) -> Result<Boards, BoardsError> {
        self.load().map(Option::unwrap_or_default)
    }

    /// Reads, applies `change`, and saves when it succeeds and changed something. One update runs at
    /// a time in this process, so `change` must not call `update` itself.
    ///
    /// # Errors
    ///
    /// The refusal of `change`; [`BoardsError::Unreadable`], leaving the file as it is; or a read or
    /// write failure.
    ///
    /// # Panics
    ///
    /// When an earlier `change` panicked.
    pub fn update(
        &self,
        change: impl FnOnce(&Boards) -> Result<Boards, BoardsError>,
    ) -> Result<Boards, BoardsError> {
        let _held = UPDATES.lock().expect("boards lock poisoned");
        let before = self.load()?.ok_or(BoardsError::Unreadable)?;
        let after = change(&before)?;
        let body = serialize(&after)?;
        if body != serialize(&before)? {
            std::fs::create_dir_all(&self.dir)?;
            write_atomic(&self.dir.join(BOARDS_FILE), body.as_bytes())?;
        }
        Ok(after)
    }
}
