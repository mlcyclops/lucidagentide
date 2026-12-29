// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/env_file.test.ts`, plus one test per source branch the TS suite does not reach. Fake secrets only.

use std::collections::{BTreeMap, BTreeSet};

use lucid_vault::env_file::*;
use lucid_vault::vault_types::VaultKind;

fn values(text: &str) -> BTreeMap<String, String> {
    parse_dot_env(text)
        .entries()
        .into_iter()
        .map(|e| (e.name.clone(), e.value.clone()))
        .collect()
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn names(p: &DotEnvParse) -> Vec<&str> {
    p.entries().into_iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn ts_env_file_parse_plain_spaced_exported_and_empty_assignments() {
    assert_eq!(
        values("A=1\nB = two\nexport C=three\n  export   D=four\nE=\nF=  \n"),
        map(&[
            ("A", "1"),
            ("B", "two"),
            ("C", "three"),
            ("D", "four"),
            ("E", ""),
            ("F", "")
        ])
    );
    assert!(parse_dot_env("export C=x").entries()[0].exported);
}

#[test]
fn ts_env_file_parse_comments_full_line_inline_after_whitespace_and_a_hash_inside_a_value_stays() {
    assert_eq!(
        values(
            "# header\n   # indented\nA=abc # trailing\nB=abc#def\nC=\"q # not a comment\" # real\nD=#x\n"
        ),
        map(&[
            ("A", "abc"),
            ("B", "abc#def"),
            ("C", "q # not a comment"),
            ("D", "")
        ])
    );
}

#[test]
fn ts_env_file_parse_quotes_single_is_literal_double_decodes_escapes_backtick_is_literal() {
    let v = values(&format!(
        "{}\n{}\n{}",
        r"S='a\nb $X'", r#"D="a\nb\t\"c\" \\ \$""#, "B=`x 'y' \"z\"`\n"
    ));
    assert_eq!(v["S"], r"a\nb $X");
    assert_eq!(v["D"], "a\nb\t\"c\" \\ $");
    assert_eq!(v["B"], "x 'y' \"z\"");
}

#[test]
fn ts_env_file_parse_multi_line_quoted_values_span_lines_and_record_their_span() {
    let text = "KEY=\"-----BEGIN KEY-----\nline2\n-----END KEY-----\"\nNEXT=1\nSQ='a\nb'\n";
    let p = parse_dot_env(text);
    let key = p.entries().into_iter().find(|e| e.name == "KEY").unwrap();
    assert_eq!(key.value, "-----BEGIN KEY-----\nline2\n-----END KEY-----");
    assert_eq!((key.start_line, key.end_line), (1, 3));
    assert_eq!(values(text)["NEXT"], "1");
    assert_eq!(values(text)["SQ"], "a\nb");
    assert_eq!(p.problems, []);
}

#[test]
fn ts_env_file_parse_crlf_files_and_a_utf8_bom_parse_the_same_as_lf() {
    assert_eq!(
        values("\u{feff}A=1\r\nB=\"x\r\ny\"\r\n"),
        map(&[("A", "1"), ("B", "x\ny")])
    );
}

#[test]
fn ts_env_file_parse_duplicates_the_last_assignment_wins_every_occurrence_is_kept() {
    let p = parse_dot_env("A=1\nB=2\nA=3\n");
    let entries: Vec<(&str, &str)> = p
        .entries()
        .into_iter()
        .map(|e| (e.name.as_str(), e.value.as_str()))
        .collect();
    assert_eq!(entries, [("A", "3"), ("B", "2")]);
    assert_eq!(p.assignments.iter().filter(|a| a.name == "A").count(), 2);
}

#[test]
fn ts_env_file_parse_malformed_lines_are_reported_by_line_number_only_and_do_not_stop_the_parse() {
    let p = parse_dot_env(
        "GOOD=1\nnot an assignment sk-SECRET-VALUE\n1BAD=x\nT=\"x\" junk\nZ=3\nU=\"never closed\nAFTER=2\n",
    );
    assert_eq!(names(&p), ["GOOD", "Z", "AFTER"]);
    // 2: no `=`; 3: a name cannot start with a digit; 4: text after the closing quote; 6: never closed.
    let lines: Vec<usize> = p.problems.iter().map(|x| x.line).collect();
    assert_eq!(lines, [2, 3, 4, 6]);
    assert!(!format!("{:?}", p.problems).contains("SECRET"));
}

const SRC: &str = "# comment stays\r\nexport TOKEN=\"abc\r\ndef\"\r\n  INDENTED=xyz # note\r\nKEEP=me\r\n\r\nTOKEN=again\r\nOTHER='o'";

#[test]
fn ts_env_file_blank_every_occurrence_of_the_chosen_names_keeping_prefixes_and_line_endings() {
    let chosen = BTreeSet::from(["TOKEN", "INDENTED"]);
    let out = blank_dot_env(SRC, |a| chosen.contains(a.name.as_str()));
    assert_eq!(
        out,
        "# comment stays\r\nexport TOKEN=\r\n  INDENTED=\r\nKEEP=me\r\n\r\nTOKEN=\r\nOTHER='o'"
    );
    assert!(!out.contains("abc"));
    assert!(!out.contains("xyz"));
    let v = values(&out);
    assert_eq!(
        (
            v["TOKEN"].as_str(),
            v["INDENTED"].as_str(),
            v["KEEP"].as_str(),
            v["OTHER"].as_str()
        ),
        ("", "", "me", "o")
    );
}

#[test]
fn ts_env_file_blank_without_a_name_set_blanks_every_assignment_and_is_idempotent() {
    let out = blank_dot_env(SRC, |_| true);
    assert!(values(&out).values().all(String::is_empty));
    assert_eq!(
        names(&parse_dot_env(&out)),
        ["TOKEN", "INDENTED", "KEEP", "OTHER"]
    );
    assert_eq!(blank_dot_env(&out, |_| true), out);
}

#[test]
fn ts_env_file_blank_a_trailing_newline_and_a_bom_survive() {
    assert_eq!(
        blank_dot_env("\u{feff}A=1\n", |a| a.name == "A"),
        "\u{feff}A=\n"
    );
}

fn providers() -> BTreeSet<&'static str> {
    BTreeSet::from(["OPENAI_API_KEY", "ANTHROPIC_API_KEY"])
}

fn ws_ref(n: &str) -> String {
    format!("ws:0123456789abcdef:{n}")
}

fn slot(name: &str) -> EnvSlot {
    map_env_name(name, "v", &providers(), ws_ref).expect("a valid env name")
}

#[test]
fn ts_env_file_map_git_host_names_fill_the_per_host_git_token_slots() {
    assert_eq!(
        slot("GITHUB_TOKEN"),
        EnvSlot {
            slot: EnvSlotKind::GitHost,
            reference: "git_pat_github_com".into(),
            env_name: "LUCID_GIT_PAT_GITHUB_COM".into(),
            kind: VaultKind::Pat,
            host: Some("github.com"),
        }
    );
    assert_eq!(slot("GH_TOKEN").reference, "git_pat_github_com");
    assert_eq!(slot("GITLAB_TOKEN").reference, "git_pat_gitlab_com");
    assert_eq!(slot("GITLAB_TOKEN").env_name, "LUCID_GIT_PAT_GITLAB_COM");
    assert_eq!(
        slot("AZURE_DEVOPS_EXT_PAT").reference,
        "git_pat_dev_azure_com"
    );
    assert_eq!(
        slot("AZURE_DEVOPS_EXT_PAT").env_name,
        "LUCID_GIT_PAT_DEV_AZURE_COM"
    );
}

#[test]
fn ts_env_file_map_provider_keys_fill_key_env_everything_else_is_workspace_scoped() {
    assert_eq!(
        slot("OPENAI_API_KEY"),
        EnvSlot {
            slot: EnvSlotKind::ProviderKey,
            reference: "key:OPENAI_API_KEY".into(),
            env_name: "OPENAI_API_KEY".into(),
            kind: VaultKind::Apikey,
            host: None,
        }
    );
    assert_eq!(
        slot("STRIPE_SECRET_KEY"),
        EnvSlot {
            slot: EnvSlotKind::Workspace,
            reference: "ws:0123456789abcdef:STRIPE_SECRET_KEY".into(),
            env_name: "STRIPE_SECRET_KEY".into(),
            kind: VaultKind::Apikey,
            host: None,
        }
    );
    // Names are case-sensitive.
    assert_eq!(slot("github_token").slot, EnvSlotKind::Workspace);
}

#[test]
fn ts_env_file_map_guess_kind_reads_the_value_shape_first_then_the_name() {
    assert_eq!(
        guess_kind("ANY", "-----BEGIN PRIVATE KEY-----\nx"),
        VaultKind::Pem
    );
    assert_eq!(
        guess_kind("ANY", "eyJhbGciOi.eyJzdWIiOi.sig"),
        VaultKind::Jwt
    );
    assert_eq!(guess_kind("DB_PASSWORD", "x"), VaultKind::Password);
    assert_eq!(guess_kind("SLACK_BOT_TOKEN", "x"), VaultKind::Token);
    assert_eq!(guess_kind("MY_PAT", "x"), VaultKind::Pat);
    assert_eq!(guess_kind("PORT", "3000"), VaultKind::Other);
}

#[test]
fn char_env_file_an_invalid_name_is_refused_without_calling_the_workspace_ref() {
    for name in ["", "1A", "A-B", "A B"] {
        let err = map_env_name(name, "v", &providers(), |_| panic!("not reached")).unwrap_err();
        assert_eq!(err.to_string(), "invalid environment variable name");
    }
}

#[test]
fn char_env_file_guess_kind_edges() {
    assert_eq!(guess_kind("ANY", "  -----BEGIN A-----"), VaultKind::Pem);
    assert_eq!(guess_kind("ANY", "-----BEGIN -----"), VaultKind::Other);
    assert_eq!(guess_kind("ANY", "-----BEGIN key-----"), VaultKind::Other);
    assert_eq!(guess_kind("ANY", "eyJ.a.b"), VaultKind::Other);
    assert_eq!(guess_kind("ANY", "eyJa.a."), VaultKind::Jwt);
    assert_eq!(guess_kind("ANY", "eyJa..c"), VaultKind::Other);
    assert_eq!(guess_kind("ANY", "eyJa.a.b.c"), VaultKind::Other);
    assert_eq!(guess_kind("pat", "x"), VaultKind::Pat);
    assert_eq!(guess_kind("XPAT", "x"), VaultKind::Other);
    assert_eq!(guess_kind("apikey", "x"), VaultKind::Apikey);
    assert_eq!(guess_kind("Bearer", "x"), VaultKind::Token);
    assert_eq!(guess_kind("PASSWD", "x"), VaultKind::Password);
    assert_eq!(guess_kind("DBPWD", "x"), VaultKind::Password);
    assert_eq!(guess_kind("BYPASS", "x"), VaultKind::Password);
}

#[test]
fn char_env_file_line_terminators_and_unicode_space_follow_the_js_regex() {
    // A lone CR or U+2028 is not matched by `.`, so the line is not an assignment.
    for text in ["A=x\ry", "A=x\u{2028}y", "A=1\r"] {
        let p = parse_dot_env(text);
        assert!(p.assignments.is_empty(), "{text:?}");
        assert_eq!(p.problems[0].reason, "not a NAME=value line");
    }
    // `\s` covers U+00A0 and U+FEFF but not U+0085.
    assert_eq!(values("\u{a0}A\u{a0}=\u{a0}v\u{a0}")["A"], "v");
    assert_eq!(values("A=\u{85}v")["A"], "\u{85}v");
    assert_eq!(values("export=1")["export"], "1");
    assert_eq!(values("export = 1")["export"], "1");
    assert!(parse_dot_env("export export=1").entries()[0].exported);
}

#[test]
fn char_env_file_quoted_edges() {
    let p = parse_dot_env("A=\"x\\\ny\"\nB='\\' # c\nC=\"a\\\"\nD=1\"#x\nE=2");
    // A backslash before a line break is kept: only the listed escapes are decoded.
    assert_eq!(values("A=\"x\\\ny\"")["A"], "x\\\ny");
    assert_eq!(values("A=\"\\q\\\\n\"")["A"], "\\q\\n");
    assert_eq!(p.entries()[0].value, "x\\\ny");
    assert_eq!(values("B='\\' # c")["B"], "\\");
    let junk = parse_dot_env("A='1\n2' junk\nB=3");
    assert_eq!(junk.problems[0].line, 2);
    assert_eq!(
        junk.problems[0].reason,
        "unexpected text after the closing quote"
    );
    assert_eq!(names(&junk), ["B"]);
    let open = parse_dot_env("A=`never");
    assert_eq!(open.problems[0].reason, "a quoted value is never closed");
}

#[test]
fn char_env_file_debug_never_prints_a_value() {
    let p = parse_dot_env("A=fake-secret-value\nB=\"fake-quoted-secret\"");
    let shown = format!("{p:?} {:?}", p.entries());
    assert!(!shown.contains("fake-"), "{shown}");
}

#[test]
fn char_env_file_object_member_names_are_ordinary() {
    for name in ["constructor", "toString", "__proto__"] {
        assert_eq!(slot(name).slot, EnvSlotKind::Workspace, "{name}");
    }
}
