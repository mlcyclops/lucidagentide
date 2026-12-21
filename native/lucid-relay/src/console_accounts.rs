//! Lucid Meet password accounts (workspace ADR-0343, moved from the Python Meet console by ADR-0347): people accept
//! an emailed invite, choose a username and a password, and sign in from the Meet apps or the web page; every sign-in
//! answers a fresh one-time v3 invite (an `LMJ1:` code) made through the Meet relay's admin routes with the console's
//! own Meet device certificate. The public pages and API under `/meet/` keep the Meet console's wire byte for byte
//! (paths, JSON, status codes, sentences, headers, limits) so Hub, iPhone and Android need no change; admins manage
//! accounts under `/console/api/meet/accounts`. State is `meet-accounts.json` (the old state's account keys), the
//! settings live in console.json (`settings.meetAccounts`) and the device key, the App Store Connect key and the
//! download link secret are sealed. `lucid-relay console meet-accounts import` moves everything from the Meet console.
//!
//! IC-1a (MeetingHubaddon docs/identity/contract-ic1.md; byte layouts and checks in `console_cutover`): the console
//! reads each org's `identity_cutover` from the org policy it pinned (6.7), issues password proofs for self-merges
//! (`/meet/api/merge/proof`, 4.3) behind the merge release gates, serves the connect page (`/meet/connect`, 4.6),
//! refuses invites from the cutover's start and passwords after its end (6.3, 6.4), deletes a merged person's hash at
//! once and the unmerged ones 30 days after the end (D7, D8), sends the signer its signed, grow-only account set
//! (8.2), previews and sends bulk and explicit merges (5.3 to 5.6) and exports the accounts for the IdP (7.1, 7.2).
//! It signs no org policy.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Weak};
use std::time::{Duration, Instant};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use aws_lc_rs::{constant_time, hmac, pbkdf2};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use unicode_normalization::UnicodeNormalization;

use crate::codec::{b64u, sha256_hex};
use crate::console::{ApiError, Console, ConsoleReply, Done, Need, Out, Role, RouteSpec};
use crate::fleet_x509::{der, Curve, Key};
use crate::log::{Fields, Level};
use crate::meet_json::{dumps, dumps_compact, iso_date, iso_utc, printable, squash, str_or, truthy};
use crate::console_cutover as ic;
use crate::meet_org_policy::day_words;
use crate::meet_x509::{Cert, Crl};

type Obj = Map<String, Value>;
/// Unix seconds as a float (Python's time.time()); tests pass a fixed one.
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

pub const STATE_FILE: &str = "meet-accounts.json";
/// The relay's last signed relay directory (MR-1), for moving to the node that serves.
const RELAYS_FILE: &str = "meet-accounts-relays.json";
/// Sealed values (console_seal): the console's Meet device key (PEM), the App Store Connect key (.p8) and the
/// download link secret (raw bytes).
pub const SECRET_DEVICE_KEY: &str = "meet.accounts.relay-key";
pub const SECRET_ASC_KEY: &str = "meet.accounts.asc-key";
pub const SECRET_FILES: &str = "meet.accounts.files-secret";

const INVITE_TTL: f64 = 7.0 * 86400.0;
const ACCOUNT_BODY_MAX: i64 = 4096;
const ACCOUNT_LIMIT: usize = 10;
const ACCOUNT_WINDOW: f64 = 600.0;
/// RC-3: wrong passwords from one source that lock the account for that source.
const ACCOUNT_FAILURES: i64 = 5;
/// RC-3: wrong passwords from all sources together that lock the account everywhere.
const ACCOUNT_FAILURES_MAX: i64 = 25;
/// How long a lock lasts and how long a wrong password counts.
const ACCOUNT_LOCK: f64 = 900.0;
const ACCOUNT_DEVICES_MAX: usize = 5;
const ACCOUNT_BY: &str = "account-signin";
const ACCOUNT_REASON: &str = "approved by the console: password sign-in";
const ACCOUNT_LABEL_MAX: usize = 64;
const ACCOUNT_OFF: &str = "Password sign-in is off: import it with lucid-relay console meet-accounts import.";
/// DOD-1 2 (the signer's words): no password sign-in, invites or seeds in the government profile.
pub const GOVERNMENT_REFUSED: &str = "government profile: enroll with your smart card or your organization's sign-in";
const ACCOUNT_INVITE_SUBJECT: &str = "You're invited to Lucid Meet";
const ACCOUNT_RESET_SUBJECT: &str = "Lucid Meet: set a new password";
const AUTO_APPROVE_MAX: usize = 5;
const AUTO_APPROVE_EVERY: Duration = Duration::from_secs(20);
const AUTO_APPROVE_KINDS: [&str; 2] = ["enroll", "renew"];
const AUTO_APPROVE_BY: &str = "auto-approve";
const SIGNIN_WRONG: &str = "The username or password is wrong.";
const SIGNIN_SEEDS_KEEP: f64 = 2.0 * 86400.0;
const SIGNIN_PASS_DELAY: Duration = Duration::from_secs(5);
const LIMIT_WORDS: &str = "Too many attempts from this address. Wait a few minutes and try again.";
const PBKDF2_ITERATIONS: u32 = 600_000;
const PBKDF2_SALT: usize = 16;
const PBKDF2_BYTES: usize = 32;
const PASSWORD_MIN: usize = 12;
const PASSWORD_MAX: usize = 256;
/// Common passwords of 12 characters or more, refused outright (compared in lower case).
const PASSWORD_BLOCKLIST: [&str; 40] = [
    "123456789012", "1234567890123", "12345678901234", "123456789abc", "1q2w3e4r5t6y",
    "qwertyuiop12", "qwertyuiopas", "qwerty123456", "qwertyqwerty", "asdfghjkl123",
    "password1234", "password12345", "password123!", "passwordpassword", "password1234!",
    "iloveyou1234", "letmein12345", "welcome12345", "welcome123456", "changeme1234",
    "administrator", "admin1234567", "abc123456789", "abcdefghijkl", "aaaaaaaaaaaa",
    "lucidmeet123", "lucidmeet1234", "lucidmeeting", "trustno1trustno1", "football1234",
    "baseball1234", "superman1234", "sunshine1234", "princess1234", "monkey123456",
    "dragon123456", "starwars1234", "000000000000", "111111111111", "987654321098",
];
const MEET_DEVICE_DAYS: i64 = 30;
const MEET_KINDS: [&str; 3] = ["enroll", "seed", "renew"];
const DOWNLOAD_PLATFORMS: [(&str, &str); 2] = [("windows", "Windows"), ("macos", "Mac")];
const DOWNLOAD_DAYS: i64 = 7;
/// Where an invite email sends Android phones (the APK is not in the relay's release manifest).
const ANDROID_DOWNLOAD: &str = "https://lucidmeetinghub.com/#download";
/// Downloads per link (meet_downloads.CAP).
const DOWNLOAD_CAP: u32 = 3;
const MAIL_WIDTH: usize = 76;
const ASC_HOST: &str = "api.appstoreconnect.apple.com";
const ASC_AUDIENCE: &str = "appstoreconnect-v1";
const ASC_TOKEN_TTL: i64 = 1200;
const NET_TIMEOUT: f64 = 20.0;
/// Bytes of one relay answer, and of one App Store Connect answer, read at most.
const RELAY_MAX: usize = 8 * 1024 * 1024;
const ASC_MAX: usize = 1024 * 1024;
const PROOF_PREFIX: &str = "lucid-meet-proof/1|";
const CODE_PREFIX: &str = "LMJ1:";
const STORED_MAX: usize = 65_535;
/// The Meet console's headers on every public answer (its own CSP, not the Admin Console's).
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
const PUBLIC_HEADERS: [(&str, &str); 8] = [
    ("Content-Security-Policy", CSP),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Permissions-Policy", "camera=(), microphone=(), geolocation=()"),
    ("Strict-Transport-Security", "max-age=31536000"),
];
const JSON_TYPE: &str = "application/json; charset=utf-8";
const HTML: &[u8] = include_bytes!("../console/meet-account/account.html");
const JS: &[u8] = include_bytes!("../console/meet-account/account.js");
const CSS: &[u8] = include_bytes!("../console/meet-account/account.css");
/// Exactly these paths, no query string; one page for all three, account.js reads the mode from the path.
const PAGES: [(&str, &[u8], &str); 5] = [
    ("/meet/join", HTML, "text/html; charset=utf-8"),
    ("/meet/signin", HTML, "text/html; charset=utf-8"),
    (CONNECT_PAGE, HTML, "text/html; charset=utf-8"),
    ("/meet/static/account.js", JS, "text/javascript; charset=utf-8"),
    ("/meet/static/account.css", CSS, "text/css; charset=utf-8"),
];
/// IC-1 4.6: the web page that connects a password account to the organization's identity provider.
const CONNECT_PAGE: &str = "/meet/connect";
/// IC-1 4.3: the password proof; 4.6: what the connect and sign-in pages read of an open cutover.
const MERGE_PROOF: &str = "/meet/api/merge/proof";
const CONNECT_INFO: &str = "/meet/api/connect/info";
const PUBLIC_ROUTES: [&str; 5] = ["/meet/api/join/info", "/meet/api/join", "/meet/api/signin", MERGE_PROOF, CONNECT_INFO];

const fn admin_post(path: &'static str, action: &'static str, target: &'static str, keys: &'static [&'static str]) -> RouteSpec {
    RouteSpec { method: "POST", path, role: Role::Admin, action, target, stepup: false, need: Need::Any, security: false, keys, body_max: crate::console::BODY_MAX }
}

/// TH-1 5, 6: the console's own copy of the organization's brand, which the account pages read.
const BRAND_READ: &str = "/meet/api/brand";
const BRAND_LOGO: &str = "/meet/brand/logo";

/// The admin routes (after /console/api/), fleet console only; admins as the Meet console asked, no step-up. The TH-1
/// brand rows (the console's own copy for the account pages; the Branding page then sends the same change to each
/// Meeting Hub relay through the proxy) take a step-up like the relays' own `meet/brand` rows.
/// IC-1 5.3 to 5.6 and 7.1: the bulk merge and the export. The export takes a step-up, so it is a POST (the console
/// reads a step-up only from a POST body and audits only POSTs).
/// IC-1c 7.3: the push page's state, the dry run (the pasted credential in its body, no step-up: nothing is written at
/// the IdP) and the run (step-up).
pub static ROUTES: [RouteSpec; 18] = [
    RouteSpec { method: "GET", path: "meet/accounts/push", role: Role::Admin, action: "", target: "-", stepup: false, need: Need::Any, security: false, keys: &[], body_max: 0 },
    RouteSpec { method: "POST", path: "meet/accounts/push/plan", role: Role::Admin, action: "meet.account.push.plan", target: "provider", stepup: false, need: Need::Any, security: false, keys: &["org", "provider", "token"], body_max: 16_384 },
    RouteSpec { method: "POST", path: "meet/accounts/push/run", role: Role::Admin, action: "meet.account.push.run", target: "provider", stepup: true, need: Need::Any, security: false, keys: &["org", "provider", "plan_sha256"], body_max: 1024 },
    RouteSpec { method: "GET", path: "meet/accounts/merge/preview", role: Role::Admin, action: "", target: "-", stepup: false, need: Need::Any, security: false, keys: &[], body_max: 0 },
    RouteSpec { method: "POST", path: "meet/accounts/merge/approve", role: Role::Admin, action: "meet.account.merge.approve", target: "provider", stepup: true, need: Need::Any, security: false, keys: &["org", "provider", "snapshot", "count"], body_max: 4096 },
    RouteSpec { method: "POST", path: "meet/accounts/merge/link", role: Role::Admin, action: "meet.account.merge.link", target: "username", stepup: true, need: Need::Any, security: false, keys: &["org", "provider", "snapshot", "username", "sub"], body_max: 4096 },
    RouteSpec { method: "GET", path: "meet/accounts/merge/results", role: Role::Admin, action: "", target: "-", stepup: false, need: Need::Any, security: false, keys: &[], body_max: 0 },
    RouteSpec { method: "POST", path: "meet/accounts/export", role: Role::Admin, action: "meet.account.export", target: "format", stepup: true, need: Need::Any, security: false, keys: &["format", "which", "org"], body_max: 1024 },
    RouteSpec { method: "GET", path: "meet/accounts/brand", role: Role::Admin, action: "", target: "-", stepup: false, need: Need::Any, security: false, keys: &[], body_max: 0 },
    RouteSpec { method: "POST", path: "meet/accounts/brand", role: Role::Admin, action: "meet.brand.set", target: "-", stepup: true, need: Need::Any, security: false, keys: &crate::meet_brand::FIELD_KEYS, body_max: 4096 },
    RouteSpec { method: "POST", path: "meet/accounts/brand/logo", role: Role::Admin, action: "meet.brand.logo", target: "-", stepup: true, need: Need::Any, security: false, keys: &crate::meet_brand::LOGO_KEYS, body_max: crate::meet_brand::LOGO_BODY_MAX },
    RouteSpec { method: "POST", path: "meet/accounts/brand/reset", role: Role::Admin, action: "meet.brand.reset", target: "-", stepup: true, need: Need::Any, security: false, keys: &["reason"], body_max: 1024 },
    RouteSpec { method: "GET", path: "meet/accounts", role: Role::Admin, action: "", target: "-", stepup: false, need: Need::Any, security: false, keys: &[], body_max: 0 },
    admin_post("meet/accounts/invite", "meet.account.invite", "email", &["name", "email"]),
    admin_post("meet/accounts/reset", "meet.account.reset", "username", &["username"]),
    admin_post("meet/accounts/remove", "meet.account.remove", "username", &["username"]),
    admin_post("meet/accounts/approval", "meet.account.approval", "mode", &["mode"]),
    admin_post("meet/accounts/unlock", "meet.account.unlock", "username", &["username"]),
];

// ── Refusals ────────────────────────────────────────────────────────────────────────────────────────────────

/// A refusal with the Meet console's status and sentence; `state`: the state file failed (the public side then
/// answers its own 500 sentence).
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub message: String,
    pub retry_after: Option<i64>,
    pub state: bool,
    /// IC-1 4.3, 6.3, 6.4: the answer carries `use_sso: true` (the clients then offer "Sign in with <org>").
    pub use_sso: bool,
}

pub(crate) fn refuse(status: u16, message: impl Into<String>) -> Refusal {
    Refusal { status, message: message.into(), retry_after: None, state: false, use_sso: false }
}

/// A refusal whose clients switch to "Sign in with <org>".
fn refuse_sso(status: u16, message: impl Into<String>) -> Refusal {
    Refusal { use_sso: true, ..refuse(status, message) }
}

fn state_failed(why: impl Into<String>) -> Refusal {
    Refusal { state: true, ..refuse(500, why) }
}

impl Refusal {
    /// The Admin Console's refusal (its 8.3 code by status, the Meet console's sentence).
    fn api(self) -> ApiError {
        if self.state {
            return ApiError::of("write-failed");
        }
        let code = match self.status {
            400 | 403 => "invalid",
            404 => "not-found",
            409 => "exists",
            429 => "rate",
            _ => "relay-offline",
        };
        ApiError { status: self.status, code, message: self.message, retry_after: self.retry_after }
    }
}

// ── Settings ────────────────────────────────────────────────────────────────────────────────────────────────

/// The App Store Connect ids (the key itself is sealed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestFlightIds {
    pub key_id: String,
    pub issuer_id: String,
    pub group_id: String,
}

/// console.json `settings.meetAccounts`: the Meet console's settings this service needs, no secret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountSettings {
    /// The public origin the download gate forwards `/meet/` from; "" leaves password sign-in off.
    pub account_base: String,
    /// The gate's own address, the only peer whose X-Forwarded-For is believed ("" nobody's).
    pub account_proxy: String,
    pub relay_address: String,
    pub relay_port: u16,
    /// The relay's name as the console's identity (`console@` this name, an admin on the relays).
    pub relay_name: String,
    /// The name the console dials the relay by (the TLS server name its certificate is checked for); "" means
    /// `relay_name`. Lets the relay's public name change without changing who the console is.
    pub relay_server: String,
    /// The console's Meet device certificate and the Meet root (PEM; the device key is sealed).
    pub relay_cert_pem: String,
    pub relay_ca_pem: String,
    pub invite_server: String,
    pub invite_port: u16,
    pub invite_address: String,
    pub auto_approve: Vec<String>,
    pub testflight: Option<TestFlightIds>,
    pub files_base: String,
    /// Earlier values of `account_base` whose sign-in pages still post here (links already sent name them), accepted
    /// as an origin beside `account_base` while a rename settles; everything shown names `account_base` alone.
    pub base_aliases: Vec<String>,
}

impl AccountSettings {
    pub fn to_value(&self) -> Value {
        json!({
            "base": self.account_base,
            "proxy": self.account_proxy,
            "relayAddress": self.relay_address,
            "relayPort": self.relay_port,
            "relayName": self.relay_name,
            "relayServer": self.relay_server,
            "relayCertPem": self.relay_cert_pem,
            "relayCaPem": self.relay_ca_pem,
            "inviteServer": self.invite_server,
            "invitePort": self.invite_port,
            "inviteAddress": self.invite_address,
            "autoApprove": self.auto_approve,
            "testflight": self.testflight.as_ref().map(|t| json!({ "keyId": t.key_id, "issuerId": t.issuer_id, "groupId": t.group_id })),
            "filesBase": self.files_base,
            "baseAliases": self.base_aliases,
        })
    }

    pub fn from_value(v: &Value) -> Option<AccountSettings> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        let port = |k: &str| o.get(k).and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok());
        let testflight = match o.get("testflight") {
            None | Some(Value::Null) => None,
            Some(t) => Some(TestFlightIds { key_id: t.get("keyId")?.as_str()?.to_owned(), issuer_id: t.get("issuerId")?.as_str()?.to_owned(), group_id: t.get("groupId")?.as_str()?.to_owned() }),
        };
        let auto_approve = o.get("autoApprove")?.as_array()?.iter().map(|x| x.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()?;
        Some(AccountSettings {
            account_base: s("base")?,
            account_proxy: s("proxy")?,
            relay_address: s("relayAddress")?,
            relay_port: port("relayPort")?,
            relay_name: s("relayName")?,
            // optional: books written before it have none
            relay_server: s("relayServer").unwrap_or_default(),
            relay_cert_pem: s("relayCertPem")?,
            relay_ca_pem: s("relayCaPem")?,
            invite_server: s("inviteServer")?,
            invite_port: port("invitePort")?,
            invite_address: s("inviteAddress")?,
            auto_approve,
            testflight,
            files_base: s("filesBase")?,
            // optional: books written before the rename have none
            base_aliases: match o.get("baseAliases") {
                None | Some(Value::Null) => Vec::new(),
                Some(v) => v.as_array()?.iter().map(|x| x.as_str().and_then(|t| check_account_base(t).ok())).collect::<Option<Vec<_>>>()?,
            },
        })
    }

    fn enabled(&self) -> bool {
        !self.account_base.is_empty()
    }

    /// The console's own Meet address, `console@` the relay's name; "" when no relay name is set.
    pub fn console_email(&self) -> String {
        if self.relay_name.is_empty() { String::new() } else { format!("console@{}", self.relay_name.to_lowercase()) }
    }

    /// The name the console dials its relay by: `relay_server`, else `relay_name`.
    pub fn relay_server(&self) -> &str {
        if self.relay_server.is_empty() { &self.relay_name } else { &self.relay_server }
    }

    /// What a person types as the organization in the app: the public host and port.
    fn org(&self) -> String {
        self.account_base.trim_start_matches("https://").trim_end_matches('/').to_owned()
    }
}

// ── Usernames, passwords, people ────────────────────────────────────────────────────────────────────────────

fn username_ok(u: &str) -> bool {
    let b = u.as_bytes();
    (3..=32).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-'))
}

pub fn check_username(value: Option<&Value>) -> Result<String, Refusal> {
    let username = str_or(value).trim().to_lowercase();
    if !username_ok(&username) {
        return Err(refuse(400, "Choose a username of 3 to 32 letters, digits, dots, dashes or underscores, starting with a letter or a digit."));
    }
    Ok(username)
}

/// A password as typed, NFKC-normalized so the same characters typed on another keyboard match; never stripped.
fn password_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.nfkc().collect(),
        _ => String::new(),
    }
}

/// 12 to 256 characters, not the username or the email's name (nor holding them), not a common password.
pub fn check_password(value: Option<&Value>, username: &str, email: &str) -> Result<String, Refusal> {
    let password = password_text(value);
    if !(PASSWORD_MIN..=PASSWORD_MAX).contains(&password.chars().count()) {
        return Err(refuse(400, format!("Choose a password of {PASSWORD_MIN} to {PASSWORD_MAX} characters.")));
    }
    let low = password.to_lowercase();
    let local = email.split('@').next().unwrap_or("").to_lowercase();
    for part in [username.to_lowercase(), local] {
        if !part.is_empty() && (low == part || (part.chars().count() >= 3 && low.contains(&part))) {
            return Err(refuse(400, "The password must not contain your username or your email address."));
        }
    }
    let mut chars = low.chars();
    let first = chars.next();
    if PASSWORD_BLOCKLIST.contains(&low.as_str()) || chars.all(|c| Some(c) == first) {
        return Err(refuse(400, "That password is too common. Choose another one."));
    }
    Ok(password)
}

/// Standard base64 without padding (the Meet console's `_b64`).
fn b64_bare(data: &[u8]) -> String {
    crate::meet_json::b64(data).trim_end_matches('=').to_owned()
}

/// Strict standard base64, padding optional (`_unb64`).
fn unb64_bare(text: &str) -> Option<Vec<u8>> {
    let pad = (4 - text.len() % 4) % 4;
    crate::meet_json::b64_strict(&format!("{text}{}", "=".repeat(pad)))
}

fn pbkdf2_of(password: &str, salt: &[u8], rounds: NonZeroU32) -> [u8; PBKDF2_BYTES] {
    let mut out = [0u8; PBKDF2_BYTES];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, rounds, salt, password.as_bytes(), &mut out);
    out
}

/// `pbkdf2-sha256$<rounds>$<salt>$<hash>` (standard base64 without padding) of the NFKC password. Not
/// console_password's: that one pads its base64, and the imported hashes do not.
pub fn hash_with(password: &str, salt: &[u8], rounds: NonZeroU32) -> String {
    let text: String = password.nfkc().collect();
    format!("pbkdf2-sha256${}${}${}", rounds.get(), b64_bare(salt), b64_bare(&pbkdf2_of(&text, salt, rounds)))
}

fn hash_password(password: &str) -> Result<String, Refusal> {
    let salt = crate::console_auth::random(PBKDF2_SALT).ok_or_else(|| refuse(500, "The console could not draw random bytes."))?;
    Ok(hash_with(password, &salt, NonZeroU32::new(PBKDF2_ITERATIONS).unwrap_or(NonZeroU32::MIN)))
}

/// Whether `password` matches `stored` (constant-time). A missing or broken hash still costs one PBKDF2, so an
/// unknown username takes as long as a wrong password.
pub fn verify_password(password: Option<&Value>, stored: Option<&str>) -> bool {
    let raw = password_text(password);
    let parsed = stored.and_then(|s| {
        let parts: Vec<&str> = s.split('$').collect();
        let [scheme, rounds, salt, digest] = parts.as_slice() else { return None };
        let rounds: u32 = rounds.parse().ok()?;
        let (salt, digest) = (unb64_bare(salt)?, unb64_bare(digest)?);
        (*scheme == "pbkdf2-sha256" && (1000..=10_000_000).contains(&rounds) && !salt.is_empty() && digest.len() == PBKDF2_BYTES).then_some((NonZeroU32::new(rounds)?, salt, digest))
    });
    match parsed {
        Some((rounds, salt, digest)) => constant_time::verify_slices_are_equal(&pbkdf2_of(&raw, &salt, rounds), &digest).is_ok(),
        None => {
            let _ = pbkdf2_of(&raw, &[0u8; PBKDF2_SALT], NonZeroU32::new(PBKDF2_ITERATIONS).unwrap_or(NonZeroU32::MIN));
            false
        }
    }
}

/// A free username made from the email's name (`john.lopez`), or "" when none fits.
pub fn username_suggestion(email: &str, taken: &Obj) -> String {
    let local = email.split('@').next().unwrap_or("").to_lowercase();
    let mut base = String::new();
    let mut gap = false;
    for c in local.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
            if gap {
                base.push('.');
                gap = false;
            }
            base.push(c);
        } else {
            gap = true;
        }
    }
    if gap {
        base.push('.');
    }
    let base: String = base.trim_matches(|c| matches!(c, '.' | '_' | '-')).chars().take(28).collect();
    if base.is_empty() {
        return String::new();
    }
    let base = format!("{base:0<3}");
    if !username_ok(&base) {
        return String::new();
    }
    (0..100).map(|n| if n == 0 { base.clone() } else { format!("{base}{}", n + 1) }).find(|name| username_ok(name) && !taken.contains_key(name)).unwrap_or_default()
}

/// `[^@\s]{1,64}@[A-Za-z0-9.-]{1,190}\.[A-Za-z]{2,24}` (the Meet console's `_EMAIL`).
fn email_ok(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else { return false };
    let Some((head, tld)) = domain.rsplit_once('.') else { return false };
    (1..=64).contains(&local.chars().count())
        && !local.chars().any(char::is_whitespace)
        && (1..=190).contains(&head.len())
        && head.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && (2..=24).contains(&tld.len())
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

fn label_ok(l: &str) -> bool {
    let b = l.as_bytes();
    (1..=63).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b[b.len() - 1].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

/// One plain address: a dot-atom local part and a DNS domain (the Meet console's `_ADDRESS`).
fn address_ok(s: &str) -> bool {
    const ATEXT: &[u8] = b"!#$%&'*+/=?^_`{|}~-";
    let Some((local, domain)) = s.split_once('@') else { return false };
    let Some((labels, tld)) = domain.rsplit_once('.') else { return false };
    local.split('.').all(|a| !a.is_empty() && a.bytes().all(|c| c.is_ascii_alphanumeric() || ATEXT.contains(&c)))
        && labels.split('.').all(label_ok)
        && (2..=24).contains(&tld.len())
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

/// The person an invite names: the name squashed (1 to 64 printable), the email lower-case.
pub fn check_person(name: Option<&Value>, email: Option<&Value>) -> Result<(String, String), Refusal> {
    let name = squash(&str_or(name));
    let email = str_or(email).trim().to_lowercase();
    if name.is_empty() || name.chars().count() > 64 || !printable(&name) {
        return Err(refuse(400, "Type the person's name (up to 64 characters)."));
    }
    if !email_ok(&email) {
        return Err(refuse(400, "Type a valid email address."));
    }
    Ok((name, email))
}

/// console.json `account_base` as browsers write an origin: `https://host` or `https://host:port` (lower case, no
/// port 443, no path); "" stays "".
pub fn check_account_base(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    let bad = || "account_base must be https://host or https://host:port (no path)".to_owned();
    let rest = text.strip_prefix("https://").ok_or_else(bad)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '?', '#', '@']) {
        return Err(bad());
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(bad)?)),
        None => (rest, None),
    };
    let host = host.to_lowercase();
    if !host.split('.').all(label_ok) {
        return Err(bad());
    }
    Ok(match port {
        Some(p) if p != 443 => format!("https://{host}:{p}"),
        _ => format!("https://{host}"),
    })
}

// ── Invite codes (LMJ1) ─────────────────────────────────────────────────────────────────────────────────────

/// A raw DEFLATE stream of stored blocks (RFC 1951 3.2.4: BFINAL, BTYPE 00, LEN, NLEN, at most 65535 bytes each).
/// Every inflater reads it; no compression crate needed.
pub fn deflate_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 5 * (data.len() / STORED_MAX + 1));
    let mut chunks = data.chunks(STORED_MAX).peekable();
    if chunks.peek().is_none() {
        return vec![0x01, 0x00, 0x00, 0xff, 0xff];
    }
    while let Some(chunk) = chunks.next() {
        let len = chunk.len() as u16;
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out
}

/// `LMJ1:` + base64url (no padding) of the raw DEFLATE of the compact JSON (meet_pki.encode_code).
pub fn encode_code(doc: &Value) -> String {
    format!("{CODE_PREFIX}{}", b64u(&deflate_stored(dumps_compact(doc).as_bytes())))
}

// ── PKI: the seed request, proofs, the invite document ──────────────────────────────────────────────────────

const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
const OID_EMAIL: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01];
const OID_EXT_REQ: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x0e];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    der(0x30, &parts.concat())
}

fn oid(o: &[u8]) -> Vec<u8> {
    der(0x06, o)
}

/// meet_pki.seed_csr: subject CN (UTF8String) and emailAddress (IA5String), each its own RDN; the RFC 822 name in
/// a non-critical subjectAltName; ecdsa-with-SHA256 by the seed key.
pub fn seed_csr(key: &Key, name: &str, email: &str) -> Result<Vec<u8>, String> {
    let (name, email) = (name.trim(), email.trim().to_lowercase());
    if name.is_empty() || !email.contains('@') {
        return Err("a participant needs a name and an email address".into());
    }
    let rdn = |o: &[u8], tag: u8, v: &str| der(0x31, &seq(&[oid(o), der(tag, v.as_bytes())]));
    let subject = seq(&[rdn(OID_CN, 0x0c, name), rdn(OID_EMAIL, 0x16, &email)]);
    let san = seq(&[oid(OID_SAN), der(0x04, &seq(&[der(0x81, email.as_bytes())]))]);
    let attrs = der(0xa0, &seq(&[oid(OID_EXT_REQ), der(0x31, &seq(&[san]))]));
    let info = seq(&[der(0x02, &[0]), subject, key.spki(), attrs]);
    Ok(crate::fleet_x509::signed_p256(&info, &key.sign(&info)?))
}

/// `"lucid-meet-proof/1|" + op + "|" + sha256_hex(subject) + "|" + ts`.
pub fn proof_bytes(op: &str, subject: &[u8], ts: i64) -> Vec<u8> {
    format!("{PROOF_PREFIX}{op}|{}|{ts}", sha256_hex(subject)).into_bytes()
}

/// (base64 DER ECDSA signature of `proof_bytes`, ts).
fn make_proof(key: &Key, op: &str, subject: &[u8], ts: i64) -> Result<(String, i64), Refusal> {
    let sig = key.sign(&proof_bytes(op, subject, ts)).map_err(|_| refuse(502, "The console's device key cannot sign."))?;
    Ok((crate::meet_json::b64(&sig), ts))
}

fn approve_subject(kind: &str, id: &str, csr_sha256: &str, decision: &str) -> Vec<u8> {
    [kind, id, &csr_sha256.to_lowercase(), decision].join("|").into_bytes()
}

fn pem(label: &str, der_bytes: &[u8]) -> String {
    let b = crate::meet_json::b64(der_bytes);
    let lines: Vec<&str> = b.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

/// A certificate as read and as received (DER).
struct Held {
    cert: Cert,
    der: Vec<u8>,
}

fn certs_of(text: &str) -> Option<Vec<Held>> {
    crate::meet_x509::pem_blocks(text.as_bytes(), "CERTIFICATE").into_iter().map(|(_, d)| Cert::from_der(&d).map(|cert| Held { cert, der: d })).collect()
}

/// The device key from its PEM (PKCS#8 or SEC1).
fn device_key_of(pem_text: &str) -> Option<Key> {
    let blocks = crate::der::pem_blocks(pem_text, "PRIVATE KEY").into_iter().chain(crate::der::pem_blocks(pem_text, "EC PRIVATE KEY"));
    blocks.into_iter().find_map(|d| Key::from_private_der(Curve::P256, &d).ok())
}

// ── The Meet relay over mutual TLS ─────────────────────────────────────────────────────────────────────────

/// One request to the relay: (status, the answer's JSON object or {}). Tests put a fake relay here.
pub trait RelayTransport: Send + Sync {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), Refusal>;
    /// A GET whose answer is not JSON (`/v1/crl`): (status, body).
    fn get_bytes(&self, path: &str) -> Result<(u16, Vec<u8>), Refusal> {
        let _ = path;
        Err(refuse(502, "The relay cannot be reached."))
    }
}

/// The relay at `address:port`, its certificate checked for `name` against the Meet root, the console's device
/// certificate as the client.
struct MtlsRelay {
    tls: Arc<rustls::ClientConfig>,
    address: String,
    port: u16,
    name: String,
}

fn relay_tls(cert_pem: &str, key_pem: &str, ca_pem: &str) -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore::empty();
    for c in rustls_pemfile::certs(&mut ca_pem.as_bytes()) {
        roots.add(c.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    let certs = rustls_pemfile::certs(&mut cert_pem.as_bytes()).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    let key = rustls_pemfile::private_key(&mut key_pem.as_bytes()).map_err(|e| e.to_string())?.ok_or("no private key")?;
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(crate::server::provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_client_auth_cert(certs, key)
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(cfg))
}

fn json_object(raw: &[u8]) -> Option<Value> {
    let v: Value = if raw.is_empty() { Value::Object(Obj::new()) } else { serde_json::from_slice(raw).ok()? };
    Some(if v.is_object() { v } else { Value::Object(Obj::new()) })
}

impl RelayTransport for MtlsRelay {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), Refusal> {
        let payload = body.map(|b| dumps(b).into_bytes());
        let mut headers = vec![("Accept", "application/json".to_owned())];
        if payload.is_some() {
            headers.push(("Content-Type", "application/json".to_owned()));
        }
        let r = crate::meet_tls::https_request_via(&self.tls, &self.address, &self.name, self.port, NET_TIMEOUT, method, path, &headers, payload.as_deref(), &|_| Ok(()), RELAY_MAX);
        let r = r.map_err(|e| refuse(502, format!("The relay cannot be reached ({}).", e.unwrap_or_else(|m| m))))?;
        let data = json_object(&r.body).ok_or_else(|| refuse(502, "The relay did not answer JSON."))?;
        Ok((r.status, data))
    }

    fn get_bytes(&self, path: &str) -> Result<(u16, Vec<u8>), Refusal> {
        let headers = [("Accept", "*/*".to_owned())];
        let r = crate::meet_tls::https_request_via(&self.tls, &self.address, &self.name, self.port, NET_TIMEOUT, "GET", path, &headers, None, &|_| Ok(()), RELAY_MAX);
        let r = r.map_err(|e| refuse(502, format!("The relay cannot be reached ({}).", e.unwrap_or_else(|m| m))))?;
        Ok((r.status, r.body))
    }
}

/// Opens a transport to another node of the relay's cluster, as the signed relay directory names it. Tests put
/// fakes here.
pub type NodeOpener = Box<dyn Fn(&crate::meet_relays::Route) -> Box<dyn RelayTransport> + Send + Sync>;

/// RelayClient.admin: the presence session the admin routes need (hello again on 410). MR-1: when the node in use
/// stops serving (it answers as a standby or fenced node, or does not answer), the console moves to the node the
/// relay's signed directory names that does serve, and stays there until that one stops serving in turn.
struct Relay {
    /// The relay console.json names (`relay_name` at `relay_address`).
    home: Arc<dyn RelayTransport>,
    home_name: String,
    open: Option<NodeOpener>,
    /// The Meet root (DER) the directory must be signed by.
    root_der: Vec<u8>,
    /// The last directory that verified, kept on disk so a console started while its relay is down still moves.
    held_path: PathBuf,
    held: Mutex<Option<Value>>,
    /// The node in use: (its TLS name, its transport).
    using: Mutex<(String, Arc<dyn RelayTransport>)>,
    /// One move at a time.
    moving: Mutex<()>,
    session: Mutex<String>,
    /// The root-signed signer policy the relay's last `hello` carried (DOD-1 1), unchecked; Null before one.
    signer_policy: Mutex<Value>,
}

/// Why an admin call stopped: the node in use does not serve, so another may (the refusal, the active node's id
/// when the node named it, whether the node answered at all); or a refusal to pass on.
enum Stop {
    NotServing(Refusal, Option<String>, bool),
    Refused(Refusal),
}

/// The transport's answer, or `Stop::NotServing` for no answer or a standby or fenced node's answer.
fn answer_of(r: Result<(u16, Value), Refusal>) -> Result<(u16, Value), Stop> {
    match r {
        Err(e) => Err(Stop::NotServing(e, None, false)),
        Ok((503, data)) if matches!(data.get("code").and_then(Value::as_str), Some("standby" | "fenced")) => {
            let active = data.get("active").and_then(Value::as_str).map(str::to_owned);
            Err(Stop::NotServing(relay_checked(503, data).err().unwrap_or_else(|| refuse(502, "The relay does not serve.")), active, true))
        }
        Ok(answer) => Ok(answer),
    }
}

fn relay_checked(status: u16, data: Value) -> Result<Value, Refusal> {
    if status == 200 {
        return Ok(data);
    }
    let text: String = match data.get("error") {
        Some(e) if truthy(Some(e)) => crate::meet_json::py_str(e),
        _ => format!("status {status}"),
    }
    .chars()
    .take(300)
    .collect();
    Err(match status {
        400 | 404 | 409 => refuse(status, format!("The relay refused: {text}")),
        501 => refuse(503, format!("The relay says: {text}")),
        _ => refuse(502, format!("The relay refused ({status}): {text}")),
    })
}

/// urllib.parse.quote with `safe`.
fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl Relay {
    fn new(home: Box<dyn RelayTransport>, home_name: &str, open: Option<NodeOpener>, root_der: Vec<u8>, held_path: PathBuf) -> Relay {
        let home: Arc<dyn RelayTransport> = Arc::from(home);
        let held = std::fs::read(&held_path).ok().and_then(|raw| serde_json::from_slice::<Value>(&raw).ok()).filter(Value::is_object);
        Relay {
            using: Mutex::new((home_name.to_owned(), home.clone())),
            home,
            home_name: home_name.to_owned(),
            open,
            root_der,
            held_path,
            held: Mutex::new(held),
            moving: Mutex::new(()),
            session: Mutex::new(String::new()),
            signer_policy: Mutex::new(Value::Null),
        }
    }

    fn using(&self) -> (String, Arc<dyn RelayTransport>) {
        self.using.lock().clone()
    }

    fn hello(&self, t: &dyn RelayTransport, warn: &dyn Fn()) -> Result<String, Stop> {
        let mut session = self.session.lock();
        if session.is_empty() {
            let (status, data) = answer_of(t.call("POST", "/v1/hello", Some(&json!({}))))?;
            let data = relay_checked(status, data).map_err(Stop::Refused)?;
            *self.signer_policy.lock() = data.get("signer_policy").cloned().unwrap_or(Value::Null);
            *session = str_or(data.get("session"));
            if session.is_empty() {
                return Err(Stop::Refused(refuse(502, "The relay did not open a session.")));
            }
            if !truthy(data.get("admin")) {
                warn();
            }
        }
        Ok(session.clone())
    }

    /// One admin call on the node in use; when that node does not serve, once more on the node that does.
    fn admin(&self, method: &str, path: &str, body: Option<Value>, now: i64, warn: &dyn Fn()) -> Result<Value, Refusal> {
        let (name, t) = self.using();
        match self.admin_on(&*t, method, path, &body, warn) {
            Ok(v) => Ok(v),
            Err(Stop::Refused(e)) => Err(e),
            Err(Stop::NotServing(first, active, answered)) => {
                if !self.move_on(&name, active.as_deref(), answered, now) {
                    return Err(first);
                }
                let (_, t) = self.using();
                self.admin_on(&*t, method, path, &body, warn).map_err(|stop| match stop {
                    Stop::NotServing(e, ..) | Stop::Refused(e) => e,
                })
            }
        }
    }

    fn admin_on(&self, t: &dyn RelayTransport, method: &str, path: &str, body: &Option<Value>, warn: &dyn Fn()) -> Result<Value, Stop> {
        for attempt in 0..2 {
            let session = self.hello(t, warn)?;
            let (status, data) = answer_of(if method == "GET" {
                let sep = if path.contains('?') { '&' } else { '?' };
                t.call("GET", &format!("{path}{sep}session={}", quote(&session, "/")), None)
            } else {
                let mut b = body.clone().and_then(|b| b.as_object().cloned()).unwrap_or_default();
                b.insert("session".into(), Value::from(session.clone()));
                t.call("POST", path, Some(&Value::Object(b)))
            })?;
            if status == 410 && attempt == 0 {
                let mut s = self.session.lock();
                if *s == session {
                    s.clear();
                }
                continue;
            }
            return relay_checked(status, data).map_err(Stop::Refused);
        }
        Err(Stop::Refused(refuse(502, "The relay keeps ending the console's session.")))
    }

    /// Moves off the node named `from` to one that serves: the active node the refusal named first, then by the
    /// directory's priority. A node that answered is asked for the directory (a standby serves it); one that did not
    /// is not waited on again and the held directory is used. True when the node in use serves (another call may
    /// have moved already).
    fn move_on(&self, from: &str, active: Option<&str>, answered: bool, now: i64) -> bool {
        let _one = self.moving.lock();
        if self.using.lock().0 != from {
            return true;
        }
        let asked = if answered { self.directory(now).ok() } else { None };
        let wire = asked.or_else(|| self.held.lock().clone().filter(|w| crate::meet_relays::verify(w, &self.root_der, None, now).is_ok()));
        let mut routes: Vec<_> = wire.map(|w| crate::meet_relays::routes(&w)).unwrap_or_default().into_iter().filter(|r| r.server != from).collect();
        routes.sort_by_key(|r| (Some(r.id.as_str()) != active, r.priority));
        for r in routes {
            let t: Arc<dyn RelayTransport> = if r.server == self.home_name {
                self.home.clone()
            } else if let Some(open) = &self.open {
                Arc::from(open(&r))
            } else {
                continue;
            };
            let Ok((200, data)) = t.call("POST", "/v1/hello", Some(&json!({}))) else { continue };
            let session = str_or(data.get("session"));
            if session.is_empty() {
                continue;
            }
            *self.session.lock() = session;
            *self.using.lock() = (r.server, t);
            return true;
        }
        false
    }

    /// The revocation lists the node in use checks client certificates against (`GET /v1/crl`: the root's, then the
    /// signer's), unchecked; empty when it holds none or cannot be asked.
    fn crls(&self) -> Vec<Crl> {
        let (_, t) = self.using();
        match t.get_bytes("/v1/crl") {
            Ok((200, body)) => crate::ai_gateway::crls_of(&body),
            _ => Vec::new(),
        }
    }

    /// The signed relay directory of the node in use, verified against the Meet root and held (memory and disk).
    /// Err "none" when the node holds none or cannot be asked, else the verify code.
    fn directory(&self, now: i64) -> Result<Value, &'static str> {
        let (_, t) = self.using();
        let (status, answer) = t.call("GET", "/v1/relays", None).map_err(|_| "none")?;
        let wire = answer.get("directory").filter(|w| status == 200 && w.is_object()).ok_or("none")?;
        crate::meet_relays::verify(wire, &self.root_der, None, now)?;
        let mut held = self.held.lock();
        if held.as_ref() != Some(wire) {
            *held = Some(wire.clone());
            // The file only spares a console started while its relay is down; memory holds the directory either way.
            let _ = crate::store::write_private(&self.held_path, dumps(wire).as_bytes());
        }
        Ok(wire.clone())
    }
}

// ── TestFlight (the App Store Connect API) ──────────────────────────────────────────────────────────────────

/// One request to App Store Connect: (status, body), Err the failure's class name. Tests put a fake here.
pub trait AscTransport: Send + Sync {
    fn send(&self, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Vec<u8>), String>;
}

struct AppleHttps {
    tls: Arc<rustls::ClientConfig>,
}

impl AscTransport for AppleHttps {
    fn send(&self, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Result<(u16, Vec<u8>), String> {
        let body = (!body.is_empty()).then_some(body);
        crate::meet_tls::https_request_via(&self.tls, ASC_HOST, ASC_HOST, 443, NET_TIMEOUT, method, path, headers, body, &|_| Ok(()), ASC_MAX).map(|r| (r.status, r.body)).map_err(|e| e.unwrap_or_else(|m| m))
    }
}

/// Adds an invitee to the external TestFlight group, so Apple emails them the TestFlight invitation. Each request
/// carries a fresh ES256 token (JOSE r||s signature) made with the sealed `.p8`.
pub struct TestFlight {
    ids: TestFlightIds,
    /// None when the sealed `.p8` is not a P-256 key (every add then says so).
    key: Option<EcdsaKeyPair>,
    transport: Box<dyn AscTransport>,
}

/// urllib.parse.urlencode of pairs (quote_plus, nothing safe).
fn urlencode(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", quote(k, " ").replace(' ', "+"), quote(v, " ").replace(' ', "+"))).collect::<Vec<_>>().join("&")
}

/// One printable line (meet_console.clean_line): controls dropped, whitespace squashed.
fn clean_line(s: &str) -> String {
    squash(&s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>())
}

impl TestFlight {
    pub fn new(ids: TestFlightIds, p8_pem: &[u8], transport: Box<dyn AscTransport>) -> TestFlight {
        let text = String::from_utf8_lossy(p8_pem);
        let key = crate::der::pem_blocks(&text, "PRIVATE KEY").into_iter().find_map(|d| EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &d).ok());
        TestFlight { ids, key, transport }
    }

    /// The API token: header `alg, kid, typ`, claims `iss, iat, exp, aud`.
    fn token(&self, now: i64) -> Result<String, Refusal> {
        let key = self.key.as_ref().ok_or_else(|| refuse(502, "The App Store Connect key (asc.p8) is not a P-256 private key."))?;
        let head = json!({ "alg": "ES256", "kid": self.ids.key_id, "typ": "JWT" });
        let claims = json!({ "iss": self.ids.issuer_id, "iat": now, "exp": now + ASC_TOKEN_TTL, "aud": ASC_AUDIENCE });
        let signing = format!("{}.{}", b64u(dumps_compact(&head).as_bytes()), b64u(dumps_compact(&claims).as_bytes()));
        let sig = key.sign(&SystemRandom::new(), signing.as_bytes()).map_err(|_| refuse(502, "The App Store Connect key cannot sign."))?;
        Ok(format!("{signing}.{}", b64u(sig.as_ref())))
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>, now: i64) -> Result<(u16, Value), Refusal> {
        let mut headers = vec![("Authorization", format!("Bearer {}", self.token(now)?)), ("Accept", "application/json".to_owned())];
        let raw = body.map(|b| dumps_compact(&b).into_bytes()).unwrap_or_default();
        if !raw.is_empty() {
            headers.push(("Content-Type", "application/json".to_owned()));
        }
        let (status, answer) = self.transport.send(method, path, &headers, &raw).map_err(|class| refuse(502, format!("App Store Connect cannot be reached ({class}).")))?;
        Ok((status, json_object(&answer).unwrap_or_else(|| Value::Object(Obj::new()))))
    }

    fn refused(what: &str, status: u16, data: &Value) -> Refusal {
        let detail = data.get("errors").and_then(Value::as_array).and_then(|e| e.first()).and_then(|e| e.get("detail")).map(|d| str_or(Some(d))).unwrap_or_default();
        let detail: String = clean_line(&detail).chars().take(300).collect();
        refuse(502, format!("App Store Connect refused {what} (HTTP {status}){}", if detail.is_empty() { ".".to_owned() } else { format!(": {detail}") }))
    }

    /// The person as an external tester in the group: "added", "exists" (Apple's 409: a tester already, then added
    /// to the group, a no-op when they are in it), or a refusal.
    pub fn add(&self, email: &str, first: &str, last: &str, now: i64) -> Result<&'static str, Refusal> {
        let group = self.ids.group_id.as_str();
        let mut person = json!({ "email": email, "firstName": first });
        if !last.is_empty() {
            person["lastName"] = Value::from(last);
        }
        let body = json!({ "data": { "type": "betaTesters", "attributes": person, "relationships": { "betaGroups": { "data": [{ "type": "betaGroups", "id": group }] } } } });
        let (status, data) = self.call("POST", "/v1/betaTesters", Some(body), now)?;
        if status == 201 {
            return Ok("added");
        }
        if status != 409 {
            return Err(TestFlight::refused("the TestFlight tester", status, &data));
        }
        let conflict = data;
        let (status, data) = self.call("GET", &format!("/v1/betaTesters?{}", urlencode(&[("filter[email]", email), ("limit", "1")])), None, now)?;
        if status != 200 {
            return Err(TestFlight::refused("the TestFlight tester lookup", status, &data));
        }
        let tester = data.get("data").and_then(Value::as_array).and_then(|d| d.first()).and_then(|t| t.get("id")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        let Some(tester) = tester else { return Err(TestFlight::refused("the TestFlight tester", 409, &conflict)) };
        let (status, data) = self.call("POST", &format!("/v1/betaGroups/{group}/relationships/betaTesters"), Some(json!({ "data": [{ "type": "betaTesters", "id": tester }] })), now)?;
        if status != 204 {
            return Err(TestFlight::refused("adding the tester to the TestFlight group", status, &data));
        }
        Ok("exists")
    }
}

// ── Download links (meet_downloads' token format) ───────────────────────────────────────────────────────────

fn file_name_ok(n: &str) -> bool {
    let b = n.as_bytes();
    (1..=128).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-'))
}

/// One link's token: `name` for `who` until `expires`, a fresh nonce unless given.
pub fn mint(secret: &[u8], name: &str, who: &str, expires: i64, nonce: &str) -> Option<String> {
    let who = who.trim();
    if !file_name_ok(name) || who.is_empty() || who.chars().count() > 254 || !printable(who) || nonce.len() != 16 || !nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let payload = dumps_compact(&json!({ "f": name, "w": who, "e": expires, "n": nonce }));
    let mac = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, secret), payload.as_bytes());
    Some(format!("{}.{}", b64u(payload.as_bytes()), b64u(mac.as_ref())))
}

/// `<base>/d/<token>`.
fn download_link(base: &str, token: &str) -> Option<String> {
    let base = base.trim().trim_end_matches('/');
    let host = base.strip_prefix("https://")?;
    let (h, p) = host.split_once(':').unwrap_or((host, "1"));
    let ok = !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') && (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| format!("{base}/d/{token}"))
}

// ── Email texts ─────────────────────────────────────────────────────────────────────────────────────────────

/// textwrap.wrap(text, 76, initial_indent=first, subsequent_indent=rest, no long-word or hyphen breaks).
fn wrapped(text: &str, first: &str, rest: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let (mut indent, mut cur, mut len) = (first, String::new(), 0usize);
    for word in text.split_whitespace() {
        let n = word.chars().count();
        let width = MAIL_WIDTH.saturating_sub(indent.chars().count());
        if len == 0 {
            cur.push_str(word);
            len = n;
        } else if len + 1 + n <= width {
            cur.push(' ');
            cur.push_str(word);
            len += 1 + n;
        } else {
            lines.push(format!("{indent}{cur}"));
            indent = rest;
            cur = word.to_owned();
            len = n;
        }
    }
    if len > 0 {
        lines.push(format!("{indent}{cur}"));
    }
    lines
}

fn wrap(text: &str) -> Vec<String> {
    wrapped(text, "", "")
}

fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// One download link of an invite.
#[derive(Clone, Debug)]
pub struct DownloadLink {
    pub platform: &'static str,
    pub label: &'static str,
    pub name: String,
    pub url: String,
    pub expires: i64,
}

fn signin_steps(base: &str, org: &str) -> Vec<String> {
    let mut lines = wrap(&format!("Open Lucid Meet, choose Sign in, enter organization {org}, your username and password."));
    lines.push(String::new());
    lines.extend(wrap("If your Lucid Meet has no Sign in button yet: sign in at the address below and paste the code it shows into Lucid Meet (Paste invite code on a phone, the invite code box on a computer)."));
    lines.extend([String::new(), format!("{base}/meet/signin")]);
    lines
}

/// The email of an account invite (the Meet console's `account_invite_text`).
pub fn account_invite_text(name: &str, link: &str, expires: f64, links: &[DownloadLink], testflight: bool, base: &str, org: &str) -> String {
    let mut lines = vec![format!("Hi {},", first_name(name)), String::new()];
    lines.extend(wrap(&format!("You are invited to Lucid Meet. Open this link to accept and choose your username and password. It works once, until {}:", iso_date(expires as i64))));
    lines.extend([String::new(), link.to_owned(), String::new(), String::new(), "YOUR COMPUTER".into(), String::new()]);
    if links.is_empty() {
        lines.extend(wrap("Install Lucid Meeting Hub. Reply to this email and I send you a download link."));
    } else {
        lines.extend(wrap("Download Lucid Meeting Hub with your own link below and install it."));
        for item in links {
            lines.push(String::new());
            lines.extend(wrapped(&format!("{} ({}):", item.label, item.name), "   ", "   "));
            lines.push(item.url.clone());
        }
        let until = iso_date(links.iter().map(|x| x.expires).min().unwrap_or(0));
        lines.push(String::new());
        lines.extend(wrap(&format!("Each link works {DOWNLOAD_CAP} times, until {until}. The first click may show \"Your download is being prepared\" for a minute or two while the download server starts; that page refreshes by itself.")));
    }
    lines.extend([String::new(), String::new(), "YOUR IPHONE".into(), String::new()]);
    if testflight {
        lines.extend(wrap("Apple emails you a separate invitation to test Lucid Meet in TestFlight. Open it on your iPhone, install TestFlight if asked, then install Lucid Meet from it."));
    } else {
        lines.extend(wrap("Install Lucid Meet from TestFlight. If you do not have the TestFlight invitation from Apple yet, reply to this email."));
    }
    lines.extend([String::new(), String::new(), "YOUR ANDROID PHONE".into(), String::new()]);
    lines.extend(wrap(&format!("Download Lucid Meet for Android from {ANDROID_DOWNLOAD} on your phone, open the file and allow the install.")));
    lines.extend([String::new(), String::new(), "SIGN IN".into(), String::new()]);
    lines.extend(signin_steps(base, org));
    lines.push(String::new());
    lines.extend(wrap("A new device may wait until an administrator approves it."));
    lines.push(String::new());
    lines.join("\n")
}

/// The email of a password reset (the Meet console's `account_reset_text`).
pub fn account_reset_text(name: &str, username: &str, link: &str, expires: f64, base: &str, org: &str) -> String {
    let mut lines = vec![format!("Hi {},", first_name(name)), String::new()];
    lines.extend(wrap(&format!("Open this link to set a new password for Lucid Meet. Your username stays {username}. The link works once, until {}:", iso_date(expires as i64))));
    lines.extend([String::new(), link.to_owned(), String::new()]);
    lines.extend(wrap("Your old password stops working once you set the new one. If you did not ask for this, reply to this email."));
    lines.extend([String::new(), String::new()]);
    lines.extend(signin_steps(base, org));
    lines.push(String::new());
    lines.join("\n")
}

// ── The state file ──────────────────────────────────────────────────────────────────────────────────────────

const TABLES: [&str; 3] = ["accounts", "account_invites", "signin_seeds"];
static EMPTY: LazyLock<Obj> = LazyLock::new(Obj::new);

fn table<'a>(d: &'a Obj, k: &str) -> &'a Obj {
    d.get(k).and_then(Value::as_object).unwrap_or(&EMPTY)
}

fn table_mut<'a>(d: &'a mut Obj, k: &str) -> &'a mut Obj {
    let slot = d.entry(k.to_owned()).or_insert_with(|| Value::Object(Obj::new()));
    if !slot.is_object() {
        *slot = Value::Object(Obj::new());
    }
    match slot {
        Value::Object(o) => o,
        _ => unreachable!("made an object above"),
    }
}

/// `del d[key]` keeping the others in order (as a Python dict does), with the value taken.
fn take(d: &mut Obj, key: &str) -> Option<Value> {
    let v = d.get(key).cloned();
    if v.is_some() {
        d.retain(|k, _| k != key);
    }
    v
}

/// Python's `(x or 0)` of a number field.
fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

fn approval_of(d: &Obj) -> &'static str {
    match d.get("account_approval").and_then(Value::as_str) {
        Some("auto") => "auto",
        _ => "queue",
    }
}

/// RC-3: an account's wrong-password count and lock for one source (Null when it has none).
fn source_row<'a>(acct: &'a Value, address: &str) -> &'a Value {
    acct.get("sources").and_then(|s| s.get(address)).unwrap_or(&Value::Null)
}

/// The username of the account with this email, or "".
fn account_named(d: &Obj, email: &str) -> String {
    table(d, "accounts").iter().find(|(_, a)| a.get("email").and_then(Value::as_str) == Some(email)).map(|(u, _)| u.clone()).unwrap_or_default()
}

/// Password approval rights end in the same transaction as an account reset or removal.
fn invalidate_signins(d: &mut Obj, username: &str) {
    table_mut(d, "signin_seeds").retain(|_, r| r.get("username").and_then(Value::as_str) != Some(username));
}

/// Only a live reset is part of a sign-in's authority. Expired links may be pruned by an unrelated invite.
fn reset_invite<'a>(d: &'a Obj, email: &str, now: f64) -> Option<&'a str> {
    table(d, "account_invites").iter().find(|(_, r)| truthy(r.get("reset")) && num(r.get("expires")) > now
        && r.get("email").and_then(Value::as_str) == Some(email)).map(|(h, _)| h.as_str())
}

/// `meet-accounts.json` (owner-only, written whole), one reader or writer at a time.
struct Store {
    path: PathBuf,
    mu: Mutex<()>,
}

impl Store {
    fn load(&self) -> Result<Obj, Refusal> {
        let mut d = match std::fs::read(&self.path) {
            Ok(raw) => serde_json::from_slice::<Value>(&raw).ok().and_then(|v| v.as_object().cloned()).ok_or_else(|| state_failed(format!("{STATE_FILE} does not read")))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Obj::new(),
            Err(e) => return Err(state_failed(format!("{STATE_FILE} does not read: {e}"))),
        };
        for k in TABLES {
            table_mut(&mut d, k);
        }
        Ok(d)
    }

    fn read<R>(&self, f: impl FnOnce(&Obj) -> Result<R, Refusal>) -> Result<R, Refusal> {
        let _g = self.mu.lock();
        f(&self.load()?)
    }

    /// Saved only when `f` succeeds (a refusal changes nothing).
    fn edit<R>(&self, f: impl FnOnce(&mut Obj) -> Result<R, Refusal>) -> Result<R, Refusal> {
        let _g = self.mu.lock();
        let mut d = self.load()?;
        let out = f(&mut d)?;
        write_state(&self.path, &d).map_err(state_failed)?;
        Ok(out)
    }
}

fn write_state(path: &Path, d: &Obj) -> Result<(), String> {
    let text = serde_json::to_string_pretty(d).map_err(|e| e.to_string())?;
    crate::store::write_private(path, format!("{text}\n").as_bytes()).map_err(|e| format!("{STATE_FILE} could not be written: {e}"))
}

// ── Rate limit ──────────────────────────────────────────────────────────────────────────────────────────────

/// At most `ACCOUNT_LIMIT` attempts per `ACCOUNT_WINDOW` seconds per source address.
#[derive(Default)]
struct Limiter {
    hits: Mutex<HashMap<String, VecDeque<f64>>>,
}

impl Limiter {
    fn hit(&self, key: &str, now: f64) -> Result<(), Refusal> {
        let mut hits = self.hits.lock();
        if hits.len() > 10_000 {
            hits.retain(|_, q| q.back().is_some_and(|t| *t > now - ACCOUNT_WINDOW));
        }
        let q = hits.entry(key.to_owned()).or_default();
        while q.front().is_some_and(|t| *t <= now - ACCOUNT_WINDOW) {
            q.pop_front();
        }
        if q.len() >= ACCOUNT_LIMIT {
            let first = q.front().copied().unwrap_or(now);
            return Err(Refusal { retry_after: Some((first + ACCOUNT_WINDOW - now) as i64 + 1), ..refuse(429, LIMIT_WORDS) });
        }
        q.push_back(now);
        Ok(())
    }
}

// ── What the service needs of the console ───────────────────────────────────────────────────────────────────

/// One audit entry the service writes itself (the public side and the approval passes; admin routes are
/// audited by the console core).
pub struct Entry<'a> {
    pub actor: &'a str,
    pub action: &'static str,
    pub target: &'a str,
    pub result: &'static str,
    pub ip: Option<&'a str>,
    pub detail: Value,
}

/// The console as the service sees it; tests put a recorder here.
pub trait Host: Send + Sync {
    fn audit(&self, e: Entry);
    fn mail_on(&self) -> bool;
    fn send_mail(&self, kind: &str, to: &str, subject: &str, body: &str) -> Result<(), String>;
    fn log(&self, event: &str, why: &str);
    /// The org Meet CA the fleet console holds (DER) and its newest CRL (PEM), when it holds one (IC-1 6.7: policies
    /// an intermediate signed need the root's CRL).
    fn meet_root(&self) -> Option<(Vec<u8>, Option<String>)>;
    /// The public URL of the org's SSO service for a provider (Settings, API), for the connect page (IC-1 4.6).
    fn sso_url(&self, org: &str, provider: &str) -> Option<String>;
}

struct ConsoleHost(Weak<Console>);

impl Host for ConsoleHost {
    fn audit(&self, e: Entry) {
        let Some(c) = self.0.upgrade() else { return };
        let mut r = crate::console_audit::Record::new(e.actor, e.action, e.result);
        r.target = Some(e.target.to_owned());
        r.ip = e.ip.map(str::to_owned);
        r.detail = e.detail;
        c.record(r, crate::codec::now_ms());
    }

    fn mail_on(&self) -> bool {
        self.0.upgrade().is_some_and(|c| c.mailer.config().mode != crate::console_mail::Mode::Off)
    }

    fn send_mail(&self, kind: &str, to: &str, subject: &str, body: &str) -> Result<(), String> {
        let c = self.0.upgrade().ok_or("the console stopped")?;
        c.mailer.send_text_now(kind, to, subject, body)
    }

    fn log(&self, event: &str, why: &str) {
        if let Some(c) = self.0.upgrade() {
            c.logger.ops(event, &Fields::new().with("why", why), Level::Warn);
        }
    }

    fn meet_root(&self) -> Option<(Vec<u8>, Option<String>)> {
        self.0.upgrade()?.fleet()?.meet_root()
    }

    fn sso_url(&self, org: &str, provider: &str) -> Option<String> {
        self.0.upgrade()?.fleet()?.api.sso_url(org, provider)
    }
}

// ── The service ─────────────────────────────────────────────────────────────────────────────────────────────

/// What the service is built from (`attach` reads it from the console; tests make it).
#[derive(Default)]
pub struct Parts {
    pub settings: Option<AccountSettings>,
    pub relay: Option<Box<dyn RelayTransport>>,
    /// The other nodes of the relay's cluster (MR-1), as its signed directory names them.
    pub open: Option<NodeOpener>,
    pub device_key: Option<Key>,
    pub testflight: Option<TestFlight>,
    pub files_secret: Option<Vec<u8>>,
    /// The release gates held `verified` (IC-1 11); None: this build's (`meet_org_policy::RELAY_GATES`).
    pub gates: Option<Vec<String>>,
    /// IC-1c 7.3: the identity providers' admin APIs (None: HTTPS to the registry's hosts) and how a push waits.
    pub idp: Option<Box<dyn crate::console_idp_push::IdpTransport>>,
    pub idp_sleep: Option<crate::console_idp_push::Sleep>,
}

/// One waiting request the relay lists.
#[derive(Clone, Debug)]
struct Pending {
    kind: String,
    id: String,
    principal: String,
    /// The relay lists the principal as one of its admins (RC-1; relays before it never say so).
    admin: bool,
    device_label: String,
    csr_sha256: String,
}

/// A seed made through the relay, as a v3 invite code.
struct Seed {
    code: String,
    expires: String,
    serial: String,
}

/// A public request as the browser port reads it.
pub struct PublicRequest<'a> {
    pub method: &'a str,
    /// The request target as sent (path, query, fragment).
    pub target: &'a str,
    pub peer: IpAddr,
    /// The first X-Forwarded-For header.
    pub forwarded: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub content_length: Option<&'a str>,
    pub body: &'a [u8],
}

pub struct Accounts {
    host: Arc<dyn Host>,
    settings: Option<AccountSettings>,
    store: Store,
    /// The console's state folder: its own copy of the organization's brand (TH-1 6).
    brand_dir: PathBuf,
    limits: Limiter,
    relay: Option<Relay>,
    device_key: Option<Key>,
    root: Option<Cert>,
    testflight: Option<TestFlight>,
    files_secret: Option<Vec<u8>>,
    approve_mu: Mutex<()>,
    /// Serialize the final enrollment authorization and relay decision with invalidation, not with the whole pass.
    enrollment_mu: Mutex<()>,
    clock: Clock,
    runtime: Option<tokio::runtime::Handle>,
    /// IC-1 11: the release gates held verified.
    gates: Vec<String>,
    /// IC-1 6.7: when the relay was last asked for each org's policy.
    policy_asked: Mutex<HashMap<String, f64>>,
    /// IC-1 6.7: the root's CRL as the relay served it (when the relay was asked, the newest list the root signed).
    relay_crl: Mutex<Option<(f64, Option<Crl>)>>,
    /// IC-1 8.2: the orgs whose full account set the signer took since the console started.
    sets_sent: Mutex<HashSet<String>>,
    /// IC-1c 7.3: the push to an identity provider (the pasted credential in memory only, the outbox).
    push: crate::console_idp_push::Pusher,
}

/// An org's open or ended cutover as the console acts on it (IC-1 6).
struct OrgCut {
    org: String,
    /// `<org>`: the policy's label.
    label: String,
    cut: ic::Cutover,
    /// `<idp>`: the names of the cutover's providers.
    idp: String,
    /// ID-1 3.8: a lowering is pending (D8 keeps the hashes then).
    lowering: bool,
}

/// The fleet console's service: settings from console.json, secrets unsealed, the approval loop started when
/// password sign-in or auto approval is on. Never refuses the console's start: a broken piece is logged and its
/// routes answer why.
pub fn attach(console: &Arc<Console>) {
    let raw = console.inner.lock().book.settings.meet_accounts.clone();
    let settings = if raw.is_null() { None } else { AccountSettings::from_value(&raw) };
    if !raw.is_null() && settings.is_none() {
        console.logger.ops("meet.accounts.settings-unreadable", &Fields::new().with("why", "console.json settings.meetAccounts does not read"), Level::Error);
    }
    let mut parts = Parts { settings, ..Parts::default() };
    if let Some(s) = &parts.settings {
        let key_pem = console.seal_get(SECRET_DEVICE_KEY).map(|b| String::from_utf8_lossy(&b).into_owned());
        if let Some(k) = &key_pem {
            parts.device_key = device_key_of(k);
            match relay_tls(&s.relay_cert_pem, k, &s.relay_ca_pem) {
                Ok(tls) => {
                    parts.relay = Some(Box::new(MtlsRelay { tls: tls.clone(), address: s.relay_address.clone(), port: s.relay_port, name: s.relay_server().to_owned() }));
                    parts.open = Some(Box::new(move |r: &crate::meet_relays::Route| -> Box<dyn RelayTransport> {
                        Box::new(MtlsRelay { tls: tls.clone(), address: r.address.clone(), port: r.port, name: r.server.clone() })
                    }));
                }
                Err(e) => console.logger.ops("meet.accounts.relay-tls", &Fields::new().with("why", e), Level::Error),
            }
        }
        if let (Some(ids), Some(p8)) = (&s.testflight, console.seal_get(SECRET_ASC_KEY)) {
            match crate::meet_tls::client_config(None, None) {
                Ok(tls) => parts.testflight = Some(TestFlight::new(ids.clone(), &p8, Box::new(AppleHttps { tls }))),
                Err(e) => console.logger.ops("meet.accounts.testflight-tls", &Fields::new().with("why", e), Level::Error),
            }
        }
        parts.files_secret = console.seal_get(SECRET_FILES);
    }
    let host: Arc<dyn Host> = Arc::new(ConsoleHost(Arc::downgrade(console)));
    let clock: Clock = Arc::new(crate::meet_json::now);
    let a = Arc::new(Accounts::new(&console.cfg.state_dir, parts, host, clock, tokio::runtime::Handle::try_current().ok()));
    if let Some(s) = &a.settings {
        if s.enabled() || !s.auto_approve.is_empty() {
            a.start_loop();
            // IC-1 8.2: the full account set of every org the console administers, soon after every start
            a.after(Duration::from_secs(1));
            let f = Fields::new().with("base", s.account_base.as_str()).with("autoApprove", s.auto_approve.len());
            console.logger.ops("meet.accounts.on", &f, Level::Info);
        }
    }
    let _ = console.accounts.set(a);
}

impl Accounts {
    pub fn new(state_dir: &Path, parts: Parts, host: Arc<dyn Host>, clock: Clock, runtime: Option<tokio::runtime::Handle>) -> Accounts {
        let root = parts.settings.as_ref().and_then(|s| Cert::from_pem(&s.relay_ca_pem));
        let home_name = parts.settings.as_ref().map(|s| s.relay_server().to_owned()).unwrap_or_default();
        let root_der = parts.settings.as_ref().and_then(|s| certs_of(&s.relay_ca_pem)).and_then(|v| v.into_iter().next()).map(|h| h.der).unwrap_or_default();
        Accounts {
            host,
            settings: parts.settings,
            store: Store { path: state_dir.join(STATE_FILE), mu: Mutex::new(()) },
            brand_dir: state_dir.to_path_buf(),
            limits: Limiter::default(),
            relay: parts.relay.map(|home| Relay::new(home, &home_name, parts.open, root_der, state_dir.join(RELAYS_FILE))),
            device_key: parts.device_key,
            root,
            testflight: parts.testflight,
            files_secret: parts.files_secret,
            approve_mu: Mutex::new(()),
            enrollment_mu: Mutex::new(()),
            clock,
            runtime,
            gates: parts.gates.unwrap_or_else(|| crate::meet_org_policy::RELAY_GATES.iter().map(|g| (*g).to_owned()).collect()),
            policy_asked: Mutex::new(HashMap::new()),
            relay_crl: Mutex::new(None),
            sets_sent: Mutex::new(HashSet::new()),
            push: crate::console_idp_push::Pusher::new(state_dir, parts.idp.unwrap_or_else(|| Box::new(crate::console_idp_push::Https::default())), parts.idp_sleep),
        }
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    fn enabled(&self) -> bool {
        self.settings.as_ref().is_some_and(AccountSettings::enabled)
    }

    fn base(&self) -> String {
        self.settings.as_ref().map(|s| s.account_base.clone()).unwrap_or_default()
    }

    fn org(&self) -> String {
        self.settings.as_ref().map(AccountSettings::org).unwrap_or_default()
    }

    /// The gate's address: the browser port lets it in for the public paths alone, inside the console's networks or
    /// not, password sign-in on or off.
    pub fn is_proxy(&self, ip: IpAddr) -> bool {
        let canonical = crate::console_source::canonical(ip);
        self.settings.as_ref().is_some_and(|s| s.account_proxy.parse::<IpAddr>().is_ok_and(|p| crate::console_source::canonical(p) == canonical))
    }

    /// What the browser port answers before the console: the public paths, and for a connection from the gate
    /// (`public_only`) a closing source refusal for everything else.
    pub fn front(self: &Arc<Self>, r: &PublicRequest, public_only: bool) -> Option<ConsoleReply> {
        self.public(r).or_else(|| {
            public_only.then(|| closing(public_json(403, &json!({ "ok": false, "code": "source", "error": crate::console::SOURCE_REFUSED }), None)))
        })
    }

    /// The address a public request comes from: the gate's X-Forwarded-For (its last address) when the connection
    /// comes from `account_proxy`, else the connection's own.
    pub fn account_source(&self, peer: IpAddr, forwarded: Option<&str>) -> String {
        let here = crate::console_source::canonical(peer).to_string();
        let proxy = self.settings.as_ref().map(|s| s.account_proxy.as_str()).unwrap_or("");
        if !proxy.is_empty() && here == proxy {
            if let Some(client) = forwarded.and_then(|f| f.rsplit(',').next()).and_then(|c| c.trim().parse::<IpAddr>().ok()) {
                return crate::console_source::canonical(client).to_string();
            }
        }
        here
    }

    fn warn_not_admin(&self) {
        self.host.log("meet.accounts.relay-not-admin", &format!("the relay does not list {} as an admin", self.console_email()));
    }

    /// The console's own Meet address (see `AccountSettings::console_email`); "" with no settings.
    fn console_email(&self) -> String {
        self.settings.as_ref().map(AccountSettings::console_email).unwrap_or_default()
    }

    /// DOD-1 1: the signer policy of the relay's last `hello`, signed by the console's Meet root, says government
    /// (false before the console opened a relay session; the signer refuses seeds itself in that profile).
    pub fn government(&self) -> bool {
        self.signer_terms().is_some_and(|t| t.government)
    }

    /// The terms of the signer policy of the relay's last `hello`, when the console's Meet root signed it.
    pub fn signer_terms(&self) -> Option<crate::meet_org_policy::SignerTerms> {
        let (policy, root) = self.held_signer_policy();
        crate::meet_org_policy::verified_terms(&policy?, &[root?])
    }

    /// The signer policy of the relay's last `hello` (unchecked) and the console's Meet root.
    pub fn held_signer_policy(&self) -> (Option<Obj>, Option<Cert>) {
        let policy = self.relay.as_ref().and_then(|r| r.signer_policy.lock().as_object().cloned());
        (policy, self.root.clone())
    }

    /// RC-1: the held signer policy names the email as privileged (`admins`, `archive_reviewers` or any list of
    /// `org_admins`). Unchecked on purpose: it only ever keeps a request for a person to approve.
    fn privileged(&self, email: &str) -> bool {
        let Some(policy) = self.held_signer_policy().0 else { return false };
        let email = email.trim().to_lowercase();
        let named = |v: Option<&Value>| v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).any(|p| p.trim().to_lowercase() == email);
        named(policy.get("admins")) || named(policy.get("archive_reviewers")) || policy.get("org_admins").and_then(Value::as_object).is_some_and(|o| o.values().any(|l| named(Some(l))))
    }

    /// DOD-1 2: a government deployment has no password accounts, invites or seeds.
    fn refuse_government(&self) -> Result<(), Refusal> {
        if self.government() {
            return Err(refuse(403, GOVERNMENT_REFUSED));
        }
        Ok(())
    }

    fn relay_admin(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, Refusal> {
        let relay = self.relay.as_ref().ok_or_else(|| refuse(502, "The console's relay certificate cannot be read."))?;
        let before = relay.using().0;
        let out = relay.admin(method, path, body, self.now() as i64, &|| self.warn_not_admin());
        let after = relay.using().0;
        if after != before {
            self.host.log("meet.accounts.relay-moved", &format!("{before} does not serve; the console now uses {after}"));
        }
        out
    }

    /// The relay's signed relay directory for an invite (MR-1 1.4), verified against the Meet root.
    /// None when the relay holds none, cannot be asked or holds one that does not verify: an invite never waits on it.
    fn relay_directory(&self, now: i64) -> Option<Value> {
        match self.relay.as_ref()?.directory(now) {
            Ok(wire) => Some(wire),
            Err("none") => None,
            Err(code) => {
                self.host.log("meet.accounts.directory-refused", &format!("the relay's directory is not put in invites ({code})"));
                None
            }
        }
    }

    fn device_key(&self) -> Result<&Key, Refusal> {
        self.device_key.as_ref().ok_or_else(|| refuse(502, "The console's device key cannot be read."))
    }

    // ── Meet administration as the console's device ─────────────────────────────────────────────────────

    /// The relay's answer for the seed key made here: for that key, from the console's root (or a re-issue of it),
    /// chaining to it directly or through the intermediate in the answer. (cert, ca, chain).
    fn issued(&self, answer: &Value, seed_spki: &[u8]) -> Result<(Held, Held, Vec<Held>), Refusal> {
        let trusted = self.root.as_ref().ok_or_else(|| refuse(502, "The Meet root cannot be read."))?;
        let unreadable = || refuse(502, "The relay sent an invite certificate that cannot be read.");
        let cert = certs_of(&str_or(answer.get("cert_pem"))).and_then(|mut v| (!v.is_empty()).then(|| v.swap_remove(0))).ok_or_else(unreadable)?;
        let ca_pem = str_or(answer.get("ca_pem"));
        let ca_text = if ca_pem.is_empty() { self.settings.as_ref().map(|s| s.relay_ca_pem.clone()).unwrap_or_default() } else { ca_pem };
        let ca = certs_of(&ca_text).and_then(|mut v| (!v.is_empty()).then(|| v.swap_remove(0))).ok_or_else(unreadable)?;
        let mut chain = certs_of(str_or(answer.get("chain_pem")).trim()).ok_or_else(unreadable)?;
        if cert.cert.spki != seed_spki {
            return Err(refuse(502, "The relay sent an invite certificate for another key."));
        }
        if ca.cert.spki != trusted.spki || ca.cert.subject != trusted.subject {
            return Err(refuse(502, "The relay sent an invite certificate from a different Meet CA."));
        }
        if chain.iter().any(|c| c.cert.spki == cert.cert.spki) {
            return Err(refuse(502, "The relay sent a broken certificate chain."));
        }
        let certs: Vec<Cert> = chain.iter().map(|c| c.cert.clone()).collect();
        if !cert.cert.verify_chain(&certs, &ca.cert, self.now() as i64) {
            return Err(refuse(502, "The invite certificate is not signed by the Meet CA."));
        }
        if cert.cert.issued_by(&ca.cert) {
            chain.clear();
        }
        Ok((cert, ca, chain))
    }

    /// One seed through the relay and the certificate server, as a v3 invite (origin issuer).
    fn seed(&self, name: &str, email: &str, days: i64) -> Result<Seed, Refusal> {
        let s = self.settings.as_ref().ok_or_else(|| refuse(409, ACCOUNT_OFF))?;
        self.refuse_government()?;
        let device = self.device_key()?;
        let seed_key = Key::generate(Curve::P256).map_err(|e| refuse(502, e))?;
        let csr = seed_csr(&seed_key, name, email).map_err(|e| refuse(502, e))?;
        let now = self.now();
        let (proof, ts) = make_proof(device, "issue_seed", &csr, now as i64)?;
        let body = json!({ "name": name, "email": email, "days": days, "seed_csr_pem": pem("CERTIFICATE REQUEST", &csr), "proof": proof, "ts": ts });
        let answer = self.relay_admin("POST", "/v1/admin/invite", Some(body))?;
        let (cert, ca, chain) = self.issued(&answer, &seed_key.spki())?;
        let b64 = crate::meet_json::b64;
        let mut relay = json!({ "server": s.invite_server, "port": s.invite_port });
        if !s.invite_address.is_empty() && s.invite_address != s.invite_server {
            relay["address"] = Value::from(s.invite_address.as_str());
        }
        let expires = iso_utc(cert.cert.not_after);
        let mut doc = json!({
            "kind": "lucid-meet-invite", "v": 3, "name": name.trim(), "email": email.trim().to_lowercase(), "relay": relay,
            "origin": "issuer", "seed_cert": b64(&cert.der), "seed_key": b64(seed_key.pkcs8()), "ca": b64(&ca.der),
            "issued": iso_utc(now as i64), "expires": expires,
        });
        if !chain.is_empty() {
            doc["chain"] = Value::Array(chain.iter().map(|c| Value::from(b64(&c.der))).collect());
        }
        if let Some(wire) = self.relay_directory(now as i64) {
            doc["directory"] = wire;
        }
        Ok(Seed { code: encode_code(&doc), expires, serial: str_or(answer.get("serial")) })
    }

    fn pending(&self) -> Result<Vec<Pending>, Refusal> {
        let answer = self.relay_admin("GET", "/v1/admin/pending", None)?;
        let items = answer.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(items
            .iter()
            .filter(|r| r.get("kind").and_then(Value::as_str).is_some_and(|k| MEET_KINDS.contains(&k)))
            .map(|r| Pending {
                kind: str_or(r.get("kind")),
                id: str_or(r.get("id")),
                principal: str_or(r.get("principal")).to_lowercase(),
                admin: r.get("admin").and_then(Value::as_bool).unwrap_or(false),
                device_label: if truthy(r.get("device_label")) { str_or(r.get("device_label")) } else { str_or(r.get("label")) },
                csr_sha256: str_or(r.get("csr_sha256")).to_lowercase(),
            })
            .collect())
    }

    /// Devices per person the relay lists (revoked ones and the console's own left out).
    fn device_counts(&self) -> Result<HashMap<String, usize>, Refusal> {
        let answer = self.relay_admin("GET", "/v1/admin/devices", None)?;
        let mut counts = HashMap::new();
        let console = self.console_email();
        for x in answer.get("devices").and_then(Value::as_array).into_iter().flatten() {
            if !x.is_object() || x.get("principal").and_then(Value::as_str) == Some(console.as_str()) || truthy(x.get("revoked")) {
                continue;
            }
            let who = if truthy(x.get("principal")) { str_or(x.get("principal")) } else { str_or(x.get("email")) }.to_lowercase();
            *counts.entry(who).or_insert(0) += 1;
        }
        Ok(counts)
    }

    fn approve(&self, item: &Pending, reason: &str) -> Result<(), Refusal> {
        let csr = item.csr_sha256.trim().to_lowercase();
        let id = item.id.trim();
        if !MEET_KINDS.contains(&item.kind.as_str()) || id.is_empty() || id.chars().count() > 200 {
            return Err(refuse(400, "Choose a waiting request and approve or refuse it."));
        }
        if csr.len() != 64 || !csr.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(refuse(400, "That request is missing its fingerprint; refresh and try again."));
        }
        let (proof, ts) = make_proof(self.device_key()?, "approve", &approve_subject(&item.kind, id, &csr, "approve"), self.now() as i64)?;
        let reason: String = squash(reason).chars().take(200).collect();
        let body = json!({ "kind": item.kind, "id": id, "csr_sha256": csr, "decision": "approve", "reason": reason, "proof": proof, "ts": ts });
        self.relay_admin("POST", "/v1/admin/approve", Some(body)).map(|_| ())
    }

    /// Do not let an approval pass use a grant after the edit that revoked it has committed.
    fn edit_enrollment<R>(&self, f: impl FnOnce(&mut Obj) -> Result<R, Refusal>) -> Result<R, Refusal> {
        let _commit = self.enrollment_mu.lock();
        self.store.edit(f)
    }

    /// (approval mode, the sign-in seeds of the last 2 days by serial); older ones dropped from the state.
    fn signin_seeds(&self) -> Result<(&'static str, Obj), Refusal> {
        let cutoff = self.now() - SIGNIN_SEEDS_KEEP;
        let fresh = |r: &Value| r.is_object() && num(r.get("ts")) > cutoff;
        let (mode, seeds, stale) = self.store.read(|d| {
            let rows = table(d, "signin_seeds");
            let seeds: Obj = rows.iter().filter(|(_, r)| fresh(r)).map(|(k, r)| (k.clone(), r.clone())).collect();
            let stale = seeds.len() != rows.len();
            Ok((approval_of(d), seeds, stale))
        })?;
        if stale {
            self.store.edit(|d| {
                table_mut(d, "signin_seeds").retain(|_, r| fresh(r));
                Ok(())
            })?;
        }
        Ok((mode, seeds))
    }

    fn prune_seeds(&self, d: &mut Obj) {
        let cutoff = self.now() - SIGNIN_SEEDS_KEEP;
        table_mut(d, "signin_seeds").retain(|_, r| r.is_object() && num(r.get("ts")) > cutoff);
    }

    /// Approves, as an admin would, every waiting enrollment or renewal of the people in `auto_approve` (Apple's
    /// TestFlight reviewer), and, in approval mode "auto", every waiting enrollment of a seed a password sign-in made
    /// while its person has fewer than `ACCOUNT_DEVICES_MAX` devices. Audited with `by` the approver word; a refusal of
    /// one item is audited and the rest go on. The relay is not asked when nothing could be approved.
    pub fn auto_approve_once(&self) -> Result<usize, Refusal> {
        let people = self.settings.as_ref().map(|s| s.auto_approve.as_slice()).unwrap_or_default();
        let started = Instant::now();
        let at = self.now();
        let (mode, seeds) = self.signin_seeds()?;
        if people.is_empty() && (mode != "auto" || seeds.is_empty()) {
            return Ok(0);
        }
        let _one = self.approve_mu.lock();
        let mut done = 0;
        let mut counts: Option<HashMap<String, usize>> = None;
        for item in self.pending()? {
            let listed = people.contains(&item.principal) && AUTO_APPROVE_KINDS.contains(&item.kind.as_str());
            let seed = seeds.get(&item.id).filter(|_| item.kind == "enroll" && (listed || mode == "auto"));
            let (by, reason, username) = if let Some(seed) = seed {
                // RC-1: even an explicitly listed person must pass the password enrollment checks.
                if item.admin || self.privileged(&item.principal) {
                    continue;
                }
                if counts.is_none() {
                    counts = Some(self.device_counts()?);
                }
                if counts.as_ref().and_then(|c| c.get(&item.principal)).copied().unwrap_or(0) >= ACCOUNT_DEVICES_MAX {
                    continue;
                }
                (ACCOUNT_BY, ACCOUNT_REASON, str_or(seed.get("username")))
            } else if listed {
                (AUTO_APPROVE_BY, "approved by the console: auto_approve", String::new())
            } else {
                continue;
            };
            // IC-1 6.5: the signer refuses a password-born renewal of a merged person, and every one after the end,
            // whatever approves it; the device continues through the identity provider instead
            if item.kind == "renew" && self.renewal_refused(&item.principal) {
                continue;
            }
            // The pending and device lists may have taken time. Check the exact grant again under the same
            // lock as reset and removal, and keep it through the decision, not through the audit or next item.
            let decision = if item.kind == "enroll" {
                let _commit = self.enrollment_mu.lock();
                let live = self.store.read(|d| {
                    let now = self.now();
                    let grant_time = now.max(at + started.elapsed().as_secs_f64());
                    let Some(seed) = seed else {
                        // A listed password account cannot fall back to email alone after a reset cleared its seed.
                        return Ok(account_named(d, &item.principal).is_empty());
                    };
                    Ok((listed || approval_of(d) == "auto")
                        && table(d, "signin_seeds").get(&item.id) == Some(seed)
                        && num(seed.get("ts")) > grant_time - SIGNIN_SEEDS_KEEP
                        && table(d, "accounts").get(&username).and_then(Value::as_object).is_some_and(|a| {
                            num(a.get("locked_until")) <= now && str_or(a.get("email")).trim().to_lowercase() == item.principal
                        }))
                })?;
                if !live {
                    continue;
                }
                self.approve(&item, reason)
            } else {
                self.approve(&item, reason)
            };
            let target = format!("{}:{}", item.kind, item.id);
            if let Err(e) = decision {
                self.host.audit(Entry { actor: by, action: "meet.account.auto-approve", target: &target, result: "failed", ip: None, detail: json!({ "principal": item.principal, "username": username, "error": e.message }) });
                continue;
            }
            self.host.audit(Entry { actor: by, action: "meet.account.auto-approve", target: &target, result: "ok", ip: None, detail: json!({ "principal": item.principal, "device": item.device_label, "username": username }) });
            if by == ACCOUNT_BY {
                if let Some(c) = counts.as_mut() {
                    *c.entry(item.principal.clone()).or_insert(0) += 1;
                }
            }
            done += 1;
        }
        Ok(done)
    }

    /// One approval pass; never into a request, never fatal.
    fn pass(&self) {
        // IC-1c, D15: a pasted push credential is dropped (and zeroed) 60 minutes after it was pasted
        self.push.sweep(self.now());
        // Hold the relay's directory before it is needed: a console whose relay stops answering moves only with one.
        if let Some(relay) = self.relay.as_ref().filter(|r| r.held.lock().is_none()) {
            let _ = relay.directory(self.now() as i64);
        }
        if let Err(e) = self.auto_approve_once() {
            self.host.log("meet.accounts.auto-approve-failed", &e.message);
        }
        self.cutover_pass();
    }

    fn after(self: &Arc<Self>, delay: Duration) {
        let me = self.clone();
        match &self.runtime {
            Some(h) => {
                h.spawn(async move {
                    tokio::time::sleep(delay).await;
                    let _ = tokio::task::spawn_blocking(move || me.pass()).await;
                });
            }
            None => {
                let _ = std::thread::Builder::new().name("meet-accounts-pass".into()).spawn(move || {
                    std::thread::sleep(delay);
                    me.pass();
                });
            }
        }
    }

    /// `auto_approve_once` every `AUTO_APPROVE_EVERY` seconds while the console lives.
    fn start_loop(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        match &self.runtime {
            Some(h) => {
                h.spawn(async move {
                    loop {
                        tokio::time::sleep(AUTO_APPROVE_EVERY).await;
                        let Some(a) = weak.upgrade() else { break };
                        let _ = tokio::task::spawn_blocking(move || a.pass()).await;
                    }
                });
            }
            None => {
                let _ = std::thread::Builder::new().name("meet-accounts-approve".into()).spawn(move || loop {
                    std::thread::sleep(AUTO_APPROVE_EVERY);
                    let Some(a) = weak.upgrade() else { break };
                    a.pass();
                });
            }
        }
    }

    // ── The public side ─────────────────────────────────────────────────────────────────────────────────

    fn invite_row(&self, d: &Obj, token: Option<&Value>) -> Result<(String, Obj), Refusal> {
        let gone = || refuse(404, "This link has expired or was already used. Ask your administrator for a new one.");
        let token = token.and_then(Value::as_str).filter(|t| t.len() == 43 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).ok_or_else(gone)?;
        let h = sha256_hex(token.as_bytes());
        let row = table(d, "account_invites").get(&h).and_then(Value::as_object).filter(|r| num(r.get("expires")) > self.now()).ok_or_else(gone)?;
        Ok((h, row.clone()))
    }

    /// What the accept page shows: who is invited, a free username (theirs for a reset).
    pub fn join_info(&self, b: &Obj, address: &str) -> Result<Value, Refusal> {
        self.limits.hit(address, self.now())?;
        self.store.read(|d| {
            let (_, row) = self.invite_row(d, b.get("token"))?;
            let email = str_or(row.get("email"));
            let owner = if truthy(row.get("reset")) { account_named(d, &email) } else { String::new() };
            let suggestion = if owner.is_empty() { username_suggestion(&email, table(d, "accounts")) } else { owner.clone() };
            Ok(json!({ "name": row.get("name"), "email": row.get("email"), "username_suggestion": suggestion, "expires": row.get("expires"), "reset": !owner.is_empty() }))
        })
    }

    /// Accept an invite: a new account with the chosen username and password, or, for a reset, the account's new
    /// password (the username stays). The invite is used up only when this succeeds. IC-1 8.2: a new account of an
    /// org is ready only once the signer took the org's account set; until then the invite stays, the account row is
    /// kept (`set_pending`) and the same link finishes it. IC-1 6.4: refused after the org's cutover ended.
    pub fn join(&self, b: &Obj, address: &str) -> Result<Value, Refusal> {
        self.limits.hit(address, self.now())?;
        let (username, email) = self.store.read(|d| {
            let (_, row) = self.invite_row(d, b.get("token"))?;
            let email = str_or(row.get("email"));
            let owner = account_named(d, &email);
            if !owner.is_empty() && !truthy(row.get("reset")) && !set_pending(d, &owner) {
                return Err(refuse(409, "You have an account already. Sign in, or ask your administrator to reset your password."));
            }
            let username = if owner.is_empty() { check_username(b.get("username"))? } else { owner.clone() };
            if owner.is_empty() && table(d, "accounts").contains_key(&username) {
                return Err(refuse(409, "That username is taken. Choose another one."));
            }
            Ok((username, email))
        })?;
        if let Some(c) = self.cutover_of(&email).filter(|c| c.cut.ended(self.now() as i64)) {
            self.host.audit(Entry { actor: &username, action: "meet.account.join", target: &email, result: "refused", ip: Some(address), detail: json!({ "error": "cutover ended" }) });
            return Err(ended(&c));
        }
        let password = check_password(b.get("password"), &username, &email)?;
        let pw = hash_password(&password)?;
        let now = self.now();
        let needs_set = !self.org_of(&email).is_empty();
        let lowered = self.cutover_of(&email).is_none();
        let (out, email, reset, invite) = self.edit_enrollment(|d| {
            let (h, row) = self.invite_row(d, b.get("token"))?;
            let email = str_or(row.get("email"));
            let owner = account_named(d, &email);
            let reset = truthy(row.get("reset"));
            let pending = set_pending(d, &owner);
            // a new account (or one the signer has not taken yet) keeps its invite until the account set is taken
            let keep = needs_set && !reset && (owner.is_empty() || pending);
            if !keep {
                take(table_mut(d, "account_invites"), &h);
            }
            if reset {
                // The previous password still worked while the reset link was outstanding.
                invalidate_signins(d, &username);
            }
            let accounts = table_mut(d, "accounts");
            if !owner.is_empty() && owner == username && (reset || pending) {
                if let Some(a) = accounts.get_mut(&owner).and_then(Value::as_object_mut) {
                    a.insert("pw".into(), Value::from(pw.as_str()));
                    a.insert("failures".into(), Value::from(0));
                    a.insert("locked_until".into(), Value::from(0));
                    a.remove("sources");
                    // IC-1 6.6: after a lowering removed the cutover, a merged account's reset gives it a password again
                    if lowered {
                        a.retain(|k, _| k != "merged" && k != "pw_deleted");
                    }
                }
            } else if !owner.is_empty() || accounts.contains_key(&username) {
                return Err(refuse(409, "That username is taken. Choose another one."));
            } else {
                let by = if truthy(row.get("by")) { str_or(row.get("by")) } else { String::new() };
                let mut acct = json!({ "username": username, "email": row.get("email"), "name": row.get("name"), "pw": pw, "created": now, "by": by, "last_signin": 0, "failures": 0, "locked_until": 0 });
                if keep {
                    acct["set_pending"] = Value::Bool(true);
                }
                accounts.insert(username.clone(), acct);
            }
            let acct = accounts.get(&username).cloned().unwrap_or(Value::Null);
            Ok((json!({ "ok": true, "username": username, "name": acct.get("name"), "email": acct.get("email"), "org": self.org() }), email, reset, keep.then_some(h)))
        })?;
        // IC-1 8.2: "Your account is ready" waits for the signer to take the org's account set
        if let Some(h) = invite {
            if let Err(e) = self.send_account_set(&self.org_of(&email)) {
                self.host.audit(Entry { actor: &username, action: "meet.account.join", target: &email, result: "failed", ip: Some(address), detail: json!({ "reset": reset, "error": "account set", "why": e.message }) });
                return Err(refuse(503, ic::SET_UNREACHABLE));
            }
            self.store.edit(|d| {
                take(table_mut(d, "account_invites"), &h);
                Ok(())
            })?;
        }
        self.host.audit(Entry { actor: &username, action: "meet.account.join", target: &email, result: "ok", ip: Some(address), detail: json!({ "reset": reset }) });
        Ok(out)
    }

    /// A password sign-in: one fresh v3 invite for the person as its `LMJ1:` code, its seed serial kept so the
    /// approval pass knows it. Every wrong username or password, and every try while locked (see `password_failed`
    /// and `locked`), is the same 401.
    pub fn signin(self: &Arc<Self>, b: &Obj, address: &str) -> Result<Value, Refusal> {
        self.limits.hit(address, self.now())?;
        self.refuse_government()?;
        let platform = str_or(b.get("platform")).trim().to_lowercase();
        let word = match platform.as_str() {
            "computer" => "Computer",
            "iphone" => "iPhone",
            "android" => "Android",
            _ => return Err(refuse(400, "Choose Computer, iPhone or Android.")),
        };
        let label = squash(&str_or(b.get("label")));
        if label.chars().count() > ACCOUNT_LABEL_MAX || !printable(&label) {
            return Err(refuse(400, format!("The device name can have {ACCOUNT_LABEL_MAX} characters at most.")));
        }
        let started = Instant::now();
        let now = self.now();
        let (key, acct, reset) = self.lookup(b.get("username"))?;
        let email = acct.as_ref().map(|a| str_or(a.get("email"))).unwrap_or_default();
        let detail = json!({ "platform": platform });
        // IC-1 6.4: after the end every hash is unusable (an unknown username hears the console's own org)
        let org = if acct.is_some() { self.org_of(&email) } else { self.home_org() };
        if let Some(c) = self.cutover_in(&org).filter(|c| c.cut.ended(now as i64)) {
            self.host.audit(Entry { actor: &key, action: "meet.account.signin", target: &email, result: "refused", ip: Some(address), detail: json!({ "error": "cutover ended", "platform": platform }) });
            return Err(ended(&c));
        }
        // IC-1 6.3, D7: a merged person signs in with the organization (the hash is gone)
        if acct.as_ref().is_some_and(merged) {
            self.host.audit(Entry { actor: &key, action: "meet.account.signin", target: &email, result: "refused", ip: Some(address), detail: json!({ "error": "merged", "platform": platform }) });
            return Err(refuse_sso(409, ic::fill(ic::SIGNIN_MERGED, &[("<org>", &self.label_of(&org))])));
        }
        // RC-3: the password is checked either way and a lock answers as a wrong password does, so neither the time
        // taken nor the answer tells a locked account from an unknown name
        let stored = acct.as_ref().and_then(|a| a.get("pw")).and_then(Value::as_str).map(str::to_owned);
        let good = verify_password(b.get("password"), stored.as_deref());
        if let Some(r) = self.locked(&key, &email, acct.as_ref(), "meet.account.signin", &detail, address) {
            return Err(r);
        }
        let Some(acct) = acct.filter(|_| good) else {
            self.password_failed(&key, "meet.account.signin", &detail, address)?;
            return Err(refuse(401, SIGNIN_WRONG));
        };
        let name = str_or(acct.get("name"));
        let seed = match self.seed(&name, &email, MEET_DEVICE_DAYS) {
            Ok(s) => s,
            Err(e) => {
                self.host.audit(Entry { actor: &key, action: "meet.account.signin", target: &email, result: "failed", ip: Some(address), detail: json!({ "error": e.message, "platform": platform }) });
                return Err(refuse(502, "Your password is right, but Lucid Meet cannot set up a device right now. Try again in a few minutes."));
            }
        };
        // As the relay writes a waiting enrollment's id (lower-case hex, no leading zeros). The signer's serials are
        // 160 bits, so this stays text: a u128 parse refused every one of them and auto approval never matched.
        let serial = crate::meet::serial(&seed.serial);
        let mode = self.store.edit(|d| {
            // Password verification and seed issuance ran outside the state lock. A reset, replacement, or
            // lock in the meantime must not let the old sign-in put an approval back or return the code.
            let checked = self.now();
            let reset_time = checked.max(now + started.elapsed().as_secs_f64());
            let same_reset = reset_invite(d, &email, reset_time) == reset.as_deref();
            let row = table_mut(d, "accounts").get_mut(&key).filter(|a| {
                same_reset && a.get("reset_generation") == acct.get("reset_generation")
                    && a.get("pw") == acct.get("pw") && a.get("email") == acct.get("email")
                    && num(a.get("locked_until")) <= checked && num(source_row(a, address).get("locked_until")) <= checked
            }).and_then(Value::as_object_mut).ok_or_else(|| refuse(401, SIGNIN_WRONG))?;
            // RC-3: a right password clears its own source only; the account's count expires by itself
            if let Some(sources) = row.get_mut("sources").and_then(Value::as_object_mut) {
                sources.remove(address);
            }
            row.insert("last_signin".into(), Value::from(now));
            self.prune_seeds(d);
            if !serial.is_empty() {
                let label = if label.is_empty() { word.to_owned() } else { label.clone() };
                table_mut(d, "signin_seeds").insert(serial.clone(), json!({ "username": key, "email": email, "ts": now, "platform": platform, "label": label }));
            }
            Ok(approval_of(d))
        }).inspect_err(|e| {
            if e.status == 401 {
                self.host.audit(Entry { actor: &key, action: "meet.account.signin", target: &email, result: "refused", ip: Some(address), detail: with_error("account changed", &detail) });
            }
        })?;
        // RC-1: an admin approves a privileged person's device (the relay's own admins are known only to the pass)
        let mode = if self.privileged(&email) { "queue" } else { mode };
        self.host.audit(Entry { actor: &key, action: "meet.account.signin", target: &email, result: "ok", ip: Some(address), detail: json!({ "platform": platform, "label": label, "serial": serial }) });
        if mode == "auto" {
            self.after(SIGNIN_PASS_DELAY);
        }
        Ok(json!({ "ok": true, "code": seed.code, "name": acct.get("name"), "email": acct.get("email"), "approval": mode, "expires": seed.expires }))
    }

    /// The username, its row, and any outstanding reset digest from the same state snapshot.
    fn lookup(&self, typed: Option<&Value>) -> Result<(String, Option<Value>, Option<String>), Refusal> {
        let who: String = str_or(typed).trim().to_lowercase().chars().take(254).collect();
        self.store.read(|d| {
            let key = if who.is_empty() {
                String::new()
            } else if who.contains('@') {
                account_named(d, &who)
            } else if table(d, "accounts").get(&who).is_some_and(Value::is_object) {
                who.clone()
            } else {
                String::new()
            };
            let acct = (!key.is_empty()).then(|| table(d, "accounts").get(&key).cloned()).flatten();
            let reset = acct.as_ref().and_then(|a| a.get("email")).and_then(Value::as_str).and_then(|email| reset_invite(d, email, self.now())).map(str::to_owned);
            Ok((key, acct, reset))
        })
    }

    /// RC-3: an account locked everywhere or from this source, answered exactly as a wrong password (the caller checks
    /// the password first) and audited as locked under `action` with `detail`.
    fn locked(&self, key: &str, email: &str, acct: Option<&Value>, action: &'static str, detail: &Value, address: &str) -> Option<Refusal> {
        let now = self.now();
        let a = acct?;
        if num(a.get("locked_until")) <= now && num(source_row(a, address).get("locked_until")) <= now {
            return None;
        }
        self.host.audit(Entry { actor: key, action, target: email, result: "refused", ip: Some(address), detail: with_error("locked", detail) });
        Some(refuse(401, SIGNIN_WRONG))
    }

    /// A wrong password counts against the account from that source (`ACCOUNT_FAILURES` lock it there for
    /// `ACCOUNT_LOCK` seconds) and against the account (`ACCOUNT_FAILURES_MAX` from all sources lock it everywhere);
    /// a count older than `ACCOUNT_LOCK` starts over. Sign-in and the merge proof share it (IC-1 4.3: the same
    /// limiter, counter, lock and words). An unknown username is audited without what was typed.
    fn password_failed(&self, key: &str, action: &'static str, detail: &Value, address: &str) -> Result<(), Refusal> {
        if key.is_empty() {
            self.host.audit(Entry { actor: "", action, target: "", result: "refused", ip: Some(address), detail: with_error("unknown username or email", detail) });
            return Ok(());
        }
        let now = self.now();
        let noted = self.store.edit(|d| {
            let Some(row) = table_mut(d, "accounts").get_mut(key).and_then(Value::as_object_mut) else { return Ok(None) };
            let fresh = |r: &Obj| num(r.get("failed_at")) + ACCOUNT_LOCK > now;
            let count = |r: &Obj| (if fresh(r) { r.get("failures").and_then(Value::as_i64).unwrap_or(0) } else { 0 }) + 1;
            let failures = count(&*row);
            let everywhere = failures >= ACCOUNT_FAILURES_MAX;
            row.insert("failures".into(), Value::from(if everywhere { 0 } else { failures }));
            row.insert("failed_at".into(), Value::from(now));
            if everywhere {
                row.insert("locked_until".into(), Value::from(now + ACCOUNT_LOCK));
            }
            let mut sources = row.get("sources").and_then(Value::as_object).cloned().unwrap_or_default();
            sources.retain(|_, s| s.as_object().is_some_and(|s| fresh(s) || num(s.get("locked_until")) > now));
            let mut source = sources.get(address).and_then(Value::as_object).cloned().unwrap_or_default();
            let here = count(&source);
            let locked = here >= ACCOUNT_FAILURES;
            source.insert("failures".into(), Value::from(if locked { 0 } else { here }));
            source.insert("failed_at".into(), Value::from(now));
            if locked {
                source.insert("locked_until".into(), Value::from(now + ACCOUNT_LOCK));
            }
            sources.insert(address.to_owned(), Value::Object(source));
            row.insert("sources".into(), Value::Object(sources));
            let error = if everywhere { "wrong password, locked everywhere" } else if locked { "wrong password, locked" } else { "wrong password" };
            Ok(Some((str_or(row.get("email")), error)))
        })?;
        if let Some((email, error)) = noted {
            self.host.audit(Entry { actor: key, action, target: &email, result: "refused", ip: Some(address), detail: with_error(error, detail) });
        }
        Ok(())
    }

    /// The public pages and API, or None when the request is not theirs (not under `/meet/`; with password sign-in
    /// off, anything but the public paths, which then answer the Meet console's closing 404). Exactly the Meet
    /// console's paths: a query string, an unknown path or another method is refused.
    pub fn public(self: &Arc<Self>, r: &PublicRequest) -> Option<ConsoleReply> {
        let (rest, fragment) = r.target.split_once('#').unwrap_or((r.target, ""));
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        if !path.starts_with("/meet/") {
            return None;
        }
        let page = PAGES.iter().find(|p| r.method == "GET" && p.0 == path);
        let route = PUBLIC_ROUTES.iter().find(|p| r.method == "POST" && **p == path);
        let brand = r.method == "GET" && (path == BRAND_READ || path == BRAND_LOGO);
        let unknown = || Some(closing(public_json(404, &json!({ "error": "Unknown path." }), None)));
        if !self.enabled() {
            return if page.is_some() || route.is_some() || brand { unknown() } else { None };
        }
        if r.method != "GET" && r.method != "POST" {
            return Some(closing(public_json(405, &json!({ "error": "Method not allowed." }), None)));
        }
        // TH-1 4: the brand the pages wear; only the logo takes a query (`?v=`, its cache key)
        if brand && fragment.is_empty() && (path == BRAND_LOGO || query.is_empty()) {
            return Some(self.brand_public(path, query));
        }
        if (page.is_none() && route.is_none()) || !query.is_empty() || !fragment.is_empty() {
            return unknown();
        }
        if let Some(&(p, bytes, ctype)) = page {
            let mut reply = public_reply(200, ctype, bytes.to_vec(), "no-cache", None);
            // IC-1 4.6: the connect page also reaches the SSO services of the open cutovers (connect-src only)
            if p == CONNECT_PAGE {
                let origins: BTreeSet<String> = self.connect_providers().iter().filter_map(|x| x.get("sso").and_then(Value::as_str).map(str::to_owned)).collect();
                if !origins.is_empty() {
                    let extra: Vec<&str> = origins.iter().map(String::as_str).collect();
                    let csp = CSP.replace("connect-src 'self'", &format!("connect-src 'self' {}", extra.join(" ")));
                    for h in reply.headers.iter_mut().filter(|h| h.0 == "Content-Security-Policy") {
                        h.1 = csp.clone();
                    }
                }
            }
            return Some(reply);
        }
        Some(self.public_post(path, r))
    }

    fn public_post(self: &Arc<Self>, path: &str, r: &PublicRequest) -> ConsoleReply {
        if r.origin.is_some_and(|o| o != self.base() && !self.settings.as_ref().is_some_and(|s| s.base_aliases.iter().any(|a| a == o))) {
            return closing(public_error(&refuse(403, "Refused: this request did not come from the Lucid Meet sign-in page.")));
        }
        let address = self.account_source(r.peer, r.forwarded);
        let body = match body_of(r) {
            Ok(b) => b,
            Err(e) => return closing(public_error(&e)),
        };
        let result = match path {
            "/meet/api/join/info" => self.join_info(&body, &address),
            "/meet/api/join" => self.join(&body, &address),
            MERGE_PROOF => self.merge_proof(&body, &address),
            CONNECT_INFO => self.connect_info(&address),
            _ => self.signin(&body, &address),
        };
        match result {
            Ok(v) => public_json(200, &v, None),
            Err(e) => {
                if e.state {
                    self.host.log("meet.accounts.state", &e.message);
                }
                public_error(&e)
            }
        }
    }

    // ── Admins ──────────────────────────────────────────────────────────────────────────────────────────

    /// One admin route (role, origin, size and keys checked by the console); writes answer `Done` for the core's
    /// audit (never a link or a token in it).
    pub fn admin_route(&self, spec: &RouteSpec, params: &Value, by: &str, t: i64) -> Result<Done, ApiError> {
        let done = |(answer, target, detail): (Value, String, Value)| Done::ok(Out::ok(answer), Some(target), detail);
        // IC-1c (D15): the pasted credential is copied once, into the push's own wiped buffer, never into a clone of
        // the request (the console wipes the request itself when it ends)
        if spec.path == "meet/accounts/push/plan" {
            return self.push_plan(params, by).map(done).map_err(Refusal::api);
        }
        let b = params.as_object().cloned().unwrap_or_default();
        if spec.path == "meet/accounts/brand" || spec.path.starts_with("meet/accounts/brand/") {
            return self.brand_route(spec, &b, by, t);
        }
        match spec.path {
            "meet/accounts" => self.view().map(|v| Done::plain(Out::ok(v))),
            "meet/accounts/invite" => self.invite(&b, by).map(done),
            "meet/accounts/reset" => self.reset(&b, by).map(done),
            "meet/accounts/remove" => self.remove(&b).map(done),
            "meet/accounts/approval" => self.set_approval(&b).map(done),
            "meet/accounts/unlock" => self.unlock(&b).map(done),
            "meet/accounts/merge/preview" => self.merge_preview(&b).map(|v| Done::plain(Out::ok(v))),
            "meet/accounts/merge/approve" => self.merge_approve(&b).map(done),
            "meet/accounts/merge/link" => self.merge_link(&b).map(done),
            "meet/accounts/merge/results" => self.merge_results(&str_or(b.get("org"))).map(|v| Done::plain(Out::ok(v))),
            "meet/accounts/export" => self.export(&b),
            "meet/accounts/push" => self.push_view(&b).map(|v| Done::plain(Out::ok(v))),
            "meet/accounts/push/run" => self.push_run(&b, by).map(done),
            _ => Err(refuse(404, "There is no such page.")),
        }
        .map_err(Refusal::api)
    }

    /// TH-1 6: the console's own copy of the organization's brand (`meet-brand.json`, `meet-brand-logo` in its state
    /// folder), read by the account pages. Validated by the relays' rules (meet_brand.rs); `by` and `updated` are the
    /// console's. The Branding page sends the same change to each Meeting Hub relay through the proxy.
    fn brand_route(&self, spec: &RouteSpec, b: &Obj, by: &str, t: i64) -> Result<Done, ApiError> {
        use crate::meet_brand::{self as mb, CONSOLE_FILES};
        let dir = self.brand_dir.as_path();
        let current = mb::load(dir, &CONSOLE_FILES);
        if spec.method == "GET" {
            let public = mb::public(current.as_ref(), "/meet/");
            return Ok(Done::plain(Out::ok(json!({ "ok": true, "brand": current.as_ref().map(mb::to_value), "public": public["brand"] }))));
        }
        let invalid = |words: String| ApiError::with("invalid", words);
        let failed = |why: String| {
            self.host.log("meet.accounts.brand", &why);
            ApiError::of("write-failed")
        };
        if spec.action != "meet.brand.logo" {
            crate::console_auth::reason_of(b.get("reason"))?;
        }
        let saved = match spec.action {
            "meet.brand.reset" => {
                mb::remove(dir, &CONSOLE_FILES).map_err(failed)?;
                None
            }
            "meet.brand.set" => {
                let next = mb::with_fields(current.as_ref(), b, by, t).map_err(invalid)?;
                mb::save(dir, &CONSOLE_FILES, &next, None).map_err(failed)?;
                Some(next)
            }
            _ => {
                let (next, bytes) = mb::with_logo(current.as_ref(), b, by, t).map_err(invalid)?;
                mb::save(dir, &CONSOLE_FILES, &next, bytes.as_deref()).map_err(failed)?;
                Some(next)
            }
        };
        let detail = match &saved {
            Some(n) => json!({ "name": n.name, "accent": n.accent, "mode": n.mode, "logo": n.logo.as_ref().map(|l| l.sha256.clone()) }),
            None => json!({ "reset": true }),
        };
        Ok(Done::ok(Out::ok(json!({ "ok": true, "brand": saved.as_ref().map(mb::to_value) })), Some("-".to_owned()), detail))
    }

    /// TH-1 4: `GET /meet/api/brand` (no query) and `GET /meet/brand/logo[?v=]`, beside the account pages.
    fn brand_public(&self, path: &str, query: &str) -> ConsoleReply {
        use crate::meet_brand::{self as mb, Answer, CONSOLE_FILES};
        let dir = Some(self.brand_dir.as_path());
        let answer = if path == BRAND_READ { Answer::Json(mb::public(dir.and_then(|d| mb::load(d, &CONSOLE_FILES)).as_ref(), "/meet/")) } else { mb::logo_answer(dir, &CONSOLE_FILES, query) };
        match answer {
            Answer::Json(v) => public_reply(200, JSON_TYPE, dumps(&v).into_bytes(), mb::JSON_CACHE, None),
            Answer::Logo { ctype, cache, bytes } => public_reply(200, ctype, bytes, cache, None),
            Answer::NoLogo => public_json(404, &json!({ "error": mb::NO_LOGO }), None),
        }
    }

    /// The accounts, the open invites, the approval mode and what is set up.
    pub fn view(&self) -> Result<Value, Refusal> {
        let now = self.now();
        let (mut accounts, mut invites, mode) = self.store.read(|d| {
            let accounts: Vec<Value> = table(d, "accounts")
                .iter()
                .filter(|(_, a)| a.is_object())
                .map(|(u, a)| {
                    let until = num(a.get("locked_until"));
                    json!({ "username": u, "name": a.get("name").cloned().unwrap_or_else(|| Value::from("")), "email": a.get("email").cloned().unwrap_or_else(|| Value::from("")), "created": a.get("created").cloned().unwrap_or(Value::from(0)), "by": a.get("by").cloned().unwrap_or_else(|| Value::from("")), "last_signin": a.get("last_signin").cloned().unwrap_or(Value::from(0)), "locked": until > now, "locked_until": if truthy(a.get("locked_until")) { a.get("locked_until").cloned().unwrap_or(Value::from(0)) } else { Value::from(0) }, "merged": a.get("merged").and_then(|m| m.get("at")).cloned().unwrap_or(Value::Null), "merging": a.get("merging").is_some_and(Value::is_object) })
                })
                .collect();
            let invites: Vec<Value> = table(d, "account_invites")
                .values()
                .filter(|i| i.is_object() && num(i.get("expires")) > now)
                .map(|i| json!({ "name": i.get("name").cloned().unwrap_or_else(|| Value::from("")), "email": i.get("email").cloned().unwrap_or_else(|| Value::from("")), "created": i.get("created").cloned().unwrap_or(Value::from(0)), "expires": i.get("expires").cloned().unwrap_or(Value::from(0)), "by": i.get("by").cloned().unwrap_or_else(|| Value::from("")), "reset": truthy(i.get("reset")) }))
                .collect();
            Ok((accounts, invites, approval_of(d)))
        })?;
        let text = |v: &Value, k: &str| crate::meet_json::py_str(v.get(k).unwrap_or(&Value::Null));
        accounts.sort_by(|a, b| (text(a, "name").to_lowercase(), text(a, "username")).cmp(&(text(b, "name").to_lowercase(), text(b, "username"))));
        invites.sort_by(|a, b| num(a.get("created")).total_cmp(&num(b.get("created"))));
        let s = self.settings.clone().unwrap_or_default();
        Ok(json!({
            "ok": true, "enabled": s.enabled(), "base": s.account_base, "org": if s.enabled() { s.org() } else { String::new() },
            "approval": mode, "accounts": accounts, "invites": invites,
            "relay": { "configured": self.relay.is_some() && self.device_key.is_some() && self.root.is_some(), "name": s.relay_name },
            "testflight": { "on": self.testflight.is_some() }, "autoApprove": s.auto_approve,
            "cutovers": self.cutover_views(), "exportFormats": ic::export_formats(&|g| self.gate_on(g)),
        }))
    }

    /// A one-time token (32 random bytes; only its SHA-256 is kept), 7 days; it voids every older one for the same
    /// email and every ended one. (token, expires)
    fn new_invite(&self, d: &mut Obj, name: &str, email: &str, by: &str, reset: bool) -> (String, f64) {
        let token = crate::meet_json::token_urlsafe(32);
        let now = self.now();
        let invites = table_mut(d, "account_invites");
        invites.retain(|_, i| i.is_object() && num(i.get("expires")) > now && i.get("email").and_then(Value::as_str) != Some(email));
        invites.insert(sha256_hex(token.as_bytes()), json!({ "name": name, "email": email, "created": now, "expires": now + INVITE_TTL, "by": by, "reset": reset }));
        (token, now + INVITE_TTL)
    }

    /// {mail: sent | failed | unset, email_error}.
    fn mail_out(&self, kind: &str, to: &str, subject: &str, text: &str) -> (&'static str, String) {
        if !self.host.mail_on() {
            return ("unset", String::new());
        }
        match self.host.send_mail(kind, to, subject, text) {
            Ok(()) => ("sent", String::new()),
            Err(why) => ("failed", format!("The email could not be sent: {why}")),
        }
    }

    /// The invitee as an external TestFlight tester; never refuses (the invite is made already).
    fn testflight_add(&self, name: &str, email: &str, by: &str) -> (&'static str, String) {
        let Some(tf) = &self.testflight else { return ("off", String::new()) };
        let words: Vec<&str> = name.split_whitespace().collect();
        let (first, last) = match words.split_first() {
            Some((f, rest)) => ((*f).to_owned(), rest.join(" ")),
            None => (name.to_owned(), String::new()),
        };
        match tf.add(email, &first, &last, self.now() as i64) {
            Ok(status) => {
                self.host.audit(Entry { actor: by, action: "meet.account.testflight", target: email, result: "ok", ip: None, detail: json!({ "status": status }) });
                (status, String::new())
            }
            Err(e) => {
                self.host.log("meet.accounts.testflight-failed", &e.message);
                self.host.audit(Entry { actor: by, action: "meet.account.testflight", target: email, result: "failed", ip: None, detail: json!({ "error": e.message }) });
                ("failed", e.message)
            }
        }
    }

    /// The person's own links to the Windows and Mac installers of the relay's release (`DOWNLOAD_DAYS`), or none and
    /// why. Never logged or audited (a link is its token).
    fn download_links(&self, email: &str) -> (Vec<DownloadLink>, String) {
        let Some(secret) = &self.files_secret else { return (Vec::new(), "No download links: the console has no link secret.".into()) };
        let base = self.settings.as_ref().map(|s| s.files_base.clone()).unwrap_or_default();
        if base.is_empty() {
            return (Vec::new(), "No download links: the console has no download address (files_base).".into());
        }
        let release = match self.relay_admin("GET", "/v1/version", None) {
            Ok(r) => r,
            Err(e) => return (Vec::new(), format!("No download links: the relay could not be asked. {}", e.message)),
        };
        let files = release.get("files").and_then(Value::as_object).cloned().unwrap_or_default();
        let expires = self.now() as i64 + DOWNLOAD_DAYS * 86400;
        let mut links = Vec::new();
        for (platform, label) in DOWNLOAD_PLATFORMS {
            let name = files.get(platform).filter(|e| e.is_object()).map(|e| str_or(e.get("name"))).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let url = mint(secret, &name, email, expires, &crate::meet_json::token_hex(8)).and_then(|t| download_link(&base, &t));
            if let Some(url) = url {
                links.push(DownloadLink { platform, label, name, url, expires });
            }
        }
        if links.is_empty() {
            return (Vec::new(), "No download links: the relay's release names no Windows or Mac installer.".into());
        }
        (links, String::new())
    }

    /// An account invite: the accept link, the person added to TestFlight, their download links and the email (sent
    /// with the gateway; otherwise `mail` "unset" and the page shows the text to send by hand). The link is in the
    /// answer once, never in the audit.
    pub fn invite(&self, b: &Obj, by: &str) -> Result<(Value, String, Value), Refusal> {
        if !self.enabled() {
            return Err(refuse(409, ACCOUNT_OFF));
        }
        self.refuse_government()?;
        let (name, email) = check_person(b.get("name"), b.get("email"))?;
        if email == self.console_email() {
            return Err(refuse(400, "That address is the console itself."));
        }
        // IC-1 6.3: from the start of the org's cutover new people are added at the identity provider
        if let Some(c) = self.cutover_of(&email).filter(|c| c.cut.started(self.now() as i64)) {
            return Err(refuse(403, ic::fill(ic::INVITE_REFUSED, &[("<org>", &c.label), ("<idp>", &c.idp)])));
        }
        let (token, expires) = self.store.edit(|d| {
            let owner = account_named(d, &email);
            if !owner.is_empty() {
                return Err(refuse(409, format!("{email} has a Lucid Meet account already ({owner}). Use Reset password under Accounts if they forgot it.")));
            }
            Ok(self.new_invite(d, &name, &email, by, false))
        })?;
        let (base, org) = (self.base(), self.org());
        let link = format!("{base}/meet/join#t={token}");
        let (tf_status, tf_error) = self.testflight_add(&name, &email, by);
        let (links, note) = self.download_links(&email);
        let text = account_invite_text(&name, &link, expires, &links, matches!(tf_status, "added" | "exists"), &base, &org);
        let (mail, email_error) = self.mail_out("meet.account.invite", &email, ACCOUNT_INVITE_SUBJECT, &text);
        let answer = json!({
            "ok": true, "kind": "account", "name": name, "email": email, "days": MEET_DEVICE_DAYS, "expires": expires, "link": link, "org": org,
            "testflight": { "status": tf_status, "message": tf_error, "error": tf_error },
            "links": links.iter().map(|x| json!({ "platform": x.platform, "label": x.label, "name": x.name, "url": x.url, "expires": x.expires })).collect::<Vec<_>>(),
            "links_note": note,
            "email_draft": { "to": email, "subject": ACCOUNT_INVITE_SUBJECT, "body": text },
            "mail": mail, "emailed": mail == "sent", "email_error": email_error,
        });
        let detail = json!({ "mail": mail, "testflight": tf_status, "links": links.len() });
        Ok((answer, email, detail))
    }

    /// Email the person a link to set a new password; the username stays and the old password works until then.
    pub fn reset(&self, b: &Obj, by: &str) -> Result<(Value, String, Value), Refusal> {
        if !self.enabled() {
            return Err(refuse(409, ACCOUNT_OFF));
        }
        let username = str_or(b.get("username")).trim().to_lowercase();
        let (name, email, token, expires) = self.edit_enrollment(|d| {
            let acct = table_mut(d, "accounts").get_mut(&username).and_then(Value::as_object_mut).ok_or_else(|| refuse(404, "No such account."))?;
            let name = if truthy(acct.get("name")) { str_or(acct.get("name")) } else { username.clone() };
            let email = str_or(acct.get("email"));
            // A link issued and then expired or pruned during one sign-in must still invalidate its snapshot.
            let generation = acct.get("reset_generation").map_or(Some(1), |v| v.as_u64()?.checked_add(1))
                .ok_or_else(|| state_failed("Invalid account reset generation."))?;
            acct.insert("reset_generation".into(), Value::from(generation));
            invalidate_signins(d, &username);
            let (token, expires) = self.new_invite(d, &name, &email, by, true);
            Ok((name, email, token, expires))
        })?;
        let (base, org) = (self.base(), self.org());
        let link = format!("{base}/meet/join#t={token}");
        let text = account_reset_text(&name, &username, &link, expires, &base, &org);
        let (mail, email_error) = self.mail_out("meet.account.reset", &email, ACCOUNT_RESET_SUBJECT, &text);
        let answer = json!({
            "ok": true, "username": username, "name": name, "email": email, "expires": expires, "link": link,
            "email_draft": { "to": email, "subject": ACCOUNT_RESET_SUBJECT, "body": text },
            "mail": mail, "emailed": mail == "sent", "email_error": email_error,
        });
        Ok((answer, username, json!({ "email": email, "mail": mail })))
    }

    /// Delete the account and its open invites; devices it set up stay until revoked.
    pub fn remove(&self, b: &Obj) -> Result<(Value, String, Value), Refusal> {
        let username = str_or(b.get("username")).trim().to_lowercase();
        let email = self.edit_enrollment(|d| {
            let acct = take(table_mut(d, "accounts"), &username).filter(Value::is_object).ok_or_else(|| refuse(404, "No such account."))?;
            let email = acct.get("email").cloned().unwrap_or(Value::Null);
            table_mut(d, "account_invites").retain(|_, i| !(i.is_object() && i.get("email") == Some(&email)));
            invalidate_signins(d, &username);
            Ok(str_or(Some(&email)))
        })?;
        Ok((json!({ "ok": true }), username, json!({ "email": email })))
    }

    pub fn set_approval(&self, b: &Obj) -> Result<(Value, String, Value), Refusal> {
        let mode = str_or(b.get("mode")).trim().to_lowercase();
        if mode != "auto" && mode != "queue" {
            return Err(refuse(400, "The approval mode must be auto or queue."));
        }
        self.store.edit(|d| {
            d.insert("account_approval".into(), Value::from(mode.as_str()));
            Ok(())
        })?;
        Ok((json!({ "ok": true, "approval": mode }), mode.clone(), Value::Null))
    }

    /// Clear an account's failed sign-ins and lock.
    pub fn unlock(&self, b: &Obj) -> Result<(Value, String, Value), Refusal> {
        let username = str_or(b.get("username")).trim().to_lowercase();
        let was = self.store.edit(|d| {
            let row = table_mut(d, "accounts").get_mut(&username).and_then(Value::as_object_mut).ok_or_else(|| refuse(404, "No such account."))?;
            let sources = row.remove("sources").and_then(|s| s.as_object().map(|s| s.values().map(|r| num(r.get("locked_until"))).fold(0.0, f64::max))).unwrap_or(0.0);
            let was = num(row.get("locked_until")).max(sources);
            row.insert("failures".into(), Value::from(0));
            row.insert("locked_until".into(), Value::from(0));
            Ok(was)
        })?;
        Ok((json!({ "ok": true }), username, json!({ "wasLocked": was > self.now() })))
    }
}

// ── IC-1a: the identity cutover (console_cutover) ───────────────────────────────────────────────────────────

/// IC-1 6.7: the relay is asked for an org's policy at most this often; the pinned policy answers in between.
const POLICY_EVERY: f64 = 60.0;
const NO_TERMS: &str = "The console has not read the signer policy yet. Try again in a minute.";
const SET_TOO_BIG: &str = "More than 20,000 accounts belong to this organization, more than one account set can list.";
const EXPORT_TOO_BIG: &str = "More than 20,000 accounts would be exported. Export the accounts that are not connected.";
const NO_PROVIDER: &str = "Choose one of the organization's identity providers.";
const NO_ORG: &str = "Choose the organization.";
const NO_DIRECTORY_USER: &str = "Choose an account of the directory list.";

/// The account row is connected to the organization's sign-in (IC-1 4.3, 5.6).
fn merged(a: &Value) -> bool {
    a.get("merged").is_some_and(Value::is_object)
}

/// The account `username` waits for the signer to take its org's account set (IC-1 8.2).
fn set_pending(d: &Obj, username: &str) -> bool {
    !username.is_empty() && table(d, "accounts").get(username).is_some_and(|a| truthy(a.get("set_pending")))
}

/// An audit detail with `error` first, then `detail`'s fields.
fn with_error(error: &str, detail: &Value) -> Value {
    let mut o = Obj::new();
    o.insert("error".into(), Value::from(error));
    o.extend(detail.as_object().cloned().unwrap_or_default());
    Value::Object(o)
}

/// IC-1 6.4: "Password sign-in ended on <date>. Sign in with <org>." with `use_sso`.
fn ended(c: &OrgCut) -> Refusal {
    refuse_sso(403, ic::fill(ic::ENDED, &[("<date>", &day_words(c.cut.end)), ("<org>", &c.label)]))
}

/// The org the root assigned an email's domain to ("" when none).
fn org_in(terms: &crate::meet_org_policy::SignerTerms, email: &str) -> String {
    email.rsplit_once('@').map(|(_, d)| terms.org_of(&d.to_lowercase())).unwrap_or_default()
}

/// `https://host[:port]` of an https URL, for a CSP source; None for anything else.
fn origin_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_lowercase();
    (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))).then(|| format!("https://{host}"))
}

/// What a bulk merge route works on: the org, its registry entry, the cutover naming it.
struct MergeCtx {
    org: String,
    provider: String,
    iss: String,
    terms: crate::meet_org_policy::SignerTerms,
    policy: Option<Obj>,
    c: OrgCut,
}

impl Accounts {
    fn gate_on(&self, id: &str) -> bool {
        self.gates.iter().any(|g| g == id)
    }

    /// IC-1 11 and 3.5 step 1: G-IC-MERGE and G-IC-MERGE-<kind> verified, else `FEATURE_DISABLED`.
    fn merge_gated(&self, org: &str, provider: &str) -> Result<(), Refusal> {
        let kind = self.signer_terms().and_then(|t| t.provider(org, provider).map(|e| e.kind.clone())).unwrap_or_default();
        if kind.is_empty() || !self.gate_on(ic::GATE_MERGE) || !self.gate_on(&format!("{}-{kind}", ic::GATE_MERGE)) {
            return Err(refuse(403, ic::FEATURE_DISABLED));
        }
        Ok(())
    }

    /// A session with the relay, so its signer policy is known (nothing is sent while one is open).
    fn hello_now(&self) {
        if let Some(r) = &self.relay {
            let (_, t) = r.using();
            let _ = r.hello(&*t, &|| self.warn_not_admin());
        }
    }

    /// The root's CRL (an intermediate's policy needs it): the fleet console's when it holds this root and a list the
    /// root signed; else the newest list the root signed that the relay serves at `/v1/crl` (an org whose signer
    /// holds the root, as the SSO service and the apps take it), asked at most every `POLICY_EVERY` and kept when the
    /// relay cannot answer. A list the pinned root did not sign, or one past its next update, is never used.
    fn root_crl(&self) -> Option<Crl> {
        let root = self.root.as_ref()?;
        let rooted = |c: &Crl| c.issuer == root.subject && c.signature_valid(&root.spki);
        let fleet = self.host.meet_root().and_then(|(der, crl)| {
            let held = Cert::from_der(&der)?;
            let crl = Crl::from_pem(crl?.as_bytes())?;
            (held.spki == root.spki && held.subject == root.subject && rooted(&crl)).then_some(crl)
        });
        if fleet.is_some() {
            return fleet;
        }
        let now = self.now();
        let mut held = self.relay_crl.lock();
        if held.as_ref().is_none_or(|(asked, _)| now - asked >= POLICY_EVERY || now < *asked) {
            let newest = self.relay.as_ref().map(Relay::crls).unwrap_or_default().into_iter().filter(|c| rooted(c)).max_by_key(|c| c.this_update);
            let kept = held.take().and_then(|(_, c)| c);
            let best = match (kept, newest) {
                (Some(k), Some(n)) => Some(if n.this_update >= k.this_update { n } else { k }),
                (k, n) => n.or(k),
            };
            *held = Some((now, best));
        }
        held.as_ref().and_then(|(_, c)| c.clone()).filter(|c| c.next_update.is_none_or(|n| n as f64 > now))
    }

    /// The org the root assigned an email's domain to ("" when none, or before the signer policy is known).
    fn org_of(&self, email: &str) -> String {
        self.signer_terms().map(|t| org_in(&t, email)).unwrap_or_default()
    }

    /// The orgs the console's Meet device administers: every org for a signer-policy admin, else those whose
    /// `org_admins` list it.
    fn console_orgs(&self) -> Vec<String> {
        let Some(terms) = self.signer_terms() else { return Vec::new() };
        let me = self.console_email();
        let signer_admin = self.held_signer_policy().0.and_then(|p| p.get("admins").and_then(Value::as_array).map(|a| a.iter().any(|x| x.as_str() == Some(me.as_str())))).unwrap_or(false);
        let mut orgs: Vec<String> = terms.org_domains.keys().filter(|o| signer_admin || terms.org_admins.get(o.as_str()).is_some_and(|a| a.contains(&me))).cloned().collect();
        orgs.sort();
        orgs
    }

    /// The one org the console administers, or "" (an unknown username then hears no org's cutover).
    fn home_org(&self) -> String {
        let mut orgs = self.console_orgs();
        if orgs.len() == 1 { orgs.remove(0) } else { String::new() }
    }

    /// IC-1 6.7: the relay's policy of `org`, verified under the pinned Meet root, pinned when its `seq` is not below
    /// the pin. No policy at the relay leaves the pin as it is.
    fn refresh_policy(&self, org: &str, now: f64) -> Result<(), String> {
        let answer = match self.relay_admin("GET", &format!("/v1/org/policy?org={}", quote(org, "")), None) {
            Ok(a) => a,
            Err(e) if e.status == 404 => return Ok(()),
            Err(e) => return Err(e.message),
        };
        let root = self.root.as_ref().ok_or("the Meet root cannot be read")?;
        let signer = answer.get("signer_policy").and_then(Value::as_object).ok_or("the relay sent no signer policy")?;
        let crl = self.root_crl();
        let v = crate::meet_org_policy::verify(answer.get("signed").unwrap_or(&Value::Null), root, signer, crl.as_ref(), "", now).map_err(|e| format!("the policy of {org} does not verify: {e:?}"))?;
        if v.org != org {
            return Err(format!("the relay sent the policy of {} for {org}", v.org));
        }
        let lowering = answer.get("pending_lowering").is_some_and(Value::is_object);
        let same = self.store.read(|d| Ok(table(d, "policy_pin").get(org).is_some_and(|p| p.get("hash").and_then(Value::as_str) == Some(v.hash.as_str()) && truthy(p.get("lowering")) == lowering)));
        if same.map_err(|e| e.message)? {
            return Ok(());
        }
        self.store
            .edit(|d| {
                let pins = table_mut(d, "policy_pin");
                if pins.get(org).and_then(|p| p.get("seq")).and_then(Value::as_i64).is_some_and(|s| s > v.seq) {
                    return Ok(());
                }
                pins.insert(org.to_owned(), json!({ "seq": v.seq, "hash": v.hash, "policy": v.policy, "lowering": lowering }));
                Ok(())
            })
            .map_err(|e| e.message)
    }

    /// IC-1 6.7: the org's pinned policy (asking the relay when due) and whether a lowering is pending. The console
    /// never acts on a policy older than its pin; when the relay cannot answer, the pin stands.
    fn org_policy(&self, org: &str) -> Option<(Obj, bool)> {
        if org.is_empty() {
            return None;
        }
        let now = self.now();
        let due = {
            let mut asked = self.policy_asked.lock();
            let due = asked.get(org).is_none_or(|t| now - t >= POLICY_EVERY || now < *t);
            if due {
                asked.insert(org.to_owned(), now);
            }
            due
        };
        if due && self.relay.is_some() {
            if let Err(why) = self.refresh_policy(org, now) {
                self.host.log("meet.accounts.policy-refused", &why);
            }
        }
        let pin = self.store.read(|d| Ok(table(d, "policy_pin").get(org).cloned())).ok().flatten()?;
        Some((pin.get("policy")?.as_object()?.clone(), truthy(pin.get("lowering"))))
    }

    fn cutover_in(&self, org: &str) -> Option<OrgCut> {
        let (policy, lowering) = self.org_policy(org)?;
        let cut = ic::Cutover::of(&policy)?;
        let label = policy.get("label").and_then(Value::as_str).filter(|l| !l.is_empty()).unwrap_or(org).to_owned();
        let idp = cut.idp_words(self.signer_terms().as_ref(), org);
        Some(OrgCut { org: org.to_owned(), label, cut, idp, lowering })
    }

    fn cutover_of(&self, email: &str) -> Option<OrgCut> {
        self.cutover_in(&self.org_of(email))
    }

    /// `<org>` without a cutover: the pinned policy's label, else the org's id, else what people type.
    fn label_of(&self, org: &str) -> String {
        let pinned = self.store.read(|d| Ok(table(d, "policy_pin").get(org).and_then(|p| p.get("policy")).and_then(|p| p.get("label")).and_then(Value::as_str).map(str::to_owned))).ok().flatten();
        pinned.filter(|l| !l.is_empty()).unwrap_or_else(|| if org.is_empty() { self.org() } else { org.to_owned() })
    }

    /// The console's own Meet device certificate as `identity_cutover.password_console` names a console; None when
    /// the certificate does not read or is not the sealed key's.
    fn own_key(&self) -> Option<ic::ConsoleKey> {
        let cert = Cert::from_pem(&self.settings.as_ref()?.relay_cert_pem)?;
        if self.device_key.as_ref()?.spki() != cert.spki {
            return None;
        }
        Some(ic::ConsoleKey::of_cert(&cert, &self.console_email()))
    }

    /// IC-1 6.5: the signer refuses this principal's password-born renewals (merged, or the cutover ended).
    fn renewal_refused(&self, principal: &str) -> bool {
        if self.cutover_of(principal).is_some_and(|c| c.cut.ended(self.now() as i64)) {
            return true;
        }
        self.store.read(|d| Ok(table(d, "accounts").get(&account_named(d, principal)).is_some_and(merged))).unwrap_or(false)
    }

    /// IC-1 8.2: the org's full account set (every account row's email in the org, locked and merged ones too),
    /// signed with the console's Meet device key, to the signer through the relay. Its version is above every one the
    /// console sent, and never below the clock, so a lost state file still sends a higher one.
    fn send_account_set(&self, org: &str) -> Result<u64, Refusal> {
        let terms = self.signer_terms().ok_or_else(|| refuse(503, NO_TERMS))?;
        if org.is_empty() {
            return Err(refuse(400, NO_ORG));
        }
        let key = self.device_key()?;
        let cert_pem = self.settings.as_ref().map(|s| s.relay_cert_pem.clone()).unwrap_or_default();
        let now = self.now() as i64;
        let (principals, last) = self.store.read(|d| {
            let principals: BTreeSet<String> = table(d, "accounts").values().filter_map(|a| a.get("email").and_then(Value::as_str)).map(str::to_lowercase).filter(|e| org_in(&terms, e) == org).collect();
            Ok((principals, table(d, "account_sets").get(org).and_then(|s| s.get("version")).and_then(Value::as_u64).unwrap_or(0)))
        })?;
        if principals.len() > ic::ACCOUNTS_MAX {
            return Err(refuse(409, SET_TOO_BIG));
        }
        let version = (last + 1).max(u64::try_from(now).unwrap_or(0));
        let set = ic::account_set(org, version, now, &principals);
        let bytes = ic::account_set_bytes(&set).ok_or_else(|| refuse(502, "The account set cannot be encoded."))?;
        let sig = key.sign(&bytes).map_err(|e| refuse(502, e))?;
        self.relay_admin("POST", "/v1/admin/account-set", Some(json!({ "set": set, "sig": crate::meet_json::b64(&sig), "cert_pem": cert_pem })))?;
        self.store.edit(|d| {
            table_mut(d, "account_sets").insert(org.to_owned(), json!({ "version": version, "count": principals.len(), "at": now }));
            for a in table_mut(d, "accounts").values_mut().filter_map(Value::as_object_mut) {
                if a.get("email").and_then(Value::as_str).is_some_and(|e| principals.contains(&e.to_lowercase())) {
                    a.retain(|k, _| k != "set_pending");
                }
            }
            Ok(())
        })?;
        self.sets_sent.lock().insert(org.to_owned());
        Ok(version)
    }

    /// On every approval pass: IC-1 8.2, the full account set of each org the console administers once per start
    /// (an empty one included) and again for accounts the signer has not taken; 5.6, merge results while connections
    /// wait; D8, the unmerged hashes of an ended cutover deleted 30 days after its end unless a lowering is pending.
    fn cutover_pass(&self) {
        if self.relay.is_none() || self.device_key.is_none() {
            return;
        }
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let Some(terms) = self.signer_terms() else { return };
        let (pending, merging): (BTreeSet<String>, BTreeSet<String>) = self
            .store
            .read(|d| {
                let (mut pending, mut merging) = (BTreeSet::new(), BTreeSet::new());
                for a in table(d, "accounts").values() {
                    let org = a.get("email").and_then(Value::as_str).map(|e| org_in(&terms, e)).unwrap_or_default();
                    if org.is_empty() {
                        continue;
                    }
                    if truthy(a.get("set_pending")) {
                        pending.insert(org.clone());
                    }
                    if a.get("merging").is_some_and(Value::is_object) {
                        merging.insert(org);
                    }
                }
                Ok((pending, merging))
            })
            .unwrap_or_default();
        let sent = self.sets_sent.lock().clone();
        let due: BTreeSet<String> = self.console_orgs().into_iter().filter(|o| !sent.contains(o)).chain(pending).collect();
        for org in due {
            if let Err(e) = self.send_account_set(&org) {
                self.host.log("meet.accounts.account-set-failed", &format!("{org}: {}", e.message));
            }
        }
        for org in merging {
            if let Err(e) = self.merge_results(&org) {
                self.host.log("meet.accounts.merge-results-failed", &format!("{org}: {}", e.message));
            }
        }
        let now = self.now() as i64;
        let pinned: Vec<String> = self.store.read(|d| Ok(table(d, "policy_pin").keys().cloned().collect())).unwrap_or_default();
        for org in pinned {
            let Some(c) = self.cutover_in(&org) else { continue };
            if c.cut.ended(now) && now >= c.cut.end + ic::HASH_KEEP_AFTER_END && !c.lowering {
                self.delete_hashes(&c, &terms);
            }
        }
    }

    /// D8: every remaining password hash of the org deleted (`pw_deleted` keeps when); audited with the count only.
    fn delete_hashes(&self, c: &OrgCut, terms: &crate::meet_org_policy::SignerTerms) {
        let now = self.now();
        let deleted = self.store.edit(|d| {
            let mut n = 0usize;
            for a in table_mut(d, "accounts").values_mut().filter_map(Value::as_object_mut) {
                let mine = a.get("email").and_then(Value::as_str).is_some_and(|e| org_in(terms, e) == c.org);
                if mine && a.contains_key("pw") {
                    a.retain(|k, _| k != "pw");
                    a.insert("pw_deleted".into(), Value::from(now));
                    n += 1;
                }
            }
            Ok(n)
        });
        match deleted {
            Ok(0) => {}
            Ok(n) => self.host.audit(Entry { actor: "console", action: "meet.account.hash.delete", target: &c.org, result: "ok", ip: None, detail: json!({ "count": n, "end": c.cut.end }) }),
            Err(e) => self.host.log("meet.accounts.state", &e.message),
        }
    }

    /// IC-1 4.3 `POST /meet/api/merge/proof {username, password, ticket}`: the ticket checked, the console's own key
    /// checked against the one the org approved, the password checked exactly as `signin` checks it, then a
    /// 120-second password proof bound to the ticket, signed with the console's Meet device key. Audited without the
    /// password or the proof's signature.
    pub fn merge_proof(&self, b: &Obj, address: &str) -> Result<Value, Refusal> {
        self.limits.hit(address, self.now())?;
        self.refuse_government()?;
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let now = self.now() as i64;
        let stale = || refuse(400, ic::TICKET_STALE);
        let terms = self.signer_terms().ok_or_else(stale)?;
        let root = self.root.as_ref().ok_or_else(stale)?;
        let crl = self.root_crl();
        let ticket = ic::verify_ticket(b.get("ticket").unwrap_or(&Value::Null), &ic::Trust { root, crl: crl.as_ref(), now }, &terms).ok_or_else(stale)?;
        self.merge_gated(&ticket.org, &ticket.provider)?;
        let cut = self.cutover_in(&ticket.org);
        let label = cut.as_ref().map(|c| c.label.clone()).unwrap_or_else(|| self.label_of(&ticket.org));
        let console = self.own_key();
        if let Some(c) = &cut {
            if console.as_ref() != Some(&c.cut.console) {
                self.host.log("meet.accounts.key-not-approved", &format!("the console's Meet device key is not the password_console of {}", c.org));
                return Err(refuse(503, ic::fill(ic::KEY_NOT_APPROVED, &[("<org>", &label)])));
            }
        }
        let (key, acct, _) = self.lookup(b.get("username"))?;
        let email = acct.as_ref().map(|a| str_or(a.get("email"))).unwrap_or_default();
        let detail = json!({ "provider": ticket.provider, "ticket_sha256": ticket.sha256 });
        // RC-3, as `signin`: the password is checked either way and a lock answers as a wrong password does
        let stored = acct.as_ref().and_then(|a| a.get("pw")).and_then(Value::as_str).map(str::to_owned);
        let good = verify_password(b.get("password"), stored.as_deref());
        if let Some(r) = self.locked(&key, &email, acct.as_ref(), "meet.account.merge.proof", &detail, address) {
            return Err(r);
        }
        let Some(acct) = acct.filter(|_| good) else {
            self.password_failed(&key, "meet.account.merge.proof", &detail, address)?;
            return Err(refuse(401, SIGNIN_WRONG));
        };
        let refused = |why: &str, r: Refusal| {
            self.host.audit(Entry { actor: &key, action: "meet.account.merge.proof", target: &email, result: "refused", ip: Some(address), detail: with_error(why, &detail) });
            r
        };
        if email.to_lowercase() != ticket.principal {
            return Err(refused("another person", refuse(403, ic::fill(ic::OTHER_PERSON, &[("<org>", &label)]))));
        }
        if merged(&acct) {
            return Err(refused("merged", refuse_sso(409, ic::fill(ic::PROOF_MERGED, &[("<org>", &label)]))));
        }
        let kind = terms.provider(&ticket.org, &ticket.provider).map(|e| e.kind.clone()).unwrap_or_default();
        let Some(c) = cut.filter(|c| c.cut.names(&ticket.provider)) else {
            return Err(refused("no cutover", refuse(403, ic::fill(ic::NOT_MOVING, &[("<org>", &label), ("<idp>", crate::meet_org_policy::kind_name(&kind))]))));
        };
        if c.cut.ended(now) {
            return Err(refused("cutover ended", ended(&c)));
        }
        let console = console.ok_or_else(|| refuse(503, ic::fill(ic::KEY_NOT_APPROVED, &[("<org>", &label)])))?;
        let proof = ic::proof_for(&ticket, &console, now);
        if !proof.as_object().is_some_and(|p| ic::proof_times_ok(p, &ticket.ticket, now)) {
            return Err(refused("proof times", stale()));
        }
        let bytes = ic::password_proof_bytes(&proof).ok_or_else(stale)?;
        let sig = self.device_key()?.sign(&bytes).map_err(|e| refuse(502, e))?;
        self.store.edit(|d| {
            if let Some(row) = table_mut(d, "accounts").get_mut(&key).and_then(Value::as_object_mut) {
                // RC-3, as `signin`: a right password clears its own source only; the account's count expires by itself
                if let Some(sources) = row.get_mut("sources").and_then(Value::as_object_mut) {
                    sources.remove(address);
                }
                row.insert("merging".into(), json!({ "provider": ticket.provider, "ticket_sha256": ticket.sha256, "at": now }));
            }
            Ok(())
        })?;
        self.host.audit(Entry { actor: &key, action: "meet.account.merge.proof", target: &email, result: "ok", ip: Some(address), detail: json!({ "username": key, "provider": ticket.provider, "ticket_sha256": ticket.sha256 }) });
        let cert_pem = self.settings.as_ref().map(|s| s.relay_cert_pem.clone()).unwrap_or_default();
        // `password_proof_sha256` spares the web page a CE-1 encoder for its submit proof (S); the SSO service and the
        // signer compute it again from P
        Ok(json!({ "ok": true, "password_proof": { "proof": proof, "sig": crate::meet_json::b64(&sig), "cert_pem": cert_pem }, "password_proof_sha256": sha256_hex(&bytes) }))
    }

    /// IC-1 4.6: the providers people can connect to now: every open cutover of an org the console administers, each
    /// provider with the origin of its SSO service.
    fn connect_providers(&self) -> Vec<Value> {
        let now = self.now() as i64;
        let terms = self.signer_terms();
        let mut out = Vec::new();
        for org in self.console_orgs() {
            let Some(c) = self.cutover_in(&org).filter(|c| c.cut.started(now) && !c.cut.ended(now)) else { continue };
            for id in &c.cut.providers {
                let kind = terms.as_ref().and_then(|t| t.provider(&org, id)).map(|e| e.kind.clone()).unwrap_or_default();
                let Some(url) = self.host.sso_url(&org, id) else { continue };
                let Some(sso) = origin_of(&url) else { continue };
                let base = url.trim_end_matches('/');
                out.push(json!({ "org": org, "label": c.label, "provider": id, "name": crate::meet_org_policy::kind_name(&kind), "sso": sso, "sso_url": base, "end": c.cut.end, "end_words": day_words(c.cut.end) }));
            }
        }
        out
    }

    /// `POST /meet/api/connect/info {}`: what the connect page and the sign-in page's "Connect your <org> account"
    /// link read: the open cutovers' providers, or the 6.4 words once a cutover ended.
    pub fn connect_info(&self, address: &str) -> Result<Value, Refusal> {
        self.limits.hit(address, self.now())?;
        let providers = self.connect_providers();
        if providers.is_empty() {
            let now = self.now() as i64;
            if let Some(c) = self.console_orgs().iter().filter_map(|o| self.cutover_in(o)).find(|c| c.cut.ended(now)) {
                return Err(ended(&c));
            }
            return Ok(json!({ "ok": true, "open": false }));
        }
        Ok(json!({ "ok": true, "open": true, "providers": providers }))
    }

    /// IC-1 6.3, 6.4 and 6.2: each cutover of an org the console administers, for the accounts page.
    fn cutover_views(&self) -> Vec<Value> {
        let Some(terms) = self.signer_terms() else { return Vec::new() };
        let now = self.now() as i64;
        let key = self.own_key();
        let mut out = Vec::new();
        for org in self.console_orgs() {
            let Some(c) = self.cutover_in(&org) else { continue };
            let people = self.org_people(&org, &terms);
            let connected = people.iter().filter(|p| p.merged.is_some()).count();
            let unmerged: Vec<&str> = people.iter().filter(|p| p.merged.is_none()).map(|p| p.username.as_str()).collect();
            let date = day_words(c.cut.end);
            let line = if c.cut.ended(now) {
                ic::fill(ic::ENDED_LINE, &[("<n>", &ic::count_words(unmerged.len())), ("<idp>", &c.idp)])
            } else {
                ic::fill(ic::WINDOW_LINE, &[("<connected>", &ic::count_words(connected)), ("<total>", &ic::count_words(people.len())), ("<left>", &ic::count_words(unmerged.len())), ("<date>", &date)])
            };
            let key_ok = key.as_ref() == Some(&c.cut.console);
            let providers: Vec<Value> = c
                .cut
                .providers
                .iter()
                .map(|id| {
                    let kind = terms.provider(&org, id).map(|e| e.kind.as_str()).unwrap_or("");
                    let name = crate::meet_org_policy::kind_name(kind);
                    // IC-1c 7.3: at start the page lists the outbox's open intents (no credential is held then)
                    let open = self.push.outbox_open(&org, id);
                    let words = if open == 0 { String::new() } else { crate::console_idp_push::open_words(name, open) };
                    json!({ "id": id, "name": name, "gate": self.merge_gated(&org, id).is_ok(), "push": self.push_gated(&org, id).is_ok(), "push_open": open, "push_words": words })
                })
                .collect();
            out.push(json!({
                "org": org, "label": c.label, "providers": providers, "start": c.cut.start, "end": c.cut.end, "end_words": date,
                "ended": c.cut.ended(now), "line": line, "connected": connected, "total": people.len(),
                "unmerged": if c.cut.ended(now) { unmerged } else { Vec::new() },
                "key_ok": key_ok, "key_words": if key_ok { String::new() } else { ic::fill(ic::KEY_NOT_YET, &[("<org>", &c.label)]) },
                "lowering": c.lowering,
            }));
        }
        out
    }

    /// The password accounts of `org` as the preview and the export see them.
    fn org_people(&self, org: &str, terms: &crate::meet_org_policy::SignerTerms) -> Vec<ic::Person> {
        self.store
            .read(|d| {
                Ok(table(d, "accounts")
                    .iter()
                    .filter_map(|(u, a)| {
                        let email = a.get("email")?.as_str()?.to_lowercase();
                        (org_in(terms, &email) == org).then(|| ic::Person {
                            username: u.clone(),
                            name: str_or(a.get("name")),
                            merged: a.get("merged").filter(|m| m.is_object()).map(|m| (str_or(m.get("provider")), str_or(m.get("sub")), num(m.get("at")) as i64)),
                            email,
                        })
                    })
                    .collect())
            })
            .unwrap_or_default()
    }

    /// 3.5 step 7: the principals of `org` that need a second administrator (signer-policy admins, `org_admins`, the
    /// org policy's `admins` and `archive_reviewers`).
    fn privileged_of(&self, org: &str, policy: Option<&Obj>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut add = |list: Option<&Value>| {
            for x in list.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                out.insert(x.to_lowercase());
            }
        };
        add(self.held_signer_policy().0.as_ref().and_then(|p| p.get("admins")));
        if let Some(p) = policy {
            add(p.get("admins"));
            add(p.get("archive_reviewers"));
        }
        if let Some(l) = self.signer_terms().and_then(|t| t.org_admins.get(org).cloned()) {
            out.extend(l.into_iter().map(|x| x.to_lowercase()));
        }
        out
    }

    /// A bulk merge route's org (the console's own when one), provider and cutover; the merge gates first.
    fn merge_ctx(&self, b: &Obj) -> Result<MergeCtx, Refusal> {
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let terms = self.signer_terms().ok_or_else(|| refuse(503, NO_TERMS))?;
        let org = match str_or(b.get("org")).trim().to_lowercase() {
            o if o.is_empty() => self.home_org(),
            o => o,
        };
        if org.is_empty() {
            return Err(refuse(400, NO_ORG));
        }
        let provider = str_or(b.get("provider")).trim().to_lowercase();
        let iss = terms.provider(&org, &provider).map(|e| e.iss.clone()).ok_or_else(|| refuse(400, NO_PROVIDER))?;
        self.merge_gated(&org, &provider)?;
        let policy = self.org_policy(&org).map(|p| p.0);
        let c = self.cutover_in(&org).filter(|c| c.cut.names(&provider)).ok_or_else(|| {
            let kind = terms.provider(&org, &provider).map(|e| e.kind.as_str()).unwrap_or("");
            refuse(403, ic::fill(ic::NOT_MOVING, &[("<org>", &self.label_of(&org)), ("<idp>", crate::meet_org_policy::kind_name(kind))]))
        })?;
        Ok(MergeCtx { org, provider, iss, terms, policy, c })
    }

    fn idp_of(&self, x: &MergeCtx) -> &'static str {
        crate::meet_org_policy::kind_name(x.terms.provider(&x.org, &x.provider).map(|e| e.kind.as_str()).unwrap_or(""))
    }

    /// 5.2: every page of the newest snapshot the relay keeps, each checked (signature, chain, registry serial).
    fn directory(&self, x: &MergeCtx) -> Result<ic::Directory, Refusal> {
        let none = || refuse(404, ic::fill(ic::NO_DIRECTORY, &[("<idp>", self.idp_of(x))]));
        let root = self.root.as_ref().ok_or_else(|| refuse(502, "The Meet root cannot be read."))?;
        let get = |page: i64| -> Result<Value, Refusal> {
            let path = format!("/v1/admin/merge/directory?org={}&provider={}&page={page}", quote(&x.org, ""), quote(&x.provider, ""));
            match self.relay_admin("GET", &path, None) {
                Ok(a) => a.get("page").filter(|p| p.is_object()).cloned().ok_or_else(none),
                Err(e) if e.status == 404 => Err(none()),
                Err(e) => Err(e),
            }
        };
        let first = get(1)?;
        let pages = first.get("page").and_then(|p| p.get("pages")).and_then(Value::as_i64).filter(|n| (1..=crate::meet_org_policy::DIRECTORY_PAGES_MAX).contains(n)).ok_or_else(none)?;
        let mut wires = vec![first];
        for n in 2..=pages {
            wires.push(get(n)?);
        }
        let crl = self.root_crl();
        let trust = ic::Trust { root, crl: crl.as_ref(), now: self.now() as i64 };
        ic::directory_of(&wires, &trust, &x.terms, &x.org, &x.provider).ok_or_else(|| {
            self.host.log("meet.accounts.directory-refused", &format!("a directory page of {} {} did not verify; it was not used", x.org, x.provider));
            none()
        })
    }

    fn preview_of(&self, x: &MergeCtx, dir: &ic::Directory) -> ic::Preview {
        let admins = self.privileged_of(&x.org, x.policy.as_ref());
        ic::preview(&self.org_people(&x.org, &x.terms), dir, &x.provider, self.idp_of(x), &x.c.label, &|e| admins.contains(e))
    }

    /// IC-1 5.3 `GET meet/accounts/merge/preview?provider=&org=`: the sections, the header and the button words.
    pub fn merge_preview(&self, b: &Obj) -> Result<Value, Refusal> {
        let x = self.merge_ctx(b)?;
        let dir = self.directory(&x)?;
        let mut v = self.preview_of(&x, &dir).value(&dir.snapshot);
        v["ok"] = Value::Bool(true);
        v["org"] = Value::from(x.org.as_str());
        v["label"] = Value::from(x.c.label.as_str());
        v["provider"] = Value::from(x.provider.as_str());
        v["idp"] = Value::from(self.idp_of(&x));
        v["read_at"] = Value::from(dir.read_at);
        v["ended"] = Value::Bool(x.c.cut.ended(self.now() as i64));
        // 5.4: the snapshot an explicit link searches by email or name
        v["users"] = Value::Array(dir.users.iter().map(|u| json!({ "sub": u.sub, "email": u.email, "name": u.name, "active": u.active, "email_verified": u.email_verified })).collect());
        Ok(v)
    }

    /// 5.5: the console's approval of one row (`approve` proof over `approve_subject("sso_bind", principal,
    /// SHA-256(lp(iss, sub)), "approve")`), as the signer's `_approval` checks it with `item_id` the principal.
    fn merge_approval(&self, principal: &str, iss: &str, sub: &str) -> Result<Value, Refusal> {
        let subject = approve_subject("sso_bind", principal, &ic::pair_sha256(iss, sub), "approve");
        let (proof, ts) = make_proof(self.device_key()?, "approve", &subject, self.now() as i64)?;
        let cert_pem = self.settings.as_ref().map(|s| s.relay_cert_pem.clone()).unwrap_or_default();
        Ok(json!({ "id": principal, "cert_pem": cert_pem, "proof": proof, "ts": ts }))
    }

    /// 5.6: the rows to the relay in requests of at most 500, each account marked `merging`; the request hashes.
    fn merge_send(&self, x: &MergeCtx, snapshot: &str, rows: Vec<Value>) -> Result<Vec<String>, Refusal> {
        let mut out = Vec::new();
        for chunk in rows.chunks(ic::REQUEST_ROWS_MAX) {
            let now = self.now() as i64;
            let request = json!({ "org": x.org, "provider": x.provider, "snapshot": snapshot, "rows": chunk, "requested_at": now });
            let local = crate::meet_org_policy::canonical_json(&request).map(|j| sha256_hex(&j)).map_err(|e| refuse(502, e))?;
            let answer = self.relay_admin("POST", "/v1/admin/merge/request", Some(request))?;
            let sha = answer.get("request_sha256").and_then(Value::as_str).map(str::to_owned).unwrap_or(local);
            let principals: BTreeSet<String> = chunk.iter().filter_map(|r| r.get("principal").and_then(Value::as_str).map(str::to_owned)).collect();
            self.store.edit(|d| {
                for a in table_mut(d, "accounts").values_mut().filter_map(Value::as_object_mut) {
                    if a.get("email").and_then(Value::as_str).is_some_and(|e| principals.contains(&e.to_lowercase())) {
                        a.insert("merging".into(), json!({ "provider": x.provider, "request_sha256": sha, "at": now }));
                    }
                }
                Ok(())
            })?;
            out.push(sha);
        }
        Ok(out)
    }

    /// IC-1 5.5 `POST meet/accounts/merge/approve {org, provider, snapshot, count}` (step-up): the ready rows of the
    /// reviewed snapshot, each with the console's approval, and the administrators' rows without one (the SSO service
    /// makes them asks for a second administrator). Nothing is sent when the list changed since the review.
    pub fn merge_approve(&self, b: &Obj) -> Result<(Value, String, Value), Refusal> {
        let x = self.merge_ctx(b)?;
        let dir = self.directory(&x)?;
        let p = self.preview_of(&x, &dir);
        if str_or(b.get("snapshot")) != dir.snapshot || b.get("count").and_then(Value::as_u64) != Some(p.ready.len() as u64) {
            return Err(refuse(409, ic::PREVIEW_CHANGED));
        }
        let mut rows = Vec::new();
        for r in &p.ready {
            rows.push(json!({ "principal": r.email, "sub": r.sub, "match": "email", "approval": self.merge_approval(&r.email, &x.iss, &r.sub)? }));
        }
        for r in &p.admins {
            rows.push(json!({ "principal": r.email, "sub": r.sub, "match": "email" }));
        }
        let requests = if rows.is_empty() { Vec::new() } else { self.merge_send(&x, &dir.snapshot, rows)? };
        let answer = json!({ "ok": true, "org": x.org, "provider": x.provider, "rows": p.ready.len(), "admins": p.admins.len(), "requests": requests });
        let detail = json!({ "org": x.org, "rows": p.ready.len(), "admins": p.admins.len(), "requests": requests });
        Ok((answer, x.provider.clone(), detail))
    }

    /// IC-1 5.4 `POST meet/accounts/merge/link {org, provider, snapshot, username, sub}` (step-up): one account to one
    /// IdP account of the snapshot. Differing emails are an explicit link: no signed org profile says Standard,
    /// Managed or High, so every explicit link goes without the console's approval and waits for a second
    /// administrator in every profile (fail closed); the signer's 24-hour hold and the person's stop still apply. An
    /// administrator's same-email link waits for a second administrator too (3.5 step 7).
    pub fn merge_link(&self, b: &Obj) -> Result<(Value, String, Value), Refusal> {
        let x = self.merge_ctx(b)?;
        let dir = self.directory(&x)?;
        if str_or(b.get("snapshot")) != dir.snapshot {
            return Err(refuse(409, ic::PREVIEW_CHANGED));
        }
        let username = str_or(b.get("username")).trim().to_lowercase();
        let people = self.org_people(&x.org, &x.terms);
        let person = people.iter().find(|p| p.username == username && p.merged.is_none()).ok_or_else(|| refuse(404, "No such account."))?;
        let sub = str_or(b.get("sub"));
        let user = dir.users.iter().find(|u| u.sub == sub).ok_or_else(|| refuse(404, NO_DIRECTORY_USER))?;
        let idp = self.idp_of(&x);
        let words = |t: &str| ic::fill(t, &[("<idp>", idp), ("<org>", &x.c.label)]);
        if !user.active {
            return Err(refuse(409, words(ic::TURNED_OFF)));
        }
        if people.iter().any(|p| p.username != username && p.merged.as_ref().is_some_and(|m| m.0 == x.provider && m.1 == sub)) {
            return Err(refuse(409, words(ic::OTHER_LUCID_PERSON)));
        }
        let explicit = user.email != person.email;
        let second = explicit || self.privileged_of(&x.org, x.policy.as_ref()).contains(&person.email);
        let mut row = json!({ "principal": person.email, "sub": sub, "match": if explicit { "explicit" } else { "email" } });
        if !second {
            row["approval"] = self.merge_approval(&person.email, &x.iss, &sub)?;
        }
        let requests = self.merge_send(&x, &dir.snapshot, vec![row])?;
        let answer = json!({ "ok": true, "match": if explicit { "explicit" } else { "email" }, "second_admin": second, "held": explicit, "requests": requests });
        let detail = json!({ "org": x.org, "provider": x.provider, "match": if explicit { "explicit" } else { "email" }, "second_admin": second, "requests": requests });
        Ok((answer, username, detail))
    }

    /// IC-1 5.6 `GET meet/accounts/merge/results?org=` (and the approval pass while connections wait): the signed
    /// results the relay keeps, each verified; a `bound` row marks its account `merged` and deletes its password hash
    /// at once (D7); a refused row ends its `merging`.
    pub fn merge_results(&self, org: &str) -> Result<Value, Refusal> {
        let org = if org.trim().is_empty() { self.home_org() } else { org.trim().to_lowercase() };
        if org.is_empty() {
            return Err(refuse(400, NO_ORG));
        }
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let terms = self.signer_terms().ok_or_else(|| refuse(503, NO_TERMS))?;
        let root = self.root.as_ref().ok_or_else(|| refuse(502, "The Meet root cannot be read."))?;
        let answer = self.relay_admin("GET", &format!("/v1/admin/merge/results?org={}", quote(&org, "")), None)?;
        let crl = self.root_crl();
        let now = self.now() as i64;
        let trust = ic::Trust { root, crl: crl.as_ref(), now };
        let mut rows = Vec::new();
        let mut last: HashMap<String, (String, String, String, String)> = HashMap::new();
        for wire in answer.get("results").and_then(Value::as_array).into_iter().flatten() {
            let Some(r) = ic::verify_result(wire, &trust, &terms, &org) else {
                self.host.log("meet.accounts.merge-result-refused", &format!("a merge result of {org} did not verify; it was not used"));
                continue;
            };
            for row in &r.rows {
                last.insert(row.principal.clone(), (row.state.clone(), r.provider.clone(), row.sub.clone(), r.request_sha256.clone()));
                rows.push(json!({ "request_sha256": r.request_sha256, "provider": r.provider, "principal": row.principal, "sub": row.sub, "state": row.state, "words": row.words, "until": row.until }));
            }
        }
        let newly = self.store.edit(|d| {
            let mut newly = Vec::new();
            for a in table_mut(d, "accounts").values_mut().filter_map(Value::as_object_mut) {
                let email = a.get("email").and_then(Value::as_str).unwrap_or("").to_lowercase();
                let Some((state, provider, sub, sha)) = last.get(&email) else { continue };
                match state.as_str() {
                    "bound" => {
                        if !a.contains_key("merged") {
                            a.insert("merged".into(), json!({ "provider": provider, "sub": sub, "at": now, "how": "admin", "request_sha256": sha }));
                            newly.push(email.clone());
                        }
                        a.retain(|k, _| k != "pw" && k != "merging");
                    }
                    "refused" if a.get("merging").and_then(|m| m.get("request_sha256")).and_then(Value::as_str) == Some(sha.as_str()) => {
                        a.retain(|k, _| k != "merging");
                    }
                    _ => {}
                }
            }
            Ok(newly)
        })?;
        for email in &newly {
            self.host.audit(Entry { actor: "console", action: "meet.account.merged", target: email, result: "ok", ip: None, detail: json!({ "org": org, "how": "admin" }) });
        }
        Ok(json!({ "ok": true, "org": org, "results": rows, "merged": newly }))
    }

    /// IC-1 7.1 `POST meet/accounts/export {format, which, org}` (step-up): the org's accounts in one 7.2 format, only
    /// email, names and username; audited with the format, `which` and the row count, never the content.
    pub fn export(&self, b: &Obj) -> Result<Done, Refusal> {
        let format = str_or(b.get("format")).trim().to_lowercase();
        if !ic::EXPORT_FORMATS.iter().any(|f| f.0 == format) {
            return Err(refuse(400, ic::NO_SUCH_FORMAT));
        }
        let which = match str_or(b.get("which")).trim().to_lowercase() {
            w if w.is_empty() => "unmerged".to_owned(),
            w => w,
        };
        if which != "unmerged" && which != "all" {
            return Err(refuse(400, ic::NO_SUCH_WHICH));
        }
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let terms = self.signer_terms().ok_or_else(|| refuse(503, NO_TERMS))?;
        let org = match str_or(b.get("org")).trim().to_lowercase() {
            o if o.is_empty() => self.home_org(),
            o => o,
        };
        if org.is_empty() {
            return Err(refuse(400, NO_ORG));
        }
        let people: Vec<(ic::Person, bool)> = self.org_people(&org, &terms).into_iter().map(|p| { let m = p.merged.is_some(); (p, m) }).filter(|(_, m)| which == "all" || !m).collect();
        if people.len() > ic::ACCOUNTS_MAX {
            return Err(refuse(409, EXPORT_TOO_BIG));
        }
        let now = self.now() as i64;
        let (bytes, ctype, ext) = ic::export(&format, &org, &people, now).ok_or_else(|| refuse(400, ic::NO_SUCH_FORMAT))?;
        let name = ic::export_name(&org, &format, ext, now);
        let out = Out { status: 200, body: Value::Null, cookie: None, file: Some((bytes, ctype, format!("attachment; filename=\"{name}\""))) };
        Ok(Done::ok(out, Some(format.clone()), json!({ "org": org, "format": format, "which": which, "rows": people.len() })))
    }
}

// ── IC-1c: the push to the identity provider (console_idp_push) ────────────────────────────────────────────

impl Accounts {
    /// IC-1 11: G-IC-MERGE, G-IC-MERGE-<kind> and G-IC-PUSH-<kind> verified for an Authentik or Entra entry, else the
    /// signer's sentence for the push feature.
    fn push_gated(&self, org: &str, provider: &str) -> Result<(), Refusal> {
        let kind = self.signer_terms().and_then(|t| t.provider(org, provider).map(|e| e.kind.clone())).unwrap_or_default();
        let on = crate::console_idp_push::KINDS.contains(&kind.as_str())
            && self.gate_on(ic::GATE_MERGE)
            && self.gate_on(&format!("{}-{kind}", ic::GATE_MERGE))
            && self.gate_on(&format!("{}-{kind}", crate::console_idp_push::GATE_PUSH));
        if !on {
            return Err(refuse(403, crate::console_idp_push::PUSH_DISABLED));
        }
        Ok(())
    }

    /// A push route's org (the console's own when one), registry entry and IdP host: the push gates, a cutover naming
    /// the provider (the signer takes `console_log` only from the cutover's key-pinned console) and the console's own
    /// key the one the org approved.
    fn push_target(&self, b: &Obj) -> Result<(crate::console_idp_push::Target, crate::meet_org_policy::SignerTerms), Refusal> {
        if self.signer_terms().is_none() {
            self.hello_now();
        }
        let terms = self.signer_terms().ok_or_else(|| refuse(503, NO_TERMS))?;
        let org = match str_or(b.get("org")).trim().to_lowercase() {
            o if o.is_empty() => self.home_org(),
            o => o,
        };
        if org.is_empty() {
            return Err(refuse(400, NO_ORG));
        }
        let provider = str_or(b.get("provider")).trim().to_lowercase();
        let entry = terms.provider(&org, &provider).cloned().ok_or_else(|| refuse(400, NO_PROVIDER))?;
        self.push_gated(&org, &provider)?;
        let idp = crate::meet_org_policy::kind_name(&entry.kind);
        let c = self.cutover_in(&org).filter(|c| c.cut.names(&provider)).ok_or_else(|| refuse(403, ic::fill(ic::NOT_MOVING, &[("<org>", &self.label_of(&org)), ("<idp>", idp)])))?;
        if self.own_key().as_ref() != Some(&c.cut.console) {
            return Err(refuse(503, ic::fill(ic::KEY_NOT_APPROVED, &[("<org>", &c.label)])));
        }
        let (host, port) = crate::console_idp_push::idp_host(&entry.kind, &entry.iss, &entry.cloud).ok_or_else(|| refuse(403, crate::console_idp_push::PUSH_DISABLED))?;
        Ok((crate::console_idp_push::Target { org, provider, kind: entry.kind.clone(), idp: idp.to_owned(), host, port }, terms))
    }

    /// IC-1c 7.3 `GET meet/accounts/push?org=&provider=`: the open intents of the outbox and the ledger, with their
    /// words, and whether a plan and its credential are held.
    pub fn push_view(&self, b: &Obj) -> Result<Value, Refusal> {
        let (target, _) = self.push_target(b)?;
        Ok(self.push.open_view(self, &target))
    }

    /// 7.3 skip rule: the IdP's verified domains of `(org, provider)`, read from page 1 of the newest directory
    /// snapshot the relay keeps once its signature, chain and registry serial verify (5.2; every page of a snapshot
    /// carries the same list). None when the relay keeps no page or the page does not verify (the plan is then
    /// refused with `console_idp_push::NO_DOMAINS`).
    fn push_domains(&self, t: &crate::console_idp_push::Target, terms: &crate::meet_org_policy::SignerTerms) -> Result<Option<Vec<String>>, Refusal> {
        let root = self.root.as_ref().ok_or_else(|| refuse(502, "The Meet root cannot be read."))?;
        let path = format!("/v1/admin/merge/directory?org={}&provider={}&page=1", quote(&t.org, ""), quote(&t.provider, ""));
        let wire = match self.relay_admin("GET", &path, None) {
            Ok(a) => a.get("page").filter(|p| p.is_object()).cloned(),
            Err(e) if e.status == 404 => None,
            Err(e) => return Err(e),
        };
        let Some(wire) = wire else { return Ok(None) };
        let crl = self.root_crl();
        let trust = ic::Trust { root, crl: crl.as_ref(), now: self.now() as i64 };
        let Some(page) = ic::verify_page(&wire, &trust, terms, &t.org, &t.provider) else {
            self.host.log("meet.accounts.directory-refused", &format!("a directory page of {} {} did not verify; it was not used", t.org, t.provider));
            return Ok(None);
        };
        Ok(Some(page.get("verified_domains").and_then(Value::as_array).into_iter().flatten().filter_map(|d| d.as_str().map(str::to_owned)).collect()))
    }

    /// IC-1c 7.3 `POST meet/accounts/push/plan {org, provider, token}`: the dry run. The credential is copied once,
    /// straight from the request into the push's own buffer (wiped when dropped, on unwind too), and held only by the
    /// push (memory, 60 minutes at most); the request itself is wiped by the console when it ends. The audit names the
    /// counts and the plan's hash, never the credential.
    pub fn push_plan(&self, params: &Value, by: &str) -> Result<(Value, String, Value), Refusal> {
        let token = crate::console_idp_push::Secret::copied(params.get("token").and_then(Value::as_str).unwrap_or(""));
        let b: Obj = params.as_object().map(|o| o.iter().filter(|(k, _)| k.as_str() != "token").map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        let (target, terms) = self.push_target(&b)?;
        let token = token.checked().ok_or_else(|| refuse(400, ic::fill(crate::console_idp_push::NO_CREDENTIAL, &[("<idp>", &target.idp)])))?;
        let domains = self.push_domains(&target, &terms)?;
        let accounts: Vec<crate::console_idp_push::PlanAccount> = self
            .org_people(&target.org, &terms)
            .into_iter()
            .map(|p| crate::console_idp_push::PlanAccount { merged: p.merged.is_some(), username: p.username, email: p.email, name: p.name })
            .collect();
        let provider = target.provider.clone();
        let v = self.push.plan(self, target, token, &accounts, domains, by)?;
        let detail = json!({ "org": v["org"], "provider": v["provider"], "plan_sha256": v["plan_sha256"], "exists": v["exists"], "create": v["create"], "conflict": v["conflict"], "skip": v["skip"], "reconciled": v["reconciled"] });
        Ok((v, provider, detail))
    }

    /// IC-1c 7.3 `POST meet/accounts/push/run {org, provider, plan_sha256}` (step-up): the plan held for them, run.
    pub fn push_run(&self, b: &Obj, by: &str) -> Result<(Value, String, Value), Refusal> {
        let (target, _) = self.push_target(b)?;
        let sha = str_or(b.get("plan_sha256")).trim().to_lowercase();
        let v = self.push.run(self, &target.org, &target.provider, &sha, by)?;
        let detail = json!({ "org": v["org"], "provider": v["provider"], "plan_sha256": v["plan_sha256"], "created": v["created"], "existed": v["existed"], "conflicts": v["conflicts"], "failed": v["failed"], "left": v["left"] });
        Ok((v, target.provider, detail))
    }
}

impl crate::console_idp_push::PushLedger for Accounts {
    /// 7.3: the signer's `console_log` through `POST /v1/admin/console-log {event, detail, proof, ts}`, the proof the
    /// console's Meet device key's `console_log` proof over `console_log_bytes(event, detail)` (the line checked as the
    /// signer checks it first); the relay forwards the connection's certificate.
    fn record(&self, event: &str, detail: &Value) -> Result<(), Refusal> {
        crate::meet_org_policy::check_console_log(&Value::from(event), detail).map_err(|w| refuse(400, w))?;
        let bytes = crate::meet_org_policy::console_log_bytes(event, detail).map_err(|w| refuse(400, w))?;
        let (proof, ts) = make_proof(self.device_key()?, "console_log", &bytes, self.now() as i64)?;
        self.relay_admin("POST", "/v1/admin/console-log", Some(json!({ "event": event, "detail": detail, "proof": proof, "ts": ts })))?;
        Ok(())
    }

    /// `GET /v1/admin/console-log?org=&event=idp_push_intent&open=1&provider=`: `{entries: [{event, detail, ...}]}`.
    fn open_intents(&self, org: &str, provider: &str) -> Result<Vec<Obj>, Refusal> {
        let path = format!("/v1/admin/console-log?org={}&event={}&open=1&provider={}", quote(org, ""), crate::meet_org_policy::PUSH_INTENT, quote(provider, ""));
        let answer = self.relay_admin("GET", &path, None)?;
        Ok(answer
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| e.get("event").and_then(Value::as_str) == Some(crate::meet_org_policy::PUSH_INTENT))
            .filter_map(|e| e.get("detail").and_then(Value::as_object).cloned())
            .filter(|d| d.get("org").and_then(Value::as_str) == Some(org) && d.get("provider").and_then(Value::as_str) == Some(provider))
            .collect())
    }

    fn audit(&self, by: &str, target: &str, result: &'static str, detail: Value) {
        self.host.audit(Entry { actor: by, action: "meet.account.push.create", target, result, ip: None, detail });
    }

    fn log(&self, event: &str, why: &str) {
        self.host.log(event, why);
    }

    fn now(&self) -> f64 {
        Accounts::now(self)
    }
}

// ── Public answers ──────────────────────────────────────────────────────────────────────────────────────────

fn public_reply(status: u16, content_type: &'static str, body: Vec<u8>, cache: &str, extra: Option<(&'static str, String)>) -> ConsoleReply {
    let mut headers: Vec<(&'static str, String)> = PUBLIC_HEADERS.iter().map(|(k, v)| (*k, (*v).to_owned())).collect();
    headers.push(("Cache-Control", cache.to_owned()));
    headers.extend(extra);
    ConsoleReply { status, content_type, body, headers, close: false }
}

/// json.dumps of the answer, `no-store`.
fn public_json(status: u16, v: &Value, extra: Option<(&'static str, String)>) -> ConsoleReply {
    public_reply(status, JSON_TYPE, dumps(v).into_bytes(), "no-store", extra)
}

fn closing(mut r: ConsoleReply) -> ConsoleReply {
    r.close = true;
    r
}

/// `{"error": ...}`; a 423 or 429 with Retry-After (and a 423's `retry_after`); a state failure as the Meet
/// console's own 500.
fn public_error(e: &Refusal) -> ConsoleReply {
    if e.state {
        return public_json(500, &json!({ "error": "Lucid Meet sign-in is not available right now." }), None);
    }
    let mut payload = json!({ "error": e.message });
    if e.use_sso {
        payload["use_sso"] = Value::Bool(true);
    }
    let mut extra = None;
    if e.status == 423 || e.status == 429 {
        let wait = e.retry_after.unwrap_or(ACCOUNT_WINDOW as i64);
        extra = Some(("Retry-After", wait.to_string()));
        if e.status == 423 {
            payload["retry_after"] = Value::from(wait);
        }
    }
    public_json(e.status, &payload, extra)
}

/// JSON of at most `ACCOUNT_BODY_MAX` bytes holding an object (the Meet console's `_body`).
fn body_of(r: &PublicRequest) -> Result<Obj, Refusal> {
    if !r.content_type.unwrap_or("").starts_with("application/json") {
        return Err(refuse(415, "Send JSON."));
    }
    let length: i64 = match r.content_length.map(str::trim).filter(|s| !s.is_empty()) {
        None => 0,
        Some(s) => s.parse().map_err(|_| refuse(400, "Bad Content-Length."))?,
    };
    if !(0..=ACCOUNT_BODY_MAX).contains(&length) {
        return Err(refuse(413, "Request too large."));
    }
    let raw = r.body.get(..length as usize).unwrap_or(r.body);
    let v: Value = if raw.is_empty() { Value::Object(Obj::new()) } else { serde_json::from_slice(raw).map_err(|_| refuse(400, "The body must be JSON."))? };
    v.as_object().cloned().ok_or_else(|| refuse(400, "The body must be a JSON object."))
}

// ── Moving from the Meet console (`lucid-relay console meet-accounts`) ───────────────────────────────────────

const CLI_USAGE: &str = "usage: lucid-relay console meet-accounts import --state-dir <console state dir> --old-state <state.json> --old-config <console.json> --relay-cert <pem> --relay-key <pem> --relay-ca <pem> [--asc-key <p8>] [--files-secret <file>] [--replace] | status --state-dir <dir>  (with the console stopped)";

/// Where sealed values go (the console's `Seal`; tests use a map).
pub trait SecretSink {
    fn put(&mut self, name: &str, value: &[u8]) -> Result<(), String>;
}

impl SecretSink for crate::console_seal::Seal {
    fn put(&mut self, name: &str, value: &[u8]) -> Result<(), String> {
        crate::console_seal::Seal::put(self, name, value)
    }
}

/// The files `import` reads.
pub struct ImportFiles {
    pub old_state: PathBuf,
    pub old_config: PathBuf,
    pub relay_cert: PathBuf,
    pub relay_key: PathBuf,
    pub relay_ca: PathBuf,
    pub asc_key: Option<PathBuf>,
    pub files_secret: Option<PathBuf>,
    pub replace: bool,
}

fn read_text(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
}

fn uuid_ok(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5 && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn port_of(v: Option<&Value>, default: u16, what: &str) -> Result<u16, String> {
    match v {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => n.as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).ok_or_else(|| format!("{what} must be 1 to 65535")),
        Some(Value::String(s)) => s.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("{what} must be 1 to 65535")),
        Some(_) => Err(format!("{what} must be 1 to 65535")),
    }
}

/// The Meet console's console.json as this service's settings (its defaults where a key is missing).
pub fn settings_of_old(cfg: &Obj, cert_pem: String, ca_pem: String) -> Result<AccountSettings, String> {
    let text = |k: &str, default: &str| -> String {
        match cfg.get(k) {
            None | Some(Value::Null) => default.to_owned(),
            Some(v) => str_or(Some(v)).trim().to_owned(),
        }
    };
    let proxy = text("account_proxy", "");
    let proxy = if proxy.is_empty() { proxy } else { proxy.parse::<IpAddr>().map_err(|_| "account_proxy must be an IP address (the download gate's)".to_owned())?.to_string() };
    let people = match cfg.get("auto_approve") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(|p| str_or(Some(p)).trim().to_lowercase()).collect(),
        Some(_) => return Err("auto_approve must list email addresses".into()),
    };
    let relay_name = text("relay_name", "");
    let console_email = if relay_name.is_empty() { String::new() } else { format!("console@{}", relay_name.to_lowercase()) };
    if people.len() > AUTO_APPROVE_MAX || people.iter().any(|p| !address_ok(p) || *p == console_email) {
        return Err(format!("auto_approve must list at most {AUTO_APPROVE_MAX} email addresses (not the console's own)"));
    }
    let testflight = match cfg.get("testflight") {
        None | Some(Value::Null) => None,
        Some(Value::Object(t)) if t.is_empty() => None,
        Some(Value::Object(t)) => {
            if let Some(k) = t.keys().find(|k| !["key_id", "issuer_id", "group_id", "key_file"].contains(&k.as_str())) {
                return Err(format!("unknown testflight settings: {k}"));
            }
            let f = |k: &str| str_or(t.get(k)).trim().to_owned();
            let ids = TestFlightIds { key_id: f("key_id"), issuer_id: f("issuer_id"), group_id: f("group_id") };
            if ids.key_id.len() != 10 || !ids.key_id.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
                return Err("testflight key_id must be the API key's 10 letters and digits".into());
            }
            if !uuid_ok(&ids.issuer_id) || !uuid_ok(&ids.group_id) {
                return Err("testflight issuer_id and group_id must be UUIDs".into());
            }
            Some(ids)
        }
        Some(_) => return Err("testflight must be an object with key_id, issuer_id and group_id".into()),
    };
    let files_base = text("files_base", "").trim_end_matches('/').to_owned();
    if !files_base.is_empty() && download_link(&files_base, "x").is_none() {
        return Err("files_base must be https://host or https://host:port".into());
    }
    let s = AccountSettings {
        account_base: check_account_base(&text("account_base", ""))?,
        account_proxy: proxy,
        relay_address: text("relay_address", ""),
        relay_port: port_of(cfg.get("relay_port"), 443, "relay_port")?,
        relay_name,
        relay_server: text("relay_server", ""),
        relay_cert_pem: cert_pem,
        relay_ca_pem: ca_pem,
        invite_server: text("invite_server", ""),
        invite_port: port_of(cfg.get("invite_port"), 443, "invite_port")?,
        invite_address: text("invite_address", ""),
        auto_approve: people,
        testflight,
        files_base,
        base_aliases: Vec::new(),
    };
    // Password sign-in and auto approval talk to the relay; invites also name it. No lab fallback: say what is missing.
    if s.enabled() || !s.auto_approve.is_empty() {
        let what = if s.enabled() { "Meet accounts (account_base)" } else { "auto approval (auto_approve)" };
        for (key, value, means) in [("relay_name", &s.relay_name, "the Meet relay's name"), ("relay_address", &s.relay_address, "the Meet relay's address")] {
            if value.is_empty() {
                return Err(format!("{what} cannot be turned on: console.json has no {key}. Set it to {means}."));
            }
        }
    }
    if s.enabled() && s.invite_server.is_empty() {
        return Err("Meet accounts (account_base) cannot be turned on: console.json has no invite_server. Set invite_server to the relay name the apps connect to.".into());
    }
    Ok(s)
}

/// The account keys of the Meet console's state.json.
pub fn state_of_old(old: &Obj) -> Result<Obj, String> {
    let mut d = Obj::new();
    for k in TABLES {
        match old.get(k) {
            None | Some(Value::Null) => {
                d.insert(k.into(), Value::Object(Obj::new()));
            }
            Some(Value::Object(o)) => {
                if let Some((name, _)) = o.iter().find(|(_, r)| !r.is_object()) {
                    return Err(format!("state.json {k} holds {name}, which is not an object"));
                }
                d.insert(k.into(), Value::Object(o.clone()));
            }
            Some(_) => return Err(format!("state.json {k} is not an object")),
        }
    }
    if let Some(name) = table(&d, "accounts").keys().find(|u| !username_ok(u)) {
        return Err(format!("state.json accounts holds {name}, which is not a username"));
    }
    d.insert("account_approval".into(), Value::from(approval_of(old)));
    Ok(d)
}

/// The import itself: everything read and checked first, then the secrets sealed, `meet-accounts.json` written and
/// the settings and the audit note put in `book` (the caller saves it). The summary names no secret.
pub fn import_into(state_dir: &Path, files: &ImportFiles, book: &mut crate::console_auth::Book, sink: &mut dyn SecretSink, t_ms: i64) -> Result<String, String> {
    let parse = |p: &Path| -> Result<Obj, String> { serde_json::from_str::<Value>(&read_text(p)?).ok().and_then(|v| v.as_object().cloned()).ok_or_else(|| format!("{} is not a JSON object", p.display())) };
    let cfg = parse(&files.old_config)?;
    let old = parse(&files.old_state)?;
    let cert_pem = read_text(&files.relay_cert)?;
    let key_pem = read_text(&files.relay_key)?;
    let ca_pem = read_text(&files.relay_ca)?;
    let cert = Cert::from_pem(&cert_pem).ok_or("the relay certificate (--relay-cert) does not read")?;
    let key = device_key_of(&key_pem).ok_or("the relay key (--relay-key) is not a P-256 private key")?;
    if key.spki() != cert.spki {
        return Err("the relay key does not belong to the relay certificate".into());
    }
    if Cert::from_pem(&ca_pem).is_none() {
        return Err("the Meet root (--relay-ca) does not read".into());
    }
    relay_tls(&cert_pem, &key_pem, &ca_pem).map_err(|e| format!("the relay certificate, key and root do not make a TLS client: {e}"))?;
    let mut settings = settings_of_old(&cfg, cert_pem, ca_pem)?;
    // A re-import keeps every sign-in host already accepted (the aliases, and the base it replaces): pages sent under
    // them keep posting. Without this a re-import after a rename would break those links. It keeps the name the
    // console dials its relay by too, unless the old config names one.
    if let Some(prev) = AccountSettings::from_value(&book.settings.meet_accounts) {
        if settings.relay_server.is_empty() {
            settings.relay_server = prev.relay_server;
        }
        for host in prev.base_aliases.into_iter().chain(std::iter::once(prev.account_base)) {
            if !host.is_empty() && host != settings.account_base && !settings.base_aliases.contains(&host) {
                settings.base_aliases.push(host);
            }
        }
    }
    let asc = match (&settings.testflight, &files.asc_key) {
        (Some(ids), Some(p)) => {
            let raw = std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            struct Never;
            impl AscTransport for Never {
                fn send(&self, _: &str, _: &str, _: &[(&str, String)], _: &[u8]) -> Result<(u16, Vec<u8>), String> {
                    Err("unused".into())
                }
            }
            TestFlight::new(ids.clone(), &raw, Box::new(Never)).key.ok_or("the App Store Connect key (--asc-key) is not a P-256 private key")?;
            Some(raw)
        }
        (Some(_), None) => return Err("console.json turns TestFlight on: give --asc-key <the .p8>".into()),
        (None, Some(_)) => return Err("--asc-key needs testflight in console.json".into()),
        (None, None) => None,
    };
    let files_secret = match &files.files_secret {
        Some(p) => {
            let text = read_text(p)?;
            let s = crate::meet_json::b64_strict(&text.trim().replace('-', "+").replace('_', "/")).filter(|s| s.len() >= 32).ok_or_else(|| format!("{} does not hold at least 32 bytes of base64", p.display()))?;
            Some(s)
        }
        None => None,
    };
    let state = state_of_old(&old)?;
    let path = state_dir.join(STATE_FILE);
    // Any file there (unreadable or not even a file) is someone's state: only --replace goes over it.
    match std::fs::symlink_metadata(&path) {
        Ok(_) if !files.replace => return Err(format!("{} already exists; add --replace to import over it", path.display())),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot check {}: {e}", path.display())),
    }
    sink.put(SECRET_DEVICE_KEY, key_pem.as_bytes())?;
    if let Some(raw) = &asc {
        sink.put(SECRET_ASC_KEY, raw)?;
    }
    if let Some(s) = &files_secret {
        sink.put(SECRET_FILES, s)?;
    }
    write_state(&path, &state)?;
    let counts = (table(&state, "accounts").len(), table(&state, "account_invites").len(), table(&state, "signin_seeds").len());
    let mode = approval_of(&state);
    book.settings.meet_accounts = settings.to_value();
    book.pending_audit.push(json!({ "ts": t_ms, "actor": "operator", "action": "meet.account.import", "target": "-", "detail": { "accounts": counts.0, "invites": counts.1, "seeds": counts.2, "approval": mode } }));
    let mut out = vec![format!("lucid-relay: imported {} accounts, {} invites and {} sign-in seeds; approval {mode}", counts.0, counts.1, counts.2)];
    out.extend(summary_lines(&settings, asc.is_some(), files_secret.is_some()));
    out.push("Start the console again (lucid-relay console serve); the import is audited at its start.".into());
    Ok(out.join("\n"))
}

fn summary_lines(s: &AccountSettings, asc: bool, files: bool) -> Vec<String> {
    vec![
        if s.enabled() { format!("password sign-in: on at {} (organization {}), proxy {}", s.account_base, s.org(), if s.account_proxy.is_empty() { "none" } else { s.account_proxy.as_str() }) } else { "password sign-in: off (no account_base)".into() },
        format!("relay: {} at {}:{}; invites name {}:{}{}", s.relay_server(), s.relay_address, s.relay_port, s.invite_server, s.invite_port, if s.invite_address.is_empty() { String::new() } else { format!(" via {}", s.invite_address) }),
        format!("auto approve: {}", if s.auto_approve.is_empty() { "nobody".into() } else { s.auto_approve.join(", ") }),
        format!("TestFlight: {}", if s.testflight.is_some() && asc { "on" } else { "off" }),
        format!(
            "download links: {}",
            if !files { "off (no link secret)".into() } else if s.files_base.is_empty() { "off (no files_base)".into() } else { format!("on ({})", s.files_base) }
        ),
    ]
}

/// `lucid-relay console meet-accounts import|status ...`.
pub fn cli(args: &[String]) -> Result<String, String> {
    let mut named: HashMap<&str, String> = HashMap::new();
    let mut replace = false;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        if a == "--replace" {
            replace = true;
            continue;
        }
        let known = ["state-dir", "old-state", "old-config", "relay-cert", "relay-key", "relay-ca", "asc-key", "files-secret"];
        match a.strip_prefix("--").and_then(|n| known.iter().copied().find(|k| n == *k || n.starts_with(&format!("{k}=")))) {
            Some(k) => {
                let v = match a.split_once('=') {
                    Some((_, v)) => v.to_owned(),
                    None => {
                        i += 1;
                        args.get(i - 1).cloned().ok_or(CLI_USAGE)?
                    }
                };
                named.insert(k, v);
            }
            None => rest.push(a),
        }
    }
    let dir = PathBuf::from(named.get("state-dir").ok_or(CLI_USAGE)?);
    let file = dir.join(crate::console::CONSOLE_FILE);
    match rest.as_slice() {
        ["import"] => {
            let need = |k: &str| named.get(k).map(PathBuf::from).ok_or_else(|| format!("import needs --{k}\n{CLI_USAGE}"));
            let files = ImportFiles {
                old_state: need("old-state")?,
                old_config: need("old-config")?,
                relay_cert: need("relay-cert")?,
                relay_key: need("relay-key")?,
                relay_ca: need("relay-ca")?,
                asc_key: named.get("asc-key").map(PathBuf::from),
                files_secret: named.get("files-secret").map(PathBuf::from),
                replace,
            };
            let _lock = crate::console_auth::lock_state(&dir)?;
            if !file.exists() {
                return Err(format!("{} has no console yet: start lucid-relay console serve there once first", dir.display()));
            }
            let t = crate::codec::now_ms();
            let mut book = crate::console_auth::Book::read(&file, t)?;
            let env = |k: &str| std::env::var(k).ok();
            let mut seal = crate::console_seal::Seal::open_as(&dir, &env, book.settings.high(), crate::console_seal::SealIdentity::Console)?;
            if let Some(why) = seal.refused() {
                return Err(format!("the sealed store cannot be used here: {why}; run lucid-relay console seal-setup --role console first"));
            }
            let done = import_into(&dir, &files, &mut book, &mut seal, t)?;
            book.save(&file)?;
            Ok(done)
        }
        ["status"] => status(&dir),
        _ => Err(CLI_USAGE.into()),
    }
}

/// What is imported, without opening the sealed store (names only).
fn status(dir: &Path) -> Result<String, String> {
    let book = crate::console_auth::Book::read(&dir.join(crate::console::CONSOLE_FILE), crate::codec::now_ms())?;
    let raw = &book.settings.meet_accounts;
    if raw.is_null() {
        return Ok("lucid-relay: no Meet accounts imported (lucid-relay console meet-accounts import)".into());
    }
    let s = AccountSettings::from_value(raw).ok_or("console.json settings.meetAccounts does not read")?;
    let d = Store { path: dir.join(STATE_FILE), mu: Mutex::new(()) }.load().map_err(|e| e.message)?;
    let sealed: Vec<String> = std::fs::read(dir.join(crate::console_seal::SECRETS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("secrets").and_then(Value::as_object).map(|o| o.keys().cloned().collect()))
        .unwrap_or_default();
    let has = |n: &str| sealed.iter().any(|x| x == n);
    let now = crate::meet_json::now();
    let locked = table(&d, "accounts").values().filter(|a| num(a.get("locked_until")) > now).count();
    let open = table(&d, "account_invites").values().filter(|i| num(i.get("expires")) > now).count();
    let mut out = vec![format!("lucid-relay: {} accounts ({locked} locked), {open} open invites, {} sign-in seeds; approval {}", table(&d, "accounts").len(), table(&d, "signin_seeds").len(), approval_of(&d))];
    out.extend(summary_lines(&s, has(SECRET_ASC_KEY), has(SECRET_FILES)));
    out.push(format!("device key sealed: {}", if has(SECRET_DEVICE_KEY) { "yes" } else { "no" }));
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::unb64u;
    use crate::fleet_x509::{meet_issue, meet_test_ca, verify_p256, MeetProfile, MeetSpec};
    use crate::meet_x509::der_to_pem;

    const DAY: f64 = 86400.0;
    /// A seed serial as the signer answers it: 160 bits, upper case, a leading zero.
    const SIGNER_SERIAL: &str = "0694A469AC01E80EF482B93C975DD7D4CBFB50B1";
    /// The same serial as the relay lists the waiting enrollment's id.
    const SEED_ID: &str = "694a469ac01e80ef482b93c975dd7d4cbfb50b1";

    // ── Fakes ───────────────────────────────────────────────────────────────────────────────────────────

    #[derive(Default)]
    struct Recorder {
        audits: Mutex<Vec<(String, String, String, String, Value)>>,
        mails: Mutex<Vec<(String, String, String)>>,
        logs: Mutex<Vec<(String, String)>>,
        mail_on: bool,
        /// IC-1: the SSO service URLs Settings, API names.
        sso_urls: Mutex<HashMap<(String, String), String>>,
    }

    impl Host for Recorder {
        fn audit(&self, e: Entry) {
            self.audits.lock().push((e.actor.to_owned(), e.action.to_owned(), e.target.to_owned(), e.result.to_owned(), e.detail));
        }
        fn mail_on(&self) -> bool {
            self.mail_on
        }
        fn send_mail(&self, _kind: &str, to: &str, subject: &str, body: &str) -> Result<(), String> {
            self.mails.lock().push((to.to_owned(), subject.to_owned(), body.to_owned()));
            Ok(())
        }
        fn log(&self, event: &str, why: &str) {
            self.logs.lock().push((event.to_owned(), why.to_owned()));
        }
        fn meet_root(&self) -> Option<(Vec<u8>, Option<String>)> {
            None
        }
        fn sso_url(&self, org: &str, provider: &str) -> Option<String> {
            self.sso_urls.lock().get(&(org.to_owned(), provider.to_owned())).cloned()
        }
    }

    /// The Meet relay's admin routes: a CA that signs seeds, waiting requests and devices to list, approvals noted.
    struct FakeRelay {
        ca_key: Key,
        ca_der: Vec<u8>,
        device_spki: Vec<u8>,
        pending: Mutex<Vec<Value>>,
        devices: Mutex<Vec<Value>>,
        approved: Mutex<Vec<Value>>,
        seed_serial: Mutex<&'static str>,
        /// One intervention while a particular relay request is outstanding.
        during: Mutex<Option<(&'static str, Box<dyn FnOnce() + Send>)>>,
        calls: Mutex<Vec<String>>,
        down: Mutex<bool>,
        /// A standby cluster node: every route but `GET /v1/relays` answers 503 naming this active node.
        standby: Mutex<Option<&'static str>>,
        /// What `GET /v1/relays` answers: (status, directory wire or null).
        relays: Mutex<(u16, Value)>,
        /// The signer policy `POST /v1/hello` carries (null: none).
        signer_policy: Mutex<Value>,
        /// IC-1 8.2: the account sets taken (and whether the signer cannot be reached).
        sets: Mutex<Vec<Value>>,
        sets_down: Mutex<bool>,
        /// IC-1 5.2, 5.6: the directory pages served, the merge requests taken, the results served.
        directory: Mutex<Vec<Value>>,
        requests: Mutex<Vec<Value>>,
        results: Mutex<Vec<Value>>,
        /// IC-1c 7.3: the signer's `console_log` lines (event, detail), whether the signer cannot be reached, and every
        /// request as sent (method, path, body).
        ledger: Mutex<Vec<(String, Value)>>,
        log_down: Mutex<bool>,
        sent: Mutex<Vec<String>>,
        /// What `GET /v1/crl` answers (DER lists back to back); None: 404.
        crl: Mutex<Option<Vec<u8>>>,
    }

    impl FakeRelay {
        fn new(ca_key: Key, ca_der: Vec<u8>, device_spki: Vec<u8>) -> FakeRelay {
            FakeRelay {
                ca_key,
                ca_der,
                device_spki,
                pending: Mutex::default(),
                devices: Mutex::default(),
                approved: Mutex::default(),
                seed_serial: Mutex::new(SIGNER_SERIAL),
                during: Mutex::default(),
                calls: Mutex::default(),
                down: Mutex::new(false),
                standby: Mutex::new(None),
                relays: Mutex::new((200, Value::Null)),
                signer_policy: Mutex::new(Value::Null),
                sets: Mutex::default(),
                sets_down: Mutex::new(false),
                directory: Mutex::default(),
                requests: Mutex::default(),
                results: Mutex::default(),
                ledger: Mutex::default(),
                log_down: Mutex::new(false),
                sent: Mutex::default(),
                crl: Mutex::default(),
            }
        }

        fn during(&self, path: &'static str, run: impl FnOnce() + Send + 'static) {
            *self.during.lock() = Some((path, Box::new(run)));
        }

        fn routes_called(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.lock())
        }
    }

    struct Shared(Arc<FakeRelay>);

    impl RelayTransport for Shared {
        fn get_bytes(&self, path: &str) -> Result<(u16, Vec<u8>), Refusal> {
            let f = &self.0;
            f.calls.lock().push(format!("GET {path}"));
            if *f.down.lock() {
                return Err(refuse(502, "The relay cannot be reached (ConnectionRefusedError)."));
            }
            Ok(match (path, f.crl.lock().clone()) {
                ("/v1/crl", Some(body)) => (200, body),
                _ => (404, Vec::new()),
            })
        }

        fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), Refusal> {
            let f = &self.0;
            f.calls.lock().push(format!("{method} {path}"));
            f.sent.lock().push(format!("{method} {path} {}", body.map(dumps).unwrap_or_default()));
            if *f.down.lock() {
                return Err(refuse(502, "The relay cannot be reached (ConnectionRefusedError)."));
            }
            let b = body.cloned().unwrap_or(Value::Null);
            let route = path.split('?').next().unwrap_or("");
            let hook = f.during.lock().take_if(|(at, _)| *at == route);
            if let Some((_, run)) = hook {
                run();
            }
            if route == "/v1/relays" {
                let (status, wire) = f.relays.lock().clone();
                return Ok((status, json!({ "ok": status == 200, "directory": wire })));
            }
            if let Some(active) = *f.standby.lock() {
                return Ok((503, json!({ "ok": false, "code": "standby", "error": crate::meet_cluster::STANDBY_WORDS, "active": active })));
            }
            if route != "/v1/hello" {
                let session = if method == "GET" { path.split("session=").nth(1).map(str::to_owned) } else { b.get("session").and_then(Value::as_str).map(str::to_owned) };
                assert_eq!(session.as_deref(), Some("s1"), "every admin call carries the session");
            }
            Ok(match route {
                "/v1/hello" => (200, json!({ "session": "s1", "admin": true, "signer_policy": f.signer_policy.lock().clone() })),
                "/v1/admin/invite" => {
                    let csr_pem = b["seed_csr_pem"].as_str().unwrap();
                    let csr_der = crate::der::pem_blocks(csr_pem, "CERTIFICATE REQUEST").remove(0);
                    let ts = b["ts"].as_i64().unwrap();
                    let proof = crate::meet_json::b64_strict(b["proof"].as_str().unwrap()).unwrap();
                    assert!(verify_p256(&f.device_spki, &proof_bytes("issue_seed", &csr_der, ts), &proof), "the proof is the device's");
                    let csr = crate::meet_x509::Csr::from_der(&csr_der).unwrap();
                    assert!(csr.signature_valid());
                    assert_eq!(csr.names.emails, vec![b["email"].as_str().unwrap().to_owned()]);
                    let now = crate::codec::now_ms();
                    let spec = MeetSpec { profile: &MeetProfile::SignerClient, serial: &[0x0a, 0x1b], not_before_ms: now - 60_000, not_after_ms: now + 30 * 86_400_000, spki: &csr.spki, ca_der: &f.ca_der };
                    let cert = meet_issue(&spec, &f.ca_key).unwrap();
                    (200, json!({ "cert_pem": der_to_pem(&cert), "serial": *f.seed_serial.lock() }))
                }
                "/v1/admin/pending" => (200, json!({ "items": f.pending.lock().clone() })),
                "/v1/admin/devices" => (200, json!({ "devices": f.devices.lock().clone() })),
                "/v1/admin/approve" => {
                    let subject = approve_subject(b["kind"].as_str().unwrap(), b["id"].as_str().unwrap(), b["csr_sha256"].as_str().unwrap(), "approve");
                    let proof = crate::meet_json::b64_strict(b["proof"].as_str().unwrap()).unwrap();
                    assert!(verify_p256(&f.device_spki, &proof_bytes("approve", &subject, b["ts"].as_i64().unwrap()), &proof));
                    f.approved.lock().push(b.clone());
                    (200, json!({ "state": "approved" }))
                }
                "/v1/version" => (200, json!({ "files": { "windows": { "name": "LucidMeetingHub-0.98.7.msi" }, "macos": { "name": "LucidMeetingHub-0.98.7.dmg" } } })),
                "/v1/admin/account-set" => {
                    if *f.sets_down.lock() {
                        return Ok((503, json!({ "error": "the signer cannot be reached" })));
                    }
                    let sig = crate::meet_json::b64_strict(b["sig"].as_str().unwrap()).unwrap();
                    assert!(verify_p256(&f.device_spki, &ic::account_set_bytes(&b["set"]).unwrap(), &sig), "the set is the console's");
                    f.sets.lock().push(b["set"].clone());
                    (200, json!({ "ok": true, "version": b["set"]["version"] }))
                }
                "/v1/admin/merge/directory" => {
                    let page: usize = path.split("page=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse().ok()).unwrap_or(0);
                    match f.directory.lock().get(page.wrapping_sub(1)) {
                        Some(wire) => (200, json!({ "page": wire })),
                        None => (404, json!({ "error": "no directory" })),
                    }
                }
                "/v1/admin/merge/request" => {
                    f.requests.lock().push(b.clone());
                    (200, json!({ "ok": true }))
                }
                "/v1/admin/merge/results" => (200, json!({ "results": f.results.lock().clone() })),
                // IC-1c 7.3: the signer's `console_log` as the relay forwards it (the connection's certificate)
                "/v1/admin/console-log" if method == "POST" => {
                    if *f.log_down.lock() {
                        return Ok((503, json!({ "error": "the signer cannot be reached" })));
                    }
                    use crate::meet_org_policy::PUSH_INTENT;
                    let (event, detail) = (b["event"].as_str().unwrap().to_owned(), b["detail"].clone());
                    crate::meet_org_policy::check_console_log(&b["event"], &detail).unwrap();
                    let bytes = crate::meet_org_policy::console_log_bytes(&event, &detail).unwrap();
                    let sig = crate::meet_json::b64_strict(b["proof"].as_str().unwrap()).unwrap();
                    assert!(verify_p256(&f.device_spki, &proof_bytes("console_log", &bytes, b["ts"].as_i64().unwrap()), &sig), "the line is the console's");
                    assert!(b.get("cert_pem").is_none(), "the relay sends the connection's certificate");
                    let mut ledger = f.ledger.lock();
                    if event != PUSH_INTENT {
                        let rid = &detail["request_id"];
                        let opened = ledger.iter().any(|(e, d)| e == PUSH_INTENT && d["request_id"] == *rid);
                        let closed = ledger.iter().any(|(e, d)| e != PUSH_INTENT && d["request_id"] == *rid);
                        if !opened || closed {
                            return Ok((409, json!({ "error": "that push has no open intent with these details; nothing was recorded" })));
                        }
                    }
                    ledger.push((event, detail));
                    (200, json!({ "ok": true, "ledger_seq": ledger.len(), "repeat": false }))
                }
                "/v1/admin/console-log" => {
                    let q = |k: &str| -> String { path.split('?').nth(1).unwrap_or("").split('&').find_map(|p| p.strip_prefix(format!("{k}=").as_str()).map(str::to_owned)).unwrap_or_default() };
                    use crate::meet_org_policy::PUSH_INTENT;
                    assert_eq!((q("event").as_str(), q("open").as_str()), (PUSH_INTENT, "1"));
                    let ledger = f.ledger.lock();
                    let closed = |rid: &Value| ledger.iter().any(|(e, d)| e != PUSH_INTENT && d["request_id"] == *rid);
                    let entries: Vec<Value> = ledger
                        .iter()
                        .enumerate()
                        .filter(|(_, (e, d))| e == PUSH_INTENT && d["org"] == q("org").as_str() && d["provider"] == q("provider").as_str() && !closed(&d["request_id"]))
                        .map(|(i, (e, d))| json!({ "event": e, "detail": d, "ledger_seq": i + 1, "ts": "2026-12-02T00:00:00Z" }))
                        .collect();
                    (200, json!({ "entries": entries }))
                }
                _ => (404, json!({ "error": "unknown" })),
            })
        }
    }

    struct World {
        a: Arc<Accounts>,
        host: Arc<Recorder>,
        relay: Arc<FakeRelay>,
        /// The other node of the relay's cluster.
        peer: Arc<FakeRelay>,
        /// The console's Meet device key (PKCS#8).
        device: Vec<u8>,
        clock: Arc<Mutex<f64>>,
        dir: PathBuf,
    }

    fn settings(ca_pem: &str) -> AccountSettings {
        AccountSettings {
            account_base: "https://lucidhubmeeting.emertins.com:8443".into(),
            account_proxy: "10.42.42.10".into(),
            relay_address: "10.42.42.10".into(),
            relay_port: 443,
            relay_name: "meet.emertins.com".into(),
            relay_server: String::new(),
            relay_cert_pem: String::new(),
            relay_ca_pem: ca_pem.into(),
            invite_server: "meet.emertins.com".into(),
            invite_port: 443,
            invite_address: "lucidhubmeeting.emertins.com".into(),
            auto_approve: vec!["enrique.mertins+appreview@gmail.com".into()],
            testflight: None,
            files_base: "https://lucidhubmeeting.emertins.com:8443".into(),
            base_aliases: Vec::new(),
        }
    }

    fn world_with(name: &str, mail_on: bool, enabled: bool) -> World {
        let dir = crate::fleet_ca::tests_dir(name);
        let ca_key = Key::generate(Curve::P256).unwrap();
        let now_ms = crate::codec::now_ms();
        let ca_der = meet_test_ca(&ca_key, "Lucid Meet CA", None, now_ms - 86_400_000, now_ms + 1825 * 86_400_000);
        let device = Key::generate(Curve::P256).unwrap();
        let peer = Arc::new(FakeRelay::new(Key::from_pkcs8(Curve::P256, ca_key.pkcs8()).unwrap(), ca_der.clone(), device.spki()));
        let relay = Arc::new(FakeRelay::new(ca_key, ca_der.clone(), device.spki()));
        let host = Arc::new(Recorder { mail_on, ..Recorder::default() });
        let clock = Arc::new(Mutex::new(crate::meet_json::now()));
        let mut s = settings(&der_to_pem(&ca_der));
        if !enabled {
            s.account_base.clear();
        }
        let device = device.pkcs8().to_vec();
        let a = accounts_on(&dir, s, &relay, &peer, &device, &host, &clock);
        World { a, host, relay, peer, device, clock, dir }
    }

    /// The service on `dir`, its relay `relay` and every other cluster node `peer` (as the console is after a start).
    fn accounts_on(dir: &Path, s: AccountSettings, relay: &Arc<FakeRelay>, peer: &Arc<FakeRelay>, device: &[u8], host: &Arc<Recorder>, clock: &Arc<Mutex<f64>>) -> Arc<Accounts> {
        accounts_gated(dir, s, relay, peer, device, host, clock, &TEST_GATES)
    }

    /// IC-1 11: the merge gates this test build holds verified.
    const TEST_GATES: [&str; 2] = ["G-IC-MERGE", "G-IC-MERGE-authentik"];

    #[allow(clippy::too_many_arguments)]
    fn accounts_gated(dir: &Path, s: AccountSettings, relay: &Arc<FakeRelay>, peer: &Arc<FakeRelay>, device: &[u8], host: &Arc<Recorder>, clock: &Arc<Mutex<f64>>, gates: &[&str]) -> Arc<Accounts> {
        accounts_with(dir, s, relay, peer, device, host, clock, gates, None)
    }

    /// `accounts_gated` with IC-1c's fake identity provider and a recorder of the push's waits.
    #[allow(clippy::too_many_arguments)]
    fn accounts_with(dir: &Path, s: AccountSettings, relay: &Arc<FakeRelay>, peer: &Arc<FakeRelay>, device: &[u8], host: &Arc<Recorder>, clock: &Arc<Mutex<f64>>, gates: &[&str], idp: Option<&PushFakes>) -> Arc<Accounts> {
        let peer = peer.clone();
        let open: NodeOpener = Box::new(move |r: &crate::meet_relays::Route| -> Box<dyn RelayTransport> {
            peer.calls.lock().push(format!("open {}:{} as {}", r.address, r.port, r.server));
            Box::new(Shared(peer.clone()))
        });
        let device_key = Some(Key::from_pkcs8(Curve::P256, device).unwrap());
        let idp_sleep = idp.map(|p| {
            let waits = p.waits.clone();
            let sleep: crate::console_idp_push::Sleep = Arc::new(move |d| waits.lock().push(d));
            sleep
        });
        let parts = Parts {
            settings: Some(s),
            relay: Some(Box::new(Shared(relay.clone()))),
            open: Some(open),
            device_key,
            testflight: None,
            files_secret: Some(vec![7u8; 32]),
            gates: Some(gates.iter().map(|g| (*g).to_owned()).collect()),
            idp: idp.map(|p| Box::new(IdpShared(p.idp.clone())) as Box<dyn crate::console_idp_push::IdpTransport>),
            idp_sleep,
        };
        let c2 = clock.clone();
        Arc::new(Accounts::new(dir, parts, host.clone(), Arc::new(move || *c2.lock()), None))
    }

    fn world(name: &str) -> World {
        world_with(name, true, true)
    }

    fn obj(v: Value) -> Obj {
        v.as_object().cloned().unwrap()
    }

    /// The token of the link an invite answer holds.
    fn token_of(answer: &Value) -> String {
        answer["link"].as_str().unwrap().split("#t=").nth(1).unwrap().to_owned()
    }

    fn invite(w: &World, name: &str, email: &str) -> Value {
        w.a.invite(&obj(json!({ "name": name, "email": email })), "admin@emertins.com").unwrap().0
    }

    fn join(w: &World, token: &str, username: &str, password: &str) -> Result<Value, Refusal> {
        w.a.join(&obj(json!({ "token": token, "username": username, "password": password })), "203.0.113.1")
    }

    fn signin(w: &World, who: &str, password: &str) -> Result<Value, Refusal> {
        signin_from(w, who, password, "203.0.113.2")
    }

    fn signin_from(w: &World, who: &str, password: &str, address: &str) -> Result<Value, Refusal> {
        w.a.signin(&obj(json!({ "username": who, "password": password, "platform": "computer", "label": "" })), address)
    }

    /// Inflate a stream of stored blocks (the only kind `deflate_stored` writes).
    fn inflate_stored(mut d: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let head = d[0];
            assert_eq!(head & 0b110, 0, "BTYPE 00");
            let len = u16::from_le_bytes([d[1], d[2]]);
            assert_eq!(!len, u16::from_le_bytes([d[3], d[4]]), "NLEN");
            out.extend_from_slice(&d[5..5 + len as usize]);
            d = &d[5 + len as usize..];
            if head & 1 == 1 {
                assert!(d.is_empty());
                return out;
            }
        }
    }

    // ── Rules ───────────────────────────────────────────────────────────────────────────────────────────

    #[test]
    fn username_and_password_rules() {
        assert_eq!(check_username(Some(&json!("  John.Lopez "))).unwrap(), "john.lopez");
        for bad in ["jo", "-john", "john lopez", "jöhn", &"a".repeat(33)] {
            assert_eq!(check_username(Some(&json!(bad))).unwrap_err().status, 400, "{bad}");
        }
        let ok = |p: &str| check_password(Some(&json!(p)), "john.lopez", "jlopez@example.com");
        assert!(ok("a long sentence I remember").is_ok());
        assert_eq!(ok("short").unwrap_err().message, "Choose a password of 12 to 256 characters.");
        assert_eq!(ok(&"x".repeat(257)).unwrap_err().status, 400);
        assert_eq!(ok("my John.Lopez secret").unwrap_err().message, "The password must not contain your username or your email address.");
        assert_eq!(ok("JLOPEZ forever and ever").unwrap_err().message, "The password must not contain your username or your email address.");
        assert_eq!(ok("Password1234").unwrap_err().message, "That password is too common. Choose another one.");
        assert_eq!(ok("zzzzzzzzzzzzzz").unwrap_err().message, "That password is too common. Choose another one.");
        assert_eq!(check_password(Some(&json!(5)), "u", "e@x.io").unwrap_err().status, 400);
        // NFKC: a fullwidth password is the same characters
        assert_eq!(ok("ｆｕｌｌｗｉｄｔｈ ｐａｓｓ").unwrap(), "fullwidth pass");
        assert!(email_ok("a.b+c@example.co") && !email_ok("a b@example.co") && !email_ok("a@b") && !email_ok("a@example.c0m"));
        assert!(address_ok("enrique.mertins+appreview@gmail.com") && !address_ok("a..b@x.io") && !address_ok("Name <a@x.io>"));
        assert_eq!(check_account_base("https://LucidHubMeeting.emertins.com:8443/").unwrap(), "https://lucidhubmeeting.emertins.com:8443");
        assert_eq!(check_account_base("https://x.example:443").unwrap(), "https://x.example");
        assert!(check_account_base("http://x.example").is_err() && check_account_base("https://x.example/meet").is_err());
        let taken = obj(json!({ "john.lopez": {} }));
        assert_eq!(username_suggestion("John.Lopez@example.com", &taken), "john.lopez2");
        assert_eq!(username_suggestion("a@example.com", &Obj::new()), "a00");
        assert_eq!(username_suggestion("jo hn@example.com", &Obj::new()), "jo.hn");
    }

    /// The stored format is Python's `hashlib.pbkdf2_hmac('sha256', ...)` with unpadded standard base64.
    #[test]
    fn hashes_match_python() {
        let salt: Vec<u8> = (0u8..16).collect();
        let mut want = [0u8; 32];
        pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(600_000).unwrap(), &salt, b"correct horse battery staple", &mut want);
        let expected = format!("pbkdf2-sha256$600000${}${}", b64_bare(&salt), b64_bare(&want));
        assert!(expected.starts_with("pbkdf2-sha256$600000$AAECAwQFBgcICQoLDA0ODw$"), "{expected}");
        assert!(!expected.contains('='));
        assert_eq!(hash_with("correct horse battery staple", &salt, NonZeroU32::new(600_000).unwrap()), expected);
        let pw = json!("correct horse battery staple");
        assert!(verify_password(Some(&pw), Some(&expected)));
        assert!(!verify_password(Some(&json!("correct horse battery stapler")), Some(&expected)));
        assert!(!verify_password(Some(&pw), None));
        assert!(!verify_password(Some(&pw), Some("pbkdf2-sha256$999$AAAA$AAAA")));
    }

    // ── LMJ1 ────────────────────────────────────────────────────────────────────────────────────────────

    #[test]
    fn stored_deflate_vector_and_round_trip() {
        assert_eq!(deflate_stored(br#"{"a":1}"#), vec![0x01, 0x07, 0x00, 0xf8, 0xff, 0x7b, 0x22, 0x61, 0x22, 0x3a, 0x31, 0x7d]);
        assert_eq!(deflate_stored(b""), vec![0x01, 0x00, 0x00, 0xff, 0xff]);
        let big: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
        let packed = deflate_stored(&big);
        assert_eq!(packed[0], 0x00, "the first of three blocks is not final");
        assert_eq!(inflate_stored(&packed), big);
        let code = encode_code(&json!({ "a": 1, "name": "Zoë" }));
        let raw = inflate_stored(&unb64u(code.strip_prefix("LMJ1:").unwrap()).unwrap());
        assert_eq!(raw, br#"{"a":1,"name":"Zo\u00eb"}"#, "compact and ensure_ascii, as json.dumps writes it");
        assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), json!({ "a": 1, "name": "Zoë" }));
    }

    // ── Invites, joins, resets ──────────────────────────────────────────────────────────────────────────

    #[test]
    fn invite_lifecycle_single_use_expiry_and_reset() {
        let w = world("acct-invite");
        let out = invite(&w, "John  Lopez", "John@Example.com");
        assert_eq!(out["email"], "john@example.com");
        assert_eq!(out["name"], "John Lopez");
        assert_eq!(out["mail"], "sent");
        assert_eq!(out["org"], "lucidhubmeeting.emertins.com:8443");
        assert_eq!(out["testflight"]["status"], "off");
        assert_eq!(out["links"].as_array().unwrap().len(), 2);
        let token = token_of(&out);
        assert!(out["link"].as_str().unwrap().starts_with("https://lucidhubmeeting.emertins.com:8443/meet/join#t="));
        let body = out["email_draft"]["body"].as_str().unwrap();
        assert!(body.starts_with("Hi John,\n\nYou are invited to Lucid Meet."));
        assert!(body.lines().all(|l| l.chars().count() <= 76 || l.starts_with("https://")), "{body}");
        assert!(body.contains("\nhttps://lucidhubmeeting.emertins.com:8443/meet/signin\n"));
        assert_eq!(w.host.mails.lock().len(), 1);
        // only the hash is kept, and nothing of the link is audited
        let raw = std::fs::read_to_string(w.dir.join(STATE_FILE)).unwrap();
        assert!(!raw.contains(&token) && raw.contains(&sha256_hex(token.as_bytes())));
        let info = w.a.join_info(&obj(json!({ "token": token })), "203.0.113.1").unwrap();
        assert_eq!(info["username_suggestion"], "john");
        assert_eq!(info["reset"], false);
        assert!(info.get("ok").is_none(), "the Meet console's shape");
        assert_eq!(join(&w, &token, "john", "john1234567890").unwrap_err().status, 400);
        let done = join(&w, &token, "john", "a long sentence I remember").unwrap();
        assert_eq!(done, json!({ "ok": true, "username": "john", "name": "John Lopez", "email": "john@example.com", "org": "lucidhubmeeting.emertins.com:8443" }));
        // single use
        let again = join(&w, &token, "john2", "a long sentence I remember").unwrap_err();
        assert_eq!((again.status, again.message.as_str()), (404, "This link has expired or was already used. Ask your administrator for a new one."));
        // one account per email
        let e = w.a.invite(&obj(json!({ "name": "John", "email": "john@example.com" })), "admin@emertins.com").unwrap_err();
        assert_eq!(e.message, "john@example.com has a Lucid Meet account already (john). Use Reset password under Accounts if they forgot it.");
        // a reset keeps the username; the old password works until the new one is set
        let (r, target, _) = w.a.reset(&obj(json!({ "username": "John" })), "admin@emertins.com").unwrap();
        assert_eq!(target, "john");
        assert!(squash(r["email_draft"]["body"].as_str().unwrap()).contains("Your username stays john. The link works once, until"));
        let rt = token_of(&r);
        let info = w.a.join_info(&obj(json!({ "token": rt })), "203.0.113.1").unwrap();
        assert_eq!((info["username_suggestion"].as_str(), info["reset"].as_bool()), (Some("john"), Some(true)));
        let done = join(&w, &rt, "ignored", "another long sentence here").unwrap();
        assert_eq!(done["username"], "john");
        assert!(signin_password_ok(&w, "another long sentence here"));
        // expiry: an invite 7 days old is gone
        let later = invite(&w, "Ana Ruiz", "ana@example.com");
        *w.clock.lock() += 7.0 * DAY + 1.0;
        assert_eq!(join(&w, &token_of(&later), "ana", "a long sentence I remember").unwrap_err().status, 404);
        assert!(w.a.view().unwrap()["invites"].as_array().unwrap().is_empty());
        // a newer invite voids the older one for the same email
        let first = invite(&w, "Ana Ruiz", "ana@example.com");
        let second = invite(&w, "Ana Ruiz", "ana@example.com");
        assert_eq!(join(&w, &token_of(&first), "ana", "a long sentence I remember").unwrap_err().status, 404);
        assert!(join(&w, &token_of(&second), "ana", "a long sentence I remember").is_ok());
        let audits = w.host.audits.lock();
        assert!(audits.iter().any(|(actor, action, target, ..)| actor == "john" && action == "meet.account.join" && target == "john@example.com"));
        assert!(audits.iter().all(|a| !a.4.to_string().contains(&token)));
    }

    /// textwrap.wrap at 76 as the Meet console wrote the reset email.
    #[test]
    fn reset_email_matches_the_meet_console() {
        let base = "https://lucidhubmeeting.emertins.com:8443";
        let text = account_reset_text("John Lopez", "john", "https://h/meet/join#t=X", 0.0, base, "lucidhubmeeting.emertins.com:8443");
        let want = "Hi John,\n\n\
Open this link to set a new password for Lucid Meet. Your username stays\n\
john. The link works once, until 1970-01-01:\n\n\
https://h/meet/join#t=X\n\n\
Your old password stops working once you set the new one. If you did not ask\n\
for this, reply to this email.\n\n\n\
Open Lucid Meet, choose Sign in, enter organization\n\
lucidhubmeeting.emertins.com:8443, your username and password.\n\n\
If your Lucid Meet has no Sign in button yet: sign in at the address below\n\
and paste the code it shows into Lucid Meet (Paste invite code on a phone,\n\
the invite code box on a computer).\n\n\
https://lucidhubmeeting.emertins.com:8443/meet/signin\n";
        assert_eq!(text, want);
    }

    fn signin_password_ok(w: &World, password: &str) -> bool {
        let stored = w.a.store.read(|d| Ok(table(d, "accounts")["john"]["pw"].as_str().unwrap().to_owned())).unwrap();
        verify_password(Some(&json!(password)), Some(&stored))
    }

    #[test]
    fn admin_writes_need_the_service_on() {
        let w = world_with("acct-off", false, false);
        assert_eq!(w.a.invite(&obj(json!({ "name": "A B", "email": "a@b.io" })), "x@y.io").unwrap_err(), refuse(409, ACCOUNT_OFF));
        // the public paths still answer the Meet console's closing 404, with its headers; nothing else is theirs
        for (method, target) in [("GET", "/meet/join"), ("GET", "/meet/static/account.js"), ("POST", "/meet/api/signin"), ("GET", "/meet/signin?x")] {
            let r = call(&w.a, method, target, None, b"{}").unwrap();
            assert_eq!((r.status, r.close, r.body.as_slice()), (404, true, br#"{"error": "Unknown path."}"#.as_slice()), "{method} {target}");
            assert!(r.headers.contains(&("Content-Security-Policy", CSP.into())));
        }
        assert!(call(&w.a, "GET", "/meet/other", None, b"").is_none());
        assert!(call(&w.a, "HEAD", "/meet/join", None, b"").is_none());
        let v = w.a.view().unwrap();
        assert_eq!((v["enabled"].as_bool(), v["base"].as_str(), v["org"].as_str()), (Some(false), Some(""), Some("")));
    }

    // ── Sign-in ─────────────────────────────────────────────────────────────────────────────────────────

    fn with_account(name: &str) -> World {
        let w = world(name);
        let out = invite(&w, "John Lopez", "john@example.com");
        join(&w, &token_of(&out), "john", "a long sentence I remember").unwrap();
        w
    }

    /// DOD-1 2: once the relay's hello carries a root-signed government signer policy, password sign-in, invites and
    /// seeds are refused with the signer's words; a policy signed by another key changes nothing.
    #[test]
    fn a_government_relay_refuses_passwords_invites_and_seeds() {
        let w = with_account("acct-government");
        let signed = |key: &Key, government: bool| {
            let mut p = obj(json!({ "v": 4, "government": government, "intermediate_serial": "1a" }));
            let body = crate::meet_org_policy::signer_policy_body(&p);
            p.insert("policy_sig".into(), json!(crate::meet_json::b64(&key.sign(body.as_bytes()).unwrap())));
            Value::Object(p)
        };
        let fresh = |w: &World| accounts_on(&w.dir, settings(&der_to_pem(&w.relay.ca_der)), &w.relay, &w.peer, &w.device, &w.host, &w.clock);
        // signed by another key: not government
        *w.relay.signer_policy.lock() = signed(&Key::generate(Curve::P256).unwrap(), true);
        let w = World { a: fresh(&w), ..w };
        assert!(signin(&w, "john", "a long sentence I remember").is_ok());
        assert!(!w.a.government());
        // government false: not government
        *w.relay.signer_policy.lock() = signed(&w.relay.ca_key, false);
        let w = World { a: fresh(&w), ..w };
        assert!(signin(&w, "john", "a long sentence I remember").is_ok());
        assert!(!w.a.government());
        // the root says government
        *w.relay.signer_policy.lock() = signed(&w.relay.ca_key, true);
        let w = World { a: fresh(&w), ..w };
        assert!(!w.a.government(), "nothing is known before a session");
        let _ = signin(&w, "john", "a long sentence I remember");
        assert!(w.a.government());
        let gov = refuse(403, GOVERNMENT_REFUSED);
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap_err(), gov);
        assert_eq!(w.a.invite(&obj(json!({ "name": "Ann Lee", "email": "ann@example.com" })), "admin@emertins.com").unwrap_err(), gov);
        assert_eq!(w.a.seed("Ann Lee", "ann@example.com", 7).err().unwrap(), gov);
    }

    #[test]
    fn lockout_after_five_wrong_and_unknown_users_look_the_same() {
        let w = with_account("acct-lock");
        let unknown = signin(&w, "nobody", "a long sentence I remember").unwrap_err();
        let wrong = signin(&w, "john", "not the password at all").unwrap_err();
        assert_eq!((unknown.status, unknown.message.as_str()), (401, SIGNIN_WRONG));
        assert_eq!(unknown, wrong);
        for _ in 0..4 {
            assert_eq!(signin(&w, "john@example.com", "still not the password").unwrap_err().status, 401);
        }
        // RC-3: locked for this source, answered as a wrong password (no 423, no Retry-After) and audited as locked
        let locked = signin(&w, "john", "a long sentence I remember").unwrap_err();
        assert_eq!(locked, unknown);
        assert!(!public_error(&locked).headers.iter().any(|(h, _)| *h == "Retry-After"));
        assert!(w.host.audits.lock().iter().any(|(_, action, target, result, d)| action == "meet.account.signin" && target == "john@example.com" && result == "refused" && d["error"] == "locked"));
        // another source still signs in; the source lock is not the account's
        assert!(signin_from(&w, "john", "a long sentence I remember", "198.51.100.30").is_ok());
        assert_eq!(w.a.view().unwrap()["accounts"][0]["locked"], false);
        // an admin unlocks it
        w.a.unlock(&obj(json!({ "username": "john" }))).unwrap();
        assert!(signin(&w, "john", "a long sentence I remember").is_ok());
        assert_eq!(w.a.unlock(&obj(json!({ "username": "zed" }))).unwrap_err(), refuse(404, "No such account."));
    }

    /// RC-3: six wrong passwords for an account and six for an unknown name answer alike; a lock and the count
    /// expire after `ACCOUNT_LOCK`; `ACCOUNT_FAILURES_MAX` from all sources lock the account everywhere.
    #[test]
    fn locked_and_unknown_accounts_answer_alike_and_failures_expire() {
        let w = with_account("acct-lock-alike");
        let known: Vec<Refusal> = (0..6).map(|_| signin(&w, "john", "not the password at all").unwrap_err()).collect();
        let unknown: Vec<Refusal> = (0..6).map(|_| signin_from(&w, "nobody", "not the password at all", "198.51.100.20").unwrap_err()).collect();
        assert_eq!(known, unknown);
        assert!(known.iter().all(|e| *e == refuse(401, SIGNIN_WRONG)));
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap_err(), refuse(401, SIGNIN_WRONG));
        // the lock and the count expire
        *w.clock.lock() += ACCOUNT_LOCK + 1.0;
        assert!(signin(&w, "john", "a long sentence I remember").is_ok());
        // four wrong, a pause longer than the window, four more: never locked
        for _ in 0..4 {
            signin(&w, "john", "not the password at all").unwrap_err();
        }
        *w.clock.lock() += ACCOUNT_LOCK + 1.0;
        for _ in 0..4 {
            signin(&w, "john", "not the password at all").unwrap_err();
        }
        assert!(signin(&w, "john", "a long sentence I remember").is_ok());
        // the per-account ceiling: wrong passwords from many sources lock every source
        *w.clock.lock() += ACCOUNT_LOCK + 1.0;
        for i in 0..ACCOUNT_FAILURES_MAX {
            signin_from(&w, "john", "not the password at all", &format!("192.0.2.{}", i / (ACCOUNT_FAILURES - 1))).unwrap_err();
        }
        assert_eq!(signin_from(&w, "john", "a long sentence I remember", "198.51.100.99").unwrap_err(), refuse(401, SIGNIN_WRONG));
        assert_eq!(w.a.view().unwrap()["accounts"][0]["locked"], true);
    }

    #[test]
    fn signin_makes_a_v3_invite_through_the_relay() {
        let w = with_account("acct-signin");
        let out = w.a.signin(&obj(json!({ "username": "JOHN", "password": "a long sentence I remember", "platform": "iPhone", "label": "  My   phone " })), "203.0.113.2").unwrap();
        assert_eq!(out["approval"], "queue");
        assert_eq!(out["name"], "John Lopez");
        let code = out["code"].as_str().unwrap();
        let doc: Value = serde_json::from_slice(&inflate_stored(&unb64u(code.strip_prefix("LMJ1:").unwrap()).unwrap())).unwrap();
        let keys: Vec<&str> = doc.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["kind", "v", "name", "email", "relay", "origin", "seed_cert", "seed_key", "ca", "issued", "expires"]);
        assert_eq!(doc["relay"], json!({ "server": "meet.emertins.com", "port": 443, "address": "lucidhubmeeting.emertins.com" }));
        assert_eq!(doc["origin"], "issuer");
        assert_eq!(doc["expires"], out["expires"]);
        assert!(doc["expires"].as_str().unwrap().ends_with("+00:00"));
        let cert = Cert::from_der(&crate::meet_json::b64_strict(doc["seed_cert"].as_str().unwrap()).unwrap()).unwrap();
        let key = Key::from_pkcs8(Curve::P256, &crate::meet_json::b64_strict(doc["seed_key"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(cert.spki, key.spki(), "the seed key is the certificate's");
        assert_eq!(crate::meet_json::b64_strict(doc["ca"].as_str().unwrap()).unwrap(), w.relay.ca_der);
        let seeds = w.a.store.read(|d| Ok(table(d, "signin_seeds").clone())).unwrap();
        assert_eq!(seeds[SEED_ID]["username"], "john");
        assert_eq!(seeds[SEED_ID]["platform"], "iphone");
        assert_eq!(seeds[SEED_ID]["label"], "My phone");
        // the relay down: a 502 with the Meet console's sentence, nothing kept
        *w.relay.down.lock() = true;
        let e = signin(&w, "john", "a long sentence I remember").unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (502, "Your password is right, but Lucid Meet cannot set up a device right now. Try again in a few minutes."));
        assert_eq!(w.a.signin(&obj(json!({ "username": "john", "password": "x", "platform": "blackberry" })), "203.0.113.2").unwrap_err().message, "Choose Computer, iPhone or Android.");
    }

    #[test]
    fn android_signin_is_recorded_as_android() {
        let w = with_account("acct-signin-android");
        let out = w.a.signin(&obj(json!({ "username": "john", "password": "a long sentence I remember", "platform": "Android", "label": "" })), "203.0.113.2").unwrap();
        assert!(out["code"].as_str().unwrap().starts_with("LMJ1:"));
        let seeds = w.a.store.read(|d| Ok(table(d, "signin_seeds").clone())).unwrap();
        let seed = seeds.values().next().unwrap();
        assert_eq!(seed["platform"], "android");
        assert_eq!(seed["label"], "Android", "the approval queue names the device by its platform word");
        let audits = w.host.audits.lock();
        let signin = audits.iter().find(|a| a.1 == "meet.account.signin").unwrap();
        assert_eq!(signin.4["platform"], "android");
        assert!(!format!("{:?}", *audits).to_lowercase().contains("iphone"));
    }

    #[test]
    fn settings_refuse_to_turn_on_without_relay_values() {
        let on = |extra: Value| {
            let mut cfg = obj(json!({ "account_base": "https://hub.example.com:8443", "relay_name": "meet.example.com", "relay_address": "192.0.2.10", "invite_server": "meet.example.com" }));
            for (k, v) in obj(extra) {
                if v.is_null() {
                    cfg.remove(&k);
                } else {
                    cfg.insert(k, v);
                }
            }
            settings_of_old(&cfg, String::new(), String::new())
        };
        let s = on(json!({})).unwrap();
        assert_eq!((s.account_proxy.as_str(), s.invite_address.as_str(), s.files_base.as_str()), ("", "", ""));
        assert_eq!(s.console_email(), "console@meet.example.com");
        assert_eq!(on(json!({ "relay_name": null })).unwrap_err(), "Meet accounts (account_base) cannot be turned on: console.json has no relay_name. Set it to the Meet relay's name.");
        assert_eq!(on(json!({ "relay_address": null })).unwrap_err(), "Meet accounts (account_base) cannot be turned on: console.json has no relay_address. Set it to the Meet relay's address.");
        assert_eq!(
            on(json!({ "invite_server": null })).unwrap_err(),
            "Meet accounts (account_base) cannot be turned on: console.json has no invite_server. Set invite_server to the relay name the apps connect to."
        );
        assert_eq!(
            on(json!({ "account_base": null, "relay_name": null, "auto_approve": ["ana@example.com"] })).unwrap_err(),
            "auto approval (auto_approve) cannot be turned on: console.json has no relay_name. Set it to the Meet relay's name."
        );
        assert!(on(json!({ "auto_approve": ["console@meet.example.com"] })).is_err(), "the console's own address, derived from relay_name");
        // nothing on: nothing required
        let off = settings_of_old(&Obj::new(), String::new(), String::new()).unwrap();
        assert!(!off.enabled() && off.relay_name.is_empty() && off.console_email().is_empty());
    }

    #[test]
    fn signin_invite_carries_the_relays_verified_directory() {
        let w = with_account("acct-directory");
        let code_doc = |w: &World| -> Value {
            let out = signin(w, "john", "a long sentence I remember").unwrap();
            let code = out["code"].as_str().unwrap();
            serde_json::from_slice(&inflate_stored(&unb64u(code.strip_prefix("LMJ1:").unwrap()).unwrap())).unwrap()
        };
        let t = crate::meet_json::now() as i64;
        let z = |s: i64| iso_utc(s).replace("+00:00", "Z");
        let directory = json!({
            "v": 1, "typ": "lucid-meet-relay-directory", "cluster": "emertins-meet", "version": 3,
            "issued": z(t - 60), "expires": z(t + 365 * 86_400),
            "nodes": [{"id": "lab", "server": "meet.emertins.com", "port": 443, "region": "home", "priority": 10}]
        });
        let sig = w.relay.ca_key.sign(&crate::meet_relays::signed_bytes(&directory).unwrap()).unwrap();
        let wire = json!({ "directory": directory, "sig": crate::meet_json::b64(&sig) });
        *w.relay.relays.lock() = (200, wire.clone());
        let doc = code_doc(&w);
        assert_eq!((doc["v"].clone(), doc["directory"].clone()), (json!(3), wire.clone()));
        // a directory that does not verify, a relay without the route: the invite goes out without one
        let mut forged = wire;
        forged["directory"]["version"] = json!(4);
        *w.relay.relays.lock() = (200, forged);
        assert!(code_doc(&w).get("directory").is_none());
        *w.relay.relays.lock() = (404, Value::Null);
        assert!(code_doc(&w).get("directory").is_none());
    }

    /// MR-1: the console's relay (lab) and the peer (azure) as one cluster; a standby node sends the console on.
    #[test]
    fn signin_follows_the_cluster_to_the_node_that_serves() {
        let w = with_account("acct-cluster");
        let t = crate::meet_json::now() as i64;
        let z = |s: i64| iso_utc(s).replace("+00:00", "Z");
        let directory = json!({
            "v": 1, "typ": "lucid-meet-relay-directory", "cluster": "emertins-meet", "version": 1,
            "issued": z(t - 60), "expires": z(t + 365 * 86_400),
            "nodes": [
                {"id": "lab", "server": "meet.emertins.com", "port": 443, "address": "lucidhubmeeting.emertins.com", "region": "home", "priority": 10},
                {"id": "azure", "server": "meet-azure.emertins.com", "port": 443, "region": "azure-eastus2", "priority": 20}
            ]
        });
        let sig = w.relay.ca_key.sign(&crate::meet_relays::signed_bytes(&directory).unwrap()).unwrap();
        let wire = json!({ "directory": directory, "sig": crate::meet_json::b64(&sig) });
        *w.relay.relays.lock() = (200, wire.clone());
        *w.peer.relays.lock() = (200, wire.clone());
        let ok = |w: &World| signin(w, "john", "a long sentence I remember").unwrap();

        // the lab is a standby: the console asks it for the directory and moves to azure by the directory's name
        w.relay.routes_called();
        *w.relay.standby.lock() = Some("azure");
        assert!(ok(&w)["code"].as_str().unwrap().starts_with("LMJ1:"));
        assert_eq!(w.relay.routes_called(), ["POST /v1/admin/invite", "GET /v1/relays"]);
        assert_eq!(w.peer.routes_called(), ["open meet-azure.emertins.com:443 as meet-azure.emertins.com", "POST /v1/hello", "POST /v1/admin/invite", "GET /v1/relays"]);
        // and stays there
        ok(&w);
        assert!(w.relay.routes_called().is_empty());
        assert_eq!(w.peer.routes_called(), ["POST /v1/admin/invite", "GET /v1/relays"]);

        // the lab takes over again: azure's standby answer sends the console back to its own relay address
        *w.relay.standby.lock() = None;
        *w.peer.standby.lock() = Some("lab");
        ok(&w);
        assert_eq!(w.peer.routes_called(), ["POST /v1/admin/invite", "GET /v1/relays"]);
        assert_eq!(w.relay.routes_called(), ["POST /v1/hello", "POST /v1/admin/invite", "GET /v1/relays"]);

        // a console started while the lab does not answer moves with the directory it held, without waiting on the
        // lab for it
        *w.peer.standby.lock() = None;
        *w.relay.down.lock() = true;
        let s = settings(&der_to_pem(&w.relay.ca_der));
        let w = World { a: accounts_on(&w.dir, s, &w.relay, &w.peer, &w.device, &w.host, &w.clock), ..w };
        ok(&w);
        assert_eq!(w.relay.routes_called(), ["POST /v1/hello"]);
        assert_eq!(w.peer.routes_called(), ["open meet-azure.emertins.com:443 as meet-azure.emertins.com", "POST /v1/hello", "POST /v1/admin/invite", "GET /v1/relays"]);

        // no node serves: the sentence people saw before
        *w.peer.standby.lock() = Some("lab");
        let e = signin(&w, "john", "a long sentence I remember").unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (502, "Your password is right, but Lucid Meet cannot set up a device right now. Try again in a few minutes."));
    }

    #[test]
    fn the_rate_limit_counts_per_address() {
        let w = with_account("acct-rate");
        for _ in 0..ACCOUNT_LIMIT {
            assert_eq!(signin(&w, "nobody", "whatever whatever").unwrap_err().status, 401);
        }
        let e = signin(&w, "nobody", "whatever whatever").unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (429, LIMIT_WORDS));
        assert!(e.retry_after.is_some_and(|s| (1..=601).contains(&s)));
        assert!(w.a.join_info(&obj(json!({ "token": "x" })), "198.51.100.9").unwrap_err().status == 404, "another address has its own count");
    }

    // ── Approvals ───────────────────────────────────────────────────────────────────────────────────────

    fn item(kind: &str, id: &str, principal: &str) -> Value {
        json!({ "kind": kind, "id": id, "principal": principal, "device_label": "Laptop", "csr_sha256": "AB".repeat(32) })
    }

    #[test]
    fn auto_approve_picks_people_and_signins_under_their_device_cap() {
        let w = with_account("acct-auto");
        signin(&w, "john", "a long sentence I remember").unwrap();
        // queue mode: only the auto_approve people
        *w.relay.pending.lock() = vec![
            item("enroll", "1", "Enrique.Mertins+AppReview@gmail.com"),
            item("seed", "2", "enrique.mertins+appreview@gmail.com"),
            item("enroll", SEED_ID, "john@example.com"),
            item("renew", "3", "someone@example.com"),
            json!({ "kind": "other", "id": "4", "principal": "enrique.mertins+appreview@gmail.com" }),
        ];
        assert_eq!(w.a.auto_approve_once().unwrap(), 1);
        assert_eq!(w.relay.approved.lock()[0]["id"], "1");
        assert_eq!(w.relay.approved.lock()[0]["csr_sha256"], "ab".repeat(32));
        assert_eq!(w.relay.approved.lock()[0]["reason"], "approved by the console: auto_approve");
        // auto mode: the sign-in seed too, while john has fewer than 5 devices
        w.a.set_approval(&obj(json!({ "mode": "AUTO" }))).unwrap();
        w.relay.approved.lock().clear();
        *w.relay.devices.lock() = (0..4).map(|i| json!({ "principal": "john@example.com", "device": i })).chain([json!({ "principal": "john@example.com", "revoked": true }), json!({ "principal": "console@meet.emertins.com" })]).collect();
        assert_eq!(w.a.auto_approve_once().unwrap(), 2);
        let approved = w.relay.approved.lock().clone();
        assert_eq!(approved[1]["id"], SEED_ID);
        assert_eq!(approved[1]["reason"], ACCOUNT_REASON);
        let audits = w.host.audits.lock().clone();
        assert!(audits.iter().any(|(actor, action, target, result, d)| actor == ACCOUNT_BY && action == "meet.account.auto-approve" && *target == format!("enroll:{SEED_ID}") && result == "ok" && d["username"] == "john"));
        assert!(audits.iter().any(|(actor, _, target, ..)| actor == AUTO_APPROVE_BY && target == "enroll:1"));
        // five devices: an admin decides
        w.relay.approved.lock().clear();
        w.relay.devices.lock().push(json!({ "email": "JOHN@example.com" }));
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        // sign-in seeds are kept 2 days
        *w.clock.lock() += 2.0 * DAY + 1.0;
        assert_eq!(w.a.signin_seeds().unwrap().1.len(), 0);
        assert_eq!(w.a.store.read(|d| Ok(table(d, "signin_seeds").len())).unwrap(), 0);
    }

    /// RC-1: a privileged person (in the held signer policy, or a relay admin by the pending row's flag) is never
    /// auto approved on a password, and the sign-in answer says so.
    #[test]
    fn auto_approval_leaves_privileged_people_to_an_admin() {
        let mut w = with_account("acct-auto-privileged");
        w.a.set_approval(&obj(json!({ "mode": "auto" }))).unwrap();
        let fresh = |w: &World| accounts_on(&w.dir, settings(&der_to_pem(&w.relay.ca_der)), &w.relay, &w.peer, &w.device, &w.host, &w.clock);
        for policy in [json!({ "v": 3, "admins": ["john@example.com"] }), json!({ "v": 3, "org_admins": { "acme": ["JOHN@example.com"] } }), json!({ "v": 3, "archive_reviewers": ["john@example.com"] })] {
            *w.relay.signer_policy.lock() = policy;
            w.a = fresh(&w);
            assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap()["approval"], "queue");
            *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
            assert_eq!(w.a.auto_approve_once().unwrap(), 0);
            assert!(w.relay.approved.lock().is_empty());
        }
        // a relay admin, by the relay's flag
        *w.relay.signer_policy.lock() = Value::Null;
        w.a = fresh(&w);
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap()["approval"], "auto");
        let mut flagged = item("enroll", SEED_ID, "john@example.com");
        flagged["admin"] = json!(true);
        *w.relay.pending.lock() = vec![flagged];
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert!(w.relay.approved.lock().is_empty());
        // the same request without the flag is approved
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        assert_eq!(w.a.auto_approve_once().unwrap(), 1);
    }

    /// RC-2: a removed account's sign-in seeds are dropped and never auto approved; neither is one whose account is
    /// locked or now has another email.
    #[test]
    fn auto_approval_skips_seeds_of_removed_locked_or_changed_accounts() {
        let w = with_account("acct-auto-removed");
        signin(&w, "john", "a long sentence I remember").unwrap();
        w.a.set_approval(&obj(json!({ "mode": "auto" }))).unwrap();
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        let set = |k: &str, v: Value| w.a.store.edit(|d| Ok(table_mut(d, "accounts").get_mut("john").and_then(Value::as_object_mut).unwrap().insert(k.into(), v.clone()))).unwrap();
        set("locked_until", json!(*w.clock.lock() + 60.0));
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        set("locked_until", json!(0));
        set("email", json!("someone.else@example.com"));
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        set("email", json!("john@example.com"));
        w.a.remove(&obj(json!({ "username": "john" }))).unwrap();
        assert_eq!(w.a.store.read(|d| Ok(table(d, "signin_seeds").len())).unwrap(), 0);
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert!(w.relay.approved.lock().is_empty());
    }

    #[test]
    fn reset_revokes_all_prior_signins_only_for_that_account_even_when_listed() {
        let mut w = with_account("acct-reset-pending");
        signin(&w, "john", "a long sentence I remember").unwrap();
        let now = *w.clock.lock();
        w.a.store.edit(|d| {
            table_mut(d, "accounts").insert("ana".into(), json!({"email": "ana@example.com"}));
            let seeds = table_mut(d, "signin_seeds");
            seeds.insert("a2".into(), json!({"username": "john", "email": "john@example.com", "ts": now}));
            seeds.insert("b1".into(), json!({"username": "ana", "email": "ana@example.com", "ts": now}));
            Ok(())
        }).unwrap();
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com"), item("enroll", "a2", "john@example.com"), item("enroll", "b1", "ana@example.com")];
        w.a.reset(&obj(json!({"username": "John"})), "admin@example.com").unwrap();
        // Reopen the store and enable both approval paths. Neither may use a grant from before reset.
        let mut s = settings(&der_to_pem(&w.relay.ca_der));
        s.auto_approve.push("john@example.com".into());
        w.a = accounts_on(&w.dir, s, &w.relay, &w.peer, &w.device, &w.host, &w.clock);
        w.a.set_approval(&obj(json!({"mode": "auto"}))).unwrap();
        assert_eq!(w.a.auto_approve_once().unwrap(), 1);
        assert_eq!(w.relay.approved.lock()[0]["id"], "b1");
    }

    #[test]
    fn reset_completion_unlocks_without_reviving_pending_signins_and_accepts_fresh_enrollment() {
        let w = with_account("acct-reset-complete");
        let (link, _, _) = w.a.reset(&obj(json!({"username": "john"})), "admin@example.com").unwrap();
        // A sign-in started after the request can still use the old password until the link is redeemed.
        signin(&w, "john", "a long sentence I remember").unwrap();
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        w.a.set_approval(&obj(json!({"mode": "auto"}))).unwrap();
        let until = *w.clock.lock() + ACCOUNT_LOCK;
        w.a.store.edit(|d| {
            table_mut(d, "accounts").get_mut("john").unwrap()["locked_until"] = json!(until);
            Ok(())
        }).unwrap();
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert!(w.a.signin_seeds().unwrap().1.contains_key(SEED_ID));
        join(&w, &token_of(&link), "john", "another long sentence here").unwrap();
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert!(w.relay.approved.lock().is_empty());
        *w.relay.seed_serial.lock() = "00F123";
        w.a.set_approval(&obj(json!({"mode": "queue"}))).unwrap();
        signin(&w, "john", "another long sentence here").unwrap();
        w.relay.pending.lock().push(item("enroll", "f123", "john@example.com"));
        w.a.set_approval(&obj(json!({"mode": "auto"}))).unwrap();
        assert_eq!(w.a.auto_approve_once().unwrap(), 1);
        assert_eq!(w.relay.approved.lock()[0]["id"], "f123");
    }

    #[test]
    fn reset_during_seed_issuance_or_approval_lookup_cannot_restore_a_stale_grant() {
        let w = with_account("acct-reset-inflight");
        let reset_during = |route| {
            let accounts = Arc::downgrade(&w.a);
            w.relay.during(route, move || {
                accounts.upgrade().unwrap().reset(&obj(json!({ "username": "john" })), "admin@example.com").unwrap();
            });
        };
        reset_during("/v1/admin/invite");
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap_err(), refuse(401, SIGNIN_WRONG));
        assert!(w.a.signin_seeds().unwrap().1.is_empty());
        signin(&w, "john", "a long sentence I remember").unwrap();
        w.a.set_approval(&obj(json!({"mode": "auto"}))).unwrap();
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        reset_during("/v1/admin/devices");
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert!(w.a.signin_seeds().unwrap().1.is_empty());
        assert!(w.relay.approved.lock().is_empty());
    }

    #[test]
    fn reset_expiry_during_signin_requires_a_fresh_attempt_even_if_pruned() {
        let w = with_account("acct-reset-expiry");
        let now = w.a.now().floor();
        *w.clock.lock() = now;
        let user = obj(json!({"username": "john"}));
        let (link, _, _) = w.a.reset(&user, "admin@example.com").unwrap();
        let expires = link["expires"].as_f64().unwrap();
        let clock = w.clock.clone();
        w.relay.during("/v1/admin/invite", move || *clock.lock() = expires);
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap_err(), refuse(401, SIGNIN_WRONG));
        assert!(w.a.signin_seeds().unwrap().1.is_empty());
        assert_eq!(w.a.join_info(&obj(json!({ "token": token_of(&link) })), "192.0.2.2").unwrap_err().status, 404);

        // No live link at either read, but a reset was issued in between. An unrelated invite pruned it.
        let accounts = Arc::downgrade(&w.a);
        let clock = w.clock.clone();
        w.relay.during("/v1/admin/invite", move || {
            let a = accounts.upgrade().unwrap();
            let (link, _, _) = a.reset(&user, "admin@example.com").unwrap();
            *clock.lock() = link["expires"].as_f64().unwrap();
            a.store.edit(|d| Ok(a.new_invite(d, "Ana", "ana@example.com", "admin@example.com", false))).unwrap();
        });
        assert_eq!(signin(&w, "john", "a long sentence I remember").unwrap_err(), refuse(401, SIGNIN_WRONG));
        assert!(w.a.signin_seeds().unwrap().1.is_empty());
        // Neither link changed the password. A new attempt works after expiry.
        signin(&w, "john", "a long sentence I remember").unwrap();
        assert!(w.a.signin_seeds().unwrap().1.contains_key(SEED_ID));
    }

    #[test]
    fn reset_waits_for_one_active_approval_then_revokes_the_grant() {
        use std::sync::mpsc::{sync_channel, RecvTimeoutError};
        let w = with_account("acct-reset-latency");
        signin(&w, "john", "a long sentence I remember").unwrap();
        w.a.set_approval(&obj(json!({"mode": "auto"}))).unwrap();
        *w.relay.pending.lock() = vec![item("enroll", SEED_ID, "john@example.com")];
        let timeout = Duration::from_secs(5);
        let (entered, active) = sync_channel(1);
        let (release, hold) = sync_channel(1);
        w.relay.during("/v1/admin/approve", move || {
            entered.send(()).unwrap();
            hold.recv_timeout(timeout).unwrap();
        });
        let (approved, outcome) = sync_channel(1);
        let a = w.a.clone();
        let pass = std::thread::spawn(move || approved.send(a.auto_approve_once()).unwrap());
        active.recv_timeout(timeout).unwrap();
        assert!(w.a.enrollment_mu.try_lock().is_none());
        let (starting, started) = sync_channel(1);
        let (reset, finished) = sync_channel(1);
        let a = w.a.clone();
        let writer = std::thread::spawn(move || {
            let start = Instant::now();
            starting.send(()).unwrap();
            a.reset(&obj(json!({"username": "john"})), "admin@example.com").unwrap();
            reset.send(start.elapsed()).unwrap();
        });
        started.recv_timeout(timeout).unwrap();
        assert_eq!(finished.recv_timeout(Duration::from_millis(20)), Err(RecvTimeoutError::Timeout));
        let released = Instant::now();
        release.send(()).unwrap();
        let latency = finished.recv_timeout(timeout).unwrap();
        eprintln!("reset behind approval: total_us={} after_release_us={}", latency.as_micros(), released.elapsed().as_micros());
        assert_eq!(outcome.recv_timeout(timeout).unwrap().unwrap(), 1);
        writer.join().unwrap();
        pass.join().unwrap();
        assert!(w.a.signin_seeds().unwrap().1.is_empty());
        assert_eq!(w.a.auto_approve_once().unwrap(), 0);
        assert_eq!(w.relay.approved.lock().len(), 1);
    }

    #[test]
    fn nothing_is_asked_of_the_relay_when_nothing_could_be_approved() {
        let w = with_account("acct-idle");
        let w2 = World { a: Arc::new(Accounts::new(&w.dir, Parts { settings: Some(AccountSettings { auto_approve: Vec::new(), ..settings("") }), ..Parts::default() }, w.host.clone(), Arc::new(crate::meet_json::now), None)), ..w };
        let calls = w2.relay.calls.lock().len();
        assert_eq!(w2.a.auto_approve_once().unwrap(), 0);
        assert_eq!(w2.relay.calls.lock().len(), calls);
    }

    // ── The public paths ────────────────────────────────────────────────────────────────────────────────

    fn req<'a>(method: &'a str, target: &'a str, origin: Option<&'a str>, body: &'a [u8], length: &'a str) -> PublicRequest<'a> {
        PublicRequest { method, target, peer: "10.42.42.10".parse().unwrap(), forwarded: Some("198.51.100.7"), origin, content_type: Some("application/json"), content_length: Some(length), body }
    }

    /// A request through the gate, its Content-Length the body's.
    fn call(a: &Arc<Accounts>, method: &str, target: &str, origin: Option<&str>, body: &[u8]) -> Option<ConsoleReply> {
        let length = body.len().to_string();
        a.public(&req(method, target, origin, body, &length))
    }

    fn answer(r: &ConsoleReply) -> Value {
        serde_json::from_slice(&r.body).unwrap()
    }

    /// TH-1 4 to 6: the console's own brand copy, set through the admin routes (validated, `by` from the console),
    /// served beside the account pages with their headers: `{"brand": null}` without one, never `by` or `updated`,
    /// the logo with its stored type and nosniff, long-cached only for the current `?v=`, 404 without one.
    #[test]
    fn console_accounts_brand_copy_serves_the_account_pages() {
        let w = world("acct-brand");
        let a = &w.a;
        let get = |target: &str| call(a, "GET", target, None, b"").unwrap();
        let spec = |m: &str, p: &str| ROUTES.iter().find(|r| r.method == m && r.path == p).unwrap();
        let admin = "admin@emertins.com";
        let none = get("/meet/api/brand");
        assert_eq!((none.status, answer(&none)), (200, json!({ "brand": null })));
        assert!(none.content_type.starts_with("application/json"));
        assert!(none.headers.contains(&("Cache-Control", "no-cache".into())) && none.headers.contains(&("Content-Security-Policy", CSP.into())));
        let no_logo = get("/meet/brand/logo");
        assert_eq!((no_logo.status, answer(&no_logo)["error"].as_str()), (404, Some("this organization has no logo")));
        // refused whole: an unknown key, a weak accent, no reason
        for body in [json!({ "name": "Contoso", "accent": "#0f6cbd", "reason": "r", "css": "x" }), json!({ "name": "Contoso", "accent": "#777777", "reason": "r" }), json!({ "name": "Contoso", "accent": "#0f6cbd" })] {
            assert_eq!(a.admin_route(spec("POST", "meet/accounts/brand"), &body, admin, 5).err().unwrap().code, "invalid", "{body}");
        }
        let set = json!({ "name": "Contoso", "accent": "#0f6cbd", "welcome": "Welcome.", "reason": "brand" });
        let done = a.admin_route(spec("POST", "meet/accounts/brand"), &set, admin, 5).unwrap();
        assert_eq!((done.out.body["brand"]["by"].as_str(), done.out.body["brand"]["updated"].as_i64()), (Some(admin), Some(5)));
        let png = crate::meet_brand::tests::png(64, 64);
        let logo = json!({ "type": "image/png", "data": crate::meet_json::b64(&png) });
        a.admin_route(spec("POST", "meet/accounts/brand/logo"), &logo, admin, 6).unwrap();
        let read = answer(&get("/meet/api/brand"));
        assert_eq!((read["brand"]["name"].as_str(), read["brand"]["onAccent"].as_str(), read["brand"]["support"].clone()), (Some("Contoso"), Some("#ffffff"), Value::Null));
        assert!(!read.to_string().contains(admin) && !read.to_string().contains("updated"));
        let path = read["brand"]["logo"].as_str().unwrap().to_owned();
        assert!(path.starts_with("/meet/brand/logo?v="), "{path}");
        let image = get(&path);
        assert_eq!((image.status, image.content_type, image.body.as_slice()), (200, "image/png", png.as_slice()));
        assert!(image.headers.contains(&("Cache-Control", "public, max-age=86400".into())) && image.headers.contains(&("X-Content-Type-Options", "nosniff".into())));
        assert!(get("/meet/brand/logo?v=000000000000").headers.contains(&("Cache-Control", "no-cache".into())));
        assert_eq!(get("/meet/api/brand?x=1").status, 404);
        let view = a.admin_route(spec("GET", "meet/accounts/brand"), &Value::Null, admin, 7).unwrap();
        assert_eq!(view.out.body["brand"]["logo"]["w"].as_u64(), Some(64));
        a.admin_route(spec("POST", "meet/accounts/brand/reset"), &json!({ "reason": "back" }), admin, 8).unwrap();
        assert_eq!(answer(&get("/meet/api/brand")), json!({ "brand": null }));
        assert_eq!(get("/meet/brand/logo").status, 404);
        // with password sign-in off the pages are not served, and neither is their brand
        let off = world_with("acct-brand-off", true, false);
        assert_eq!(call(&off.a, "GET", "/meet/api/brand", None, b"").unwrap().status, 404);
    }

    #[test]
    fn a_renamed_sign_in_host_still_accepts_the_old_origin() {
        let w = world("acct-alias");
        let old = "https://lucidhubmeeting.emertins.com:8443";
        let renamed = || AccountSettings { account_base: "https://meet.lucidmeetinghub.com:8443".into(), base_aliases: vec![old.into()], ..settings("") };
        let a = Arc::new(Accounts::new(&w.dir, Parts { settings: Some(renamed()), ..Parts::default() }, w.host.clone(), Arc::new(crate::meet_json::now), None));
        let origin_refusal = "Refused: this request did not come from the Lucid Meet sign-in page.";
        for origin in [old, "https://meet.lucidmeetinghub.com:8443"] {
            let r = call(&a, "POST", "/meet/api/join/info", Some(origin), br#"{"token": "x"}"#).unwrap();
            assert_ne!(answer(&r)["error"].as_str(), Some(origin_refusal), "{origin}");
        }
        let evil = call(&a, "POST", "/meet/api/join/info", Some("https://evil.example"), b"{}").unwrap();
        assert_eq!((evil.status, answer(&evil)["error"].as_str()), (403, Some(origin_refusal)));
        // the book keeps the aliases, and one written before the rename reads with none
        let mut v = renamed().to_value();
        assert_eq!(AccountSettings::from_value(&v).unwrap().base_aliases, vec![old.to_string()]);
        v.as_object_mut().unwrap().remove("baseAliases");
        assert!(AccountSettings::from_value(&v).unwrap().base_aliases.is_empty());
    }

    #[test]
    fn a_relay_server_changes_the_name_dialed_not_the_consoles_identity() {
        let s = settings("");
        assert_eq!((s.relay_server(), s.console_email().as_str()), ("meet.emertins.com", "console@meet.emertins.com"));
        let moved = AccountSettings { relay_server: "relay1.lucidmeetinghub.com".into(), ..settings("") };
        assert_eq!((moved.relay_server(), moved.console_email().as_str()), ("relay1.lucidmeetinghub.com", "console@meet.emertins.com"));
        assert!(summary_lines(&moved, false, false)[1].starts_with("relay: relay1.lucidmeetinghub.com at 10.42.42.10:443;"));
        // the book keeps it, and one written before it reads as dialing relay_name
        let mut v = moved.to_value();
        assert_eq!(AccountSettings::from_value(&v).unwrap(), moved);
        v.as_object_mut().unwrap().remove("relayServer");
        assert_eq!(AccountSettings::from_value(&v).unwrap().relay_server(), "meet.emertins.com");
    }

    #[test]
    fn public_paths_are_exact() {
        let w = world("acct-gate");
        let a = &w.a;
        let page = call(a, "GET", "/meet/join", None, b"").unwrap();
        assert_eq!((page.status, page.content_type, page.body.as_slice()), (200, "text/html; charset=utf-8", HTML));
        assert!(page.headers.contains(&("Content-Security-Policy", CSP.into())) && page.headers.contains(&("Cache-Control", "no-cache".into())));
        assert_eq!(call(a, "GET", "/meet/signin", None, b"").unwrap().body, HTML);
        assert_eq!(call(a, "GET", "/meet/static/account.css", None, b"").unwrap().content_type, "text/css; charset=utf-8");
        assert_eq!(call(a, "GET", "/meet/static/account.js", None, b"").unwrap().content_type, "text/javascript; charset=utf-8");
        for (method, target, status) in [("GET", "/meet/join?x=1", 404), ("GET", "/meet/api/signin", 404), ("POST", "/meet/join", 404), ("GET", "/meet/static/app.js", 404), ("HEAD", "/meet/join", 405), ("PUT", "/meet/api/join", 405), ("POST", "/meet/api/join?x", 404)] {
            let r = call(a, method, target, None, b"").unwrap();
            assert_eq!(r.status, status, "{method} {target}");
            assert!(r.close);
            assert_eq!(answer(&r)["error"], if status == 404 { "Unknown path." } else { "Method not allowed." });
        }
        assert!(call(a, "GET", "/console/", None, b"").is_none());
        assert!(call(a, "GET", "/meetx", None, b"").is_none());
        let refused = call(a, "POST", "/meet/api/signin", Some("https://evil.example"), b"{}").unwrap();
        assert_eq!((refused.status, answer(&refused)["error"].as_str()), (403, Some("Refused: this request did not come from the Lucid Meet sign-in page.")));
        let base = "https://lucidhubmeeting.emertins.com:8443";
        let mut r = req("POST", "/meet/api/join/info", Some(base), b"{}", "2");
        r.content_type = Some("text/plain");
        assert_eq!(a.public(&r).unwrap().status, 415);
        let big = vec![b' '; 5000];
        let too = a.public(&req("POST", "/meet/api/join/info", None, &big, "5000")).unwrap();
        assert_eq!((too.status, too.close, answer(&too)["error"].as_str()), (413, true, Some("Request too large.")));
        assert_eq!(answer(&a.public(&req("POST", "/meet/api/join/info", None, b"{}", "x")).unwrap())["error"], "Bad Content-Length.");
        assert_eq!(answer(&call(a, "POST", "/meet/api/join/info", None, b"[1]").unwrap())["error"], "The body must be a JSON object.");
        assert_eq!(answer(&call(a, "POST", "/meet/api/join/info", None, b"{").unwrap())["error"], "The body must be JSON.");
        let gone = call(a, "POST", "/meet/api/join/info", Some(base), br#"{"token": "x"}"#).unwrap();
        assert_eq!((gone.status, gone.close), (404, false));
        // json.dumps' separators, as the Meet console wrote its answers
        assert_eq!(gone.body, br#"{"error": "This link has expired or was already used. Ask your administrator for a new one."}"#);
        assert!(gone.headers.contains(&("Cache-Control", "no-store".into())));
    }

    #[test]
    fn the_proxy_names_the_client() {
        let w = world("acct-proxy");
        let proxy: IpAddr = "10.42.42.10".parse().unwrap();
        assert_eq!(w.a.account_source(proxy, Some("203.0.113.9, 198.51.100.7")), "198.51.100.7");
        assert_eq!(w.a.account_source(proxy, Some("not an address")), "10.42.42.10");
        assert_eq!(w.a.account_source(proxy, None), "10.42.42.10");
        assert_eq!(w.a.account_source("192.0.2.4".parse().unwrap(), Some("198.51.100.7")), "192.0.2.4", "only the proxy is believed");
        assert_eq!(w.a.account_source("::ffff:10.42.42.10".parse().unwrap(), Some("198.51.100.7")), "198.51.100.7");
        assert!(w.a.is_proxy(proxy) && w.a.is_proxy("::ffff:10.42.42.10".parse().unwrap()) && !w.a.is_proxy("10.42.42.11".parse().unwrap()));
        let off = world_with("acct-proxy-off", true, false);
        assert!(off.a.is_proxy(proxy), "the gate stays public-only while password sign-in is off");
        let none = Arc::new(Accounts::new(&off.dir, Parts::default(), off.host.clone(), Arc::new(crate::meet_json::now), None));
        assert!(!none.is_proxy(proxy), "nothing imported, no gate");
    }

    /// A connection from the gate (even one inside the console's networks) gets the public paths and nothing else.
    #[test]
    fn the_proxy_reaches_only_the_public_paths() {
        for (name, enabled) in [("acct-front", true), ("acct-front-off", false)] {
            let w = world_with(name, true, enabled);
            let front = |target: &str, public_only: bool| {
                let r = req("GET", target, None, b"", "0");
                w.a.front(&r, public_only)
            };
            for target in ["/console/", "/console/api/me", "/metrics", "/meet/other", "/"] {
                if target == "/meet/other" && enabled {
                    assert_eq!(front(target, true).unwrap().status, 404, "{target}");
                    continue;
                }
                let r = front(target, true).unwrap();
                assert_eq!((r.status, r.close), (403, true), "{target}");
                assert_eq!(answer(&r)["error"], crate::console::SOURCE_REFUSED);
                assert!(front(target, false).is_none_or(|r| r.status == 404), "another peer goes on to the console: {target}");
            }
            assert_eq!(front("/meet/join", true).unwrap().status, if enabled { 200 } else { 404 });
        }
    }

    #[test]
    fn mail_unset_leaves_the_text_to_send_by_hand() {
        let w = world_with("acct-nomail", false, true);
        let out = invite(&w, "Ana Ruiz", "ana@example.com");
        assert_eq!((out["mail"].as_str(), out["emailed"].as_bool()), (Some("unset"), Some(false)));
        assert_eq!(out["email_draft"]["subject"], ACCOUNT_INVITE_SUBJECT);
        assert!(w.host.mails.lock().is_empty());
    }

    // ── IC-1a: the identity cutover ─────────────────────────────────────────────────────────────────────

    const ISS: &str = "https://lab.authentik.example/application/o/lucid/";
    const CONSOLE_DEVICE: &str = "urn:lucid-meet:device:4b1e00000000c0de";
    const PASSWORD: &str = "a long sentence I remember";
    const SNAPSHOT: &str = "0123456789abcdef0123456789abcdef";

    /// A console on a Meet root that also issued its device certificate and the org's SSO service, the relay's signer
    /// policy naming org acme (acme.com), the console as its org admin and Authentik as its registered provider.
    struct Ic {
        w: World,
        sso: Key,
        sso_pem: String,
        /// The console certificate's SPKI SHA-256.
        spki: String,
    }

    fn signer_policy_v3(root: &Key) -> Value {
        let mut p = obj(json!({
            "v": 3, "intermediate_serial": "1a",
            "org_domains": { "acme": ["acme.com"] },
            "org_admins": { "acme": ["console@meet.emertins.com", "root@acme.com"] },
            "sso_services": [{ "serial": "5a01", "orgs": ["acme"], "domains": ["acme.com"] }],
            "identity_providers": [{ "org": "acme", "id": "authentik", "kind": "authentik", "iss": ISS, "sso_serial": "5a01", "allowed_domains": ["acme.com"] }],
        }));
        let body = crate::meet_org_policy::signer_policy_body(&p);
        p.insert("policy_sig".into(), json!(crate::meet_json::b64(&root.sign(body.as_bytes()).unwrap())));
        Value::Object(p)
    }

    fn ic_world(name: &str, gates: &[&str]) -> Ic {
        ic_world_with(name, gates, None)
    }

    fn ic_world_with(name: &str, gates: &[&str], idp: Option<&PushFakes>) -> Ic {
        use crate::meet_tls::testpki;
        let dir = crate::fleet_ca::tests_dir(name);
        let ca = testpki::Ca::new("Lucid Meet CA");
        let device = testpki::Key::new();
        let console_der = ca.leaf(&[0x0c, 0x01], "console", Some("console@meet.emertins.com"), &[CONSOLE_DEVICE], &device, true);
        let sso = testpki::Key::new();
        let sso_der = ca.leaf(&[0x5a, 0x01], "sso", None, &["urn:lucid-meet:sso", "urn:lucid-meet:org:acme"], &sso, true);
        let relay = Arc::new(FakeRelay::new(Key::from_pkcs8(Curve::P256, &ca.key.pkcs8).unwrap(), ca.der.clone(), device.spki.clone()));
        let peer = Arc::new(FakeRelay::new(Key::from_pkcs8(Curve::P256, &ca.key.pkcs8).unwrap(), ca.der.clone(), device.spki.clone()));
        *relay.signer_policy.lock() = signer_policy_v3(&relay.ca_key);
        let host = Arc::new(Recorder { mail_on: true, ..Recorder::default() });
        host.sso_urls.lock().insert(("acme".into(), "authentik".into()), "https://sso.acme.com/".into());
        let clock = Arc::new(Mutex::new(crate::meet_json::now()));
        let mut s = settings(&der_to_pem(&ca.der));
        s.relay_cert_pem = der_to_pem(&console_der);
        let a = accounts_with(&dir, s, &relay, &peer, &device.pkcs8, &host, &clock, gates, idp);
        a.hello_now();
        let w = World { a, host, relay, peer, device: device.pkcs8.clone(), clock, dir };
        Ic { w, sso: Key::from_pkcs8(Curve::P256, &sso.pkcs8).unwrap(), sso_pem: der_to_pem(&sso_der), spki: sha256_hex(&device.spki) }
    }

    fn now_of(w: &World) -> i64 {
        *w.clock.lock() as i64
    }

    /// The org policy the console pinned (6.7), with a cutover naming Authentik and the console's key.
    fn pin(x: &Ic, start: i64, end: i64, spki: &str) {
        let policy = json!({ "v": 1, "org": "acme", "label": "Acme", "seq": 5, "identity_cutover": {
            "v": 1, "providers": ["authentik"], "start": start, "end": end,
            "password_console": { "principal": "console@meet.emertins.com", "device": CONSOLE_DEVICE, "spki_sha256": spki } } });
        x.w.a.store.edit(|d| {
            table_mut(d, "policy_pin").insert("acme".into(), json!({ "seq": 5, "hash": "h5", "policy": policy, "lowering": false }));
            Ok(())
        }).unwrap();
    }

    fn person(x: &Ic, name: &str, email: &str, username: &str) {
        let out = invite(&x.w, name, email);
        join(&x.w, &token_of(&out), username, PASSWORD).unwrap();
    }

    fn ticket(x: &Ic, principal: &str, sub: &str, issued: i64, life: i64) -> Value {
        let t = json!({ "v": 1, "req": "r1", "org": "acme", "provider": "authentik", "iss": ISS, "sub": sub, "principal": principal, "idp_email": principal, "nonce": "0123456789abcdef0123456789abcdef", "issued_at": issued, "expires_at": issued + life });
        let sig = x.sso.sign(&ic::merge_ticket_bytes(&t).unwrap()).unwrap();
        json!({ "ticket": t, "sig": crate::meet_json::b64(&sig), "chain": x.sso_pem })
    }

    fn proof(x: &Ic, username: &str, password: &str, ticket: Value, n: u32) -> Result<Value, Refusal> {
        x.w.a.merge_proof(&obj(json!({ "username": username, "password": password, "ticket": ticket })), &format!("203.0.113.{n}"))
    }

    /// IC-1 6.7: a console whose fleet holds no Meet CA (the org's signer holds the root) takes the root's list from
    /// the relay's `/v1/crl`: only a list the pinned root signed, the newest, asked at most every minute, kept while
    /// the relay cannot answer, never once past its next update.
    #[test]
    fn the_root_list_comes_from_the_relay_when_the_fleet_holds_none() {
        let x = ic_world("ic-relay-crl", &TEST_GATES);
        let a = &x.w.a;
        let step = |s: f64| *x.w.clock.lock() += s;
        assert!(a.root_crl().is_none(), "the relay serves no list");
        let t = x.w.clock.lock().floor() as i64 * 1000;
        // another CA with the same name: its list names the root as issuer but the root did not sign it
        let other = crate::meet_tls::testpki::Ca::new("Lucid Meet CA");
        let forged = crate::fleet_x509::sign_crl(&other.der, &Key::from_pkcs8(Curve::P256, &other.key.pkcs8).unwrap(), t, t + 2 * 86_400_000, &[9], &[]).unwrap();
        let older = crate::fleet_x509::sign_crl(&x.w.relay.ca_der, &x.w.relay.ca_key, t - 120_000, t + 86_400_000, &[1], &[]).unwrap();
        let newer = crate::fleet_x509::sign_crl(&x.w.relay.ca_der, &x.w.relay.ca_key, t - 60_000, t + 86_400_000, &[2], &[]).unwrap();
        *x.w.relay.crl.lock() = Some([forged.clone(), older, newer].concat());
        assert!(a.root_crl().is_none(), "asked again only after a minute");
        step(61.0);
        let got = a.root_crl().expect("the root's list from the relay");
        assert_eq!(got.this_update * 1000, t - 60_000, "the newest list the root signed");
        *x.w.relay.crl.lock() = Some(forged);
        step(61.0);
        assert_eq!(a.root_crl().map(|c| c.this_update * 1000), Some(t - 60_000), "a list the root did not sign never replaces it");
        *x.w.relay.down.lock() = true;
        step(61.0);
        assert!(a.root_crl().is_some(), "kept while the relay cannot answer");
        step(86_400.0);
        assert!(a.root_crl().is_none(), "never once past its next update");
    }

    /// IC-1 8.2: a new account of the org waits for the signer to take the org's account set; without the signer
    /// the join answers 503 and keeps the account and its link, and the same link finishes it.
    #[test]
    fn a_join_sends_the_account_set_before_the_account_is_ready() {
        let x = ic_world("ic-set", &TEST_GATES);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        let sets = x.w.relay.sets.lock().clone();
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0]["org"], "acme");
        assert_eq!(sets[0]["typ"], ic::ACCOUNT_SET_TYP);
        assert_eq!(sets[0]["principals"], json!(["alice@acme.com"]));
        let first = sets[0]["version"].as_u64().unwrap();
        // the signer cannot be reached: 503, the row kept, the link still works
        *x.w.relay.sets_down.lock() = true;
        let out = invite(&x.w, "Bob Ray", "bob@acme.com");
        let e = join(&x.w, &token_of(&out), "bob", PASSWORD).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (503, ic::SET_UNREACHABLE));
        assert!(x.w.a.store.read(|d| Ok(set_pending(d, "bob"))).unwrap());
        *x.w.relay.sets_down.lock() = false;
        assert_eq!(join(&x.w, &token_of(&out), "bob", PASSWORD).unwrap()["username"], "bob");
        assert!(!x.w.a.store.read(|d| Ok(set_pending(d, "bob"))).unwrap());
        assert_eq!(join(&x.w, &token_of(&out), "bob", PASSWORD).unwrap_err().status, 404, "used up once the set was taken");
        let sets = x.w.relay.sets.lock().clone();
        assert_eq!(sets.last().unwrap()["principals"], json!(["alice@acme.com", "bob@acme.com"]));
        assert!(sets.last().unwrap()["version"].as_u64().unwrap() > first);
        // an address outside every org sends no set
        let before = x.w.relay.sets.lock().len();
        person(&x, "Rev Iewer", "reviewer@example.net", "reviewer");
        assert_eq!(x.w.relay.sets.lock().len(), before);
        // the pass sends the full set of each administered org once per start (an empty org would send an empty set)
        let fresh = accounts_gated(&x.w.dir, x.w.a.settings.clone().unwrap(), &x.w.relay, &x.w.peer, &x.w.device, &x.w.host, &x.w.clock, &TEST_GATES);
        fresh.cutover_pass();
        fresh.cutover_pass();
        let sets = x.w.relay.sets.lock().clone();
        assert_eq!(sets.len(), before + 1, "once per start");
        assert_eq!(sets.last().unwrap()["principals"], json!(["alice@acme.com", "bob@acme.com"]));
    }

    /// IC-1 4.3: the password proof, every refusal in the contract's order with its words.
    #[test]
    fn the_merge_proof_checks_ticket_key_password_person_and_cutover() {
        let x = ic_world("ic-proof", &TEST_GATES);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        let now = now_of(&x.w);
        // no cutover yet: the password is checked, then 403
        let e = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 1).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, "acme is not moving to Authentik sign-in right now."), "no policy pinned: the org's id names it");
        // the pinned policy answers between the relay's answers (it holds none here)
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        let ok = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 3).unwrap();
        let p = &ok["password_proof"];
        let bytes = ic::password_proof_bytes(&p["proof"]).unwrap();
        let sig = crate::meet_json::b64_strict(p["sig"].as_str().unwrap()).unwrap();
        assert!(verify_p256(&x.w.relay.device_spki, &bytes, &sig), "signed with the console's Meet device key");
        assert_eq!(p["proof"]["console_device"], CONSOLE_DEVICE);
        assert_eq!(p["proof"]["console_spki_sha256"], json!(x.spki));
        assert_eq!(p["proof"]["principal"], "alice@acme.com");
        assert_eq!(p["proof"]["expires_at"].as_i64().unwrap() - p["proof"]["issued_at"].as_i64().unwrap(), 120);
        let t = ticket(&x, "alice@acme.com", "s-alice", now, 300);
        assert_eq!(p["proof"]["ticket_sha256"], json!(sha256_hex(&ic::merge_ticket_bytes(&t["ticket"]).unwrap())));
        assert!(x.w.a.store.read(|d| Ok(table(d, "accounts")["alice"]["merging"]["provider"] == "authentik")).unwrap());
        // a ticket that is not valid any more: 400 before the password is looked at
        for bad in [ticket(&x, "alice@acme.com", "s-alice", now, 301), ticket(&x, "alice@acme.com", "s-alice", now - 400, 300), json!({ "ticket": {}, "sig": "", "chain": "" })] {
            let e = proof(&x, "alice", "wrong wrong wrong", bad, 4).unwrap_err();
            assert_eq!((e.status, e.message.as_str()), (400, ic::TICKET_STALE));
        }
        // the wrong password: the sign-in's 401, counted toward the same lock (RC-3: per account and source, so the
        // proofs come from the sign-in's own source, 203.0.113.2)
        for _ in 0..4 {
            assert_eq!(proof(&x, "alice", "not the password at all", ticket(&x, "alice@acme.com", "s-alice", now, 300), 2).unwrap_err(), refuse(401, SIGNIN_WRONG));
        }
        assert_eq!(signin(&x.w, "alice", "not the password either").unwrap_err().status, 401);
        // RC-3: locked, the right password answers as a wrong one (no 423, no Retry-After) and is audited as locked
        let locked = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 2).unwrap_err();
        assert_eq!(locked, refuse(401, SIGNIN_WRONG));
        assert!(!public_error(&locked).headers.iter().any(|(h, _)| *h == "Retry-After"));
        assert!(x.w.host.audits.lock().iter().any(|a| a.1 == "meet.account.merge.proof" && a.3 == "refused" && a.4["error"] == "locked"));
        x.w.a.unlock(&obj(json!({ "username": "alice" }))).unwrap();
        // another person's IdP sign-in: only after a good password
        let e = proof(&x, "alice", PASSWORD, ticket(&x, "bob@acme.com", "s-bob", now, 300), 21).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, "This sign-in is for another person than this Lucid account. Sign in with your own Acme account."));
        // the console's key is not the one the org approved (a reinstalled console before the new policy)
        pin(&x, now - 86400, now + 29 * 86400, &"0".repeat(64));
        let e = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 22).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (503, "The account console's key is not the one Acme approved. Ask your administrator."));
        // after the end: 403 with use_sso
        pin(&x, now - 30 * 86400, now - 1, &x.spki);
        let e = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 23).unwrap_err();
        assert_eq!(e.status, 403);
        assert!(e.use_sso);
        assert_eq!(e.message, format!("Password sign-in ended on {}. Sign in with Acme.", day_words(now - 1)));
        assert_eq!(answer(&public_error(&e))["use_sso"], true);
        // nothing secret in the state file or the audit
        let state = std::fs::read_to_string(x.w.dir.join(STATE_FILE)).unwrap();
        let audits = format!("{:?}", *x.w.host.audits.lock());
        let logs = format!("{:?}", *x.w.host.logs.lock());
        for secret in [PASSWORD, p["sig"].as_str().unwrap()] {
            assert!(!state.contains(secret) && !audits.contains(secret) && !logs.contains(secret), "{secret}");
        }
        assert!(x.w.host.audits.lock().iter().any(|a| a.1 == "meet.account.merge.proof" && a.3 == "ok" && a.4["ticket_sha256"].is_string()));
    }

    #[test]
    fn the_merge_proof_stays_behind_its_release_gates() {
        let x = ic_world("ic-gate", &[]);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        let now = now_of(&x.w);
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        let e = proof(&x, "alice", PASSWORD, ticket(&x, "alice@acme.com", "s-alice", now, 300), 1).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, ic::FEATURE_DISABLED));
        let only_merge = ic_world("ic-gate-kind", &["G-IC-MERGE"]);
        person(&only_merge, "Alice Doe", "alice@acme.com", "alice");
        pin(&only_merge, now - 86400, now + 29 * 86400, &only_merge.spki);
        assert_eq!(proof(&only_merge, "alice", PASSWORD, ticket(&only_merge, "alice@acme.com", "s-alice", now, 300), 1).unwrap_err().message, ic::FEATURE_DISABLED);
    }

    /// IC-1 6.3 and 6.4: invites refused from the start, password sign-in and invite acceptance after the end, a
    /// merged person's sign-in at once; D8 deletes the unmerged hashes 30 days after the end.
    #[test]
    fn the_cutover_window_closes_passwords() {
        let x = ic_world("ic-window", &TEST_GATES);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        let later = invite(&x.w, "Dave Kim", "dave@acme.com");
        let now = now_of(&x.w);
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        let e = x.w.a.invite(&obj(json!({ "name": "Erin Fox", "email": "erin@acme.com" })), "admin@emertins.com").unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, "Acme is moving to Authentik sign-in. Add new people in Authentik; they join with Acme sign-in."));
        assert!(signin(&x.w, "alice", PASSWORD).is_ok(), "during the window passwords still work");
        // the end
        pin(&x, now - 30 * 86400, now - 60, &x.spki);
        let ended_words = format!("Password sign-in ended on {}. Sign in with Acme.", day_words(now - 60));
        let e = signin(&x.w, "alice", PASSWORD).unwrap_err();
        assert_eq!((e.status, e.message.as_str(), e.use_sso), (403, ended_words.as_str(), true));
        let e = signin(&x.w, "nobody", "anything at all here").unwrap_err();
        assert_eq!(e.message, ended_words, "an unknown username hears the console's org");
        let e = join(&x.w, &token_of(&later), "dave", PASSWORD).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, ended_words.as_str()));
        // D8: 30 days after the end the hashes go; a pending lowering keeps them
        *x.w.clock.lock() += 31.0 * DAY;
        x.w.a.store.edit(|d| {
            table_mut(d, "policy_pin")["acme"]["lowering"] = json!(true);
            Ok(())
        }).unwrap();
        x.w.a.cutover_pass();
        assert!(x.w.a.store.read(|d| Ok(table(d, "accounts")["alice"].get("pw").is_some())).unwrap());
        x.w.a.store.edit(|d| {
            table_mut(d, "policy_pin")["acme"]["lowering"] = json!(false);
            Ok(())
        }).unwrap();
        x.w.a.cutover_pass();
        let row = x.w.a.store.read(|d| Ok(table(d, "accounts")["alice"].clone())).unwrap();
        assert!(row.get("pw").is_none() && row["pw_deleted"].is_number());
        assert!(x.w.host.audits.lock().iter().any(|a| a.1 == "meet.account.hash.delete" && a.4["count"] == 1));
    }

    fn directory_wire(x: &Ic, users: Value) -> Value {
        let page = json!({ "v": 1, "org": "acme", "provider": "authentik", "snapshot": SNAPSHOT, "read_at": now_of(&x.w), "page": 1, "pages": 1, "verified_domains": ["acme.com"], "users": users });
        let sig = x.sso.sign(&crate::meet_org_policy::merge_directory_bytes(&page).unwrap()).unwrap();
        json!({ "page": page, "sig": crate::meet_json::b64(&sig), "cert_pem": x.sso_pem, "chain_pem": "" })
    }

    fn result_wire(x: &Ic, rows: Value) -> Value {
        let result = json!({ "org": "acme", "provider": "authentik", "request_sha256": "ab".repeat(32), "results": rows });
        let sig = x.sso.sign(&crate::meet_org_policy::merge_result_bytes(&result).unwrap()).unwrap();
        json!({ "result": result, "sig": crate::meet_json::b64(&sig), "cert_pem": x.sso_pem })
    }

    /// IC-1 5.3 to 5.6: the preview from a signed snapshot, the approval of the ready rows (the console's approval
    /// per row, administrators without one), explicit links always sent for a second administrator (and held), and the
    /// results that mark accounts merged and delete their hashes at once (D7).
    #[test]
    fn bulk_merge_previews_approves_links_and_takes_results() {
        let x = ic_world("ic-bulk", &TEST_GATES);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        person(&x, "Root Admin", "root@acme.com", "root");
        person(&x, "Carol Diaz", "carol@acme.com", "carol");
        let now = now_of(&x.w);
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        let user = |sub: &str, email: &str| json!({ "sub": sub, "email": email, "email_verified": true, "name": email.split('@').next().unwrap(), "active": true });
        *x.w.relay.directory.lock() = vec![directory_wire(&x, json!([user("s-alice", "alice@acme.com"), user("s-carol", "carol.diaz@acme.com"), user("s-frank", "frank@acme.com"), user("s-root", "root@acme.com")]))];
        let q = obj(json!({ "org": "acme", "provider": "authentik" }));
        let v = x.w.a.merge_preview(&q).unwrap();
        assert_eq!(v["head"], "1 ready, 1 need review, 1 administrators. Nothing changes until you approve.");
        assert_eq!(v["ready"][0]["email"], "alice@acme.com");
        assert_eq!(v["admins"][0]["email"], "root@acme.com");
        assert_eq!(v["review"][0]["words"], "No Authentik account has this email");
        // carol's IdP account carries another email than her Lucid address, so it has no Lucid account by email either
        let idp_only: Vec<&str> = v["idp_only"].as_array().unwrap().iter().filter_map(|r| r["idp_email"].as_str()).collect();
        assert_eq!(idp_only, ["carol.diaz@acme.com", "frank@acme.com"]);
        // a count that is not the reviewed one sends nothing
        let stale = obj(json!({ "org": "acme", "provider": "authentik", "snapshot": SNAPSHOT, "count": 2 }));
        assert_eq!(x.w.a.merge_approve(&stale).unwrap_err().message, ic::PREVIEW_CHANGED);
        assert!(x.w.relay.requests.lock().is_empty());
        let (out, target, detail) = x.w.a.merge_approve(&obj(json!({ "org": "acme", "provider": "authentik", "snapshot": SNAPSHOT, "count": 1 }))).unwrap();
        assert_eq!((out["rows"].as_u64(), out["admins"].as_u64(), target.as_str()), (Some(1), Some(1), "authentik"));
        assert_eq!(detail["requests"].as_array().unwrap().len(), 1);
        let req = x.w.relay.requests.lock()[0].clone();
        assert_eq!((req["org"].as_str(), req["snapshot"].as_str()), (Some("acme"), Some(SNAPSHOT)));
        let rows = req["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        let approval = &rows[0]["approval"];
        assert_eq!((rows[0]["principal"].as_str(), rows[0]["match"].as_str(), approval["id"].as_str()), (Some("alice@acme.com"), Some("email"), Some("alice@acme.com")));
        let subject = approve_subject("sso_bind", "alice@acme.com", &ic::pair_sha256(ISS, "s-alice"), "approve");
        let sig = crate::meet_json::b64_strict(approval["proof"].as_str().unwrap()).unwrap();
        assert!(verify_p256(&x.w.relay.device_spki, &proof_bytes("approve", &subject, approval["ts"].as_i64().unwrap()), &sig));
        assert!(rows[1].get("approval").is_none(), "an administrator waits for a second administrator");
        // an explicit link never carries the console's approval, in any profile: a second administrator approves it
        // and the signer still holds it 24 hours with the person's stop
        let link = |username: &str, sub: &str| obj(json!({ "org": "acme", "provider": "authentik", "snapshot": SNAPSHOT, "username": username, "sub": sub }));
        let (out, _, detail) = x.w.a.merge_link(&link("carol", "s-carol")).unwrap();
        assert_eq!((out["match"].as_str(), out["second_admin"].as_bool(), out["held"].as_bool()), (Some("explicit"), Some(true), Some(true)));
        assert_eq!(detail["second_admin"], true);
        let sent = x.w.relay.requests.lock()[1]["rows"][0].clone();
        assert_eq!(sent["match"], "explicit");
        assert!(sent.get("approval").is_none(), "the console never approves an explicit link on its own");
        // a same-email link of an ordinary person carries the console's approval; an administrator's does not
        let (out, _, _) = x.w.a.merge_link(&link("alice", "s-alice")).unwrap();
        assert_eq!((out["match"].as_str(), out["second_admin"].as_bool(), out["held"].as_bool()), (Some("email"), Some(false), Some(false)));
        assert!(x.w.relay.requests.lock()[2]["rows"][0]["approval"].is_object());
        let (out, _, _) = x.w.a.merge_link(&link("root", "s-root")).unwrap();
        assert_eq!((out["match"].as_str(), out["second_admin"].as_bool()), (Some("email"), Some(true)));
        assert!(x.w.relay.requests.lock()[3]["rows"][0].get("approval").is_none());
        // results: a bound row marks the account merged and deletes its hash at once; a forged result is not used
        let mut forged = result_wire(&x, json!([{ "principal": "carol@acme.com", "sub": "s-carol", "state": "bound" }]));
        forged["result"]["results"][0]["sub"] = json!("s-other");
        *x.w.relay.results.lock() = vec![result_wire(&x, json!([{ "principal": "alice@acme.com", "sub": "s-alice", "state": "bound" }, { "principal": "root@acme.com", "sub": "s-root", "state": "waiting" }])), forged];
        let r = x.w.a.merge_results("acme").unwrap();
        assert_eq!(r["merged"], json!(["alice@acme.com"]));
        let rows = x.w.a.store.read(|d| Ok(table(d, "accounts").clone())).unwrap();
        assert!(rows["alice"].get("pw").is_none() && rows["alice"]["merged"]["sub"] == "s-alice");
        assert!(rows["carol"].get("pw").is_some(), "the forged result changed nothing");
        let e = signin(&x.w, "alice", PASSWORD).unwrap_err();
        assert_eq!((e.status, e.message.as_str(), e.use_sso), (409, "This account is connected to Acme sign-in. Sign in with Acme.", true));
        // the preview now shows alice as connected
        let v = x.w.a.merge_preview(&q).unwrap();
        assert_eq!(v["connected"][0]["email"], "alice@acme.com");
        // the page's card
        let card = &x.w.a.view().unwrap()["cutovers"][0];
        assert_eq!(card["line"], format!("Connected: 1 of 3. 2 not connected. Password sign-in ends on {}.", day_words(now + 29 * 86400)));
        assert_eq!(card["key_ok"], true);
    }

    /// IC-1 7.1: the export is the org's accounts only, unmerged by default, as a file named by the contract.
    #[test]
    fn the_export_writes_only_names_emails_and_usernames() {
        let x = ic_world("ic-export", &TEST_GATES);
        person(&x, "Alice Doe", "alice@acme.com", "alice");
        person(&x, "=Eve Mallory", "eve@acme.com", "eve");
        person(&x, "Rev Iewer", "reviewer@example.net", "reviewer");
        x.w.a.store.edit(|d| {
            table_mut(d, "accounts")["alice"]["merged"] = json!({ "provider": "authentik", "sub": "s-alice", "at": 1 });
            Ok(())
        }).unwrap();
        let done = x.w.a.export(&obj(json!({ "format": "okta-csv", "org": "acme" }))).unwrap();
        let (bytes, ctype, disposition) = done.out.file.unwrap();
        assert_eq!(ctype, "text/csv; charset=utf-8");
        assert_eq!(disposition, format!("attachment; filename=\"lucid-accounts-acme-{}-okta-csv.csv\"", iso_date(now_of(&x.w))));
        assert_eq!(String::from_utf8(bytes).unwrap(), "login,firstName,lastName,email\r\neve@acme.com,'=Eve,Mallory,eve@acme.com\r\n");
        assert_eq!(done.detail, json!({ "org": "acme", "format": "okta-csv", "which": "unmerged", "rows": 1 }));
        let all = x.w.a.export(&obj(json!({ "format": "lucid-json", "which": "all", "org": "acme" }))).unwrap();
        let text = String::from_utf8(all.out.file.unwrap().0).unwrap();
        assert!(text.contains("\"merged\": true") && text.contains("eve@acme.com") && !text.contains("reviewer@example.net"));
        assert!(!text.contains("pbkdf2"));
        assert_eq!(x.w.a.export(&obj(json!({ "format": "xlsx", "org": "acme" }))).err().unwrap().message, ic::NO_SUCH_FORMAT);
        assert_eq!(x.w.a.export(&obj(json!({ "format": "okta-csv", "which": "some", "org": "acme" }))).err().unwrap().message, ic::NO_SUCH_WHICH);
    }

    /// IC-1 4.6: the connect page is the account page, its CSP reaching the SSO service of an open cutover; the info
    /// route names the providers, and the 6.4 words once the cutover ended.
    #[test]
    fn the_connect_page_reaches_the_sso_service() {
        let x = ic_world("ic-connect", &TEST_GATES);
        let a = &x.w.a;
        assert_eq!(answer(&call(a, "POST", CONNECT_INFO, None, b"{}").unwrap()), json!({ "ok": true, "open": false }));
        let page = call(a, "GET", CONNECT_PAGE, None, b"").unwrap();
        assert_eq!((page.status, page.body.as_slice()), (200, HTML));
        assert!(page.headers.contains(&("Content-Security-Policy", CSP.into())), "no open cutover: the page's own CSP");
        let now = now_of(&x.w);
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        let info = answer(&call(a, "POST", CONNECT_INFO, None, b"{}").unwrap());
        assert_eq!(info["open"], true);
        assert_eq!(info["providers"][0], json!({ "org": "acme", "label": "Acme", "provider": "authentik", "name": "Authentik", "sso": "https://sso.acme.com", "sso_url": "https://sso.acme.com", "end": now + 29 * 86400, "end_words": day_words(now + 29 * 86400) }));
        let page = call(a, "GET", CONNECT_PAGE, None, b"").unwrap();
        let csp = page.headers.iter().find(|h| h.0 == "Content-Security-Policy").unwrap().1.clone();
        assert!(csp.contains("connect-src 'self' https://sso.acme.com;") && csp.contains("form-action 'self'"), "{csp}");
        pin(&x, now - 30 * 86400, now - 60, &x.spki);
        let r = call(a, "POST", CONNECT_INFO, None, b"{}").unwrap();
        assert_eq!((r.status, answer(&r)["use_sso"].as_bool()), (403, Some(true)));
    }

    // ── IC-1c: the push to the identity provider ────────────────────────────────────────────────────────

    use crate::console_idp_push::{IdpAnswer, IdpTransport, NOT_RECORDED, OUTBOX_FILE, PACE, PLAN_GONE};
    use crate::meet_org_policy::{PUSH_CREATE, PUSH_FAILED, PUSH_INTENT};

    const PUSH_GATES: [&str; 3] = ["G-IC-MERGE", "G-IC-MERGE-authentik", "G-IC-PUSH-authentik"];
    const TOKEN: &str = "ak-push-0123456789abcdef-not-a-real-token";
    const ADMIN: &str = "admin@acme.com";
    const REFUSED_WORDS: &str = "Authentik refused the credential. Nothing more was created.";

    /// Authentik's `/api/v3/core/users/` as the lab answers it: users by email, creates by username.
    #[derive(Default)]
    struct FakeIdp {
        users: Mutex<Vec<Value>>,
        /// Every request: (method, path, Authorization).
        seen: Mutex<Vec<(String, String, String)>>,
        /// The username of every create asked.
        created: Mutex<Vec<String>>,
        /// What the next creates answer instead: (status, Retry-After).
        answers: Mutex<VecDeque<(u16, Option<u64>)>>,
        /// What every lookup answers instead.
        lookup_status: Mutex<Option<u16>>,
    }

    impl FakeIdp {
        fn add(&self, username: &str, email: &str) -> String {
            let mut users = self.users.lock();
            let pk = users.len() + 100;
            let uuid = format!("{pk:08x}-0000-4000-8000-{pk:012x}");
            users.push(json!({ "pk": pk, "uuid": uuid, "username": username, "name": username, "email": email, "is_active": true }));
            uuid
        }

        fn uuid_of(&self, email: &str) -> Option<String> {
            self.users.lock().iter().find(|u| u["email"] == email).and_then(|u| u["uuid"].as_str().map(str::to_owned))
        }

        fn remove(&self, username: &str) {
            self.users.lock().retain(|u| u["username"] != username);
        }

        fn creates(&self) -> Vec<String> {
            self.created.lock().clone()
        }
    }

    struct IdpShared(Arc<FakeIdp>);

    impl IdpTransport for IdpShared {
        fn send(&self, host: &str, port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Result<IdpAnswer, String> {
            assert_eq!((host, port), ("lab.authentik.example", 443), "only the registry issuer's host");
            let f = &self.0;
            let auth = headers.iter().find(|h| h.0 == "Authorization").map(|h| h.1.clone()).unwrap_or_default();
            f.seen.lock().push((method.to_owned(), path.to_owned(), auth));
            let answer = |status: u16, v: Value, retry_after: Option<u64>| -> Result<IdpAnswer, String> { Ok(IdpAnswer { status, body: dumps(&v).into_bytes(), retry_after: retry_after.map(|s| s.to_string()) }) };
            if method == "GET" {
                if let Some(status) = *f.lookup_status.lock() {
                    return answer(status, json!({ "detail": "Token invalid/expired" }), None);
                }
                let email = path.strip_prefix("/api/v3/core/users/?email=").unwrap().replace("%40", "@");
                let results: Vec<Value> = f.users.lock().iter().filter(|u| u["email"].as_str().is_some_and(|e| e.eq_ignore_ascii_case(&email))).cloned().collect();
                return answer(200, json!({ "pagination": { "count": results.len() }, "results": results }), None);
            }
            assert_eq!((method, path), ("POST", "/api/v3/core/users/"));
            let b: Value = serde_json::from_slice(body).unwrap();
            let fields: BTreeSet<&str> = b.as_object().unwrap().keys().map(String::as_str).collect();
            assert_eq!(fields, BTreeSet::from(["email", "is_active", "name", "username"]), "no password, nothing else");
            f.created.lock().push(b["username"].as_str().unwrap().to_owned());
            let scripted = f.answers.lock().pop_front();
            if let Some((status, retry)) = scripted {
                return answer(status, json!({ "detail": "scripted" }), retry);
            }
            if f.users.lock().iter().any(|u| u["username"] == b["username"]) {
                return answer(400, json!({ "username": ["A user with that username already exists."] }), None);
            }
            let uuid = f.add(b["username"].as_str().unwrap(), b["email"].as_str().unwrap());
            let user = f.users.lock().iter().find(|u| u["uuid"] == uuid.as_str()).cloned().unwrap();
            answer(201, user, None)
        }
    }

    /// The fake IdP and the waits the push asked for (the pace, `Retry-After`).
    struct PushFakes {
        idp: Arc<FakeIdp>,
        waits: Arc<Mutex<Vec<Duration>>>,
    }

    /// An org moving to Authentik with six accounts: alice (in Authentik), bob, carol, frank (not yet), dave (merged)
    /// and erin (two Authentik users carry her email).
    fn push_world(name: &str, gates: &[&str]) -> (Ic, PushFakes) {
        let fakes = PushFakes { idp: Arc::new(FakeIdp::default()), waits: Arc::default() };
        let x = ic_world_with(name, gates, Some(&fakes));
        for (who, email, username) in [("Alice Ames", "alice@acme.com", "alice"), ("Bob Brown", "bob@acme.com", "bob"), ("Carol Diaz", "carol@acme.com", "carol"), ("Dave Dunn", "dave@acme.com", "dave"), ("Erin Eng", "erin@acme.com", "erin"), ("Frank Fox", "frank@acme.com", "frank")] {
            person(&x, who, email, username);
        }
        x.w.a.store.edit(|d| {
            table_mut(d, "accounts")["dave"]["merged"] = json!({ "provider": "authentik", "sub": "s-dave", "at": 1 });
            Ok(())
        }).unwrap();
        let now = now_of(&x.w);
        pin(&x, now - 86400, now + 29 * 86400, &x.spki);
        fakes.idp.add("alice", "alice@acme.com");
        fakes.idp.add("erin", "erin@acme.com");
        fakes.idp.add("erin.eng", "erin@acme.com");
        *x.w.relay.directory.lock() = vec![push_page(&x, &["acme.com"])];
        (x, fakes)
    }

    /// Page 1 of a signed directory snapshot (5.2) with these verified domains and no users.
    fn push_page(x: &Ic, domains: &[&str]) -> Value {
        let page = json!({ "v": 1, "org": "acme", "provider": "authentik", "snapshot": SNAPSHOT, "read_at": now_of(&x.w), "page": 1, "pages": 1, "verified_domains": domains, "users": [] });
        let sig = x.sso.sign(&crate::meet_org_policy::merge_directory_bytes(&page).unwrap()).unwrap();
        json!({ "page": page, "sig": crate::meet_json::b64(&sig), "cert_pem": x.sso_pem, "chain_pem": "" })
    }

    fn plan_body(token: &str) -> Obj {
        obj(json!({ "org": "acme", "provider": "authentik", "token": token }))
    }

    fn push_plan(a: &Arc<Accounts>, token: &str) -> Result<Value, Refusal> {
        a.push_plan(&Value::Object(plan_body(token)), ADMIN).map(|r| r.0)
    }

    fn push_run(a: &Arc<Accounts>, plan: &Value) -> Result<Value, Refusal> {
        a.push_run(&obj(json!({ "org": "acme", "provider": "authentik", "plan_sha256": plan["plan_sha256"] })), ADMIN).map(|r| r.0)
    }

    /// The console started again on the same folder (a new process: no credential held).
    fn restarted(x: &Ic, f: &PushFakes) -> Arc<Accounts> {
        let a = accounts_with(&x.w.dir, x.w.a.settings.clone().unwrap(), &x.w.relay, &x.w.peer, &x.w.device, &x.w.host, &x.w.clock, &PUSH_GATES, Some(f));
        a.hello_now();
        a
    }

    fn ledger_of(x: &Ic) -> Vec<(String, Value)> {
        x.w.relay.ledger.lock().clone()
    }

    fn files_hold(dir: &Path, needle: &str) -> bool {
        std::fs::read_dir(dir).unwrap().flatten().any(|e| {
            let p = e.path();
            if p.is_dir() { files_hold(&p, needle) } else { std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes())) }
        })
    }

    /// IC-1 7.3 and 12 (IC-1c): the dry run writes nothing; the run creates exactly the plan's rows still absent, each
    /// with its intent ledgered before it and its create after it; the credential goes with the run and is in no file,
    /// audit, log or relay request.
    #[test]
    fn push_dry_run_writes_nothing_and_the_run_creates_exactly_the_planned_rows() {
        let (x, f) = push_world("ic-push", &PUSH_GATES);
        let spec = ROUTES.iter().find(|r| r.path == "meet/accounts/push/plan").unwrap();
        let done = x.w.a.admin_route(spec, &json!({ "org": "acme", "provider": "authentik", "token": format!("  {TOKEN}\n") }), ADMIN, 0).unwrap();
        let v = done.out.body.clone();
        assert_eq!(v["header"], "Push to Authentik: 1 already exist, 3 to create, 1 conflicts. Nothing is created until you run it.");
        let states: Vec<(&str, &str)> = v["plan"]["rows"].as_array().unwrap().iter().map(|r| (r["username"].as_str().unwrap(), r["state"].as_str().unwrap())).collect();
        assert_eq!(states, [("alice", "exists"), ("bob", "create"), ("carol", "create"), ("dave", "skip"), ("erin", "conflict"), ("frank", "create")]);
        assert_eq!(v["plan"]["rows"][0]["idp_id"], json!(f.idp.uuid_of("alice@acme.com").unwrap()));
        assert_eq!(v["plan_sha256"], json!(crate::console_idp_push::plan_sha256(&v["plan"]).unwrap()));
        assert_eq!(v["advice"], "Use a token that expires within an hour.");
        assert_eq!(done.detail["plan_sha256"], v["plan_sha256"]);
        // the dry run wrote nothing: no create at the IdP, no ledger line, no outbox; the credential is held in memory
        assert!(f.idp.creates().is_empty());
        assert!(ledger_of(&x).is_empty());
        assert!(!x.w.dir.join(OUTBOX_FILE).exists());
        assert!(!dumps(&done.detail).contains(TOKEN) && !dumps(&v).contains(TOKEN));
        assert!(x.w.a.push.holds());
        // another plan is refused and the held one stays
        let e = push_run(&x.w.a, &json!({ "plan_sha256": "0".repeat(64) })).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (409, PLAN_GONE));
        assert!(x.w.a.push.holds());
        // between the plan and the run frank appears in Authentik (the recheck), and Authentik asks once to wait
        f.idp.add("frank", "frank@acme.com");
        f.idp.answers.lock().push_back((429, Some(7)));
        let r = push_run(&x.w.a, &v).unwrap();
        assert_eq!(r["words"], "Created 2 accounts in Authentik. Now connect them (Connect to Authentik).");
        assert_eq!((r["created"].as_u64(), r["existed"].as_u64(), r["conflicts"].as_u64(), r["failed"].as_u64()), (Some(2), Some(1), Some(0), Some(0)));
        assert_eq!(f.idp.creates(), ["bob", "bob", "carol"], "bob asked again after the 429; frank exists now");
        assert_eq!(*f.waits.lock(), [Duration::from_secs(7), PACE, PACE]);
        // each create: its intent first, then its create, with one request id
        let ledger = ledger_of(&x);
        let events: Vec<(&str, &str)> = ledger.iter().map(|(e, d)| (e.as_str(), d["principal"].as_str().unwrap())).collect();
        assert_eq!(events, [(PUSH_INTENT, "bob@acme.com"), (PUSH_CREATE, "bob@acme.com"), (PUSH_INTENT, "carol@acme.com"), (PUSH_CREATE, "carol@acme.com")]);
        for pair in ledger.chunks(2) {
            assert_eq!(pair[0].1["request_id"], pair[1].1["request_id"]);
            assert_eq!(pair[0].1["plan_sha256"], v["plan_sha256"]);
            assert_eq!(pair[1].1["idp_id"], json!(f.idp.uuid_of(pair[1].1["principal"].as_str().unwrap()).unwrap()));
            assert!(pair[1].1.get("reconciled").is_none());
        }
        assert!(!x.w.dir.join(OUTBOX_FILE).exists(), "every outcome is in the ledger, so the outbox is empty");
        let audits = x.w.host.audits.lock().clone();
        let creates: Vec<&str> = audits.iter().filter(|a| a.1 == "meet.account.push.create" && a.3 == "ok" && a.0 == ADMIN).map(|a| a.2.as_str()).collect();
        assert_eq!(creates, ["bob@acme.com", "carol@acme.com"]);
        // the credential left with the run
        assert!(!x.w.a.push.holds());
        assert_eq!(push_run(&x.w.a, &v).unwrap_err().message, PLAN_GONE);
        // it went only to Authentik, in the Authorization header; no file, audit, log or relay request holds it
        assert!(f.idp.seen.lock().iter().all(|s| s.2 == format!("Bearer {TOKEN}")));
        assert!(!files_hold(&x.w.dir, TOKEN));
        assert!(!format!("{:?}{:?}", audits, x.w.host.logs.lock()).contains(TOKEN));
        assert!(!x.w.relay.sent.lock().iter().any(|s| s.contains(TOKEN)));
    }

    /// 9.5 fault injection (R1-M2): the console ends right after Authentik answered a create, before
    /// `idp_push_create`; after the restart the page lists the open intent, the next plan resolves it with
    /// `reconciled: true`, and the ledger holds one intent and one create for that request id. The same with the end
    /// before the create resolves it as `absent`.
    #[test]
    fn a_crash_after_the_idps_answer_is_resolved_by_the_next_plan() {
        let (x, f) = push_world("ic-push-crash", &PUSH_GATES);
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        *x.w.a.push.fault.lock() = Some("after_create");
        assert!(push_run(&x.w.a, &v).is_err());
        let bob = f.idp.uuid_of("bob@acme.com").expect("Authentik created bob");
        let ledger = ledger_of(&x);
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].0, PUSH_INTENT);
        let rid = ledger[0].1["request_id"].clone();
        // the outbox survived with the intent and nothing secret
        let raw = std::fs::read_to_string(x.w.dir.join(OUTBOX_FILE)).unwrap();
        let line: Value = serde_json::from_str(raw.trim()).unwrap();
        crate::meet_org_policy::check_push_outbox_line(&line).unwrap();
        assert_eq!((line["state"].as_str(), &line["request_id"]), (Some("intent"), &rid));
        assert!(!raw.contains(TOKEN));
        // the restart: no credential, the page lists the open intent
        let a2 = restarted(&x, &f);
        assert!(!a2.push.holds());
        let words = "An earlier push to Authentik did not finish recording: 1 account. Lucid checks it at the start of your next push.";
        let card = a2.view().unwrap()["cutovers"][0]["providers"][0].clone();
        assert_eq!((card["push_open"].as_u64(), card["push_words"].as_str()), (Some(1), Some(words)));
        let page = a2.push_view(&obj(json!({ "org": "acme", "provider": "authentik" }))).unwrap();
        assert_eq!((page["open"].as_u64(), page["open_words"].as_str()), (Some(1), Some(words)));
        // the next plan resolves it first, with its own credential
        let v2 = push_plan(&a2, TOKEN).unwrap();
        assert_eq!(v2["reconciled"], 1);
        let mine: Vec<(String, Value)> = ledger_of(&x).into_iter().filter(|(_, d)| d["request_id"] == rid).collect();
        assert_eq!(mine.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), [PUSH_INTENT, PUSH_CREATE]);
        assert_eq!(mine[1].1, json!({ "org": "acme", "provider": "authentik", "principal": "bob@acme.com", "idp_id": bob, "plan_sha256": v["plan_sha256"], "request_id": rid, "reconciled": true }));
        assert!(!x.w.dir.join(OUTBOX_FILE).exists());
        assert_eq!(v2["plan"]["rows"][1]["state"], "exists");
        assert!(a2.view().unwrap()["cutovers"][0]["providers"][0]["push_words"] == "");
        // the end before the create: nothing at Authentik, resolved as absent
        *a2.push.fault.lock() = Some("before_create");
        assert!(push_run(&a2, &v2).is_err());
        let (event, intent) = ledger_of(&x).last().cloned().unwrap();
        assert_eq!((event.as_str(), intent["principal"].as_str()), (PUSH_INTENT, Some("carol@acme.com")));
        assert!(f.idp.uuid_of("carol@acme.com").is_none());
        let a3 = restarted(&x, &f);
        assert_eq!(push_plan(&a3, TOKEN).unwrap()["reconciled"], 1);
        let mine: Vec<(String, Value)> = ledger_of(&x).into_iter().filter(|(_, d)| d["request_id"] == intent["request_id"]).collect();
        assert_eq!(mine.len(), 2);
        assert_eq!((mine[1].0.as_str(), &mine[1].1), (PUSH_FAILED, &json!({ "org": "acme", "provider": "authentik", "principal": "carol@acme.com", "plan_sha256": v2["plan_sha256"], "request_id": intent["request_id"], "status": "absent" })));
        assert!(!files_hold(&x.w.dir, TOKEN));
    }

    /// 7.3: a 401 or 403 stops the run with the words; the intent is closed as failed and nothing more is asked.
    #[test]
    fn a_refused_credential_stops_the_run_with_the_words() {
        let (x, f) = push_world("ic-push-401", &PUSH_GATES);
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        f.idp.answers.lock().push_back((401, None));
        let e = push_run(&x.w.a, &v).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, REFUSED_WORDS));
        assert_eq!(f.idp.creates(), ["bob"], "nothing more was asked of Authentik");
        let ledger = ledger_of(&x);
        assert_eq!(ledger.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), [PUSH_INTENT, PUSH_FAILED]);
        assert_eq!(ledger[1].1["status"], 401);
        assert!(!x.w.a.push.holds(), "the credential left with the run");
        assert!(!x.w.dir.join(OUTBOX_FILE).exists());
        // refused at the plan: the same words, nothing held
        *f.idp.lookup_status.lock() = Some(403);
        let e = push_plan(&x.w.a, TOKEN).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, REFUSED_WORDS));
        assert!(!x.w.a.push.holds());
    }

    /// 11 and 7.3: the push gates; an empty credential; a signer that cannot record stops the run before any create
    /// (the never-ledgered outbox line is dropped by the next plan); D15: the credential lasts 60 minutes.
    #[test]
    fn the_push_needs_its_gates_its_ledger_and_a_fresh_credential() {
        let (x, f) = push_world("ic-push-gate", &TEST_GATES);
        let e = push_plan(&x.w.a, TOKEN).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (403, "Creating accounts in an identity provider is not enabled in this Lucid release; nothing was signed"));
        assert!(f.idp.seen.lock().is_empty() && !x.w.a.push.holds());
        let card = x.w.a.view().unwrap()["cutovers"][0]["providers"][0].clone();
        assert_eq!(card["push"], false);

        let (x, f) = push_world("ic-push-ledger", &PUSH_GATES);
        assert_eq!(x.w.a.view().unwrap()["cutovers"][0]["providers"][0]["push"], true);
        assert_eq!(push_plan(&x.w.a, " \n ").unwrap_err().message, "Paste the Authentik credential for this push.");
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        *x.w.relay.log_down.lock() = true;
        let e = push_run(&x.w.a, &v).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (503, NOT_RECORDED));
        assert!(f.idp.creates().is_empty(), "nothing is created without its intent in the ledger");
        assert!(x.w.dir.join(OUTBOX_FILE).exists());
        *x.w.relay.log_down.lock() = false;
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        assert_eq!(v["reconciled"], 0);
        assert!(!x.w.dir.join(OUTBOX_FILE).exists(), "a line the ledger never took was never created");
        // D15: 60 minutes after the paste the credential is dropped and the plan with it
        *x.w.clock.lock() += 3600.0;
        assert_eq!(push_run(&x.w.a, &v).unwrap_err().message, PLAN_GONE);
        assert!(!x.w.a.push.holds());
        assert!(f.idp.creates().is_empty());
    }

    /// 7.3 and 5.2 (review finding 3): the plan uses only the provider's verified domains from the latest signed
    /// directory page; without a page that verifies nothing is planned and nothing is asked of the IdP.
    #[test]
    fn the_plan_uses_the_providers_verified_domains() {
        let (x, f) = push_world("ic-push-domains", &PUSH_GATES);
        let words = "Lucid has no verified domains from Authentik's latest directory read, so nothing was planned. Read the directory again, then plan the push.";
        x.w.relay.directory.lock().clear();
        let e = push_plan(&x.w.a, TOKEN).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (409, words));
        assert!(f.idp.seen.lock().is_empty(), "nothing was asked of Authentik");
        assert!(!x.w.a.push.holds());
        // a page whose signature does not verify counts as none
        let mut forged = push_page(&x, &["acme.com"]);
        forged["page"]["verified_domains"] = json!(["acme.com", "zz.example"]);
        *x.w.relay.directory.lock() = vec![forged];
        assert_eq!(push_plan(&x.w.a, TOKEN).unwrap_err().message, words);
        // Authentik verified another domain only: every acme.com account is skipped and none is looked up
        *x.w.relay.directory.lock() = vec![push_page(&x, &["acme.example"])];
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        assert!(v["plan"]["rows"].as_array().unwrap().iter().all(|r| r["state"] == "skip"));
        assert_eq!(v["header"], "Push to Authentik: 0 already exist, 0 to create, 0 conflicts. Nothing is created until you run it.");
        assert!(f.idp.seen.lock().is_empty());
    }

    /// Review finding 6: an open intent whose email now has two users at the IdP stays open (nothing is ledgered, the
    /// outbox keeps it) and its account is a conflict in the plan; once the duplicate is gone the next plan closes it
    /// as found with the one remaining id.
    #[test]
    fn an_ambiguous_open_intent_stays_open_as_a_conflict() {
        let (x, f) = push_world("ic-push-dup", &PUSH_GATES);
        let v = push_plan(&x.w.a, TOKEN).unwrap();
        *x.w.a.push.fault.lock() = Some("after_create");
        assert!(push_run(&x.w.a, &v).is_err());
        let bob = f.idp.uuid_of("bob@acme.com").expect("Authentik created bob");
        f.idp.add("bob.two", "BOB@acme.com");
        let a2 = restarted(&x, &f);
        let v2 = push_plan(&a2, TOKEN).unwrap();
        assert_eq!((v2["reconciled"].as_u64(), v2["still_open"].as_u64()), (Some(0), Some(1)));
        assert_eq!((v2["plan"]["rows"][1]["username"].as_str(), v2["plan"]["rows"][1]["state"].as_str()), (Some("bob"), Some("conflict")));
        assert_eq!(ledger_of(&x).len(), 1, "nothing was ledgered");
        assert_eq!(a2.push.outbox_open("acme", "authentik"), 1, "the outbox keeps the intent");
        f.idp.remove("bob.two");
        let v3 = push_plan(&a2, TOKEN).unwrap();
        assert_eq!(v3["reconciled"], 1);
        let ledger = ledger_of(&x);
        assert_eq!(ledger.len(), 2);
        assert_eq!((ledger[1].0.as_str(), &ledger[1].1["idp_id"], &ledger[1].1["reconciled"]), (PUSH_CREATE, &json!(bob), &json!(true)));
        assert_eq!(v3["plan"]["rows"][1]["state"], "exists");
        assert_eq!(a2.push.outbox_open("acme", "authentik"), 0);
    }

    // ── TestFlight ──────────────────────────────────────────────────────────────────────────────────────

    struct FakeAsc {
        seen: Arc<Mutex<Vec<(String, String, Vec<(String, String)>)>>>,
        first: u16,
    }

    impl AscTransport for FakeAsc {
        fn send(&self, method: &str, path: &str, headers: &[(&str, String)], _body: &[u8]) -> Result<(u16, Vec<u8>), String> {
            self.seen.lock().push((method.into(), path.into(), headers.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()));
            Ok(match (method, path.split('?').next().unwrap_or("")) {
                ("POST", "/v1/betaTesters") => (self.first, b"{}".to_vec()),
                ("GET", _) => (200, br#"{"data":[{"id":"T1"}]}"#.to_vec()),
                _ => (204, Vec::new()),
            })
        }
    }

    #[test]
    fn testflight_token_and_conflict() {
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new()).unwrap();
        let p8 = pem("PRIVATE KEY", doc.as_ref());
        let ids = TestFlightIds { key_id: "ABCDE12345".into(), issuer_id: "00000000-0000-0000-0000-000000000000".into(), group_id: "11111111-1111-1111-1111-111111111111".into() };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let tf = TestFlight::new(ids.clone(), p8.as_bytes(), Box::new(FakeAsc { seen: seen.clone(), first: 201 }));
        assert_eq!(tf.add("ana@example.com", "Ana", "Ruiz", 1_800_000_000).unwrap(), "added");
        let auth = seen.lock()[0].2.iter().find(|(k, _)| k == "Authorization").unwrap().1.clone();
        let jwt = auth.strip_prefix("Bearer ").unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(serde_json::from_slice::<Value>(&unb64u(parts[0]).unwrap()).unwrap(), json!({ "alg": "ES256", "kid": "ABCDE12345", "typ": "JWT" }));
        let claims: Value = serde_json::from_slice(&unb64u(parts[1]).unwrap()).unwrap();
        assert_eq!(claims, json!({ "iss": ids.issuer_id, "iat": 1_800_000_000, "exp": 1_800_001_200, "aud": "appstoreconnect-v1" }));
        let sig = unb64u(parts[2]).unwrap();
        assert_eq!(sig.len(), 64, "JOSE r||s");
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, doc.as_ref()).unwrap();
        use aws_lc_rs::signature::KeyPair;
        assert!(aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ECDSA_P256_SHA256_FIXED, pair.public_key().as_ref()).verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).is_ok());
        let seen2 = Arc::new(Mutex::new(Vec::new()));
        let tf = TestFlight::new(ids, p8.as_bytes(), Box::new(FakeAsc { seen: seen2.clone(), first: 409 }));
        assert_eq!(tf.add("a+b@example.com", "A", "", 1_800_000_000).unwrap(), "exists");
        let paths: Vec<String> = seen2.lock().iter().map(|(m, p, _)| format!("{m} {p}")).collect();
        assert_eq!(paths, ["POST /v1/betaTesters", "GET /v1/betaTesters?filter%5Bemail%5D=a%2Bb%40example.com&limit=1", "POST /v1/betaGroups/11111111-1111-1111-1111-111111111111/relationships/betaTesters"]);
    }

    // ── Import ──────────────────────────────────────────────────────────────────────────────────────────

    #[derive(Default)]
    struct MemSink(HashMap<String, Vec<u8>>);

    impl SecretSink for MemSink {
        fn put(&mut self, name: &str, value: &[u8]) -> Result<(), String> {
            self.0.insert(name.to_owned(), value.to_vec());
            Ok(())
        }
    }

    #[test]
    fn import_from_the_meet_console() {
        let dir = crate::fleet_ca::tests_dir("acct-import");
        let old = dir.join("old");
        std::fs::create_dir_all(&old).unwrap();
        let ca_key = Key::generate(Curve::P256).unwrap();
        let now_ms = crate::codec::now_ms();
        let ca_der = meet_test_ca(&ca_key, "Lucid Meet CA", None, now_ms - 86_400_000, now_ms + 86_400_000 * 1000);
        let device = Key::generate(Curve::P256).unwrap();
        let spec = MeetSpec { profile: &MeetProfile::SignerClient, serial: &[5], not_before_ms: now_ms - 1000, not_after_ms: now_ms + 86_400_000, spki: &device.spki(), ca_der: &ca_der };
        let cert = meet_issue(&spec, &ca_key).unwrap();
        std::fs::write(old.join("relay-client.crt"), der_to_pem(&cert)).unwrap();
        std::fs::write(old.join("relay-client.key"), pem("PRIVATE KEY", device.pkcs8())).unwrap();
        std::fs::write(old.join("ca.crt"), der_to_pem(&ca_der)).unwrap();
        std::fs::write(old.join("files.secret"), crate::meet_json::b64(&[3u8; 32])).unwrap();
        let config = json!({
            "relay_address": "10.42.42.10", "relay_port": 443, "relay_name": "meet.emertins.com",
            "relay_cert": "/etc/lucid-meet-console/relay-client.crt", "invite_server": "meet.emertins.com", "invite_port": 443,
            "invite_address": "lucidhubmeeting.emertins.com", "account_base": "https://lucidhubmeeting.emertins.com:8443",
            "account_proxy": "10.42.42.10", "auto_approve": ["enrique.mertins+appreview@gmail.com"], "sources": ["10.0.0.0/8"],
        });
        std::fs::write(old.join("console.json"), config.to_string()).unwrap();
        let state = json!({
            "users": { "admin@emertins.com": {} },
            "accounts": { "john": { "username": "john", "email": "john@example.com", "name": "John Lopez", "pw": "pbkdf2-sha256$600000$AAECAwQFBgcICQoLDA0ODw$x", "created": 1764000000.25, "by": "admin@emertins.com", "last_signin": 0, "failures": 0, "locked_until": 0 } },
            "account_invites": { "ab": { "name": "Ana", "email": "ana@example.com", "created": 1764000000.5, "expires": 1764604800.5, "by": "admin@emertins.com", "reset": false } },
            "signin_seeds": {}, "account_approval": "auto",
        });
        std::fs::write(old.join("state.json"), state.to_string()).unwrap();
        let files = ImportFiles {
            old_state: old.join("state.json"),
            old_config: old.join("console.json"),
            relay_cert: old.join("relay-client.crt"),
            relay_key: old.join("relay-client.key"),
            relay_ca: old.join("ca.crt"),
            asc_key: None,
            files_secret: Some(old.join("files.secret")),
            replace: false,
        };
        let mut book = crate::console_auth::Book::default();
        let mut sink = MemSink::default();
        let summary = import_into(&dir, &files, &mut book, &mut sink, now_ms).unwrap();
        assert!(summary.contains("imported 1 accounts, 1 invites and 0 sign-in seeds; approval auto"), "{summary}");
        assert!(!summary.contains("PRIVATE") && !summary.contains("pbkdf2"));
        assert_eq!(sink.0[SECRET_FILES], vec![3u8; 32]);
        assert!(device_key_of(&String::from_utf8(sink.0[SECRET_DEVICE_KEY].clone()).unwrap()).is_some_and(|k| k.spki() == device.spki()));
        let s = AccountSettings::from_value(&book.settings.meet_accounts).unwrap();
        assert_eq!((s.account_base.as_str(), s.org().as_str(), s.invite_address.as_str()), ("https://lucidhubmeeting.emertins.com:8443", "lucidhubmeeting.emertins.com:8443", "lucidhubmeeting.emertins.com"));
        assert_eq!(s.files_base, "", "no lab download address by default");
        assert!(summary.contains("download links: off (no files_base)"), "{summary}");
        assert_eq!(book.pending_audit[0]["action"], "meet.account.import");
        let d: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(d["accounts"]["john"]["created"], 1764000000.25);
        assert_eq!(d["account_approval"], "auto");
        assert!(d.get("users").is_none(), "only the account keys move");
        // settings round-trip through console.json
        let back = crate::console_settings::Settings::from_value(&book.settings.to_value()).unwrap();
        assert_eq!(back.meet_accounts, book.settings.meet_accounts);
        // a re-import after a rename keeps every sign-in host already accepted (aliases, then the base it replaces)
        let mut renamed = AccountSettings::from_value(&book.settings.meet_accounts).unwrap();
        renamed.account_base = "https://meet.lucidmeetinghub.com:8443".into();
        renamed.base_aliases = vec!["https://old.example.com:8443".into()];
        renamed.relay_server = "relay1.lucidmeetinghub.com".into();
        book.settings.meet_accounts = renamed.to_value();
        let again = ImportFiles {
            old_state: files.old_state.clone(),
            old_config: files.old_config.clone(),
            relay_cert: files.relay_cert.clone(),
            relay_key: files.relay_key.clone(),
            relay_ca: files.relay_ca.clone(),
            asc_key: None,
            files_secret: files.files_secret.clone(),
            replace: true,
        };
        import_into(&dir, &again, &mut book, &mut MemSink::default(), now_ms).unwrap();
        let s = AccountSettings::from_value(&book.settings.meet_accounts).unwrap();
        assert_eq!(s.account_base, "https://lucidhubmeeting.emertins.com:8443");
        assert_eq!(s.base_aliases, ["https://old.example.com:8443", "https://meet.lucidmeetinghub.com:8443"]);
        assert_eq!((s.relay_server(), s.relay_name.as_str()), ("relay1.lucidmeetinghub.com", "meet.emertins.com"));
        // any file there, even one that does not read, is refused without --replace, before anything is sealed
        for existing in ["not json", "{}"] {
            std::fs::write(dir.join(STATE_FILE), existing).unwrap();
            let mut fresh = MemSink::default();
            assert!(import_into(&dir, &files, &mut book, &mut fresh, now_ms).unwrap_err().contains("--replace"));
            assert!(fresh.0.is_empty());
            assert_eq!(std::fs::read_to_string(dir.join(STATE_FILE)).unwrap(), existing);
        }
        // TestFlight on in console.json needs the key
        let mut cfg2 = config.clone();
        cfg2["testflight"] = json!({ "key_id": "ABCDE12345", "issuer_id": "00000000-0000-0000-0000-000000000000", "group_id": "11111111-1111-1111-1111-111111111111", "key_file": "/etc/x/asc.p8" });
        std::fs::write(old.join("console.json"), cfg2.to_string()).unwrap();
        let replace = ImportFiles { replace: true, ..files };
        assert!(import_into(&dir, &replace, &mut book, &mut sink, now_ms).unwrap_err().contains("--asc-key"));
    }
}
