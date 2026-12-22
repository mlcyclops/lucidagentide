// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/model_roles.test.ts` plus characterization tests (expected values taken from running the TS).
//! Skipped: the three "modelRolesOverlayYaml through omp's resolver" tests load the overlay through omp's real
//! Settings loader and resolveRoleChain (@oh-my-pi/pi-coding-agent), which has no Rust counterpart. The exact
//! YAML text those tests feed omp is pinned below instead (`characterization_overlay_*`).
use std::cell::RefCell;
use std::path::PathBuf;

use lucid_models::model_roles::*;

const FLASH: &str = "google/gemini-3.8-flash";
const HEAD: &str = "# Written by LUCID at every omp spawn (P-MODEL.8). Do not edit: the session's chat model decides it.\n";

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the HeavyRoleInput fields"
)]
fn heavy(chat_model: &str, locked: bool, allowed: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    heavy_role_model(&HeavyRoleInput {
        chat_model,
        locked,
        allowed,
    })
}

fn overlay_for(model_json: &str) -> String {
    format!(
        "{HEAD}modelRoles:\n  slow: {model_json}\n  plan: {model_json}\n  task: {model_json}\nretry:\n  fallbackChains:\n    slow: [\"@default\"]\n    plan: [\"@default\"]\n    task: [\"@default\"]\n"
    )
}

#[test]
fn ts_model_roles_a_direct_gemini_session_hands_the_heavy_roles_to_argon() {
    assert_eq!(heavy(FLASH, false, &|_| true), Some(GEMINI_HEAVY_MODEL));
}

#[test]
fn ts_model_roles_no_heavy_roles_for_a_non_gemini_session_an_oauth_gemini() {
    for chat_model in [
        "anthropic/claude-opus-5-5",
        "openai-codex/gpt-6-sol",
        "google-antigravity/gemini-3.8-flash",
        "asksage-google/google-gemini-3.5-flash-gov",
        "google/claude-sonnet-5-5",
        "",
    ] {
        assert_eq!(heavy(chat_model, false, &|_| true), None, "{chat_model:?}");
    }
}

#[test]
fn ts_model_roles_lockdown_and_an_org_policy_that_denies_argon_both_keep_omp() {
    assert_eq!(heavy(FLASH, true, &|_| true), None);
    assert_eq!(heavy(FLASH, false, &|m| m != GEMINI_HEAVY_MODEL), None);
}

#[test]
fn characterization_constants_match_ts() {
    assert_eq!(GEMINI_HEAVY_MODEL, "google/gemini-4-argon");
    assert_eq!(GEMINI_HEAVY_ROLES, ["slow", "plan", "task"]);
}

#[test]
fn characterization_gemini_prefix_is_ascii_case_insensitive_and_start_anchored() {
    for m in [
        "GOOGLE/GEMINI-4-ARGON",
        "Google/Gemini-x",
        "google/gemini-",
        "google/gemini-3\n",
        "google/gemini-🦀",
    ] {
        assert_eq!(
            heavy(m, false, &|_| true),
            Some(GEMINI_HEAVY_MODEL),
            "{m:?}"
        );
    }
    // U+0131 (dotless i) uppercases to ASCII I, but a non-unicode JS /i regex never folds non-ASCII onto ASCII.
    for m in [
        "google/gemini",
        "google/geminí-3",
        "google/gem\u{131}ni-3",
        " google/gemini-3",
        "\ngoogle/gemini-3",
        "google\\gemini-3",
    ] {
        assert_eq!(heavy(m, false, &|_| true), None, "{m:?}");
    }
}

#[test]
fn characterization_allow_list_is_asked_only_about_argon_and_only_after_the_other_checks() {
    let asked = RefCell::new(Vec::new());
    let allowed = |m: &str| {
        asked.borrow_mut().push(m.to_string());
        true
    };
    assert_eq!(heavy(FLASH, true, &allowed), None);
    assert_eq!(heavy("anthropic/claude-opus-5-5", false, &allowed), None);
    assert!(asked.borrow().is_empty());
    assert_eq!(heavy(FLASH, false, &allowed), Some(GEMINI_HEAVY_MODEL));
    assert_eq!(asked.into_inner(), vec![GEMINI_HEAVY_MODEL.to_string()]);
}

#[test]
fn characterization_overlay_without_heavy_model_is_an_empty_map() {
    let want = format!("{HEAD}{{}}\n");
    assert_eq!(model_roles_overlay_yaml(None), want);
    // `!heavy` in TS: the empty string is falsy, so Some("") is the same as None.
    assert_eq!(model_roles_overlay_yaml(Some("")), want);
}

#[test]
fn characterization_overlay_with_argon_is_exact() {
    assert_eq!(
        model_roles_overlay_yaml(Some(GEMINI_HEAVY_MODEL)),
        overlay_for("\"google/gemini-4-argon\"")
    );
    assert_eq!(model_roles_overlay_yaml(Some(" ")), overlay_for("\" \""));
}

#[test]
fn characterization_overlay_quotes_with_json_stringify_escapes() {
    let cases = [
        ("quo\"te", r#""quo\"te""#),
        ("back\\slash", r#""back\\slash""#),
        ("line\nbreak\ttab\rcr", r#""line\nbreak\ttab\rcr""#),
        // Control chars: short escapes for \b \f, lowercase \u00xx otherwise; DEL (0x7f) is NOT escaped.
        (
            "ctl\u{1}\u{1f}\u{7f}\u{8}\u{c}",
            "\"ctl\\u0001\\u001f\u{7f}\\b\\f\"",
        ),
        // Non-ASCII, astral and U+2028/2029 pass through raw.
        ("ünï cødé 🦀", "\"ünï cødé 🦀\""),
        ("\u{2028}\u{2029}", "\"\u{2028}\u{2029}\""),
    ];
    for (heavy, quoted) in cases {
        assert_eq!(
            model_roles_overlay_yaml(Some(heavy)),
            overlay_for(quoted),
            "{heavy:?}"
        );
    }
}

/// A unique temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let p = std::env::temp_dir().join(format!(
            "lucid-models-roles-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&p).expect("create temp dir");
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn characterization_write_overlay_writes_the_yaml_and_truncates_an_older_file() {
    let dir = TempDir::new("write");
    let f = dir.0.join("roles.yml");
    write_model_roles_overlay(&f, Some(GEMINI_HEAVY_MODEL)).expect("write heavy");
    assert_eq!(
        std::fs::read_to_string(&f).expect("read"),
        model_roles_overlay_yaml(Some(GEMINI_HEAVY_MODEL))
    );
    // A later spawn with no heavy model rewrites the shorter empty map; nothing of the longer body lingers.
    write_model_roles_overlay(&f, None).expect("write empty");
    assert_eq!(
        std::fs::read_to_string(&f).expect("read"),
        format!("{HEAD}{{}}\n")
    );
}

#[test]
fn characterization_write_overlay_into_a_missing_dir_errors() {
    let dir = TempDir::new("missing");
    let f = dir.0.join("no-such-dir").join("roles.yml");
    assert!(write_model_roles_overlay(&f, None).is_err());
    assert!(!f.exists());
}
