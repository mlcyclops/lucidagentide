// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The personal store of this port and of the TypeScript modules on the same files, both ways. Needs Bun
//! (`LUCID_TEST_BUN`, else `bun` on PATH). Made-up passphrases, temporary folders.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Scratch, crypto, random_key};
use lucid_vault::personal::{
    Error, Fact, Graph, Object, ProtectorProblem, Store, Text, Which, now_iso,
};
use lucid_vault::vault_types::{Secret, VaultKey};
use serde_json::{Value, json};

const PASS: &str = "made-up passphrase one";
const NEXT: &str = "made-up passphrase two";
/// `a`, half an emoji, a whole one, the other half.
const HALVES: [u16; 5] = [0x61, 0xD83D, 0xD83E, 0xDD80, 0xDC00];

fn store(s: &Scratch) -> Store {
    Store::with_crypto(&s.0, crypto())
}

fn secret(text: &str) -> Secret {
    Secret::from(text)
}

fn b64(key: &VaultKey) -> String {
    STANDARD.encode(key.expose())
}

fn command(s: &Scratch, ops: &Value) -> Command {
    let input = s.0.join("input.json");
    fs::write(&input, ops.to_string()).unwrap();
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut command = Command::new(bun);
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("diff/interop_personal.ts"))
        .arg(input)
        .env("LUCID_PERSONAL_DIR", &s.0)
        .env("LUCID_GUI_SETTINGS_FILE", s.0.join("lucid-gui.json"))
        .env("HOME", &s.0)
        .env_remove("LUCID_FIPS_REQUIRED")
        .env_remove("LUCID_MANAGED_CONFIG");
    command
}

/// One result per operation, from one TypeScript process.
fn ts(s: &Scratch, ops: &Value) -> Vec<Value> {
    serde_json::from_str(&common::output(command(s, ops))).unwrap()
}

fn fine(results: &[Value]) {
    for r in results {
        assert!(r.get("error").is_none() && r["ok"] != false, "{results:?}");
    }
}

fn main_file(s: &Scratch) -> String {
    s.0.join("lucid-personal.kg.enc")
        .to_str()
        .unwrap()
        .to_owned()
}

fn fact(id: &str, statement: Text, scope: &str) -> Fact {
    Fact(
        Object::new()
            .with("id", id)
            .with("entity_id", "made-up-entity")
            .with("statement", statement)
            .with("scope", scope)
            .with("trust_label", "trusted")
            .with("confidence", 0.6)
            .with("status", "active")
            .with("promoted_at", now_iso()),
    )
}

fn add(store: &Store, which: Which, key: &VaultKey, id: &str, statement: Text) {
    let scope = if which == Which::Cui {
        "cui"
    } else {
        "personal"
    };
    let fact = fact(id, statement, scope);
    // Busy: the other writer kept the lock for the whole wait, and nothing was written.
    for _ in 0..6 {
        let added = store.update(which, key, |g| {
            g.facts.push(fact.clone());
            Ok::<_, Error>(())
        });
        match added {
            Err(Error::Busy) => {}
            added => return added.map(drop).unwrap(),
        }
    }
    panic!("the store stays busy");
}

fn statements(graph: &Graph) -> Vec<Vec<u16>> {
    graph
        .facts
        .iter()
        .map(|f| f.statement().utf16().collect())
        .collect()
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Every store and protector file in the folder.
fn files(s: &Scratch) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(&s.0)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_name().to_string_lossy().starts_with("lucid-") && e.path().is_file())
        .filter(|e| e.file_name() != "lucid-gui.json")
        .map(|e| {
            let name = e.file_name().into_string().unwrap();
            (name, fs::read(e.path()).unwrap())
        })
        .collect()
}

#[test]
fn half_a_surrogate_pair_survives_both_ways() {
    let s = Scratch::new("personal-halves");
    fine(&ts(&s, &json!([["setup", PASS]])));
    let key = store(&s).unlock(Which::Main, &secret(PASS)).unwrap();
    let file = main_file(&s);
    let out = ts(
        &s,
        &json!([["open", file, "passphrase", PASS], ["fact", HALVES]]),
    );
    assert_eq!(out, [Value::Null, Value::Null]);

    let graph = store(&s).read(Which::Main, &key).unwrap();
    assert_eq!(statements(&graph), [HALVES.to_vec()]);
    // What this side writes for the graph is what TypeScript wrote, byte for byte.
    let plain = ts(&s, &json!([["plain", file, b64(&key)]]));
    let plain = STANDARD.decode(plain[0].as_str().unwrap()).unwrap();
    assert_eq!(graph.encode().as_bytes(), plain);

    add(
        &store(&s),
        Which::Main,
        &key,
        "from-rust",
        Text::from_utf16([0xDBFF, 0x62]),
    );
    let out = ts(&s, &json!([["open", file, "passphrase", PASS], ["facts"]]));
    assert_eq!(out[1], json!([HALVES, [0xDBFF, 0x62]]));
}

#[test]
fn a_store_made_here_opens_in_typescript() {
    let s = Scratch::new("personal-new");
    let store = store(&s);
    let key = store.setup(Which::Main, &secret(PASS)).unwrap();
    let cui = store.setup(Which::Cui, &secret(NEXT)).unwrap();
    assert_ne!(key, cui);
    add(
        &store,
        Which::Main,
        &key,
        "a",
        "main \u{1F980} \"quoted\"\n".into(),
    );
    add(&store, Which::Cui, &cui, "b", "controlled".into());
    let cui_file = s.0.join("lucid-cui.kg.enc");
    let out = ts(
        &s,
        &json!([
            ["enable"],
            ["unlock", PASS],
            ["protectorKey", PASS],
            ["envelopeKey", main_file(&s), PASS],
            ["open", main_file(&s), "passphrase", PASS],
            ["facts"],
            ["cuiUnlock", NEXT],
            ["open", cui_file, "passphrase", NEXT, "personal-cui.v1"],
            ["facts"],
        ]),
    );
    fine(&out[..2]);
    assert_eq!(out[2], json!(b64(&key)));
    assert_eq!(out[3], json!(b64(&key)));
    assert_eq!(out[5], json!([units("main \u{1F980} \"quoted\"\n")]));
    fine(&out[6..7]);
    assert_eq!(out[8], json!([units("controlled")]));

    // And the CUI store TypeScript makes opens here.
    let other = Scratch::new("personal-new-cui");
    fine(&ts(&other, &json!([["enable"], ["cuiSetup", PASS]])));
    let there = self::store(&other);
    let cui = there.unlock(Which::Cui, &secret(PASS)).unwrap();
    assert_eq!(there.read(Which::Cui, &cui).unwrap().facts.len(), 0);
    assert!(matches!(
        there.unlock(Which::Main, &secret(PASS)),
        Err(Error::Missing)
    ));
}

#[test]
fn an_old_store_without_a_protector_file_gets_one_with_the_same_key() {
    let s = Scratch::new("personal-legacy");
    let file = main_file(&s);
    let out = ts(
        &s,
        &json!([
            ["create", file, "passphrase", PASS],
            ["fact", units("old")],
            ["envelopeKey", file, PASS]
        ]),
    );
    let before = fs::read(&file).unwrap();
    assert!(!store(&s).protectors_path().exists());
    let key = store(&s).unlock(Which::Main, &secret(PASS)).unwrap();
    assert_eq!(out[2], json!(b64(&key)));
    assert_eq!(
        fs::read(&file).unwrap(),
        before,
        "the store is not rewritten"
    );
    let out = ts(&s, &json!([["protectorKey", PASS], ["unlock", PASS]]));
    assert_eq!(out[0], json!(b64(&key)));
    fine(&out[1..]);
}

#[test]
fn keystore_custody_and_unknown_fields_pass_through() {
    let s = Scratch::new("personal-keystore");
    let key = random_key();
    // An old graph without `exports`, fields no build knows, a confidence TypeScript wrote for NaN.
    let old = r#"{"entities":[{"id":"e","name":"n","kind":"user:goal","colour":{"deep":[1,2.5,-0.001,1e+21]},"confidence":null}],"facts":[],"links":[],"later":true}"#;
    assert_eq!(ts(&s, &json!([["raw", b64(&key), old]])), [Value::Null]);
    let store = store(&s);
    let graph = store.read(Which::Main, &key).unwrap();
    assert_eq!(graph.entities[0].name(), "n");
    assert_eq!(graph.entities[0].confidence(), None);
    assert_eq!(graph.exports.len(), 0);
    add(&store, Which::Main, &key, "f", "new".into());
    let envelope: Value = serde_json::from_slice(&fs::read(main_file(&s)).unwrap()).unwrap();
    assert_eq!(envelope["custody"], "keystore");
    assert!(envelope.get("kdf").is_none() && envelope.get("wrappedDek").is_none());
    let out = ts(
        &s,
        &json!([
            ["plain", main_file(&s), b64(&key)],
            ["open", main_file(&s), "key", b64(&key)],
            ["fact", units("ts")]
        ]),
    );
    let plain = STANDARD.decode(out[0].as_str().unwrap()).unwrap();
    let plain = String::from_utf8(plain).unwrap();
    assert!(
        plain.contains(r#""colour":{"deep":[1,2.5,-0.001,1e+21]},"confidence":null}"#),
        "{plain}"
    );
    assert!(plain.ends_with(r#""exports":[],"later":true}"#), "{plain}");
    assert_eq!(out[2], Value::Null);
    let graph = store.read(Which::Main, &key).unwrap();
    assert_eq!(statements(&graph), [units("new"), units("ts")]);
    assert_eq!(
        graph.extra.get("later"),
        Some(&true.into()),
        "TypeScript keeps it too"
    );
}

#[test]
fn a_passphrase_change_keeps_device_entries_and_revokes_the_old_one_in_both() {
    let s = Scratch::new("personal-change");
    let store = store(&s);
    let key = store.setup(Which::Main, &secret(PASS)).unwrap();
    let device = random_key();
    assert_eq!(
        ts(&s, &json!([["addHello", PASS, b64(&device)]])),
        [Value::Null]
    );
    let hello = |bytes: Vec<u8>| -> Value {
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        doc["protectors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["type"] == "hello")
            .unwrap()
            .clone()
    };
    let before = hello(fs::read(store.protectors_path()).unwrap());
    store
        .change_passphrase(Which::Main, &key, &secret(PASS), &secret(NEXT))
        .unwrap();
    assert_eq!(hello(fs::read(store.protectors_path()).unwrap()), before);
    assert!(matches!(
        store.unlock(Which::Main, &secret(PASS)),
        Err(Error::WrongPassphrase)
    ));
    assert_eq!(store.unlock(Which::Main, &secret(NEXT)).unwrap(), key);
    let file = main_file(&s);
    let out = ts(
        &s,
        &json!([
            ["unlock", PASS],
            ["open", file, "passphrase", PASS],
            ["unlock", NEXT],
            ["envelopeKey", file, NEXT]
        ]),
    );
    assert_eq!(out[0]["ok"], false);
    assert!(out[1].get("error").is_some());
    fine(&out[2..3]);
    assert_eq!(out[3], json!(b64(&key)));

    // Changed by TypeScript, it opens here with the new one and the same key.
    let out = ts(
        &s,
        &json!([["unlock", NEXT], ["passphrase", "main", NEXT, PASS]]),
    );
    fine(&out);
    assert_eq!(store.unlock(Which::Main, &secret(PASS)).unwrap(), key);
    assert!(store.unlock(Which::Main, &secret(NEXT)).is_err());
}

#[test]
fn two_writers_at_once_lose_nothing() {
    let s = Scratch::new("personal-two");
    let store = store(&s);
    let key = store.setup(Which::Main, &secret(PASS)).unwrap();
    let go = s.0.join("go");
    let ops = json!([["open", main_file(&s), "key", b64(&key)], ["loop", go, 40]]);
    let mut other = command(&s, &ops).stdout(Stdio::piped()).spawn().unwrap();
    let mut mine = 0;
    while other.try_wait().unwrap().is_none() {
        add(
            &store,
            Which::Main,
            &key,
            &format!("rust-{mine}"),
            "rust".into(),
        );
        mine += 1;
        if mine == 1 {
            fs::write(&go, "").unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let out = other.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "[null,null]");
    let graph = store.read(Which::Main, &key).unwrap();
    let theirs = graph
        .facts
        .iter()
        .filter(|f| f.statement() != "rust")
        .count();
    assert_eq!((theirs, graph.facts.len() - theirs), (40, mine));
    assert_eq!(graph.entities.len(), 1);
    assert!(mine > 1, "the two did not overlap");
}

/// A way to spoil a good folder, and what this side says to the unlock.
type Spoil = (&'static str, fn(&Scratch), fn(&Error) -> bool);

fn edit(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    change(&mut doc);
    fs::write(path, doc.to_string()).unwrap();
}

fn envelope(s: &Scratch, change: impl FnOnce(&mut Value)) {
    edit(&s.0.join("lucid-personal.kg.enc"), change);
}

fn protector_file(s: &Scratch, change: impl FnOnce(&mut Value)) {
    edit(&s.0.join("lucid-personal.kg.protectors.json"), change);
}

#[test]
fn what_cannot_be_read_whole_is_refused_by_both_and_stays_as_it_was() {
    let good = Scratch::new("personal-good");
    let key = store(&good).setup(Which::Main, &secret(PASS)).unwrap();
    add(&store(&good), Which::Main, &key, "f", "kept".into());
    let stranger = Scratch::new("personal-stranger");
    store(&stranger).setup(Which::Main, &secret(PASS)).unwrap();
    let foreign = fs::read(store(&stranger).protectors_path()).unwrap();

    let cases: [Spoil; 10] = [
        (
            "cut off",
            |s| {
                let path = s.0.join("lucid-personal.kg.enc");
                let bytes = fs::read(&path).unwrap();
                fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
            },
            |e| matches!(e, Error::Damaged(_)),
        ),
        (
            "not JSON",
            |s| fs::write(s.0.join("lucid-personal.kg.enc"), "not a store").unwrap(),
            |e| matches!(e, Error::Damaged(_)),
        ),
        (
            "flipped tag",
            |s| {
                envelope(s, |d| {
                    let mut tag = STANDARD.decode(d["data"]["tag"].as_str().unwrap()).unwrap();
                    tag[0] ^= 1;
                    d["data"]["tag"] = json!(STANDARD.encode(tag));
                });
            },
            |e| matches!(e, Error::ForeignProtectors),
        ),
        (
            "wrong v",
            |s| envelope(s, |d| d["v"] = json!("personal-cui.v1")),
            |e| matches!(e, Error::Damaged(_)),
        ),
        (
            "no key envelope",
            |s| {
                envelope(s, |d| {
                    d.as_object_mut().unwrap().remove("wrappedDek");
                });
            },
            |e| matches!(e, Error::Damaged(_)),
        ),
        (
            "bad protector file",
            |s| fs::write(s.0.join("lucid-personal.kg.protectors.json"), "{}").unwrap(),
            |e| matches!(e, Error::Protectors(ProtectorProblem::Format, _)),
        ),
        (
            "newer protector file",
            |s| protector_file(s, |d| d["version"] = json!(2)),
            |e| matches!(e, Error::Protectors(ProtectorProblem::Version, _)),
        ),
        (
            "two passwords",
            |s| {
                protector_file(s, |d| {
                    let mut second = d["protectors"][0].clone();
                    second["id"] = json!("aa");
                    d["protectors"].as_array_mut().unwrap().push(second);
                });
            },
            |e| matches!(e, Error::Protectors(ProtectorProblem::Format, _)),
        ),
        (
            "unknown protector",
            |s| protector_file(s, |d| d["protectors"][0]["type"] = json!("piv")),
            |e| matches!(e, Error::Protectors(ProtectorProblem::Unsupported, _)),
        ),
        (
            "foreign key",
            |_| {},
            |e| matches!(e, Error::ForeignProtectors),
        ),
    ];
    for (name, spoil, expected) in cases {
        let s = Scratch::new("personal-spoiled");
        for (file, bytes) in files(&good) {
            fs::write(s.0.join(file), bytes).unwrap();
        }
        spoil(&s);
        if name == "foreign key" {
            fs::write(store(&s).protectors_path(), &foreign).unwrap();
        }
        let before = files(&s);
        let store = store(&s);
        let refused = store.unlock(Which::Main, &secret(PASS)).unwrap_err();
        assert!(expected(&refused), "{name}: {refused:?}");
        store
            .change_passphrase(Which::Main, &key, &secret(PASS), &secret(NEXT))
            .expect_err(name);
        let out = ts(&s, &json!([["unlock", PASS]]));
        assert_eq!(out[0]["ok"], false, "{name}: {out:?}");
        assert_eq!(files(&s), before, "{name}");
    }
}

#[test]
fn a_wrong_passphrase_or_device_key_opens_nothing_and_changes_nothing() {
    let s = Scratch::new("personal-wrong");
    let store = store(&s);
    assert!(matches!(
        store.unlock(Which::Main, &secret(PASS)),
        Err(Error::Missing)
    ));
    let key = store.setup(Which::Main, &secret(PASS)).unwrap();
    assert!(matches!(
        store.setup(Which::Main, &secret(NEXT)),
        Err(Error::Exists)
    ));
    assert!(matches!(
        store.setup(Which::Cui, &secret("short")),
        Err(Error::ShortPassphrase)
    ));
    let before = files(&s);
    let wrong = random_key();
    assert!(matches!(
        store.unlock(Which::Main, &secret(NEXT)),
        Err(Error::WrongPassphrase)
    ));
    assert!(matches!(
        store.read(Which::Main, &wrong),
        Err(Error::WrongKey)
    ));
    let refused: Result<(), Error> = store.update(Which::Main, &wrong, |_| panic!("not opened"));
    assert!(matches!(refused, Err(Error::WrongKey)));
    assert!(matches!(
        store.change_passphrase(Which::Main, &key, &secret(NEXT), &secret("another one")),
        Err(Error::WrongPassphrase)
    ));
    assert!(
        store
            .change_passphrase(Which::Main, &wrong, &secret(PASS), &secret(NEXT))
            .is_err()
    );
    // A change that `apply` refuses is not written.
    let refused: Result<(), Error> = store.update(Which::Main, &key, |g| {
        g.facts.push(fact("x", "never".into(), "personal"));
        Err(Error::NotPassphrase)
    });
    assert!(refused.is_err());
    let out = ts(&s, &json!([["unlock", NEXT], ["unlockKey", b64(&wrong)]]));
    assert_eq!(
        (&out[0]["ok"], &out[1]["ok"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(files(&s), before);
    fine(&ts(&s, &json!([["unlockKey", b64(&key)]])));
}
