// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/lane_transcript.ts` (P-FLEET.L7): the lane card's transcript model. Stable
//! ids, the chip glance line, the chevron body and the clipboard text. The chip comes from
//! [`crate::answer_chips`] and diff rows from [`crate::linediff`], so both surfaces agree.
//!
//! Every type here carries commands, file content or prose, so `Debug` prints lengths for those.

use std::borrow::Cow;

use crate::answer_chips::{ChipCode, ToolChip, ToolOutcome, tool_chip};
use crate::linediff::{DiffKind, DiffRow, PatchLineType, line_diff, patch_line_type};
use crate::support::{Redacted, collapse_ws, js_trim, utf16_len, utf16_prefix};
use crate::tool_describe::{ToolCall, describe_tool};

/// `LANE_INPUT_CAP`, in UTF-16 units.
pub const LANE_INPUT_CAP: usize = 4 * 1024;
/// `LANE_DIFF_ROWS_CAP`.
pub const LANE_DIFF_ROWS_CAP: usize = 400;
const LIVE_LABEL: &str = "[assistant, in progress]";

/// `LaneToolCode`: the code a call authored.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct LaneToolCode {
    /// The file.
    pub path: String,
    /// Written content.
    pub content: Option<String>,
    /// Edit old text.
    pub old_text: Option<String>,
    /// Edit new text.
    pub new_text: Option<String>,
    /// Hashline patch.
    pub patch: Option<String>,
}

impl LaneToolCode {
    /// The borrowed view [`tool_chip`] sizes its diffstat from.
    #[must_use]
    pub fn chip_code(&self) -> ChipCode<'_> {
        ChipCode {
            content: self.content.as_deref(),
            old_text: self.old_text.as_deref(),
            new_text: self.new_text.as_deref(),
            patch: self.patch.as_deref(),
        }
    }
}

impl std::fmt::Debug for LaneToolCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneToolCode")
            .field("path", &Redacted(&self.path))
            .field("content", &self.content.as_deref().map(Redacted))
            .field("old_text", &self.old_text.as_deref().map(Redacted))
            .field("new_text", &self.new_text.as_deref().map(Redacted))
            .field("patch", &self.patch.as_deref().map(Redacted))
            .finish()
    }
}

/// Whether a row's call is still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum LaneToolStatus {
    /// No terminal update yet.
    Open,
    /// Ran.
    Done,
    /// Did not run.
    Failed,
}

/// `LaneToolRow`: one tool call in a lane transcript.
#[derive(Clone, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct LaneToolRow {
    /// Stable row id.
    pub id: String,
    /// Tool name.
    pub name: String,
    /// The call title.
    pub detail: String,
    /// Authored code.
    pub code: Option<LaneToolCode>,
    /// Bounded, code-stripped rawInput: the command used.
    pub input: Option<String>,
    /// The chevron is open.
    pub open: bool,
    /// omp's toolCallId, so the settle event finds its row.
    pub call_id: Option<String>,
    /// The agent's intent line.
    pub intent: Option<String>,
    /// `None` for a row without a call id.
    pub status: Option<LaneToolStatus>,
    /// How long the call took.
    pub elapsed_ms: Option<f64>,
}

impl std::fmt::Debug for LaneToolRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneToolRow")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("detail", &Redacted(&self.detail))
            .field("code", &self.code)
            .field("input", &self.input.as_deref().map(Redacted))
            .field("open", &self.open)
            .field("call_id", &self.call_id)
            .field("intent", &self.intent.as_deref().map(Redacted))
            .field("status", &self.status)
            .field("elapsed_ms", &self.elapsed_ms)
            .finish()
    }
}

/// Who spoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum LaneRole {
    /// The person.
    User,
    /// The agent.
    Assistant,
}

/// `LaneTurnRow`.
#[derive(Clone, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS interface")]
pub struct LaneTurnRow {
    /// Stable turn id.
    pub id: String,
    /// Who spoke.
    pub role: LaneRole,
    /// Prose.
    pub text: String,
    /// Reasoning.
    pub thinking: Option<String>,
    /// Tool trail.
    pub tools: Vec<LaneToolRow>,
    /// Why the turn failed.
    pub error: Option<String>,
    /// `data:` URLs of pasted images.
    pub images: Vec<String>,
}

impl std::fmt::Debug for LaneTurnRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneTurnRow")
            .field("id", &self.id)
            .field("role", &self.role)
            .field("text", &Redacted(&self.text))
            .field("thinking", &self.thinking.as_deref().map(Redacted))
            .field("tools", &self.tools)
            .field("error", &self.error.as_deref().map(Redacted))
            .field("images", &self.images.len())
            .finish()
    }
}

/// The turn still streaming.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS argument")]
pub struct LiveTurn<'a> {
    /// Prose so far.
    pub text: &'a str,
    /// Reasoning so far.
    pub thinking: Option<&'a str>,
    /// Calls so far.
    pub tools: &'a [LaneToolRow],
}

impl std::fmt::Debug for LiveTurn<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveTurn")
            .field("text", &Redacted(self.text))
            .field("thinking", &self.thinking.map(Redacted))
            .field("tools", &self.tools)
            .finish()
    }
}

/// `LaneChipBody`: what a chevron opens onto.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum LaneChipBody<'a> {
    /// Authored code as diff rows; patch rows are kept raw.
    Diff {
        /// At most [`LANE_DIFF_ROWS_CAP`] rows.
        rows: Vec<DiffRow<'a>>,
    },
    /// The command or rawInput, verbatim apart from its edges.
    Input {
        /// Capped at [`LANE_INPUT_CAP`] plus a marker line.
        text: Cow<'a, str>,
    },
    /// Neither: the tool title.
    Detail {
        /// Never empty.
        text: String,
    },
}

impl std::fmt::Debug for LaneChipBody<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Diff { rows } => f.debug_struct("Diff").field("rows", rows).finish(),
            Self::Input { text } => f
                .debug_struct("Input")
                .field("text", &Redacted(text))
                .finish(),
            Self::Detail { text } => f
                .debug_struct("Detail")
                .field("text", &Redacted(text))
                .finish(),
        }
    }
}

/// A chip and whether it has anything to reveal.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `ToolChip & { hasBody }`")]
pub struct LaneChip {
    /// The same chip the master composer shows.
    pub chip: ToolChip,
    /// False when the chevron would be dead.
    pub has_body: bool,
}

/// Text a person could read: whitespace alone is nothing.
fn filled(s: Option<&str>) -> bool {
    s.is_some_and(|s| !js_trim(s).is_empty())
}

/// What [`lane_chip_body`] builds from, in the chip's precedence.
#[derive(Clone, Copy)]
enum Source<'a> {
    Patch(&'a str),
    Content(&'a str),
    Pair(&'a str, &'a str),
    Input(&'a str),
    Detail,
}

/// The one decision behind both `has_body` and the body. It never diffs, so sizing a chip is cheap.
fn source(t: &LaneToolRow) -> Option<Source<'_>> {
    if let Some(c) = &t.code {
        let ChipCode {
            content,
            old_text,
            new_text,
            patch,
        } = c.chip_code();
        if let Some(patch) = patch.filter(|p| !js_trim(p).is_empty()) {
            return Some(Source::Patch(patch));
        }
        if let Some(content) = content.filter(|c| !js_trim(c).is_empty()) {
            return Some(Source::Content(content));
        }
        if filled(old_text) || filled(new_text) {
            return Some(Source::Pair(old_text.unwrap_or(""), new_text.unwrap_or("")));
        }
    }
    if let Some(input) = t.input.as_deref().filter(|i| !js_trim(i).is_empty()) {
        return Some(Source::Input(input));
    }
    (filled(Some(&t.detail)) || filled(Some(&t.name))).then_some(Source::Detail)
}

/// `mintId`: monotone per lane. A non-finite counter collapses to 0 rather than minting `tNaN`.
#[must_use]
pub fn mint_id(prefix: &str, seq: f64) -> String {
    let p = js_trim(prefix);
    let p = if p.is_empty() { "id" } else { p };
    let n = if seq.is_finite() { seq.trunc() } else { 0.0 };
    // JS prints -0 as "0".
    let n = if n == 0.0 { 0.0 } else { n };
    format!("{p}{n}")
}

/// `laneToolDoing`: what the row is doing, in plain words.
#[must_use]
pub fn lane_tool_doing(t: &LaneToolRow) -> String {
    describe_tool(&ToolCall {
        name: &t.name,
        kind: Some(&t.name),
        title: Some(&t.detail),
        intent: t.intent.as_deref(),
        input: t.input.as_deref(),
        path: t.code.as_ref().map(|c| c.path.as_str()),
    })
    .doing
}

/// `settleToolRow`: close the row its call opened. False when no row carries the id.
pub fn settle_tool_row(
    rows: &mut [LaneToolRow],
    call_id: &str,
    outcome: ToolOutcome,
    elapsed_ms: Option<f64>,
) -> bool {
    let Some(row) = rows
        .iter_mut()
        .find(|r| r.call_id.as_deref() == Some(call_id))
    else {
        return false;
    };
    row.status = Some(match outcome {
        ToolOutcome::Ran => LaneToolStatus::Done,
        ToolOutcome::Failed => LaneToolStatus::Failed,
    });
    if let Some(ms) = elapsed_ms.filter(|ms| ms.is_finite() && *ms >= 0.0) {
        row.elapsed_ms = Some(ms);
    }
    true
}

/// `laneChip`.
#[must_use]
pub fn lane_chip(t: &LaneToolRow) -> LaneChip {
    let code = t.code.as_ref().map(LaneToolCode::chip_code);
    let outcome = if t.status == Some(LaneToolStatus::Failed) {
        ToolOutcome::Failed
    } else {
        ToolOutcome::Ran
    };
    LaneChip {
        chip: tool_chip(&t.name, &t.detail, code.as_ref(), outcome),
        has_body: source(t).is_some(),
    }
}

/// A hashline patch already is a diff: every line stays raw and only its colour is classified.
fn patch_rows(patch: &str) -> Vec<DiffRow<'_>> {
    patch
        .strip_suffix('\n')
        .unwrap_or(patch)
        .split('\n')
        .map(|text| DiffRow {
            kind: match patch_line_type(text) {
                PatchLineType::Add => DiffKind::Add,
                PatchLineType::Del => DiffKind::Del,
                PatchLineType::Meta | PatchLineType::Ctx => DiffKind::Ctx,
            },
            text: Cow::Borrowed(text),
        })
        .collect()
}

/// The diff body, with the last kept row saying what was dropped.
fn capped(mut rows: Vec<DiffRow<'_>>) -> LaneChipBody<'_> {
    if rows.len() > LANE_DIFF_ROWS_CAP {
        let hidden = rows.len() - (LANE_DIFF_ROWS_CAP - 1);
        rows.truncate(LANE_DIFF_ROWS_CAP - 1);
        rows.push(DiffRow {
            kind: DiffKind::Ctx,
            text: Cow::Owned(format!(
                "[truncated: {hidden} more rows not shown, an agent card caps a diff at {LANE_DIFF_ROWS_CAP} rows]"
            )),
        });
    }
    LaneChipBody::Diff { rows }
}

fn capped_input(input: &str) -> Cow<'_, str> {
    let v = js_trim(input);
    let len = utf16_len(v);
    if len <= LANE_INPUT_CAP {
        return Cow::Borrowed(v);
    }
    let hidden = len - LANE_INPUT_CAP;
    let kept = utf16_prefix(v, LANE_INPUT_CAP);
    Cow::Owned(format!(
        "{kept}\n[truncated: {hidden} more characters not shown, an agent card caps an input at {LANE_INPUT_CAP} characters]"
    ))
}

/// `laneChipBody`: `None` exactly when [`lane_chip`] says `has_body` is false.
#[must_use]
pub fn lane_chip_body(t: &LaneToolRow) -> Option<LaneChipBody<'_>> {
    Some(match source(t)? {
        Source::Patch(patch) => capped(patch_rows(patch)),
        Source::Content(content) => capped(line_diff("", content)),
        Source::Pair(old, new) => capped(line_diff(old, new)),
        Source::Input(input) => LaneChipBody::Input {
            text: capped_input(input),
        },
        Source::Detail => {
            let detail = collapse_ws(&t.detail);
            LaneChipBody::Detail {
                text: if detail.is_empty() {
                    collapse_ws(&t.name)
                } else {
                    detail
                },
            }
        }
    })
}

/// Two-space indent; a blank line stays blank.
fn indent(s: &str) -> String {
    s.split('\n')
        .map(|l| {
            if js_trim(l).is_empty() {
                String::new()
            } else {
                format!("  {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One diff row as plain text; a row that already carries its sign is not signed twice.
fn diff_line(r: &DiffRow<'_>) -> String {
    let sign = match r.kind {
        DiffKind::Add if !r.text.starts_with('+') => "+",
        DiffKind::Del if !r.text.starts_with(['-', '\u{2212}']) => "-",
        DiffKind::Add | DiffKind::Del | DiffKind::Ctx => "",
    };
    format!("  {sign}{}", r.text)
}

fn tool_copy_text(t: &LaneToolRow) -> String {
    let detail = collapse_ws(&t.detail);
    let name = collapse_ws(&t.name);
    let name = if name.is_empty() { "tool" } else { &name };
    let mut out = format!("[ran: {name}]");
    if !detail.is_empty() {
        out.push(' ');
        out.push_str(&detail);
    }
    match lane_chip_body(t) {
        Some(LaneChipBody::Diff { rows }) => {
            for r in &rows {
                out.push('\n');
                out.push_str(&diff_line(r));
            }
        }
        Some(LaneChipBody::Input { text }) => {
            out.push('\n');
            out.push_str(&indent(&text));
        }
        // The header line already is the detail.
        Some(LaneChipBody::Detail { .. }) | None => {}
    }
    out
}

/// One turn's blocks in fold order: thinking, the tool trail, the prose, the image count, the error.
fn turn_blocks(
    text: &str,
    thinking: Option<&str>,
    tools: &[LaneToolRow],
    error: Option<&str>,
    images: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let thinking = js_trim(thinking.unwrap_or(""));
    if !thinking.is_empty() {
        out.push(format!("[thinking]\n{}", indent(thinking)));
    }
    out.extend(tools.iter().map(tool_copy_text));
    let text = js_trim(text);
    if !text.is_empty() {
        out.push(text.to_owned());
    }
    // A count only: never the data URLs, never "0 images".
    if images > 0 {
        let s = if images == 1 { "" } else { "s" };
        out.push(format!("[{images} image{s} attached]"));
    }
    if filled(error) {
        out.push(format!("[error] {}", collapse_ws(error.unwrap_or(""))));
    }
    out
}

/// `turnCopyText`: plain text; an empty turn is "".
#[must_use]
pub fn turn_copy_text(t: &LaneTurnRow) -> String {
    let blocks = turn_blocks(
        &t.text,
        t.thinking.as_deref(),
        &t.tools,
        t.error.as_deref(),
        t.images.len(),
    );
    if blocks.is_empty() {
        return String::new();
    }
    let who = match t.role {
        LaneRole::User => "[user]",
        LaneRole::Assistant => "[assistant]",
    };
    format!("{who}\n{}", blocks.join("\n"))
}

/// `turnReplyText` (P-FLEET.READ1, ADR-0646): an answer copies its markdown as written; a prompt, or a
/// turn without reply text, copies as [`turn_copy_text`].
#[must_use]
pub fn turn_reply_text(t: &LaneTurnRow) -> Cow<'_, str> {
    let text = js_trim(&t.text);
    if t.role == LaneRole::Assistant && !text.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(turn_copy_text(t))
    }
}

/// `transcriptCopyText`: every non-empty turn, then the live one.
#[must_use]
pub fn transcript_copy_text(turns: &[LaneTurnRow], live: Option<&LiveTurn<'_>>) -> String {
    let mut parts: Vec<String> = turns
        .iter()
        .map(turn_copy_text)
        .filter(|s| !s.is_empty())
        .collect();
    if let Some(live) = live {
        let blocks = turn_blocks(live.text, live.thinking, live.tools, None, 0);
        if !blocks.is_empty() {
            parts.push(format!("{LIVE_LABEL}\n{}", blocks.join("\n")));
        }
    }
    parts.join("\n\n")
}
