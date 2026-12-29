// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One vault directory used by both engines: this port and `desktop/engine_vault.ts` under Bun, in separate
//! processes. Needs `bun` on PATH. Fake secrets, temporary files, a key file in place of the OS key store.

#![expect(
    clippy::unwrap_used,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod common;

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use lucid_vault::engine_vault::*;
use serde_json::{Value, json};

fn key_file(s: &Scratch) -> PathBuf {
    s.0.join("master.bin")
}

fn ts(s: &Scratch, mode: &str, args: &[&str]) -> Command {
    let mut command = bun("interop_engine_vault.ts", s);
    command.arg(mode).arg(s.vault()).arg(key_file(s)).args(args);
    command
}

fn seen_by_ts(s: &Scratch) -> Value {
    serde_json::from_str(&output(ts(s, "read", &[]))).expect("json")
}

fn open(s: &Scratch) -> EngineVault {
    vault(&s.vault(), FileStore::new(&key_file(s)))
}

/// The entries as the TypeScript prints them.
fn as_json(entries: &VaultEntries) -> Value {
    let number = |n: f64| -> Value { serde_json::from_str(&n.to_string()).expect("number") };
    let mut out = serde_json::Map::new();
    for (r, e) in entries {
        let m = &e.meta;
        let mut o = json!({
            "ref": m.reference, "label": m.label, "kind": m.kind.as_str(), "source": m.source.as_str(),
            "addedAt": number(m.added_at), "updatedAt": number(m.updated_at), "value": e.value.expose(),
        });
        let mut set = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                o[k] = v;
            }
        };
        set(
            "scope",
            m.workspace.as_ref().map(|w| json!({ "workspace": w })),
        );
        set("envName", m.env_name.as_ref().map(|t| json!(t)));
        set("host", m.host.as_ref().map(|t| json!(t)));
        set("rotatedAt", m.rotated_at.map(number));
        set("expiresAt", m.expires_at.map(number));
        set("rotationIntervalDays", m.rotation_interval_days.map(number));
        set("last4", m.last4.as_ref().map(|t| json!(t)));
        out.insert(r.clone(), o);
    }
    Value::Object(out)
}

fn in_ms(ms: u64) -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap() + ms
}

fn sleep_until(at: u64) {
    std::thread::sleep(Duration::from_millis(at.saturating_sub(in_ms(0))));
}

/// Refs and values that differ between the two languages' ideas of text, numbers and defaults.
fn change() -> Value {
    let long = "\u{1f600}".repeat(150);
    json!({
        "set": {
            "key:OPENAI_API_KEY": "sk-FAKE-000000000001",
            "key:bad-env": "sk-FAKE-000000000002",
            "account:a": "short",
            "mcp:docs": "tok-\u{e9}\u{4e2d}\u{1f600}-FAKE-3",
            "oauth:x:y": "o".repeat(100),
            "turn:credential": "turn-FAKE-00000004",
            "ws:0123456789abcdef:API_KEY": "ws-FAKE-000000005",
            "ws:0123456789ABCDEF:API_KEY": "ws-FAKE-000000006",
            "pem": "-----BEGIN KEY-----\nQUJDREVGR0g=\n-----END KEY-----\n",
            "7": "integer-like-ref-1",
            "other": "line\nbreak \u{2028} \" \\ \u{1} end",
        },
        "del": [],
        "meta": {
            "account:a": {"kind": "password", "label": long, "source": "env-import", "scope": {"workspace": "/w/\u{e9}"}, "envName": "A_B"},
            "mcp:docs": {"label": "  ", "addedAt": 1.5, "updatedAt": 1_700_000_000_123.25, "rotatedAt": 1e15, "expiresAt": 4e12, "rotationIntervalDays": 0.5},
            "pem": {"kind": "pem", "rotationIntervalDays": -1},
            "key:OPENAI_API_KEY": {"scope": {}},
            "other": {"envName": "not an env name"},
        },
        "source": "agent-request",
    })
}

/// The same change for this port.
fn delta_of(change: &Value) -> VaultDelta {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let meta = change["meta"]
        .as_object()
        .expect("meta")
        .iter()
        .map(|(r, m)| {
            let patch = VaultMetaPatch {
                kind: m["kind"].as_str().and_then(VaultKind::from_name),
                label: text(&m["label"]),
                source: m["source"].as_str().and_then(VaultSource::from_name),
                workspace: m
                    .get("scope")
                    .map(|s| text(&s["workspace"]).unwrap_or_default()),
                env_name: text(&m["envName"]),
                host: text(&m["host"]),
                added_at: m["addedAt"].as_f64(),
                updated_at: m["updatedAt"].as_f64(),
                rotated_at: m["rotatedAt"].as_f64(),
                expires_at: m["expiresAt"].as_f64(),
                rotation_interval_days: m["rotationIntervalDays"].as_f64(),
            };
            (r.clone(), patch)
        });
    let set = change["set"].as_object().expect("set").iter();
    VaultDelta {
        set: set
            .map(|(r, v)| (r.clone(), Secret::from(v.as_str().expect("text"))))
            .collect(),
        del: Vec::new(),
        meta: meta.collect(),
        source: change["source"].as_str().and_then(VaultSource::from_name),
    }
}

/// Both engines stamp "now" themselves: those times are left out of a comparison between two vaults.
fn without_now(mut entries: Value) -> Value {
    for e in entries.as_object_mut().expect("entries").values_mut() {
        for k in ["addedAt", "updatedAt"] {
            if e[k].as_f64().is_some_and(|t| t > 1.75e12) {
                e[k] = json!("now");
            }
        }
    }
    entries
}

#[test]
fn diff_engine_vault_each_engine_opens_what_the_other_wrote() {
    let (by_ts, by_rust) = (Scratch::new("bun"), Scratch::new("bun"));
    // Bun makes the key and the file, Rust reads them.
    output(ts(&by_ts, "update", &[&change().to_string()]));
    let read = open(&by_ts).read();
    assert_eq!((read.problem, read.version), (None, Some(2)));
    assert_eq!(read.entries.len(), 11);
    let seen = seen_by_ts(&by_ts);
    assert_eq!(as_json(&read.entries), seen["entries"]);
    // Rust makes the key and the file, Bun reads them.
    open(&by_rust).update(delta_of(&change())).expect("stored");
    let theirs = seen_by_ts(&by_rust);
    assert_eq!(
        (
            &theirs["problem"],
            &theirs["version"],
            &theirs["status"]["state"]
        ),
        (&Value::Null, &json!(2), &json!("ok"))
    );
    assert_eq!(theirs["entries"], as_json(&open(&by_rust).read().entries));
    // The same change gives the same entries.
    assert_eq!(
        without_now(theirs["entries"].clone()),
        without_now(seen["entries"].clone())
    );
    // Writes on top of each other's file.
    open(&by_ts)
        .update(delta(&[("from-rust", "r-FAKE-00000001")], &["other", "7"]))
        .expect("stored");
    output(ts(
        &by_ts,
        "update",
        &[r#"{"set":{"from-ts":"t-FAKE-00000001"},"del":["pem"]}"#],
    ));
    let both = open(&by_ts).read();
    assert_eq!(both.entries.len(), 10);
    assert_eq!(as_json(&both.entries), seen_by_ts(&by_ts)["entries"]);
    let rust = open(&by_ts).derived_key("job-arm").unwrap().expect("key");
    let hex = rust
        .expose()
        .iter()
        .fold(String::new(), |t, b| format!("{t}{b:02x}"));
    assert_eq!(
        output(ts(&by_ts, "derived", &["job-arm"])),
        format!("\"{hex}\"")
    );
}

#[test]
fn diff_engine_vault_a_v1_file_of_the_typescript_opens_and_becomes_v2() {
    let s = Scratch::new("bun");
    fs::create_dir_all(s.vault()).unwrap();
    fs::write(key_file(&s), [7u8; 32]).unwrap();
    let secrets = json!({"key:A_KEY": "sk-v1-0000000001", "mcp:x": "tok", "empty": ""});
    output(ts(&s, "write-v1", &[&secrets.to_string()]));
    let v = open(&s);
    let read = v.read();
    assert_eq!((read.version, read.entries.len()), (Some(1), 3));
    // The time is the file's, which JavaScript reads with fractions of a millisecond.
    let entries = without_now(as_json(&read.entries));
    assert_eq!(entries, without_now(seen_by_ts(&s)["entries"].clone()));
    v.update(delta(&[("new", "n")], &[])).expect("stored");
    let after = seen_by_ts(&s);
    assert_eq!(after["version"], json!(2));
    assert_eq!(
        after["entries"]["key:A_KEY"]["value"],
        json!("sk-v1-0000000001")
    );
}

#[test]
fn diff_engine_vault_both_refuse_the_same_files_and_leave_them() {
    let s = Scratch::new("bun");
    open(&s)
        .update(delta(&[("a", "value-FAKE-001")], &[]))
        .unwrap();
    let file = s.vault().join(SECRETS_FILE);
    let good = fs::read_to_string(&file).unwrap();
    let record: Value = serde_json::from_str(&good).unwrap();
    let mut files = vec![good[..good.len() / 2].to_owned(), String::new()];
    let edits = [
        ("v", json!(3)),
        ("v", json!(1)),
        ("kid", json!("0000000000000000")),
        ("tag", json!("AAAAAAAAAAAAAAAAAAAAAA==")),
        ("iv", json!("AAAA")),
        ("ct", json!("")),
    ];
    for (field, value) in edits {
        let mut changed = record.clone();
        changed[field] = value;
        files.push(changed.to_string());
    }
    for text in files {
        fs::write(&file, &text).unwrap();
        let (rust, ts) = (open(&s).read(), seen_by_ts(&s));
        assert!(rust.problem.is_some() && rust.entries.is_empty(), "{text}");
        assert!(ts["problem"].is_string(), "{text}");
        assert_eq!(ts["entries"], json!({}));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn diff_engine_vault_two_engines_writing_at_once_lose_nothing() {
    let s = Scratch::new("bun");
    let at = in_ms(700);
    let start = at.to_string();
    let writers: Vec<_> = ["ts1", "ts2"]
        .map(|who| ts(&s, "bump", &[who, "15", &start]).spawn().expect("bun"))
        .into();
    std::thread::scope(|scope| {
        for who in ["rust1", "rust2"] {
            let s = &s;
            scope.spawn(move || {
                // A vault of its own, as another process has: only the files are shared.
                let v = open(s);
                sleep_until(at);
                for i in 0..15 {
                    v.mutate(|now| {
                        let count = now.get("counter").map_or("0", |e| e.value.expose());
                        let next = count.parse::<u32>().expect("a count") + 1;
                        delta(
                            &[
                                (&format!("{who}:{i}"), "value"),
                                ("counter", &next.to_string()),
                            ],
                            &[],
                        )
                    })
                    .expect("stored");
                }
            });
        }
    });
    for mut w in writers {
        assert!(w.wait().expect("ended").success());
    }
    let read = open(&s).read();
    assert_eq!(read.problem, None);
    assert_eq!(read.entries.len(), 61);
    assert_eq!(read.entries["counter"].value.expose(), "60");
    assert_eq!(names(&s.vault()), [SECRETS_FILE], "nothing left over");
}

#[test]
fn diff_engine_vault_a_write_whose_lock_is_gone_keeps_what_the_other_engine_stored() {
    let s = Scratch::new("bun");
    let v = open(&s);
    v.update(delta(&[("a", "1")], &[])).expect("stored");
    let e = v
        .mutate(|_| {
            fs::remove_file(s.vault().join("secrets.lock")).expect("our lock");
            output(ts(&s, "update", &[r#"{"set":{"theirs":"t"},"del":[]}"#]));
            delta(&[("ours", "o")], &[])
        })
        .expect_err("the lock was lost");
    assert!(matches!(e, VaultError::Lock(_)), "{e}");
    assert_eq!(values(&v.read().entries), [("a", "1"), ("theirs", "t")]);
}

#[test]
fn ts_engine_vault_two_processes_creating_the_master_key_agree_on_one() {
    let s = Scratch::new("bun");
    fs::create_dir_all(s.vault()).unwrap();
    let at = in_ms(700);
    let start = at.to_string();
    let racers = [0, 1].map(|_| {
        ts(&s, "race", &[&start])
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun")
    });
    let store = FileStore {
        slow: Duration::from_millis(300),
        ..FileStore::new(&key_file(&s))
    };
    sleep_until(at);
    let ours = ensure_master_key(&store, &s.vault(), &crypto(), true)
        .expect("locked")
        .expect("a key");
    let mut creates = u64::from(store.creates.load(Ordering::SeqCst));
    let hex = ours
        .expose()
        .iter()
        .fold(String::new(), |t, b| format!("{t}{b:02x}"));
    for racer in racers {
        let out = racer.wait_with_output().expect("ended");
        let r: Value = serde_json::from_slice(&out.stdout).expect("json");
        assert_eq!(r["key"], json!(hex));
        creates += r["creates"].as_u64().expect("count");
    }
    assert_eq!(creates, 1);
    assert_eq!(names(&s.vault()), Vec::<String>::new());
}

#[test]
fn diff_engine_vault_the_lock_holds_across_the_two_languages() {
    let s = Scratch::new("bun");
    fs::create_dir_all(s.vault()).unwrap();
    let lock = s.vault().join("secrets.lock");
    let mut holder = ts(&s, "lock", &[lock.to_str().unwrap(), "600"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun");
    let mut line = String::new();
    BufReader::new(holder.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "held");
    let short = LockOptions {
        wait: Duration::from_millis(50),
        ..LockOptions::default()
    };
    let refused = with_file_lock(&lock, short, || Ok(())).expect_err("held");
    assert!(
        refused
            .to_string()
            .contains(&format!("pid {}", holder.id()))
    );
    open(&s).update(delta(&[("a", "b")], &[])).expect("waited");
    assert!(holder.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn diff_engine_vault_a_writer_killed_inside_the_lock_leaves_the_vault_whole() {
    let s = Scratch::new("bun");
    open(&s).update(delta(&[("a", "value")], &[])).unwrap();
    let file = s.vault().join(SECRETS_FILE);
    let before = fs::read(&file).unwrap();
    let out = ts(&s, "die-in-write", &[]).output().expect("bun");
    assert!(!out.status.success());
    // What a write cut short leaves beside it.
    fs::write(
        s.vault().join(format!("{SECRETS_FILE}.1.00000000.tmp")),
        &before[..9],
    )
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(open(&s).read().entries.len(), 1);
    let lock = s.vault().join("secrets.lock");
    let held = fs::read_to_string(&lock).expect("the dead writer's lock");
    // Sixty seconds later.
    let mut body: Value = serde_json::from_str(&held).unwrap();
    body["ts"] = json!(in_ms(0) - 61_000);
    fs::write(&lock, body.to_string()).unwrap();
    open(&s)
        .update(delta(&[("b", "value")], &[]))
        .expect("taken over");
    assert_eq!(open(&s).read().entries.len(), 2);
    assert_eq!(seen_by_ts(&s)["entries"]["b"]["value"], json!("value"));
}
