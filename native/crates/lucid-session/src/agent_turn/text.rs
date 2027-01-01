// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Text of an agent, made fit to be read by a person who decides by it.

use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{Value, json};

/// Characters of one text that a question carries at once.
const SHOWN: usize = 8 * 1024;
/// As [`SHOWN`], for what a command runs: a person decides by all of it. The rule reads no longer one either.
const COMMAND_SHOWN: usize = 64 * 1024;

/// A character that shows nothing, changes the order of others, or looks like a plain space.
fn hidden(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_control();
    }
    c.is_control()
        || c.is_whitespace()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Whether a person sees nothing in `text`.
pub(super) fn is_blank(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || hidden(c))
}

fn mark(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) && !keep(c) {
            // Writing to a string cannot fail.
            let _ = write!(out, "⟨U+{:04X}⟩", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// `text` with every hidden character named; line breaks and tabs stay.
fn visible(text: &str) -> String {
    mark(text, |c| matches!(c, '\n' | '\t'))
}

/// As [`visible`], on one line.
pub(super) fn visible_line(text: &str) -> String {
    mark(text, |_| false)
}

/// One text of a [`Question`](super::Question). Every character that would not be seen is named, as
/// in `⟨U+202E⟩`. A long one is shown in part, and says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    whole: Arc<str>,
    /// Characters in `whole`.
    length: usize,
    /// Bytes of `whole` that are shown.
    shown: usize,
}

impl Text {
    pub(super) fn new(raw: &str) -> Self {
        Self::up_to(raw, SHOWN)
    }

    pub(super) fn of_command(raw: &str) -> Self {
        Self::up_to(raw, COMMAND_SHOWN)
    }

    fn up_to(raw: &str, max: usize) -> Self {
        let whole = visible(raw);
        let shown = whole
            .char_indices()
            .nth(max)
            .map_or(whole.len(), |(at, _)| at);
        Self {
            length: whole.chars().count(),
            shown,
            whole: whole.into(),
        }
    }

    /// All of it.
    pub fn whole(&self) -> &str {
        &self.whole
    }

    /// The part that is shown.
    pub fn shown(&self) -> &str {
        &self.whole[..self.shown]
    }

    /// Whether [`shown`](Self::shown) leaves something out.
    pub fn is_cut(&self) -> bool {
        self.shown < self.whole.len()
    }

    /// Characters of the whole text.
    pub fn length(&self) -> usize {
        self.length
    }

    /// `part`: what [`Question::text`](super::Question::text) finds the whole by.
    pub(super) fn to_json(&self, part: &str) -> Value {
        let mut out =
            json!({ "text": self.shown(), "length": self.length(), "cut": self.is_cut() });
        if self.is_cut() {
            out["rest"] = json!(part);
        }
        out
    }

    /// Below its label: no line can pass for a label of its own.
    pub(super) fn print(&self, label: &str, part: &str) -> String {
        let shown = self.shown();
        let mut out = if shown.is_empty() {
            format!("{label}: (empty)")
        } else if shown.contains('\n') {
            format!("{label}:\n  | {}", shown.replace('\n', "\n  | "))
        } else {
            format!("{label}: {shown}")
        };
        if self.is_cut() {
            let _ = write!(
                out,
                "\n  [cut: {} of {} characters shown, the rest is in \"{part}\"]",
                shown.chars().count(),
                self.length()
            );
        }
        out
    }
}
