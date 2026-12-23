// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/auth_vault.test.ts` over an in-memory `AuthStore` (the TS tests use a real SQLite file),
//! plus the port's own edge cases (`char_*`). Fake tokens only.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use lucid_vault::auth_vault::*;

const INACTIVE: &str = "lucid:inactive-account";
const P: &str = "openai-codex";
const A: &str = "email:a@example.com";
const B: &str = "email:b@example.com";
const C: &str = "email:c@example.com";

/// How the stand-in vault file behaves.
#[derive(Clone, Copy, Default, PartialEq)]
enum File {
    #[default]
    Present,
    Missing,
    NotADatabase,
}

#[derive(Default)]
struct MemStore {
    file: File,
    rows: RefCell<Vec<AuthRow>>,
    /// Write locks taken.
    writes: Cell<u32>,
}

impl MemStore {
    fn with(file: File) -> MemStore {
        MemStore {
            file,
            ..MemStore::default()
        }
    }
    fn open(&self) -> Result<(), StoreError> {
        match self.file {
            File::Present => Ok(()),
            File::Missing => Err(StoreError::NotFound),
            File::NotADatabase => Err(StoreError::Failed("file is not a database".into())),
        }
    }
    fn insert(
        &self,
        provider: &str,
        kind: &str,
        data: &str,
        cause: Option<&str>,
        identity: Option<&str>,
        updated_at: f64,
    ) {
        let mut rows = self.rows.borrow_mut();
        let id = i64::try_from(rows.len()).expect("small") + 1;
        rows.push(AuthRow {
            id,
            provider: provider.into(),
            credential_type: kind.into(),
            identity_key: identity.map(str::to_owned),
            disabled_cause: cause.map(str::to_owned),
            updated_at,
            data: Some(data.into()),
        });
    }
    /// What omp's `auth-broker login` does: an oauth row for one identity.
    fn login(&self, data: &str, updated_at: f64, cause: Option<&str>, identity: &str) {
        self.insert(P, "oauth", data, cause, Some(identity), updated_at);
    }
    fn edit(&self, identity: &str, f: impl Fn(&mut AuthRow)) {
        self.rows
            .borrow_mut()
            .iter_mut()
            .filter(|r| r.identity_key.as_deref() == Some(identity))
            .for_each(f);
    }
    fn rewrite(&self, identity: &str, data: &str, updated_at: f64) {
        self.edit(identity, |r| {
            r.data = Some(data.into());
            r.updated_at = updated_at;
        });
    }
    fn row(&self, provider: &str) -> Option<AuthRow> {
        self.rows
            .borrow()
            .iter()
            .find(|r| r.provider == provider)
            .cloned()
    }
    fn count(&self, kind: &str) -> usize {
        self.rows
            .borrow()
            .iter()
            .filter(|r| r.credential_type == kind)
            .count()
    }
    fn causes(&self) -> BTreeMap<String, Option<String>> {
        self.rows
            .borrow()
            .iter()
            .filter(|r| r.credential_type == "oauth")
            .map(|r| {
                let who = r.identity_key.clone().unwrap_or_else(|| "(none)".into());
                (who, r.disabled_cause.clone())
            })
            .collect()
    }
    fn blobs(&self) -> Vec<String> {
        self.rows
            .borrow()
            .iter()
            .filter_map(|r| r.data.clone())
            .collect()
    }
}

impl AuthStore for MemStore {
    fn rows(&self) -> Result<Vec<AuthRow>, StoreError> {
        self.open()?;
        Ok(self.rows.borrow().clone())
    }
    fn update(&self, plan: &mut dyn FnMut(&[AuthRow]) -> Vec<RowChange>) -> Result<(), StoreError> {
        self.open()?;
        self.writes.set(self.writes.get() + 1);
        let changes = plan(&self.rows.borrow().clone());
        let mut rows = self.rows.borrow_mut();
        for change in changes {
            match change {
                RowChange::SetDisabledCause { id, cause } => {
                    rows.iter_mut()
                        .filter(|r| r.id == id)
                        .for_each(|r| r.disabled_cause.clone_from(&cause));
                }
                RowChange::Delete { id } => rows.retain(|r| r.id != id),
            }
        }
        Ok(())
    }
}

fn causes(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
        .collect()
}

const OPERATOR: &str = "email:operator@example.com";
const BLOB: &str = r#"{"access":"TOKEN-DO-NOT-TOUCH","refresh":"RT"}"#;

fn seed(cause: Option<&str>) -> MemStore {
    let s = MemStore::default();
    s.insert(P, "oauth", BLOB, cause, Some(OPERATOR), 1.0);
    s
}

#[test]
fn ts_auth_vault_clear_disabled_clears_a_stale_cause_and_leaves_the_token_blob_untouched() {
    let s = seed(Some("logged out by user"));
    let r = clear_disabled_credential(P, &s);
    assert_eq!(r.cleared, 1);
    assert_eq!(r.identity.as_deref(), Some(OPERATOR));
    let row = s.row(P).expect("row");
    assert_eq!(row.disabled_cause, None);
    assert_eq!(row.data.as_deref(), Some(BLOB));
}

#[test]
fn ts_auth_vault_clear_disabled_no_op_when_the_credential_is_already_active() {
    let r = clear_disabled_credential(P, &seed(None));
    assert_eq!(
        (r.cleared, r.reason.as_deref()),
        (0, Some("already active"))
    );
}

#[test]
fn ts_auth_vault_clear_disabled_no_op_for_a_provider_with_no_row() {
    let s = seed(Some("logged out by user"));
    assert_eq!(clear_disabled_credential("anthropic", &s).cleared, 0);
    assert_eq!(
        s.row(P).expect("row").disabled_cause.as_deref(),
        Some("logged out by user")
    );
}

#[test]
fn ts_auth_vault_clear_disabled_missing_vault_and_empty_provider_fail_closed() {
    let missing = MemStore::with(File::Missing);
    assert_eq!(clear_disabled_credential(P, &missing).cleared, 0);
    assert_eq!(clear_disabled_credential("", &seed(Some("x"))).cleared, 0);
}

/// Two logins, an orphan broker id with no Settings card, and an API key an OAuth sign-out must keep.
fn seed_mixed() -> MemStore {
    let s = MemStore::default();
    s.insert(
        "anthropic",
        "oauth",
        r#"{"access":"A"}"#,
        None,
        Some("email:a@x.com"),
        1.0,
    );
    s.insert(
        P,
        "oauth",
        r#"{"access":"O"}"#,
        None,
        Some("email:o@x.com"),
        1.0,
    );
    s.insert(
        "google-antigravity",
        "oauth",
        r#"{"access":"G"}"#,
        None,
        Some("sub:orphan"),
        1.0,
    );
    s.insert(
        "openrouter",
        "api",
        r#"{"key":"KEEP-ME"}"#,
        None,
        Some("key"),
        1.0,
    );
    s
}

fn keeps_the_api_key(s: &MemStore) -> bool {
    s.row("openrouter")
        .and_then(|r| r.data)
        .is_some_and(|d| d.contains("KEEP-ME"))
}

#[test]
fn ts_auth_vault_disconnect_deletes_the_oauth_row_for_a_provider() {
    let s = seed_mixed();
    assert_eq!(disconnect_credential("anthropic", &s).removed, 1);
    assert_eq!(s.row("anthropic"), None);
    assert!(s.row(P).is_some());
    assert_eq!(s.count("api"), 1);
}

#[test]
fn ts_auth_vault_disconnect_never_deletes_an_api_key_row() {
    let s = seed_mixed();
    assert_eq!(disconnect_credential("openrouter", &s).removed, 0);
    assert!(keeps_the_api_key(&s));
}

#[test]
fn ts_auth_vault_disconnect_missing_provider_or_vault_fail_closed() {
    assert_eq!(disconnect_credential("", &seed_mixed()).removed, 0);
    assert_eq!(
        disconnect_credential("anthropic", &MemStore::with(File::Missing)).removed,
        0
    );
}

#[test]
fn ts_auth_vault_clear_all_removes_every_oauth_login_but_keeps_api_keys() {
    let s = seed_mixed();
    assert_eq!(clear_all_oauth_credentials(&s).removed, 3);
    assert_eq!((s.count("oauth"), s.count("api")), (0, 1));
    assert!(keeps_the_api_key(&s));
}

#[test]
fn ts_auth_vault_clear_all_missing_vault_fails_closed() {
    assert_eq!(
        clear_all_oauth_credentials(&MemStore::with(File::Missing)).removed,
        0
    );
}

#[test]
fn ts_auth_vault_snapshot_an_absent_vault_file_is_an_empty_snapshot() {
    assert_eq!(
        credential_snapshot(P, &MemStore::with(File::Missing)).len(),
        0
    );
}

#[test]
fn ts_auth_vault_snapshot_an_unreadable_vault_is_an_empty_snapshot() {
    assert_eq!(
        credential_snapshot(P, &MemStore::with(File::NotADatabase)).len(),
        0
    );
}

#[test]
fn ts_auth_vault_snapshot_an_api_key_row_is_not_reported_as_an_oauth_login() {
    let s = MemStore::default();
    s.insert(P, "api_key", "sk-fake", None, None, 1.0);
    assert_eq!(credential_snapshot(P, &s).len(), 0);
}

#[test]
fn ts_auth_vault_snapshot_lists_every_oauth_identity_disabled_ones_included() {
    let s = MemStore::default();
    s.login("tok-a", 1.0, None, A);
    s.login("tok-b", 2.0, Some(INACTIVE), B);
    let who: Vec<Option<String>> = credential_snapshot(P, &s)
        .into_iter()
        .map(|r| r.identity_key)
        .collect();
    assert_eq!(who, [Some(A.to_owned()), Some(B.to_owned())]);
}

#[test]
fn ts_auth_vault_snapshot_never_carries_the_token_blob_only_a_hash() {
    let s = MemStore::default();
    s.login("super-secret-refresh-token", 1.0, None, A);
    let shown = format!("{:?}", credential_snapshot(P, &s));
    assert!(!shown.contains("super-secret-refresh-token"), "{shown}");
}

/// The snapshot before `change`, and the landed identity after it.
fn landed_after(s: &MemStore, exit: BrokerExit, change: impl FnOnce(&MemStore)) -> Option<String> {
    let before = credential_snapshot(P, s);
    change(s);
    landed_identity(&before, &credential_snapshot(P, s), exit)
        .map(|l| l.identity_key.expect("an identity"))
}

fn one_login(cause: Option<&str>) -> MemStore {
    let s = MemStore::default();
    s.login("tok-1", 1_700_000_000.0, cause, A);
    s
}

#[test]
fn ts_auth_vault_landed_a_first_ever_login_is_detected_with_its_identity() {
    let got = landed_after(&MemStore::default(), BrokerExit::Clean, |s| {
        s.login("tok-1", 1.0, None, A);
    });
    assert_eq!(got.as_deref(), Some(A));
}

#[test]
fn ts_auth_vault_landed_a_second_accounts_login_names_the_new_identity() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.login("tok-b", 1_700_000_005.0, None, B);
    });
    assert_eq!(got.as_deref(), Some(B));
}

#[test]
fn ts_auth_vault_landed_a_new_row_wins_over_a_concurrent_token_refresh() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.login("tok-b", 1_700_000_005.0, None, B);
        s.rewrite(A, "tok-a-refreshed", 1_700_000_009.0);
    });
    assert_eq!(got.as_deref(), Some(B));
}

#[test]
fn ts_auth_vault_landed_a_re_login_that_rewrites_the_blob_in_the_same_tick_is_detected() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.rewrite(A, "tok-2-fresh", 1_700_000_000.0);
    });
    assert_eq!(got.as_deref(), Some(A));
}

#[test]
fn ts_auth_vault_landed_a_bumped_updated_at_alone_is_detected() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.rewrite(A, "tok-1", 1_700_000_099.0);
    });
    assert_eq!(got.as_deref(), Some(A));
}

#[test]
fn ts_auth_vault_landed_a_failed_login_that_changed_nothing_lands_nothing_logged_out_or_not() {
    let s = one_login(Some("logged out by user"));
    assert_eq!(landed_after(&s, BrokerExit::Clean, |_| {}), None);
}

#[test]
fn ts_auth_vault_landed_no_row_or_an_unreadable_vault_after_it_lands_nothing() {
    assert_eq!(
        landed_after(&MemStore::default(), BrokerExit::Clean, |_| {}),
        None
    );
    let before = credential_snapshot(P, &one_login(None));
    assert_eq!(
        landed_identity(&before, &Vec::new(), BrokerExit::Clean),
        None
    );
}

fn signed_in_and_parked(parked_cause: &str) -> MemStore {
    let s = MemStore::default();
    s.login("tok-a", 1_700_000_000.0, None, A);
    s.login("tok-b", 1_700_000_001.0, Some(parked_cause), B);
    s
}

#[test]
fn ts_auth_vault_landed_an_abandoned_add_during_a_token_refresh_lands_nothing() {
    let got = landed_after(&signed_in_and_parked(INACTIVE), BrokerExit::Failed, |s| {
        s.rewrite(A, "tok-a-refreshed", 1_700_000_050.0);
    });
    assert_eq!(got, None);
}

#[test]
fn ts_auth_vault_landed_a_re_login_to_the_signed_in_account_counts_when_the_broker_exited_0() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.rewrite(A, "tok-a-fresh", 1_700_000_050.0);
    });
    assert_eq!(got.as_deref(), Some(A));
}

#[test]
fn ts_auth_vault_landed_a_rewritten_parked_or_logged_out_row_lands_even_on_a_non_zero_exit() {
    let s = signed_in_and_parked("logged out by user");
    let got = landed_after(&s, BrokerExit::Failed, |s| {
        s.rewrite(B, "tok-b-fresh", 1_700_000_050.0);
    });
    assert_eq!(got.as_deref(), Some(B));
}

#[test]
fn ts_auth_vault_landed_a_new_row_lands_on_a_non_zero_exit_too() {
    let got = landed_after(&one_login(None), BrokerExit::Failed, |s| {
        s.login("tok-b", 1_700_000_005.0, None, B);
    });
    assert_eq!(got.as_deref(), Some(B));
}

#[test]
fn ts_auth_vault_landed_an_older_updated_at_with_an_identical_blob_lands_nothing() {
    let got = landed_after(&one_login(None), BrokerExit::Clean, |s| {
        s.rewrite(A, "tok-1", 1_699_999_000.0);
    });
    assert_eq!(got, None);
}

fn two_logins(cause_a: Option<&str>, cause_b: Option<&str>) -> MemStore {
    let s = MemStore::default();
    s.login("TOKEN-A", 1_700_000_000.0, cause_a, A);
    s.login("TOKEN-B", 1_700_000_005.0, cause_b, B);
    s
}

#[test]
fn ts_auth_vault_activate_landed_the_new_account_is_the_one_active_row_and_the_old_one_is_parked() {
    let s = two_logins(None, None);
    let r = activate_landed_identity(P, Some(B), &s);
    assert_eq!((r.parked, r.unparked, r.reason), (1, 0, None));
    assert_eq!(s.causes(), causes(&[(A, Some(INACTIVE)), (B, None)]));
}

#[test]
fn ts_auth_vault_activate_landed_a_stale_logout_flag_is_cleared_and_a_parked_third_stays_parked() {
    let s = two_logins(None, Some("logged out by user"));
    s.login("tok-c", 1_700_000_006.0, Some(INACTIVE), C);
    activate_landed_identity(P, Some(B), &s);
    assert_eq!(
        s.causes(),
        causes(&[(A, Some(INACTIVE)), (B, None), (C, Some(INACTIVE))])
    );
}

#[test]
fn ts_auth_vault_activate_landed_another_identity_omp_disabled_is_never_touched() {
    let s = two_logins(Some("logged out by user"), None);
    activate_landed_identity(P, Some(B), &s);
    assert_eq!(s.causes()[A].as_deref(), Some("logged out by user"));
}

#[test]
fn ts_auth_vault_activate_landed_token_blobs_are_never_touched_and_a_missing_vault_fails_closed() {
    let s = two_logins(None, None);
    activate_landed_identity(P, Some(B), &s);
    assert_eq!(s.blobs(), ["TOKEN-A", "TOKEN-B"]);
    let r = activate_landed_identity(P, Some(B), &MemStore::with(File::Missing));
    assert_eq!((r.parked, r.unparked), (0, 0));
}

fn on_record(provider: &str, id: &str) -> impl Fn(&str) -> Option<String> {
    let (provider, id) = (provider.to_owned(), format!("oauth:{id}"));
    move |p: &str| (p == provider).then(|| id.clone())
}

#[test]
fn ts_auth_vault_enforce_keeps_the_account_on_record_and_parks_the_other_token_intact() {
    let s = two_logins(None, None);
    let r = enforce_one_active_oauth(&on_record(P, A), &s);
    assert_eq!(
        r,
        [Enforced {
            provider: P.into(),
            kept: Some(A.into()),
            parked: 1
        }]
    );
    assert_eq!(s.causes(), causes(&[(A, None), (B, Some(INACTIVE))]));
    assert_eq!(s.blobs(), ["TOKEN-A", "TOKEN-B"]);
}

#[test]
fn ts_auth_vault_enforce_with_no_account_on_record_the_newest_login_stays_active() {
    let s = two_logins(None, None);
    enforce_one_active_oauth(&on_record(P, "email:removed@example.com"), &s);
    assert_eq!(s.causes(), causes(&[(A, Some(INACTIVE)), (B, None)]));
}

#[test]
fn ts_auth_vault_enforce_one_active_parked_and_omp_disabled_rows_are_left_as_they_are() {
    let s = two_logins(None, Some(INACTIVE));
    s.login("tok-c", 1_700_000_006.0, Some("logged out by user"), C);
    assert_eq!(enforce_one_active_oauth(&on_record(P, B), &s), []);
    assert_eq!(
        s.causes(),
        causes(&[
            (A, None),
            (B, Some(INACTIVE)),
            (C, Some("logged out by user"))
        ])
    );
    assert_eq!(
        s.writes.get(),
        0,
        "the common case never takes the write lock"
    );
}

#[test]
fn ts_auth_vault_enforce_each_provider_is_judged_on_its_own_and_a_missing_vault_is_a_no_op() {
    let s = one_login(None);
    s.insert(
        "anthropic",
        "oauth",
        "tok-x",
        None,
        Some("email:x@example.com"),
        1.0,
    );
    let none = |_: &str| None;
    assert_eq!(enforce_one_active_oauth(&none, &s), []);
    assert!(s.causes().values().all(Option::is_none));
    assert_eq!(
        enforce_one_active_oauth(&none, &MemStore::with(File::Missing)),
        []
    );
}

// The TS functions below have no TS tests of their own.

#[test]
fn char_auth_vault_list_oauth_rows_gives_active_and_lucid_parked_rows_only() {
    let s = two_logins(None, Some(INACTIVE));
    s.login("tok-c", 1.0, Some("logged out by user"), C);
    s.insert(P, "api_key", "sk-fake", None, None, 1.0);
    let rows = list_oauth_rows(P, &s);
    let got: Vec<(Option<&str>, Option<&str>)> = rows
        .iter()
        .map(|r| (r.identity_key.as_deref(), r.disabled_cause.as_deref()))
        .collect();
    assert_eq!(got, [(Some(A), None), (Some(B), Some(INACTIVE))]);
    assert_eq!(list_oauth_rows("", &s).len(), 0);
    assert_eq!(
        list_oauth_rows(P, &MemStore::with(File::NotADatabase)).len(),
        0
    );
}

#[test]
fn char_auth_vault_activate_oauth_identity_unparks_only_lucids_cause_and_parks_the_rest() {
    let s = two_logins(None, Some(INACTIVE));
    let r = activate_oauth_identity(P, Some(B), &s);
    assert_eq!((r.parked, r.unparked), (1, 1));
    assert_eq!(s.causes(), causes(&[(A, Some(INACTIVE)), (B, None)]));
    // A row omp disabled is not resurrected, unlike `activate_landed_identity`.
    let s = two_logins(None, Some("logged out by user"));
    assert_eq!(activate_oauth_identity(P, Some(B), &s).unparked, 0);
    assert_eq!(s.causes()[B].as_deref(), Some("logged out by user"));
}

#[test]
fn char_auth_vault_the_row_without_an_identity_is_targeted_by_none() {
    let s = two_logins(None, None);
    s.insert(P, "oauth", "tok-n", Some(INACTIVE), None, 1.0);
    let r = activate_oauth_identity(P, None, &s);
    assert_eq!((r.parked, r.unparked), (2, 1));
    let r = activate_oauth_identity(P, Some(A), &s);
    assert_eq!((r.parked, r.unparked), (1, 1));
    assert_eq!(disconnect_oauth_identity(P, None, &s).removed, 1);
    assert_eq!(disconnect_oauth_identity(P, Some(A), &s).removed, 1);
    assert_eq!(s.blobs(), ["TOKEN-B"]);
}

#[test]
fn char_auth_vault_park_all_oauth_parks_every_active_oauth_row_of_one_provider() {
    let s = two_logins(None, Some("logged out by user"));
    s.insert("anthropic", "oauth", "tok-x", None, Some(C), 1.0);
    let r = park_all_oauth(P, &s);
    assert_eq!((r.parked, r.unparked), (1, 0));
    assert_eq!(
        s.causes(),
        causes(&[
            (A, Some(INACTIVE)),
            (B, Some("logged out by user")),
            (C, None)
        ])
    );
}

#[test]
fn char_auth_vault_every_write_reports_why_it_did_nothing() {
    let missing = MemStore::with(File::Missing);
    let broken = MemStore::with(File::NotADatabase);
    for (store, reason) in [
        (&missing, "vault not found"),
        (&broken, "file is not a database"),
    ] {
        let reasons = [
            clear_disabled_credential(P, store).reason,
            disconnect_credential(P, store).reason,
            clear_all_oauth_credentials(store).reason,
            disconnect_oauth_identity(P, None, store).reason,
            activate_oauth_identity(P, None, store).reason,
            activate_landed_identity(P, None, store).reason,
            park_all_oauth(P, store).reason,
        ];
        assert!(
            reasons.iter().all(|r| r.as_deref() == Some(reason)),
            "{reasons:?}"
        );
    }
    let s = MemStore::default();
    for reason in [
        clear_disabled_credential("", &s).reason,
        disconnect_credential("", &s).reason,
        disconnect_oauth_identity("", None, &s).reason,
        activate_oauth_identity("", None, &s).reason,
        activate_landed_identity("", None, &s).reason,
        park_all_oauth("", &s).reason,
    ] {
        assert_eq!(reason.as_deref(), Some("no provider"));
    }
    assert_eq!(s.writes.get(), 0);
}

#[test]
fn char_auth_vault_clear_disabled_judges_the_first_row_of_the_provider_as_ts_does() {
    let s = two_logins(None, Some("logged out by user"));
    assert_eq!(
        clear_disabled_credential(P, &s).reason.as_deref(),
        Some("already active")
    );
    let s = two_logins(Some(""), Some("x"));
    assert_eq!(clear_disabled_credential(P, &s).cleared, 0);
    let s = two_logins(Some("x"), Some(""));
    assert_eq!(clear_disabled_credential(P, &s).cleared, 2);
}

#[test]
fn char_auth_vault_debug_never_prints_a_token_blob() {
    let s = one_login(None);
    s.rewrite(A, "sk-fake-PRINTME", 1.0);
    let shown = format!("{:?}", s.row(P).expect("row"));
    assert!(!shown.contains("PRINTME"), "{shown}");
    let print = format!("{:?}", credential_snapshot(P, &s));
    assert!(!print.contains("data_hash"), "{print}");
}

#[test]
fn char_auth_vault_path_is_the_default_profile_unless_one_is_given() {
    let home = Path::new("/home/u");
    assert_eq!(
        vault_path(None, home),
        Path::new("/home/u/.omp/agent/agent.db")
    );
    assert_eq!(
        vault_path(Some(Path::new("/x.db")), home),
        Path::new("/x.db")
    );
}
