// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/oauth_failure.test.ts`. The TS test reads card names from `MAJORS` in
//! `auth_status.ts`; that table is outside this crate, so the two names are pinned here as constants.

use lucid_vault::oauth_failure::*;

const ANTIGRAVITY_NAME: &str = "Google \u{b7} Antigravity (AI Pro / Ultra)";
const VERTEX_NAME: &str = "Google Cloud \u{b7} Gemini Enterprise";

const GEMINI_ABORT: &str = "This account requires setting the GOOGLE_CLOUD_PROJECT or GOOGLE_CLOUD_PROJECT_ID environment variable.\nSee https://goo.gle/gemini-cli-auth-docs#workspace-gca";

#[test]
fn ts_oauth_failure_extract_oauth_failure_finds_the_gemini_google_cloud_project_abort_on_stderr_behind_stdout_progress_noise()
 {
    let out = "Open this URL in your browser:\nhttps://accounts.google.com/o/oauth2/v2/auth?x=1\nExchanging authorization code for tokens...\nChecking for existing Cloud Code Assist project...";
    let err = format!("Error: {GEMINI_ABORT}");
    let msg = extract_oauth_failure(out, &err, 500);
    assert!(msg.contains("GOOGLE_CLOUD_PROJECT"));
    assert!(msg.contains("goo.gle/gemini-cli-auth-docs"));
}

#[test]
fn ts_oauth_failure_extract_oauth_failure_stderr_wins_over_stdout_the_last_error_looking_line_wins_within_a_stream()
 {
    let err =
        "loadCodeAssist failed: 429 rate limited\nonboardUser failed: 403 Forbidden: no license";
    assert!(
        extract_oauth_failure("Token exchange failed: earlier", err, 500)
            .contains("onboardUser failed: 403")
    );
}

#[test]
fn ts_oauth_failure_extract_oauth_failure_a_bun_printed_error_object_keeps_its_message_and_drops_the_field_dump_and_stack_seen_on_a_bad_antigravity_code()
 {
    let err = [
        "659 | \t</body>",
        "OAuthError: Antigravity CLI sign-in failed; try signing in again",
        "       kind: \"validation\",",
        "   provider: \"antigravity-cli\",",
        "     status: undefined,",
        "",
        "      at Xwi (cli.js:664:673)",
    ]
    .join("\n");
    assert_eq!(
        extract_oauth_failure("", &err, 500),
        "OAuthError: Antigravity CLI sign-in failed; try signing in again"
    );
}

#[test]
fn ts_oauth_failure_extract_oauth_failure_no_error_looking_line_falls_back_to_the_last_non_empty_line_ansi_stripped()
 {
    assert_eq!(
        extract_oauth_failure("progress a\n\u{1b}[31mfinal line\u{1b}[0m\n\n", "", 500),
        "final line"
    );
}

#[test]
fn ts_oauth_failure_extract_oauth_failure_empty_output_extracts_empty_record_substitutes_the_generic_message()
 {
    assert_eq!(extract_oauth_failure("", "", 500), "");
    let mut f = OauthFailures::default();
    assert!(
        f.record("t-empty", "", 1)
            .message
            .contains("without saving a credential")
    );
    f.clear("t-empty");
}

#[test]
fn ts_oauth_failure_extract_oauth_failure_caps_runaway_output_so_a_stack_dump_cannot_flood_a_toast()
{
    let msg = extract_oauth_failure("", &format!("Error: {}", "x".repeat(2000)), 500);
    assert!(msg.chars().count() <= 500);
}

#[test]
fn ts_oauth_failure_oauth_failure_hint_issue_722_a_project_required_failure_points_personal_accounts_at_the_antigravity_card_and_workspace_at_gemini_enterprise()
 {
    let hint = oauth_failure_hint(GEMINI_ABORT);
    assert!(hint.contains(ANTIGRAVITY_NAME));
    assert!(hint.contains(VERTEX_NAME));
    assert!(hint.to_lowercase().contains("personal"));
    assert!(hint.contains("Workspace"));
}

#[test]
fn ts_oauth_failure_oauth_failure_hint_issue_722_it_never_tells_a_personal_account_to_set_a_project_and_says_the_antigravity_card_needs_none()
 {
    let hint = oauth_failure_hint(
        "Error: This account requires setting the GOOGLE_CLOUD_PROJECT environment variable.",
    );
    assert!(!hint.contains("GOOGLE_CLOUD_PROJECT"));
    assert!(!hint.to_lowercase().contains("gcp project id"));
    assert!(hint.contains("needs no Cloud project"));
}

#[test]
fn ts_oauth_failure_oauth_failure_hint_issue_722_other_failures_get_no_project_hint() {
    assert_eq!(
        oauth_failure_hint("Token exchange failed: 403 Forbidden"),
        ""
    );
    assert_eq!(oauth_failure_hint(""), "");
}

#[test]
fn ts_oauth_failure_oauth_failure_hint_issue_722_the_copy_has_no_em_or_en_dash_and_stays_plain_text()
 {
    let hint = oauth_failure_hint(GEMINI_ABORT);
    assert!(!hint.contains('\u{2013}') && !hint.contains('\u{2014}'));
    assert!(!hint.contains('\n'));
}

#[test]
fn ts_oauth_failure_failure_record_lifecycle_record_get_clear_clearing_is_what_a_retry_and_a_success_both_do()
 {
    let mut fs = OauthFailures::default();
    assert!(fs.get("t-gemini").is_none());
    let f = fs.record(
        "t-gemini",
        &GEMINI_ABORT.replacen('\n', " ", 1),
        1_700_000_000_000,
    );
    assert!(
        fs.get("t-gemini")
            .unwrap()
            .message
            .contains("GOOGLE_CLOUD_PROJECT")
    );
    assert!(f.at > 0);
    fs.clear("t-gemini");
    assert!(fs.get("t-gemini").is_none());
}
