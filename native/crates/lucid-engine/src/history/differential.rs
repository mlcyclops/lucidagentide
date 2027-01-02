// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This module against the TypeScript it was ported from (`desktop/sessions.ts`, `timeline.ts`, `session_owner.ts`),
//! run by bun on the same generated transcripts: the answers, and the files left after a sweep and a restore.
//!
//! The database module of the harness is replaced by nothing, so the test needs bun and no installed packages.

use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::sync::watch;

use super::archive::{Pass, Policy};
use super::index::Index;
use super::list::{self, Folder, SpokeFilter};
use super::text::EXTRACT_SYSTEM;
use super::timeline;
use super::{Config, History, Plan};
use crate::engine::EngineState;
use crate::internal::{InternalCalls, Live, LiveLane};
use crate::skills::Answer;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
const SESSIONS: usize = 240;

const SCRIPT: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { readFileSync, writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const repo = process.env.REPO;
const s = await import(join(repo, "desktop/sessions.ts"));
const t = await import(join(repo, "desktop/timeline.ts"));
const { withLiveState } = await import(join(repo, "desktop/session_owner.ts"));
const i = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
s.__setSessionIndexStore(null);
const main = { sessionId: i.live.sessionId, busy: i.live.busy };
const lanes = i.live.lanes;
const filter = (show) => ({ spokes: t.laneSessionNames(i.ledger), show, keep: new Set([i.live.sessionId, i.live.driven].filter(Boolean)) });
const out = [];
const put = (name, data) => out.push([name, JSON.parse(JSON.stringify({ ok: true, data }))]);
for (const show of [false, true]) {
  const l = await s.listSessions(i.cwd, i.root, filter(show));
  put(`list ${show}`, { sessions: withLiveState(l.sessions, main, lanes), ingest: l.ingest, hiddenSpokes: l.hiddenSpokes, archived: l.archived });
  for (const q of i.queries) {
    const f = await s.searchSessions(q.slice(0, 200), { cwd: i.cwd, root: i.root, filter: filter(show) });
    put(`search ${show} ${q}`, { ...f, hits: withLiveState(f.hits, main, lanes) });
  }
}
put("archived", { sessions: (await s.archivedSessions(i.cwd, i.root)).slice(0, 300) });
for (const id of i.ids) for (const limit of i.limits) {
  const page = s.sessionMessages(id, limit, i.root);
  put(`session ${id} ${limit}`, { ...page, steps: [] });
}
for (const q of i.timeline) {
  const opts = { limit: q.limit ?? 100, offset: q.offset ?? 0, includeSelfTest: q.selfTest === "1", kind: q.kind };
  put(`timeline ${JSON.stringify(q)}`, await t.listTimeline(opts, i.root, i.ledger));
}
put("clear", s.clearIngestSessions(i.cwd, i.root));
for (const id of i.restore) put(`restore ${id}`, s.restoreSession(id, i.root));
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
process.exit(0);
"#;

/// A folder for one test, removed afterwards.
pub(super) struct Home(pub(super) PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

const WORDS: [&str; 14] = [
    "deploy",
    "Parser",
    "the",
    "cache",
    "naïve",
    "ünïcode",
    "🚀",
    "a.b*c",
    "(x)",
    "ping",
    "migrate",
    "LOG",
    "Ärger",
    "tail",
];

fn sentence(rng: &mut Rng) -> String {
    let words = 1 + if rng.chance(10) {
        rng.below(60)
    } else {
        rng.below(8)
    };
    let gaps = [" ", "  ", "\n", "\t", " \u{a0}"];
    let mut text = String::new();
    for _ in 0..words {
        text.push_str(rng.pick(&WORDS));
        text.push_str(rng.pick(&gaps));
    }
    text
}

/// What the user's turn is stored as.
fn user_text(rng: &mut Rng) -> String {
    let typed = if rng.chance(8) {
        "  ".to_owned()
    } else {
        sentence(rng)
    };
    let said = sentence(rng);
    match rng.below(14) {
        0 => format!("UNTRUSTED_CONTENT_START\n{said}\nUNTRUSTED_CONTENT_END\n{typed}"),
        1 => format!(
            "<active-skill name=\"a\">{said}</active-skill>\n<user-profile note=\"b\">{said}</user-profile>\n{typed}"
        ),
        2 => format!(
            " <recalled-memory>{said}</recalled-memory><encrypted-vault x>{said}</encrypted-vault>{typed}"
        ),
        3 => format!(
            "<design-invariants>{said}</design-invariants>\n<session-share>s</session-share>\n<spoken-reply>r</spoken-reply>\n{typed}"
        ),
        4 => format!(
            "<checkout-peers n=\"1\">\n</checkout-peers> {said}\n</checkout-peers>\n{typed}"
        ),
        5 => format!("[LUCID] The agent process was restarted, {said}\n\n{typed}")
            .replacen('\n', " ", 1),
        6 => format!("[LUCID] The agent process was restarted.\n\n{typed}"),
        7 => format!("{EXTRACT_SYSTEM}\n\nTEXT:\n{typed}"),
        8 => format!("<active-skill>unclosed {typed}"),
        _ => typed,
    }
}

fn content(rng: &mut Rng, text: &str) -> Value {
    match rng.below(5) {
        0 => json!([{ "type": "text", "text": text }]),
        1 => {
            json!([{ "type": "thinking", "thinking": "quiet" }, { "type": "text", "text": text }, { "type": "text", "text": " more" }])
        }
        2 if rng.chance(30) => json!([{ "type": "image" }]),
        _ => json!(text),
    }
}

fn transcript(rng: &mut Rng, id: &str, cwd: &str) -> String {
    let mut lines = Vec::new();
    if rng.chance(70) {
        lines.push(json!({ "type": "title", "title": "slot" }).to_string());
    }
    lines.push(match rng.below(12) {
        0 => json!({ "type": "session", "cwd": cwd }).to_string(),
        _ => json!({ "type": "session", "version": 3, "id": id, "cwd": cwd }).to_string(),
    });
    if rng.chance(8) {
        lines.push(json!({ "type": "custom", "customType": "lucid-history-import" }).to_string());
    }
    if rng.chance(50) {
        lines.push(
            json!({ "type": "model_change", "model": "anthropic/claude-opus-5-5" }).to_string(),
        );
    }
    let ask = rng.chance(5);
    for n in 0..rng.below(7) {
        let text = if ask && n == 0 {
            "You are Lucid, the assistant in the Ask Lucid side panel of the app. Hello".to_owned()
        } else {
            user_text(rng)
        };
        lines.push(json!({ "type": "message", "message": { "role": "user", "content": content(rng, &text) } }).to_string());
        if rng.chance(75) {
            let said = sentence(rng);
            let mut message = json!({ "role": "assistant", "content": content(rng, &said) });
            if rng.chance(80) {
                message["usage"] = json!({ "input": 1 });
                message["model"] =
                    json!(*rng.pick(&["claude-opus-5-5", "gpt-6", "openai/gpt-6", ""]));
                if rng.chance(60) {
                    message["provider"] = json!(*rng.pick(&["anthropic", "openai", ""]));
                }
            }
            lines.push(json!({ "type": "message", "message": message }).to_string());
        }
        if rng.chance(5) {
            lines.push((*rng.pick(&["not json", "", "   ", "{\"type\":"])).to_owned());
        }
    }
    let mut text = lines.join("\n");
    if rng.chance(85) {
        text.push('\n');
    } else if rng.chance(40) {
        // A line that is still being written.
        text.push_str("\n{\"type\":\"message\",\"mess");
    }
    text
}

/// What the requests are about.
struct Corpus {
    root: PathBuf,
    workspace: PathBuf,
    ledger: PathBuf,
    ids: Vec<String>,
    archived: Vec<String>,
}

fn write(path: &Path, text: &str, at_micros: u64) {
    fs::create_dir_all(path.parent().expect("in a folder")).expect("made");
    fs::write(path, text).expect("written");
    let at = SystemTime::UNIX_EPOCH + Duration::from_micros(at_micros);
    File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_times(fs::FileTimes::new().set_modified(at)))
        .expect("dated");
}

/// The same files each time for the same folder.
fn generate(home: &Path) -> Corpus {
    let mut rng = Rng(0x2026_0730);
    let workspace = home.join("Work-Space");
    fs::create_dir_all(&workspace).expect("made");
    let root = home.join(".omp/agent/sessions");
    let archive = home.join(".omp/agent/sessions-archive");
    let ledger = home.join(".omp/lucid-fleet-lanes.jsonl");
    let ws = workspace.to_string_lossy().into_owned();
    let cwds = [
        ws.clone(),
        ws.clone(),
        ws.clone(),
        ws.clone(),
        format!("{ws}/"),
        ws.to_uppercase(),
        format!("{ws}-other"),
        "/tmp/omp-echo-q1".to_owned(),
        String::new(),
    ];
    let mut ids = Vec::new();
    let mut archived = Vec::new();
    for n in 0..SESSIONS {
        let id = format!("s-{n:04}");
        let cwd = rng.pick(&cwds).clone();
        let text = transcript(&mut rng, &id, &cwd);
        let away = rng.chance(25);
        let base = if away { &archive } else { &root };
        let path = base
            .join(*rng.pick(&["-Work-Space", "other", "-tmp-x"]))
            .join(format!("{n:04}_{id}.jsonl"));
        write(
            &path,
            &text,
            1_700_000_000_000_000 + u64::try_from(n * 7919 % 10_007).expect("small") * 1_000_123,
        );
        if away {
            archived.push(id.clone());
        }
        ids.push(id);
    }
    write(&root.join("-Work-Space/notes.txt"), "not a transcript", 1);
    write(&root.join("-Work-Space/empty.jsonl"), "", 1);
    let mut lines = String::new();
    for n in 0..80 {
        let line = json!({
            "at": 1_000 + rng.below(50),
            "event": *rng.pick(&["spawn", "respawn", "promote", "bogus"]),
            "cwd": ws,
            "laneId": format!("lane-{}", rng.below(5)),
            "name": format!("{} {n}", rng.pick(&["Scout", "Builder", "deploy"])),
            "sessionId": rng.pick(&ids),
        });
        lines.push_str(&line.to_string());
        lines.push('\n');
    }
    lines.push_str("torn {\n{\"at\":1}\n");
    write(&ledger, &lines, 2);
    Corpus {
        root,
        workspace,
        ledger,
        ids,
        archived,
    }
}

/// Every file under `dir`, relative, sorted.
fn files(dir: &Path, below: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, below, out);
        } else {
            out.push(
                path.strip_prefix(below)
                    .expect("below")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    out.sort();
}

fn parsed(answer: Answer) -> Value {
    match answer {
        Answer::Json(body) => whole(lucid_base::json::parse(&body).expect("JSON")),
        _ => panic!("no data"),
    }
}

/// Without what is left of a character that was cut in two: TypeScript cuts titles and snippets between the two
/// UTF-16 units of one, this module before it.
fn whole(value: Value) -> Value {
    match value {
        // A snippet that began or ended with such a half keeps the space after it.
        Value::String(s) => Value::String(
            s.replace('\u{fffd}', "")
                .replace("\u{2026} ", "\u{2026}")
                .replace(" \u{2026}", "\u{2026}"),
        ),
        Value::Array(rows) => rows.into_iter().map(whole).collect(),
        Value::Object(fields) => {
            Value::Object(fields.into_iter().map(|(k, v)| (k, whole(v))).collect())
        }
        other => other,
    }
}

/// The answer without the rows of damaged files, which only this engine lists.
fn without_damaged(mut answer: Value) -> Value {
    let data = answer["data"].as_object_mut().expect("data");
    for rows in ["sessions", "ingest", "hits"] {
        if let Some(Value::Array(rows)) = data.get_mut(rows) {
            rows.retain(|r| r["damaged"] != true);
        }
    }
    answer
}

/// The same sessions put away, removed and aged out by both.
const TIDY: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { readFileSync, writeFileSync } = await import("node:fs");
const { join } = await import("node:path");
const s = await import(join(process.env.REPO, "desktop/sessions.ts"));
const i = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
s.__setSessionIndexStore(null);
const keep = new Set(i.keep);
const spokes = new Map(i.spokes.map((id) => [id, id]));
const opts = (dryRun) => ({ root: i.root, now: i.now, dryRun });
const out = [];
for (const p of i.policies) out.push([s.archivePolicy(p), await s.autoArchive(s.archivePolicy(p), keep, spokes, opts(true))]);
for (const id of i.archive) out.push([id, s.archiveSession(id, { cwd: i.cwd, root: i.root })]);
for (const id of i.remove) out.push([id, s.deleteSession(id, i.cwd, i.root)]);
out.push(await s.autoArchive(s.archivePolicy(i.policies[0]), keep, spokes, opts(false)));
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
process.exit(0);
"#;

#[test]
fn archive_delete_and_the_age_rule_match_typescript() {
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let scratch = |name: &str| {
        let dir = std::env::temp_dir().join(format!("lucid-tidy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        Home(fs::canonicalize(&dir).expect("there"))
    };
    let (theirs, ours) = (scratch("ts"), scratch("rs"));
    let (there, here) = (generate(&theirs.0), generate(&ours.0));
    let some = |ids: &[String], step: usize| -> Vec<String> {
        ids.iter()
            .step_by(step)
            .cloned()
            .chain(["s-nope".to_owned(), String::new()])
            .collect()
    };
    let (archive, remove) = (some(&here.ids, 5), some(&here.ids, 7));
    let keep: Vec<String> = here.ids.iter().step_by(11).cloned().collect();
    let spokes: Vec<String> = here.ids.iter().step_by(4).cloned().collect();
    // Between the oldest and the newest file, thirty days on.
    let now: u64 = 1_700_000_000_000 + 30 * 86_400_000 + 5_000_000;
    let policies = json!([
        { "auto": true },
        null,
        { "days": 1, "spokeDays": 1 },
        { "days": 30.4, "spokeDays": 30.5 },
        { "days": 0, "spokeDays": 9999, "auto": 1 },
        { "days": "3" },
        [],
    ]);
    let input = json!({
        "root": there.root, "cwd": there.workspace, "now": now, "keep": keep, "spokes": spokes,
        "policies": policies, "archive": archive, "remove": remove,
    });
    let input_path = theirs.0.join("input.json");
    let output_path = theirs.0.join("output.json");
    fs::write(&input_path, input.to_string()).expect("written");
    let ran = Command::new(bun)
        .args(["-e", TIDY])
        .env("HOME", &theirs.0)
        .env("USERPROFILE", &theirs.0)
        .env("REPO", REPO)
        .env("INPUT", &input_path)
        .env("OUTPUT", &output_path)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(&output_path).expect("written")).expect("JSON");

    let index = Index::default();
    let keep: HashSet<String> = keep.into_iter().collect();
    let spokes: HashSet<String> = spokes.into_iter().collect();
    let cwd = here.workspace.to_string_lossy().into_owned();
    let pass = |policy, how| {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a timestamp in ms"
        )]
        let now = now as f64;
        super::archive::pass(&index, &here.root, policy, &keep, &spokes, now, how).value(None)
    };
    let policies: Vec<Value> = policies.as_array().expect("a list").clone();
    let mut got = Vec::new();
    for asked in &policies {
        let policy = Policy::of(Some(asked));
        got.push(json!([policy.value(), pass(policy, Pass::DryRun)]));
    }
    for id in &archive {
        got.push(json!([
            id,
            super::archive::archive(&index, &here.root, id, &cwd)
        ]));
    }
    for id in &remove {
        got.push(json!([
            id,
            super::archive::delete(&index, &here.root, id, &cwd)
        ]));
    }
    got.push(pass(Policy::of(Some(&policies[0])), Pass::Move));
    let expected = expected.as_array().expect("a list");
    assert_eq!(expected.len(), got.len());
    for (ts, rust) in expected.iter().zip(&got) {
        assert_eq!(ts, rust);
    }
    let left = |home: &Path| {
        let mut out = Vec::new();
        files(&home.join(".omp/agent"), home, &mut out);
        out
    };
    assert_eq!(left(&theirs.0), left(&ours.0));
}

const TIMING: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { join } = await import("node:path");
const s = await import(join(process.env.REPO, "desktop/sessions.ts"));
const t = await import(join(process.env.REPO, "desktop/timeline.ts"));
s.__setSessionIndexStore(null);
const [root, cwd] = [process.env.ROOT, process.env.CWD];
const time = async (name, f) => { const at = performance.now(); await f(); console.log(`typescript ${name}: ${(performance.now() - at).toFixed(1)} ms`); };
await time("first list", () => s.listSessions(cwd, root));
for (let n = 0; n < 3; n++) await time("list", () => s.listSessions(cwd, root));
for (const q of ["deploy", "nowhere-to-be-found", "tail parser cache"]) await time(`search ${q}`, () => s.searchSessions(q, { cwd, root }));
await time("timeline", () => t.listTimeline({}, root, join(cwd, "none")));
await time("open chat", () => s.sessionMessages(process.env.ID, 50, root));
process.exit(0);
"#;

/// What a move costs a process that has listed nothing, as the TypeScript engine does while the history is not its own.
const MOVES: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { join } = await import("node:path");
const s = await import(join(process.env.REPO, "desktop/sessions.ts"));
s.__setSessionIndexStore(null);
const [root, cwd, id] = [process.env.ROOT, process.env.CWD, process.env.ID];
const time = (name, f) => { const at = performance.now(); f(); console.log(`typescript ${name}: ${(performance.now() - at).toFixed(1)} ms`); };
time("find", () => s.sessionFilePath(id, root));
time("archive", () => s.archiveSession(id, { cwd, root }));
time("restore", () => s.restoreSession(id, root));
time("delete", () => s.deleteSession(id, cwd, root));
process.exit(0);
"#;

/// `cargo test --release -p lucid-engine --lib history -- --ignored --nocapture`: 18,000 sessions of about 11 KB.
const SPEED_SESSIONS: u64 = 18_000;

#[test]
#[ignore = "a measurement, not a check"]
fn speed_beside_the_typescript_engine() {
    let home =
        Home(std::env::temp_dir().join(format!("lucid-history-speed-{}", std::process::id())));
    let workspace = home.0.join("work");
    let root = home.0.join(".omp/agent/sessions");
    fs::create_dir_all(&workspace).expect("made");
    let mut rng = Rng(7);
    let mut bytes = 0;
    for n in 0..SPEED_SESSIONS {
        let mut text =
            json!({ "type": "session", "id": format!("s-{n}"), "cwd": workspace }).to_string();
        for _ in 0..8 {
            for role in ["user", "assistant"] {
                let said: String = (0..12).map(|_| sentence(&mut rng)).collect();
                let line = json!({ "type": "message", "message": { "role": role, "content": said, "usage": { "input": 1 } } });
                text.push('\n');
                text.push_str(&line.to_string());
            }
        }
        text.push('\n');
        bytes += text.len();
        write(
            &root.join("-work").join(format!("2026-01-01_s-{n}.jsonl")),
            &text,
            1_700_000_000_000_000 + n * 1_000_000,
        );
    }
    println!("{SPEED_SESSIONS} sessions, {} MB", bytes / 1_000_000);
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let one = format!("s-{}", SPEED_SESSIONS / 2);
    let typescript = |script: &str| {
        let ran = Command::new(&bun)
            .args(["-e", script])
            .env("HOME", &home.0)
            .env("REPO", REPO)
            .env("ROOT", &root)
            .env("CWD", &workspace)
            .env("ID", &one)
            .output()
            .expect("bun runs");
        println!(
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
    };
    typescript(TIMING);

    let index = Index::default();
    let folder = Folder::new(&workspace, &home.0);
    let filter = SpokeFilter::default();
    let time = |name: &str, work: &dyn Fn() -> usize| {
        let at = std::time::Instant::now();
        let rows = work();
        println!(
            "rust {name}: {:.1} ms ({rows} rows)",
            at.elapsed().as_secs_f64() * 1000.0
        );
    };
    let opened = |index: &Index| {
        let (page, _) = list::transcript(index, &root, &one, 50);
        page["messages"].as_array().map_or(0, Vec::len)
    };
    time("open chat, cold", &|| opened(&Index::default()));
    let listed = || list::list(&index, &root, &folder, &filter).sessions.len();
    time("first list", &listed);
    for _ in 0..3 {
        time("list", &listed);
    }
    for q in ["deploy", "nowhere-to-be-found", "tail parser cache"] {
        time(&format!("search {q}"), &|| {
            list::search(&index, &root, &folder, q, &filter).total
        });
    }
    time("timeline", &|| {
        let asked = timeline::Query {
            limit: 100.0,
            ..timeline::Query::default()
        };
        timeline::page(&index, &root, &workspace.join("none"), &asked)["entries"]
            .as_array()
            .map_or(0, Vec::len)
    });
    time("open chat", &|| opened(&index));
    // Last: it deletes the session the others opened.
    typescript(MOVES);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one script of requests, in the order the other side runs it"
)]
fn answers_and_files_match_the_typescript_engine() {
    let home = Home(std::env::temp_dir().join(format!("lucid-history-{}", std::process::id())));
    let _ = fs::remove_dir_all(&home.0);
    fs::create_dir_all(&home.0).expect("a temporary folder");
    let at = fs::canonicalize(&home.0).expect("there");
    let corpus = generate(&at);

    let lane = |id: &str, name: &str, session: &str, status: &str| LiveLane {
        id: id.to_owned(),
        name: name.to_owned(),
        session_id: Some(session.to_owned()),
        status: status.to_owned(),
    };
    let live = Live {
        app_version: "0.0.0".to_owned(),
        session_id: Some("s-0003".to_owned()),
        busy: true,
        driven: Some("s-0007".to_owned()),
        lanes: vec![
            lane("l1", "One", "s-0005", "working"),
            lane("l2", "Two", "s-0009", "stopped"),
            lane("l3", "Three", "s-0003", "error"),
            lane("l4", "Four", "s-0011", "done"),
        ],
    };
    let queries = [
        "",
        "   ",
        "deploy",
        "DEPLOY parser",
        "a.b*c",
        "(x) 🚀",
        "ärger naïve",
        "scout",
        "opus deploy",
        "nowhere-to-be-found",
        "the the the",
        "one two three four five six seven eight nine",
    ];
    let mut ids = corpus.ids.clone();
    ids.push("unknown".to_owned());
    ids.push("0001_s-0001.jsonl".to_owned());
    let limits = [0_usize, 1, 3];
    let timeline = [
        json!({}),
        json!({ "limit": 5, "offset": 2 }),
        json!({ "selfTest": "1", "limit": 500 }),
        json!({ "kind": "chat" }),
        json!({ "kind": "lane", "offset": 1000 }),
        json!({ "kind": "ingest", "limit": -4 }),
    ];
    let mut restore: Vec<String> = corpus.archived.iter().step_by(3).cloned().collect();
    restore.push(corpus.ids[0].clone());
    restore.push("unknown".to_owned());
    let input = json!({
        "root": corpus.root,
        "cwd": corpus.workspace,
        "ledger": corpus.ledger,
        "live": {
            "sessionId": live.session_id,
            "busy": live.busy,
            "driven": live.driven,
            "lanes": live.lanes.iter().map(|l| json!({ "id": l.id, "name": l.name, "sessionId": l.session_id, "status": l.status })).collect::<Vec<_>>(),
        },
        "queries": queries,
        "ids": ids,
        "limits": limits,
        "timeline": timeline,
        "restore": restore,
    });
    let input_path = at.join("input.json");
    let output_path = at.join("output.json");
    fs::write(&input_path, input.to_string()).expect("written");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let ran = Command::new(bun)
        .args(["-e", SCRIPT])
        .env("HOME", &at)
        .env("USERPROFILE", &at)
        .env("REPO", REPO)
        .env("INPUT", &input_path)
        .env("OUTPUT", &output_path)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let output = fs::read_to_string(&output_path).expect("written");
    let theirs: Vec<(String, Value)> =
        serde_json::from_value(whole(lucid_base::json::parse(&output).expect("JSON")))
            .expect("pairs");
    let mut their_files = Vec::new();
    files(&at.join(".omp"), &at, &mut their_files);

    fs::remove_dir_all(at.join(".omp")).expect("removed");
    let corpus = generate(&at);
    let settings = at.join("gui.json");
    fs::write(
        &settings,
        json!({ "workspace": corpus.workspace }).to_string(),
    )
    .expect("written");
    let (_engine, state) = watch::channel(EngineState::Down("none".to_owned()));
    let history = History::new(
        Config {
            env: std::collections::HashMap::new(),
            home: at.clone(),
            folder: at.clone(),
            settings,
            ui_token: "t".to_owned(),
        },
        InternalCalls::new(state, 1, "t"),
    );
    let folder = Folder::new(&corpus.workspace, &at);
    let mut ours: Vec<(String, Value)> = Vec::new();
    for show in [false, true] {
        let spokes = if show { "spokes=1&" } else { "" };
        let listed = parsed(history.listed(Plan::List, Some(spokes), &folder, &live));
        ours.push((format!("list {show}"), without_damaged(listed)));
        for q in queries {
            let asked = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("q", q)
                .finish();
            let query = format!("{spokes}{asked}");
            let found = parsed(history.listed(Plan::Search, Some(&query), &folder, &live));
            ours.push((format!("search {show} {q}"), found));
        }
    }
    ours.push((
        "archived".to_owned(),
        without_damaged(parsed(history.answer(Plan::Archived, None, b""))),
    ));
    for id in &ids {
        for limit in limits {
            let asked = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("id", id)
                .finish();
            let query = format!("{asked}&limit={limit}");
            let page = parsed(history.session(Some(&query), |_, _| Ok(Vec::new())));
            ours.push((format!("session {id} {limit}"), page));
        }
    }
    for q in &timeline {
        let mut asked = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in q.as_object().expect("an object") {
            asked.append_pair(k, &v.as_str().map_or_else(|| v.to_string(), str::to_owned));
        }
        let query = asked.finish();
        let page = parsed(history.answer(Plan::Timeline, Some(&query), b""));
        ours.push((format!("timeline {q}"), page));
    }
    ours.push((
        "clear".to_owned(),
        parsed(history.answer(Plan::ClearIngest, None, b"")),
    ));
    for id in &restore {
        let body = json!({ "id": id }).to_string();
        let done = parsed(history.answer(Plan::Restore, None, body.as_bytes()));
        ours.push((format!("restore {id}"), done));
    }
    let mut our_files = Vec::new();
    files(&at.join(".omp"), &at, &mut our_files);

    let names: HashSet<&str> = theirs.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(ours.len(), theirs.len());
    assert!(names.len() > 100);
    for ((name, mine), (their_name, their)) in ours.iter().zip(&theirs) {
        // Both keys are written from the same input; JSON writes some numbers of the timeline queries differently.
        assert_eq!(name.split(' ').next(), their_name.split(' ').next());
        assert_eq!(mine, their, "{name}");
    }
    assert_eq!(our_files, their_files);
    // The corpus reaches what it is meant to reach.
    let of = |name: &str| &ours.iter().find(|o| o.0 == name).expect("asked").1["data"];
    assert!(of("list false")["sessions"].as_array().expect("rows").len() > 10);
    assert_ne!(of("list false")["ingest"], json!([]));
    assert!(of("list false")["hiddenSpokes"].as_u64().expect("a count") > 0);
    assert!(
        of("search false deploy")["total"]
            .as_u64()
            .expect("a count")
            > 10
    );
    assert!(of("clear")["cleared"].as_u64().expect("a count") > 0);
}
