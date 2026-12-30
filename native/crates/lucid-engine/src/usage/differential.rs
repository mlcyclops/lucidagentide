// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This module against the TypeScript it was ported from (`tools/memory_data.ts`, `desktop/usage_meter.ts`), run by
//! bun on the same generated files. Answers and the two files of the group are compared byte for byte, but for the
//! moments at which each was made.
//!
//! The database module of the harness is replaced by nothing: no case has a harness database, only the summary beside
//! it, and so the test needs bun and no installed packages.

use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use lucid_models::usage_meter::UsageMeterStore;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::testing::{Folder, git};
use super::{Config, Usage, activity, budgets, js, ledger, meter, sessions};

const LEDGERS: usize = 1000;
const SESSIONS: usize = 120;
const REPORTS: usize = 150;

const SCRIPT: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { readFileSync, writeFileSync, copyFileSync } = await import("node:fs");
const { join } = await import("node:path");
const repo = process.env.REPO;
const md = await import(join(repo, "tools/memory_data.ts"));
const sf = await import(join(repo, "tools/session_files.ts"));
const { UsageMeterStore } = await import(join(repo, "desktop/usage_meter.ts"));
const input = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
const out = {};
const still = (o) => { if (o && "generatedAt" in o) o.generatedAt = ""; if (o?.aiLoc) o.aiLoc.generatedAt = ""; return o; };
const ledger = async (root, store) => {
  sf.__resetSessionFiles({ watch: false });
  md.__resetUsageLedger();
  md.setUsageLedgerStore(store);
  return JSON.stringify(still(await md.usageLedger({ root })));
};
if (input.phase === 1) {
  out.ledgers = [];
  for (const c of input.ledgers) out.ledgers.push(await ledger(c.root, c.store));
  sf.__resetSessionFiles({ watch: false });
  out.memory = [];
  for (const id of input.ids) out.memory.push(JSON.stringify(still(await md.memorySnapshot(md.sessionPathById(id)))));
  out.memory.push(JSON.stringify(still(await md.memorySnapshot(undefined))));
  out.budgets = JSON.stringify(md.rateLimits());
  md.setCodeActivityStore(input.activity.store);
  const counted = await md.codeActivity({ root: input.activity.root });
  counted.countedAt = "";
  out.activity = JSON.stringify(counted);
  const meter = new UsageMeterStore();
  out.meter = input.reports.map((r) => [meter.record(r.report, r.at), JSON.stringify(meter.view(r.at))]);
} else {
  out.ledgers = [];
  for (const c of input.ledgers) out.ledgers.push(await ledger(c.root, c.store));
  md.setCodeActivityStore(input.activity.store);
  const cached = await md.cachedCodeActivity();
  cached.countedAt = "";
  out.activity = JSON.stringify(cached);
}
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
process.exit(0);
"#;

/// A seeded source of cases.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).expect("small")).expect("small")
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

const MODELS: [&str; 9] = [
    "anthropic/claude-opus-5-5",
    "gpt-6",
    "asksage-rag/x",
    "ollama/qwen4:35b",
    "o3-mini",
    "google/gemini-4-argon",
    "claude-haiku-4-5",
    "mod\u{e8}le \u{1f980}",
    "openai-codex/gpt-6.3-astra",
];

/// A count as a transcript may hold it.
fn count(rng: &mut Rng) -> Option<Value> {
    match rng.below(10) {
        0 => None,
        1 => Some(Value::Null),
        2 => Some(json!(0)),
        3 => Some(json!(0.000_123_456_7)),
        4 => Some(json!(1.5e-7)),
        5 => Some(json!(0.1)),
        6 => Some(json!(1_234_567_890_u64)),
        _ => Some(json!(rng.below(100_000))),
    }
}

fn usage(rng: &mut Rng) -> Value {
    let mut usage = serde_json::Map::new();
    let mut cost = serde_json::Map::new();
    for name in ["input", "output", "cacheRead", "cacheWrite"] {
        if let Some(v) = count(rng) {
            usage.insert(name.to_owned(), v);
        }
    }
    for name in ["input", "output", "cacheRead", "cacheWrite", "total"] {
        if let Some(v) = count(rng) {
            cost.insert(name.to_owned(), v);
        }
    }
    if rng.below(2) == 0
        && let Some(v) = count(rng)
    {
        usage.insert("totalTokens".to_owned(), v);
    }
    if rng.below(8) > 0 {
        usage.insert("cost".to_owned(), Value::Object(cost));
    }
    Value::Object(usage)
}

fn line(rng: &mut Rng) -> String {
    match rng.below(12) {
        0 => json!({ "type": "model_change", "model": rng.pick(&MODELS) }).to_string(),
        1 => rng.pick(&["", "{broken \"usage\"", "[\"usage\"]", "42", "\"model_change\""]).to_string(),
        2 => r#"{"type":"message","message":{"content":"\ud800 cut","usage":{"input":1}}}"#.to_owned(),
        3 => json!({ "type": "message", "message": { "role": "user", "content": "no \"usage\" here" } }).to_string(),
        n => {
            let mut message = json!({ "role": "assistant", "content": [{ "type": "text", "text": "hi" }], "usage": usage(rng) });
            if n < 8 {
                message["model"] = json!(rng.pick(&MODELS));
                message["provider"] = json!(rng.pick(&["anthropic", "openai", "openai-codex"]));
            }
            json!({ "type": "message", "message": message }).to_string()
        }
    }
}

fn transcript(rng: &mut Rng, cwd: &Path) -> String {
    let mut lines = vec![
        json!({ "type": "session", "cwd": cwd.to_string_lossy(), "timestamp": "2026-12-01T10:00:00.000Z" }).to_string(),
    ];
    for _ in 0..rng.below(9) {
        lines.push(line(rng));
    }
    lines.join(if rng.below(5) == 0 { "\r\n" } else { "\n" })
}

/// Writes a file with a time of its own, to a fraction of a millisecond.
fn write_dated(path: &Path, text: &str, at: u64) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("made");
    fs::write(path, text).expect("written");
    let nanos = u32::try_from(at * 7_919_997 % 1_000_000_000).expect("nanos");
    let time = SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000 + at, nanos);
    File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(time)
        .expect("dated");
}

struct Case {
    root: PathBuf,
    ts_store: PathBuf,
    rs_store: PathBuf,
}

fn ledger_cases(rng: &mut Rng, dir: &Path) -> Vec<Case> {
    let mut at = 0;
    (0..LEDGERS)
        .map(|i| {
            let case = dir.join("ledger").join(i.to_string());
            let root = case.join("sessions");
            fs::create_dir_all(&root).expect("made");
            for f in 0..=rng.below(3) {
                at += 1 + u64::try_from(rng.below(5)).expect("small");
                let path = root
                    .join(format!("p{}", rng.below(2)))
                    .join(format!("{f}.jsonl"));
                write_dated(&path, &transcript(rng, dir), at);
            }
            Case {
                ts_store: case.join("ts.json"),
                rs_store: case.join("rs.json"),
                root,
            }
        })
        .collect()
}

fn header_report(rng: &mut Rng) -> Value {
    let now = 1_766_500_000_u64;
    let fraction = |rng: &mut Rng| {
        rng.pick(&["0", "0.42", "0.8", "0.999", "1", "1.2", "x", ""])
            .to_string()
    };
    let soon =
        |rng: &mut Rng| (now - 100 + u64::try_from(rng.below(10_000)).expect("small")).to_string();
    let headers = match rng.below(5) {
        0 => json!({
            "anthropic-ratelimit-unified-5h-utilization": fraction(rng),
            "anthropic-ratelimit-unified-5h-reset": soon(rng),
            "anthropic-ratelimit-unified-7d-utilization": fraction(rng),
            "anthropic-ratelimit-unified-status": rng.pick(&["allowed", "allowed_warning", "rejected"]),
        }),
        1 => json!({
            "anthropic-ratelimit-tokens-limit": "1000",
            "anthropic-ratelimit-tokens-remaining": rng.below(1200).to_string(),
            "anthropic-ratelimit-tokens-reset": "2026-12-23T18:00:00Z",
        }),
        2 => json!({
            "x-codex-primary-used-percent": rng.below(130).to_string(),
            "x-codex-primary-window-minutes": rng.pick(&["300", "10080", "45"]),
            "x-codex-primary-reset-after-seconds": soon(rng),
        }),
        3 => json!({
            "x-ratelimit-limit-requests": "500",
            "x-ratelimit-remaining-requests": rng.below(600).to_string(),
            "x-ratelimit-reset-requests": rng.pick(&["6m0s", "1.5s", "100ms", "nonsense"]),
        }),
        _ => json!({ "content-type": "text/plain" }),
    };
    let provider = rng.pick(&[
        "anthropic",
        "openai-codex",
        " OpenAI ",
        "xai",
        "bad provider",
        "",
    ]);
    json!({ "provider": provider, "model": rng.pick(&["m-1", "  ", "m-2"]), "status": 200, "headers": headers })
}

fn budget_rows(home: &Path) {
    fs::create_dir_all(home.join(".omp/agent")).expect("made");
    let db = Connection::open(home.join(".omp/agent/agent.db")).expect("made");
    db.execute_batch(
        "create table usage_history (label text, used_fraction real, status text, resets_at integer, recorded_at integer);
         insert into usage_history values
           ('5h', 0.99, 'exhausted', 1000, 9), ('7d', 0.5, 'ok', 4000000000, 9), ('7d', 0.7, 'old', 4000000000, 8),
           ('day', 0.125, null, null, 3), ('api', 1.0, 'ok', 4000000000000, 1), ('api', 0.3, 'ok', 4000000000000, 1);",
    )
    .expect("filled");
}

fn repositories(rng: &mut Rng, home: &Path) -> PathBuf {
    let root = home.join("activity-sessions");
    for r in 0..6 {
        let repo = home.join("repos").join(format!("r{r}"));
        fs::create_dir_all(repo.join("src")).expect("made");
        fs::create_dir_all(repo.join("dist")).expect("made");
        git(&repo, &["init", "-q"]);
        for c in 0..=rng.below(4) {
            let text = |rng: &mut Rng| {
                let lines: Vec<String> = (0..rng.below(30))
                    .map(|i| format!("line {i} of {c}\n"))
                    .collect();
                lines.concat()
            };
            fs::write(repo.join("src/a.txt"), text(rng)).expect("written");
            fs::write(repo.join(format!("src/f{}.txt", rng.below(3))), text(rng)).expect("written");
            fs::write(repo.join("dist/out.txt"), text(rng)).expect("written");
            fs::write(repo.join("x.lock"), text(rng)).expect("written");
            fs::write(
                repo.join("blob.bin"),
                [0_u8, 1, 2, u8::try_from(c).expect("small")],
            )
            .expect("written");
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-qm", "c", "--allow-empty"]);
            if rng.below(2) == 0 {
                fs::create_dir_all(repo.join("moved")).expect("made");
                git(
                    &repo,
                    &["mv", "-f", "src/a.txt", &format!("moved/a{c}.txt")],
                );
                git(&repo, &["commit", "-qm", "m"]);
            }
        }
        let session = root.join(format!("s{r}/{r}.jsonl"));
        write_dated(
            &session,
            &transcript(rng, &repo),
            100 + u64::try_from(r).expect("small"),
        );
    }
    // Work in a repository whose settings host git does not read.
    let repo = home.join("repos").join("refused");
    fs::create_dir_all(&repo).expect("made");
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("a.txt"), "one\ntwo\n").expect("written");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "c"]);
    git(&repo, &["config", "alias.st", "status"]);
    write_dated(&root.join("x/x.jsonl"), &transcript(rng, &repo), 200);
    root
}

const COMPACTION_SCRIPT: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const md = await import(join(process.env.REPO, "tools/memory_data.ts"));
writeFileSync(process.env.OUTPUT, JSON.stringify((await md.compactionPolicy()) ?? null));
process.exit(0);
"#;

/// A stand-in for omp at `at`: it writes down the folder and the `BUN_OPTIONS` it was started with, and says `value`.
fn fake_omp(at: &Path, seen: &Path, value: &str) {
    let seen = seen.display();
    #[cfg(unix)]
    {
        let script = format!(
            "#!/bin/sh\necho \"$(pwd) [$BUN_OPTIONS]\" >> '{seen}'\nprintf '{{\"compaction.strategy\":{{\"value\":\"{value}\"}}}}'\n"
        );
        crate::exec_file::executable(at, script);
    }
    #[cfg(windows)]
    fs::write(
        at,
        format!(
            "@echo off\r\necho %CD% [%BUN_OPTIONS%]>> \"{seen}\"\r\necho {{\"compaction.strategy\":{{\"value\":\"{value}\"}}}}\r\n"
        ),
    )
    .expect("written");
}

/// Which omp is asked for the compaction settings, and how it is started.
#[test]
fn the_compaction_settings_come_from_the_same_omp_started_the_same_way() {
    let dir = Folder::new();
    let home = dir.0.join("home");
    for folder in [&home.join(".bun/bin"), &dir.0.join("engine")] {
        fs::create_dir_all(folder).expect("made");
    }
    let seen = dir.0.join("seen");
    let mut env: HashMap<String, String> = [
        ("HOME", &home),
        ("USERPROFILE", &home),
        ("LUCID_DATA_ROOT", &dir.0.join("data")),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_string_lossy().into_owned()))
    .into();
    // What Windows needs to run a program at all.
    env.extend(
        ["SystemRoot", "TEMP", "TMP", "ComSpec", "PATHEXT"]
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), std::env::var(name).ok()?))),
    );
    env.insert(
        "PATH".to_owned(),
        path_without_omp(&dir.0).to_string_lossy().into_owned(),
    );
    env.insert("BUN_OPTIONS".to_owned(), "--smol".to_owned());
    let both = |env: &HashMap<String, String>| {
        let ts = run_bun(&dir.0, COMPACTION_SCRIPT, env, &Value::Null);
        let memory =
            super::memory::Memory::new(home.clone(), dir.0.join("engine"), Arc::new(env.clone()));
        (ts, memory.compaction())
    };

    // No omp of the user's and none of the app's.
    let (ts, rs) = both(&env);
    assert_eq!((&ts, &rs), (&Value::Null, &Value::Null));

    // A batch file is what Windows runs without a compiler.
    let only = dir.0.join("packaged-omp.cmd");
    fake_omp(&only, &seen, "packaged");
    fake_omp(&home.join(".bun/bin/omp"), &seen, "the user's");
    env.insert(
        "LUCID_OMP_ONLY".to_owned(),
        only.to_string_lossy().into_owned(),
    );
    let (ts, rs) = both(&env);
    assert_eq!(ts["strategy"], "packaged");
    assert_eq!(rs, ts);
    let seen = fs::read_to_string(&seen).expect("started");
    let lines: Vec<&str> = seen.lines().collect();
    assert_eq!(lines.len(), 2, "{seen}");
    // Windows may name the folder short (`RUNNER~1`) on one side and long on the other.
    let place = |line: &str| {
        let (folder, options) = line.rsplit_once(" [").expect("folder and options");
        (
            fs::canonicalize(folder).expect("the start folder"),
            options.to_owned(),
        )
    };
    assert_eq!(
        place(lines[0]),
        place(lines[1]),
        "both start it in one place"
    );
    assert!(lines[0].ends_with("omp-start []"), "{seen}");
}

/// A PATH with git and bun and no omp, so that neither side starts one.
#[cfg_attr(windows, expect(unused_variables, reason = "nothing is linked there"))]
fn path_without_omp(dir: &Path) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").expect("a PATH");
    let omp = |dir: &PathBuf| {
        ["omp", "omp.exe", "omp.cmd"]
            .iter()
            .any(|name| dir.join(name).exists())
    };
    let kept = std::env::split_paths(&path).filter(|dir| !omp(dir));
    #[cfg(unix)]
    let kept = {
        // A folder with an omp may be the one that holds git: link what is needed.
        let tools = dir.join("tools");
        fs::create_dir_all(&tools).expect("made");
        for name in ["git", "bun"] {
            let program = std::env::split_paths(&path)
                .map(|d| d.join(name))
                .find(|p| p.is_file())
                .expect("installed");
            std::os::unix::fs::symlink(program, tools.join(name)).expect("linked");
        }
        std::iter::once(tools).chain(kept)
    };
    std::env::join_paths(kept).expect("a PATH")
}

fn run_bun(dir: &Path, code: &str, env: &HashMap<String, String>, input: &Value) -> Value {
    let (script, asked, answered) = (
        dir.join("run.mjs"),
        dir.join("in.json"),
        dir.join("out.json"),
    );
    fs::write(&script, code).expect("written");
    fs::write(&asked, input.to_string()).expect("written");
    // Not `canonicalize`: on Windows that gives a form that bun does not take.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("three folders up");
    let status = Command::new("bun")
        .arg(&script)
        .current_dir(dir.join("engine"))
        .env_clear()
        .envs(env)
        .env("REPO", repo)
        .env("INPUT", &asked)
        .env("OUTPUT", &answered)
        .status()
        .expect("bun is on PATH");
    assert!(status.success(), "bun: {status}");
    serde_json::from_slice(&fs::read(answered).expect("answers")).expect("JSON")
}

/// The reply of this module with the moments emptied, as the script does it.
fn still(mut data: Value) -> String {
    if data.get("generatedAt").is_some() {
        data["generatedAt"] = json!("");
    }
    if data.pointer("/aiLoc/generatedAt").is_some() {
        data["aiLoc"]["generatedAt"] = json!("");
    }
    String::from_utf8(js::stringify(&data)).expect("UTF-8")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

fn ledger_of(root: &Path, store: &Path) -> String {
    still(ledger::Ledger::new(store.to_owned()).report(&mut sessions::Index::new(root.to_owned())))
}

/// The same store with every cost doubled: an answer that shows these was made from the store.
fn doubled(store: &Path, to: &Path) {
    let mut all: Value = serde_json::from_slice(&fs::read(store).expect("a store")).expect("JSON");
    for entry in all.as_object_mut().expect("a map").values_mut() {
        for pair in entry["per"].as_array_mut().expect("models") {
            let total = pair[1]["cTotal"].as_f64().unwrap_or(0.0);
            pair[1]["cTotal"] = json!(total * 2.0 + 1.0);
        }
    }
    fs::write(to, js::stringify(&all)).expect("written");
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one run of bun answers every kind of case"
)]
fn equal_answers_and_files_on_generated_cases() {
    let mut rng = Rng(0x5eed_1234_dead_beef);
    let dir = Folder::new();
    let home = dir.0.join("home");
    let data = dir.0.join("data");
    for folder in [&home, &data, &dir.0.join("engine")] {
        fs::create_dir_all(folder).expect("made");
    }
    let env: HashMap<String, String> = [
        ("HOME", home.clone()),
        ("USERPROFILE", home.clone()),
        ("LUCID_RESOURCES", dir.0.join("res")),
        ("LUCID_DATA_ROOT", data.clone()),
        ("GIT_CONFIG_GLOBAL", dir.0.join("no-git-config")),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_string_lossy().into_owned()))
    .into_iter()
    .chain([
        ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        (
            "PATH".to_owned(),
            path_without_omp(&dir.0).to_string_lossy().into_owned(),
        ),
    ])
    // What Windows needs to run a program at all.
    .chain(
        ["SystemRoot", "TEMP", "TMP", "ComSpec", "PATHEXT"]
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), std::env::var(name).ok()?))),
    )
    .collect();

    let cases = ledger_cases(&mut rng, &dir.0);
    budget_rows(&home);
    fs::write(
        data.join("agent_obs.duckdb.mirror.json"),
        r#"{"memory":{"counts":{"working":1,"archive":2,"entities":3,"facts":4},"layers":[{"layer":"a","rows":"1","detail":"d"}],"facts":[{"entity":"e","statement":"s","trust_label":"untrusted"}],"gate":{"promoted":4,"blocked":1}}}"#,
    )
    .expect("written");
    let samples: Vec<String> = (0..40)
        .map(|i| {
            let n = rng.below(500);
            format!("{}\n", json!({ "id": i.to_string(), "ts": n, "model": rng.pick(&MODELS), "repo": rng.pick(&["r", "s", ""]), "identity": rng.pick(&["me", "you"]), "added": n, "removed": i }))
        })
        .collect();
    fs::write(home.join(".omp/lucid-ailoc.jsonl"), samples.concat()).expect("written");
    let ids: Vec<String> = (0..SESSIONS)
        .map(|i| {
            let id = format!("id{i:04}x");
            let path = home.join(format!(".omp/agent/sessions/w/2026_{id}.jsonl"));
            let cwd = if i == 7 {
                dir.0.join("engine")
            } else {
                home.clone()
            };
            write_dated(
                &path,
                &transcript(&mut rng, &cwd),
                5_000 + u64::try_from(i).expect("small"),
            );
            id
        })
        .collect();
    let activity_root = repositories(&mut rng, &home);
    let mut at = 1_766_500_000_000.0_f64;
    let reports: Vec<Value> = (0..REPORTS)
        .map(|_| {
            at += f64::from(u32::try_from(rng.below(120_000)).expect("small"));
            json!({ "report": header_report(&mut rng), "at": at })
        })
        .collect();
    let (ts_activity, rs_activity) = (
        dir.0.join("ts-activity.json"),
        dir.0.join("rs-activity.json"),
    );

    let ts = run_bun(
        &dir.0,
        SCRIPT,
        &env,
        &json!({
            "phase": 1,
            "ledgers": cases.iter().map(|c| json!({ "root": c.root.to_string_lossy(), "store": c.ts_store.to_string_lossy() })).collect::<Vec<_>>(),
            "ids": ids,
            "activity": { "store": ts_activity.to_string_lossy(), "root": activity_root.to_string_lossy() },
            "reports": reports,
        }),
    );

    for (i, case) in cases.iter().enumerate() {
        assert_eq!(
            ledger_of(&case.root, &case.rs_store),
            text(&ts["ledgers"][i]),
            "ledger {i}"
        );
        let (rs, ts) = (fs::read(&case.rs_store), fs::read(&case.ts_store));
        assert_eq!(
            rs.ok().map(String::from_utf8),
            ts.ok().map(String::from_utf8),
            "store {i}"
        );
    }

    let usage = Arc::new(Usage::new(Config::new(
        home.clone(),
        dir.0.join("engine"),
        env.clone(),
        "t".repeat(32),
    )));
    let harness = usage.memory.harness().expect("a summary");
    for (i, id) in ids.iter().map(Some).chain([None]).enumerate() {
        let body = usage
            .snapshot(&harness, id.map(String::as_str))
            .expect("a view");
        let got: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(
            still(got["data"].clone()),
            text(&ts["memory"][i]),
            "memory {i}"
        );
    }
    assert_eq!(
        still(budgets::Budgets::new(home.join(".omp/agent/agent.db")).read()),
        text(&ts["budgets"])
    );

    let env = Arc::new(env);
    let counts = activity::Activity::new(home.clone(), rs_activity.clone(), Arc::clone(&env));
    let mut counted = counts.count(&sessions::Index::new(activity_root).list());
    counted["countedAt"] = json!("");
    assert_eq!(still(counted), text(&ts["activity"]));
    assert!(
        text(&ts["activity"]).contains("\"r0\""),
        "something was counted: {}",
        ts["activity"]
    );
    assert!(
        !text(&ts["activity"]).contains("\"refused\""),
        "host git leaves it out: {}",
        ts["activity"]
    );
    let stored = |path: &Path| {
        let mut v: Value = serde_json::from_slice(&fs::read(path).expect("stored")).expect("JSON");
        v["countedAt"] = json!("");
        v.to_string()
    };
    assert_eq!(stored(&rs_activity), stored(&ts_activity));

    let mut store = UsageMeterStore::default();
    let mut kept = 0;
    for (i, report) in reports.iter().enumerate() {
        let at = report["at"].as_f64().expect("a time");
        let recorded = store.record(&report["report"], at);
        kept += usize::from(recorded);
        assert_eq!(json!(recorded), ts["meter"][i][0], "report {i}: {report}");
        let view = String::from_utf8(js::stringify(&meter::view(&store.view(at)))).expect("UTF-8");
        assert_eq!(view, text(&ts["meter"][i][1]), "meter {i}: {report}");
    }
    assert!(
        kept > REPORTS / 3,
        "most reports are of a known shape: {kept}"
    );

    // Each engine on the file the other one wrote, as after a change of owner.
    for case in &cases {
        if case.ts_store.exists() {
            let (rs, ts) = (case.rs_store.clone(), case.ts_store.clone());
            doubled(&ts, &rs.with_extension("from-ts"));
            doubled(&rs, &ts.with_extension("from-rs"));
        }
    }
    let ts_second = run_bun(
        &dir.0,
        SCRIPT,
        &env,
        &json!({
            "phase": 2,
            "ledgers": cases.iter().map(|c| json!({ "root": c.root.to_string_lossy(), "store": c.ts_store.with_extension("from-rs").to_string_lossy() })).collect::<Vec<_>>(),
            "activity": { "store": rs_activity.to_string_lossy() },
        }),
    );
    let mut changed = 0;
    for (i, case) in cases.iter().enumerate() {
        let got = ledger_of(&case.root, &case.rs_store.with_extension("from-ts"));
        assert_eq!(
            got,
            text(&ts_second["ledgers"][i]),
            "ledger {i} from the other's store"
        );
        changed += usize::from(got != text(&ts["ledgers"][i]));
    }
    assert!(changed > LEDGERS / 2, "the stores were read: {changed}");
    let mut cached = activity::Activity::new(home, ts_activity, env).cached();
    cached["countedAt"] = json!("");
    assert_eq!(still(cached), text(&ts_second["activity"]));
}
