// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/network_store.test.ts` and of the store tests of `desktop/network_cases.test.ts` (ADR-0843):
//! limits of the host function and the rules for writing the two network store files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_policy::egress_policy::{
    EgressChoice, EgressStore, EgressVerdict, RememberKind, apply_egress_choice, decide_egress,
    is_private_or_lan_host, load_egress, record_egress_at,
};
use lucid_policy::network_whitelist::{
    EntryKind, NetZone, PartialEgressPosture, TrustScope, WhitelistContext, WhitelistEntry,
    edit_whitelist, empty_store, load_whitelist, normalize_host, parse_host_entry, remove_entry,
    save_whitelist, set_posture, update_whitelist, upsert_entry,
};

#[test]
fn an_authority_over_1024_characters_has_no_host_and_a_long_path_or_query_does_not_matter() {
    let user = |n: usize| format!("{}@example.com", "u".repeat(n - "@example.com".len()));
    let host = Some("example.com".to_owned());
    for scheme in ["", "https://", "https:///", "HTTP:/"] {
        let fits = format!("{scheme}{}", user(1024));
        assert_eq!(normalize_host(&fits), host, "{scheme}");
        let over = format!("{scheme}{}", user(1025));
        assert_eq!(normalize_host(&over), None, "{scheme}");
    }
    let (a, b) = ("a".repeat(50_000), "b".repeat(50_000));
    assert_eq!(
        normalize_host(&format!("https://example.com/{a}?q={b}")),
        host
    );
    assert_eq!(normalize_host(&format!("example.com?q={b}")), host);
}

/// The saves of one process wait for each other. The test with hundreds of them and the one that dates a lock
/// would otherwise run together, and on a busy machine the lock would go stale before its save had its turn.
fn no_other_saves() -> MutexGuard<'static, ()> {
    static SAVES: Mutex<()> = Mutex::new(());
    SAVES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn answers_given_at_the_same_time_are_all_saved() {
    const EACH: usize = 40;
    let _saves = no_other_saves();
    let dir = std::env::temp_dir().join(format!("lucid-answers-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("a folder");
    let (egress, whitelist) = (dir.join("egress.json"), dir.join("netwl.json"));
    std::thread::scope(|scope| {
        for thread in 0..8 {
            let (egress, whitelist) = (&egress, &whitelist);
            scope.spawn(move || {
                for n in 0..EACH {
                    let url = format!("https://t{thread}n{n}.example/");
                    let choice = if n % 2 == 0 {
                        EgressChoice::AskSite
                    } else {
                        EgressChoice::AllowSite
                    };
                    record_egress_at(egress, whitelist, &url, choice, None).expect("saved");
                }
            });
        }
    });
    let store = load_egress(&egress);
    fs::remove_dir_all(&dir).expect("removed");
    assert!(!store.unreadable);
    assert_eq!(
        (store.always_ask_hosts.len(), store.allow_hosts.len()),
        (8 * EACH / 2, 8 * EACH / 2)
    );
}

#[test]
fn long_input_is_read_in_one_pass() {
    const N: usize = 100_000;
    let dots = ".".repeat(N);
    let labels = "a.".repeat(N);
    let inputs = [
        format!("https://a{dots}b/"),
        format!("{dots}:x"),
        format!("{dots}:1x"),
        format!("{labels}::g"),
        format!("{}g", "1:".repeat(N)),
        format!("{labels}:/x"),
        format!("https:{labels}"),
    ];
    let start = thread_time();
    for t in &inputs {
        assert_eq!(normalize_host(t), None);
        let _ = parse_host_entry(t);
    }
    // Read again from every character, this takes minutes.
    let spent = thread_time().saturating_sub(start);
    assert!(spent < Duration::from_secs(20), "{spent:?}");
}

/// The time this thread has had a processor: a loaded machine does not count against the reading. Without
/// Linux's counter it is the time of day.
fn thread_time() -> Duration {
    let ran = fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split(' ').next()?.parse().ok());
    ran.map_or_else(
        || {
            static ZERO: LazyLock<Instant> = LazyLock::new(Instant::now);
            ZERO.elapsed()
        },
        Duration::from_nanos,
    )
}

fn asks(url: &str, store: &EgressStore) -> bool {
    let ctx = WhitelistContext::default();
    decide_egress(url, &ctx, None, &empty_store(), store).verdict == EgressVerdict::Prompt
}

fn danger() -> EgressStore {
    EgressStore {
        danger_mode: true,
        ..EgressStore::default()
    }
}

#[test]
fn a_target_with_a_backslash_has_no_host_and_asks() {
    for url in [
        "https://example.com\\",
        "https://example.com\\@example.org/",
        "example.com\\docs",
        "https:\\\\example.com",
    ] {
        assert_eq!(normalize_host(url), None, "{url}");
        assert!(asks(url, &danger()), "{url}");
    }
}

#[test]
fn the_documented_metadata_addresses_ask_and_an_exact_entry_allows_one() {
    for url in [
        "http://169.254.170.23/v1/credentials",
        "http://[fd00:ec2::23]/v1/credentials",
        "http://[fd20:ce::254]/",
        "http://[fd00:c1::a9fe:a9fe]/opc/v2/instance/",
    ] {
        assert!(asks(url, &EgressStore::default()), "{url}");
        assert!(asks(url, &danger()), "{url}");
        let exact = EgressStore {
            allow_hosts: vec![normalize_host(url).expect("a host")],
            ..EgressStore::default()
        };
        assert!(!asks(url, &exact), "{url}");
    }
}

#[test]
fn a_saved_choice_is_stored_under_the_host_name() {
    let empty = EgressStore::default();
    let url = "https://user@Example.com.:8443/x";
    let s = apply_egress_choice(&empty, url, EgressChoice::AllowSite);
    assert_eq!(s.allow_hosts, ["example.com"]);
    let url = "http://[2001:db8::1]:8080/";
    let s = apply_egress_choice(&empty, url, EgressChoice::AskSite);
    assert_eq!(s.always_ask_hosts, ["2001:db8::1"]);
}

// ---- store files -------------------------------------------------------------------------------

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("lucid-netstore-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("temp dir");
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry() -> WhitelistEntry {
    WhitelistEntry::new(
        "n1",
        EntryKind::Domain,
        "example.com",
        NetZone::External,
        TrustScope::Always,
    )
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Whitelist,
    Egress,
}
const KINDS: [Kind; 2] = [Kind::Whitelist, Kind::Egress];

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Whitelist => "netwl.json",
            Kind::Egress => "egress.json",
        }
    }
    /// Loads the store, adds example.com and saves it.
    fn save(self, path: &Path) {
        match self {
            Kind::Whitelist => {
                let _ = save_whitelist(path, &upsert_entry(&load_whitelist(path), &entry()));
            }
            Kind::Egress => {
                // A whitelist of its own, outside the folder a test lists.
                let other = std::env::temp_dir()
                    .join(format!("lucid-netstore-wl-{}", std::process::id()))
                    .join("netwl.json");
                let url = "https://example.com/";
                let choice = EgressChoice::AllowSite;
                let _ = record_egress_at(path, &other, url, choice, None);
            }
        }
    }
    fn unreadable(self, path: &Path) -> bool {
        match self {
            Kind::Whitelist => load_whitelist(path).unreadable,
            Kind::Egress => load_egress(path).unreadable,
        }
    }
}

/// The names in `dir`, the folder of the lock files aside.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n != "locks")
        .collect();
    names.sort();
    names
}

/// The text of every `.bad` copy of `name` in `dir`.
fn copies(dir: &Path, name: &str) -> Vec<String> {
    names(dir)
        .into_iter()
        .filter(|n| n.starts_with(name) && Path::new(n).extension().is_some_and(|e| e == "bad"))
        .map(|n| fs::read_to_string(dir.join(n)).expect("copy"))
        .collect()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read")
}

#[test]
fn a_path_that_is_present_but_is_not_a_readable_file_is_marked_and_left_alone() {
    let t = Tmp::new("dir");
    for kind in KINDS {
        let path = t.0.join(kind.name());
        fs::create_dir(&path).expect("dir");
        assert!(kind.unreadable(&path), "{kind:?}");
        kind.save(&path);
        assert!(path.is_dir(), "{kind:?}");
    }
    assert_eq!(names(&t.0), ["egress.json", "netwl.json"]);
}

#[test]
fn saving_keeps_a_copy_of_a_file_that_could_not_be_read() {
    for kind in KINDS {
        let t = Tmp::new(&format!("copy-{}", kind.name()));
        let path = t.0.join(kind.name());
        let before = r#"{"posture":{"allowAll":false"#;
        fs::write(&path, before).expect("write");
        kind.save(&path);
        assert!(read(&path).contains("example.com"), "{kind:?}");
        assert!(!read(&path).contains("unreadable"), "{kind:?}");
        assert_eq!(copies(&t.0, kind.name()), [before], "{kind:?}");
    }
}

#[test]
fn saving_a_readable_file_leaves_no_copy_and_no_temp_file() {
    for kind in KINDS {
        let t = Tmp::new(&format!("clean-{}", kind.name()));
        let path = t.0.join(kind.name());
        fs::write(&path, "{}").expect("write");
        kind.save(&path);
        assert_eq!(names(&t.0), [kind.name()], "{kind:?}");
    }
}

#[test]
fn an_egress_file_whose_lists_are_not_lists_is_copied_before_it_is_replaced() {
    let t = Tmp::new("lists");
    let path = t.0.join("egress.json");
    let before = r#"{"alwaysAskHosts":"example.org"}"#;
    fs::write(&path, before).expect("write");
    Kind::Egress.save(&path);
    assert_eq!(copies(&t.0, "egress.json"), [before]);
}

#[test]
fn a_store_loaded_as_unreadable_is_still_copied_after_edits() {
    let t = Tmp::new("late");
    let netwl = t.0.join("netwl.json");
    fs::write(&netwl, "[").expect("write");
    let off = PartialEgressPosture {
        allow_all: Some(false),
        allow_web_search: None,
    };
    let w = load_whitelist(&netwl);
    let w = upsert_entry(&remove_entry(&set_posture(&w, &off), "x"), &entry());
    let before = r#"{"alwaysAskHosts":["example.org"],"entries":[]}"#;
    fs::write(&netwl, before).expect("write");
    save_whitelist(&netwl, &w).expect("saved");
    assert_eq!(copies(&t.0, "netwl.json"), [before]);
}

#[test]
fn a_store_not_loaded_from_a_file_that_cannot_be_read_is_saved_with_both_toggles_off() {
    let t = Tmp::new("fresh");
    let path = t.0.join("netwl.json");
    let before = r#"{"posture":{"allowAll":false"#;
    fs::write(&path, before).expect("write");
    save_whitelist(&path, &upsert_entry(&empty_store(), &entry())).expect("saved");
    let saved = load_whitelist(&path);
    assert!(!saved.posture.allow_all && !saved.posture.allow_web_search);
    assert_eq!(saved.entries, [entry()]);
    assert_eq!(copies(&t.0, "netwl.json"), [before]);

    // The user's own switch over the store as loaded is kept.
    fs::write(&path, before).expect("write");
    let on = PartialEgressPosture {
        allow_all: Some(true),
        allow_web_search: None,
    };
    save_whitelist(&path, &set_posture(&load_whitelist(&path), &on)).expect("saved");
    let saved = load_whitelist(&path);
    assert!(saved.posture.allow_all && !saved.posture.allow_web_search);
}

#[test]
fn store_files_over_the_size_or_depth_limit_are_marked_and_a_group_must_be_hex() {
    let t = Tmp::new("limits");
    let (netwl, egress) = (t.0.join("netwl.json"), t.0.join("egress.json"));
    let deep = format!(r#"{{"x":{}{}}}"#, "[".repeat(600), "]".repeat(600));
    let long = format!(r#"{{"x":"{}"}}"#, "a".repeat(4 << 20));
    for text in [&deep, &long] {
        fs::write(&egress, text).expect("write");
        assert!(load_egress(&egress).unreadable);
    }
    fs::write(&netwl, &deep).expect("write");
    assert!(load_whitelist(&netwl).unreadable);
    fs::write(&netwl, "{}").expect("write");
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&netwl)
        .expect("open");
    file.set_len((64 << 20) + 1).expect("grow");
    assert!(load_whitelist(&netwl).unreadable);

    assert!(is_private_or_lan_host("fd00::1"));
    assert!(!is_private_or_lan_host("fd0g::1"));
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").mode() & 0o777
    }

    #[test]
    fn a_fifo_is_marked_without_waiting_for_a_writer() {
        let t = Tmp::new("fifo");
        for kind in KINDS {
            let path = t.0.join(kind.name());
            let made = std::process::Command::new("mkfifo").arg(&path).status();
            assert!(made.expect("mkfifo").success());
            assert!(kind.unreadable(&path), "{kind:?}");
        }
    }

    #[test]
    fn saving_replaces_the_file_whole_for_the_user_only() {
        for kind in KINDS {
            let t = Tmp::new(&format!("whole-{}", kind.name()));
            let (path, old) = (t.0.join(kind.name()), t.0.join("old"));
            fs::write(&path, "{}").expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("mode");
            // A second name for the old file: a rename leaves its bytes alone.
            fs::hard_link(&path, &old).expect("link");
            kind.save(&path);
            assert!(read(&path).contains("example.com"), "{kind:?}");
            assert_eq!(read(&old), "{}", "{kind:?}");
            assert_eq!(mode(&path), 0o600, "{kind:?}");
        }
    }

    #[test]
    fn a_save_keeps_a_link_and_writes_its_target() {
        for kind in KINDS {
            for how in ["absolute", "relative"] {
                let t = Tmp::new(&format!("link-{how}-{}", kind.name()));
                let (omp, dot) = (t.0.join("omp"), t.0.join("dot"));
                fs::create_dir(&omp).expect("dir");
                fs::create_dir(&dot).expect("dir");
                fs::write(dot.join(kind.name()), "{}").expect("write");
                let to = if how == "absolute" {
                    dot.join(kind.name())
                } else {
                    Path::new("../dot").join(kind.name())
                };
                let path = omp.join(kind.name());
                symlink(to, &path).expect("link");
                kind.save(&path);
                assert!(path.is_symlink(), "{kind:?} {how}");
                assert!(read(&dot.join(kind.name())).contains("example.com"));
                assert_eq!(names(&dot), [kind.name()]);
            }
        }
    }

    #[test]
    fn a_link_to_a_missing_file_writes_the_target_when_its_folder_exists() {
        for kind in KINDS {
            let t = Tmp::new(&format!("dangling-{}", kind.name()));
            let real = t.0.join("real");
            fs::create_dir_all(real.join("omp")).expect("dir");
            fs::create_dir(real.join("dot")).expect("dir");
            // The folder is itself a link, and the file is reached through a second link.
            let omp = t.0.join("omp");
            symlink(real.join("omp"), &omp).expect("link");
            let path = omp.join(kind.name());
            symlink("../dot/first", &path).expect("link");
            symlink("last.json", real.join("dot/first")).expect("link");
            assert!(kind.unreadable(&path), "a link to nowhere is present");
            kind.save(&path);
            assert!(path.is_symlink(), "{kind:?}");
            assert!(read(&real.join("dot/last.json")).contains("example.com"));
            assert!(
                copies(&omp, kind.name()).is_empty(),
                "there was no old text"
            );
        }
    }

    #[test]
    fn a_link_into_a_missing_folder_stays_as_it_is_and_keeps_asking() {
        for kind in KINDS {
            let t = Tmp::new(&format!("gone-{}", kind.name()));
            let path = t.0.join(kind.name());
            symlink(t.0.join("gone").join(kind.name()), &path).expect("link");
            kind.save(&path);
            assert!(path.is_symlink(), "{kind:?}");
            assert!(!t.0.join("gone").exists(), "{kind:?}");
            assert!(kind.unreadable(&path), "{kind:?}");
        }
    }

    #[test]
    fn a_link_through_dot_dot_of_a_linked_folder_is_written_where_the_system_finds_it() {
        for kind in KINDS {
            for present in [false, true] {
                let t = Tmp::new(&format!("dotdot-{present}-{}", kind.name()));
                let (omp, real) = (t.0.join("omp"), t.0.join("real"));
                fs::create_dir(&omp).expect("dir");
                fs::create_dir_all(real.join("deep")).expect("dir");
                symlink(real.join("deep"), omp.join("ln")).expect("link");
                let path = omp.join(kind.name());
                symlink("ln/../x.json", &path).expect("link"); // the system reads real/x.json
                fs::write(omp.join("x.json"), "another file").expect("write");
                if present {
                    fs::write(real.join("x.json"), "{}").expect("write");
                }
                kind.save(&path);
                assert_eq!(read(&omp.join("x.json")), "another file");
                assert!(path.is_symlink(), "{kind:?}");
                assert!(read(&real.join("x.json")).contains("example.com"));
            }
        }
    }
}

const DROPPED: &str = r#"{"version":1,"posture":{"allowAll":true,"allowWebSearch":true},"entries":[{"id":"w1","kind":"domain","pattern":"example.org","zone":"external","scope":"projct","project":"/a"}]}"#;

#[test]
fn work_nobody_asked_for_leaves_a_whitelist_with_an_entry_it_cannot_use() {
    let t = Tmp::new("dropped");
    let path = t.0.join("netwl.json");
    fs::write(&path, DROPPED).expect("write");
    assert_eq!(load_whitelist(&path).dropped, ["example.org"]);
    assert!(!update_whitelist(&path, |s| upsert_entry(&s, &entry())));
    assert_eq!(read(&path), DROPPED);
}

#[test]
fn a_change_the_user_makes_keeps_the_old_text_when_an_entry_was_left_out() {
    let t = Tmp::new("dropped-edit");
    let path = t.0.join("netwl.json");
    fs::write(&path, DROPPED).expect("write");
    let saved = edit_whitelist(&path, |s| upsert_entry(&s, &entry())).expect("saved");
    assert_eq!(saved.entries.len(), 1);
    assert_eq!(copies(&t.0, "netwl.json"), [DROPPED]);
}

#[test]
fn a_site_choice_over_an_unreadable_egress_file_keeps_the_old_whitelist_text() {
    let t = Tmp::new("dropped-choice");
    let (netwl, egress) = (t.0.join("netwl.json"), t.0.join("egress.json"));
    fs::write(&netwl, DROPPED).expect("write");
    fs::write(&egress, "{").expect("write");
    let url = "https://example.com/";
    record_egress_at(&egress, &netwl, url, EgressChoice::AllowSite, None).expect("saved");
    assert_eq!(copies(&t.0, "netwl.json"), [DROPPED]);
}

#[test]
fn an_always_ask_entry_that_cannot_be_read_marks_the_egress_file_and_is_named() {
    let t = Tmp::new("pins");
    let path = t.0.join("egress.json");
    for (text, named) in [
        (
            r#"{"allowHosts":["example.org"],"alwaysAskHosts":["example.com","https://*.example.org",7]}"#,
            &["https://*.example.org", "7"][..],
        ),
        (r#"{"alwaysAskHosts":null}"#, &[]),
    ] {
        fs::write(&path, text).expect("write");
        let store = load_egress(&path);
        assert!(store.unreadable && store.allow_hosts.is_empty(), "{text}");
        assert_eq!(store.bad_pins, named, "{text}");
    }
}

#[test]
fn a_posture_of_the_wrong_type_makes_the_whitelist_unreadable() {
    let t = Tmp::new("posture");
    let path = t.0.join("netwl.json");
    for posture in [
        "null",
        "false",
        "[]",
        r#"{"allowAll":"false"}"#,
        r#"{"allowWebSearch":0}"#,
    ] {
        fs::write(&path, format!(r#"{{"entries":[],"posture":{posture}}}"#)).expect("write");
        assert!(load_whitelist(&path).unreadable, "{posture}");
    }
    fs::write(&path, r#"{"entries":[],"posture":{"allowAll":false}}"#).expect("write");
    let one_key = load_whitelist(&path);
    assert!(!one_key.unreadable && !one_key.posture.allow_all && one_key.posture.allow_web_search);
}

fn lock_of(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".lock");
    PathBuf::from(p)
}

fn ms_from_now(offset: i64) -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970");
    i64::try_from(now.as_millis()).expect("fits") + offset
}

fn hold(path: &Path, ts: i64) {
    let body = format!(r#"{{"pid":{},"token":"x","ts":{ts}}}"#, std::process::id());
    fs::write(lock_of(path), body).expect("lock");
}

#[test]
fn a_lock_older_than_five_seconds_or_dated_ahead_is_taken_over() {
    let t = Tmp::new("stale");
    for (name, ts) in [
        ("old", ms_from_now(-6000)),
        ("ahead", ms_from_now(3_600_000)),
    ] {
        let path = t.0.join(format!("{name}.json"));
        hold(&path, ts);
        assert!(
            update_whitelist(&path, |s| upsert_entry(&s, &entry())),
            "{name}"
        );
        assert!(!lock_of(&path).exists(), "{name}: released");
    }
}

#[test]
fn a_held_lock_is_waited_for_a_short_time_and_then_the_change_is_not_made() {
    let _saves = no_other_saves();
    let t = Tmp::new("held");
    let (netwl, egress) = (t.0.join("netwl.json"), t.0.join("egress.json"));
    // Dated ahead within the five seconds: a busy machine then has nine before the lock counts as left behind.
    hold(&netwl, ms_from_now(4000));
    let start = Instant::now();
    assert!(edit_whitelist(&netwl, |s| s).is_err());
    // No upper limit: a loaded machine takes longer, and a wait of five seconds would have taken the lock over.
    let waited = start.elapsed();
    assert!(waited >= Duration::from_millis(1400), "{waited:?}");
    // A choice is saved whole or not at all: the egress file is not written either.
    let url = "https://example.com/";
    let kind = Some(RememberKind::Local);
    hold(&netwl, ms_from_now(4000));
    assert!(record_egress_at(&egress, &netwl, url, EgressChoice::AllowSite, kind).is_err());
    assert!(!egress.exists() && !netwl.exists());
}

#[test]
fn a_change_whose_lock_was_taken_over_meanwhile_is_not_written() {
    let t = Tmp::new("taken");
    let path = t.0.join("netwl.json");
    let theirs = r#"{"pid":1,"token":"someone-else","ts":0}"#;
    let got = edit_whitelist(&path, |s| {
        fs::write(lock_of(&path), theirs).expect("take");
        upsert_entry(&s, &entry())
    });
    assert!(got.is_err());
    assert!(!path.exists());
    assert_eq!(read(&lock_of(&path)), theirs, "their lock stays");
}

#[cfg(unix)]
#[test]
fn a_folder_that_refuses_the_lock_fails_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new("refused");
    let folder = t.0.join("ro");
    fs::create_dir(&folder).expect("folder");
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).expect("chmod");
    mode(0o500);
    // Root writes there all the same.
    if fs::write(folder.join("probe"), "").is_err() {
        // Waiting for a holder would end in `WouldBlock`.
        let refused = edit_whitelist(&folder.join("netwl.json"), |s| s).expect_err("refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    }
    mode(0o700);
}
