// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/remote_entitlement.test.ts` (21 tests). No network: `Fetch` is a script.

use std::cell::RefCell;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lucid_policy::json::Value;
use lucid_relay_client::relay_client::RELAY_NOT_ENTITLED_REASON;
use lucid_relay_client::remote_entitlement::{
    Account, Admission, CHECKOUT_REPLY_MAX_BYTES, REMOTE_ACCESS_ID, RemoteClaims, RemoteGate,
    create_remote_checkout, decode_claims, entitlement_active, has_remote_access,
    is_entitlement_denied, remote_gate,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};

const BASE: &str = "https://fns.example.com";
const OK_URL: &str = "https://checkout.stripe.com/c/pay/cs_test_123";

fn b64url(s: &str) -> String {
    URL_SAFE_NO_PAD.encode(s)
}

/// A fake, unsigned Firebase-shaped JWT: the module decodes and never verifies.
fn jwt(payload: &str) -> String {
    format!(
        "{}.{}.sig",
        b64url(r#"{"alg":"RS256","typ":"JWT"}"#),
        b64url(payload)
    )
}

fn claims(premium: Option<Value>, admin: Option<Value>) -> RemoteClaims {
    RemoteClaims {
        premium,
        admin,
        ..RemoteClaims::default()
    }
}

#[test]
fn ts_remote_entitlement_decodes_a_well_formed_token_payload() {
    let got = decode_claims(Some(&jwt(r#"{"premium":true,"email":"a@b.io"}"#)));
    assert_eq!(
        got,
        Some(RemoteClaims {
            premium: Some(Value::Bool(true)),
            email: Some(Value::String("a@b.io".into())),
            ..RemoteClaims::default()
        })
    );
}

#[test]
fn ts_remote_entitlement_fail_closed_on_absent_or_empty() {
    assert_eq!(decode_claims(None), None);
    assert_eq!(decode_claims(Some("")), None);
}

#[test]
fn ts_remote_entitlement_fail_closed_on_the_wrong_segment_count() {
    assert_eq!(decode_claims(Some("only.two")), None);
    assert_eq!(decode_claims(Some("a.b.c.d")), None);
    assert_eq!(decode_claims(Some("a..c")), None);
}

#[test]
fn ts_remote_entitlement_fail_closed_on_bad_base64_or_non_json() {
    assert_eq!(decode_claims(Some("head.@@@bad@@@.sig")), None);
    assert_eq!(
        decode_claims(Some(&format!("head.{}.sig", b64url("not json")))),
        None
    );
}

#[test]
fn ts_remote_entitlement_fail_closed_when_the_payload_is_not_an_object() {
    for payload in ["5", "null", "true", r#""premium""#] {
        let token = format!("head.{}.sig", b64url(payload));
        assert_eq!(decode_claims(Some(&token)), None, "{payload}");
    }
}

#[test]
fn ts_remote_entitlement_admits_strict_true_premium_or_admin() {
    let yes = Some(Value::Bool(true));
    assert!(has_remote_access(Some(&claims(yes.clone(), None))));
    assert!(has_remote_access(Some(&claims(None, yes.clone()))));
    assert!(has_remote_access(Some(&claims(
        Some(Value::Bool(false)),
        yes
    ))));
}

#[test]
fn ts_remote_entitlement_refuses_no_claim_truthy_but_not_true_and_none() {
    assert!(!has_remote_access(Some(&claims(None, None))));
    let text = Some(Value::String("true".into()));
    assert!(!has_remote_access(Some(&claims(text, None))));
    assert!(!has_remote_access(Some(&claims(
        None,
        Some(Value::Number(1.0))
    ))));
    assert!(!has_remote_access(None));
}

#[test]
fn ts_remote_entitlement_active_once_the_refreshed_token_carries_the_claim() {
    assert!(entitlement_active(Some(&jwt(r#"{"premium":true}"#))));
    assert!(entitlement_active(Some(&jwt(r#"{"admin":true}"#))));
}

#[test]
fn ts_remote_entitlement_inactive_before_the_claim_lands_or_on_a_bad_token() {
    assert!(!entitlement_active(Some(&jwt("{}"))));
    assert!(!entitlement_active(Some(&jwt(r#"{"premium":"true"}"#))));
    assert!(!entitlement_active(Some(&jwt("[true]"))));
    assert!(!entitlement_active(Some("garbage")));
    assert!(!entitlement_active(None));
}

#[test]
fn ts_remote_entitlement_denied_only_for_an_ended_view_with_the_4403_note() {
    assert!(is_entitlement_denied(
        "ended",
        Some(RELAY_NOT_ENTITLED_REASON)
    ));
}

#[test]
fn ts_remote_entitlement_not_denied_for_other_reasons_live_views_or_no_note() {
    assert!(!is_entitlement_denied("ended", Some("room closed")));
    assert!(!is_entitlement_denied(
        "ended",
        Some("relay refused authentication (sign in again)")
    ));
    assert!(!is_entitlement_denied(
        "live",
        Some(RELAY_NOT_ENTITLED_REASON)
    ));
    assert!(!is_entitlement_denied("ended", None));
}

#[test]
fn ts_remote_entitlement_gate_signin_when_not_signed_in() {
    for admission in [Admission::NotDenied, Admission::Denied] {
        assert_eq!(
            remote_gate(Account::SignedOut, admission),
            RemoteGate::Signin
        );
    }
}

#[test]
fn ts_remote_entitlement_gate_subscribe_when_the_relay_refused() {
    assert_eq!(
        remote_gate(Account::SignedIn, Admission::Denied),
        RemoteGate::Subscribe
    );
}

#[test]
fn ts_remote_entitlement_gate_connect_when_signed_in_and_not_denied() {
    assert_eq!(
        remote_gate(Account::SignedIn, Admission::NotDenied),
        RemoteGate::Connect
    );
}

/// Answers every request with one scripted reply and records what was sent.
struct Script {
    reply: Result<(u16, String), String>,
    calls: RefCell<Vec<HttpRequest>>,
}

impl Script {
    fn new(status: u16, body: &str) -> Self {
        Self {
            reply: Ok((status, body.to_owned())),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn ok() -> Self {
        Self::new(200, &format!(r#"{{"result":{{"url":"{OK_URL}"}}}}"#))
    }
}

impl Fetch for Script {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.calls.borrow_mut().push(req.clone());
        self.reply.clone().map(|(status, body)| HttpResponse {
            status,
            body,
            ..HttpResponse::default()
        })
    }
}

fn checkout(fetch: &Script) -> Option<String> {
    create_remote_checkout(fetch, BASE, Some("tok"), REMOTE_ACCESS_ID)
}

#[test]
fn ts_remote_entitlement_checkout_returns_the_url_and_sends_token_and_pack() {
    let f = Script::ok();
    assert_eq!(checkout(&f).as_deref(), Some(OK_URL));
    let calls = f.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].url, "https://fns.example.com/createCheckout");
    assert!(
        calls[0]
            .headers
            .contains(&("authorization".into(), "Bearer tok".into()))
    );
    assert_eq!(
        calls[0].body.as_deref(),
        Some(r#"{"data":{"packId":"remote-access"}}"#)
    );
    assert!(calls[0].timeout_ms.is_some());
    assert_eq!(calls[0].max_body_bytes, Some(CHECKOUT_REPLY_MAX_BYTES));
}

#[test]
fn ts_remote_entitlement_checkout_trims_a_trailing_slash() {
    let f = Script::ok();
    let url = create_remote_checkout(
        &f,
        "https://fns.example.com/",
        Some("tok"),
        REMOTE_ACCESS_ID,
    );
    assert_eq!(url.as_deref(), Some(OK_URL));
    assert_eq!(
        f.calls.borrow()[0].url,
        "https://fns.example.com/createCheckout"
    );
}

#[test]
fn ts_remote_entitlement_checkout_fail_closed_on_an_error_reply() {
    let f = Script::new(200, r#"{"error":{"message":"nope"}}"#);
    assert_eq!(checkout(&f), None);
    let f = Script::new(
        200,
        &format!(r#"{{"error":"x","result":{{"url":"{OK_URL}"}}}}"#),
    );
    assert_eq!(checkout(&f), None);
}

#[test]
fn ts_remote_entitlement_checkout_fail_closed_on_a_non_2xx_status() {
    for status in [199, 302, 401, 500] {
        let f = Script::new(status, &format!(r#"{{"result":{{"url":"{OK_URL}"}}}}"#));
        assert_eq!(checkout(&f), None, "{status}");
    }
}

#[test]
fn ts_remote_entitlement_checkout_fail_closed_on_a_missing_or_blank_url() {
    for body in [
        r#"{"result":{}}"#,
        r#"{"result":{"url":""}}"#,
        r#"{"result":{"url":1}}"#,
        "{}",
        "null",
        "not json",
        "",
    ] {
        assert_eq!(checkout(&Script::new(200, body)), None, "{body}");
    }
}

#[test]
fn ts_remote_entitlement_checkout_makes_no_call_without_token_or_base() {
    let f = Script::ok();
    assert_eq!(
        create_remote_checkout(&f, BASE, None, REMOTE_ACCESS_ID),
        None
    );
    assert_eq!(
        create_remote_checkout(&f, BASE, Some(""), REMOTE_ACCESS_ID),
        None
    );
    assert_eq!(
        create_remote_checkout(&f, "", Some("tok"), REMOTE_ACCESS_ID),
        None
    );
    assert!(f.calls.borrow().is_empty());
}

#[test]
fn ts_remote_entitlement_checkout_fail_closed_when_fetch_fails() {
    let f = Script {
        reply: Err("network down".into()),
        calls: RefCell::new(Vec::new()),
    };
    assert_eq!(checkout(&f), None);
}

#[test]
fn stricter_than_the_original_checkout_uses_https_only() {
    for base in [
        "http://fns.example.com",
        "fns.example.com",
        "https://",
        "/",
        "https://a b",
    ] {
        let f = Script::ok();
        let got = create_remote_checkout(&f, base, Some("tok"), REMOTE_ACCESS_ID);
        assert_eq!(got, None, "{base}");
        assert!(f.calls.borrow().is_empty(), "{base}");
    }
    for url in [
        "http://c.example/s",
        "javascript:alert(1)",
        "file:///x",
        "https://",
        " ",
        "https://c.example/a b",
    ] {
        let body = format!(r#"{{"result":{{"url":"{url}"}}}}"#);
        assert_eq!(checkout(&Script::new(200, &body)), None, "{url}");
    }
}

#[test]
fn stricter_than_the_original_checkout_sends_only_a_printable_ascii_token() {
    for token in [
        "a\r\nb", "a\nb", "a\0", "a\tb", "a\u{7f}", "\u{e9}", "\u{6f22}",
    ] {
        let f = Script::ok();
        let got = create_remote_checkout(&f, BASE, Some(token), REMOTE_ACCESS_ID);
        assert_eq!(got, None, "{token:?}");
        assert!(f.calls.borrow().is_empty(), "{token:?}");
    }
}

#[test]
fn stricter_than_the_original_checkout_needs_a_host_after_the_scheme() {
    for url in [
        "https://#",
        "https://?",
        "https:///x",
        "https://:443",
        "https://@",
    ] {
        let body = format!(r#"{{"result":{{"url":"{url}"}}}}"#);
        assert_eq!(checkout(&Script::new(200, &body)), None, "{url}");
    }
}

#[test]
fn checkout_reads_the_scheme_in_any_case() {
    let url = "HTTPS://c.example/s";
    let body = format!(r#"{{"result":{{"url":"{url}"}}}}"#);
    let f = Script::new(200, &body);
    let got = create_remote_checkout(&f, "Https://fns.example.com", Some("tok"), REMOTE_ACCESS_ID);
    assert_eq!(got.as_deref(), Some(url));
}

#[test]
fn stricter_than_the_original_checkout_refuses_any_error_member() {
    for error in ["null", "false", "0", r#""""#] {
        let body = format!(r#"{{"error":{error},"result":{{"url":"{OK_URL}"}}}}"#);
        assert_eq!(checkout(&Script::new(200, &body)), None, "{error}");
    }
}

#[test]
fn stricter_than_the_original_checkout_reads_a_bounded_reply() {
    let body = format!(r#"{{"result":{{"url":"{OK_URL}"}}}}"#);
    let at = format!(
        "{body}{}",
        " ".repeat(CHECKOUT_REPLY_MAX_BYTES - body.len())
    );
    assert_eq!(checkout(&Script::new(200, &at)).as_deref(), Some(OK_URL));
    assert_eq!(checkout(&Script::new(200, &format!("{at} "))), None);
}

// Not in the TS file: Debug never prints the claims' values.
#[test]
fn debug_redacts_claims() {
    let got = decode_claims(Some(&jwt(
        r#"{"premium":"SECRET","email":"SECRET@b.io","admin":true}"#,
    )));
    let printed = format!("{got:?}");
    assert!(!printed.contains("SECRET"), "{printed}");
    assert!(printed.contains("admin: true"), "{printed}");
}
