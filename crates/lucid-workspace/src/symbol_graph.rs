// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of the PURE part of desktop/symbol_graph.ts.
// Not ported: loadTs and the TypeScript-compiler AST walk (parseFile/refsOf). The caller supplies a parser
// (rel path, content) -> ParsedFile; None parser = "compiler unavailable" (empty graph); a None result = unparseable file.

use crate::code_graph::{list_source_files, resolve_import};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymNode {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub trust: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolGraph {
    pub level: String,
    pub nodes: Vec<SymNode>,
    pub edges: Vec<SymEdge>,
    pub root: String,
    pub file_count: usize,
    pub symbol_count: usize,
    pub edge_count: usize,
    pub updated_at: u64,
}

/// A top-level declaration; `refs` are the referenced identifier names, de-duplicated, in first-seen order.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Decl {
    pub name: String,
    pub kind: String,
    pub refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Import {
    pub module: String,
    pub imported: String,
}

/// `imports`: local binding name -> source.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ParsedFile {
    pub decls: Vec<Decl>,
    pub imports: HashMap<String, Import>,
}

pub type Parser<'a> = &'a dyn Fn(&str, &str) -> Option<ParsedFile>;

fn symbol_path(root: &Path) -> std::path::PathBuf {
    root.join(".omp").join("codegraph-symbol.json")
}

pub fn build_symbol_graph(root: &Path, parser: Option<Parser>, now_ms: u64) -> SymbolGraph {
    let root_s = root.to_string_lossy().into_owned();
    let Some(parser) = parser else {
        // Compiler unavailable: a valid, empty graph.
        return SymbolGraph {
            level: "symbol".into(),
            nodes: vec![],
            edges: vec![],
            root: root_s,
            file_count: 0,
            symbol_count: 0,
            edge_count: 0,
            updated_at: now_ms,
        };
    };
    let rels = list_source_files(root);
    let files: HashSet<String> = rels.iter().cloned().collect();
    let mut parsed: Vec<(String, ParsedFile)> = Vec::new();
    for rel in &rels {
        let Ok(bytes) = fs::read(root.join(rel)) else {
            continue;
        };
        let Some(pf) = parser(rel, &String::from_utf8_lossy(&bytes)) else {
            continue;
        };
        parsed.push((rel.clone(), pf));
    }
    let first = |n: &str| n.split('.').next().unwrap_or("").to_string();
    let local: Vec<HashSet<String>> = parsed
        .iter()
        .map(|(_, pf)| pf.decls.iter().map(|d| first(&d.name)).collect())
        .collect();
    let mut kind_of: HashSet<String> = HashSet::new();
    for (rel, pf) in &parsed {
        for d in &pf.decls {
            kind_of.insert(format!("{rel}#{}", d.name));
        }
    }

    let mut edges: Vec<SymEdge> = Vec::new();
    let mut degree: HashMap<String, u32> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut link = |from: &str, to: &str| {
        if from == to || !seen.insert(format!("{from} {to}")) {
            return;
        }
        edges.push(SymEdge {
            from: from.into(),
            to: to.into(),
            relation: "references".into(),
        });
        *degree.entry(from.into()).or_insert(0) += 1;
        *degree.entry(to.into()).or_insert(0) += 1;
    };
    for ((rel, pf), names) in parsed.iter().zip(&local) {
        for d in &pf.decls {
            let from = format!("{rel}#{}", d.name);
            for name in &d.refs {
                if let Some(imp) = pf.imports.get(name) {
                    let Some(target) = resolve_import(&imp.module, rel, &files) else {
                        continue;
                    };
                    let sym = if imp.imported == "default" || imp.imported == "*" {
                        name
                    } else {
                        &imp.imported
                    };
                    let to = format!("{target}#{sym}");
                    if kind_of.contains(&to) {
                        link(&from, &to);
                    }
                } else if names.contains(name) && *name != first(&d.name) {
                    link(&from, &format!("{rel}#{name}"));
                }
            }
        }
    }

    let mut nodes = Vec::new();
    for (rel, pf) in &parsed {
        for d in &pf.decls {
            let id = format!("{rel}#{}", d.name);
            let count = degree.get(&id).copied().unwrap_or(0);
            nodes.push(SymNode {
                id,
                name: d.name.clone(),
                kind: d.kind.clone(),
                trust: "trusted".into(),
                count,
            });
        }
    }
    SymbolGraph {
        level: "symbol".into(),
        symbol_count: nodes.len(),
        edge_count: edges.len(),
        file_count: parsed.len(),
        nodes,
        edges,
        root: root_s,
        updated_at: now_ms,
    }
}

/// Build + persist to <root>/.omp/codegraph-symbol.json (best effort).
pub fn ingest_symbol_graph(root: &Path, parser: Option<Parser>, now_ms: u64) -> SymbolGraph {
    let g = build_symbol_graph(root, parser, now_ms);
    let _ = fs::create_dir_all(root.join(".omp")).and_then(|()| {
        fs::write(
            symbol_path(root),
            serde_json::to_string(&g).unwrap_or_default(),
        )
    });
    g
}

pub fn load_symbol_graph(root: &Path) -> Option<SymbolGraph> {
    serde_json::from_slice(&fs::read(symbol_path(root)).ok()?).ok()
}
