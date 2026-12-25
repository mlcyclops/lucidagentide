// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The turn a lane runs right now, as it streams (`syncFollow`, `onLaneEvent`, `foldLaneStream` and
//! `endFollowed` of the original). A card reads `POST /api/fleet/watch`, which owns no turn: closing it
//! never stops the agent. What it shows is settled from the transcript read once the turn ended.

use serde_json::Value as Json;

use super::super::super::{AreaCtx, EngineStream, StreamCall, StreamItem};
use super::transcript::{ToolRow, ToolStatus, tool_of};

/// Before a watch that ended is opened again (s).
const RETRY_S: f64 = 2.5;

/// What streamed of one turn.
#[derive(Debug, Default)]
pub(super) struct Block {
    /// The prompt this card sent; the record holds it only once the turn ended.
    pub(super) prompt: Option<String>,
    pub(super) text: String,
    pub(super) thinking: String,
    pub(super) tools: Vec<ToolRow>,
    /// The engine's id of each call in `tools`.
    calls: Vec<Option<String>>,
}

impl Block {
    /// `hasLive`.
    pub(super) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.text.is_empty()
            && self.thinking.is_empty()
            && self.tools.is_empty()
    }
}

/// What an event asks of the card.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Asks {
    /// The turn ended: read the transcript.
    pub(super) settle: bool,
    /// The lane's state changed: read the status now rather than at the next poll.
    pub(super) status: bool,
}

/// One card's watch and what it brought.
#[derive(Debug, Default)]
pub(super) struct Live {
    stream: Option<EngineStream>,
    tried: Option<f64>,
    /// The running turn.
    pub(super) now: Block,
    /// A turn that ended and waits for its record.
    pub(super) settling: Option<Block>,
    seq: u64,
}

impl Live {
    /// Nothing streamed that is not settled.
    pub(super) fn is_empty(&self) -> bool {
        self.now.is_empty() && self.settling.is_none()
    }

    /// Opens or closes the watch as `want` says, and folds what arrived.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one flag, named where it is passed"
    )]
    pub(super) fn sync(&mut self, ctx: &AreaCtx<'_>, lane: &str, want: bool, now: f64) -> Asks {
        if want && self.stream.is_none() && self.tried.is_none_or(|t| now - t >= RETRY_S) {
            self.tried = Some(now);
            self.stream = Some(ctx.engine().stream(StreamCall::Lines {
                path: "/api/fleet/watch".to_owned(),
                body: serde_json::json!({ "laneId": lane }).to_string(),
            }));
        }
        let mut asks = Asks::default();
        let items = self.stream.as_ref().map(EngineStream::poll);
        for item in items.into_iter().flatten() {
            match item {
                StreamItem::Line(l) => {
                    if let Ok(ev) = serde_json::from_str::<Json>(&l) {
                        self.fold(&ev, &mut asks);
                    }
                }
                StreamItem::End(_) => self.stream = None,
                _ => {}
            }
        }
        if !want {
            // Dropping it ends only this read.
            self.stream = None;
            self.tried = None;
            if !self.now.is_empty() {
                self.end();
                asks.settle = true;
            }
        }
        asks
    }

    /// Drops the running turn's fragment (another lane took this one's watch): the record brings it whole.
    pub(super) fn forget(&mut self) {
        self.stream = None;
        self.now = Block::default();
    }

    fn end(&mut self) {
        let done = std::mem::take(&mut self.now);
        if !done.is_empty() {
            self.settling = Some(done);
        }
    }

    fn fold(&mut self, ev: &Json, asks: &mut Asks) {
        let str = |k: &str| ev.get(k).and_then(Json::as_str).unwrap_or_default();
        match str("type") {
            "token" => self.now.text.push_str(str("text")),
            "thinking" => self.now.thinking.push_str(str("text")),
            "tool" => self.tool(ev),
            "auto-approved" => {
                let name = if str("mode") == "auto" {
                    "auto-approved"
                } else {
                    "session-approved"
                };
                let row = ToolRow {
                    name: name.to_owned(),
                    detail: str("summary").to_owned(),
                    ..ToolRow::default()
                };
                self.push(None, row);
            }
            "permission" | "status" => asks.status = true,
            "done" | "error" => {
                self.end();
                asks.settle = true;
                asks.status = true;
            }
            _ => {}
        }
    }

    /// A call that opened, or one that settled: the row its call opened, else a row settled already.
    fn tool(&mut self, ev: &Json) {
        let call = ev
            .get("id")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty());
        let status = match ev.get("status").and_then(Json::as_str) {
            Some("done") => Some(ToolStatus::Done),
            Some("failed") => Some(ToolStatus::Failed),
            Some("open") => Some(ToolStatus::Open),
            _ => None,
        };
        let fresh = ToolRow {
            status,
            ..tool_of(ev)
        };
        if let Some(id) = call
            && matches!(status, Some(ToolStatus::Done | ToolStatus::Failed))
            && let Some(i) = self
                .now
                .calls
                .iter()
                .rposition(|c| c.as_deref() == Some(id))
        {
            let row = &mut self.now.tools[i];
            row.status = status;
            row.elapsed_ms = fresh.elapsed_ms.or(row.elapsed_ms);
            return;
        }
        self.push(call.map(str::to_owned), fresh);
    }

    fn push(&mut self, call: Option<String>, row: ToolRow) {
        self.seq += 1;
        self.now.calls.push(call);
        self.now.tools.push(ToolRow {
            id: format!("live{}", self.seq),
            ..row
        });
    }

    /// Flips the chip `id`; false when it is no chip of the running turn.
    pub(super) fn toggle(&mut self, id: &str) -> bool {
        let settling = self.settling.iter_mut().flat_map(|b| b.tools.iter_mut());
        let row = self
            .now
            .tools
            .iter_mut()
            .chain(settling)
            .find(|t| t.id == id);
        let Some(row) = row else { return false };
        row.open = !row.open;
        if row.open && row.body.is_none() {
            row.body = super::transcript::lane_chip_body(row);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(l: &mut Live, lines: &[&str]) -> Asks {
        let mut asks = Asks::default();
        for x in lines {
            l.fold(&serde_json::from_str(x).expect("json"), &mut asks);
        }
        asks
    }

    #[test]
    fn a_settle_event_closes_the_row_its_call_opened() {
        let mut l = Live::default();
        feed(
            &mut l,
            &[
                r#"{"type":"token","text":"Hel"}"#,
                r#"{"type":"tool","id":"a","name":"bash","detail":"ls","status":"open"}"#,
                r#"{"type":"token","text":"lo"}"#,
                r#"{"type":"tool","id":"a","name":"bash","detail":"ls","status":"failed","elapsedMs":900}"#,
                r#"{"type":"tool","id":"b","name":"read","detail":"x","status":"done"}"#,
            ],
        );
        assert_eq!(l.now.text, "Hello");
        let got: Vec<_> = l
            .now
            .tools
            .iter()
            .map(|t| (t.status, t.elapsed_ms))
            .collect();
        assert_eq!(
            got,
            [
                (Some(ToolStatus::Failed), Some(900)),
                (Some(ToolStatus::Done), None)
            ]
        );
    }

    #[test]
    fn the_next_turn_does_not_run_into_the_one_that_ended() {
        let mut l = Live::default();
        let asks = feed(
            &mut l,
            &[
                r#"{"type":"token","text":"one"}"#,
                r#"{"type":"done"}"#,
                r#"{"type":"token","text":"two"}"#,
            ],
        );
        assert!(asks.settle && asks.status);
        assert_eq!(l.now.text, "two");
        assert_eq!(l.settling.as_ref().map(|b| b.text.as_str()), Some("one"));
    }
}
