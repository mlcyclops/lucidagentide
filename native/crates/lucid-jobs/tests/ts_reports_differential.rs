// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Replays `native/fixtures/lucid-jobs/reports.json`, written by `diff/gen_reports.ts` from `desktop/report_store.ts`
//! and `desktop/goal_memory.ts`: the same file trees, the same calls, and each answer compared as
//! `JSON.stringify` writes it.
#![cfg(unix)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_jobs::goal_memory::{PastReport, list_goal_reports, read_goal_report, summarize_report};
use lucid_jobs::js_text::{number, quote};
use lucid_jobs::report_store::{BriefRecord, BriefStore, Shelf};
use serde_json::Value;

fn fixture() -> Value {
    let text = include_str!("../../../fixtures/lucid-jobs/reports.json");
    serde_json::from_str(text).expect("fixture is JSON")
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// A home folder of its own, removed at the end.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let base = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("lucid-reports-diff-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("home");
        Self(fs::canonicalize(dir).expect("real home"))
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build(home: &Path, tree: &[Value]) {
    for e in tree {
        let p = home.join(str_of(e, "path"));
        fs::create_dir_all(p.parent().expect("parent")).expect("parent folder");
        match str_of(e, "kind") {
            "dir" => fs::create_dir_all(&p).expect("folder"),
            "file" => {
                let mut text = str_of(e, "text").to_owned();
                if let Some([c, n]) = e["pad"].as_array().map(Vec::as_slice) {
                    let n = usize::try_from(n.as_u64().expect("length")).expect("fits");
                    let c = c.as_str().expect("pad character");
                    while text.len() < n {
                        text.push_str(c);
                    }
                }
                fs::write(&p, text).expect("file");
            }
            "link" => std::os::unix::fs::symlink(str_of(e, "target"), &p).expect("link"),
            // `mkfifo` as the generator makes it: rustix has no `mknodat` on macOS.
            "fifo" => assert!(
                std::process::Command::new("mkfifo")
                    .arg(&p)
                    .status()
                    .expect("mkfifo runs")
                    .success(),
                "mkfifo"
            ),
            other => panic!("unknown kind {other}"),
        }
    }
    for e in tree {
        let Some(mtime) = e["mtime"].as_str() else {
            continue;
        };
        let (s, ns) = mtime.split_once('.').expect("seconds.nanoseconds");
        let at = UNIX_EPOCH
            + Duration::new(
                s.parse().expect("seconds"),
                ns.parse().expect("nanoseconds"),
            );
        set_mtime(&home.join(str_of(e, "path")), at);
    }
}

fn set_mtime(p: &Path, at: SystemTime) {
    let file = File::open(p).expect("open to set the time");
    file.set_modified(at).expect("set the time");
}

/// `tree()` of the generator.
fn tree(dir: &Path, rel: &str, out: &mut Vec<String>) {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for f in names {
        let p = dir.join(&f);
        let r = if rel.is_empty() {
            f
        } else {
            format!("{rel}/{f}")
        };
        let st = fs::symlink_metadata(&p).expect("lstat");
        if st.is_symlink() {
            out.push(format!(
                "{r} -> {}",
                fs::read_link(&p).expect("link").display()
            ));
        } else if st.is_dir() {
            out.push(format!("{r}/"));
            tree(&p, &r, out);
        } else if st.file_type().is_file() {
            out.push(format!("{r} = {}", fs::read_to_string(&p).expect("text")));
        } else {
            out.push(format!("{r} |"));
        }
    }
}

fn briefs(list: &[BriefRecord]) -> String {
    let items: Vec<String> = list
        .iter()
        .map(|b| {
            format!(
                r#"{{"id":{},"role":{},"title":{},"updatedAt":{},"rel":{}}}"#,
                quote(&b.id),
                quote(&b.role),
                b.title.json(),
                number(b.updated_at),
                quote(&b.rel)
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

fn reports(list: &[PastReport]) -> String {
    let items: Vec<String> = list
        .iter()
        .map(|r| {
            format!(
                r#"{{"rel":{},"id":{},"goal":{},"outcome":{},"updatedAt":{}}}"#,
                quote(&r.rel),
                quote(&r.id),
                r.goal.json(),
                quote(&r.outcome),
                number(r.updated_at)
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

fn text_or_null(t: Option<String>) -> String {
    t.map_or_else(|| "null".to_owned(), |t| quote(&t))
}

fn run(home: &Path, op: &Value) -> String {
    let store = BriefStore::new(home);
    let limit = op["limit"]
        .as_u64()
        .map_or(50, |n| usize::try_from(n).expect("fits"));
    let shelf = if op["archived"].as_bool().unwrap_or(false) {
        Shelf::Archived
    } else {
        Shelf::Active
    };
    let rel = str_of(op, "rel");
    let ws = home.join(str_of(op, "ws"));
    match str_of(op, "op") {
        "listBriefs" => briefs(&store.list(limit, shelf)),
        "readBrief" => text_or_null(store.read(rel, shelf)),
        "archiveBrief" => store.archive(rel).to_string(),
        "restoreBrief" => store.restore(rel).to_string(),
        "deleteBrief" => store.delete(rel).to_string(),
        "listGoalReports" => reports(&list_goal_reports(&ws, home, limit, shelf)),
        "readGoalReport" => text_or_null(read_goal_report(&ws, home, rel)),
        "tree" => {
            let mut out = Vec::new();
            tree(home, "", &mut out);
            serde_json::to_string(&out).expect("names")
        }
        other => panic!("unknown op {other}"),
    }
}

#[test]
fn summaries_match_the_typescript() {
    let all = fixture();
    let cases = all["summaries"].as_array().expect("summaries");
    assert!(cases.len() >= 10);
    let mut fails = Vec::new();
    for c in cases {
        let (goal, outcome) = summarize_report(str_of(c, "md"));
        let got = format!(
            r#"{{"goal":{},"outcome":{}}}"#,
            goal.json(),
            quote(&outcome)
        );
        if got != str_of(c, "expected") {
            fails.push(format!(
                "{:?}: {got} != {}",
                str_of(c, "md"),
                str_of(c, "expected")
            ));
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

#[test]
fn stores_answer_as_the_typescript_does() {
    let all = fixture();
    let scenarios = all["scenarios"].as_array().expect("scenarios");
    let mut fails = Vec::new();
    for (n, s) in scenarios.iter().enumerate() {
        let home = Home::new(&n.to_string());
        build(&home.0, s["tree"].as_array().expect("tree"));
        for r in s["results"].as_array().expect("results") {
            let got = run(&home.0, &r["op"]);
            if got != str_of(r, "expected") {
                fails.push(format!(
                    "{}: {}\n  rust: {got}\n  ts:   {}",
                    str_of(s, "name"),
                    r["op"],
                    str_of(r, "expected")
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
