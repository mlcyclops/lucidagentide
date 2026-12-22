// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Meetings panel paints: one honest state per pane, never "locked" shown as "empty".
//!
//! Port of the pure half of `desktop/renderer/meetings_panel.ts` (P-MEET.1). Meeting text is untrusted room audio:
//! it stays plain text here and the caller paints it as plain text.

#![expect(clippy::todo, unused_variables, reason = "packet skeleton")]

use lucid_api::voice::{
    MeetingDetailReply, MeetingDetailView, MeetingRow, MeetingTodoView, MeetingsView, UpcomingEvent,
};

/// The note for a machine with no Meeting Hub running.
pub const INSTALL_NOTE: &str = "Install Lucid Meeting Hub to see your meetings here. LUCID reads notes, decisions and action items from a Hub running on this machine; nothing is stored in the IDE, and there is no cloud path. Once the Hub is running, reopen this panel to pair.";
/// The pairing consent. It never calls the token read-only: it can also mark action items done.
pub const PAIR_NOTE: &str = "Pair with your Meeting Hub. Open the Hub dashboard, mint a pairing code, and enter the six digits below. The IDE gets a token that can read your meetings and mark their action items done, stored encrypted by your operating system; you can revoke it from the Hub at any time.";
/// The locked-vault notice: the rows stay.
pub const LOCKED_NOTE: &str = "The Hub vault is locked. These rows are titles and dates only - notes, decisions and action items stay encrypted until you unlock the Hub. This is not an empty library.";
/// The open action-item list could not be read.
pub const TODOS_UNREADABLE_NOTE: &str = "The Hub's open action items could not be read, so whether an action item is done is unknown for now. Refresh to try again.";
/// The detail pane's note for the same failure.
pub const DETAIL_UNKNOWN_NOTE: &str = "Could not read which action items are still open in the Hub, so their status is unknown. Refresh to try again.";
/// The detail pane of a locked Hub.
pub const DETAIL_LOCKED_NOTE: &str =
    "Locked. Unlock the Meeting Hub to read this meeting's notes, decisions and action items.";
/// Nothing selected.
pub const PICK_NOTE: &str = "Pick a meeting to see its notes, decisions and open action items.";
/// The Hub extracted nothing.
pub const NO_NOTES_NOTE: &str = "The Hub extracted no notes for this meeting.";
/// A genuinely empty library.
pub const NO_MEETINGS_NOTE: &str =
    "No meetings recorded yet. The Hub records them; this panel reads them back.";

/// The decisions recorded in the Hub's notes, bullet markers removed.
pub fn decisions_from_notes(notes: &str) -> Vec<String> {
    todo!()
}

/// The `## Summary` section, or an empty string.
pub fn summary_from_notes(notes: &str) -> String {
    todo!()
}

/// Whether an action item is still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TodoStatus {
    /// The Hub still lists it.
    Open,
    /// It dropped out of the open list.
    Done,
    /// The open list could not be read.
    Unknown,
}

/// One action item of the detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailTodo {
    /// The item's text.
    pub text: String,
    /// The Hub's id; only an open item has one.
    pub id: Option<String>,
    /// Its status.
    pub status: TodoStatus,
}

/// The meeting's action items against the Hub's open list (`None`: the list could not be read).
pub fn detail_todos(
    meeting: &MeetingDetailView,
    open_todos: Option<&[MeetingTodoView]>,
) -> Vec<DetailTodo> {
    todo!()
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowCard {
    /// The id for the detail call.
    pub filename: String,
    /// The title.
    pub title: String,
    /// The day.
    pub date: String,
    /// The recording app.
    pub app: String,
    /// The duration chip; absent when the Hub has none or it is empty.
    pub duration: Option<String>,
    /// `1 action` / `2 actions`; absent for zero.
    pub actions: Option<String>,
    /// It has a video.
    pub video: bool,
    /// It is the selected row.
    pub selected: bool,
}

/// The chips of one list row.
pub fn row_card(row: &MeetingRow, selected: Option<&str>) -> RowCard {
    todo!()
}

/// The "Coming up" card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpcomingCard {
    /// The event subject.
    pub subject: String,
    /// `YYYY-MM-DD HH:MM`; absent when the event has no start.
    pub when: Option<String>,
}

/// The card of the next calendar event.
pub fn upcoming_card(event: &UpcomingEvent) -> UpcomingCard {
    todo!()
}

/// The populated (or honestly empty) list of a paired Hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedList {
    /// Notices above the list, in order.
    pub notices: Vec<String>,
    /// The next event.
    pub upcoming: Option<UpcomingCard>,
    /// The rows.
    pub rows: Vec<RowCard>,
    /// The line shown when there are no rows.
    pub empty: Option<String>,
    /// The "Showing N of M" line.
    pub more: Option<String>,
}

/// The list pane: every non-populated state is exactly one notice.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ListPane {
    /// Not installed with an error: the configured Hub address was refused.
    Refused(String),
    /// Show [`INSTALL_NOTE`].
    NotInstalled,
    /// Show [`PAIR_NOTE`] and the code field.
    Unpaired,
    /// The list.
    Paired(Box<PairedList>),
}

/// The list pane for `view`, the search text and the selected row.
pub fn list_pane(view: &MeetingsView, query: &str, selected: Option<&str>) -> ListPane {
    todo!()
}

/// One meeting's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingContent {
    /// The title.
    pub title: String,
    /// `YYYY-MM-DD HH:MM`.
    pub start: String,
    /// The recording app.
    pub app: String,
    /// The summary, when there is one.
    pub summary: Option<String>,
    /// The decisions.
    pub decisions: Vec<String>,
    /// The action items.
    pub todos: Vec<DetailTodo>,
    /// Show [`DETAIL_UNKNOWN_NOTE`] above the action items.
    pub todos_unknown: bool,
}

/// The detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DetailPane {
    /// The Hub's own reason.
    Error(String),
    /// Show [`DETAIL_LOCKED_NOTE`].
    Locked,
    /// Show [`PICK_NOTE`].
    Pick,
    /// The meeting. With no summary, decisions or todos, show [`NO_NOTES_NOTE`] under the header.
    Meeting(Box<MeetingContent>),
}

/// The detail pane for the last detail reply (`None`: nothing selected).
pub fn detail_pane(
    reply: Option<&MeetingDetailReply>,
    open_todos: Option<&[MeetingTodoView]>,
) -> DetailPane {
    todo!()
}
