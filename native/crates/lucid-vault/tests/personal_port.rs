// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The ports of `unzip.ts`, `import_adapters.ts`, `importer.ts`, `vault_export.ts` and `loadExportData`, with the
//! cases of their TypeScript tests. Imports ask the real scanner sidecar of this checkout. Made-up data, temporary
//! folders.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;
mod personal_zip;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::Scratch;
use lucid_base::scanner_sidecar::{Limits, Scanner};
use lucid_vault::personal::adapters::{
    Conversation, Message, Role, Vendor, clean_grok_text, detect_vendor, grok_time_ms,
    is_conversation_shard, merge_conversation_shards, parse_export,
};
use lucid_vault::personal::distiller::Extractor;
use lucid_vault::personal::export::{
    AuditEvent, Designation, audit_line, build_cui_archive, build_vault, export_audit_fields,
    is_safe_url, locale_compare,
};
use lucid_vault::personal::importer::{
    Options, SCANNER_WAIT, Summary, Tick, estimate, gather, imported, load_export_data,
};
use lucid_vault::personal::ops::Scope;
use lucid_vault::personal::unzip::{
    ZipError, list_zip_entries, read_all_zip_entries, read_zip_entries_matching, read_zip_entry,
};
use lucid_vault::personal::{Graph, Text, Value, Which, json};
use personal_zip::zip;
use sha2::{Digest, Sha256};

const NOW: &str = "2026-06-19T00:00:00.000Z";

fn value(json_text: &str) -> Value {
    json::parse(json_text.as_bytes()).unwrap()
}

// ── zip ──────────────────────────────────────────────────────────────────────

#[test]
fn shards_are_taken_out_of_a_zip_by_basename() {
    let archive = zip(&[
        ("export/conversations-000.json", b"[0]", 8),
        ("export/conversation_asset_file_names.json", b"{}", 0),
        ("export/conversations-001.json", b"[1]", 0),
        ("export/user.json", b"{}", 8),
    ]);
    let got = read_zip_entries_matching(&archive, is_conversation_shard).unwrap();
    let got: Vec<(&str, &[u8])> = got
        .iter()
        .map(|e| (e.name.as_str(), e.data.as_slice()))
        .collect();
    assert_eq!(
        got,
        [
            ("conversations-000.json", b"[0]".as_slice()),
            ("conversations-001.json", b"[1]".as_slice())
        ]
    );
}

#[test]
fn one_entry_is_found_by_basename_ignoring_case() {
    let body = r#"[{"mapping":{}}]"#;
    let archive = zip(&[("ChatGPT export/conversations.json", body.as_bytes(), 8)]);
    for name in ["conversations.json", "ConVeRsAtIoNs.JsOn"] {
        assert_eq!(
            read_zip_entry(&archive, name).unwrap().unwrap(),
            body.as_bytes()
        );
    }
    assert_eq!(read_zip_entry(&archive, "nope.json").unwrap(), None);
    let stored = zip(&[("MyActivity.json", b"[]", 0)]);
    assert_eq!(
        list_zip_entries(&stored).unwrap()[0].name,
        "MyActivity.json"
    );
    assert_eq!(
        read_zip_entry(&stored, "MyActivity.json").unwrap().unwrap(),
        b"[]"
    );
    assert_eq!(
        read_zip_entry(b"not a zip at all", "x"),
        Err(ZipError::NotZip)
    );
}

#[test]
fn a_package_is_read_whole_and_a_lying_header_fails() {
    let archive = zip(&[
        ("dir/", b"", 0),
        ("dir/a.txt", b"hello hello hello", 8),
        ("b", b"", 8),
    ]);
    let all = read_all_zip_entries(&archive, 100, None).unwrap();
    let names: Vec<&str> = all.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["dir/a.txt", "b"]);
    assert_eq!(all[0].data, b"hello hello hello");
    assert!(
        matches!(read_all_zip_entries(&archive, 5, None), Err(ZipError::Refused(m)) if m.contains("5-byte limit"))
    );
    assert!(
        matches!(read_all_zip_entries(&archive, 100, Some(2)), Err(ZipError::Refused(m)) if m == "too many entries (3)")
    );

    // The declared size is smaller than what the data inflates to.
    let mut lying = zip(&[("a", &[b'x'; 4096], 8)]);
    let directory = lying
        .windows(4)
        .position(|w| w == 0x0201_4b50_u32.to_le_bytes())
        .unwrap();
    lying[directory + 24..directory + 28].copy_from_slice(&10_u32.to_le_bytes());
    assert_eq!(
        read_all_zip_entries(&lying, 1 << 20, None),
        Err(ZipError::Inflate)
    );
}

#[test]
fn a_damaged_zip_gives_an_error_and_no_panic() {
    let archive = zip(&[("conversations.json", "[1,2,3]".repeat(50).as_bytes(), 8)]);
    for end in 0..archive.len() {
        let _ = read_zip_entry(&archive[..end], "conversations.json");
        let _ = read_all_zip_entries(&archive[..end], 1 << 20, None);
    }
    for at in 0..archive.len() {
        let mut bent = archive.clone();
        bent[at] ^= 0xFF;
        let _ = list_zip_entries(&bent);
        let _ = read_zip_entries_matching(&bent, |_| true);
        let _ = read_all_zip_entries(&bent, 1 << 20, None);
    }
}

// ── adapters ─────────────────────────────────────────────────────────────────

const CHATGPT: &str = r#"[{"title":"Stack chat","mapping":{
  "root":{"id":"root","message":null,"parent":null,"children":["a"]},
  "a":{"id":"a","message":{"author":{"role":"user"},"create_time":2,"content":{"content_type":"text","parts":["I prefer Rust and I like vim"]}}},
  "b":{"id":"b","message":{"author":{"role":"assistant"},"create_time":3,"content":{"content_type":"text","parts":["Great choices."]}}},
  "sys":{"id":"sys","message":{"author":{"role":"system"},"content":{"content_type":"text","parts":["you are"]}}}
}}]"#;

const CLAUDE: &str = r#"[{"name":"Infra chat","chat_messages":[
  {"sender":"human","text":"I use Kubernetes and I decided to go with Postgres","content":[{"type":"text","text":"ignored when text present"}]},
  {"sender":"assistant","text":"Noted."},
  {"sender":"human","text":"","content":[{"type":"text","text":"My goal is to ship v1"}]}
]}]"#;

fn conversations(export: &str) -> Vec<Conversation> {
    parse_export(&value(export), None).unwrap().conversations
}

fn texts(conversation: &Conversation) -> Vec<(Role, String)> {
    conversation
        .messages
        .iter()
        .map(|m| (m.role, m.text.as_str().unwrap().to_owned()))
        .collect()
}

#[test]
fn the_vendors_are_told_apart() {
    assert_eq!(detect_vendor(&value(CHATGPT)), Some(Vendor::OpenAi));
    assert_eq!(detect_vendor(&value(CLAUDE)), Some(Vendor::Anthropic));
    assert_eq!(detect_vendor(&value(r#"[{"foo":1}]"#)), None);
    assert_eq!(detect_vendor(&value(r#"{"not":"an array"}"#)), None);
    let error = parse_export(&value(r#"[{"random":"object"}]"#), None).unwrap_err();
    assert!(error.starts_with("Unrecognized export"));
}

#[test]
fn chatgpt_and_claude_are_reshaped() {
    let openai = conversations(CHATGPT);
    assert_eq!(
        texts(&openai[0]),
        [
            (Role::User, "I prefer Rust and I like vim".into()),
            (Role::Assistant, "Great choices.".into())
        ]
    );
    let claude = conversations(CLAUDE);
    let user: Vec<_> = texts(&claude[0])
        .into_iter()
        .filter(|(r, _)| *r == Role::User)
        .collect();
    assert_eq!(user.len(), 2);
    assert_eq!(user[1].1, "My goal is to ship v1");
    let voice = r#"[{"title":"Voice chat","mapping":{"u":{"message":{"author":{"role":"user"},"create_time":1,
      "content":{"content_type":"multimodal_text","parts":[
        {"content_type":"audio_transcription","direction":"in","text":"I prefer kayaking on weekends"},
        {"content_type":"audio_asset_pointer","asset_pointer":"file-x"}]}}}}}]"#;
    assert_eq!(
        texts(&conversations(voice)[0])[0].1,
        "I prefer kayaking on weekends"
    );
}

#[test]
fn gemini_prompts_lose_their_verb() {
    let gemini = value(
        r#"[{"header":"Gemini Apps","title":"Prompted: I prefer dark mode and I use Rust","time":"t1"},
            {"header":"Search","title":"shoes","time":"t2"}]"#,
    );
    let parsed = parse_export(&gemini, None).unwrap();
    assert_eq!(parsed.vendor, Vendor::Gemini);
    assert_eq!(parsed.conversations.len(), 1);
    assert_eq!(
        texts(&parsed.conversations[0]),
        [(Role::User, "I prefer dark mode and I use Rust".into())]
    );
}

#[test]
fn shards_are_named_and_merged() {
    for name in [
        "conversations.json",
        "conversations-000.json",
        "conversations-12.json",
        "ChatGPT/CONVERSATIONS-001.JSON",
    ] {
        assert!(is_conversation_shard(name), "{name}");
    }
    for name in [
        "conversation_asset_file_names.json",
        "MyActivity.json",
        "conversations-abc.json",
        "conversations-.json",
    ] {
        assert!(!is_conversation_shard(name), "{name}");
    }
    let shards = [
        r#"[{"a":1},{"a":2}]"#,
        "null",
        r#"[{"a":3}]"#,
        r#"{"not":"array"}"#,
    ];
    let merged = merge_conversation_shards(shards.map(value));
    assert_eq!(Value::Array(merged), value(r#"[{"a":1},{"a":2},{"a":3}]"#));
    assert_eq!(merge_conversation_shards([]).len(), 0);
}

const GROK: &str = r#"{"conversations":[
 {"conversation":{"id":"c1","title":"Rust chat"},"responses":[
   {"response":{"_id":"r3","sender":"ASSISTANT","model":"grok-3","create_time":{"$date":{"$numberLong":"1700000002000"}},
     "message":"Sure. <grok:render type=\"render_inline_citation\"><argument name=\"citation_id\">1</argument></grok:render>Use cargo."}},
   {"response":{"_id":"r1","sender":"human","model":"grok-3","create_time":{"$date":{"$numberLong":"1700000001000"}},"message":"How do I build Rust?"}},
   {"response":{"_id":"r2","sender":"assistant","create_time":{"$date":{"$numberLong":"1700000003000"}},"message":"   "}},
   {"response":{"_id":"r5","sender":"assistant","create_time":"2023-11-14T22:13:25.000Z","message":"Tie reply"}},
   {"response":{"_id":"r6","sender":"human","create_time":"2023-11-14T22:13:25.000Z","message":"Tie question"}}]},
 {"conversation":{"id":"c2","title":"Nothing said"},"responses":[{"response":{"_id":"x","sender":"human","message":""}}]},
 {"conversation":{"id":"c3","title":""},"responses":[{"response":{"_id":"a1","sender":"human","create_time":"2023-11-14T22:13:25.000Z",
   "message":"<xaiArtifact artifact_id=\"9\" title=\"notes.md\">Artifact body</xaiArtifact>"}}]}
],"projects":[],"tasks":[],"media_posts":[]}"#;

#[test]
fn grok_is_read_in_time_order() {
    let grok = value(GROK);
    assert_eq!(detect_vendor(&grok), Some(Vendor::Grok));
    assert_eq!(
        detect_vendor(&value(r#"{"conversations":[],"projects":[]}"#)),
        Some(Vendor::Grok)
    );
    assert_eq!(
        detect_vendor(&value(r#"{"conversations":[{"title":"no responses"}]}"#)),
        None
    );
    assert_eq!(detect_vendor(&value(r#"{"foo":1}"#)), None);
    let parsed = parse_export(&grok, None).unwrap();
    assert_eq!(parsed.conversations.len(), 2);
    let [rust, artifact] = [&parsed.conversations[0], &parsed.conversations[1]];
    assert_eq!(rust.title, "Rust chat");
    assert_eq!(
        texts(rust),
        [
            (Role::User, "How do I build Rust?".into()),
            (Role::Assistant, "Sure. Use cargo.".into()),
            (Role::User, "Tie question".into()),
            (Role::Assistant, "Tie reply".into()),
        ]
    );
    assert_eq!(artifact.title, "Untitled");
    assert_eq!(texts(artifact), [(Role::User, "Artifact body".into())]);
    let hinted = parse_export(&value(r#"[{"mapping":{}}]"#), Some(Vendor::Grok)).unwrap_err();
    assert!(hinted.contains("Grok export"));
}

#[test]
fn grok_times_and_cards() {
    let times = [
        (
            r#"{"$date":{"$numberLong":"1700000001000"}}"#,
            1_700_000_001_000.0,
        ),
        (
            r#"{"$date":"2023-11-14T22:13:25.000Z"}"#,
            1_700_000_005_000.0,
        ),
        (r#""2023-11-14T22:13:25.000Z""#, 1_700_000_005_000.0),
        (r#""1700000001000""#, 1_700_000_001_000.0),
        ("42", 42.0),
        (r#""not a date""#, 0.0),
        ("null", 0.0),
    ];
    for (input, ms) in times {
        assert!(
            (grok_time_ms(&value(input)) - ms).abs() < f64::EPSILON,
            "{input}"
        );
    }
    for (input, out) in [
        ("a<grok:render type=\"x\">card</grok:render>b", "ab"),
        ("a<grok:render type=\"x\"/>b", "ab"),
        ("<xaiArtifact title=\"t\">\ncode\n</xaiArtifact>", "code"),
    ] {
        assert_eq!(clean_grok_text(&input.into()), out);
    }
}

// ── import ───────────────────────────────────────────────────────────────────

fn environment() -> HashMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| k != "LUCID_SCANNER_DIR" && k != "LUCID_SCANNER_BESIDE")
        .collect()
}

fn scanner(env: HashMap<String, String>) -> Scanner {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    Scanner::new(env, repo.to_string_lossy(), Limits::default())
}

/// A scanner whose sidecar ends as soon as it starts.
fn dead_scanner(s: &Scratch) -> Scanner {
    fs::write(s.0.join("server.py"), "raise SystemExit(3)\n").unwrap();
    let mut env = environment();
    env.insert(
        "LUCID_SCANNER_DIR".into(),
        s.0.to_string_lossy().into_owned(),
    );
    scanner(env)
}

fn said(texts: &[&str]) -> Vec<Conversation> {
    vec![Conversation {
        title: "c".into(),
        messages: texts
            .iter()
            .map(|&t| Message {
                role: Role::User,
                text: t.into(),
            })
            .collect(),
    }]
}

static NOTHING_DONE: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);

fn options<'a>(extractor: &'a Extractor<'a>, cancel: Option<&'a AtomicBool>) -> Options<'a> {
    Options {
        vendor: Vendor::OpenAi,
        scope: Scope::Work,
        extractor,
        max_messages: None,
        cancel,
        halt: None,
        scanner_wait: SCANNER_WAIT,
        done: &NOTHING_DONE,
    }
}

fn import(
    graph: &mut Graph,
    scanner: &Scanner,
    said: &[Conversation],
    options: &Options<'_>,
) -> (Summary, Vec<Tick>) {
    let mut ticks = Vec::new();
    let run = gather(scanner, said, options, |t| ticks.push(t));
    let summary = run.remember(graph).unwrap();
    (summary, ticks)
}

fn statements(graph: &Graph) -> Vec<String> {
    graph
        .facts
        .iter()
        .map(|f| f.statement().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_clean_export_teaches_from_user_messages_only() {
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = conversations(CHATGPT);
    let (summary, _) = import(
        &mut graph,
        &scanner(environment()),
        &said,
        &options(&heuristic, None),
    );
    assert_eq!(summary.messages, 1);
    assert!(summary.learned >= 2);
    assert_eq!(graph.facts.len(), summary.learned);
    assert!(
        graph
            .facts
            .iter()
            .all(|f| f.source_session_id().unwrap() == "import:openai")
    );
    assert_eq!(
        graph.facts[0].source_run_id().unwrap(),
        &Text::from("import:openai:0")
    );
}

#[test]
fn a_poisoned_message_teaches_nothing_and_the_rest_is_imported() {
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = said(&[
        "I prefer dark mode",
        "I like tea but \u{200b} hidden here",
        "I use Docker",
    ]);
    let (summary, _) = import(
        &mut graph,
        &scanner(environment()),
        &said,
        &options(&heuristic, None),
    );
    assert_eq!((summary.messages, summary.blocked), (3, 1));
    assert!(summary.learned >= 2);
    assert!(!statements(&graph).iter().any(|s| s.contains("tea")));
}

#[test]
fn a_dead_scanner_fails_the_import_and_blocks_nothing() {
    let s = Scratch::new("personal-dead-scanner");
    let mut graph = Graph::new(Which::Main);
    let asked = AtomicBool::new(false);
    let model = |_: &str, _: &str| {
        asked.store(true, Ordering::Relaxed);
        Some(r#"[{"kind":"user:skill","entity":"rust","statement":"Uses Rust"}]"#.to_owned())
    };
    let extractor = Extractor::Model(&model);
    let said = said(&["I prefer dark mode", "I use Docker"]);
    let scanner = dead_scanner(&s);
    let options = Options {
        scanner_wait: Duration::from_millis(1500),
        ..options(&extractor, None)
    };
    let run = gather(&scanner, &said, &options, |_| {});
    assert!(run.failure().unwrap().contains("did not answer"));
    let summary = run.remember(&mut graph).unwrap();
    assert_eq!(
        (summary.messages, summary.learned, summary.blocked),
        (0, 0, 0)
    );
    assert_eq!(graph, Graph::new(Which::Main));
    assert!(
        !asked.load(Ordering::Relaxed),
        "nothing is sent to a model without a scan"
    );
}

// ── a scanner that is slow to answer ─────────────────────────────────────────

/// Starts after `__START__` seconds. A text with HANG-ONCE gets no answer the first time, one with HANG-ALWAYS
/// none until a file `healed` lies beside the program.
const STAND_IN: &str = r#"import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
def there(name): return os.path.exists(os.path.join(here, name))
time.sleep(__START__)
for line in sys.stdin:
    request = json.loads(line)
    if "HANG-ALWAYS" in request["text"] and not there("healed"):
        time.sleep(600)
    if "HANG-ONCE" in request["text"] and not there("hung"):
        open(os.path.join(here, "hung"), "w").close()
        time.sleep(600)
    print(json.dumps({"id": request["id"], "findings": [], "scanner_version": "stand-in"}), flush=True)
"#;

/// A client of the stand-in that gives a scan one second, as the five of the product are too few on a slow
/// computer.
fn stand_in(s: &Scratch, start_seconds: &str) -> Scanner {
    fs::write(
        s.0.join("server.py"),
        STAND_IN.replace("__START__", start_seconds),
    )
    .unwrap();
    let mut env = environment();
    env.insert(
        "LUCID_SCANNER_DIR".into(),
        s.0.to_string_lossy().into_owned(),
    );
    let limits = Limits {
        timeout: Duration::from_secs(1),
        ..Limits::default()
    };
    Scanner::new(env, s.0.to_string_lossy(), limits)
}

const THREE: [&str; 3] = [
    "I prefer Rust",
    "HANG-ALWAYS I like vim",
    "I use Kubernetes",
];

#[test]
fn an_import_waits_for_a_scanner_that_is_still_starting() {
    let s = Scratch::new("personal-slow-scanner");
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = said(&["I prefer Rust", "I use Kubernetes"]);
    let run = gather(
        &stand_in(&s, "2.5"),
        &said,
        &options(&heuristic, None),
        |_| {},
    );
    assert_eq!(run.failure(), None);
    let summary = run.remember(&mut graph).unwrap();
    assert_eq!((summary.messages, summary.blocked), (2, 0));
    assert!(summary.learned >= 2);
}

#[test]
fn the_wait_for_the_first_answer_can_be_stopped() {
    let s = Scratch::new("personal-stopped-wait");
    let heuristic = Extractor::Heuristic;
    let said = said(&["I prefer Rust"]);
    let cancel = AtomicBool::new(false);
    let scanner = stand_in(&s, "600");
    let started = std::time::Instant::now();
    let run = std::thread::scope(|threads| {
        // Set when the first tick says the run is under way.
        let (begun, waiting) = std::sync::mpsc::channel();
        let cancel = &cancel;
        threads.spawn(move || {
            waiting.recv().unwrap();
            cancel.store(true, Ordering::Relaxed);
        });
        gather(
            &scanner,
            &said,
            &options(&heuristic, Some(cancel)),
            move |_| {
                let _ = begun.send(());
            },
        )
    });
    let summary = run.summary();
    assert!(summary.cancelled);
    assert_eq!((summary.messages, summary.blocked), (0, 0));
    assert_eq!(run.failure(), None);
    assert!(started.elapsed() < Duration::from_secs(45), "{started:?}");
}

#[test]
fn a_scan_without_an_answer_is_tried_once_more() {
    let s = Scratch::new("personal-hung-once");
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = said(&["I prefer Rust", "HANG-ONCE I like vim", "I use Kubernetes"]);
    let run = gather(
        &stand_in(&s, "0"),
        &said,
        &options(&heuristic, None),
        |_| {},
    );
    assert_eq!(run.failure(), None);
    let summary = run.remember(&mut graph).unwrap();
    assert_eq!((summary.messages, summary.blocked), (3, 0));
    assert!(statements(&graph).join(" ").contains("vim"));
}

#[test]
fn a_second_scan_without_an_answer_stops_the_import_and_the_same_file_adds_only_the_rest() {
    let s = Scratch::new("personal-hung-twice");
    let scanner = stand_in(&s, "0");
    let mut graph = Graph::new(Which::Main);
    let asked = std::sync::Mutex::new(Vec::new());
    let model = |_: &str, user: &str| {
        let mut asked = asked.lock().unwrap();
        asked.push(user.to_owned());
        Some(format!(
            r#"[{{"kind":"user:skill","entity":"thing {n}","statement":"Said {n}"}}]"#,
            n = asked.len()
        ))
    };
    let extractor = Extractor::Model(&model);
    let said = said(&THREE);
    let import = |graph: &mut Graph| {
        let done = imported(graph, Vendor::OpenAi, Scope::Work);
        let options = Options {
            scanner_wait: Duration::from_millis(1500),
            done: &done,
            ..options(&extractor, None)
        };
        let run = gather(&scanner, &said, &options, |_| {});
        let failure = run.failure().map(str::to_owned);
        (run.remember(graph).unwrap(), failure)
    };

    let (first, failure) = import(&mut graph);
    assert_eq!((first.messages, first.learned, first.blocked), (1, 1, 0));
    assert!(failure.unwrap().contains("stopped answering"));
    // Nothing unscanned reaches the model.
    assert_eq!(*asked.lock().unwrap(), [THREE[0]]);

    fs::write(s.0.join("healed"), "").unwrap();
    asked.lock().unwrap().clear();
    let (again, failure) = import(&mut graph);
    assert_eq!(failure, None);
    assert_eq!((again.messages, again.learned, again.blocked), (2, 2, 0));
    // What was imported is not asked about again.
    assert_eq!(*asked.lock().unwrap(), [THREE[1], THREE[2]]);
    assert_eq!(graph.facts.len(), 3);
}

#[test]
fn the_cap_counts_what_it_leaves_out() {
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = said(&[
        "I like thing0",
        "I like thing1",
        "I like thing2",
        "I like thing3",
        "I like thing4",
    ]);
    let mut capped = options(&heuristic, None);
    capped.max_messages = Some(2);
    let (summary, ticks) = import(&mut graph, &scanner(environment()), &said, &capped);
    assert_eq!((summary.messages, summary.skipped), (2, 3));
    assert!(ticks.iter().all(|t| t.total_messages == 2));
}

#[test]
fn ticks_count_up_and_facts_are_linked() {
    let mut graph = Graph::new(Which::Main);
    let heuristic = Extractor::Heuristic;
    let said = conversations(CLAUDE);
    let (summary, ticks) = import(
        &mut graph,
        &scanner(environment()),
        &said,
        &options(&heuristic, None),
    );
    assert_eq!(ticks[0].messages, 0);
    assert_eq!(ticks.iter().map(|t| t.messages).max(), Some(2));
    assert!(ticks.iter().all(|t| t.total_messages == 2));
    assert_eq!(ticks.last().unwrap().learned, summary.learned);
    assert_ne!(graph.links.len(), 0);
    assert!(!summary.model);
}

#[test]
fn a_stop_takes_effect_inside_a_conversation_and_keeps_what_was_learned() {
    let mut graph = Graph::new(Which::Main);
    let stop = AtomicBool::new(false);
    let calls = std::cell::Cell::new(0);
    let model = |_: &str, _: &str| {
        calls.set(calls.get() + 1);
        stop.store(true, Ordering::Relaxed);
        Some(r#"[{"kind":"user:skill","entity":"rust","statement":"Uses Rust"}]"#.to_owned())
    };
    let extractor = Extractor::Model(&model);
    let said = said(&["I prefer Rust", "I use vim", "I like Postgres"]);
    let (summary, _) = import(
        &mut graph,
        &scanner(environment()),
        &said,
        &options(&extractor, Some(&stop)),
    );
    assert_eq!(calls.get(), 1);
    assert_eq!((summary.messages, summary.blocked), (1, 0));
    assert!(summary.cancelled);
    assert!(summary.model);
    assert_eq!(graph.facts.len(), summary.learned);
}

#[test]
fn an_import_cannot_cross_the_cui_boundary() {
    let heuristic = Extractor::Heuristic;
    let said = said(&["I prefer dark mode"]);
    // The scanner may still be starting on a loaded host: a run without its fact has nothing to keep out.
    let limits = Limits {
        timeout: Duration::from_mins(1),
        ..Limits::default()
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    let scanner = Scanner::new(environment(), repo.to_string_lossy(), limits);
    let run = gather(&scanner, &said, &options(&heuristic, None), |_| {});
    let mut main = Graph::new(Which::Main);
    let found = run.remember(&mut main).unwrap();
    assert_eq!((found.blocked, found.learned), (0, 1));
    let mut cui = Graph::new(Which::Cui);
    assert!(run.remember(&mut cui).is_err());
    assert_eq!(cui, Graph::new(Which::Cui));
}

// ── loading an export ────────────────────────────────────────────────────────

fn titles(data: &Value) -> Vec<String> {
    parse_export(data, None)
        .unwrap()
        .conversations
        .iter()
        .map(|c| c.title.as_str().unwrap().to_owned())
        .collect()
}

fn chat(title: &str) -> String {
    format!(
        r#"[{{"title":"{title}","mapping":{{"a":{{"message":{{"author":{{"role":"user"}},"create_time":1,"content":{{"parts":["{title}"]}}}}}}}}}}]"#
    )
}

#[test]
fn a_file_a_folder_and_shards_are_loaded() {
    let s = Scratch::new("personal-load");
    let put = |name: &str, body: &[u8]| {
        let path = s.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        path
    };
    let file = put("single.json", chat("x").as_bytes());
    assert_eq!(titles(&load_export_data(&file).unwrap()), ["x"]);
    put("sharded/conversations-001.json", chat("B").as_bytes());
    put("sharded/conversations-000.json", chat("A").as_bytes());
    put("sharded/conversations-002.json", b"{ broken");
    put("sharded/user.json", br#"{"id":"u"}"#);
    assert_eq!(
        titles(&load_export_data(&s.0.join("sharded")).unwrap()),
        ["A", "B"]
    );
    put("legacy/conversations.json", chat("only").as_bytes());
    assert_eq!(
        titles(&load_export_data(&s.0.join("legacy")).unwrap()),
        ["only"]
    );
    put("lone/whatever.json", chat("lone").as_bytes());
    assert_eq!(
        titles(&load_export_data(&s.0.join("lone")).unwrap()),
        ["lone"]
    );

    let missing = load_export_data(&s.0.join("ghost.json")).unwrap_err();
    assert_eq!(missing, "That path doesn't exist.");
    put("empty/readme.txt", b"hi");
    let empty = load_export_data(&s.0.join("empty")).unwrap_err();
    assert!(empty.contains("conversations(-NNN).json"));
    put("ambiguous/a.json", b"{}");
    put("ambiguous/b.json", b"{}");
    assert!(load_export_data(&s.0.join("ambiguous")).is_err());
    let bad = put("bad.json", b"\xEF\xBB\xBF[]");
    assert_eq!(
        load_export_data(&bad).unwrap_err(),
        "That export file isn't valid JSON."
    );
}

#[test]
fn a_zip_is_loaded_from_a_path_or_a_folder() {
    let s = Scratch::new("personal-load-zip");
    let grok = r#"{"conversations":[{"conversation":{"title":"Hi"},"responses":[{"response":{"_id":"1","sender":"human","message":"hello grok"}}]}],"projects":[]}"#;
    let archive = zip(&[
        ("ttl/30d/export_data/abc123/readme.txt", b"not json", 0),
        (
            "ttl/30d/export_data/abc123/Prod-Grok-Backend.json",
            grok.as_bytes(),
            0,
        ),
    ]);
    let path = s.0.join("grok-export.ZIP");
    fs::write(&path, &archive).unwrap();
    assert_eq!(titles(&load_export_data(&path).unwrap()), ["Hi"]);
    assert_eq!(titles(&load_export_data(&s.0).unwrap()), ["Hi"]);

    let shards = s.0.join("shards.zip");
    fs::write(
        &shards,
        zip(&[
            ("conversations-001.json", chat("B").as_bytes(), 8),
            ("conversations-000.json", chat("A").as_bytes(), 8),
        ]),
    )
    .unwrap();
    assert_eq!(titles(&load_export_data(&shards).unwrap()), ["A", "B"]);

    fs::write(s.0.join("junk.zip"), b"not a zip at all").unwrap();
    let junk = load_export_data(&s.0.join("junk.zip")).unwrap_err();
    assert_eq!(junk, "Couldn't read that .zip: not a zip file");

    let folder = s.0.join("loose-grok");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("PROD-GROK-BACKEND.json"), grok).unwrap();
    fs::write(folder.join("other.json"), "{}").unwrap();
    assert_eq!(titles(&load_export_data(&folder).unwrap()), ["Hi"]);
}

#[test]
fn an_estimate_counts_user_messages_and_units() {
    let export = value(
        r#"[{"title":"A","mapping":{"a":{"message":{"author":{"role":"user"},"create_time":0,"content":{"parts":["hello there"]}}},
             "b":{"message":{"author":{"role":"user"},"create_time":1,"content":{"parts":["second 🦀"]}}},
             "c":{"message":{"author":{"role":"assistant"},"content":{"parts":["no"]}}}}}]"#,
    );
    let got = estimate(&parse_export(&export, None).unwrap());
    assert_eq!(
        (
            got.vendor,
            got.conversations,
            got.user_messages,
            got.user_chars
        ),
        (Vendor::OpenAi, 1, 2, 20)
    );
}

// ── vault and archive ────────────────────────────────────────────────────────

fn graph() -> Graph {
    let entity = |id: &str, name: &str, kind: &str, confidence: f64| {
        format!(
            r#"{{"id":"{id}","name":"{name}","kind":"{kind}","trust_label":"trusted","confidence":{confidence},"created_at":"{NOW}"}}"#
        )
    };
    let fact = |id: &str, entity: &str, statement: &str, scope: &str, confidence: f64| {
        format!(
            r#"{{"id":"{id}","entity_id":"{entity}","statement":"{statement}","scope":"{scope}","trust_label":"trusted","confidence":{confidence},"status":"active","promoted_at":"{NOW}"}}"#
        )
    };
    let text = format!(
        r#"{{"entities":[{},{},{},{}],"facts":[{},{},{},{}],"links":[{{"id":"l1","from_entity_id":"e-pers","to_entity_id":"e-link","relation":"documented-at"}}]}}"#,
        entity("e-pers", "Terse answers", "user:preference", 0.9),
        entity("e-work", "Acme repo", "user:decision", 0.8),
        entity("e-cui", "Program X", "user:behavior", 0.7),
        entity("e-link", "https://example.com/docs", "user:link", 1.0),
        fact("f1", "e-pers", "prefers terse answers", "personal", 0.9),
        fact("f2", "e-work", "chose monorepo at Acme", "work", 0.8),
        fact("f3", "e-cui", "works on Program X", "cui", 0.7),
        fact("f4", "e-link", "https://example.com/docs", "personal", 1.0),
    );
    Graph::decode(text.as_bytes(), Which::Main).unwrap()
}

fn blob(files: &[lucid_vault::personal::export::VaultFile]) -> String {
    files
        .iter()
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_vault_holds_cui_only_when_asked() {
    let without = build_vault(&graph(), &[Scope::Personal, Scope::Work], NOW);
    assert!(!without.summary.included_cui);
    assert!(!blob(&without.files).contains("Program X"));
    assert_eq!(without.summary.entities, 3);
    assert!(
        !without
            .files
            .iter()
            .any(|f| f.path.starts_with("Behaviors/"))
    );
    let with = build_vault(&graph(), &[Scope::Personal, Scope::Work, Scope::Cui], NOW);
    assert!(with.summary.included_cui);
    assert_eq!(with.summary.entities, 4);
    assert!(blob(&with.files).contains("works on Program X"));
    let index = &with
        .files
        .iter()
        .find(|f| f.path == "_index.md")
        .unwrap()
        .content;
    for part in [
        "# Personal knowledge graph",
        "## Preferences",
        "INCLUDES CUI",
    ] {
        assert!(index.contains(part), "{part}");
    }
    let again = build_vault(&graph(), &[Scope::Personal, Scope::Work], NOW);
    assert_eq!(without.summary.payload_sha256, again.summary.payload_sha256);
}

#[test]
fn nothing_invisible_and_only_safe_links_reach_a_note() {
    let mut g = graph();
    g.facts[0].0.set("statement", "prefers\u{200b}terse");
    let all = blob(&build_vault(&g, &[Scope::Personal], NOW).files);
    assert!(!all.contains('\u{200b}'));
    assert!(all.contains("\\u{200b}"));
    let build = build_vault(&graph(), &[Scope::Personal], NOW);
    let links = build
        .files
        .iter()
        .find(|f| f.path.starts_with("Links/"))
        .unwrap();
    assert!(links.content.contains("(https://example.com/docs)"));
    assert!(is_safe_url(&"https://example.com/a".into()));
    for bad in [
        "javascript:alert(1)",
        "https://exa\u{200b}mple.com",
        "https://e.com/a b",
        "https://",
    ] {
        assert!(!is_safe_url(&bad.into()), "{bad}");
    }
}

#[test]
fn the_cui_archive_is_marked_and_its_manifest_attests_the_bytes() {
    let designation = Designation {
        records_schedule: Some("GRS 4.2".into()),
        disposition: Some("TEMPORARY".into()),
        ..Designation::default()
    };
    let archive = build_cui_archive(&graph(), NOW, &designation);
    let files = &archive.build.files;
    let note = files
        .iter()
        .find(|f| f.path.starts_with("Behaviors/"))
        .unwrap();
    assert!(note.content.starts_with("CUI"));
    assert!(note.content.trim_end().ends_with("CUI"));
    assert!(note.content.contains("(CUI) works on Program X"));
    assert!(!blob(files).contains("prefers terse answers"));
    assert!(files.iter().any(|f| f.path == "_CUI_COVER_SHEET.md"));

    let manifest = value(
        &files
            .iter()
            .find(|f| f.path == "_CUI_MANIFEST.json")
            .unwrap()
            .content,
    );
    let Value::Object(manifest) = manifest else {
        unreachable!("an object")
    };
    assert_eq!(manifest.text("format"), &Text::from("lucid-cui-archive.v1"));
    let Some(Value::Object(records)) = manifest.get("records_management") else {
        unreachable!("records")
    };
    assert_eq!(records.text("records_schedule"), &Text::from("GRS 4.2"));
    assert!(
        records
            .text("retention")
            .to_string_lossy()
            .contains("REQUIRED")
    );
    let Some(Value::Array(inventory)) = manifest.get("inventory") else {
        unreachable!("inventory")
    };
    for item in inventory {
        let Value::Object(item) = item else {
            unreachable!("an item")
        };
        let file = files
            .iter()
            .find(|f| item.text("path") == f.path.as_str())
            .unwrap();
        let hex =
            Sha256::digest(file.content.as_bytes())
                .iter()
                .fold(String::new(), |mut hex, b| {
                    write!(hex, "{b:02x}").unwrap();
                    hex
                });
        assert_eq!(item.text("sha256"), &Text::from(hex));
    }
}

#[test]
fn an_audit_line_holds_counts_and_hashes_only() {
    let build = build_vault(&graph(), &[Scope::Personal], NOW);
    let line = audit_line(
        AuditEvent::VaultExported,
        &export_audit_fields(&build.summary, None),
    );
    assert!(line.ends_with('\n'));
    let Value::Object(record) = value(line.trim_end()) else {
        unreachable!("an object")
    };
    let keys: Vec<&str> = record.iter().map(|(k, _)| k.as_str().unwrap()).collect();
    assert_eq!(
        keys,
        [
            "event_id",
            "ts",
            "event",
            "run_id",
            "session_id",
            "scopes",
            "included_cui",
            "entities",
            "facts",
            "files",
            "payload_sha256"
        ]
    );
    assert_eq!(record.text("event"), &Text::from("personal_vault_exported"));
    assert!(!line.contains("terse"));
}

#[test]
fn names_are_ordered_as_the_root_collation_orders_them() {
    let mut names = [
        "zeta",
        "Beta",
        "beta",
        "_x",
        "émile",
        "emile",
        "2nd",
        "Ωmega",
        "apple pie",
        "apple-pie",
        "applepie",
    ];
    names.sort_by(|a, b| locale_compare(a, b));
    assert_eq!(
        names,
        [
            "_x",
            "2nd",
            "apple pie",
            "apple-pie",
            "applepie",
            "beta",
            "Beta",
            "emile",
            "émile",
            "zeta",
            "Ωmega"
        ]
    );
}
