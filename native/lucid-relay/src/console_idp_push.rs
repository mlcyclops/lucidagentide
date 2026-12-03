//! IC-1c (MeetingHubaddon docs/identity/contract-ic1.md 7.3, 9.3, 10.8, D14 to D16, R1-M2): the Admin Console
//! creates the password accounts of an org in its identity provider, once, through the IdP's admin API: Authentik
//! (`/api/v3/core/users/`) and Microsoft Entra ID (Microsoft Graph `/v1.0/users`). A dry run (`push/plan`) looks each
//! account up and plans `exists`, `create`, `skip` or `conflict`; nothing is written at the IdP until the admin runs
//! that same plan (`push/run`, pinned by `plan_sha256`). Accounts outside the provider's verified domains (the latest
//! signed directory page, 5.2) are skipped, and without that list nothing is planned.
//!
//! The credential (an Authentik API token or a Graph access token) is pasted for one run: it lives only in this
//! process's memory, at most 60 minutes or until the run ends, and every buffer that held it (the request body, the
//! push's copy, each serialized IdP request) is overwritten with zeros when dropped, on unwind too. It is never written
//! to disk, console.json, the audit log, the console log or the relay, and never shown again.
//!
//! Every create is ledgered intent first (R1-M2): a secret-free line in `push-outbox.jsonl` (written and fsynced, the
//! folder fsynced), then the signer's `console_log` event `idp_push_intent` through the relay, then the create, then
//! `idp_push_create` or `idp_push_failed`. Open intents (the ledger's, read through the relay) are resolved against the
//! IdP with the next plan's credential before that plan is built: exactly one user with the email closes it as found,
//! none as absent; two or more leave it open and the plan shows that account as a conflict until the duplicate is
//! resolved at the IdP. The console never binds anyone here (7.4).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use crate::codec::sha256_hex;
use crate::connector_seal::{wipe_text, wipe_vec, WipedBytes};
use crate::console_accounts::{refuse, Refusal};
use crate::console_cutover as ic;
use crate::meet_org_policy as op;

type Obj = Map<String, Value>;

// ── Limits (7.3) ────────────────────────────────────────────────────────────────────────────────────────────

/// The outbox in the console state folder.
pub const OUTBOX_FILE: &str = "push-outbox.jsonl";
/// D15: the pasted credential is held at most this long (seconds).
pub const CREDENTIAL_LIFE: f64 = 3600.0;
/// Creates per run.
pub const CREATES_MAX: usize = 2000;
/// At most 5 creates a second.
pub const PACE: Duration = Duration::from_millis(200);
/// The longest wait one IdP 429 is given (seconds); a 429 waits at least a second.
pub const RETRY_AFTER_MAX: u64 = 300;
/// Pages of one lookup answer followed at most.
pub const LOOKUP_PAGES_MAX: usize = 50;
/// Every IdP request: 20 seconds, at most this many answer bytes.
const NET_TIMEOUT: f64 = 20.0;
const ANSWER_MAX: usize = 4 * 1024 * 1024;
/// A pasted credential: visible ASCII, at most this many bytes (a Graph access token is a few kilobytes).
pub const CREDENTIAL_MAX: usize = 12_288;
pub const PLAN_TYP: &str = "lucid-idp-push-plan-v1";
/// The release gate of push for a registry kind (11), next to G-IC-MERGE and G-IC-MERGE-<kind>.
pub const GATE_PUSH: &str = "G-IC-PUSH";
/// The registry kinds push serves (7.3: Authentik and Entra first).
pub const KINDS: [&str; 2] = ["authentik", "entra"];

// ── Words (exact, contract 7.3, 10.8; the signer's FEATURE_DISABLED with the push feature) ────────────────────

pub const PUSH_DISABLED: &str = "Creating accounts in an identity provider is not enabled in this Lucid release; nothing was signed";
pub const NOT_RECORDED: &str = "Lucid could not record this push. Nothing more was created.";
pub const CREDENTIAL_REFUSED: &str = "<idp> refused the credential. Nothing more was created.";
pub const OPEN_WORDS: &str = "An earlier push to <idp> did not finish recording: <n>. Lucid checks it at the start of your next push.";
pub const PLAN_HEAD: &str = "Push to <idp>: <exists> already exist, <create> to create, <conflict> conflicts. Nothing is created until you run it.";
pub const RUN_DONE: &str = "Created <n> accounts in <idp>. Now connect them (Connect to <idp>).";
pub const TOKEN_ADVICE: &str = "Use a token that expires within an hour.";
/// The shared words (meet_org_policy.PUSH_NO_DOMAINS) for a plan without the provider's verified domains.
pub const NO_DOMAINS: &str = "Lucid has no verified domains from <idp>'s latest directory read, so nothing was planned. Read the directory again, then plan the push.";
/// Not contract words: a refusal the contract leaves unnamed.
pub const NO_CREDENTIAL: &str = "Paste the <idp> credential for this push.";
pub const PLAN_GONE: &str = "Make the plan again: this console no longer holds that plan or its credential (60 minutes at most).";
pub const IDP_DOWN: &str = "<idp> did not answer as expected (<why>). Nothing more was created.";

fn idp_words(template: &str, idp: &str) -> String {
    ic::fill(template, &[("<idp>", idp)])
}

/// "An earlier push to <idp> did not finish recording: 1 account. ..." ("N accounts" with thousands separators).
pub fn open_words(idp: &str, n: usize) -> String {
    let count = if n == 1 { "1 account".to_owned() } else { format!("{} accounts", ic::count_words(n)) };
    ic::fill(OPEN_WORDS, &[("<idp>", idp), ("<n>", &count)])
}

// ── The credential ──────────────────────────────────────────────────────────────────────────────────────────

/// The pasted credential's bytes, overwritten with zeros when dropped (on unwind too); `Debug` never prints it.
pub struct Secret(Vec<u8>);

impl Secret {
    /// One copy of the credential, in a buffer of exactly its size.
    pub fn copied(text: &str) -> Secret {
        Secret(text.as_bytes().to_vec())
    }

    /// The credential trimmed, when it is 1 to `CREDENTIAL_MAX` visible ASCII bytes.
    pub fn checked(mut self) -> Option<Secret> {
        let start = self.0.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(self.0.len());
        let end = self.0.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |e| e + 1);
        let ok = end > start && end - start <= CREDENTIAL_MAX && self.0[start..end].iter().all(|b| (0x21..=0x7e).contains(b));
        if !ok {
            return None;
        }
        if start > 0 || end < self.0.len() {
            self.0.copy_within(start..end, 0);
            let len = end - start;
            crate::connector_seal::wipe(&mut self.0[len..]);
            self.0.truncate(len);
        }
        Some(self)
    }

    fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe_vec(&mut self.0);
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// The headers of one IdP request (the Authorization credential among them), every value overwritten with zeros
/// when dropped, on unwind too; the transport sees them borrowed.
struct Headers(Vec<(&'static str, String)>);

impl Drop for Headers {
    fn drop(&mut self) {
        for (_, v) in self.0.iter_mut() {
            wipe_text(std::mem::take(v));
        }
    }
}

/// `Bearer <credential>`, built in a buffer of exactly its size (no formatted copy); the caller wipes it.
fn bearer(token: &Secret) -> String {
    let mut out = Vec::with_capacity(7 + token.bytes().len());
    out.extend_from_slice(b"Bearer ");
    out.extend_from_slice(token.bytes());
    // visible ASCII only (Secret::checked)
    String::from_utf8(out).unwrap_or_else(|e| {
        wipe_vec(&mut e.into_bytes());
        String::new()
    })
}

// ── The IdP over HTTPS ──────────────────────────────────────────────────────────────────────────────────────

/// One IdP answer: the status, the body and the `Retry-After` header as sent.
pub struct IdpAnswer {
    pub status: u16,
    pub body: Vec<u8>,
    pub retry_after: Option<String>,
}

/// One HTTPS request to the IdP (TLS verified against the web roots, no redirect followed, 20 seconds); Err the
/// failure's class name, never the request. Tests put a fake IdP here.
pub trait IdpTransport: Send + Sync {
    fn send(&self, host: &str, port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Result<IdpAnswer, String>;
}

/// The IdP's own host over the web PKI (`meet_tls` writes each request into a buffer it wipes).
pub struct Https {
    tls: Option<Arc<rustls::ClientConfig>>,
}

impl Default for Https {
    fn default() -> Https {
        Https { tls: crate::meet_tls::client_config(None, None).ok() }
    }
}

impl IdpTransport for Https {
    fn send(&self, host: &str, port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> Result<IdpAnswer, String> {
        let tls = self.tls.as_ref().ok_or("SSLError")?;
        let body = (!body.is_empty()).then_some(body);
        let r = crate::meet_tls::https_request_via(tls, host, host, port, NET_TIMEOUT, method, path, headers, body, &|_| Ok(()), ANSWER_MAX).map_err(|e| e.unwrap_or_else(|m| m))?;
        let retry_after = r.headers.iter().find(|(k, _)| k == "retry-after").map(|(_, v)| v.clone());
        Ok(IdpAnswer { status: r.status, body: r.body, retry_after })
    }
}

/// 7.3 hosts: Authentik only the registry issuer's host (and port); Entra only the Graph host of the registry
/// `cloud`. None for any other kind or an issuer that is not an https URL.
pub fn idp_host(kind: &str, iss: &str, cloud: &str) -> Option<(String, u16)> {
    match kind {
        "authentik" => {
            let rest = iss.strip_prefix("https://")?;
            let authority = rest.split(['/', '?', '#']).next()?.to_lowercase();
            let (host, port) = match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_owned(), p.parse::<u16>().ok()?),
                None => (authority.clone(), 443),
            };
            let ok = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
            ok.then_some((host, port))
        }
        "entra" => {
            let host = match cloud {
                "" | "global" => "graph.microsoft.com",
                "usgov-high" => "graph.microsoft.us",
                "usgov-dod" => "dod-graph.microsoft.us",
                _ => return None,
            };
            Some((host.to_owned(), 443))
        }
        _ => None,
    }
}

/// The path and query of a next-page link, only when it is an https URL of the approved host and port.
fn same_host_path(link: &str, host: &str, port: u16) -> Option<String> {
    let rest = link.strip_prefix("https://")?;
    let cut = rest.find('/')?;
    let (authority, path) = rest.split_at(cut);
    let (h, p) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok()?),
        None => (authority, 443),
    };
    (h.eq_ignore_ascii_case(host) && p == port).then(|| path.to_owned())
}

/// Percent-encoding of everything but the unreserved characters.
fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `Retry-After` as seconds from `now`: delay seconds, or an IMF-fixdate (`Wed, 21 Oct 2015 07:28:00 GMT`, a past
/// date as 0); None for anything else.
pub fn retry_after_secs(value: &str, now: f64) -> Option<u64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let v = value.trim();
    if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
        return Some(v.parse::<u64>().unwrap_or(u64::MAX));
    }
    let parts: Vec<&str> = v.split_whitespace().collect();
    let [weekday, day, mon, year, hms, "GMT"] = parts.as_slice() else { return None };
    if !weekday.ends_with(',') {
        return None;
    }
    let m = MONTHS.iter().position(|x| x == mon)? as u32 + 1;
    let d = day.parse::<u32>().ok().filter(|d| (1..=31).contains(d))?;
    let y = year.parse::<i64>().ok().filter(|y| (1970..=9999).contains(y))?;
    let t: Vec<i64> = hms.split(':').map(|x| x.parse::<i64>().ok()).collect::<Option<_>>()?;
    let [h, mi, s] = t.as_slice() else { return None };
    if !(0..24).contains(h) || !(0..60).contains(mi) || !(0..61).contains(s) {
        return None;
    }
    let at = crate::meet_json::days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + s;
    Some(u64::try_from(at - now as i64).unwrap_or(0))
}

/// 9: Graph's `client-request-id`, the 16 bytes of a 32-hex request id as an 8-4-4-4-12 GUID.
pub fn client_request_id(request_id: &str) -> String {
    let h = request_id;
    if h.len() != 32 || !h.is_ascii() {
        return h.to_owned();
    }
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// What one IdP request came to.
enum Got {
    Ok(Value),
    /// A 409, or a 4xx that says the user already exists.
    Exists,
    /// A 401 or 403.
    Refused(u16),
    /// Another 4xx.
    Client(u16),
    /// No answer, a 5xx, a 429 without a usable `Retry-After`, or a wait past the credential's life.
    Down(String),
}

/// Why a lookup stopped.
enum Stop {
    Refused,
    Down(String),
}

fn exists_text(body: &[u8]) -> bool {
    String::from_utf8_lossy(body).to_lowercase().contains("already exist")
}

/// `mailNickname` for Graph: the email's local part in ASCII letters, digits, `.`, `-` and `_`, at most 64.
fn mail_nickname(email: &str) -> String {
    let local = email.split('@').next().unwrap_or("");
    let nick: String = local.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).take(64).collect();
    let nick = nick.trim_matches('.').to_owned();
    if nick.is_empty() { "user".to_owned() } else { nick }
}

/// Graph's required initial password: 32 random characters with an upper-case letter, a lower-case letter, a digit
/// and a symbol, never shown or kept (people get their first credential from the Entra admin). Every character is
/// JSON-safe, so it is spliced into the request without an escape.
fn graph_password() -> Secret {
    const SETS: [&[u8]; 4] = [b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"abcdefghijkmnopqrstuvwxyz", b"23456789", b"!#$%&*+-=?@^_"];
    let all = SETS.concat();
    let mut r = crate::meet_json::random_bytes(64);
    let mut out = Vec::with_capacity(32);
    for (i, b) in r[..32].iter().enumerate() {
        let set: &[u8] = if i < SETS.len() { SETS[i] } else { &all };
        out.push(set[*b as usize % set.len()]);
    }
    for i in (1..32).rev() {
        let j = r[32 + i] as usize % (i + 1);
        out.swap(i, j);
    }
    wipe_vec(&mut r);
    Secret(out)
}

/// The Graph create body with the initial password spliced in, in a buffer of exactly its size that is wiped when
/// dropped (the serializer never sees the password).
fn graph_body(skeleton: &str, password: &Secret) -> Option<WipedBytes> {
    const MARK: &str = "\"password\":\"";
    let at = skeleton.find(MARK)? + MARK.len();
    let mut out = WipedBytes(Vec::with_capacity(skeleton.len() + password.bytes().len()));
    out.0.extend_from_slice(&skeleton.as_bytes()[..at]);
    out.0.extend_from_slice(password.bytes());
    out.0.extend_from_slice(&skeleton.as_bytes()[at..]);
    Some(out)
}

// ── Pure parts (vectors in idp_push_plan_v1.json) ───────────────────────────────────────────────────────────

/// What an IdP lookup answered: each user's (id, email); a Graph user once per `mail` and `userPrincipalName`.
pub type Found = Vec<(String, String)>;

/// `push_matches`: the ids of the users whose email is exactly `email` ignoring ASCII case, each once, in the
/// answer's order. A user the IdP's filter returned with another email never counts.
pub fn push_matches(email: &str, found: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (id, e) in found {
        if e.eq_ignore_ascii_case(email) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// A password account as the plan sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanAccount {
    pub username: String,
    pub email: String,
    pub name: String,
    pub merged: bool,
}

/// The account is planned without asking the IdP (merged, or its domain is not a verified one).
fn skipped(a: &PlanAccount, verified_domains: &[String]) -> bool {
    let domain = a.email.rsplit_once('@').map_or(a.email.as_str(), |(_, d)| d);
    a.merged || !verified_domains.iter().any(|d| d == domain)
}

/// The emails the plan asks the IdP about.
pub fn lookups_needed(accounts: &[PlanAccount], verified_domains: &[String]) -> BTreeSet<String> {
    accounts.iter().filter(|a| !skipped(a, verified_domains)).map(|a| a.email.clone()).collect()
}

fn email_of(intent: &Obj) -> &str {
    intent.get("email").and_then(Value::as_str).unwrap_or("")
}

/// 7.3 dry run (`build_push_plan`): `{v, typ, org, provider, rows}`, one row per account sorted by (email,
/// username): `skip` (merged, or outside the provider's verified domains), else by the exact matches of the IdP's
/// answer for the email: none `create`, one `exists` (with its id), more `conflict`; `idp_id` is "" unless the row
/// exists. Refused without verified domains (`NO_DOMAINS`). An open intent of this org and provider whose email has
/// two or more matches stays open and makes its account's row `conflict`; any other open intent refuses the plan
/// (`open_words`, counting only those). `lookups` answers every account's and every open intent's email.
#[allow(clippy::too_many_arguments)]
pub fn plan(org: &str, provider: &str, accounts: &[PlanAccount], verified_domains: Option<&[String]>, lookups: &dyn Fn(&str) -> Found, open_intents: &[Obj], idp: &str) -> Result<Value, String> {
    let Some(domains) = verified_domains.filter(|d| !d.is_empty()) else { return Err(idp_words(NO_DOMAINS, idp)) };
    let mine: BTreeMap<String, &Obj> = open_intents
        .iter()
        .filter(|i| i.get("org").and_then(Value::as_str) == Some(org) && i.get("provider").and_then(Value::as_str) == Some(provider))
        .map(|i| (i.get("request_id").and_then(Value::as_str).unwrap_or("").to_owned(), i))
        .collect();
    let duplicates: BTreeSet<String> = mine.values().filter(|i| push_matches(email_of(i), &lookups(email_of(i))).len() >= 2).map(|i| email_of(i).to_ascii_lowercase()).collect();
    let unresolved = mine.values().filter(|i| !duplicates.contains(&email_of(i).to_ascii_lowercase())).count();
    if unresolved > 0 {
        return Err(open_words(idp, unresolved));
    }
    let mut rows: Vec<(String, String, Value)> = accounts
        .iter()
        .map(|a| {
            let (state, id) = if duplicates.contains(&a.email.to_ascii_lowercase()) {
                ("conflict", String::new())
            } else if skipped(a, domains) {
                ("skip", String::new())
            } else {
                match push_matches(&a.email, &lookups(&a.email)).as_slice() {
                    [] => ("create", String::new()),
                    [one] => ("exists", one.clone()),
                    _ => ("conflict", String::new()),
                }
            };
            (a.email.clone(), a.username.clone(), json!({ "username": a.username, "email": a.email, "name": a.name, "state": state, "idp_id": id }))
        })
        .collect();
    rows.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(json!({ "v": 1, "typ": PLAN_TYP, "org": org, "provider": provider, "rows": rows.into_iter().map(|r| r.2).collect::<Vec<_>>() }))
}

/// SHA-256 (hex) of the plan's canonical JSON.
pub fn plan_sha256(plan: &Value) -> Option<String> {
    op::canonical_json(plan).ok().map(|j| sha256_hex(&j))
}

/// (exists, create, conflict, skip).
pub fn counts(plan: &Value) -> (usize, usize, usize, usize) {
    let rows = plan.get("rows").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let n = |s: &str| rows.iter().filter(|r| r.get("state").and_then(Value::as_str) == Some(s)).count();
    (n("exists"), n("create"), n("conflict"), n("skip"))
}

/// "Push to <idp>: 1,100 already exist, 140 to create, 3 conflicts. Nothing is created until you run it."
pub fn header(idp: &str, plan: &Value) -> String {
    let (exists, create, conflict, _) = counts(plan);
    ic::fill(PLAN_HEAD, &[("<idp>", idp), ("<exists>", &ic::count_words(exists)), ("<create>", &ic::count_words(create)), ("<conflict>", &ic::count_words(conflict))])
}

/// A `create` row checked again just before its create: one exact match makes it `exists` (with the id), more a
/// `conflict`, none leaves it; every other state stays.
pub fn recheck(row: &Value, found: &[(String, String)]) -> Value {
    let mut out = row.clone();
    let matches = push_matches(row.get("email").and_then(Value::as_str).unwrap_or(""), found);
    if row.get("state").and_then(Value::as_str) == Some("create") {
        match matches.as_slice() {
            [] => {}
            [one] => {
                out["state"] = json!("exists");
                out["idp_id"] = json!(one);
            }
            _ => out["state"] = json!("conflict"),
        }
    }
    out
}

/// Step 5 (`push_resolve`): one open intent against the IdP's answer for its email: exactly one exact match closes
/// it as `idp_push_create` with that id and `reconciled: true`, none as `idp_push_failed` `absent`; two or more leave
/// it open (None: nothing is ledgered).
pub fn reconcile(intent: &Obj, found: &[(String, String)]) -> Option<(&'static str, Value)> {
    let f = |k: &str| intent.get(k).cloned().unwrap_or(Value::Null);
    match push_matches(email_of(intent), found).as_slice() {
        [] => Some((op::PUSH_FAILED, json!({ "org": f("org"), "provider": f("provider"), "principal": f("principal"), "plan_sha256": f("plan_sha256"), "request_id": f("request_id"), "status": "absent" }))),
        [id] => Some((op::PUSH_CREATE, json!({ "org": f("org"), "provider": f("provider"), "principal": f("principal"), "idp_id": id, "plan_sha256": f("plan_sha256"), "request_id": f("request_id"), "reconciled": true }))),
        _ => None,
    }
}

// ── What the pusher needs of the console ────────────────────────────────────────────────────────────────────

/// The console's ledger (the signer's `console_log` through the relay), its audit and its clock; tests put the
/// console's own service here with a fake relay.
pub trait PushLedger {
    /// One `console_log` line, signed with the console's Meet device key.
    fn record(&self, event: &str, detail: &Value) -> Result<(), Refusal>;
    /// The details of the ledger's open `idp_push_intent` lines of `(org, provider)`.
    fn open_intents(&self, org: &str, provider: &str) -> Result<Vec<Obj>, Refusal>;
    /// `meet.account.push.create` for one row.
    fn audit(&self, by: &str, target: &str, result: &'static str, detail: Value);
    fn log(&self, event: &str, why: &str);
    fn now(&self) -> f64;
}

/// Where a push goes: the org, its registry entry and the IdP's host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub org: String,
    pub provider: String,
    pub kind: String,
    /// `<idp>`.
    pub idp: String,
    pub host: String,
    pub port: u16,
}

/// The one credential held, with the plan made with it.
struct Session {
    target: Target,
    token: Secret,
    pasted: f64,
    plan: Option<(Value, String)>,
}

/// Waits (the pace and `Retry-After`); tests record instead.
pub type Sleep = Arc<dyn Fn(Duration) + Send + Sync>;

#[derive(Default)]
struct Tally {
    created: usize,
    existed: usize,
    conflicts: usize,
    failed: usize,
}

pub struct Pusher {
    transport: Box<dyn IdpTransport>,
    sleep: Sleep,
    outbox: PathBuf,
    outbox_mu: Mutex<()>,
    session: Mutex<Option<Session>>,
    /// One plan or run at a time.
    busy: Mutex<()>,
    /// R1-M2 fault injection (9.5): the run returns at this point as if the process ended there.
    #[cfg(test)]
    pub fault: Mutex<Option<&'static str>>,
}

impl Pusher {
    pub fn new(state_dir: &Path, transport: Box<dyn IdpTransport>, sleep: Option<Sleep>) -> Pusher {
        Pusher {
            transport,
            sleep: sleep.unwrap_or_else(|| -> Sleep { Arc::new(std::thread::sleep) }),
            outbox: state_dir.join(OUTBOX_FILE),
            outbox_mu: Mutex::new(()),
            session: Mutex::new(None),
            busy: Mutex::new(()),
            #[cfg(test)]
            fault: Mutex::new(None),
        }
    }

    /// D15: a credential pasted 60 minutes ago or more is dropped (and so zeroed).
    pub fn sweep(&self, now: f64) {
        let mut s = self.session.lock();
        if s.as_ref().is_some_and(|x| now - x.pasted >= CREDENTIAL_LIFE || now < x.pasted) {
            *s = None;
        }
    }

    /// A credential is held now.
    pub fn holds(&self) -> bool {
        self.session.lock().is_some()
    }

    #[cfg(test)]
    fn fault_at(&self, point: &str) -> bool {
        *self.fault.lock() == Some(point)
    }

    // ── The outbox ──────────────────────────────────────────────────────────────────────────────────────

    fn read_lines(&self) -> Vec<Value> {
        let Ok(raw) = std::fs::read_to_string(&self.outbox) else { return Vec::new() };
        raw.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| op::check_push_outbox_line(v).is_ok()).collect()
    }

    /// The whole outbox written durably (a new file fsynced, renamed into place, the folder fsynced); an empty outbox
    /// is removed durably. On Windows the standard library cannot open a folder to fsync it, so there the rename or
    /// removal is as durable as the file system makes it.
    fn write_lines(&self, lines: &[Value]) -> Result<(), String> {
        if lines.is_empty() {
            return crate::connector_seal::remove_durable(&self.outbox).map_err(|e| e.to_string());
        }
        let mut text = String::new();
        for l in lines {
            op::check_push_outbox_line(l)?;
            text.push_str(&crate::meet_json::dumps_compact(l));
            text.push('\n');
        }
        crate::connector_seal::write_private(&self.outbox, text.as_bytes()).map_err(|e| e.to_string())
    }

    fn outbox_edit(&self, edit: impl FnOnce(&mut Vec<Value>)) -> Result<(), String> {
        let _one = self.outbox_mu.lock();
        let mut lines = self.read_lines();
        edit(&mut lines);
        self.write_lines(&lines)
    }

    fn outbox_state(&self, request_id: &str, state: &str) -> Result<(), String> {
        self.outbox_edit(|lines| {
            for l in lines.iter_mut().filter(|l| l["request_id"] == request_id) {
                l["state"] = json!(state);
            }
        })
    }

    fn outbox_remove(&self, l: &dyn PushLedger, request_id: &str) {
        if let Err(why) = self.outbox_edit(|lines| lines.retain(|x| x["request_id"] != request_id)) {
            l.log("meet.accounts.push-outbox", &why);
        }
    }

    /// The outbox's lines of `(org, provider)` still `intent` (what the page lists at start, before any credential).
    pub fn outbox_open(&self, org: &str, provider: &str) -> usize {
        let _one = self.outbox_mu.lock();
        self.read_lines().iter().filter(|l| l["org"] == org && l["provider"] == provider && l["state"] == "intent").count()
    }

    // ── The IdP ─────────────────────────────────────────────────────────────────────────────────────────

    /// One request with the credential. A 429 waits its `Retry-After` (seconds or an HTTP date, 1 to 300 seconds)
    /// and asks again, as long as each 429 carries one and the wait ends within the credential's 60 minutes.
    fn call(&self, l: &dyn PushLedger, s: &Session, method: &str, path: &str, extra: &[(&'static str, String)], body: &[u8]) -> Got {
        loop {
            // the guard owns the Authorization value from the moment it is made, so a return or a panic in the
            // transport wipes it
            let mut headers = Headers(Vec::with_capacity(3 + extra.len()));
            headers.0.push(("Authorization", bearer(&s.token)));
            headers.0.push(("Accept", "application/json".to_owned()));
            if !body.is_empty() {
                headers.0.push(("Content-Type", "application/json".to_owned()));
            }
            headers.0.extend(extra.iter().cloned());
            let r = self.transport.send(&s.target.host, s.target.port, method, path, &headers.0, body);
            drop(headers);
            let a = match r {
                Ok(a) => a,
                Err(why) => return Got::Down(why),
            };
            match a.status {
                200..=299 => return Got::Ok(serde_json::from_slice(&a.body).unwrap_or(Value::Null)),
                401 | 403 => return Got::Refused(a.status),
                429 => {
                    let now = l.now();
                    let Some(wait) = a.retry_after.as_deref().and_then(|v| retry_after_secs(v, now)) else { return Got::Down("HTTP 429".into()) };
                    let wait = wait.clamp(1, RETRY_AFTER_MAX);
                    if now + wait as f64 >= s.pasted + CREDENTIAL_LIFE {
                        return Got::Down("HTTP 429".into());
                    }
                    (self.sleep)(Duration::from_secs(wait));
                }
                409 => return Got::Exists,
                400..=499 if exists_text(&a.body) => return Got::Exists,
                400..=499 => return Got::Client(a.status),
                other => return Got::Down(format!("HTTP {other}")),
            }
        }
    }

    /// The IdP's users for `email` (Authentik `email`; Graph `mail` or `userPrincipalName`), every page followed on
    /// the approved host. Fails closed: a next page that cannot be checked (another host or port, an unreadable
    /// link or page number), a page already read, or pages left after `LOOKUP_PAGES_MAX` stop the lookup. Ok only at
    /// the real end of the pages, or once two distinct users match exactly (a conflict either way).
    fn lookup(&self, l: &dyn PushLedger, s: &Session, email: &str) -> Result<Found, Stop> {
        let entra = s.target.kind == "entra";
        let base = if entra {
            let quoted = email.replace('\'', "''");
            let filter = format!("mail eq '{quoted}' or userPrincipalName eq '{quoted}'");
            format!("/v1.0/users?$filter={}&$select=id,mail,userPrincipalName", pct(&filter))
        } else {
            format!("/api/v3/core/users/?email={}", pct(email))
        };
        let mut path = base.clone();
        let mut visited: BTreeSet<String> = BTreeSet::new();
        let mut found: Found = Vec::new();
        loop {
            if visited.len() >= LOOKUP_PAGES_MAX {
                return Err(Stop::Down(format!("more than {LOOKUP_PAGES_MAX} pages")));
            }
            visited.insert(path.clone());
            let answer = match self.call(l, s, "GET", &path, &[], b"") {
                Got::Ok(v) => v,
                Got::Refused(_) => return Err(Stop::Refused),
                Got::Exists => return Err(Stop::Down("HTTP 409".into())),
                Got::Client(status) => return Err(Stop::Down(format!("HTTP {status}"))),
                Got::Down(why) => return Err(Stop::Down(why)),
            };
            let users = answer.get(if entra { "value" } else { "results" }).and_then(Value::as_array).ok_or_else(|| Stop::Down("not JSON".into()))?;
            for u in users {
                let Some(id) = user_id(&s.target.kind, u) else { continue };
                let fields: &[&str] = if entra { &["mail", "userPrincipalName"] } else { &["email"] };
                for f in fields {
                    if let Some(e) = u.get(*f).and_then(Value::as_str) {
                        found.push((id.clone(), e.to_owned()));
                    }
                }
            }
            if push_matches(email, &found).len() >= 2 {
                return Ok(found);
            }
            let next = if entra {
                match answer.get("@odata.nextLink") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(link)) => Some(same_host_path(link, &s.target.host, s.target.port).ok_or_else(|| Stop::Down("a next page on another host".into()))?),
                    Some(_) => return Err(Stop::Down("a next page that cannot be read".into())),
                }
            } else {
                match answer.get("pagination").and_then(|p| p.get("next")) {
                    None | Some(Value::Null) => None,
                    Some(n) => match n.as_u64() {
                        Some(0) => None,
                        Some(n) => Some(format!("{base}&page={n}")),
                        None => return Err(Stop::Down("a next page that cannot be read".into())),
                    },
                }
            };
            let Some(next) = next else { return Ok(found) };
            if visited.contains(&next) {
                return Err(Stop::Down("a next page already read".into()));
            }
            path = next;
        }
    }

    /// The create of one row: Authentik without a password; Graph with `client-request-id` (the request id as a
    /// GUID) and a random initial password spliced into a wiped buffer.
    fn create(&self, l: &dyn PushLedger, s: &Session, row: &Value, request_id: &str) -> Got {
        let text = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let (email, username) = (text("email"), text("username"));
        let name = Some(text("name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| if s.target.kind == "entra" { email.clone() } else { username.clone() });
        if s.target.kind == "entra" {
            let password = graph_password();
            let skeleton = crate::meet_json::dumps_compact(&json!({ "accountEnabled": true, "displayName": name, "mailNickname": mail_nickname(&email), "userPrincipalName": email,
                "passwordProfile": { "forceChangePasswordNextSignIn": true, "password": "" } }));
            let Some(body) = graph_body(&skeleton, &password) else { return Got::Down("the request cannot be encoded".into()) };
            self.call(l, s, "POST", "/v1.0/users", &[("client-request-id", client_request_id(request_id))], &body.0)
        } else {
            let body = json!({ "username": username, "name": name, "email": email, "is_active": true });
            self.call(l, s, "POST", "/api/v3/core/users/", &[], crate::meet_json::dumps_compact(&body).as_bytes())
        }
    }

    fn stopped(s: &Session, stop: Stop) -> Refusal {
        match stop {
            Stop::Refused => refuse(403, idp_words(CREDENTIAL_REFUSED, &s.target.idp)),
            Stop::Down(why) => refuse(502, ic::fill(IDP_DOWN, &[("<idp>", &s.target.idp), ("<why>", &why)])),
        }
    }

    // ── Reconciliation (step 5) ─────────────────────────────────────────────────────────────────────────

    /// Every open intent of the session's org and provider checked against the IdP: one exact match or none is
    /// ledgered (found, absent); two or more stay open and are answered with the IdP's users for the plan (its row is
    /// then a conflict). The ledger's open intents are the authority (an outbox lost with a disk still leaves them); an
    /// outbox line the ledger does not list as open has its outcome recorded, or never reached the ledger (and so was
    /// never created), and is removed. Ok((resolved, still open, the IdP's users by email)).
    fn reconcile_open(&self, l: &dyn PushLedger, s: &Session, by: &str) -> Result<(usize, Vec<Obj>, HashMap<String, Found>), Refusal> {
        let (org, provider, idp) = (&s.target.org, &s.target.provider, &s.target.idp);
        let open = l.open_intents(org, provider)?;
        let ids: BTreeSet<String> = open.iter().filter_map(|d| d.get("request_id").and_then(Value::as_str).map(str::to_owned)).collect();
        if let Err(why) = self.outbox_edit(|lines| lines.retain(|x| x["org"] != org.as_str() || x["provider"] != provider.as_str() || ids.contains(x["request_id"].as_str().unwrap_or("")))) {
            l.log("meet.accounts.push-outbox", &why);
        }
        let (mut resolved, mut still, mut answers) = (0usize, Vec::new(), HashMap::new());
        let mut left = open.len();
        for intent in open {
            let email = email_of(&intent).to_owned();
            let found = self.lookup(l, s, &email).map_err(|e| match e {
                Stop::Refused => refuse(403, idp_words(CREDENTIAL_REFUSED, idp)),
                Stop::Down(_) => refuse(409, open_words(idp, left)),
            })?;
            let Some((event, detail)) = reconcile(&intent, &found) else {
                answers.insert(email, found);
                still.push(intent);
                continue;
            };
            if let Err(e) = l.record(event, &detail) {
                l.log("meet.accounts.push-reconcile", &e.message);
                return Err(refuse(409, open_words(idp, left)));
            }
            let request_id = intent.get("request_id").and_then(Value::as_str).unwrap_or("");
            self.outbox_remove(l, request_id);
            l.audit(by, &email, if event == op::PUSH_CREATE { "ok" } else { "failed" }, detail);
            answers.insert(email, found);
            resolved += 1;
            left -= 1;
        }
        Ok((resolved, still, answers))
    }

    /// The push page's state of `(org, provider)` without a credential: the open intents of the outbox and the ledger
    /// (the ledger's when the relay answers) and their words.
    pub fn open_view(&self, l: &dyn PushLedger, t: &Target) -> Value {
        self.sweep(l.now());
        let mut ids: BTreeSet<String> = {
            let _one = self.outbox_mu.lock();
            self.read_lines().iter().filter(|x| x["org"] == t.org.as_str() && x["provider"] == t.provider.as_str() && x["state"] == "intent").filter_map(|x| x["request_id"].as_str().map(str::to_owned)).collect()
        };
        let ledger = l.open_intents(&t.org, &t.provider);
        if let Ok(open) = &ledger {
            ids.extend(open.iter().filter_map(|d| d.get("request_id").and_then(Value::as_str).map(str::to_owned)));
        }
        let held = self.session.lock().as_ref().is_some_and(|s| &s.target == t && s.plan.is_some());
        json!({
            "ok": true, "org": t.org, "provider": t.provider, "idp": t.idp, "open": ids.len(),
            "open_words": if ids.is_empty() { String::new() } else { open_words(&t.idp, ids.len()) },
            "ledger_read": ledger.is_ok(), "held": held, "advice": TOKEN_ADVICE,
        })
    }

    // ── Plan and run ────────────────────────────────────────────────────────────────────────────────────

    /// `push/plan`: the earlier credential dropped; without the provider's verified domains nothing is asked; the
    /// open intents resolved with this credential, then every chosen account looked up; nothing is written at the
    /// IdP. The plan and credential are held for `run`.
    #[allow(clippy::too_many_arguments)]
    pub fn plan(&self, l: &dyn PushLedger, target: Target, token: Secret, accounts: &[PlanAccount], verified_domains: Option<Vec<String>>, by: &str) -> Result<Value, Refusal> {
        let _one = self.busy.lock();
        *self.session.lock() = None;
        let Some(domains) = verified_domains.filter(|d| !d.is_empty()) else { return Err(refuse(409, idp_words(NO_DOMAINS, &target.idp))) };
        let mut s = Session { target, token, pasted: l.now(), plan: None };
        let (reconciled, still, mut answers) = self.reconcile_open(l, &s, by)?;
        for email in lookups_needed(accounts, &domains) {
            if answers.contains_key(&email) {
                continue;
            }
            let found = self.lookup(l, &s, &email).map_err(|e| Self::stopped(&s, e))?;
            answers.insert(email, found);
        }
        let p = plan(&s.target.org, &s.target.provider, accounts, Some(&domains), &|e| answers.get(e).cloned().unwrap_or_default(), &still, &s.target.idp).map_err(|w| refuse(409, w))?;
        let sha = plan_sha256(&p).ok_or_else(|| refuse(502, "The plan cannot be encoded."))?;
        let (exists, create, conflict, skip) = counts(&p);
        let answer = json!({
            "ok": true, "org": s.target.org, "provider": s.target.provider, "idp": s.target.idp, "plan": p, "plan_sha256": sha,
            "header": header(&s.target.idp, &p), "exists": exists, "create": create, "conflict": conflict, "skip": skip,
            "reconciled": reconciled, "still_open": still.len(), "advice": TOKEN_ADVICE,
        });
        s.plan = Some((p, sha));
        *self.session.lock() = Some(s);
        Ok(answer)
    }

    /// `push/run`: only the plan held for this org and provider, each `create` row rechecked, then intent (outbox,
    /// ledger), create, outcome (ledger, outbox removed). The credential leaves memory when the run ends, whatever
    /// its end.
    pub fn run(&self, l: &dyn PushLedger, org: &str, provider: &str, sha: &str, by: &str) -> Result<Value, Refusal> {
        let _one = self.busy.lock();
        self.sweep(l.now());
        let s = {
            let mut held = self.session.lock();
            let same = held.as_ref().is_some_and(|s| s.target.org == org && s.target.provider == provider && s.plan.as_ref().is_some_and(|p| p.1 == sha));
            if !same {
                return Err(refuse(409, PLAN_GONE));
            }
            held.take().ok_or_else(|| refuse(409, PLAN_GONE))?
        };
        let rows: Vec<Value> = s.plan.as_ref().and_then(|p| p.0.get("rows")).and_then(Value::as_array).cloned().unwrap_or_default();
        let creates: Vec<&Value> = rows.iter().filter(|r| r.get("state").and_then(Value::as_str) == Some("create")).collect();
        let left = creates.len().saturating_sub(CREATES_MAX);
        let mut tally = Tally::default();
        let idp = s.target.idp.clone();
        for (i, row) in creates.into_iter().take(CREATES_MAX).enumerate() {
            if l.now() - s.pasted >= CREDENTIAL_LIFE {
                return Err(refuse(409, PLAN_GONE));
            }
            if i > 0 {
                (self.sleep)(PACE);
            }
            let email = row.get("email").and_then(Value::as_str).unwrap_or("").to_owned();
            let username = row.get("username").and_then(Value::as_str).unwrap_or("").to_owned();
            let found = self.lookup(l, &s, &email).map_err(|e| Self::stopped(&s, e))?;
            let row = recheck(row, &found);
            match row.get("state").and_then(Value::as_str) {
                Some("exists") => {
                    tally.existed += 1;
                    continue;
                }
                Some("conflict") => {
                    tally.conflicts += 1;
                    continue;
                }
                _ => {}
            }
            let request_id = crate::codec::hex(&crate::meet_json::random_bytes(16));
            let line = json!({ "request_id": request_id, "org": org, "provider": provider, "principal": email, "email": email, "plan_sha256": sha, "state": "intent" });
            if let Err(why) = self.outbox_edit(|lines| lines.push(line)) {
                l.log("meet.accounts.push-outbox", &why);
                return Err(refuse(503, NOT_RECORDED));
            }
            let intent = json!({ "org": org, "provider": provider, "principal": email, "email": email, "plan_sha256": sha, "request_id": request_id });
            if let Err(e) = l.record(op::PUSH_INTENT, &intent) {
                l.log("meet.accounts.push-intent", &e.message);
                return Err(refuse(503, NOT_RECORDED));
            }
            #[cfg(test)]
            {
                if self.fault_at("before_create") {
                    return Err(refuse(500, "fault: before the create"));
                }
            }
            let got = self.create(l, &s, &row, &request_id);
            #[cfg(test)]
            {
                if self.fault_at("after_create") {
                    return Err(refuse(500, "fault: after the create"));
                }
            }
            let audit = |result: &'static str, detail: &Value| {
                let mut d = detail.clone();
                d["username"] = json!(username);
                l.audit(by, &email, result, d);
            };
            let outcome = |event: &'static str, detail: Value, state: &str| -> Result<(), Refusal> {
                if let Err(why) = self.outbox_state(&request_id, state) {
                    l.log("meet.accounts.push-outbox", &why);
                }
                if let Err(e) = l.record(event, &detail) {
                    l.log("meet.accounts.push-outcome", &e.message);
                    return Err(refuse(503, NOT_RECORDED));
                }
                self.outbox_remove(l, &request_id);
                audit(if event == op::PUSH_CREATE { "ok" } else { "failed" }, &detail);
                Ok(())
            };
            // a 409, an "already exists" or a 2xx without an id: the lookup says what exists; two users with the
            // email leave the intent open (the next plan shows a conflict) and the run stops
            let resolve = || -> Result<&'static str, Refusal> {
                let found = self.lookup(l, &s, &email).map_err(|e| Self::stopped(&s, e))?;
                let empty = Obj::new();
                let Some((event, detail)) = reconcile(intent.as_object().unwrap_or(&empty), &found) else {
                    return Err(refuse(409, open_words(&idp, 1)));
                };
                outcome(event, detail, if event == op::PUSH_CREATE { "created" } else { "failed" })?;
                Ok(event)
            };
            match got {
                Got::Ok(answer) => match user_id(&s.target.kind, &answer) {
                    Some(id) => {
                        outcome(op::PUSH_CREATE, json!({ "org": org, "provider": provider, "principal": email, "idp_id": id, "plan_sha256": sha, "request_id": request_id }), "created")?;
                        tally.created += 1;
                    }
                    None => match resolve()? {
                        op::PUSH_CREATE => tally.created += 1,
                        _ => tally.failed += 1,
                    },
                },
                Got::Exists => match resolve()? {
                    op::PUSH_CREATE => tally.existed += 1,
                    _ => tally.failed += 1,
                },
                Got::Client(status) => {
                    outcome(op::PUSH_FAILED, json!({ "org": org, "provider": provider, "principal": email, "plan_sha256": sha, "request_id": request_id, "status": status }), "failed")?;
                    tally.failed += 1;
                }
                Got::Refused(status) => {
                    // nothing was created; the intent is closed when the ledger takes it, else the next plan resolves it
                    let _ = outcome(op::PUSH_FAILED, json!({ "org": org, "provider": provider, "principal": email, "plan_sha256": sha, "request_id": request_id, "status": status }), "failed");
                    return Err(refuse(403, idp_words(CREDENTIAL_REFUSED, &idp)));
                }
                // the IdP may have created the user: the intent stays open for the next plan
                Got::Down(why) => {
                    l.log("meet.accounts.push-create", &format!("{idp} did not answer a create ({why})"));
                    return Err(refuse(502, open_words(&idp, 1)));
                }
            }
        }
        let n = ic::count_words(tally.created);
        Ok(json!({
            "ok": true, "org": org, "provider": provider, "idp": idp, "plan_sha256": sha,
            "created": tally.created, "existed": tally.existed, "conflicts": tally.conflicts, "failed": tally.failed, "left": left,
            "words": ic::fill(RUN_DONE, &[("<n>", &n), ("<idp>", &idp)]),
        }))
    }
}

/// A user's id in an IdP answer: Authentik `uuid` (its OIDC subject in `user_uuid` mode), else `pk`; Graph `id`.
fn user_id(kind: &str, user: &Value) -> Option<String> {
    let text = |k: &str| match user.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    if kind == "entra" { text("id") } else { text("uuid").or_else(|| text("pk")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn vectors() -> Value {
        let path = format!("{}/tests/idp_push_plan_v1.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (copy it from MeetingHubaddon tests/vectors)"));
        serde_json::from_str(&text).unwrap()
    }

    /// An IdP answer of the vectors, `[{id, email}]`.
    fn found(v: &Value) -> Found {
        v.as_array()
            .map(|a| a.iter().map(|u| (u["id"].as_str().map_or_else(|| u["id"].to_string(), str::to_owned), u["email"].as_str().unwrap_or("").to_owned())).collect())
            .unwrap_or_default()
    }

    fn account(a: &Value) -> PlanAccount {
        let s = |k: &str| a[k].as_str().unwrap_or("").to_owned();
        PlanAccount { username: s("username"), email: s("email"), name: s("name"), merged: a["merged"].as_bool().unwrap_or(false) }
    }

    fn intents(v: &Value) -> Vec<Obj> {
        v.as_array().map(|a| a.iter().filter_map(|i| i.as_object().cloned()).collect()).unwrap_or_default()
    }

    /// `build_push_plan` of a vector case: Ok(plan) or Err(words).
    fn plan_of(case: &Value) -> Result<Value, String> {
        let accounts: Vec<PlanAccount> = case["accounts"].as_array().unwrap().iter().map(account).collect();
        let domains: Option<Vec<String>> = case["verified_domains"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect());
        let lookups = case["lookups"].as_object().unwrap();
        plan(case["org"].as_str().unwrap(), case["provider"].as_str().unwrap(), &accounts, domains.as_deref(), &|e| found(lookups.get(e).unwrap_or(&Value::Null)), &intents(&case["open_intents"]), case["idp"].as_str().unwrap())
    }

    /// `idp_push_plan_v1.json` `plans` and `plan_refusals`: the plan, its hash and its header from fixed IdP answers;
    /// the refusals without verified domains and with open intents that are not a duplicate.
    #[test]
    fn plan_vectors() {
        let v = vectors();
        for case in v["plans"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let p = plan_of(case).unwrap_or_else(|w| panic!("{name}: {w}"));
            assert_eq!(p, case["plan"], "{name}");
            assert_eq!(plan_sha256(&p).as_deref(), case["plan_sha256"].as_str(), "{name}");
            assert_eq!(header(case["idp"].as_str().unwrap(), &p), case["header"].as_str().unwrap(), "{name}");
        }
        for case in v["plan_refusals"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            assert_eq!(plan_of(case).err().as_deref(), case["words"].as_str(), "{name}");
        }
    }

    /// `rechecks` and `reconcile`: a create row checked again; an open intent resolved as found or absent, or left
    /// open by two matches (and closed as found once the duplicate is gone).
    #[test]
    fn recheck_and_reconcile_vectors() {
        let v = vectors();
        for case in v["rechecks"].as_array().unwrap() {
            assert_eq!(recheck(&case["row"], &found(&case["matches"])), case["expect"], "{}", case["name"]);
        }
        for case in v["reconcile"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let intent = case["intent"].as_object().unwrap();
            if let Some(before) = case.get("matches_before") {
                assert_eq!(reconcile(intent, &found(before)), None, "{name}: open before");
            }
            let want = case["event"].as_str().map(|e| (e, case["detail"].clone()));
            assert_eq!(reconcile(intent, &found(&case["matches"])), want, "{name}");
        }
    }

    /// `outbox`: only the seven secret-free fields with an intent's rules; `console_log`: the bytes the console signs,
    /// its proof over them and the shape rules of `check_console_log`.
    #[test]
    fn outbox_and_console_log_vectors() {
        let v = vectors();
        let words = |r: Result<(), String>| r.err().unwrap_or_else(|| "ok".to_owned());
        for case in v["outbox"].as_array().unwrap() {
            assert_eq!(words(op::check_push_outbox_line(&case["line"])), case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
        for case in v["console_log"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let bytes = op::console_log_bytes(case["event"].as_str().unwrap(), &case["detail"]).unwrap();
            assert_eq!(crate::codec::hex(&bytes), case["bytes_hex"].as_str().unwrap(), "{name}");
            assert_eq!(sha256_hex(&bytes), case["sha256"].as_str().unwrap(), "{name}");
            // the proof is meet_pki's `console_log` proof over these bytes by the console certificate's key
            let cert = crate::meet_x509::Cert::from_pem(case["cert_pem"].as_str().unwrap()).unwrap();
            let sig = crate::meet_json::b64_strict(case["proof"].as_str().unwrap()).unwrap();
            let signed = crate::console_accounts::proof_bytes("console_log", &bytes, case["ts"].as_i64().unwrap());
            assert!(crate::fleet_x509::verify_p256(&cert.spki, &signed, &sig), "{name}");
            assert_eq!(words(op::check_console_log(&case["event"], &case["detail"])), case["expect"].as_str().unwrap(), "{name}");
        }
    }

    #[test]
    fn hosts_come_from_the_registry_only() {
        assert_eq!(idp_host("authentik", "https://Lab.Authentik.example/application/o/lucid/", ""), Some(("lab.authentik.example".into(), 443)));
        assert_eq!(idp_host("authentik", "https://idp.example:9443/application/o/x/", ""), Some(("idp.example".into(), 9443)));
        assert_eq!(idp_host("authentik", "http://idp.example/", ""), None);
        assert_eq!(idp_host("entra", "https://login.microsoftonline.com/t/v2.0", "global"), Some(("graph.microsoft.com".into(), 443)));
        assert_eq!(idp_host("entra", "", "usgov-high"), Some(("graph.microsoft.us".into(), 443)));
        assert_eq!(idp_host("entra", "", "usgov-dod"), Some(("dod-graph.microsoft.us".into(), 443)));
        assert_eq!(idp_host("okta", "https://acme.okta.com", ""), None);
        // a next-page link is followed only on the approved host and port
        assert_eq!(same_host_path("https://Graph.Microsoft.com/v1.0/users?$skiptoken=x", "graph.microsoft.com", 443).as_deref(), Some("/v1.0/users?$skiptoken=x"));
        assert_eq!(same_host_path("https://evil.example/v1.0/users", "graph.microsoft.com", 443), None);
        assert_eq!(same_host_path("https://graph.microsoft.com:8443/v1.0/users", "graph.microsoft.com", 443), None);
        assert_eq!(same_host_path("http://graph.microsoft.com/v1.0/users", "graph.microsoft.com", 443), None);
    }

    #[test]
    fn the_credential_is_checked_trimmed_and_never_printed() {
        let s = Secret::copied("  tok-123  \n").checked().unwrap();
        assert_eq!(s.bytes(), b"tok-123");
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert_eq!(bearer(&s), "Bearer tok-123");
        assert!(Secret::copied("   ").checked().is_none());
        assert!(Secret::copied("has space").checked().is_none());
        assert!(Secret::copied(&"x".repeat(CREDENTIAL_MAX + 1)).checked().is_none());
        let p = graph_password();
        let t = std::str::from_utf8(p.bytes()).unwrap();
        assert_eq!(t.len(), 32);
        assert!(t.bytes().any(|b| b.is_ascii_uppercase()) && t.bytes().any(|b| b.is_ascii_lowercase()) && t.bytes().any(|b| b.is_ascii_digit()) && t.bytes().any(|b| !b.is_ascii_alphanumeric()));
        // the password is spliced into the serialized body, which is valid JSON carrying it
        let skeleton = crate::meet_json::dumps_compact(&json!({ "displayName": "A \"quoted\" name", "passwordProfile": { "forceChangePasswordNextSignIn": true, "password": "" } }));
        let body = graph_body(&skeleton, &p).unwrap();
        let back: Value = serde_json::from_slice(&body.0).unwrap();
        assert_eq!(back["passwordProfile"]["password"], t);
        assert_eq!(back["displayName"], "A \"quoted\" name");
        assert_eq!(mail_nickname("Ana.Maria+x@acme.com"), "Ana.Mariax");
        assert_eq!(mail_nickname("@acme.com"), "user");
    }

    /// Finding 9: Graph's `client-request-id` is the request id's 16 bytes as a GUID.
    #[test]
    fn the_graph_request_id_is_a_guid() {
        let rid = "1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f";
        assert_eq!(client_request_id(rid), "1c2d3e4f-5a6b-7c8d-9e0f-1a2b3c4d5e6f");
        assert_eq!(client_request_id(rid).replace('-', ""), rid);
    }

    #[test]
    fn words_count_with_thousands_separators() {
        assert_eq!(open_words("Authentik", 1), "An earlier push to Authentik did not finish recording: 1 account. Lucid checks it at the start of your next push.");
        assert_eq!(open_words("Microsoft", 1240), "An earlier push to Microsoft did not finish recording: 1,240 accounts. Lucid checks it at the start of your next push.");
        let mut rows = vec![json!({ "state": "exists" }); 1100];
        rows.extend(vec![json!({ "state": "create" }); 140]);
        rows.extend(vec![json!({ "state": "conflict" }); 3]);
        assert_eq!(header("Microsoft", &json!({ "rows": rows })), "Push to Microsoft: 1,100 already exist, 140 to create, 3 conflicts. Nothing is created until you run it.");
    }

    // ── The IdP calls against a scripted IdP ────────────────────────────────────────────────────────────

    /// The clock and a ledger that records nothing (lookups and waits only).
    struct Clock(Arc<Mutex<f64>>);

    impl PushLedger for Clock {
        fn record(&self, _event: &str, _detail: &Value) -> Result<(), Refusal> {
            Ok(())
        }
        fn open_intents(&self, _org: &str, _provider: &str) -> Result<Vec<Obj>, Refusal> {
            Ok(Vec::new())
        }
        fn audit(&self, _by: &str, _target: &str, _result: &'static str, _detail: Value) {}
        fn log(&self, _event: &str, _why: &str) {}
        fn now(&self) -> f64 {
            *self.0.lock()
        }
    }

    /// Answers in order: (status, body, Retry-After); every request seen as (method, path, headers).
    struct Script {
        answers: Mutex<VecDeque<(u16, Value, Option<String>)>>,
        seen: Arc<Mutex<Vec<(String, String, Vec<(String, String)>)>>>,
    }

    impl IdpTransport for Script {
        fn send(&self, host: &str, _port: u16, method: &str, path: &str, headers: &[(&str, String)], _body: &[u8]) -> Result<IdpAnswer, String> {
            assert!(host == "graph.microsoft.com" || host == "lab.authentik.example");
            self.seen.lock().push((method.to_owned(), path.to_owned(), headers.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()));
            let (status, body, retry_after) = self.answers.lock().pop_front().expect("a scripted answer");
            Ok(IdpAnswer { status, body: crate::meet_json::dumps(&body).into_bytes(), retry_after })
        }
    }

    struct Rig {
        pusher: Pusher,
        clock: Clock,
        waits: Arc<Mutex<Vec<Duration>>>,
        seen: Arc<Mutex<Vec<(String, String, Vec<(String, String)>)>>>,
    }

    /// A pusher on a scripted IdP whose waits move the clock.
    fn rig(name: &str, answers: Vec<(u16, Value, Option<&str>)>) -> Rig {
        let now = Arc::new(Mutex::new(1_764_633_600.0));
        let waits: Arc<Mutex<Vec<Duration>>> = Arc::default();
        let seen: Arc<Mutex<Vec<(String, String, Vec<(String, String)>)>>> = Arc::default();
        let (w, n) = (waits.clone(), now.clone());
        let sleep: Sleep = Arc::new(move |d: Duration| {
            w.lock().push(d);
            *n.lock() += d.as_secs_f64();
        });
        let script = Script { answers: Mutex::new(answers.into_iter().map(|(s, b, r)| (s, b, r.map(str::to_owned))).collect()), seen: seen.clone() };
        let pusher = Pusher::new(&crate::fleet_ca::tests_dir(name), Box::new(script), Some(sleep));
        Rig { pusher, clock: Clock(now), waits, seen }
    }

    fn session(kind: &str, pasted: f64) -> Session {
        let (host, idp) = if kind == "entra" { ("graph.microsoft.com", "Microsoft") } else { ("lab.authentik.example", "Authentik") };
        let target = Target { org: "acme".into(), provider: kind.into(), kind: kind.into(), idp: idp.into(), host: host.into(), port: 443 };
        Session { target, token: Secret::copied("tok"), pasted, plan: None }
    }

    /// A lookup's stop reason, for the fail-closed cases.
    fn down_why(r: Result<Found, Stop>) -> String {
        match r {
            Err(Stop::Down(why)) => why,
            Err(Stop::Refused) => "refused".into(),
            Ok(f) => panic!("the lookup answered {f:?}"),
        }
    }

    /// Verification finding 2: paging fails closed. A next link to another host or port, an unreadable next page, a
    /// page already read, and pages left after `LOOKUP_PAGES_MAX` stop the lookup; the plan then refuses with the
    /// `IDP_DOWN` words.
    #[test]
    fn lookup_paging_fails_closed() {
        let graph = |id: &str| json!({ "id": id, "mail": "x@acme.com", "userPrincipalName": "x@acme.onmicrosoft.com" });
        // another host, then another port
        for link in ["https://evil.example/v1.0/users?$skiptoken=p2", "https://graph.microsoft.com:8443/v1.0/users?$skiptoken=p2", "graph.microsoft.com/v1.0/users"] {
            let r = rig("push-page-foreign", vec![(200, json!({ "@odata.nextLink": link, "value": [graph("g-1")] }), None)]);
            let s = session("entra", r.clock.now());
            assert_eq!(down_why(r.pusher.lookup(&r.clock, &s, "dave@acme.com")), "a next page on another host", "{link}");
            assert_eq!(r.seen.lock().len(), 1, "{link}: never followed");
        }
        let r = rig("push-page-unreadable", vec![(200, json!({ "@odata.nextLink": 7, "value": [] }), None)]);
        let s = session("entra", r.clock.now());
        assert_eq!(down_why(r.pusher.lookup(&r.clock, &s, "dave@acme.com")), "a next page that cannot be read");
        let r = rig("push-page-unreadable-ak", vec![(200, json!({ "pagination": { "next": "two" }, "results": [] }), None)]);
        let s = session("authentik", r.clock.now());
        assert_eq!(down_why(r.pusher.lookup(&r.clock, &s, "dave@acme.com")), "a next page that cannot be read");
        // a page already read
        let r = rig("push-page-repeat", vec![
            (200, json!({ "pagination": { "next": 2 }, "results": [] }), None),
            (200, json!({ "pagination": { "next": 2 }, "results": [] }), None),
        ]);
        let s = session("authentik", r.clock.now());
        assert_eq!(down_why(r.pusher.lookup(&r.clock, &s, "dave@acme.com")), "a next page already read");
        assert_eq!(r.seen.lock().len(), 2);
        // pages left after the limit
        let pages: Vec<(u16, Value, Option<&str>)> = (0..LOOKUP_PAGES_MAX).map(|i| (200, json!({ "pagination": { "next": i + 2 }, "results": [] }), None)).collect();
        let r = rig("push-page-limit", pages);
        let s = session("authentik", r.clock.now());
        assert_eq!(down_why(r.pusher.lookup(&r.clock, &s, "dave@acme.com")), format!("more than {LOOKUP_PAGES_MAX} pages"));
        assert_eq!(r.seen.lock().len(), LOOKUP_PAGES_MAX);
        // the words a plan refuses with
        let s = session("authentik", 0.0);
        let e = Pusher::stopped(&s, Stop::Down("a next page already read".into()));
        assert_eq!((e.status, e.message.as_str()), (502, "Authentik did not answer as expected (a next page already read). Nothing more was created."));
    }

    /// Finding 4: every page is read on the approved host; a duplicate on a later page is a conflict; the lookup stops
    /// once two users match, and otherwise only at the real end of the pages.
    #[test]
    fn lookups_follow_every_page_on_the_approved_host() {
        let user = |pk: u64, email: &str| json!({ "pk": pk, "uuid": format!("u-{pk}"), "email": email });
        let r = rig("push-pages-authentik", vec![
            (200, json!({ "pagination": { "next": 2 }, "results": [user(1, "carol@acme.com"), user(9, "carol.x@acme.com")] }), None),
            (200, json!({ "pagination": { "next": 3 }, "results": [user(2, "CAROL@acme.com")] }), None),
        ]);
        let s = session("authentik", r.clock.now());
        let got = match r.pusher.lookup(&r.clock, &s, "carol@acme.com") {
            Ok(f) => f,
            Err(_) => panic!("the lookup answers"),
        };
        assert_eq!(push_matches("carol@acme.com", &got), ["u-1", "u-2"], "two exact matches across pages: a conflict");
        let paths: Vec<String> = r.seen.lock().iter().map(|x| x.1.clone()).collect();
        assert_eq!(paths, ["/api/v3/core/users/?email=carol%40acme.com", "/api/v3/core/users/?email=carol%40acme.com&page=2"], "stopped at two matches");
        let graph = |id: &str, mail: &str| json!({ "id": id, "mail": mail, "userPrincipalName": format!("{id}@acme.onmicrosoft.com") });
        let r = rig("push-pages-graph", vec![
            (200, json!({ "@odata.nextLink": "https://graph.microsoft.com/v1.0/users?$skiptoken=p2", "value": [graph("g-near", "dave.x@acme.com")] }), None),
            (200, json!({ "@odata.nextLink": null, "value": [graph("g-dave", "Dave@Acme.com")] }), None),
        ]);
        let s = session("entra", r.clock.now());
        let got = match r.pusher.lookup(&r.clock, &s, "dave@acme.com") {
            Ok(f) => f,
            Err(_) => panic!("the lookup answers"),
        };
        assert_eq!(push_matches("dave@acme.com", &got), ["g-dave"], "found on page 2, the last page");
        let seen = r.seen.lock().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].1, "/v1.0/users?$skiptoken=p2");
        assert!(seen.iter().all(|x| x.2.iter().any(|(k, v)| k == "Authorization" && v == "Bearer tok")));
    }

    /// Finding 5: a 429 is waited out for as long as each carries a `Retry-After` (seconds or an HTTP date, at most
    /// 300 seconds each) within the credential's life; a 429 without one, or past the life, stops.
    #[test]
    fn throttling_is_waited_out_within_the_credential_life() {
        let now = 1_764_633_600.0;
        assert_eq!(retry_after_secs(" 7 ", now), Some(7));
        // `now` is Tuesday, December 2, 2025, 00:00:00 UTC
        assert_eq!(retry_after_secs("Tue, 02 Dec 2025 00:00:30 GMT", now), Some(30), "an HTTP date");
        assert_eq!(retry_after_secs("Mon, 01 Dec 2025 00:00:00 GMT", now), Some(0), "a past date");
        assert_eq!(retry_after_secs("soon", now), None);
        assert_eq!(retry_after_secs("Tue, 02 Dec 2025 00:00:30 UTC", now), None);
        let empty = json!({ "results": [] });
        let mut answers: Vec<(u16, Value, Option<&str>)> = vec![(429, json!({}), Some("2")); 6];
        answers.push((429, json!({}), Some("Tue, 02 Dec 2025 00:10:00 GMT")));
        answers.push((200, empty.clone(), None));
        let r = rig("push-429", answers);
        let s = session("authentik", r.clock.now());
        assert!(r.pusher.lookup(&r.clock, &s, "bob@acme.com").is_ok(), "seven 429s, then the answer");
        let mut want = vec![Duration::from_secs(2); 6];
        want.push(Duration::from_secs(300));
        assert_eq!(*r.waits.lock(), want, "each wait at most 300 seconds");
        // without Retry-After: stops at once
        let r = rig("push-429-bare", vec![(429, json!({}), None)]);
        let s = session("authentik", r.clock.now());
        assert!(matches!(r.pusher.lookup(&r.clock, &s, "bob@acme.com"), Err(Stop::Down(w)) if w == "HTTP 429"));
        // a wait that would end past the credential's 60 minutes stops
        let r = rig("push-429-life", vec![(429, json!({}), Some("120")), (200, empty, None)]);
        let s = session("authentik", r.clock.now() - CREDENTIAL_LIFE + 60.0);
        assert!(matches!(r.pusher.lookup(&r.clock, &s, "bob@acme.com"), Err(Stop::Down(_))));
        assert!(r.waits.lock().is_empty());
    }

    /// Finding 9 end to end: a Graph create sends the GUID and a body with a 32-character password, never kept.
    #[test]
    fn a_graph_create_sends_a_guid_and_an_initial_password() {
        let r = rig("push-graph-create", vec![(201, json!({ "id": "g-new" }), None)]);
        let s = session("entra", r.clock.now());
        let row = json!({ "username": "bob", "email": "bob@acme.com", "name": "Bob Brown", "state": "create", "idp_id": "" });
        let rid = "1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f";
        assert!(matches!(&r.pusher.create(&r.clock, &s, &row, rid), Got::Ok(v) if v["id"] == "g-new"));
        let seen = r.seen.lock().clone();
        assert_eq!((seen[0].0.as_str(), seen[0].1.as_str()), ("POST", "/v1.0/users"));
        assert!(seen[0].2.iter().any(|(k, v)| k == "client-request-id" && v == "1c2d3e4f-5a6b-7c8d-9e0f-1a2b3c4d5e6f"));
    }

    /// A ledger kept in memory for the live check: every `console_log` line in order; open intents are the intents
    /// with no outcome for their `request_id`.
    struct LiveLedger(Mutex<Vec<(String, Value)>>);

    impl PushLedger for LiveLedger {
        fn record(&self, event: &str, detail: &Value) -> Result<(), Refusal> {
            self.0.lock().push((event.to_owned(), detail.clone()));
            Ok(())
        }
        fn open_intents(&self, org: &str, provider: &str) -> Result<Vec<Obj>, Refusal> {
            let lines = self.0.lock();
            let closed: BTreeSet<String> = lines.iter().filter(|(e, _)| e != op::PUSH_INTENT).filter_map(|(_, d)| d["request_id"].as_str().map(str::to_owned)).collect();
            Ok(lines
                .iter()
                .filter(|(e, d)| e == op::PUSH_INTENT && d["org"] == org && d["provider"] == provider && !closed.contains(d["request_id"].as_str().unwrap_or("")))
                .filter_map(|(_, d)| d.as_object().cloned())
                .collect())
        }
        fn audit(&self, _by: &str, _target: &str, _result: &'static str, _detail: Value) {}
        fn log(&self, event: &str, why: &str) {
            eprintln!("log {event}: {why}");
        }
        fn now(&self) -> f64 {
            crate::meet_json::now()
        }
    }

    /// G-IC-PUSH-<kind> against a real IdP (docs/identity/idp-lab.md; `tools/idlab/push_lab.py tokens` writes the
    /// config): `LUCID_LIVE_PUSH=<config> cargo test --bin lucid-relay live_push -- --ignored --nocapture`.
    /// Config accounts: [0] exists at the IdP, [1] and [2] are new (the run creates them), [3] is new (the crash).
    /// dry-run: two plans in a row both say `create` for the new rows (the first wrote nothing); run: exactly the
    /// planned rows are created, each intent recorded before its create; crash: a run that ends right after the
    /// IdP's create leaves one open intent, and a new console on the same state folder closes it at its next plan
    /// as found (`reconciled: true`), one intent and one create in the ledger. Prints the evidence as JSON.
    #[test]
    #[ignore]
    fn live_push() {
        let Ok(path) = std::env::var("LUCID_LIVE_PUSH") else { panic!("set LUCID_LIVE_PUSH to a push_lab.py config") };
        let cfg: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let s = |k: &str| cfg[k].as_str().unwrap().to_owned();
        let kind = s("kind");
        let target = Target { org: "lab".into(), provider: format!("{kind}-lab"), kind: kind.clone(), idp: s("idp"), host: s("host"), port: cfg["port"].as_u64().unwrap() as u16 };
        let domains: Vec<String> = cfg["verified_domains"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_owned).collect();
        let all: Vec<PlanAccount> = cfg["accounts"].as_array().unwrap().iter().map(account).collect();
        let token = || Secret::copied(&std::fs::read_to_string(cfg["token_file"].as_str().unwrap()).unwrap()).checked().expect("the token file holds a token");
        let dir = PathBuf::from(s("state_dir"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ledger = LiveLedger(Mutex::new(Vec::new()));
        let rows = |p: &Value| -> Vec<(String, String)> { p["plan"]["rows"].as_array().unwrap().iter().map(|r| (r["email"].as_str().unwrap().to_owned(), r["state"].as_str().unwrap().to_owned())).collect() };
        let state_of = |p: &Value, email: &str| rows(p).into_iter().find(|(e, _)| e == email).map(|(_, st)| st).unwrap_or_default();

        // dry-run
        let pusher = Pusher::new(&dir, Box::new(Https::default()), None);
        let first = pusher.plan(&ledger, target.clone(), token(), &all[..3], Some(domains.clone()), "lab-admin").unwrap_or_else(|r| panic!("plan: {}", r.message));
        let again = pusher.plan(&ledger, target.clone(), token(), &all[..3], Some(domains.clone()), "lab-admin").unwrap_or_else(|r| panic!("plan again: {}", r.message));
        assert_eq!(state_of(&first, &all[0].email), "exists", "{first}");
        for a in &all[1..3] {
            assert_eq!(state_of(&first, &a.email), "create", "{first}");
            assert_eq!(state_of(&again, &a.email), "create", "the first plan wrote nothing: {again}");
        }
        assert!(ledger.0.lock().is_empty(), "a plan records nothing");

        // run
        let sha = again["plan_sha256"].as_str().unwrap().to_owned();
        let done = pusher.run(&ledger, &target.org, &target.provider, &sha, "lab-admin").unwrap_or_else(|r| panic!("run: {}", r.message));
        assert_eq!((done["created"].as_u64(), done["failed"].as_u64(), done["conflicts"].as_u64()), (Some(2), Some(0), Some(0)), "{done}");
        let lines = ledger.0.lock().clone();
        assert_eq!(lines.len(), 4, "{lines:?}");
        for pair in lines.chunks(2) {
            assert_eq!((pair[0].0.as_str(), pair[1].0.as_str()), (op::PUSH_INTENT, op::PUSH_CREATE));
            assert_eq!(pair[0].1["request_id"], pair[1].1["request_id"]);
        }
        let after = pusher.plan(&ledger, target.clone(), token(), &all[..3], Some(domains.clone()), "lab-admin").unwrap_or_else(|r| panic!("plan after: {}", r.message));
        for a in &all[1..3] {
            assert_eq!(state_of(&after, &a.email), "exists", "{after}");
        }

        // crash
        let crash = [all[3].clone()];
        let p = pusher.plan(&ledger, target.clone(), token(), &crash, Some(domains.clone()), "lab-admin").unwrap_or_else(|r| panic!("plan crash: {}", r.message));
        *pusher.fault.lock() = Some("after_create");
        let cut = pusher.run(&ledger, &target.org, &target.provider, p["plan_sha256"].as_str().unwrap(), "lab-admin");
        assert!(cut.is_err(), "the fault ends the run");
        assert_eq!(ledger.open_intents(&target.org, &target.provider).unwrap().len(), 1);
        assert_eq!(pusher.outbox_open(&target.org, &target.provider), 1);
        drop(pusher);
        let restarted = Pusher::new(&dir, Box::new(Https::default()), None);
        let healed = restarted.plan(&ledger, target.clone(), token(), &crash, Some(domains.clone()), "lab-admin").unwrap_or_else(|r| panic!("plan after the crash: {}", r.message));
        assert_eq!(healed["reconciled"].as_u64(), Some(1), "{healed}");
        assert_eq!(state_of(&healed, &all[3].email), "exists", "{healed}");
        assert!(ledger.open_intents(&target.org, &target.provider).unwrap().is_empty());
        assert_eq!(restarted.outbox_open(&target.org, &target.provider), 0);
        let lines = ledger.0.lock().clone();
        let crash_lines: Vec<&(String, Value)> = lines.iter().filter(|(_, d)| d["principal"] == all[3].email.as_str()).collect();
        assert_eq!(crash_lines.len(), 2, "{crash_lines:?}");
        assert_eq!((crash_lines[0].0.as_str(), crash_lines[1].0.as_str()), (op::PUSH_INTENT, op::PUSH_CREATE));
        assert_eq!(crash_lines[1].1["reconciled"], json!(true));

        let evidence = json!({
            "kind": kind, "host": target.host,
            "dry_run": { "first": rows(&first), "again": rows(&again) },
            "run": { "created": done["created"], "words": done["words"], "ledger": lines.iter().take(4).map(|(e, d)| json!({ "event": e, "principal": d["principal"], "idp_id": d.get("idp_id"), "request_id": d["request_id"] })).collect::<Vec<_>>() },
            "crash": crash_lines.iter().map(|(e, d)| json!({ "event": e, "principal": d["principal"], "idp_id": d.get("idp_id"), "reconciled": d.get("reconciled") })).collect::<Vec<_>>(),
        });
        println!("LIVE_PUSH_EVIDENCE {}", crate::meet_json::dumps_compact(&evidence));
    }
}
