// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Ported from `desktop/incident_report.test.ts`, one test per TS test. That file also exercises
//! `incident_store.ts` (it imports both), so the store tests live here too.

use std::path::{Path, PathBuf};

use lucid_policy::incident_report::{
    IncidentEvent, IncidentInput, IncidentKind, IncidentLog, IncidentOutcome, build_incident,
    issue_url, redact,
};
use lucid_policy::incident_store::{
    INCIDENT_KEEP, IncidentPatch, incident_dir, incident_report, list_incidents,
    mark_incident_seen, read_incident, record_incident, update_incident,
};

const HOME: &str = "C:\\Users\\alice";
const T0: i64 = 1_790_000_000_000;

fn base() -> IncidentInput {
    IncidentInput {
        kind: IncidentKind::UncleanShutdown,
        outcome: IncidentOutcome::Pending,
        product: "LucidAgent".into(),
        version: "2.3.0-beta.8".into(),
        platform: "win32".into(),
        arch: "x64".into(),
        summary: format!(
            "The previous run exited without a clean shutdown. Workspace {HOME}\\repo."
        ),
        events: vec![IncidentEvent {
            at: T0,
            what: "Found engine 4242 from the previous run".into(),
        }],
        processes: None,
        logs: None,
        home: Some(HOME.into()),
    }
}

fn with_log(name: &str, text: &str) -> IncidentInput {
    let mut i = base();
    i.logs = Some(vec![IncidentLog {
        name: name.into(),
        text: text.into(),
    }]);
    i
}

/// A scratch dir removed on drop (the TS afterEach).
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "lucid-incident-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).expect("create scratch dir");
        Scratch(d)
    }
    fn files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(&self.0)
            .expect("read scratch dir")
            .map(|e| e.expect("dir entry").path())
            .collect()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `URLSearchParams` decoding of one query parameter (`+` is a space, `%XX` is a UTF-8 byte).
fn query_param(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if decode(k) == key {
            return Some(decode(v));
        }
    }
    None
}
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("hex escape"));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).expect("utf-8 query value")
}

/// Byte range of the JSON value (string or scalar) for `"key"` at or after `from`.
fn value_range(json: &str, key: &str, from: usize) -> (usize, usize) {
    let pat = format!("\"{key}\"");
    let k = from + json[from..].find(&pat).expect("key present") + pat.len();
    let b = json.as_bytes();
    let mut i = k;
    while b[i] != b':' {
        i += 1;
    }
    i += 1;
    while b[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if b[i] == b'"' {
        i += 1;
        while b[i] != b'"' {
            if b[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        i += 1;
    } else {
        while !matches!(b[i], b',' | b'}' | b']') && !b[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    (start, i)
}
fn set_value(json: &str, key: &str, within: Option<&str>, raw_value: &str) -> String {
    let from = within.map_or(0, |w| json.find(&format!("\"{w}\"")).expect("parent key"));
    let (s, e) = value_range(json, key, from);
    format!("{}{}{}", &json[..s], raw_value, &json[e..])
}
fn add_top_keys(json: &str, raw_pairs: &str) -> String {
    let open = json.find('{').expect("json object");
    format!(
        "{}{}{},{}",
        &json[..open],
        "{",
        raw_pairs,
        &json[open + 1..]
    )
}

#[test]
fn ts_incident_report_redact_burns_credentials_e_mail_long_hex_and_the_home_folder_in_every_path_spelling()
 {
    let a64 = "a".repeat(64);
    let raw = [
        "Authorization: Bearer abcdefghijklmnop".to_string(),
        "key sk-ant-api03-SECRETSECRET".into(),
        "ghp_ABCDEFGHIJKLMNOPQRSTUV".into(),
        "{\"refresh_token\":\"r1r2r3r4r5r6r7r8\"}".into(),
        "author enrique@example.com".into(),
        format!("nonce {a64}"),
        format!("{HOME}\\.omp\\logs"),
        "C:/Users/alice/.omp".into(),
        "C:\\\\Users\\\\alice\\\\.omp".into(),
    ]
    .join("\n");
    let out = redact(&raw, Some(HOME));
    for leak in [
        "abcdefghijklmnop",
        "SECRETSECRET",
        "ABCDEFGHIJKLMNOPQRSTUV",
        "r1r2r3r4r5r6r7r8",
        "enrique@example.com",
        a64.as_str(),
        "alice",
    ] {
        assert!(!out.contains(leak), "leaked {leak}: {out}");
    }
    assert!(out.contains("Bearer <redacted>"));
    assert!(out.contains("~\\.omp\\logs"));
    assert_eq!(redact(&out, Some(HOME)), out);
    let other = redact(
        "C:\\Users\\bob\\.omp\\logs and C:/Users/bob/x and /home/carol/.omp and /Users/dave/a",
        None,
    );
    for name in ["bob", "carol", "dave"] {
        assert!(!other.contains(name), "{other}");
    }
    assert!(other.contains("C:\\Users\\<user>\\.omp\\logs"));
}

#[test]
fn ts_incident_report_the_public_issue_body_carries_the_summary_but_never_log_text_the_local_report_carries_both()
 {
    let inc = build_incident(
        &with_log("engine.log", "LOGLINE-ONLY-IN-REPORT token=zzzzzzzzzz"),
        T0,
        || 0.5,
        None,
    );
    assert!(inc.issue_body.contains("Found engine 4242"));
    assert!(!inc.issue_body.contains("LOGLINE-ONLY-IN-REPORT"));
    assert!(inc.markdown.contains("LOGLINE-ONLY-IN-REPORT"));
    assert!(!inc.markdown.contains("zzzzzzzzzz"));
    assert!(!inc.markdown.contains("alice"));
    let url = issue_url(&inc.issue_title, &inc.issue_body, None);
    assert!(url.starts_with("https://github.com/"));
    assert_eq!(
        query_param(&url, "body").as_deref(),
        Some(inc.issue_body.as_str())
    );
}

#[test]
fn ts_incident_report_log_tails_are_clipped_to_the_newest_text() {
    let text = format!("OLDEST{}NEWEST", "x".repeat(20_000));
    let inc = build_incident(&with_log("engine.log", &text), T0, || 0.5, None);
    assert!(inc.markdown.contains("NEWEST"));
    assert!(!inc.markdown.contains("OLDEST"));
}

#[test]
fn ts_incident_report_an_incident_is_written_redacted_listed_unseen_then_settled_under_the_same_id()
{
    let dir = Scratch::new();
    let meta = record_incident(
        &with_log("omp.log", "Bearer qqqqqqqqqqqq"),
        Some(&dir.0),
        T0,
    )
    .unwrap();
    assert!(!meta.seen);
    let json = std::fs::read_to_string(dir.0.join(format!("{}.json", meta.id))).unwrap();
    assert!(!json.contains("qqqqqqqqqqqq"));
    let ids: Vec<String> = list_incidents(Some(&dir.0))
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, vec![meta.id.clone()]);

    assert!(mark_incident_seen(&meta.id, Some(&dir.0)));
    let settled = update_incident(
        &meta.id,
        &IncidentPatch {
            outcome: IncidentOutcome::Recovered,
            events: Some(vec![IncidentEvent {
                at: 1_790_000_060_000,
                what: "Session resumed".into(),
            }]),
            summary: None,
        },
        Some(&dir.0),
        Some(HOME),
    )
    .unwrap();
    assert_eq!(settled.id, meta.id);
    assert!(settled.seen);
    assert_eq!(settled.outcome, IncidentOutcome::Recovered);
    let report = std::fs::read_to_string(Path::new(&settled.report_path)).unwrap();
    assert!(report.contains(&format!("Incident: {}", meta.id)));
    assert!(report.contains("Session resumed"));
    assert!(report.contains("Recovered automatically"));
}

#[test]
fn ts_incident_report_the_home_folder_is_used_for_redaction_and_never_written_to_disk() {
    let dir = Scratch::new();
    let meta = record_incident(
        &with_log("engine.log", &format!("opened {HOME}\\.omp\\agent.db")),
        Some(&dir.0),
        T0,
    )
    .unwrap();
    for f in dir.files() {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(!text.contains("alice"));
        assert!(!text.contains(HOME));
    }
    let json = std::fs::read_to_string(dir.0.join(format!("{}.json", meta.id))).unwrap();
    assert!(
        !json.contains("\"home\""),
        "input.home must be absent: {json}"
    );
}

#[test]
fn ts_incident_report_asksage_developer_diagnostics_never_reach_a_report_or_the_disk_whole_or_split()
 {
    let log = [
        "engine up",
        "[ASKSAGE_DIAG] {\"route\":\"anthropic\",\"ok\":true,\"anomaly\":\"empty-response\",\"raw\":\"{\\\"content\\\":\\\"MODEL-SAID-THIS\\\"}\"}",
        "x\",\"anomaly\":\"truncated\",\"raw\":\"{\\\"text\\\":\\\"SPLIT-MODEL-TEXT\\\"}\"}",
        "agent process exited (code 1)",
    ]
    .join("\n");
    let inc = build_incident(&with_log("lucid-acp.log", &log), T0, || 0.5, None);
    assert!(inc.markdown.contains("engine up"));
    assert!(inc.markdown.contains("agent process exited (code 1)"));
    for leak in ["MODEL-SAID-THIS", "SPLIT-MODEL-TEXT", "ASKSAGE_DIAG"] {
        assert!(!inc.markdown.contains(leak));
    }
    let dir = Scratch::new();
    record_incident(&with_log("lucid-acp.log", &log), Some(&dir.0), T0);
    for f in dir.files() {
        assert!(
            !std::fs::read_to_string(&f)
                .unwrap()
                .contains("MODEL-SAID-THIS")
        );
    }
}

#[test]
fn ts_incident_report_a_record_edited_on_disk_cannot_change_the_public_issue_the_report_or_the_report_path()
 {
    let dir = Scratch::new();
    let meta = record_incident(&base(), Some(&dir.0), T0).unwrap();
    let file = dir.0.join(format!("{}.json", meta.id));
    let rec = std::fs::read_to_string(&file).unwrap();
    let edited = set_value(
        &rec,
        "summary",
        Some("input"),
        "\"Bearer abcdefghijklmnopqrstuvwx and sk-ant-SECRETSECRETSECRET\"",
    );
    let edited = add_top_keys(
        &edited,
        "\"issueTitle\":\"INJECTED-TITLE\",\"issueBody\":\"INJECTED-BODY\",\"reportPath\":\"C:/Windows/System32/config/SAM\"",
    );
    std::fs::write(&file, edited).unwrap();
    let listed = list_incidents(Some(&dir.0));
    let shown = listed.first().unwrap();
    assert_eq!(shown.id, meta.id);
    assert_eq!(
        PathBuf::from(&shown.report_path),
        dir.0.join(format!("{}.md", meta.id))
    );
    let report = incident_report(&meta.id, Some(&dir.0)).unwrap();
    for text in [
        shown.issue_title.clone(),
        shown.issue_body.clone(),
        issue_url(&shown.issue_title, &shown.issue_body, None),
        report,
    ] {
        for leak in ["INJECTED", "abcdefghijklmnopqrstuvwx", "SECRETSECRETSECRET"] {
            assert!(!text.contains(leak), "leaked {leak}");
        }
    }
    let bad = [
        set_value(&rec, "kind", Some("input"), "\"made-up\""),
        set_value(
            &rec,
            "summary",
            Some("input"),
            &format!("\"{}\"", "x".repeat(10_000)),
        ),
        set_value(&rec, "v", None, "2"),
        set_value(&rec, "id", None, "\"20260101T000000Z-zzzz\""),
    ];
    for b in bad {
        std::fs::write(&file, b).unwrap();
        assert_eq!(
            list_incidents(Some(&dir.0)),
            Vec::<lucid_policy::incident_store::IncidentMeta>::new()
        );
        assert!(read_incident(&meta.id, Some(&dir.0)).is_none());
        assert!(incident_report(&meta.id, Some(&dir.0)).is_none());
    }
}

#[test]
fn ts_incident_report_incidents_are_kept_only_under_a_data_root_outside_the_agent_writable_omp() {
    let home = std::env::temp_dir().join("lucid-home");
    let s = |p: &Path| p.to_str().unwrap().to_string();
    let hs = s(&home);
    let data = home
        .join("AppData")
        .join("Roaming")
        .join("lucidagentide-desktop");
    assert_eq!(
        incident_dir(Some(&s(&data)), Some(&hs)),
        Some(data.join("incidents"))
    );
    let other = home.join(".omp-other");
    assert_eq!(
        incident_dir(Some(&s(&other)), Some(&hs)),
        Some(other.join("incidents"))
    );
    for refused in [
        String::new(),
        "relative/data".into(),
        s(&home.join(".omp")),
        s(&home.join(".omp").join("userdata")),
    ] {
        assert!(
            incident_dir(Some(&refused), Some(&hs)).is_none(),
            "{refused}"
        );
    }
    // None means "read LUCID_DATA_ROOT"; cleared so a LUCID on the test host cannot decide the result.
    let saved = std::env::var_os("LUCID_DATA_ROOT");
    // SAFETY: no other test in this binary reads or writes LUCID_DATA_ROOT.
    unsafe { std::env::remove_var("LUCID_DATA_ROOT") };
    let r = incident_dir(None, Some(&hs));
    if let Some(v) = saved {
        // SAFETY: as above.
        unsafe { std::env::set_var("LUCID_DATA_ROOT", v) };
    }
    assert!(r.is_none());
    assert!(record_incident(&base(), None, T0).is_none());
    assert_eq!(
        list_incidents(None),
        Vec::<lucid_policy::incident_store::IncidentMeta>::new()
    );
}

#[test]
fn ts_incident_report_ids_from_the_window_cannot_address_files_outside_the_incident_folder() {
    let dir = Scratch::new();
    assert!(read_incident("../../agent/agent", Some(&dir.0)).is_none());
    assert!(!mark_incident_seen("..\\x", Some(&dir.0)));
}

#[test]
fn ts_incident_report_only_the_newest_incidents_are_kept() {
    let dir = Scratch::new();
    for n in 0..(INCIDENT_KEEP + 3) {
        record_incident(
            &base(),
            Some(&dir.0),
            T0 + i64::try_from(n).expect("small count") * 1000,
        );
    }
    assert_eq!(list_incidents(Some(&dir.0)).len(), INCIDENT_KEEP);
    let md = dir
        .files()
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .count();
    assert_eq!(md, INCIDENT_KEEP);
}
