// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/auth_vault.test.ts` over real temporary SQLite files, plus the port's own edge cases
//! (`char_*`). Fake tokens only.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use lucid_vault::auth_vault::sqlite::SqliteAuthStore;
use lucid_vault::auth_vault::*;
use rusqlite::{Connection, params};

const INACTIVE: &str = "lucid:inactive-account";
const P: &str = "openai-codex";
const A: &str = "email:a@example.com";
const B: &str = "email:b@example.com";
const C: &str = "email:c@example.com";

/// omp's table and indexes, as its auth storage creates them.
const SCHEMA: &str = "
    create table auth_credentials (
        id integer primary key autoincrement,
        provider text not null,
        credential_type text not null,
        data text not null,
        salt text default null,
        disabled_cause text default null,
        identity_key text default null,
        created_at integer not null default 0,
        updated_at integer not null default 0
    );
    create index idx_auth_provider on auth_credentials(provider);
    create index idx_auth_provider_identity on auth_credentials(provider, identity_key)
        where identity_key is not null;
    create table auth_change_revision (id integer primary key check (id = 1), revision integer not null);
    insert into auth_change_revision (id, revision) values (1, 0);
    create trigger auth_change_revision_auth_credentials_insert after insert on auth_credentials
    begin update auth_change_revision set revision = revision + 1 where id = 1; end;
    create trigger auth_change_revision_auth_credentials_update after update on auth_credentials
    begin update auth_change_revision set revision = revision + 1 where id = 1; end;
    create trigger auth_change_revision_auth_credentials_delete after delete on auth_credentials
    begin update auth_change_revision set revision = revision + 1 where id = 1; end;
";

/// What is at the vault's path.
#[derive(Clone, Copy, Default, PartialEq)]
enum File {
    #[default]
    Present,
    Missing,
    NotADatabase,
    /// The schema the TS tests seed: no `updated_at` column.
    NoUpdatedAt,
    /// omp 13's columns: `disabled` where later versions have `disabled_cause`.
    BeforeDisabledCause,
}

/// A folder of this test's own, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-auth-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
    fn entries(&self) -> usize {
        fs::read_dir(&self.0).expect("readable").count()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One stored row.
struct Stored {
    disabled_cause: Option<String>,
    data: String,
}

/// A vault file, the adapter over it, and the writes it was asked for.
struct Vault {
    file: File,
    dir: Scratch,
    store: SqliteAuthStore,
    writes: Cell<u32>,
}

impl Default for Vault {
    fn default() -> Self {
        Vault::with(File::Present)
    }
}

impl Vault {
    fn with(file: File) -> Vault {
        let dir = Scratch::new();
        let path = dir.0.join("agent.db");
        let vault = Vault {
            file,
            dir,
            store: SqliteAuthStore::new(&path),
            writes: Cell::new(0),
        };
        match file {
            File::Missing => {}
            File::NotADatabase => fs::write(&path, "not a database ".repeat(20)).expect("garbage"),
            File::Present | File::NoUpdatedAt | File::BeforeDisabledCause => {
                let db = Connection::open(&path).expect("create");
                db.execute_batch(SCHEMA).expect("schema");
                if file == File::NoUpdatedAt {
                    db.execute_batch("alter table auth_credentials drop column updated_at")
                        .expect("older schema");
                }
                if file == File::BeforeDisabledCause {
                    db.execute_batch(
                        "alter table auth_credentials rename column disabled_cause to disabled",
                    )
                    .expect("oldest schema");
                }
            }
        }
        vault
    }
    fn path(&self) -> PathBuf {
        self.dir.0.join("agent.db")
    }
    /// Another program's connection to the same file.
    fn db(&self) -> Connection {
        Connection::open(self.path()).expect("open")
    }
    fn cause_column(&self) -> &'static str {
        if self.file == File::BeforeDisabledCause {
            "disabled"
        } else {
            "disabled_cause"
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
        let db = self.db();
        db.execute(
            "insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key)
             values (?1, ?2, ?3, ?4, ?5)"
                .replace("disabled_cause", self.cause_column())
                .as_str(),
            params![provider, kind, data, cause, identity],
        )
        .expect("insert");
        if self.file != File::NoUpdatedAt {
            db.execute(
                "update auth_credentials set updated_at = ?1 where id = ?2",
                params![updated_at, db.last_insert_rowid()],
            )
            .expect("date");
        }
    }
    /// What omp's `auth-broker login` does: an oauth row for one identity.
    fn login(&self, data: &str, updated_at: f64, cause: Option<&str>, identity: &str) {
        self.insert(P, "oauth", data, cause, Some(identity), updated_at);
    }
    fn rewrite(&self, identity: &str, data: &str, updated_at: f64) {
        self.db()
            .execute(
                "update auth_credentials set data = ?1, updated_at = ?2 where identity_key = ?3",
                params![data, updated_at, identity],
            )
            .expect("rewrite");
    }
    fn select<T>(
        &self,
        sql: &str,
        row: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let db = self.db();
        let mut statement = db.prepare(sql).expect("prepare");
        let rows = statement.query_map([], row).expect("query");
        rows.map(|r| r.expect("row")).collect()
    }
    fn row(&self, provider: &str) -> Option<Stored> {
        self.select(
            "select provider, disabled_cause, data from auth_credentials order by id",
            |r| {
                let stored = Stored {
                    disabled_cause: r.get(1)?,
                    data: r.get(2)?,
                };
                Ok((r.get::<_, String>(0)?, stored))
            },
        )
        .into_iter()
        .find_map(|(p, stored)| (p == provider).then_some(stored))
    }
    fn count(&self, kind: &str) -> usize {
        self.select("select credential_type from auth_credentials", |r| {
            r.get::<_, String>(0)
        })
        .iter()
        .filter(|k| *k == kind)
        .count()
    }
    fn causes(&self) -> BTreeMap<String, Option<String>> {
        self.select(
            "select identity_key, disabled_cause from auth_credentials
             where credential_type = 'oauth' order by id",
            |r| {
                let who: Option<String> = r.get(0)?;
                Ok((who.unwrap_or_else(|| "(none)".into()), r.get(1)?))
            },
        )
        .into_iter()
        .collect()
    }
    fn blobs(&self) -> Vec<String> {
        self.select("select data from auth_credentials order by id", |r| {
            r.get(0)
        })
    }
    fn wrote(&self) -> &SqliteAuthStore {
        self.writes.set(self.writes.get() + 1);
        &self.store
    }
}

/// The adapter, counting the calls that write.
impl AuthStore for Vault {
    fn rows(&self, provider: &str) -> Result<Vec<AuthRow>, StoreError> {
        self.store.rows(provider)
    }
    fn active_oauth(&self) -> Result<Vec<ActiveOauth>, StoreError> {
        self.store.active_oauth()
    }
    fn prints(&self, provider: &str) -> Result<Vec<OauthRowPrint>, StoreError> {
        self.store.prints(provider)
    }
    fn update(
        &self,
        provider: &str,
        plan: &mut dyn FnMut(&[AuthRow]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.wrote().update(provider, plan)
    }
    fn update_active(
        &self,
        plan: &mut dyn FnMut(&[ActiveOauth]) -> Vec<SetDisabledCause>,
    ) -> Result<(), StoreError> {
        self.wrote().update_active(plan)
    }
    fn delete_oauth(&self, which: OauthDelete<'_>) -> Result<usize, StoreError> {
        self.wrote().delete_oauth(which)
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

fn seed(cause: Option<&str>) -> Vault {
    let s = Vault::default();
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
    assert_eq!(row.data, BLOB);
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
    let missing = Vault::with(File::Missing);
    assert_eq!(clear_disabled_credential(P, &missing).cleared, 0);
    assert_eq!(clear_disabled_credential("", &seed(Some("x"))).cleared, 0);
}

/// Two logins, an orphan broker id with no Settings card, and an API key an OAuth sign-out must keep.
fn seed_mixed() -> Vault {
    let s = Vault::default();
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

fn keeps_the_api_key(s: &Vault) -> bool {
    s.row("openrouter")
        .is_some_and(|r| r.data.contains("KEEP-ME"))
}

#[test]
fn ts_auth_vault_disconnect_deletes_the_oauth_row_for_a_provider() {
    let s = seed_mixed();
    assert_eq!(disconnect_credential("anthropic", &s).removed, 1);
    assert!(s.row("anthropic").is_none());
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
        disconnect_credential("anthropic", &Vault::with(File::Missing)).removed,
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
        clear_all_oauth_credentials(&Vault::with(File::Missing)).removed,
        0
    );
}

#[test]
fn ts_auth_vault_snapshot_an_absent_vault_file_is_an_empty_snapshot() {
    assert_eq!(credential_snapshot(P, &Vault::with(File::Missing)).len(), 0);
}

#[test]
fn ts_auth_vault_snapshot_an_unreadable_vault_is_an_empty_snapshot() {
    assert_eq!(
        credential_snapshot(P, &Vault::with(File::NotADatabase)).len(),
        0
    );
}

#[test]
fn ts_auth_vault_snapshot_an_api_key_row_is_not_reported_as_an_oauth_login() {
    let s = Vault::default();
    s.insert(P, "api_key", "sk-fake", None, None, 1.0);
    assert_eq!(credential_snapshot(P, &s).len(), 0);
}

#[test]
fn ts_auth_vault_snapshot_lists_every_oauth_identity_disabled_ones_included() {
    let s = Vault::default();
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
    let s = Vault::default();
    s.login("super-secret-refresh-token", 1.0, None, A);
    let shown = format!("{:?}", credential_snapshot(P, &s));
    assert!(!shown.contains("super-secret-refresh-token"), "{shown}");
}

/// The snapshot before `change`, and the landed identity after it.
fn landed_after(s: &Vault, exit: BrokerExit, change: impl FnOnce(&Vault)) -> Option<String> {
    let before = credential_snapshot(P, s);
    change(s);
    landed_identity(&before, &credential_snapshot(P, s), exit)
        .map(|l| l.identity_key.expect("an identity"))
}

fn one_login(cause: Option<&str>) -> Vault {
    let s = Vault::default();
    s.login("tok-1", 1_700_000_000.0, cause, A);
    s
}

#[test]
fn ts_auth_vault_landed_a_first_ever_login_is_detected_with_its_identity() {
    let got = landed_after(&Vault::default(), BrokerExit::Clean, |s| {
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
        landed_after(&Vault::default(), BrokerExit::Clean, |_| {}),
        None
    );
    let before = credential_snapshot(P, &one_login(None));
    assert_eq!(
        landed_identity(&before, &Vec::new(), BrokerExit::Clean),
        None
    );
}

fn signed_in_and_parked(parked_cause: &str) -> Vault {
    let s = Vault::default();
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

fn two_logins(cause_a: Option<&str>, cause_b: Option<&str>) -> Vault {
    let s = Vault::default();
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
    let r = activate_landed_identity(P, Some(B), &Vault::with(File::Missing));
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
        enforce_one_active_oauth(&none, &Vault::with(File::Missing)),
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
        list_oauth_rows(P, &Vault::with(File::NotADatabase)).len(),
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
    let missing = Vault::with(File::Missing);
    let broken = Vault::with(File::NotADatabase);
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
    let s = Vault::default();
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
fn char_auth_vault_debug_never_prints_a_token_hash_or_an_identity() {
    let s = one_login(None);
    let shown = format!(
        "{:?} {:?}",
        s.rows(P).expect("rows"),
        s.active_oauth().expect("active")
    );
    assert!(!shown.contains("a@example.com"), "{shown}");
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

/// Two logins seeded into a vault that behaves as `file`.
fn two_logins_in(file: File) -> Vault {
    let s = Vault::with(file);
    s.login("TOKEN-A", 1_700_000_000.0, None, A);
    s.login("TOKEN-B", 1_700_000_005.0, None, B);
    s
}

#[test]
fn char_auth_vault_a_vault_without_updated_at_still_disconnects_lists_and_parks() {
    // What TS answers on that schema: the statements that do not name the column work.
    let s = two_logins_in(File::NoUpdatedAt);
    assert_eq!(credential_snapshot(P, &s), []);
    assert_eq!(enforce_one_active_oauth(&on_record(P, A), &s), []);
    assert_eq!(s.writes.get(), 0);
    assert_eq!(list_oauth_rows(P, &s).len(), 2);
    assert_eq!(activate_oauth_identity(P, Some(A), &s).parked, 1);
    assert_eq!(disconnect_credential(P, &s).removed, 2);
}

#[test]
fn char_auth_vault_disconnecting_reads_no_row() {
    // On that schema no read works; the deletes name only columns that exist.
    let s = two_logins_in(File::BeforeDisabledCause);
    assert!(s.rows(P).is_err());
    assert_eq!(disconnect_oauth_identity(P, Some(A), &s).removed, 1);
    assert_eq!(disconnect_credential(P, &s).removed, 1);
    let s = two_logins_in(File::BeforeDisabledCause);
    assert_eq!(clear_all_oauth_credentials(&s).removed, 2);
}

// ---- the SQLite adapter itself ----

#[test]
fn char_auth_vault_sqlite_a_missing_file_is_not_found_and_nothing_is_created() {
    let s = Vault::with(File::Missing);
    let nothing = |_: &[AuthRow]| Vec::new();
    assert_eq!(s.rows(P), Err(StoreError::NotFound));
    assert_eq!(s.active_oauth(), Err(StoreError::NotFound));
    assert_eq!(s.prints(P), Err(StoreError::NotFound));
    assert_eq!(s.update(P, &mut { nothing }), Err(StoreError::NotFound));
    assert_eq!(
        s.update_active(&mut |_| Vec::new()),
        Err(StoreError::NotFound)
    );
    assert_eq!(s.delete_oauth(OauthDelete::All), Err(StoreError::NotFound));
    assert_eq!(s.dir.entries(), 0);
}

#[test]
fn char_auth_vault_sqlite_a_file_that_is_not_a_database_is_refused_and_left_alone() {
    let s = Vault::with(File::NotADatabase);
    let before = fs::read(s.path()).expect("read");
    let why = Some(StoreError::Failed("file is not a database".into()));
    assert_eq!(s.rows(P).err(), why);
    assert_eq!(s.prints(P).err(), why);
    assert_eq!(s.update(P, &mut |_| Vec::new()).err(), why);
    assert_eq!(s.delete_oauth(OauthDelete::All).err(), why);
    assert_eq!(fs::read(s.path()).expect("read"), before);
    assert_eq!(s.dir.entries(), 1);
}

#[test]
fn char_auth_vault_sqlite_a_null_date_reads_as_zero() {
    let s = Vault::default();
    s.db()
        .execute_batch(
            "drop table auth_credentials;
             create table auth_credentials (id integer primary key, provider text, credential_type text,
                 data text, disabled_cause text, identity_key text, updated_at integer);
             insert into auth_credentials (provider, credential_type) values ('openai-codex', 'oauth');",
        )
        .expect("nullable schema");
    assert_eq!(s.active_oauth().expect("active")[0].updated_at, 0.0);
    assert_eq!(credential_snapshot(P, &s)[0].updated_at, 0.0);
}

#[test]
fn char_auth_vault_sqlite_reads_and_writes_a_wal_vault_another_writer_holds_open() {
    let s = Vault::default();
    let other = s.db();
    other
        .execute_batch("pragma journal_mode = wal; pragma wal_autocheckpoint = 0;")
        .expect("wal");
    // Committed by a connection that stays open, so it is in the -wal file only.
    other
        .execute(
            "insert into auth_credentials (provider, credential_type, data, identity_key)
             values (?1, 'oauth', 'TOKEN-A', ?2)",
            params![P, A],
        )
        .expect("insert");
    assert_eq!(list_oauth_rows(P, &s).len(), 1);

    other.execute_batch("begin immediate").expect("lock");
    assert_eq!(list_oauth_rows(P, &s).len(), 1, "a reader is not blocked");
    let r = park_all_oauth(P, &s);
    assert_eq!(
        (r.parked, r.reason.as_deref()),
        (0, Some("database is locked"))
    );
    other.execute_batch("commit").expect("release");
    assert_eq!(park_all_oauth(P, &s).parked, 1);
    let seen: String = other
        .query_row("select disabled_cause from auth_credentials", [], |r| {
            r.get(0)
        })
        .expect("seen by the other connection");
    assert_eq!(seen, INACTIVE);
}

#[test]
fn char_auth_vault_sqlite_every_call_waits_two_seconds_for_a_lock() {
    let s = two_logins(None, None);
    let holder = s.db();
    // A rollback journal, so the exclusive lock stops readers too.
    holder.execute_batch("begin exclusive").expect("lock");
    let store = &s.store;
    let timed = |call: &(dyn Fn() -> Option<StoreError> + Sync)| {
        let started = Instant::now();
        (call(), started.elapsed())
    };
    let calls: [&(dyn Fn() -> Option<StoreError> + Sync); 6] = [
        &|| store.rows(P).err(),
        &|| store.active_oauth().err(),
        &|| store.prints(P).err(),
        &|| store.update(P, &mut |_| Vec::new()).err(),
        &|| store.update_active(&mut |_| Vec::new()).err(),
        &|| store.delete_oauth(OauthDelete::All).err(),
    ];
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let running: Vec<_> = calls.iter().map(|c| scope.spawn(|| timed(c))).collect();
        running
            .into_iter()
            .map(|h| h.join().expect("call"))
            .collect()
    });
    for (n, (error, waited)) in outcomes.into_iter().enumerate() {
        assert_eq!(
            error,
            Some(StoreError::Failed("database is locked".into())),
            "call {n}"
        );
        // rusqlite's own default is 5 s.
        assert!(
            waited >= Duration::from_millis(1900) && waited < Duration::from_millis(4900),
            "call {n} waited {waited:?}"
        );
    }
}

#[test]
fn char_auth_vault_sqlite_a_write_holds_the_lock_before_it_reads() {
    let s = two_logins(None, None);
    let blocked = |path: PathBuf| {
        let other = Connection::open(path).expect("open");
        other.busy_timeout(Duration::ZERO).expect("no wait");
        other.execute_batch("begin immediate").is_err()
    };
    let mut held = Vec::new();
    s.update(P, &mut |_| {
        held.push(blocked(s.path()));
        Vec::new()
    })
    .expect("update");
    s.update_active(&mut |_| {
        held.push(blocked(s.path()));
        Vec::new()
    })
    .expect("update_active");
    assert_eq!(held, [true, true]);
}

#[test]
fn char_auth_vault_sqlite_a_failed_write_changes_nothing_and_its_error_is_fixed_text() {
    let s = two_logins(None, None);
    s.login("tok-c", 1.0, None, C);
    s.db()
        .execute_batch(
            "create trigger refuse before update on auth_credentials when new.id = 3
             begin select raise(abort, 'sk-fake-PRINTME'); end",
        )
        .expect("trigger");
    let r = park_all_oauth(P, &s);
    assert_eq!(
        (r.parked, r.reason.as_deref()),
        (0, Some("vault could not be read or written"))
    );
    assert_eq!(s.causes(), causes(&[(A, None), (B, None), (C, None)]));
}

#[test]
fn char_auth_vault_sqlite_an_identity_is_bound_as_a_value_never_as_sql() {
    let s = two_logins(None, None);
    let hostile = "x' or '1'='1";
    assert_eq!(disconnect_oauth_identity(P, Some(hostile), &s).removed, 0);
    assert_eq!(disconnect_credential(hostile, &s).removed, 0);
    assert_eq!(s.blobs().len(), 2);
}

/// The bytes of the database and of its WAL file.
fn on_disk(db: &Path) -> (Vec<u8>, Vec<u8>) {
    let wal = db.with_file_name("agent.db-wal");
    (fs::read(db).expect("database"), fs::read(wal).expect("wal"))
}

#[test]
fn char_auth_vault_sqlite_a_read_leaves_a_crashed_writers_wal_alone() {
    let s = Vault::default();
    let writer = s.db();
    writer
        .execute_batch("pragma journal_mode = wal; pragma wal_autocheckpoint = 0;")
        .expect("wal");
    writer
        .execute(
            "insert into auth_credentials (provider, credential_type, data, identity_key)
             values (?1, 'oauth', 'TOKEN-A', ?2)",
            params![P, A],
        )
        .expect("insert");
    // The files as a killed writer leaves them: copied while it still holds them open.
    let left = Scratch::new();
    for name in ["agent.db", "agent.db-wal"] {
        fs::copy(s.dir.0.join(name), left.0.join(name)).expect("copy");
    }
    let path = left.0.join("agent.db");
    let before = on_disk(&path);
    let store = SqliteAuthStore::new(&path);
    assert_eq!(
        list_oauth_rows(P, &store).len(),
        1,
        "the row in the WAL is read"
    );
    assert_eq!(credential_snapshot(P, &store).len(), 1);
    assert_eq!(store.active_oauth().expect("active").len(), 1);
    assert_eq!(on_disk(&path), before);
}

#[cfg(unix)]
#[test]
fn char_auth_vault_sqlite_a_vault_that_cannot_be_opened_is_not_reported_as_missing() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let refused = Some("vault could not be opened");
    let folder = Vault::with(File::Missing);
    fs::create_dir(folder.path()).expect("a folder at the path");
    assert_eq!(disconnect_credential(P, &folder).reason.as_deref(), refused);

    let s = two_logins(None, None);
    // Root opens any file.
    if fs::metadata(s.path()).expect("metadata").uid() == 0 {
        return;
    }
    let mode =
        |bits| fs::set_permissions(s.path(), fs::Permissions::from_mode(bits)).expect("chmod");
    mode(0o000);
    let removed = disconnect_credential(P, &s);
    let read = s.store.active_oauth();
    mode(0o600);
    assert_eq!((removed.removed, removed.reason.as_deref()), (0, refused));
    assert_eq!(
        read,
        Err(StoreError::Failed("vault could not be opened".into()))
    );
    assert_eq!(s.blobs().len(), 2);
}

#[test]
fn char_auth_vault_sqlite_a_malformed_row_does_not_stop_the_other_rows() {
    let bad_values = [
        ("identity_key", "x'00ff'"),
        ("disabled_cause", "cast(x'ff' as text)"),
        ("updated_at", "'yesterday'"),
    ];
    for (column, value) in bad_values {
        for provider in ["zzz", P] {
            let s = two_logins(None, None);
            s.db()
                .execute_batch(&format!(
                    "insert into auth_credentials (provider, credential_type, data) values ('{provider}', 'oauth', 'x');
                     update auth_credentials set {column} = {value} where id = 3;"
                ))
                .expect("bad row");
            let case = format!("{column} in {provider}");
            // The third row is a login of P too: listed when active, never when omp disabled it.
            let third = usize::from(provider == P);
            let listed = if column == "disabled_cause" {
                2
            } else {
                2 + third
            };
            assert_eq!(list_oauth_rows(P, &s).len(), listed, "{case}");
            assert_eq!(credential_snapshot(P, &s).len(), 2 + third, "{case}");
            let r = enforce_one_active_oauth(&on_record(P, A), &s);
            assert_eq!(
                r.first().map(|e| e.kept.as_deref()),
                Some(Some(A)),
                "{case}"
            );
            assert_eq!(
                activate_oauth_identity(P, Some(B), &s).reason,
                None,
                "{case}"
            );
        }
    }
}

#[test]
fn char_auth_vault_debug_never_prints_a_disabled_cause() {
    let s = one_login(Some(r#"oauth refresh failed: {"body":"sk-fake-PRINTME"}"#));
    s.login("tok-b", 1.0, Some(INACTIVE), B);
    s.login("tok-c", 1.0, None, C);
    let shown = format!("{:?}", s.rows(P).expect("rows"));
    assert!(!shown.contains("PRINTME"), "{shown}");
    for state in ["disabled by omp", "parked by LUCID", "active"] {
        assert!(shown.contains(state), "{state}: {shown}");
    }
}

#[test]
fn char_auth_vault_a_disconnect_that_matches_nothing_says_so() {
    let s = two_logins(None, None);
    let nothing = |r: DisconnectResult| {
        assert_eq!(
            (r.removed, r.reason.as_deref()),
            (0, Some("no matching sign-in"))
        );
    };
    nothing(disconnect_oauth_identity(P, None, &s));
    nothing(disconnect_credential("anthropic", &s));
    assert_eq!(clear_all_oauth_credentials(&s).reason, None);
    nothing(clear_all_oauth_credentials(&s));
}

#[test]
fn char_auth_vault_sqlite_a_deleted_token_is_overwritten_in_the_file() {
    let s = Vault::default();
    s.login("sk-fake-DELETED-TOKEN", 1.0, None, A);
    s.login("sk-fake-KEPT-TOKEN", 1.0, None, B);
    assert_eq!(disconnect_oauth_identity(P, Some(A), &s).removed, 1);
    let bytes = fs::read(s.path()).expect("database");
    let holds = |token: &str| bytes.windows(token.len()).any(|w| w == token.as_bytes());
    assert!(holds("sk-fake-KEPT-TOKEN"));
    assert!(!holds("sk-fake-DELETED-TOKEN"));
}

#[test]
fn char_auth_vault_sqlite_writes_move_omps_change_revision() {
    let s = two_logins(None, None);
    let revision = || {
        s.select("select revision from auth_change_revision", |r| {
            r.get::<_, i64>(0)
        })[0]
    };
    let before = revision();
    assert_eq!(park_all_oauth(P, &s).parked, 2);
    assert_eq!(revision(), before + 2);
    // Trigger writes are not counted as removed rows.
    assert_eq!(disconnect_credential(P, &s).removed, 2);
    assert_eq!(revision(), before + 4);
}
