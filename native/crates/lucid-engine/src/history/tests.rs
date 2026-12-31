// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the differential test cannot show: nothing outside the session folders is read or moved, and a damaged file
//! is listed and left as it is.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use super::index::Index;
use super::list::{self, Folder, SpokeFilter};
use super::restore::{self, Restored};

/// A home with a workspace and both session folders, removed afterwards.
struct Home {
    at: PathBuf,
    root: PathBuf,
    archive: PathBuf,
    workspace: PathBuf,
}

impl Home {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let at =
            std::env::temp_dir().join(format!("lucid-history-keep-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(&at).expect("a temporary folder");
        let at = fs::canonicalize(at).expect("there");
        let home = Self {
            root: at.join("sessions"),
            archive: at.join("sessions-archive"),
            workspace: at.join("work"),
            at,
        };
        for folder in [&home.root, &home.archive, &home.workspace] {
            fs::create_dir_all(folder).expect("made");
        }
        home
    }

    fn folder(&self) -> Folder {
        Folder::new(&self.workspace, &self.at)
    }

    /// A chat of the workspace, by `id`.
    fn chat(&self, id: &str, said: &str) -> String {
        format!(
            "{}\n{}\n",
            json!({ "type": "session", "id": id, "cwd": self.workspace }),
            json!({ "type": "message", "message": { "role": "user", "content": said } }),
        )
    }

    fn listed(&self) -> Vec<Value> {
        let listing = list::list(
            &Index::default(),
            &self.root,
            &self.folder(),
            &SpokeFilter::default(),
        );
        listing.sessions.into_iter().map(Value::Object).collect()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.at);
    }
}

fn put(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().expect("in a folder")).expect("made");
    fs::write(path, content).expect("written");
}

#[cfg(unix)]
fn transcript_total(home: &Home, id: &str) -> Value {
    list::transcript(&Index::default(), &home.root, id, 0).0["total"].clone()
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_is_not_followed() {
    use std::os::unix::fs::symlink;

    let home = Home::new();
    let outside = home.at.join("outside");
    put(
        &outside.join("a.jsonl"),
        home.chat("out-a", "kept elsewhere").as_bytes(),
    );
    fs::create_dir_all(home.root.join("w")).expect("made");
    symlink(outside.join("a.jsonl"), home.root.join("w/a.jsonl")).expect("linked");
    symlink(&outside, home.root.join("linked")).expect("linked");
    symlink(&outside, home.archive.join("linked")).expect("linked");

    assert_eq!(home.listed(), Vec::<Value>::new());
    for id in ["out-a", "a.jsonl", "../outside/a.jsonl"] {
        assert_eq!(transcript_total(&home, id), 0, "{id}");
        assert_eq!(
            restore::restore(&Index::default(), &home.root, id),
            None,
            "{id}"
        );
    }
    assert!(outside.join("a.jsonl").exists());
}

#[cfg(unix)]
#[test]
fn a_link_within_the_folder_is_read() {
    use std::os::unix::fs::symlink;

    let home = Home::new();
    put(
        &home.root.join("w/a.jsonl"),
        home.chat("in-a", "here").as_bytes(),
    );
    symlink(home.root.join("w"), home.root.join("again")).expect("linked");
    assert_eq!(transcript_total(&home, "in-a"), 1);
}

#[cfg(unix)]
#[test]
fn a_restore_stays_inside_the_sessions_folder() {
    let home = Home::new();
    let archived = home.archive.join("w/a.jsonl");
    put(&archived, home.chat("s-a", "old").as_bytes());
    let outside = home.at.join("outside");
    fs::create_dir_all(&outside).expect("made");
    std::os::unix::fs::symlink(&outside, home.root.join("w")).expect("linked");

    let restored = restore::restore(&Index::default(), &home.root, "s-a");
    assert!(
        matches!(restored, Some(Restored::Failed(_))),
        "{restored:?}"
    );
    assert!(archived.exists());
    assert!(!outside.join("a.jsonl").exists());
}

#[test]
fn a_restore_never_replaces_a_file() {
    let home = Home::new();
    let (archived, there) = (home.archive.join("w/a.jsonl"), home.root.join("w/a.jsonl"));
    put(&archived, home.chat("s-old", "old").as_bytes());
    put(&there, home.chat("s-new", "new").as_bytes());

    assert_eq!(
        restore::restore(&Index::default(), &home.root, "s-old"),
        Some(Restored::Failed(
            "a session file with that name is already there; nothing was moved".to_owned()
        ))
    );
    assert_eq!(
        fs::read_to_string(&archived).expect("there"),
        home.chat("s-old", "old")
    );
    assert_eq!(
        fs::read_to_string(&there).expect("there"),
        home.chat("s-new", "new")
    );
}

#[test]
fn a_damaged_file_is_listed_and_left_as_it_is() {
    let home = Home::new();
    let own = super::list::omp_session_dir_name(&home.workspace, &home.at, &std::env::temp_dir());
    let broken = home.root.join(&own).join("torn.jsonl");
    let bytes: &[u8] = b"\0\0\0 not a transcript\n\xff\xfe{\n";
    put(&broken, bytes);
    // Another folder's damaged file is not this workspace's.
    put(&home.root.join("-elsewhere/torn2.jsonl"), bytes);

    let rows = home.listed();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["id"], "torn.jsonl");
    assert_eq!(rows[0]["title"], "Damaged session file");
    assert_eq!(rows[0]["damaged"], true);
    assert_eq!(
        restore::clear_ingest(&Index::default(), &home.root, &home.folder()),
        0
    );
    assert_eq!(fs::read(&broken).expect("there"), bytes);
}

#[test]
fn a_line_still_being_written_is_no_damage() {
    let home = Home::new();
    let own = super::list::omp_session_dir_name(&home.workspace, &home.at, &std::env::temp_dir());
    let writing = home.root.join(own).join("new.jsonl");
    put(&writing, b"{\"type\":\"title\"}\n{\"type\":\"sess");
    assert_eq!(home.listed(), Vec::<Value>::new());
}

#[test]
fn a_changed_file_is_read_again_and_a_removed_one_is_gone() {
    let home = Home::new();
    let path = home.root.join("w/a.jsonl");
    put(&path, home.chat("s-a", "first").as_bytes());
    let index = Index::default();
    let title = || {
        let listing = list::list(&index, &home.root, &home.folder(), &SpokeFilter::default());
        listing.sessions.first().map(|r| r["title"].clone())
    };
    assert_eq!(title(), Some(json!("first")));
    put(&path, home.chat("s-a", "second, and longer").as_bytes());
    assert_eq!(title(), Some(json!("second, and longer")));
    fs::remove_file(&path).expect("removed");
    assert_eq!(title(), None);
}
