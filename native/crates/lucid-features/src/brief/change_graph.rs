// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two annexes of a technical brief (port of `harness/brief/change_graph.ts` without its SVG drawings): the
//! changed files grouped into the architecture's layers with the edges between them, and the data stores whose files
//! changed, each as a table and as Mermaid. The caller runs git and passes its output in.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::sync::LazyLock;

use lucid_session::util::js_trim;
use regex::Regex;

use super::{WS, pattern};

/// What git says happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the four letters TS reads")]
pub enum FileStatus {
    /// `A`
    Added,
    /// `M`, and a file `--name-status` does not name.
    Modified,
    /// `D`
    Deleted,
    /// `R`
    Renamed,
}

/// One file's change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct FileChange {
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
    /// What happened.
    pub status: FileStatus,
}

/// The files of `git diff --numstat` and `--name-status`, each path once, in the order git named them. A binary file
/// has no line counts and is left out unless it was deleted.
pub fn parse_git_changes(numstat: &str, name_status: &str) -> Vec<(String, FileChange)> {
    static NUMSTAT: LazyLock<Regex> =
        LazyLock::new(|| pattern("^([0-9]+|-)\t([0-9]+|-)\t([^\n\r\u{2028}\u{2029}]+)$"));
    static STATUS: LazyLock<Regex> =
        LazyLock::new(|| pattern("^([AMDR])[0-9]*\t([^\n\r\u{2028}\u{2029}]+)$"));
    static RENAMED: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!("[^\n\r\u{2028}\u{2029}]*=>{WS}*")));
    let count = |s: &str| {
        if s == "-" {
            0
        } else {
            s.parse().unwrap_or(u64::MAX)
        }
    };
    let mut files: Vec<(String, FileChange)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for line in numstat.split('\n') {
        let Some(m) = NUMSTAT.captures(js_trim(line)) else {
            continue;
        };
        if &m[1] == "-" && &m[2] == "-" {
            continue;
        }
        // A rename counts as its new path.
        let path = if m[3].contains("=>") {
            RENAMED.replace(&m[3], "").replace(['{', '}'], "")
        } else {
            m[3].to_owned()
        };
        let change = FileChange {
            added: count(&m[1]),
            removed: count(&m[2]),
            status: FileStatus::Modified,
        };
        match at.entry(path) {
            Entry::Occupied(seen) => files[*seen.get()].1 = change,
            Entry::Vacant(new) => {
                files.push((new.key().clone(), change));
                new.insert(files.len() - 1);
            }
        }
    }
    for line in name_status.split('\n') {
        let Some(m) = STATUS.captures(js_trim(line)) else {
            continue;
        };
        let status = match &m[1] {
            "A" => FileStatus::Added,
            "D" => FileStatus::Deleted,
            "R" => FileStatus::Renamed,
            _ => FileStatus::Modified,
        };
        let path = m[2].rsplit('\t').next().unwrap_or_default();
        if let Some(&i) = at.get(path) {
            files[i].1.status = status;
        } else if status == FileStatus::Deleted {
            at.insert(path.to_owned(), files.len());
            let gone = FileChange {
                added: 0,
                removed: 0,
                status,
            };
            files.push((path.to_owned(), gone));
        }
    }
    files
}

/// Which way a layer's lines went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three TS directions")]
pub enum NetStatus {
    /// It has new files and did not shrink.
    Added,
    /// It has deleted files and shrank.
    Removed,
    /// Anything else.
    Changed,
}

impl fmt::Display for NetStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Changed => "changed",
        })
    }
}

/// One layer's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ModuleChange {
    /// Its node in the graph.
    pub id: &'static str,
    /// Its name.
    pub label: &'static str,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
    /// Files changed.
    pub files: usize,
    /// The net direction.
    pub status: NetStatus,
}

/// A dependency between two changed layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct GraphEdge {
    /// Who imports.
    pub from: &'static str,
    /// What is imported.
    pub to: &'static str,
}

/// The changed layers and their dependencies over a range.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ChangeGraph {
    /// Most changed lines first.
    pub modules: Vec<ModuleChange>,
    /// Between those.
    pub edges: Vec<GraphEdge>,
    /// The range, as the annex names it.
    pub range: String,
    /// Lines added.
    pub total_added: u64,
    /// Lines removed.
    pub total_removed: u64,
    /// Files changed.
    pub total_files: usize,
}

/// Path prefix, node and name of each layer; a prefix comes before a shorter one that holds it.
const LAYERS: [(&str, &str, &str); 6] = [
    ("desktop/renderer/", "renderer", "Renderer (UI)"),
    ("desktop/", "desktop", "Desktop / Electron"),
    ("harness/", "harness", "Harness"),
    ("scanner-sidecar/", "scanner", "Scanner sidecar"),
    ("tools/", "tools", "Tools / data"),
    ("extensions/", "extensions", "IDE extensions"),
];

/// Who imports whom; an edge is drawn when both ends changed.
const LAYER_EDGES: [(&str, &str); 8] = [
    ("renderer", "desktop"),
    ("desktop", "harness"),
    ("desktop", "tools"),
    ("desktop", "core"),
    ("harness", "scanner"),
    ("harness", "core"),
    ("extensions", "desktop"),
    ("tools", "core"),
];

/// Builds the change-annotated layer graph from git's output over `range`.
pub fn build_change_graph(numstat: &str, name_status: &str, range: &str) -> ChangeGraph {
    // Per layer, in the order first met: the sums, and whether a file was added or deleted.
    let mut layers: Vec<(ModuleChange, bool, bool)> = Vec::new();
    for (path, f) in parse_git_changes(numstat, name_status) {
        let (id, label) = LAYERS
            .iter()
            .find(|(prefix, ..)| path.starts_with(prefix))
            .map_or(("core", "Core / root"), |&(_, id, label)| (id, label));
        let i = layers
            .iter()
            .position(|(m, ..)| m.id == id)
            .unwrap_or_else(|| {
                let empty = ModuleChange {
                    id,
                    label,
                    added: 0,
                    removed: 0,
                    files: 0,
                    status: NetStatus::Changed,
                };
                layers.push((empty, false, false));
                layers.len() - 1
            });
        let (m, any_added, any_deleted) = &mut layers[i];
        m.added = m.added.saturating_add(f.added);
        m.removed = m.removed.saturating_add(f.removed);
        m.files += 1;
        *any_added |= f.status == FileStatus::Added;
        *any_deleted |= f.status == FileStatus::Deleted;
    }
    let mut modules: Vec<ModuleChange> = layers
        .into_iter()
        .map(|(mut m, any_added, any_deleted)| {
            if any_added && m.added >= m.removed {
                m.status = NetStatus::Added;
            } else if any_deleted && m.removed > m.added {
                m.status = NetStatus::Removed;
            }
            m
        })
        .collect();
    modules.sort_by_key(|m| Reverse(m.added.saturating_add(m.removed)));
    let present = |id| modules.iter().any(|m| m.id == id);
    let edges = LAYER_EDGES
        .iter()
        .filter(|&&(from, to)| present(from) && present(to))
        .map(|&(from, to)| GraphEdge { from, to })
        .collect();
    let (total_added, total_removed) = modules.iter().fold((0_u64, 0_u64), |(a, r), m| {
        (a.saturating_add(m.added), r.saturating_add(m.removed))
    });
    ChangeGraph {
        total_files: modules.iter().map(|m| m.files).sum(),
        modules,
        edges,
        range: range.to_owned(),
        total_added,
        total_removed,
    }
}

/// The graph as a Mermaid `flowchart`, coloured by net direction. Its first line marks it for the page, which draws it.
pub fn change_graph_mermaid(g: &ChangeGraph) -> String {
    let mut out = vec![
        "%% lucid:changegraph".to_owned(),
        "flowchart TD".to_owned(),
        "  classDef added fill:#0e2a17,stroke:#46d27e,color:#cfeeda,stroke-width:2px;".to_owned(),
        "  classDef removed fill:#2a1315,stroke:#e05a5a,color:#f3c9c9,stroke-width:2px;".to_owned(),
        "  classDef changed fill:#12203a,stroke:#5e8df2,color:#cfe0ff,stroke-width:2px;".to_owned(),
    ];
    out.extend(g.modules.iter().map(|m| {
        format!(
            "  {}[\"{} +{}/-{} ({}f)\"]:::{}",
            m.id, m.label, m.added, m.removed, m.files, m.status
        )
    }));
    out.extend(g.edges.iter().map(|e| format!("  {} --> {}", e.from, e.to)));
    out.join("\n")
}

/// The changed files that back one data store.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct StoreChange {
    /// The store.
    pub store: &'static str,
    /// Its changed files.
    pub files: Vec<(String, FileChange)>,
    /// Lines added.
    pub added: u64,
    /// Lines removed.
    pub removed: u64,
}

/// Each store and the parts of a lowercase path that name a file of its schema.
const STORES: [(&str, &[&str]); 6] = [
    (
        "DuckDB (obs / agent / usage)",
        &["migration", "schema", "_data.ts", "duckdb", "contracts.ts"],
    ),
    (
        "Personalization KG (encrypted)",
        &["personal.ts", "personal/store.ts", "kg_"],
    ),
    ("Settings store", &["settings_store.ts"]),
    (
        "Credential vault / whitelist",
        &["cred_vault.ts", "network_whitelist.ts", "auth_vault.ts"],
    ),
    ("Chat sessions", &["sessions.ts", "session_"]),
    (
        "Report store",
        &["report_store.ts", "goal_memory.ts", "loop_report.ts"],
    ),
];

/// The data stores a changed file touches, most changed lines first.
pub fn build_schema_changes(numstat: &str, name_status: &str) -> Vec<StoreChange> {
    let mut out: Vec<StoreChange> = Vec::new();
    for (path, f) in parse_git_changes(numstat, name_status) {
        let lower = path.to_ascii_lowercase();
        for (store, parts) in STORES {
            if !parts.iter().any(|p| lower.contains(p)) {
                continue;
            }
            let i = out
                .iter()
                .position(|c| c.store == store)
                .unwrap_or_else(|| {
                    out.push(StoreChange {
                        store,
                        files: Vec::new(),
                        added: 0,
                        removed: 0,
                    });
                    out.len() - 1
                });
            let change = &mut out[i];
            change.added = change.added.saturating_add(f.added);
            change.removed = change.removed.saturating_add(f.removed);
            change.files.push((path.clone(), f));
        }
    }
    out.sort_by_key(|c| Reverse(c.added.saturating_add(c.removed)));
    out
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Each changed schema file and the store it backs, as a Mermaid graph; empty for no changes.
pub fn schema_mermaid(changes: &[StoreChange]) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let mut out = vec![
        "%% lucid:schema".to_owned(),
        "flowchart LR".to_owned(),
        "  classDef store fill:#1a1030,stroke:#9350d6,color:#e6d6ff,stroke-width:2px;".to_owned(),
        "  classDef grew fill:#0e2a17,stroke:#46d27e,color:#cfeeda;".to_owned(),
        "  classDef shrank fill:#2a1315,stroke:#e05a5a,color:#f3c9c9;".to_owned(),
    ];
    // Stores and files are numbered in one sequence.
    let mut n = 0_usize;
    for c in changes {
        let store = n;
        n += 1;
        out.push(format!("  s{store}[(\"{}\")]:::store", c.store));
        for (path, f) in &c.files {
            let class = if f.added >= f.removed {
                "grew"
            } else {
                "shrank"
            };
            out.push(format!(
                "  f{n}[\"{} +{}/-{}\"]:::{class}",
                base_name(path),
                f.added,
                f.removed
            ));
            out.push(format!("  f{n} --> s{store}"));
            n += 1;
        }
    }
    out.join("\n")
}

/// Annex A (the layer graph) and Annex B (the schema map) as markdown. With `not_read`, both say only why.
pub fn render_annexes(g: &ChangeGraph, schema: &[StoreChange], not_read: Option<&str>) -> String {
    const GRAPH: &str = "## Annex A - Application dependency graph";
    const SCHEMA: &str = "## Annex B - Data schema changes";
    if let Some(why) = not_read.filter(|w| !w.is_empty()) {
        return format!("{GRAPH}\n\n_{why}_\n\n{SCHEMA}\n\n_{why}_\n");
    }
    let mut out = vec![
        GRAPH.to_owned(),
        String::new(),
        format!(
            "_Change-annotated module graph over {}. Green = net lines added, red = net removed. Total **+{} / -{}** across **{}** files. The Mermaid below is copyable (importable into draw.io)._",
            g.range, g.total_added, g.total_removed, g.total_files
        ),
        String::new(),
    ];
    if g.modules.is_empty() {
        out.push("_No code changes detected in the selected range._".to_owned());
        out.push(String::new());
    } else {
        out.push("| Module | Added | Removed | Files | Change |".to_owned());
        out.push("|---|--:|--:|--:|---|".to_owned());
        out.extend(g.modules.iter().map(|m| {
            format!(
                "| {} | +{} | -{} | {} | {} |",
                m.label, m.added, m.removed, m.files, m.status
            )
        }));
        push_mermaid(&mut out, change_graph_mermaid(g));
    }
    out.push(SCHEMA.to_owned());
    out.push(String::new());
    if schema.is_empty() {
        out.push("_No data-schema / migration files changed in the selected range._".to_owned());
        out.push(String::new());
    } else {
        out.push("_Files touching a data store's schema (frozen-schema contract - review before release). Green = grew, red = shrank._".to_owned());
        out.push(String::new());
        out.push("| Data store | Files | Added | Removed |".to_owned());
        out.push("|---|---|--:|--:|".to_owned());
        out.extend(schema.iter().map(|c| {
            let files: Vec<&str> = c.files.iter().map(|(p, _)| base_name(p)).collect();
            format!(
                "| {} | {} | +{} | -{} |",
                c.store,
                files.join(", "),
                c.added,
                c.removed
            )
        }));
        push_mermaid(&mut out, schema_mermaid(schema));
    }
    out.join("\n")
}

fn push_mermaid(out: &mut Vec<String>, code: String) {
    out.extend([
        String::new(),
        "```mermaid".to_owned(),
        code,
        "```".to_owned(),
        String::new(),
    ]);
}
