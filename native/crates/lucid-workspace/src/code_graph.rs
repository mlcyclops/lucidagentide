// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/code_graph.ts.
// Deviations from TS: clocks are injected (now_ms); directory entries are visited sorted by name.

use crate::js::{WS_CLASS, posix_dirname, posix_join, posix_normalize};
use lucid_base::atomic_file::write_atomic;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

/// One source file in the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeNode {
    /// Workspace-relative POSIX path.
    pub id: String,
    /// File base name.
    pub name: String,
    /// First path segment, or `"root"` for top-level files.
    pub kind: String,
    /// Trust label (always `"trusted"`).
    pub trust: String,
    /// Import degree (in + out edges).
    pub count: u32,
}

/// One internal import between two files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeEdge {
    /// Importing file id.
    pub from: String,
    /// Imported file id.
    pub to: String,
    /// Edge relation (always `"imports"`).
    pub relation: String,
}

/// File-level import graph of a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraph {
    /// Source files.
    pub nodes: Vec<CodeNode>,
    /// Internal imports.
    pub edges: Vec<CodeEdge>,
    /// Workspace root path.
    pub root: String,
    /// Number of nodes.
    pub file_count: usize,
    /// Number of edges.
    pub edge_count: usize,
    /// Build time in epoch milliseconds.
    pub updated_at: u64,
}

/// Summary of the persisted graph.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphStatus {
    /// Whether a persisted graph was found.
    pub ingested: bool,
    /// Persisted file count (0 when absent).
    pub file_count: usize,
    /// Persisted edge count (0 when absent).
    pub edge_count: usize,
    /// Persisted build time (0 when absent).
    pub updated_at: u64,
}

fn graph_path(root: &Path) -> std::path::PathBuf {
    root.join(".omp").join("codegraph.json")
}

const MAX_FILES: usize = 3000; // safety ceiling for a very large tree

#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static SKIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|/)(node_modules|\.git|\.claude|worktrees|dist|build|release|vendor|\.omp|\.venv|__pycache__|coverage|\.next|out|\.turbo|\.cache)(/|$)").unwrap()
});

fn is_src(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| matches!(e, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs"))
}

// JS `\s` and an ASCII-only `\b`, as in the TS regexes.

#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static FROM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r#"(?-u:\b)from{WS_CLASS}+['"]([^'"]+)['"]"#)).unwrap());
#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static IMPORT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?-u:\b)import{WS_CLASS}*\({WS_CLASS}*['"]([^'"]+)['"]{WS_CLASS}*\)"#
    ))
    .unwrap()
});
#[expect(
    clippy::unwrap_used,
    reason = "constant regex literal, verified by tests"
)]
static REQUIRE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?-u:\b)require{WS_CLASS}*\({WS_CLASS}*['"]([^'"]+)['"]{WS_CLASS}*\)"#
    ))
    .unwrap()
});

fn norm(p: &str) -> String {
    p.replace('\\', "/")
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<(String, bool)> = rd
        .filter_map(Result::ok)
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.file_type().is_ok_and(|t| t.is_dir()),
            )
        })
        .collect();
    entries.sort();
    for (name, is_dir) in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if SKIP.is_match(&format!("/{}", norm(&rel))) {
            continue;
        }
        if is_dir {
            walk(&dir.join(&name), &rel, out);
        } else if is_src(&name) && fs::metadata(dir.join(&name)).is_ok_and(|m| m.is_file()) {
            // Only regular files, or links to them: reading a FIFO never ends.
            out.push(norm(&rel));
        }
    }
}

/// Import specifiers: `from "x"`, `import("x")`, `require("x")`, in that order.
fn specs_of(content: &str) -> Vec<String> {
    [&*FROM_RE, &*IMPORT_RE, &*REQUIRE_RE]
        .iter()
        .flat_map(|re| {
            re.captures_iter(content)
                .map(|c| c[1].to_string())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Relative ('/'-separated) source paths under root, skipping vendored trees; at most 3000.
pub fn list_source_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out
}

/// Resolve a RELATIVE specifier against the file set (external packages -> None).
pub fn resolve_import<S: std::hash::BuildHasher>(
    spec: &str,
    from_rel: &str,
    files: &HashSet<String, S>,
) -> Option<String> {
    if !spec.starts_with('.') {
        return None; // external package: not part of the internal graph
    }
    let base = norm(&posix_normalize(&posix_join(&[
        &posix_dirname(from_rel),
        spec,
    ])));
    let exts = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"]
        .iter()
        .map(|x| format!("{base}{x}"));
    let idx = ["/index.ts", "/index.tsx", "/index.js"]
        .iter()
        .map(|x| format!("{base}{x}"));
    std::iter::once(base.clone())
        .chain(exts)
        .chain(idx)
        .find(|c| files.contains(c))
}

/// Scan `root` and build the file import graph, stamped with `now_ms`.
pub fn build_code_graph(root: &Path, now_ms: u64) -> CodeGraph {
    let rels = list_source_files(root);
    let files: HashSet<String> = rels.iter().cloned().collect();
    let mut edges = Vec::new();
    let mut deg: HashMap<String, u32> = HashMap::new();
    let mut seen = HashSet::new();
    for rel in &rels {
        let Ok(bytes) = fs::read(root.join(rel)) else {
            continue;
        };
        let content = String::from_utf8_lossy(&bytes);
        for spec in specs_of(&content) {
            let Some(to) = resolve_import(&spec, rel, &files) else {
                continue;
            };
            if to == *rel {
                continue;
            }
            // A NUL between the names, so two edges never make one key.
            if !seen.insert(format!("{rel}\0{to}")) {
                continue;
            }
            *deg.entry(rel.clone()).or_insert(0) += 1;
            *deg.entry(to.clone()).or_insert(0) += 1;
            edges.push(CodeEdge {
                from: rel.clone(),
                to,
                relation: "imports".into(),
            });
        }
    }
    let nodes: Vec<CodeNode> = rels
        .iter()
        .map(|rel| CodeNode {
            id: rel.clone(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            kind: match rel.find('/') {
                Some(i) if i > 0 => rel[..i].to_string(),
                _ => "root".into(),
            },
            trust: "trusted".into(),
            count: deg.get(rel).copied().unwrap_or(0),
        })
        .collect();
    CodeGraph {
        file_count: nodes.len(),
        edge_count: edges.len(),
        nodes,
        edges,
        root: root.to_string_lossy().into_owned(),
        updated_at: now_ms,
    }
}

/// Build + persist to `<root>/.omp/codegraph.json` (best effort).
pub fn ingest_code_graph(root: &Path, now_ms: u64) -> CodeGraph {
    let g = build_code_graph(root, now_ms);
    let _ = fs::create_dir_all(root.join(".omp")).and_then(|()| {
        let text = serde_json::to_string(&g).unwrap_or_default();
        write_atomic(&graph_path(root), text.as_bytes())
    });
    g
}

/// Read the persisted graph, `None` if missing or invalid.
pub fn load_code_graph(root: &Path) -> Option<CodeGraph> {
    serde_json::from_slice(&fs::read(graph_path(root)).ok()?).ok()
}

/// Status of the persisted graph.
pub fn code_graph_status(root: &Path) -> CodeGraphStatus {
    match load_code_graph(root) {
        Some(g) => CodeGraphStatus {
            ingested: true,
            file_count: g.file_count,
            edge_count: g.edge_count,
            updated_at: g.updated_at,
        },
        None => CodeGraphStatus {
            ingested: false,
            file_count: 0,
            edge_count: 0,
            updated_at: 0,
        },
    }
}
