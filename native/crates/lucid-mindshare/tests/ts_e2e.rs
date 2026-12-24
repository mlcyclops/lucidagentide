// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! End to end against the real TypeScript store code: two stores made by `harness/personal/store.ts` +
//! `protectors.ts` (through `tests/fixtures/ts_stores.ts`) converge through a temporary folder with the
//! `lucid-mindshare` binary (`init` on A, `join` on B, `sync` on both, `sync` on A again), then reopen with the
//! TypeScript code: both hold the union of the non-CUI facts, the shared fact once, the forgotten fact forgotten,
//! the CUI stores untouched, and store.ts can rewrite and reread what the Rust tool wrote.
//!
//! Gated: runs only with `LUCID_MINDSHARE_TS_E2E=1` (CI without Bun skips it). Bun is `$LUCID_MINDSHARE_BUN`, else
//! the one inside `/Applications/LucidAgentIDE.app`, else `bun` on PATH; the worktree needs its `node_modules`.
//! `LUCID_MINDSHARE_E2E_OUT=<new dir>` keeps the homes, the folder and `machines.html` there for inspection.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const PASS: &str = "correct horse battery staple";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

fn bun() -> PathBuf {
    if let Some(path) = std::env::var_os("LUCID_MINDSHARE_BUN") {
        return PathBuf::from(path);
    }
    let bundled = Path::new("/Applications/LucidAgentIDE.app/Contents/Resources/runtimes/bun");
    if bundled.exists() {
        bundled.to_path_buf()
    } else {
        PathBuf::from("bun")
    }
}

fn text(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

/// Runs the fixture script with the real TypeScript store code.
fn fixture(args: &[&str]) -> String {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts_stores.ts");
    let out = Command::new(bun())
        .arg(script)
        .args(args)
        .current_dir(repo_root())
        .env_remove("LUCID_FIPS_REQUIRED")
        .env_remove("LUCID_MANAGED_CONFIG")
        .env_remove("LUCID_PERSONAL_DIR")
        .output()
        .expect("bun runs");
    assert!(
        out.status.success(),
        "bun {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 output")
}

/// Runs the binary against one home. `sync` gets `--force` because the owner's own LUCID app may be running
/// while the test runs; it holds the real store, never these temporary ones.
fn mindshare(home: &Path, code: Option<&str>, args: &[&str]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lucid-mindshare"));
    command
        .args(args)
        .env("LUCID_MINDSHARE_HOME", home)
        .env("LUCID_KG_PASSPHRASE", PASS)
        .env_remove("LUCID_MINDSHARE_CODE")
        .env_remove("LUCID_FIPS_REQUIRED")
        .env_remove("LUCID_MANAGED_CONFIG");
    if let Some(code) = code {
        command.env("LUCID_MINDSHARE_CODE", code);
    }
    let out = command.output().expect("lucid-mindshare runs");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "lucid-mindshare {args:?} failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

/// A fresh working folder: `$LUCID_MINDSHARE_E2E_OUT` (kept) or a temporary one.
fn workdir() -> (Option<tempfile::TempDir>, PathBuf) {
    if let Some(dir) = std::env::var_os("LUCID_MINDSHARE_E2E_OUT") {
        let dir = PathBuf::from(dir);
        assert!(
            !dir.exists() || std::fs::read_dir(&dir).expect("readable").next().is_none(),
            "LUCID_MINDSHARE_E2E_OUT must be a new or empty folder"
        );
        std::fs::create_dir_all(&dir).expect("create the output folder");
        return (None, dir);
    }
    let temp = tempfile::tempdir().expect("temporary folder");
    let path = temp.path().to_path_buf();
    (Some(temp), path)
}

fn normalized(statement: &str) -> String {
    statement.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The TypeScript view of one store after the run.
fn assert_ts_view(home: &Path, label: &str) {
    let summary: Value = serde_json::from_str(fixture(&["check", text(home), PASS]).trim()).expect("summary JSON");
    assert_eq!(summary["samePassphraseView"], true, "{label}: the envelope's passphrase custody still opens it");
    assert_eq!(summary["roundTrip"], true, "{label}: store.ts rewrites and rereads it unchanged");
    let facts = summary["facts"].as_array().expect("facts");
    let mut active: Vec<String> = facts
        .iter()
        .filter(|f| f["status"] == "active")
        .map(|f| normalized(f["statement"].as_str().expect("statement")))
        .collect();
    active.sort();
    assert_eq!(
        active,
        [
            "Builds on FastPC with Windows",
            "Prefers dark themes in every editor",
            "Ship Lucid Mind Share v0",
            "Uses a split keyboard",
            "Writes Rust daily",
        ],
        "{label}: the union of the non-CUI facts"
    );
    let shared = facts.iter().filter(|f| f["statement"] == "Ship Lucid Mind Share v0").count();
    assert_eq!(shared, 1, "{label}: the shared fact once");
    let coffee: Vec<&Value> = facts
        .iter()
        .filter(|f| f["statement"].as_str().is_some_and(|s| normalized(s) == "Drinks coffee black"))
        .collect();
    assert_eq!(coffee.len(), 1, "{label}: one copy of the forgotten fact");
    assert_eq!(coffee[0]["status"], "forgotten", "{label}: forgotten stays forgotten");
    assert!(facts.iter().all(|f| f["scope"] != "cui"), "{label}: no CUI in the main store");
    let rust = facts.iter().find(|f| f["statement"] == "Writes Rust daily").expect("Rust fact");
    assert_eq!(rust["confidence"], 0.9, "{label}: confidence kept");
    let links = summary["links"].as_array().expect("links");
    let used_for = links
        .iter()
        .filter(|l| l["from"] == "Rust" && l["to"] == "LUCID" && l["relation"] == "used_for")
        .count();
    assert_eq!(used_for, 1, "{label}: the link once");
    let ids = summary["entityIds"]
        .as_array()
        .expect("ids")
        .iter()
        .chain(facts.iter().map(|f| &f["id"]))
        .chain(links.iter().map(|l| &l["id"]));
    for id in ids {
        let id = id.as_str().expect("id");
        assert!(
            id.len() == 16 && id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
            "{label}: {id} is Snowflake-shaped"
        );
    }
    let cui = summary["cui"].as_array().expect("cui");
    assert_eq!(cui.len(), 1, "{label}: the CUI store keeps its one fact");
    assert_eq!(cui[0]["statement"], format!("CUI detail of {label}"), "{label}: the CUI fact is untouched");
}

#[test]
fn two_ts_stores_converge_through_the_folder() {
    if std::env::var("LUCID_MINDSHARE_TS_E2E").as_deref() != Ok("1") {
        return;
    }
    let root = repo_root();
    assert!(
        root.join("node_modules/@oh-my-pi/pi-utils").exists(),
        "harness/personal/store.ts needs the worktree's node_modules: run `bun install` in {}",
        root.display()
    );
    let (_temp, work) = workdir();
    let (a, b, share) = (work.join("home-a"), work.join("home-b"), work.join("LucidMindShare"));
    std::fs::create_dir_all(&share).expect("folder");
    fixture(&["create", text(&a), "A", PASS]);
    fixture(&["create", text(&b), "B", PASS]);
    let cui_before = [
        std::fs::read(a.join("lucid-cui.kg.enc")).expect("cui A"),
        std::fs::read(b.join("lucid-cui.kg.enc")).expect("cui B"),
    ];

    let code_file = work.join("recovery-code.txt");
    let init = mindshare(
        &a,
        None,
        &["init", "--name", "MacBook", "--folder", text(&share), "--kind", "laptop", "--code-out", text(&code_file)],
    );
    assert!(init.contains("Recovery code written to"), "{init}");
    let code = std::fs::read_to_string(code_file).expect("code file").trim().to_owned();
    mindshare(&b, Some(&code), &["join", "--name", "FastPC", "--folder", text(&share), "--kind", "desktop"]);
    let sync_a = mindshare(&a, None, &["sync", "--force"]);
    assert!(sync_a.contains("+2 facts, ~0 forgotten, +0 links from FastPC"), "{sync_a}");
    let sync_b = mindshare(&b, None, &["sync", "--force"]);
    assert!(sync_b.contains("+2 facts, ~1 forgotten, +1 links from MacBook"), "{sync_b}");
    let again = mindshare(&a, None, &["sync", "--force"]);
    assert!(again.contains("+0 facts, ~0 forgotten, +0 links"), "{again}");

    let page = work.join("machines.html");
    mindshare(&a, None, &["devices", "--html", text(&page)]);
    let html = std::fs::read_to_string(page).expect("machines page");
    assert!(html.contains("MacBook") && html.contains("FastPC"), "the page lists both machines");
    assert!(html.contains("2 machines"));

    assert_ts_view(&a, "A");
    assert_ts_view(&b, "B");
    let cui_after = [
        std::fs::read(a.join("lucid-cui.kg.enc")).expect("cui A"),
        std::fs::read(b.join("lucid-cui.kg.enc")).expect("cui B"),
    ];
    assert_eq!(cui_before, cui_after, "the CUI stores are byte-for-byte untouched");
}
