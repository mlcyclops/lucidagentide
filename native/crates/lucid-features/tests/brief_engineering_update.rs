// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/engineering_update.test.ts`, ported: parse, structured update, written brief, podcast script.

use lucid_features::brief::engineering_update::{
    AarLike, BriefRole, PodcastScript, UpdateArgs, build_engineering_update, build_podcast_script,
    merge_updates, parse_adrs, parse_progress, render_engineering_brief, render_script,
    script_only, speakable,
};
use lucid_workspace::repo_activity::{ActivityLine, EngineeringUpdate, UpdateItem};
use regex::Regex;

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).expect("a pattern").is_match(text)
}

fn spoken(s: &PodcastScript) -> String {
    let texts: Vec<&str> = s.turns.iter().map(|t| t.text.as_str()).collect();
    texts.join(" ")
}

fn text_of(i: &UpdateItem) -> String {
    format!("{}{}", i.title, i.detail.as_deref().unwrap_or_default())
}

const PROGRESS: &str = "
# Progress

---
**P-EXEC.1 - exec approval**
- **shipped:** the per-action gate for bash/eval, classifier + catastrophic set.
- **stubbed:** ssh + task coverage deferred to P-EXEC.2.
- **next:** wire the loop dial.

---
**P-RAG.1c - PDF ingest**
- **shipped:** unpdf parser behind the scan gate.
- **stubbed:** image OCR not wired.
- **next:** WASM packaging decision.
";

const DECISIONS: &str = "
## ADR-0066 - P-EXEC.1: exec approval (bash + eval)
**Status:** Accepted - BUILT.
DEPENDS ON nothing.

## ADR-0067 - P-GOAL.13: loop risk dial
**Status:** Proposed - SCOPE/PLAN.
**Increment:** P-GOAL.13. DEPENDS ON ADR-0066's classifier.

## ADR-0065 - WASM finding
**Status:** Proposed - FINDING, decision DEFERRED.
";

fn logs(label: &str, progress_md: &str, decisions_md: &str) -> EngineeringUpdate {
    build_engineering_update(&UpdateArgs {
        label,
        progress_md,
        decisions_md,
        ..UpdateArgs::default()
    })
}

#[test]
fn speakable_strips_codes_markdown_and_code_blocks() {
    let t = speakable("**Fixed** `edit.mode` in ADR-0066 / P-EXEC.2 (v1.8.26)");
    assert!(!matches(r"ADR-[0-9]+|P-EXEC|1\.8\.26|`|\*\*", &t), "{t}");
    assert!(t.to_lowercase().contains("fixed"), "{t}");
}

#[test]
fn speakable_expands_acronyms_and_turns_symbols_into_words() {
    let t = speakable("Export the POA&M & AAR to the KG at 90% + more");
    for part in [
        "plan of action and milestones",
        "after-action report",
        "knowledge graph",
        " and ",
        " plus ",
        " percent",
    ] {
        assert!(t.contains(part), "{part}: {t}");
    }
}

#[test]
fn speakable_drops_control_numbers_and_ends_like_a_sentence() {
    let t = speakable("Maps to SC-28 and CCI-002450 at 3.13.11");
    assert!(!matches(r"CCI-[0-9]+|3\.13\.11", &t), "{t}");
    assert!(t.ends_with('.'), "{t}");
}

#[test]
fn podcast_turns_are_all_run_through_speakable() {
    let u = logs(
        "R",
        "---\n**P-EXEC.2 - answer omp**\n- **shipped:** the ADR-0110 fix.\n",
        "",
    );
    let s = spoken(&build_podcast_script(&u, Some(BriefRole::Developer)));
    assert!(!matches(r"ADR-[0-9]+|P-EXEC", &s), "{s}");
}

#[test]
fn parse_progress_pulls_shipped_stubbed_next_per_entry() {
    let p = parse_progress(PROGRESS);
    assert_eq!(p.len(), 2);
    assert!(p[0].title.contains("P-EXEC.1"));
    assert!(p[0].shipped.as_deref().unwrap().contains("per-action gate"));
    assert!(p[0].stubbed.as_deref().unwrap().contains("ssh + task"));
    assert!(p[1].next.as_deref().unwrap().contains("WASM packaging"));
}

#[test]
fn parse_adrs_captures_id_title_status_and_depends_on() {
    let a = parse_adrs(DECISIONS);
    let ids: Vec<&str> = a.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["ADR-0066", "ADR-0067", "ADR-0065"]);
    assert!(a[1].status.contains("SCOPE/PLAN"));
    assert!(a[1].depends_on.iter().any(|d| d == "ADR-0066"));
}

#[test]
fn recently_shipped_comes_from_progress_shipped_lines() {
    let u = logs("test@abc123", PROGRESS, DECISIONS);
    assert!(
        u.recently_shipped
            .iter()
            .any(|i| matches("(?i)exec approval|per-action gate", &text_of(i)))
    );
}

#[test]
fn tech_debt_collects_stubbed_and_deferred_or_finding_adrs() {
    let u = logs("test@abc123", PROGRESS, DECISIONS);
    assert!(u.tech_debt.iter().any(|i| matches(
        "(?i)ssh \\+ task|image OCR",
        i.detail.as_deref().unwrap_or_default()
    )));
    assert!(u.tech_debt.iter().any(|i| i.title.contains("ADR-0065")));
}

#[test]
fn upcoming_decisions_include_open_adrs_and_progress_next() {
    let u = logs("test@abc123", PROGRESS, DECISIONS);
    let has = |part: &str| u.upcoming_decisions.iter().any(|i| i.title.contains(part));
    assert!(has("ADR-0067"));
    assert!(has("ADR-0065"));
    assert!(
        u.upcoming_decisions
            .iter()
            .any(|i| i.title.starts_with("Next:"))
    );
    assert!(!has("ADR-0066"));
}

#[test]
fn load_bearing_dependencies_surface_the_depends_on_edges() {
    let u = logs("test@abc123", PROGRESS, DECISIONS);
    assert!(
        u.load_bearing_dependencies
            .iter()
            .any(|i| i.title.contains("ADR-0067 depends on ADR-0066"))
    );
}

#[test]
fn an_aar_folds_into_risks() {
    let aar = AarLike {
        outcome: Some("stopped".to_owned()),
        outcome_reason: Some("stalled".to_owned()),
        iterations: Some(3),
        tool_calls: vec![("shell".to_owned(), 4)],
        errors: vec!["boom".to_owned()],
        ..AarLike::default()
    };
    let u = build_engineering_update(&UpdateArgs {
        label: "x",
        progress_md: PROGRESS,
        decisions_md: DECISIONS,
        aar: Some(&aar),
        ..UpdateArgs::default()
    });
    assert!(u.risks.iter().any(|r| r.title.contains("error")));
    assert!(u.risks.iter().any(|r| r.title.contains("stopped")));
}

#[test]
fn the_written_brief_has_the_three_exec_sections() {
    let md = render_engineering_brief(&logs("demo", PROGRESS, DECISIONS), None);
    for part in [
        "# Engineering Update - demo",
        "## Load-bearing dependencies",
        "## Tech debt",
        "## Upcoming decisions",
    ] {
        assert!(md.contains(part), "{part}");
    }
}

#[test]
fn the_podcast_script_is_a_two_host_dialogue() {
    let s = build_podcast_script(&logs("demo", PROGRESS, DECISIONS), None);
    let mut speakers: Vec<&str> = s.turns.iter().map(|t| t.speaker.as_str()).collect();
    speakers.sort_unstable();
    speakers.dedup();
    assert_eq!(speakers.len(), 2);
    assert!(s.turns.len() > 3);
    assert!(render_script(&s).contains("**Host:**"));
}

#[test]
fn script_only_returns_the_script_with_no_audio() {
    let r = script_only(build_podcast_script(
        &logs("demo", PROGRESS, DECISIONS),
        None,
    ));
    assert_eq!(r.backend_id, "script-only");
    assert_eq!(
        r.script.turns.first().map(|t| t.speaker.as_str()),
        Some("Host")
    );
}

// ── role-tailored brief (ADR-0116) ──

fn item(title: &str, detail: Option<&str>, source: &str) -> UpdateItem {
    UpdateItem {
        title: title.to_owned(),
        detail: detail.map(str::to_owned),
        source: source.to_owned(),
    }
}

fn repo() -> EngineeringUpdate {
    let mut u = EngineeringUpdate::default();
    "Repo".clone_into(&mut u.label);
    u.recently_shipped = vec![
        item("P-NETWL.5 - egress posture toggles", None, "ADR-0108"),
        item("P-CHAT.1 - inline code preview", None, "PROGRESS.md"),
    ];
    u.load_bearing_dependencies = vec![item(
        "ADR-0110 - the exec gate",
        Some("security gate"),
        "ADR-0110",
    )];
    u.tech_debt = vec![item("P-RAG.1b - real WASM embedder", None, "PROGRESS.md")];
    u.upcoming_decisions = vec![
        item(
            "P-KEYS.3 - credential vault rotation",
            Some("auth secrets"),
            "ADR-0106",
        ),
        item("P-BRIEF.4 - podcast audio", None, "ADR-0113"),
    ];
    u.risks = vec![item("Egress not approved for a foreign TLD", None, "AAR")];
    u
}

fn sections(md: &str) -> Vec<&str> {
    md.lines().filter_map(|l| l.strip_prefix("## ")).collect()
}

#[test]
fn default_shows_all_five_sections_with_source_tags() {
    let md = render_engineering_brief(&repo(), None);
    assert!(md.contains("# Engineering Update - Repo"));
    assert!(!md.contains("view -"));
    assert_eq!(sections(&md).len(), 5);
    assert!(md.contains("_(ADR-0110)_"));
}

#[test]
fn developer_keeps_source_tags_codes_and_all_sections() {
    let md = render_engineering_brief(&repo(), Some(BriefRole::Developer));
    assert!(md.contains("# Developer Engineering Update - Repo"));
    assert_eq!(sections(&md).len(), 5);
    assert!(md.contains("_(ADR-0108)_"));
    assert!(md.contains("P-NETWL.5 - egress"));
}

#[test]
fn executive_drops_debt_and_dependencies_and_has_no_codes() {
    let md = render_engineering_brief(&repo(), Some(BriefRole::Executive));
    let s = sections(&md);
    assert!(s.contains(&"Recently shipped"));
    assert!(!s.contains(&"Tech debt"));
    assert!(!s.contains(&"Load-bearing dependencies"));
    assert!(!matches(r"\bADR-[0-9]+\b", &md), "{md}");
    assert!(!md.contains("P-NETWL"));
    assert!(md.contains("Egress posture toggles"));
}

#[test]
fn manager_drops_debt_and_dependencies_and_hides_adrs() {
    let md = render_engineering_brief(&repo(), Some(BriefRole::Manager));
    assert_eq!(
        sections(&md),
        ["Recently shipped", "Upcoming decisions", "Risks"]
    );
    assert!(!matches(r"\bADR-[0-9]+\b", &md), "{md}");
}

#[test]
fn security_filters_to_security_items_with_no_adr_ids() {
    let md = render_engineering_brief(&repo(), Some(BriefRole::Security));
    assert!(md.contains("# Security Engineering Update - Repo"));
    assert!(!matches(r"\bADR-[0-9]+\b", &md), "{md}");
    assert!(md.contains("The exec gate"));
    assert!(md.contains("Credential vault rotation"));
    assert!(!md.contains("inline code preview"));
}

#[test]
fn the_podcast_is_role_tailored() {
    let dev = build_podcast_script(&repo(), Some(BriefRole::Developer));
    assert_eq!(dev.title, "Developer Engineering Update - Repo");
    assert!(dev.turns[0].text.contains("Developer"));
    let exec = render_script(&build_podcast_script(&repo(), Some(BriefRole::Executive)));
    assert!(!matches(r"\bADR-[0-9]+\b", &exec), "{exec}");
    assert!(!exec.contains("P-NETWL"));
}

// ── the current log formats (P-REPORTS.FIT1) ──

const PROGRESS_NOW: &str = "# PROGRESS.md

---
**P-OLD.1 - an entry in the original format**
- **shipped:** the old thing.

## P-VIZ.PREFS1 (ADR-0697): the engine keeps Visualize's preferences
- **shipped (2026-11-02):** the eight keys behind /api/viz/prefs.
- **stubbed:** none.
- **next:** the first-run toasts.
## P-SHARE.RELAY1 (ADR-0700): the LUCID relay is the setup's main button
- **shipped (2026-11-28):** a big centered button; the hosted relay reads as TechLead 187 LLC's.
- **stubbed:** none.
- **next:** a saved source for the hosted relay.
";

const DECISIONS_NOW: &str =
    "## ADR-0700 -- P-SHARE.RELAY1: the LUCID relay is the setup's main button (2026-11-28, Accepted)
**Context.** x.

## ADR-0701 -- P-NEXT.1: a plan not yet taken (2026-11-28, Proposed)
**Context.** y.
";

#[test]
fn parse_progress_reads_dated_headed_entries_beside_the_original_format() {
    let p = parse_progress(PROGRESS_NOW);
    let titles: Vec<&str> = p.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "P-OLD.1 - an entry in the original format",
            "P-VIZ.PREFS1 (ADR-0697): the engine keeps Visualize's preferences",
            "P-SHARE.RELAY1 (ADR-0700): the LUCID relay is the setup's main button",
        ]
    );
    assert_eq!(
        p[2].shipped.as_deref(),
        Some("a big centered button; the hosted relay reads as TechLead 187 LLC's.")
    );
    assert_eq!(p[2].date.as_deref(), Some("2026-11-28"));
    assert_eq!(
        p[2].next.as_deref(),
        Some("a saved source for the hosted relay.")
    );
    assert_eq!(p[0].date, None);
}

#[test]
fn parse_adrs_takes_the_status_from_the_heading_and_leaves_a_clean_title() {
    let a = parse_adrs(DECISIONS_NOW);
    let got: Vec<(&str, &str, &str)> = a
        .iter()
        .map(|x| (x.id.as_str(), x.title.as_str(), x.status.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "ADR-0700",
                "P-SHARE.RELAY1: the LUCID relay is the setup's main button",
                "2026-11-28, Accepted"
            ),
            (
                "ADR-0701",
                "P-NEXT.1: a plan not yet taken",
                "2026-11-28, Proposed"
            ),
        ]
    );
    let u = logs("r", "", DECISIONS_NOW);
    let sources: Vec<&str> = u
        .upcoming_decisions
        .iter()
        .map(|i| i.source.as_str())
        .collect();
    assert_eq!(sources, ["ADR-0701"]);
}

#[test]
fn with_a_period_recent_work_is_every_entry_dated_in_it_newest_first() {
    let since = |since_date| {
        build_engineering_update(&UpdateArgs {
            label: "r",
            progress_md: PROGRESS_NOW,
            since_date: Some(since_date),
            ..UpdateArgs::default()
        })
    };
    let u = since("2026-11-21");
    let titles: Vec<&str> = u
        .recently_shipped
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["P-SHARE.RELAY1 (ADR-0700): the LUCID relay is the setup's main button"]
    );
    let wide = since("2026-11-01");
    let starts: Vec<&str> = wide
        .recently_shipped
        .iter()
        .map(|i| &i.title[..15])
        .collect();
    assert_eq!(starts, ["P-SHARE.RELAY1 ", "P-VIZ.PREFS1 (A"]);
}

// ── the headline agrees with measured activity (P-REPORTS.FIT1) ──

fn busy() -> EngineeringUpdate {
    let mut u = logs("01-LucidAgentIDE", "", "");
    u.period_days = Some(7);
    u.activity = Some(vec![ActivityLine {
        repo: "01-LucidAgentIDE".to_owned(),
        commits: 42,
        branches: 3,
        prs_merged: 9,
        prs_open: 2,
        prs_known: true,
        added: 5120,
        removed: 830,
        files: 61,
        not_read: None,
        gap: None,
    }]);
    u
}

#[test]
fn every_role_leads_with_commits_and_merged_prs_and_an_activity_section() {
    let u = busy();
    for role in [
        BriefRole::Developer,
        BriefRole::Security,
        BriefRole::Manager,
        BriefRole::Executive,
    ] {
        let md = render_engineering_brief(&u, Some(role));
        for part in [
            "> 42 commits \u{b7} 9 PRs merged \u{b7} ",
            "## Activity in the last 7 days",
            "- **01-LucidAgentIDE**: 42 commits on 3 branches, 9 pull requests merged, 2 open, +5,120 / -830 lines in 61 files.",
        ] {
            assert!(md.contains(part), "{role:?} {part}");
        }
    }
}

#[test]
fn the_podcast_never_calls_a_busy_period_quiet() {
    let mut u = busy();
    let s = spoken(&build_podcast_script(&u, Some(BriefRole::Executive)));
    assert!(s.contains("42 commits and 9 pull requests merged, with 2 still open"));
    assert!(!matches("(?i)quiet cycle", &s), "{s}");
    let line = &mut u.activity.as_mut().unwrap()[0];
    (line.commits, line.prs_merged, line.prs_open) = (0, 0, 0);
    let idle = spoken(&build_podcast_script(&u, Some(BriefRole::Executive)));
    assert!(matches("(?i)quiet cycle", &idle), "{idle}");
}

#[test]
fn merge_updates_labels_every_repo_and_tags_items_when_there_are_several() {
    let one = logs("a", PROGRESS_NOW, "");
    let two = logs("b", PROGRESS, "");
    let m = merge_updates(&[("a", &one), ("b", &two)]);
    assert_eq!(m.label, "a, b");
    assert!(
        m.recently_shipped
            .iter()
            .all(|i| i.title.starts_with("a: ") || i.title.starts_with("b: "))
    );
    assert!(
        !merge_updates(&[("a", &one)]).recently_shipped[0]
            .title
            .starts_with("a: ")
    );
}
