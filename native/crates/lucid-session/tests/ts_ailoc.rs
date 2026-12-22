//! Tests ported from the TS `ailoc` suite.
#![expect(
    clippy::assert_is_empty,
    reason = "assertions kept verbatim from the TS tests"
)]
mod common;
use common::TempDir;
use lucid_session::ailoc_log::*;
use lucid_session::ailoc_read::*;

fn log(d: &TempDir) -> std::path::PathBuf {
    d.path().join("lucid-ailoc.jsonl")
}
fn attribution() -> AiLocCapture {
    AiLocCapture {
        model: "m".into(),
        identity: "i".into(),
        identity_source: "email".into(),
        repo: "r".into(),
        ..Default::default()
    }
}
fn cap(tool: &str, added: f64, removed: f64) -> AiLocCapture {
    AiLocCapture {
        tool: tool.into(),
        added,
        removed,
        ..attribution()
    }
}

#[test]
fn ts_ailoc_log_persists_explicit_successful_mutation_counts_zero_counts_append_nothing() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    record_ailoc(&cap("edit", 7.0, 3.0), Some(&p));
    assert!(record_ailoc(&cap("edit", 0.0, 0.0), Some(&p)).is_none());
    let s = read_ailoc_samples(Some(&p));
    assert_eq!(
        s.iter()
            .map(|s| (s.added, s.removed, s.model.as_str()))
            .collect::<Vec<_>>(),
        [(7.0, 3.0, "m")]
    );
}

#[test]
fn ts_ailoc_log_an_xd_device_call_records_zero_lines_a_real_edit_still_counts() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    let dev = AiLocCapture {
        file_path: Some("xd://knowledge_search".into()),
        ..cap("write", 1.0, 0.0)
    };
    assert!(record_ailoc(&dev, Some(&p)).is_none());
    let real = AiLocCapture {
        file_path: Some("/w/a.ts".into()),
        ..cap("edit", 1.0, 0.0)
    };
    assert!(record_ailoc(&real, Some(&p)).is_some());
    let s = read_ailoc_samples(Some(&p));
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].file_path.as_deref(), Some("/w/a.ts"));
    for u in [
        "xd://knowledge_search",
        "local://notes.md",
        "agent://abc123",
        "skill://caveman",
        "artifact://x",
        "proc://1",
        "mcp://res",
    ] {
        assert!(is_internal_uri(u), "{u}");
    }
    for u in [
        "src/app.ts",
        "/w/a.ts",
        "C:\\w\\a.ts",
        "file:///w/a.ts",
        "https://example.com/x.html",
        "",
    ] {
        assert!(!is_internal_uri(u), "{u}");
    }
}

#[test]
fn ts_ailoc_log_empty_logs_and_blank_attribution_remain_honest() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    assert!(read_ailoc_samples(Some(&p)).is_empty());
    let blank = AiLocCapture {
        tool: "write".into(),
        added: 1.0,
        ..Default::default()
    };
    record_ailoc(&blank, Some(&p));
    let s = &read_ailoc_samples(Some(&p))[0];
    assert_eq!(
        [
            s.model.as_str(),
            s.identity.as_str(),
            s.identity_source.as_str()
        ],
        ["unknown"; 3]
    );
}

#[test]
fn ts_ailoc_log_invalid_counts_cannot_corrupt_dashboard_totals() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    for added in [-1.0, f64::NAN, f64::INFINITY, 0.5] {
        assert!(
            record_ailoc(&cap("edit", added, 0.0), Some(&p)).is_none(),
            "{added}"
        );
    }
    assert!(read_ailoc_samples(Some(&p)).is_empty());
}

#[test]
fn ts_ailoc_log_roll_up_sums_counts_by_model_repo_and_identity() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    let c = |model: &str, tool: &str, a: f64, r: f64| AiLocCapture {
        model: model.into(),
        repo: "/lucid".into(),
        ..cap(tool, a, r)
    };
    record_ailoc(&c("opus", "write", 3.0, 0.0), Some(&p));
    record_ailoc(&c("opus", "edit", 1.0, 0.0), Some(&p));
    record_ailoc(&c("gpt", "edit", 1.0, 1.0), Some(&p));
    let agg = aggregate_ailoc(&read_ailoc_samples(Some(&p)), "2026-07-13T00:00:00Z").unwrap();
    assert_eq!(
        agg.totals,
        AiLocTotals {
            added: 5.0,
            removed: 1.0,
            edits: 3,
            models: 2,
            repos: 1
        }
    );
    assert_eq!(agg.identities, ["i"]);
    assert_eq!(
        agg.by_model.iter().find(|m| m.model == "opus"),
        Some(&AiLocByModel {
            model: "opus".into(),
            added: 4.0,
            removed: 0.0,
            edits: 2
        })
    );
    assert_eq!(
        agg.by_model
            .iter()
            .find(|m| m.model == "gpt")
            .unwrap()
            .removed,
        1.0
    );
    assert!(aggregate_ailoc(&[], "2026-07-13T00:00:00Z").is_none());
}

// characterization of ailoc_read (no TS tests)

fn write_log(d: &TempDir, text: &str) -> std::path::PathBuf {
    let p = log(d);
    std::fs::write(&p, text).expect("write ailoc log");
    p
}

#[test]
fn read_missing_file_is_empty() {
    let d = TempDir::new("ailoc");
    assert!(read_ailoc_samples(Some(&log(&d))).is_empty());
}

#[test]
fn read_skips_blank_torn_and_modelless_lines_and_defaults_fields() {
    let d = TempDir::new("ailoc");
    let p = write_log(
        &d,
        "\n  \n{torn\n[1]\nnull\n{\"x\":1}\n{\"model\":\"m\"}\n{\"model\":\"n\",\"ts\":5,\"added\":\"4\",\"filePath\":null,\"sessionId\":\"\",\"repo\":7}\n{\"model\":3}\n{\"model\":\"half",
    );
    let s = read_ailoc_samples(Some(&p));
    assert_eq!(s.len(), 2);
    assert_eq!(
        s[0],
        AiLocSample {
            id: String::new(),
            ts: 0.0,
            model: "m".into(),
            identity: "unknown".into(),
            identity_source: "unknown".into(),
            repo: String::new(),
            file_path: None,
            tool: "edit".into(),
            added: 0.0,
            removed: 0.0,
            session_id: None
        }
    );
    assert_eq!(
        (
            s[1].ts,
            s[1].added,
            s[1].repo.as_str(),
            s[1].session_id.clone()
        ),
        (5.0, 4.0, "7", None)
    );
}

#[test]
fn read_parses_camel_case_keys() {
    let d = TempDir::new("ailoc");
    let p = write_log(
        &d,
        "{\"id\":\"a\",\"ts\":1,\"model\":\"m\",\"identity\":\"i\",\"identitySource\":\"s\",\"repo\":\"r\",\"filePath\":\"f\",\"tool\":\"t\",\"added\":2,\"removed\":3,\"sessionId\":\"S\"}\n",
    );
    let s = read_ailoc_samples(Some(&p));
    assert_eq!(s[0].identity_source, "s");
    assert_eq!(s[0].file_path.as_deref(), Some("f"));
    assert_eq!(s[0].session_id.as_deref(), Some("S"));
}

fn smp(model: &str, repo: &str, ident: &str, a: f64, r: f64) -> AiLocSample {
    AiLocSample {
        id: String::new(),
        ts: 0.0,
        model: model.into(),
        identity: ident.into(),
        identity_source: "s".into(),
        repo: repo.into(),
        file_path: None,
        tool: "edit".into(),
        added: a,
        removed: r,
        session_id: None,
    }
}

#[test]
fn aggregate_sorts_models_and_rows_by_added_desc_and_identities_alphabetically() {
    let s = [
        smp("a", "r1", "zed", 1.0, 0.0),
        smp("b", "", "amy", 9.0, 0.0),
        smp("a", "r2", "amy", 5.0, 2.0),
    ];
    let g = aggregate_ailoc(&s, "now").unwrap();
    assert_eq!(
        g.by_model
            .iter()
            .map(|m| (m.model.as_str(), m.added, m.edits))
            .collect::<Vec<_>>(),
        [("b", 9.0, 1), ("a", 6.0, 2)]
    );
    assert_eq!(
        g.rows.iter().map(|r| r.added).collect::<Vec<_>>(),
        [9.0, 5.0, 1.0]
    );
    assert_eq!(g.identities, ["amy", "zed"]);
    assert_eq!(
        g.totals,
        AiLocTotals {
            added: 15.0,
            removed: 2.0,
            edits: 3,
            models: 2,
            repos: 2
        }
    );
    assert_eq!(g.generated_at, "now");
}

#[test]
fn aggregate_caps_rows_at_50_but_not_by_model() {
    let s: Vec<_> = (0..70)
        .map(|i| smp(&format!("m{i}"), "r", "i", f64::from(i), 0.0))
        .collect();
    let g = aggregate_ailoc(&s, "n").unwrap();
    assert_eq!(g.rows.len(), 50);
    assert_eq!(g.by_model.len(), 70);
    assert_eq!(g.rows[0].added, 69.0);
}

#[test]
fn aggregate_ties_keep_first_seen_order() {
    let s = [smp("x", "r", "i", 1.0, 0.0), smp("y", "r", "i", 1.0, 0.0)];
    assert_eq!(
        aggregate_ailoc(&s, "n")
            .unwrap()
            .by_model
            .iter()
            .map(|m| m.model.as_str())
            .collect::<Vec<_>>(),
        ["x", "y"]
    );
}

#[test]
fn log_file_lines_round_trip_through_camel_case_json() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    let c = AiLocCapture {
        file_path: Some("a.ts".into()),
        session_id: Some("S1".into()),
        ..cap("edit", 2.0, 1.0)
    };
    let sample = record_ailoc(&c, Some(&p)).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["identitySource"], "email");
    assert_eq!(v["filePath"], "a.ts");
    assert_eq!(v["sessionId"], "S1");
    assert!(!sample.id.is_empty());
    assert!(text.ends_with('\n'));
    // no session id: the key is omitted, filePath is null
    let p2 = d.path().join("2.jsonl");
    record_ailoc(&cap("edit", 1.0, 0.0), Some(&p2));
    let v2: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&p2).unwrap().trim()).unwrap();
    assert!(v2.get("sessionId").is_none());
    assert!(v2["filePath"].is_null());
}

#[test]
fn record_creates_missing_parent_dirs_and_appends() {
    let d = TempDir::new("ailoc");
    let p = d.path().join("a/b/c.jsonl");
    record_ailoc(&cap("edit", 1.0, 0.0), Some(&p));
    record_ailoc(&cap("edit", 2.0, 0.0), Some(&p));
    assert_eq!(read_ailoc_samples(Some(&p)).len(), 2);
}

#[test]
fn record_failure_is_swallowed() {
    let d = TempDir::new("ailoc");
    let blocker = d.path().join("file");
    std::fs::write(&blocker, "x").unwrap();
    assert!(record_ailoc(&cap("edit", 1.0, 0.0), Some(&blocker.join("sub/x.jsonl"))).is_none());
}

#[test]
fn only_removed_lines_count_and_empty_tool_defaults_to_edit() {
    let d = TempDir::new("ailoc");
    let p = log(&d);
    let s = record_ailoc(
        &AiLocCapture {
            added: 0.0,
            removed: 4.0,
            ..attribution()
        },
        Some(&p),
    )
    .unwrap();
    assert_eq!(s.tool, "edit");
    assert_eq!(s.removed, 4.0);
}

#[test]
fn is_internal_uri_scheme_rules() {
    assert!(is_internal_uri("XD://x"));
    assert!(
        !is_internal_uri("FILE://x")
            && !is_internal_uri("HTTP://x")
            && !is_internal_uri("HTTPS://x")
    );
    assert!(!is_internal_uri("1abc://x") && !is_internal_uri("://x") && !is_internal_uri("a:/x"));
    assert!(is_internal_uri("a+b.c-d://x"));
}

#[test]
fn char_ailoc_nan_added_does_not_panic_the_sort() {
    // `"added":"abc"` reads as NaN; std's sort may panic on a non-total comparator from 21 items.
    let samples: Vec<AiLocSample> = (0..64)
        .map(|i| AiLocSample {
            id: format!("{i}"),
            ts: 1.0,
            model: format!("m{i}"),
            identity: "i".into(),
            identity_source: "email".into(),
            repo: format!("r{i}"),
            file_path: None,
            tool: "edit".into(),
            added: if i % 3 == 0 {
                f64::NAN
            } else {
                f64::from((i * 37) % 11)
            },
            removed: 0.0,
            session_id: None,
        })
        .collect();
    let s = aggregate_ailoc(&samples, "2026-01-01T00:00:00.000Z");
    assert!(s.is_some());
}
