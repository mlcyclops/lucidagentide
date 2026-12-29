// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/account_policy.test.ts`.

use lucid_policy::account_policy::{
    AccountKind, AccountView, ActiveRow, DeriveArgs, LEGACY_KEY_ACCOUNT_ID, LUCID_INACTIVE_CAUSE,
    OauthRowLite, StoredAccount, SwitchOffer, SwitchTarget, derive_accounts, identity_label,
    oauth_account_id, one_active_keep, switch_offer, valid_account_name,
};

fn key_work() -> StoredAccount {
    StoredAccount {
        id: "key:w".into(),
        name: "Work key".into(),
        kind: AccountKind::Key,
        key: Some("sk-work-1234".into()),
        identity_key: None,
        created_at: 1.0,
    }
}

#[test]
fn debug_text_of_a_stored_account_gives_the_length_of_its_key() {
    let shown = format!("{:?}", key_work());
    assert!(!shown.contains("1234"), "{shown}");
    assert!(shown.contains("key_len: Some(12)"), "{shown}");
}

fn key_pers() -> StoredAccount {
    StoredAccount {
        id: "key:p".into(),
        name: "Personal".into(),
        kind: AccountKind::Key,
        key: Some("sk-pers-9999".into()),
        identity_key: None,
        created_at: 2.0,
    }
}

fn row(identity: Option<&str>, cause: Option<&str>) -> OauthRowLite {
    OauthRowLite {
        identity_key: identity.map(Into::into),
        disabled_cause: cause.map(Into::into),
    }
}

fn args(
    oauth_rows: Vec<OauthRowLite>,
    stored: Vec<StoredAccount>,
    legacy_key: Option<&str>,
    active_id: Option<&str>,
) -> DeriveArgs {
    DeriveArgs {
        oauth_rows,
        stored,
        legacy_key: legacy_key.map(Into::into),
        active_id: active_id.map(Into::into),
    }
}

fn find<'a>(v: &'a [AccountView], id: &str) -> &'a AccountView {
    v.iter().find(|x| x.id == id).expect("account present")
}

fn active(identity: Option<&str>, updated_at: i32) -> ActiveRow {
    ActiveRow {
        identity_key: identity.map(Into::into),
        updated_at: f64::from(updated_at),
    }
}

#[test]
fn ts_account_policy_one_account_per_oauth_identity_an_active_row_beats_a_parked_sibling_of_the_same_identity()
 {
    let v = derive_accounts(&args(
        vec![
            row(Some("email:a@work.com"), Some(LUCID_INACTIVE_CAUSE)),
            row(Some("email:a@work.com"), None),
            row(Some("email:b@home.com"), Some(LUCID_INACTIVE_CAUSE)),
        ],
        vec![],
        None,
        None,
    ));
    assert_eq!(v.len(), 2);
    let a = find(&v, &oauth_account_id(Some("email:a@work.com")));
    assert_eq!(a.parked, Some(false));
    assert!(a.active);
    assert_eq!(
        find(&v, &oauth_account_id(Some("email:b@home.com"))).parked,
        Some(true)
    );
}

#[test]
fn ts_account_policy_stored_oauth_record_contributes_only_a_rename_identities_default_to_a_humanized_label()
 {
    let v = derive_accounts(&args(
        vec![row(Some("email:a@work.com"), None)],
        vec![StoredAccount {
            id: oauth_account_id(Some("email:a@work.com")),
            name: "Company sub".into(),
            kind: AccountKind::Oauth,
            key: None,
            identity_key: Some("email:a@work.com".into()),
            created_at: 1.0,
        }],
        None,
        None,
    ));
    assert_eq!(v[0].name, "Company sub");
    assert_eq!(identity_label(Some("email:a@work.com")), "a@work.com");
    assert_eq!(identity_label(None), "signed-in account");
}

#[test]
fn ts_account_policy_legacy_env_key_appears_as_its_own_account_only_until_a_stored_account_holds_the_same_value()
 {
    let with_legacy = derive_accounts(&args(vec![], vec![key_work()], Some("sk-other-5555"), None));
    assert!(with_legacy.iter().any(|v| v.id == LEGACY_KEY_ACCOUNT_ID));
    let migrated = derive_accounts(&args(vec![], vec![key_work()], Some("sk-work-1234"), None));
    assert!(!migrated.iter().any(|v| v.id == LEGACY_KEY_ACCOUNT_ID));
    assert!(find(&migrated, "key:w").active);
}

#[test]
fn ts_account_policy_persisted_activeid_wins_a_stale_activeid_falls_back_to_omp_precedence_unparked_oauth_first()
 {
    let rows = || vec![row(Some("email:a@work.com"), None)];
    let picked = derive_accounts(&args(
        rows(),
        vec![key_work(), key_pers()],
        Some("sk-pers-9999"),
        Some("key:p"),
    ));
    assert_eq!(picked.iter().find(|v| v.active).unwrap().id, "key:p");
    let stale = derive_accounts(&args(rows(), vec![key_work()], None, Some("key:gone")));
    assert_eq!(
        stale.iter().find(|v| v.active).unwrap().kind,
        AccountKind::Oauth
    );
}

#[test]
fn ts_account_policy_keys_are_last4_masked_never_the_value() {
    let v = derive_accounts(&args(vec![], vec![key_work()], None, None));
    assert_eq!(v[0].key_last4.as_deref(), Some("1234"));
    // TS: JSON.stringify(v) must not contain the secret; Debug is the Rust equivalent dump.
    assert!(!format!("{v:?}").contains("sk-work-1234"));
}

#[test]
fn ts_account_policy_validaccountname_trims_collapses_whitespace_and_refuses_markup_or_novels() {
    assert_eq!(
        valid_account_name("  Work   sub ").as_deref(),
        Some("Work sub")
    );
    assert_eq!(valid_account_name("a<b>"), None);
    assert_eq!(valid_account_name(""), None);
    assert_eq!(valid_account_name(&"x".repeat(49)), None);
}

// The three "vault appliers (P-ACCT.1)" TS tests exercise desktop/auth_vault.ts (sqlite), which is not
// part of this port. They are mapped here as ignored tests so the count matches; see notes_account_policy.md.
#[test]
#[ignore = "exercises desktop/auth_vault.ts (sqlite appliers), not ported"]
fn ts_account_policy_activate_parks_the_others_unparks_the_target_and_never_touches_omp_disabled_rows_or_other_providers()
 {
}

#[test]
#[ignore = "exercises desktop/auth_vault.ts (sqlite appliers), not ported"]
fn ts_account_policy_parkalloauth_silences_every_active_row_so_an_env_key_wins_omp_s_precedence_disconnect_removes_one_identity()
 {
}

#[test]
#[ignore = "exercises desktop/auth_vault.ts (sqlite appliers), not ported"]
fn ts_account_policy_missing_vault_fails_closed_empty_lists_zero_change_results_never_a_throw() {}

fn two() -> Vec<AccountView> {
    derive_accounts(&args(
        vec![
            row(Some("email:a@work.com"), None),
            row(Some("email:b@home.com"), Some(LUCID_INACTIVE_CAUSE)),
        ],
        vec![key_work()],
        None,
        None,
    ))
}

#[test]
fn ts_account_policy_offers_the_other_subscription_account_before_a_key_account_and_names_the_one_that_hit_the_limit()
 {
    assert_eq!(
        switch_offer("anthropic", &two()),
        Some(SwitchOffer {
            provider_id: "anthropic".into(),
            from: Some("a@work.com".into()),
            to: SwitchTarget {
                id: oauth_account_id(Some("email:b@home.com")),
                name: "b@home.com".into(),
                kind: AccountKind::Oauth,
            },
        })
    );
}

#[test]
fn ts_account_policy_falls_back_to_a_key_account_metered_when_no_other_subscription_account_exists()
{
    let one = derive_accounts(&args(
        vec![row(Some("email:a@work.com"), None)],
        vec![key_work()],
        None,
        None,
    ));
    assert_eq!(
        switch_offer("anthropic", &one).map(|o| o.to),
        Some(SwitchTarget {
            id: "key:w".into(),
            name: "Work key".into(),
            kind: AccountKind::Key
        })
    );
}

#[test]
fn ts_account_policy_offers_nothing_when_the_provider_holds_only_the_account_that_hit_the_limit() {
    let one = derive_accounts(&args(
        vec![row(Some("email:a@work.com"), None)],
        vec![],
        None,
        None,
    ));
    assert_eq!(switch_offer("anthropic", &one), None);
    assert_eq!(switch_offer("anthropic", &[]), None);
}

#[test]
fn ts_account_policy_the_account_on_record_as_active_wins_even_when_it_is_the_older_login() {
    let (a, b) = (
        active(Some("email:a@work.com"), 100),
        active(Some("email:b@home.com"), 200),
    );
    let id = oauth_account_id(Some("email:a@work.com"));
    assert_eq!(
        keep(&[a, b], Some(id.as_str())),
        Some(Some("email:a@work.com".to_string()))
    );
}

#[test]
fn ts_account_policy_no_account_on_record_a_key_account_on_record_or_one_that_is_gone_the_newest_login_wins()
 {
    let a = || active(Some("email:a@work.com"), 100);
    let b = || active(Some("email:b@home.com"), 200);
    let want = Some(Some("email:b@home.com".to_string()));
    assert_eq!(keep(&[a(), b()], None), want);
    assert_eq!(keep(&[a(), b()], Some("key:w")), want);
    let gone = oauth_account_id(Some("email:gone@x.com"));
    assert_eq!(keep(&[b(), a()], Some(gone.as_str())), want);
}

#[test]
fn ts_account_policy_the_legacy_no_identity_row_is_an_identity_of_its_own() {
    let id = oauth_account_id(None);
    assert_eq!(
        keep(
            &[active(None, 50), active(Some("email:a@work.com"), 100)],
            Some(id.as_str())
        ),
        Some(None)
    );
}

#[test]
fn ts_account_policy_one_active_identity_even_over_several_rows_or_none_needs_nothing() {
    let a = || active(Some("email:a@work.com"), 100);
    assert_eq!(
        keep(&[a(), active(Some("email:a@work.com"), 300)], None),
        None
    );
    assert_eq!(keep(&[a()], None), None);
    assert_eq!(keep(&[], None), None);
}

// TS returns `{ identityKey } | null`; Rust returns Option<KeepIdentity>. Flatten for assertions.
#[expect(
    clippy::option_option,
    reason = "outer None is TS null, inner None is a null identityKey; tests assert both"
)]
fn keep(active: &[ActiveRow], active_id: Option<&str>) -> Option<Option<String>> {
    one_active_keep(active, active_id).map(|k| k.identity_key)
}
