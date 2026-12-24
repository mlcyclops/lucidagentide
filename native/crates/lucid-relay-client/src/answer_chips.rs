// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/answer_chips.ts` (P-CHAT.B): classify a tool call, size its chip, and thread
//! the chips back into a settled answer at fence-aware block boundaries.
//!
//! Anchors ([`ToolMark::offset`]) are UTF-16 code units, compared with offsets into the answer with `\r\n`
//! collapsed to `\n`. The TS caller passes the raw buffer length, which is larger by one per earlier CRLF.

use std::borrow::Cow;

use crate::linediff::{DiffStat, diff_stat, line_diff, patch_stat};
use crate::support::{Redacted, collapse_ws, js_trim, utf16_len, utf16_prefix};

/// `CHIP_DETAIL_MAX`, in UTF-16 units.
const CHIP_DETAIL_MAX: usize = 64;

/// A tool step's authored code, enough to size a diffstat. `Debug` prints lengths only.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS `ChipCode`")]
pub struct ChipCode<'a> {
    /// Written file content (all adds).
    pub content: Option<&'a str>,
    /// Edit old text.
    pub old_text: Option<&'a str>,
    /// Edit new text.
    pub new_text: Option<&'a str>,
    /// Hashline patch.
    pub patch: Option<&'a str>,
}

impl std::fmt::Debug for ChipCode<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChipCode")
            .field("content", &self.content.map(Redacted))
            .field("old_text", &self.old_text.map(Redacted))
            .field("new_text", &self.new_text.map(Redacted))
            .field("patch", &self.patch.map(Redacted))
            .finish()
    }
}

/// Whether the call ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a call ran or it did not")]
pub enum ToolOutcome {
    /// It ran.
    Ran,
    /// It did not run (the amber chip).
    Failed,
}

/// Category of a chip; drives its icon and accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum ChipKind {
    /// Read a file.
    Read,
    /// Search or list.
    Search,
    /// Edit or patch.
    Edit,
    /// Write or create.
    Write,
    /// Shell or eval.
    Run,
    /// Web fetch.
    Fetch,
    /// Delegation.
    Task,
    /// Anything else.
    Other,
}

impl ChipKind {
    /// The TS `ChipKind` string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Search => "search",
            Self::Edit => "edit",
            Self::Write => "write",
            Self::Run => "run",
            Self::Fetch => "fetch",
            Self::Task => "task",
            Self::Other => "other",
        }
    }
}

/// A compact tool chip. `Debug` hides the detail (a command, path or query).
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS `ToolChip`")]
pub struct ToolChip {
    /// Category.
    pub kind: ChipKind,
    /// The tool word shown bold.
    pub k: String,
    /// Whitespace-collapsed, truncated detail.
    pub detail: String,
    /// Added and removed lines of an edit, write or patch step.
    pub diffstat: Option<DiffStat>,
    /// The call did not run.
    pub failed: bool,
}

impl std::fmt::Debug for ToolChip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolChip")
            .field("kind", &self.kind)
            .field("k", &self.k)
            .field("detail", &Redacted(&self.detail))
            .field("diffstat", &self.diffstat)
            .field("failed", &self.failed)
            .finish()
    }
}

/// A tool call captured while streaming: where it fired, its chip and the caller's payload.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the fields of the TS `ToolMark`")]
pub struct ToolMark<T> {
    /// Answer length (UTF-16 units) when the tool ran.
    pub offset: usize,
    /// The chip.
    pub chip: ToolChip,
    /// Opaque payload handed back with the chip.
    pub data: T,
}

impl<T> std::fmt::Debug for ToolMark<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolMark")
            .field("offset", &self.offset)
            .field("chip", &self.chip)
            .finish_non_exhaustive()
    }
}

/// One ordered piece of a settled turn. `Debug` hides the prose and the payload.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum TurnPart<T> {
    /// A run of answer markdown.
    Prose {
        /// Trimmed markdown.
        md: String,
    },
    /// A tool chip between blocks.
    Chip {
        /// The chip.
        chip: ToolChip,
        /// The mark's payload.
        data: T,
    },
}

impl<T> std::fmt::Debug for TurnPart<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Prose { md } => f.debug_struct("Prose").field("md", &Redacted(md)).finish(),
            Self::Chip { chip, .. } => f
                .debug_struct("Chip")
                .field("chip", chip)
                .finish_non_exhaustive(),
        }
    }
}

/// `classifyTool`. Edit and write win before the read and search set.
#[must_use]
pub fn classify_tool(name: &str) -> ChipKind {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["edit", "patch", "apply"]) {
        ChipKind::Edit
    } else if has(&["write", "notebook", "create"]) {
        ChipKind::Write
    } else if has(&["read", "grep", "glob", "search", "find", "list"]) || n.starts_with("ls") {
        if n.contains("read") {
            ChipKind::Read
        } else {
            ChipKind::Search
        }
    } else if has(&["bash", "shell", "run", "exec", "command", "eval"]) {
        ChipKind::Run
    } else if has(&["fetch", "web", "http", "browse"]) {
        ChipKind::Fetch
    } else if has(&["task", "agent", "subagent", "delegate"]) {
        ChipKind::Task
    } else {
        ChipKind::Other
    }
}

/// Line count where a trailing newline adds no blank line.
fn count_lines(s: &str) -> usize {
    let t = s.strip_suffix('\n').unwrap_or(s);
    if t.is_empty() {
        0
    } else {
        t.split('\n').count()
    }
}

/// A hashline patch, else a written content, else an old and new pair.
pub(crate) fn chip_diffstat(code: &ChipCode<'_>) -> Option<DiffStat> {
    if let Some(patch) = code.patch {
        return Some(patch_stat(patch));
    }
    if let Some(content) = code.content {
        return Some(DiffStat {
            add: count_lines(content),
            del: 0,
        });
    }
    if code.old_text.is_some() || code.new_text.is_some() {
        return Some(diff_stat(&line_diff(
            code.old_text.unwrap_or(""),
            code.new_text.unwrap_or(""),
        )));
    }
    None
}

/// `toolChip`.
#[must_use]
pub fn tool_chip(
    name: &str,
    detail: &str,
    code: Option<&ChipCode<'_>>,
    outcome: ToolOutcome,
) -> ToolChip {
    let mut d = collapse_ws(detail);
    if utf16_len(&d) > CHIP_DETAIL_MAX {
        // Single spaces only by now, so `trimEnd` is one `trim_end_matches`.
        let cut: Cow<'_, str> = utf16_prefix(&d, CHIP_DETAIL_MAX - 1);
        d = format!("{}\u{2026}", cut.trim_end_matches(' '));
    }
    ToolChip {
        kind: classify_tool(name),
        k: js_trim(if name.is_empty() { "tool" } else { name }).to_owned(),
        detail: d,
        diffstat: code.and_then(chip_diffstat),
        failed: outcome == ToolOutcome::Failed,
    }
}

/// `^\s*(?:```|~~~)`.
fn is_fence(line: &str) -> bool {
    let t = js_trim(line);
    t.starts_with("```") || t.starts_with("~~~")
}

/// Safe cut points as `(utf16, byte)` offsets, ascending: the start, every block boundary outside a fence
/// (a line whose previous line is blank), and the end.
fn cuts(text: &str) -> Vec<(usize, usize)> {
    let mut cuts = vec![(0, 0)];
    let (mut units, mut bytes) = (0, 0);
    let mut in_fence = false;
    let (mut prev_interior, mut prev_blank) = (false, false);
    for (i, line) in text.split('\n').enumerate() {
        let interior = if is_fence(line) {
            in_fence = !in_fence;
            true
        } else {
            in_fence
        };
        if i > 0 && !interior && !prev_interior && prev_blank {
            cuts.push((units, bytes));
        }
        prev_interior = interior;
        prev_blank = js_trim(line).is_empty();
        units += utf16_len(line) + 1;
        bytes += line.len() + 1;
    }
    // Every line counted one newline, the last has none.
    cuts.push((units - 1, text.len()));
    cuts
}

/// `interleaveChips`: each mark snaps up to the next safe cut, so a chip is never mid-paragraph or inside
/// a fence. Marks need not be sorted; those on one cut keep their offset order.
#[must_use]
pub fn interleave_chips<T>(md: &str, marks: Vec<ToolMark<T>>) -> Vec<TurnPart<T>> {
    let text: Cow<'_, str> = if md.contains("\r\n") {
        Cow::Owned(md.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(md)
    };
    let prose = |from: usize, to: usize| {
        let md = js_trim(&text[from..to]);
        (!md.is_empty()).then(|| TurnPart::Prose { md: md.to_owned() })
    };
    if marks.is_empty() {
        return prose(0, text.len()).into_iter().collect();
    }
    let cuts = cuts(&text);
    let end = cuts[cuts.len() - 1];
    let mut sorted: Vec<(usize, ToolMark<T>)> = marks
        .into_iter()
        .map(|m| {
            let at = cuts.partition_point(|c| c.0 < m.offset);
            (cuts.get(at).unwrap_or(&end).1, m)
        })
        .collect();
    sorted.sort_by_key(|(cut, m)| (*cut, m.offset));

    let mut parts = Vec::with_capacity(sorted.len() * 2 + 1);
    let mut cursor = 0;
    for (cut, mark) in sorted {
        if cut > cursor {
            parts.extend(prose(cursor, cut));
            cursor = cut;
        }
        parts.push(TurnPart::Chip {
            chip: mark.chip,
            data: mark.data,
        });
    }
    parts.extend(prose(cursor, text.len()));
    parts
}

/// `shouldInterleave`: at least one chip.
#[must_use]
pub fn should_interleave<T>(parts: &[TurnPart<T>]) -> bool {
    parts.iter().any(|p| matches!(p, TurnPart::Chip { .. }))
}

/// `chipsInterleave`: a chip sits between two prose parts.
#[must_use]
pub fn chips_interleave<T>(parts: &[TurnPart<T>]) -> bool {
    let is_prose = |p: &TurnPart<T>| matches!(p, TurnPart::Prose { .. });
    let (Some(first), Some(last)) = (
        parts.iter().position(is_prose),
        parts.iter().rposition(is_prose),
    ) else {
        return false;
    };
    should_interleave(&parts[first..=last])
}
