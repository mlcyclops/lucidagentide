// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sender and the reader.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender as Channel, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use lucid_settings::FileError;
use lucid_settings::sender::{Delivery, NotSaved, Reader, Saving, Sender};
use lucid_settings::settings::{SaveError, Settings};
use serde_json::{Value, json};

fn no_vault() -> Arc<MemoryVault> {
    MemoryVault::with(&[])
}

fn answer(status: u16, result: &str) -> Delivery {
    Delivery::Answer {
        status,
        body: json!({"v": 1, "result": result}).to_string().into_bytes(),
    }
}

/// A sender that talks to an owner of the same file, on one clock.
fn pair(scratch: &Scratch, vault: &Arc<MemoryVault>) -> Sender {
    let clock = FakeClock::new();
    let owner = owner(scratch, &clock, vault);
    sender(scratch, &clock, vault, &Lines::default(), move |body, _| {
        deliver(&owner, body)
    })
}

fn set(settings: &mut Settings, key: &str, value: Value) {
    settings.values.insert(key.into(), value);
}

/// Loads, changes and saves: a saved object is gone.
fn change(sender: &Sender, edit: impl FnOnce(&mut Settings)) -> Saving {
    let mut settings = sender.load().expect("loaded");
    edit(&mut settings);
    sender.save(settings).expect("sent")
}

/// A transport that stops at every message until the test gives the answer.
struct Held {
    bodies: Receiver<Value>,
    answers: Channel<Delivery>,
}

fn held(scratch: &Scratch, vault: &Arc<MemoryVault>, lines: &Lines) -> (Sender, Held) {
    let ((to_test, bodies), (answers, from_test)) = (channel(), channel());
    let sender = sender(scratch, &FakeClock::new(), vault, lines, move |body, _| {
        let _ = to_test.send(serde_json::from_str(body).expect("JSON"));
        from_test.recv().unwrap_or(Delivery::NotReached)
    });
    (sender, Held { bodies, answers })
}

impl Held {
    fn next(&self) -> Value {
        self.bodies
            .recv_timeout(Duration::from_secs(20))
            .expect("a message")
    }
}

#[test]
fn an_ordinary_setting_shows_at_once_and_a_security_setting_after_the_answer() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a","asksageOnly":true}"#);
    let (sender, held) = held(&scratch, &no_vault(), &Lines::default());
    let mut settings = sender.load().expect("loaded");
    set(&mut settings, "theme", json!("b"));
    // On and off: both wait. So does a setting nobody has listed.
    set(&mut settings, "asksageOnly", json!(false));
    set(&mut settings, "something new", json!(1));
    let saving = sender.save(settings).expect("sent");
    let message = held.next();
    let shown = sender.load().expect("loaded").values;
    assert_eq!(
        Value::Object(shown),
        json!({"theme": "b", "asksageOnly": true})
    );
    assert_eq!(
        message["changes"].as_array().expect("a list").len(),
        3,
        "one message for one save"
    );
    assert_eq!(message["expires"], NOW + 5000);
    scratch.put(r#"{"theme":"b","asksageOnly":false,"something new":1}"#);
    held.answers.send(answer(200, "done")).expect("sent");
    assert_eq!(saving.wait(), Ok(()));
    assert_eq!(
        sender.load().expect("loaded").values["asksageOnly"],
        json!(false)
    );
}

#[test]
fn a_refused_change_is_gone_and_so_is_what_builds_on_it() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    let (sender, held) = held(&scratch, &no_vault(), &Lines::default());
    let first = change(&sender, |s| set(s, "theme", json!("b")));
    let second = change(&sender, |s| {
        set(s, "theme", json!("c"));
        set(s, "username", json!("me"));
    });
    let third = change(&sender, |s| set(s, "username", json!("you")));
    let mut settings = sender.load().expect("loaded");
    set(&mut settings, "tourSeen", json!(true));
    let shown = settings.values.clone();
    let fourth = sender.save(settings).expect("sent");
    held.next();
    assert_eq!(sender.load().expect("loaded").values, shown);
    held.answers.send(answer(409, "changed")).expect("sent");
    assert_eq!(first.wait(), Err(NotSaved::Changed));
    assert_eq!(second.wait(), Err(NotSaved::BuiltOnRefused));
    assert_eq!(third.wait(), Err(NotSaved::BuiltOnRefused));
    assert_eq!(
        held.next()["changes"],
        json!([{"path": ["tourSeen"], "to": true}])
    );
    held.answers.send(answer(200, "done")).expect("sent");
    assert_eq!(fourth.wait(), Ok(()));
    assert_eq!(
        Value::Object(sender.load().expect("loaded").values),
        json!({"theme": "a"})
    );
}

/// When, how long the message is valid, and how long the sender listens.
type Try = (u32, i64, Duration);

/// One change of `theme` from `a` to `b` that gets these answers, the last one again and again.
fn tried(answers: Vec<Delivery>, takes_ms: u32, in_file: &str) -> (Result<(), NotSaved>, Vec<Try>) {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    let clock = FakeClock::new();
    let tries = Arc::new(Mutex::new(Vec::new()));
    let (log, ticking, file, text) = (
        Arc::clone(&tries),
        Arc::clone(&clock),
        scratch.file(),
        in_file.to_owned(),
    );
    let sender = sender(
        &scratch,
        &clock,
        &no_vault(),
        &Lines::default(),
        move |body, listens| {
            std::fs::write(&file, &text).expect("written");
            let body: Value = serde_json::from_str(body).expect("JSON");
            let mut log = log.lock().expect("no test panicked");
            let at = u32::try_from(ticking.steady.load(Ordering::SeqCst)).expect("short");
            log.push((
                at,
                body["expires"].as_i64().expect("a number") - NOW,
                listens,
            ));
            ticking.pass(takes_ms);
            answers[(log.len() - 1).min(answers.len() - 1)].clone()
        },
    );
    let result = change(&sender, |s| set(s, "theme", json!("b"))).wait();
    let tries = std::mem::take(&mut *tries.lock().expect("no test panicked"));
    (result, tries)
}

const A: &str = r#"{"theme":"a"}"#;

#[test]
fn a_change_is_tried_for_five_seconds() {
    let (result, tries) = tried(vec![Delivery::NotReached], 0, A);
    assert_eq!(result, Err(NotSaved::NotSaved));
    assert_eq!(tries.len(), 50);
    assert_eq!(tries[0], (0, 5000, Duration::from_secs(6)));
    // The time left, on the wall clock of the try: the end stays where it is.
    assert_eq!(tries[49], (4900, 5000, Duration::from_millis(1100)));
    // `failed` is tried again, and does not make the wait longer.
    let (result, tries) = tried(vec![answer(500, "failed")], 0, A);
    assert_eq!((result, tries.len()), (Err(NotSaved::NotSaved), 50));
    let (result, tries) = tried(
        vec![
            answer(500, "failed"),
            answer(410, "expired"),
            Delivery::NoAnswer,
            answer(200, "done"),
        ],
        0,
        A,
    );
    assert_eq!((result, tries.len()), (Ok(()), 4));
}

#[test]
fn a_refused_connection_may_take_two_seconds() {
    let (result, tries) = tried(vec![Delivery::NotReached], 2000, A);
    assert_eq!(result, Err(NotSaved::NotSaved));
    assert_eq!(
        tries.iter().map(|t| t.0).collect::<Vec<_>>(),
        [0, 2100, 4200]
    );
}

#[test]
fn not_saved_is_only_said_when_it_is_certain() {
    let result = |answers: Vec<Delivery>, file: &str| tried(answers, 0, file).0;
    let gone = || Delivery::NotReached;
    let silent = || Delivery::NoAnswer;
    assert_eq!(result(vec![silent()], A), Err(NotSaved::Unconfirmed));
    // The first try may have been written after this look at the file.
    assert_eq!(
        result(vec![silent(), gone()], A),
        Err(NotSaved::Unconfirmed)
    );
    // The owner answers a second try only when the first one is over.
    assert_eq!(
        result(vec![silent(), answer(500, "failed"), gone()], A),
        Err(NotSaved::NotSaved)
    );
    assert_eq!(
        result(vec![answer(410, "expired"), silent()], A),
        Err(NotSaved::Unconfirmed)
    );
    // Answers the protocol does not know count as none.
    for (status, body) in [
        (403, "{}"),
        (200, ""),
        (200, r#"{"result":"else"}"#),
        (500, r#"{"v":1,"result":"done"}"#),
        (200, r#"{"v":2,"result":"done"}"#),
        (200, r#"{"result":"done"}"#),
        (404, "<html>"),
    ] {
        let unknown = Delivery::Answer {
            status,
            body: body.into(),
        };
        assert_eq!(
            result(vec![unknown], A),
            Err(NotSaved::Unconfirmed),
            "{status} {body}"
        );
    }
    // The file decides, whatever the owner did not say.
    for answers in [
        vec![silent()],
        vec![silent(), gone()],
        vec![answer(500, "failed")],
    ] {
        assert_eq!(result(answers, r#"{"theme":"b","username":"x"}"#), Ok(()));
    }
    // A damaged or unreadable file says nothing.
    assert_eq!(result(vec![silent()], "{"), Err(NotSaved::Unconfirmed));
    assert_eq!(
        result(vec![answer(400, "invalid")], A),
        Err(NotSaved::Invalid)
    );
}

#[test]
fn setting_the_clock_of_the_machine_changes_nothing() {
    for jump in [-3_600_000, 3_600_000] {
        let scratch = Scratch::new();
        scratch.put(A);
        let clock = FakeClock::new();
        let owner = owner(&scratch, &clock, &no_vault());
        let (ticking, tries) = (Arc::clone(&clock), Arc::new(AtomicU32::new(0)));
        let count = Arc::clone(&tries);
        let sender = sender(
            &scratch,
            &clock,
            &no_vault(),
            &Lines::default(),
            move |body, _| {
                // Someone sets the clock while each message is on its way, for the first 20.
                if count.fetch_add(1, Ordering::SeqCst) < 20 {
                    ticking.wall.fetch_add(jump, Ordering::SeqCst);
                }
                deliver(&owner, body)
            },
        );
        assert_eq!(
            change(&sender, |s| set(s, "theme", json!("b"))).wait(),
            Ok(()),
            "{jump}"
        );
        assert_eq!(tries.load(Ordering::SeqCst), if jump < 0 { 1 } else { 21 });
    }
}

#[test]
fn notes_wait_for_the_owner_and_only_the_newest_value_counts() {
    let scratch = Scratch::new();
    scratch.put(r#"{"lastModel":"a"}"#);
    let up = Arc::new(AtomicBool::new(false));
    let clock = FakeClock::new();
    let owner = owner(&scratch, &clock, &no_vault());
    let (open, sent) = (Arc::clone(&up), Arc::new(Mutex::new(Vec::new())));
    let log = Arc::clone(&sent);
    let sender = sender(
        &scratch,
        &clock,
        &no_vault(),
        &Lines::default(),
        move |body, _| {
            if !open.load(Ordering::SeqCst) {
                return Delivery::NotReached;
            }
            let message: Value = serde_json::from_str(body).expect("JSON");
            log.lock()
                .expect("no test panicked")
                .push(message["changes"].clone());
            deliver(&owner, body)
        },
    );
    for model in ["b", "c", "d"] {
        assert_eq!(
            change(&sender, |s| set(s, "lastModel", json!(model))).wait(),
            Ok(()),
            "nobody waits for a note"
        );
        assert_eq!(
            sender.load().expect("loaded").values["lastModel"],
            json!(model)
        );
    }
    up.store(true, Ordering::SeqCst);
    until("the note is saved", || scratch.json()["lastModel"] == "d");
    let sent = sent.lock().expect("no test panicked");
    assert!(sent.len() <= 2, "{sent:?}");
    assert_eq!(sent[0][0]["from"], "a");
}

#[test]
fn a_note_that_may_have_been_written_goes_first_and_its_successor_after_it() {
    let scratch = Scratch::new();
    let lines = Lines::default();
    let (sender, held) = held(&scratch, &no_vault(), &lines);
    change(&sender, |s| set(s, "lastModel", json!("a"))).forget();
    let first = held.next();
    for model in ["b", "c"] {
        change(&sender, |s| set(s, "lastModel", json!(model))).forget();
    }
    held.answers.send(Delivery::NoAnswer).expect("sent");
    let again = held.next();
    assert_eq!(
        (&again["id"], &again["changes"]),
        (&first["id"], &first["changes"])
    );
    assert_eq!(
        sender.load().expect("loaded").values["lastModel"],
        json!("c")
    );
    held.answers.send(answer(200, "done")).expect("sent");
    let next = held.next();
    assert_ne!(next["id"], first["id"]);
    assert_eq!(
        next["changes"],
        json!([{"path": ["lastModel"], "from": "a", "to": "c"}])
    );
    held.answers.send(answer(409, "changed")).expect("sent");
    until("the note is dropped", || lines.text().contains("lastModel"));
    assert!(sender.load().expect("loaded").values.is_empty());
}

#[test]
fn failures_are_added_to_what_the_owner_has() {
    let scratch = Scratch::new();
    scratch.put(r#"{"judgeFailures":{"m":{"failures":2,"lastAt":1}}}"#);
    let (sender, held) = held(&scratch, &no_vault(), &Lines::default());
    let count = |to: Value| change(&sender, |s| s.values["judgeFailures"]["m"] = to).forget();
    count(json!({"failures": 3, "lastAt": 3}));
    held.next();
    count(json!({"failures": 5, "lastAt": 5}));
    scratch.put(r#"{"judgeFailures":{"m":{"failures":10,"lastAt":9}}}"#);
    held.answers.send(answer(409, "changed")).expect("sent");
    assert_eq!(
        held.next()["changes"],
        json!([{"path": ["judgeFailures", "m"], "from": {"failures": 10, "lastAt": 9}, "to": {"failures": 13, "lastAt": 5}}])
    );
}

#[test]
fn new_keys_are_in_the_vault_and_the_owner_hears_of_them_once() {
    let scratch = Scratch::new();
    let vault = no_vault();
    let (sender, held) = held(&scratch, &vault, &Lines::default());
    let first = change(&sender, |s| set(s, "keys", json!({"A": "secret-1"})));
    let message = held.next();
    assert_eq!(
        (&message["changes"], &message["credentials"]),
        (&json!([]), &json!(true))
    );
    assert_eq!(vault.get("key:A").as_deref(), Some("secret-1"));
    let mut waiting = vec![];
    for key in ["B", "C"] {
        waiting.push(change(&sender, |s| {
            s.values["keys"][key] = json!("secret-2");
        }));
    }
    held.answers.send(answer(200, "done")).expect("sent");
    assert_eq!(first.wait(), Ok(()));
    // One message stands for the two that came while the first was on its way.
    assert_ne!(held.next()["id"], message["id"]);
    held.answers.send(answer(200, "done")).expect("sent");
    for saving in waiting {
        assert_eq!(saving.wait(), Ok(()));
    }
    assert!(held.bodies.recv_timeout(Duration::from_millis(50)).is_err());
    assert_eq!(
        sender.load().expect("loaded").values["keys"],
        json!({"A": "secret-1", "B": "secret-2", "C": "secret-2"})
    );
}

#[test]
fn a_new_secret_never_leaves_the_vault_and_goes_when_the_change_is_refused() {
    let scratch = Scratch::new();
    let file = r#"{"mcpServers":[{"id":"a","url":"u"}],"accounts":{"p":[{"id":"x"}]}}"#;
    scratch.put(file);
    let vault = MemoryVault::with(&[("mcp:a", "old")]);
    let (sender, held) = held(&scratch, &vault, &Lines::default());
    let change = || {
        let mut settings = sender.load().expect("loaded");
        settings.values["mcpServers"][0]["token"] = json!("secret");
        settings.values["accounts"]["p"][0]["key"] = json!("secret");
        set(&mut settings, "collabTurnCredential", json!("secret"));
        let saving = sender.save(settings).expect("sent");
        let message = held.next();
        assert!(!message.to_string().contains("secret"), "{message}");
        assert_eq!(vault.names().len(), 4);
        (saving, message)
    };
    let (saving, message) = change();
    let paths: Vec<_> = message["changes"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|c| c["path"].to_string())
        .collect();
    assert_eq!(
        paths,
        [
            r#"["mcpServers"]"#,
            r#"["accounts","p"]"#,
            r#"["collabTurnCredentialRef"]"#
        ]
    );
    held.answers.send(answer(409, "changed")).expect("sent");
    assert_eq!(saving.wait(), Err(NotSaved::Changed));
    until("the secrets are gone", || vault.names() == ["mcp:a"]);
    // Not confirmed: ten seconds later the file decides. Here it names one of the three.
    let (saving, message) = change();
    let servers = &message["changes"][0]["to"];
    let written = json!({"mcpServers": servers, "accounts": {"p": [{"id": "x"}]}}).to_string();
    held.answers.send(Delivery::NoAnswer).expect("sent");
    for n in 0..49 {
        held.next();
        // Before the last answer: the ten seconds pass at once on the test's clock.
        if n == 48 {
            scratch.put(&written);
        }
        held.answers.send(Delivery::NoAnswer).expect("sent");
    }
    // The answer the user gets does not wait for that look.
    let _ = saving.wait();
    until("two of the secrets are gone", || vault.names().len() == 2);
    assert_eq!(
        vault.names()[1],
        servers[0]["tokenRef"].as_str().expect("a name")
    );
}

#[test]
fn the_sender_does_not_touch_a_secret_the_file_still_holds() {
    let scratch = Scratch::new();
    scratch.put(r#"{"keys":{"A":"1"},"mcpServers":[{"id":"a","token":"t"}],"theme":"a"}"#);
    let vault = no_vault();
    let sender = sender(
        &scratch,
        &FakeClock::new(),
        &vault,
        &Lines::default(),
        |_, _| answer(200, "done"),
    );
    assert_eq!(
        change(&sender, |s| set(s, "theme", json!("b"))).wait(),
        Ok(())
    );
    let mut settings = sender.load().expect("loaded");
    settings.values["keys"]["A"] = json!("2");
    assert!(matches!(sender.save(settings), Err(SaveError::PlainSecret(key)) if key == "key:A"));
    assert_eq!(vault.names(), [""; 0]);
    vault.locked.store(true, Ordering::SeqCst);
    let mut settings = sender.load().expect("loaded");
    settings.values["keys"]["B"] = json!("3");
    assert!(sender.save(settings).is_err());
}

#[test]
fn undo_goes_to_the_owner_too() {
    let scratch = Scratch::new();
    scratch.put(r#"{"asksageOnly":true,"mcpServers":[{"id":"a"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a", "old")]);
    let sender = pair(&scratch, &vault);
    let before = sender.load().expect("loaded");
    let mut after = before.clone();
    set(&mut after, "asksageOnly", json!(false));
    after.values["mcpServers"][0]["token"] = json!("new");
    assert_eq!(sender.save(after.clone()).expect("sent").wait(), Ok(()));
    assert_eq!(
        sender.load().expect("loaded").values["mcpServers"][0]["token"],
        json!("new")
    );
    assert_eq!(
        sender
            .undo(&before.values, &after.values)
            .expect("sent")
            .wait(),
        Ok(())
    );
    let now = sender.load().expect("loaded").values;
    assert_eq!(now["asksageOnly"], json!(true));
    assert_eq!(now["mcpServers"][0]["token"], json!("old"));
    assert_eq!(vault.names().len(), 1);
    assert!(matches!(
        sender.save(Settings::unloaded(now)),
        Err(SaveError::NotLoaded)
    ));
}

#[test]
fn a_request_waits_while_a_security_setting_is_open() {
    let scratch = Scratch::new();
    let (sender, held) = held(&scratch, &no_vault(), &Lines::default());
    let theme = change(&sender, |s| set(s, "theme", json!("b")));
    held.next();
    sender.wait_for_security_settings();
    let cui = change(&sender, |s| set(s, "govconCui", json!(true)));
    std::thread::scope(|scope| {
        let request = scope.spawn(|| sender.wait_for_security_settings());
        held.answers.send(answer(200, "done")).expect("sent");
        held.next();
        std::thread::sleep(Duration::from_millis(30));
        assert!(!request.is_finished());
        held.answers.send(answer(409, "changed")).expect("sent");
        request.join().expect("it goes on");
    });
    assert_eq!((theme.wait(), cui.wait()), (Ok(()), Err(NotSaved::Changed)));
}

#[test]
fn the_environment_follows_a_confirmed_change_and_a_forgotten_refusal_is_in_the_log() {
    let scratch = Scratch::new();
    let (lines, times) = (Lines::default(), Arc::new(AtomicU32::new(0)));
    let count = Arc::clone(&times);
    let answers = Mutex::new(vec![
        answer(409, "changed"),
        answer(200, "done"),
        answer(200, "done"),
    ]);
    let transport = Scripted(Mutex::new(Box::new(move |_, _| {
        answers
            .lock()
            .expect("no test panicked")
            .pop()
            .expect("three")
    })));
    let environment = Box::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let sender = Sender::open(
        scratch.file(),
        FakeClock::new(),
        no_vault(),
        Box::new(transport),
        environment,
        lines.log(),
    )
    .expect("a sender");
    for (key, want) in [("asksageBaseUrl", 1), ("theme", 1)] {
        let saving = change(&sender, |s| set(s, key, json!("secret value")));
        assert_eq!(saving.wait(), Ok(()));
        assert_eq!(times.load(Ordering::SeqCst), want);
    }
    change(&sender, |s| set(s, "asksagePersona", json!("secret value"))).forget();
    until("the line in the log", || {
        lines.text().contains("asksagePersona")
    });
    assert!(!lines.text().contains("secret value"));
    assert_eq!(times.load(Ordering::SeqCst), 1);
}

#[test]
fn who_only_reads_uses_the_last_copy_of_a_damaged_file_and_does_not_repair_it() {
    let scratch = Scratch::new();
    let reader = |scratch: &Scratch| {
        Reader::open(
            scratch.file(),
            MemoryVault::with(&[("key:A", "k")]),
            Lines::default().log(),
        )
    };
    scratch.put("{");
    assert!(matches!(reader(&scratch), Err(FileError::Damaged)));
    let copy = scratch.0.join("lucid-gui.json.bak");
    std::fs::write(&copy, r#"{"theme":"copy"}"#).expect("written");
    assert_eq!(
        reader(&scratch)
            .expect("from the copy")
            .load()
            .expect("loaded")
            .values["theme"],
        json!("copy")
    );
    scratch.put(A);
    let reader = reader(&scratch).expect("a reader");
    let settings = reader.load().expect("loaded");
    assert_eq!(
        Value::Object(settings.values.clone()),
        json!({"theme": "a", "keys": {"A": "k"}})
    );
    scratch.put("{");
    assert_eq!(
        reader.load().expect("the last copy").values["theme"],
        json!("a")
    );
    assert_eq!(scratch.text(), "{");
    assert_eq!(scratch.others(), [""; 0]);
    assert!(matches!(reader.save(settings), Err(SaveError::ReadOnly)));
    // Two writes of the same size in one tick of the file system's clock.
    for i in 0..100 {
        scratch.put(&format!(r#"{{"theme":"{}"}}"#, i % 10));
        assert_eq!(
            reader.load().expect("loaded").values["theme"],
            json!((i % 10).to_string())
        );
    }
    std::fs::remove_file(scratch.file()).expect("removed");
    assert_eq!(reader.load().expect("an empty profile").values.len(), 1);
    std::fs::create_dir(scratch.file()).expect("a folder in its place");
    assert!(matches!(reader.load(), Err(FileError::Io(_))));
}

#[test]
fn an_entry_whose_secret_the_file_still_holds_can_be_changed_and_keeps_it() {
    let scratch = Scratch::new();
    scratch.put(
        r#"{"keys":{"A":"key"},"mcpServers":[{"id":"a","token":"old"},{"id":"b","token":"b"}]}"#,
    );
    let owners = MemoryVault::with(&[]);
    owners.locked.store(true, Ordering::SeqCst);
    let clock = FakeClock::new();
    let (owner, vault) = (owner(&scratch, &clock, &owners), no_vault());
    let sender = sender(
        &scratch,
        &clock,
        &vault,
        &Lines::default(),
        move |body, _| {
            assert!(!body.contains("old") && !body.contains("token\""), "{body}");
            deliver(&owner, body)
        },
    );
    let saving = change(&sender, |s| s.values["mcpServers"][0]["name"] = json!("n"));
    assert_eq!(saving.wait(), Ok(()));
    let want = json!({"keys": {"A": "key"}, "mcpServers": [{"id": "a", "name": "n", "token": "old"}, {"id": "b", "token": "b"}]});
    assert_eq!(scratch.json(), want);
    // A new secret takes its place, and an entry without one loses it.
    let saving = change(&sender, |s| {
        s.values["mcpServers"][0]["token"] = json!("new");
        s.values["mcpServers"][1]
            .as_object_mut()
            .expect("an entry")
            .remove("token");
    });
    assert_eq!(saving.wait(), Ok(()));
    let file = scratch.json();
    assert_eq!(file["mcpServers"][0]["tokenRef"], vault.names()[0].as_str());
    assert_eq!(file["mcpServers"][1], json!({"id": "b", "tokenRef": ""}));
    assert!(!scratch.text().contains("old"));
    assert_eq!(
        sender.load().expect("loaded").values["mcpServers"][0]["token"],
        json!("new")
    );
}

#[test]
fn a_change_that_was_not_saved_can_be_made_again() {
    let scratch = Scratch::new();
    scratch.put(r#"{"asksageOnly":false,"mcpServers":[]}"#);
    let vault = no_vault();
    let clock = FakeClock::new();
    let owner = owner(&scratch, &clock, &vault);
    let up = Arc::new(AtomicBool::new(false));
    let open = Arc::clone(&up);
    let sender = sender(
        &scratch,
        &clock,
        &vault,
        &Lines::default(),
        move |body, _| {
            if open.load(Ordering::SeqCst) {
                deliver(&owner, body)
            } else {
                Delivery::NotReached
            }
        },
    );
    let mut settings = sender.load().expect("loaded");
    set(&mut settings, "asksageOnly", json!(true));
    set(
        &mut settings,
        "mcpServers",
        json!([{"id": "a", "token": "t0ken"}]),
    );
    let kept = settings.clone();
    let first = sender.save(settings).expect("sent").wait();
    assert_eq!(first, Err(NotSaved::NotSaved));
    up.store(true, Ordering::SeqCst);
    // What was kept from before still knows what it was loaded from, and so sends both changes again.
    assert_eq!(sender.save(kept).expect("sent").wait(), Ok(()));
    assert_eq!(scratch.json()["asksageOnly"], json!(true));
    assert_eq!(
        sender.load().expect("loaded").values["mcpServers"][0]["token"],
        json!("t0ken")
    );
}

#[test]
fn a_refused_change_leaves_a_vault_alone_that_cannot_be_decrypted_by_then() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a", "old")]);
    let (sender, held) = held(&scratch, &vault, &Lines::default());
    let saving = change(&sender, |s| {
        s.values["mcpServers"][0]["token"] = json!("new");
    });
    held.next();
    vault.unreadable.store(true, Ordering::SeqCst);
    held.answers.send(answer(409, "changed")).expect("sent");
    assert_eq!(saving.wait(), Err(NotSaved::Changed));
    until("the vault was asked", || {
        vault.asked.load(Ordering::SeqCst) > 0
    });
    assert_eq!(vault.set_aside.load(Ordering::SeqCst), 0);
    assert_eq!(vault.names().len(), 2);
}

#[test]
fn a_new_asksage_address_takes_the_key_away_and_needs_a_vault_that_can_be_read() {
    let scratch = Scratch::new();
    scratch.put(r#"{"asksageBaseUrl":"https://old"}"#);
    let vault = MemoryVault::with(&[("key:ASKSAGE_API_KEY", "old")]);
    let (sender, held) = held(&scratch, &vault, &Lines::default());
    let moved = || {
        let mut settings = sender.load().expect("loaded");
        settings.values["asksageBaseUrl"] = json!("https://new");
        sender.save(settings)
    };
    vault.unreadable.store(true, Ordering::SeqCst);
    assert!(matches!(moved(), Err(SaveError::Vault(_))));
    assert_eq!(vault.set_aside.load(Ordering::SeqCst), 0);
    vault.unreadable.store(false, Ordering::SeqCst);
    assert_eq!(vault.names(), ["key:ASKSAGE_API_KEY"]);

    let saving = moved().expect("sent");
    assert!(vault.names().is_empty(), "the key goes before the address");
    held.next();
    scratch.put(r#"{"asksageBaseUrl":"https://new"}"#);
    held.answers.send(answer(200, "done")).expect("sent");
    assert_eq!(saving.wait(), Ok(()));
}

#[test]
fn a_reader_finds_a_key_that_is_replaced_while_it_reads() {
    for first in ["mcp:a", "mcp:a@11111111"] {
        let scratch = Scratch::new();
        let old = if first == "mcp:a" {
            json!([{"id": "a"}])
        } else {
            json!([{"id": "a", "tokenRef": first}])
        };
        scratch.put(&json!({"mcpServers": old}).to_string());
        let vault = MemoryVault::with(&[(first, "one"), ("mcp:a@22222222", "two")]);
        let owner = owner(&scratch, &FakeClock::new(), &vault);
        let hooked = Hooked::new(&vault);
        // The reader has read the file, and has not read the vault yet.
        *hooked.on_read.lock().expect("no test panicked") = Some(Box::new(move || {
            let new = json!([{"id": "a", "tokenRef": "mcp:a@22222222"}]);
            let change = json!([{"path": ["mcpServers"], "from": old, "to": new}]);
            let answer = post(&owner, &body("m", NOW + 5000, &change));
            assert_eq!(told(&answer), "200 done");
        }));
        let reader =
            Reader::open(scratch.file(), hooked, Lines::default().log()).expect("a reader");
        let token = &reader.load().expect("loaded").values["mcpServers"][0]["token"];
        assert_eq!(*token, json!("two"), "{first}");
    }
}
