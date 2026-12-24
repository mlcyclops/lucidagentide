// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rules every writer of a vault directory follows, one test per rule: the lock file, taking over a
//! lock, and what a write leaves behind. Fake secrets, temporary files.

#![expect(
    clippy::unwrap_used,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use lucid_vault::engine_vault::*;
use lucid_vault::vault_store::{ImportEntry, VaultPut, VaultStore};
use serde_json::{Value, json};

const LONG_AGO: Duration = Duration::from_secs(120);

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

fn quick(ms: u64) -> LockOptions {
    LockOptions {
        wait: Duration::from_millis(ms),
        ..LockOptions::default()
    }
}

/// A lock of this very process, two minutes old, with `more` in its body.
fn old_lock_of_ours(lock: &Path, start: Option<Value>) -> String {
    let mut body = json!({"pid": std::process::id(), "token": "other", "ts": now_ms() - 120_000});
    if let Some(start) = start {
        body["start"] = start;
    }
    let body = body.to_string();
    fs::write(lock, &body).unwrap();
    body
}

/// The body of the lock file while it is held.
fn held_body(lock: &Path) -> Value {
    let body = with_file_lock(lock, quick(2000), || Ok(fs::read(lock).unwrap())).expect("held");
    serde_json::from_slice(&body).unwrap()
}

fn set_age(file: &Path, age: Duration) {
    let f = fs::File::options().write(true).open(file).unwrap();
    f.set_modified(SystemTime::now() - age).unwrap();
}

// ---- the lock file ----

#[test]
fn a_lock_says_when_its_holder_started() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    let body = held_body(&lock);
    let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["pid", "token", "ts", "start"]);
    let start = body["start"].as_str().expect("a text");
    #[cfg(target_os = "linux")]
    {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let line = fs::read_to_string("/proc/self/stat").unwrap();
        let ticks = line.rsplit_once(") ").unwrap().1.split(' ').nth(19);
        assert_eq!(start, format!("{}:{}", boot.trim(), ticks.unwrap()));
    }
    #[cfg(target_os = "macos")]
    {
        // Where `ps` may not run there is nothing to compare with; the form is checked then.
        let ps = std::process::Command::new("/bin/ps")
            .args(["-o", "lstart=", "-p", &std::process::id().to_string()])
            .envs([("LC_ALL", "C"), ("TZ", "UTC")])
            .output();
        let printed = ps
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        match printed {
            Some(printed) => assert_eq!(start, printed),
            None => assert_eq!(start.split_whitespace().count(), 5, "{start}"),
        }
    }
    #[cfg(windows)]
    assert!(start.parse::<u64>().unwrap() > 0);
    // The same for every lock of one process.
    assert_eq!(held_body(&lock)["start"], body["start"]);
}

/// The start of this process as a lock has it, moved to a time far from it, in the same form.
fn another_start(lock: &Path) -> String {
    let ours = held_body(lock)["start"]
        .as_str()
        .expect("a start")
        .to_owned();
    let moved = |n: &str, by: u64| (n.parse::<u64>().unwrap() + by).to_string();
    if cfg!(target_os = "linux") {
        let (boot, ticks) = ours.rsplit_once(':').unwrap();
        format!("{boot}:{}", moved(ticks, 1000))
    } else if cfg!(windows) {
        moved(&ours, 10_000_000_000)
    } else {
        // `Wed Dec 23 21:40:01 2026`: another year.
        format!("{} 1999", ours.rsplit_once(' ').unwrap().0)
    }
}

/// A lock of this very process, `age` old, that says it started at `start`.
fn lock_of_ours(lock: &Path, age: Duration, start: &str) -> String {
    let ts = now_ms() - u64::try_from(age.as_millis()).unwrap();
    let body = json!({"pid": std::process::id(), "token": "other", "ts": ts, "start": start});
    let body = body.to_string();
    fs::write(lock, &body).unwrap();
    body
}

#[test]
fn a_live_pid_that_started_at_another_time_owns_no_lock() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    old_lock_of_ours(&lock, Some(json!("another start")));
    with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
    // As soon as the lock is stale, and not for its age: 40 s is under three times the stale time.
    let other = another_start(&lock);
    lock_of_ours(&lock, Duration::from_secs(40), &other);
    with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
}

/// A text that is no start of the form read here shows no other process: the lock goes by its age.
#[test]
fn a_start_that_is_no_mark_is_judged_by_the_age_of_the_lock() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    for start in ["another start", "", "12:34:56"] {
        let body = lock_of_ours(&lock, Duration::from_secs(40), start);
        let e = with_file_lock(&lock, quick(100), || Ok(())).expect_err("held");
        assert!(e.to_string().contains("is held by pid"), "{e}");
        assert_eq!(fs::read_to_string(&lock).unwrap(), body);
        lock_of_ours(&lock, LONG_AGO, start);
        with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
    }
}

#[test]
fn a_live_owner_keeps_its_lock_however_old_it_is() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    let ours = held_body(&lock)["start"].clone();
    let body = old_lock_of_ours(&lock, Some(ours));
    let e = with_file_lock(&lock, quick(100), || Ok(())).expect_err("held");
    assert!(e.to_string().contains("is held by pid"), "{e}");
    assert_eq!(fs::read_to_string(&lock).unwrap(), body);
}

/// Without a start that is a text, a live pid holds the lock for three times the stale time.
#[test]
fn a_lock_without_a_start_goes_by_its_age() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    for start in [None, Some(json!(7))] {
        old_lock_of_ours(&lock, start);
        with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
    }
    let minute_old = |pid: u32| {
        let body = json!({"pid": pid, "token": "other", "ts": now_ms() - 60_000});
        fs::write(&lock, body.to_string()).unwrap();
    };
    minute_old(std::process::id());
    with_file_lock(&lock, quick(100), || Ok(())).expect_err("its holder may still write");
    let mut ended = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    ended.wait().unwrap();
    minute_old(ended.id());
    with_file_lock(&lock, quick(2000), || Ok(())).expect("its holder is gone");
    fs::write(&lock, r#"{"pid":1}"#).unwrap();
    with_file_lock(&lock, quick(100), || Ok(())).expect_err("too young");
    set_age(&lock, LONG_AGO);
    with_file_lock(&lock, quick(2000), || Ok(())).expect("taken over");
}

/// A process that ended and whose parent has not asked for its exit code yet.
#[cfg(target_os = "linux")]
#[test]
fn a_holder_that_ended_owns_no_lock_before_its_parent_noticed() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = child.id();
    let fields = || {
        let line = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let rest = line.rsplit_once(") ").unwrap().1.to_owned();
        rest.split(' ').map(str::to_owned).collect::<Vec<_>>()
    };
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let start = format!("{}:{}", boot.trim(), fields()[19]);
    let body = json!({"pid": pid, "token": "o", "ts": now_ms() - 120_000, "start": start});
    fs::write(&lock, body.to_string()).unwrap();
    with_file_lock(&lock, quick(100), || Ok(())).expect_err("it runs");
    // Not waited for yet.
    child.kill().unwrap();
    let since = Instant::now();
    while fields()[0] != "Z" {
        assert!(since.elapsed() < Duration::from_secs(10), "still there");
        std::thread::sleep(Duration::from_millis(5));
    }
    let taken = with_file_lock(&lock, quick(2000), || Ok(()));
    child.wait().unwrap();
    taken.expect("taken over");
}

#[test]
fn a_young_lock_is_left_alone_whoever_owned_it() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    let body = json!({"pid": std::process::id(), "token": "o", "ts": now_ms(), "start": "another"});
    fs::write(&lock, body.to_string()).unwrap();
    with_file_lock(&lock, quick(100), || Ok(())).expect_err("too young");
    assert!(lock.exists());
}

/// What no engine made is neither waited for nor removed.
#[test]
fn something_else_at_the_name_of_a_lock_is_an_error_at_once() {
    let s = Scratch::new("rules");
    let refused = |lock: &Path| {
        let at = Instant::now();
        let e = with_file_lock(lock, quick(20_000), || Ok(())).expect_err("no lock file");
        assert!(at.elapsed() < Duration::from_secs(10), "{e}");
        assert!(e.to_string().contains("not a lock file"), "{e}");
        assert!(lock.symlink_metadata().is_ok(), "it was left");
    };
    let folder = s.0.join("folder.lock");
    fs::create_dir(&folder).unwrap();
    refused(&folder);
    let large = s.0.join("large.lock");
    fs::write(&large, "x".repeat(4097)).unwrap();
    refused(&large);
    #[cfg(unix)]
    {
        // A link is not followed, wherever it leads.
        fs::write(s.0.join("target"), r#"{"ts":1}"#).unwrap();
        for (name, target) in [("a.lock", "target"), ("b.lock", "nowhere")] {
            let link = s.0.join(name);
            std::os::unix::fs::symlink(s.0.join(target), &link).unwrap();
            refused(&link);
        }
        assert_eq!(
            fs::read_to_string(s.0.join("target")).unwrap(),
            r#"{"ts":1}"#
        );
        let pipe = s.0.join("pipe.lock");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        refused(&pipe);
    }
}

#[cfg(unix)]
#[test]
fn the_file_that_guards_a_takeover_is_not_opened_through_a_link() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    fs::write(&lock, r#"{"ts":1}"#).unwrap();
    let target = s.0.join("target");
    std::os::unix::fs::symlink(&target, s.0.join("secrets.lock.takeover")).unwrap();
    let e = with_file_lock(&lock, quick(20_000), || Ok(())).expect_err("refused");
    assert!(e.to_string().contains("not a lock file"), "{e}");
    assert!(!target.exists(), "nothing was made through the link");
    assert!(lock.exists());
}

#[test]
fn a_takeover_someone_else_is_at_is_waited_for() {
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    fs::write(&lock, r#"{"ts":1}"#).unwrap();
    let guard = fs::File::create(s.0.join("secrets.lock.takeover")).unwrap();
    guard.lock().unwrap();
    with_file_lock(&lock, quick(150), || Ok(())).expect_err("not our turn");
    assert!(lock.exists());
    guard.unlock().unwrap();
    with_file_lock(&lock, quick(2000), || Ok(())).expect("our turn");
}

/// The takeover guard is free once we are done with it, also while other threads start programs.
#[cfg(target_os = "linux")]
#[test]
fn the_takeover_guard_is_free_while_other_threads_start_programs() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let s = Scratch::new("rules");
    let lock = s.0.join("secrets.lock");
    let done = AtomicBool::new(false);
    let mut busy = 0;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    // `pre_exec` makes std fork instead of using posix_spawn, as any child with one does.
                    let mut c = std::process::Command::new("/bin/true");
                    // SAFETY: only sleeps, which is async-signal-safe.
                    unsafe {
                        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
                            std::thread::sleep(Duration::from_millis(5));
                            Ok(())
                        });
                    }
                    let _ = c.status();
                }
            });
        }
        for _ in 0..200 {
            fs::write(&lock, r#"{"ts":1}"#).unwrap();
            with_file_lock(&lock, quick(5000), || Ok(())).expect("taken over");
            let guard = fs::File::open(s.0.join("secrets.lock.takeover")).unwrap();
            busy += u32::from(guard.try_lock().is_err());
        }
        done.store(true, Ordering::Relaxed);
    });
    assert_eq!(busy, 0, "of 200 rounds the guard was still locked");
}

// ---- the write ----

#[test]
fn a_write_removes_what_a_stopped_write_left_and_nothing_else() {
    let s = Scratch::new("rules");
    let dir = s.vault();
    let v = vault(&dir, FakeStore::default());
    v.update(delta(&[("a", "1")], &[])).expect("stored");
    let old = |name: &str| {
        fs::write(dir.join(name), "x").unwrap();
        set_age(&dir.join(name), LONG_AGO);
    };
    let kept = [
        "secrets.v1.json.12.0123456.tmp",
        "secrets.v1.json.12.0123456X.tmp",
        "secrets.v1.json.12.ABCDEF01.tmp",
        "secrets.v1.json.x.01234567.tmp",
        "secrets.v1.json..01234567.tmp",
        "secrets.v1.json.12.01234567.tmp.keep",
        "notes.12.01234567.tmp",
    ];
    for name in kept {
        old(name);
    }
    old("secrets.v1.json.12.01234567.tmp");
    old("secrets.v1.json.4000000.89abcdef.tmp");
    // Another writer may still be at this one.
    fs::write(dir.join("secrets.v1.json.13.01234567.tmp"), "x").unwrap();
    v.update(delta(&[("b", "2")], &[])).expect("stored");
    let mut expected: Vec<&str> = kept.to_vec();
    expected.extend([SECRETS_FILE, "secrets.v1.json.13.01234567.tmp"]);
    expected.sort_unstable();
    assert_eq!(names(&dir), expected);
}

#[test]
fn any_unknown_v_or_alg_is_a_format_of_another_build() {
    for record in [
        json!({"v": null}),
        json!({"v": true}),
        json!({"v": [2]}),
        json!({"v": 2, "alg": null}),
        json!({"v": 1, "alg": 7}),
        json!({"alg": "CHACHA"}),
    ] {
        let s = Scratch::new("rules");
        let dir = s.vault();
        let v = vault(&dir, FakeStore::with(&random_key()));
        v.update(delta(&[("a", "1")], &[])).expect("stored");
        fs::write(dir.join(SECRETS_FILE), record.to_string()).unwrap();
        let e = v
            .update(delta(&[("a", "b")], &[]))
            .expect_err("not our format");
        assert!(e.to_string().contains("left untouched"), "{record}: {e}");
        assert_eq!(names(&dir), [SECRETS_FILE], "{record}");
        let after = fs::read_to_string(dir.join(SECRETS_FILE)).unwrap();
        assert_eq!(after, record.to_string());
    }
}

#[test]
fn a_variable_name_that_is_none_counts_as_not_given() {
    let s = Scratch::new("rules");
    let v = vault(&s.vault(), FakeStore::default());
    let with_env = |value: &str, env: &str| {
        let mut change = delta(&[("token", value)], &[]);
        let patch = VaultMetaPatch {
            env_name: Some(env.to_owned()),
            ..VaultMetaPatch::default()
        };
        change.meta.insert("token".to_owned(), patch);
        change
    };
    v.update(with_env("1", "GOOD_NAME")).expect("stored");
    v.update(with_env("2", "not a name")).expect("stored");
    let entry = v.read().entries["token"].clone();
    assert_eq!(entry.value.expose(), "2");
    assert_eq!(entry.meta.env_name.as_deref(), Some("GOOD_NAME"));
}

/// A git token keeps the host it was saved for; another token has the host it is stored with.
#[test]
fn a_git_token_keeps_its_host_through_every_write() {
    let s = Scratch::new("rules");
    let key = FakeStore::with(&random_key());
    let store = VaultStore::new(vault(&s.vault(), key.clone()));
    let host = || {
        store.vault().read().entries["git_pat_git_acme_dev"]
            .meta
            .host
            .clone()
    };
    let token = VaultPut {
        host: Some("Git.Acme.dev:8443"),
        ..VaultPut::new(
            "git_pat_git_acme_dev",
            "tok-FAKE-1",
            VaultKind::Pat,
            VaultSource::Typed,
        )
    };
    store.put(&token).expect("stored");
    let saved = Some("git.acme.dev:8443".to_owned());
    assert_eq!(host(), saved);
    // Another entry, the same token with another label, a rotation, and a way through a backup.
    store
        .vault()
        .update(delta(&[("other", "x")], &[]))
        .expect("stored");
    assert_eq!(host(), saved);
    let label = VaultPut {
        label: Some("work"),
        host: None,
        ..token
    };
    store.put(&label).expect("stored");
    assert_eq!(host(), saved);
    store
        .rotate("git_pat_git_acme_dev", "tok-FAKE-2", None)
        .expect("rotated");
    assert_eq!(host(), saved);
    let entries: Vec<ImportEntry> = store
        .export_entries()
        .unwrap()
        .iter()
        .map(Into::into)
        .collect();
    let copy = Scratch::new("rules");
    let restored = VaultStore::new(vault(&copy.vault(), key));
    restored.import_entries(&entries).expect("restored");
    assert_eq!(
        restored.vault().read().entries,
        store.vault().read().entries
    );
    // Another token, stored without a host.
    let other = VaultPut {
        value: "tok-FAKE-3",
        ..label
    };
    store.put(&other).expect("stored");
    assert_eq!(host(), None);
    for bad in ["a b", "https://x.y", "x:123456", ":1", "x@y"] {
        let put = VaultPut {
            host: Some(bad),
            ..other
        };
        store.put(&put).expect("stored without");
        assert_eq!(host(), None, "{bad}");
    }
}

/// What another build wrote into an entry, and this one does not know, stays while the value stays.
#[test]
fn fields_this_build_does_not_know_stay_with_an_entry_while_its_value_stays() {
    let s = Scratch::new("rules");
    let dir = s.vault();
    let key = random_key();
    let v = vault(&dir, FakeStore::with(&key));
    v.update(delta(
        &[("a", "value-a"), ("b", "value-b"), ("c", "value-c")],
        &[],
    ))
    .expect("stored");
    // Another build writes the file with two more fields in every entry.
    let unknown: std::collections::BTreeMap<String, Value> = [
        ("zeta".to_owned(), json!({"deep": [1, 2]})),
        ("alpha".to_owned(), Value::Null),
    ]
    .into();
    let mut entries = (*v.read().entries).clone();
    for entry in entries.values_mut() {
        entry.other.clone_from(&unknown);
    }
    let sealed = seal_entries(&crypto(), &key, &entries).expect("sealed");
    fs::write(dir.join(SECRETS_FILE), sealed.to_string()).unwrap();
    let text = serde_json::to_string(&sealed).unwrap();
    assert!(!text.contains("zeta"), "sealed with the rest");

    // Another entry changes, one gets a new label, one a new value.
    let mut change = delta(
        &[("other", "x"), ("b", "value-b"), ("c", "new-value-c")],
        &[],
    );
    let label = VaultMetaPatch {
        label: Some("B".to_owned()),
        ..VaultMetaPatch::default()
    };
    change.meta.insert("b".to_owned(), label);
    v.update(change).expect("stored");
    let now = v.read().entries;
    assert_eq!(now["a"].other, unknown);
    assert_eq!(
        (now["b"].meta.label.as_str(), &now["b"].other),
        ("B", &unknown)
    );
    assert!(now["c"].other.is_empty(), "they went with the old value");
    assert!(now["other"].other.is_empty());
    // A write that changes nothing writes nothing.
    let before = fs::read(dir.join(SECRETS_FILE)).unwrap();
    v.update(delta(&[("a", "value-a")], &[])).expect("stored");
    assert_eq!(fs::read(dir.join(SECRETS_FILE)).unwrap(), before);
}

/// A `kind`, `source` or `scope` that another build wrote with a value this one does not know stays as it was
/// stored while the value of the entry stays, until a write here sets that field.
#[test]
fn a_value_of_a_known_field_that_this_build_does_not_know_stays_as_it_was_stored() {
    let s = Scratch::new("rules");
    let dir = s.vault();
    let key = random_key();
    let v = vault(&dir, FakeStore::with(&key));
    let values = [
        ("a", "value-a"),
        ("b", "value-b"),
        ("c", "value-c"),
        ("d", "value-d"),
    ];
    v.update(delta(&values, &[])).expect("stored");
    let foreign: std::collections::BTreeMap<String, Value> = [
        ("kind".to_owned(), json!("certificate")),
        ("source".to_owned(), json!("synced")),
        ("scope".to_owned(), json!({"type": "team", "id": 7})),
    ]
    .into();
    let mut entries = (*v.read().entries).clone();
    for entry in entries.values_mut() {
        entry.other.clone_from(&foreign);
    }
    let sealed = seal_entries(&crypto(), &key, &entries).expect("sealed");
    fs::write(dir.join(SECRETS_FILE), sealed.to_string()).unwrap();

    // Another entry changes; `b` gets another kind, `d` the kind it shows here, `c` a new value.
    let mut change = delta(
        &[
            ("other", "x"),
            ("b", "value-b"),
            ("c", "new-value-c"),
            ("d", "value-d"),
        ],
        &[],
    );
    let kind = |kind| VaultMetaPatch {
        kind: Some(kind),
        ..VaultMetaPatch::default()
    };
    change.meta.insert("b".to_owned(), kind(VaultKind::Token));
    change.meta.insert("d".to_owned(), kind(VaultKind::Other));
    v.update(change).expect("stored");
    let now = v.read().entries;
    assert_eq!(now["a"].other, foreign);
    assert_eq!(now["a"].meta.kind, VaultKind::Other);
    assert_eq!(now["a"].meta.workspace, None);
    assert_eq!(now["d"].other, foreign);
    let mut without_kind = foreign.clone();
    without_kind.remove("kind");
    assert_eq!(now["b"].other, without_kind);
    assert_eq!(now["b"].meta.kind, VaultKind::Token);
    assert!(now["c"].other.is_empty(), "they went with the old value");
    // A write that changes nothing writes nothing.
    let before = fs::read(dir.join(SECRETS_FILE)).unwrap();
    v.update(delta(&[("a", "value-a")], &[])).expect("stored");
    assert_eq!(fs::read(dir.join(SECRETS_FILE)).unwrap(), before);
}

#[test]
fn a_new_key_ref_has_to_name_a_variable_and_one_that_is_there_still_works() {
    let s = Scratch::new("rules");
    let store = VaultStore::new(vault(&s.vault(), FakeStore::default()));
    let typed = |r| VaultPut::new(r, "value-FAKE", VaultKind::Apikey, VaultSource::Typed);
    let e = store.put(&typed("key:MY-KEY")).expect_err("no variable");
    assert!(e.to_string().contains("variable name"), "{e}");
    store.put(&typed("key:MY_KEY")).expect("a variable");
    // One that came in with a restore.
    let restored = delta(&[("key:MY-KEY", "old-FAKE")], &[]);
    store.vault().update(restored).expect("stored");
    let put = store.put(&typed("key:MY-KEY")).expect("there already");
    assert_eq!(put.value.env_name, None);
    assert_eq!(store.get("key:MY-KEY").unwrap().expose(), "value-FAKE");
}

#[test]
fn the_status_says_which_folder_the_kept_files_are_in() {
    let s = Scratch::new("rules");
    let store = VaultStore::new(vault(&s.vault(), FakeStore::default()));
    assert_eq!(store.vault().status().vault_dir, s.vault());
    assert_eq!(store.status().vault_dir, s.vault());
}
