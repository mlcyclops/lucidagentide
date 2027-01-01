// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rules of the personal store that need no TypeScript: its JSON and its files. The same files against the real
//! TypeScript modules are in `personal_bun.rs`.

mod common;

use std::fs;

use common::{Scratch, crypto, random_key};
use lucid_vault::personal::json::parse;
use lucid_vault::personal::{Error, Graph, Store, Text, Value, Which};
use lucid_vault::vault_types::Secret;

fn written(value: &Value) -> String {
    let mut out = String::new();
    value.write(&mut out);
    out
}

#[test]
fn json_reads_and_writes_as_javascript_does() {
    for text in [
        r#""a\ud800b\udc00""#,
        r#""\ud800\ud800""#,
        r#""\u0000\u001f\b\f\n\r\t\"\\""#,
        "\"\u{2028}\u{7f}\u{1f980}\"",
        r#"{"b":[null,true,false,0,-1,0.5,1e-7,1e+21,123456789012345680000],"a":{},"c":[]}"#,
    ] {
        assert_eq!(written(&parse(text.as_bytes()).unwrap()), text);
    }
    // A pair from two escapes is one character; a repeated name keeps its place and takes the last value.
    assert_eq!(parse(br#""\ud83e\udd80""#), Some("\u{1f980}".into()));
    let value = parse(br#" { "a" : 1 , "b" : 2 , "a" : "\/" } "#).unwrap();
    assert_eq!(written(&value), r#"{"a":"/","b":2}"#);
    assert_eq!(written(&parse(b"1e999").unwrap()), "null");
    // An export of a long conversation tree goes deep.
    let tree = format!("{}{}", "[".repeat(500), "]".repeat(500));
    assert_eq!(written(&parse(tree.as_bytes()).unwrap()), tree);
    let deep = "[".repeat(100_000);
    for bad in [
        "",
        "{",
        "01",
        "1.",
        "[1,]",
        "{\"a\":1,}",
        "nul",
        "\"a",
        "\"\u{1}\"",
        r#""\x""#,
        "1 2",
        "NaN",
        "\u{feff}1",
        &deep,
    ] {
        assert_eq!(parse(bad.as_bytes()), None, "{bad:.20}");
    }
    assert_eq!(parse(b"\"\xff\""), None);
}

#[test]
fn text_counts_and_cuts_in_utf16_units() {
    let text = Text::from("a\u{1f980}b");
    assert_eq!(text.len_utf16(), 4);
    let head = text.slice_utf16(0, 2);
    let tail = text.slice_utf16(2, 9);
    assert_eq!(head.as_str(), None);
    assert_eq!(head.to_string_lossy(), "a\u{fffd}");
    assert_eq!(head.utf16().collect::<Vec<_>>(), [0x61, 0xD83E]);
    assert_eq!(head.code_points().collect::<Vec<_>>(), [0x61, 0xD83E]);
    assert_eq!(Text::concat(&[&head, &tail]), text);
}

#[test]
fn a_graph_that_is_not_one_is_refused() {
    for bad in [
        "[]",
        "null",
        "1",
        "{",
        r#"{"facts":{}}"#,
        r#"{"facts":[1]}"#,
    ] {
        let got = Graph::decode(bad.as_bytes(), Which::Main);
        assert!(matches!(got, Err(Error::Damaged(_))), "{bad}");
    }
    let empty = Graph::decode(br#"{"facts":null}"#, Which::Cui).unwrap();
    assert_eq!(empty, Graph::new(Which::Cui));
    assert_eq!(
        empty.encode(),
        r#"{"entities":[],"facts":[],"links":[],"exports":[]}"#
    );
}

#[test]
fn a_change_of_nothing_and_a_destroyed_store_write_no_file() {
    let s = Scratch::new("personal-quiet");
    let store = Store::with_crypto(&s.0, crypto());
    let key = store
        .setup(Which::Cui, &Secret::from("made-up passphrase"))
        .unwrap();
    assert!(!store.protectors_path().exists());
    let file = store.path(Which::Cui);
    let before = fs::read(&file).unwrap();
    store
        .update(Which::Cui, &key, |_| Ok::<_, Error>(()))
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), before);
    assert!(store.destroy_cui().unwrap());
    assert!(!store.destroy_cui().unwrap());
    let gone: Result<(), Error> = store.update(Which::Cui, &key, |g| {
        g.facts.clear();
        Ok(())
    });
    assert!(matches!(gone, Err(Error::Missing)));
    assert!(!file.exists());
    assert!(matches!(
        store.read(Which::Main, &random_key()),
        Err(Error::Missing)
    ));
}

/// Files named as an unfinished write names them, and others that only look alike.
fn leave_beside(file: &std::path::Path) -> [std::path::PathBuf; 2] {
    let name = file.file_name().and_then(|n| n.to_str()).expect("a name");
    let ours = file.with_file_name(format!("{name}.4711.0a1b2c3d.tmp"));
    let others = file.with_file_name(format!("{name}.4711.backup.tmp"));
    fs::write(&ours, "left").expect("written");
    fs::write(&others, "kept").expect("written");
    [ours, others]
}

#[test]
fn what_an_unfinished_write_left_goes_with_a_destroy_a_change_and_an_open() {
    let s = Scratch::new("personal-leftover");
    let store = Store::with_crypto(&s.0, crypto());
    let (old, new) = (
        Secret::from("made-up passphrase"),
        Secret::from("another made-up one"),
    );
    let key = store.setup(Which::Main, &old).unwrap();
    store.setup(Which::Cui, &old).unwrap();
    let all = [
        store.path(Which::Main),
        store.protectors_path(),
        store.path(Which::Cui),
    ];
    let gone = |files: &[[std::path::PathBuf; 2]]| {
        for [ours, others] in files {
            assert!(!ours.exists(), "{ours:?} stayed");
            assert!(others.exists(), "{others:?} is not ours to remove");
        }
    };

    let left: Vec<_> = all.iter().map(|f| leave_beside(f)).collect();
    store.unlock(Which::Main, &old).unwrap();
    gone(&left);

    let left: Vec<_> = all[..2].iter().map(|f| leave_beside(f)).collect();
    store
        .change_passphrase(Which::Main, &key, &old, &new)
        .unwrap();
    gone(&left);

    let left = [leave_beside(&all[2])];
    assert!(store.destroy_cui().unwrap());
    gone(&left);
    // Also when the store file is gone already.
    let left = [leave_beside(&all[2])];
    assert!(!store.destroy_cui().unwrap());
    gone(&left);
}

#[test]
fn a_leftover_that_cannot_be_removed_stops_the_destroy_and_the_change() {
    let s = Scratch::new("personal-stuck");
    let store = Store::with_crypto(&s.0, crypto());
    let (old, new) = (
        Secret::from("made-up passphrase"),
        Secret::from("another made-up one"),
    );
    let key = store.setup(Which::Cui, &old).unwrap();
    let file = store.path(Which::Cui);
    // A folder under such a name cannot be removed as a file.
    fs::create_dir(file.with_file_name("lucid-cui.kg.enc.4711.0a1b2c3d.tmp")).unwrap();
    let before = fs::read(&file).unwrap();
    assert!(matches!(
        store.change_passphrase(Which::Cui, &key, &old, &new),
        Err(Error::Leftover(_))
    ));
    assert!(matches!(store.destroy_cui(), Err(Error::Leftover(_))));
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_that_is_not_there_is_not_written_over() {
    let s = Scratch::new("personal-dangling");
    let store = Store::with_crypto(&s.0, crypto());
    let file = store.path(Which::Cui);
    std::os::unix::fs::symlink(s.0.join("unmounted/store.enc"), &file).unwrap();
    let passphrase = Secret::from("made-up passphrase");
    assert!(store.configured(Which::Cui));
    assert!(matches!(
        store.setup(Which::Cui, &passphrase),
        Err(Error::Unreachable)
    ));
    assert!(matches!(
        store.unlock(Which::Cui, &passphrase),
        Err(Error::Unreachable)
    ));
    assert!(matches!(store.destroy_cui(), Err(Error::Unreachable)));
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
}

#[cfg(unix)]
#[test]
fn a_destroyed_linked_store_takes_the_file_it_leads_to_with_it() {
    use std::os::unix::fs::PermissionsExt as _;

    let s = Scratch::new("personal-linked-destroy");
    let store = Store::with_crypto(s.0.join("home"), crypto());
    let old = Secret::from("made-up passphrase");
    let key = store.setup(Which::Cui, &old).unwrap();
    let drive = s.0.join("drive");
    fs::create_dir_all(&drive).unwrap();
    let (file, away) = (store.path(Which::Cui), drive.join("away.enc"));
    fs::rename(&file, &away).unwrap();
    std::os::unix::fs::symlink(&away, &file).unwrap();
    let both = || {
        [
            leave_beside(&away)[0].clone(),
            leave_beside(&file)[0].clone(),
        ]
    };

    let left = both();
    store
        .change_passphrase(Which::Cui, &key, &old, &Secret::from("another made-up one"))
        .unwrap();
    assert_eq!(left.map(|l| l.exists()), [false, false]);
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());

    // The file cannot be removed: the link stays, and the caller is told.
    let mode = |m| fs::set_permissions(&drive, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let refused = store.destroy_cui();
    mode(0o700);
    refused.unwrap_err();
    assert!(away.exists() && fs::symlink_metadata(&file).unwrap().is_symlink());

    let left = both();
    assert!(store.destroy_cui().unwrap());
    assert!(!away.exists(), "the encrypted file stayed");
    assert_eq!(left.map(|l| l.exists()), [false, false]);
    assert!(fs::symlink_metadata(&file).is_err(), "the link stayed");
}

/// The envelope is written second: when that write fails, the protector file already has the new passphrase.
#[cfg(unix)]
#[test]
fn a_change_whose_second_write_fails_leaves_the_new_passphrase_working() {
    use std::os::unix::fs::PermissionsExt as _;

    let s = Scratch::new("personal-half");
    let store = Store::with_crypto(s.0.join("home"), crypto());
    let (old, new) = (
        Secret::from("made-up passphrase"),
        Secret::from("another made-up one"),
    );
    let key = store.setup(Which::Main, &old).unwrap();
    // The store file lies in a folder that takes no new file, so it cannot be replaced.
    let away = s.0.join("away");
    fs::create_dir(&away).unwrap();
    let file = store.path(Which::Main);
    fs::rename(&file, away.join("store.enc")).unwrap();
    std::os::unix::fs::symlink(away.join("store.enc"), &file).unwrap();
    fs::set_permissions(&away, fs::Permissions::from_mode(0o500)).unwrap();
    let changed = store.change_passphrase(Which::Main, &key, &old, &new);
    fs::set_permissions(&away, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(changed, Err(Error::StoreNotRewritten(_))),
        "{changed:?}"
    );
    assert!(store.unlock(Which::Main, &new).is_ok());
    assert!(store.unlock(Which::Main, &old).is_err());
}

#[cfg(unix)]
#[test]
fn a_linked_store_file_stays_a_link_and_stays_private() {
    use std::os::unix::fs::PermissionsExt as _;

    let s = Scratch::new("personal-link");
    let store = Store::with_crypto(s.0.join("home"), crypto());
    let key = store
        .setup(Which::Cui, &Secret::from("made-up passphrase"))
        .unwrap();
    let (file, away) = (store.path(Which::Cui), s.0.join("away.enc"));
    fs::rename(&file, &away).unwrap();
    std::os::unix::fs::symlink(&away, &file).unwrap();
    store
        .update(Which::Cui, &key, |g| {
            g.extra.set("touched", true);
            Ok::<_, Error>(())
        })
        .unwrap();
    assert!(fs::symlink_metadata(&file).unwrap().is_symlink());
    assert_eq!(
        fs::metadata(&away).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        store
            .read(Which::Cui, &key)
            .unwrap()
            .extra
            .get("touched")
            .is_some()
    );
}
