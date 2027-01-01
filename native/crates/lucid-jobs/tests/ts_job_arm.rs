// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/job_wake.ts` run by Bun (`LUCID_TEST_BUN`, else `bun` on PATH) and the Rust port on the
//! same jobs, keys and wakes: every refusal is the same, and a job one of the two signed verifies in
//! the other.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_jobs::scheduled::arm::{ArmKey, Signed, Wake, wake_verdict};
use lucid_jobs::scheduled::store::{Job, Store};
use serde_json::{Map, Value, json};

const NOW: i64 = 1_767_268_245_123;

const SCRIPT: &str = r#"
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const [root, input, output] = process.argv.slice(2);
const w = await import(join(root, "desktop/job_wake.ts"));
const s = await import(join(root, "desktop/scheduled_jobs.ts"));
const { cases, key, base } = JSON.parse(readFileSync(input, "utf8"));
const use = (hex) => w.setArmKey(hex === null ? () => { throw new Error("no key"); } : () => Buffer.from(hex, "hex"));
const answers = cases.map((c) => {
  use(c.key);
  try {
    const v = w.wakeVerdict(c.job ?? undefined, { nonce: c.nonce ?? undefined, now: c.now, running: c.running, allowExternalWake: c.allow });
    return v.ok ? { fireAt: v.fireAt } : { refused: v.reason };
  } catch { return { refused: "threw" }; }
});
use(key);
writeFileSync(output, JSON.stringify({ answers, armed: w.armJob(base), stored: s.loadJobs() }));
"#;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn job(value: Value) -> Job {
    let Value::Object(map) = value else {
        panic!("a job is an object")
    };
    Job(map)
}

struct Case {
    what: &'static str,
    job: Option<Job>,
    key: Option<[u8; 32]>,
    nonce: Option<String>,
    now: i64,
    running: bool,
    allow: bool,
}

fn hex(key: &[u8]) -> String {
    key.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").expect("a string takes it");
        out
    })
}

#[test]
#[expect(clippy::too_many_lines, reason = "one table of cases")]
fn every_wake_is_answered_as_typescript_answers_it() {
    let (ours, theirs) = ([7_u8; 32], [9_u8; 32]);
    let key = ArmKey::new(ours.to_vec(), true);
    let base = job(json!({
        "id": "job_abc", "name": "nightly \u{e9}\u{2028}", "prompt": "do \"it\"\n", "cron": "* * * * *",
        "target": { "name": "lane", "cwd": "/work/here", "laneId": "lane-1" },
        "autoApprove": "never", "maxMinutes": 30, "missed": "skip", "armed": false,
        "createdAt": NOW - 3_600_000, "history": [],
    }));
    let armed = key.arm(&base).expect("random bytes");
    let nonce = armed.text("wakeNonce").to_owned();
    let with = |name: &str, value: Value| {
        let mut changed = armed.clone();
        changed.set(name, value);
        changed
    };
    let target = |name: &str, value: &str| {
        let mut t: Map<String, Value> = armed.0["target"].as_object().cloned().expect("a target");
        t.insert(name.to_owned(), value.into());
        with("target", Value::Object(t))
    };
    let case = |what, job: Job| Case {
        what,
        job: Some(job),
        key: Some(ours),
        nonce: Some(nonce.clone()),
        now: NOW,
        running: false,
        allow: true,
    };
    let mut cases = vec![
        case("as armed", armed.clone()),
        case("another prompt", with("prompt", "do more".into())),
        case("another name", with("name", "x".into())),
        case("another schedule", with("cron", "*/2 * * * *".into())),
        case("another id", with("id", "job_other".into())),
        case("another folder", target("cwd", "/work/there")),
        case("another lane", target("laneId", "lane-2")),
        case("another agent", target("name", "other")),
        case("a model for the lane", target("model", "a/b")),
        case("a repository", target("repo", "o/r")),
        case("more approval", with("autoApprove", "safe".into())),
        case("longer", with("maxMinutes", 31.into())),
        case("catching up", with("missed", "run-once".into())),
        case("once", with("once", true.into())),
        case("a job model", with("model", "a/b".into())),
        case("a report", with("report", true.into())),
        case("no signature", with("armedSnapshot", Value::Null)),
        case("no key id", with("armKeyId", Value::Null)),
        case("no nonce", with("wakeNonce", Value::Null)),
        case("switched off", with("armed", false.into())),
        case("suspended", with("suspended", "why".into())),
        case("already fired", with("lastFireAt", (NOW + 120_000).into())),
    ];
    cases.push(Case {
        nonce: Some("A".repeat(32)),
        ..case("a wrong nonce", armed.clone())
    });
    cases.push(Case {
        nonce: None,
        ..case("no nonce given", armed.clone())
    });
    cases.push(Case {
        key: Some(theirs),
        ..case("another install's key", armed.clone())
    });
    cases.push(Case {
        running: true,
        ..case("running", armed.clone())
    });
    cases.push(Case {
        allow: false,
        ..case("switched off outside", armed.clone())
    });
    // Without a key no wake is allowed from outside, and TypeScript refuses by throwing.
    cases.push(Case {
        key: None,
        allow: false,
        ..case("no key", armed.clone())
    });
    cases.push(Case {
        key: None,
        ..case("no key yet allowed", armed.clone())
    });
    cases.push(Case {
        job: None,
        ..case("no such job", armed.clone())
    });

    let dir = std::env::temp_dir().join(format!("lucid-job-arm-{}", std::process::id()));
    fs::create_dir_all(dir.join(".omp")).expect("a test folder");
    // A list that does not parse: both read no jobs.
    let stored = dir.join(".omp/lucid-scheduled-jobs.json");
    fs::write(&stored, "{\"jobs\": [").expect("the list");
    let (script, input, output) = (
        dir.join("arm.mjs"),
        dir.join("in.json"),
        dir.join("out.json"),
    );
    fs::write(&script, SCRIPT).expect("the script");
    let asked = json!({
        "key": hex(&ours),
        "base": base.0,
        "cases": cases.iter().map(|c| json!({
            "job": c.job.as_ref().map(|j| &j.0), "key": c.key.map(|k| hex(&k)), "nonce": c.nonce,
            "now": c.now, "running": if c.running { vec!["job_abc"] } else { Vec::new() }, "allow": c.allow,
        })).collect::<Vec<_>>(),
    });
    fs::write(&input, asked.to_string()).expect("the cases");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let status = Command::new(bun)
        .args([&script, &repo(), &input, &output])
        .env("HOME", &dir)
        .env("USERPROFILE", &dir)
        .env_remove("LUCID_DATA_ROOT")
        .status()
        .expect("bun runs");
    assert!(status.success());
    let read: Value =
        serde_json::from_str(&fs::read_to_string(&output).expect("the answers")).expect("JSON");

    for (c, theirs) in cases
        .iter()
        .zip(read["answers"].as_array().expect("answers"))
    {
        let key = c.key.map(|k| ArmKey::new(k.to_vec(), true));
        let wake = Wake {
            nonce: c.nonce.as_deref().unwrap_or_default(),
            now: c.now,
            running: c.running,
            allow_external_wake: c.allow,
        };
        let ours = match wake_verdict(c.job.as_ref(), key.as_ref(), &wake) {
            Ok(at) => json!({ "fireAt": at }),
            Err(why) => json!({ "refused": why.word() }),
        };
        if theirs["refused"] == "threw" {
            assert!(ours.get("refused").is_some(), "{}: {ours}", c.what);
        } else {
            assert_eq!(&ours, theirs, "{}", c.what);
        }
    }
    assert!(
        read["answers"][0].get("fireAt").is_some(),
        "the armed job fires"
    );
    assert_eq!(
        key.state(&job(read["armed"].clone())),
        Signed::Ok,
        "signed by TypeScript"
    );
    assert_eq!(read["stored"], json!([]));
    assert_eq!(Store::new(stored).load().len(), 0);
    fs::remove_dir_all(dir).expect("removed");
}
