// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of desktop/code_graph.ts.
// Deviations from TS: clocks are injected (now_ms); directory entries are visited sorted by name.
#![allow(unused_variables)]

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeNode {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub trust: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraph {
    pub nodes: Vec<CodeNode>,
    pub edges: Vec<CodeEdge>,
    pub root: String,
    pub file_count: usize,
    pub edge_count: usize,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphStatus {
    pub ingested: bool,
    pub file_count: usize,
    pub edge_count: usize,
    pub updated_at: u64,
}

/// Relative ('/'-separated) source paths under root, skipping vendored trees; at most 3000.
pub fn list_source_files(root: &Path) -> Vec<String> {
    unimplemented!()
}

/// Resolve a RELATIVE specifier against the file set (external packages -> None).
pub fn resolve_import(spec: &str, from_rel: &str, files: &HashSet<String>) -> Option<String> {
    unimplemented!()
}

pub fn build_code_graph(root: &Path, now_ms: u64) -> CodeGraph {
    unimplemented!()
}

/// Build + persist to <root>/.omp/codegraph.json (best effort).
pub fn ingest_code_graph(root: &Path, now_ms: u64) -> CodeGraph {
    unimplemented!()
}

pub fn load_code_graph(root: &Path) -> Option<CodeGraph> {
    unimplemented!()
}

pub fn code_graph_status(root: &Path) -> CodeGraphStatus {
    unimplemented!()
}
