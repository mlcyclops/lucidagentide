// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/change_graph.test.ts`, ported without the SVG test: only the page draws SVG.

use lucid_features::brief::change_graph::{
    FileChange, FileStatus, NetStatus, build_change_graph, build_schema_changes,
    change_graph_mermaid, parse_git_changes, render_annexes, schema_mermaid,
};

const NUMSTAT: &str = "120\t10\tdesktop/renderer/app.ts
40\t5\tdesktop/dev.ts
8\t2\tharness/brief/compliance.ts
0\t60\tharness/old_thing.ts
30\t0\tdesktop/settings_store.ts
-\t-\tbuild/icon.png";
const NAMESTATUS: &str = "M\tdesktop/renderer/app.ts
M\tdesktop/dev.ts
M\tharness/brief/compliance.ts
D\tharness/old_thing.ts
A\tdesktop/settings_store.ts";

#[test]
fn parses_numstat_and_name_status_skipping_binaries() {
    let files = parse_git_changes(NUMSTAT, NAMESTATUS);
    let of = |path: &str| files.iter().find(|(p, _)| p == path).map(|(_, f)| *f);
    assert_eq!(
        of("desktop/renderer/app.ts"),
        Some(FileChange {
            added: 120,
            removed: 10,
            status: FileStatus::Modified
        })
    );
    assert_eq!(
        of("harness/old_thing.ts").unwrap().status,
        FileStatus::Deleted
    );
    assert_eq!(of("build/icon.png"), None);
}

#[test]
fn groups_files_into_layers_with_totals_and_net_status() {
    let g = build_change_graph(NUMSTAT, NAMESTATUS, "the last 5 commits");
    let module = |id: &str| g.modules.iter().find(|m| m.id == id).unwrap();
    assert_eq!(module("renderer").added, 120);
    assert_eq!(module("desktop").files, 2);
    assert_eq!(module("harness").status, NetStatus::Removed);
    assert_eq!(g.total_added, 198);
    assert_eq!(g.total_removed, 77);
}

#[test]
fn mermaid_is_marked_classed_and_edge_linked() {
    let mm = change_graph_mermaid(&build_change_graph(NUMSTAT, NAMESTATUS, "range"));
    assert!(mm.starts_with("%% lucid:changegraph"));
    assert!(mm.contains("flowchart TD"));
    assert!(mm.contains("classDef added fill"));
    assert!(
        [":::added", ":::removed", ":::changed"]
            .iter()
            .any(|c| mm.contains(c))
    );
    assert!(mm.contains("desktop --> harness") || mm.contains("renderer --> desktop"));
}

#[test]
fn schema_map_picks_up_store_backing_files() {
    let schema = build_schema_changes(NUMSTAT, NAMESTATUS);
    let settings = schema.iter().find(|s| s.store == "Settings store").unwrap();
    assert_eq!(settings.added, 30);
    assert!(schema_mermaid(&schema).starts_with("%% lucid:schema"));
}

#[test]
fn annex_markdown_has_two_annexes_tables_and_marked_mermaid() {
    let g = build_change_graph(NUMSTAT, NAMESTATUS, "the last 5 commits");
    let md = render_annexes(&g, &build_schema_changes(NUMSTAT, NAMESTATUS), None);
    for part in [
        "## Annex A - Application dependency graph",
        "## Annex B - Data schema changes",
        "```mermaid",
        "%% lucid:changegraph",
        "+198 / -77",
    ] {
        assert!(md.contains(part), "{part}");
    }
}

#[test]
fn empty_git_output_gives_an_annex_that_says_so() {
    let md = render_annexes(
        &build_change_graph("", "", "r"),
        &build_schema_changes("", ""),
        None,
    );
    assert!(md.contains("No code changes detected"));
    assert!(md.contains("No data-schema"));
}
