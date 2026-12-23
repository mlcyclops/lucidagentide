// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/market_auth_store.ts` has no test file of its own. The store behaviour that
//! `desktop/market_auth_routes.test.ts` asserts through the routes is ported as `ts_market_auth_routes_*`;
//! the rest is one test per source branch. The vault is an in-memory fake, Google an injected closure.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;

use lucid_vault::market_auth_store::*;
use lucid_vault::market_token::{
    FetchError, FetchRequest, FetchResponse, RenewOptions, RenewReply, RenewStatus, TokenRecord,
};
use lucid_vault::vault_types::VaultKind;
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    entries: BTreeMap<String, (String, VaultKind, String)>,
}

#[derive(Clone, Default)]
struct Fake {
    state: Arc<Mutex<State>>,
    refuse: Arc<AtomicBool>,
}

impl Fake {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the fake never panics")
    }
    fn raw(&self, reference: &str) -> Option<String> {
        self.state().entries.get(reference).map(|e| e.0.clone())
    }
    fn set_raw(&self, reference: &str, value: &str) {
        self.state().entries.insert(
            reference.into(),
            (value.into(), VaultKind::Json, String::new()),
        );
    }
}

impl MarketVault for Fake {
    fn get(&self, reference: &str) -> Option<String> {
        self.raw(reference)
    }
    fn put(&self, write: &VaultWrite<'_>) -> io::Result<()> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(io::Error::other("refused"));
        }
        self.state().entries.insert(
            write.reference.into(),
            (write.value.into(), write.kind, write.label.into()),
        );
        Ok(())
    }
    fn delete(&self, reference: &str) -> io::Result<()> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(io::Error::other("refused"));
        }
        self.state().entries.remove(reference);
        Ok(())
    }
}

const NOW: i64 = 1_800_000_000_000;
const REFRESH: &str = "FAKE-REFRESH-TOKEN-0001";
const ROLLED: &str = "FAKE-REFRESH-TOKEN-ROLLED-0002";
const EXPIRED_ID: &str = "eyJ-FAKE-EXPIRED-ID-TOKEN";

fn expired() -> TokenRecord {
    TokenRecord {
        id_token: EXPIRED_ID.into(),
        email: Some("patron@x.com".into()),
        expires_at: NOW - 10 * 60_000,
        refresh_token: Some(REFRESH.into()),
        drive_token: None,
        drive_expires_at: None,
    }
}

fn store() -> (Fake, MarketAuthStore<Fake>) {
    let fake = Fake::default();
    (fake.clone(), MarketAuthStore::new(fake))
}

fn options() -> RenewOptions {
    RenewOptions {
        api_key: "public-web-key".into(),
        now: NOW,
        ..RenewOptions::default()
    }
}

fn reply(status: u16, body: &str) -> FetchResponse {
    FetchResponse {
        status,
        body: body.into(),
    }
}

#[expect(clippy::unnecessary_wraps, reason = "the transport signature")]
fn rolled(_: &FetchRequest) -> Result<FetchResponse, FetchError> {
    Ok(reply(
        200,
        r#"{"id_token":"RENEWED-ID","refresh_token":"FAKE-REFRESH-TOKEN-ROLLED-0002","expires_in":"3600"}"#,
    ))
}

#[expect(clippy::unnecessary_wraps, reason = "the transport signature")]
fn revoked(_: &FetchRequest) -> Result<FetchResponse, FetchError> {
    Ok(reply(
        400,
        r#"{"error":{"code":400,"message":"INVALID_REFRESH_TOKEN"}}"#,
    ))
}

#[test]
fn ts_market_auth_routes_the_sign_in_is_held_in_the_vault_and_the_view_has_no_refresh_token() {
    let (fake, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let held = fake.state().entries[MARKET_AUTH_REF].clone();
    assert_eq!(held.1, VaultKind::Oauth);
    assert_eq!(held.2, "LUCID store sign-in");
    assert_eq!(s.read_market_auth(), Some(expired()));
    let view = s.market_auth_view().unwrap();
    assert!(view.renewable);
    assert_eq!(view.id_token, EXPIRED_ID);
    assert!(!format!("{view:?}").contains(REFRESH));
}

#[test]
fn ts_market_auth_routes_an_expired_id_token_renews_and_the_rolled_refresh_token_is_kept() {
    let (_, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let calls = Cell::new(0);
    let mut google = |r: &FetchRequest| {
        calls.set(calls.get() + 1);
        rolled(r)
    };
    let r = s.renew_market_auth(&options(), &mut google);
    assert_eq!(r.status, RenewStatus::Ok);
    let view = r.view.unwrap();
    assert_eq!(view.id_token, "RENEWED-ID");
    assert_eq!(view.expires_at, NOW + 3_600_000);
    let kept = s.read_market_auth().unwrap();
    assert_eq!(kept.refresh_token.as_deref(), Some(ROLLED));
    // A live token is served without asking Google again.
    assert_eq!(
        s.renew_market_auth(&options(), &mut google).status,
        RenewStatus::Ok
    );
    assert_eq!(calls.get(), 1);
}

#[test]
fn ts_market_auth_routes_offline_keeps_the_sign_in_a_definitive_refusal_clears_it() {
    let (fake, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let r = s.renew_market_auth(&options(), &mut |_| Err(FetchError));
    assert_eq!(r.status, RenewStatus::Unavailable);
    assert!(r.view.unwrap().renewable);
    assert_eq!(
        s.read_market_auth().unwrap().refresh_token.as_deref(),
        Some(REFRESH)
    );
    let gone = s.renew_market_auth(&options(), &mut revoked);
    assert_eq!(
        gone,
        RenewReply {
            status: RenewStatus::SignedOut,
            view: None
        }
    );
    assert_eq!(s.read_market_auth(), None);
    assert_eq!(s.market_auth_view(), None);
    assert_eq!(fake.raw(MARKET_AUTH_REF), None);
}

#[test]
fn ts_market_auth_routes_clear_signs_out() {
    let (_, s) = store();
    s.set_market_auth(&expired()).unwrap();
    s.clear_market_auth().unwrap();
    assert_eq!(s.read_market_auth(), None);
}

fn stamps(set: &Value) -> ReceiptPatch {
    ReceiptPatch {
        set: set.as_object().expect("an object").clone(),
        drop: Vec::new(),
    }
}

fn drops(ids: &Value) -> ReceiptPatch {
    ReceiptPatch {
        set: serde_json::Map::new(),
        drop: ids.as_array().expect("an array").clone(),
    }
}

fn held(s: &MarketAuthStore<Fake>) -> Vec<(String, f64)> {
    let mut all = s.read_receipts();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[test]
fn ts_market_auth_routes_receipts_merge_newer_wins_drop_on_request_and_skip_malformed() {
    let (fake, s) = store();
    assert_eq!(s.read_receipts(), []);
    let count = s
        .write_receipts(&stamps(&json!({
            "world-christmas": NOW,
            "world-soccer": NOW - 5,
            "../x": NOW,
            "world-farm": "soon"
        })))
        .unwrap();
    assert_eq!(count, 2);
    s.write_receipts(&stamps(&json!({"world-christmas": NOW - 1000})))
        .unwrap();
    assert_eq!(
        held(&s),
        [
            ("world-christmas".to_owned(), 1_800_000_000_000.0),
            ("world-soccer".to_owned(), 1_799_999_999_995.0)
        ]
    );
    s.write_receipts(&drops(&json!(["world-soccer", 7])))
        .unwrap();
    assert_eq!(
        fake.raw(MARKET_RECEIPTS_REF).unwrap(),
        r#"{"world-christmas":1800000000000}"#
    );
    let entry = fake.state().entries[MARKET_RECEIPTS_REF].clone();
    assert_eq!(entry.1, VaultKind::Json);
    assert_eq!(entry.2, "LUCID store world receipts");
}

#[test]
fn char_market_auth_store_dropping_the_last_receipt_deletes_the_entry() {
    let (fake, s) = store();
    s.write_receipts(&stamps(&json!({"w": 1}))).unwrap();
    assert_eq!(s.write_receipts(&drops(&json!(["w"]))).unwrap(), 0);
    assert_eq!(fake.raw(MARKET_RECEIPTS_REF), None);
}

#[test]
fn char_market_auth_store_receipt_ids_times_and_bytes_match_js() {
    let (fake, s) = store();
    let long = "a".repeat(100);
    let too_long = "a".repeat(101);
    let mut set = json!({"ok.id_-1": 1.5, "7": 2e3, "-x": 1, "_x": 1, "A": 1, "zero": 0, "neg": -1, "null": null, "": 1});
    set[&long] = json!(1);
    set[&too_long] = json!(1);
    assert_eq!(s.write_receipts(&stamps(&set)).unwrap(), 3);
    // Newest first.
    assert_eq!(
        fake.raw(MARKET_RECEIPTS_REF).unwrap(),
        format!(r#"{{"7":2000,"ok.id_-1":1.5,"{long}":1}}"#)
    );
}

#[test]
fn char_market_auth_store_keeps_the_newest_500() {
    let (_, s) = store();
    let set: serde_json::Map<String, Value> =
        (0..505).map(|i| (format!("w{i}"), json!(i + 1))).collect();
    let count = s
        .write_receipts(&ReceiptPatch {
            set,
            drop: Vec::new(),
        })
        .unwrap();
    assert_eq!(count, MAX_RECEIPTS);
    let all = s.read_receipts();
    assert_eq!(all.len(), 500);
    assert!(all.iter().all(|(_, at)| *at > 5.0));
}

#[test]
fn char_market_auth_store_unreadable_values_read_as_nothing() {
    let (fake, s) = store();
    for bad in ["", "not json", "[]", "null", "3", "{}", r#"{"idToken":""}"#] {
        fake.set_raw(MARKET_AUTH_REF, bad);
        fake.set_raw(MARKET_RECEIPTS_REF, bad);
        assert_eq!(s.read_market_auth(), None, "{bad}");
        assert!(s.read_receipts().is_empty(), "{bad}");
    }
    // A lone surrogate from JSON.stringify does not lose the record.
    fake.set_raw(MARKET_AUTH_REF, r#"{"idToken":"a\ud800","expiresAt":5}"#);
    assert_eq!(s.read_market_auth().unwrap().id_token, "a\u{fffd}");
}

#[test]
fn char_market_auth_store_the_record_round_trips_every_field_in_ts_key_order() {
    let (fake, s) = store();
    let full = TokenRecord {
        drive_token: Some("FAKE-DRIVE".into()),
        drive_expires_at: Some(NOW),
        ..expired()
    };
    s.set_market_auth(&full).unwrap();
    assert_eq!(s.read_market_auth(), Some(full));
    assert_eq!(
        fake.raw(MARKET_AUTH_REF).unwrap(),
        format!(
            r#"{{"idToken":"{EXPIRED_ID}","expiresAt":{},"email":"patron@x.com","refreshToken":"{REFRESH}","driveToken":"FAKE-DRIVE","driveExpiresAt":{NOW}}}"#,
            NOW - 600_000
        )
    );
}

#[test]
fn char_market_auth_store_a_refusing_vault_fails_every_write() {
    let (fake, s) = store();
    s.write_receipts(&stamps(&json!({"w": 1}))).unwrap();
    s.set_market_auth(&expired()).unwrap();
    fake.refuse.store(true, Ordering::SeqCst);
    assert!(s.set_market_auth(&expired()).is_err());
    assert!(s.clear_market_auth().is_err());
    assert!(s.write_receipts(&stamps(&json!({"x": 1}))).is_err());
    assert!(s.write_receipts(&drops(&json!(["w"]))).is_err());
}

#[test]
fn char_market_auth_store_renewal_survives_a_refusing_vault() {
    let (fake, s) = store();
    s.set_market_auth(&expired()).unwrap();
    fake.refuse.store(true, Ordering::SeqCst);
    let r = s.renew_market_auth(&options(), &mut rolled);
    // The session still gets the live token; the held record keeps its refresh token.
    assert_eq!(r.view.unwrap().id_token, "RENEWED-ID");
    assert_eq!(
        s.read_market_auth().unwrap().refresh_token.as_deref(),
        Some(REFRESH)
    );
    let gone = s.renew_market_auth(&options(), &mut revoked);
    assert_eq!(gone.status, RenewStatus::SignedOut);
    assert!(s.read_market_auth().is_some());
}

#[test]
fn char_market_auth_store_renewing_while_signed_out_asks_nobody() {
    let (_, s) = store();
    let r = s.renew_market_auth(&options(), &mut |_| panic!("not reached"));
    assert_eq!(
        r,
        RenewReply {
            status: RenewStatus::SignedOut,
            view: None
        }
    );
}

#[test]
fn char_market_auth_store_a_sign_in_that_lands_during_a_renewal_wins() {
    for google in [rolled, revoked] {
        let (_, s) = store();
        s.set_market_auth(&expired()).unwrap();
        let newer = TokenRecord {
            id_token: "NEWER-ID".into(),
            refresh_token: Some("FAKE-NEWER-REFRESH".into()),
            expires_at: NOW + 3_600_000,
            ..expired()
        };
        let r = s.renew_market_auth(&options(), &mut |req| {
            s.set_market_auth(&newer).unwrap();
            google(req)
        });
        assert_eq!(r.status, RenewStatus::Ok);
        assert_eq!(r.view.unwrap().id_token, "NEWER-ID");
        assert_eq!(s.read_market_auth(), Some(newer));
    }
    let (_, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let r = s.renew_market_auth(&options(), &mut |req| {
        s.clear_market_auth().unwrap();
        rolled(req)
    });
    assert_eq!(r.status, RenewStatus::SignedOut);
    assert_eq!(s.read_market_auth(), None);
}

#[test]
fn char_market_auth_store_concurrent_callers_share_one_renewal() {
    let (_, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let calls = AtomicUsize::new(0);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let forced = RenewOptions {
        force: true,
        ..options()
    };
    thread::scope(|scope| {
        let leader = scope.spawn(|| {
            s.renew_market_auth(&forced, &mut |req| {
                calls.fetch_add(1, Ordering::SeqCst);
                entered_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
                rolled(req)
            })
        });
        entered_rx.recv().unwrap();
        // Forced, so a caller that did not join the flight would have to ask Google itself.
        let followers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    s.renew_market_auth(&forced, &mut |req| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        rolled(req)
                    })
                })
            })
            .collect();
        thread::sleep(std::time::Duration::from_millis(500));
        release_tx.send(()).unwrap();
        let first = leader.join().unwrap();
        for f in followers {
            assert_eq!(f.join().unwrap(), first);
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // The next call after the flight starts a new one.
    s.renew_market_auth(&forced, &mut |req| {
        calls.fetch_add(1, Ordering::SeqCst);
        rolled(req)
    });
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn char_market_auth_store_a_panicking_transport_does_not_wedge_later_renewals() {
    let (_, s) = store();
    s.set_market_auth(&expired()).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.renew_market_auth(&options(), &mut |_| panic!("transport"))
    }));
    assert!(caught.is_err());
    assert_eq!(
        s.renew_market_auth(&options(), &mut rolled).status,
        RenewStatus::Ok
    );
}
