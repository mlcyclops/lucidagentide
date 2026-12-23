// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/turn_journal.ts` (P-REMOTE.16, ADR-0431): the host's bounded, sequence-numbered
//! journal of the master session's turns, and [`bound_transcript`], which fits a replay into a frame.
//!
//! Text lengths are UTF-16 code units, as in the TS; a replay budget is UTF-8 bytes. Every `Debug` prints
//! lengths, never conversation text, tool ids or tool names.

use std::borrow::Cow;
use std::collections::VecDeque;

use serde_json::{Map, Value};

use crate::answer_chips::chip_diffstat;
use crate::lane_transcript::LaneToolCode;
use crate::support::{Redacted, js_number, utf16_len, utf16_prefix};

/// Per-turn answer text cap in a replay.
pub const TRANSCRIPT_CLIP: usize = 4_000;
/// Per-turn thinking cap.
pub const THINKING_CLIP: usize = 4_000;
/// Cap per authored-code field on a recorded tool call.
pub const TOOL_CODE_CLIP: usize = 16 * 1024;
/// Cap on a recorded tool call's arguments.
pub const TOOL_INPUT_CLIP: usize = 4 * 1024;
/// Cap on each short text of a turn: a tool's detail, name, intent and path, a gate block, an author name.
const FIELD_CLIP: usize = 1_024;
/// Tool calls recorded per turn; later calls in the same turn are not recorded.
pub const MAX_TOOLS_PER_TURN: usize = 64;
/// Gate blocks recorded per turn; later ones in the same turn are not recorded.
pub const MAX_BLOCKS_PER_TURN: usize = 64;
/// Settled turns retained by default.
pub const DEFAULT_MAX_TURNS: usize = 80;
/// Target JSON size of one replay: well under the relay's 512 KiB sealed-frame cap.
pub const DEFAULT_REPLAY_BUDGET_BYTES: usize = 384 * 1024;

/// Cut `text` to `max` UTF-16 units and add one ellipsis; shorter text is returned as is.
#[must_use]
pub fn clip(text: &str, max: usize) -> Cow<'_, str> {
    if utf16_len(text) <= max {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(format!("{}\u{2026}", utf16_prefix(text, max)))
    }
}

/// [`clip`] that keeps the allocation when nothing is cut.
fn clip_owned(text: String, max: usize) -> String {
    if utf16_len(&text) <= max {
        text
    } else {
        clip(&text, max).into_owned()
    }
}

/// Who wrote a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum Role {
    /// A prompt.
    User,
    /// The answer to it.
    Assistant,
}

/// A refusal by the security gate inside a turn.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS shape")]
pub struct GateBlock {
    /// Why it was refused.
    pub reason: String,
    /// How bad.
    pub severity: String,
}

impl std::fmt::Debug for GateBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GateBlock")
            .field("reason", &Redacted(&self.reason))
            .field("severity", &Redacted(&self.severity))
            .finish()
    }
}

/// `CollabToolRecord` (`collab/frames.ts`): one tool call inside a replayed turn.
#[derive(Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct ToolRecord {
    /// The call id.
    pub id: Option<String>,
    /// Tool name.
    pub name: String,
    /// Compact detail line.
    pub detail: String,
    /// The code the call authored.
    pub code: Option<LaneToolCode>,
    /// Bounded arguments.
    pub input: Option<String>,
    /// The agent's own phrase for the call.
    pub intent: Option<String>,
    /// Pass or fail, once the call settled.
    pub ok: Option<bool>,
    /// How long it took.
    pub elapsed_ms: Option<f64>,
    /// Added lines, sized before the code was clipped.
    pub add: Option<usize>,
    /// Removed lines.
    pub del: Option<usize>,
}

impl std::fmt::Debug for ToolRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRecord")
            .field("id", &self.id.as_deref().map(Redacted))
            .field("name", &Redacted(&self.name))
            .field("detail", &Redacted(&self.detail))
            .field("code", &self.code)
            .field("input", &self.input.as_deref().map(Redacted))
            .field("intent", &self.intent.as_deref().map(Redacted))
            .field("ok", &self.ok)
            .field("elapsed_ms", &self.elapsed_ms)
            .field("add", &self.add)
            .field("del", &self.del)
            .finish()
    }
}

/// `CollabTranscriptTurn` (`collab/frames.ts`): one turn replayed to a guest.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct TranscriptTurn {
    /// Who wrote it.
    pub role: Role,
    /// Prompt or answer text.
    pub text: String,
    /// The journal's turn number.
    pub seq: Option<u64>,
    /// The author of a guest's prompt.
    pub from: Option<String>,
    /// Model reasoning.
    pub thinking: Option<String>,
    /// Tool calls.
    pub tools: Option<Vec<ToolRecord>>,
    /// Gate refusals.
    pub blocks: Option<Vec<GateBlock>>,
    /// A lane turn that ended in error.
    pub error: Option<String>,
    /// The trailing in-flight turn.
    pub live: bool,
}

impl std::fmt::Debug for TranscriptTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranscriptTurn")
            .field("role", &self.role)
            .field("text", &Redacted(&self.text))
            .field("seq", &self.seq)
            .field("from", &self.from.as_deref().map(Redacted))
            .field("thinking", &self.thinking.as_deref().map(Redacted))
            .field("tools", &self.tools)
            .field("blocks", &self.blocks)
            .field("error", &self.error.as_deref().map(Redacted))
            .field("live", &self.live)
            .finish()
    }
}

fn put(map: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    map.insert(key.to_owned(), value.into());
}

fn put_opt(map: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        put(map, key, value);
    }
}

fn code_json(code: &LaneToolCode) -> Value {
    let mut m = Map::new();
    put(&mut m, "path", code.path.as_str());
    put_opt(&mut m, "content", code.content.as_deref());
    put_opt(&mut m, "oldText", code.old_text.as_deref());
    put_opt(&mut m, "newText", code.new_text.as_deref());
    put_opt(&mut m, "patch", code.patch.as_deref());
    Value::Object(m)
}

fn tool_json(tool: &ToolRecord) -> Value {
    let mut m = Map::new();
    put(&mut m, "name", tool.name.as_str());
    put(&mut m, "detail", tool.detail.as_str());
    put_opt(&mut m, "id", tool.id.as_deref());
    put_opt(&mut m, "code", tool.code.as_ref().map(code_json));
    put_opt(&mut m, "input", tool.input.as_deref());
    put_opt(&mut m, "intent", tool.intent.as_deref());
    put_opt(&mut m, "ok", tool.ok);
    put_opt(&mut m, "elapsedMs", tool.elapsed_ms.map(js_number));
    put_opt(&mut m, "add", tool.add);
    put_opt(&mut m, "del", tool.del);
    Value::Object(m)
}

impl TranscriptTurn {
    /// A turn with only a role and text.
    #[must_use]
    pub fn new(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            seq: None,
            from: None,
            thinking: None,
            tools: None,
            blocks: None,
            error: None,
            live: false,
        }
    }

    /// The wire object, keys in the order the TS writes them.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        let role = match self.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        put(&mut m, "role", role);
        put(&mut m, "text", self.text.as_str());
        put_opt(&mut m, "seq", self.seq);
        put_opt(&mut m, "from", self.from.as_deref());
        put_opt(&mut m, "thinking", self.thinking.as_deref());
        let tools = self.tools.as_ref();
        put_opt(
            &mut m,
            "tools",
            tools.map(|t| t.iter().map(tool_json).collect::<Vec<_>>()),
        );
        let blocks = self.blocks.as_ref().map(|blocks| {
            blocks
                .iter()
                .map(|b| {
                    let mut m = Map::new();
                    put(&mut m, "reason", b.reason.as_str());
                    put(&mut m, "severity", b.severity.as_str());
                    Value::Object(m)
                })
                .collect::<Vec<_>>()
        });
        put_opt(&mut m, "blocks", blocks);
        put_opt(&mut m, "error", self.error.as_deref());
        if self.live {
            put(&mut m, "live", true);
        }
        Value::Object(m)
    }
}

/// The payload of a `tool` chat event.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS event")]
pub struct ToolStart {
    /// The call id.
    pub id: Option<String>,
    /// Tool name.
    pub name: String,
    /// Compact detail line.
    pub detail: String,
    /// The code the call authored.
    pub code: Option<LaneToolCode>,
    /// Bounded arguments.
    pub input: Option<String>,
    /// The agent's own phrase for the call.
    pub intent: Option<String>,
}

impl std::fmt::Debug for ToolStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolStart")
            .field("id", &self.id.as_deref().map(Redacted))
            .field("name", &Redacted(&self.name))
            .field("detail", &Redacted(&self.detail))
            .field("code", &self.code)
            .field("input", &self.input.as_deref().map(Redacted))
            .field("intent", &self.intent.as_deref().map(Redacted))
            .finish()
    }
}

/// The `ChatEvent`s (`renderer/chat_events.ts`) the journal reads.
#[derive(Clone, PartialEq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the cases of the TS switch, `Other` being its default"
)]
pub enum JournalEvent {
    /// Answer text.
    Token(String),
    /// Reasoning text.
    Thinking(String),
    /// A tool call started.
    Tool(ToolStart),
    /// A tool call settled.
    ToolMeta {
        /// The call id.
        id: String,
        /// Pass or fail.
        ok: Option<bool>,
        /// How long it took.
        elapsed_ms: Option<f64>,
    },
    /// The gate refused something.
    Block {
        /// Why.
        reason: String,
        /// How bad.
        severity: String,
    },
    /// The turn ended.
    Done {
        /// The authoritative full reply.
        text: Option<String>,
    },
    /// The model returned nothing.
    NoResponse,
    /// Status, not conversation: ignored.
    Other,
}

impl std::fmt::Debug for JournalEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Token(t) => f.debug_tuple("Token").field(&Redacted(t)).finish(),
            Self::Thinking(t) => f.debug_tuple("Thinking").field(&Redacted(t)).finish(),
            Self::Tool(t) => f.debug_tuple("Tool").field(t).finish(),
            Self::ToolMeta { id, ok, elapsed_ms } => f
                .debug_struct("ToolMeta")
                .field("id", &Redacted(id))
                .field("ok", ok)
                .field("elapsed_ms", elapsed_ms)
                .finish(),
            Self::Block { reason, severity } => f
                .debug_struct("Block")
                .field("reason", &Redacted(reason))
                .field("severity", &Redacted(severity))
                .finish(),
            Self::Done { text } => f
                .debug_struct("Done")
                .field("text", &text.as_deref().map(Redacted))
                .finish(),
            Self::NoResponse => f.write_str("NoResponse"),
            Self::Other => f.write_str("Other"),
        }
    }
}

/// The result of [`TurnJournal::since`].
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS result")]
pub struct Replay {
    /// Settled turns after the cursor, then the live turn.
    pub turns: Vec<TranscriptTurn>,
    /// False when a turn after the cursor has already been evicted.
    pub complete: bool,
}

/// Append `delta`, stopping at the first char past `cap` units; [`clip`] cuts the same prefix.
fn append_up_to(text: &mut String, units: &mut usize, delta: &str, cap: usize) {
    if *units >= cap {
        return;
    }
    for c in delta.chars() {
        text.push(c);
        *units += c.len_utf16();
        if *units > cap {
            break;
        }
    }
}

#[derive(Default)]
struct LiveTurn {
    seq: u64,
    text: String,
    /// UTF-16 length of `text`.
    text_units: usize,
    thinking: String,
    thinking_units: usize,
    tools: Vec<ToolRecord>,
    blocks: Vec<GateBlock>,
}

impl LiveTurn {
    fn turn(&self, text: String) -> TranscriptTurn {
        let mut turn = TranscriptTurn::new(Role::Assistant, text);
        turn.seq = Some(self.seq);
        if !self.thinking.is_empty() {
            turn.thinking = Some(clip(&self.thinking, THINKING_CLIP).into_owned());
        }
        if !self.tools.is_empty() {
            turn.tools = Some(self.tools.clone());
        }
        if !self.blocks.is_empty() {
            turn.blocks = Some(self.blocks.clone());
        }
        turn
    }
}

/// The journal. Every accessor returns copies.
pub struct TurnJournal {
    max_turns: usize,
    settled: VecDeque<TranscriptTurn>,
    live: Option<LiveTurn>,
    next_seq: u64,
    /// Highest sequence number ever evicted (0: nothing was).
    evicted_through: u64,
}

impl std::fmt::Debug for TurnJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnJournal")
            .field("max_turns", &self.max_turns)
            .field("settled", &self.settled.len())
            .field("live", &self.live.as_ref().map(|l| l.seq))
            .field("next_seq", &self.next_seq)
            .field("evicted_through", &self.evicted_through)
            .finish()
    }
}

impl Default for TurnJournal {
    fn default() -> Self {
        Self::with_max_turns(DEFAULT_MAX_TURNS)
    }
}

impl TurnJournal {
    /// A journal retaining `max_turns` settled turns; 0 means [`DEFAULT_MAX_TURNS`], as in the TS.
    #[must_use]
    pub fn with_max_turns(max_turns: usize) -> Self {
        Self {
            max_turns: if max_turns == 0 {
                DEFAULT_MAX_TURNS
            } else {
                max_turns
            },
            settled: VecDeque::new(),
            live: None,
            next_seq: 1,
            evicted_through: 0,
        }
    }

    /// Append a settled user turn and return its number. A new prompt first settles the in-flight answer.
    pub fn user(&mut self, text: &str, from: Option<&str>) -> u64 {
        if let Some(mut live) = self.live.take() {
            let answer = clip_owned(std::mem::take(&mut live.text), TRANSCRIPT_CLIP);
            self.push(live.turn(answer));
        }
        let seq = self.mint();
        let mut turn = TranscriptTurn::new(Role::User, clip(text, TRANSCRIPT_CLIP));
        turn.seq = Some(seq);
        turn.from = from
            .filter(|f| !f.is_empty())
            .map(|f| clip(f, FIELD_CLIP).into_owned());
        self.push(turn);
        seq
    }

    /// Fold one master-session event. Returns the number of the turn it went into, or `None` when the
    /// journal ignores it.
    pub fn fold(&mut self, event: JournalEvent) -> Option<u64> {
        match event {
            JournalEvent::Token(text) => {
                let live = self.ensure_live();
                append_up_to(&mut live.text, &mut live.text_units, &text, TRANSCRIPT_CLIP);
                Some(live.seq)
            }
            JournalEvent::Thinking(text) => {
                let live = self.ensure_live();
                append_up_to(
                    &mut live.thinking,
                    &mut live.thinking_units,
                    &text,
                    THINKING_CLIP,
                );
                Some(live.seq)
            }
            JournalEvent::Tool(start) => {
                let live = self.ensure_live();
                if live.tools.len() < MAX_TOOLS_PER_TURN {
                    live.tools.push(tool_record(start));
                }
                Some(live.seq)
            }
            JournalEvent::ToolMeta { id, ok, elapsed_ms } => {
                let live = self.live.as_mut().filter(|_| !id.is_empty())?;
                let rec = live
                    .tools
                    .iter_mut()
                    .find(|t| t.id.as_deref() == Some(id.as_str()))?;
                rec.ok = ok.or(rec.ok);
                rec.elapsed_ms = elapsed_ms.filter(|ms| ms.is_finite()).or(rec.elapsed_ms);
                Some(live.seq)
            }
            JournalEvent::Block { reason, severity } => {
                let live = self.ensure_live();
                if live.blocks.len() < MAX_BLOCKS_PER_TURN {
                    live.blocks.push(GateBlock {
                        reason: clip_owned(reason, FIELD_CLIP),
                        severity: clip_owned(severity, FIELD_CLIP),
                    });
                }
                Some(live.seq)
            }
            JournalEvent::Done { text } => {
                let authoritative = text.filter(|t| !t.is_empty());
                if self.live.is_none() && authoritative.is_none() {
                    return None;
                }
                self.ensure_live();
                let mut live = self.live.take()?;
                let answer = authoritative.unwrap_or_else(|| std::mem::take(&mut live.text));
                self.push(live.turn(clip_owned(answer, TRANSCRIPT_CLIP)));
                Some(live.seq)
            }
            JournalEvent::NoResponse => {
                self.ensure_live();
                let live = self.live.take()?;
                self.push(live.turn(String::new()));
                Some(live.seq)
            }
            JournalEvent::Other => None,
        }
    }

    /// The in-flight answer, marked live.
    #[must_use]
    pub fn live(&self) -> Option<TranscriptTurn> {
        let live = self.live.as_ref()?;
        let mut turn = live.turn(clip(&live.text, TRANSCRIPT_CLIP).into_owned());
        turn.live = true;
        Some(turn)
    }

    /// Settled turns after `since` (all retained ones for `None`), then the live turn.
    #[must_use]
    pub fn since(&self, since: Option<u64>) -> Replay {
        let mut turns: Vec<TranscriptTurn> = self
            .settled
            .iter()
            .filter(|t| since.is_none_or(|s| t.seq.unwrap_or(0) > s))
            .cloned()
            .collect();
        turns.extend(self.live());
        Replay {
            turns,
            complete: since.is_none_or(|s| self.evicted_through <= s),
        }
    }

    /// The newest settled turn's number (0 when none).
    #[must_use]
    pub fn last_settled_seq(&self) -> u64 {
        self.settled.back().and_then(|t| t.seq).unwrap_or(0)
    }

    fn mint(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
    }

    /// The assistant turn's number is minted on its first event, so an idle session mints nothing.
    fn ensure_live(&mut self) -> &mut LiveTurn {
        let next_seq = &mut self.next_seq;
        self.live.get_or_insert_with(|| {
            let seq = *next_seq;
            *next_seq += 1;
            LiveTurn {
                seq,
                ..LiveTurn::default()
            }
        })
    }

    fn push(&mut self, turn: TranscriptTurn) {
        self.settled.push_back(turn);
        while self.settled.len() > self.max_turns {
            if let Some(dropped) = self.settled.pop_front() {
                self.evicted_through = self.evicted_through.max(dropped.seq.unwrap_or(0));
            }
        }
    }
}

/// The recorded form of a `tool` event: bounded, with the diffstat sized from the unclipped code.
fn tool_record(start: ToolStart) -> ToolRecord {
    let diff = start
        .code
        .as_ref()
        .and_then(|c| chip_diffstat(&c.chip_code()));
    let cap = |text: Option<String>| text.map(|t| clip_owned(t, TOOL_CODE_CLIP));
    ToolRecord {
        // Matched whole by `tool-meta`, so an over-long id is dropped rather than clipped.
        id: start
            .id
            .filter(|id| !id.is_empty() && utf16_len(id) <= FIELD_CLIP),
        name: clip_owned(start.name, FIELD_CLIP),
        detail: clip_owned(start.detail, FIELD_CLIP),
        code: start.code.map(|c| LaneToolCode {
            path: clip_owned(c.path, FIELD_CLIP),
            content: cap(c.content),
            old_text: cap(c.old_text),
            new_text: cap(c.new_text),
            patch: cap(c.patch),
        }),
        input: start.input.map(|t| clip_owned(t, TOOL_INPUT_CLIP)),
        intent: start.intent.map(|t| clip_owned(t, FIELD_CLIP)),
        ok: None,
        elapsed_ms: None,
        add: diff.map(|d| d.add),
        del: diff.map(|d| d.del),
    }
}

/// The result of [`bound_transcript`].
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS result")]
pub struct Bounded {
    /// The turns that fit.
    pub turns: Vec<TranscriptTurn>,
    /// Whether whole turns were dropped.
    pub trimmed: bool,
}

/// The UTF-8 size of `JSON.stringify(value)`.
fn json_len(value: &Value) -> usize {
    value.to_string().len()
}

/// Fit a replay's JSON under `budget` bytes, shedding the least valuable detail first and
/// the oldest first within each tier: tool code bodies, then thinking, then whole turns. Only the last sets
/// `trimmed`. The input is not changed.
#[must_use]
pub fn bound_transcript(turns: &[TranscriptTurn], budget: usize) -> Bounded {
    let mut out = turns.to_vec();
    let mut sizes: Vec<usize> = out.iter().map(|t| json_len(&t.to_json())).collect();
    let mut sum: usize = sizes.iter().sum();
    // `[a,b,c]`: the items, a comma per gap and the two brackets.
    let total = |sum: usize, len: usize| sum + len.saturating_sub(1) + 2;
    let len = out.len();
    let fits = |sum: usize| total(sum, len) <= budget;
    if fits(sum) {
        return Bounded {
            turns: out,
            trimmed: false,
        };
    }

    for (turn, size) in out.iter_mut().zip(&mut sizes) {
        for i in 0..turn.tools.as_ref().map_or(0, Vec::len) {
            let Some(code) = turn
                .tools
                .as_mut()
                .and_then(|t| t[i].code.as_mut())
                .filter(|c| {
                    c.content.is_some()
                        || c.old_text.is_some()
                        || c.new_text.is_some()
                        || c.patch.is_some()
                })
            else {
                continue;
            };
            // The code object is a substring of the turn's JSON, so only it needs measuring.
            let before = json_len(&code_json(code));
            *code = LaneToolCode {
                path: std::mem::take(&mut code.path),
                ..LaneToolCode::default()
            };
            let saved = before - json_len(&code_json(code));
            *size -= saved;
            sum -= saved;
            if fits(sum) {
                return Bounded {
                    turns: out,
                    trimmed: false,
                };
            }
        }
    }
    for (turn, size) in out.iter_mut().zip(&mut sizes) {
        if turn.thinking.take().is_none() {
            continue;
        }
        let now = json_len(&turn.to_json());
        sum -= *size - now;
        *size = now;
        if fits(sum) {
            return Bounded {
                turns: out,
                trimmed: false,
            };
        }
    }
    let mut drop = 0;
    while drop < len && total(sum, len - drop) > budget {
        sum -= sizes[drop];
        drop += 1;
    }
    out.drain(..drop);
    Bounded {
        turns: out,
        trimmed: drop > 0,
    }
}

#[cfg(test)]
mod tests {
    use super::append_up_to;

    #[test]
    fn an_in_flight_answer_holds_no_more_than_its_clip_needs() {
        let (mut text, mut units) = (String::new(), 0);
        append_up_to(&mut text, &mut units, &"a".repeat(100), 10);
        append_up_to(&mut text, &mut units, "b", 10);
        assert_eq!((text.len(), units), (11, 11));
    }
}
