// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/answer_chips.test.ts`, one test per TS test.

use lucid_relay_client::answer_chips::{
    ChipCode, ChipKind, ToolChip, ToolMark, ToolOutcome, TurnPart, chips_interleave, classify_tool,
    interleave_chips, should_interleave, tool_chip,
};
use lucid_relay_client::linediff::DiffStat;

fn chip(name: &str, detail: &str) -> ToolChip {
    tool_chip(name, detail, None, ToolOutcome::Ran)
}

fn mark<T>(offset: usize, chip: &ToolChip, data: T) -> ToolMark<T> {
    ToolMark {
        offset,
        chip: chip.clone(),
        data,
    }
}

fn prose<T>(md: &str) -> TurnPart<T> {
    TurnPart::Prose { md: md.into() }
}

fn kinds<T>(parts: &[TurnPart<T>]) -> Vec<&'static str> {
    parts
        .iter()
        .map(|p| match p {
            TurnPart::Prose { .. } => "prose",
            TurnPart::Chip { .. } => "chip",
        })
        .collect()
}

#[test]
fn ts_answer_chips_classify_tool_maps_names_to_kinds() {
    for (name, kind) in [
        ("edit", ChipKind::Edit),
        ("ast_edit", ChipKind::Edit),
        ("write", ChipKind::Write),
        ("notebook_edit", ChipKind::Edit),
        ("read", ChipKind::Read),
        ("search", ChipKind::Search),
        ("grep", ChipKind::Search),
        ("bash", ChipKind::Run),
        ("eval", ChipKind::Run),
        ("web_search", ChipKind::Search),
        ("fetch", ChipKind::Fetch),
        ("task", ChipKind::Task),
        ("mcp__weird__thing", ChipKind::Other),
    ] {
        assert_eq!(classify_tool(name), kind, "{name}");
    }
}

#[test]
fn ts_answer_chips_tool_chip_sizes_a_diffstat_and_truncates_detail() {
    let pair = ChipCode {
        old_text: Some("a\nb\nc"),
        new_text: Some("a\nB\nc\nd"),
        ..ChipCode::default()
    };
    let edit = tool_chip("edit", "app.ts", Some(&pair), ToolOutcome::Ran);
    assert_eq!(edit.kind, ChipKind::Edit);
    assert_eq!(edit.k, "edit");
    assert_eq!(edit.diffstat, Some(DiffStat { add: 2, del: 1 }));

    let content = ChipCode {
        content: Some("l1\nl2\nl3\n"),
        ..ChipCode::default()
    };
    let write = tool_chip("write", "new.ts", Some(&content), ToolOutcome::Ran);
    assert_eq!(write.diffstat, Some(DiffStat { add: 3, del: 0 }));

    let code = ChipCode {
        patch: Some("@@\n+added\n-removed\n context"),
        ..ChipCode::default()
    };
    let patch = tool_chip("apply_patch", "x", Some(&code), ToolOutcome::Ran);
    assert_eq!(patch.diffstat, Some(DiffStat { add: 1, del: 1 }));

    let search = chip("search", "  needle   in   haystack  ");
    assert_eq!(search.diffstat, None);
    assert_eq!(search.detail, "needle in haystack");

    let long = chip("bash", &"x".repeat(200));
    assert_eq!(long.detail.encode_utf16().count(), 64);
    assert!(long.detail.ends_with('\u{2026}'));

    assert!(tool_chip("bash", "make", None, ToolOutcome::Failed).failed);
}

#[test]
fn ts_answer_chips_no_marks_is_a_single_prose_part_and_empty_is_nothing() {
    assert_eq!(
        interleave_chips::<u8>("hello world", Vec::new()),
        [prose("hello world")]
    );
    assert_eq!(interleave_chips::<u8>("   \n\n ", Vec::new()), []);
}

#[test]
fn ts_answer_chips_offset_zero_leads_and_past_the_end_trails() {
    let chip = chip("read", "app.ts");
    let md = "first para\n\nsecond para";
    let lead = interleave_chips(md, vec![mark(0, &chip, 1)]);
    assert_eq!(kinds(&lead), ["chip", "prose"]);
    assert_eq!(lead[1], prose(md));

    let trail = interleave_chips(md, vec![mark(9999, &chip, 1)]);
    assert_eq!(kinds(&trail), ["prose", "chip"]);
    assert_eq!(trail[0], prose(md));
}

#[test]
fn ts_answer_chips_a_mid_paragraph_anchor_snaps_to_the_next_block_boundary() {
    let chip = chip("edit", "x");
    let parts = interleave_chips("alpha line\n\nbravo line", vec![mark(5, &chip, "d")]);
    assert_eq!(
        parts,
        [
            prose("alpha line"),
            TurnPart::Chip { chip, data: "d" },
            prose("bravo line"),
        ]
    );
}

#[test]
fn ts_answer_chips_an_anchor_inside_a_fence_snaps_past_it() {
    let chip = chip("bash", "run");
    let md = "intro\n\n```ts\nconst a = 1;\nconst b = 2;\n```\n\nafter";
    let inside = md.find("const a").expect("in the fixture");
    let parts = interleave_chips(md, vec![mark(inside, &chip, 0)]);
    assert!(parts.iter().any(|p| matches!(
        p,
        TurnPart::Prose { md } if md.contains("```ts\nconst a = 1;\nconst b = 2;\n```")
    )));
    assert_eq!(kinds(&parts), ["prose", "chip", "prose"]);
    assert_eq!(parts[2], prose("after"));
}

#[test]
fn ts_answer_chips_multiple_anchors_keep_order_and_group_at_a_shared_boundary() {
    let (c1, c2, c3) = (chip("read", "a"), chip("search", "b"), chip("edit", "c"));
    let marks = vec![mark(0, &c1, 1), mark(0, &c2, 2), mark(9999, &c3, 3)];
    let parts = interleave_chips("para one\n\npara two", marks);
    assert_eq!(kinds(&parts), ["chip", "chip", "prose", "chip"]);
    let data: Vec<i32> = parts
        .iter()
        .filter_map(|p| match p {
            TurnPart::Chip { data, .. } => Some(*data),
            TurnPart::Prose { .. } => None,
        })
        .collect();
    assert_eq!(data, [1, 2, 3]);
}

#[test]
fn ts_answer_chips_prose_parts_keep_their_markdown() {
    let chip = chip("read", "x");
    let md = "## Problem\nit broke\n\n## Fix\ndone";
    let parts = interleave_chips(md, vec![mark(9999, &chip, 0)]);
    assert_eq!(parts[0], prose(md));
}

#[test]
fn ts_answer_chips_should_interleave_only_with_a_chip() {
    let chip = chip("read", "x");
    assert!(!should_interleave(&interleave_chips::<u8>(
        "just prose",
        Vec::new()
    )));
    assert!(should_interleave(&interleave_chips(
        "prose",
        vec![mark(0, &chip, 0)]
    )));
}

#[test]
fn ts_answer_chips_chips_interleave_only_when_a_chip_is_sandwiched() {
    let chip = chip("read", "x");
    let at = |md: &str, offset| interleave_chips(md, vec![mark(offset, &chip, 0)]);
    assert!(!chips_interleave(&at("one short line", 9999)));
    let md = "para one\n\npara two";
    assert!(chips_interleave(&at(
        md,
        md.find("para two").expect("in the fixture")
    )));
    assert!(!chips_interleave(&at("solo", 0)));
    assert!(!chips_interleave(&interleave_chips::<u8>(
        "just prose",
        Vec::new()
    )));
    assert!(!chips_interleave(&[TurnPart::Chip { chip, data: 0 }]));
}

/// Not in the TS file: anchors and the detail cap count UTF-16 units, as the TS does.
#[test]
fn anchors_and_truncation_count_utf16_units() {
    let chip = chip("read", "x");
    // Each emoji is 2 units: "ab" starts at unit 6, byte 10.
    let md = "\u{1f600}\u{1f600}\n\nab\n\ncd";
    let parts = interleave_chips(md, vec![mark(6, &chip, 0)]);
    assert_eq!(parts[0], prose("\u{1f600}\u{1f600}"));
    assert_eq!(kinds(&parts), ["prose", "chip", "prose"]);

    // 62 units, then a pair across the cut at 63: the half pair shows as U+FFFD.
    let long = format!("{}\u{1f600}zz", "x".repeat(62));
    let cut = tool_chip("bash", &long, None, ToolOutcome::Ran);
    assert_eq!(cut.detail, format!("{}\u{fffd}\u{2026}", "x".repeat(62)));
    let fits = "\u{1f600}".repeat(32);
    assert_eq!(
        tool_chip("bash", &fits, None, ToolOutcome::Ran).detail,
        fits
    );
}

/// Not in the TS file: file content, commands and prose stay out of `Debug`.
#[test]
fn debug_prints_no_content() {
    let code = ChipCode {
        content: Some("s3cret-content"),
        patch: Some("s3cret-patch"),
        old_text: Some("s3cret-old"),
        new_text: Some("s3cret-new"),
    };
    let chip = tool_chip("bash", "s3cret-command", Some(&code), ToolOutcome::Ran);
    let parts = interleave_chips("s3cret-prose", vec![mark(0, &chip, "s3cret-data")]);
    let shown = format!(
        "{code:?} {chip:?} {parts:?} {:?}",
        mark(0, &chip, "s3cret-data")
    );
    assert!(!shown.contains("s3cret"), "{shown}");
}
