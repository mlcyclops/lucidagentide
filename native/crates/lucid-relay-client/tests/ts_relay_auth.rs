//! Port of `desktop/collab/relay_auth.test.ts` (22 tests), offline: a fake JWKS behind an injected `Fetch`.
//!
//! The TS mints tokens with a fresh random RSA key per run. Here every token comes from
//! `tests/fixtures/relay_auth_tokens.json`, minted by `diff/relay_auth.ts` with the committed test-only keys
//! (`diff/test_rsa_private.pem`, `diff/test_rsa_rogue.pem`), so the same payloads and headers are signed
//! deterministically. Load-bearing property (invariant #3): every failure refuses, never admits.
use lucid_relay_client::relay_auth::{
    AuthVerdict, FirebaseVerifier, FirebaseVerifierConfig, admission_decision, auth_from_env,
    decode_jwt,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use serde_json::{Map, Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const PROJECT: &str = "lucid-agent";
const NOW_MS: i64 = 1_800_000_000_000;

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/relay_auth_tokens.json"
    ))
    .expect("fixture present; run `bun native/crates/lucid-relay-client/diff/gen.ts`");
    serde_json::from_str(&text).expect("fixture is JSON")
}

fn token(name: &str) -> String {
    fixture()["tokens"][name]
        .as_str()
        .unwrap_or_else(|| panic!("token {name} in fixture"))
        .to_string()
}

#[derive(Clone, Copy)]
enum Jwks {
    /// 200 with the test key set and `cache-control: public, max-age=3600`.
    Fake,
    /// Transport failure (connect ECONNREFUSED).
    Dead,
    /// HTTP 500.
    Err500,
}

struct FakeFetch {
    mode: Jwks,
    count: Rc<Cell<usize>>,
}

impl Fetch for FakeFetch {
    fn fetch(&self, _req: &HttpRequest) -> Result<HttpResponse, String> {
        self.count.set(self.count.get() + 1);
        match self.mode {
            Jwks::Fake => Ok(HttpResponse {
                status: 200,
                headers: vec![("cache-control".into(), "public, max-age=3600".into())],
                body: fixture()["jwks"].to_string(),
            }),
            Jwks::Dead => Err("connect ECONNREFUSED".into()),
            Jwks::Err500 => Ok(HttpResponse {
                status: 500,
                headers: Vec::new(),
                body: "nope".into(),
            }),
        }
    }
}

/// The TS `verifier()` helper: fake JWKS URL, fixed clock, counting fetch.
fn verifier_with(allowed: &[&str], mode: Jwks) -> (FirebaseVerifier, Rc<Cell<usize>>) {
    let count = Rc::new(Cell::new(0));
    let v = FirebaseVerifier::new(
        FirebaseVerifierConfig {
            project_id: PROJECT.into(),
            allowed_emails: allowed.iter().map(ToString::to_string).collect(),
            jwks_url: Some("https://fake.jwks.local/keys".into()),
            now: Some(Arc::new(|| NOW_MS)),
            jwks_ttl_ms: None,
            clock_skew_sec: None,
        },
        Box::new(FakeFetch {
            mode,
            count: Rc::clone(&count),
        }),
    );
    (v, count)
}

fn verifier() -> FirebaseVerifier {
    verifier_with(&[], Jwks::Fake).0
}

fn assert_refused(v: &AuthVerdict, want_code: u16, want_reason: Option<&str>) {
    match v {
        AuthVerdict::Refused { code, reason } => {
            assert_eq!(*code, want_code, "reason was {reason}");
            if let Some(r) = want_reason {
                assert_eq!(reason, r, "refusal reason");
            }
        }
        other @ AuthVerdict::Ok { .. } => panic!("expected refusal {want_code}, got {other:?}"),
    }
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        other => panic!("expected a JSON object, got {other}"),
    }
}

// ---- Firebase ID-token verification (offline fake JWKS) ----

#[test]
fn ts_relay_auth_admits_a_premium_claim_token() {
    let v = verifier().verify(&token("premium"));
    assert_eq!(
        v,
        AuthVerdict::Ok {
            uid: "uid-1".into(),
            email: "user@gmail.com".into(),
            premium: true,
            admin: false
        }
    );
}

#[test]
fn ts_relay_auth_admits_an_admin_claim_token_admin_implies_premium_the_host_rides_free() {
    let v = verifier().verify(&token("admin"));
    assert_eq!(
        v,
        AuthVerdict::Ok {
            uid: "uid-1".into(),
            email: "user@gmail.com".into(),
            premium: true,
            admin: true
        }
    );
}

#[test]
fn ts_relay_auth_admits_an_allowlisted_email_without_any_claim_self_host_mode() {
    let (mut v, _) = verifier_with(&["  User@GMail.com "], Jwks::Fake);
    assert!(matches!(v.verify(&token("plain")), AuthVerdict::Ok { .. }));
}

#[test]
fn ts_relay_auth_refuses_a_verified_sign_in_with_no_claim_and_no_allowlist_entry_4403_not_440() {
    assert_refused(&verifier().verify(&token("plain")), 4403, None);
}

#[test]
fn ts_relay_auth_refuses_an_expired_token() {
    assert_refused(
        &verifier().verify(&token("expired")),
        4401,
        Some("token expired"),
    );
}

#[test]
fn ts_relay_auth_refuses_a_future_issued_token() {
    assert_refused(&verifier().verify(&token("future")), 4401, None);
}

#[test]
fn ts_relay_auth_refuses_a_wrong_audience() {
    assert_refused(
        &verifier().verify(&token("wrong_aud")),
        4401,
        Some("aud mismatch"),
    );
}

#[test]
fn ts_relay_auth_refuses_a_wrong_issuer() {
    assert_refused(
        &verifier().verify(&token("wrong_iss")),
        4401,
        Some("iss mismatch"),
    );
}

#[test]
fn ts_relay_auth_refuses_an_unverified_email() {
    assert_refused(&verifier().verify(&token("unverified")), 4401, None);
}

#[test]
fn ts_relay_auth_refuses_a_non_google_sign_in_provider_the_google_oauth_only_rule_adr_0227() {
    assert_refused(&verifier().verify(&token("password_provider")), 4401, None);
}

#[test]
fn ts_relay_auth_refuses_a_signature_from_the_wrong_key() {
    assert_refused(
        &verifier().verify(&token("rogue_premium")),
        4401,
        Some("bad signature"),
    );
}

#[test]
fn ts_relay_auth_refuses_a_token_whose_payload_was_swapped_after_signing() {
    // forged_swap: a premium:false token's header and signature around a premium:true payload.
    assert_refused(
        &verifier().verify(&token("forged_swap")),
        4401,
        Some("bad signature"),
    );
}

#[test]
fn ts_relay_auth_refuses_non_rs256_algorithms_outright_alg_confusion() {
    assert_refused(&verifier().verify(&token("hs256")), 4401, None);
}

#[test]
fn ts_relay_auth_refuses_an_unknown_signing_kid() {
    assert_refused(
        &verifier().verify(&token("unknown_kid")),
        4401,
        Some("unknown signing key"),
    );
}

#[test]
fn ts_relay_auth_refuses_garbage_tokens() {
    assert_refused(&verifier().verify("not-a-jwt"), 4401, None);
    assert!(decode_jwt("a.b").is_none());
}

#[test]
fn ts_relay_auth_fails_closed_when_the_jwks_endpoint_is_unreachable_never_a_pass_invariant_3() {
    let (mut dead, _) = verifier_with(&[], Jwks::Dead);
    assert_refused(&dead.verify(&token("premium")), 4401, None);
    let (mut err500, _) = verifier_with(&[], Jwks::Err500);
    assert_refused(&err500.verify(&token("premium")), 4401, None);
}

#[test]
fn ts_relay_auth_caches_the_jwks_across_verifications_cache_control_max_age_honored() {
    let (mut verify, fetches) = verifier_with(&[], Jwks::Fake);
    verify.verify(&token("premium"));
    verify.verify(&token("premium_uid2"));
    assert_eq!(fetches.get(), 1);
}

// ---- pure admission decision ----

#[test]
fn ts_relay_auth_no_subject_4401_claims_and_allowlist_admit_otherwise_4403() {
    let base = json!({ "sub": "u", "email": "A@B.com", "email_verified": true });
    let with = |k: &str, v: Value| {
        let mut m = obj(base.clone());
        m.insert(k.into(), v);
        m
    };
    assert_refused(
        &admission_decision(&with("sub", json!("")), &[]),
        4401,
        None,
    );
    assert!(matches!(
        admission_decision(&with("premium", json!(true)), &[]),
        AuthVerdict::Ok {
            premium: true,
            admin: false,
            ..
        }
    ));
    assert!(matches!(
        admission_decision(&with("admin", json!(true)), &[]),
        AuthVerdict::Ok {
            premium: true,
            admin: true,
            ..
        }
    ));
    match admission_decision(&obj(base.clone()), &["a@b.com".to_string()]) {
        AuthVerdict::Ok { email, .. } => assert_eq!(email, "a@b.com"),
        other @ AuthVerdict::Refused { .. } => panic!("expected admit, got {other:?}"),
    }
    assert_refused(&admission_decision(&obj(base.clone()), &[]), 4403, None);
    // truthy-but-not-true claim values never admit (a string "true" from a mangled backend is refused)
    assert_refused(
        &admission_decision(&with("premium", json!("true")), &[]),
        4403,
        None,
    );
}

// ---- authFromEnv (the standalone broker's config seam) ----

/// A transport that must not be reached by these tests.
struct NoFetch;
impl Fetch for NoFetch {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        Err(format!("unexpected fetch {}", req.url))
    }
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn ts_relay_auth_defaults_to_anonymous_mode() {
    let r = auth_from_env(&env(&[]), Box::new(NoFetch)).expect("anonymous is not an error");
    assert!(r.auth.is_none());
    assert!(r.summary.contains("anonymous"), "{}", r.summary);
}

#[test]
fn ts_relay_auth_fails_loud_on_firebase_mode_without_a_project_id_never_an_open_relay() {
    let err = auth_from_env(&env(&[("RELAY_AUTH", "firebase")]), Box::new(NoFetch))
        .expect_err("firebase mode without a project must fail");
    assert!(err.to_string().contains("RELAY_FIREBASE_PROJECT"), "{err}");
}

#[test]
fn ts_relay_auth_rejects_unknown_modes() {
    let err = auth_from_env(&env(&[("RELAY_AUTH", "iap")]), Box::new(NoFetch))
        .expect_err("unknown mode must fail");
    let msg = err.to_string();
    // TS: toThrow(/firebase.*off/)
    let at = msg.find("firebase").unwrap_or_else(|| panic!("{msg}"));
    assert!(msg[at + "firebase".len()..].contains("off"), "{msg}");
}

#[test]
fn ts_relay_auth_builds_the_gate_with_allowlist_deadline_from_env() {
    let r = auth_from_env(
        &env(&[
            ("RELAY_AUTH", "Firebase"),
            ("RELAY_FIREBASE_PROJECT", "lucid-agent"),
            (
                "RELAY_ALLOWED_EMAILS",
                "Operator.Sample@Example.com, second@x.io,",
            ),
            ("RELAY_AUTH_DEADLINE_MS", "2500"),
        ]),
        Box::new(NoFetch),
    )
    .expect("valid env");
    let mut auth = r.auth.expect("gate built");
    assert_eq!(auth.deadline_ms, Some(2500.0));
    // TS: typeof auth.verify === "function". Here the verifier is a typed field; prove it is live and
    // fail-closed on a malformed token (decided before any JWKS fetch).
    assert_refused(
        &auth.verifier.verify("not-a-jwt"),
        4401,
        Some("malformed token"),
    );
    assert!(r.summary.contains("lucid-agent"), "{}", r.summary);
    assert!(r.summary.contains("2 allowlisted emails"), "{}", r.summary);
}
