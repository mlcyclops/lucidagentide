// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of the PURE part of desktop/symbol_graph.ts.
// Not ported: loadTs and the TypeScript-compiler AST walk (parseFile/refsOf). The caller supplies a parser
// (rel path, content) -> ParsedFile; None parser = "compiler unavailable" (empty graph); a None result = unparseable file.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

pub fn build_symbol_graph(root: &Path, parser: Option<Parser>, now_ms: u64) -> SymbolGraph {
    unimplemented!()
}

/// Build + persist to <root>/.omp/codegraph-symbol.json (best effort).
pub fn ingest_symbol_graph(root: &Path, parser: Option<Parser>, now_ms: u64) -> SymbolGraph {
    unimplemented!()
}

pub fn load_symbol_graph(root: &Path) -> Option<SymbolGraph> {
    unimplemented!()
}
