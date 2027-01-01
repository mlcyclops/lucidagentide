// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two ledgers step by step beside `desktop/security_log.ts` and `security_ack.ts` run by bun, on files that began
//! the same. Every record here is made up.

use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::*;

const SCRIPT: &str = r#"
const { approveBlock, dismissBlock, dismissAllBlocks, liveBlocks } = await import(process.env.REPO + "/desktop/security_log.ts");
const { ackArtifact, ackView } = await import(process.env.REPO + "/desktop/security_ack.ts");
const out = [];
for (const [act, arg] of JSON.parse(process.env.STEPS)) {
  if (act === "approve") out.push(approveBlock(arg));
  else if (act === "dismiss") out.push(dismissBlock(arg));
  else if (act === "dismiss-all") out.push(dismissAllBlocks());
  else { for (const id of arg) ackArtifact(id); out.push(arg.length); }
}
const { readFileSync, appendFileSync } = await import("node:fs");
// What another program adds is seen.
appendFileSync(process.env.LUCID_BLOCKS_PATH, process.env.LATER);
out.push({ total: liveBlocks().total, acked: Object.keys(ackView().artifacts).sort() });
console.log(JSON.stringify(out));
"#;

/// A block, one approved, one dismissed, a line that cannot be read, a block twice, and a line cut off at the end.
const BLOCKS: &str = concat!(
    r#"{"id":"a","tool":"write","severity":"HIGH","findings":"x","reason":"r","sessionId":"s1","at":"2027-01-01T00:00:00.000Z","status":"quarantined"}"#,
    "\n",
    r#"{"id":"b","tool":"bash","severity":"odd","findings":"","reason":"r","at":"2027-01-01T00:00:00.000Z"}"#,
    "\n",
    "not a line\n",
    r#"{"id":"c","tool":"eval","severity":"medium","findings":"","reason":"r","at":"2027-01-01T00:00:00.000Z","status":"quarantined"}"#,
    "\n",
    r#"{"id":"d","tool":"eval","severity":"low","findings":"","reason":"r","at":"2027-01-01T00:00:00.000Z","status":"quarantined"}"#,
    "\n",
    r#"{"_approval":true,"id":"c","reviewer":"user","approvedAt":"2027-01-01T00:00:01.000Z"}"#,
    "\n",
    r#"{"_dismiss":true,"id":"d","reviewer":"user","dismissedAt":"2027-01-01T00:00:01.000Z"}"#,
    "\n",
    r#"{"_dismiss":true,"id":"nobody","reviewer":"user","dismissedAt":"2027-01-01T00:00:01.000Z"}"#,
    "\n",
    r#"{"id":"a","tool":"write","severity":"HIGH","findings":"y","reason":"again","at":"2027-01-01T00:00:02.000Z","status":"quarantined"}"#,
    "\n",
    r#"{"id":"e","tool":"","severity":"info","findings":"","reason":"r","at":"2027-01-01T00:00:00.000Z"}"#,
    "\n",
);

const LATER: &str =
    "{\"id\":\"z\",\"tool\":\"write\",\"reason\":\"later\",\"at\":\"2027-01-01T00:00:03.000Z\"}\n";

const ACKS: &str =
    "{\"kind\":\"artifact\",\"id\":\"old\",\"at\":\"2027-01-01T00:00:00.000Z\"}\nbroken\n";

fn folder() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("lucid-review-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a temporary folder");
    fs::write(root.join("blocks"), BLOCKS).expect("written");
    fs::write(root.join("acks"), ACKS).expect("written");
    root
}

/// Every time of today as one word, so that two runs can be compared.
fn timeless(text: &str) -> String {
    let times = regex::Regex::new(r#""(at|approvedAt|dismissedAt)":"([^"]*)""#).expect("a pattern");
    times
        .replace_all(text, |c: &regex::Captures<'_>| {
            let seeded = c[2].starts_with("2027-01-01T00:00:0");
            let time = if seeded { &c[2] } else { "now" };
            format!(r#""{}":"{time}""#, &c[1])
        })
        .into_owned()
}

/// A value with its members in one order.
fn sorted(text: &str) -> String {
    let value: Value = serde_json::from_str(text).expect("JSON");
    serde_json::to_string(&value).expect("written")
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).map_or_else(|_| line.to_owned(), |v| v.to_string())
        })
        .collect()
}

#[test]
fn the_ledgers_are_marked_as_typescript_marks_them() {
    let steps = json!([
        ["approve", "c"],
        ["approve", "d"],
        ["approve", "d"],
        ["approve", ""],
        ["approve", "nobody"],
        ["dismiss", "d"],
        ["dismiss", "c"],
        ["dismiss", "b"],
        ["dismiss", "b"],
        ["ack", ["old", "new", "new", "other"]],
        ["dismiss-all", null],
        ["dismiss-all", null],
    ]);
    let theirs = folder();
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let run = Command::new(bun)
        .args(["-e", SCRIPT])
        .env("REPO", repo)
        .env("STEPS", steps.to_string())
        .env("LATER", LATER)
        .env("HOME", &theirs)
        .env("USERPROFILE", &theirs)
        .env("LUCID_BLOCKS_PATH", theirs.join("blocks"))
        .env("LUCID_SEC_ACK_PATH", theirs.join("acks"))
        .output()
        .expect("bun runs");
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let ours = folder();
    let ledgers = Ledgers::new(ours.join("blocks"), ours.join("acks"));
    let mut out = Vec::new();
    let mut told = 0;
    for step in steps.as_array().expect("steps") {
        let (act, arg) = (step[0].as_str().expect("an act"), &step[1]);
        let id = || arg.as_str().expect("an id");
        let (answer, events) = match act {
            "approve" => ledgers.approve(id()),
            "dismiss" => ledgers.dismiss(id()),
            "dismiss-all" => ledgers.dismiss_all(),
            _ => {
                let ids: Vec<String> = serde_json::from_value(arg.clone()).expect("ids");
                (json!(ids.len()), ledgers.ack(&ids))
            }
        };
        out.push(answer);
        told += events.len();
    }
    let mut file = OpenOptions::new()
        .append(true)
        .open(ours.join("blocks"))
        .expect("there");
    file.write_all(LATER.as_bytes()).expect("added");
    let total = blocks(&read(&ours.join("blocks"))).len();
    out.push(json!({ "total": total, "acked": ["new", "old", "other"] }));

    let out = serde_json::to_string(&out).expect("written");
    assert_eq!(sorted(&timeless(&out)), sorted(&timeless(said.trim())));
    for name in ["blocks", "acks"] {
        let mine = fs::read_to_string(ours.join(name)).expect("there");
        let its = fs::read_to_string(theirs.join(name)).expect("there");
        assert_eq!(lines(&timeless(&mine)), lines(&timeless(&its)), "{name}");
    }
    // c approved already, d approved once, b dismissed once, two new acks, and what still waited.
    assert_eq!(told, 1 + 1 + 2 + 2);
    let _ = fs::remove_dir_all(ours);
    let _ = fs::remove_dir_all(theirs);
}

#[test]
fn an_act_is_told_with_the_record_it_was_about_and_a_cut_line_does_not_swallow_it() {
    let root = folder();
    let cut = format!("{BLOCKS}{{\"id\":\"cut");
    fs::write(root.join("blocks"), cut).expect("written");
    let ledgers = Ledgers::new(root.join("blocks"), root.join("acks"));
    let (record, events) = ledgers.approve("a");
    assert_eq!(record["status"], "approved");
    assert_eq!(
        events,
        [Reviewed {
            kind: "block_approved",
            tool: Some("write".to_owned()),
            severity: "high",
            session_id: None,
        }]
    );
    assert_eq!(ledgers.approve("a"), (Value::Null, Vec::new()));
    assert_eq!(ledgers.dismiss("b").1[0].severity, "high");
    let _ = fs::remove_dir_all(root);
}
