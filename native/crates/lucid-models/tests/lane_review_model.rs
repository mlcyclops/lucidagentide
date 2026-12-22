// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/lane_review_model.test.ts` (one test per TS test) plus characterization tests whose expected
//! values were taken from running the TS module under bun.
use lucid_models::lane_review_model::*;

const DIFF: &[&str] = &[
    "diff --git a/src/app.ts b/src/app.ts",
    "index 1111111..2222222 100644",
    "--- a/src/app.ts",
    "+++ b/src/app.ts",
    "@@ -1,4 +1,5 @@",
    " import x from 'x';",
    "-const a = 1;",
    "+const a = 2;",
    "+const b = 3;",
    " export { a };",
    " // end",
    "@@ -20,2 +21,2 @@ function tail() {",
    "-  return 1;",
    "+  return 2;",
    "   }",
    "\\ No newline at end of file",
    "diff --git a/docs/new file.md b/docs/new file.md",
    "new file mode 100644",
    "index 0000000..3333333",
    "--- /dev/null",
    "+++ b/docs/new file.md",
    "@@ -0,0 +1,2 @@",
    "+# Title",
    "+--- a horizontal rule, not a header",
    "diff --git a/old.txt b/old.txt",
    "deleted file mode 100644",
    "--- a/old.txt",
    "+++ /dev/null",
    "@@ -1 +0,0 @@",
    "-gone",
    "diff --git a/logo.png b/logo.png",
    "index 4444444..5555555 100644",
    "Binary files a/logo.png and b/logo.png differ",
    "",
];

fn files() -> Vec<ReviewFile> {
    parse_unified_diff(&DIFF.join("\n"), FILE_MAX_ROWS)
}

fn row(kind: ReviewRowKind, old: Option<u64>, new: Option<u64>, text: &str) -> ReviewRow {
    ReviewRow {
        kind,
        old,
        new,
        text: text.to_string(),
    }
}

use ReviewRowKind::{Add, Ctx, Del};

fn sel(from: i64, to: i64) -> HunkSelection {
    HunkSelection { from, to }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "const context; NOTE_MAX_ROWS is a small row count, exact in f64"
)]
const NOTE: f64 = NOTE_MAX_ROWS as f64;

// describe("parseUnifiedDiff")

#[test]
fn ts_lane_review_model_every_file_its_status_and_its_path_a_path_with_a_space_too() {
    let files = files();
    let got: Vec<(&str, ReviewFileStatus)> =
        files.iter().map(|f| (f.path.as_str(), f.status)).collect();
    assert_eq!(
        got,
        vec![
            ("src/app.ts", ReviewFileStatus::Modified),
            ("docs/new file.md", ReviewFileStatus::Added),
            ("old.txt", ReviewFileStatus::Deleted),
            ("logo.png", ReviewFileStatus::Modified),
        ]
    );
    assert_eq!(files[3].hunks, vec![]);
    assert_eq!(files[3].note.as_deref(), Some("Binary file, not shown."));
}

#[test]
fn ts_lane_review_model_each_row_carries_its_base_and_worktree_line_numbers_by_kind() {
    let files = files();
    let (h1, h2) = (&files[0].hunks[0], &files[0].hunks[1]);
    assert_eq!(
        h1.rows,
        vec![
            row(Ctx, Some(1), Some(1), "import x from 'x';"),
            row(Del, Some(2), None, "const a = 1;"),
            row(Add, None, Some(2), "const a = 2;"),
            row(Add, None, Some(3), "const b = 3;"),
            row(Ctx, Some(3), Some(4), "export { a };"),
            row(Ctx, Some(4), Some(5), "// end"),
        ]
    );
    assert_eq!(h2.header, "@@ -20,2 +21,2 @@ function tail() {");
    // "\ No newline at end of file" is not a row
    let got: Vec<_> = h2.rows.iter().map(|r| (r.kind, r.old, r.new)).collect();
    assert_eq!(
        got,
        vec![
            (Del, Some(20), None),
            (Add, None, Some(21)),
            (Ctx, Some(21), Some(22))
        ]
    );
}

#[test]
fn ts_lane_review_model_an_added_line_that_looks_like_a_header_stays_a_row() {
    let files = files();
    let texts: Vec<&str> = files[1].hunks[0]
        .rows
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["# Title", "--- a horizontal rule, not a header"]
    );
    assert_eq!(files[1].path, "docs/new file.md");
}

#[test]
fn ts_lane_review_model_a_file_past_the_row_cap_stops_there_and_says_so() {
    let big = [
        "diff --git a/b.txt b/b.txt",
        "--- a/b.txt",
        "+++ b/b.txt",
        "@@ -0,0 +1,5 @@",
        "+1",
        "+2",
        "+3",
        "+4",
        "+5",
    ]
    .join("\n");
    let files = parse_unified_diff(&big, 3);
    let f = &files[0];
    let texts: Vec<&str> = f.hunks[0].rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, vec!["1", "2", "3"]);
    assert!(f.note.as_deref().unwrap().contains("first 3 lines"));
}

#[test]
fn ts_lane_review_model_git_s_quoted_paths_are_unquoted_octal_utf8_and_escapes() {
    assert_eq!(
        unquote_git_path("\"a/caf\\303\\251 \\\"x\\\".ts\""),
        "a/café \"x\".ts"
    );
    assert_eq!(unquote_git_path("plain/path.ts"), "plain/path.ts");
    let q = [
        "diff --git \"a/tab\\there.ts\" \"b/tab\\there.ts\"",
        "--- \"a/tab\\there.ts\"",
        "+++ \"b/tab\\there.ts\"",
        "@@ -1 +1 @@",
        "-x",
        "+y",
    ]
    .join("\n");
    assert_eq!(
        parse_unified_diff(&q, FILE_MAX_ROWS)[0].path,
        "tab\there.ts"
    );
}

// describe("addedFileDiff")

#[test]
fn ts_lane_review_model_an_untracked_file_is_one_all_added_hunk_numbered_from_1_crlf_folded() {
    let f = added_file_diff("notes/todo.md", "one\r\ntwo\n", FILE_MAX_ROWS);
    assert_eq!(f.status, ReviewFileStatus::Untracked);
    assert_eq!(f.hunks[0].header, "@@ -0,0 +1,2 @@");
    assert_eq!(
        f.hunks[0].rows,
        vec![
            row(Add, None, Some(1), "one"),
            row(Add, None, Some(2), "two")
        ]
    );
    assert_eq!(
        added_file_diff("e", "", FILE_MAX_ROWS).note.as_deref(),
        Some("Empty file.")
    );
    assert!(
        added_file_diff("big", "a\nb\nc\n", 2)
            .note
            .as_deref()
            .unwrap()
            .contains("first 2 lines")
    );
}

// describe("selectInHunk: a note's range never leaves its hunk")

#[test]
fn ts_lane_review_model_a_drag_selects_anchor_to_focus_in_either_direction() {
    assert_eq!(select_in_hunk(10, 2.0, 5.0, 0, NOTE), sel(2, 5));
    assert_eq!(select_in_hunk(10, 5.0, 2.0, 0, NOTE), sel(2, 5));
    assert_eq!(select_in_hunk(10, 4.0, 4.0, 0, NOTE), sel(4, 4));
}

#[test]
fn ts_lane_review_model_a_focus_past_the_hunk_s_end_or_before_its_start_pins_to_that_edge() {
    assert_eq!(select_in_hunk(6, 2.0, 0.0, 1, NOTE), sel(2, 5));
    assert_eq!(select_in_hunk(6, 3.0, 5.0, -1, NOTE), sel(0, 3));
}

#[test]
fn ts_lane_review_model_out_of_range_and_junk_indices_are_clamped_into_the_hunk() {
    assert_eq!(select_in_hunk(4, -3.0, 99.0, 0, NOTE), sel(0, 3));
    assert_eq!(select_in_hunk(4, f64::NAN, 1.0, 0, NOTE), sel(0, 1));
    assert_eq!(select_in_hunk(0, 0.0, 0.0, 0, NOTE), sel(0, -1));
}

#[test]
fn ts_lane_review_model_the_range_is_capped_at_note_max_rows_keeping_the_anchor_and_giving() {
    let len = NOTE_MAX_ROWS * 3;
    let len_i = i64::try_from(len).expect("small row count");
    let lenf = f64::from(u32::try_from(len).expect("small row count"));
    let max = i64::try_from(NOTE_MAX_ROWS).expect("small row count");
    assert_eq!(
        select_in_hunk(len, 10.0, lenf - 1.0, 0, NOTE),
        sel(10, 10 + max - 1)
    );
    assert_eq!(
        select_in_hunk(len, lenf - 1.0, 0.0, 0, NOTE),
        sel(len_i - max, len_i - 1)
    );
    assert_eq!(select_in_hunk(len, 5.0, 0.0, 1, 4.0), sel(5, 8));
}

// describe("how a note names its lines")

#[test]
fn ts_lane_review_model_the_worktree_side_when_any_row_is_still_in_the_file_base_numbers() {
    let files = files();
    let rows = &files[0].hunks[0].rows;
    assert_eq!(range_label(&rows[1..4]), "lines 2-3");
    assert_eq!(range_label(&rows[2..3]), "line 2");
    assert_eq!(range_label(&rows[1..2]), "removed line 2");
    assert_eq!(note_location("src/app.ts", &rows[1..5]), "src/app.ts:2-4");
    assert_eq!(note_location("src/app.ts", &rows[4..5]), "src/app.ts:4");
    assert_eq!(
        note_location("src/app.ts", &rows[1..2]),
        "src/app.ts (removed 2)"
    );
    assert_eq!(first_line(&rows[1..4]), 2.0);
}

#[test]
fn ts_lane_review_model_a_quoted_row_is_marker_line_number_text_a_long_line_is_clipped() {
    let files = files();
    let rows = &files[0].hunks[0].rows;
    assert_eq!(quote_row(&rows[1]), "- 2 | const a = 1;");
    assert_eq!(quote_row(&rows[2]), "+ 2 | const a = 2;");
    assert_eq!(quote_row(&rows[0]), "  1 | import x from 'x';");
    let long = quote_row(&row(Add, None, Some(9), &"x".repeat(QUOTE_LINE_MAX + 50)));
    assert!(long.starts_with(&format!(
        "+ 9 | {} [line clipped",
        "x".repeat(QUOTE_LINE_MAX)
    )));
}

// describe("findRows: a note re-found after a reload")

#[test]
fn ts_lane_review_model_the_same_rows_in_the_same_file_are_found_where_they_now_sit() {
    let files = files();
    let rows = &files[0].hunks[1].rows[0..2];
    assert_eq!(
        find_rows(&files, "src/app.ts", rows),
        Some(RowsLocation {
            file: 0,
            hunk: 1,
            from: 0,
            to: 1
        })
    );
}

#[test]
fn ts_lane_review_model_changed_text_another_file_or_no_rows_finds_nothing() {
    let files = files();
    let changed: Vec<ReviewRow> = files[0].hunks[1].rows[0..2]
        .iter()
        .map(|r| ReviewRow {
            text: format!("{}!", r.text),
            ..r.clone()
        })
        .collect();
    assert_eq!(find_rows(&files, "src/app.ts", &changed), None);
    assert_eq!(
        find_rows(&files, "other.ts", &files[0].hunks[1].rows[0..1]),
        None
    );
    assert_eq!(find_rows(&files, "src/app.ts", &[]), None);
}

// Characterization: behavior the TS tests do not pin, values observed by running the TS under bun.

#[test]
fn characterization_unquote_needs_both_quotes_and_two_chars() {
    assert_eq!(unquote_git_path(""), "");
    assert_eq!(unquote_git_path("\""), "\"");
    assert_eq!(unquote_git_path("\"\""), "");
    assert_eq!(unquote_git_path("\"unterminated"), "\"unterminated");
}

#[test]
fn characterization_unquote_c_escapes_and_unknown_escapes() {
    assert_eq!(
        unquote_git_path("\"\\a\\b\\t\\n\\v\\f\\r\\\"\\\\\""),
        "\u{7}\u{8}\t\n\u{b}\u{c}\r\"\\"
    );
    // an unknown escape keeps the escaped char; \8 is not octal
    assert_eq!(
        unquote_git_path("\"unknown \\q \\x41 \\8\""),
        "unknown q x41 8"
    );
}

#[test]
fn characterization_unquote_octal_always_consumes_up_to_three_chars() {
    // `\1x` reads the slice "1x" as octal 1 and then skips the "x" too
    assert_eq!(
        unquote_git_path("\"short octal \\1x end\""),
        "short octal \u{1}end"
    );
    assert_eq!(unquote_git_path("\"octal \\101\\102\\103\""), "octal ABC");
    // \777 = 511, masked to 0xff: an invalid UTF-8 byte
    assert_eq!(
        unquote_git_path("\"big octal \\777\""),
        "big octal \u{FFFD}"
    );
    assert_eq!(unquote_git_path("\"\\0\""), "\u{0}");
}

#[test]
fn characterization_unquote_trailing_backslash_is_a_nul_byte() {
    // body[++i] is undefined, "".charCodeAt(0) is NaN, NaN in a Uint8Array is 0
    assert_eq!(
        unquote_git_path("\"trailing backslash \\\""),
        "trailing backslash \u{0}"
    );
}

#[test]
fn characterization_unquote_invalid_utf8_decodes_lossy() {
    assert_eq!(
        unquote_git_path("\"invalid utf8 \\303 then\""),
        "invalid utf8 \u{FFFD} then"
    );
    assert_eq!(
        unquote_git_path("\"lone \\200\\377 bytes\""),
        "lone \u{FFFD}\u{FFFD} bytes"
    );
}

#[test]
fn characterization_unquote_escaped_non_ascii_takes_one_utf16_unit_mod_256() {
    // "\😀": charCodeAt(0) of the high surrogate 0xD83D is 0x3D "=", the low surrogate alone encodes as U+FFFD
    assert_eq!(
        unquote_git_path("\"escaped emoji \\😀 here\""),
        "escaped emoji =\u{FFFD} here"
    );
    // "\é": 0xE9 alone is an invalid UTF-8 byte
    assert_eq!(
        unquote_git_path("\"escaped accent \\é\""),
        "escaped accent \u{FFFD}"
    );
    assert_eq!(unquote_git_path("\"emoji 😀 raw\""), "emoji 😀 raw");
}

#[test]
fn characterization_unquote_leading_bom_is_dropped_by_textdecoder() {
    assert_eq!(
        unquote_git_path("\"\\357\\273\\277bom first\""),
        "bom first"
    );
    assert_eq!(
        unquote_git_path("\"mid \\357\\273\\277bom\""),
        "mid \u{FEFF}bom"
    );
}

#[test]
fn characterization_parse_empty_text_and_preamble() {
    assert_eq!(parse_unified_diff("", FILE_MAX_ROWS), vec![]);
    let t = [
        "preamble",
        "@@ -1 +1 @@",
        "+x",
        "diff --git a/a b/a",
        "@@ -1 +1 @@",
        "-a",
        "+b",
    ]
    .join("\n");
    let f = parse_unified_diff(&t, FILE_MAX_ROWS);
    assert_eq!(f.len(), 1);
    assert_eq!(
        f[0].hunks[0].rows,
        vec![row(Del, Some(1), None, "a"), row(Add, None, Some(1), "b")]
    );
}

#[test]
fn characterization_parse_header_path_length_counts_utf16_units() {
    // "a/😀 b/xy" is 9 UTF-16 units, so p is 2 units long: the emoji (11 bytes would give 3)
    let f = parse_unified_diff("diff --git a/😀 b/xy\nBinary files differ", FILE_MAX_ROWS);
    assert_eq!(f[0].path, "😀");
    assert_eq!(f[0].note.as_deref(), Some("Binary file, not shown."));
}

#[test]
fn characterization_parse_header_path_fallbacks() {
    let path = |h: &str| {
        parse_unified_diff(&format!("{h}\n@@ -1 +1 @@\n+y"), FILE_MAX_ROWS)[0]
            .path
            .clone()
    };
    assert_eq!(path("diff --git a/ b/"), " b/");
    assert_eq!(path("diff --git a/x b/yy"), "x b/yy");
    assert_eq!(path("diff --git weird"), "weird");
    assert_eq!(path("diff --git "), "");
    assert_eq!(path("diff --git \"a/odd"), "\"a/odd");
}

#[test]
fn characterization_parse_crlf_keeps_tab_suffix_and_header_cr() {
    // /\t.*$/ cannot cross the \r, so the tab part survives; trim() then drops the \r
    let t = "diff --git a/c.txt b/c.txt\r\n--- a/c.txt\tstamp\r\n+++ b/c.txt\tstamp\r\n@@ -1 +1 @@\r\n-a\r\n+b\r\n";
    let f = parse_unified_diff(t, FILE_MAX_ROWS);
    assert_eq!(f[0].path, "c.txt\tstamp");
    assert_eq!(f[0].hunks[0].header, "@@ -1 +1 @@\r");
    assert_eq!(
        f[0].hunks[0].rows,
        vec![row(Del, Some(1), None, "a"), row(Add, None, Some(1), "b")]
    );
    // a header line without a +++ keeps its \r through the fallback
    let crlf = DIFF.join("\r\n");
    assert_eq!(
        parse_unified_diff(&crlf, FILE_MAX_ROWS)[3].path,
        "logo.png b/logo.png\r"
    );
}

#[test]
fn characterization_parse_strips_only_one_trailing_cr() {
    let f = parse_unified_diff(
        "diff --git a/r b/r\n@@ -1 +1 @@\n-a\r\r\n+b\r",
        FILE_MAX_ROWS,
    );
    assert_eq!(
        f[0].hunks[0].rows,
        vec![row(Del, Some(1), None, "a\r"), row(Add, None, Some(1), "b")]
    );
}

#[test]
fn characterization_parse_empty_plus_path_is_ignored() {
    // `+++ b/` gives "", which is falsy: neither the path nor the status follows it
    let f = parse_unified_diff(
        "diff --git a/e b/e\n--- /dev/null\n+++ b/\n@@ -0,0 +1 @@\n+x",
        FILE_MAX_ROWS,
    );
    assert_eq!(
        (f[0].path.as_str(), f[0].status),
        ("e", ReviewFileStatus::Modified)
    );
    let both = parse_unified_diff(
        "diff --git a/z b/z\n--- /dev/null\n+++ /dev/null\n@@ -1 +1 @@\n c",
        FILE_MAX_ROWS,
    );
    assert_eq!(
        (both[0].path.as_str(), both[0].status),
        ("z", ReviewFileStatus::Modified)
    );
}

#[test]
fn characterization_parse_dev_null_sides_set_status_without_mode_lines() {
    let f = parse_unified_diff(
        "diff --git a/n.txt b/n.txt\n--- /dev/null\t2026-01-01\n+++ b/n.txt\t2026-01-02\n@@ -0,0 +1 @@\n+hi",
        FILE_MAX_ROWS,
    );
    assert_eq!(
        (f[0].path.as_str(), f[0].status),
        ("n.txt", ReviewFileStatus::Added)
    );
}

#[test]
fn characterization_parse_cap_reached_at_a_hunk_boundary_sets_no_note() {
    let t = [
        "diff --git a/k b/k",
        "@@ -1 +1 @@",
        "-a",
        "+b",
        "@@ -9 +9 @@",
        "-c",
        "+d",
    ]
    .join("\n");
    let at_boundary = parse_unified_diff(&t, 2);
    assert_eq!(at_boundary[0].hunks.len(), 1);
    assert_eq!(at_boundary[0].note, None);
    let inside = parse_unified_diff(&t, 3);
    assert_eq!(inside[0].hunks[1].rows, vec![row(Del, Some(9), None, "c")]);
    assert_eq!(
        inside[0].note.as_deref(),
        Some("Only the first 3 lines of this file's changes are shown.")
    );
    // a cap of 0 drops every hunk and sets no note
    let zero = parse_unified_diff(&t, 0);
    assert_eq!((zero[0].hunks.len(), zero[0].note.clone()), (0, None));
}

#[test]
fn characterization_parse_malformed_hunk_header_rows_join_the_previous_hunk() {
    let t = [
        "diff --git a/v b/v",
        "@@ -007,0 +0010 @@",
        "+x",
        "@@ -1, +1 @@",
        "+no",
        "@@ -1 +2,3 @@@ combined?",
        " y",
        "@@  -1 +1 @@",
        "+no2",
    ]
    .join("\n");
    let f = parse_unified_diff(&t, FILE_MAX_ROWS);
    assert_eq!(f[0].hunks.len(), 2);
    assert_eq!(
        f[0].hunks[0].rows,
        vec![
            row(Add, None, Some(10), "x"),
            row(Add, None, Some(11), "no")
        ]
    );
    assert_eq!(f[0].hunks[1].header, "@@ -1 +2,3 @@@ combined?");
    assert_eq!(
        f[0].hunks[1].rows,
        vec![
            row(Ctx, Some(1), Some(2), "y"),
            row(Add, None, Some(3), "no2")
        ]
    );
}

#[test]
fn characterization_parse_header_lines_after_first_hunk_are_content_or_skipped() {
    let t = [
        "diff --git a/h b/h",
        "--- a/h",
        "+++ b/h",
        "@@ -1,3 +1,3 @@",
        "--- x",
        "+++ y",
        " +++ z",
        "Binary files a b",
        "new file mode 1",
    ]
    .join("\n");
    let f = parse_unified_diff(&t, FILE_MAX_ROWS);
    assert_eq!(f[0].note, None);
    assert_eq!(f[0].status, ReviewFileStatus::Modified);
    assert_eq!(
        f[0].hunks[0].rows,
        vec![
            row(Del, Some(1), None, "-- x"),
            row(Add, None, Some(1), "++ y"),
            row(Ctx, Some(2), Some(2), "+++ z")
        ]
    );
}

#[test]
fn characterization_parse_drops_hunks_left_empty() {
    let t = [
        "diff --git a/m b/m",
        "@@ -1 +1 @@",
        "\\ No newline at end of file",
        "@@ -5,2 +5,2 @@ ctx",
        "-a",
        "\\ No newline at end of file",
        "+b",
        "junk",
        "",
    ]
    .join("\n");
    let f = parse_unified_diff(&t, FILE_MAX_ROWS);
    assert_eq!(
        f[0].hunks,
        vec![ReviewHunk {
            header: "@@ -5,2 +5,2 @@ ctx".into(),
            rows: vec![row(Del, Some(5), None, "a"), row(Add, None, Some(5), "b")]
        }]
    );
}

#[test]
fn characterization_added_file_edges() {
    let zero = added_file_diff("zero", "a\n", 0);
    assert_eq!(
        (zero.hunks.len(), zero.note.as_deref()),
        (0, Some("Only the first 0 lines of this file are shown."))
    );
    assert_eq!(added_file_diff("exact", "a\nb\n", 2).note, None);
    let cr = added_file_diff("lone-cr", "a\rb\r\n\r", FILE_MAX_ROWS);
    assert_eq!(
        cr.hunks[0].rows,
        vec![
            row(Add, None, Some(1), "a\rb"),
            row(Add, None, Some(2), "\r")
        ]
    );
    let blank = added_file_diff("blank", "\n\n\n", FILE_MAX_ROWS);
    assert_eq!(blank.hunks[0].header, "@@ -0,0 +1,3 @@");
    assert_eq!(blank.note, None);
}

#[test]
fn characterization_select_non_finite_and_fractional_inputs() {
    // a non-finite index counts as 0, not as an edge
    assert_eq!(select_in_hunk(10, f64::INFINITY, 9.0, 0, NOTE), sel(0, 9));
    assert_eq!(select_in_hunk(10, 3.0, f64::INFINITY, 0, NOTE), sel(0, 3));
    assert_eq!(
        select_in_hunk(10, 3.0, f64::NEG_INFINITY, 0, NOTE),
        sel(0, 3)
    );
    assert_eq!(select_in_hunk(10, 2.9, 7.99, 0, NOTE), sel(2, 7));
    assert_eq!(select_in_hunk(10, -0.5, 9.5, 0, NOTE), sel(0, 9));
}

#[test]
fn characterization_select_max_rows_edge_values() {
    // NaN and +Infinity leave the range uncapped; -Infinity, 0, 0.5 and negatives cap at 1
    assert_eq!(select_in_hunk(100, 0.0, 99.0, 0, f64::NAN), sel(0, 99));
    assert_eq!(select_in_hunk(100, 0.0, 99.0, 0, f64::INFINITY), sel(0, 99));
    assert_eq!(
        select_in_hunk(100, 50.0, 99.0, 0, f64::NEG_INFINITY),
        sel(50, 50)
    );
    assert_eq!(select_in_hunk(100, 50.0, 0.0, 0, 0.0), sel(50, 50));
    assert_eq!(select_in_hunk(100, 50.0, 0.0, 0, 0.5), sel(50, 50));
    assert_eq!(select_in_hunk(100, 50.0, 99.0, 0, -5.0), sel(50, 50));
    assert_eq!(select_in_hunk(100, 50.0, 0.0, 0, 2.7), sel(49, 50));
    assert_eq!(select_in_hunk(100, 50.0, 0.0, -1, 10.0), sel(41, 50));
    assert_eq!(select_in_hunk(100, 50.0, 99.0, 1, 49.0), sel(50, 98));
    assert_eq!(select_in_hunk(0, 5.0, 5.0, 1, 0.0), sel(0, -1));
}

#[test]
fn characterization_labels_with_no_numbers_and_mixed_rows() {
    let p = |old: Option<u64>, new: Option<u64>| RowPos { old, new };
    assert_eq!(range_label::<RowPos>(&[]), "no lines");
    assert_eq!(range_label(&[p(None, None)]), "no lines");
    assert_eq!(
        range_label(&[p(Some(9), None), p(Some(1), None), p(Some(5), None)]),
        "removed lines 1-9"
    );
    assert_eq!(
        range_label(&[
            p(Some(7), Some(30)),
            p(Some(8), Some(10)),
            p(Some(9), Some(20))
        ]),
        "lines 10-30"
    );
    assert_eq!(note_location::<RowPos>("src/app.ts", &[]), "src/app.ts");
    assert_eq!(note_location("", &[p(None, None)]), "");
    assert_eq!(
        note_location("", &[p(Some(3), None), p(None, Some(100))]),
        ":100"
    );
    assert_eq!(
        note_location("dir\\win\\f.ts", &[p(None, None), p(Some(4), None)]),
        "dir\\win\\f.ts (removed 4)"
    );
}

#[test]
fn characterization_first_line_prefers_new_per_row_and_is_infinity_when_empty() {
    let p = |old: Option<u64>, new: Option<u64>| RowPos { old, new };
    assert_eq!(first_line::<RowPos>(&[]), f64::INFINITY);
    assert_eq!(first_line(&[p(None, None)]), f64::INFINITY);
    // per row: new, else old (a removed row's old number can win)
    assert_eq!(first_line(&[p(Some(3), None), p(None, Some(100))]), 3.0);
    assert_eq!(
        first_line(&[p(Some(1_000_000), None), p(Some(2), Some(999_999))]),
        999_999.0
    );
    assert_eq!(first_line(&[p(Some(0), Some(0))]), 0.0);
}

#[test]
fn characterization_find_rows_first_match_wins_across_duplicate_paths() {
    let h = |rows: Vec<ReviewRow>| ReviewHunk {
        header: "@@ -1 +1 @@".into(),
        rows,
    };
    let files = vec![
        ReviewFile {
            path: "a".into(),
            status: ReviewFileStatus::Modified,
            hunks: vec![h(vec![
                row(Ctx, Some(1), Some(1), "x"),
                row(Ctx, Some(1), Some(1), "x"),
                row(Add, None, Some(2), "😀"),
            ])],
            note: None,
        },
        ReviewFile {
            path: "a".into(),
            status: ReviewFileStatus::Modified,
            hunks: vec![h(vec![row(Ctx, Some(1), Some(1), "x")])],
            note: None,
        },
        ReviewFile {
            path: "b".into(),
            status: ReviewFileStatus::Added,
            hunks: vec![],
            note: Some("Empty file.".into()),
        },
        ReviewFile {
            path: "b".into(),
            status: ReviewFileStatus::Added,
            hunks: vec![h(vec![row(Add, None, Some(1), "")])],
            note: None,
        },
    ];
    assert_eq!(
        find_rows(&files, "a", &[row(Ctx, Some(1), Some(1), "x")]),
        Some(RowsLocation {
            file: 0,
            hunk: 0,
            from: 0,
            to: 0
        })
    );
    assert_eq!(
        find_rows(
            &files,
            "a",
            &[
                row(Ctx, Some(1), Some(1), "x"),
                row(Add, None, Some(2), "😀")
            ]
        ),
        Some(RowsLocation {
            file: 0,
            hunk: 0,
            from: 1,
            to: 2
        })
    );
    assert_eq!(
        find_rows(&files, "b", &[row(Add, None, Some(1), "")]),
        Some(RowsLocation {
            file: 3,
            hunk: 0,
            from: 0,
            to: 0
        })
    );
    // rows never span two hunks
    let all = [
        row(Ctx, Some(1), Some(1), "x"),
        row(Ctx, Some(1), Some(1), "x"),
        row(Add, None, Some(2), "😀"),
        row(Ctx, Some(1), Some(1), "x"),
    ];
    assert_eq!(find_rows(&files, "a", &all), None);
    // kind and numbers count, not just text
    assert_eq!(
        find_rows(&files, "b", &[row(Add, Some(1), Some(1), "")]),
        None
    );
}

#[test]
fn characterization_quote_row_missing_numbers_and_exact_limit() {
    assert_eq!(quote_row(&row(Ctx, None, None, "")), "  ? | ");
    assert_eq!(
        quote_row(&row(Del, None, Some(4), "del with no old")),
        "- ? | del with no old"
    );
    assert_eq!(
        quote_row(&row(Add, Some(4), None, "add with no new")),
        "+ ? | add with no new"
    );
    assert_eq!(
        quote_row(&row(Ctx, Some(7), None, "ctx with only old")),
        "  ? | ctx with only old"
    );
    assert_eq!(
        quote_row(&row(Ctx, Some(1), Some(1), "trailing\r")),
        "  1 | trailing\r"
    );
    let exact = "x".repeat(QUOTE_LINE_MAX);
    assert_eq!(
        quote_row(&row(Add, None, Some(9), &exact)),
        format!("+ 9 | {exact}")
    );
    let over = format!("{exact}x");
    assert_eq!(
        quote_row(&row(Add, None, Some(9), &over)),
        format!("+ 9 | {exact} [line clipped at 400 characters]")
    );
}

#[test]
fn characterization_quote_row_length_and_clip_count_utf16_units() {
    // 200 emoji are exactly 400 UTF-16 units: not clipped
    let e200 = "😀".repeat(200);
    assert_eq!(
        quote_row(&row(Add, None, Some(1), &e200)),
        format!("+ 1 | {e200}")
    );
    // 201 emoji are 402 units: clipped to the first 200 emoji
    assert_eq!(
        quote_row(&row(Add, None, Some(1), &"😀".repeat(201))),
        format!("+ 1 | {e200} [line clipped at 400 characters]")
    );
    // the emoji takes two of the 400 units, so 398 x follow it
    let mixed = format!("😀{}", "x".repeat(QUOTE_LINE_MAX));
    assert_eq!(
        quote_row(&row(Add, None, Some(1), &mixed)),
        format!(
            "+ 1 | 😀{} [line clipped at 400 characters]",
            "x".repeat(398)
        )
    );
    // é is one unit; e + combining acute is two
    assert_eq!(
        quote_row(&row(Add, None, Some(1), &"é".repeat(401))),
        format!("+ 1 | {} [line clipped at 400 characters]", "é".repeat(400))
    );
    assert_eq!(
        quote_row(&row(Add, None, Some(1), &"e\u{301}".repeat(201))),
        format!(
            "+ 1 | {} [line clipped at 400 characters]",
            "e\u{301}".repeat(200)
        )
    );
}

#[test]
fn characterization_huge_hunk_numbers_saturate_instead_of_overflowing() {
    let d = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -99999999999999999999,1 +99999999999999999999,1 @@\n x\n";
    let _ = parse_unified_diff(d, 100);
}
