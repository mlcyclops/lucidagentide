//! Port of `desktop/collab/relay_token_cache.test.ts`: the backend relay-auth token cache.
use lucid_relay_client::relay_token_cache::RelayTokenCache;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

const NOW: i64 = 1_800_000_000_000;

fn fixed() -> lucid_relay_client::support::Clock {
    Arc::new(|| NOW)
}

#[test]
fn ts_relay_token_cache_serves_a_cached_token_while_it_has_more_than_the_skew_window_left() {
    let mut c = RelayTokenCache::new(Some(fixed()), Some(60_000));
    c.set("tok", NOW + 3_600_000);
    assert_eq!(c.get().as_deref(), Some("tok"));
    assert!(c.present());
}

#[test]
fn ts_relay_token_cache_reads_null_within_the_skew_window_never_presents_an_about_to_die_token() {
    let clock = Arc::new(AtomicI64::new(NOW));
    let read = Arc::clone(&clock);
    let mut c = RelayTokenCache::new(
        Some(Arc::new(move || read.load(Ordering::SeqCst))),
        Some(60_000),
    );
    c.set("tok", NOW + 90_000); // 90s out
    assert_eq!(c.get().as_deref(), Some("tok")); // >60s skew, still served
    clock.store(NOW + 40_000, Ordering::SeqCst); // now 50s from expiry, inside the 60s skew
    assert_eq!(c.get(), None);
    assert!(!c.present());
}

#[test]
fn ts_relay_token_cache_is_empty_by_default_and_after_clear() {
    let mut c = RelayTokenCache::new(Some(fixed()), None);
    assert_eq!(c.get(), None);
    c.set("tok", NOW + 3_600_000);
    c.clear();
    assert_eq!(c.get(), None);
}

#[test]
fn ts_relay_token_cache_set_rejects_an_empty_token_or_a_non_finite_past_expiry_fail_closed() {
    let mut c = RelayTokenCache::new(Some(fixed()), None);
    c.set("", NOW + 3_600_000);
    assert_eq!(c.get(), None);
    c.set("tok", NOW - 1); // already past
    assert_eq!(c.get(), None);
    // TS also passes NaN; `expires_at` is i64 so a non-finite expiry cannot be expressed (see MAPPING).
}

#[test]
fn ts_relay_token_cache_a_newer_push_replaces_an_older_token() {
    let mut c = RelayTokenCache::new(Some(fixed()), None);
    c.set("old", NOW + 120_000);
    c.set("new", NOW + 3_600_000);
    assert_eq!(c.get().as_deref(), Some("new"));
}
