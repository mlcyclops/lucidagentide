// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/linediff.test.ts`, one test per TS test.

use lucid_relay_client::linediff::{
    DiffKind, DiffRow, DiffStat, PatchLineType, diff_stat, line_diff, patch_line_type, patch_stat,
};

fn kinds(rows: &[DiffRow<'_>]) -> String {
    rows.iter()
        .map(|r| format!("{}:{}", &r.kind.as_str()[..1], r.text))
        .collect::<Vec<_>>()
        .join("|")
}

fn stat(add: usize, del: usize) -> DiffStat {
    DiffStat { add, del }
}

#[test]
fn ts_linediff_a_changed_middle_line_keeps_context() {
    let rows = line_diff("a\nb\nc", "a\nB\nc");
    assert_eq!(kinds(&rows), "c:a|d:b|a:B|c:c");
    assert_eq!(diff_stat(&rows), stat(1, 1));
}

#[test]
fn ts_linediff_pure_additions() {
    let rows = line_diff("a\nb", "a\nb\nc\nd");
    assert_eq!(diff_stat(&rows), stat(2, 0));
    let added: Vec<&str> = rows
        .iter()
        .filter(|r| r.kind == DiffKind::Add)
        .map(|r| &*r.text)
        .collect();
    assert_eq!(added, ["c", "d"]);
}

#[test]
fn ts_linediff_pure_deletions() {
    assert_eq!(diff_stat(&line_diff("a\nb\nc", "a")), stat(0, 2));
}

#[test]
fn ts_linediff_identical_text_is_all_context() {
    let rows = line_diff("x\ny", "x\ny");
    assert_eq!(diff_stat(&rows), stat(0, 0));
    assert!(rows.iter().all(|r| r.kind == DiffKind::Ctx));
}

#[test]
fn ts_linediff_a_trailing_newline_does_not_create_a_phantom_blank_row() {
    assert_eq!(diff_stat(&line_diff("a\n", "a\n")), stat(0, 0));
    assert_eq!(line_diff("a\n", "a\n").len(), 1);
}

#[test]
fn ts_linediff_empty_old_is_all_additions_empty_new_all_deletions() {
    assert_eq!(diff_stat(&line_diff("", "a\nb")), stat(2, 0));
    assert_eq!(diff_stat(&line_diff("a\nb", "")), stat(0, 2));
}

#[test]
fn ts_linediff_insertion_in_the_middle_keeps_surrounding_context() {
    assert_eq!(kinds(&line_diff("a\nc", "a\nb\nc")), "c:a|a:b|c:c");
}

#[test]
fn ts_linediff_classifies_content_header_and_anchor_directives() {
    assert_eq!(patch_line_type("+<h1>Hi</h1>"), PatchLineType::Add);
    assert_eq!(patch_line_type("-<h1>Old</h1>"), PatchLineType::Del);
    assert_eq!(patch_line_type("\u{2212}removed"), PatchLineType::Del);
    assert_eq!(patch_line_type("[C:/x.html#1B0F]"), PatchLineType::Meta);
    assert_eq!(patch_line_type("SWAP 5.=5:"), PatchLineType::Meta);
    assert_eq!(patch_line_type("  unchanged"), PatchLineType::Ctx);
}

#[test]
fn ts_linediff_patch_stat_counts_content_lines_only() {
    let patch = "[file#ab]\nSWAP 5.=5:\n-old line\n+new line\n+extra";
    assert_eq!(patch_stat(patch), stat(2, 1));
}

/// Not in the TS file: the size guard, which the TS only states in a comment.
#[test]
fn past_the_cell_limit_the_diff_is_coarse() {
    let old = "same\n".repeat(2001);
    let new = "same\n".repeat(2000);
    let rows = line_diff(&old, &new);
    assert_eq!(diff_stat(&rows), stat(2000, 2001));
}
