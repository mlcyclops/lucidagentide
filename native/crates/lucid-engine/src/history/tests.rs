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
fn a_link_that_leads_out_is_read_and_nothing_behind_it_is_moved_or_removed() {
    use std::os::unix::fs::symlink;

    let home = Home::new();
    let outside = home.at.join("outside");
    let own = super::list::omp_session_dir_name(&home.workspace, &home.at, &std::env::temp_dir());
    put(
        &outside.join("a.jsonl"),
        home.chat("out-a", "kept elsewhere").as_bytes(),
    );
    let ingest = home.chat("out-i", super::text::EXTRACT_SYSTEM);
    put(&outside.join("i.jsonl"), ingest.as_bytes());
    symlink(&outside, home.root.join(&own)).expect("linked");
    symlink(&outside, home.archive.join("linked")).expect("linked");

    assert_eq!(home.listed()[0]["id"], "out-a");
    assert_eq!(transcript_total(&home, "out-a"), 1);
    // A path is no id.
    assert_eq!(transcript_total(&home, "../outside/a.jsonl"), 0);
    assert_eq!(
        restore::clear_ingest(&Index::default(), &home.root, &home.folder()),
        0
    );
    assert!(outside.join("i.jsonl").exists());

    fs::remove_file(home.root.join(&own)).expect("unlinked");
    let restored = restore::restore(&Index::default(), &home.root, "out-a");
    assert!(
        matches!(restored, Some(Restored::Failed(_))),
        "{restored:?}"
    );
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

/// A chat that another program holds without letting it be removed, as an editor or a scanner may on Windows: it is
/// not moved, not deleted and not there twice, and both engines say the same.
#[cfg(windows)]
#[test]
fn a_held_chat_stays_where_it_is_and_once() {
    use std::os::windows::fs::OpenOptionsExt as _;

    const SCRIPT: &str = r#"
Bun.plugin({ name: "no-duckdb", setup(b) { b.module("@duckdb/node-api", () => ({ exports: { DuckDBInstance: {} }, loader: "object" })); } });
const { join } = require("node:path");
const s = await import(join(process.env.REPO, "desktop/sessions.ts"));
const [root, cwd] = [process.env.ROOT, process.env.CWD];
console.log(JSON.stringify([s.archiveSession("s-here", { root }), s.deleteSession("s-here", cwd, root), s.restoreSession("s-away", root)]));
"#;
    let home = Home::new();
    let here = home.root.join("w/here.jsonl");
    let away = home.archive.join("w/away.jsonl");
    put(&here, home.chat("s-here", "here").as_bytes());
    put(&away, home.chat("s-away", "away").as_bytes());
    // Others may read and write, and nobody may remove or rename: FILE_SHARE_READ and FILE_SHARE_WRITE.
    let opened = |path: &Path| {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(path)
            .expect("held")
    };
    let held = (opened(&here), opened(&away));

    let ran = std::process::Command::new(
        std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into()),
    )
    .args(["-e", SCRIPT])
    .env("HOME", &home.at)
    .env("USERPROFILE", &home.at)
    .env("REPO", concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
    .env("ROOT", &home.root)
    .env("CWD", &home.workspace)
    .output()
    .expect("bun runs");
    let theirs: Value = serde_json::from_slice(&ran.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&ran.stderr)));
    assert_eq!(theirs[0]["ok"], false, "{theirs}");
    assert_eq!(theirs[1]["ok"], false, "{theirs}");
    assert_eq!(theirs[2]["restored"], false, "{theirs}");

    let ours = restore::restore(&Index::default(), &home.root, "s-away");
    let why = theirs[2]["error"].as_str().expect("why");
    assert_eq!(ours, Some(Restored::Failed(why.to_owned())));
    assert!(!home.root.join("w/away.jsonl").exists(), "there once");
    assert!(!home.archive.join("w/here.jsonl").exists(), "there once");
    assert!(here.is_file() && away.is_file());

    drop(held);
    assert_eq!(
        restore::restore(&Index::default(), &home.root, "s-away"),
        Some(Restored::Done)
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

/// Root reads any file, so there the test would show nothing.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_is_not_damaged_and_is_read_again() {
    use std::os::unix::fs::PermissionsExt as _;

    let home = Home::new();
    let own = super::list::omp_session_dir_name(&home.workspace, &home.at, &std::env::temp_dir());
    let path = home.root.join(&own).join("2026_s-a.jsonl");
    put(&path, home.chat("s-a", "first").as_bytes());
    let mode = |mode| {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("set");
    };
    mode(0o000);
    if fs::read(&path).is_ok() {
        return;
    }
    let index = Index::default();
    let row = || {
        let listing = list::list(&index, &home.root, &home.folder(), &SpokeFilter::default());
        let row = listing.sessions.into_iter().next().expect("listed");
        (
            row.get("title").cloned(),
            row.get("unreadable").cloned(),
            row.get("damaged").cloned(),
        )
    };
    let unread = (
        Some(json!("Session file can't be read right now")),
        Some(json!(true)),
        None,
    );
    assert_eq!(row(), unread);
    // The same date and size: only the permission came back.
    mode(0o644);
    assert_eq!(row(), (Some(json!("first")), None, None));

    // Read once, then not: the title stays.
    put(&path, home.chat("s-a", "a longer first").as_bytes());
    assert_eq!(row().0, Some(json!("a longer first")));
    put(&path, home.chat("s-a", "and a much longer one").as_bytes());
    mode(0o000);
    let kept = (Some(json!("a longer first")), Some(json!(true)), None);
    assert_eq!(row(), kept);
    assert_eq!(row(), kept);
    mode(0o644);
    assert_eq!(row().0, Some(json!("and a much longer one")));
}

#[test]
fn a_message_with_what_cannot_be_held_is_kept() {
    let home = Home::new();
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let path = home.root.join("w/a.jsonl");
    let said = format!(
        "{}{{\"type\":\"message\",\"message\":{{\"role\":\"assistant\",\"usage\":{{\"input\":1e999}},\"content\":[{{\"type\":\"text\",\"text\":\"an answer\"}},{{\"type\":\"toolCall\",\"id\":\"1\",\"name\":\"t\",\"arguments\":{{\"deep\":{deep},\"big\":-1e999,\"s\":\"[1e999\"}}}}]}}}}\n",
        home.chat("s-a", "a question")
    );
    put(&path, said.as_bytes());
    let (page, _) = list::transcript(&Index::default(), &home.root, "s-a", 0);
    assert_eq!(page["messages"][1]["text"], "an answer");

    let picked = super::portable::session_of(
        &said,
        "a",
        super::portable::Pictures::Kept,
        &super::portable::Sanitizer {
            home: "/h".to_owned(),
        },
    )
    .expect("messages");
    assert!(picked.cut);
    let arguments = picked.session["messages"][1]["parts"][1]["arguments"]
        .as_str()
        .expect("text");
    assert!(
        arguments.contains("nested too deeply to keep"),
        "{arguments}"
    );
    assert!(arguments.contains(r#""big":null"#), "{arguments}");
    assert!(arguments.contains(r#""s":"[1e999""#), "{arguments}");
}

#[test]
fn a_file_that_cannot_be_finished_is_removed() {
    let home = Home::new();
    let path = home.root.join("new.jsonl");
    let failed = super::transfer::write_or_remove(&path, |file| {
        std::io::Write::write_all(file, b"half")?;
        Err(std::io::Error::from(std::io::ErrorKind::StorageFull))
    });
    assert_eq!(
        failed.expect_err("full").kind(),
        std::io::ErrorKind::StorageFull
    );
    assert!(!path.exists());

    fs::write(&path, "kept").expect("written");
    let taken = super::transfer::write_or_remove(&path, |_| Ok(()));
    assert_eq!(
        taken.expect_err("there").kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read_to_string(&path).expect("there"), "kept");
}

#[test]
fn a_long_text_is_scanned_in_pieces_that_overlap() {
    use super::transfer::{Gate, SCAN_CHUNK, SCAN_OVERLAP, Verdict, scan_texts};

    let text: String = ('a'..='z').cycle().take(SCAN_CHUNK + 1000).collect();
    let pieces = std::cell::RefCell::new(Vec::new());
    let gate = Gate {
        scan: &|piece| {
            pieces.borrow_mut().push(piece.to_owned());
            Verdict::Clean
        },
        record: &|_| {},
    };
    assert_eq!(scan_texts(&[text.as_str()], &gate), Verdict::Clean);
    let pieces = pieces.into_inner();
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0], text[..SCAN_CHUNK]);
    assert_eq!(pieces[1], text[SCAN_CHUNK - SCAN_OVERLAP..]);
}
