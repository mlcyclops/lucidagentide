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

/// One top-level declaration in the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymNode {
    /// Stable symbol id.
    pub id: String,
    /// Declared name.
    pub name: String,
    /// Declaration kind.
    pub kind: String,
    /// Trust label.
    pub trust: String,
    /// Reference degree.
    pub count: u32,
}

/// A reference from one symbol to another.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymEdge {
    /// Referencing symbol id.
    pub from: String,
    /// Referenced symbol id.
    pub to: String,
    /// Edge relation.
    pub relation: String,
}

/// Symbol-level graph of a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolGraph {
    /// Graph level (always `"symbol"`).
    pub level: String,
    /// Symbols.
    pub nodes: Vec<SymNode>,
    /// Symbol references.
    pub edges: Vec<SymEdge>,
    /// Workspace root path.
    pub root: String,
    /// Number of parsed source files.
    pub file_count: usize,
    /// Number of symbols.
    pub symbol_count: usize,
    /// Number of edges.
    pub edge_count: usize,
    /// Build time in epoch milliseconds.
    pub updated_at: u64,
}

/// A top-level declaration; `refs` are the referenced identifier names, de-duplicated, in first-seen order.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Decl {
    /// Declared name.
    pub name: String,
    /// Declaration kind.
    pub kind: String,
    /// Referenced identifier names.
    pub refs: Vec<String>,
}

/// Source of an imported binding.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Import {
    /// Module specifier.
    pub module: String,
    /// Exported name imported from the module.
    pub imported: String,
}

/// `imports`: local binding name -> source.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ParsedFile {
    /// Top-level declarations.
    pub decls: Vec<Decl>,
    /// Local binding name to its import source.
    pub imports: HashMap<String, Import>,
}

/// Caller-supplied parser: (rel path, content) to a parsed file, `None` if unparseable.
pub type Parser<'a> = &'a dyn Fn(&str, &str) -> Option<ParsedFile>;

fn symbol_path(root: &Path) -> std::path::PathBuf {
    root.join(".omp").join("codegraph-symbol.json")
}

/// Build the symbol graph of `root`; `None` parser yields an empty graph.
pub fn build_symbol_graph(root: &Path, parser: Option<Parser<'_>>, now_ms: u64) -> SymbolGraph {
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

/// Build + persist to `<root>/.omp/codegraph-symbol.json` (best effort).
pub fn ingest_symbol_graph(root: &Path, parser: Option<Parser<'_>>, now_ms: u64) -> SymbolGraph {
    let g = build_symbol_graph(root, parser, now_ms);
    let _ = fs::create_dir_all(root.join(".omp")).and_then(|()| {
        fs::write(
            symbol_path(root),
            serde_json::to_string(&g).unwrap_or_default(),
        )
    });
    g
}

/// Read the persisted symbol graph, `None` if missing or invalid.
pub fn load_symbol_graph(root: &Path) -> Option<SymbolGraph> {
    serde_json::from_slice(&fs::read(symbol_path(root)).ok()?).ok()
}
