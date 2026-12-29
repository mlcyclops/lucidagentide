// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/linediff.ts` (P-CHAT.1, ADR-0104): an LCS line diff for edit previews, and
//! the classifier for omp hashline patch lines. Past [`MAX_CELLS`] the diff degrades to "all old removed,
//! all new added" (still correct, not minimal).

use std::borrow::Cow;

use crate::support::Redacted;

/// `MAX_CELLS`: beyond this many LCS cells (about 2000 x 2000 lines) the diff goes coarse.
pub const MAX_CELLS: usize = 4_000_000;

/// The type of one diff row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum DiffKind {
    /// Added line.
    Add,
    /// Removed line.
    Del,
    /// Unchanged context.
    Ctx,
}

impl DiffKind {
    /// The TS `type` string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Del => "del",
            Self::Ctx => "ctx",
        }
    }
}

/// `DiffRow`. The text borrows from the diffed input. `Debug` prints its length only (file content).
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the two fields of the TS type")]
pub struct DiffRow<'a> {
    /// Add, del or ctx.
    pub kind: DiffKind,
    /// The line, without its newline.
    pub text: Cow<'a, str>,
}

impl std::fmt::Debug for DiffRow<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiffRow")
            .field("kind", &self.kind)
            .field("text", &Redacted(&self.text))
            .finish()
    }
}

/// Added and removed line counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the two fields of the TS type")]
pub struct DiffStat {
    /// Added lines.
    pub add: usize,
    /// Removed lines.
    pub del: usize,
}

/// `split("\n")` without the trailing empty line it makes for a text ending in `\n`.
fn lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// `lineDiff`: rows of `old` to `new`, in order.
#[must_use]
#[expect(
    clippy::many_single_char_names,
    reason = "the LCS names of linediff.ts (a, b, n, m, i, j)"
)]
pub fn line_diff<'a>(old: &'a str, new: &'a str) -> Vec<DiffRow<'a>> {
    let (a, b) = (lines(old), lines(new));
    let (n, m) = (a.len(), b.len());
    let row = |kind, text| DiffRow {
        kind,
        text: Cow::Borrowed(text),
    };
    if n.checked_mul(m).is_none_or(|cells| cells > MAX_CELLS) || n == 0 || m == 0 {
        return a
            .iter()
            .map(|t| row(DiffKind::Del, t))
            .chain(b.iter().map(|t| row(DiffKind::Add, t)))
            .collect();
    }
    // LCS table, flat: rows are lines of `old`, columns lines of `new`.
    let w = m + 1;
    let mut dp = vec![0_u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * w + j] = if a[i] == b[j] {
                dp[(i + 1) * w + j + 1] + 1
            } else {
                dp[(i + 1) * w + j].max(dp[i * w + j + 1])
            };
        }
    }
    let mut rows = Vec::with_capacity(n.max(m));
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            rows.push(row(DiffKind::Ctx, a[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * w + j] >= dp[i * w + j + 1] {
            rows.push(row(DiffKind::Del, a[i]));
            i += 1;
        } else {
            rows.push(row(DiffKind::Add, b[j]));
            j += 1;
        }
    }
    rows.extend(a[i..].iter().map(|t| row(DiffKind::Del, t)));
    rows.extend(b[j..].iter().map(|t| row(DiffKind::Add, t)));
    rows
}

/// `diffStat`: the "+N -M" of a collapsed step.
#[must_use]
pub fn diff_stat(rows: &[DiffRow<'_>]) -> DiffStat {
    let mut s = DiffStat::default();
    for r in rows {
        match r.kind {
            DiffKind::Add => s.add += 1,
            DiffKind::Del => s.del += 1,
            DiffKind::Ctx => {}
        }
    }
    s
}

/// The class of a hashline patch line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum PatchLineType {
    /// `+` content.
    Add,
    /// `-` or U+2212 content.
    Del,
    /// Header (`[path#hash]`) or anchor directive.
    Meta,
    /// Anything else.
    Ctx,
}

impl PatchLineType {
    /// The TS `PatchLineType` string.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Del => "del",
            Self::Meta => "meta",
            Self::Ctx => "ctx",
        }
    }
}

/// `patchLineType`.
#[must_use]
pub fn patch_line_type(line: &str) -> PatchLineType {
    const DIRECTIVES: [&str; 7] = ["SWAP", "KEEP", "DEL", "INS", "MOVE", "REPL", "@"];
    if line.starts_with('+') {
        PatchLineType::Add
    } else if line.starts_with(['-', '\u{2212}']) {
        PatchLineType::Del
    } else if line.starts_with('[') || DIRECTIVES.iter().any(|d| line.starts_with(d)) {
        PatchLineType::Meta
    } else {
        PatchLineType::Ctx
    }
}

/// `patchStat`: added and removed content lines of a patch.
#[must_use]
pub fn patch_stat(patch: &str) -> DiffStat {
    let mut s = DiffStat::default();
    for line in patch.split('\n') {
        match patch_line_type(line) {
            PatchLineType::Add => s.add += 1,
            PatchLineType::Del => s.del += 1,
            PatchLineType::Meta | PatchLineType::Ctx => {}
        }
    }
    s
}
