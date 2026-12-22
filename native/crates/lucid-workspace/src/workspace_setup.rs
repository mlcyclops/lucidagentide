// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/workspace_setup.ts: workspace profiling and `.agents` framework scaffolding.
//!
//! Deviation from TS: the scaffold date is injected (today, "YYYY-MM-DD") instead of read from the clock.

use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

/// What the user says the workspace is for; picks the scaffold's wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WorkspacePurpose {
    /// An application or library codebase.
    App,
    /// A documentation or writing project.
    Docs,
    /// A data analysis project.
    Analysis,
    /// Anything else.
    Other,
}

/// What a scan of the workspace folder found.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS profile JSON shape field for field"
)]
pub struct WorkspaceProfile {
    /// The scanned folder path.
    pub path: String,
    /// Whether the folder has a `.git` entry.
    pub is_git: bool,
    /// Whether the folder has no meaningful entries.
    pub is_empty: bool,
    /// Whether a `.agents` framework already exists.
    pub has_agents_framework: bool,
    /// Whether any source code files were found.
    pub has_code: bool,
    /// Detected stack labels, in detection order.
    pub stack: Vec<String>,
    /// Number of meaningful top-level files.
    pub file_count: usize,
}

/// Outcome of scaffolding the `.agents` framework.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentsInitResult {
    /// True when no write failed.
    pub ok: bool,
    /// Workspace-relative paths written.
    pub created: Vec<String>,
    /// Workspace-relative paths left alone because they already existed.
    pub skipped: Vec<String>,
    /// The first write failure, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Options for `scaffold_agents_framework`.
#[derive(Debug, Clone, Copy)]
pub struct ScaffoldOpts {
    /// The workspace purpose shaping the generated text.
    pub purpose: WorkspacePurpose,
    /// Whether to scan the folder for stack and commands.
    pub scan: bool,
}

const JUNK: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];
const CODE_EXT: [&str; 14] = [
    ".ts", ".tsx", ".js", ".jsx", ".py", ".rs", ".go", ".java", ".cs", ".rb", ".php", ".c", ".cpp",
    ".h",
];
const NODE_FRAMEWORKS: [&str; 7] = [
    "react", "next", "vue", "svelte", "express", "electron", "fastify",
];

struct Entry {
    name: String,
    is_file: bool,
    is_dir: bool,
}

/// Directory entries sorted by name (TS uses OS order). Symlinks are neither file nor dir, as with a Dirent.
fn read_entries(path: &Path) -> Option<Vec<Entry>> {
    let mut v: Vec<Entry> = fs::read_dir(path)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| {
            let t = e.file_type().ok();
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_file: t.is_some_and(|t| t.is_file()),
                is_dir: t.is_some_and(|t| t.is_dir()),
            }
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    Some(v)
}

/// node:path extname (a leading dot is not an extension), lower-cased.
fn ext_lower(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

struct Pkg {
    deps: Map<String, Value>,
    scripts: Vec<String>, // keys in JS own-key order
}

/// `Object.keys` order: array-index keys ascending, then insertion order.
fn js_key_order(m: &Map<String, Value>) -> Vec<String> {
    let index = |k: &str| {
        k.parse::<u32>()
            .ok()
            .filter(|n| *n != u32::MAX && n.to_string() == k)
    };
    let mut ints: Vec<(u32, &String)> = m.keys().filter_map(|k| index(k).map(|n| (n, k))).collect();
    ints.sort();
    ints.into_iter()
        .map(|(_, k)| k.clone())
        .chain(m.keys().filter(|k| index(k).is_none()).cloned())
        .collect()
}

fn read_package_json(path: &Path) -> Option<Pkg> {
    let bytes = fs::read(path.join("package.json")).ok()?;
    let parsed: Value = serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()?;
    let rec = |v: Option<&Value>| match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let (deps, scripts) = match &parsed {
        Value::Object(o) => {
            let mut deps = rec(o.get("dependencies"));
            for (k, v) in rec(o.get("devDependencies")) {
                deps.insert(k, v);
            }
            (deps, rec(o.get("scripts")))
        }
        Value::Array(_) => (Map::new(), Map::new()),
        _ => return None,
    };
    Some(Pkg {
        deps,
        scripts: js_key_order(&scripts),
    })
}

/// Scans the top level of `path` for git, code, an `.agents` framework and the stack in use.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "TS parity: endsWith(\".csproj\") is case-sensitive"
)]
pub fn profile_workspace(path: &Path) -> WorkspaceProfile {
    let p = path.to_string_lossy().into_owned();
    let Some(entries) = read_entries(path) else {
        return WorkspaceProfile {
            path: p,
            is_git: false,
            is_empty: true,
            has_agents_framework: false,
            has_code: false,
            stack: vec![],
            file_count: 0,
        };
    };
    let meaningful: Vec<&Entry> = entries
        .iter()
        .filter(|e| !JUNK.contains(&e.name.as_str()))
        .collect();
    let names: HashSet<&str> = meaningful.iter().map(|e| e.name.as_str()).collect();
    let is_git = names.contains(".git");
    let has_agents_framework = meaningful
        .iter()
        .any(|e| (e.name == "AGENTS.md" && e.is_file) || (e.name == ".agents" && e.is_dir));

    let mut stack: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        if !stack.iter().any(|x| x == s) {
            stack.push(s.to_string());
        }
    };
    if names.contains("package.json") {
        add("node");
        if let Some(pkg) = read_package_json(path) {
            for fw in NODE_FRAMEWORKS {
                if pkg.deps.contains_key(fw) {
                    add(fw);
                }
            }
        }
    }
    if ["pyproject.toml", "requirements.txt", "setup.py"]
        .iter()
        .any(|n| names.contains(n))
    {
        add("python");
    }
    if names.contains("Cargo.toml") {
        add("rust");
    }
    if names.contains("go.mod") {
        add("go");
    }
    if ["pom.xml", "build.gradle", "build.gradle.kts"]
        .iter()
        .any(|n| names.contains(n))
    {
        add("jvm");
    }
    if meaningful
        .iter()
        .any(|e| e.is_file && (e.name.ends_with(".csproj") || e.name.ends_with(".sln")))
    {
        add("dotnet");
    }
    if names.contains("Gemfile") {
        add("ruby");
    }
    if names.contains("composer.json") {
        add("php");
    }

    let mut has_code = !stack.is_empty();
    if !has_code {
        // No manifest: peek ONE level into conventional source dirs (bounded to 200 entries each).
        for dir in ["src", "lib", "app"] {
            if !meaningful.iter().any(|e| e.name == dir && e.is_dir) {
                continue;
            }
            if let Some(inner) = read_entries(&path.join(dir))
                && inner
                    .iter()
                    .take(200)
                    .any(|e| e.is_file && CODE_EXT.contains(&ext_lower(&e.name).as_str()))
            {
                has_code = true;
                break;
            }
        }
    }
    WorkspaceProfile {
        path: p,
        is_git,
        is_empty: meaningful.is_empty(),
        has_agents_framework,
        has_code,
        stack,
        file_count: meaningful.len(),
    }
}

fn purpose_line(p: WorkspacePurpose) -> &'static str {
    match p {
        WorkspacePurpose::App => "build an application",
        WorkspacePurpose::Docs => "analyze and organize documents",
        WorkspacePurpose::Analysis => "research and data analysis",
        WorkspacePurpose::Other => "general work",
    }
}

fn intro(p: WorkspacePurpose) -> &'static str {
    match p {
        WorkspacePurpose::App => {
            "This workspace builds an application. The code is the primary artifact: keep it runnable, prefer small verifiable changes, and leave the build in a working state at the end of every session."
        }
        WorkspacePurpose::Docs => {
            "This workspace analyzes and organizes documents. Treat source documents as read-only inputs, keep derived notes and summaries clearly separated from them, and record where each conclusion came from."
        }
        WorkspacePurpose::Analysis => {
            "This workspace is for research and data analysis. Keep raw data immutable, make every transformation reproducible from the files in this folder, and write findings down as you go."
        }
        WorkspacePurpose::Other => {
            "This workspace is a general working folder. Keep its purpose and current state written down here so any agent or person can pick the work up cold."
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS opts.scan flag"
)]
fn agents_md(path: &Path, purpose: WorkspacePurpose, scan: bool) -> String {
    let mut md = format!(
        "# AGENTS.md\n\n{}\n\n## How agents work here\n\nAny agent working in this folder, LUCID or any other tool, follows the same loop:\n\n- Read `.agents/CONTEXT.md` before starting work.\n- When ending a session, append a short entry to `.agents/PROGRESS.md`: what shipped, what is next.\n- Record non-obvious choices in `.agents/DECISIONS.md`.\n- Save reusable skills, prompts, and procedures under `.agents/skills/`.\n\nThis keeps context portable: any agent on any machine, and any future developer, inherits the project's record instead of starting cold.\n",
        intro(purpose)
    );
    if scan {
        let p = profile_workspace(path);
        if !p.stack.is_empty() {
            let list: Vec<String> = p.stack.iter().map(|s| format!("- {s}")).collect();
            md.push_str("\n## Detected stack\n\n");
            md.push_str(&list.join("\n"));
            md.push('\n');
        }
        let scripts = read_package_json(path)
            .map(|p| p.scripts)
            .unwrap_or_default();
        if !scripts.is_empty() {
            let list: Vec<String> = scripts.iter().map(|s| format!("- `npm run {s}`")).collect();
            md.push_str("\n## Commands\n\n");
            md.push_str(&list.join("\n"));
            md.push('\n');
        }
    }
    md
}

fn readme_md() -> &'static str {
    "# The .agents framework\n\nThis folder is the project's portable memory for AI agents and for the people who work with them. Agents record what they know (CONTEXT.md), what they did (PROGRESS.md), why they chose what they chose (DECISIONS.md), and reusable procedures (skills/) as plain markdown files.\n\nBecause everything lives inside the workspace as text, the record travels with the project: across agents, across machines, and across time. A new agent or a new developer reads these files and starts with the project's accumulated context instead of starting cold.\n\nKeep entries short and current. A stale record is worse than a sparse one.\n"
}

fn context_md(purpose: WorkspacePurpose, date: &str) -> String {
    format!(
        "# Context\n\nPurpose: {}. Initialized {date}.\n\n## Current focus\n\nReplace this line with what is being worked on right now, and keep it current so the next agent starts oriented.\n",
        purpose_line(purpose)
    )
}

fn progress_md(date: &str) -> String {
    format!(
        "# Progress\n\n- {date}: workspace initialized. Next: fill in the current focus in CONTEXT.md.\n"
    )
}

fn decisions_md(purpose: WorkspacePurpose, date: &str) -> String {
    format!(
        "# Decisions\n\n## ADR-0001: workspace initialized with the .agents framework\n\nDate: {date}\nPurpose: {}\n\nThe .agents framework was set up so agents and developers share one portable record of context, progress, decisions, and skills inside the workspace itself.\n",
        purpose_line(purpose)
    )
}

fn sources_md() -> &'static str {
    "# Skill sources\n\nProvenance for every skill saved under .agents/skills/: where it came from and how much to trust it.\n\n| skill | origin | trust | added |\n| --- | --- | --- | --- |\n"
}

/// Never overwrites (`create_new`); existing files land in `skipped`. Result paths are workspace-relative, '/'-separated.
/// `today` MUST be the UTC date `YYYY-MM-DD` (TS: `new Date().toISOString().slice(0, 10)`).
/// A failed scaffold's `error` is Rust io text ("Permission denied (os error 13)"), not Node's "EACCES: ...".
pub fn scaffold_agents_framework(path: &Path, opts: ScaffoldOpts, today: &str) -> AgentsInitResult {
    let mut created = Vec::new();
    let mut skipped = Vec::new();
    if let Err(e) = fs::create_dir_all(path.join(".agents").join("skills")) {
        return AgentsInitResult {
            ok: false,
            created,
            skipped,
            error: Some(e.to_string()),
        };
    }
    let files: [(&str, String); 6] = [
        ("AGENTS.md", agents_md(path, opts.purpose, opts.scan)),
        (".agents/README.md", readme_md().to_string()),
        (".agents/CONTEXT.md", context_md(opts.purpose, today)),
        (".agents/PROGRESS.md", progress_md(today)),
        (".agents/DECISIONS.md", decisions_md(opts.purpose, today)),
        (".agents/skills/SOURCES.md", sources_md().to_string()),
    ];
    let mut error: Option<String> = None;
    for (rel, content) in files {
        let target = rel.split('/').fold(path.to_path_buf(), |p, s| p.join(s));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .and_then(|mut f| f.write_all(content.as_bytes()))
        {
            Ok(()) => created.push(rel.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                skipped.push(rel.to_string());
            }
            Err(e) => error = error.or(Some(format!("{rel}: {e}"))),
        }
    }
    AgentsInitResult {
        ok: error.is_none(),
        created,
        skipped,
        error,
    }
}
