// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/device_code.test.ts` (one Rust test per TS test).

use lucid_vault::device_code::*;

const OMP_OUT: &str = "Initiating device authorization\u{2026}\n\nOpen this URL in your browser:\nhttps://auth.openai.com/codex/device\nEnter code: LT9B-4W72V\n\nWaiting for browser authorization (code: LT9B-4W72V)\u{2026}\n";

fn ex(t: &str) -> Option<String> {
    extract_device_code(t, false)
}
#[expect(
    clippy::unnecessary_wraps,
    reason = "pairs with ex, which returns Option, in assert_eq"
)]
fn some(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn ts_device_code_extract_device_code_reads_omps_real_broker_transcript_the_code_after_enter_code_upper_cased()
 {
    assert_eq!(ex(OMP_OUT), some("LT9B-4W72V"));
    assert_eq!(
        ex(&OMP_OUT.replace("LT9B-4W72V\n", "lt9b-4w72v\n")),
        some("LT9B-4W72V")
    );
}

#[test]
fn ts_device_code_extract_device_code_490_a_code_shaped_path_before_the_instruction_is_never_the_code()
 {
    let gem = "Codex home: /tmp/gem-codex-login-abc123\nSession: CODEX-LOGIN\nEnter this one-time code: ABCD-EFGH\n";
    assert_eq!(ex(gem), some("ABCD-EFGH"));
    assert_eq!(ex("Codex home: /tmp/CODEX-LOGIN\nstill starting\n"), None);
}

#[test]
fn ts_device_code_extract_device_code_the_code_may_sit_on_its_own_line_under_the_instruction_but_not_two_lines_down_or_after_other_words()
 {
    assert_eq!(ex("Enter code:\n  WXYZ-1234\n"), some("WXYZ-1234"));
    assert_eq!(ex("Enter code:\n\nWXYZ-1234\n"), None);
    assert_eq!(ex("Enter code: your code is WXYZ-1234\n"), None);
    assert_eq!(ex("Enter code: WXYZ-1234 (expires soon)\n"), None);
}

#[test]
fn ts_device_code_extract_device_code_ansi_color_and_cursor_sequences_around_the_prompt_and_the_code_are_invisible()
 {
    let colored = "\u{1b}[1;32mEnter code:\u{1b}[0m \u{1b}[36mLT9B-4W72V\u{1b}[0m\n";
    assert_eq!(ex(colored), some("LT9B-4W72V"));
    assert_eq!(
        ex("\u{1b}]0;title\u{7}Enter code: AAAA-BBBB\n"),
        some("AAAA-BBBB")
    );
}

#[test]
fn ts_device_code_extract_device_code_a_code_cut_by_a_chunk_boundary_is_not_accepted_until_its_line_completes_unless_the_stream_ended()
 {
    assert_eq!(ex("Enter code: LT9B-4W72"), None);
    assert_eq!(
        extract_device_code("Enter code: LT9B-4W72", true),
        some("LT9B-4W72")
    );
    assert_eq!(ex("Enter code: LT9B-4W72V\n"), some("LT9B-4W72V"));
}

#[test]
fn ts_device_code_device_code_scanner_resolves_across_chunk_splits_in_the_url_the_instruction_and_the_code_itself()
 {
    let mut s = DeviceCodeScanner::default();
    assert_eq!(
        s.push("Open this URL in your browser:\nhttps://auth.open", false),
        None
    );
    assert_eq!(s.push("ai.com/codex/device\nEnter co", false), None);
    assert_eq!(s.push("de: LT9B-", false), None);
    assert_eq!(s.push("4W72V\n\nWaiting", false), some("LT9B-4W72V"));
    // first complete code wins
    assert_eq!(
        s.push("more output, Enter code: ZZZZ-9999\n", false),
        some("LT9B-4W72V")
    );
    assert_eq!(s.code(), some("LT9B-4W72V"));
}

#[test]
fn ts_device_code_device_code_scanner_keeps_a_bounded_tail_a_long_preamble_never_grows_the_buffer_and_the_code_still_resolves()
 {
    let mut s = DeviceCodeScanner::new(256);
    for _ in 0..50 {
        let chunk = format!("{}\n", "x".repeat(100));
        assert_eq!(s.push(&chunk, false), None);
    }
    assert_eq!(s.push("Enter code: QQQQ-RRRR\n", false), some("QQQQ-RRRR"));
}

#[test]
fn ts_device_code_login_aliases_and_the_device_url_allowlist_openai_codex_device_files_its_credential_under_openai_codex_plain_ids_map_to_themselves()
 {
    assert_eq!(vault_provider_for("openai-codex-device"), "openai-codex");
    assert_eq!(vault_provider_for("openai-codex"), "openai-codex");
    assert_eq!(vault_provider_for("xai-oauth"), "xai-oauth");
    assert!(is_show_code_login("openai-codex-device"));
    assert!(!is_show_code_login("xai-oauth"));
    let a = device_login_alias("openai-codex-device").expect("alias");
    assert_eq!(a.stores_as, "openai-codex");
    assert_eq!(a.hosts, &["auth.openai.com"]);
    assert!(device_login_alias("xai-oauth").is_none());
}

#[test]
fn ts_device_code_login_aliases_and_the_device_url_allowlist_only_https_on_the_aliass_exact_host_may_be_opened()
 {
    let id = "openai-codex-device";
    assert!(device_url_allowed(
        id,
        "https://auth.openai.com/codex/device"
    ));
    assert!(!device_url_allowed(
        id,
        "http://auth.openai.com/codex/device"
    ));
    assert!(!device_url_allowed(
        id,
        "https://auth.openai.com.evil.example/codex/device"
    ));
    assert!(!device_url_allowed(
        id,
        "https://evil.example/?auth.openai.com"
    ));
    assert!(!device_url_allowed(id, "not a url"));
    assert!(!device_url_allowed(
        "xai-oauth",
        "https://auth.openai.com/codex/device"
    ));
}

#[test]
fn char_device_code_scanner_debug_hides_transcript_and_code() {
    let mut s = DeviceCodeScanner::new(0);
    s.push("secret-transcript Enter code: ABCD-1234\n", true);
    let d = format!("{s:?}");
    assert!(
        !d.contains("secret-transcript") && !d.contains("ABCD"),
        "{d}"
    );
}
