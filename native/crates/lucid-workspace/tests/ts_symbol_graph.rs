// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/symbol_graph.test.ts (graph assembly with a caller-supplied parse) plus characterization tests.
// The TS tests parse with the TypeScript compiler; here the parse of the same fixture is written out by hand.
#![expect(
    missing_docs,
    clippy::default_trait_access,
    clippy::no_effect_underscore_binding,
    clippy::redundant_closure_for_method_calls,
    elided_lifetimes_in_paths,
    reason = "test file: lints not enforced on tests"
)]
mod common;

use common::Tmp;
use lucid_workspace::symbol_graph::*;

fn d(name: &str, kind: &str, refs: &[&str]) -> Decl {
    Decl {
        name: name.into(),
        kind: kind.into(),
        refs: refs.iter().map(|s| s.to_string()).collect(),
    }
}

fn imp(local: &str, module: &str, imported: &str) -> (String, Import) {
    (
        local.into(),
        Import {
            module: module.into(),
            imported: imported.into(),
        },
    )
}

/// What the TS AST parse yields for the TS test's two-file repo.
fn parse(rel: &str, _content: &str) -> Option<ParsedFile> {
    match rel {
        "src/util.ts" => Some(ParsedFile {
            decls: vec![
                d("helper", "function", &[]),
                d("PI", "const", &[]),
                d("Box", "class", &["open", "helper"]),
                d("Box.open", "method", &["helper"]),
            ],
            imports: Default::default(),
        }),
        "src/app.ts" => Some(ParsedFile {
            decls: vec![
                d("run", "function", &["helper", "PI"]),
                d("local", "function", &["run"]),
                d("Opts", "type", &["x"]),
            ],
            imports: [
                imp("helper", "./util.ts", "helper"),
                imp("PI", "./util.ts", "PI"),
            ]
            .into_iter()
            .collect(),
        }),
        _ => None,
    }
}

fn fixture() -> Tmp {
    let t = Tmp::new("sg");
    t.write("src/util.ts", "export function helper() { return 1; }\nexport const PI = 3.14;\nexport class Box { open() { return helper(); } }");
    t.write("src/app.ts", "import { helper, PI } from \"./util.ts\";\nexport function run() { return helper() + PI; }\nfunction local() { return run(); }\nexport interface Opts { x: number }");
    t
}

fn has(g: &SymbolGraph, from: &str, to: &str) -> bool {
    g.edges.iter().any(|e| e.from == from && e.to == to)
}

#[test]
fn ts_symbol_graph_extracts_symbols_with_kinds_function_const_class_method_type() {
    let t = fixture();
    let g = build_symbol_graph(t.path(), Some(&parse), 1);
    let kind = |id: &str| g.nodes.iter().find(|n| n.id == id).map(|n| n.kind.clone());
    assert_eq!(kind("src/util.ts#helper").as_deref(), Some("function"));
    assert_eq!(kind("src/util.ts#PI").as_deref(), Some("const"));
    assert_eq!(kind("src/util.ts#Box").as_deref(), Some("class"));
    assert_eq!(kind("src/util.ts#Box.open").as_deref(), Some("method"));
    assert_eq!(kind("src/app.ts#run").as_deref(), Some("function"));
    assert_eq!(kind("src/app.ts#Opts").as_deref(), Some("type"));
    assert_eq!(g.level, "symbol");
}

#[test]
fn ts_symbol_graph_resolves_cross_file_symbol_references_through_named_imports() {
    let t = fixture();
    let g = build_symbol_graph(t.path(), Some(&parse), 1);
    assert!(has(&g, "src/app.ts#run", "src/util.ts#helper"));
    assert!(has(&g, "src/app.ts#run", "src/util.ts#PI"));
    assert!(has(&g, "src/util.ts#Box.open", "src/util.ts#helper"));
    assert!(has(&g, "src/app.ts#local", "src/app.ts#run"));
}

#[test]
fn ts_symbol_graph_degree_counts_references_ingest_persists_loads() {
    let t = fixture();
    let g = ingest_symbol_graph(t.path(), Some(&parse), 1);
    assert!(
        g.nodes
            .iter()
            .find(|n| n.id == "src/util.ts#helper")
            .unwrap()
            .count
            >= 2
    );
    let loaded = load_symbol_graph(t.path()).unwrap();
    assert_eq!(loaded.symbol_count, g.symbol_count);
    assert_eq!(loaded.edge_count, g.edge_count);
}

// There is no runtime compiler to import in Rust: the module is a plain library, so the "loads without the compiler"
// claim holds by construction. The test pins that the entry points exist and take no compiler.
#[test]
fn ts_symbol_graph_the_module_loads_without_touching_the_compiler_type_only_import() {
    let _build: fn(&std::path::Path, Option<Parser>, u64) -> SymbolGraph = build_symbol_graph;
    let _ingest: fn(&std::path::Path, Option<Parser>, u64) -> SymbolGraph = ingest_symbol_graph;
}

#[test]
fn ts_symbol_graph_build_symbol_graph_degrades_to_an_empty_graph_when_the_compiler_cant_be_loaded()
{
    let t = fixture();
    let g = build_symbol_graph(t.path(), None, 1);
    assert_eq!(g.level, "symbol");
    assert!(g.nodes.is_empty() && g.edges.is_empty());
    assert_eq!((g.symbol_count, g.edge_count, g.file_count), (0, 0, 0));
    assert_eq!(g.root, t.path().to_string_lossy());
}

#[test]
fn ts_symbol_graph_ingest_symbol_graph_stays_fail_soft_empty_graph_no_throw_when_the_compiler_is_unavailable()
 {
    let t = fixture();
    let g = ingest_symbol_graph(t.path(), None, 1);
    assert_eq!(g.symbol_count, 0);
    let loaded = load_symbol_graph(t.path()).unwrap();
    assert_eq!((loaded.symbol_count, loaded.edge_count), (0, 0));
}

#[test]
#[ignore = "loadTs() resolves the npm typescript compiler; Rust has none (PORTING.md, symbol_graph: not ported)"]
fn ts_symbol_graph_the_real_load_ts_resolves_the_compiler_in_this_environment() {}

// ---- characterization ----

#[test]
fn char_symbol_graph_unparseable_files_are_skipped_and_counts_follow_parsed_files() {
    let t = fixture();
    t.write("src/broken.ts", "@@@");
    let g = build_symbol_graph(t.path(), Some(&parse), 3);
    assert_eq!(g.file_count, 2);
    assert_eq!(g.symbol_count, g.nodes.len());
    assert_eq!(g.edge_count, g.edges.len());
    assert_eq!(g.updated_at, 3);
    assert!(g.nodes.iter().all(|n| n.trust == "trusted"));
    assert!(g.edges.iter().all(|e| e.relation == "references"));
}

#[test]
fn char_symbol_graph_edge_rules_default_star_external_missing_self_and_dedup() {
    let t = Tmp::new("sg");
    t.write("a.ts", "");
    t.write("b.ts", "");
    let p = |rel: &str, _c: &str| -> Option<ParsedFile> {
        Some(match rel {
            "a.ts" => ParsedFile {
                decls: vec![
                    // `def` is a default import (resolved by LOCAL name), `ns` a namespace import (also local name),
                    // `ext` is from a package, `ghost` names a symbol b.ts lacks, `A` is itself, `x` repeats.
                    d(
                        "A",
                        "function",
                        &["def", "ns", "ext", "ghost", "A", "B", "B"],
                    ),
                    d("A.m", "method", &["A", "B"]),
                ],
                imports: [
                    imp("def", "./b", "default"),
                    imp("ns", "./b.ts", "*"),
                    imp("ext", "pkg", "x"),
                    imp("ghost", "./b", "nope"),
                ]
                .into_iter()
                .collect(),
            },
            _ => ParsedFile {
                decls: vec![
                    d("def", "const", &[]),
                    d("ns", "const", &[]),
                    d("B", "class", &["A"]),
                ],
                imports: Default::default(),
            },
        })
    };
    let g = build_symbol_graph(t.path(), Some(&p), 0);
    let mut edges: Vec<_> = g
        .edges
        .iter()
        .map(|e| format!("{}>{}", e.from, e.to))
        .collect();
    edges.sort();
    // A.m -> A is dropped (same base symbol); B in a.ts is not a local symbol of a.ts; b.ts#B -> A is not imported there.
    assert_eq!(edges, ["a.ts#A>b.ts#def", "a.ts#A>b.ts#ns"]);
    let count = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap().count;
    assert_eq!(
        (count("a.ts#A"), count("b.ts#def"), count("b.ts#B")),
        (2, 1, 0)
    );
}

#[test]
fn char_symbol_graph_intra_file_refs_use_base_symbol_for_methods() {
    let t = Tmp::new("sg");
    t.write("a.ts", "");
    let p = |_r: &str, _c: &str| {
        Some(ParsedFile {
            decls: vec![
                d("Box", "class", &["helper"]),
                d("Box.open", "method", &["Box", "helper", "Other"]),
                d("helper", "function", &["Box"]),
                d("Other", "const", &[]),
            ],
            imports: Default::default(),
        })
    };
    let g = build_symbol_graph(t.path(), Some(&p), 0);
    let mut edges: Vec<_> = g
        .edges
        .iter()
        .map(|e| format!("{}>{}", e.from, e.to))
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        [
            "a.ts#Box.open>a.ts#Other",
            "a.ts#Box.open>a.ts#helper",
            "a.ts#Box>a.ts#helper",
            "a.ts#helper>a.ts#Box"
        ]
    );
}

#[test]
fn char_symbol_graph_persist_file_is_camel_case_json_and_corrupt_file_loads_as_none() {
    let t = fixture();
    ingest_symbol_graph(t.path(), Some(&parse), 8);
    let v: serde_json::Value = serde_json::from_str(&t.read(".omp/codegraph-symbol.json")).unwrap();
    for k in [
        "level",
        "nodes",
        "edges",
        "root",
        "fileCount",
        "symbolCount",
        "edgeCount",
        "updatedAt",
    ] {
        assert!(v.get(k).is_some(), "{k}");
    }
    t.write(".omp/codegraph-symbol.json", "{");
    assert!(load_symbol_graph(t.path()).is_none());
    assert!(load_symbol_graph(&t.path().join("none")).is_none());
}
