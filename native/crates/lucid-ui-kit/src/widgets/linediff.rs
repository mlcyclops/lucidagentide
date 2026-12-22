// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A small line diff for the chat's inline edit preview (`desktop/renderer/linediff.ts`,
//! P-CHAT.1, ADR-0104), plus the classifier for omp hashline patch lines.
//!
//! LCS based, with a size guard: past [`MAX_CELLS`] it degrades to "all old removed, all new
//! added" (still correct, not minimal).

/// Beyond this many LCS cells (about 2000 x 2000 lines) the diff goes coarse.
pub const MAX_CELLS: usize = 4_000_000;

/// A diff row's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of linediff.ts DiffRow types"
)]
pub enum DiffKind {
    /// Added line.
    Add,
    /// Removed line.
    Del,
    /// Unchanged context.
    Ctx,
}

/// One diff row.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiffRow<'a> {
    /// Its kind.
    pub kind: DiffKind,
    /// The line text.
    pub text: &'a str,
}

/// Added and removed line counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiffStat {
    /// Added lines.
    pub add: usize,
    /// Removed lines.
    pub del: usize,
}

fn lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.split('\n').collect();
    // A text ending in "\n" would add a phantom blank row.
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// Line diff of `old` to `new`, in order: context, deletions, additions.
#[expect(
    clippy::many_single_char_names,
    reason = "the LCS names of linediff.ts (a, b, n, m, i, j)"
)]
pub fn line_diff<'a>(old: &'a str, new: &'a str) -> Vec<DiffRow<'a>> {
    let (a, b) = (lines(old), lines(new));
    let row = |kind, text| DiffRow { kind, text };
    let (n, m) = (a.len(), b.len());
    if n.checked_mul(m).is_none_or(|c| c > MAX_CELLS) || n == 0 || m == 0 {
        return a
            .iter()
            .map(|t| row(DiffKind::Del, *t))
            .chain(b.iter().map(|t| row(DiffKind::Add, *t)))
            .collect();
    }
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
    let mut rows = Vec::with_capacity(n + m);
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
    rows.extend(a[i..].iter().map(|t| row(DiffKind::Del, *t)));
    rows.extend(b[j..].iter().map(|t| row(DiffKind::Add, *t)));
    rows
}

/// Count added and removed rows (the collapsed step's "+N -M").
pub fn diff_stat(rows: &[DiffRow<'_>]) -> DiffStat {
    rows.iter().fold(DiffStat::default(), |mut s, r| {
        match r.kind {
            DiffKind::Add => s.add += 1,
            DiffKind::Del => s.del += 1,
            DiffKind::Ctx => {}
        }
        s
    })
}

/// A hashline patch line's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of linediff.ts PatchLineType"
)]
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

/// Classify one patch line.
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

/// Count a patch's added and removed content lines.
pub fn patch_stat(patch: &str) -> DiffStat {
    patch.split('\n').fold(DiffStat::default(), |mut s, l| {
        match patch_line_type(l) {
            PatchLineType::Add => s.add += 1,
            PatchLineType::Del => s.del += 1,
            PatchLineType::Meta | PatchLineType::Ctx => {}
        }
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(rows: &[DiffRow<'_>]) -> String {
        let k = |r: &DiffRow<'_>| match r.kind {
            DiffKind::Add => 'a',
            DiffKind::Del => 'd',
            DiffKind::Ctx => 'c',
        };
        rows.iter()
            .map(|r| format!("{}:{}", k(r), r.text))
            .collect::<Vec<_>>()
            .join("|")
    }

    fn stat(add: usize, del: usize) -> DiffStat {
        DiffStat { add, del }
    }

    #[test]
    fn a_changed_middle_line_keeps_context() {
        let rows = line_diff("a\nb\nc", "a\nB\nc");
        assert_eq!(kinds(&rows), "c:a|d:b|a:B|c:c");
        assert_eq!(diff_stat(&rows), stat(1, 1));
    }

    #[test]
    fn pure_additions() {
        let rows = line_diff("a\nb", "a\nb\nc\nd");
        assert_eq!(diff_stat(&rows), stat(2, 0));
        let added: Vec<_> = rows
            .iter()
            .filter(|r| r.kind == DiffKind::Add)
            .map(|r| r.text)
            .collect();
        assert_eq!(added, ["c", "d"]);
    }

    #[test]
    fn pure_deletions() {
        assert_eq!(diff_stat(&line_diff("a\nb\nc", "a")), stat(0, 2));
    }

    #[test]
    fn identical_text_is_all_context() {
        let rows = line_diff("x\ny", "x\ny");
        assert_eq!(diff_stat(&rows), stat(0, 0));
        assert!(rows.iter().all(|r| r.kind == DiffKind::Ctx));
    }

    #[test]
    fn a_trailing_newline_does_not_create_a_phantom_row() {
        assert_eq!(diff_stat(&line_diff("a\n", "a\n")), stat(0, 0));
        assert_eq!(line_diff("a\n", "a\n").len(), 1);
    }

    #[test]
    fn empty_old_is_all_additions_and_empty_new_all_deletions() {
        assert_eq!(diff_stat(&line_diff("", "a\nb")), stat(2, 0));
        assert_eq!(diff_stat(&line_diff("a\nb", "")), stat(0, 2));
    }

    #[test]
    fn an_insertion_in_the_middle_keeps_context() {
        assert_eq!(kinds(&line_diff("a\nc", "a\nb\nc")), "c:a|a:b|c:c");
    }

    #[test]
    fn classifies_patch_lines() {
        assert_eq!(patch_line_type("+<h1>Hi</h1>"), PatchLineType::Add);
        assert_eq!(patch_line_type("-<h1>Old</h1>"), PatchLineType::Del);
        assert_eq!(patch_line_type("\u{2212}removed"), PatchLineType::Del);
        assert_eq!(patch_line_type("[C:/x.html#1B0F]"), PatchLineType::Meta);
        assert_eq!(patch_line_type("SWAP 5.=5:"), PatchLineType::Meta);
        assert_eq!(patch_line_type("  unchanged"), PatchLineType::Ctx);
    }

    #[test]
    fn patch_stat_counts_content_lines_only() {
        assert_eq!(
            patch_stat("[file#ab]\nSWAP 5.=5:\n-old line\n+new line\n+extra"),
            stat(2, 1)
        );
    }
}
