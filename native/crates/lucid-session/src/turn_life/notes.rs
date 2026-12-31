// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Notes a person sends into a running turn (port of the operator half of
//! `desktop/interject_store.ts`, ADR-0414).
//!
//! omp's extension fetches them after each tool result ([`Notes::drain`]). What no tool step picked
//! up opens the next prompt ([`Notes::carry`]). Either way a note is delivered once.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use lucid_base::health_watch::HEALTH_PROBE_NOTE;

use super::locked;
use crate::util::{js_trim, len_utf16};

const MAX_NOTES: usize = 8;
const MAX_CHARS: usize = 4000;
/// What a note that waited for the next prompt opens with. `desktop/sessions.ts` knows it too.
pub const CARRIED_MARKER: &str = "[LUCID OPERATOR NOTE - sent while no tool step was running, so it is delivered with this prompt; weigh it, then handle the request below]";

/// Why a note was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NoteRefused {
    /// No target named.
    NoTarget,
    /// Nothing in it.
    Empty,
    /// Longer than 4000 characters: this long.
    TooLong(usize),
    /// Eight notes wait already.
    Full,
    /// No turn runs that could read it.
    Idle,
    /// It came with images, which omp takes only with a new prompt.
    Images,
}

impl NoteRefused {
    /// The code the window acts on.
    pub fn code(self) -> &'static str {
        match self {
            Self::NoTarget => "no-target",
            Self::Empty => "empty",
            Self::TooLong(_) => "too-long",
            Self::Full => "cap",
            Self::Idle => "idle",
            Self::Images => "images",
        }
    }
}

impl fmt::Display for NoteRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTarget => f.write_str("target required"),
            Self::Empty => f.write_str("empty note refused"),
            Self::TooLong(chars) => write!(f, "note too long ({chars} chars; max {MAX_CHARS})"),
            Self::Full => write!(
                f,
                "{MAX_NOTES} earlier notes are still waiting for the agent's next tool step"
            ),
            Self::Idle => f.write_str("the turn had already ended"),
            Self::Images => f.write_str("it takes text only"),
        }
    }
}

impl std::error::Error for NoteRefused {}

/// One note.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Note {
    /// What it says.
    pub text: String,
    /// Somebody else than the user wrote it.
    pub guest: bool,
}

impl Note {
    /// What it says, when that can be a note.
    pub(super) fn check(&self) -> Result<&str, NoteRefused> {
        let text = js_trim(&self.text);
        let chars = len_utf16(text);
        match chars {
            0 => Err(NoteRefused::Empty),
            1..=MAX_CHARS => Ok(text),
            _ => Err(NoteRefused::TooLong(chars)),
        }
    }
}

impl<S: AsRef<str>> From<S> for Note {
    /// A note of the user's.
    fn from(text: S) -> Self {
        Self {
            text: text.as_ref().into(),
            guest: false,
        }
    }
}

/// The waiting notes, by target: `master` or the id of a lane.
#[derive(Debug, Default)]
pub struct Notes {
    waiting: Mutex<HashMap<String, Vec<Note>>>,
}

impl Notes {
    /// Queue `note` for `target`. Returns how many wait then.
    ///
    /// # Errors
    /// [`NoteRefused`]: nothing was queued.
    pub fn add(&self, target: &str, note: impl Into<Note>) -> Result<usize, NoteRefused> {
        let target = js_trim(target);
        if target.is_empty() {
            return Err(NoteRefused::NoTarget);
        }
        let note = note.into();
        let text = note.check()?;
        let mut waiting = locked(&self.waiting);
        let notes = waiting.entry(target.to_owned()).or_default();
        if notes.len() >= MAX_NOTES {
            return Err(NoteRefused::Full);
        }
        notes.push(Note {
            text: text.to_owned(),
            guest: note.guest,
        });
        Ok(notes.len())
    }

    /// Take every note for `target`, oldest first.
    pub fn drain(&self, target: &str) -> Vec<Note> {
        locked(&self.waiting)
            .remove(js_trim(target))
            .unwrap_or_default()
    }

    /// How many wait for `target`.
    pub fn count(&self, target: &str) -> usize {
        locked(&self.waiting)
            .get(js_trim(target))
            .map_or(0, Vec::len)
    }

    /// Take what goes into the next prompt of `target`. A health probe asked about a turn that is
    /// over, so it is dropped.
    pub(super) fn carry(&self, target: &str) -> Vec<Note> {
        let mut notes = self.drain(target);
        notes.retain(|note| note.text != HEALTH_PROBE_NOTE);
        notes
    }

    /// The prompt that carried `notes` never got anywhere: they wait again, before later ones.
    pub(super) fn put_back(&self, target: &str, mut notes: Vec<Note>) {
        if notes.is_empty() {
            return;
        }
        let mut waiting = locked(&self.waiting);
        let later = waiting.entry(target.to_owned()).or_default();
        notes.append(later);
        *later = notes;
    }
}

/// The block that opens a prompt; empty without notes.
pub(super) fn carried(notes: &[String]) -> String {
    let blocks: Vec<_> = notes
        .iter()
        .map(|note| format!("{CARRIED_MARKER}\n{note}"))
        .collect();
    blocks.join("\n\n")
}
