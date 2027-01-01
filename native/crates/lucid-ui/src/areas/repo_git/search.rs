// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session search (`app.ts` `onSessSearchInput`, `renderSessionSearch`, `session_search.ts`
//! `markTerms`): the debounce, the engine call and which text a hit highlights. The engine does
//! the matching.

use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::Ui;
use lucid_api::sessions::Lanes;

use super::sessions::{Listing, reply_data};
use crate::areas::providers::hub_ui::encode_component;
use crate::areas::{AreaCtx, EngineCall};

/// How long typing has to stop before the engine is asked.
const DEBOUNCE_S: f64 = 0.18;
/// The engine reads no more of a query (`slice(0, 200)`, UTF-16 units there, characters here).
const MAX_QUERY: usize = 200;

/// The engine's matches.
#[derive(Debug)]
pub(super) struct Found {
    /// The hits; `hidden_spokes` counts the matches held back.
    pub(super) listing: Listing,
    /// Every match, also those beyond the engine's cap.
    pub(super) total: u64,
}

/// What the engine said about the query; `None` inside is no usable answer.
pub(super) type Answer = Option<Found>;

/// The search box and its results.
#[derive(Debug, Default)]
pub(super) struct Search {
    /// The box's content.
    pub(super) text: String,
    /// When the box's content is taken as the query.
    due: Option<f64>,
    /// The query the list shows; empty shows the normal list.
    pub(super) query: String,
    /// The last answer; the previous one stays while the next is out.
    pub(super) answer: Option<Answer>,
    /// Replaced by every request, so a stale answer lands in a dropped one.
    inbox: Arc<Mutex<Option<Answer>>>,
}

impl Search {
    /// The box changed at frame time `now`.
    pub(super) fn typed(&mut self, now: f64) {
        self.due = Some(now + DEBOUNCE_S);
    }

    /// Takes the query once typing stopped, and lands what arrived.
    pub(super) fn tick(&mut self, ui: &Ui, spokes: Lanes, ctx: &AreaCtx<'_>) {
        if let Some(due) = self.due {
            let now = ui.input(|i| i.time);
            if now >= due {
                self.due = None;
                let query = self.text.trim();
                if query != self.query {
                    self.query = query.to_owned();
                    if self.query.is_empty() {
                        self.answer = None;
                        self.inbox = Arc::default();
                    } else {
                        self.send(spokes, ctx);
                    }
                }
            } else {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(due - now));
            }
        }
        let landed = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if landed.is_some() {
            self.answer = landed;
        }
    }

    /// Asks for the current query, if there is one.
    pub(super) fn send(&mut self, spokes: Lanes, ctx: &AreaCtx<'_>) {
        if self.query.is_empty() {
            return;
        }
        self.inbox = Arc::default();
        let inbox = Arc::clone(&self.inbox);
        let query: String = self.query.chars().take(MAX_QUERY).collect();
        let spokes = if spokes == Lanes::WithLanes {
            "&spokes=1"
        } else {
            ""
        };
        ctx.engine().call(
            EngineCall::get(format!(
                "/api/sessions/search?q={}{spokes}",
                encode_component(&query)
            )),
            Box::new(move |r| {
                let found = r.ok().as_deref().and_then(reply_data).and_then(|data| {
                    Some(Found {
                        total: data.get("total")?.as_u64()?,
                        listing: Listing::parse(&data)?,
                    })
                });
                *inbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
            }),
        );
    }

    /// The hits painted, so the switch flow can name a session older than the listed ones.
    pub(super) fn hits(&self) -> Option<&Listing> {
        Some(&self.answer.as_ref()?.as_ref()?.listing)
    }
}

/// Where any term of `query` occurs in `text`, ignoring case, as ordered byte ranges. The
/// longest term wins at a position, so "session" is marked whole and not only its "sess".
pub(super) fn mark_spans(text: &str, query: &str) -> Vec<Range<usize>> {
    let mut terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    terms.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(c) = text[from..].chars().next() {
        match terms.iter().find_map(|t| prefix_len(&text[from..], t)) {
            Some(len) => {
                spans.push(from..from + len);
                from += len;
            }
            None => from += c.len_utf8(),
        }
    }
    spans
}

/// Bytes of `text` that spell the lowercased `term` at its start.
fn prefix_len(text: &str, term: &str) -> Option<usize> {
    let mut want = term.chars().peekable();
    for (at, c) in text.char_indices() {
        for low in c.to_lowercase() {
            if want.next() != Some(low) {
                return None;
            }
        }
        if want.peek().is_none() {
            return Some(at + c.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
        mark_spans(text, query)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    #[test]
    fn terms_are_marked_as_session_search_ts_does() {
        assert_eq!(
            marked("Sessions of a SESS", "sess session"),
            ["Session", "SESS"]
        );
        assert_eq!(marked("a.b axb", "a.b"), ["a.b"]);
        assert_eq!(marked("Ünïcode ÜN", "ün"), ["Ün", "ÜN"]);
        assert_eq!(marked("aaaa", "aa"), ["aa", "aa"]);
        assert_eq!(marked("anything", "  "), [""; 0]);
        assert_eq!(marked("", "x"), [""; 0]);
    }
}
