// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the UI is told when a turn stream ends (`desktop/renderer/stream_end.ts`).
//!
//! A stream ends `aborted` (Stop), `complete` (a terminal event arrived, or a tail stream closed) or `dropped` (the
//! fault: the turn very likely still runs on the engine). Only `dropped` emits: a notice and the `done` the wire
//! never delivered, so the turn settles instead of spinning.

use crate::ChatEvent;

/// The user-facing line for a dropped turn stream.
pub const STREAM_DROPPED_NOTICE: &str = "[connection to the engine dropped mid-turn - this turn may still be running in the background. Its output is saved to this session; reopen the session to see the rest.]";

/// Event types that end a turn on their own terms (`TERMINAL_EVENT_TYPES`).
pub const TERMINAL_EVENT_TYPES: [&str; 3] = ["done", "error", "lane-error"];

/// Whether an event `type` ends the turn.
pub fn is_terminal(event_type: &str) -> bool {
    TERMINAL_EVENT_TYPES.contains(&event_type)
}

/// How a stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamEndKind {
    /// The caller stopped it.
    Aborted,
    /// It ended normally.
    Complete,
    /// It died without a terminal event.
    Dropped,
}

/// The facts [`stream_end_events`] classifies.
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamEndState {
    /// The caller's stop fired.
    pub aborted: bool,
    /// A terminal event was seen on the wire.
    pub terminal_done: bool,
    /// A live tail stream, which the server may close with no terminal event.
    pub tail: bool,
}

/// Classify how a stream ended, and the events to emit for it.
pub fn stream_end_events(state: StreamEndState) -> (StreamEndKind, Vec<ChatEvent>) {
    if state.aborted {
        return (StreamEndKind::Aborted, Vec::new());
    }
    if state.terminal_done || state.tail {
        return (StreamEndKind::Complete, Vec::new());
    }
    (
        StreamEndKind::Dropped,
        vec![
            ChatEvent::Token(STREAM_DROPPED_NOTICE.to_owned()),
            ChatEvent::done(None),
        ],
    )
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/lucid-api/stream_end.json"))
            .expect("fixture is JSON")
    }

    #[test]
    fn matches_the_typescript_golden_cases() {
        let f = fixture();
        assert_eq!(f["notice"], STREAM_DROPPED_NOTICE);
        assert_eq!(f["terminal"], serde_json::json!(TERMINAL_EVENT_TYPES));
        let cases = f["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 12);
        for c in cases {
            let s = &c["state"];
            let state = StreamEndState {
                aborted: s["aborted"] == true,
                terminal_done: s["terminalDone"] == true,
                tail: s["tail"] == true,
            };
            let (kind, events) = stream_end_events(state);
            let want_kind = match kind {
                StreamEndKind::Aborted => "aborted",
                StreamEndKind::Complete => "complete",
                StreamEndKind::Dropped => "dropped",
            };
            assert_eq!(c["out"]["kind"], want_kind, "{s}");
            let want: Vec<ChatEvent> = c["out"]["events"]
                .as_array()
                .expect("events")
                .iter()
                .cloned()
                .map(ChatEvent::from_value)
                .collect();
            assert_eq!(events, want, "{s}");
        }
    }

    #[test]
    fn mid_turn_events_are_not_terminal() {
        for t in [
            "token",
            "thinking",
            "tool",
            "permission",
            "slow",
            "progress",
        ] {
            assert!(!is_terminal(t), "{t}");
        }
    }
}
