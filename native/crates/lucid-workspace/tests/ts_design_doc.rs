// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/design_doc.test.ts plus characterization tests.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
use lucid_workspace::design_doc::*;

#[test]
fn ts_design_doc_wraps_design_md_as_a_standing_design_invariants_instruction_block() {
    let b = design_invariants_block(Some("# Design\n- 8px grid\n- Brand blue #1e6bff"));
    assert!(b.contains("<design-invariants>"));
    assert!(b.contains("</design-invariants>"));
    assert!(b.contains("Honor them in ALL UI / design"));
    assert!(b.contains("8px grid"));
    assert!(b.contains("Brand blue #1e6bff"));
}

#[test]
fn ts_design_doc_returns_empty_for_missing_blank_content() {
    assert_eq!(design_invariants_block(None), "");
    assert_eq!(design_invariants_block(Some("")), "");
    assert_eq!(design_invariants_block(Some("   \n  ")), "");
}

#[test]
fn ts_design_doc_clips_an_oversized_doc_so_it_cant_dominate_the_turn() {
    let big = "x".repeat(MAX_DESIGN_CHARS + 5000);
    let b = design_invariants_block(Some(&big));
    assert!(b.contains("truncated"));
    assert!(b.encode_utf16().count() < MAX_DESIGN_CHARS + 500);
}

#[test]
fn ts_design_doc_design_doc_path_joins_the_workspace_design_md() {
    assert_eq!(
        design_doc_path("/work/proj").replace('\\', "/"),
        "/work/proj/DESIGN.md"
    );
    assert_eq!(DESIGN_DOC_NAME, "DESIGN.md");
}

#[test]
fn ts_design_doc_matches_a_design_md_write_on_any_separator_case_insensitively() {
    assert!(is_design_doc_path("DESIGN.md"));
    assert!(is_design_doc_path("/work/proj/DESIGN.md"));
    assert!(is_design_doc_path("C:\\work\\proj\\DESIGN.md"));
    assert!(is_design_doc_path("/work/proj/design.md"));
}

// The TS test also passes `undefined`; a Rust &str cannot be non-string, so that row has no port.
#[test]
fn ts_design_doc_does_not_match_other_files_no_false_positives() {
    assert!(!is_design_doc_path("/work/DESIGN.md.bak"));
    assert!(!is_design_doc_path("/work/MY_DESIGN.md"));
    assert!(!is_design_doc_path("/work/design/notes.md"));
    assert!(!is_design_doc_path(""));
}

// ---- characterization ----

#[test]
fn char_design_doc_block_exact_shape_and_trim() {
    let b = design_invariants_block(Some("\n  body line  \n"));
    assert!(b.starts_with("<design-invariants>\nThis project has DESIGN.md invariants. Honor them in ALL UI / design / styling work"));
    assert!(b.ends_with("\n\nbody line\n</design-invariants>"));
}

#[test]
fn char_design_doc_clip_is_exactly_max_chars_then_marker() {
    let at = "a".repeat(MAX_DESIGN_CHARS);
    assert!(!design_invariants_block(Some(&at)).contains("truncated"));
    let over = "a".repeat(MAX_DESIGN_CHARS + 1);
    let b = design_invariants_block(Some(&over));
    assert!(b.contains(&format!(
        "{}\n…(truncated \u{2014} see DESIGN.md)\n</design-invariants>",
        "a".repeat(MAX_DESIGN_CHARS)
    )));
}

#[test]
fn char_design_doc_clip_counts_utf16_units_not_chars() {
    // Each U+1F600 is 2 UTF-16 units: 6001 of them is 12002 units, so the clip keeps 6000 whole emoji.
    let s = "\u{1F600}".repeat(6001);
    let b = design_invariants_block(Some(&s));
    assert!(b.contains(&format!("{}\n…(truncated", "\u{1F600}".repeat(6000))));
}

#[test]
fn char_design_doc_trim_follows_js_whitespace() {
    // JS trim strips U+FEFF but not U+0085; Rust's trim is the reverse.
    assert_eq!(design_invariants_block(Some("\u{FEFF}")), "");
    assert!(design_invariants_block(Some("\u{85}")).contains('\u{85}'));
}

#[cfg(not(windows))]
#[test]
fn char_design_doc_path_normalizes_like_posix_join() {
    assert_eq!(design_doc_path("/work/proj/"), "/work/proj/DESIGN.md");
    assert_eq!(design_doc_path("/a//b/../c"), "/a/c/DESIGN.md");
    assert_eq!(design_doc_path(""), "DESIGN.md");
    assert_eq!(design_doc_path("."), "DESIGN.md");
    assert_eq!(design_doc_path("rel/dir"), "rel/dir/DESIGN.md");
}

#[test]
fn char_design_doc_path_regex_edges() {
    assert!(is_design_doc_path("a\\DESIGN.md"));
    assert!(is_design_doc_path("a/Design.MD"));
    assert!(!is_design_doc_path("DESIGN.md\n")); // `$` without the m flag: only the very end
    assert!(!is_design_doc_path("xDESIGN.md"));
    assert!(is_design_doc_path("/\u{e9}/DESIGN.md"));
}
