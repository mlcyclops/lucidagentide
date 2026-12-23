// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/loop_report.test.ts`, one Rust test per TS test, then `char_` tests for the branches it
//! does not reach.

use lucid_jobs::loop_report::{
    BlockReason, IterStat, LocStat, LoopBlock, LoopError, LoopMetrics, LoopOutcome, bar,
    extract_urls, format_duration, format_spend, mermaid_bar, mermaid_pie, normalize_tool_name,
    parse_numstat, render_blocks, render_loop_report, stall_signature, summarize_loop,
};
use lucid_policy::exec_policy::{DialType, LoopDial};
use lucid_policy::managed_config::RiskTier;

#[test]
fn ts_loop_report_normalize_tool_name_groups_common_omp_kinds_into_stable_types() {
    for (raw, want) in [
        ("Edit", "edit"),
        ("Write", "edit"),
        ("Bash", "shell"),
        ("execute_command", "shell"),
        ("Grep", "search"),
        ("Read", "read"),
        ("WebFetch", "web-fetch"),
        ("web_search", "web-search"),
    ] {
        assert_eq!(normalize_tool_name(raw), want, "{raw}");
    }
}

#[test]
fn ts_loop_report_normalize_tool_name_web_search_is_matched_before_web_fetch() {
    assert_eq!(normalize_tool_name("WebSearch"), "web-search");
}

#[test]
fn ts_loop_report_normalize_tool_name_unknown_kinds_pass_through_slugged() {
    assert_eq!(normalize_tool_name("MyCustomThing!!"), "mycustomthing");
    assert_eq!(normalize_tool_name(""), "other");
}

#[test]
fn ts_loop_report_extract_urls_pulls_dedupes_and_trims_trailing_punctuation() {
    let urls = extract_urls(
        "see https://example.com/docs. also https://example.com/docs and http://a.io/x)",
        50,
    );
    assert_eq!(urls, ["https://example.com/docs", "http://a.io/x"]);
}

#[test]
fn ts_loop_report_extract_urls_ignores_non_http_text_and_respects_the_cap() {
    assert_eq!(
        extract_urls("nothing here, ftp://x not matched", 50),
        Vec::<String>::new()
    );
    let many: Vec<String> = (0..10).map(|i| format!("https://h{i}.com")).collect();
    assert_eq!(extract_urls(&many.join(" "), 3).len(), 3);
}

fn loc(added: u32, removed: u32, files: u32) -> LocStat {
    LocStat {
        added,
        removed,
        files,
    }
}

#[test]
fn ts_loop_report_parse_numstat_sums_added_removed_and_counts_files() {
    assert_eq!(
        parse_numstat("12\t3\tsrc/a.ts\n0\t8\tsrc/b.ts\n"),
        loc(12, 11, 2)
    );
}

#[test]
fn ts_loop_report_parse_numstat_skips_binary_files_for_line_counts_but_counts_the_file() {
    assert_eq!(parse_numstat("-\t-\timg.png\n5\t0\tnote.md"), loc(5, 0, 2));
}

#[test]
fn ts_loop_report_parse_numstat_empty_input_is_zeroed() {
    assert_eq!(parse_numstat(""), loc(0, 0, 0));
}

#[test]
fn ts_loop_report_stall_signature_collapses_digits_so_a_recurring_blocker_matches() {
    assert_eq!(
        stall_signature("3 of 5 tests fail"),
        stall_signature("2 of 5 tests fail")
    );
}

#[test]
fn ts_loop_report_stall_signature_different_blockers_do_not_collide() {
    assert_ne!(
        stall_signature("lint errors remain"),
        stall_signature("type check fails")
    );
}

#[test]
fn ts_loop_report_bar_fills_proportionally_and_is_fixed_width() {
    assert_eq!(bar(5, 10, 10), "█████░░░░░");
    assert_eq!(bar(0, 10, 4), "░░░░");
    assert_eq!(bar(99, 0, 4), "░░░░");
}

#[test]
fn ts_loop_report_duration_formats_across_scales() {
    assert_eq!(format_duration(800.0), "0.8s");
    assert_eq!(format_duration(192_000.0), "3m 12s");
    assert_eq!(format_duration(3_840_000.0), "1h 04m");
}

fn counts(list: &[(&str, u32)]) -> Vec<(String, u32)> {
    list.iter().map(|&(k, v)| (k.to_owned(), v)).collect()
}

#[test]
fn ts_loop_report_mermaid_pie_omits_zero_slices_and_returns_empty_when_empty() {
    let pie = mermaid_pie("T", &counts(&[("edit", 3), ("read", 0)]));
    assert!(pie.contains("\"edit\" : 3"), "{pie}");
    assert!(!pie.contains("read"), "{pie}");
    assert_eq!(mermaid_pie("T", &counts(&[("a", 0)])), "");
}

#[test]
fn ts_loop_report_mermaid_bar_returns_empty_when_all_zero_else_a_valid_xychart() {
    assert_eq!(
        mermaid_bar("L", &["Added", "Removed"], &[0, 0], "Count"),
        ""
    );
    let c = mermaid_bar("L", &["Added", "Removed"], &[12, 4], "Lines");
    for want in ["xychart-beta", "bar [12, 4]", "0 --> 12"] {
        assert!(c.contains(want), "{c}");
    }
}

/// An iteration the checker did not pass.
fn iter_stat(n: u32, tools: u32, errors: u32, reason: &str) -> IterStat {
    IterStat {
        n,
        tools,
        errors,
        done: false,
        reason: reason.to_owned(),
    }
}

fn metrics() -> LoopMetrics {
    LoopMetrics {
        goal: "make auth tests pass".to_owned(),
        condition: "npm test exits 0".to_owned(),
        command: Some("npm test".to_owned()),
        outcome: LoopOutcome::Met,
        outcome_reason: "all tests pass".to_owned(),
        iterations: 2,
        max_iters: 6,
        duration_ms: 192_000.0,
        tool_calls: counts(&[("edit", 4), ("shell", 6), ("read", 2)]),
        loc: Some(loc(40, 9, 3)),
        errors: vec![LoopError {
            iter: 1,
            detail: "tool call rejected: bash".to_owned(),
        }],
        blocks: Vec::new(),
        dial: Some(dial(&[
            (DialType::Shell, RiskTier::T1),
            (DialType::WebFetch, RiskTier::T0),
        ])),
        websites: vec!["https://example.com/docs".to_owned()],
        per_iteration: vec![
            iter_stat(1, 7, 1, "1 test still failing"),
            IterStat {
                done: true,
                ..iter_stat(2, 5, 0, "all green")
            },
        ],
        spend_usd: None,
        peak_context_tokens: None,
        budget_usd: None,
    }
}

fn dial(rows: &[(DialType, RiskTier)]) -> LoopDial {
    rows.iter().copied().collect()
}

fn block(iter: u32, tool: &str, tier: RiskTier, reason: BlockReason) -> LoopBlock {
    LoopBlock {
        iter,
        tool: tool.to_owned(),
        tier,
        reason,
    }
}

#[test]
fn ts_loop_report_render_includes_every_required_section_and_graph() {
    let md = render_loop_report(&metrics());
    for want in [
        "# After-Action Report: make auth tests pass",
        "✅ Goal met",
        "## Scoreboard",
        "## Tool calls by type",
        "```mermaid",
        "## Lines of code changed",
        "+40 / -9",
        "## Errors recorded",
        "## Websites visited",
        "https://example.com/docs",
        "## Per-iteration log",
        "Iterations | 2 of 6",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_loop_report_render_degrades_honestly_when_data_is_absent() {
    let md = render_loop_report(&LoopMetrics {
        tool_calls: Vec::new(),
        loc: None,
        errors: Vec::new(),
        websites: Vec::new(),
        outcome: LoopOutcome::Stopped,
        outcome_reason: "hit the cap".to_owned(),
        per_iteration: vec![iter_stat(1, 0, 0, "no progress")],
        ..metrics()
    });
    for want in [
        "⏹️ Stopped",
        "_No tool calls recorded._",
        "Not a git workspace",
        "_No errors recorded",
        "_None._",
    ] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
    assert!(!md.contains("```mermaid\npie showData title Tool calls by type\n```"));
}

#[test]
fn ts_loop_report_render_is_deterministic() {
    assert_eq!(
        render_loop_report(&metrics()),
        render_loop_report(&metrics())
    );
}

#[test]
fn ts_loop_report_render_table_cells_escape_backslash_before_pipe() {
    let md = render_loop_report(&LoopMetrics {
        errors: vec![LoopError {
            iter: 1,
            detail: "path C:\\tmp | bad".to_owned(),
        }],
        per_iteration: vec![iter_stat(1, 1, 1, "regex a\\|b failed")],
        ..metrics()
    });
    assert!(md.contains("C:\\\\tmp \\| bad"), "{md}");
    assert!(md.contains("regex a\\\\\\|b failed"), "{md}");
    for line in md.split('\n').filter(|l| l.starts_with("| 1 |")) {
        assert!(line.ends_with(" |"), "{line}");
    }
}

#[test]
fn ts_loop_report_summarize_compact_one_liner() {
    assert_eq!(
        summarize_loop(&metrics()),
        "2 iter · 12 tool calls · +40/-9 LOC · 1 errors · 1 sites"
    );
}

#[test]
fn ts_loop_report_summarize_notes_when_loc_is_unavailable() {
    let m = LoopMetrics {
        loc: None,
        ..metrics()
    };
    assert!(summarize_loop(&m).contains("LOC n/a"));
}

#[test]
fn ts_loop_report_render_blocks_unconfigured_dial_reports_the_safest_default() {
    let out = render_blocks(&[], None);
    assert!(out.contains("default - safest"), "{out}");
    assert!(out.contains("Nothing blocked"), "{out}");
}

#[test]
fn ts_loop_report_render_blocks_shows_the_dial_posture_this_run_used() {
    let d = dial(&[
        (DialType::Shell, RiskTier::T1),
        (DialType::WebFetch, RiskTier::T0),
    ]);
    let out = render_blocks(&[], Some(&d));
    assert!(out.contains("shell=T1"), "{out}");
    assert!(out.contains("web-fetch=T0"), "{out}");
}

#[test]
fn ts_loop_report_render_blocks_tallies_by_reason_and_by_tier() {
    let out = render_blocks(
        &[
            block(1, "npm", RiskTier::T2, BlockReason::RiskDial),
            block(1, "rm", RiskTier::T4, BlockReason::Catastrophic),
            block(2, "bash", RiskTier::T4, BlockReason::SecurityGate),
        ],
        Some(&dial(&[(DialType::Shell, RiskTier::T1)])),
    );
    for want in [
        "**3** calls blocked",
        "Risk dial: **1**",
        "Catastrophic (T4): **1**",
        "Security gate (scanner): **1**",
        "| 1 | npm | T2 | Risk dial |",
    ] {
        assert!(out.contains(want), "missing {want}\n{out}");
    }
}

#[test]
fn ts_loop_report_render_always_has_a_blocks_section_with_the_dial_posture() {
    let md = render_loop_report(&LoopMetrics {
        blocks: vec![block(1, "rm", RiskTier::T4, BlockReason::Catastrophic)],
        ..metrics()
    });
    for want in ["## Blocks", "Dial posture", "**1** call blocked"] {
        assert!(md.contains(want), "missing {want}\n{md}");
    }
}

#[test]
fn ts_loop_report_summarize_counts_blocks_when_present() {
    let m = LoopMetrics {
        blocks: vec![block(1, "x", RiskTier::T3, BlockReason::RiskDial)],
        ..metrics()
    };
    assert!(summarize_loop(&m).contains("1 blocked"));
}

#[test]
fn char_loop_report_debug_leaves_out_free_text() {
    let mut m = metrics();
    m.goal = "SECRET-goal".to_owned();
    m.condition = "SECRET-condition".to_owned();
    m.command = Some("curl -H SECRET-command".to_owned());
    m.outcome_reason = "SECRET-reason".to_owned();
    m.errors = vec![LoopError {
        iter: 1,
        detail: "SECRET-detail".to_owned(),
    }];
    m.websites = vec!["https://x.test/?token=SECRET-url".to_owned()];
    m.per_iteration = vec![iter_stat(1, 1, 0, "SECRET-iter")];
    m.blocks = vec![block(1, "SECRET-tool", RiskTier::T2, BlockReason::RiskDial)];
    let shown = format!(
        "{m:?} {:?} {:?} {:?}",
        m.errors.first(),
        m.per_iteration.first(),
        m.blocks.first()
    );
    assert!(!shown.contains("SECRET"), "{shown}");
}

#[test]
fn char_loop_report_spend_row_and_cap() {
    let mut m = metrics();
    m.spend_usd = Some(0.004);
    m.budget_usd = Some(2.0);
    m.peak_context_tokens = Some(21_000.0);
    let md = render_loop_report(&m);
    assert!(
        md.contains("| Spend | <$0.01 of $2.00 cap · peak context "),
        "{md}"
    );
    m.budget_usd = Some(0.0);
    m.peak_context_tokens = Some(0.0);
    assert!(render_loop_report(&m).contains("| Spend | <$0.01 |"));
    assert!(summarize_loop(&m).ends_with(" · <$0.01"));
    assert_eq!(format_spend(0.0), "$0.00");
    assert_eq!(format_spend(1.005), "$1.00");
}

#[test]
fn char_loop_report_long_lists_are_capped_with_a_more_row() {
    let many_blocks: Vec<LoopBlock> = (0..51)
        .map(|i| block(i, "t", RiskTier::T2, BlockReason::CallBudget))
        .collect();
    let mut m = metrics();
    m.errors = (0..52)
        .map(|i| LoopError {
            iter: i,
            detail: "d".to_owned(),
        })
        .collect();
    m.blocks = many_blocks;
    let md = render_loop_report(&m);
    assert!(md.contains("| … | _2 more_ |"), "{md}");
    assert!(md.contains("| … | | | _1 more_ |"), "{md}");
}

/// JS keeps half a surrogate pair at a UTF-16 cut; a Rust string cannot, so the pair goes whole.
#[test]
fn char_loop_report_cut_never_splits_a_surrogate_pair() {
    let url = format!("https://{}\u{1F600}b", "a".repeat(191));
    assert_eq!(
        extract_urls(&url, 50),
        [format!("https://{}", "a".repeat(191))]
    );
}
