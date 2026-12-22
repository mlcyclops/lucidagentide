//! Tests ported from the TS `subagent_activity` suite.
#![expect(
    clippy::assert_is_empty,
    reason = "assertions kept verbatim from the TS tests"
)]
mod common;
use common::TempDir;
use lucid_session::subagent_activity::*;
use serde_json::{Value, json};
use std::collections::HashMap;

#[expect(
    clippy::needless_pass_by_value,
    reason = "takes json! literals by value for terse call sites"
)]
fn line(o: Value) -> String {
    o.to_string()
}
#[expect(
    clippy::needless_pass_by_value,
    reason = "takes json! literals by value for terse call sites"
)]
fn msg(role: &str, content: Value) -> String {
    line(json!({"type":"message","id":"x","message":{"role":role,"content":content}}))
}
fn fix() -> String {
    [
        line(json!({"type":"session","version":3,"id":"019f-child","cwd":"C:\\w"})),
        line(json!({"type":"model_change","id":"m1","model":"anthropic/claude-haiku-4-5"})),
        msg("user", json!([{"type":"text","text":"Complete the assignment below, thoroughly:\n\n# Target\nBuild the slingshot golf game with orbital physics."}])),
        msg("assistant", json!([
            {"type":"thinking","thinking":"I will read the existing file first to sample its style."},
            {"type":"toolCall","id":"t1","name":"read","arguments":{"path":"game.html:1-300","_i":"Sampling game style"}}])),
        msg("toolResult", json!([{"type":"text","text":"file contents"}])),
        msg("assistant", json!([{"type":"toolCall","id":"t2","name":"bash","arguments":{"command":"ls *.html"}}])),
        msg("toolResult", json!([{"type":"text","text":"a.html"}])),
        msg("assistant", json!([{"type":"text","text":"The game is complete: orbital gravity wells, 9 holes, par scoring."}])),
    ]
    .join("\n")
}

#[test]
fn ts_subagent_activity_artifacts_dir_mirrors_omps_rule_and_rejects_non_jsonl() {
    assert_eq!(
        subagent_artifacts_dir(Some("C:/s/2026_id.jsonl")).as_deref(),
        Some("C:/s/2026_id")
    );
    assert_eq!(subagent_artifacts_dir(Some("C:/s/2026_id.txt")), None);
    assert_eq!(subagent_artifacts_dir(None), None);
}

#[test]
fn ts_subagent_activity_parse_assignment_model_steps_and_tool_count() {
    let p = parse_subagent_transcript(&fix(), STEP_CAP);
    assert!(p.assignment.starts_with("# Target"));
    assert!(!p.assignment.contains("Complete the assignment below"));
    assert_eq!(p.model.as_deref(), Some("anthropic/claude-haiku-4-5"));
    assert_eq!(p.tools, 2);
    assert_eq!(
        p.steps.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [
            StepKind::Thinking,
            StepKind::Tool,
            StepKind::Tool,
            StepKind::Text
        ]
    );
    assert_eq!(p.steps[1].label, "Sampling game style");
    assert_eq!(p.steps[2].label, "ls *.html");
    assert_eq!(p.steps[1].tool.as_deref(), Some("read"));
}

#[test]
fn ts_subagent_activity_keeps_only_the_last_max_steps_but_counts_every_tool() {
    let mut v = vec![msg("user", json!([{"type":"text","text":"assignment"}]))];
    for i in 0..20 {
        v.push(msg("assistant", json!([{"type":"toolCall","id":format!("t{i}"),"name":"read","arguments":{"_i":format!("step {i}")}}])));
    }
    let p = parse_subagent_transcript(&v.join("\n"), 5);
    assert_eq!(p.steps.len(), 5);
    assert_eq!(p.steps[4].label, "step 19");
    assert_eq!(p.tools, 20);
}

#[test]
fn ts_subagent_activity_corrupt_lines_contribute_nothing_and_never_throw() {
    let p = parse_subagent_transcript(
        &format!("{{torn json\n{}\nnot json at all", fix()),
        STEP_CAP,
    );
    assert_eq!(p.tools, 2);
    assert!(!p.steps.is_empty());
}

#[test]
fn ts_subagent_activity_a_tool_step_reads_the_agents_intent_before_its_path() {
    let t = |args: Value, name: &str| {
        msg(
            "assistant",
            json!([{"type":"toolCall","name":name,"arguments":args}]),
        )
    };
    let p = parse_subagent_transcript(
        &[
            t(
                json!({"i":"Reading the registry reader","path":"desktop/managed_config.ts"}),
                "read",
            ),
            t(json!({"_i":"Finding reg query","pattern":"reg"}), "grep"),
            t(json!({"path":"desktop/dev.ts"}), "read"),
        ]
        .join("\n"),
        STEP_CAP,
    );
    assert_eq!(
        p.steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        [
            "Reading the registry reader",
            "Finding reg query",
            "desktop/dev.ts"
        ]
    );
}

#[test]
fn ts_subagent_activity_a_structured_yield_is_still_the_runs_last_step() {
    let p = parse_subagent_transcript(
        &[
            msg("assistant", json!([{"type":"toolCall","name":"grep","arguments":{"pattern":"fleet"}}])),
            msg("assistant", json!([{"type":"toolCall","name":"yield","arguments":{"data":{"summary":"done","files":[]}}}])),
        ]
        .join("\n"),
        STEP_CAP,
    );
    assert_eq!(
        p.steps.last().unwrap(),
        &SubagentStep {
            kind: StepKind::Tool,
            tool: Some("yield".into()),
            label: "result".into()
        }
    );
}

#[test]
fn ts_subagent_activity_degenerate_model_output_is_named_not_quoted() {
    let p = parse_subagent_transcript(
        &[
            msg(
                "assistant",
                json!([{"type":"thinking","thinking":format!("The{}", "!".repeat(4095))}]),
            ),
            msg(
                "assistant",
                json!([{"type":"text","text":"a row of ==== is fine"}]),
            ),
        ]
        .join("\n"),
        STEP_CAP,
    );
    assert_eq!(
        p.steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
        [
            "model output degenerated (\"!\" repeated 4,095 times)",
            "a row of ==== is fine"
        ]
    );
}

#[test]
fn ts_subagent_activity_empty_transcript_empty_view() {
    let p = parse_subagent_transcript("", STEP_CAP);
    assert_eq!(
        (p.assignment.as_str(), p.model, p.tools, p.steps.len()),
        ("", None, 0, 0)
    );
}

// listSubagentRuns with an in-memory Io

#[derive(Clone)]
struct Mem {
    files: HashMap<String, String>,
    list: Vec<String>,
    dir: String,
    mtime_md: f64,
    mtime_jsonl: f64,
    fail_read: Option<String>,
    size_override: Option<u64>,
}
impl Mem {
    fn base() -> Mem {
        let f = fix();
        let mut files = HashMap::new();
        files.insert(
            "C:/s/2026_parent/AbyssalBreakout.jsonl".to_string(),
            f.clone(),
        );
        files.insert(
            "C:/s/2026_parent/AbyssalBreakout.md".to_string(),
            "# report".to_string(),
        );
        files.insert("C:/s/2026_parent/NeonRampage.jsonl".to_string(), f);
        files.insert(
            "C:/s/2026_parent/notes.txt".to_string(),
            "ignored".to_string(),
        );
        Mem {
            files,
            list: [
                "AbyssalBreakout.jsonl",
                "AbyssalBreakout.md",
                "NeonRampage.jsonl",
                "notes.txt",
            ]
            .map(String::from)
            .to_vec(),
            dir: "C:/s/2026_parent".into(),
            mtime_md: 1234.0,
            mtime_jsonl: 1234.0,
            fail_read: None,
            size_override: None,
        }
    }
}
impl SubagentIo for Mem {
    fn exists(&self, p: &str) -> bool {
        self.files.contains_key(p) || p == self.dir
    }
    fn read_text(&self, p: &str) -> std::io::Result<String> {
        if self.fail_read.as_deref().is_some_and(|n| p.contains(n)) {
            return Err(std::io::Error::other("locked"));
        }
        self.files
            .get(p)
            .cloned()
            .ok_or_else(|| std::io::Error::other("ENOENT"))
    }
    fn list(&self, _: &str) -> std::io::Result<Vec<String>> {
        Ok(self.list.clone())
    }
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "mirrors the TS mock, which compares the extension case-sensitively"
    )]
    fn mtime(&self, p: &str) -> f64 {
        if p.ends_with(".md") {
            self.mtime_md
        } else {
            self.mtime_jsonl
        }
    }
    fn size(&self, p: &str) -> u64 {
        self.size_override.unwrap_or_else(|| {
            self.files
                .get(p)
                .map_or(0, |s| u64::try_from(s.len()).expect("size fits u64"))
        })
    }
}

#[test]
fn ts_subagent_activity_lists_runs_with_done_detection_via_the_sibling_md() {
    let runs = list_subagent_runs(Some("C:/s/2026_parent.jsonl"), &Mem::base());
    assert_eq!(
        runs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["AbyssalBreakout", "NeonRampage"]
    );
    assert!(runs[0].done);
    assert!(!runs[1].done);
    assert_eq!(runs[0].tools, 2);
}

#[test]
fn ts_subagent_activity_no_artifacts_dir_is_empty() {
    assert!(list_subagent_runs(Some("C:/s/other.jsonl"), &Mem::base()).is_empty());
    assert!(list_subagent_runs(None, &Mem::base()).is_empty());
}

#[test]
fn ts_subagent_activity_an_unreadable_transcript_skips_that_run_never_the_list() {
    let io = Mem {
        fail_read: Some("Neon".into()),
        ..Mem::base()
    };
    let runs = list_subagent_runs(Some("C:/s/2026_parent.jsonl"), &io);
    assert_eq!(
        runs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["AbyssalBreakout"]
    );
}

fn big_transcript(head: String, tail: Option<String>) -> String {
    let pad = msg(
        "toolResult",
        json!([{"type":"text","text":"x".repeat(1024)}]),
    );
    let mut v = vec![head];
    v.extend((0..3000).map(|_| pad.clone()));
    v.extend(tail);
    v.join("\n")
}

#[test]
fn ts_subagent_activity_big_transcripts_are_tail_read() {
    let big = big_transcript(
        msg("user", json!([{"type":"text","text":"assignment"}])),
        Some(msg(
            "assistant",
            json!([{"type":"toolCall","id":"t","name":"write","arguments":{"_i":"final write"}}]),
        )),
    );
    let mut io = Mem::base();
    io.files = HashMap::from([("C:/s/2026_parent/Big.jsonl".to_string(), big)]);
    io.list = vec!["Big.jsonl".into()];
    let runs = list_subagent_runs(Some("C:/s/2026_parent.jsonl"), &io);
    assert_eq!(runs.len(), 1);
    assert!(runs[0].steps.iter().any(|s| s.label == "final write"));
}

#[test]
fn ts_subagent_activity_p_progress_2_a_run_starts_at_its_session_header_and_ends_at_its_md() {
    let header = line(
        json!({"type":"session","version":3,"id":"x","timestamp":"2026-09-27T01:34:27.654Z","parentSession":"C:/s/2026_parent.jsonl"}),
    );
    let big = big_transcript(header, None);
    let mut io = Mem::base();
    io.files = HashMap::from([
        ("C:/s/2026_parent/Big.jsonl".to_string(), big),
        ("C:/s/2026_parent/Big.md".to_string(), "r".into()),
    ]);
    io.list = vec!["Big.jsonl".into(), "Big.md".into()];
    io.mtime_md = 9_999.0;
    io.mtime_jsonl = 5_555.0;
    let runs = list_subagent_runs(Some("C:/s/2026_parent.jsonl"), &io);
    assert_eq!(runs[0].started_at, 1_790_472_867_654.0); // Date.parse("2026-09-27T01:34:27.654Z")
    assert_eq!(runs[0].ended_at, 9_999.0);
    assert_eq!(runs[0].last_at, 5_555.0);
    let plain = list_subagent_runs(Some("C:/s/2026_parent.jsonl"), &Mem::base());
    assert!(!plain[1].done);
    assert_eq!((plain[1].started_at, plain[1].ended_at), (0.0, 0.0));
}

// extra: transcript_started_at, pulse, readSubagentResult, real fs

#[test]
fn started_at_reads_only_the_head_and_survives_garbage() {
    assert_eq!(transcript_started_at(""), 0.0);
    assert_eq!(
        transcript_started_at(
            "{torn\n{\"type\":\"session\",\"timestamp\":\"1970-01-01T00:00:01.500Z\"}"
        ),
        1500.0
    );
    assert_eq!(
        transcript_started_at("{\"type\":\"session\",\"timestamp\":\"nope\"}"),
        0.0
    );
    assert_eq!(
        transcript_started_at("{\"type\":\"session\",\"timestamp\":5}"),
        0.0
    );
    assert_eq!(
        transcript_started_at("{\"type\":\"message\",\"x\":\"session\"}"),
        0.0
    );
}

#[test]
fn pulse_counts_live_runs_since_a_cutoff_without_reading_transcripts() {
    let io = Mem::base();
    let p = subagent_pulse(Some("C:/s/2026_parent.jsonl"), 0.0, &io);
    assert_eq!((p.last_write_at, p.live), (1234.0, 1));
    let p = subagent_pulse(Some("C:/s/2026_parent.jsonl"), 2000.0, &io);
    assert_eq!((p.last_write_at, p.live), (0.0, 0));
    let p = subagent_pulse(Some("C:/s/none.jsonl"), 0.0, &io);
    assert_eq!((p.last_write_at, p.live), (0.0, 0));
    assert_eq!(subagent_pulse(None, 0.0, &io).live, 0);
}

#[test]
fn read_result_keeps_the_tail_and_confines_the_name() {
    let mut io = Mem::base();
    io.files
        .insert("C:/s/2026_parent/Long.md".into(), "0123456789".into());
    let f = Some("C:/s/2026_parent.jsonl");
    assert_eq!(
        read_subagent_result(f, "Long", 4, &io).as_deref(),
        Some("6789")
    );
    assert_eq!(
        read_subagent_result(f, "Long", 99, &io).as_deref(),
        Some("0123456789")
    );
    assert_eq!(read_subagent_result(f, "NeonRampage", 99, &io), None);
    for bad in ["", "../x", "a/b", "a\\b", "..", "x..y"] {
        assert_eq!(read_subagent_result(f, bad, 99, &io), None, "{bad:?}");
    }
    assert_eq!(read_subagent_result(None, "Long", 9, &io), None);
}

#[test]
fn real_io_over_a_temp_dir() {
    let d = TempDir::new("sub");
    let parent = d.path().join("2026_p.jsonl");
    let art = d.path().join("2026_p");
    std::fs::create_dir_all(&art).unwrap();
    std::fs::write(art.join("A.jsonl"), fix()).unwrap();
    std::fs::write(art.join("A.md"), "done").unwrap();
    std::fs::write(art.join("B.jsonl"), fix()).unwrap();
    let pf = parent.to_string_lossy().to_string();
    let runs = list_subagent_runs(Some(&pf), &RealIo);
    assert_eq!(
        runs.iter()
            .map(|r| (r.name.as_str(), r.done))
            .collect::<Vec<_>>(),
        [("A", true), ("B", false)]
    );
    assert!(runs[0].last_at > 0.0 && runs[0].ended_at > 0.0);
    assert_eq!(runs[0].model.as_deref(), Some("anthropic/claude-haiku-4-5"));
    assert_eq!(
        read_subagent_result(Some(&pf), "A", 100, &RealIo).as_deref(),
        Some("done")
    );
    assert_eq!(subagent_pulse(Some(&pf), 0.0, &RealIo).live, 1);
    assert!(
        list_subagent_runs(Some(&d.path().join("x.jsonl").to_string_lossy()), &RealIo).is_empty()
    );
}

#[test]
fn step_labels_clip_with_an_ellipsis_and_collapse_whitespace() {
    let long = format!("a  b\n\tc {}", "xy".repeat(200));
    let p = parse_subagent_transcript(
        &msg("assistant", json!([{"type":"text","text":long}])),
        STEP_CAP,
    );
    let l = &p.steps[0].label;
    assert_eq!(l.chars().count(), 180);
    assert!(l.starts_with("a b c xyxy") && l.ends_with('\u{2026}'));
    let p = parse_subagent_transcript(
        &msg(
            "assistant",
            json!([{"type":"toolCall","name":"x".repeat(50),"arguments":{"command":"c".repeat(300)}}]),
        ),
        STEP_CAP,
    );
    assert_eq!(p.steps[0].tool.as_ref().unwrap().chars().count(), 30);
    assert_eq!(p.steps[0].label.chars().count(), 120);
}

#[test]
fn assignment_is_the_first_user_text_only_and_clipped_to_240() {
    let first = msg(
        "user",
        json!([{"type":"image"},{"type":"text","text":format!("Complete the assignment below, thoroughly: {}", "w".repeat(500))}]),
    );
    let second = msg("user", json!([{"type":"text","text":"later"}]));
    let p = parse_subagent_transcript(&[first, second].join("\n"), STEP_CAP);
    assert_eq!(p.assignment.chars().count(), 240);
    assert!(p.assignment.starts_with("www"));
}

#[test]
fn tool_label_falls_back_to_the_first_string_argument() {
    let t = |a: Value| {
        parse_subagent_transcript(
            &msg(
                "assistant",
                json!([{"type":"toolCall","name":"mystery","arguments":a}]),
            ),
            STEP_CAP,
        )
    };
    assert_eq!(
        t(json!({"n":1,"zeta":"first string"})).steps[0].label,
        "first string"
    );
    assert_eq!(t(json!({"n":1})).steps.len(), 0);
}
