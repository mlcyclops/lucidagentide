//! IC-1a (MeetingHubaddon docs/identity/contract-ic1.md, revision 3): the Admin Console's part of moving an org from
//! Lucid Meet password accounts to an identity provider. The merge ticket (T) the console checks and the password
//! proof (P) it signs with its Meet device key (3.3, 3.4, 3.4.1); the org policy's `identity_cutover` as the console
//! reads it (6.1); the signed directory pages and merge results it checks (5.2, 5.6); the preview and review list
//! (5.3); the account set (8.2); the account export (7.1, 7.2). Pure functions: `console_accounts` calls them with
//! its state, its relay and its clock. The console never binds anything itself (2).

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Map, Value};

use crate::codec::sha256_hex;
use crate::meet_json::{as_int, b64_strict, dumps, printable, string_text};
use crate::meet_org_policy::{self as op, IdentityProvider, SignerTerms};
use crate::meet_x509::{ecdsa_sha256_verified, Cert, Crl};

type Obj = Map<String, Value>;

// ── Limits (3.4.1, 5.2, 5.6, 7.1, 8.2) ──────────────────────────────────────────────────────────────────────

/// 3.4.1: the clock skew every verifier of T and P allows.
pub const SKEW: i64 = 300;
/// 3.4.1: the longest lifetime of a merge ticket.
pub const TICKET_LIFE_MAX: i64 = 300;
/// 3.3, 3.4.1: the longest lifetime of a password proof (the console makes every proof this long).
pub const PROOF_LIFE_MAX: i64 = 120;
/// 3.4.1: times are JSON integers from 0 to 2^53 minus 1.
const TIME_MAX: i64 = (1i64 << 53) - 1;
/// 5.6: rows per merge request.
pub const REQUEST_ROWS_MAX: usize = 500;
/// 7.1 and 8.2: the ID-1 bound on accounts exported or listed in one account set.
pub const ACCOUNTS_MAX: usize = 20_000;
/// D8: unmerged password hashes are deleted this long after the cutover's end.
pub const HASH_KEEP_AFTER_END: i64 = 30 * 86400;

const TICKET_LABEL: &str = "lucid-meet-merge-ticket-v1";
const PROOF_LABEL: &str = "lucid-meet-password-proof-v1";
const ACCOUNT_SET_LABEL: &str = "lucid-meet-account-set-v1";
pub const ACCOUNT_SET_TYP: &str = "lucid-meet-account-set-v1";
const TICKET_KEYS: [&str; 11] = ["v", "req", "org", "provider", "iss", "sub", "principal", "idp_email", "nonce", "issued_at", "expires_at"];
const PROOF_KEYS: [&str; 13] =
    ["v", "org", "principal", "provider", "iss", "sub", "req", "nonce", "ticket_sha256", "console_device", "console_spki_sha256", "issued_at", "expires_at"];
const RESULT_STATES: [&str; 4] = ["bound", "waiting", "held", "refused"];

// ── Words (exact, contract 3.4.1, 3.5, 4.3, 4.6, 4.7, 5.3 to 5.5, 6.2 to 6.4, 7.1, 7.2, 8.2) ─────────────────────

/// 3.5 step 1 with the shared `FEATURE_DISABLED` sentence of `shared/meet_org_policy.py`.
pub const FEATURE_DISABLED: &str = "Connecting accounts to an identity provider is not enabled in this Lucid release; nothing was signed";
pub const GATE_MERGE: &str = "G-IC-MERGE";
pub const TICKET_STALE: &str = "This connection request is not valid any more. Start again.";
pub const KEY_NOT_APPROVED: &str = "The account console's key is not the one <org> approved. Ask your administrator.";
pub const KEY_NOT_YET: &str = "This console's key is not yet approved by <org>. An administrator must approve it in Lucid Meet, Admin, Organization.";
pub const OTHER_PERSON: &str = "This sign-in is for another person than this Lucid account. Sign in with your own <org> account.";
pub const PROOF_MERGED: &str = "This account is already connected to <org> sign-in. Sign in with <org>.";
pub const SIGNIN_MERGED: &str = "This account is connected to <org> sign-in. Sign in with <org>.";
pub const NOT_MOVING: &str = "<org> is not moving to <idp> sign-in right now.";
pub const ENDED: &str = "Password sign-in ended on <date>. Sign in with <org>.";
pub const INVITE_REFUSED: &str = "<org> is moving to <idp> sign-in. Add new people in <idp>; they join with <org> sign-in.";
pub const SET_UNREACHABLE: &str = "Lucid cannot finish setting up your account right now. Try again in a few minutes.";
pub const WINDOW_LINE: &str = "Connected: <connected> of <total>. <left> not connected. Password sign-in ends on <date>.";
pub const ENDED_LINE: &str = "Password sign-in ended. These <n> people cannot sign in until you connect them or add them to <idp>.";
pub const PREVIEW_HEAD: &str = "<ready> ready, <review> need review, <admins> administrators. Nothing changes until you approve.";
pub const PREVIEW_APPROVE: &str = "Approve <ready> connections";
pub const SAME_EMAIL: &str = "Same email";
pub const CONNECTED_ON: &str = "Connected <date>";
pub const NO_ACCOUNT: &str = "No <idp> account has this email";
pub const NOT_CONFIRMED: &str = "<idp> has not confirmed this email";
pub const TWO_ACCOUNTS: &str = "Two <idp> accounts have this email";
pub const OUTSIDE_DOMAINS: &str = "Outside <org>'s verified domains";
pub const TURNED_OFF: &str = "The <idp> account is turned off";
pub const OTHER_IDP_ACCOUNT: &str = "Already connected to another <idp> account";
pub const OTHER_LUCID_PERSON: &str = "The <idp> account is connected to another Lucid person";
pub const NEEDS_SECOND_ADMIN: &str = "Needs a second administrator";
pub const JOINS_WITH_SSO: &str = "Joins with <org> sign-in";
pub const PREVIEW_CHANGED: &str = "The list changed since you reviewed it. Review it again; nothing was sent.";
pub const NO_DIRECTORY: &str = "<idp> has not sent a directory list that this console can check yet. Try again after the next directory read.";
pub const NOT_CHECKED: &str = "Not yet checked with <idp>";
pub const PASSWORD_COLUMN: &str = "Microsoft requires an initial password for each new user. Lucid never exports passwords. Fill that column in Entra, or use Push.";
pub const NO_SUCH_FORMAT: &str = "Choose one of the export formats.";
pub const NO_SUCH_WHICH: &str = "Export the accounts that are not connected (unmerged) or all of them (all).";

/// Every `<placeholder>` of `template` replaced.
pub fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(template.to_owned(), |t, (k, v)| t.replace(k, v))
}

/// A count as the 5.3 header writes it ("1,240").
pub fn count_words(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn hex_ok(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An object with exactly these keys.
fn exact<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Obj> {
    v.as_object().filter(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

/// An object with every key of `required` and nothing outside `allowed`.
fn shaped<'a>(v: &'a Value, required: &[&str], allowed: &[&str]) -> Option<&'a Obj> {
    v.as_object().filter(|o| required.iter().all(|k| o.contains_key(*k)) && o.keys().all(|k| allowed.contains(&k.as_str())))
}

fn text_of(o: &Obj, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty() && s.chars().count() <= 512 && printable(s)).map(str::to_owned)
}

// ── Times (3.4.1) ───────────────────────────────────────────────────────────────────────────────────────────

/// A JSON integer (never a boolean, a float or a string) from 0 to 2^53 minus 1.
pub fn time_of(v: Option<&Value>) -> Option<i64> {
    as_int(v).filter(|t| (0..=TIME_MAX).contains(t))
}

/// `issued_at` and `expires_at` of T or P at `now`: integers, not issued in the future (beyond the skew), a positive
/// lifetime of at most `life_max` seconds, not expired.
pub fn times_ok(o: &Obj, now: i64, life_max: i64) -> bool {
    let (Some(issued), Some(expires)) = (time_of(o.get("issued_at")), time_of(o.get("expires_at"))) else { return false };
    issued <= now + SKEW && issued < expires && expires - issued <= life_max && now <= expires
}

/// P inside T: `ticket.issued_at - skew <= p.issued_at` and `p.expires_at <= ticket.expires_at + 120`.
pub fn proof_inside_ticket(p: &Obj, t: &Obj) -> bool {
    match (time_of(p.get("issued_at")), time_of(p.get("expires_at")), time_of(t.get("issued_at")), time_of(t.get("expires_at"))) {
        (Some(pi), Some(pe), Some(ti), Some(te)) => ti - SKEW <= pi && pe <= te + PROOF_LIFE_MAX,
        _ => false,
    }
}

/// Every 3.4.1 rule of P as the SSO service and the signer apply them (the console checks each proof it makes).
pub fn proof_times_ok(p: &Obj, ticket: &Obj, now: i64) -> bool {
    times_ok(p, now, PROOF_LIFE_MAX) && proof_inside_ticket(p, ticket)
}

// ── Byte layouts (3.4, 8.2) ─────────────────────────────────────────────────────────────────────────────────

fn labeled(label: &str, v: &Value) -> Option<Vec<u8>> {
    op::canonical_json(v).ok().map(|j| op::lp(&[label.as_bytes(), &j]))
}

/// T: `lp("lucid-meet-merge-ticket-v1", canonical_json(ticket))`; None when CE-1 refuses the object.
pub fn merge_ticket_bytes(ticket: &Value) -> Option<Vec<u8>> {
    labeled(TICKET_LABEL, ticket)
}

/// P: `lp("lucid-meet-password-proof-v1", canonical_json(proof))`.
pub fn password_proof_bytes(proof: &Value) -> Option<Vec<u8>> {
    labeled(PROOF_LABEL, proof)
}

/// 8.2: `lp("lucid-meet-account-set-v1", canonical_json(set))`.
pub fn account_set_bytes(set: &Value) -> Option<Vec<u8>> {
    labeled(ACCOUNT_SET_LABEL, set)
}

/// `SHA-256(lp(iss, sub))` (hex), the `csr_hash` of a merge approval (3.5 step 6, 5.5).
pub fn pair_sha256(iss: &str, sub: &str) -> String {
    sha256_hex(&op::lp(&[iss.as_bytes(), sub.as_bytes()]))
}

// ── The SSO service's certificate (3.3, 5.2, 5.6) ───────────────────────────────────────────────────────────

/// What a signature of the SSO service is checked under: the console's pinned Meet root, its CRL when the console
/// holds the root's, and the console's clock.
pub struct Trust<'a> {
    pub root: &'a Cert,
    pub crl: Option<&'a Crl>,
    pub now: i64,
}

/// Every certificate of a PEM text, None when one does not read.
fn certs_of(pem: &str) -> Option<Vec<Cert>> {
    crate::meet_x509::pem_blocks(pem.as_bytes(), "CERTIFICATE").into_iter().map(|(_, der)| Cert::from_der(&der)).collect()
}

/// The registered SSO service of `entry`: a certificate of kind `urn:lucid-meet:sso` naming `org`, P-256, chaining to
/// the root (directly or through one intermediate of `chain`), valid now, not in the root's CRL, its serial the
/// registry entry's `sso_serial`.
fn sso_cert_ok(cert: &Cert, chain: &[Cert], trust: &Trust, org: &str, entry: &IdentityProvider) -> bool {
    let Ok((kind, orgs)) = crate::meet_hub::pc::cert_kind(&cert.names.uris) else { return false };
    let serial = crate::meet::serial(&cert.serial);
    kind == "sso"
        && orgs.iter().any(|o| o == org)
        && crate::fleet_x509::is_p256_spki(&cert.spki)
        && cert.verify_chain(chain, trust.root, trust.now)
        && !entry.sso_serial.is_empty()
        && serial == crate::meet::serial(&entry.sso_serial)
        && !trust.crl.is_some_and(|c| c.serials.iter().any(|s| crate::meet::serial(s) == serial))
}

/// `sig` (standard base64 DER) over `data` by the SSO certificate `cert_pem` (with `chain_pem` intermediates).
fn sso_signed(cert_pem: &str, chain_pem: &str, sig: &Value, data: &[u8], trust: &Trust, org: &str, entry: &IdentityProvider) -> bool {
    let (Some(mut certs), Some(chain)) = (certs_of(cert_pem), certs_of(chain_pem)) else { return false };
    if certs.is_empty() {
        return false;
    }
    let cert = certs.remove(0);
    let chain: Vec<Cert> = certs.into_iter().chain(chain).collect();
    let Some(sig) = sig.as_str().and_then(b64_strict) else { return false };
    sso_cert_ok(&cert, &chain, trust, org, entry) && ecdsa_sha256_verified(&cert.spki, data, &sig)
}

// ── The merge ticket (3.3 step 2, 4.3) ──────────────────────────────────────────────────────────────────────

/// A verified merge ticket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub req: String,
    pub org: String,
    pub provider: String,
    pub iss: String,
    pub sub: String,
    pub principal: String,
    pub idp_email: String,
    pub nonce: String,
    /// The T object as signed (P-inside-T is checked against it).
    pub ticket: Obj,
    /// Hex SHA-256 of the T bytes.
    pub sha256: String,
}

/// 4.3 row 2: `{ticket, sig, chain}`: the T object with exactly its fields, `v` 1, a 32-hex nonce, a lower-case
/// principal, every T time rule of 3.4.1; `org` and `provider` a registry entry whose `iss` is the ticket's; the
/// signature by that entry's SSO service (`chain`: its certificate first, then any intermediate). None for anything
/// else (the console answers `TICKET_STALE`).
pub fn verify_ticket(wire: &Value, trust: &Trust, terms: &SignerTerms) -> Option<Ticket> {
    let w = exact(wire, &["ticket", "sig", "chain"])?;
    let t = exact(&w["ticket"], &TICKET_KEYS)?;
    if !matches!(t.get("v"), Some(Value::Number(n)) if !n.is_f64() && n.as_i64() == Some(1)) {
        return None;
    }
    let out = Ticket {
        req: text_of(t, "req")?,
        org: text_of(t, "org")?,
        provider: text_of(t, "provider")?,
        iss: text_of(t, "iss")?,
        sub: text_of(t, "sub")?,
        principal: text_of(t, "principal")?,
        idp_email: text_of(t, "idp_email")?,
        nonce: text_of(t, "nonce")?,
        ticket: t.clone(),
        sha256: String::new(),
    };
    if !hex_ok(&out.nonce, 32) || op::split_principal(&out.principal).is_err() || !times_ok(t, trust.now, TICKET_LIFE_MAX) {
        return None;
    }
    let entry = terms.provider(&out.org, &out.provider).filter(|e| e.iss == out.iss)?;
    let data = merge_ticket_bytes(&w["ticket"])?;
    if !sso_signed(w["chain"].as_str()?, "", &w["sig"], &data, trust, &out.org, entry) {
        return None;
    }
    Some(Ticket { sha256: sha256_hex(&data), ..out })
}

// ── The console's own key and the password proof (3.3 steps 3, 4.3) ─────────────────────────────────────────

/// A Meet device certificate as `identity_cutover.password_console` names one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleKey {
    pub principal: String,
    /// `urn:lucid-meet:device:<16 hex>`.
    pub device: String,
    /// Lower-case hex SHA-256 of the SubjectPublicKeyInfo DER.
    pub spki_sha256: String,
}

impl ConsoleKey {
    /// The console's own certificate as `principal` (the console's Meet address, which the certificate must carry).
    pub fn of_cert(cert: &Cert, principal: &str) -> ConsoleKey {
        let id = crate::meet::uri_value(&cert.names.uris, crate::meet::DEVICE_URI_PREFIX);
        let carries = cert.names.emails.iter().any(|e| e.eq_ignore_ascii_case(principal));
        ConsoleKey {
            principal: if carries { principal.to_lowercase() } else { String::new() },
            device: if id.is_empty() { String::new() } else { format!("{}{id}", crate::meet::DEVICE_URI_PREFIX) },
            spki_sha256: sha256_hex(&cert.spki),
        }
    }
}

/// 3.4 P for a verified ticket, issued at `now` and living `PROOF_LIFE_MAX` seconds.
pub fn proof_for(t: &Ticket, console: &ConsoleKey, now: i64) -> Value {
    json!({
        "v": 1, "org": t.org, "principal": t.principal, "provider": t.provider, "iss": t.iss, "sub": t.sub, "req": t.req,
        "nonce": t.nonce, "ticket_sha256": t.sha256, "console_device": console.device, "console_spki_sha256": console.spki_sha256,
        "issued_at": now, "expires_at": now + PROOF_LIFE_MAX,
    })
}

/// P's shape: exactly its 13 fields, `v` 1.
pub fn proof_shape_ok(p: &Value) -> bool {
    exact(p, &PROOF_KEYS).is_some_and(|o| matches!(o.get("v"), Some(Value::Number(n)) if !n.is_f64() && n.as_i64() == Some(1)))
}

// ── The cutover (6.1) ───────────────────────────────────────────────────────────────────────────────────────

/// `identity_cutover` of a verified org policy (the relay's and the signer's `check_cutover` refused every other
/// shape before the policy reached the console; the console still reads it strictly).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cutover {
    pub providers: Vec<String>,
    pub start: i64,
    pub end: i64,
    pub console: ConsoleKey,
}

impl Cutover {
    pub fn of(policy: &Obj) -> Option<Cutover> {
        let c = exact(policy.get("identity_cutover")?, &["v", "providers", "start", "end", "password_console"])?;
        if as_int(c.get("v")) != Some(1) {
            return None;
        }
        let providers: Vec<String> = c["providers"].as_array()?.iter().map(|p| p.as_str().map(str::to_owned)).collect::<Option<_>>()?;
        let pc = exact(&c["password_console"], &["principal", "device", "spki_sha256"])?;
        let field = |k: &str| pc.get(k).and_then(Value::as_str).map(str::to_owned);
        let (start, end) = (time_of(c.get("start"))?, time_of(c.get("end"))?);
        if providers.is_empty() || start >= end {
            return None;
        }
        Some(Cutover { providers, start, end, console: ConsoleKey { principal: field("principal")?, device: field("device")?, spki_sha256: field("spki_sha256")? } })
    }

    pub fn started(&self, now: i64) -> bool {
        now >= self.start
    }

    pub fn ended(&self, now: i64) -> bool {
        now >= self.end
    }

    pub fn names(&self, provider: &str) -> bool {
        self.providers.iter().any(|p| p == provider)
    }

    /// `<idp>` for the cutover's providers (their names, each once, joined with "or").
    pub fn idp_words(&self, terms: Option<&SignerTerms>, org: &str) -> String {
        let mut names: Vec<&str> = Vec::new();
        for p in &self.providers {
            let kind = terms.and_then(|t| t.provider(org, p)).map(|e| e.kind.as_str()).unwrap_or("");
            let name = op::kind_name(kind);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(" or ")
    }
}

// ── The directory snapshot (5.2) ────────────────────────────────────────────────────────────────────────────

/// One IdP user of a directory page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirUser {
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
    pub name: String,
    pub active: bool,
}

/// Every page of one snapshot, verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Directory {
    pub snapshot: String,
    pub read_at: i64,
    pub verified_domains: Vec<String>,
    pub users: Vec<DirUser>,
}

/// One D wire `{page, sig, cert_pem, chain_pem?}` of `(org, provider)`: the page's 5.2 rules, the signature over D by
/// the registered SSO service. The page object, or None.
pub fn verify_page<'a>(wire: &'a Value, trust: &Trust, terms: &SignerTerms, org: &str, provider: &str) -> Option<&'a Obj> {
    let w = shaped(wire, &["page", "sig", "cert_pem"], &["page", "sig", "cert_pem", "chain_pem"])?;
    let page = &w["page"];
    op::check_directory_page(page).ok()?;
    let p = page.as_object()?;
    if p.get("org").and_then(Value::as_str) != Some(org) || p.get("provider").and_then(Value::as_str) != Some(provider) {
        return None;
    }
    let entry = terms.provider(org, provider)?;
    let data = op::merge_directory_bytes(page).ok()?;
    let chain = w.get("chain_pem").and_then(Value::as_str).unwrap_or("");
    sso_signed(w["cert_pem"].as_str()?, chain, &w["sig"], &data, trust, org, entry).then_some(p)
}

/// The snapshot from its pages in order (page 1 to `pages`, one snapshot, the same `read_at`, `pages` and
/// `verified_domains` on each, every `sub` once); None when any page fails.
pub fn directory_of(wires: &[Value], trust: &Trust, terms: &SignerTerms, org: &str, provider: &str) -> Option<Directory> {
    let mut out: Option<Directory> = None;
    let mut subs = BTreeSet::new();
    for (i, wire) in wires.iter().enumerate() {
        let p = verify_page(wire, trust, terms, org, provider)?;
        let snapshot = p.get("snapshot").and_then(Value::as_str)?.to_owned();
        let read_at = as_int(p.get("read_at"))?;
        let pages = as_int(p.get("pages"))?;
        let domains: Vec<String> = p.get("verified_domains")?.as_array()?.iter().filter_map(|d| d.as_str().map(str::to_owned)).collect();
        if as_int(p.get("page")) != Some(i as i64 + 1) || pages != wires.len() as i64 {
            return None;
        }
        let dir = out.get_or_insert_with(|| Directory { snapshot: snapshot.clone(), read_at, verified_domains: domains.clone(), users: Vec::new() });
        if dir.snapshot != snapshot || dir.read_at != read_at || dir.verified_domains != domains {
            return None;
        }
        for u in p.get("users")?.as_array()? {
            let sub = u.get("sub")?.as_str()?.to_owned();
            if !subs.insert(sub.clone()) {
                return None;
            }
            dir.users.push(DirUser {
                sub,
                email: u.get("email")?.as_str()?.to_lowercase(),
                email_verified: u.get("email_verified")?.as_bool()?,
                name: u.get("name")?.as_str()?.to_owned(),
                active: u.get("active")?.as_bool()?,
            });
        }
    }
    out
}

// ── Merge results (5.6) ─────────────────────────────────────────────────────────────────────────────────────

/// One row of a merge result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultRow {
    pub principal: String,
    pub sub: String,
    /// `bound`, `waiting`, `held` or `refused`.
    pub state: String,
    /// The 3.7 words of a refusal ("" otherwise).
    pub words: String,
    pub until: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeResult {
    pub provider: String,
    pub request_sha256: String,
    pub rows: Vec<ResultRow>,
}

/// One R wire `{result, sig, cert_pem, chain_pem?}` of `org`, signed by the SSO service registered for its provider.
pub fn verify_result(wire: &Value, trust: &Trust, terms: &SignerTerms, org: &str) -> Option<MergeResult> {
    let w = shaped(wire, &["result", "sig", "cert_pem"], &["result", "sig", "cert_pem", "chain_pem"])?;
    let r = exact(&w["result"], &["org", "provider", "request_sha256", "results"])?;
    let provider = text_of(r, "provider")?;
    let request_sha256 = text_of(r, "request_sha256")?;
    if r.get("org").and_then(Value::as_str) != Some(org) || !hex_ok(&request_sha256, 64) {
        return None;
    }
    let entry = terms.provider(org, &provider)?;
    let data = op::merge_result_bytes(&w["result"]).ok()?;
    let chain = w.get("chain_pem").and_then(Value::as_str).unwrap_or("");
    if !sso_signed(w["cert_pem"].as_str()?, chain, &w["sig"], &data, trust, org, entry) {
        return None;
    }
    let mut rows = Vec::new();
    for row in r["results"].as_array()? {
        let o = shaped(row, &["principal", "sub", "state"], &["principal", "sub", "state", "words", "until"])?;
        let state = text_of(o, "state").filter(|s| RESULT_STATES.contains(&s.as_str()))?;
        let words = match o.get("words") {
            None => String::new(),
            Some(v) => v.as_str().filter(|s| s.chars().count() <= 500 && printable(s))?.to_owned(),
        };
        let until = match o.get("until") {
            None => None,
            Some(v) => Some(time_of(Some(v))?),
        };
        rows.push(ResultRow { principal: text_of(o, "principal")?.to_lowercase(), sub: text_of(o, "sub")?, state, words, until });
    }
    Some(MergeResult { provider, request_sha256, rows })
}

/// 5.6: SHA-256 of `canonical_json` of a request row without `approval`.
pub fn row_sha256(row: &Value) -> Option<String> {
    let mut o = row.as_object()?.clone();
    o.remove("approval");
    op::canonical_json(&Value::Object(o)).ok().map(|j| sha256_hex(&j))
}

// ── Preview and review list (5.3) ───────────────────────────────────────────────────────────────────────────

/// A password account as the preview and the export see it (never its hash, failures, locks or invites).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub username: String,
    pub email: String,
    pub name: String,
    /// The account's `merged` row: (provider, sub, at).
    pub merged: Option<(String, String, i64)>,
}

/// One preview row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub username: String,
    pub email: String,
    pub name: String,
    pub sub: String,
    pub idp_email: String,
    pub idp_name: String,
    pub words: String,
}

impl Row {
    fn value(&self) -> Value {
        json!({ "username": self.username, "email": self.email, "name": self.name, "sub": self.sub, "idp_email": self.idp_email, "idp_name": self.idp_name, "words": self.words })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub ready: Vec<Row>,
    pub connected: Vec<Row>,
    pub review: Vec<Row>,
    pub admins: Vec<Row>,
    pub idp_only: Vec<Row>,
}

impl Preview {
    /// The page's sections, header and button words.
    pub fn value(&self, snapshot: &str) -> Value {
        let rows = |r: &[Row]| r.iter().map(Row::value).collect::<Vec<_>>();
        let (ready, review, admins) = (count_words(self.ready.len()), count_words(self.review.len()), count_words(self.admins.len()));
        json!({
            "snapshot": snapshot,
            "head": fill(PREVIEW_HEAD, &[("<ready>", &ready), ("<review>", &review), ("<admins>", &admins)]),
            "approve": fill(PREVIEW_APPROVE, &[("<ready>", &ready)]),
            "count": self.ready.len(), "admin_count": self.admins.len(),
            "ready": rows(&self.ready), "connected": rows(&self.connected), "review": rows(&self.review),
            "admins": rows(&self.admins), "idp_only": rows(&self.idp_only),
        })
    }
}

/// 5.3 from the org's password accounts and a verified snapshot of `provider`: ready (the same verified, active email
/// at a verified domain, both sides unconnected as far as the console's accounts show), connected, needs review (one
/// reason each), administrators (ready rows of privileged principals) and IdP accounts with no Lucid account.
pub fn preview(people: &[Person], dir: &Directory, provider: &str, idp: &str, org_label: &str, privileged: &dyn Fn(&str) -> bool) -> Preview {
    let mut by_email: HashMap<&str, Vec<&DirUser>> = HashMap::new();
    for u in &dir.users {
        by_email.entry(u.email.as_str()).or_default().push(u);
    }
    let taken: HashMap<&str, &str> = people.iter().filter_map(|p| p.merged.as_ref().filter(|m| m.0 == provider).map(|m| (m.1.as_str(), p.email.as_str()))).collect();
    let emails: BTreeSet<&str> = people.iter().map(|p| p.email.as_str()).collect();
    let words = |t: &str| fill(t, &[("<idp>", idp), ("<org>", org_label)]);
    let mut out = Preview::default();
    for p in people {
        let mut row = Row { username: p.username.clone(), email: p.email.clone(), name: p.name.clone(), sub: String::new(), idp_email: String::new(), idp_name: String::new(), words: String::new() };
        if let Some((prov, sub, at)) = &p.merged {
            if prov == provider {
                row.sub = sub.clone();
                row.words = fill(CONNECTED_ON, &[("<date>", &op::day_words(*at))]);
                out.connected.push(row);
            } else {
                row.words = words(OTHER_IDP_ACCOUNT);
                out.review.push(row);
            }
            continue;
        }
        let domain = p.email.rsplit_once('@').map(|(_, d)| d).unwrap_or("");
        let matches = by_email.get(p.email.as_str()).cloned().unwrap_or_default();
        if let [u] = matches.as_slice() {
            row.sub = u.sub.clone();
            row.idp_email = u.email.clone();
            row.idp_name = u.name.clone();
        }
        let reason = if !dir.verified_domains.iter().any(|d| d == domain) {
            Some(OUTSIDE_DOMAINS)
        } else if matches.is_empty() {
            Some(NO_ACCOUNT)
        } else if matches.len() > 1 {
            Some(TWO_ACCOUNTS)
        } else if !matches[0].email_verified {
            Some(NOT_CONFIRMED)
        } else if !matches[0].active {
            Some(TURNED_OFF)
        } else if taken.get(matches[0].sub.as_str()).is_some_and(|e| *e != p.email) {
            Some(OTHER_LUCID_PERSON)
        } else {
            None
        };
        match reason {
            Some(r) => {
                row.words = words(r);
                out.review.push(row);
            }
            None if privileged(&p.email) => {
                row.words = NEEDS_SECOND_ADMIN.to_owned();
                out.admins.push(row);
            }
            None => {
                row.words = SAME_EMAIL.to_owned();
                out.ready.push(row);
            }
        }
    }
    for u in dir.users.iter().filter(|u| !emails.contains(u.email.as_str())) {
        out.idp_only.push(Row { username: String::new(), email: String::new(), name: String::new(), sub: u.sub.clone(), idp_email: u.email.clone(), idp_name: u.name.clone(), words: words(JOINS_WITH_SSO) });
    }
    out
}

// ── The account set (8.2) ───────────────────────────────────────────────────────────────────────────────────

/// The set object (the console signs `account_set_bytes` of it): every principal once, sorted.
pub fn account_set(org: &str, version: u64, issued_at: i64, principals: &BTreeSet<String>) -> Value {
    json!({ "v": 1, "typ": ACCOUNT_SET_TYP, "org": org, "version": version, "issued_at": issued_at, "principals": principals.iter().collect::<Vec<_>>() })
}

// ── Export (7.1, 7.2) ───────────────────────────────────────────────────────────────────────────────────────

/// (format, the registry kind whose name is `<idp>`, file extension).
pub const EXPORT_FORMATS: [(&str, &str, &str); 8] = [
    ("entra-csv", "entra", "csv"),
    ("okta-csv", "okta", "csv"),
    ("google-csv", "google", "csv"),
    ("jumpcloud-csv", "jumpcloud", "csv"),
    ("authentik-yaml", "authentik", "yaml"),
    ("authentik-json", "authentik", "json"),
    ("keycloak-json", "keycloak", "json"),
    ("lucid-json", "", "json"),
];

const ENTRA_HEADER: &str = "Name [displayName] Required,User name [userPrincipalName] Required,Initial password [passwordProfile] Required,Block sign in (Yes/No) [accountEnabled] Required,First name [givenName],Last name [surname]";
const GOOGLE_HEADER: &str = "First Name [Required],Last Name [Required],Email Address [Required],Password [Required],Org Unit Path [Required]";

/// The release gate a format leaves `experimental` with (11).
pub fn export_gate(format: &str) -> String {
    format!("G-IC-EXPORT-{format}")
}

/// The formats as the page lists them: the 7.1 label while the format's gate is not verified, the 7.2 note.
pub fn export_formats(verified: &dyn Fn(&str) -> bool) -> Value {
    let list: Vec<Value> = EXPORT_FORMATS
        .iter()
        .map(|(format, kind, ext)| {
            let checked = verified(&export_gate(format));
            let label = if checked { String::new() } else { fill(NOT_CHECKED, &[("<idp>", op::kind_name(kind))]) };
            let note = if matches!(*format, "entra-csv" | "google-csv") { PASSWORD_COLUMN } else { "" };
            json!({ "format": format, "ext": ext, "checked": checked, "label": label, "note": note })
        })
        .collect();
    Value::Array(list)
}

/// (given, family): the first word (as `first_name` splits a name) and the rest.
pub fn split_name(name: &str) -> (String, String) {
    let mut words = name.split_whitespace();
    let given = words.next().unwrap_or("").to_owned();
    (given, words.collect::<Vec<_>>().join(" "))
}

/// One RFC 4180 cell; a cell starting with `=`, `+`, `-`, `@`, tab or carriage return gets a leading `'`.
pub fn csv_cell(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_owned() };
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

fn csv(first: Option<&str>, header: &str, rows: impl Iterator<Item = Vec<String>>) -> Vec<u8> {
    let mut out = String::new();
    if let Some(line) = first {
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(header);
    out.push_str("\r\n");
    for r in rows {
        out.push_str(&r.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

fn quoted(s: &str) -> String {
    let mut out = String::new();
    string_text(s, true, &mut out);
    out
}

/// The file of `format` for `people` (sorted by email, then username): only email, names and username; the bytes,
/// the content type and the extension. None for an unknown format.
pub fn export(format: &str, org: &str, people: &[(Person, bool)], exported_at: i64) -> Option<(Vec<u8>, &'static str, &'static str)> {
    let (_, _, ext) = EXPORT_FORMATS.iter().find(|f| f.0 == format)?;
    let mut list: Vec<&(Person, bool)> = people.iter().collect();
    list.sort_by(|a, b| (&a.0.email, &a.0.username).cmp(&(&b.0.email, &b.0.username)));
    let names = |p: &Person| split_name(&p.name);
    let json_file = |v: Value| format!("{}\n", dumps(&v)).into_bytes();
    let bytes = match format {
        "entra-csv" => csv(Some("version:v1.0"), ENTRA_HEADER, list.iter().map(|(p, _)| {
            let (g, f) = names(p);
            vec![p.name.clone(), p.email.clone(), String::new(), "No".into(), g, f]
        })),
        "okta-csv" => csv(None, "login,firstName,lastName,email", list.iter().map(|(p, _)| {
            let (g, f) = names(p);
            vec![p.email.clone(), g, f, p.email.clone()]
        })),
        "google-csv" => csv(None, GOOGLE_HEADER, list.iter().map(|(p, _)| {
            let (g, f) = names(p);
            vec![g, f, p.email.clone(), String::new(), "/".into()]
        })),
        "jumpcloud-csv" => csv(None, "username,email,firstname,lastname", list.iter().map(|(p, _)| {
            let (g, f) = names(p);
            vec![p.username.clone(), p.email.clone(), g, f]
        })),
        "authentik-yaml" => {
            let mut out = String::from("version: 1\n");
            if list.is_empty() {
                out.push_str("entries: []\n");
            } else {
                out.push_str("entries:\n");
            }
            for (p, _) in &list {
                out.push_str("- model: authentik_core.user\n  identifiers:\n");
                out.push_str(&format!("    username: {}\n  attrs:\n", quoted(&p.username)));
                out.push_str(&format!("    name: {}\n    email: {}\n    is_active: true\n", quoted(&p.name), quoted(&p.email)));
            }
            out.into_bytes()
        }
        "authentik-json" => json_file(Value::Array(list.iter().map(|(p, _)| json!({ "username": p.username, "name": p.name, "email": p.email, "is_active": true })).collect())),
        "keycloak-json" => json_file(json!({
            "ifResourceExists": "SKIP",
            "users": list.iter().map(|(p, _)| {
                let (g, f) = names(p);
                json!({ "username": p.username, "email": p.email, "firstName": g, "lastName": f, "enabled": true, "emailVerified": false })
            }).collect::<Vec<_>>(),
        })),
        _ => json_file(json!({
            "v": 1, "typ": "lucid-accounts-v1", "org": org, "exported_at": exported_at,
            "accounts": list.iter().map(|(p, merged)| {
                let (g, f) = names(p);
                json!({ "email": p.email, "name": p.name, "given": g, "family": f, "username": p.username, "merged": merged })
            }).collect::<Vec<_>>(),
        })),
    };
    let ctype = match *ext {
        "csv" => "text/csv; charset=utf-8",
        "yaml" => "application/yaml; charset=utf-8",
        _ => "application/json; charset=utf-8",
    };
    Some((bytes, ctype, *ext))
}

/// `lucid-accounts-<org>-<yyyy-mm-dd>-<format>.<ext>`.
pub fn export_name(org: &str, format: &str, ext: &str, now: i64) -> String {
    format!("lucid-accounts-{org}-{}-{format}.{ext}", crate::meet_json::iso_date(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet_x509::{verify_p256, Curve, Key};
    use crate::meet_x509::der_to_pem;

    fn vectors(name: &str) -> Value {
        let path = format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (copy it from MeetingHubaddon tests/vectors)"));
        serde_json::from_str(&text).unwrap()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn times_follow_3_4_1() {
        let o = |i: Value, e: Value| json!({ "issued_at": i, "expires_at": e }).as_object().cloned().unwrap();
        let now = 1_800_000_000;
        assert!(times_ok(&o(json!(now), json!(now + 120)), now, 120));
        assert!(times_ok(&o(json!(now + 300), json!(now + 301)), now, 120), "issued 300 s ahead is within the skew");
        assert!(!times_ok(&o(json!(now + 301), json!(now + 302)), now, 120), "301 s ahead is refused");
        assert!(!times_ok(&o(json!(now), json!(now + 121)), now, 120));
        assert!(!times_ok(&o(json!(now), json!(now)), now, 120), "zero length");
        assert!(!times_ok(&o(json!(now), json!(now - 1)), now, 120), "reversed");
        assert!(!times_ok(&o(json!(now - 200), json!(now - 100)), now, 120), "expired");
        for bad in [json!(1.5), json!("1800000000"), json!(true), json!(-1), json!(9_007_199_254_740_992u64), json!(u64::MAX)] {
            assert!(!times_ok(&o(bad.clone(), json!(now + 10)), now, 120), "{bad}");
            assert!(time_of(Some(&bad)).is_none(), "{bad}");
        }
        let t = o(json!(now), json!(now + 300));
        assert!(proof_inside_ticket(&o(json!(now - 300), json!(now - 200)), &t));
        assert!(!proof_inside_ticket(&o(json!(now - 301), json!(now - 200)), &t));
        assert!(!proof_inside_ticket(&o(json!(now + 400), json!(now + 421)), &t));
    }

    #[test]
    fn words_and_counts() {
        assert_eq!(count_words(0), "0");
        assert_eq!(count_words(999), "999");
        assert_eq!(count_words(1240), "1,240");
        assert_eq!(count_words(1_234_567), "1,234,567");
        assert_eq!(fill(ENDED, &[("<org>", "Acme"), ("<date>", "December 31, 2026")]), "Password sign-in ended on December 31, 2026. Sign in with Acme.");
        for w in [FEATURE_DISABLED, TICKET_STALE, KEY_NOT_APPROVED, KEY_NOT_YET, OTHER_PERSON, PROOF_MERGED, SIGNIN_MERGED, NOT_MOVING, ENDED, INVITE_REFUSED, SET_UNREACHABLE, PREVIEW_HEAD, PASSWORD_COLUMN] {
            assert!(!w.contains('\u{2014}') && !w.contains('\u{2013}'), "{w}");
        }
    }

    #[test]
    fn csv_cells_quote_and_defuse_formulas() {
        assert_eq!(csv_cell("plain"), "plain");
        assert_eq!(csv_cell("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(csv_cell("+1"), "'+1");
        assert_eq!(csv_cell("-x"), "'-x");
        assert_eq!(csv_cell("@me"), "'@me");
        assert_eq!(csv_cell("\tx"), "'\tx");
        assert_eq!(csv_cell("\rx"), "\"'\rx\"");
        assert_eq!(csv_cell("Lopez, John"), "\"Lopez, John\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell(""), "");
        assert_eq!(split_name("  Ana  María de la Cruz "), ("Ana".into(), "María de la Cruz".into()));
        assert_eq!(split_name(""), (String::new(), String::new()));
    }

    /// `tests/account_export_v1.json` (Rust console only): every 7.2 format for a fixed account set.
    #[test]
    fn account_export_vectors() {
        let v = vectors("account_export_v1.json");
        let people: Vec<(Person, bool)> = v["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (Person { username: a["username"].as_str().unwrap().into(), email: a["email"].as_str().unwrap().into(), name: a["name"].as_str().unwrap().into(), merged: None }, a["merged"].as_bool().unwrap()))
            .collect();
        let (org, at) = (v["org"].as_str().unwrap(), v["exported_at"].as_i64().unwrap());
        let cases = v["formats"].as_object().unwrap();
        assert_eq!(cases.len(), EXPORT_FORMATS.len());
        for (format, want) in cases {
            let (bytes, _, ext) = export(format, org, &people, at).unwrap();
            assert_eq!(String::from_utf8(bytes).unwrap(), want["text"].as_str().unwrap(), "{format}");
            assert_eq!(export_name(org, format, ext, at), want["file"].as_str().unwrap(), "{format}");
        }
        assert!(export("excel", org, &people, at).is_none());
        // nothing but email, names and username leaves the console
        for (format, _) in cases {
            let text = String::from_utf8(export(format, org, &people, at).unwrap().0).unwrap();
            assert!(!text.contains("pbkdf2") && !text.contains("failures") && !text.contains("locked_until"), "{format}");
        }
    }

    struct Fixture {
        root: Cert,
        terms: SignerTerms,
        sso_key: Key,
        sso_pem: String,
    }

    fn fixture() -> Fixture {
        let ca = crate::meet_tls::testpki::Ca::new("Lucid Meet CA");
        let k = crate::meet_tls::testpki::Key::new();
        let sso_der = ca.leaf(&[0x5a, 0x01], "sso", None, &["urn:lucid-meet:sso", "urn:lucid-meet:org:acme"], &k, true);
        let mut terms = SignerTerms::default();
        terms.identity_providers.push(IdentityProvider { org: "acme".into(), id: "authentik".into(), kind: "authentik".into(), iss: "https://lab.example/application/o/lucid/".into(), sso_serial: "5a01".into(), cloud: String::new() });
        Fixture { root: Cert::from_der(&ca.der).unwrap(), terms, sso_key: Key::from_pkcs8(Curve::P256, &k.pkcs8).unwrap(), sso_pem: der_to_pem(&sso_der) }
    }

    fn ticket_obj(now: i64) -> Value {
        json!({ "v": 1, "req": "r1", "org": "acme", "provider": "authentik", "iss": "https://lab.example/application/o/lucid/", "sub": "5f3c2a9e-8d1b-4c7a-9e2f-1a2b3c4d5e6f", "principal": "alice@acme.com", "idp_email": "alice@acme.com", "nonce": "0123456789abcdef0123456789abcdef", "issued_at": now, "expires_at": now + 300 })
    }

    fn wire(f: &Fixture, t: &Value) -> Value {
        // a ticket CE-1 cannot encode (a float time) has no T bytes to sign: it goes with an empty signature
        let sig = merge_ticket_bytes(t).map(|b| f.sso_key.sign(&b).unwrap()).unwrap_or_default();
        json!({ "ticket": t, "sig": crate::meet_json::b64(&sig), "chain": f.sso_pem })
    }

    #[test]
    fn tickets_need_the_registered_sso_service_and_every_time_rule() {
        let now = crate::meet_json::now() as i64;
        let f = fixture();
        let trust = Trust { root: &f.root, crl: None, now };
        let t = verify_ticket(&wire(&f, &ticket_obj(now)), &trust, &f.terms).unwrap();
        assert_eq!((t.principal.as_str(), t.sub.as_str()), ("alice@acme.com", "5f3c2a9e-8d1b-4c7a-9e2f-1a2b3c4d5e6f"));
        assert_eq!(t.sha256, sha256_hex(&merge_ticket_bytes(&ticket_obj(now)).unwrap()));
        // a field changed after signing, another provider, another issuer, a lifetime of 301, a float time
        let mut changed = wire(&f, &ticket_obj(now));
        changed["ticket"]["principal"] = json!("bob@acme.com");
        assert!(verify_ticket(&changed, &trust, &f.terms).is_none());
        for (k, v) in [("provider", json!("entra")), ("iss", json!("https://evil.example/")), ("expires_at", json!(now + 301)), ("issued_at", json!(now as f64)), ("nonce", json!("xyz"))] {
            let mut t = ticket_obj(now);
            t[k] = v;
            assert!(verify_ticket(&wire(&f, &t), &trust, &f.terms).is_none(), "{k}");
        }
        // another serial in the registry: not the registered service
        let mut terms = f.terms.clone();
        terms.identity_providers[0].sso_serial = "5a02".into();
        assert!(verify_ticket(&wire(&f, &ticket_obj(now)), &trust, &terms).is_none());
        // signed by a key the root never certified
        let mut forged = wire(&f, &ticket_obj(now));
        forged["sig"] = json!(crate::meet_json::b64(&Key::generate(Curve::P256).unwrap().sign(&merge_ticket_bytes(&ticket_obj(now)).unwrap()).unwrap()));
        assert!(verify_ticket(&forged, &trust, &f.terms).is_none());
        // an extra wire field
        let mut extra = wire(&f, &ticket_obj(now));
        extra["more"] = json!(1);
        assert!(verify_ticket(&extra, &trust, &f.terms).is_none());
    }

    #[test]
    fn the_proof_lives_120_seconds_inside_its_ticket() {
        let now = crate::meet_json::now() as i64;
        let f = fixture();
        let trust = Trust { root: &f.root, crl: None, now };
        let t = verify_ticket(&wire(&f, &ticket_obj(now)), &trust, &f.terms).unwrap();
        let console = ConsoleKey { principal: "console@acme.com".into(), device: "urn:lucid-meet:device:4b1e000000000001".into(), spki_sha256: "ab".repeat(32) };
        let p = proof_for(&t, &console, now);
        assert!(proof_shape_ok(&p));
        assert!(proof_times_ok(p.as_object().unwrap(), &t.ticket, now));
        assert_eq!(p["expires_at"].as_i64().unwrap() - p["issued_at"].as_i64().unwrap(), PROOF_LIFE_MAX);
        assert_eq!(p["ticket_sha256"], json!(t.sha256));
        let bytes = password_proof_bytes(&p).unwrap();
        assert!(bytes.starts_with(&[0, 0, 0, 28]) && bytes[4..32] == *b"lucid-meet-password-proof-v1");
    }

    /// `tests/password_proof_v1.json` (MeetingHubaddon `make_ic1_vectors.py`): T and P bytes, hashes and signatures,
    /// and the 3.4.1 verdict of every case at its `at`.
    #[test]
    fn password_proof_vectors() {
        let v = vectors("password_proof_v1.json");
        let root = Cert::from_pem(v["root_pem"].as_str().unwrap()).unwrap();
        let sso = Cert::from_pem(v["sso_cert_pem"].as_str().unwrap()).unwrap();
        let console = Cert::from_pem(v["console_cert_pem"].as_str().unwrap()).unwrap();
        let key_der = crate::meet_x509::pem_blocks(v["console_key_pem"].as_str().unwrap().as_bytes(), "PRIVATE KEY").remove(0).1;
        let key = Key::from_pkcs8(Curve::P256, &key_der).unwrap();
        assert_eq!(key.spki(), console.spki, "the console key is the certificate's");
        let (org, provider) = (v["org"].as_str().unwrap(), v["provider"].as_str().unwrap());
        for c in v["ticket_cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let bytes = merge_ticket_bytes(&c["ticket"]);
            if let Some(want) = c["t_bytes_hex"].as_str() {
                assert_eq!(hex(bytes.as_deref().unwrap()), want, "{name}");
                assert_eq!(sha256_hex(bytes.as_deref().unwrap()), c["t_sha256"].as_str().unwrap(), "{name}");
            }
            let at = c["at"].as_i64().unwrap();
            let mut ok = c["ticket"].as_object().is_some_and(|t| exact(&c["ticket"], &TICKET_KEYS).is_some() && times_ok(t, at, TICKET_LIFE_MAX));
            if let (Some(b), Some(sig)) = (bytes.as_deref(), c["sig"].as_str().and_then(b64_strict)) {
                ok &= ecdsa_sha256_verified(&sso.spki, b, &sig);
            }
            assert_eq!(ok, c["ok"].as_bool().unwrap(), "ticket {name}");
            if !ok {
                if let Some(w) = c.get("words").and_then(Value::as_str) {
                    assert!(w == TICKET_STALE || w == "This connection took too long. Start again.", "ticket {name}: {w}");
                }
            }
        }
        for c in v["proof_cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let bytes = password_proof_bytes(&c["proof"]);
            if let Some(want) = c["p_bytes_hex"].as_str() {
                assert_eq!(hex(bytes.as_deref().unwrap()), want, "{name}");
                assert_eq!(sha256_hex(bytes.as_deref().unwrap()), c["p_sha256"].as_str().unwrap(), "{name}");
            }
            let at = c["at"].as_i64().unwrap();
            let ticket = c["ticket"].as_object().cloned().unwrap_or_default();
            let mut ok = proof_shape_ok(&c["proof"]) && c["proof"].as_object().is_some_and(|p| proof_times_ok(p, &ticket, at));
            if let (Some(b), Some(sig)) = (bytes.as_deref(), c["sig"].as_str().and_then(b64_strict)) {
                ok &= verify_p256(&console.spki, b, &sig);
            }
            if ok {
                assert_eq!(c["proof"]["org"].as_str(), Some(org), "{name}");
                assert_eq!(c["proof"]["provider"].as_str(), Some(provider), "{name}");
            }
            assert_eq!(ok, c["ok"].as_bool().unwrap(), "proof {name}");
        }
        // the console's own P for the first good ticket verifies with its key and every time rule
        let good = v["ticket_cases"].as_array().unwrap().iter().find(|c| c["ok"].as_bool() == Some(true)).unwrap();
        let at = good["at"].as_i64().unwrap();
        let mut terms = SignerTerms::default();
        let t = &good["ticket"];
        terms.identity_providers.push(IdentityProvider { org: org.into(), id: provider.into(), kind: provider.into(), iss: t["iss"].as_str().unwrap().into(), sso_serial: v["sso_serial"].as_str().unwrap().into(), cloud: String::new() });
        let w = json!({ "ticket": t, "sig": good["sig"], "chain": v["sso_cert_pem"] });
        let ticket = verify_ticket(&w, &Trust { root: &root, crl: None, now: at }, &terms).expect("the vector's good ticket verifies");
        let mine = proof_for(&ticket, &ConsoleKey::of_cert(&console, t["principal"].as_str().unwrap()), at);
        let sig = key.sign(&password_proof_bytes(&mine).unwrap()).unwrap();
        assert!(verify_p256(&console.spki, &password_proof_bytes(&mine).unwrap(), &sig));
        assert!(proof_times_ok(mine.as_object().unwrap(), &ticket.ticket, at));
    }

    /// `tests/merge_bind_v1.json`: the T and P byte layouts the console mirrors (3.4).
    #[test]
    fn merge_bind_vector_bytes() {
        let v = vectors("merge_bind_v1.json");
        let bytes = &v["bytes"];
        for (key, f) in [("T", merge_ticket_bytes as fn(&Value) -> Option<Vec<u8>>), ("P", password_proof_bytes)] {
            let case = &bytes[key];
            assert_eq!(hex(&f(&case["object"]).unwrap()), case["hex"].as_str().unwrap(), "{key}");
            assert_eq!(sha256_hex(&f(&case["object"]).unwrap()), case["sha256"].as_str().unwrap(), "{key}");
        }
    }

    fn person(username: &str, email: &str, name: &str) -> Person {
        Person { username: username.into(), email: email.into(), name: name.into(), merged: None }
    }

    fn user(sub: &str, email: &str, verified: bool, active: bool) -> DirUser {
        DirUser { sub: sub.into(), email: email.into(), email_verified: verified, name: format!("User {sub}"), active }
    }

    #[test]
    fn the_preview_sorts_every_account_into_one_section() {
        let dir = Directory {
            snapshot: "0".repeat(32),
            read_at: 1,
            verified_domains: vec!["acme.com".into()],
            users: vec![
                user("s1", "alice@acme.com", true, true),
                user("s2", "bob@acme.com", true, true),
                user("s3", "carol@acme.com", false, true),
                user("s4", "dave@acme.com", true, false),
                user("s5", "erin@acme.com", true, true),
                user("s6", "erin@acme.com", true, true),
                user("s7", "frank@acme.com", true, true),
                user("s8", "gina@acme.com", true, true),
            ],
        };
        let mut merged = person("hal", "hal@acme.com", "Hal");
        merged.merged = Some(("authentik".into(), "s8".into(), 1_764_633_600));
        let people = vec![
            person("alice", "alice@acme.com", "Alice"),
            person("bob", "bob@acme.com", "Bob"),
            person("carol", "carol@acme.com", "Carol"),
            person("dave", "dave@acme.com", "Dave"),
            person("erin", "erin@acme.com", "Erin"),
            person("ian", "ian@acme.com", "Ian"),
            person("gina", "gina@acme.com", "Gina"),
            person("kim", "kim@contractor.example", "Kim"),
            merged,
        ];
        let p = preview(&people, &dir, "authentik", "Authentik", "Acme", &|e| e == "bob@acme.com");
        let emails = |rows: &[Row]| rows.iter().map(|r| r.email.clone()).collect::<Vec<_>>();
        assert_eq!(emails(&p.ready), ["alice@acme.com"]);
        assert_eq!(p.ready[0].sub, "s1");
        assert_eq!(emails(&p.admins), ["bob@acme.com"]);
        assert_eq!(emails(&p.connected), ["hal@acme.com"]);
        assert_eq!(p.connected[0].words, "Connected December 2, 2025");
        let review: Vec<(String, String)> = p.review.iter().map(|r| (r.email.clone(), r.words.clone())).collect();
        assert_eq!(review, [
            ("carol@acme.com".into(), "Authentik has not confirmed this email".into()),
            ("dave@acme.com".into(), "The Authentik account is turned off".into()),
            ("erin@acme.com".into(), "Two Authentik accounts have this email".into()),
            ("ian@acme.com".into(), "No Authentik account has this email".into()),
            ("gina@acme.com".into(), "The Authentik account is connected to another Lucid person".into()),
            ("kim@contractor.example".into(), "Outside Acme's verified domains".into()),
        ]);
        assert_eq!(p.idp_only.iter().map(|r| r.idp_email.as_str()).collect::<Vec<_>>(), ["frank@acme.com"]);
        assert_eq!(p.idp_only[0].words, "Joins with Acme sign-in");
        let v = p.value(&dir.snapshot);
        assert_eq!(v["head"], "1 ready, 6 need review, 1 administrators. Nothing changes until you approve.");
        assert_eq!(v["approve"], "Approve 1 connections");
    }

    #[test]
    fn rows_hash_without_their_approval() {
        let row = json!({ "principal": "a@acme.com", "sub": "s1", "match": "email", "approval": { "id": "a@acme.com" } });
        let bare = json!({ "principal": "a@acme.com", "sub": "s1", "match": "email" });
        assert_eq!(row_sha256(&row), row_sha256(&bare));
        assert_eq!(row_sha256(&bare).unwrap(), sha256_hex(br#"{"match":"email","principal":"a@acme.com","sub":"s1"}"#));
        assert_eq!(pair_sha256("i", "s"), sha256_hex(&[0, 0, 0, 1, b'i', 0, 0, 0, 1, b's']));
    }
}
