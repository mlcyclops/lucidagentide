// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/turns_log.test.ts`, the operator notes of `desktop/interject_store.test.ts` and the
//! last-session cases of `desktop/engine_recovery.test.ts`, on the Rust code.
//! The log is written by a chat only, so its cases are inside the module (`turn_life::tests`).

use std::fs;
use std::path::PathBuf;

use lucid_session::turn_life::*;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-life-ts-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("folder");
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The words of the notes that wait for `target`, which are gone from there then.
fn texts(notes: &Notes, target: &str) -> Vec<String> {
    let waiting = notes.drain(target).into_iter();
    waiting.map(|note| note.text).collect()
}

#[test]
fn ts_interject_a_note_is_trimmed_and_reported_pending() {
    let notes = Notes::default();
    assert_eq!(notes.add("master", "  focus on the parser  "), Ok(1));
    assert_eq!(notes.count("master"), 1);
    assert_eq!(texts(&notes, "master"), ["focus on the parser"]);
}

#[test]
fn ts_interject_refuses_empty_notes_and_a_missing_target() {
    let notes = Notes::default();
    assert_eq!(notes.add("master", ""), Err(NoteRefused::Empty));
    assert_eq!(notes.add("master", "   \n\t "), Err(NoteRefused::Empty));
    assert_eq!(notes.count("master"), 0);
    let refused = notes.add("  ", "hello").expect_err("no target");
    assert_eq!(
        (refused.code(), refused.to_string()),
        ("no-target", "target required".into())
    );
}

#[test]
fn ts_interject_accepts_4000_characters_and_refuses_4001_after_the_trim() {
    let notes = Notes::default();
    assert_eq!(notes.add("master", "x".repeat(4000)), Ok(1));
    let over = notes.add("master", "y".repeat(4001)).expect_err("too long");
    assert_eq!(over.to_string(), "note too long (4001 chars; max 4000)");
    assert_eq!(
        notes.add("master", format!("  {}  ", "z".repeat(4000))),
        Ok(2)
    );
    // Counted as JavaScript does.
    assert!(notes.add("master", "\u{1f600}".repeat(2001)).is_err());
}

#[test]
fn ts_interject_eight_wait_per_target_and_draining_makes_room() {
    let notes = Notes::default();
    for i in 0..8 {
        assert_eq!(notes.add("lane-1", format!("note {i}")), Ok(i + 1));
    }
    let ninth = notes.add("lane-1", "one too many").expect_err("full");
    let words = "8 earlier notes are still waiting for the agent's next tool step";
    assert_eq!((ninth.code(), ninth.to_string()), ("cap", words.into()));
    assert_eq!(notes.add("lane-2", "still room here"), Ok(1));
    assert_eq!(notes.drain("lane-1").len(), 8);
    assert_eq!(notes.add("lane-1", "accepted again"), Ok(1));
}

#[test]
fn ts_interject_drains_in_order_once_and_only_its_target() {
    let notes = Notes::default();
    for (target, note) in [
        ("master", "first"),
        ("lane-a", "for a"),
        ("master", "second"),
    ] {
        notes.add(target, note).expect("queued");
    }
    assert_eq!(texts(&notes, "lane-a"), ["for a"]);
    assert_eq!(texts(&notes, "master"), ["first", "second"]);
    assert_eq!(texts(&notes, "master"), [""; 0]);
    assert_eq!(texts(&notes, "never-seen"), [""; 0]);
}

#[test]
fn ts_engine_recovery_last_session_round_trips_and_the_newest_write_wins() {
    let dir = Folder::new("last");
    let path = dir.0.join("nested/lucid-last-session-5319.json");
    let of = |session: &str, at| LastSession {
        session: session.into(),
        cwd: "C:/work".into(),
        at,
        handed_over: None,
    };
    assert!(write_last_session(&path, &of("019a-first", 1.0)));
    assert!(write_last_session(&path, &of("019a-second", 2.0)));
    assert_eq!(read_last_session(&path), Some(of("019a-second", 2.0)));
    assert!(!write_last_session(&path, &of("a/b", 3.0)));
    assert_eq!(read_last_session(&path), Some(of("019a-second", 2.0)));
    let handed = LastSession {
        handed_over: Some("ask".into()),
        ..of("019a-third", 4.0)
    };
    assert!(write_last_session(&path, &handed));
    assert_eq!(read_last_session(&path), Some(handed));
}

#[test]
fn ts_engine_recovery_a_record_that_is_corrupt_or_names_a_path_is_ignored() {
    let dir = Folder::new("bad");
    let path = dir.0.join("bad.json");
    for body in [
        "{not json",
        r#"{"sessionId":"../../etc/passwd","cwd":"x","at":1}"#,
        r#"{"sessionId":"ok-id","cwd":7,"at":1}"#,
    ] {
        fs::write(&path, body).expect("file");
        assert_eq!(read_last_session(&path), None, "{body}");
    }
    assert_eq!(read_last_session(&dir.0.join("absent.json")), None);
    assert!(is_session_id("019a3f2c-7d1e"));
    let long = "x".repeat(129);
    for id in ["", "..\\x", "a b", "a..b", ".a", &long] {
        assert!(!is_session_id(id), "{id}");
    }
}
