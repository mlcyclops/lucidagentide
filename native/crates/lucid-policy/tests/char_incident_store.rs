// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Characterization tests for the incident store on disk.

use lucid_policy::incident_report::*;
use lucid_policy::incident_store::*;
use std::fs;
use std::path::{Path, PathBuf};

const NOW: i64 = 1_700_000_000_000; // 2023-11-14T22:13:20.000Z

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "lucid_policy_char_incident_store_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
        TempDir(p)
    }
    fn inc(&self) -> PathBuf {
        self.0.join("incidents")
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn input(summary: &str, home: Option<&str>) -> IncidentInput {
    IncidentInput {
        kind: IncidentKind::UncleanShutdown,
        outcome: IncidentOutcome::Recovered,
        product: "LUCID".into(),
        version: "1.0".into(),
        platform: "linux".into(),
        arch: "x64".into(),
        summary: summary.into(),
        events: vec![IncidentEvent {
            at: NOW,
            what: "started".into(),
        }],
        processes: None,
        logs: None,
        home: home.map(String::from),
    }
}

fn record(dir: &Path, now: i64) -> IncidentMeta {
    record_incident(&input("It crashed.", None), Some(dir), now).expect("incident recorded")
}

/// An on-disk record JSON with the given version, id and raw input object.
fn raw_record(id: &str, v: u32, input_override: &str) -> String {
    format!(r#"{{"v":{v},"id":"{id}","createdAt":{NOW},"seen":false,"input":{input_override}}}"#)
}

const GOOD_INPUT: &str = r#"{"kind":"unclean-shutdown","outcome":"recovered","product":"LUCID","version":"1.0","platform":"linux","arch":"x64","summary":"s","events":[{"at":1,"what":"e"}],"extra":"ignored"}"#;
const ID: &str = "20231114T221320Z-abcd";

#[test]
fn char_incident_store_keep_is_20() {
    assert_eq!(INCIDENT_KEEP, 20);
}

#[cfg(unix)]
#[test]
fn char_incident_store_engine_data_root_cases() {
    let h = "/home/u";
    assert_eq!(engine_data_root(None, h), None);
    assert_eq!(engine_data_root(Some(""), h), None);
    assert_eq!(engine_data_root(Some("rel/dir"), h), None);
    assert_eq!(engine_data_root(Some("/home/u/.omp"), h), None);
    assert_eq!(engine_data_root(Some("/home/u/.omp/sub"), h), None);
    assert_eq!(engine_data_root(Some("/home/u/.omp/"), h), None);
    assert_eq!(
        engine_data_root(Some("/home/u/.ompx"), h),
        Some(PathBuf::from("/home/u/.ompx"))
    );
    assert_eq!(
        engine_data_root(Some("/data"), h),
        Some(PathBuf::from("/data"))
    );
    assert_eq!(
        engine_data_root(Some("/data/a/../b/"), h),
        Some(PathBuf::from("/data/b"))
    );
    assert_eq!(
        engine_data_root(Some("/home/u"), h),
        Some(PathBuf::from("/home/u"))
    );
}

#[cfg(unix)]
#[test]
fn char_incident_store_incident_dir_cases() {
    assert_eq!(
        incident_dir(Some("/data"), "/home/u"),
        Some(PathBuf::from("/data/incidents"))
    );
    assert_eq!(incident_dir(Some("/home/u/.omp/x"), "/home/u"), None);
    assert_eq!(incident_dir(None, "/home/u"), None);
}

#[test]
fn char_incident_store_record_without_dir_is_none() {
    assert!(record_incident(&input("x", None), None, NOW).is_none());
}

#[test]
fn char_incident_store_record_writes_md_and_json_and_redacts() {
    let t = TempDir::new("record");
    let dir = t.inc();
    let m = record_incident(
        &input("in /home/alice/x key sk-abcdefghijkl", Some("/home/alice")),
        Some(&dir),
        NOW,
    )
    .unwrap();
    assert!(m.id.starts_with("20231114T221320Z-"));
    assert_eq!(m.id.len(), "20231114T221320Z-abcd".len());
    assert_eq!(m.created_at, NOW);
    assert_eq!(m.kind, IncidentKind::UncleanShutdown);
    assert_eq!(m.outcome, IncidentOutcome::Recovered);
    assert!(!m.seen);
    assert_eq!(m.report_path, dir.join(format!("{}.md", m.id)));
    assert_eq!(m.input.summary, "in ~/x key sk-<redacted>");
    assert_eq!(
        m.issue_title,
        "[incident] LUCID did not shut down cleanly last time (recovered automatically, 1.0)"
    );
    assert!(!m.issue_body.contains("alice"));
    let json = fs::read_to_string(dir.join(format!("{}.json", m.id))).unwrap();
    assert!(!json.contains("alice"));
    assert!(!json.contains("\"home\""));
    let md = fs::read_to_string(&m.report_path).unwrap();
    assert!(md.starts_with("# LUCID did not shut down cleanly last time\n"));
    // no tmp files left behind
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
}

#[test]
fn char_incident_store_record_strips_diagnostics_from_logs() {
    let t = TempDir::new("logs");
    let mut i = input("s", None);
    i.logs = Some(vec![IncidentLog {
        name: "engine.log".into(),
        text: "ok line\n[ASKSAGE_DIAG] secret\nlast".into(),
    }]);
    let m = record_incident(&i, Some(&t.inc()), NOW).unwrap();
    let logs = m.input.logs.unwrap();
    assert_eq!(logs[0].text, "ok line\nlast");
}

#[test]
fn char_incident_store_record_into_unwritable_dir_is_none() {
    let t = TempDir::new("unwritable");
    let file = t.0.join("afile");
    fs::write(&file, "x").unwrap();
    assert!(record_incident(&input("x", None), Some(&file.join("incidents")), NOW).is_none());
}

#[test]
fn char_incident_store_list_missing_or_none_dir_is_empty() {
    let t = TempDir::new("listmissing");
    assert_eq!(list_incidents(Some(&t.inc())), Vec::<IncidentMeta>::new());
    assert_eq!(list_incidents(None), Vec::<IncidentMeta>::new());
}

#[test]
fn char_incident_store_list_newest_first_and_skips_foreign_and_malformed() {
    let t = TempDir::new("list");
    let dir = t.inc();
    let a = record(&dir, NOW);
    let b = record(&dir, NOW + 5_000);
    fs::write(dir.join("notes.json"), "{}").unwrap();
    fs::write(dir.join("20231114T221399Z-zzzz.json"), "not json").unwrap();
    fs::write(dir.join("readme.txt"), "hi").unwrap();
    let l = list_incidents(Some(&dir));
    assert_eq!(
        l.iter().map(|m| m.id.clone()).collect::<Vec<_>>(),
        vec![b.id, a.id]
    );
}

#[test]
fn char_incident_store_prune_keeps_newest_20() {
    let t = TempDir::new("prune");
    let dir = t.inc();
    let ids: Vec<String> = (0..22).map(|k| record(&dir, NOW + k * 1_000).id).collect();
    let l = list_incidents(Some(&dir));
    assert_eq!(l.len(), 20);
    assert!(!dir.join(format!("{}.json", ids[0])).exists());
    assert!(!dir.join(format!("{}.md", ids[1])).exists());
    assert!(dir.join(format!("{}.json", ids[2])).exists());
    assert_eq!(l[0].id, ids[21]);
}

#[test]
fn char_incident_store_read_incident_round_trip_and_rejects_bad_ids() {
    let t = TempDir::new("read");
    let dir = t.inc();
    let m = record(&dir, NOW);
    let r = read_incident(&m.id, Some(&dir)).unwrap();
    assert_eq!(r.id, m.id);
    assert_eq!(r.issue_body, m.issue_body);
    assert!(read_incident("../etc/passwd", Some(&dir)).is_none());
    assert!(read_incident("20231114T221320Z-ABCD", Some(&dir)).is_none());
    assert!(read_incident(ID, Some(&dir)).is_none());
    assert!(read_incident(&m.id, None).is_none());
}

#[test]
fn char_incident_store_read_validates_record_fields() {
    let t = TempDir::new("validate");
    let dir = t.inc();
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{ID}.json"));
    let ok = |s: String| {
        fs::write(&p, s).unwrap();
        read_incident(ID, Some(&dir))
    };
    let good = ok(raw_record(ID, 1, GOOD_INPUT)).unwrap();
    assert_eq!(good.input.summary, "s");
    assert!(good.input.processes.is_none());
    assert!(ok(raw_record(ID, 2, GOOD_INPUT)).is_none());
    assert!(ok(raw_record("20231114T221320Z-zzzz", 1, GOOD_INPUT)).is_none());
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace("unclean-shutdown", "bogus")
        ))
        .is_none()
    );
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace("\"recovered\"", "\"maybe\"")
        ))
        .is_none()
    );
    let long = "a".repeat(2_001);
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace("\"summary\":\"s\"", &format!("\"summary\":\"{long}\""))
        ))
        .is_none()
    );
    let max = "a".repeat(2_000);
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace("\"summary\":\"s\"", &format!("\"summary\":\"{max}\""))
        ))
        .is_some()
    );
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace(",\"events\":[{\"at\":1,\"what\":\"e\"}]", "")
        ))
        .is_none()
    );
    assert!(
        ok(raw_record(
            ID,
            1,
            &GOOD_INPUT.replace("\"at\":1", "\"at\":\"1\"")
        ))
        .is_none()
    );
    let procs = GOOD_INPUT.replace(
        "\"extra\"",
        r#""processes":[{"pid":7,"name":"n","role":"r","action":"stopped"}],"extra""#,
    );
    assert_eq!(
        ok(raw_record(ID, 1, &procs))
            .unwrap()
            .input
            .processes
            .unwrap()[0]
            .pid,
        7
    );
    assert!(ok(raw_record(ID, 1, &procs.replace("stopped", "exploded"))).is_none());
    assert!(ok(raw_record(ID, 1, &procs.replace("\"pid\":7", "\"pid\":-1"))).is_none());
    let five_logs = GOOD_INPUT.replace(
        "\"extra\"",
        &format!(
            "\"logs\":[{}],\"extra\"",
            [r#"{"name":"a","text":"b"}"#; 5].join(",")
        ),
    );
    assert!(ok(raw_record(ID, 1, &five_logs)).is_none());
    assert!(ok("[]".into()).is_none());
    assert!(
        ok(format!(
            r#"{{"v":1,"id":"{ID}","createdAt":1,"seen":"no","input":{GOOD_INPUT}}}"#
        ))
        .is_none()
    );
}

#[test]
fn char_incident_store_incident_report_is_rebuilt_not_read_from_md() {
    let t = TempDir::new("report");
    let dir = t.inc();
    let m = record(&dir, NOW);
    fs::write(&m.report_path, "TAMPERED").unwrap();
    let r = incident_report(&m.id, Some(&dir)).unwrap();
    assert!(!r.contains("TAMPERED"));
    assert!(r.starts_with("# LUCID did not shut down cleanly last time\n"));
    assert!(r.contains(&format!("- Incident: {}", m.id)));
    assert!(incident_report("bad id", Some(&dir)).is_none());
    assert!(incident_report(ID, Some(&dir)).is_none());
    assert!(incident_report(&m.id, None).is_none());
}

#[test]
fn char_incident_store_mark_incident_seen() {
    let t = TempDir::new("seen");
    let dir = t.inc();
    let m = record(&dir, NOW);
    assert!(mark_incident_seen(&m.id, Some(&dir)));
    assert!(read_incident(&m.id, Some(&dir)).unwrap().seen);
    assert!(!mark_incident_seen(ID, Some(&dir)));
    assert!(!mark_incident_seen("../x", Some(&dir)));
    assert!(!mark_incident_seen(&m.id, None));
}

#[test]
fn char_incident_store_update_incident_settles_outcome_and_appends_events() {
    let t = TempDir::new("update");
    let dir = t.inc();
    let m = record(&dir, NOW);
    let patch = IncidentPatch {
        outcome: IncidentOutcome::NotRecovered,
        events: Some(vec![IncidentEvent {
            at: NOW + 1,
            what: "gave up at /home/bob/x".into(),
        }]),
        summary: Some("Failed for /home/bob".into()),
    };
    let u = update_incident(&m.id, &patch, Some(&dir), "/home/bob").unwrap();
    assert_eq!(u.id, m.id);
    assert_eq!(u.outcome, IncidentOutcome::NotRecovered);
    assert_eq!(u.input.summary, "Failed for ~");
    assert_eq!(u.input.events.len(), 2);
    assert_eq!(u.input.events[1].what, "gave up at ~/x");
    assert!(u.issue_title.contains("could not recover automatically"));
    let r = read_incident(&m.id, Some(&dir)).unwrap();
    assert_eq!(r.outcome, IncidentOutcome::NotRecovered);
    // summary None keeps the stored one
    let keep = IncidentPatch {
        outcome: IncidentOutcome::Pending,
        events: None,
        summary: None,
    };
    assert_eq!(
        update_incident(&m.id, &keep, Some(&dir), "/home/bob")
            .unwrap()
            .input
            .summary,
        "Failed for ~"
    );
}

#[test]
fn char_incident_store_update_incident_error_paths() {
    let t = TempDir::new("updateerr");
    let dir = t.inc();
    let patch = IncidentPatch {
        outcome: IncidentOutcome::Recovered,
        events: None,
        summary: None,
    };
    assert!(update_incident(ID, &patch, Some(&dir), "/h").is_none());
    assert!(update_incident("../x", &patch, Some(&dir), "/h").is_none());
    assert!(update_incident(ID, &patch, None, "/h").is_none());
}
