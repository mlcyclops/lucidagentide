// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The owner: its route, the file, and the secrets.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use common::*;
use lucid_settings::FileError;
use lucid_settings::change::Change;
use lucid_settings::clock::Clock;
use lucid_settings::owner::{FollowUp, MAX_BODY, Owner, Request, not_the_owner};
use lucid_settings::registry::Effect;
use lucid_settings::settings::{SaveError, Settings};
use lucid_settings::vault_names::{Secret, Vault as _};
use serde_json::{Value, json};

fn open(scratch: &Scratch) -> Arc<Owner> {
    owner(scratch, &FakeClock::new(), &MemoryVault::with(&[]))
}

fn theme(id: &str, from: &str, to: &str) -> String {
    body(
        id,
        NOW + 5000,
        &json!([{"path": ["theme"], "from": from, "to": to}]),
    )
}

#[test]
fn the_checks_run_in_the_order_of_the_document() {
    let scratch = Scratch::new();
    let owner = open(&scratch);
    let ask = |host: &str, origin: Option<&str>, token: Option<&str>, method: &str| {
        let mut shape = shape();
        shape.host = Some(host.into());
        shape.origin = origin.map(Into::into);
        shape.method = method.into();
        let request = Request {
            shape: &shape,
            port: PORT,
            token,
            body: b"{",
        };
        (
            told(&owner.handle(&request)),
            told(&not_the_owner(&request)),
        )
    };
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let here = "127.0.0.1:4317";
    assert_eq!(
        ask("evil.example:4317", None, Some(TOKEN), "POST"),
        pair("403 -", "403 -")
    );
    assert_eq!(
        ask(here, Some("https://evil.example"), Some(TOKEN), "POST"),
        pair("403 -", "403 -")
    );
    assert_eq!(ask(here, None, None, "GET"), pair("403 -", "404 -"));
    assert_eq!(
        ask(here, None, Some("another"), "POST"),
        pair("403 -", "404 -")
    );
    assert_eq!(ask(here, None, Some(TOKEN), "GET"), pair("405 -", "404 -"));
    assert_eq!(
        ask(here, None, Some(TOKEN), "POST"),
        pair("400 invalid", "404 -")
    );
}

#[test]
fn a_body_over_four_mebibytes_is_no_message() {
    let scratch = Scratch::new();
    let owner = open(&scratch);
    let message = |len: usize| {
        let mut body = body("x", NOW + 5000, &json!([{"path": ["theme"], "to": ""}]));
        let at = body.find(r#""to":""#).expect("the value") + 6;
        body.insert_str(at, &"a".repeat(len - body.len()));
        body
    };
    assert_eq!(told(&post(&owner, &message(MAX_BODY + 1))), "400 invalid");
    assert_eq!(told(&post(&owner, &message(MAX_BODY))), "200 done");
}

#[test]
fn an_id_that_was_decided_gets_the_same_answer_also_after_its_time() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    let clock = FakeClock::new();
    let owner = owner(&scratch, &clock, &MemoryVault::with(&[]));
    let secret = body(
        "secret",
        NOW + 5000,
        &json!([{"path": ["keys"], "to": {"A": "b"}}]),
    );
    assert_eq!(told(&post(&owner, &secret)), "400 invalid");
    assert_eq!(told(&post(&owner, &theme("no", "x", "b"))), "409 changed");
    assert_eq!(told(&post(&owner, &theme("yes", "a", "b"))), "200 done");
    // Back to what it was: a second run of `yes` would write again, and `no` would find its value.
    assert_eq!(told(&post(&owner, &theme("back", "b", "x"))), "200 done");
    clock.pass(6000);
    assert_eq!(told(&post(&owner, &secret)), "400 invalid");
    assert_eq!(told(&post(&owner, &theme("no", "x", "b"))), "409 changed");
    assert_eq!(told(&post(&owner, &theme("yes", "a", "b"))), "200 done");
    assert_eq!(told(&post(&owner, &theme("new", "x", "b"))), "410 expired");
    // `expired` is no decision.
    clock.wall.store(NOW, Ordering::SeqCst);
    assert_eq!(told(&post(&owner, &theme("new", "x", "b"))), "200 done");
    assert_eq!(scratch.json(), json!({"theme": "b"}));
    // 256 more ids, and the first ones are forgotten.
    for i in 0..256 {
        assert_eq!(
            told(&post(
                &owner,
                &body(
                    &format!("n{i}"),
                    NOW + 5000,
                    &json!([{"path": ["theme"], "to": "b"}])
                )
            )),
            "200 done"
        );
    }
    assert_eq!(told(&post(&owner, &theme("yes", "x", "c"))), "409 changed");
}

/// A clock on which the time of a message ends after a few looks.
struct RunsOut(AtomicU32);

impl Clock for RunsOut {
    fn wall_ms(&self) -> i64 {
        let left = self.0.load(Ordering::SeqCst);
        self.0.store(left.saturating_sub(1), Ordering::SeqCst);
        if left == 0 { NOW + 10_000 } else { NOW }
    }
    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
    fn sleep(&self, _: Duration) {}
}

#[test]
fn a_write_is_refused_when_the_time_is_over_right_before_the_rename() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    let clock = Arc::new(RunsOut(AtomicU32::new(9)));
    let owner = owner(&scratch, &clock, &MemoryVault::with(&[]));
    let mut answers = Vec::new();
    for looks in 0..5 {
        clock.0.store(looks, Ordering::SeqCst);
        answers.push(told(&post(&owner, &theme(&format!("m{looks}"), "a", "b"))));
        if answers.last().is_some_and(|a| a.starts_with("410")) {
            assert_eq!(scratch.text(), r#"{"theme":"a"}"#, "after {looks} looks");
            assert_eq!(scratch.others(), [""; 0]);
        }
    }
    // Every look counts, up to the last one: at the start, for the repair, right before the rename.
    assert_eq!(
        answers,
        [
            "410 expired",
            "410 expired",
            "410 expired",
            "200 done",
            "200 done"
        ]
    );
}

/// Work after a change that waits for the test, and then dies when it should.
struct Slow {
    started: Arc<Barrier>,
    go_on: Arc<Barrier>,
    runs: Arc<AtomicU32>,
}

impl FollowUp for Slow {
    fn run(&self, _: Effect, _: &[Change]) -> Result<(), String> {
        // Only the first run waits, so that a second one would be counted and not hang.
        if self.runs.fetch_add(1, Ordering::SeqCst) == 0 {
            self.started.wait();
            self.go_on.wait();
        }
        Ok(())
    }
}

#[test]
fn a_second_try_waits_for_the_first_and_gets_its_answer() {
    let scratch = Scratch::new();
    let (started, go_on, runs) = (
        Arc::new(Barrier::new(2)),
        Arc::new(Barrier::new(2)),
        Arc::<AtomicU32>::default(),
    );
    let slow = Slow {
        started: Arc::clone(&started),
        go_on: Arc::clone(&go_on),
        runs: Arc::clone(&runs),
    };
    let vault = MemoryVault::with(&[]);
    let owner = Owner::open(
        scratch.file(),
        TOKEN,
        FakeClock::new(),
        vault,
        Box::new(slow),
        Lines::default().log(),
    )
    .expect("an owner");
    // With `credentials` the message has work to do also when the file holds its value already.
    let message = json!({"v": 1, "id": "one", "expires": NOW + 5000, "credentials": true,
        "changes": [{"path": ["asksageOnly"], "to": true}]})
    .to_string();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| post(&owner, &message));
        started.wait();
        // The change is on disk while the agent restarts, and the owner can be asked for it meanwhile.
        assert_eq!(scratch.json(), json!({"asksageOnly": true}));
        assert_eq!(
            owner.load().expect("loaded").values["asksageOnly"],
            json!(true)
        );
        let second = scope.spawn(|| post(&owner, &message));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!second.is_finished(), "the second try waits");
        go_on.wait();
        assert_eq!(told(&first.join().expect("an answer")), "200 done");
        assert_eq!(told(&second.join().expect("an answer")), "200 done");
    });
    assert_eq!(
        runs.load(Ordering::SeqCst),
        2,
        "credentials and restart, once"
    );
}

#[test]
fn only_a_message_with_work_waits_for_somebody_elses_restart() {
    let scratch = Scratch::new();
    let (started, go_on) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let slow = Slow {
        started: Arc::clone(&started),
        go_on: Arc::clone(&go_on),
        runs: Arc::default(),
    };
    let owner = Owner::open(
        scratch.file(),
        TOKEN,
        FakeClock::new(),
        MemoryVault::with(&[]),
        Box::new(slow),
        Lines::default().log(),
    )
    .expect("an owner");
    let locked = json!([{"path": ["asksageOnly"], "to": true}]);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| post(&owner, &body("1", NOW + 5000, &locked)));
        started.wait();
        let (answered, ordinary) = std::sync::mpsc::channel();
        let theme = body("2", NOW + 5000, &json!([{"path": ["theme"], "to": "b"}]));
        let owner = &owner;
        scope.spawn(move || answered.send(told(&post(owner, &theme))));
        let ordinary = ordinary.recv_timeout(Duration::from_secs(10));
        // The same value once more, from another writer: its restart is not over yet either.
        let same = scope.spawn(|| post(owner, &body("3", NOW + 5000, &locked)));
        std::thread::sleep(Duration::from_millis(50));
        let waited = !same.is_finished();
        go_on.wait();
        assert_eq!(ordinary.as_deref(), Ok("200 done"));
        assert!(waited, "the second writer of the same value waits");
        assert_eq!(told(&first.join().expect("an answer")), "200 done");
        assert_eq!(told(&same.join().expect("an answer")), "200 done");
    });
}

#[test]
fn a_change_that_failed_can_be_tried_again_with_the_same_id() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    let owner = open(&scratch);
    block(scratch.file())();
    assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "500 failed");
    std::fs::remove_dir(scratch.file()).expect("removed");
    scratch.put(r#"{"theme":"a"}"#);
    assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "200 done");
    assert_eq!(scratch.json(), json!({"theme": "b"}));
}

#[test]
fn an_old_value_with_a_secret_is_invalid_too() {
    let scratch = Scratch::new();
    scratch.put("{}");
    let owner = open(&scratch);
    for (id, path, from) in [
        (
            "a",
            json!(["mcpServers"]),
            json!([{"id": "a", "token": "t"}]),
        ),
        (
            "b",
            json!(["accounts", "p"]),
            json!([{"id": "x", "key": "k"}]),
        ),
        ("c", json!(["keys"]), json!({"K": "k"})),
    ] {
        let change = json!([{"path": path, "from": from}]);
        assert_eq!(
            told(&post(&owner, &body(id, NOW + 5000, &change))),
            "400 invalid",
            "{id}"
        );
    }
}

#[test]
fn the_work_after_a_change_runs_only_for_what_was_written() {
    let scratch = Scratch::new();
    scratch.put(r#"{"asksageOnly":true}"#);
    let (followed, lines) = (Followed::default(), Lines::default());
    let owner = Owner::open(
        scratch.file(),
        TOKEN,
        FakeClock::new(),
        MemoryVault::with(&[]),
        Box::new(followed.clone()),
        lines.log(),
    )
    .expect("an owner");
    let run = |id: &str, changes: Value| {
        assert_eq!(
            told(&post(&owner, &body(id, NOW + 5000, &changes))),
            "200 done"
        );
        std::mem::take(&mut *followed.0.lock().expect("no test panicked"))
    };
    assert_eq!(
        run(
            "a",
            json!([{"path": ["asksageOnly"], "to": true}, {"path": ["theme"], "to": "b"}])
        ),
        []
    );
    assert_eq!(
        run(
            "b",
            json!([{"path": ["asksageOnly"], "from": true}, {"path": ["embeddings"], "to": {}}])
        ),
        [Effect::Credentials, Effect::Restart]
    );
    assert!(lines.text().contains("this error changes nothing"));
    let keys =
        json!({"v": 1, "id": "c", "expires": NOW + 5000, "changes": [], "credentials": true});
    assert_eq!(told(&post(&owner, &keys.to_string())), "200 done");
    assert_eq!(
        *followed.0.lock().expect("no test panicked"),
        [Effect::Credentials, Effect::Restart]
    );
}

#[test]
fn a_file_with_half_a_surrogate_pair_is_changed_and_never_repaired() {
    let scratch = Scratch::new();
    scratch.put("{\n  \"username\": \"a\\ud83d\",\n  \"\\udc00\": 1,\n  \"theme\": \"a\"\n}");
    let owner = open(&scratch);
    assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "200 done");
    assert_eq!(
        scratch.text(),
        "{\n  \"username\": \"a\\ud83d\",\n  \"\\udc00\": 1,\n  \"theme\": \"b\"\n}"
    );
    // What a decoder makes of half a pair is another value.
    let other = body(
        "n",
        NOW + 5000,
        &json!([{"path": ["username"], "from": "a\u{fffd}", "to": "x"}]),
    );
    assert_eq!(told(&post(&owner, &other)), "409 changed");
    assert_eq!(scratch.others(), [""; 0]);
}

#[test]
fn a_file_this_program_cannot_hold_or_read_is_an_error_and_stays_as_it_is() {
    let scratch = Scratch::new();
    let deep = format!("{{\"future\":{}1{}}}", "[".repeat(200), "]".repeat(200));
    for text in [r#"{"future":1e999}"#, &deep] {
        scratch.put("{}");
        let owner = open(&scratch);
        scratch.put(text);
        assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "500 failed");
        assert_eq!(scratch.text(), text);
        assert_eq!(scratch.others(), [""; 0]);
    }
    std::fs::remove_file(scratch.file()).expect("removed");
    std::fs::create_dir(scratch.file()).expect("a folder in its place");
    let opened = Owner::open(
        scratch.file(),
        TOKEN,
        FakeClock::new(),
        MemoryVault::with(&[]),
        Box::new(Followed::default()),
        Lines::default().log(),
    );
    assert!(matches!(opened, Err(FileError::Io(_))));
}

#[test]
fn a_damaged_file_is_kept_and_the_copy_comes_back_before_anything_is_compared() {
    for damage in ["", "{\"theme\":", "[]", "\u{feff}{}"] {
        let scratch = Scratch::new();
        scratch.put(r#"{"theme":"a"}"#);
        let owner = open(&scratch);
        assert_eq!(told(&post(&owner, &theme("one", "a", "b"))), "200 done");
        scratch.put(damage);
        // The copy is one generation old, so a change built on the newest one is refused.
        assert_eq!(
            told(&post(&owner, &theme("two", "b", "c"))),
            "409 changed",
            "{damage}"
        );
        assert_eq!(scratch.json(), json!({"theme": "a"}));
        assert_eq!(scratch.others(), [format!("lucid-gui.json.corrupt-{NOW}")]);
        let kept = std::fs::read_to_string(scratch.0.join(&scratch.others()[0])).expect("kept");
        assert_eq!(kept, damage);
        // A second one in the same millisecond gets a name of its own.
        scratch.put(damage);
        assert_eq!(owner.load().expect("repaired").values["theme"], json!("a"));
        assert_eq!(scratch.others().len(), 2);
    }
}

#[test]
fn a_damaged_file_without_a_copy_starts_an_empty_profile() {
    let scratch = Scratch::new();
    scratch.put("{");
    let owner = open(&scratch);
    assert!(owner.load().expect("empty").values.is_empty());
    assert_eq!(scratch.others(), [format!("lucid-gui.json.corrupt-{NOW}")]);
}

#[test]
fn the_file_has_two_spaces_no_last_line_break_and_a_copy_of_the_generation_before() {
    let scratch = Scratch::new();
    let owner = open(&scratch);
    owner
        .update(|settings| {
            settings.values.insert("theme".into(), json!("ä"));
            settings
                .values
                .insert("uiPrefs".into(), json!({"b": 1.0, "a": []}));
        })
        .expect("saved");
    let text = "{\n  \"theme\": \"ä\",\n  \"uiPrefs\": {\n    \"b\": 1,\n    \"a\": []\n  }\n}";
    assert_eq!(scratch.text(), text);
    set(&owner, "theme", json!("c"));
    let copy = scratch.0.join("lucid-gui.json.bak");
    assert_eq!(std::fs::read_to_string(&copy).expect("the copy"), text);
    #[cfg(unix)]
    for path in [scratch.file(), copy] {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(path)
                .expect("a file")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    // Nothing changed, nothing is written.
    let before = std::fs::metadata(scratch.file())
        .expect("a file")
        .modified()
        .expect("a time");
    owner.update(|_| {}).expect("nothing to do");
    assert_eq!(
        std::fs::metadata(scratch.file())
            .expect("a file")
            .modified()
            .expect("a time"),
        before
    );
}

#[test]
fn an_update_starts_from_the_file_as_it_is_and_writes_only_what_changed() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a","uiPrefs":{"x":1}}"#);
    let owner = open(&scratch);
    let changes =
        json!([{"path": ["theme"], "from": "a", "to": "b"}, {"path": ["uiPrefs", "y"], "to": 2}]);
    assert_eq!(
        told(&post(&owner, &body("m", NOW + 5000, &changes))),
        "200 done"
    );
    owner
        .update(|settings| {
            settings.values.insert("username".into(), json!("me"));
            settings.values["uiPrefs"]["z"] = json!(3);
        })
        .expect("saved");
    assert_eq!(
        scratch.json(),
        json!({"theme": "b", "uiPrefs": {"x": 1, "y": 2, "z": 3}, "username": "me"})
    );
    let unloaded = owner.update(|settings| *settings = Settings::unloaded(settings.values.clone()));
    assert!(matches!(unloaded, Err(SaveError::NotLoaded)));
}

#[test]
fn undo_sets_back_only_what_still_has_the_value() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a","username":"me","uiPrefs":{"x":1}}"#);
    let owner = open(&scratch);
    let before = owner.load().expect("loaded");
    let mut after = before.clone();
    after.values.insert("theme".into(), json!("b"));
    after.values["uiPrefs"]["x"] = json!(2);
    after.values.shift_remove("username");
    owner
        .update(|settings| settings.values = after.values.clone())
        .expect("saved");
    assert_eq!(told(&post(&owner, &theme("m", "b", "c"))), "200 done");
    owner.undo(&before.values, &after.values).expect("undone");
    assert_eq!(
        scratch.json(),
        json!({"theme": "c", "uiPrefs": {"x": 1}, "username": "me"})
    );
}

fn server(settings: &mut Settings) -> &mut Value {
    &mut settings.values["mcpServers"][0]
}

fn set(owner: &Owner, key: &str, value: Value) {
    owner
        .update(|settings| {
            settings.values.insert(key.into(), value);
        })
        .expect("saved");
}

#[test]
fn each_new_secret_gets_a_new_name_and_the_old_one_goes() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a","url":"u"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a", "old"), ("key:K", "k")]);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    // Another setting of the entry with the same secret: the name stays.
    owner
        .update(|settings| {
            assert_eq!(server(settings)["token"], "old");
            assert_eq!(settings.values["keys"], json!({"K": "k"}));
            server(settings)["name"] = json!("n");
        })
        .expect("saved");
    assert_eq!(
        scratch.json(),
        json!({"mcpServers": [{"id": "a", "url": "u", "name": "n"}]})
    );
    // Another secret.
    owner
        .update(|settings| {
            server(settings)["token"] = json!("new");
            settings.values["keys"] = json!({"L": "l"});
        })
        .expect("saved");
    let name = scratch.json()["mcpServers"][0]["tokenRef"]
        .as_str()
        .expect("a name")
        .to_owned();
    let hex = name.strip_prefix("mcp:a@").expect("its own name");
    assert!(
        hex.len() == 8 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{name}"
    );
    assert_eq!(vault.names(), ["key:L", name.as_str()]);
    assert!(!scratch.text().contains("new"));
    assert_eq!(server(&mut owner.load().expect("loaded"))["token"], "new");
    // No secret any more, and that is written down.
    owner
        .update(|settings| {
            server(settings)
                .as_object_mut()
                .expect("an entry")
                .remove("token");
        })
        .expect("saved");
    assert_eq!(scratch.json()["mcpServers"][0]["tokenRef"], "");
    assert_eq!(vault.names(), ["key:L"]);
}

#[test]
fn a_change_from_outside_takes_the_secret_with_it_that_it_no_longer_names() {
    let scratch = Scratch::new();
    let old = json!([{"id": "a", "tokenRef": "mcp:a@11111111"}, {"id": "b"}]);
    scratch.put(&json!({"mcpServers": old}).to_string());
    let vault = MemoryVault::with(&[
        ("mcp:a@11111111", "1"),
        ("mcp:a@22222222", "2"),
        ("mcp:b", "b"),
    ]);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    let new = json!([{"id": "a", "tokenRef": "mcp:a@22222222"}]);
    let change = json!([{"path": ["mcpServers"], "from": old, "to": new}]);
    assert_eq!(
        told(&post(&owner, &body("m", NOW + 5000, &change))),
        "200 done"
    );
    assert_eq!(vault.names(), ["mcp:a@22222222"]);
}

#[test]
fn an_entry_only_gets_a_secret_with_its_own_name() {
    let scratch = Scratch::new();
    scratch.put(
        &json!({
            "mcpServers": [{"id": "a", "tokenRef": "mcp:b@1"}, {"id": "b", "tokenRef": ""}, {"id": "c", "tokenRef": "mcp:c"}],
            "accounts": {"p": [{"id": "x"}, {"id": "y", "keyRef": "account:y@1"}, {"label": "no id"}]},
            "collabTurnCredentialRef": "turn:credential@1"
        })
        .to_string(),
    );
    let vault = MemoryVault::with(&[
        ("mcp:b@1", "no"),
        ("mcp:b", "no"),
        ("mcp:c", "no"),
        ("account:x", "x"),
        ("account:y@1", "y"),
        ("turn:credential@1", "t"),
    ]);
    let values = owner(&scratch, &FakeClock::new(), &vault)
        .load()
        .expect("loaded")
        .values;
    let tokens: Vec<_> = values["mcpServers"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|s| s.get("token"))
        .collect();
    assert!(tokens.is_empty(), "{tokens:?}");
    assert_eq!(values["accounts"]["p"][0]["key"], "x");
    assert_eq!(values["accounts"]["p"][1]["key"], "y");
    assert_eq!(values["collabTurnCredential"], "t");
}

#[test]
fn the_owner_moves_the_secrets_of_the_file_into_the_vault() {
    let scratch = Scratch::new();
    let file = json!({
        "keys": {"K": "secret-k"}, "accounts": {"p": [{"id": "x", "key": "secret-x"}]},
        "mcpServers": [{"id": "a", "token": "secret-a"}], "collabTurnCredential": "secret-t"
    });
    scratch.put(&file.to_string());
    // The file wins over what the vault has under the old name.
    let vault = MemoryVault::with(&[("mcp:a", "older"), ("key:K", "older")]);
    vault.locked.store(true, Ordering::SeqCst);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    assert_eq!(scratch.json(), file, "without a vault they stay");
    assert_eq!(
        owner.load().expect("loaded").values,
        *file.as_object().expect("an object")
    );
    vault.locked.store(false, Ordering::SeqCst);
    let mut settings = owner.load().expect("loaded");
    for text in [
        scratch.text(),
        std::fs::read_to_string(scratch.0.join("lucid-gui.json.bak")).expect("the copy"),
    ] {
        assert!(
            !text.contains("secret-") && !text.contains("\"keys\""),
            "{text}"
        );
    }
    assert_eq!(settings.values["keys"]["K"], "secret-k");
    assert_eq!(settings.values["accounts"]["p"][0]["key"], "secret-x");
    assert_eq!(server(&mut settings)["token"], "secret-a");
    assert_eq!(settings.values["collabTurnCredential"], "secret-t");
    assert!(!format!("{settings:?}").contains("secret-"));
}

#[test]
fn without_a_vault_a_new_secret_is_an_error_and_everything_else_is_saved() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a","tokenRef":"mcp:a@1"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a@1", "t")]);
    vault.locked.store(true, Ordering::SeqCst);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    owner
        .update(|settings| server(settings)["url"] = json!("v"))
        .expect("saved");
    assert_eq!(
        scratch.json(),
        json!({"mcpServers": [{"id": "a", "url": "v", "tokenRef": ""}]})
    );
    let saved = owner.update(|settings| server(settings)["token"] = json!("new"));
    assert!(matches!(saved, Err(SaveError::Vault(_))));
    assert_eq!(vault.get("mcp:a@1").as_deref(), Some("t"));
}

#[test]
fn a_new_address_gets_a_secret_only_when_one_is_entered_for_it() {
    let scratch = Scratch::new();
    scratch.put(
        r#"{"mcpServers":[{"id":"a","url":"https://old"},{"id":"b","url":"https://b"}],"collabIceUrls":["stun:s","turn:old"]}"#,
    );
    let vault = MemoryVault::with(&[
        ("mcp:a", "tok"),
        ("mcp:b", "tok-b"),
        ("turn:credential", "cred"),
    ]);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    let token = |owner: &Owner, nth: usize| {
        owner.load().expect("loaded").values["mcpServers"][nth]
            .get("token")
            .cloned()
    };
    let credential = |owner: &Owner| {
        owner
            .load()
            .expect("loaded")
            .values
            .get("collabTurnCredential")
            .cloned()
    };

    // The vault cannot be read: nothing shows that the entries have a secret.
    vault.unreadable.store(true, Ordering::SeqCst);
    owner
        .update(|settings| {
            server(settings)["url"] = json!("https://new");
            settings.values["collabIceUrls"] = json!(["stun:s", "turn:old", "turn:new"]);
        })
        .expect("saved");
    vault.unreadable.store(false, Ordering::SeqCst);
    assert_eq!(token(&owner, 0), None);
    assert_eq!(credential(&owner), None);
    assert_eq!(token(&owner, 1), Some(json!("tok-b")), "its address stayed");

    // The vault can be read, and the old secret is still in the settings that are saved.
    owner
        .update(|settings| settings.values["mcpServers"][1]["url"] = json!("https://c"))
        .expect("saved");
    assert_eq!(token(&owner, 1), None);
    assert_eq!(scratch.json()["mcpServers"][1]["tokenRef"], "");
    assert!(!vault.names().contains(&"mcp:b".to_owned()));

    // A secret that comes with the address stays with it, and a server less takes nothing away.
    owner
        .update(|settings| {
            server(settings)["url"] = json!("https://newer");
            server(settings)["token"] = json!("tok-newer");
            settings.values["collabIceUrls"] = json!(["turn:newer"]);
            settings
                .values
                .insert("collabTurnCredential".into(), json!("cred-newer"));
        })
        .expect("saved");
    owner
        .update(|settings| settings.values["collabIceUrls"] = json!(["stun:other", "turn:newer"]))
        .expect("saved");
    assert_eq!(token(&owner, 0), Some(json!("tok-newer")));
    assert_eq!(credential(&owner), Some(json!("cred-newer")));
}

#[test]
fn the_asksage_key_stays_with_the_address_it_was_entered_for() {
    let scratch = Scratch::new();
    scratch.put(r#"{"asksageBaseUrl":"https://old/","username":"u"}"#);
    let vault = MemoryVault::with(&[("key:ASKSAGE_API_KEY", "old"), ("key:OTHER", "other")]);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    let key = |owner: &Owner| {
        owner.load().expect("loaded").values["keys"]
            .get("ASKSAGE_API_KEY")
            .cloned()
    };
    let address = |settings: &mut Settings, to: &str| {
        settings.values.insert("asksageBaseUrl".into(), json!(to));
    };

    // The same address written another way, and any other change.
    owner
        .update(|settings| {
            address(settings, " https://old ");
            settings.values.insert("asksageOnly".into(), json!(true));
        })
        .expect("saved");
    assert_eq!(key(&owner), Some(json!("old")));

    // The vault cannot be read: nothing shows that there is a key, so nothing is saved and the vault is left alone.
    vault.unreadable.store(true, Ordering::SeqCst);
    let refused = owner.update(|settings| address(settings, "https://new"));
    assert!(matches!(refused, Err(SaveError::Vault(_))), "{refused:?}");
    assert_eq!(vault.set_aside.load(Ordering::SeqCst), 0);
    vault.unreadable.store(false, Ordering::SeqCst);
    assert_eq!(scratch.json()["asksageBaseUrl"], " https://old ");
    assert_eq!(key(&owner), Some(json!("old")));

    // A key that comes with the address stays with it.
    owner
        .update(|settings| {
            address(settings, "https://new");
            settings.values["keys"]["ASKSAGE_API_KEY"] = json!("new");
        })
        .expect("saved");
    assert_eq!(key(&owner), Some(json!("new")));

    // The old key at a new address goes, here to the default one; another key stays.
    owner
        .update(|settings| {
            settings.values.shift_remove("asksageBaseUrl");
        })
        .expect("saved");
    assert_eq!(key(&owner), None);
    assert_eq!(vault.names(), ["key:OTHER"]);
    // And no key at all is no reason to refuse.
    owner
        .update(|settings| address(settings, "https://newer"))
        .expect("saved");
    assert_eq!(scratch.json()["asksageBaseUrl"], "https://newer");
}

#[test]
fn an_address_that_is_no_text_is_a_new_address_too() {
    for urls in [
        json!([{"urls": "turn:new"}]),
        json!({"0": "turn:new"}),
        json!([["turn:new"]]),
    ] {
        let scratch = Scratch::new();
        scratch
            .put(r#"{"mcpServers":[{"id":"a","url":"https://old"}],"collabIceUrls":["turn:old"]}"#);
        let vault = MemoryVault::with(&[("mcp:a", "tok"), ("turn:credential", "cred")]);
        let owner = owner(&scratch, &FakeClock::new(), &vault);
        owner
            .update(|settings| {
                settings.values["collabIceUrls"] = urls.clone();
                server(settings)["url"] = json!({"href": "https://new"});
            })
            .expect("saved");
        let now = owner.load().expect("loaded").values;
        assert_eq!(now.get("collabTurnCredential"), None, "{urls}");
        assert_eq!(now["mcpServers"][0].get("token"), None);
    }
}

/// Puts a folder where the file is, so that it cannot be written any more.
fn block(file: std::path::PathBuf) -> Box<dyn FnOnce() + Send> {
    Box::new(move || {
        std::fs::remove_file(&file).expect("removed");
        std::fs::create_dir(&file).expect("a folder in its place");
    })
}

#[test]
fn a_save_that_cannot_write_takes_its_secrets_back() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a", "old"), ("key:K", "old")]);
    let hooked = Hooked::new(&vault);
    let owner = owner(&scratch, &FakeClock::new(), &hooked);
    *hooked.on_store.lock().expect("no test panicked") = Some(block(scratch.file()));
    let saved = owner.update(|settings| {
        server(settings)["token"] = json!("new");
        settings.values["keys"] = json!({"K": "new", "L": "new"});
    });
    assert!(matches!(saved, Err(SaveError::File(_))));
    assert_eq!(vault.names(), ["key:K", "mcp:a"]);
    assert_eq!(vault.get("key:K").as_deref(), Some("old"));
}

#[test]
fn a_vault_that_can_be_read_and_cannot_store_fails_the_save() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a", "old"), ("key:K", "old")]);
    let hooked = Hooked::new(&vault);
    let owner = owner(&scratch, &FakeClock::new(), &hooked);
    hooked.cannot_store.store(true, Ordering::SeqCst);
    let saved = owner.update(|settings| {
        server(settings)["token"] = json!("new");
        settings.values["keys"] = json!({"K": "new"});
    });
    // It is not a vault that cannot be read: nothing is written past the failed step, and nothing starts afresh.
    assert!(matches!(saved, Err(SaveError::Vault(_))), "{saved:?}");
    assert_eq!(vault.set_aside.load(Ordering::SeqCst), 0);
    assert_eq!(vault.names(), ["key:K", "mcp:a"]);
    assert_eq!(vault.get("mcp:a").as_deref(), Some("old"));
    assert_eq!(scratch.json(), json!({"mcpServers": [{"id": "a"}]}));
}

#[test]
fn a_failed_save_does_not_put_back_over_a_newer_secret() {
    let scratch = Scratch::new();
    scratch.put("{}");
    let vault = MemoryVault::with(&[("key:K", "old"), ("key:L", "old")]);
    let hooked = Hooked::new(&vault);
    let owner = owner(&scratch, &FakeClock::new(), &hooked);
    // Between the owner's two steps someone else stores one of the keys, and then the file cannot be written.
    let (sender, blocked) = (Arc::clone(&vault), block(scratch.file()));
    *hooked.on_store.lock().expect("no test panicked") = Some(Box::new(move || {
        let newer = [("key:K".to_owned(), Some(Secret::new("newer")))];
        sender.write(&newer).expect("stored");
        blocked();
    }));
    let saved = owner.update(|settings| {
        settings.values["keys"] = json!({"K": "mine", "L": "mine"});
        settings.values.insert("theme".into(), json!("b"));
    });
    assert!(matches!(saved, Err(SaveError::File(_))));
    assert_eq!(vault.get("key:K").as_deref(), Some("newer"));
    assert_eq!(vault.get("key:L").as_deref(), Some("old"));
}

#[test]
fn putting_a_secret_back_leaves_no_time_for_another_writer_between_reading_and_writing() {
    let scratch = Scratch::new();
    scratch.put("{}");
    let vault = MemoryVault::with(&[("key:K", "old")]);
    let hooked = Hooked::new(&vault);
    let owner = owner(&scratch, &FakeClock::new(), &hooked);
    // The file cannot be written, so the owner puts the key back. Someone else stores a newer key right after the
    // owner has read the vault for that, if it reads the vault in a step of its own.
    let ran = Arc::new(AtomicU32::new(0));
    let (sender, blocked) = (Arc::clone(&vault), block(scratch.file()));
    let (hooks, count) = (Arc::clone(&hooked), Arc::clone(&ran));
    *hooked.on_store.lock().expect("no test panicked") = Some(Box::new(move || {
        blocked();
        *hooks.after_read.lock().expect("no test panicked") = Some(Box::new(move || {
            let newer = [("key:K".to_owned(), Some(Secret::new("newer")))];
            sender.write(&newer).expect("stored");
            count.fetch_add(1, Ordering::SeqCst);
        }));
    }));
    let saved = owner.update(|settings| {
        settings.values["keys"] = json!({"K": "mine"});
        settings.values.insert("theme".into(), json!("b"));
    });
    assert!(matches!(saved, Err(SaveError::File(_))));
    let want = if ran.load(Ordering::SeqCst) == 0 {
        "old"
    } else {
        "newer"
    };
    assert_eq!(vault.get("key:K").as_deref(), Some(want));
}

#[test]
fn an_own_save_keeps_the_old_secret_until_the_file_is_written() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a","tokenRef":"mcp:a@11111111"}]}"#);
    let vault = MemoryVault::with(&[("mcp:a@11111111", "old")]);
    let hooked = Hooked::new(&vault);
    let owner = owner(&scratch, &FakeClock::new(), &hooked);
    *hooked.on_store.lock().expect("no test panicked") = Some(block(scratch.file()));
    let saved = owner.update(|settings| server(settings)["token"] = json!("new"));
    assert!(matches!(saved, Err(SaveError::File(_))));
    assert_eq!(vault.names(), ["mcp:a@11111111"]);
}

#[test]
fn a_change_from_outside_keeps_the_old_secret_until_the_file_is_written() {
    let scratch = Scratch::new();
    let old = json!([{"id": "a", "tokenRef": "mcp:a@11111111"}]);
    scratch.put(&json!({"mcpServers": old}).to_string());
    let vault = MemoryVault::with(&[("mcp:a@11111111", "old")]);
    let clock = Arc::new(RunsOut(AtomicU32::new(9)));
    let owner = owner(&scratch, &clock, &vault);
    // The time is over right before the rename.
    clock.0.store(2, Ordering::SeqCst);
    let change = json!([{"path": ["mcpServers"], "from": old, "to": []}]);
    assert_eq!(
        told(&post(&owner, &body("m", NOW + 5000, &change))),
        "410 expired"
    );
    assert_eq!(vault.names(), ["mcp:a@11111111"]);
}

#[test]
fn the_secrets_the_file_still_holds_move_before_a_new_one_is_stored() {
    for new in [Some("new"), None] {
        let scratch = Scratch::new();
        scratch.put(
            r#"{"keys":{"K":"secret-k","J":"secret-j"},"mcpServers":[{"id":"a","token":"secret-a"}]}"#,
        );
        let vault = MemoryVault::with(&[]);
        vault.locked.store(true, Ordering::SeqCst);
        let owner = owner(&scratch, &FakeClock::new(), &vault);
        owner
            .update(|settings| {
                // The key store is back after the settings were loaded.
                vault.locked.store(false, Ordering::SeqCst);
                let keys = settings.values["keys"].as_object_mut().expect("the keys");
                match new {
                    Some(new) => drop(keys.insert("K".into(), json!(new))),
                    None => drop(keys.shift_remove("K")),
                }
                server(settings)["name"] = json!("n");
            })
            .expect("saved");
        assert_eq!(vault.get("key:K").as_deref(), new);
        assert_eq!(vault.get("key:J").as_deref(), Some("secret-j"));
        assert_eq!(vault.get("mcp:a").as_deref(), Some("secret-a"));
        assert_eq!(
            scratch.json(),
            json!({"mcpServers": [{"id": "a", "name": "n"}]}),
            "nothing that moved comes back"
        );
    }
}

#[test]
fn a_vault_that_cannot_be_decrypted_is_left_alone_while_no_secret_changes() {
    let scratch = Scratch::new();
    let old = json!([{"id": "a", "tokenRef": "mcp:a@11111111"}, {"id": "b", "tokenRef": "mcp:b@11111111"}]);
    let file = json!({"mcpServers": old, "collabTurnCredential": "plain-t"}).to_string();
    scratch.put(&file);
    let vault = MemoryVault::with(&[("mcp:a@11111111", "a"), ("mcp:b@11111111", "b")]);
    vault.unreadable.store(true, Ordering::SeqCst);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    assert_eq!(scratch.text(), file, "the plain secret stays in the file");
    // A change from outside and an own one, each of which leaves a secret unused.
    let less = json!([old[0]]);
    let change = json!([{"path": ["mcpServers"], "from": old, "to": less}]);
    assert_eq!(
        told(&post(&owner, &body("m", NOW + 5000, &change))),
        "200 done"
    );
    set(&owner, "mcpServers", json!([]));
    assert_eq!(vault.set_aside.load(Ordering::SeqCst), 0);
    assert_eq!(vault.names().len(), 2);
}

#[test]
fn a_copy_of_a_damaged_file_loses_the_secrets_when_they_move_while_the_owner_runs() {
    let scratch = Scratch::new();
    let file = r#"{"mcpServers":[{"id":"a","token":"plain-secret"}]}"#;
    scratch.put(file);
    let kept = scratch.0.join("lucid-gui.json.corrupt-1");
    std::fs::write(&kept, file).expect("written");
    let vault = MemoryVault::with(&[]);
    vault.locked.store(true, Ordering::SeqCst);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    vault.locked.store(false, Ordering::SeqCst);
    owner.load().expect("loaded");
    for path in [kept, scratch.file()] {
        let text = std::fs::read_to_string(path).expect("a file");
        assert!(!text.contains("plain-secret"), "{text}");
    }
}

#[test]
fn older_copies_beside_the_file_lose_the_secrets_the_vault_holds() {
    let scratch = Scratch::new();
    scratch.put(r#"{"mcpServers":[{"id":"a","token":"secret-\"a"}],"theme":"a"}"#);
    let damaged = scratch.0.join("lucid-gui.json.corrupt-1");
    std::fs::write(&damaged, b"\xff{\"token\":\"secret-\\\"a\",\"theme\":").expect("written");
    let copy = scratch.0.join("lucid-gui.json.corrupt-2");
    std::fs::write(&copy, r#"{"keys":{"K":"secret-k"},"theme":"b"}"#).expect("written");
    let other = scratch.0.join("lucid-gui.json.mine");
    std::fs::write(&other, "secret-a").expect("written");
    let vault = MemoryVault::with(&[]);
    let owner = owner(&scratch, &FakeClock::new(), &vault);
    assert_eq!(vault.get("mcp:a").as_deref(), Some("secret-\"a"));
    assert_eq!(
        scratch.json(),
        json!({"mcpServers": [{"id": "a"}], "theme": "a"})
    );
    let read = |path| std::fs::read(path).expect("a file");
    assert_eq!(
        read(&damaged),
        b"\xff{\"token\":\"[moved to OS vault]\",\"theme\":"
    );
    assert_eq!(read(&copy), b"{\n  \"theme\": \"b\"\n}");
    assert_eq!(read(&other), b"secret-a");
    assert_eq!(
        server(&mut owner.load().expect("loaded"))["token"],
        "secret-\"a"
    );
}

#[test]
fn a_copy_that_cannot_be_written_does_not_stop_a_save() {
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    std::fs::create_dir(scratch.0.join("lucid-gui.json.bak")).expect("a folder in its place");
    let owner = open(&scratch);
    assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "200 done");
    assert_eq!(scratch.json(), json!({"theme": "b"}));
}

/// A full disk, on a system that has one to offer.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_failed_and_changes_nothing() {
    // `ulimit -f 0` gives the same as a full disk to every write of a process, but it needs a process of its own.
    const CHILD: &str = "LUCID_SETTINGS_TEST_FULL";
    if let Some(dir) = std::env::var_os(CHILD) {
        let scratch = Scratch(dir.into());
        let clock = FakeClock::new();
        let owner = owner(&scratch, &clock, &MemoryVault::with(&[]));
        assert_eq!(told(&post(&owner, &theme("m", "a", "b"))), "500 failed");
        assert_eq!(scratch.text(), r#"{"theme":"a"}"#);
        assert_eq!(scratch.others(), ["damaged"]);
        // A damaged file cannot be repaired: its copy still counts, and nothing is written over it.
        assert_eq!(
            std::fs::rename(scratch.0.join("damaged"), scratch.file()).ok(),
            Some(())
        );
        assert_eq!(
            owner.load().expect("the copy").values["theme"],
            json!("copy")
        );
        assert_eq!(told(&post(&owner, &theme("n", "copy", "b"))), "500 failed");
        assert_eq!(scratch.text(), "{");
        assert_eq!(scratch.others(), [""; 0]);
        std::mem::forget(scratch);
        return;
    }
    let scratch = Scratch::new();
    scratch.put(r#"{"theme":"a"}"#);
    std::fs::write(scratch.0.join("damaged"), "{").expect("written");
    std::fs::write(scratch.0.join("lucid-gui.json.bak"), r#"{"theme":"copy"}"#).expect("written");
    let me = std::env::current_exe().expect("this program");
    // SIGXFSZ is ignored, so a write fails instead of ending the process. The output goes through a pipe.
    let out = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; ulimit -f 0; exec \"$0\" --exact a_full_disk_is_failed_and_changes_nothing"])
        .arg(me)
        .env(CHILD, &scratch.0)
        .output()
        .expect("sh runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let owner = open(&scratch);
    assert_eq!(told(&post(&owner, &theme("m", "copy", "b"))), "200 done");
    assert_eq!(scratch.others(), [format!("lucid-gui.json.corrupt-{NOW}")]);
}
