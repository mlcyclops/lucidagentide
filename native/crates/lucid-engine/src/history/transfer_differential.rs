// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Export and import against `desktop/session_transfer.ts`, run by bun on the same transcripts with the same
//! stand-in for the scanner: the history file byte for byte, what is refused and why, the blocks recorded, and the
//! transcripts an import writes.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use lucid_workspace::agent_folder::plain;
use serde_json::{Value, json};

use super::differential::Home;
use super::index::Index;
use super::list::omp_session_dir_name;
use super::portable::{self, Sanitizer};
use super::transfer::{self, Blocked, Export, Gate, Import, Verdict};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
const NOW: &str = "2026-05-06T07:08:09.010Z";
/// The stand-in scanner: a zero-width space is a finding, this word a dead scanner.
const FINDING: char = '\u{200b}';
const DEAD: &str = "kill-the-scanner";

const SCRIPT: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { readFileSync, writeFileSync, readdirSync, statSync } = await import("node:fs");
const { join, relative } = await import("node:path");
const repo = process.env.REPO;
const s = await import(join(repo, "desktop/sessions.ts"));
const x = await import(join(repo, "desktop/session_transfer.ts"));
const i = JSON.parse(readFileSync(process.env.INPUT, "utf8"));
s.__setSessionIndexStore(null);
let blocks = [];
const record = (b) => blocks.push(b);
const decide = async (text) => {
  if (text.includes(i.dead)) throw new Error("down");
  const bad = text.includes(i.finding);
  return { block: bad, failClosed: false, reason: bad ? "zero-width" : "clean", findings: bad ? [1] : [] };
};
const taken = () => { const b = blocks; blocks = []; return b; };
const files = (root) => {
  const out = [];
  const walk = (dir) => {
    for (const e of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
      const p = join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else out.push([relative(root, p), readFileSync(p, "utf8"), Math.floor(statSync(p).mtimeMs)]);
    }
  };
  try { walk(root); } catch {}
  return out;
};
const out = { exports: [], imports: [], cases: [], dirs: i.dirs.map((d) => x.ompSessionDirName(d, i.home)) };
for (const ask of i.exports) {
  const sources = [];
  for (const id of new Set(ask.ids)) {
    const file = s.sessionFilePath(id, i.root);
    if (file) sources.push({ id, content: readFileSync(file, "utf8") });
  }
  const r = await x.exportHistory(sources, { createdAt: i.now, appVersion: "1.2.3", project: ask.project, scope: ask.scope, marking: ask.marking, includeImages: ask.images, skipThrowaways: ask.skip, decide, record, home: i.home });
  out.exports.push({ result: r, blocks: taken() });
}
const whole = out.exports[0].result.file;
const edit = (change) => { const v = JSON.parse(whole); change(v); return x.asciiJson(v, 2) + "\n"; };
const first = (v) => v.sessions[0];
const rehashed = (change) => edit((v) => {
  change(v);
  v.manifest.sessions = v.sessions.map((q) => ({ id: q.id, sha256: x.sha256(x.asciiJson(q)), messages: q.messages.length }));
  v.manifest.payload_sha256 = x.sha256(x.asciiJson(v.sessions));
});
// The scanner's character as the arguments write it: an escape that is read back into the character.
const escaped = "\\u" + i.finding.charCodeAt(0).toString(16).padStart(4, "0");
const call = (v) => v.sessions.flatMap((q) => q.messages).flatMap((m) => m.parts).find((p) => p.type === "tool_call");
const cases = [
  ["as exported", whole],
  ["the same again", whole],
  ["compact", JSON.stringify(JSON.parse(whole)).replace(/[\u007f-\uffff]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"))],
  ["crlf", whole.replace(/\n/g, "\r\n")],
  ["not ascii", whole + "é"],
  ["not json", whole.slice(0, -3)],
  ["no object", "[]"],
  ["other format", edit((v) => { v.format = "lucid-history/2"; })],
  ["a number format", edit((v) => { v.format = 7; })],
  ["extra key", edit((v) => { v.manifest.extra = 1; })],
  ["bad marking", edit((v) => { v.manifest.marking = 1; })],
  ["bad date", edit((v) => { v.manifest.created_at = "yesterday"; })],
  ["bad scope", edit((v) => { v.manifest.scope = { kind: "all" }; })],
  ["images undeclared", edit((v) => { v.manifest.include_images = false; })],
  ["bad payload hash", edit((v) => { v.manifest.payload_sha256 = "x"; })],
  ["other payload hash", edit((v) => { v.manifest.payload_sha256 = "0".repeat(64); })],
  ["bad list", edit((v) => { v.manifest.sessions[0].messages = 1.5; })],
  ["count", edit((v) => { v.manifest.session_count += 1; })],
  ["bad id", edit((v) => { first(v).id = "../up"; })],
  ["bad time", edit((v) => { first(v).created_at = "../../2026-01-01"; })],
  ["twice", edit((v) => { v.sessions[1] = first(v); })],
  ["foreign part", edit((v) => { first(v).messages[0].parts.push({ type: "file", path: "/etc" }); })],
  ["changed text", edit((v) => { first(v).title += "!"; })],
  ["escaped in an argument", rehashed((v) => { call(v).arguments = `{"a":["${escaped}"]}`; })],
  ["escaped in an argument's name", rehashed((v) => { call(v).arguments = `{"${escaped}":1}`; })],
  ["a finding in the project", rehashed((v) => { v.manifest.project = i.finding; })],
  ["a finding in the app", rehashed((v) => { v.manifest.app = i.finding; })],
  ["a finding in the app's version", rehashed((v) => { v.manifest.app_version = i.finding; })],
  ["device names", rehashed((v) => { ["NUL", "CON", "COM1", "LPT1"].forEach((n, k) => { v.sessions[k].id = n; }); })],
];
for (const [name, text] of cases) {
  const r = await x.importHistory(text, { cwd: i.other, root: i.importRoot + (name === "device names" ? "-devices" : ""), decide, record, now: () => i.now, home: i.home });
  out.cases.push({ name, text, result: r, blocks: taken() });
}
// A session that is there under its id with other content, and a scanner that dies on the way in.
const written = files(i.importRoot);
writeFileSync(join(i.importRoot, written[0][0]), readFileSync(join(i.importRoot, written[0][0]), "utf8").replace(/"session_sha256":"[0-9a-f]+"/, '"session_sha256":"0"'));
for (const [name, text, dead] of [["conflict", whole, false], ["dead scanner", whole, true]]) {
  const r = await x.importHistory(text, { cwd: i.other, root: i.importRoot + (dead ? "-dead" : ""), decide: dead ? async () => { throw new Error("down"); } : decide, record, now: () => i.now, home: i.home });
  out.cases.push({ name, text, result: r, blocks: taken() });
}
out.written = files(i.importRoot);
out.devices = files(i.importRoot + "-devices");
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
process.exit(0);
"#;

fn stand_in(text: &str) -> Verdict {
    if text.contains(DEAD) {
        Verdict::Unavailable {
            reason: "down".to_owned(),
        }
    } else if text.contains(FINDING) {
        Verdict::Findings {
            reason: "zero-width".to_owned(),
            count: 1,
        }
    } else {
        Verdict::Clean
    }
}

fn line(value: &Value) -> String {
    format!("{value}\n")
}

fn message(role: &str, content: &Value) -> String {
    line(
        &json!({ "type": "message", "timestamp": "2026-01-02T03:04:05.678Z", "message": { "role": role, "content": content } }),
    )
}

/// The transcripts, by session id.
fn corpus(root: &Path, cwd: &str, home: &str) -> Vec<String> {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
    let long = format!("{}🚀 tail", "x".repeat(70_000));
    let header = |id: &str| {
        line(
            &json!({ "type": "session", "version": 3, "id": id, "timestamp": "2026-01-02T03:04:00.000Z", "cwd": cwd }),
        )
    };
    let everything = [
        header("s-all"),
        line(&json!({ "type": "model_change", "model": "anthropic/claude-x" })),
        message("user", &json!(format!("<user-profile>p</user-profile>\nFix {home}/notes and {home}x, password: hunter2-long\r\n\u{1}ünï 🚀"))),
        message("user", &json!([{ "type": "text", "text": "look" }, { "type": "image", "mimeType": "image/png", "data": png }, { "type": "image", "mimeType": "image/gif", "data": png }])),
        line(&json!({ "type": "message", "message": { "role": "assistant", "provider": "p", "model": "m", "timestamp": 1_767_300_000_123.5_f64, "content": [
            { "type": "thinking", "thinking": "hm" },
            { "type": "text", "text": "done api_key=abc123def" },
            { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "b": [1.5, 1e21, -0.0, 12], "10": null, "2": true, "a": { "z": "é", "path": home } } },
        ] } })),
        line(&json!({ "type": "message", "message": { "role": "toolResult", "toolCallId": "c1", "toolName": "bash", "isError": true, "content": [{ "type": "text", "text": long }] } })),
        "not json\n".to_owned(),
    ]
    .concat();
    // Half a character, as a text cut in the middle of one is written.
    let half = [
        header("s-half"),
        message("user", &json!("cut HALF")),
        message(
            "assistant",
            &json!([{ "type": "toolCall", "id": "c", "name": "n", "arguments": { "k": "HALF" } }]),
        ),
    ]
    .concat()
    .replace("HALF", r"a\ud800b");
    let plain = [header("s-plain"), message("user", &json!("hello"))].concat();
    let ingest = [
        header("s-ingest"),
        message(
            "user",
            &json!(format!("{}text", super::text::EXTRACT_SYSTEM)),
        ),
    ]
    .concat();
    let hidden = [
        header("s-hidden"),
        message("user", &json!("zero\u{200b}width")),
    ]
    .concat();
    let spelled = [header("../bad id"), message("user", &json!("x"))].concat();
    let empty = header("s-empty");
    let untimed = [
        line(&json!({ "type": "session", "id": "s-untimed", "timestamp": "nonsense", "cwd": cwd })),
        line(&json!({ "type": "message", "message": { "role": "user", "content": "when" } })),
    ]
    .concat();
    let dying = [header("s-dying"), message("user", &json!(DEAD))].concat();
    let files = [
        ("s-all", everything),
        ("s-half", half),
        ("s-plain", plain),
        ("s-ingest", ingest),
        ("s-hidden", hidden),
        ("s-spelled", spelled),
        ("s-empty", empty),
        ("s-untimed", untimed),
        ("s-dying", dying),
    ];
    files
        .into_iter()
        .map(|(id, text)| {
            let path = root.join("-work").join(format!("0_{id}.jsonl"));
            fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            fs::write(&path, text).expect("written");
            format!("0_{id}.jsonl")
        })
        .collect()
}

fn blocks_json(blocks: &[Blocked]) -> Value {
    blocks
        .iter()
        .map(|b| {
            let mut told = json!({ "tool": b.tool, "severity": b.severity, "findings": b.findings, "reason": b.reason });
            if let Some(id) = &b.session_id {
                told["sessionId"] = json!(id);
            }
            told
        })
        .collect()
}

fn listing(root: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.map(|e| e.expect("an entry")) {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let at = entry.metadata().expect("there").modified().expect("dated");
            let ms = at
                .duration_since(SystemTime::UNIX_EPOCH)
                .expect("since")
                .as_millis();
            let name = path.strip_prefix(root).expect("under the root");
            out.push(json!([
                name.to_string_lossy(),
                fs::read_to_string(&path).expect("read"),
                u64::try_from(ms).expect("small"),
            ]));
        }
    }
    out.sort_by_key(|row| row[0].as_str().map(str::to_owned));
    out
}

#[test]
#[expect(clippy::too_many_lines, reason = "one round trip through both sides")]
fn history_files_match_the_typescript_engine() {
    let home = Home(std::env::temp_dir().join(format!("lucid-transfer-{}", std::process::id())));
    let _ = fs::remove_dir_all(&home.0);
    fs::create_dir_all(home.0.join("work")).expect("a temporary folder");
    // As a user's folders are named: on Windows without the `\\?\` that `canonicalize` puts before them.
    let at = PathBuf::from(plain(
        fs::canonicalize(&home.0)
            .expect("there")
            .to_string_lossy()
            .into_owned(),
    ));
    let user = at.to_string_lossy().into_owned();
    let cwd = at.join("work").to_string_lossy().into_owned();
    let other = at.join("elsewhere").to_string_lossy().into_owned();
    let root = at.join("sessions");
    let ids = corpus(&root, &cwd, &user);

    let without_dead: Vec<&String> = ids.iter().filter(|id| !id.contains("dying")).collect();
    let exports = json!([
        { "ids": without_dead, "project": "my work!", "scope": { "kind": "project" }, "marking": " CUI//X ", "images": true, "skip": true },
        { "ids": without_dead, "project": "..", "scope": { "kind": "lane", "lane": format!("Scout {user}") }, "marking": "", "images": false, "skip": false },
        { "ids": [ids[4], "unknown"], "project": "p", "scope": { "kind": "sessions" }, "marking": "", "images": false, "skip": false },
        { "ids": ["unknown"], "project": "p", "scope": { "kind": "sessions" }, "marking": "", "images": false, "skip": false },
        { "ids": ids, "project": "p", "scope": { "kind": "sessions" }, "marking": "", "images": false, "skip": false },
        { "ids": ids, "project": "p", "scope": { "kind": "sessions" }, "marking": "two\nlines", "images": false, "skip": false },
    ]);
    let dirs = [
        cwd,
        user.clone(),
        // Windows takes no `:` in the name of a folder.
        format!("{user}/a/b{}c", if cfg!(windows) { '-' } else { ':' }),
        "/opt/lucid/none".to_owned(),
    ];
    let input = json!({
        "root": root, "home": user, "other": other, "importRoot": at.join("in-ts"), "now": NOW,
        "finding": FINDING.to_string(), "dead": DEAD, "exports": exports, "dirs": dirs,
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
    // JSON.stringify writes the half characters as escapes, which the marked reading keeps.
    let theirs =
        portable::parse(&fs::read_to_string(&output_path).expect("written")).expect("JSON");

    let index = Index::default();
    let sanitizer = Sanitizer { home: user };
    let blocks = RefCell::new(Vec::new());
    let record = |b: &Blocked| blocks.borrow_mut().push(b.clone());
    let gate = Gate {
        scan: &stand_in,
        record: &record,
    };
    let taken = || blocks_json(&blocks.borrow_mut().split_off(0));

    for (ask, their) in exports
        .as_array()
        .expect("asks")
        .iter()
        .zip(theirs["exports"].as_array().expect("answers"))
    {
        let ids: Vec<String> = serde_json::from_value(ask["ids"].clone()).expect("ids");
        let mine = transfer::export(
            &index,
            &root,
            &Export {
                ids: &ids,
                kind: ask["scope"]["kind"].as_str().expect("a kind"),
                lane: ask["scope"]["lane"].as_str(),
                marking: ask["marking"].as_str().expect("a marking"),
                include_images: ask["images"] == true,
                skip_throwaways: ask["skip"] == true,
                created_at: NOW,
                app_version: "1.2.3",
                project: ask["project"].as_str().expect("a project"),
            },
            &sanitizer,
            &gate,
        );
        assert_eq!(mine, their["result"], "{ask}");
        assert_eq!(taken(), their["blocks"], "{ask}");
    }
    let first = &theirs["exports"][0]["result"];
    assert_eq!(first["exported"], 4);
    let file = first["file"].as_str().expect("a file");
    for wanted in [
        r"a\ud800b",
        "[redacted]",
        "~/notes",
        "characters kept",
        "image/png",
        r"\ud83d\ude80",
    ] {
        assert!(file.contains(wanted), "{wanted}");
    }

    let their_dirs: Vec<String> = serde_json::from_value(theirs["dirs"].clone()).expect("names");
    let our_dirs: Vec<String> = dirs
        .iter()
        .map(|d| omp_session_dir_name(Path::new(d), &at, &std::env::temp_dir()))
        .collect();
    assert_eq!(our_dirs, their_dirs);

    let ours_root = at.join("in-rs");
    let dir_name = omp_session_dir_name(Path::new(&other), &at, &std::env::temp_dir());
    let to = Import {
        cwd: &other,
        dir_name: &dir_name,
        imported_at: NOW,
    };
    let cases = theirs["cases"].as_array().expect("cases");
    assert!(cases.len() > 20);
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let text = case["text"].as_str().expect("a file");
        if name == "conflict" {
            let listed = listing(&ours_root);
            let path = ours_root.join(listed[0][0].as_str().expect("a path"));
            let content = fs::read_to_string(&path).expect("read");
            let at = content.find(r#""session_sha256":""#).expect("marked") + 18;
            fs::write(&path, format!("{}0{}", &content[..at], &content[at + 64..]))
                .expect("written");
        }
        let into = match name {
            "dead scanner" => at.join("in-rs-dead"),
            "device names" => at.join("in-rs-devices"),
            _ => ours_root.clone(),
        };
        let dead = |_: &str| Verdict::Unavailable {
            reason: "down".to_owned(),
        };
        let gate = Gate {
            scan: if name == "dead scanner" {
                &dead
            } else {
                &stand_in
            },
            record: &record,
        };
        let mine = transfer::import(&Index::default(), &into, text, &to, &sanitizer, &gate);
        assert_eq!(mine, case["result"], "{name}");
        assert_eq!(taken(), case["blocks"], "{name}");
    }
    assert_eq!(
        cases[0]["result"]["imported"].as_array().map(Vec::len),
        Some(4)
    );
    assert_eq!(
        cases[1]["result"]["skipped"].as_array().map(Vec::len),
        Some(4)
    );

    // The one file rewritten for the conflict is dated by the time of that write.
    let undated = |rows: &[Value]| -> Vec<Value> { rows.iter().skip(1).cloned().collect() };
    let written = theirs["written"].as_array().expect("files");
    let ours = listing(&ours_root);
    assert_eq!(undated(&ours), undated(written));
    assert_eq!(ours[0][1], written[0][1]);
    assert!(!at.join("in-rs-dead").exists());
    // A session named as a device of Windows is a file as any other there too: it is written, and read back.
    let devices = theirs["devices"].as_array().expect("files");
    assert_eq!(devices.len(), 4);
    let ours = at.join("in-rs-devices");
    assert_eq!(listing(&ours), *devices);
    for id in ["NUL", "CON", "COM1", "LPT1"] {
        assert!(Index::default().find(id, &ours).is_some(), "{id}");
    }
}
