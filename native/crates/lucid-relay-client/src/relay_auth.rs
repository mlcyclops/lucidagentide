//! Relay admission: Firebase (Google sign-in) ID token verification, fail-closed, and the env parser
//! for the standalone broker's auth gate.

use crate::support::{Clock, Fetch, HttpRequest, js_number_from_str, js_trim, system_clock};
use base64::Engine;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt;

/// Outcome of admitting a relay client: let it in with its identity, or refuse with a close code.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TypeScript union"
)]
pub enum AuthVerdict {
    /// The token verified and the user is entitled (premium, admin or allowlisted).
    Ok {
        /// Firebase user id (the token `sub` claim).
        uid: String,
        /// Lower-cased `email` claim, empty when the token carries none.
        email: String,
        /// `true` for premium users; admins are always premium.
        premium: bool,
        /// `true` when the token carries the `admin: true` custom claim.
        admin: bool,
    },
    /// Admission denied; the relay closes the socket with `code` and `reason`.
    Refused {
        /// WebSocket close code: `4401` unauthenticated, `4403` signed in but not entitled.
        code: u16,
        /// Human-readable refusal reason sent with the close frame.
        reason: String,
    },
}

/// A JWT split into its decoded parts, not yet verified. `Debug` prints the header only.
#[derive(Clone)]
pub struct Jwt {
    /// Decoded JOSE header (`alg`, `kid`, ...).
    pub header: Map<String, Value>,
    /// Decoded claims set.
    pub payload: Map<String, Value>,
    /// The `header.payload` ASCII bytes the signature covers.
    pub signed_input: Vec<u8>,
    /// Raw signature bytes from the third segment.
    pub signature: Vec<u8>,
}

impl std::fmt::Debug for Jwt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jwt")
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

const GOOGLE_SECURETOKEN_JWKS: &str =
    "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";

/// Node `Buffer.from(s, "base64url")`: lenient, both alphabets accepted, stops at the first `=`,
/// invalid characters skipped, leftover bits dropped.
fn buffer_b64url(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.chars() {
        let v = match c {
            'A'..='Z' => u32::from(c) - u32::from('A'),
            'a'..='z' => u32::from(c) - u32::from('a') + 26,
            '0'..='9' => u32::from(c) - u32::from('0') + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => break,
            _ => continue,
        };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(acc >> bits).expect("acc keeps at most `bits + 8` bits"));
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// Decode without trusting: structure only. `None` on any malformation.
pub fn decode_jwt(token: &str) -> Option<Jwt> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let obj = |p: &str| -> Option<Map<String, Value>> {
        match serde_json::from_str::<Value>(&String::from_utf8_lossy(&buffer_b64url(p))).ok()? {
            Value::Object(m) => Some(m),
            // A JS array passes `typeof === "object"`; none of the claims read are array properties,
            // so it behaves exactly like an empty object.
            Value::Array(_) => Some(Map::new()),
            _ => None,
        }
    };
    Some(Jwt {
        header: obj(parts[0])?,
        payload: obj(parts[1])?,
        signed_input: format!("{}.{}", parts[0], parts[1]).into_bytes(),
        signature: buffer_b64url(parts[2]),
    })
}

/// Pure admission decision over a verified payload.
pub fn admission_decision(payload: &Map<String, Value>, allowed_emails: &[String]) -> AuthVerdict {
    let Some(uid) = payload
        .get("sub")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return AuthVerdict::Refused {
            code: 4401,
            reason: "token has no subject".into(),
        };
    };
    let email = payload
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_lowercase)
        .unwrap_or_default();
    let admin = payload.get("admin") == Some(&Value::Bool(true));
    let premium = payload.get("premium") == Some(&Value::Bool(true));
    if admin || premium || (!email.is_empty() && allowed_emails.contains(&email)) {
        return AuthVerdict::Ok {
            uid: uid.into(),
            email,
            premium: premium || admin,
            admin,
        };
    }
    AuthVerdict::Refused {
        code: 4403,
        reason: "signed in but not entitled (no premium/admin claim, not allowlisted)".into(),
    }
}

/// Settings for [`FirebaseVerifier::new`].
#[derive(Clone)]
pub struct FirebaseVerifierConfig {
    /// Firebase project id; the token `aud` must equal it and `iss` must name it.
    pub project_id: String,
    /// Emails admitted without a premium/admin claim (trimmed and lower-cased on use).
    pub allowed_emails: Vec<String>,
    /// JWKS endpoint; `None` uses Google's securetoken key set.
    pub jwks_url: Option<String>,
    /// Clock in epoch milliseconds; `None` uses the system clock.
    pub now: Option<Clock>,
    /// Default 3 600 000.
    pub jwks_ttl_ms: Option<i64>,
    /// Default 60.
    pub clock_skew_sec: Option<i64>,
}

impl fmt::Debug for FirebaseVerifierConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirebaseVerifierConfig")
            .field("project_id", &self.project_id)
            .field("allowed_emails", &self.allowed_emails)
            .field("jwks_url", &self.jwks_url)
            .field("jwks_ttl_ms", &self.jwks_ttl_ms)
            .field("clock_skew_sec", &self.clock_skew_sec)
            .finish_non_exhaustive()
    }
}

struct JwksCache {
    keys: HashMap<String, Value>,
    expires_at: i64,
    fetched_at: i64,
}

/// Fail-closed Firebase ID token verifier with a cached, rate-limited JWKS fetch.
pub struct FirebaseVerifier {
    project_id: String,
    allowed: Vec<String>,
    jwks_url: String,
    now: Clock,
    ttl_fallback: i64,
    skew_ms: i64,
    expected_iss: String,
    fetch: Box<dyn Fetch>,
    cache: Option<JwksCache>,
}

impl fmt::Debug for FirebaseVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirebaseVerifier")
            .field("project_id", &self.project_id)
            .field("allowed", &self.allowed)
            .field("jwks_url", &self.jwks_url)
            .field("ttl_fallback", &self.ttl_fallback)
            .field("skew_ms", &self.skew_ms)
            .field("cached", &self.cache.is_some())
            .finish_non_exhaustive()
    }
}

/// An unknown kid cannot hammer the JWKS endpoint more than once a minute.
const MIN_REFETCH_MS: i64 = 60 * 1000;

/// JS `String(v)` for a JSON value, for the `alg must be RS256` message.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => {
            crate::support::js_number(n.as_f64().unwrap_or(f64::NAN)).to_string()
        }
        Some(Value::Array(a)) => a
            .iter()
            .map(|e| {
                if e.is_null() {
                    String::new()
                } else {
                    js_string(Some(e))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn refuse(reason: impl Into<String>) -> AuthVerdict {
    AuthVerdict::Refused {
        code: 4401,
        reason: reason.into(),
    }
}

impl FirebaseVerifier {
    /// Build a verifier; `fetch` loads the JWKS. Allowlisted emails are trimmed, lower-cased and
    /// blanks dropped.
    pub fn new(cfg: FirebaseVerifierConfig, fetch: Box<dyn Fetch>) -> Self {
        let allowed = cfg
            .allowed_emails
            .iter()
            .map(|e| js_trim(e).to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        Self {
            expected_iss: format!("https://securetoken.google.com/{}", cfg.project_id),
            project_id: cfg.project_id,
            allowed,
            jwks_url: cfg
                .jwks_url
                .unwrap_or_else(|| GOOGLE_SECURETOKEN_JWKS.into()),
            now: cfg.now.unwrap_or_else(system_clock),
            ttl_fallback: cfg.jwks_ttl_ms.unwrap_or(60 * 60 * 1000),
            skew_ms: cfg.clock_skew_sec.unwrap_or(60) * 1000,
            fetch,
            cache: None,
        }
    }

    fn jwks(&mut self, kid: &str) -> Result<Option<Value>, String> {
        let t = (self.now)();
        if let Some(c) = &self.cache
            && (c.keys.contains_key(kid) || t < c.fetched_at + MIN_REFETCH_MS)
            && t < c.expires_at
        {
            return Ok(c.keys.get(kid).cloned());
        }
        let res = self.fetch.fetch(&HttpRequest::get(&self.jwks_url))?;
        if !res.ok() {
            return Err(format!("jwks fetch failed: {}", res.status));
        }
        let body: Value = serde_json::from_str(&res.body).map_err(|e| e.to_string())?;
        let mut keys = HashMap::new();
        if body.is_null() {
            return Err("null is not an object (evaluating 'body.keys')".into());
        }
        // `body.keys ?? []`: a non-array here throws in the TS iteration; treat it as a failure too.
        // A string iterates by character and none has a `kid`, so it adds nothing, like a missing list.
        match body.get("keys") {
            None | Some(Value::Null | Value::String(_)) => {}
            Some(Value::Array(a)) => {
                for k in a {
                    if k.is_null() {
                        return Err("null is not an object (evaluating 'k.kid')".into());
                    }
                    if let Some(kid) = k.get("kid").and_then(Value::as_str) {
                        keys.insert(kid.to_string(), k.clone());
                    }
                }
            }
            Some(_) => return Err("body.keys is not iterable".into()),
        }
        let ttl = res
            .header("cache-control")
            .and_then(max_age_secs)
            .map_or(self.ttl_fallback, |s| s.saturating_mul(1000));
        let found = keys.get(kid).cloned();
        self.cache = Some(JwksCache {
            keys,
            expires_at: t.saturating_add(ttl),
            fetched_at: t,
        });
        Ok(found)
    }

    /// Verify a token. Never panics; every failure path is a refusal, never a pass.
    pub fn verify(&mut self, token: &str) -> AuthVerdict {
        self.verify_inner(token)
            .unwrap_or_else(|e| refuse(format!("verification unavailable: {e}")))
    }

    fn verify_inner(&mut self, token: &str) -> Result<AuthVerdict, String> {
        let Some(jwt) = decode_jwt(token) else {
            return Ok(refuse("malformed token"));
        };
        if jwt.header.get("alg").and_then(Value::as_str) != Some("RS256") {
            return Ok(refuse(format!(
                "alg must be RS256, got {}",
                js_string(jwt.header.get("alg"))
            )));
        }
        let kid = match jwt.header.get("kid").and_then(Value::as_str) {
            Some(k) if !k.is_empty() => k.to_string(),
            _ => return Ok(refuse("token has no kid")),
        };

        let p = &jwt.payload;
        let t = (self.now)();
        let num_ms = |k: &str| p.get(k).and_then(Value::as_f64).map(|s| s * 1000.0);
        let exp_ms = num_ms("exp").unwrap_or(0.0);
        let iat_ms = num_ms("iat").unwrap_or(f64::INFINITY);
        let skew = js_ms(self.skew_ms);
        if exp_ms + skew <= js_ms(t) {
            return Ok(refuse("token expired"));
        }
        if iat_ms - skew > js_ms(t) {
            return Ok(refuse("token issued in the future"));
        }
        if p.get("aud").and_then(Value::as_str) != Some(self.project_id.as_str()) {
            return Ok(refuse("aud mismatch"));
        }
        if p.get("iss").and_then(Value::as_str) != Some(self.expected_iss.as_str()) {
            return Ok(refuse("iss mismatch"));
        }
        if p.get("email_verified") != Some(&Value::Bool(true)) {
            return Ok(refuse("email not verified"));
        }
        let provider = p
            .get("firebase")
            .and_then(|f| f.get("sign_in_provider"))
            .and_then(Value::as_str);
        if provider != Some("google.com") {
            return Ok(refuse("only Google sign-in is accepted"));
        }

        let Some(jwk) = self.jwks(&kid)? else {
            return Ok(refuse("unknown signing key"));
        };
        let key = import_jwk(&jwk)?;
        if key
            .verify(
                &RSA_PKCS1_2048_8192_SHA256,
                &jwt.signed_input,
                &jwt.signature,
            )
            .is_err()
        {
            return Ok(refuse("bad signature"));
        }
        Ok(admission_decision(p, &self.allowed))
    }
}

/// JS arithmetic on a millisecond count: TS holds these as `number`, so compare as `f64` too.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "TS keeps ms values as JS numbers; epoch ms stay far below 2^53, so the conversion is exact"
)]
fn js_ms(ms: i64) -> f64 {
    ms as f64
}

/// `max-age=(\d+)` anywhere in a Cache-Control value.
fn max_age_secs(cc: &str) -> Option<i64> {
    let i = cc.find("max-age=")? + "max-age=".len();
    let digits: String = cc[i..].chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        // The regex would keep scanning for a later occurrence.
        return max_age_secs(&cc[i..]);
    }
    Some(digits.parse().unwrap_or(i64::MAX / 1000))
}

/// WebCrypto-style JWK import for RSASSA-PKCS1-v1_5 / SHA-256 verification. `ring` only verifies 2048 to 8192 bit moduli; an empty `n` or `e` after stripping leading zeros is left for `ring` to reject.
fn import_jwk(jwk: &Value) -> Result<RsaPublicKeyComponents<Vec<u8>>, String> {
    let s = |k: &str| jwk.get(k).and_then(Value::as_str);
    if s("kty") != Some("RSA") {
        return Err("invalid JWK: kty must be RSA".into());
    }
    if s("alg").is_some_and(|a| a != "RS256") || s("use").is_some_and(|u| u != "sig") {
        return Err("invalid JWK: alg or use does not match".into());
    }
    // WebCrypto: the requested usage ("verify") must be allowed by `key_ops` when it is present.
    if let Some(ops) = jwk.get("key_ops")
        && !ops
            .as_array()
            .is_some_and(|o| o.iter().any(|x| x.as_str() == Some("verify")))
    {
        return Err("invalid JWK: key_ops does not allow verify".into());
    }
    let (Some(n), Some(e)) = (s("n"), s("e")) else {
        return Err("invalid JWK: missing n or e".into());
    };
    let b = |v: &str| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(v.trim_end_matches('='))
            .map(|mut d| {
                // ring wants a minimal big-endian integer: no leading zero bytes.
                d.drain(..d.iter().take_while(|&&x| x == 0).count());
                d
            })
            .map_err(|e| e.to_string())
    };
    Ok(RsaPublicKeyComponents { n: b(n)?, e: b(e)? })
}

/// The broker's auth gate: the token verifier plus the optional per-user limits from env.
pub struct RelayAuthGate {
    /// Verifies each connecting client's Firebase ID token.
    pub verifier: FirebaseVerifier,
    /// How long a new socket may stay unauthenticated, in ms; `None` uses the broker default (5000).
    pub deadline_ms: Option<f64>,
    /// Cap on rooms one user may hold open at once; `None` uses the broker default (4).
    pub max_rooms_per_user: Option<u32>,
    /// Cap on connects per user per minute; `None` uses the broker default (30).
    pub max_connects_per_minute: Option<u32>,
    /// How long a dropped host keeps its room claim, in ms; `None` uses the broker default (30000).
    pub reclaim_grace_ms: Option<f64>,
}

impl fmt::Debug for RelayAuthGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RelayAuthGate")
            .field("verifier", &self.verifier)
            .field("deadline_ms", &self.deadline_ms)
            .field("max_rooms_per_user", &self.max_rooms_per_user)
            .field("max_connects_per_minute", &self.max_connects_per_minute)
            .field("reclaim_grace_ms", &self.reclaim_grace_ms)
            .finish()
    }
}

/// Result of [`auth_from_env`]: the gate (or `None` for anonymous mode) and a one-line log summary.
#[derive(Debug)]
pub struct AuthFromEnv {
    /// The configured gate; `None` when `RELAY_AUTH` is off and clients join anonymously.
    pub auth: Option<RelayAuthGate>,
    /// Startup log line describing the auth mode.
    pub summary: String,
}

/// Display text equals the TS `Error.message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthEnvError(pub String);

impl fmt::Display for AuthEnvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AuthEnvError {}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "v is a positive whole number clamped to u32::MAX first, so the cast is exact; TS keeps the number"
)]
fn positive_int(v: f64) -> Option<u32> {
    (v.is_finite() && v.fract() == 0.0 && v > 0.0).then(|| v.min(f64::from(u32::MAX)) as u32)
}

/// Parse the standalone broker's auth env. Fail loud on a half-configured gate.
///
/// # Errors
///
/// Returns [`AuthEnvError`] when `RELAY_AUTH` is neither `firebase` nor `off`, or when it is
/// `firebase` without `RELAY_FIREBASE_PROJECT`.
pub fn auth_from_env<S: std::hash::BuildHasher>(
    env: &HashMap<String, String, S>,
    fetch: Box<dyn Fetch>,
) -> Result<AuthFromEnv, AuthEnvError> {
    let mode = js_trim(env.get("RELAY_AUTH").map_or("off", String::as_str)).to_lowercase();
    if mode == "off" || mode.is_empty() {
        return Ok(AuthFromEnv {
            auth: None,
            summary: "auth: anonymous (set RELAY_AUTH=firebase to require Google sign-in)".into(),
        });
    }
    if mode != "firebase" {
        return Err(AuthEnvError(format!(
            "RELAY_AUTH must be \"firebase\" or \"off\", got \"{mode}\""
        )));
    }
    let project_id = env
        .get("RELAY_FIREBASE_PROJECT")
        .map(|s| js_trim(s).to_string())
        .unwrap_or_default();
    if project_id.is_empty() {
        return Err(AuthEnvError(
            "RELAY_AUTH=firebase requires RELAY_FIREBASE_PROJECT".into(),
        ));
    }
    let allowed_emails: Vec<String> = env
        .get("RELAY_ALLOWED_EMAILS")
        .map_or("", String::as_str)
        .split(',')
        .map(|e| js_trim(e).to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let num = |k: &str| env.get(k).map_or(f64::NAN, |v| js_number_from_str(v));
    let deadline = num("RELAY_AUTH_DEADLINE_MS");
    let grace = match env.get("RELAY_RECLAIM_GRACE_MS") {
        Some(g) if !js_trim(g).is_empty() => js_number_from_str(g),
        _ => f64::NAN,
    };
    let jwks_url = env
        .get("RELAY_JWKS_URL")
        .map(|s| js_trim(s).to_string())
        .filter(|s| !s.is_empty());
    let n_emails = allowed_emails.len();
    let verifier = FirebaseVerifier::new(
        FirebaseVerifierConfig {
            project_id: project_id.clone(),
            allowed_emails,
            jwks_url,
            now: None,
            jwks_ttl_ms: None,
            clock_skew_sec: None,
        },
        fetch,
    );
    let auth = RelayAuthGate {
        verifier,
        deadline_ms: (deadline.is_finite() && deadline > 0.0).then_some(deadline),
        max_rooms_per_user: positive_int(num("RELAY_MAX_ROOMS_PER_USER")),
        max_connects_per_minute: positive_int(num("RELAY_MAX_CONNECTS_PER_MINUTE")),
        reclaim_grace_ms: (grace.is_finite() && grace >= 0.0).then_some(grace),
    };
    Ok(AuthFromEnv {
        auth: Some(auth),
        summary: format!(
            "auth: firebase (project {project_id}, {n_emails} allowlisted email{})",
            if n_emails == 1 { "" } else { "s" }
        ),
    })
}
