// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `brief` beside the TypeScript it ports, run live under Bun (needs `bun` on PATH): this repository's PROGRESS.md and
//! DECISIONS.md and seeded generated logs, records and git output, in every role and report period. The markdown, the
//! podcast script, the CSV and the CKL must be byte-equal.

use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

use lucid_features::brief::change_graph::{
    FileStatus, build_change_graph, build_schema_changes, parse_git_changes, render_annexes,
};
use lucid_features::brief::compliance::{render_ckl, render_poam_csv};
use lucid_features::brief::engineering_update::{
    AarLike, BriefRole, LineDelta, PodcastScript, PodcastTurn, UpdateArgs,
    build_engineering_update, build_podcast_script, merge_updates, parse_adrs, parse_progress,
    render_engineering_brief, render_script, script_only, speakable,
};
use lucid_workspace::repo_activity::{ActivityLine, EngineeringUpdate};
use serde_json::{Value, json};

const ROLES: [Option<BriefRole>; 5] = [
    None,
    Some(BriefRole::Developer),
    Some(BriefRole::Security),
    Some(BriefRole::Manager),
    Some(BriefRole::Executive),
];

static TS: LazyLock<Value> = LazyLock::new(|| {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lucid-features/brief_cases.ts");
    let out = Command::new("bun").arg(script).output().expect("bun runs");
    assert!(
        out.status.success(),
        "bun failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
});

fn list(v: &Value) -> &[Value] {
    v.as_array().expect("an array")
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn number<T: TryFrom<u64>>(v: &Value) -> T {
    let n = v.as_u64().expect("a whole number");
    T::try_from(n).ok().expect("in range")
}

/// Fails at the first byte that differs, showing what stands around it.
fn same(got: &str, want: &Value, what: &str) {
    let want = text(want);
    if got == want {
        return;
    }
    let at = got
        .bytes()
        .zip(want.bytes())
        .position(|(a, b)| a != b)
        .unwrap_or_else(|| got.len().min(want.len()));
    let around = |s: &str| {
        let from = at.saturating_sub(120);
        let to = (at + 120).min(s.len());
        String::from_utf8_lossy(&s.as_bytes()[from..to]).into_owned()
    };
    panic!(
        "{what} differs at byte {at}\n rust: {:?}\n   ts: {:?}",
        around(got),
        around(want)
    );
}

fn aar(v: &Value) -> Option<AarLike> {
    let run = v.as_object()?;
    let string = |k: &str| run.get(k).map(|s| text(s).to_owned());
    let each = |k: &str| run.get(k).map(list).unwrap_or_default();
    Some(AarLike {
        outcome: string("outcome"),
        outcome_reason: string("outcomeReason"),
        iterations: run.get("iterations").map(number),
        tool_calls: run
            .get("toolCalls")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(tool, n)| (tool.clone(), number(n)))
            .collect(),
        loc: run.get("loc").filter(|l| !l.is_null()).map(|l| LineDelta {
            added: number(&l["added"]),
            removed: number(&l["removed"]),
        }),
        errors: each("errors")
            .iter()
            .map(|e| text(&e["detail"]).to_owned())
            .collect(),
        blocks: each("blocks")
            .iter()
            .map(|b| b.get("reason").map(|s| text(s).to_owned()))
            .collect(),
    })
}

fn activity_line(v: &Value) -> ActivityLine {
    ActivityLine {
        repo: text(&v["repo"]).to_owned(),
        commits: number(&v["commits"]),
        branches: number(&v["branches"]),
        prs_merged: number(&v["prsMerged"]),
        prs_open: number(&v["prsOpen"]),
        prs_known: v["prsKnown"].as_bool().expect("a bool"),
        added: number(&v["added"]),
        removed: number(&v["removed"]),
        files: number(&v["files"]),
        not_read: v.get("notRead").map(|s| text(s).to_owned()),
        gap: v.get("gap").map(|s| text(s).to_owned()),
    }
}

fn update_of(input: &Value) -> EngineeringUpdate {
    let doc = &TS["docs"][number::<usize>(&input["doc"])];
    let run = aar(&input["aar"]);
    let mut u = build_engineering_update(&UpdateArgs {
        label: text(&input["label"]),
        progress_md: text(&doc["progress"]),
        decisions_md: text(&doc["decisions"]),
        aar: run.as_ref(),
        recent_window: input["recentWindow"]
            .as_u64()
            .map(|_| number(&input["recentWindow"])),
        since_date: input["sinceDate"].as_str(),
    });
    u.period_days = input["periodDays"]
        .as_u64()
        .map(|_| number(&input["periodDays"]));
    u.activity = input["activity"]
        .as_array()
        .map(|a| a.iter().map(activity_line).collect());
    u
}

#[test]
fn the_parsers_read_the_logs_alike() {
    for (i, (doc, want)) in list(&TS["docs"])
        .iter()
        .zip(list(&TS["parsed"]))
        .enumerate()
    {
        let progress = parse_progress(text(&doc["progress"]));
        let adrs = parse_adrs(text(&doc["decisions"]));
        assert_eq!(json!(progress), want["progress"], "progress of doc {i}");
        assert_eq!(json!(adrs), want["adrs"], "adrs of doc {i}");
    }
}

#[test]
fn the_briefs_scripts_csv_and_ckl_are_byte_equal() {
    let cases = list(&TS["cases"]);
    assert!(cases.len() > 400, "{} cases", cases.len());
    for (i, case) in cases.iter().enumerate() {
        let u = update_of(&case["in"]);
        let want = &case["out"];
        assert_eq!(json!(u), want["update"], "update of case {i}");
        for (n, role) in ROLES.into_iter().enumerate() {
            let brief = render_engineering_brief(&u, role);
            same(
                &brief,
                &want["briefs"][n],
                &format!("brief {role:?} of case {i}"),
            );
            let script = render_script(&build_podcast_script(&u, role));
            same(
                &script,
                &want["scripts"][n],
                &format!("script {role:?} of case {i}"),
            );
        }
        same(
            &render_poam_csv(&u, &u.label),
            &want["csv"],
            &format!("csv of case {i}"),
        );
        same(
            &render_ckl(&u, &u.label),
            &want["ckl"],
            &format!("ckl of case {i}"),
        );
    }
}

#[test]
fn merged_updates_are_equal() {
    for (i, case) in list(&TS["merges"]).iter().enumerate() {
        let parts: Vec<(&str, EngineeringUpdate)> = list(&case["in"])
            .iter()
            .map(|p| {
                let doc = &TS["docs"][number::<usize>(&p["doc"])];
                let repo = text(&p["repo"]);
                let u = build_engineering_update(&UpdateArgs {
                    label: repo,
                    progress_md: text(&doc["progress"]),
                    decisions_md: text(&doc["decisions"]),
                    ..UpdateArgs::default()
                });
                (repo, u)
            })
            .collect();
        let borrowed: Vec<(&str, &EngineeringUpdate)> =
            parts.iter().map(|(repo, u)| (*repo, u)).collect();
        assert_eq!(json!(merge_updates(&borrowed)), case["out"], "merge {i}");
    }
}

#[test]
fn the_script_only_answer_is_equal() {
    let case = &TS["scriptOnly"];
    let script = PodcastScript {
        title: text(&case["in"]["title"]).to_owned(),
        turns: list(&case["in"]["turns"])
            .iter()
            .map(|t| PodcastTurn {
                speaker: text(&t["speaker"]).to_owned(),
                text: text(&t["text"]).to_owned(),
            })
            .collect(),
    };
    assert_eq!(json!(script_only(script)), case["out"]);
}

#[test]
fn speech_is_byte_equal() {
    for (i, case) in list(&TS["speech"]).iter().enumerate() {
        let input = text(&case["in"]);
        same(
            &speakable(input),
            &case["out"],
            &format!("speech {i} of {input:?}"),
        );
    }
}

#[test]
fn git_output_gives_the_same_files_and_annexes() {
    for (i, case) in list(&TS["git"]).iter().enumerate() {
        let input = &case["in"];
        let (numstat, name_status) = (text(&input["numstat"]), text(&input["nameStatus"]));
        let files: Vec<Value> = parse_git_changes(numstat, name_status)
            .into_iter()
            .map(|(path, f)| {
                let status = match f.status {
                    FileStatus::Added => "A",
                    FileStatus::Modified => "M",
                    FileStatus::Deleted => "D",
                    FileStatus::Renamed => "R",
                };
                json!([path, { "added": f.added, "removed": f.removed, "status": status }])
            })
            .collect();
        assert_eq!(json!(files), case["out"]["files"], "files of {i}: {input}");
        let graph = build_change_graph(numstat, name_status, text(&input["range"]));
        let schema = build_schema_changes(numstat, name_status);
        let annexes = render_annexes(&graph, &schema, input["notRead"].as_str());
        same(
            &annexes,
            &case["out"]["annexes"],
            &format!("annexes of {i}: {input}"),
        );
    }
}
