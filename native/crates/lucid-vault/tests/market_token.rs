// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization tests for `desktop/market_token.ts` (it has no TS tests). Written from the module's
//! documented behavior: three renewal outcomes (ok, signed-out, unavailable) and the bounded record parser.

use lucid_vault::market_token::*;
use serde_json::{Value, json};

const NOW: i64 = 1_000_000;

#[expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes the json! literal by value"
)]
fn rec(v: Value) -> TokenRecord {
    parse_token_record(&v).expect("valid record")
}

/// Run a renewal against a canned transport; returns the result and the requests it saw.
#[expect(
    clippy::needless_pass_by_value,
    clippy::fn_params_excessive_bools,
    reason = "test helper mirroring the TS call shape (record by value, force flag)"
)]
fn renew(
    r: TokenRecord,
    api_key: &str,
    force: bool,
    reply: Result<(u16, &str), ()>,
) -> (RenewResult, Vec<(String, String)>) {
    let mut seen = Vec::new();
    let mut fetch = |req: &FetchRequest| -> Result<FetchResponse, FetchError> {
        seen.push((req.url.clone(), req.body.clone()));
        match reply {
            Ok((status, body)) => Ok(FetchResponse {
                status,
                body: body.to_string(),
            }),
            Err(()) => Err(FetchError),
        }
    };
    let opts = RenewOptions {
        api_key: api_key.into(),
        now: NOW,
        skew_ms: None,
        force,
    };
    let out = renew_record(&r, &opts, &mut fetch);
    (out, seen)
}

fn lapsed() -> TokenRecord {
    rec(json!({"idToken": "old", "expiresAt": NOW - 1, "refreshToken": "rt"}))
}

#[test]
fn char_market_token_parse_accepts_minimal_and_full_records_and_drops_unknown_fields() {
    let r = rec(json!({"idToken": "id", "expiresAt": 5, "extra": "x"}));
    assert_eq!((r.id_token.as_str(), r.expires_at), ("id", 5));
    assert!(r.email.is_none() && r.refresh_token.is_none() && r.drive_token.is_none());
    let f = rec(
        json!({"idToken": "id", "expiresAt": 5, "email": "a@b.c", "refreshToken": "rt", "driveToken": "d", "driveExpiresAt": 7}),
    );
    assert_eq!(f.email.as_deref(), Some("a@b.c"));
    assert_eq!(f.refresh_token.as_deref(), Some("rt"));
    assert_eq!(
        (f.drive_token.as_deref(), f.drive_expires_at),
        (Some("d"), Some(7))
    );
}

#[test]
fn char_market_token_parse_rejects_non_objects_and_bad_required_fields() {
    for v in [
        json!(null),
        json!([1]),
        json!("x"),
        json!(5),
        json!({}),
        json!({"idToken": "", "expiresAt": 5}),
        json!({"idToken": "id", "expiresAt": 0}),
        json!({"idToken": "id", "expiresAt": -1}),
        json!({"idToken": "id", "expiresAt": "5"}),
        json!({"idToken": 1, "expiresAt": 5}),
    ] {
        assert!(parse_token_record(&v).is_none(), "{v}");
    }
}

#[test]
fn char_market_token_parse_bounds_token_and_email_lengths() {
    let ok =
        |n: usize| parse_token_record(&json!({"idToken": "x".repeat(n), "expiresAt": 5})).is_some();
    assert!(ok(8192) && !ok(8193));
    let em = |n: usize| {
        parse_token_record(&json!({"idToken": "i", "expiresAt": 5, "email": "x".repeat(n)}))
            .is_some()
    };
    assert!(em(320) && !em(321));
}

#[test]
fn char_market_token_parse_rejects_a_present_but_invalid_email_or_refresh_token() {
    let base =
        |k: &str, v: Value| parse_token_record(&json!({"idToken": "i", "expiresAt": 5, k: v}));
    assert!(
        base("email", json!("")).is_none()
            && base("email", json!(5)).is_none()
            && base("email", json!(null)).is_none()
    );
    assert!(
        base("refreshToken", json!("")).is_none() && base("refreshToken", json!(null)).is_none()
    );
}

#[test]
fn char_market_token_parse_keeps_the_drive_pair_only_when_both_halves_are_valid() {
    let p = |extra: Value| {
        let mut v = json!({"idToken": "i", "expiresAt": 5});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        parse_token_record(&v).expect("still valid, drive dropped")
    };
    assert!(p(json!({"driveToken": "d"})).drive_token.is_none());
    assert!(p(json!({"driveExpiresAt": 7})).drive_token.is_none());
    assert!(
        p(json!({"driveToken": "d", "driveExpiresAt": 0}))
            .drive_token
            .is_none()
    );
    assert!(
        p(json!({"driveToken": "", "driveExpiresAt": 7}))
            .drive_token
            .is_none()
    );
}

#[test]
fn char_market_token_view_never_carries_the_refresh_token_and_flags_renewable() {
    let v = view_of(&rec(
        json!({"idToken": "i", "expiresAt": 5, "refreshToken": "secret-rt", "email": "e", "driveToken": "d", "driveExpiresAt": 9}),
    ));
    assert!(v.renewable);
    assert_eq!(
        (
            v.email.as_deref(),
            v.drive_token.as_deref(),
            v.drive_expires_at
        ),
        (Some("e"), Some("d"), Some(9))
    );
    assert!(!format!("{v:?}").contains("secret-rt"));
    assert!(!view_of(&rec(json!({"idToken": "i", "expiresAt": 5}))).renewable);
}

#[test]
fn char_market_token_renew_outside_the_skew_window_is_ok_without_a_network_call() {
    let r = rec(json!({"idToken": "i", "expiresAt": NOW + 3_600_000, "refreshToken": "rt"}));
    let (out, seen) = renew(r, "k", false, Err(()));
    assert!(matches!(out, RenewResult::Ok { changed: false, .. }));
    assert_eq!(seen, Vec::new());
}

#[test]
fn char_market_token_renew_skew_boundary_is_exclusive_at_exactly_five_minutes() {
    assert_eq!(REFRESH_SKEW_MS, 300_000);
    let at = |off: i64| {
        renew(
            rec(json!({"idToken": "i", "expiresAt": NOW + off, "refreshToken": "rt"})),
            "k",
            false,
            Err(()),
        )
        .1
        .len()
    };
    assert_eq!(at(300_000), 1); // expiresAt - skew == now: renew
    assert_eq!(at(300_001), 0); // one ms outside: no call
}

#[test]
fn char_market_token_renew_without_a_refresh_token_is_ok_while_live_and_signed_out_once_lapsed() {
    let (live, s1) = renew(
        rec(json!({"idToken": "i", "expiresAt": NOW + 10})),
        "k",
        false,
        Err(()),
    );
    assert!(matches!(live, RenewResult::Ok { changed: false, .. }));
    let (gone, s2) = renew(
        rec(json!({"idToken": "i", "expiresAt": NOW})),
        "k",
        false,
        Err(()),
    );
    assert!(matches!(gone, RenewResult::SignedOut));
    assert!(s1.is_empty() && s2.is_empty());
}

#[test]
fn char_market_token_renew_without_an_api_key_is_unavailable_and_keeps_the_record() {
    let (out, seen) = renew(lapsed(), "", false, Err(()));
    assert!(matches!(out, RenewResult::Unavailable { ref rec } if rec.id_token == "old"));
    assert_eq!(seen, Vec::new());
}

#[test]
fn char_market_token_renew_transport_failure_is_unavailable_never_a_sign_out() {
    let (out, seen) = renew(lapsed(), "k", false, Err(()));
    assert!(matches!(out, RenewResult::Unavailable { .. }));
    assert_eq!(seen.len(), 1);
}

#[test]
fn char_market_token_renew_posts_the_form_encoded_refresh_grant_with_escaped_values() {
    let r = rec(json!({"idToken": "i", "expiresAt": NOW - 1, "refreshToken": "a b&c"}));
    let (_, seen) = renew(r, "k e&y", false, Ok((200, r#"{"id_token":"N"}"#)));
    assert_eq!(
        seen[0].0,
        "https://securetoken.googleapis.com/v1/token?key=k%20e%26y"
    );
    assert_eq!(
        seen[0].1,
        "grant_type=refresh_token&refresh_token=a%20b%26c"
    );
}

#[test]
fn char_market_token_renew_success_replaces_the_id_token_and_sets_expiry_from_expires_in() {
    let (out, _) = renew(
        lapsed(),
        "k",
        false,
        Ok((200, r#"{"id_token":"NEW","expires_in":"7200"}"#)),
    );
    let RenewResult::Ok { rec, changed } = out else {
        panic!("expected ok")
    };
    assert!(changed);
    assert_eq!(
        (rec.id_token.as_str(), rec.expires_at),
        ("NEW", NOW + 7_200_000)
    );
    assert_eq!(rec.refresh_token.as_deref(), Some("rt")); // none rolled: the old one stays
}

#[test]
fn char_market_token_renew_missing_or_non_positive_expires_in_defaults_to_one_hour() {
    for body in [
        r#"{"id_token":"N"}"#,
        r#"{"id_token":"N","expires_in":0}"#,
        r#"{"id_token":"N","expires_in":-5}"#,
        r#"{"id_token":"N","expires_in":"abc"}"#,
    ] {
        let RenewResult::Ok { rec, .. } = renew(lapsed(), "k", false, Ok((200, body))).0 else {
            panic!("{body}")
        };
        assert_eq!(rec.expires_at, NOW + 3_600_000, "{body}");
    }
}

#[test]
fn char_market_token_renew_a_rolled_refresh_token_replaces_the_old_one_and_drive_and_email_ride_along()
 {
    let r = rec(
        json!({"idToken": "i", "expiresAt": NOW - 1, "refreshToken": "rt", "email": "e@x", "driveToken": "d", "driveExpiresAt": 77}),
    );
    let RenewResult::Ok { rec, .. } = renew(
        r,
        "k",
        false,
        Ok((200, r#"{"id_token":"N","refresh_token":"R2"}"#)),
    )
    .0
    else {
        panic!()
    };
    assert_eq!(rec.refresh_token.as_deref(), Some("R2"));
    assert_eq!(
        (
            rec.email.as_deref(),
            rec.drive_token.as_deref(),
            rec.drive_expires_at
        ),
        (Some("e@x"), Some("d"), Some(77))
    );
}

#[test]
fn char_market_token_renew_force_renews_a_fresh_token() {
    let r = rec(json!({"idToken": "i", "expiresAt": NOW + 9_000_000, "refreshToken": "rt"}));
    let (out, seen) = renew(r, "k", true, Ok((200, r#"{"id_token":"N"}"#)));
    assert!(matches!(out, RenewResult::Ok { changed: true, .. }));
    assert_eq!(seen.len(), 1);
}

#[test]
fn char_market_token_renew_only_a_400_with_a_definitive_code_signs_out() {
    for code in [
        "INVALID_REFRESH_TOKEN",
        "TOKEN_EXPIRED",
        "USER_DISABLED",
        "USER_NOT_FOUND",
        "TOKEN_EXPIRED : detail",
        "  INVALID_REFRESH_TOKEN  ",
    ] {
        let body = json!({"error": {"message": code}}).to_string();
        assert!(
            matches!(
                renew(lapsed(), "k", false, Ok((400, &body))).0,
                RenewResult::SignedOut
            ),
            "{code}"
        );
    }
}

#[test]
fn char_market_token_renew_other_refusals_and_server_errors_are_unavailable() {
    let def = json!({"error": {"message": "INVALID_REFRESH_TOKEN"}}).to_string();
    let other = json!({"error": {"message": "INVALID_GRANT_TYPE"}}).to_string();
    for (status, body) in [
        (400, other.as_str()),
        (500, def.as_str()),
        (401, def.as_str()),
        (503, ""),
        (400, "<html>"),
        (400, ""),
        (400, "{}"),
        (400, "null"),
    ] {
        assert!(
            matches!(
                renew(lapsed(), "k", false, Ok((status, body))).0,
                RenewResult::Unavailable { .. }
            ),
            "{status} {body}"
        );
    }
}

#[test]
fn char_market_token_renew_a_success_body_without_a_usable_id_token_is_unavailable() {
    for body in [
        "nope",
        "",
        "null",
        "{}",
        r#"{"id_token":""}"#,
        r#"{"id_token":5}"#,
    ] {
        assert!(
            matches!(
                renew(lapsed(), "k", false, Ok((200, body))).0,
                RenewResult::Unavailable { .. }
            ),
            "{body}"
        );
    }
    let t = RENEW_TIMEOUT_MS;
    assert_eq!(t, 8_000);
}

#[test]
fn char_market_token_fetch_response_debug_hides_the_body() {
    let r = FetchResponse {
        status: 200,
        body: r#"{"id_token":"secret-id","refresh_token":"secret-rt"}"#.into(),
    };
    let d = format!("{r:?}");
    assert!(d.contains("200") && !d.contains("secret"), "{d}");
}
