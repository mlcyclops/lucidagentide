// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Round 2 characterization: lossy UTF-8 reads, empty HOME, JS number formatting.
#![cfg_attr(
    unix,
    expect(
        clippy::assert_is_empty,
        reason = "assertions kept verbatim from the TS tests"
    )
)]
mod common;
use common::TempDir;
use lucid_session::ailoc_read::read_ailoc_samples;
use lucid_session::chat_bg::{ChatBgPatch, save_chat_bg_in};
use lucid_session::util::js_string;
use serde_json::json;

#[test]
fn torn_multibyte_last_line_keeps_earlier_samples() {
    let d = TempDir::new("torn");
    let p = d.path().join("l.jsonl");
    let mut bytes =
        br#"{"id":"a","ts":1,"model":"m","tool":"edit","added":2,"removed":0}"#.to_vec();
    bytes.extend_from_slice(b"\n{\"id\":\"b\",\"model\":\"");
    bytes.extend_from_slice(&"\u{20ac}".as_bytes()[..2]); // torn euro sign
    let _ = std::fs::write(&p, bytes);
    let s = read_ailoc_samples(Some(&p));
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].id, "a");
}

#[test]
fn chat_bg_torn_utf8_is_lossy_and_opacity_one_has_no_fraction() {
    let d = TempDir::new("bg");
    let _ = save_chat_bg_in(
        d.path(),
        &ChatBgPatch {
            image: Some("x".into()),
            mode: Some("ambient".into()),
            opacity: Some(1.0),
        },
    );
    let f = d.path().join("lucid-chatbg.json");
    assert!(
        std::fs::read_to_string(&f)
            .unwrap()
            .contains("\"opacity\":1}")
    );
    let mut b = std::fs::read(&f).unwrap();
    b.extend_from_slice(&[0xE2, 0x82]); // trailing torn char: still invalid JSON -> default, no panic
    std::fs::write(&f, b).unwrap();
    assert_eq!(
        lucid_session::chat_bg::load_chat_bg_in(d.path()).opacity,
        0.25
    );
}

// Unix only: without USERPROFILE, Windows still resolves the real profile folder
// (like os.homedir()), so `save_chat_bg` would write into it.
#[cfg(unix)]
#[test]
fn empty_home_never_yields_relative_paths() {
    use lucid_session::ailoc_read::ailoc_log_path;
    use lucid_session::chat_bg::{load_chat_bg, save_chat_bg};
    use lucid_session::session_steps::{begin_step_turn, read_turn_steps};

    // Single test mutating env: no other test in this binary reads HOME.
    // SAFETY: the only test in this binary that touches the env (see above).
    unsafe { std::env::set_var("HOME", "") };
    // SAFETY: as above.
    unsafe { std::env::remove_var("USERPROFILE") };
    // SAFETY: as above.
    unsafe { std::env::remove_var("LUCID_STEPS_DIR") };
    assert!(ailoc_log_path().is_none());
    assert!(read_ailoc_samples(None).is_empty());
    assert_eq!(load_chat_bg().image, "");
    let r = save_chat_bg(&ChatBgPatch {
        image: Some("x".into()),
        ..Default::default()
    });
    assert!(!r.ok);
    begin_step_turn(Some("sid1"));
    assert!(read_turn_steps(Some("sid1")).is_empty());
    assert!(!std::path::Path::new(".omp").exists());
}

#[test]
fn js_string_formats_numbers_like_js() {
    assert_eq!(js_string(&json!(1.0)), "1");
    assert_eq!(js_string(&json!(1e21)), "1e+21");
    assert_eq!(js_string(&json!(1.5)), "1.5");
    assert_eq!(js_string(&json!(-0.0)), "0");
    assert_eq!(js_string(&json!(12)), "12");
}
