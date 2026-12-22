// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/workspace_setup.test.ts plus characterization tests (real temp dirs).
#![expect(
    missing_docs,
    clippy::assert_is_empty,
    clippy::fn_params_excessive_bools,
    reason = "test file: lints not enforced on tests"
)]
mod common;

use common::Tmp;
use lucid_workspace::workspace_setup::*;

const ALL_FILES: [&str; 6] = [
    "AGENTS.md",
    ".agents/README.md",
    ".agents/CONTEXT.md",
    ".agents/PROGRESS.md",
    ".agents/DECISIONS.md",
    ".agents/skills/SOURCES.md",
];
const TODAY: &str = "2026-12-21";

fn opts(purpose: WorkspacePurpose, scan: bool) -> ScaffoldOpts {
    ScaffoldOpts { purpose, scan }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn expected() -> Vec<String> {
    sorted(ALL_FILES.map(String::from).to_vec())
}

#[test]
fn ts_workspace_setup_empty_dir_is_empty_no_code_junk_names_ignored() {
    let d = Tmp::new("ws");
    d.write("Thumbs.db", "junk");
    let p = profile_workspace(d.path());
    assert!(p.is_empty);
    assert!(!p.has_code);
    assert_eq!(p.file_count, 0);
    assert!(p.stack.is_empty());
}

#[test]
fn ts_workspace_setup_package_json_with_react_dep_scripts_has_code_stack_has_node_and_react() {
    let d = Tmp::new("ws");
    d.write(
        "package.json",
        r#"{"dependencies":{"react":"^18.0.0"},"scripts":{"dev":"vite","build":"vite build"}}"#,
    );
    let p = profile_workspace(d.path());
    assert!(!p.is_empty);
    assert!(p.has_code);
    assert!(p.stack.contains(&"node".to_string()));
    assert!(p.stack.contains(&"react".to_string()));
}

#[test]
fn ts_workspace_setup_root_agents_md_marks_has_agents_framework() {
    let d = Tmp::new("ws");
    d.write("AGENTS.md", "# AGENTS.md\n");
    assert!(profile_workspace(d.path()).has_agents_framework);
}

#[test]
fn ts_workspace_setup_no_manifest_but_src_with_a_code_file_has_code_without_stack() {
    let d = Tmp::new("ws");
    d.write("src/main.py", "print('hi')\n");
    let p = profile_workspace(d.path());
    assert!(p.has_code);
    assert!(p.stack.is_empty());
}

#[test]
fn ts_workspace_setup_creates_all_6_files_a_second_run_skips_all_6_and_creates_0() {
    let d = Tmp::new("ws");
    let first = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::App, false), TODAY);
    assert!(first.ok);
    assert_eq!(sorted(first.created), expected());
    assert!(first.skipped.is_empty());
    let second = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::App, false), TODAY);
    assert!(second.ok);
    assert!(second.created.is_empty());
    assert_eq!(sorted(second.skipped), expected());
}

#[test]
fn ts_workspace_setup_scan_true_embeds_the_detected_stack_and_an_npm_run_command_in_agents_md() {
    let d = Tmp::new("ws");
    d.write(
        "package.json",
        r#"{"dependencies":{"react":"1.0.0"},"scripts":{"build":"tsc"}}"#,
    );
    let r = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::App, true), TODAY);
    assert!(r.ok);
    let md = d.read("AGENTS.md");
    assert!(md.contains("## Detected stack"));
    assert!(md.contains("- node"));
    assert!(md.contains("- react"));
    assert!(md.contains("npm run build"));
}

#[test]
fn ts_workspace_setup_no_generated_file_contains_an_em_dash_u_2014() {
    let d = Tmp::new("ws");
    scaffold_agents_framework(d.path(), opts(WorkspacePurpose::Analysis, false), TODAY);
    for rel in ALL_FILES {
        assert!(!d.read(rel).contains('\u{2014}'), "{rel}");
    }
}

#[test]
fn ts_workspace_setup_purpose_docs_changes_the_agents_md_intro() {
    let (a, b) = (Tmp::new("ws"), Tmp::new("ws"));
    scaffold_agents_framework(a.path(), opts(WorkspacePurpose::App, false), TODAY);
    scaffold_agents_framework(b.path(), opts(WorkspacePurpose::Docs, false), TODAY);
    let (app, docs) = (a.read("AGENTS.md"), b.read("AGENTS.md"));
    assert!(docs.contains("analyzes and organizes documents"));
    assert_ne!(docs, app);
    assert!(app.contains("builds an application"));
}

// ---- characterization ----

#[test]
fn char_workspace_setup_profile_of_missing_dir_reports_empty() {
    let d = Tmp::new("ws");
    let missing = d.path().join("nope");
    let p = profile_workspace(&missing);
    assert_eq!(
        (
            p.is_git,
            p.is_empty,
            p.has_agents_framework,
            p.has_code,
            p.file_count
        ),
        (false, true, false, false, 0)
    );
    assert_eq!(p.path, missing.to_string_lossy());
}

#[test]
fn char_workspace_setup_stack_order_is_fixed() {
    let d = Tmp::new("ws");
    for f in [
        "composer.json",
        "Gemfile",
        "x.sln",
        "pom.xml",
        "go.mod",
        "Cargo.toml",
        "setup.py",
    ] {
        d.write(f, "");
    }
    d.write(
        "package.json",
        r#"{"devDependencies":{"vue":"1","express":"1"},"dependencies":{"react":"1"}}"#,
    );
    let p = profile_workspace(d.path());
    assert_eq!(
        p.stack,
        [
            "node", "react", "vue", "express", "python", "rust", "go", "jvm", "dotnet", "ruby",
            "php"
        ]
    );
    assert_eq!(p.file_count, 8);
}

#[test]
fn char_workspace_setup_malformed_or_odd_package_json_gives_node_only() {
    for body in [
        "{not json",
        "null",
        "[1]",
        r#"{"dependencies":[1],"scripts":"x"}"#,
        "",
    ] {
        let d = Tmp::new("ws");
        d.write("package.json", body);
        assert_eq!(profile_workspace(d.path()).stack, ["node"], "{body:?}");
    }
}

#[test]
fn char_workspace_setup_git_agents_dir_and_junk() {
    let d = Tmp::new("ws");
    d.mkdir(".git");
    d.mkdir(".agents");
    d.write(".DS_Store", "");
    d.write("desktop.ini", "");
    let p = profile_workspace(d.path());
    assert!(p.is_git && p.has_agents_framework && !p.is_empty);
    assert_eq!(p.file_count, 2);
    // AGENTS.md as a directory, and .agents as a plain file, do not count
    let e = Tmp::new("ws");
    e.mkdir("AGENTS.md");
    e.write(".agents", "x");
    assert!(!profile_workspace(e.path()).has_agents_framework);
}

#[test]
fn char_workspace_setup_src_peek_rules() {
    // code extension is case-insensitive, only files, only src/lib/app, one level
    for (rel, code) in [
        ("src/a.TS", true),
        ("lib/a.rs", true),
        ("app/a.c", true),
        ("src/a.txt", false),
        ("src/deep/a.ts", false),
        ("other/a.ts", false),
        ("src/noext", false),
    ] {
        let d = Tmp::new("ws");
        d.write(rel, "");
        assert_eq!(profile_workspace(d.path()).has_code, code, "{rel}");
    }
    // a manifest makes hasCode true without peeking
    let d = Tmp::new("ws");
    d.write("go.mod", "");
    assert!(profile_workspace(d.path()).has_code);
}

#[test]
fn char_workspace_setup_scaffold_skips_existing_and_creates_the_rest() {
    let d = Tmp::new("ws");
    d.write("AGENTS.md", "mine");
    d.write(".agents/CONTEXT.md", "mine too");
    let r = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::Other, false), TODAY);
    assert!(r.ok && r.error.is_none());
    assert_eq!(r.skipped, ["AGENTS.md", ".agents/CONTEXT.md"]);
    assert_eq!(
        r.created,
        [
            ".agents/README.md",
            ".agents/PROGRESS.md",
            ".agents/DECISIONS.md",
            ".agents/skills/SOURCES.md"
        ]
    );
    assert_eq!(d.read("AGENTS.md"), "mine");
}

#[test]
fn char_workspace_setup_scaffold_dates_and_purpose_lines() {
    let d = Tmp::new("ws");
    scaffold_agents_framework(
        d.path(),
        opts(WorkspacePurpose::Analysis, false),
        "2001-02-03",
    );
    assert!(d.read(".agents/CONTEXT.md").starts_with(
        "# Context\n\nPurpose: research and data analysis. Initialized 2001-02-03.\n"
    ));
    assert_eq!(
        d.read(".agents/PROGRESS.md"),
        "# Progress\n\n- 2001-02-03: workspace initialized. Next: fill in the current focus in CONTEXT.md.\n"
    );
    assert!(
        d.read(".agents/DECISIONS.md")
            .contains("Date: 2001-02-03\nPurpose: research and data analysis\n")
    );
    assert!(
        d.read(".agents/skills/SOURCES.md")
            .ends_with("| skill | origin | trust | added |\n| --- | --- | --- | --- |\n")
    );
    assert!(
        d.read("AGENTS.md")
            .starts_with("# AGENTS.md\n\nThis workspace is for research and data analysis.")
    );
}

#[test]
fn char_workspace_setup_scan_without_stack_or_scripts_adds_no_sections_and_scripts_are_listed_in_order()
 {
    let d = Tmp::new("ws");
    let r = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::App, true), TODAY);
    assert!(r.ok);
    let md = d.read("AGENTS.md");
    assert!(!md.contains("## Detected stack") && !md.contains("## Commands"));
    assert!(md.ends_with("inherits the project's record instead of starting cold.\n"));
    let e = Tmp::new("ws");
    e.write("package.json", r#"{"scripts":{"zeta":"1","alpha":"2"}}"#);
    scaffold_agents_framework(e.path(), opts(WorkspacePurpose::App, true), TODAY);
    let md = e.read("AGENTS.md");
    assert!(
        md.ends_with(
            "\n## Detected stack\n\n- node\n\n## Commands\n\n- `npm run zeta`\n- `npm run alpha`\n"
        ),
        "{md}"
    );
}

#[test]
fn char_workspace_setup_scaffold_fails_when_agents_path_is_a_file() {
    let d = Tmp::new("ws");
    d.write(".agents", "a file, not a dir");
    let r = scaffold_agents_framework(d.path(), opts(WorkspacePurpose::App, false), TODAY);
    assert!(!r.ok);
    assert!(r.error.is_some());
    assert!(r.created.is_empty() && r.skipped.is_empty());
}
