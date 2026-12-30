// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/report_store.ts` has no TS tests: these pin each branch of the source.

use lucid_jobs::report_store::{BriefStore, MAX_BRIEF_BYTES, Shelf};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A store in a fresh temp folder, removed on drop.
struct Scratch {
    home: PathBuf,
    store: BriefStore,
}

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let home = std::env::temp_dir().join(format!(
            "lucid-jobs-briefs-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).expect("temp home");
        let store = BriefStore::under_home(&home);
        Self { home, store }
    }

    fn root(&self) -> PathBuf {
        self.home.join(".omp").join("lucid-briefs")
    }

    /// Write `name` in the active folder with a modification time of `secs` after the epoch.
    fn put(&self, name: &str, text: &str, secs: u64) {
        let dir = self.root();
        fs::create_dir_all(&dir).expect("brief dir");
        write_at(&dir.join(name), text, secs);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn write_at(path: &Path, text: &str, secs: u64) {
    fs::write(path, text).expect("write brief");
    let t: SystemTime = UNIX_EPOCH + Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .expect("open brief")
        .set_modified(t)
        .expect("set mtime");
}

#[test]
fn char_save_names_the_file_from_the_id_and_the_role_slug() {
    let s = Scratch::new();
    let rows = [
        ("Product Owner", "1-product-owner.md"),
        ("  -- QA / Test --  ", "2-qa-test.md"),
        ("", "3-brief.md"),
        ("!!!", "4-brief.md"),
        ("\u{65e5}\u{672c}", "5-brief.md"),
        ("Kelvin \u{212a}", "6-kelvin-k.md"),
        (
            "a very long role name that goes past the cap",
            "7-a-very-long-role-name-th.md",
        ),
    ];
    for (i, (role, file)) in (1..).zip(rows) {
        assert_eq!(
            s.store.save(&i.to_string(), role, "# T").expect("saved"),
            file,
            "{role}"
        );
    }
}

#[test]
fn char_save_creates_the_folder_and_read_returns_the_text() {
    let s = Scratch::new();
    let rel = s
        .store
        .save("abc", "dev", "# Title\nbody \u{e9}")
        .expect("saved");
    assert_eq!(
        s.store.read(&rel, Shelf::Active).expect("read"),
        "# Title\nbody \u{e9}"
    );
    let names: Vec<_> = fs::read_dir(s.root())
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["abc-dev.md"], "no temp file is left");
}

#[test]
fn char_save_never_replaces_a_brief() {
    let s = Scratch::new();
    let rel = s.store.save("1", "dev", "old").expect("saved");
    let taken = s
        .store
        .save("1", "dev", "new")
        .expect_err("the name is taken");
    assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(s.store.read(&rel, Shelf::Active).expect("read"), "old");
    let files = fs::read_dir(s.root()).expect("dir").count();
    assert_eq!(files, 1, "no temp file is left");
}

#[test]
fn char_save_refuses_an_id_that_escapes_the_folder() {
    let s = Scratch::new();
    assert!(s.store.save("../../x", "dev", "# T").is_err());
    assert!(!s.home.join("x-dev.md").exists());
}

#[test]
fn char_save_reports_an_unwritable_folder() {
    let s = Scratch::new();
    fs::write(s.home.join(".omp"), "a file, not a folder").expect("block");
    assert!(s.store.save("1", "dev", "# T").is_err());
    // A file where the folder belongs is not taken for a brief that has the name: a caller would try name after name.
    fs::remove_file(s.home.join(".omp")).expect("unblock");
    fs::create_dir(s.home.join(".omp")).expect("folder");
    fs::write(s.root(), "a file, not a folder").expect("block");
    let kind = s
        .store
        .save("1", "dev", "# T")
        .expect_err("no folder")
        .kind();
    assert_ne!(kind, std::io::ErrorKind::AlreadyExists);
}

#[test]
fn char_list_is_newest_first_with_id_role_title_and_time() {
    let s = Scratch::new();
    s.put("100-dev.md", "intro\n#  Shipped things  \n# Second", 10);
    s.put("200-po.md", "no heading here", 30);
    s.put("notes.md", "#\n\nSpans lines", 20);
    s.put("skip.txt", "# not markdown", 40);
    s.put("UPPER.MD", "# wrong extension", 50);
    let rows = s.store.list(50, Shelf::Active);
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.role.as_str(),
                r.title.as_str(),
                r.updated_at_ms,
                r.rel.as_str(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("200", "po", "Engineering Update", 30_000.0, "200-po.md"),
            ("notes.md", "", "Spans lines", 20_000.0, "notes.md"),
            ("100", "dev", "Shipped things", 10_000.0, "100-dev.md"),
        ]
    );
}

#[test]
fn char_list_gives_the_time_as_node_does_before_and_after_1970() {
    let s = Scratch::new();
    let times = [
        ("after.md", UNIX_EPOCH + Duration::from_millis(1001)),
        ("before.md", UNIX_EPOCH - Duration::from_nanos(100)),
    ];
    for (name, at) in times {
        s.put(name, "# t", 0);
        fs::File::options()
            .write(true)
            .open(s.root().join(name))
            .expect("open brief")
            .set_modified(at)
            .expect("set mtime");
    }
    let listed: Vec<f64> = (s.store.list(2, Shelf::Active).iter())
        .map(|r| r.updated_at_ms)
        .collect();
    // `statSync(file).mtimeMs` for these two times.
    assert_eq!(listed, [1001.0, -9.999_999_997_489_795e-5]);
}

#[test]
fn char_list_titles_follow_the_heading_pattern_and_are_capped_at_120() {
    let s = Scratch::new();
    let rows = [
        ("## Sub\n# Top", "Top"),
        ("#NoSpace\r\n# Real\r\nmore", "Real"),
        ("  # indented", "Engineering Update"),
        ("\u{feff}# after a BOM", "Engineering Update"),
        (
            "x\u{2028}# after a line separator",
            "after a line separator",
        ),
        ("#  ", ""),
        ("# ", "Engineering Update"),
        ("#\n", "Engineering Update"),
    ];
    for (i, (text, title)) in rows.into_iter().enumerate() {
        s.put(&format!("{i}-t.md"), text, 1);
        let got = s.store.list(50, Shelf::Active);
        let row = got.iter().find(|r| r.id == i.to_string()).expect("listed");
        assert_eq!(row.title, title, "{text:?}");
    }
    s.put("long-t.md", &format!("# {}", "a".repeat(200)), 1);
    let got = s.store.list(50, Shelf::Active);
    let row = got.iter().find(|r| r.id == "long").expect("listed");
    assert_eq!(row.title, "a".repeat(120));
}

#[test]
fn char_list_applies_the_limit_and_breaks_ties_by_name() {
    let s = Scratch::new();
    for name in ["c-x.md", "a-x.md", "b-x.md"] {
        s.put(name, "# t", 5);
    }
    let rels = |n| -> Vec<String> {
        s.store
            .list(n, Shelf::Active)
            .into_iter()
            .map(|r| r.rel)
            .collect()
    };
    assert_eq!(rels(2), ["a-x.md", "b-x.md"]);
    assert_eq!(rels(0), Vec::<String>::new());
}

#[test]
fn char_list_of_a_missing_folder_is_empty() {
    let s = Scratch::new();
    assert_eq!(s.store.list(50, Shelf::Active), []);
    assert_eq!(s.store.list(50, Shelf::Archived), []);
}

#[test]
fn char_read_rejects_traversal_and_missing_files() {
    let s = Scratch::new();
    s.put("1-a.md", "# t", 1);
    fs::write(s.home.join("outside.md"), "secret").expect("outside");
    for rel in ["../../outside.md", "missing.md", "", "..", "/etc/hostname"] {
        assert!(s.store.read(rel, Shelf::Active).is_err(), "{rel:?}");
    }
    // Node's `join` keeps an absolute `rel` inside the base.
    assert_eq!(s.store.read("/1-a.md", Shelf::Active).expect("read"), "# t");
    assert!(s.store.read("1-a.md", Shelf::Archived).is_err());
}

#[test]
fn char_oversized_briefs_are_neither_read_nor_listed() {
    let s = Scratch::new();
    let limit = usize::try_from(MAX_BRIEF_BYTES).expect("fits");
    s.put("1-a.md", &"a".repeat(limit), 1);
    s.put("2-a.md", &"a".repeat(limit + 1), 2);
    assert_eq!(
        s.store.read("1-a.md", Shelf::Active).expect("read").len(),
        limit
    );
    assert!(s.store.read("2-a.md", Shelf::Active).is_err());
    let rels: Vec<_> = s
        .store
        .list(50, Shelf::Active)
        .into_iter()
        .map(|r| r.rel)
        .collect();
    assert_eq!(rels, ["1-a.md"]);
}

#[cfg(unix)]
#[test]
fn char_a_fifo_is_refused_without_blocking() {
    let s = Scratch::new();
    s.put("1-a.md", "# t", 1);
    let made = std::process::Command::new("mkfifo")
        .arg(s.root().join("pipe.md"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "mkfifo failed");
    assert!(s.store.read("pipe.md", Shelf::Active).is_err());
    assert_eq!(s.store.list(50, Shelf::Active).len(), 1);
}

#[test]
fn char_archive_restore_and_delete_follow_the_two_stages() {
    let s = Scratch::new();
    let rel = s.store.save("1", "dev", "# T").expect("saved");
    assert!(
        s.store.delete(&rel).is_err(),
        "an active brief is not deleted"
    );
    s.store.archive(&rel).expect("archived");
    assert_eq!(s.store.list(50, Shelf::Active), []);
    assert_eq!(s.store.list(50, Shelf::Archived).len(), 1);
    assert_eq!(s.store.read(&rel, Shelf::Archived).expect("read"), "# T");
    assert!(s.store.archive(&rel).is_err(), "it is no longer active");
    s.store.restore(&rel).expect("restored");
    assert_eq!(s.store.list(50, Shelf::Active).len(), 1);
    s.store.archive(&rel).expect("archived");
    s.store.delete(&rel).expect("deleted");
    assert_eq!(s.store.list(50, Shelf::Archived), []);
    assert!(s.store.delete(&rel).is_err(), "nothing left to delete");
}

#[test]
fn char_moves_and_delete_reject_traversal_and_folders() {
    let s = Scratch::new();
    s.store.save("1", "dev", "# T").expect("saved");
    fs::write(s.home.join("outside.md"), "keep").expect("outside");
    assert!(s.store.archive("../../outside.md").is_err());
    assert!(s.store.restore("../../../outside.md").is_err());
    assert!(s.store.delete("../../../outside.md").is_err());
    assert!(s.store.delete("").is_err());
    assert!(s.store.archive("").is_err());
    assert_eq!(
        fs::read_to_string(s.home.join("outside.md")).expect("kept"),
        "keep"
    );
}

#[cfg(unix)]
#[test]
fn char_the_brief_store_refuses_linked_folders() {
    use std::os::unix::fs::symlink;
    for linked in [".omp/lucid-briefs", ".omp/lucid-briefs/archived"] {
        let other = Scratch::new();
        let rel = other.store.save("1", "dev", "# kept").expect("saved");
        other.store.archive(&rel).expect("archived");
        let kept = other.root().join("archived").join(&rel);

        let s = Scratch::new();
        let link = s.home.join(linked);
        fs::create_dir_all(link.parent().expect("parent")).expect("parents");
        symlink(other.home.join(linked), &link).expect("link");

        assert!(s.store.read(&rel, Shelf::Archived).is_err(), "{linked}");
        assert!(s.store.restore(&rel).is_err(), "{linked}");
        assert!(s.store.delete(&rel).is_err(), "{linked}");
        assert_eq!(s.store.list(50, Shelf::Archived), [], "{linked}");
        if linked != ".omp/lucid-briefs/archived" {
            assert!(s.store.save("2", "dev", "x").is_err(), "{linked}");
        }
        assert_eq!(fs::read_to_string(&kept).expect("kept"), "# kept");
        assert_eq!(other.store.list(50, Shelf::Active), [], "{linked}");
    }
}

#[cfg(unix)]
#[test]
fn char_the_brief_store_refuses_linked_files() {
    use std::os::unix::fs::symlink;
    let s = Scratch::new();
    fs::create_dir_all(s.root()).expect("root");
    let outside = s.home.join("outside.md");
    fs::write(&outside, "# outside").expect("outside");
    symlink(&outside, s.root().join("1-a.md")).expect("link");
    assert!(s.store.read("1-a.md", Shelf::Active).is_err());
    assert_eq!(s.store.list(50, Shelf::Active), []);
}

#[test]
fn char_brief_archive_and_restore_never_replace_a_brief() {
    let s = Scratch::new();
    let rel = s.store.save("1", "dev", "old").expect("saved");
    s.store.archive(&rel).expect("archived");
    s.store.save("1", "dev", "new").expect("saved again");
    for refused in [s.store.archive(&rel), s.store.restore(&rel)] {
        let kind = refused.expect_err("the name is taken").kind();
        assert_eq!(kind, std::io::ErrorKind::AlreadyExists);
    }
    assert_eq!(s.store.read(&rel, Shelf::Active).expect("active"), "new");
    assert_eq!(
        s.store.read(&rel, Shelf::Archived).expect("archived"),
        "old"
    );
}

#[test]
fn char_brief_record_debug_leaves_out_the_title() {
    let s = Scratch::new();
    s.store.save("1", "dev", "# rotate secret").expect("saved");
    let shown = format!("{:?}", s.store.list(50, Shelf::Active));
    assert!(!shown.contains("secret"), "{shown}");
}

#[cfg(unix)]
#[test]
fn char_the_brief_store_follows_a_linked_home_and_omp_folder() {
    use std::os::unix::fs::symlink;
    let mine = Scratch::new();
    let omp = mine.home.join("dotfiles-omp");
    fs::create_dir_all(&omp).expect("omp");
    symlink(&omp, mine.home.join(".omp")).expect("link");
    let via = mine.home.join("via");
    symlink(&mine.home, &via).expect("link");

    for store in [
        BriefStore::under_home(&mine.home),
        BriefStore::under_home(&via),
    ] {
        let rel = store.save("1", "dev", "# T").expect("saved");
        assert_eq!(store.list(50, Shelf::Active).len(), 1);
        assert_eq!(store.read(&rel, Shelf::Active).expect("read"), "# T");
        store.archive(&rel).expect("archived");
        store.restore(&rel).expect("restored");
        store.archive(&rel).expect("archived");
        store.delete(&rel).expect("deleted");
    }
    assert!(omp.join("lucid-briefs").is_dir());

    // Below `.omp` links are still refused.
    let outside = mine.home.join("outside.md");
    fs::write(&outside, "# outside").expect("outside");
    symlink(&outside, omp.join("lucid-briefs").join("2-a.md")).expect("link");
    assert!(mine.store.read("2-a.md", Shelf::Active).is_err());
    assert_eq!(mine.store.list(50, Shelf::Active), []);
}

/// On macOS a move that gives the file a second name can, beside a listing, leave the old name resolving: the move
/// back then finds it taken.
#[test]
fn char_a_brief_moved_while_it_is_listed_can_always_be_moved_back() {
    let s = Scratch::new();
    s.put("a-r.md", "# T\n", 1);
    let stop = AtomicBool::new(false);
    let moved = std::thread::scope(|scope| {
        for which in [Shelf::Active, Shelf::Archived] {
            let (store, stop) = (&s.store, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    store.list(50, which);
                }
            });
        }
        let moved = (0..50_000).try_for_each(|round| {
            let archived = s.store.archive("a-r.md");
            archived
                .and_then(|()| s.store.restore("a-r.md"))
                .map_err(|e| (round, e))
        });
        stop.store(true, Ordering::Relaxed);
        moved
    });
    assert!(moved.is_ok(), "{moved:?}");
}
