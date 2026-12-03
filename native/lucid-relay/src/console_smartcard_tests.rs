// DOD-1 section 12a item 6: smart card sign-in through `Console::http` (a child of console_tests.rs, whose helpers
// it uses). The card checks themselves have their own tests in console_smartcard.rs.

use super::*;
use crate::console_smartcard::testkit::{card, crl, setting, Ca, Card, Served, CRL_URL};
use crate::console_smartcard::{test_fetch, NOT_SET_UP, NO_CARD};
use crate::meet_org_policy::SignerTerms;
use std::rc::Rc;

/// Smart card sign-in on for `ca`, mapping by `map` (`upn_map` with "upn"), OCSP required.
fn card_on(c: &Console, ca: &Ca, map: &str, upn_map: Option<Value>) {
    let v = setting(ca, map, "required", upn_map);
    let mut inner = c.inner.lock();
    inner.book.settings.smartcard = Some(v);
    c.save_book(&mut inner).unwrap();
}

/// The CA's CRL (revoking `serials`) is what this thread's revocation checks find.
fn serve_crl(ca: &Ca, serials: &[u8]) {
    test_fetch(Some(Rc::new(Served::with(vec![(CRL_URL, crl(ca, T0, serials))]))));
}

/// POST login/smartcard from `peer` on a connection that presented `chain`, `body` the request body.
fn card_signin(c: &Console, chain: Vec<Vec<u8>>, peer: &str, body: Value, t: i64) -> ConsoleReply {
    let mut k = call("POST", "/console/api/login/smartcard", body, "");
    k.card = chain;
    k.peer = peer;
    send(c, k, t)
}

/// The newest `signin.fail` entry: (method, why, target).
fn last_fail(c: &Console) -> (String, String, Option<String>) {
    let e = last_entry(c, "signin.fail");
    (e["detail"]["method"].as_str().unwrap_or("").to_owned(), e["detail"]["why"].as_str().unwrap_or("").to_owned(), e["target"].as_str().map(str::to_owned))
}

#[test]
fn a_card_signs_an_admin_in_by_email_and_counts_as_attested_under_high() {
    let b = build_high("card-email");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    enrol_first_high(c, &mut a, T0);
    let ca = Ca::new();
    card_on(c, &ca, "email", None);
    serve_crl(&ca, &[]);
    assert_eq!(json_of(&send(c, get("/console/api/me", ""), T0))["smartcard"], true);
    let r = card_signin(c, vec![card(&ca, &Card::default())], "192.0.2.21", json!({}), T0 + 1);
    assert_eq!(r.status, 200, "{}", text_of(&r));
    let sid = cookie(&r);
    let me = json_of(&send(c, get("/console/api/me", &sid), T0 + 2));
    // Under High an admin keeps admin rights only with an attested method: the card is one.
    assert_eq!((me["user"]["email"].as_str(), me["user"]["rights"].as_str()), (Some(ALICE), Some("admin")));
    let ok = last_entry(c, "signin.ok");
    assert_eq!((ok["detail"]["methods"].clone(), ok["target"].as_str()), (json!(["smartcard"]), Some(ALICE)));
    // Turning the setting off ends the card's session.
    {
        let mut inner = c.inner.lock();
        inner.book.settings.smartcard = None;
        c.save_book(&mut inner).unwrap();
    }
    assert_eq!(send(c, get("/console/api/overview", &sid), T0 + 3).status, 401);
    assert_eq!(json_of(&send(c, get("/console/api/me", ""), T0 + 3))["smartcard"], false);
    test_fetch(None);
}

#[test]
fn a_card_maps_by_upn_and_an_unknown_upn_is_refused() {
    let b = build("card-upn");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    enrol_first(c, &mut a, T0);
    let ca = Ca::new();
    card_on(c, &ca, "upn", Some(json!({ "1234567890@mil": ALICE })));
    serve_crl(&ca, &[]);
    let upn_card = card(&ca, &Card { email: None, upn: Some("1234567890@MIL"), ..Card::default() });
    let r = card_signin(c, vec![upn_card], "192.0.2.22", json!({}), T0 + 1);
    assert_eq!(r.status, 200, "{}", text_of(&r));
    assert_eq!(json_of(&send(c, get("/console/api/me", &cookie(&r)), T0 + 2))["user"]["email"], ALICE);
    let stranger = card(&ca, &Card { email: None, upn: Some("999@mil"), ..Card::default() });
    let r = card_signin(c, vec![stranger], "192.0.2.23", json!({}), T0 + 3);
    assert_eq!((r.status, code(&r).as_str()), (403, "smartcard-refused"));
    assert_eq!(json_of(&r)["error"], "Your card could not be accepted: the card's UPN is not in this console's list.");
    assert_eq!(last_fail(c), ("smartcard".into(), "upn-unknown".into(), None));
    test_fetch(None);
}

#[test]
fn refused_cards_are_audited_with_their_reason() {
    let b = build("card-refused");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    enrol_first(c, &mut a, T0);
    let ca = Ca::new();
    // Not set up.
    let r = card_signin(c, vec![card(&ca, &Card::default())], "192.0.2.30", json!({}), T0 + 1);
    assert_eq!((r.status, code(&r).as_str(), json_of(&r)["error"].as_str()), (403, "smartcard-refused", Some(NOT_SET_UP)));
    assert_eq!(last_fail(c).1, "not-set-up");
    card_on(c, &ca, "email", None);
    serve_crl(&ca, &[0x22]);
    // No client certificate.
    let r = card_signin(c, Vec::new(), "192.0.2.31", json!({}), T0 + 2);
    assert_eq!((r.status, code(&r).as_str(), json_of(&r)["error"].as_str()), (403, "smartcard-refused", Some(NO_CARD)));
    assert_eq!(last_fail(c), ("smartcard".into(), "no-card".into(), None));
    // A wrong policy, an expired card, a card the CRL revokes.
    let cases = [
        (Card { policies: &[crate::console_smartcard::testkit::OTHER_POLICY], ..Card::default() }, "policy"),
        (Card { not_before: T0 - 400 * DAY, not_after: T0 - DAY, ..Card::default() }, "path"),
        (Card { serial: 0x22, ..Card::default() }, "revoked"),
    ];
    for (i, (spec, why)) in cases.iter().enumerate() {
        let r = card_signin(c, vec![card(&ca, spec)], &format!("192.0.2.{}", 40 + i), json!({}), T0 + 10 + i as i64);
        assert_eq!((r.status, code(&r).as_str()), (403, "smartcard-refused"), "{why}");
        assert_eq!(last_fail(c), ("smartcard".into(), (*why).into(), None), "{why}");
    }
    // OCSP required and nobody answers.
    test_fetch(Some(Rc::new(Served::default())));
    let r = card_signin(c, vec![card(&ca, &Card::default())], "192.0.2.50", json!({}), T0 + 20);
    assert_eq!(json_of(&r)["error"], "Your card could not be accepted: its revocation status could not be checked.");
    assert_eq!(last_fail(c).1, "unknown");
    // A good card of nobody here: the one sign-in sentence, the email audited.
    serve_crl(&ca, &[]);
    let r = card_signin(c, vec![card(&ca, &Card { email: Some("nobody@acme.example"), ..Card::default() })], "192.0.2.51", json!({}), T0 + 21);
    assert_eq!((r.status, code(&r).as_str(), json_of(&r)["error"].as_str()), (403, "signin-refused", Some(SIGNIN)));
    assert_eq!(last_fail(c), ("smartcard".into(), "no-account".into(), Some("nobody@acme.example".into())));
    assert!(entries(c).iter().all(|e| e["action"] != "signin.ok" || e["detail"]["methods"] != json!(["smartcard"])));
    test_fetch(None);
}

#[test]
fn a_card_session_steps_up_with_the_same_card() {
    let b = build("card-stepup");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    enrol_first(c, &mut a, T0);
    let ca = Ca::new();
    card_on(c, &ca, "email", None);
    serve_crl(&ca, &[]);
    let chain = vec![card(&ca, &Card::default())];
    let r = card_signin(c, chain.clone(), "192.0.2.60", json!({}), T0 + 1);
    let sid = cookie(&r);
    let body = json!({ "links": [] });
    let begin = |with_card: bool, t: i64| {
        let mut k = call("POST", "/console/api/stepup/begin", json!({ "action": "settings.links", "target": "-", "params": body }), &sid);
        if with_card {
            k.card = chain.clone();
        }
        json_of(&send(c, k, t))
    };
    // Without the card on this connection, no card step-up is offered.
    assert_eq!(begin(false, T0 + 2)["card"], false);
    let v = begin(true, T0 + 3);
    assert_eq!(v["card"], true);
    let mut post = body.clone();
    post["stepup"] = json!({ "ceremony": v["ceremony"], "card": true });
    let mut k = call("POST", "/console/api/settings/links", post, &sid);
    k.card = chain.clone();
    let r = send(c, k, T0 + 4);
    assert_eq!(r.status, 200, "{}", text_of(&r));
    // Another person's card does not confirm.
    let v = begin(true, T0 + 5);
    let mut post = body.clone();
    post["stepup"] = json!({ "ceremony": v["ceremony"], "card": true });
    let mut k = call("POST", "/console/api/settings/links", post, &sid);
    k.card = vec![card(&ca, &Card { email: Some(BOB), ..Card::default() })];
    assert_eq!(code(&send(c, k, T0 + 6)), "stepup-failed");
    test_fetch(None);
}

#[test]
fn settings_take_a_checked_smartcard_setting() {
    let b = build("card-settings");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    let sid = enrol_first(c, &mut a, T0);
    let ca = Ca::new();
    let good = json!({ "smartcard": { "anchors": [ca.pem()], "policies": [crate::console_smartcard::testkit::POLICY], "ocsp": "best_effort", "map": "email" }, "reason": "CAC sign-in" });
    let r = post_su(c, &sid, &mut a, "/console/api/settings/smartcard", "settings.smartcard", "-", good, T0 + 1);
    assert_eq!(r.status, 200, "{}", text_of(&r));
    let view = json_of(&send(c, get("/console/api/settings", &sid), T0 + 2));
    assert_eq!(view["smartcard"]["ocsp"], "best_effort");
    let e = last_entry(c, "settings.smartcard");
    assert_eq!(e["detail"]["smartcard"]["anchors_sha256"].as_array().map(Vec::len), Some(1));
    // Kept in console.json as checked.
    let kept = c.inner.lock().book.settings.to_value();
    assert_eq!(crate::console_settings::Settings::from_value(&kept).unwrap().smartcard.unwrap()["map"], "email");
    let bad = json!({ "smartcard": { "anchors": [ca.pem()], "policies": ["2.16.840.1.101.3.2.1.3.17"], "ocsp": "required", "map": "email" }, "reason": "x" });
    let r = post_su(c, &sid, &mut a, "/console/api/settings/smartcard", "settings.smartcard", "-", bad, T0 + 3);
    assert_eq!((r.status, code(&r).as_str()), (400, "invalid"));
    let off = json!({ "smartcard": null, "reason": "Off" });
    assert_eq!(post_su(c, &sid, &mut a, "/console/api/settings/smartcard", "settings.smartcard", "-", off, T0 + 4).status, 200);
    assert!(c.inner.lock().book.settings.smartcard.is_none());
}

#[test]
fn government_refuses_passwords_and_takes_a_card_after_the_notice() {
    let b = build("card-government");
    let c = &b.c;
    let mut a = Authenticator::new(5);
    enrol_first(c, &mut a, T0);
    set_password(c, ALICE, PW, HUB_SERIAL);
    let secret = set_totp(c, ALICE, HUB_SERIAL);
    let ca = Ca::new();
    card_on(c, &ca, "email", None);
    serve_crl(&ca, &[]);
    // Without government the password is the first step (as before).
    let begin = json_of(&send_from(c, "/console/api/login/begin", json!({ "email": ALICE }), "", "192.0.2.70", T0 + 1));
    let r = send_from(c, "/console/api/login/password", json!({ "ceremony": begin["ceremony"], "password": PW }), "", "192.0.2.70", T0 + 1);
    assert_eq!((r.status, json_of(&r)["next"].as_str()), (200, Some("webauthn")), "{}", text_of(&r));
    crate::console_auth::test_government(Some(SignerTerms { government: true, banner: "Notice and consent.".into(), ..SignerTerms::default() }));
    let begin = json_of(&send_from(c, "/console/api/login/begin", json!({ "email": ALICE, "banner": true }), "", "192.0.2.71", T0 + MIN));
    let r = send_from(c, "/console/api/login/password", json!({ "ceremony": begin["ceremony"], "password": PW }), "", "192.0.2.71", T0 + MIN);
    assert_eq!((r.status, code(&r).as_str()), (403, "government-password"));
    let r = send_from(c, "/console/api/login/totp", json!({ "ceremony": begin["ceremony"], "code": code_at(&secret, T0 + MIN) }), "", "192.0.2.71", T0 + MIN);
    assert_eq!(code(&r), "government-password");
    // The card: only after the notice, then signed in.
    let r = card_signin(c, vec![card(&ca, &Card::default())], "192.0.2.72", json!({}), T0 + 2 * MIN);
    assert_eq!((r.status, code(&r).as_str()), (400, "banner-needed"));
    let r = card_signin(c, vec![card(&ca, &Card::default())], "192.0.2.72", json!({ "banner": true }), T0 + 2 * MIN + 1);
    assert_eq!(r.status, 200, "{}", text_of(&r));
    assert_eq!(last_entry(c, "signin.ok")["detail"]["banner"], true);
    crate::console_auth::test_government(None);
    test_fetch(None);
}
