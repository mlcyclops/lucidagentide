// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/code_graph.test.ts plus characterization tests.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::Tmp;
use lucid_workspace::code_graph::*;
use std::collections::HashSet;

fn fixture() -> Tmp {
    let t = Tmp::new("cg");
    t.write("desktop/app.ts", "import { helper } from \"../harness/util.ts\";\nimport bridge from \"./bridge.ts\";\nimport { readFileSync } from \"node:fs\";");
    t.write(
        "desktop/bridge.ts",
        "import { helper } from \"../harness/util.ts\";",
    );
    t.write("harness/util.ts", "export const helper = 1;");
    t.write("node_modules/pkg/index.ts", "import \"./skip.ts\";"); // must be skipped
    t
}

fn has(g: &CodeGraph, from: &str, to: &str) -> bool {
    g.edges.iter().any(|e| e.from == from && e.to == to)
}

#[test]
fn ts_code_graph_resolves_relative_imports_into_file_file_edges_skips_node_modules_external_packages()
 {
    let t = fixture();
    let g = build_code_graph(t.path(), 1);
    let mut ids: Vec<_> = g.nodes.iter().map(|n| n.id.clone()).collect();
    ids.sort();
    assert_eq!(
        ids,
        ["desktop/app.ts", "desktop/bridge.ts", "harness/util.ts"]
    );
    assert!(has(&g, "desktop/app.ts", "harness/util.ts"));
    assert!(has(&g, "desktop/app.ts", "desktop/bridge.ts"));
    assert!(has(&g, "desktop/bridge.ts", "harness/util.ts"));
    assert!(!g.edges.iter().any(|e| e.to.contains("node:fs")));
    assert_eq!(g.edge_count, 3);
}

#[test]
fn ts_code_graph_node_kind_top_level_dir_degree_counts_imports_imported_by() {
    let t = fixture();
    let g = build_code_graph(t.path(), 1);
    let n = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap().clone();
    assert_eq!(n("harness/util.ts").kind, "harness");
    assert_eq!(n("desktop/app.ts").kind, "desktop");
    assert_eq!(n("harness/util.ts").count, 2);
    assert!(g.nodes.iter().all(|n| n.trust == "trusted"));
}

#[test]
fn ts_code_graph_ingest_persists_status_reports_ingested_with_counts_load_round_trips() {
    let t = fixture();
    assert!(!code_graph_status(t.path()).ingested);
    let g = ingest_code_graph(t.path(), 5);
    let st = code_graph_status(t.path());
    assert!(st.ingested);
    assert_eq!(st.file_count, g.file_count);
    assert_eq!(st.edge_count, 3);
    assert_eq!(load_code_graph(t.path()).unwrap().edges.len(), 3);
}

// ---- characterization ----

#[test]
fn char_code_graph_root_level_files_get_kind_root_and_name_is_basename() {
    let t = Tmp::new("cg");
    t.write("a.ts", "import x from \"./b\";");
    t.write("b.js", "");
    let g = build_code_graph(t.path(), 7);
    let a = g.nodes.iter().find(|n| n.id == "a.ts").unwrap();
    assert_eq!(
        (a.kind.as_str(), a.name.as_str(), a.count),
        ("root", "a.ts", 1)
    );
    assert!(has(&g, "a.ts", "b.js"));
    assert_eq!(g.updated_at, 7);
}

#[test]
fn char_code_graph_specifier_forms_and_dedup_and_self_edges() {
    let t = Tmp::new("cg");
    t.write("src/a.ts", "import x from './b.ts';\nconst y = require('./b.ts');\nconst z = await import ( \"./c\" );\nimport './d.ts'\nexport * from './sub';\nimport './a.ts';");
    t.write("src/b.ts", "");
    t.write("src/c.tsx", "");
    t.write("src/d.ts", "");
    t.write("src/sub/index.ts", "");
    let g = build_code_graph(t.path(), 0);
    let tos: Vec<&str> = g
        .edges
        .iter()
        .filter(|e| e.from == "src/a.ts")
        .map(|e| e.to.as_str())
        .collect();
    // `import './d.ts'` has no `from`, so only from/dynamic/require edges exist; b.ts once; no self edge.
    assert_eq!(tos, ["src/b.ts", "src/sub/index.ts", "src/c.tsx"]);
}

#[test]
fn char_code_graph_skip_pattern_matches_dir_names_anywhere_and_only_whole_segments() {
    let t = Tmp::new("cg");
    for p in [
        "dist/a.ts",
        "x/build/b.ts",
        "x/vendor/c.ts",
        ".omp/d.ts",
        "out/e.ts",
        "builder/f.ts",
        "distance.ts",
        "src/.cache/g.ts",
        "worktrees/h.ts",
    ] {
        t.write(p, "");
    }
    let mut got = list_source_files(t.path());
    got.sort();
    assert_eq!(got, ["builder/f.ts", "distance.ts"]);
}

#[test]
fn char_code_graph_extension_filter_and_resolution_candidates() {
    let t = Tmp::new("cg");
    for p in ["a.ts", "b.md", "c.json", "d.mjs", "e.cjs", "f.jsx", "g.TS"] {
        t.write(p, "");
    }
    let mut got = list_source_files(t.path());
    got.sort();
    assert_eq!(got, ["a.ts", "d.mjs", "e.cjs", "f.jsx"]);
    let files: HashSet<String> = [
        "lib/x.js",
        "lib/x/index.ts",
        "lib/y.ts",
        "lib/y.tsx",
        "up.ts",
    ]
    .map(String::from)
    .into_iter()
    .collect();
    assert_eq!(
        resolve_import("./x", "lib/a.ts", &files).as_deref(),
        Some("lib/x.js")
    ); // extension order beats index
    assert_eq!(
        resolve_import("./y", "lib/a.ts", &files).as_deref(),
        Some("lib/y.ts")
    );
    assert_eq!(
        resolve_import("../up", "lib/a.ts", &files).as_deref(),
        Some("up.ts")
    );
    assert_eq!(
        resolve_import("./y.ts", "lib/a.ts", &files).as_deref(),
        Some("lib/y.ts")
    ); // exact candidate first
    assert_eq!(resolve_import("pkg", "lib/a.ts", &files), None);
    assert_eq!(resolve_import(".", "lib/a.ts", &files), None);
    assert_eq!(resolve_import("./missing", "lib/a.ts", &files), None);
}

#[test]
fn char_code_graph_file_cap_is_3000() {
    let t = Tmp::new("cg");
    for i in 0..3005 {
        t.write(&format!("d/f{i:04}.ts"), "");
    }
    assert_eq!(list_source_files(t.path()).len(), 3000);
}

#[test]
fn char_code_graph_persisted_json_is_camel_case_and_loads_ts_shape() {
    let t = fixture();
    ingest_code_graph(t.path(), 9);
    let raw = t.read(".omp/codegraph.json");
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for k in [
        "nodes",
        "edges",
        "root",
        "fileCount",
        "edgeCount",
        "updatedAt",
    ] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
    let t2 = Tmp::new("cg");
    t2.write(
        ".omp/codegraph.json",
        r#"{"nodes":[],"edges":[],"root":"/r","fileCount":4,"edgeCount":2,"updatedAt":11}"#,
    );
    let st = code_graph_status(t2.path());
    assert_eq!(
        (st.ingested, st.file_count, st.edge_count, st.updated_at),
        (true, 4, 2, 11)
    );
    t2.write(".omp/codegraph.json", "not json");
    assert!(load_code_graph(t2.path()).is_none());
    assert!(!code_graph_status(t2.path()).ingested);
}

#[test]
fn char_code_graph_missing_root_is_an_empty_graph() {
    let t = Tmp::new("cg");
    let g = build_code_graph(&t.path().join("nope"), 0);
    assert_eq!((g.file_count, g.edge_count), (0, 0));
}

#[test]
fn char_code_graph_two_edges_whose_names_run_together_are_both_kept() {
    let t = Tmp::new("cg");
    t.write("a.ts", "import x from './xa.ts';");
    t.write("a.tsx", "import y from './a.ts';");
    t.write("xa.ts", "");
    assert_eq!(build_code_graph(t.path(), 1).edge_count, 2);
}

#[cfg(unix)]
#[test]
fn char_code_graph_what_is_no_regular_file_is_left_out() {
    let t = Tmp::new("cg");
    t.write("b.ts", "");
    let made = std::process::Command::new("mkfifo")
        .arg(t.path().join("a.ts"))
        .status();
    assert!(made.is_ok_and(|s| s.success()));
    std::os::unix::fs::symlink("a.ts", t.path().join("to-fifo.ts")).unwrap();
    std::os::unix::fs::symlink("b.ts", t.path().join("to-file.ts")).unwrap();
    let root = t.path().to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(build_code_graph(&root, 1)));
    let g = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("a FIFO is not read");
    let ids: Vec<_> = g.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["b.ts", "to-file.ts"]);
}

#[test]
fn char_code_graph_the_saved_graph_is_replaced_whole() {
    let t = fixture();
    t.write(".omp/codegraph.json", "old");
    let held = t.path().join("held");
    std::fs::hard_link(t.path().join(".omp/codegraph.json"), &held).unwrap();
    ingest_code_graph(t.path(), 1);
    assert_eq!(std::fs::read_to_string(held).unwrap(), "old");
    assert!(code_graph_status(t.path()).ingested);
}
