// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/oauth_relogin.test.ts`, plus one test per source branch the TS suite does not reach.

use std::collections::BTreeMap;

use lucid_policy::account_policy::LUCID_INACTIVE_CAUSE;
use lucid_vault::oauth_relogin::*;

#[derive(Clone, Copy, PartialEq)]
enum Claude {
    SignedIn,
    SignedOut,
}

fn snapshot(claude: Claude) -> [ProviderSignIn; 2] {
    let card = |oauth_id: &str, oauth_active| ProviderSignIn {
        oauth_id: oauth_id.into(),
        can_oauth: true,
        oauth_active,
        relogin: None,
        restore_model: None,
    };
    [
        card("anthropic", claude == Claude::SignedIn),
        card("openai-codex", true),
    ]
}

fn row(provider: &str, disabled_cause: Option<&str>) -> VaultRowLite {
    VaultRowLite {
        provider: provider.into(),
        credential_type: "oauth".into(),
        disabled_cause: disabled_cause.map(str::to_owned),
    }
}

fn codex() -> VaultRowLite {
    row("openai-codex", None)
}

fn memory(seen: &[&str], displaced: &[(&str, &str)]) -> OauthMemory {
    OauthMemory {
        seen: seen.iter().map(|s| (*s).to_owned()).collect(),
        displaced: displaced
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    }
}

const OPUS: &str = "anthropic/claude-opus-5-5";
const TERRA: &str = "openai-codex/gpt-6.1-terra";

#[test]
fn ts_oauth_relogin_need_a_definitive_refresh_failure_is_an_expired_sign_in_cause_kept() {
    let cause = "auth-broker refresh failed: Error: invalid_grant";
    let need = relogin_need(
        "anthropic",
        &[row("anthropic", Some(cause))],
        &OauthMemory::default(),
    );
    assert_eq!(
        need,
        Some(ReloginNeed {
            reason: ReloginReason::Expired,
            detail: Some(cause.into()),
        })
    );
}

#[test]
fn ts_oauth_relogin_need_a_sign_out_the_user_asked_for_never_prompts() {
    let seen = memory(&["anthropic"], &[]);
    let gone = |rows: &[VaultRowLite]| relogin_need("anthropic", rows, &seen);
    assert_eq!(gone(&[row("anthropic", Some("deleted by user"))]), None);
    assert_eq!(gone(&[row("anthropic", Some(LUCID_INACTIVE_CAUSE))]), None);
    assert_eq!(
        gone(&[
            row("anthropic", Some("auth-broker refresh failed: revoked")),
            row("anthropic", Some("deleted by user"))
        ]),
        None
    );
}

#[test]
fn ts_oauth_relogin_need_a_vanished_row_is_missing_only_if_seen_a_fresh_install_is_quiet() {
    assert_eq!(
        relogin_need("anthropic", &[], &memory(&["anthropic"], &[])),
        Some(ReloginNeed {
            reason: ReloginReason::Missing,
            detail: None
        })
    );
    assert_eq!(
        relogin_need("anthropic", &[], &OauthMemory::default()),
        None
    );
}

#[test]
fn ts_oauth_relogin_need_any_active_row_means_signed_in_whatever_older_rows_say() {
    let rows = [
        row(
            "anthropic",
            Some("auth-broker refresh failed: invalid_grant"),
        ),
        row("anthropic", None),
    ];
    assert_eq!(
        relogin_need("anthropic", &rows, &OauthMemory::default()),
        None
    );
}

#[test]
fn ts_oauth_relogin_observe_remembers_sign_ins_then_records_the_model_a_lost_one_displaced() {
    let m1 = observe_oauth(
        &snapshot(Claude::SignedIn),
        &[row("anthropic", None), codex()],
        &OauthMemory::default(),
        &["", ""],
    )
    .unwrap();
    assert_eq!(m1.seen, ["anthropic", "openai-codex"]);
    let m2 = observe_oauth(&snapshot(Claude::SignedOut), &[codex()], &m1, &[OPUS, OPUS]).unwrap();
    assert_eq!(m2.displaced, memory(&[], &[("anthropic", OPUS)]).displaced);
    // The fallback later lands in lastModel / chosen; the recorded model is not overwritten.
    assert_eq!(
        observe_oauth(
            &snapshot(Claude::SignedOut),
            &[codex()],
            &m2,
            &[TERRA, TERRA]
        ),
        None
    );
}

#[test]
fn ts_oauth_relogin_observe_a_model_on_another_provider_is_not_recorded_as_displaced() {
    let before = memory(&["anthropic", "openai-codex"], &[]);
    assert_eq!(
        observe_oauth(
            &snapshot(Claude::SignedOut),
            &[codex()],
            &before,
            &[TERRA, ""]
        ),
        None
    );
}

#[test]
fn ts_oauth_relogin_observe_a_deliberate_sign_out_forgets_the_provider_and_its_displaced_model() {
    let before = memory(&["anthropic", "openai-codex"], &[("anthropic", OPUS)]);
    let m = observe_oauth(
        &snapshot(Claude::SignedOut),
        &[row("anthropic", Some("deleted by user")), codex()],
        &before,
        &["", ""],
    );
    assert_eq!(m, Some(memory(&["openai-codex"], &[])));
}

#[test]
fn ts_oauth_relogin_observe_returns_nothing_when_nothing_changed() {
    let m = memory(&["anthropic", "openai-codex"], &[]);
    assert_eq!(
        observe_oauth(
            &snapshot(Claude::SignedIn),
            &[row("anthropic", None), codex()],
            &m,
            &["", ""]
        ),
        None
    );
}

#[test]
fn ts_oauth_relogin_annotate_flags_the_lost_sign_in_and_offers_the_displaced_model_back() {
    let mem = memory(&["anthropic", "openai-codex"], &[("anthropic", OPUS)]);
    let mut lost = snapshot(Claude::SignedOut);
    annotate_relogin(&mut lost, &[codex()], &mem);
    assert_eq!(
        lost[0].relogin,
        Some(ReloginNeed {
            reason: ReloginReason::Missing,
            detail: None
        })
    );
    let mut back = snapshot(Claude::SignedIn);
    annotate_relogin(&mut back, &[row("anthropic", None), codex()], &mem);
    assert_eq!(back[0].relogin, None);
    assert_eq!(back[0].restore_model.as_deref(), Some(OPUS));
    let mut cleared = snapshot(Claude::SignedIn);
    let after = clear_displaced(&mem, "anthropic").unwrap();
    annotate_relogin(&mut cleared, &[row("anthropic", None), codex()], &after);
    assert_eq!(cleared[0].restore_model, None);
}

#[test]
fn ts_oauth_relogin_annotate_lucids_own_disconnect_forgets_the_provider() {
    let before = memory(&["anthropic", "openai-codex"], &[("anthropic", OPUS)]);
    let mem = forget_oauth(&before, &["anthropic"]).unwrap();
    let mut cards = snapshot(Claude::SignedOut);
    annotate_relogin(&mut cards, &[codex()], &mem);
    assert_eq!(cards[0].relogin, None);
}

#[test]
fn char_oauth_relogin_model_provider() {
    assert_eq!(model_provider("anthropic/claude"), "anthropic");
    assert_eq!(model_provider("a/b/c"), "a");
    assert_eq!(model_provider("/x"), "");
    assert_eq!(model_provider("x"), "");
    assert_eq!(model_provider(""), "");
}

#[test]
fn char_oauth_relogin_need_ignores_other_providers_key_rows_and_empty_ids() {
    let seen = memory(&["anthropic", ""], &[]);
    assert_eq!(relogin_need("", &[], &seen), None);
    let api_key = VaultRowLite {
        provider: "anthropic".into(),
        credential_type: "api_key".into(),
        disabled_cause: None,
    };
    assert_eq!(
        relogin_need("anthropic", &[api_key, codex()], &seen).map(|n| n.reason),
        Some(ReloginReason::Missing)
    );
    // An empty cause is falsy in TS: the row counts as active.
    assert_eq!(
        relogin_need("anthropic", &[row("anthropic", Some(""))], &seen),
        None
    );
}

#[test]
fn char_oauth_relogin_causes_match_ascii_case_insensitively_and_the_detail_is_cut() {
    let rows = |cause: &str| [row("anthropic", Some(cause))];
    let need = |cause: &str| relogin_need("anthropic", &rows(cause), &OauthMemory::default());
    for cause in [
        "REFRESH FAILED",
        "Invalid_Token",
        "Revoked",
        "Unauthorised",
        "unauthorized",
        "Expired",
    ] {
        assert!(need(cause).is_some(), "{cause}");
    }
    for cause in ["Logged Out", "LOGOUT", "Deleted By User: expired"] {
        assert!(need(cause).is_none(), "{cause}");
    }
    // Neither a failure nor a sign-out: quiet unless seen.
    assert_eq!(need("rate limited"), None);
    assert_eq!(
        relogin_need(
            "anthropic",
            &rows("rate limited"),
            &memory(&["anthropic"], &[])
        )
        .map(|n| n.reason),
        Some(ReloginReason::Missing)
    );
    let long = format!("expired {}\u{1f600}tail", "x".repeat(231));
    let detail = need(&long).unwrap().detail.unwrap();
    // 239 units, then a surrogate pair that would straddle unit 240: dropped whole.
    assert_eq!(detail.len(), 239);
}

#[test]
fn char_oauth_relogin_observe_skips_cards_that_cannot_sign_in() {
    let mut cards = snapshot(Claude::SignedIn);
    cards[0].can_oauth = false;
    cards[1].oauth_id = String::new();
    assert_eq!(
        observe_oauth(
            &cards,
            &[row("anthropic", None), codex()],
            &OauthMemory::default(),
            &[]
        ),
        None
    );
    let mem = memory(&["anthropic"], &[("anthropic", OPUS), ("", "m")]);
    annotate_relogin(&mut cards, &[], &mem);
    assert!(
        cards
            .iter()
            .all(|c| c.relogin.is_none() && c.restore_model.is_none())
    );
}

#[test]
fn char_oauth_relogin_forget_and_clear_return_nothing_when_nothing_matches() {
    let mem = memory(&["openai-codex"], &[("openai-codex", TERRA)]);
    assert_eq!(forget_oauth(&mem, &["anthropic"]), None);
    assert_eq!(forget_oauth(&mem, &[]), None);
    assert_eq!(clear_displaced(&mem, "anthropic"), None);
    // Only a displaced entry (never seen) is still forgotten.
    let only = memory(&[], &[("anthropic", OPUS)]);
    assert_eq!(
        forget_oauth(&only, &["anthropic"]),
        Some(OauthMemory::default())
    );
}

#[test]
fn char_oauth_relogin_debug_never_prints_a_cause() {
    let r = row("anthropic", Some("expired fake-token-in-cause"));
    let need = relogin_need(
        "anthropic",
        std::slice::from_ref(&r),
        &OauthMemory::default(),
    );
    let shown = format!("{r:?} {need:?}");
    assert!(!shown.contains("fake-token"), "{shown}");
}
