// Phase C (ADR-0540): relay/meet_org_policy.py (contract PC-1, "Org policy") as the relay needs it: CE-1
// canonical JSON, the signed bytes and hash of an org policy, the root-signed signer policy's version 2 terms, every
// field rule and limit of an org policy, its verification (root or the signer's intermediate, the root's CRL) and
// the relay's store of signed policies. The same bytes and the same words as the Python module; the issuer-side
// signing helpers and the SSO byte layouts stay in Python (the relay never signs).
//
// SD-1 slice SD-1b (docs/storage/contract.md 6.2, 13.5): the `storage` key (`check_storage`, as a device checks
// it), the older-client gate (`storage_gate`), and the org storage map (`check_storage_map`,
// `verify_storage_map` over `lp("lucid-meet-org-storage-v1", canonical JSON)`, wire `{map, sig, chain}`) with the
// relay's `MapStore`. This relay's signer terms stop at version 2, so the registry cloud check of `storage.cloud`
// (ID-1 1.5) has no Entra provider to compare with here; the signer and devices apply it.
//
// FE-1p (docs/fe/contract-fe1p.md): `sharing` turns on (`check_sharing`, `sharing_allows`, the `sharing` client
// gate), `signed_org` and the `OrgBook` 4.4 checks, `preview_canonical_json` and the migration preview digest.

use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::HashSet;

use crate::codec::sha256_hex;
use crate::meet_json as pj;
use crate::meet_x509::{ecdsa_sha256_verified, Cert, Crl};

pub type Obj = Map<String, Value>;

const SIG_LABEL: &str = "lucid-meet-org-policy-v1";
const MAX_INT: i64 = (1 << 53) - 1;
const LABEL_MAX: usize = 64;
const DOMAINS_MAX: usize = 20;
const PRINCIPALS_MAX: usize = 200;
const APPS_MAX: usize = 100;
const COMMANDS_MAX: usize = 50;
const CROSS_ORG_MAX: usize = 64;
const LIFE_MAX: i64 = 90 * 86400; // expires - issued
const SKEW: i64 = 300; // a policy dated this far in the future is still taken
const SIGNED_MAX: usize = 64 * 1024; // the whole signed object
pub const RELAY_MAX: usize = 64; // org policies one relay holds
const RETENTION_KINDS: &[&str] = &["dm", "group", "channel", "files", "canvas", "ai", "call"];
/// SC-1c wire contract section 2: what own-network chat does (absent means `sync`).
pub const OWN_NETWORK_CHAT_VALUES: &[&str] = &["sync", "calls_only", "off"];
pub const OWN_NETWORK_CHAT_SHAPE: &str = "own_network_chat must be sync, calls_only or off";
const RETENTION_MAX: i64 = 3650;
const APP_TYPES: &[&str] = &["bot", "webhook", "workflows", "ai", "api"];
/// API-1c 2.3: an every-message app the org's connector runs.
pub const API_APP_TYPE: &str = "api";
pub const APP_TYPE_WORDS: &str = "an app's type must be bot, webhook, workflows, ai or api";
pub const API_APP_COMMANDS: &str = "an api app has no commands";
const SCOPES: &[&str] = &["mentions", "all"];
const EXTERNAL_ARCHIVES: &[&str] = &["allow", "refuse"];
const APPS_PREFIX: &str = "apps.";
const TOP_KEYS: &[&str] = &[
    "v", "org", "label", "domains", "seq", "issued", "expires", "admins", "archive", "archive_reviewers", "apps",
    "workflows", "external_archives", "external_apps", "retention", "identity", "notify", "video", "ai", "storage", "sharing",
    "lan_scope", "watch", "guests", "web_devices", "own_network_chat", "identity_cutover", "gifs", "protect", "backup",
    "backup_passkey", "intune", "people",
];
/// PE-1 1 and 2 (MeetingHubaddon docs/people/contract.md): admin-set work emails shown on profiles,
/// `{"emails": {"<principal>": "<work email>"}, "hide_principal": true}`. Devices act on it.
pub const PEOPLE_MAX: usize = 200;
const PEOPLE_KEYS: &[&str] = &["emails", "hide_principal"];
const PEOPLE_EMAIL_MAX: usize = 254;
const PEOPLE_GUEST: &str = "guest.invalid";
pub const PEOPLE_SHAPE: &str = "people must be an object with emails and an optional hide_principal";
pub const PEOPLE_HIDE: &str = "people.hide_principal must be true or false";
pub const PEOPLE_COUNT: &str = "people.emails must list 1 to 200 people";
pub const PEOPLE_PRINCIPAL: &str = "people.emails keys must be lower-case person addresses";
/// `{principal}` and `{org}` (the org the root assigned the principal's domain to).
pub const PEOPLE_FOREIGN: &str = "{principal} belongs to {org}";
pub const PEOPLE_EMAIL: &str = "a work email must be a lower-case address at one of this policy's domains";
pub const PEOPLE_SAME: &str = "a work email must differ from its person's address";
pub const PEOPLE_DUPLICATE: &str = "each work email may be listed once";
/// PE-1 2, signer and relay only: `{principal}` and `{org}` (the other org whose current policy lists it).
pub const PEOPLE_CLAIMED: &str = "{principal} already has a work email in {org}'s policy";
/// PE-1 5, the Admin Console only: `{email}` is a principal the relay knows.
pub const PEOPLE_COLLIDES: &str = "{email} is the sign-in address of another person";
/// PE-1 3: the release of each app that first reads `people` (older apps refuse the whole policy).
pub const PEOPLE_CLIENTS: &[(&str, &str)] = &[("hub", "0.99.8"), ("ios", "0.99.8"), ("android", "0.99.8")];
pub const PEOPLE_NEEDS: &str =
    "Work emails can be set by policy once every Meeting Hub, iPhone and Android app runs 0.99.8 or later. Raise the relay's minimum app versions first.";
/// IN-1 3 (MeetingHubaddon docs/protect/contract-in1.md): the organization's own Entra tenant, its own app
/// registration and its Microsoft cloud, for Microsoft Intune app protection on the phones:
/// `{"tenant": "<lowercase GUID>", "client_id": "<lowercase GUID>", "cloud": "public" | "usgov"}`. Devices act on it.
pub const INTUNE_SHAPE: &str =
    "intune must be {\"tenant\": \"<Entra tenant ID>\", \"client_id\": \"<application ID>\", \"cloud\": \"public\" or \"usgov\"}";
pub const INTUNE_CLOUDS: &[&str] = &["public", "usgov"];
pub const INTUNE_NEEDS: &str =
    "Microsoft Intune can be set by policy once every Meeting Hub, iPhone and Android app runs 0.99.8 or later. Raise the relay's minimum app versions first.";

/// IN-1 3: a lowercase GUID, 8-4-4-4-12 hex digits.
pub fn tenant_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
/// MV-2d section 4: `backup` is `person` (each person may turn on a sealed key backup) or `off`.
const BACKUP_VALUES: &[&str] = &["person", "off"];
pub const BACKUP_SHAPE: &str = "backup must be person or off";
/// MV-2d section 4: the High (government) profile never allows a key backup.
pub const BACKUP_HIGH: &str = "message key backup is never allowed in the High profile; backup must be off";
/// MV-2 contract 10 (MeetingHubaddon docs/mv-2/contract.md): the host a phone may use for the backup passkey: `any`
/// (absent: the organization's host where the phone can use it, else Lucid's), `own` or `off`. Devices act on it.
const BACKUP_PASSKEY_VALUES: &[&str] = &["any", "own", "off"];
pub const BACKUP_PASSKEY_SHAPE: &str = "backup_passkey must be any, own or off";
/// AP-1 section 2.1 (docs/protect/contract.md in meet-mam): app protection on phones and tablets, fields in table order.
const PROTECT_KEYS: &[&str] = &["save", "send", "copy", "capture", "lock", "offline", "rooted", "min_os"];
const PROTECT_DATA_KEYS: &[&str] = &["save", "send", "copy", "capture"];
const PROTECT_DATA_VALUES: &[&str] = &["allow", "refuse"];
const PROTECT_ROOTED_VALUES: &[&str] = &["allow", "block", "wipe"];
const PROTECT_OFFLINE_KEYS: &[&str] = &["block_h", "wipe_d"];
const PROTECT_MIN_OS_KEYS: &[&str] = &["ios", "android"];
pub const PROTECT_SHAPE: &str = "protect must be an object with save, send, copy, capture, lock, offline, rooted or min_os";
pub const PROTECT_LOCK: &str = "protect.lock must be a whole number of minutes from 1 to 240";
pub const PROTECT_OFFLINE: &str = "protect.offline must be {\"block_h\": 1 to 720, \"wipe_d\": 1 to 365}, at least one, with wipe_d later than block_h";
pub const PROTECT_ROOTED: &str = "protect.rooted must be allow, block or wipe";
pub const PROTECT_MIN_OS: &str = "protect.min_os must be {\"ios\": \"<version>\", \"android\": \"<version>\"}, at least one, each like 17 or 17.2";
/// AW-1 section 2.1: `watch` is `allow` or `refuse` (absent means refuse).
const WATCH_VALUES: &[&str] = &["allow", "refuse"];
pub const WATCH_SHAPE: &str = "watch must be allow or refuse";
/// GF-1 sections 2 and 6 (docs/gifs/contract.md in MeetingHubaddon): `gifs` is `{"giphy": "on" | "off"}`, with
/// `rating` and an org GIPHY `key` only when on.
const GIFS_KEYS: &[&str] = &["giphy", "rating", "key"];
const GIFS_RATINGS: &[&str] = &["g", "pg", "pg-13", "r"];
const GIFS_KEY_MAX: usize = 64;
pub const GIFS_SHAPE: &str = "gifs must be {\"giphy\": \"on\" or \"off\"}, with a rating of g, pg, pg-13 or r and a GIPHY key only when on";
/// BG-1 section 2.1: the camera background of the people the policy covers.
const VIDEO_KEYS: &[&str] = &["background", "team_image", "change"];
const VIDEO_BACKGROUNDS: &[&str] = &["none", "blur", "team"];
const VIDEO_CHANGES: &[&str] = &["allow", "refuse"];
// SD-1 6.2 and 13.5 (exact words and limits of relay/meet_org_policy.py)
const STORAGE_PROVIDERS: &[&str] = &["onedrive", "sharepoint", "gdrive", "dropbox", "s3", "relay_share", "local", "synced_folder"];
const STORAGE_KINDS: &[&str] = &["recording", "audio", "transcript", "notes", "attendance", "chat_file", "canvas", "slides", "export"];
/// Built-in place ids (no map entry) and the provider each one is (the same names).
const STORAGE_BUILTINS: &[&str] = &["onedrive", "gdrive", "dropbox", "local", "synced_folder"];
const STORAGE_KEYS: &[&str] =
    &["providers", "labels", "own", "group", "people_choose", "form", "keep_local_days", "expire_days", "cloud", "map_sha256"];
const STORAGE_FORMS: &[&str] = &["sealed", "plain"];
const STORAGE_DAYS_MAX: i64 = 3650;
const ENTRA_CLOUDS: &[&str] = &["global", "usgov-high", "usgov-dod"];
const PLACE_LABEL_MAX: usize = 64;
const PLACE_LABEL_MARKS: &str = " .,()&'-";
/// The SD-1b release of the Hub and the iPhone (older ones refuse the whole policy for its unknown top key).
const STORAGE_CLIENTS: [(&str, &str); 2] = [("hub", "0.98.0"), ("ios", "0.98.0")];
pub const STORAGE_TOO_SOON: &str =
    "Storage rules need every Meeting Hub and iPhone app at 0.98.0 or later. Raise the relay's minimum app versions first.";
const MAP_LABEL: &str = "lucid-meet-org-storage-v1";
/// The whole signed map.
const MAP_MAX: usize = 256 * 1024;
const MAP_KEYS: &[&str] = &["v", "org", "seq", "issued", "microsoft", "places"];
const MAP_REQUIRED: &[&str] = &["v", "org", "seq", "issued", "places"];
const MAP_WIRE_KEYS: &[&str] = &["map", "sig", "chain"];
const MAP_PLACES_MAX: usize = 64;
/// `channels` and `groups` of one place.
const MAP_ENTRIES_MAX: usize = 2000;
const MAP_TEXT_MAX: usize = 256;
/// `kms_key`.
const MAP_KEY_MAX: usize = 2048;
/// Orgs whose maps one relay holds.
pub const MAP_ORGS_MAX: usize = 64;
const MAP_PROVIDERS: &[&str] = &["sharepoint", "gdrive", "dropbox", "s3", "relay_share"];
const CONNECTOR_KEYS: &[&str] = &["url", "principal", "device"];
const SITE_KEYS: &[&str] = &["site", "drive", "folder"];
const TEAM_KEYS: &[&str] = &["team", "channel"];
const S3_SSE: &[&str] = &["s3", "kms", "none"];
pub const CONNECTORS_REFUSED: &str = "storage connectors are not available on this relay yet";
/// Personal Microsoft accounts.
const PERSONAL_TENANT: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";
/// LS-1 section 2: the keys of `lan_scope` and its one refusal.
const LAN_SCOPE_KEYS: &[&str] = &["networks", "ttl", "anchors", "sites"];
const LAN_SCOPE_SHAPE: &str = "lan_scope must list 1 to 32 private IPv4 networks, a ttl of 1 to 16, anchors inside those networks and sites made of those networks";
// WA-1: guest rules (contract sections 3.3 and 3.5) and web devices (section 7.1).
const GUESTS_KEYS: &[&str] = &["links", "profile", "captioner", "rules"];
const GUESTS_CHOICES: [(&str, &[&str]); 3] = [("links", &["allow", "refuse"]), ("profile", &["standard", "us-gov"]), ("captioner", &["allow", "refuse"])];
const GUEST_RULES_MAX: usize = 20;
const GUEST_MATCH_MAX: usize = 50;
const GUEST_METHODS: &[&str] = &["none", "sso", "sso_phr", "piv"];
const GUEST_CLASSES: &[&str] = &["*", "unverified", "verified", "us-gov"];
const RULE_KEYS: &[&str] =
    &["match", "allow", "verify", "lobby", "large_calls", "record", "chat", "third_party_text", "ai", "captions", "ocsp", "link_max_minutes", "log_hours"];
const RULE_CHOICES: [(&str, &[&str]); 8] = [
    ("lobby", &["verified_bypass", "always"]),
    ("large_calls", &["allow", "refuse"]),
    ("record", &["consent", "refuse"]),
    ("chat", &["any", "e2ee"]),
    ("third_party_text", &["allow", "refuse"]),
    ("ai", &["any", "local", "off"]),
    ("captions", &["on", "off"]),
    ("ocsp", &["best_effort", "required"]),
];
const RULE_RANGES: [(&str, i64, i64); 2] = [("link_max_minutes", 1, 1440), ("log_hours", 0, 168)];
const WEB_DEVICES_KEYS: &[&str] = &["allow", "max_hours", "verify"];
const WEB_VERIFY: &[&str] = &["sso", "sso_phr"];
const WEB_HOURS_MAX: i64 = 168;
/// NT-1 section 3.9: the only `notify` the policy may carry.
const NOTIFY_SHAPE: &str = "notify must be {\"previews\": \"off\"}";
const REQUIRED: &[&str] = &["v", "org", "label", "domains", "seq", "issued", "expires"];
const ARCHIVE_KEYS: &[&str] = &["principal", "device", "host", "since"];
const APP_KEYS: &[&str] =
    &["principal", "device", "name", "type", "scope", "host", "description", "icon_sha256", "commands", "cross_org"];
const APP_REQUIRED: &[&str] = &["principal", "device", "name", "type", "scope", "host"];
const COMMAND_KEYS: &[&str] = &["name", "description", "usage"];
const WIRE_KEYS: &[&str] = &["policy", "sig", "chain"];
const SSO_SERVICE_KEYS: &[&str] = &["serial", "orgs", "domains", "guest_verify"];
const SSO_SERVICE_REQUIRED: &[&str] = &["serial", "orgs", "domains"];

// ---- ID-1 (docs/identity/contract.md sections 1.5, 3.1 to 3.3 and 3.8) ----
/// The Lucid password baseline `B` (owner decision 1, TechLead187/lucidagentIDEaddon#251): the Hub vault's 8.
pub const PASSWORD_BASELINE: i64 = 8;
/// Release gates the Rust relay build holds `verified` (2.12): none until G-RUST is verified and released.
pub const RELAY_GATES: &[&str] = &[];
const IDENTITY_KEYS: &[&str] = &[
    "v", "min_password_length", "require_phishing_resistant", "session_max_minutes", "idle_max_minutes", "signin_max_days",
    "passwordless_unlock", "providers", "imported", "upn_map",
];
const UNLOCK_KEYS: &[&str] = &["required", "enforce_at", "kinds", "exceptions"];
const EXCEPTION_KEYS: &[&str] = &["id", "device", "until"];
const IR_PROVIDER_KEYS: &[&str] = &["id", "iss", "phr_values", "kind", "label", "anchors", "policies", "ocsp", "map"];
/// DOD-1 5: the keys only a smart card (`piv`) provider entry carries, in the order their absence or misuse is named.
const PIV_ONLY_KEYS: &[&str] = &["label", "anchors", "policies", "ocsp", "map"];
const PIV_REQUIRED: &[&str] = &["kind", "anchors", "policies", "ocsp", "map"];
const PIV_ANCHORS_MAX: usize = 8;
const PIV_ANCHOR_LEN: usize = 16384;
const PIV_POLICIES_MAX: usize = 16;
const UPN_MAP_MAX: usize = 1000;
const IMPORTED_KEYS: &[&str] = &["provider", "read_at", "proposal_sha256"];
const IDENTITY_PROVIDER_KEYS: &[&str] = &["org", "id", "kind", "cloud", "iss", "sso_serial", "allowed_domains"];
const IDENTITY_PROVIDER_REQUIRED: &[&str] = &["org", "id", "kind", "iss", "sso_serial", "allowed_domains"];
const PROVIDER_KINDS: &[&str] = &["entra", "logingov", "okta", "google", "keycloak", "authentik", "jumpcloud", "ping", "saml", "piv"];
const REGISTRY_MAX: usize = 64;
const IR_PROVIDERS_MAX: usize = 8;
/// Revision 5: at most 4 `phr_values` per provider.
const PHR_MAX: usize = 4;
/// Revision 6: each `phr_values` entry at most 128 characters.
const PHR_LEN: usize = 128;
const EXCEPTIONS_MAX: usize = 64;
const IMPORTED_MAX: usize = 8;
const EXCEPTION_LIFE: i64 = 14 * 86400;
const EVIDENCE_MAX: usize = 32;
const EVIDENCE_LEN: usize = 256;
const EVIDENCE_PREFIXES: &[&str] = &["acr:", "acrs:", "aal:", "saml:", "saml-amr:"];
const LOWERING_LABEL: &str = "lucid-identity-lowering-v1";
const LOWERING_KEYS: &[&str] =
    &["v", "typ", "org", "base_seq", "base_hash", "next_seq", "policy", "reason", "signed_at", "effective_at", "signers"];
const LOWERING_WIRE_KEYS: &[&str] = &["lowering", "sig", "chain"];
const LOWERING_SIGNER_KEYS: &[&str] = &["principal", "cert_sha256", "proof"];
const LOWERING_NOTICE: i64 = 86400;
const REASON_MAX: usize = 500;

// Words (contract PC-1, exact).
pub const DOMAIN_REFUSED: &str = "that domain is not assigned to this organization";
const ONLY_JSON: &str = "only objects, arrays, strings, integers and booleans (no null)";

/// Refused: Python's Refused (and its RolledBack, TwoVersions), a 403. Bad: a ValueError, a 400.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyError {
    Refused(String),
    Bad(String),
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PolicyError::Refused(m) | PolicyError::Bad(m) => f.write_str(m),
        }
    }
}

impl From<String> for PolicyError {
    fn from(m: String) -> Self {
        PolicyError::Bad(m)
    }
}

impl From<&str> for PolicyError {
    fn from(m: &str) -> Self {
        PolicyError::Bad(m.to_string())
    }
}

fn bad(m: &str) -> PolicyError {
    PolicyError::Bad(m.to_string())
}

fn refused(m: &str) -> PolicyError {
    PolicyError::Refused(m.to_string())
}

type Res<T> = Result<T, String>;

// ---- byte encodings (CE-1, exact) -----------------------------------------------------------------------------

fn enc_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `nulls`: encode `null` as `null` (FE-1p 5, `preview_canonical_json`) instead of refusing it.
fn enc_obj(o: &Obj, out: &mut String, nulls: bool) -> Res<()> {
    let mut pairs: Vec<(&String, &Value)> = o.iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    out.push('{');
    for (i, (k, v)) in pairs.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        enc_str(k, out);
        out.push(':');
        enc(v, out, nulls)?;
    }
    out.push('}');
    Ok(())
}

fn enc(value: &Value, out: &mut String, nulls: bool) -> Res<()> {
    match value {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let i = match n.as_i64() {
                Some(i) => i,
                None if n.is_u64() => return Err("an integer is out of range".into()),
                None => return Err(ONLY_JSON.into()),
            };
            if !(-MAX_INT..=MAX_INT).contains(&i) {
                return Err("an integer is out of range".into());
            }
            out.push_str(&i.to_string());
        }
        Value::String(s) => enc_str(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                enc(item, out, nulls)?;
            }
            out.push(']');
        }
        Value::Object(o) => enc_obj(o, out, nulls)?,
        Value::Null if nulls => out.push_str("null"),
        Value::Null => return Err(ONLY_JSON.into()),
    }
    Ok(())
}

/// CE-1 canonical JSON: keys sorted by UTF-8 bytes, no floats, no null, integers within 2**53 - 1.
pub fn canonical_json(v: &Value) -> Result<Vec<u8>, String> {
    let mut out = String::new();
    enc(v, &mut out, false)?;
    Ok(out.into_bytes())
}

/// FE-1p 5 (revision 3, R3-H2): `canonical_json` with `null` encoded as `null`. Floats and integers past `MAX_INT`
/// are still refused. Only preview digests use it; every signed object keeps `canonical_json`.
pub fn preview_canonical_json(v: &Value) -> Result<Vec<u8>, String> {
    let mut out = String::new();
    enc(v, &mut out, true)?;
    Ok(out.into_bytes())
}

/// Length-prefixed fields: 4-byte big-endian length, then the bytes.
pub fn lp(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        out.extend_from_slice(&(f.len() as u32).to_be_bytes());
        out.extend_from_slice(f);
    }
    out
}

/// `lp("lucid-meet-org-policy-v1", canonical JSON of the policy)`. A policy canonical JSON refuses (a null or a
/// float) gives the label and empty JSON: every caller checks the policy first.
pub fn signed_bytes(policy: &Obj) -> Vec<u8> {
    let mut out = String::new();
    let json = match enc_obj(policy, &mut out, false) {
        Ok(()) => out.into_bytes(),
        Err(_) => Vec::new(),
    };
    lp(&[SIG_LABEL.as_bytes(), &json])
}

/// Hex SHA-256 of the signed bytes (`verify` computes it from the bytes it already holds).
#[cfg(any(test, feature = "test-support"))]
pub fn policy_hash(policy: &Obj) -> String {
    sha256_hex(&signed_bytes(policy))
}

// ---- names ----------------------------------------------------------------------------------------------------

/// What Python's `re.match(r"^...$")` sees: `$` also matches before one trailing newline.
fn re_core(s: &str) -> &str {
    s.strip_suffix('\n').unwrap_or(s)
}

/// ORG_RE and NAME_RE: `^[a-z0-9-]{1,32}$`.
fn slug_ok(s: &str) -> bool {
    let c = re_core(s);
    (1..=32).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn hex_ok(s: &str, low: usize, high: usize) -> bool {
    let c = re_core(s);
    (low..=high).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// LABEL_RE: `^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$`.
fn label_ok(s: &str) -> bool {
    let c = re_core(s).as_bytes();
    let alnum = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    match c {
        [] => false,
        [one] => alnum(one),
        [first, mid @ .., last] => {
            c.len() <= 63 && alnum(first) && alnum(last) && mid.iter().all(|b| alnum(b) || *b == b'-')
        }
    }
}

/// LOCAL_RE: `^[a-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}$`.
fn local_ok(s: &str) -> bool {
    let c = re_core(s);
    (1..=64).contains(&c.len())
        && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
}

/// A lower-case DNS name with at least two labels.
pub fn is_domain(name: &str) -> bool {
    name.chars().count() <= 253 && name.contains('.') && name.split('.').all(label_ok)
}

/// repr() of a str.
fn repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// repr() of a JSON value.
fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => repr_str(s),
        other => pj::py_str(other),
    }
}

/// `(local, domain)` of a lower-case email principal.
pub fn split_principal(principal: &str) -> Result<(&str, &str), String> {
    let err = || format!("{} is not a lower-case email", repr_str(principal));
    if principal.matches('@').count() != 1 {
        return Err(err());
    }
    let Some((local, domain)) = principal.split_once('@') else { return Err(err()) };
    if !local_ok(local) || !is_domain(domain) {
        return Err(err());
    }
    Ok((local, domain))
}

fn split_value(v: &Value) -> Res<(&str, &str)> {
    match v {
        Value::String(s) => split_principal(s),
        other => Err(format!("{} is not a lower-case email", repr(other))),
    }
}

fn text<'a>(v: &'a Value, what: &str, limit: usize) -> Res<&'a str> {
    match v.as_str() {
        Some(s) if !s.is_empty() && pj::printable(s) && (limit == 0 || s.chars().count() <= limit) => Ok(s),
        _ => {
            let more = if limit > 0 { format!(" of at most {limit} characters") } else { String::new() };
            Err(format!("{what} must be printable text{more}"))
        }
    }
}

fn int(v: &Value, what: &str, low: i64, high: i64) -> Res<i64> {
    pj::as_int(Some(v))
        .filter(|n| (low..=high).contains(n))
        .ok_or_else(|| format!("{what} must be a whole number from {low} to {high}"))
}

fn list<'a>(v: &'a Value, what: &str, limit: usize, low: usize) -> Res<&'a [Value]> {
    let Some(a) = v.as_array().filter(|a| (low..=limit).contains(&a.len())) else {
        return Err(format!("{what} must be a list of {low} to {limit} entries"));
    };
    let encoded = a.iter().map(canonical_json).collect::<Res<Vec<_>>>()?;
    if encoded.iter().collect::<HashSet<_>>().len() != a.len() {
        return Err(format!("{what} lists an entry twice"));
    }
    Ok(a)
}

fn keys<'a>(v: &'a Value, allowed: &[&str], required: &[&str], what: &str) -> Res<&'a Obj> {
    let Some(o) = v.as_object() else { return Err(format!("{what} must be an object")) };
    let mut extra: Vec<&str> = o.keys().map(String::as_str).filter(|k| !allowed.contains(k)).collect();
    if !extra.is_empty() {
        extra.sort_unstable();
        return Err(format!("{what} has unknown fields: {}", extra.join(", ")));
    }
    let missing: Vec<&str> = required.iter().copied().filter(|k| !o.contains_key(*k)).collect();
    if !missing.is_empty() {
        return Err(format!("{what} needs {}", missing.join(", ")));
    }
    Ok(o)
}

/// Python's `value == n` (True == 1, 2.0 == 2).
fn py_eq(v: Option<&Value>, n: i64) -> bool {
    match v {
        Some(Value::Number(x)) => match x.as_i64() {
            Some(i) => i == n,
            None => x.as_f64() == Some(n as f64),
        },
        Some(Value::Bool(b)) => i64::from(*b) == n,
        _ => false,
    }
}

/// `int(value or 0)`.
fn int_of(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
        Some(Value::Bool(b)) => i64::from(*b),
        Some(Value::String(s)) if !s.is_empty() => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// meet_pki.check_device_id: exactly 16 lower-case hex digits (of `str(value or "")`).
fn check_device_id(v: &Value) -> Res<()> {
    if hex_ok(&pj::str_or(Some(v)), 16, 16) {
        Ok(())
    } else {
        Err("a device id is 16 lower-case hex digits".into())
    }
}

// ---- the root-signed signer policy, version 2 -----------------------------------------------------------------

/// What PC-1 reads from the root-signed signer policy (empty for a version 1 policy).
#[derive(Clone, Debug, Default)]
pub struct SignerTerms {
    pub org_domains: IndexMap<String, Vec<String>>,
    pub org_admins: IndexMap<String, Vec<String>>,
    pub intermediate_serial: String,
    /// The signer policy says `enclave` (AI-1 1.2: frontier only through AskSage).
    pub enclave: bool,
    /// `sso_services`: (serial, orgs, domains) of each registered SSO service (AI-1 6.4 binds its posts to them).
    pub sso_services: Vec<(String, Vec<String>, Vec<String>)>,
    /// Serials of the SSO services listed with `guest_verify: true` (WA-1 section 2.6).
    pub guest_verifiers: Vec<String>,
    /// The signer policy's version (1 to 4); ID-1 needs 3.
    pub version: i64,
    /// Version 3: the root-signed provider registry (1.5).
    pub identity_providers: Vec<IdentityProvider>,
    /// Version 4 (DOD-1 1): the deployment is in the government profile.
    pub government: bool,
    /// Version 4 (DOD-1 12a): the notice and consent banner shown before every sign-in ("" when none).
    pub banner: String,
}

/// DOD-1 12a: the longest notice and consent banner, in characters.
pub const BANNER_MAX: usize = 4000;
/// DOD-1 12a: a government deployment whose signer policy carries no banner refuses sign-in with these words.
pub const NO_BANNER: &str = "government profile: the organization has not set its notice and consent banner";

/// One root-signed registry entry (signer policy v3 `identity_providers`); the relay checks `allowed_domains` but
/// does not keep it (the signer and the SSO service apply it). `cloud` (an entra entry's, "" otherwise) is kept for
/// SD-1's `storage.cloud` check.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentityProvider {
    pub org: String,
    pub id: String,
    pub kind: String,
    pub iss: String,
    pub sso_serial: String,
    pub cloud: String,
}

impl SignerTerms {
    /// The registry entry `(org, id)`.
    pub fn provider(&self, org: &str, id: &str) -> Option<&IdentityProvider> {
        self.identity_providers.iter().find(|p| p.org == org && p.id == id)
    }

    /// Every registry entry of `org`.
    pub fn providers_of(&self, org: &str) -> Vec<&IdentityProvider> {
        self.identity_providers.iter().filter(|p| p.org == org).collect()
    }

    /// True when the SSO service with certificate `serial` (hex) is listed with `guest_verify: true`.
    pub fn guest_verifier(&self, serial: &str) -> bool {
        let serial = serial.to_lowercase();
        self.guest_verifiers.iter().any(|s| *s == serial)
    }

    /// The org the root assigned `domain` to ("" when none).
    pub fn org_of(&self, domain: &str) -> String {
        self.org_domains.iter().find(|(_, names)| names.iter().any(|n| n == domain)).map(|(o, _)| o.clone()).unwrap_or_default()
    }
}

/// The PC-1 terms of a signer policy (shape only; the caller checks the root's signature). Version 1 gives empty
/// terms. Err (a ValueError) when a version 2 field is wrong.
pub fn signer_terms(policy: &Obj) -> Result<SignerTerms, String> {
    let serial = pj::s(policy, "intermediate_serial").to_lowercase();
    let version = if policy.get("v").is_some_and(Value::is_boolean) {
        return Err("the signer policy is not version 1, 2, 3 or 4".into());
    } else if py_eq(policy.get("v"), 1) {
        1
    } else if py_eq(policy.get("v"), 2) {
        2
    } else if py_eq(policy.get("v"), 3) {
        3
    } else if py_eq(policy.get("v"), 4) {
        4
    } else {
        return Err("the signer policy is not version 1, 2, 3 or 4".into());
    };
    // DOD-1 1 and 12a: version 4 adds `government` (absent: false) and `banner` (absent: "")
    for key in ["government", "banner"] {
        if version < 4 && policy.contains_key(key) {
            return Err(format!("{key} needs signer policy version 4"));
        }
    }
    if version == 1 {
        return Ok(SignerTerms { intermediate_serial: serial, version: 1, ..SignerTerms::default() });
    }
    let government = match policy.get("government") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("government must be true or false".into()),
    };
    let banner = match policy.get("banner") {
        None => String::new(),
        Some(Value::String(b)) if (1..=BANNER_MAX).contains(&b.chars().count()) && b.split('\n').all(pj::printable) => b.clone(),
        Some(_) => return Err("banner must be 1 to 4000 characters of text".into()),
    };
    if version == 2 && policy.contains_key("identity_providers") {
        return Err("identity_providers needs signer policy version 3".into());
    }
    let empty_obj = Value::Object(Obj::new());
    let empty_list = Value::Array(Vec::new());
    let raw_domains = policy.get("org_domains").unwrap_or(&empty_obj).as_object().ok_or("org_domains must be an object")?;
    let mut org_domains: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut seen: IndexMap<String, String> = IndexMap::new();
    for (org, names) in raw_domains {
        if !slug_ok(org) {
            return Err(format!("{} is not an organization id", repr_str(org)));
        }
        let mut kept = Vec::new();
        for name in list(names, &format!("org_domains[{org}]"), 1000, 1)? {
            let Some(n) = name.as_str().filter(|n| is_domain(n) && !n.starts_with(APPS_PREFIX)) else {
                return Err(format!("{} cannot be assigned to an organization", repr(name)));
            };
            if let Some(other) = seen.get(n) {
                return Err(format!("{n} is assigned to both {other} and {org}"));
            }
            seen.insert(n.to_string(), org.clone());
            kept.push(n.to_string());
        }
        org_domains.insert(org.clone(), kept);
    }
    let raw_admins = policy.get("org_admins").unwrap_or(&empty_obj).as_object().ok_or("org_admins must be an object")?;
    let mut org_admins: IndexMap<String, Vec<String>> = IndexMap::new();
    for (org, people) in raw_admins {
        if !org_domains.contains_key(org) {
            return Err(format!("org_admins names {}, which has no domains", repr_str(org)));
        }
        let mut kept = Vec::new();
        for p in list(people, &format!("org_admins[{org}]"), PRINCIPALS_MAX, 1)? {
            split_value(p)?;
            kept.push(pj::py_str(p));
        }
        org_admins.insert(org.clone(), kept);
    }
    let services = list(policy.get("sso_services").unwrap_or(&empty_list), "sso_services", 100, 0)?;
    let mut sso_services = Vec::new();
    let mut guest_verifiers = Vec::new();
    let mut service_orgs: Vec<(String, String)> = Vec::new();
    for svc in services {
        if let (Some(serial), Some(orgs)) = (svc.get("serial").and_then(Value::as_str), svc.get("orgs").and_then(Value::as_array)) {
            service_orgs.extend(orgs.iter().filter_map(Value::as_str).map(|o| (serial.to_string(), o.to_string())));
        }
        let o = keys(svc, SSO_SERVICE_KEYS, SSO_SERVICE_REQUIRED, "an SSO service")?;
        if !o["serial"].as_str().is_some_and(|s| hex_ok(s, 1, 40)) {
            return Err("an SSO service's serial must be lower-case hex".into());
        }
        let guest_verify = match o.get("guest_verify") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("an SSO service's guest_verify must be true or false".into()),
        };
        if guest_verify {
            guest_verifiers.push(pj::py_str(&o["serial"]));
        }
        let orgs = list(&o["orgs"], "an SSO service's orgs", RELAY_MAX, 1)?;
        if orgs.iter().any(|x| !x.as_str().is_some_and(|x| org_domains.contains_key(x))) {
            return Err("an SSO service names an organization without domains".into());
        }
        let allowed: HashSet<&str> = orgs
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|x| org_domains.get(x).into_iter().flatten().map(String::as_str))
            .collect();
        let domains = list(&o["domains"], "an SSO service's domains", 1000, 1)?;
        if domains.iter().any(|d| !d.as_str().is_some_and(|d| allowed.contains(d))) {
            return Err("an SSO service names a domain outside its organizations".into());
        }
        let texts = |l: &[Value]| l.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
        sso_services.push((pj::py_str(&o["serial"]), texts(orgs), texts(domains)));
    }
    // the relay checks the SSO terms (the signer and the SSO service apply them) but keeps none of them
    let raw_sso = policy.get("sso").unwrap_or(&empty_obj).as_object().ok_or("sso must be an object")?;
    for (org, terms) in raw_sso {
        if !org_domains.contains_key(org) {
            return Err(format!("sso names {}, which has no domains", repr_str(org)));
        }
        let t = keys(terms, &["auto_approve", "require_amr"], &[], &format!("sso[{org}]"))?;
        let auto = match t.get("auto_approve") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(format!("sso[{org}].auto_approve must be true or false")),
        };
        let amr = list(t.get("require_amr").unwrap_or(&empty_list), &format!("sso[{org}].require_amr"), 20, 0)?;
        if !amr.iter().all(|a| a.as_str().is_some_and(|a| !a.is_empty() && pj::printable(a))) {
            return Err(format!("sso[{org}].require_amr must list amr or acr values"));
        }
        if auto && amr.is_empty() {
            return Err(format!("sso[{org}]: auto_approve needs a non-empty require_amr (multi-factor sign-in)"));
        }
    }
    if !matches!(policy.get("enclave"), None | Some(Value::Bool(_))) {
        return Err("enclave must be true or false".into());
    }
    let enclave = policy.get("enclave") == Some(&Value::Bool(true));
    let identity_providers = registry_of(policy.get("identity_providers"), &org_domains, &service_orgs)?;
    Ok(SignerTerms { org_domains, org_admins, intermediate_serial: serial, enclave, sso_services, guest_verifiers, version, identity_providers, government, banner })
}

/// DOD-1 1: whether a root-signed signer policy (shape only; the caller checks the root's signature) puts the
/// deployment in the government profile. False for anything that is not a well-formed version 4 policy with
/// `government: true`.
pub fn signer_policy_government(policy: &Value) -> bool {
    policy.as_object().and_then(|o| signer_terms(o).ok()).is_some_and(|t| t.government)
}

/// Signer policy v3 `identity_providers` (1.5): a canonical array sorted by `(org, id)`, unique by `(org, id)` and
/// `(org, iss)`, at most 64.
fn registry_of(v: Option<&Value>, org_domains: &IndexMap<String, Vec<String>>, services: &[(String, String)]) -> Res<Vec<IdentityProvider>> {
    let Some(v) = v else { return Ok(Vec::new()) };
    let what = "identity_providers";
    let entries = list(v, what, REGISTRY_MAX, 0)?;
    let mut out: Vec<IdentityProvider> = Vec::new();
    for e in entries {
        let o = keys(e, IDENTITY_PROVIDER_KEYS, IDENTITY_PROVIDER_REQUIRED, "an identity provider")?;
        let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let p = IdentityProvider {
            org: s("org"),
            id: s("id"),
            kind: s("kind"),
            iss: s("iss"),
            sso_serial: s("sso_serial"),
            cloud: s("cloud"),
        };
        let Some(domains) = org_domains.get(&p.org) else {
            return Err("an identity provider names an organization without domains".into());
        };
        if !o["id"].as_str().is_some_and(slug_ok) || re_core(&p.id) != p.id {
            return Err("an identity provider's id must be 1 to 32 of a-z, 0-9 and -".into());
        }
        if !PROVIDER_KINDS.contains(&p.kind.as_str()) {
            return Err(format!("{}: unknown identity provider kind", p.id));
        }
        match o.get("cloud") {
            None if p.kind != "entra" => {}
            Some(Value::String(c)) if p.kind == "entra" && ENTRA_CLOUDS.contains(&c.as_str()) => {}
            _ => return Err(format!("{}: cloud is only for entra (global, usgov-high or usgov-dod)", p.id)),
        }
        if !o["iss"].as_str().is_some_and(|i| (1..=1024).contains(&i.chars().count()) && pj::printable(i)) {
            return Err(format!("{}: iss must be 1 to 1024 characters", p.id));
        }
        if !o["sso_serial"].as_str().is_some_and(|x| hex_ok(x, 1, 40)) || !services.iter().any(|(serial, org)| *serial == p.sso_serial && *org == p.org) {
            return Err(format!("{}: sso_serial must be an SSO service of {}", p.id, p.org));
        }
        let allowed = canonical_strings(&o["allowed_domains"], &format!("{}: allowed_domains", p.id), 20, 1, 1, 253)?;
        if allowed.iter().any(|d| !domains.contains(d)) {
            return Err(format!("{}: allowed_domains must be domains of {}", p.id, p.org));
        }
        if let Some(prev) = out.last() {
            if (prev.org.as_bytes(), prev.id.as_bytes()) >= (p.org.as_bytes(), p.id.as_bytes()) {
                return Err(format!("{what} must be sorted by (org, id), each once"));
            }
        }
        if out.iter().any(|q| q.org == p.org && q.iss == p.iss) {
            return Err(format!("{what} names one issuer twice for {}", p.org));
        }
        out.push(p);
    }
    Ok(out)
}

/// A signed string list (shared rule C2): strings sorted by UTF-8 bytes, each once, `low` to `high` entries of
/// `min_len` to `max_len` characters. Never normalized.
fn canonical_strings(v: &Value, what: &str, high: usize, low: usize, min_len: usize, max_len: usize) -> Res<Vec<String>> {
    let Some(a) = v.as_array().filter(|a| (low..=high).contains(&a.len())) else {
        return Err(format!("{what} must be a list of {low} to {high} entries"));
    };
    let mut out: Vec<String> = Vec::with_capacity(a.len());
    for x in a {
        let Some(s) = x.as_str().filter(|s| (min_len..=max_len).contains(&s.chars().count())) else {
            return Err(format!("{what} must list strings of {min_len} to {max_len} characters"));
        };
        if out.last().is_some_and(|prev| prev.as_bytes() >= s.as_bytes()) {
            return Err(format!("{what} must be sorted, each entry once"));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

// ---- identity rules (IR-1, 3.1 to 3.3) ------------------------------------------------------------------------

fn invalid(field: &str) -> PolicyError {
    PolicyError::Bad(format!("the identity rules are not valid: {field}"))
}

const LOGINGOV_PHR: &[&str] =
    &["aal:http://idmanagement.gov/ns/assurance/aal/2?hspd12=true", "aal:http://idmanagement.gov/ns/assurance/aal/2?phishing_resistant=true"];

/// 2.10 (`PHR_RULES`): the `phr_values` prefixes and exact values a registry kind may use, and the gate that must be
/// `verified` first.
fn phr_rule(kind: &str) -> Option<(&'static [&'static str], &'static [&'static str], &'static str)> {
    match kind {
        "entra" => Some((&["acrs:"], &[], "G-ENTRA-ACRS")),
        "logingov" => Some((&[], LOGINGOV_PHR, "G-LOGINGOV-AAL")),
        "okta" => Some((&["acr:"], &[], "G-OKTA-PHR")),
        "keycloak" => Some((&["acr:", "amr:"], &[], "G-KC-ACR")),
        "authentik" => Some((&[], &["amr:sc", "amr:user"], "G-AK-AMR")),
        _ => None,
    }
}

/// `phr_allowed`: every value is allowed for the kind and, with `gates`, its gate is verified.
fn phr_allowed(kind: &str, values: &[String], gates: Option<&[&str]>) -> bool {
    let Some((prefixes, exact, gate)) = phr_rule(kind) else { return false };
    values.iter().all(|v| exact.contains(&v.as_str()) || prefixes.iter().any(|p| v.starts_with(p) && v.len() > p.len())) && gates.is_none_or(|g| g.contains(&gate))
}

/// `provider_name`: the name the 3.7 words give a registry kind.
pub fn kind_name(kind: &str) -> &'static str {
    match kind {
        "entra" => "Microsoft",
        "logingov" => "Login.gov",
        "okta" => "Okta",
        "google" => "Google",
        "keycloak" => "Keycloak",
        "authentik" => "Authentik",
        "jumpcloud" => "JumpCloud",
        "ping" => "Ping Identity",
        "saml" => "SAML",
        "piv" => "smart card",
        _ => "your identity provider",
    }
}

fn phr_unproven(name: &str) -> PolicyError {
    PolicyError::Refused(format!("{name} cannot prove a phishing-resistant sign-in yet; nothing was signed"))
}

fn path(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{base}.{key}")
    }
}

/// An object at `at` whose keys are all `allowed` ("unknown identity rule: <path>" otherwise).
fn rule_obj<'a>(v: &'a Value, allowed: &[&str], required: &[&str], at: &str) -> Result<&'a Obj, PolicyError> {
    let o = v.as_object().ok_or_else(|| invalid(at))?;
    let mut extra: Vec<&String> = o.keys().filter(|k| !allowed.contains(&k.as_str())).collect();
    extra.sort();
    if let Some(k) = extra.first() {
        return Err(PolicyError::Bad(format!("unknown identity rule: {}", path(at, k))));
    }
    if let Some(k) = required.iter().find(|k| !o.contains_key(**k)) {
        return Err(invalid(&path(at, k)));
    }
    Ok(o)
}

/// `_id_int`: an int (not a bool) from `low` to `high`.
fn id_int(v: &Value, field: &str, low: i64, high: i64) -> Result<i64, PolicyError> {
    pj::as_int(Some(v)).filter(|n| (low..=high).contains(n)).ok_or_else(|| invalid(field))
}

fn id_bool(v: &Value, field: &str) -> Result<bool, PolicyError> {
    v.as_bool().ok_or_else(|| invalid(field))
}

/// `_id_text`: a printable string of `low` to `high` characters.
fn id_text<'a>(v: &'a Value, field: &str, low: usize, high: usize) -> Result<&'a str, PolicyError> {
    v.as_str().filter(|s| (low..=high).contains(&s.chars().count()) && pj::printable(s)).ok_or_else(|| invalid(field))
}

fn id_list<'a>(v: &'a Value, field: &str, high: usize) -> Result<&'a [Value], PolicyError> {
    v.as_array().filter(|a| a.len() <= high).map(Vec::as_slice).ok_or_else(|| invalid(field))
}

/// `_id_strings`: a signed string list, sorted by UTF-8 bytes, unique, bounded.
fn id_strings(v: &Value, field: &str, high: usize, low_len: usize, high_len: usize) -> Result<Vec<String>, PolicyError> {
    let list = id_list(v, field, high)?;
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for item in list {
        out.push(id_text(item, field, low_len, high_len)?.to_string());
    }
    if out.windows(2).any(|w| w[0].as_bytes() >= w[1].as_bytes()) {
        return Err(invalid(field));
    }
    Ok(out)
}

fn name_ok(s: &str) -> bool {
    slug_ok(s) && re_core(s) == s
}

/// EXCEPTION_DEVICE_RE: `urn:lucid-meet:device:<16 hex>` (Meeting Hub) or `n_<32 hex>` (Remote Spokes).
fn exception_device_ok(s: &str) -> bool {
    let hex = |t: &str, n: usize| t.len() == n && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    s.strip_prefix("urn:lucid-meet:device:").is_some_and(|t| hex(t, 16)) || s.strip_prefix("n_").is_some_and(|t| hex(t, 32))
}

/// `(id, iss, phr_values)` of an IR-1 provider entry.
pub type IrProvider = (String, String, Vec<String>);

/// A dotted OID as a smart card provider's `policies` names it: `^[0-2](\.(0|[1-9][0-9]*))+$`.
fn dotted_oid_ok(s: &str) -> bool {
    let mut parts = s.split('.');
    matches!(parts.next(), Some("0" | "1" | "2"))
        && s.contains('.')
        && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0')))
}

/// DOD-1 5: the smart card fields of a `piv` provider entry at `at`; Ok is its `map` ("email" or "upn").
fn check_piv_entry(o: &Obj, at: &str) -> Result<String, PolicyError> {
    if let Some(k) = PIV_REQUIRED.iter().find(|k| !o.contains_key(**k)) {
        return Err(invalid(&path(at, k)));
    }
    if o.contains_key("phr_values") {
        return Err(invalid(&path(at, "phr_values")));
    }
    if let Some(l) = o.get("label") {
        id_text(l, &path(at, "label"), 1, 64)?;
    }
    let anchors_at = path(at, "anchors");
    let anchors = o["anchors"].as_array().filter(|a| (1..=PIV_ANCHORS_MAX).contains(&a.len())).ok_or_else(|| invalid(&anchors_at))?;
    if !anchors.iter().all(|a| a.as_str().is_some_and(|s| (1..=PIV_ANCHOR_LEN).contains(&s.chars().count()) && s.starts_with("-----BEGIN CERTIFICATE-----"))) {
        return Err(invalid(&anchors_at));
    }
    let policies_at = path(at, "policies");
    let policies = id_strings(&o["policies"], &policies_at, PIV_POLICIES_MAX, 3, 128)?;
    if policies.is_empty() || !policies.iter().all(|p| dotted_oid_ok(p)) {
        return Err(invalid(&policies_at));
    }
    if !matches!(o["ocsp"].as_str(), Some("required" | "best_effort")) {
        return Err(invalid(&path(at, "ocsp")));
    }
    match o["map"].as_str() {
        Some(m @ ("email" | "upn")) => Ok(m.to_string()),
        _ => Err(invalid(&path(at, "map"))),
    }
}

/// The IR-1 `providers` and, for each, its smart card `map` (None: not a `piv` entry).
type RuleProviders = (Vec<IrProvider>, Vec<Option<String>>);

/// `_check_rule_providers`: the shape of IR-1 `providers` (sorted by id, unique by id and iss), with the DOD-1 5
/// smart card (`piv`) entries.
fn check_rule_providers(v: &Value) -> Result<RuleProviders, PolicyError> {
    let list = id_list(v, "providers", IR_PROVIDERS_MAX)?;
    let mut out: Vec<IrProvider> = Vec::with_capacity(list.len());
    let mut maps: Vec<Option<String>> = Vec::with_capacity(list.len());
    for (i, p) in list.iter().enumerate() {
        let at = format!("providers[{i}]");
        let o = rule_obj(p, IR_PROVIDER_KEYS, &["id", "iss"], &at)?;
        let id = o["id"].as_str().filter(|s| name_ok(s)).ok_or_else(|| invalid(&path(&at, "id")))?;
        let iss = id_text(&o["iss"], &path(&at, "iss"), 1, 1024)?;
        let map = match o.get("kind") {
            None => {
                if let Some(k) = PIV_ONLY_KEYS.iter().find(|k| o.contains_key(**k)) {
                    return Err(invalid(&path(&at, k)));
                }
                None
            }
            Some(Value::String(k)) if k == "piv" => Some(check_piv_entry(o, &at)?),
            Some(_) => return Err(invalid(&path(&at, "kind"))),
        };
        let phr = match o.get("phr_values") {
            None => Vec::new(),
            Some(v) => id_strings(v, &path(&at, "phr_values"), PHR_MAX, 3, PHR_LEN)?,
        };
        out.push((id.to_string(), iss.to_string(), phr));
        maps.push(map);
    }
    let mut isses: Vec<&str> = out.iter().map(|p| p.1.as_str()).collect();
    isses.sort_unstable();
    isses.dedup();
    if out.windows(2).any(|w| w[0].0.as_bytes() >= w[1].0.as_bytes()) || isses.len() != out.len() {
        return Err(invalid("providers"));
    }
    Ok((out, maps))
}

/// DOD-1 5: `upn_map`, 1 to 1000 card UPNs (printable, 3 to 256 characters, with "@") to Meet principals.
fn check_upn_map(v: &Value) -> Result<(), PolicyError> {
    let m = v.as_object().filter(|m| (1..=UPN_MAP_MAX).contains(&m.len())).ok_or_else(|| invalid("upn_map"))?;
    let ok = m.iter().all(|(upn, principal)| {
        (3..=256).contains(&upn.chars().count()) && pj::printable(upn) && upn.contains('@') && split_value(principal).is_ok()
    });
    if ok {
        Ok(())
    } else {
        Err(invalid("upn_map"))
    }
}

/// `meet_org_policy.check_identity`: the IR-1 object of an org policy (3.1) against the root-signed registry and the
/// release gates this build holds `verified`. `label` names the org in the 3.7 words; `issued` is the policy's.
/// `stored`: the signer's stored effective provider set (an absent `providers` means it); None: the org's registry.
#[allow(clippy::too_many_arguments)]
pub fn check_identity(
    identity: &Value,
    terms: &SignerTerms,
    org: &str,
    label: &str,
    issued: i64,
    gates: Option<&[&str]>,
    stored: Option<&[IrProvider]>,
) -> Result<(), PolicyError> {
    let (o, listed, piv_maps, require_phr) = identity_parts(identity, PASSWORD_BASELINE, label, issued, gates)?;
    let registry = terms.providers_of(org);
    let by_id = |id: &String| registry.iter().find(|e| e.id == *id).copied();
    for ((id, iss, _), map) in listed.iter().flatten().zip(&piv_maps) {
        // DOD-1 5: a smart card rule entry names a `piv` registry entry, any other entry a non-`piv` one
        if by_id(id).is_none_or(|e| e.iss != *iss || (e.kind == "piv") != map.is_some()) {
            return Err(PolicyError::Refused(format!("that identity provider is not registered for {label} by the root; nothing was signed")));
        }
    }
    for (id, _, phr) in listed.iter().flatten() {
        let kind = by_id(id).map(|e| e.kind.as_str()).unwrap_or_default();
        if !phr.is_empty() && !phr_allowed(kind, phr, gates) {
            return Err(phr_unproven(kind_name(kind)));
        }
    }
    let Some(gates) = gates else { return Ok(()) };
    let eff: Vec<IrProvider> = match (listed, stored) {
        (Some(l), _) => l,
        (None, Some(s)) => s.to_vec(),
        (None, None) => registry.iter().map(|e| (e.id.clone(), e.iss.clone(), Vec::new())).collect(),
    };
    let kinds: Vec<&str> = eff.iter().map(|(id, iss, _)| by_id(id).filter(|e| e.iss == *iss).map(|e| e.kind.as_str()).unwrap_or_default()).collect();
    if require_phr {
        for ((id, _, phr), kind) in eff.iter().zip(&kinds) {
            // a smart card sign-in is phishing-resistant by itself (DOD-1 5)
            if *kind != "piv" && (phr.is_empty() || !phr_allowed(kind, phr, Some(gates))) {
                let name = if kind.is_empty() || kind_name(kind) == "your identity provider" { id.as_str() } else { kind_name(kind) };
                return Err(phr_unproven(name));
            }
        }
    }
    if kinds.contains(&"logingov") && o.get("signin_max_days").and_then(Value::as_i64).is_none_or(|d| d > 30) {
        return Err(invalid("signin_max_days"));
    }
    Ok(())
}

/// ID-1 3.1, shape only: an IR-1 object a device reads from a carrier the root already checked, with no provider
/// registry and no gates (orgrules.ts `identityProblem` with `gates: null` and no registry). `baseline`: the
/// product's password baseline (Remote Spokes: 12). `issued`: the carrier's signing time.
pub fn identity_shape(identity: &Value, baseline: i64, issued: i64) -> Result<(), PolicyError> {
    identity_parts(identity, baseline, "this organization", issued, None).map(|_| ())
}

/// The IR-1 object, its listed providers, each listed provider's smart card `map` and `require_phishing_resistant`.
type IdentityParts<'a> = (&'a Obj, Option<Vec<IrProvider>>, Vec<Option<String>>, bool);

/// The registry-free part of `check_identity`.
fn identity_parts<'a>(identity: &'a Value, baseline: i64, label: &str, issued: i64, gates: Option<&[&str]>) -> Result<IdentityParts<'a>, PolicyError> {
    if !identity.is_object() {
        return Err(invalid("identity"));
    }
    let o = rule_obj(identity, IDENTITY_KEYS, &["v"], "")?;
    id_int(&o["v"], "v", 2, 2)?;
    if let Some(v) = o.get("min_password_length") {
        let floor = pj::as_int(Some(v)).filter(|n| *n <= 64).ok_or_else(|| invalid("min_password_length"))?;
        if floor < baseline {
            return Err(PolicyError::Refused(format!("the password minimum cannot be below Lucid's minimum of {baseline}")));
        }
    }
    let require_phr = match o.get("require_phishing_resistant") {
        None => false,
        Some(v) => id_bool(v, "require_phishing_resistant")?,
    };
    for (key, low, high) in [("session_max_minutes", 5, 1440), ("idle_max_minutes", 1, 60), ("signin_max_days", 1, 90)] {
        if let Some(v) = o.get(key) {
            id_int(v, key, low, high)?;
        }
    }
    if let Some(u) = o.get("passwordless_unlock") {
        check_unlock(u, issued, label, gates)?;
    }
    let (listed, maps) = match o.get("providers") {
        None => (None, Vec::new()),
        Some(v) => {
            let (l, m) = check_rule_providers(v)?;
            (Some(l), m)
        }
    };
    // DOD-1 5: `upn_map` exactly when a smart card provider maps by UPN
    let upn = maps.iter().any(|m| m.as_deref() == Some("upn"));
    match o.get("upn_map") {
        Some(v) if upn => check_upn_map(v)?,
        None if !upn => {}
        _ => return Err(invalid("upn_map")),
    }
    if let Some(v) = o.get("imported") {
        check_imported(v)?;
    }
    Ok((o, listed, maps, require_phr))
}

/// `_check_unlock`: IR-1 `passwordless_unlock`. Without `gates` (a device or the relay checking a policy the
/// signer already checked) the gate and `issued` checks are skipped, as in Python.
fn check_unlock(u: &Value, issued: i64, label: &str, gates: Option<&[&str]>) -> Result<(), PolicyError> {
    let at = "passwordless_unlock";
    let u = rule_obj(u, UNLOCK_KEYS, &[], at)?;
    let required = match u.get("required") {
        None => false,
        Some(v) => id_bool(v, "passwordless_unlock.required")?,
    };
    match u.get("enforce_at") {
        Some(v) => {
            let when = id_int(v, "passwordless_unlock.enforce_at", 0, MAX_INT)?;
            if gates.is_some() && when < issued {
                return Err(invalid("passwordless_unlock.enforce_at"));
            }
        }
        None if required => return Err(invalid("passwordless_unlock.enforce_at")),
        None => {}
    }
    if let Some(k) = u.get("kinds") {
        if gates.is_some_and(|g| !g.contains(&"G-KIND")) {
            return Err(PolicyError::Refused(format!("{label} cannot require a particular kind of authenticator yet; nothing was signed")));
        }
        let kinds = id_strings(k, "passwordless_unlock.kinds", 8, 1, 32)?;
        if kinds.is_empty() || !kinds.iter().all(|k| name_ok(k)) {
            return Err(invalid("passwordless_unlock.kinds"));
        }
    }
    let empty = Value::Array(Vec::new());
    let list = id_list(u.get("exceptions").unwrap_or(&empty), "passwordless_unlock.exceptions", EXCEPTIONS_MAX)?;
    for (i, e) in list.iter().enumerate() {
        let at = format!("passwordless_unlock.exceptions[{i}]");
        let x = rule_obj(e, EXCEPTION_KEYS, EXCEPTION_KEYS, &at)?;
        if !x["id"].as_str().is_some_and(|s| hex_ok(s, 16, 16) && re_core(s) == s) {
            return Err(invalid(&path(&at, "id")));
        }
        if !x["device"].as_str().is_some_and(exception_device_ok) {
            return Err(invalid(&path(&at, "device")));
        }
        if id_int(&x["until"], &path(&at, "until"), 0, MAX_INT)? > issued + EXCEPTION_LIFE {
            return Err(PolicyError::Refused(EXCEPTION_REFUSED.into()));
        }
    }
    let ids: Vec<&str> = list.iter().map(|e| e["id"].as_str().unwrap_or_default()).collect();
    let mut devices: Vec<&str> = list.iter().map(|e| e["device"].as_str().unwrap_or_default()).collect();
    devices.sort_unstable();
    devices.dedup();
    if ids.windows(2).any(|w| w[0].as_bytes() >= w[1].as_bytes()) || devices.len() != list.len() {
        return Err(invalid("passwordless_unlock.exceptions"));
    }
    Ok(())
}

/// `_check_imported`: IR-1 `imported`, sorted by `(provider, read_at)`, unique by `proposal_sha256`.
fn check_imported(v: &Value) -> Result<(), PolicyError> {
    let list = id_list(v, "imported", IMPORTED_MAX)?;
    for (i, item) in list.iter().enumerate() {
        let at = format!("imported[{i}]");
        let x = rule_obj(item, IMPORTED_KEYS, IMPORTED_KEYS, &at)?;
        if !x["provider"].as_str().is_some_and(name_ok) {
            return Err(invalid(&path(&at, "provider")));
        }
        id_int(&x["read_at"], &path(&at, "read_at"), 0, MAX_INT)?;
        if !x["proposal_sha256"].as_str().is_some_and(|h| hex_ok(h, 64, 64) && re_core(h) == h) {
            return Err(invalid(&path(&at, "proposal_sha256")));
        }
    }
    let keys: Vec<(&[u8], i64)> = list.iter().map(|x| (x["provider"].as_str().unwrap_or_default().as_bytes(), x["read_at"].as_i64().unwrap_or(0))).collect();
    let mut hashes: Vec<&str> = list.iter().map(|x| x["proposal_sha256"].as_str().unwrap_or_default()).collect();
    hashes.sort_unstable();
    hashes.dedup();
    if keys.windows(2).any(|w| w[0] >= w[1]) || hashes.len() != list.len() {
        return Err(invalid("imported"));
    }
    Ok(())
}

pub const EXCEPTION_REFUSED: &str =
    "that computer already had its one unlock exception, or the exception lasts too long; use the two-administrator lowering; nothing was signed";

// The relay signs nothing, so 3.2 and 3.3 run here only on the shared vectors (the signer and devices apply them).

/// 3.2, normative: does one requirement match the attested method array.
#[cfg_attr(not(test), allow(dead_code))]
pub fn method_matches(requirement: &str, evidence: &[String]) -> bool {
    let has = |x: &str| evidence.iter().any(|e| e == x);
    if requirement.contains(':') {
        if let Some(raw) = requirement.strip_prefix("amr:") {
            return has(raw);
        }
        return has(requirement);
    }
    has(requirement) || ["acr:", "acrs:", "aal:"].iter().any(|p| has(&format!("{p}{requirement}")))
}

/// 3.2: an attested method array is a signed string list (sorted by UTF-8 bytes, each once, at most 32 entries of 1
/// to 256 characters), and a value with ":" carries an evidence prefix (a raw `amr` value never has one).
#[cfg_attr(not(test), allow(dead_code))]
pub fn evidence_ok(evidence: &Value) -> bool {
    match canonical_strings(evidence, "methods", EVIDENCE_MAX, 0, 1, EVIDENCE_LEN) {
        Ok(list) => list.iter().all(|e| pj::printable(e) && (!e.contains(':') || EVIDENCE_PREFIXES.iter().any(|p| e.starts_with(p) && e.len() > p.len()))),
        Err(_) => false,
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn int_field(o: &Obj, key: &str) -> Option<i64> {
    o.get(key).and_then(Value::as_i64)
}

#[cfg_attr(not(test), allow(dead_code))]
fn bool_field(o: &Obj, key: &str) -> bool {
    matches!(o.get(key), Some(Value::Bool(true)))
}

#[cfg_attr(not(test), allow(dead_code))]
fn ir_list(v: Option<&Value>) -> Option<Vec<IrProvider>> {
    let a = v?.as_array()?;
    Some(
        a.iter()
            .filter_map(Value::as_object)
            .map(|p| (pj::s(p, "id"), pj::s(p, "iss"), p.get("phr_values").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()))
            .collect(),
    )
}

/// 3.3, normative: Ok when `new` is stronger than or equal to `old`, else Err with the first rule it lowers (in the
/// order of 3.3). `old` and `new` are the `identity` objects (None: absent, every field absent). `stored` is the
/// signer's stored effective provider set (an absent list means it); `used_devices` and `used_ids` the devices and
/// exception ids that ever had an exception for this org.
#[cfg_attr(not(test), allow(dead_code))]
pub fn identity_stronger_or_equal(
    old: Option<&Obj>,
    new: Option<&Obj>,
    stored: &[IrProvider],
    used_devices: &[String],
    used_ids: &[String],
) -> Result<(), &'static str> {
    let empty = Obj::new();
    let (old, new) = (old.unwrap_or(&empty), new.unwrap_or(&empty));
    let min = |o: &Obj| int_field(o, "min_password_length").unwrap_or(PASSWORD_BASELINE);
    if min(new) < min(old) {
        return Err("min_password_length");
    }
    if bool_field(old, "require_phishing_resistant") && !bool_field(new, "require_phishing_resistant") {
        return Err("require_phishing_resistant");
    }
    for key in ["session_max_minutes", "idle_max_minutes", "signin_max_days"] {
        match (int_field(old, key), int_field(new, key)) {
            (Some(_), None) => return Err(key),
            (Some(a), Some(b)) if b > a => return Err(key),
            _ => {}
        }
    }
    let unlock = |o: &Obj| o.get("passwordless_unlock").and_then(Value::as_object).cloned().unwrap_or_default();
    let (ou, nu) = (unlock(old), unlock(new));
    if bool_field(&ou, "required") && !bool_field(&nu, "required") {
        return Err("passwordless_unlock.required");
    }
    match (int_field(&ou, "enforce_at"), int_field(&nu, "enforce_at")) {
        (Some(_), None) => return Err("passwordless_unlock.enforce_at"),
        (Some(a), Some(b)) if b > a => return Err("passwordless_unlock.enforce_at"),
        _ => {}
    }
    if bool_field(&ou, "required") {
        let kinds = |u: &Obj| u.get("kinds").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>());
        match (kinds(&ou), kinds(&nu)) {
            (None, _) => {}
            (Some(_), None) => return Err("passwordless_unlock.kinds"),
            (Some(a), Some(b)) if !b.iter().all(|k| a.contains(k)) => return Err("passwordless_unlock.kinds"),
            _ => {}
        }
    }
    let resolve = |o: &Obj| ir_list(o.get("providers")).unwrap_or_else(|| stored.to_vec());
    let (op, np) = (resolve(old), resolve(new));
    if !np.iter().all(|(id, iss, _)| op.iter().any(|(i, s, _)| i == id && s == iss)) {
        return Err("providers");
    }
    // phr_values may only shrink while phishing-resistant sign-in is required
    if bool_field(old, "require_phishing_resistant") {
        for (id, iss, phr) in &np {
            let before = op.iter().find(|(i, s, _)| i == id && s == iss).map(|p| &p.2);
            if before.is_some_and(|b| !phr.iter().all(|x| b.contains(x))) {
                return Err("phr_values");
            }
        }
    }
    let exceptions = |u: &Obj| u.get("exceptions").and_then(Value::as_array).cloned().unwrap_or_default();
    let before = exceptions(&ou);
    for e in exceptions(&nu) {
        if before.contains(&e) {
            continue;
        }
        let device = e.get("device").and_then(Value::as_str).unwrap_or_default();
        let id = e.get("id").and_then(Value::as_str).unwrap_or_default();
        if used_devices.iter().any(|d| d == device) || used_ids.iter().any(|d| d == id) {
            return Err("exceptions");
        }
    }
    Ok(())
}

// ---- IC-1 identity cutover (docs/identity/contract-ic1.md 6.1, 6.2) --------------------------------------------

const CUTOVER_KEYS: &[&str] = &["v", "providers", "start", "end", "password_console"];
const CONSOLE_KEYS: &[&str] = &["principal", "device", "spki_sha256"];
const CUTOVER_PROVIDERS_MAX: usize = 8;
const CUTOVER_DAYS: (i64, i64) = (7, 90);
const CUTOVER_SIGNIN: &str = "A cutover needs a sign-in interval (signin_max_days); nothing was signed.";
#[cfg_attr(not(test), allow(dead_code))]
pub const CUTOVER_START: &str = "a cutover starts when the first policy that carries it is issued; nothing was signed";
#[cfg_attr(not(test), allow(dead_code))]
pub const CUTOVER_END_MOVED: &str = "a cutover's end may move to at least one day after this policy and at most 90 days after its start; nothing was signed";
/// `urn:lucid-meet:device:<16 hex>` (DEVICE_URI_RE).
const DEVICE_URI_PREFIX: &str = "urn:lucid-meet:device:";
pub const DIRECTORY_SHAPE: &str = "a directory page is {v, org, provider, snapshot, read_at, page, pages, verified_domains, users}";
pub const DIRECTORY_USER_SHAPE: &str = "a directory user is {sub, email, email_verified, name, active}";
pub const DIRECTORY_TOO_MANY: &str = "a directory page holds at most 500 users";
pub const DIRECTORY_PAGES: &str = "a directory snapshot has 1 to 40 pages";
pub const DIRECTORY_ORDER: &str = "the users of a directory page must be sorted by sub, each once";
pub const DIRECTORY_OUTSIDE: &str = "a directory user is outside the verified domains";
pub const RESULT_SHAPE: &str = "a merge result is {org, provider, request_sha256, results: [{principal, sub, state, words}]}";
const RESULT_KEYS: &[&str] = &["org", "provider", "request_sha256", "results"];
const RESULT_ROW_KEYS: &[&str] = &["principal", "sub", "state", "words"];
const RESULT_STATES: &[&str] = &["bound", "waiting", "held", "refused"];
pub const REQUEST_ROWS_MAX: usize = 500;
/// SSO_SUB_MAX: the longest IdP subject.
const SUB_MAX: usize = 255;
const DIRECTORY_NAME_MAX: usize = 256;

fn cut_bad(field: &str) -> PolicyError {
    PolicyError::Refused(format!("the cutover is not valid: {field}"))
}

/// `_ic_int`: a JSON integer (never a boolean or a float) from 0 to 2^53 - 1.
fn ic_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) if n.is_i64() || n.is_u64() => n.as_i64().filter(|x| (0..=MAX_INT).contains(x)),
        _ => None,
    }
}

/// `_ic_text`: 1 to `most` printable characters.
fn ic_text(v: &Value, most: usize) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty() && s.chars().count() <= most && pj::printable(s))
}

fn ic_email(v: &Value) -> bool {
    split_value(v).is_ok()
}

/// Exactly these keys.
fn exact_keys<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Obj> {
    v.as_object().filter(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

fn one(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Number(_))) && py_eq(v, 1)
}

fn device_uri_ok(s: &str) -> bool {
    s.strip_prefix(DEVICE_URI_PREFIX).is_some_and(|h| hex_ok(h, 16, 16))
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A UTC day in words ("December 31, 2026"), the `<date>` of the IC-1 sentences.
#[cfg_attr(not(test), allow(dead_code))]
pub fn day_words(t: i64) -> String {
    // civil from days (Howard Hinnant's algorithm)
    let z = t.div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{} {day}, {year}", MONTHS[(month - 1) as usize])
}

/// `check_cutover` (6.1), as the relay can check it: the shape, the providers against the org's registry, the
/// window and the console's principal under the policy's domains. The live certificate behind
/// `password_console` and the first-policy `start` are signer state (the relay checks `start <= issued`).
pub fn check_cutover(cut: &Value, policy: &Obj, terms: &SignerTerms, domains: &[&str], issued: i64) -> Result<(), PolicyError> {
    let label = policy.get("label").and_then(Value::as_str).filter(|l| !l.is_empty()).unwrap_or("this organization");
    let Some(c) = cut.as_object() else { return Err(cut_bad("identity_cutover")) };
    let mut extra: Vec<&str> = c.keys().map(String::as_str).filter(|k| !CUTOVER_KEYS.contains(k)).collect();
    extra.sort_unstable();
    if let Some(first) = extra.first() {
        return Err(cut_bad(first));
    }
    if let Some(missing) = CUTOVER_KEYS.iter().find(|k| !c.contains_key(**k)) {
        return Err(cut_bad(missing));
    }
    if !one(c.get("v")) {
        return Err(cut_bad("v"));
    }
    let ids: Vec<&str> = match c["providers"].as_array() {
        Some(a) if (1..=CUTOVER_PROVIDERS_MAX).contains(&a.len()) && a.iter().all(|p| p.as_str().is_some_and(slug_ok)) => a.iter().filter_map(Value::as_str).collect(),
        _ => return Err(cut_bad("providers")),
    };
    if ids.windows(2).any(|w| w[0] >= w[1]) {
        return Err(cut_bad("providers"));
    }
    let org = policy.get("org").and_then(Value::as_str).unwrap_or_default();
    let registry = terms.providers_of(org);
    if ids.iter().any(|id| registry.iter().find(|e| e.id == *id).is_none_or(|e| e.kind == "piv")) {
        return Err(PolicyError::Refused(format!("that identity provider is not registered for {label} by the root; nothing was signed")));
    }
    let start = ic_int(&c["start"]).filter(|s| *s >= 1 && *s <= issued).ok_or_else(|| cut_bad("start"))?;
    let span = ic_int(&c["end"]).map(|e| e - start);
    if span.is_none_or(|s| s % 86400 != 0 || !(CUTOVER_DAYS.0 * 86400..=CUTOVER_DAYS.1 * 86400).contains(&s)) {
        return Err(cut_bad("end"));
    }
    let Some(console) = exact_keys(&c["password_console"], CONSOLE_KEYS) else { return Err(cut_bad("password_console")) };
    if split_value(&console["principal"]).map_or(true, |(_, d)| !domains.contains(&d)) {
        return Err(cut_bad("password_console.principal"));
    }
    if !console["device"].as_str().is_some_and(device_uri_ok) {
        return Err(cut_bad("password_console.device"));
    }
    if !console["spki_sha256"].as_str().is_some_and(|s| hex_ok(s, 64, 64)) {
        return Err(cut_bad("password_console.spki_sha256"));
    }
    let identity = policy.get("identity").and_then(Value::as_object);
    if !identity.is_some_and(|i| i.contains_key("signin_max_days")) {
        return Err(refused(CUTOVER_SIGNIN));
    }
    Ok(())
}

/// The 6.2 sentence for an ended cutover changed by normal signing.
#[cfg_attr(not(test), allow(dead_code))]
pub fn cutover_ended_words(label: &str, end: i64) -> String {
    format!("Password sign-in for {label} ended on {}; reopening it needs the two-administrator lowering; nothing was signed", day_words(end))
}

/// 6.2 `cutover_stronger_or_equal(old, new, now)`: Ok when normal signing may replace `old` with `new` at `now`;
/// `issued` is the new policy's. Err carries the refusal words. A lowering (ID-1 3.8) skips this rule (3.10).
#[cfg_attr(not(test), allow(dead_code))]
pub fn cutover_stronger_or_equal(old: Option<&Obj>, new: Option<&Obj>, now: i64, issued: i64, label: &str) -> Result<(), String> {
    let label = if label.is_empty() { "this organization" } else { label };
    let Some(old) = old else {
        if new.is_some_and(|n| int_field(n, "start") != Some(issued)) {
            return Err(CUTOVER_START.into());
        }
        return Ok(());
    };
    let end = int_field(old, "end").unwrap_or(0);
    let start = int_field(old, "start").unwrap_or(0);
    if now < end {
        let Some(new) = new else { return Ok(()) };
        if int_field(new, "start") != Some(start) {
            return Err(CUTOVER_START.into());
        }
        let new_end = int_field(new, "end").unwrap_or(0);
        if new_end != end && !(new_end >= issued + 86400 && new_end <= start + 90 * 86400) {
            return Err(CUTOVER_END_MOVED.into());
        }
        return Ok(());
    }
    let ended = cutover_ended_words(label, end);
    let Some(new) = new else { return Err(ended) };
    let strip = |o: &Obj| o.iter().filter(|(k, _)| k.as_str() != "password_console").map(|(k, v)| (k.clone(), v.clone())).collect::<Obj>();
    if strip(new) == strip(old) {
        Ok(())
    } else {
        Err(ended)
    }
}

/// 5.2 D: `lp("lucid-meet-merge-directory-v1", canonical_json(page))`.
pub fn merge_directory_bytes(page: &Value) -> Res<Vec<u8>> {
    Ok(lp(&[b"lucid-meet-merge-directory-v1", &canonical_json(page)?]))
}

/// 5.6 R: `lp("lucid-meet-merge-result-v1", canonical_json({org, provider, request_sha256, results}))`.
pub fn merge_result_bytes(result: &Value) -> Res<Vec<u8>> {
    Ok(lp(&[b"lucid-meet-merge-result-v1", &canonical_json(result)?]))
}

/// 5.7 (revision 3) `held_sig` bytes: `lp("lucid-meet-merge-hold-v1", id, org, provider, stop_principal, subject,
/// idp_email, u64(until), u64(held_seq))`.
#[allow(clippy::too_many_arguments)]
pub fn merge_hold_bytes(id: &str, org: &str, provider: &str, stop_principal: &str, subject: &str, idp_email: &str, until: u64, held_seq: u64) -> Vec<u8> {
    let (until, seq) = (until.to_be_bytes(), held_seq.to_be_bytes());
    lp(&[b"lucid-meet-merge-hold-v1", id.as_bytes(), org.as_bytes(), provider.as_bytes(), stop_principal.as_bytes(), subject.as_bytes(), idp_email.as_bytes(), &until, &seq])
}

// ── IC-1c 7.3: the password console's `console_log` lines and the push outbox ──────────────────────────────

pub const CONSOLE_LOG_SHAPE: &str = "a console log line needs an event (a to z and _, at most 40) and a detail of at most 4 KB naming its org";
pub const PUSH_OUTBOX_SHAPE: &str = "an outbox line holds only request_id, org, provider, principal, email, plan_sha256 and state";
pub const PUSH_INTENT: &str = "idp_push_intent";
pub const PUSH_CREATE: &str = "idp_push_create";
pub const PUSH_FAILED: &str = "idp_push_failed";
const CONSOLE_LOG_MAX: usize = 4096;
const PUSH_IDP_ID_MAX: usize = 256;
const PUSH_PROVIDER_MAX: usize = 64;
const PUSH_OUTBOX_KEYS: [&str; 7] = ["request_id", "org", "provider", "principal", "email", "plan_sha256", "state"];
const PUSH_OUTBOX_STATES: [&str; 3] = ["intent", "created", "failed"];

/// `lp("lucid-meet-console-log-v1", event, canonical_json(detail))`: what the `password_console` key's
/// `console_log` proof covers.
pub fn console_log_bytes(event: &str, detail: &Value) -> Res<Vec<u8>> {
    Ok(lp(&[b"lucid-meet-console-log-v1", event.as_bytes(), &canonical_json(detail)?]))
}

fn lower_hex(v: &Value, len: usize) -> bool {
    v.as_str().is_some_and(|s| s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// `_push_detail`: the exact fields of a push event's detail.
fn check_push_detail(event: &str, detail: &Value) -> Res<()> {
    let required: &[&str] = match event {
        PUSH_INTENT => &["org", "provider", "principal", "email", "plan_sha256", "request_id"],
        PUSH_CREATE => &["org", "provider", "principal", "idp_id", "plan_sha256", "request_id"],
        _ => &["org", "provider", "principal", "plan_sha256", "request_id", "status"],
    };
    let mut allowed = required.to_vec();
    if event == PUSH_CREATE {
        allowed.push("reconciled");
    }
    let o = keys(detail, &allowed, required, &format!("an {event} detail"))?;
    text(&o["provider"], "provider", PUSH_PROVIDER_MAX)?;
    split_value(&o["principal"])?;
    if event == PUSH_INTENT {
        split_value(&o["email"])?;
    }
    if !lower_hex(&o["plan_sha256"], 64) {
        return Err("plan_sha256 must be 64 lower-case hex".into());
    }
    if !lower_hex(&o["request_id"], 32) {
        return Err("request_id must be 32 lower-case hex".into());
    }
    if event == PUSH_CREATE {
        text(&o["idp_id"], "idp_id", PUSH_IDP_ID_MAX)?;
        if o.get("reconciled").is_some_and(|r| *r != Value::Bool(true)) {
            return Err("reconciled is true when present".into());
        }
    }
    if event == PUSH_FAILED {
        let status = &o["status"];
        let http = matches!(status, Value::Number(n) if !n.is_f64() && n.as_i64().is_some_and(|s| (400..=499).contains(&s) && s != 409));
        if status.as_str() != Some("absent") && !http {
            return Err("status is an HTTP 4xx other than 409, or \"absent\"".into());
        }
    }
    Ok(())
}

/// `check_console_log`: an event of `^[a-z_]{1,40}$`, a detail object naming its `org` of at most 4 KB of canonical
/// JSON, and for the three push events their exact fields.
pub fn check_console_log(event: &Value, detail: &Value) -> Res<()> {
    let event_ok = event.as_str().is_some_and(|e| (1..=40).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    let org_ok = detail.get("org").and_then(Value::as_str).is_some_and(|o| (1..=32).contains(&o.len()) && o.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    if !event_ok || !detail.is_object() || !org_ok {
        return Err(CONSOLE_LOG_SHAPE.into());
    }
    if canonical_json(detail).map_err(|_| CONSOLE_LOG_SHAPE.to_owned())?.len() > CONSOLE_LOG_MAX {
        return Err(CONSOLE_LOG_SHAPE.into());
    }
    match event.as_str() {
        Some(e @ (PUSH_INTENT | PUSH_CREATE | PUSH_FAILED)) => check_push_detail(e, detail),
        _ => Ok(()),
    }
}

/// `check_push_outbox_line`: exactly the seven fields (never a credential, token or password), a known state, and an
/// intent's field rules.
pub fn check_push_outbox_line(line: &Value) -> Res<()> {
    let Some(o) = line.as_object() else { return Err(PUSH_OUTBOX_SHAPE.into()) };
    let exact = o.len() == PUSH_OUTBOX_KEYS.len() && PUSH_OUTBOX_KEYS.iter().all(|k| o.contains_key(*k));
    if !exact || !o["state"].as_str().is_some_and(|s| PUSH_OUTBOX_STATES.contains(&s)) {
        return Err(PUSH_OUTBOX_SHAPE.into());
    }
    let intent: Obj = ["org", "provider", "principal", "email", "plan_sha256", "request_id"].iter().map(|k| ((*k).to_owned(), o[*k].clone())).collect();
    check_push_detail(PUSH_INTENT, &Value::Object(intent))
}

/// 5.2 page rules of D: `{v: 1, org, provider, snapshot (32 hex), read_at, page, pages, verified_domains, users}`,
/// users sorted by `sub`, unique, at most 500, only at `verified_domains`; at most 40 pages.
pub const DIRECTORY_USERS_MAX: usize = 500;
pub const DIRECTORY_PAGES_MAX: i64 = 40;
const PAGE_KEYS: &[&str] = &["v", "org", "provider", "snapshot", "read_at", "page", "pages", "verified_domains", "users"];
const USER_KEYS: &[&str] = &["sub", "email", "email_verified", "name", "active"];

/// `check_merge_directory`: Err with the Python words.
pub fn check_directory_page(page: &Value) -> Result<(), String> {
    let Some(p) = exact_keys(page, PAGE_KEYS) else { return Err(DIRECTORY_SHAPE.into()) };
    let shape = one(p.get("v"))
        && p["org"].as_str().is_some_and(slug_ok)
        && p["provider"].as_str().is_some_and(slug_ok)
        && p["snapshot"].as_str().is_some_and(|s| hex_ok(s, 32, 32))
        && ic_int(&p["read_at"]).is_some()
        && p["users"].is_array()
        && p["verified_domains"].is_array();
    if !shape {
        return Err(DIRECTORY_SHAPE.into());
    }
    let pages = ic_int(&p["pages"]).filter(|n| (1..=DIRECTORY_PAGES_MAX).contains(n));
    if pages.is_none_or(|t| ic_int(&p["page"]).is_none_or(|n| !(1..=t).contains(&n))) {
        return Err(DIRECTORY_PAGES.into());
    }
    let raw = p["verified_domains"].as_array().map(Vec::as_slice).unwrap_or_default();
    let domains: Vec<&str> = raw.iter().filter_map(Value::as_str).collect();
    if !(1..=DOMAINS_MAX).contains(&raw.len()) || domains.len() != raw.len() || !domains.iter().all(|d| is_domain(d)) || domains.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DIRECTORY_SHAPE.into());
    }
    let users = p["users"].as_array().map(Vec::as_slice).unwrap_or_default();
    if users.len() > DIRECTORY_USERS_MAX {
        return Err(DIRECTORY_TOO_MANY.into());
    }
    for u in users {
        let fine = exact_keys(u, USER_KEYS).is_some_and(|u| {
            ic_text(&u["sub"], SUB_MAX)
                && ic_email(&u["email"])
                && u["email_verified"].is_boolean()
                && u["active"].is_boolean()
                && u["name"].as_str().is_some_and(|n| n.chars().count() <= DIRECTORY_NAME_MAX && (n.is_empty() || pj::printable(n)))
        });
        if !fine {
            return Err(DIRECTORY_USER_SHAPE.into());
        }
    }
    let subs: Vec<&str> = users.iter().filter_map(|u| u["sub"].as_str()).collect();
    if subs.windows(2).any(|w| w[0] >= w[1]) {
        return Err(DIRECTORY_ORDER.into());
    }
    if users.iter().any(|u| !domains.contains(&u["email"].as_str().and_then(|e| e.rsplit_once('@')).map_or("", |(_, d)| d))) {
        return Err(DIRECTORY_OUTSIDE.into());
    }
    Ok(())
}

/// `check_merge_result`: the results R of one request (5.6); Err with `RESULT_SHAPE`.
pub fn check_merge_result(result: &Value) -> Result<(), String> {
    let Some(r) = exact_keys(result, RESULT_KEYS) else { return Err(RESULT_SHAPE.into()) };
    let head = r["org"].as_str().is_some_and(slug_ok)
        && r["provider"].as_str().is_some_and(slug_ok)
        && r["request_sha256"].as_str().is_some_and(|s| hex_ok(s, 64, 64))
        && r["results"].as_array().is_some_and(|a| a.len() <= REQUEST_ROWS_MAX);
    if !head {
        return Err(RESULT_SHAPE.into());
    }
    for row in r["results"].as_array().into_iter().flatten() {
        let fine = exact_keys(row, RESULT_ROW_KEYS).is_some_and(|o| {
            ic_email(&o["principal"])
                && ic_text(&o["sub"], SUB_MAX)
                && o["state"].as_str().is_some_and(|s| RESULT_STATES.contains(&s))
                && o["words"].as_str().is_some_and(|w| w.chars().count() <= crate::meet_common::REASON_MAX)
        });
        if !fine {
            return Err(RESULT_SHAPE.into());
        }
    }
    Ok(())
}

// ---- the org policy -------------------------------------------------------------------------------------------

fn covered(principal: &Value, domains: &[&str], what: &str) -> Res<()> {
    let (_, domain) = split_value(principal)?;
    if !domains.contains(&domain) {
        return Err(format!("{what}: {} is not covered by this policy's domains", pj::py_str(principal)));
    }
    Ok(())
}

fn service<'a>(principal: &'a Value, domains: &[&str], what: &str) -> Res<&'a str> {
    let (local, domain) = split_value(principal)?;
    match domain.strip_prefix(APPS_PREFIX) {
        Some(rest) if domains.contains(&rest) => Ok(local),
        _ => Err(format!("{what} must be <name>@apps.<one of this policy's domains>")),
    }
}

/// True when some entry equals an earlier one (`len(set(x)) != len(x)`).
fn has_dup<T: PartialEq>(items: &[T]) -> bool {
    (1..items.len()).any(|i| items[..i].contains(&items[i]))
}

fn choice<'a>(v: &'a Value, choices: &[&str], what: &str) -> Res<&'a str> {
    v.as_str().filter(|s| choices.contains(s)).ok_or_else(|| format!("{what} must be {}", choices.join(" or ")))
}

fn methods(v: &Value, allowed: &[&str], what: &str, low: usize) -> Res<()> {
    if !list(v, what, allowed.len(), low)?.iter().all(|m| m.as_str().is_some_and(|m| allowed.contains(&m))) {
        return Err(format!("{what} may list only {}", allowed.join(", ")));
    }
    Ok(())
}

/// One rule object of WA-1 section 3.3 (every field optional).
pub fn check_guest_rule(rule: &Value, what: &str) -> Res<()> {
    let r = keys(rule, RULE_KEYS, &[], what)?;
    canonical_json(rule)?;
    if let Some(m) = r.get("match") {
        for x in list(m, &format!("{what}'s match"), GUEST_MATCH_MAX, 1)? {
            let ok = x.as_str().is_some_and(|s| GUEST_CLASSES.contains(&s) || (s.chars().count() <= 253 && s.split('.').all(label_ok)));
            if !ok {
                return Err(format!("{what}'s match lists *, unverified, verified, us-gov or lower-case DNS names"));
            }
        }
    }
    if r.get("allow").is_some_and(|a| !a.is_boolean()) {
        return Err(format!("{what}'s allow must be true or false"));
    }
    if let Some(v) = r.get("verify") {
        methods(v, GUEST_METHODS, &format!("{what}'s verify"), 0)?;
    }
    for (key, choices) in RULE_CHOICES {
        if let Some(v) = r.get(key) {
            choice(v, choices, &format!("{what}'s {key}"))?;
        }
    }
    for (key, low, high) in RULE_RANGES {
        if let Some(v) = r.get(key) {
            int(v, &format!("{what}'s {key}"), low, high)?;
        }
    }
    Ok(())
}

/// A list of at most 20 rule objects (`guests.rules`; the relay's `guest_rules`).
pub fn check_guest_rules(rules: &Value, what: &str) -> Res<()> {
    for r in list(rules, what, GUEST_RULES_MAX, 0)? {
        check_guest_rule(r, "a guest rule")?;
    }
    Ok(())
}

fn check_guests(v: &Value) -> Res<()> {
    let g = keys(v, GUESTS_KEYS, &[], "guests")?;
    for (key, choices) in GUESTS_CHOICES {
        if let Some(x) = g.get(key) {
            choice(x, choices, &format!("guests.{key}"))?;
        }
    }
    if let Some(r) = g.get("rules") {
        check_guest_rules(r, "guests.rules")?;
    }
    Ok(())
}

/// GF-1 section 6: `giphy` on or off; `rating` (g, pg, pg-13, r) and `key` (1 to 64 ASCII letters and digits) only when on.
fn gifs_ok(v: &Value) -> bool {
    let Some(g) = v.as_object() else { return false };
    if !g.keys().all(|k| GIFS_KEYS.contains(&k.as_str())) {
        return false;
    }
    let on = match g.get("giphy").and_then(Value::as_str) {
        Some("on") => true,
        Some("off") => false,
        _ => return false,
    };
    if !on && g.len() > 1 {
        return false;
    }
    let rating_ok = g.get("rating").is_none_or(|r| r.as_str().is_some_and(|r| GIFS_RATINGS.contains(&r)));
    let key_ok = g.get("key").is_none_or(|k| {
        k.as_str().is_some_and(|k| !k.is_empty() && k.len() <= GIFS_KEY_MAX && k.bytes().all(|b| b.is_ascii_alphanumeric()))
    });
    rating_ok && key_ok
}

/// AP-1 section 2.1: a JSON integer (never a boolean or a number with a fraction) from `lo` to `hi`.
fn protect_int(v: Option<&Value>, lo: i64, hi: i64) -> Option<Option<i64>> {
    match v {
        None => Some(None),
        Some(v) => v.as_i64().filter(|n| (lo..=hi).contains(n)).map(Some),
    }
}

/// AP-1 section 2.1: a version like 17, 17.2 or 17.2.1 (1 or 2 digits per part, at most three parts).
fn protect_version_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() <= 3 && parts.iter().all(|p| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// PE-1 2: rules 1 to 8 in order over `domains` (this policy's) and the root's `org_domains`; rule 5 is a refusal,
/// the others are shape errors. Keys are checked in sorted order.
fn check_people(v: &Value, domains: &[&str], terms: &SignerTerms) -> Result<(), PolicyError> {
    // 1
    let p = v.as_object().filter(|p| p.keys().all(|k| PEOPLE_KEYS.contains(&k.as_str()))).ok_or_else(|| bad(PEOPLE_SHAPE))?;
    let emails = p.get("emails").and_then(Value::as_object).ok_or_else(|| bad(PEOPLE_SHAPE))?;
    // 2
    if p.get("hide_principal").is_some_and(|h| !h.is_boolean()) {
        return Err(bad(PEOPLE_HIDE));
    }
    // 3
    if !(1..=PEOPLE_MAX).contains(&emails.len()) {
        return Err(bad(PEOPLE_COUNT));
    }
    let mut people: Vec<(&str, &Value)> = emails.iter().map(|(k, v)| (k.as_str(), v)).collect();
    people.sort_unstable_by(|a, b| a.0.cmp(b.0));
    // 4 (no newline anywhere: re_core accepts one trailing newline like Python's `$`, Swift and Kotlin do not)
    for (principal, _) in &people {
        if principal.contains('\n') || !split_principal(principal).is_ok_and(|(_, d)| !d.starts_with(APPS_PREFIX) && d != PEOPLE_GUEST) {
            return Err(bad(PEOPLE_PRINCIPAL));
        }
    }
    // 5
    for (principal, _) in &people {
        if !people_domain_holds(principal, domains, terms) {
            let holder = terms.org_of(&principal_domain(principal));
            return Err(refused(&PEOPLE_FOREIGN.replace("{principal}", principal).replace("{org}", &holder)));
        }
    }
    // 6
    for (_, email) in &people {
        let ok = email.as_str().is_some_and(|e| {
            !e.contains('\n') && e.chars().count() <= PEOPLE_EMAIL_MAX && split_principal(e).is_ok_and(|(_, d)| !d.starts_with(APPS_PREFIX) && domains.contains(&d))
        });
        if !ok {
            return Err(bad(PEOPLE_EMAIL));
        }
    }
    // 7
    if people.iter().any(|(principal, email)| email.as_str() == Some(*principal)) {
        return Err(bad(PEOPLE_SAME));
    }
    // 8
    let mut seen: HashSet<&str> = HashSet::new();
    if !people.iter().filter_map(|(_, e)| e.as_str()).all(|e| seen.insert(e)) {
        return Err(bad(PEOPLE_DUPLICATE));
    }
    Ok(())
}

/// PE-1 2 rule 5: the principal's domain (lower case, after the last `@`) is one of `domains` (the policy's own) or
/// is assigned to no organization in the signer terms.
pub fn people_domain_holds(principal: &str, domains: &[&str], terms: &SignerTerms) -> bool {
    let domain = principal_domain(principal);
    domains.contains(&domain.as_str()) || terms.org_of(&domain).is_empty()
}

/// PE-1 4 (docs/people/contract.md in MeetingHubaddon): `(work email, hide_principal)` of a principal when exactly one
/// of `policies` (the verified, in-force org policies the caller holds, the pinned newest of each org) lists it in
/// `people.emails` and rule 5 still holds for it under `terms` (the current signer terms); None for none or more than
/// one. Pure: nothing a server sends about work emails is used. Python's `meet_org_policy.work_email`.
pub fn work_email<'a>(principal: &str, terms: &SignerTerms, policies: impl IntoIterator<Item = &'a Obj>) -> Option<(String, bool)> {
    let mut found: Option<(String, bool)> = None;
    for policy in policies {
        let people = policy.get("people").and_then(Value::as_object);
        let Some(email) = people.and_then(|p| p.get("emails")).and_then(Value::as_object).and_then(|e| e.get(principal)).and_then(Value::as_str) else {
            continue;
        };
        let domains: Vec<&str> = policy.get("domains").and_then(Value::as_array).map(|d| d.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if !people_domain_holds(principal, &domains, terms) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some((email.to_string(), people.and_then(|p| p.get("hide_principal")) == Some(&Value::Bool(true))));
    }
    found
}

/// PE-1 2, signer and relay only: the PEOPLE_CLAIMED words for the first principal (sorted) of this policy's
/// `people.emails` that another org's current (unexpired) policy already lists; None when there is none.
pub fn people_claimed<'a>(policy: &Obj, others: impl Iterator<Item = &'a Obj>, now: f64) -> Option<String> {
    let mine = policy.get("people").and_then(|x| x.get("emails")).and_then(Value::as_object)?;
    let others: Vec<&Obj> = others.filter(|o| o.get("org") != policy.get("org") && !expired(o, now)).collect();
    let mut principals: Vec<&String> = mine.keys().collect();
    principals.sort_unstable();
    principals.into_iter().find_map(|principal| {
        let holder = others.iter().find(|o| o.get("people").and_then(|x| x.get("emails")).and_then(Value::as_object).is_some_and(|e| e.contains_key(principal.as_str())))?;
        Some(PEOPLE_CLAIMED.replace("{principal}", principal).replace("{org}", &pj::s(holder, "org")))
    })
}

/// AP-1 section 2.1: the shape first, then the fields in table order; the first failure is the sentence.
fn check_protect(v: &Value) -> Res<()> {
    let p = v.as_object().filter(|p| !p.is_empty() && p.keys().all(|k| PROTECT_KEYS.contains(&k.as_str()))).ok_or(PROTECT_SHAPE)?;
    for key in PROTECT_DATA_KEYS {
        if p.get(*key).is_some_and(|x| !x.as_str().is_some_and(|x| PROTECT_DATA_VALUES.contains(&x))) {
            return Err(format!("protect.{key} must be allow or refuse"));
        }
    }
    if p.contains_key("lock") && protect_int(p.get("lock"), 1, 240).is_none() {
        return Err(PROTECT_LOCK.into());
    }
    if let Some(o) = p.get("offline") {
        let o = o.as_object().filter(|o| !o.is_empty() && o.keys().all(|k| PROTECT_OFFLINE_KEYS.contains(&k.as_str()))).ok_or(PROTECT_OFFLINE)?;
        let block_h = protect_int(o.get("block_h"), 1, 720).ok_or(PROTECT_OFFLINE)?;
        let wipe_d = protect_int(o.get("wipe_d"), 1, 365).ok_or(PROTECT_OFFLINE)?;
        if let (Some(b), Some(w)) = (block_h, wipe_d) {
            if w * 24 <= b {
                return Err(PROTECT_OFFLINE.into());
            }
        }
    }
    if p.get("rooted").is_some_and(|x| !x.as_str().is_some_and(|x| PROTECT_ROOTED_VALUES.contains(&x))) {
        return Err(PROTECT_ROOTED.into());
    }
    if let Some(m) = p.get("min_os") {
        let m = m.as_object().filter(|m| !m.is_empty() && m.keys().all(|k| PROTECT_MIN_OS_KEYS.contains(&k.as_str()))).ok_or(PROTECT_MIN_OS)?;
        if !m.values().all(|x| x.as_str().is_some_and(protect_version_ok)) {
            return Err(PROTECT_MIN_OS.into());
        }
    }
    Ok(())
}

fn check_web_devices(v: &Value) -> Res<()> {
    let w = keys(v, WEB_DEVICES_KEYS, &[], "web_devices")?;
    if w.get("allow").is_some_and(|a| !a.is_boolean()) {
        return Err("web_devices.allow must be true or false".into());
    }
    if let Some(h) = w.get("max_hours") {
        int(h, "web_devices.max_hours", 1, WEB_HOURS_MAX)?;
    }
    if let Some(m) = w.get("verify") {
        methods(m, WEB_VERIFY, "web_devices.verify", 1)?;
    }
    Ok(())
}

/// A key hash: SHA-256 of a SubjectPublicKeyInfo DER, unpadded base64url (43 characters).
pub fn key_sha256(spki: &[u8]) -> String {
    crate::codec::b64u(&crate::codec::sha256(spki))
}

/// What the SSO service signs in a guest verification result (WA-1 section 2.4 step 6).
#[allow(clippy::too_many_arguments)]
pub fn guest_verify_bytes(room: &str, key: &str, email: &str, domain: &str, method: &str, idp: &str, aal: &str, ocsp: &str, at: i64, exp: i64) -> Vec<u8> {
    let (a, e) = ((at as u64).to_be_bytes(), (exp as u64).to_be_bytes());
    lp(&[b"lucid-meet-guest-verify-v1", b"1", room.as_bytes(), key.as_bytes(), email.as_bytes(), domain.as_bytes(), method.as_bytes(), idp.as_bytes(), aal.as_bytes(), ocsp.as_bytes(), &a, &e])
}

/// Every field rule and limit of an org policy, and its domains against the root's `org_domains` (Refused with
/// DOMAIN_REFUSED). Bad for any other problem. Every `sharing` field is accepted (`check_policy_fields` with None).
pub fn check_policy(policy: &Value, terms: &SignerTerms) -> Result<(), PolicyError> {
    check_policy_fields(policy, terms, None)
}

/// `check_policy(sharing_fields=)` (FE-1p 4.3): `sharing_fields` are the `sharing` fields accepted (the signer passes
/// `SHARING_ENABLED`); None accepts every field of 4.2.
pub fn check_policy_fields(policy: &Value, terms: &SignerTerms, sharing_fields: Option<&[&str]>) -> Result<(), PolicyError> {
    let p = keys(policy, TOP_KEYS, REQUIRED, "the policy")?;
    canonical_json(policy)?; // no null, no float anywhere
    if !py_eq(p.get("v"), 1) {
        return Err(bad("the policy must be version 1"));
    }
    let org = p["org"].as_str().filter(|o| slug_ok(o)).ok_or("org must be 1 to 32 of a-z, 0-9 and -")?;
    text(&p["label"], "label", LABEL_MAX)?;
    let raw_domains = list(&p["domains"], "domains", DOMAINS_MAX, 1)?;
    let assigned = terms.org_domains.get(org);
    let mut domains: Vec<&str> = Vec::new();
    for d in raw_domains {
        let Some(ds) = d.as_str().filter(|x| is_domain(x)) else {
            return Err(PolicyError::Bad(format!("{} is not a lower-case DNS name", repr(d))));
        };
        if ds.starts_with(APPS_PREFIX) || !assigned.is_some_and(|a| a.iter().any(|x| x == ds)) {
            return Err(refused(DOMAIN_REFUSED));
        }
        domains.push(ds);
    }
    int(&p["seq"], "seq", 1, MAX_INT)?;
    let issued = int(&p["issued"], "issued", 1, MAX_INT)?;
    let expires = int(&p["expires"], "expires", 1, MAX_INT)?;
    if !(1..=LIFE_MAX).contains(&(expires - issued)) {
        return Err(bad("expires must be after issued, at most 90 days later"));
    }
    for key in ["admins", "archive_reviewers", "workflows"] {
        if let Some(v) = p.get(key) {
            for x in list(v, key, PRINCIPALS_MAX, 0)? {
                covered(x, &domains, key)?;
            }
        }
    }
    let mut services: Vec<&Value> = Vec::new();
    let mut devices: Vec<&Value> = Vec::new();
    if let Some(a) = p.get("archive") {
        let arch = keys(a, ARCHIVE_KEYS, ARCHIVE_KEYS, "archive")?;
        if service(&arch["principal"], &domains, "the archive principal")? != "archive" {
            return Err(bad("the archive principal must be archive@apps.<domain>"));
        }
        check_device_id(&arch["device"])?;
        if !arch["host"].as_str().is_some_and(is_domain) {
            return Err(bad("the archive host must be a DNS name"));
        }
        int(&arch["since"], "archive.since", 1, MAX_INT)?;
        services.push(&arch["principal"]);
        devices.push(&arch["device"]);
    }
    let empty = Value::Array(Vec::new());
    for app in list(p.get("apps").unwrap_or(&empty), "apps", APPS_MAX, 0)? {
        let a = keys(app, APP_KEYS, APP_REQUIRED, "an app")?;
        let local = service(&a["principal"], &domains, "an app principal")?;
        if !slug_ok(local) || local == "archive" {
            return Err(bad("an app is <name>@apps.<domain>, name not archive"));
        }
        check_device_id(&a["device"])?;
        text(&a["name"], "an app's name", LABEL_MAX)?;
        let kind = a["type"].as_str();
        if !kind.is_some_and(|t| APP_TYPES.contains(&t)) {
            return Err(bad(APP_TYPE_WORDS));
        }
        if kind == Some(API_APP_TYPE) && a.contains_key("commands") {
            return Err(bad(API_APP_COMMANDS)); // API-1c 2.3
        }
        if !a["scope"].as_str().is_some_and(|s| SCOPES.contains(&s)) {
            return Err(bad("an app's scope must be mentions or all"));
        }
        if kind != Some("bot") && a["scope"].as_str() != Some("all") {
            return Err(bad("webhook and workflows apps must have scope all"));
        }
        if !a["host"].as_str().is_some_and(is_domain) {
            return Err(bad("an app's host must be a DNS name"));
        }
        if let Some(d) = a.get("description") {
            text(d, "an app's description", 0)?;
        }
        if let Some(i) = a.get("icon_sha256") {
            if !i.as_str().is_some_and(|i| hex_ok(i, 64, 64)) {
                return Err(bad("icon_sha256 must be 64 lower-case hex digits"));
            }
        }
        let mut names: Vec<&str> = Vec::new();
        for cmd in list(a.get("commands").unwrap_or(&empty), "commands", COMMANDS_MAX, 0)? {
            let c = keys(cmd, COMMAND_KEYS, &["name"], "a command")?;
            let Some(n) = c["name"].as_str().filter(|n| slug_ok(n)) else {
                return Err(bad("a command name must be 1 to 32 of a-z, 0-9 and -"));
            };
            for k in ["description", "usage"] {
                if let Some(x) = c.get(k) {
                    text(x, &format!("a command's {k}"), 0)?;
                }
            }
            names.push(n);
        }
        if has_dup(&names) {
            return Err(bad("an app lists a command twice"));
        }
        for other in list(a.get("cross_org").unwrap_or(&empty), "cross_org", CROSS_ORG_MAX, 0)? {
            if !other.as_str().is_some_and(|o| slug_ok(o) && o != org) {
                return Err(bad("cross_org lists other organizations' ids"));
            }
        }
        services.push(&a["principal"]);
        devices.push(&a["device"]);
    }
    if has_dup(&services) || has_dup(&devices) {
        return Err(bad("two services share a principal or a device"));
    }
    if let Some(x) = p.get("external_archives") {
        if !x.as_str().is_some_and(|x| EXTERNAL_ARCHIVES.contains(&x)) {
            return Err(bad("external_archives must be allow or refuse"));
        }
    }
    for x in list(p.get("external_apps").unwrap_or(&empty), "external_apps", PRINCIPALS_MAX, 0)? {
        let (_, domain) = split_value(x)?;
        match domain.strip_prefix(APPS_PREFIX) {
            Some(rest) if !domains.contains(&rest) => {}
            _ => return Err(bad("external_apps lists other organizations' app principals")),
        }
    }
    if let Some(r) = p.get("retention") {
        for (kind, days) in keys(r, RETENTION_KINDS, &[], "retention")? {
            int(days, &format!("retention.{kind}"), if kind == "canvas" { 0 } else { 1 }, RETENTION_MAX)?;
        }
    }
    if let Some(identity) = p.get("identity") {
        if terms.version < 3 {
            return Err(refused("identity rules need the root's signer policy version 3; nothing was signed"));
        }
        check_identity(identity, terms, org, p["label"].as_str().unwrap_or(org), issued, None, None)?;
    }
    if let Some(cut) = p.get("identity_cutover") {
        check_cutover(cut, p, terms, &domains, issued)?;
    }
    if let Some(g) = p.get("guests") {
        check_guests(g)?;
    }
    if let Some(w) = p.get("web_devices") {
        check_web_devices(w)?;
    }
    if let Some(n) = p.get("notify") {
        let ok = n.as_object().is_some_and(|o| o.len() == 1 && o.get("previews").and_then(Value::as_str) == Some("off"));
        if !ok {
            return Err(bad(NOTIFY_SHAPE));
        }
    }
    if let Some(v) = p.get("video") {
        let got = keys(v, VIDEO_KEYS, &["background"], "video")?;
        let background = got["background"].as_str().filter(|b| VIDEO_BACKGROUNDS.contains(b));
        let Some(background) = background else {
            return Err(bad("video.background must be none, blur or team"));
        };
        if let Some(i) = got.get("team_image") {
            if !i.as_str().is_some_and(|i| hex_ok(i, 64, 64)) {
                return Err(bad("video.team_image must be 64 lower-case hex digits"));
            }
        }
        if background == "team" && !got.contains_key("team_image") {
            return Err(bad("a team background needs video.team_image"));
        }
        if let Some(c) = got.get("change") {
            if !c.as_str().is_some_and(|c| VIDEO_CHANGES.contains(&c)) {
                return Err(bad("video.change must be allow or refuse"));
            }
        }
    }
    if let Some(w) = p.get("watch") {
        if !w.as_str().is_some_and(|w| WATCH_VALUES.contains(&w)) {
            return Err(bad(WATCH_SHAPE));
        }
    }
    if let Some(g) = p.get("gifs") {
        if !gifs_ok(g) {
            return Err(bad(GIFS_SHAPE));
        }
    }
    if let Some(x) = p.get("protect") {
        check_protect(x).map_err(|e| bad(&e))?;
    }
    if let Some(b) = p.get("backup") {
        let Some(b) = b.as_str().filter(|b| BACKUP_VALUES.contains(b)) else { return Err(bad(BACKUP_SHAPE)) };
        if terms.government && b == "person" {
            return Err(refused(BACKUP_HIGH));
        }
    }
    if let Some(b) = p.get("backup_passkey") {
        if !b.as_str().is_some_and(|b| BACKUP_PASSKEY_VALUES.contains(&b)) {
            return Err(bad(BACKUP_PASSKEY_SHAPE));
        }
    }
    if let Some(i) = p.get("intune") {
        let guid = |o: &Obj, k: &str| o.get(k).and_then(Value::as_str).is_some_and(tenant_id);
        let ok = i.as_object().is_some_and(|o| {
            o.len() == 3 && guid(o, "tenant") && guid(o, "client_id") && o.get("cloud").and_then(Value::as_str).is_some_and(|c| INTUNE_CLOUDS.contains(&c))
        });
        if !ok {
            return Err(bad(INTUNE_SHAPE));
        }
    }
    if let Some(x) = p.get("people") {
        check_people(x, &domains, terms)?;
    }
    if let Some(a) = p.get("ai") {
        check_ai(a, terms)?;
    }
    if let Some(s) = p.get("sharing") {
        let domains: Vec<&str> = p["domains"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        check_sharing(s, p["org"].as_str().unwrap_or_default(), &domains, sharing_fields)?;
    }
    if let Some(s) = p.get("storage") {
        check_storage(s)?;
        // SD-1 6.2: the cloud of the org's Entra provider in the root-signed registry (ID-1 signer policy v3)
        let cloud = s.get("cloud").and_then(Value::as_str).unwrap_or("global");
        let org = p["org"].as_str().unwrap_or_default();
        if let Some(e) = terms.providers_of(org).into_iter().find(|e| e.kind == "entra" && e.cloud != cloud) {
            let label = p["label"].as_str().unwrap_or(org);
            return Err(PolicyError::Refused(format!("storage.cloud must be {}, the cloud of {label}'s Microsoft sign-in", e.cloud)));
        }
    }
    if let Some(s) = p.get("lan_scope") {
        if !lan_scope_ok(s) {
            return Err(bad(LAN_SCOPE_SHAPE));
        }
    }
    if let Some(c) = p.get("own_network_chat") {
        if !c.as_str().is_some_and(|c| OWN_NETWORK_CHAT_VALUES.contains(&c)) {
            return Err(bad(OWN_NETWORK_CHAT_SHAPE));
        }
    }
    Ok(())
}

/// The effective retention days of a kind in a checked policy (None: kept forever). SC-1c wire contract
/// section 2: `call` absent takes the days of `group`.
pub fn retention_days(policy: &Obj, kind: &str) -> Option<i64> {
    let r = policy.get("retention")?;
    match r.get(kind).and_then(Value::as_i64) {
        None if kind == "call" => r.get("group").and_then(Value::as_i64),
        got => got,
    }
}

/// BG-1 section 2.1: `(background, team_image, change)` of a checked policy, with the absent values filled
/// (`team_image` "", `change` "allow"); None without `video`.
pub fn video(policy: Option<&Obj>) -> Option<(String, String, String)> {
    let v = policy?.get("video")?.as_object()?;
    let text = |k: &str, d: &str| v.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
    Some((text("background", ""), text("team_image", ""), text("change", "allow")))
}

/// BG-1 section 2.3: the default marker ("", `none`, `blur` or `team:<sha256>`).
pub fn video_default(policy: Option<&Obj>) -> String {
    match video(policy) {
        None => String::new(),
        Some((b, image, _)) if b == "team" => format!("team:{image}"),
        Some((b, _, _)) => b,
    }
}

/// AW-1 section 2.1: `allow` or `refuse` (absent, or no policy, means refuse).
pub fn watch(policy: Option<&Obj>) -> &'static str {
    if policy.and_then(|p| p.get("watch")).and_then(Value::as_str) == Some("allow") { "allow" } else { "refuse" }
}

/// MV-2d section 4: `person` or `off` for a person whose covering policy is `policy`. A government (High)
/// deployment is always `off`; else the policy's `backup`; else `person` (the Standard default; the signer writes
/// `off` into a Managed org's policy).
pub fn backup(policy: Option<&Obj>, government: bool) -> &'static str {
    if government || policy.and_then(|p| p.get("backup")).and_then(Value::as_str) == Some("off") { "off" } else { "person" }
}

// ---- AI-1: the `ai` key, its gates and the members-only AI map (docs/ai/contract.md 1, 2) ----------------------

const AI_KEYS: &[&str] = &[
    "v", "enabled", "who", "order", "classes", "cui_classes", "default_class", "frontier_classes",
    "redact_for_frontier", "frontier", "models", "device_models", "embedding", "deadlines_ms", "budgets", "org_index",
    "map_sha256", "local_mcp", "phone_order", "speech", "support_engineer",
];
/// R6.1: the fields of `ai.speech` and the Hub speech model sizes `computer_model` may name.
const AI_SPEECH_KEYS: &[&str] = &["online", "computer_model"];
pub const AI_SPEECH_MODELS: &[&str] = &["tiny", "base", "small", "medium", "large-v3", "large-v3-turbo"];
pub const AI_ORDER: &str = "ai.order must list device, org or frontier, each once";
pub const AI_PHONE_ORDER: &str = "ai.phone_order must list device, org or frontier, each once";
pub const AI_SPEECH: &str =
    "ai.speech must have online (true or false) and computer_model (tiny, base, small, medium, large-v3 or large-v3-turbo)";
/// R6.1: the release of the Hub, the iPhone and Android that knows `phone_order`, `speech` and an empty `order`.
const AI_CLIENTS_R6: [(&str, &str); 3] = [("hub", "0.99.7.1"), ("ios", "0.99.7.1"), ("android", "0.99.7.1")];
pub const AI_R6_TOO_SOON: &str = "These AI rules need every Meeting Hub, iPhone and Android app at 0.99.7.1 or later. Raise the relay's minimum app versions first.";
/// API-1c 10.6: the fields of `ai.local_mcp` and the Hub-local MCP tools it may name.
const AI_LOCAL_MCP_KEYS: &[&str] = &["enabled", "classes", "tools", "send"];
pub const LOCAL_MCP_TOOLS: &[&str] =
    &["search", "read_conversation", "list_meetings", "read_meeting_notes", "draft_reply", "send_message"];
pub const AI_LOCAL_MCP: &str = "ai.local_mcp must be an object of enabled, classes, tools and send";
pub const AI_LOCAL_MCP_ENABLED: &str = "ai.local_mcp.enabled must be true or false";
pub const AI_LOCAL_MCP_CLASSES: &str = "ai.local_mcp.classes must be classes and never CUI";
pub const AI_LOCAL_MCP_TOOLS: &str = "ai.local_mcp.tools must name local MCP tools";
pub const AI_LOCAL_MCP_SEND: &str = "ai.local_mcp.send needs send_message";
pub const AI_LOCAL_MCP_STANDARD: &str = "AI apps on people's computers (ai.local_mcp) need an enterprise license.";
/// The API-1c release of the Hub and the iPhone (`api` apps and `ai.local_mcp`).
const API_1C_CLIENTS: [(&str, &str); 2] = [("hub", "0.99.0"), ("ios", "0.99.0")];
pub const API_APP_TOO_SOON: &str =
    "API apps need every Meeting Hub and iPhone app at 0.99.0 or later. Raise the relay's minimum app versions first.";
pub const LOCAL_MCP_TOO_SOON: &str = "AI apps on people's computers need every Meeting Hub and iPhone app at 0.99.0 or later. Raise the relay's minimum app versions first.";
const AI_ROUTES: &[&str] = &["device", "org", "frontier"];
const AI_ACCESS: &[&str] = &["org", "personal", "either", "none"];
const AI_PLANS: &[&str] = &["business", "any"];
const AI_LIST_MAX: usize = 50;
const AI_TEXT_MAX: usize = 128;
const AI_CLASSES_MAX: usize = 8;
const AI_PROVIDERS_MAX: usize = 16;
/// The Lucid IDE provider ids personal access may name (5.2).
pub const AI_PROVIDERS: &[&str] = &["anthropic", "openai", "google", "xai", "azure", "google-vertex", "amazon-bedrock", "asksage"];
pub const AI_FRONTIER_DISAGREE: &str = "ai.order and ai.frontier.access disagree about frontier.";
pub const AI_ENCLAVE: &str = "An enclave org cannot use frontier models except through AskSage.";
pub const AI_CUI: &str = "CUI cannot go to commercial frontier models.";
pub const AI_ASKSAGE: &str = "Under the AskSage lockdown, personal access must be AskSage.";
/// The AI-1a release of the Hub and the iPhone (older ones refuse the whole policy for its unknown key).
const AI_CLIENTS: [(&str, &str); 2] = [("hub", "0.98.0"), ("ios", "0.98.0")];
pub const AI_TOO_SOON: &str =
    "AI rules need every Meeting Hub and iPhone app at 0.98.0 or later. Raise the relay's minimum app versions first.";
pub const AI_BIG_ORG: &str = "A big organization's AI needs the organization archive with at least 3 archive reviewers.";
pub const AI_ONE_REVIEWER: &str = "With an archive, at least one archive reviewer is needed.";

/// 1 to `limit` printable ASCII characters.
fn ascii_text(v: &Value, limit: usize) -> bool {
    v.as_str().is_some_and(|s| (1..=limit).contains(&s.len()) && s.bytes().all(|b| (0x20..0x7f).contains(&b)))
}

/// `sha256:` + 64 lower-case hex.
fn digest_ok(v: &Value) -> bool {
    v.as_str().and_then(|s| s.strip_prefix("sha256:")).is_some_and(|h| hex_ok(h, 64, 64))
}

/// `[a-z0-9-]{1,32}` as a full match.
fn ai_label(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.ends_with('\n') && slug_ok(s))
}

/// 0 to `most` distinct strings, each passing `ok`; None otherwise.
fn ai_strs<'a>(v: Option<&'a Value>, low: usize, most: usize, ok: impl Fn(&Value) -> bool) -> Option<Vec<&'a str>> {
    let a = v?.as_array().filter(|a| (low..=most).contains(&a.len()))?;
    let out: Vec<&str> = a.iter().filter(|x| ok(x)).filter_map(Value::as_str).collect();
    (out.len() == a.len() && !has_dup(&out)).then_some(out)
}

/// `_ai_list(..., distinct=False)`: 0 to `most` strings, each passing `ok`.
fn ai_strs_any(v: Option<&Value>, most: usize, ok: impl Fn(&Value) -> bool) -> bool {
    v.and_then(Value::as_array).is_some_and(|a| a.len() <= most && a.iter().all(|x| x.is_string() && ok(x)))
}

fn ai_obj<'a>(v: Option<&'a Value>, allowed: &[&str], required: &[&str], words: &str) -> Result<&'a Obj, PolicyError> {
    v.and_then(Value::as_object)
        .filter(|o| o.keys().all(|k| allowed.contains(&k.as_str())) && required.iter().all(|k| o.contains_key(*k)))
        .ok_or_else(|| bad(words))
}

fn ai_bool(v: Option<&Value>, words: &str) -> Result<bool, PolicyError> {
    v.and_then(Value::as_bool).ok_or_else(|| bad(words))
}

fn ai_int(v: Option<&Value>, low: i64, high: i64, words: &str) -> Result<i64, PolicyError> {
    pj::as_int(v).filter(|n| (low..=high).contains(n)).ok_or_else(|| bad(words))
}

/// Contract AI-1 1.2: every field and limit of the `ai` key, then the cross-field rules, each with its own words.
pub fn check_ai(ai: &Value, terms: &SignerTerms) -> Result<(), PolicyError> {
    let a = keys(ai, AI_KEYS, &[], "ai")?;
    if pj::as_int(a.get("v")) != Some(1) {
        return Err(bad("ai.v must be 1"));
    }
    ai_bool(a.get("enabled"), "ai.enabled must be true or false")?;
    const WHO: &str = "ai.who.groups must list immutable group ids";
    let w = ai_obj(a.get("who"), &["groups"], &["groups"], WHO)?;
    let group_ok = |x: &Value| ascii_text(x, AI_TEXT_MAX) && !x.as_str().is_some_and(|s| s.starts_with("name:"));
    ai_strs(w.get("groups"), 0, AI_LIST_MAX, group_ok).ok_or_else(|| bad(WHO))?;
    let route = |x: &Value| x.as_str().is_some_and(|s| AI_ROUTES.contains(&s));
    // R6.1: an empty order is transcription only; `phone_order` (absent = `order`) is the phones' own order
    let order = ai_strs(a.get("order"), 0, 3, route).ok_or_else(|| bad(AI_ORDER))?;
    let phone_order = match a.get("phone_order") {
        None => Vec::new(),
        v => ai_strs(v, 0, 3, route).ok_or_else(|| bad(AI_PHONE_ORDER))?,
    };
    if let Some(sv) = a.get("speech") {
        let s = ai_obj(Some(sv), AI_SPEECH_KEYS, &[], AI_SPEECH)?;
        let online_ok = s.get("online").map_or(true, Value::is_boolean);
        let model_ok = s.get("computer_model").map_or(true, |m| m.as_str().is_some_and(|m| AI_SPEECH_MODELS.contains(&m)));
        if !online_ok || !model_ok {
            return Err(bad(AI_SPEECH));
        }
    }
    let classes = ai_strs(a.get("classes"), 1, AI_CLASSES_MAX, |x| ai_label(x).is_some())
        .ok_or_else(|| bad("ai.classes must be 1 to 8 distinct labels"))?;
    let of_classes = |key: &str, words: &str| -> Result<Vec<&str>, PolicyError> {
        match a.get(key) {
            None => Ok(Vec::new()),
            v => ai_strs(v, 0, AI_CLASSES_MAX, |x| x.as_str().is_some_and(|s| classes.contains(&s))).ok_or_else(|| bad(words)),
        }
    };
    let cui = of_classes("cui_classes", "ai.cui_classes must be classes")?;
    if !a.get("default_class").and_then(Value::as_str).is_some_and(|d| classes.contains(&d)) {
        return Err(bad("ai.default_class must be one of ai.classes"));
    }
    let frontier_classes = of_classes("frontier_classes", "ai.frontier_classes must be classes")?;
    let f = ai_obj(a.get("frontier"), &["access", "personal"], &["access"], "ai.frontier.access must be org, personal, either or none")?;
    let Some(access) = f.get("access").and_then(Value::as_str).filter(|s| AI_ACCESS.contains(s)) else {
        return Err(bad("ai.frontier.access must be org, personal, either or none"));
    };
    let wants_personal = access == "personal" || access == "either";
    if wants_personal != f.contains_key("personal") {
        return Err(bad("ai.frontier.personal is needed only for personal or either"));
    }
    let mut personal_classes: Vec<&str> = Vec::new();
    let mut personal_providers: Vec<&str> = Vec::new();
    if let Some(pv) = f.get("personal") {
        let pk = &["api_keys", "oauth", "providers", "classes", "plans"];
        let po = ai_obj(Some(pv), pk, &[], "ai.frontier.personal is needed only for personal or either")?;
        let (keys_ok, oauth) = (po.get("api_keys").and_then(Value::as_bool), po.get("oauth").and_then(Value::as_bool));
        if keys_ok.is_none() || oauth.is_none() || (keys_ok == Some(false) && oauth == Some(false)) {
            return Err(bad("ai.frontier.personal must allow keys, OAuth or both"));
        }
        personal_providers = ai_strs(po.get("providers"), 1, AI_PROVIDERS_MAX, |x| x.as_str().is_some_and(|s| AI_PROVIDERS.contains(&s)))
            .ok_or_else(|| bad("ai.frontier.personal.providers must be provider ids"))?;
        personal_classes = ai_strs(po.get("classes"), 0, AI_CLASSES_MAX, |x| x.as_str().is_some_and(|s| classes.contains(&s)))
            .ok_or_else(|| bad("ai.frontier.personal.classes must be classes"))?;
        if !po.get("plans").and_then(Value::as_str).is_some_and(|p| AI_PLANS.contains(&p)) {
            return Err(bad("ai.frontier.personal.plans must be business or any"));
        }
    }
    if let Some(r) = a.get("redact_for_frontier") {
        let ok = |x: &Value| x.as_str().is_some_and(|s| frontier_classes.contains(&s) || personal_classes.contains(&s));
        ai_strs(Some(r), 0, AI_CLASSES_MAX, ok).ok_or_else(|| bad("ai.redact_for_frontier must be frontier classes"))?;
    }
    const MODELS_WORDS: &str = "ai.models must use the Lucid IDE models fields";
    let mut asksage_only = false;
    if let Some(mv) = a.get("models") {
        let mo = ai_obj(Some(mv), &["asksageOnly", "allowed", "denied", "lock"], &[], MODELS_WORDS)?;
        for k in ["asksageOnly", "lock"] {
            if let Some(b) = mo.get(k) {
                let b = ai_bool(Some(b), MODELS_WORDS)?;
                if k == "asksageOnly" {
                    asksage_only = b;
                }
            }
        }
        for k in ["allowed", "denied"] {
            if mo.contains_key(k) && !ai_strs_any(mo.get(k), AI_LIST_MAX, |x| ascii_text(x, AI_TEXT_MAX)) {
                return Err(bad(MODELS_WORDS));
            }
        }
    }
    if let Some(dv) = a.get("device_models") {
        const W: &str = "ai.device_models.allow_digests must be sha256 digests";
        let d = ai_obj(Some(dv), &["allow_digests"], &["allow_digests"], W)?;
        if !ai_strs_any(d.get("allow_digests"), AI_LIST_MAX, digest_ok) {
            return Err(bad(W));
        }
    }
    if let Some(ev) = a.get("embedding") {
        const W: &str = "ai.embedding must name a model, digest and dims";
        let e = ai_obj(Some(ev), &["model", "digest", "dims"], &["model", "digest", "dims"], W)?;
        if !ascii_text(&e["model"], AI_TEXT_MAX) || !digest_ok(&e["digest"]) {
            return Err(bad(W));
        }
        ai_int(e.get("dims"), 64, 4096, W)?;
    }
    {
        const W: &str = "ai.deadlines_ms must be 2000 to 300000";
        let d = ai_obj(a.get("deadlines_ms"), &["search", "catch_up"], &["search", "catch_up"], W)?;
        for v in d.values() {
            ai_int(Some(v), 2000, 300_000, W)?;
        }
    }
    {
        const W: &str = "ai.budgets must be whole dollars";
        const B: &[&str] = &["frontier_usd_month", "frontier_usd_user_day"];
        let b = ai_obj(a.get("budgets"), B, B, W)?;
        ai_int(b.get("frontier_usd_month"), 0, 10_000_000, W)?;
        ai_int(b.get("frontier_usd_user_day"), 0, 100_000, W)?;
    }
    if let Some(v) = a.get("org_index") {
        ai_bool(Some(v), "ai.org_index must be true or false")?;
    }
    if !a.get("map_sha256").and_then(Value::as_str).is_some_and(|h| !h.ends_with('\n') && hex_ok(h, 64, 64)) {
        return Err(bad("ai.map_sha256 must name the AI map"));
    }
    if let Some(lm) = a.get("local_mcp") {
        check_local_mcp(lm, &classes, &cui)?;
    }
    if let Some(v) = a.get("support_engineer") {
        ai_bool(Some(v), "ai.support_engineer must be true or false")?;
    }
    // cross-field rules (R6.1: over `order` or `phone_order`)
    let frontier_in_order = order.contains(&"frontier") || phone_order.contains(&"frontier");
    if frontier_in_order != (access != "none") {
        return Err(bad(AI_FRONTIER_DISAGREE));
    }
    if terms.enclave && frontier_in_order && !asksage_only {
        return Err(bad(AI_ENCLAVE));
    }
    if !asksage_only && cui.iter().any(|c| frontier_classes.contains(c) || personal_classes.contains(c)) {
        return Err(bad(AI_CUI));
    }
    if asksage_only && f.contains_key("personal") && personal_providers != ["asksage"] {
        return Err(bad(AI_ASKSAGE));
    }
    Ok(())
}

/// API-1c 10.6: `ai.local_mcp` against the `ai` key's `classes` and `cui_classes`. `enabled` and `tools` are required;
/// `classes` defaults to none and `send` to false. Each row of the table with its own words, in its order.
pub fn check_local_mcp(lm: &Value, classes: &[&str], cui: &[&str]) -> Result<(), PolicyError> {
    let o = lm.as_object().filter(|o| o.keys().all(|k| AI_LOCAL_MCP_KEYS.contains(&k.as_str()))).ok_or_else(|| bad(AI_LOCAL_MCP))?;
    ai_bool(o.get("enabled"), AI_LOCAL_MCP_ENABLED)?;
    if let Some(c) = o.get("classes") {
        let ok = |x: &Value| x.as_str().is_some_and(|s| classes.contains(&s) && !cui.contains(&s));
        ai_strs(Some(c), 0, AI_CLASSES_MAX, ok).ok_or_else(|| bad(AI_LOCAL_MCP_CLASSES))?;
    }
    let tools = ai_strs(o.get("tools"), 1, LOCAL_MCP_TOOLS.len(), |x| x.as_str().is_some_and(|s| LOCAL_MCP_TOOLS.contains(&s)))
        .ok_or_else(|| bad(AI_LOCAL_MCP_TOOLS))?;
    let send = match o.get("send") {
        None => false,
        v => ai_bool(v, AI_LOCAL_MCP_SEND)?,
    };
    if send && !tools.contains(&"send_message") {
        return Err(bad(AI_LOCAL_MCP_SEND));
    }
    Ok(())
}

/// The policy lists an app of type `api`.
pub fn has_api_app(policy: &Obj) -> bool {
    policy.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| a.get("type").and_then(Value::as_str) == Some(API_APP_TYPE))
}

/// api_app_gate (API-1c 2.3): a policy with an `api` app is taken only once the relay's minimums reach the API-1c
/// release of both the Hub and the iPhone (an older app refuses the whole policy for the unknown type).
pub fn api_app_gate(policy: Option<&Value>, minimums: &Obj) -> Result<(), String> {
    if policy.and_then(Value::as_object).is_some_and(has_api_app) && !version_ready(&API_1C_CLIENTS, minimums) {
        return Err(API_APP_TOO_SOON.into());
    }
    Ok(())
}

/// local_mcp_gate (API-1c 10.6): a policy whose `ai` key has `local_mcp` is taken only once the relay's minimums reach
/// the API-1c release (an older app refuses an `ai` key with an unknown field).
pub fn local_mcp_gate(policy: Option<&Value>, minimums: &Obj) -> Result<(), String> {
    let wants = policy.and_then(|p| p.get("ai")).and_then(Value::as_object).is_some_and(|a| a.contains_key("local_mcp"));
    if wants && !version_ready(&API_1C_CLIENTS, minimums) {
        return Err(LOCAL_MCP_TOO_SOON.into());
    }
    Ok(())
}

fn version_ready(clients: &[(&str, &str)], minimums: &Obj) -> bool {
    clients.iter().all(|(app, least)| {
        minimums.get(*app).map(|v| crate::meet_common::version_key(&pj::py_str(v)) >= crate::meet_common::version_key(least)).unwrap_or(false)
    })
}

/// ai_gate (1.3): a policy with `ai`, or with `retention.ai`, is taken only once the relay's minimums reach the AI-1a
/// release of both the Hub and the iPhone.
pub fn ai_gate(policy: Option<&Value>, minimums: &Obj) -> Result<(), String> {
    let p = policy.and_then(Value::as_object);
    let wants = p.is_some_and(|p| p.contains_key("ai") || p.get("retention").and_then(|r| r.get("ai")).is_some());
    if wants && !version_ready(&AI_CLIENTS, minimums) {
        return Err(AI_TOO_SOON.into());
    }
    if p.and_then(|p| p.get("ai")).and_then(Value::as_object).is_some_and(ai_uses_r6) {
        // R6.1: Android only where the minimums already name it
        let clients: Vec<(&str, &str)> = AI_CLIENTS_R6.iter().copied().filter(|(app, _)| *app != "android" || minimums.contains_key("android")).collect();
        if !version_ready(&clients, minimums) {
            return Err(AI_R6_TOO_SOON.into());
        }
    }
    Ok(())
}

/// R6.1: the `ai` key uses a revision 6 feature (`phone_order` or `speech` present, or `order` empty).
pub fn ai_uses_r6(ai: &Obj) -> bool {
    ai.contains_key("phone_order") || ai.contains_key("speech") || ai.get("order").and_then(Value::as_array).is_some_and(Vec::is_empty)
}

/// ai_edition_gate (1.5): with `ai.enabled` true, a big organization (`enterprise`) needs the archive and at least 3
/// archive reviewers; a small one (`standard`) with an archive needs at least one reviewer. Any edition other than
/// `standard`, and no license at all (`None`), is big. API-1c 10.6 (decision O6): `ai.local_mcp.enabled` true is
/// refused on `standard`, whatever `ai.enabled` says.
pub fn ai_edition_gate(policy: &Obj, edition: Option<&str>) -> Result<(), String> {
    let local_mcp_on = policy.get("ai").and_then(|a| a.get("local_mcp")).and_then(|l| l.get("enabled")).and_then(Value::as_bool) == Some(true);
    if edition == Some("standard") && local_mcp_on {
        return Err(AI_LOCAL_MCP_STANDARD.into());
    }
    let enabled = policy.get("ai").and_then(|a| a.get("enabled")).and_then(Value::as_bool) == Some(true);
    if !enabled {
        return Ok(());
    }
    let reviewers = policy.get("archive_reviewers").and_then(Value::as_array).map_or(0, Vec::len);
    let archive = policy.contains_key("archive");
    let small = edition == Some("standard");
    if !small && (!archive || reviewers < 3) {
        return Err(AI_BIG_ORG.into());
    }
    if small && archive && reviewers < 1 {
        return Err(AI_ONE_REVIEWER.into());
    }
    Ok(())
}

const AI_MAP_LABEL: &str = "lucid-meet-org-ai-v1";
/// The whole signed AI map.
const AI_MAP_MAX: usize = 256 * 1024;
const AI_MAP_KEYS: &[&str] = &["v", "org", "seq", "issued", "gateways", "channel_classes", "excluded_channels", "who_principals", "mcp_servers", "mcp_cleared"];
const AI_MAP_REQUIRED: &[&str] = &["v", "org", "seq", "issued"];
const AI_GATEWAY_KEYS: &[&str] = &["url", "principal", "device", "spki", "region", "seal"];
const AI_GATEWAY_REQUIRED: &[&str] = &["url", "principal", "device", "spki"];
const AI_GATEWAYS_MAX: usize = 8;
const AI_URL_MAX: usize = 256;
const AI_CHANNELS_MAX: usize = 5000;
const AI_PEOPLE_MAX: usize = 5000;
/// Orgs whose AI maps one relay holds.
pub const AI_MAP_ORGS_MAX: usize = 64;

const AI_MAP_V: &str = "the AI map must be version 1";
const AI_MAP_ORG_ID: &str = "the AI map's org must be 1 to 32 of a-z, 0-9 and -";
const AI_MAP_GATEWAYS: &str = "the AI map's gateways must be 0 to 8 gateways {url, principal, device, spki}";
const AI_MAP_URL: &str = "a gateway url must be https:// with a DNS name or IP and a port";
const AI_MAP_PRINCIPAL: &str = "a gateway principal must be <name>@apps.<one of the policy's domains>";
const AI_MAP_DEVICE: &str = "a gateway must be an ai app of the policy, with its device";
const AI_MAP_SPKI: &str = "a gateway spki must be 64 lower-case hex digits";
const AI_MAP_REGION: &str = "a gateway region must be 1 to 32 of a-z, 0-9 and -";
pub const AI_MAP_SEAL: &str = "ai map gateways[].seal must be a P-384 public key";
const AI_MAP_NEEDS_GATEWAY: &str = "the AI map needs a gateway for the org route";
const AI_MAP_CLASSES: &str = "channel_classes must map ch: cids to the policy's classes";
const AI_MAP_EXCLUDED: &str = "excluded_channels must list ch: cids";
const AI_MAP_WHO: &str = "who_principals must list people of the policy's domains, each once";
const AI_MAP_ORG: &str = "the AI map is for another organization";
pub const AI_MAP_NOT_NAMED: &str = "{label}'s AI map is not the one its policy names, so it was not used.";

/// AI_CID_RE: `ch:[a-z0-9-]{1,64}` (a full match).
fn ai_cid_ok(s: &str) -> bool {
    s.strip_prefix("ch:").is_some_and(|r| (1..=64).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
}

/// `[0-9a-f]{n}` as a full match.
fn hex_full(v: &Value, n: usize) -> bool {
    v.as_str().is_some_and(|s| !s.ends_with('\n') && hex_ok(s, n, n))
}

/// `_ai_url`: `https://` + a DNS name, IPv4 address or bracketed IPv6 address + `:port` (1 to 65535, no leading
/// zero), nothing after it, at most 256 characters.
fn gateway_url_ok(v: &Value) -> bool {
    let Some(s) = v.as_str().filter(|s| s.chars().count() <= AI_URL_MAX) else { return false };
    let Some(rest) = s.strip_prefix("https://") else { return false };
    let Some((host, port)) = rest.rsplit_once(':') else { return false };
    let port_ok = !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && !port.starts_with('0')
        && port.parse::<u32>().is_ok_and(|n| (1..=65535).contains(&n));
    if !port_ok {
        return false;
    }
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    is_domain(host) || ipv4_strict(host)
}

/// Python's `ipaddress.IPv4Address`: four decimal octets, no leading zeros.
fn ipv4_strict(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) && !(p.len() > 1 && p.starts_with('0')) && p.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

/// `_ai_gateway_domain`: the org domain of an app principal `<name>@apps.<domain>` ("" when it is not one).
fn gateway_domain(v: &Value) -> &str {
    match split_value(v) {
        Ok((local, domain)) if slug_ok(local) && local != "archive" => domain.strip_prefix(APPS_PREFIX).unwrap_or(""),
        _ => "",
    }
}

/// `ai_needs_gateway`: the policy's `ai` routes to the org (`org` in `order` or `phone_order`, R6.1) or the org
/// frontier (`access` org or either).
pub fn ai_needs_gateway(policy: &Obj) -> bool {
    let Some(ai) = policy.get("ai").and_then(Value::as_object) else { return false };
    let access = ai.get("frontier").and_then(|f| f.get("access")).and_then(Value::as_str);
    let has_org = |k: &str| ai.get(k).and_then(Value::as_array).is_some_and(|o| o.iter().any(|x| x.as_str() == Some("org")));
    has_org("order") || has_org("phone_order") || matches!(access, Some("org" | "either"))
}

/// R6.2: a gateway `seal` is standard padded base64 of a P-384 SubjectPublicKeyInfo DER (120 bytes) whose point is on
/// the curve (an ECDH agreement with a fresh key on AWS-LC accepts it).
pub fn seal_key_ok(v: &Value) -> bool {
    /// SEQUENCE { SEQUENCE { id-ecPublicKey, secp384r1 }, BIT STRING (98 bytes, no unused bits) }
    const P384_SPKI_PREFIX: [u8; 23] = [
        0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22,
        0x03, 0x62, 0x00,
    ];
    use aws_lc_rs::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P384};
    let Some(der) = v.as_str().and_then(crate::meet_json::b64_strict) else { return false };
    if der.len() != 120 || der[..23] != P384_SPKI_PREFIX || der[23] != 0x04 {
        return false;
    }
    let rng = aws_lc_rs::rand::SystemRandom::new();
    let Ok(mine) = EphemeralPrivateKey::generate(&ECDH_P384, &rng) else { return false };
    agree_ephemeral(mine, &UnparsedPublicKey::new(&ECDH_P384, &der[23..]), (), |_| Ok(())).is_ok()
}

/// Contract AI-1 2: the AI map's field rules (Bad). With the org's `policy` also: the same org, each gateway an `ai`
/// app of the policy (principal and device) on one of its domains, a gateway when the policy needs one,
/// `channel_classes` values among `ai.classes` and `who_principals` inside its `domains`. A relay stores a map with
/// the shape checks only; devices and the gateway pass the policy.
pub fn check_ai_map(ai_map: &Value, policy: Option<&Obj>) -> Result<(), PolicyError> {
    let m = keys(ai_map, AI_MAP_KEYS, AI_MAP_REQUIRED, "the AI map")?;
    canonical_json(ai_map)?;
    if !matches!(&m["v"], Value::Number(n) if n.as_i64() == Some(1)) {
        return Err(bad(AI_MAP_V));
    }
    let Some(org) = m["org"].as_str().filter(|o| slug_ok(o)) else { return Err(bad(AI_MAP_ORG_ID)) };
    int(&m["seq"], "seq", 1, MAX_INT)?;
    int(&m["issued"], "issued", 1, MAX_INT)?;
    let empty_list = Value::Array(Vec::new());
    let Some(gateways) = m.get("gateways").unwrap_or(&empty_list).as_array().filter(|g| g.len() <= AI_GATEWAYS_MAX) else {
        return Err(bad(AI_MAP_GATEWAYS));
    };
    for g in gateways {
        let ok = g.as_object().is_some_and(|o| o.keys().all(|k| AI_GATEWAY_KEYS.contains(&k.as_str())) && AI_GATEWAY_REQUIRED.iter().all(|k| o.contains_key(*k)));
        if !ok {
            return Err(bad(AI_MAP_GATEWAYS));
        }
        if !gateway_url_ok(&g["url"]) {
            return Err(bad(AI_MAP_URL));
        }
        if gateway_domain(&g["principal"]).is_empty() {
            return Err(bad(AI_MAP_PRINCIPAL));
        }
        if !hex_full(&g["device"], 16) {
            return Err(bad(AI_MAP_DEVICE));
        }
        if !hex_full(&g["spki"], 64) {
            return Err(bad(AI_MAP_SPKI));
        }
        if g.get("region").is_some_and(|r| ai_label(r).is_none()) {
            return Err(bad(AI_MAP_REGION));
        }
        if g.get("seal").is_some_and(|s| !seal_key_ok(s)) {
            return Err(bad(AI_MAP_SEAL));
        }
    }
    let urls: Vec<&Value> = gateways.iter().map(|g| &g["url"]).collect();
    let devices: Vec<&Value> = gateways.iter().map(|g| &g["device"]).collect();
    if has_dup(&urls) || has_dup(&devices) {
        return Err(bad(AI_MAP_GATEWAYS));
    }
    let empty_obj = Value::Object(Obj::new());
    let classes_ok = m.get("channel_classes").unwrap_or(&empty_obj).as_object().filter(|o| {
        o.len() <= AI_CHANNELS_MAX && o.iter().all(|(k, v)| ai_cid_ok(k) && ai_label(v).is_some())
    });
    let Some(channel_classes) = classes_ok else { return Err(bad(AI_MAP_CLASSES)) };
    ai_strs(Some(m.get("excluded_channels").unwrap_or(&empty_list)), 0, AI_CHANNELS_MAX, |v| v.as_str().is_some_and(ai_cid_ok))
        .ok_or_else(|| bad(AI_MAP_EXCLUDED))?;
    let person = |v: &Value| split_value(v).is_ok_and(|(_, d)| !d.starts_with(APPS_PREFIX));
    let who = ai_strs(Some(m.get("who_principals").unwrap_or(&empty_list)), 0, AI_PEOPLE_MAX, person).ok_or_else(|| bad(AI_MAP_WHO))?;
    // API-1 r6 8.1: the gateway MCP allow list (optional keys, readers first)
    crate::ai_mcp::check_mcp_shape(m).map_err(|e| bad(&e))?;
    let Some(policy) = policy else { return Ok(()) };
    if policy.get("org").and_then(Value::as_str) != Some(org) {
        return Err(bad(AI_MAP_ORG));
    }
    let domains: Vec<&str> = policy.get("domains").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    for g in gateways {
        if !domains.contains(&gateway_domain(&g["principal"])) {
            return Err(bad(AI_MAP_PRINCIPAL));
        }
        let named = policy.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| {
            a.get("type").and_then(Value::as_str) == Some("ai") && a.get("principal") == Some(&g["principal"]) && a.get("device") == Some(&g["device"])
        });
        if !named {
            return Err(bad(AI_MAP_DEVICE));
        }
    }
    if gateways.is_empty() && ai_needs_gateway(policy) {
        return Err(bad(AI_MAP_NEEDS_GATEWAY));
    }
    let classes: Vec<&Value> = policy.get("ai").and_then(|a| a.get("classes")).and_then(Value::as_array).into_iter().flatten().collect();
    if channel_classes.values().any(|v| !classes.contains(&v)) {
        return Err(bad(AI_MAP_CLASSES));
    }
    if who.iter().any(|p| !p.split_once('@').is_some_and(|(_, d)| domains.contains(&d))) {
        return Err(bad(AI_MAP_WHO));
    }
    crate::ai_mcp::check_mcp_policy(m, policy).map_err(|e| bad(&e))?;
    Ok(())
}

/// `check_ai_map_named`: a device uses only the map its pinned policy names (Refused).
pub fn check_ai_map_named(policy: &Obj, map_hash: &str) -> Result<(), PolicyError> {
    let named = policy.get("ai").and_then(|a| a.get("map_sha256")).and_then(Value::as_str);
    if named != Some(map_hash) {
        return Err(PolicyError::Refused(AI_MAP_NOT_NAMED.replace("{label}", &pj::s(policy, "label"))));
    }
    Ok(())
}

// ---- AI-1 6.4: who may use org AI ------------------------------------------------------------------------------

const AI_GROUPS_KEYS: &[&str] = &["org", "provider", "records", "sso_attestation"];
const AI_GROUP_RECORD_KEYS: &[&str] = &["principal", "listed", "read_at"];
const AI_GROUPS_RECORDS_MAX: usize = 1000;
const AI_ATTESTATION_MAX: usize = 16384;
/// ID-1 `poll_minutes` + `outage_minutes` defaults (seconds).
pub const AI_GROUPS_FRESH_S: i64 = (15 + 30) * 60;
const AI_GROUPS_SHAPE: &str = "ai-groups must be {org, provider, records, sso_attestation}";
const AI_GROUPS_RECORD: &str = "each record must be {principal, listed, read_at}";
const AI_GROUPS_UNLISTED: &str = "listed may name only groups in ai.who.groups";
const AI_GROUPS_FUTURE: &str = "read_at is in the future";

/// One stored `ai-groups` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiGroupRecord {
    pub principal: String,
    pub listed: Vec<String>,
    pub read_at: i64,
}

fn same_keys(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}

/// `check_ai_groups`: the records of `POST /v1/sso/c/ai-groups` to store, all or nothing. `policy`: the org's current
/// policy; `held`: the stored `read_at` per principal. Bad (shape, 400) or Refused (the service, a principal, a
/// `read_at` not newer than the held one, 403).
pub fn check_ai_groups(
    post: &Value,
    caller_serial: &str,
    terms: &SignerTerms,
    policy: Option<&Obj>,
    held: &dyn Fn(&str) -> i64,
    now: f64,
) -> Result<Vec<AiGroupRecord>, PolicyError> {
    if !same_keys(post, AI_GROUPS_KEYS) {
        return Err(bad(AI_GROUPS_SHAPE));
    }
    let (org, provider, records, att) = (&post["org"], &post["provider"], &post["records"], &post["sso_attestation"]);
    let shape_ok = org.as_str().is_some_and(slug_ok)
        && provider.as_str().is_some_and(slug_ok)
        && att.as_str().is_some_and(|a| (1..=AI_ATTESTATION_MAX).contains(&a.chars().count()) && pj::printable(a))
        && records.as_array().is_some_and(|r| (1..=AI_GROUPS_RECORDS_MAX).contains(&r.len()));
    if !shape_ok {
        return Err(bad(AI_GROUPS_SHAPE));
    }
    let org = org.as_str().unwrap_or_default();
    let serial = caller_serial.to_lowercase();
    let served: Vec<&(String, Vec<String>, Vec<String>)> =
        terms.sso_services.iter().filter(|(s, orgs, _)| *s == serial && orgs.iter().any(|o| o == org)).collect();
    if serial.is_empty() || served.is_empty() {
        return Err(PolicyError::Refused(format!("this sign-in service is not registered for {org}")));
    }
    let service_domains: Vec<&str> = served.iter().flat_map(|(_, _, d)| d.iter().map(String::as_str)).collect();
    let groups: Vec<&str> = policy
        .filter(|p| p.get("org").and_then(Value::as_str) == Some(org))
        .and_then(|p| p.get("ai"))
        .and_then(|a| a.get("who"))
        .and_then(|w| w.get("groups"))
        .and_then(Value::as_array)
        .map(|g| g.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let (Some(policy), false) = (policy, groups.is_empty()) else {
        return Err(PolicyError::Refused(format!("{org}'s policy lists no AI groups")));
    };
    let mut out: Vec<AiGroupRecord> = Vec::new();
    for rec in records.as_array().into_iter().flatten() {
        if !same_keys(rec, AI_GROUP_RECORD_KEYS) {
            return Err(bad(AI_GROUPS_RECORD));
        }
        let Some((principal, domain)) = rec["principal"].as_str().and_then(|p| split_principal(p).ok().map(|(_, d)| (p, d))) else {
            return Err(bad(AI_GROUPS_RECORD));
        };
        if out.iter().any(|r| r.principal == principal) {
            return Err(PolicyError::Bad(format!("a record names {principal} twice")));
        }
        if !service_domains.contains(&domain) || !covers(policy, principal) {
            return Err(PolicyError::Refused(format!("{principal} is not a person this sign-in service serves for {org}")));
        }
        let Some(listed) = ai_strs(Some(&rec["listed"]), 0, AI_LIST_MAX, |x| ascii_text(x, AI_TEXT_MAX)) else {
            return Err(bad(AI_GROUPS_RECORD));
        };
        if listed.iter().any(|g| !groups.contains(g)) {
            return Err(bad(AI_GROUPS_UNLISTED));
        }
        let Some(read_at) = pj::as_int(Some(&rec["read_at"])).filter(|n| (1..=MAX_INT).contains(n)) else {
            return Err(bad(AI_GROUPS_RECORD));
        };
        if read_at as f64 > now + SKEW as f64 {
            return Err(bad(AI_GROUPS_FUTURE));
        }
        if read_at <= held(principal) {
            return Err(PolicyError::Refused(format!("the record for {principal} is not newer than the one held")));
        }
        let mut sorted: Vec<String> = listed.iter().map(|s| s.to_string()).collect();
        sorted.sort();
        out.push(AiGroupRecord { principal: principal.to_string(), listed: sorted, read_at });
    }
    Ok(out)
}

/// `ai_allowed` (6.4) at answer time: `(allowed, read_at)`. Allowed when the stored `listed` meets the current
/// policy's `who.groups` and `read_at` is at most `fresh_s` old, or when the principal is in the current AI map's
/// `who_principals` (then `read_at` is the map's `issued`).
pub fn ai_allowed(principal: &str, policy: Option<&Obj>, ai_map: Option<&Obj>, record: Option<&AiGroupRecord>, now: f64, fresh_s: i64) -> (bool, i64) {
    let read_at = record.map_or(0, |r| r.read_at);
    let Some(policy) = policy.filter(|p| p.get("ai").is_some_and(Value::is_object) && covers(p, principal)) else {
        return (false, read_at);
    };
    let groups: Vec<&str> = policy["ai"].get("who").and_then(|w| w.get("groups")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    if let Some(r) = record {
        if r.listed.iter().any(|g| groups.contains(&g.as_str())) && now - read_at as f64 <= fresh_s as f64 {
            return (true, read_at);
        }
    }
    if let Some(m) = ai_map {
        if m.get("who_principals").and_then(Value::as_array).is_some_and(|w| w.iter().any(|p| p.as_str() == Some(principal))) {
            return (true, pj::as_int(m.get("issued")).unwrap_or(0));
        }
    }
    (false, read_at)
}

/// `lp("lucid-meet-org-ai-v1", canonical JSON of the map)` (empty JSON for a map canonical JSON refuses: every caller
/// checks the map first).
pub fn ai_map_bytes(ai_map: &Obj) -> Vec<u8> {
    let mut out = String::new();
    let json = match enc_obj(ai_map, &mut out, false) {
        Ok(()) => out.into_bytes(),
        Err(_) => Vec::new(),
    };
    lp(&[AI_MAP_LABEL.as_bytes(), &json])
}

/// Hex SHA-256 of the AI map's signed bytes (what `ai.map_sha256` names).
pub fn ai_map_hash(ai_map: &Obj) -> String {
    sha256_hex(&ai_map_bytes(ai_map))
}

/// A verified signed AI map.
#[derive(Clone, Debug)]
pub struct VerifiedAiMap {
    pub wire: Obj,
    pub org: String,
    pub seq: i64,
    pub hash: String,
    /// "root" or the intermediate's serial (hex).
    pub signer: String,
}

/// A relay's or device's check of a signed AI map, as `verify` checks a policy: the root-signed signer policy, the
/// signature by the root or the signer's current (or previous) intermediate valid at `issued` and not in the root's
/// CRL, `check_ai_map` (with the org's `policy` when given), then an org the root assigned domains to. A device then
/// calls `check_ai_map_named` and pins the `seq`.
pub fn verify_ai_map(
    wire: &Value,
    root: &Cert,
    signer_policy: &Obj,
    root_crl: Option<&Crl>,
    previous_serial: &str,
    now: f64,
    policy: Option<&Obj>,
) -> Result<VerifiedAiMap, PolicyError> {
    let w = keys(wire, WIRE_MAP_KEYS, WIRE_MAP_KEYS, "the signed AI map")?;
    if canonical_json(wire)?.len() > AI_MAP_MAX {
        return Err(bad("the signed AI map is larger than 256 KB"));
    }
    if !verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = signer_terms(signer_policy)?;
    let m = keys(&w["map"], AI_MAP_KEYS, AI_MAP_REQUIRED, "the AI map")?;
    let issued = int(&m["issued"], "issued", 1, MAX_INT)?;
    if issued as f64 > now + SKEW as f64 {
        return Err(refused("the AI map is dated in the future"));
    }
    let sig = pj::b64_strict(&pj::py_str(&w["sig"])).ok_or("sig must be base64")?;
    canonical_json(&w["map"])?;
    let data = ai_map_bytes(m);
    let chain = match &w["chain"] {
        Value::Array(c) if c.len() <= 1 && c.iter().all(Value::is_string) => c,
        _ => return Err(bad("chain must be [] or [one intermediate PEM]")),
    };
    let inter = chain
        .first()
        .and_then(Value::as_str)
        .map(|pem| Some(pem).filter(|p| p.is_ascii()).and_then(Cert::from_pem).ok_or("the chain is not a certificate"))
        .transpose()?;
    let signer = match &inter {
        Some(c) => check_intermediate(c, root, &terms, previous_serial, issued, root_crl)?,
        None => "root".to_string(),
    };
    let spki = inter.as_ref().map_or(&root.spki, |c| &c.spki);
    if !ecdsa_sha256_verified(spki, &data, &sig) {
        return Err(refused("the AI map's signature does not verify"));
    }
    check_ai_map(&w["map"], policy)?;
    let org = pj::text_of(m, "org");
    if !terms.org_domains.contains_key(&org) {
        return Err(refused(DOMAIN_REFUSED));
    }
    Ok(VerifiedAiMap { wire: w.clone(), org, seq: pj::as_int(m.get("seq")).unwrap_or(0), hash: sha256_hex(&data), signer })
}

const WIRE_MAP_KEYS: &[&str] = &["map", "sig", "chain"]; // a policy's wire has `policy` in place of `map`

/// What a relay keeps (AI-1 2): per org the newest AI map and the one the org's current policy names by
/// `ai.map_sha256` (at most 2 per org, 64 orgs).
#[derive(Default)]
pub struct AiMapStore {
    pub newest: IndexMap<String, VerifiedAiMap>,
    pub kept: IndexMap<String, IndexMap<String, VerifiedAiMap>>,
}

impl AiMapStore {
    /// Verify and keep one signed map. `named`: the `ai.map_sha256` of the org's current policy ("" when none). A
    /// `seq` not above the newest is refused unless it is that named map.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_at(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
        now: f64,
        named: &str,
    ) -> Result<VerifiedAiMap, PolicyError> {
        let vm = verify_ai_map(wire, root, signer_policy, root_crl, previous_serial, now, None)?;
        if let Some(held) = self.kept.get(&vm.org).and_then(|h| h.get(&vm.hash)) {
            return Ok(held.clone());
        }
        match self.newest.get(&vm.org) {
            None if !self.kept.contains_key(&vm.org) && self.kept.len() >= AI_MAP_ORGS_MAX => {
                return Err(refused("this relay already holds the AI maps of 64 organizations"));
            }
            Some(cur) if vm.seq <= cur.seq && vm.hash != named => {
                return Err(PolicyError::Refused(format!("that AI map's seq is not higher than {}", cur.seq)));
            }
            _ => {}
        }
        if self.newest.get(&vm.org).is_none_or(|cur| vm.seq > cur.seq) {
            self.newest.insert(vm.org.clone(), vm.clone());
        }
        self.kept.entry(vm.org.clone()).or_default().insert(vm.hash.clone(), vm.clone());
        self.prune(&vm.org, named);
        Ok(vm)
    }

    /// Keep only the org's newest map and the one its current policy names.
    pub fn prune(&mut self, org: &str, named: &str) {
        let newest = self.newest.get(org).map(|v| v.hash.clone()).unwrap_or_default();
        if let Some(held) = self.kept.get_mut(org) {
            held.retain(|h, _| *h == newest || h == named);
        }
    }

    /// `GET /v1/org/ai?org=` (the newest) or `&sha256=` (that kept map).
    pub fn get(&self, org: &str, sha256: &str) -> Option<&VerifiedAiMap> {
        if sha256.is_empty() {
            self.newest.get(org)
        } else {
            self.kept.get(org).and_then(|h| h.get(&sha256.to_lowercase()))
        }
    }

    /// Every kept map, by org and `seq` (what `ext["pc"]["ai_maps"]` holds).
    pub fn persisted(&self) -> Vec<Value> {
        let mut orgs: Vec<&String> = self.kept.keys().collect();
        orgs.sort();
        let mut out = Vec::new();
        for org in orgs {
            let mut maps: Vec<&VerifiedAiMap> = self.kept[org].values().collect();
            maps.sort_by_key(|v| v.seq);
            out.extend(maps.into_iter().map(|v| Value::Object(v.wire.clone())));
        }
        out
    }
}

// ---- SD-1: the `storage` key and the org storage map (docs/storage/contract.md 6.2) ------------------------------

/// `_place_id`: `[a-z0-9-]{1,32}` (a full match: no trailing newline).
fn place_ok(s: &str) -> bool {
    !s.ends_with('\n') && slug_ok(s)
}

fn place_id<'a>(v: &'a Value, what: &str) -> Res<&'a str> {
    v.as_str().filter(|s| place_ok(s)).ok_or_else(|| format!("{what} must be a place id (1 to 32 of a-z, 0-9 and -)"))
}

/// Unicode general category Cf (format characters: bidi controls, zero-width marks, tags).
fn is_format_char(c: char) -> bool {
    matches!(c as u32,
        0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x890..=0x891 | 0x8e2 | 0x180e | 0x200b..=0x200f
        | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb | 0x110bd | 0x110cd
        | 0x13430..=0x1343f | 0x1bca0..=0x1bca3 | 0x1d173..=0x1d17a | 0xe0001 | 0xe0020..=0xe007f)
}

/// `check_place_label`: 1 to 64 characters of Unicode letters, digits, spaces and `.,()&'-`; no Unicode format
/// characters. Rust's std has no general categories: letters and digits are `is_alphabetic` and `is_numeric`, a
/// little wider than Python's L* and Nd (combining vowel signs, Roman numerals, superscripts also pass here).
pub fn check_place_label(v: &Value, what: &str) -> Res<()> {
    let Some(s) = v.as_str().filter(|s| (1..=PLACE_LABEL_MAX).contains(&s.chars().count())) else {
        return Err(format!("{what} must be 1 to {PLACE_LABEL_MAX} characters"));
    };
    for c in s.chars() {
        if is_format_char(c) {
            return Err(format!("{what} must not contain Unicode format characters"));
        }
        if !(c.is_alphabetic() || c.is_numeric() || PLACE_LABEL_MARKS.contains(c)) {
            return Err(format!("{what} may hold only letters, digits, spaces and .,()&'-"));
        }
    }
    Ok(())
}

/// The map place ids `own` and `group` name (sorted, each once; built-in ids left out).
fn storage_map_places(s: &Obj) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["own", "group"] {
        for place in s.get(key).and_then(Value::as_object).into_iter().flat_map(|o| o.values()).filter_map(Value::as_str) {
            if !STORAGE_BUILTINS.contains(&place) && !out.iter().any(|p| p == place) {
                out.push(place.to_string());
            }
        }
    }
    out.sort();
    out
}

/// `check_storage` as a device runs it (no maps): 6.2's field table, `map_sha256` required when `own` or `group`
/// names a map place. Bad naming the field.
pub fn check_storage(storage: &Value) -> Result<(), PolicyError> {
    let s = keys(storage, STORAGE_KEYS, &[], "storage")?;
    let mut providers: Option<Vec<&str>> = None;
    if let Some(p) = s.get("providers") {
        let mut names = Vec::new();
        for x in list(p, "storage.providers", STORAGE_PROVIDERS.len(), 0)? {
            match x.as_str().filter(|x| STORAGE_PROVIDERS.contains(x)) {
                Some(n) => names.push(n),
                None => return Err(PolicyError::Bad(format!("storage.providers may list only {}", STORAGE_PROVIDERS.join(", ")))),
            }
        }
        providers = Some(names);
    }
    for key in ["own", "group"] {
        let Some(v) = s.get(key) else { continue };
        for (kind, place) in keys(v, STORAGE_KINDS, &[], &format!("storage.{key}"))? {
            let place = place_id(place, &format!("storage.{key}.{kind}"))?;
            if STORAGE_BUILTINS.contains(&place) && providers.as_ref().is_some_and(|p| !p.contains(&place)) {
                return Err(PolicyError::Bad(format!("storage.{key}.{kind}: {place} is not in storage.providers")));
            }
        }
    }
    let empty = Obj::new();
    let mut labels = &empty;
    if let Some(l) = s.get("labels") {
        let Some(o) = l.as_object().filter(|o| o.len() <= MAP_PLACES_MAX + STORAGE_BUILTINS.len()) else {
            return Err(bad("storage.labels must be an object of place ids to labels"));
        };
        for (place, label) in o {
            if !place_ok(place) {
                return Err(PolicyError::Bad(format!("storage.labels.{place} must be a place id (1 to 32 of a-z, 0-9 and -)")));
            }
            check_place_label(label, &format!("storage.labels.{place}"))?;
        }
        labels = o;
    }
    let named = storage_map_places(s);
    let missing: Vec<&str> = named.iter().map(String::as_str).filter(|p| !labels.contains_key(*p)).collect();
    if !missing.is_empty() {
        return Err(PolicyError::Bad(format!("storage.labels needs a label for {}", missing.join(", "))));
    }
    if let Some(v) = s.get("people_choose") {
        for kind in list(v, "storage.people_choose", STORAGE_KINDS.len(), 0)? {
            if !kind.as_str().is_some_and(|k| STORAGE_KINDS.contains(&k)) {
                return Err(PolicyError::Bad(format!("storage.people_choose may list only {}", STORAGE_KINDS.join(", "))));
            }
        }
    }
    if let Some(v) = s.get("form") {
        for (kind, form) in keys(v, STORAGE_KINDS, &[], "storage.form")? {
            if !form.as_str().is_some_and(|f| STORAGE_FORMS.contains(&f)) {
                return Err(PolicyError::Bad(format!("storage.form.{kind} must be sealed or plain")));
            }
        }
    }
    if let Some(v) = s.get("keep_local_days") {
        int(v, "storage.keep_local_days", -1, STORAGE_DAYS_MAX)?;
    }
    if let Some(v) = s.get("expire_days") {
        for (kind, days) in keys(v, STORAGE_KINDS, &[], "storage.expire_days")? {
            int(days, &format!("storage.expire_days.{kind}"), 1, STORAGE_DAYS_MAX)?;
        }
    }
    if let Some(c) = s.get("cloud") {
        if !c.as_str().is_some_and(|c| ENTRA_CLOUDS.contains(&c)) {
            return Err(bad("storage.cloud must be global, usgov-high or usgov-dod"));
        }
    }
    if let Some(d) = s.get("map_sha256") {
        if !d.as_str().is_some_and(|d| !d.ends_with('\n') && hex_ok(d, 64, 64)) {
            return Err(bad("storage.map_sha256 must be 64 lower-case hex digits"));
        }
    }
    if !named.is_empty() && !s.contains_key("map_sha256") {
        return Err(bad("storage.map_sha256 is required when own or group names a map place"));
    }
    Ok(())
}

/// SD-1 13.5 (SD1-R2): a policy with `storage` is signed only once the relay's minimums reach the SD-1b release of
/// both the Hub and the iPhone (older apps refuse the whole policy for its unknown top key).
pub fn storage_gate(policy: Option<&Value>, minimums: &Obj) -> Result<(), String> {
    let wants = policy.and_then(Value::as_object).is_some_and(|p| p.contains_key("storage"));
    let ready = STORAGE_CLIENTS.iter().all(|(app, least)| minimums.get(*app).map(|v| crate::meet_common::version_key(&pj::py_str(v)) >= crate::meet_common::version_key(least)).unwrap_or(false));
    if wants && !ready {
        return Err(STORAGE_TOO_SOON.into());
    }
    Ok(())
}

/// A lower-case GUID (a full match).
fn guid_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

fn map_text<'a>(v: &'a Value, what: &str, limit: usize, path: bool) -> Res<&'a str> {
    let t = text(v, what, limit)?;
    if path && t.split(['/', '\\']).any(|part| part == "..") {
        return Err(format!("{what} must not hold a .. segment"));
    }
    Ok(t)
}

/// `_https_origin`: what Python's `urlsplit` reads as an `https` URL with a host, no user, no path other than "/",
/// no query or fragment, and a port (when given) from 1 to 65535.
fn https_origin(v: &Value, what: &str) -> Res<()> {
    let err = || format!("{what} must be an https:// origin");
    let Some(s) = v.as_str().filter(|s| s.chars().count() <= MAP_TEXT_MAX) else { return Err(err()) };
    let Some((scheme, rest)) = s.split_once(':') else { return Err(err()) };
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(err());
    }
    let Some(rest) = rest.strip_prefix("//") else { return Err(err()) };
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (netloc, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if !fragment.is_empty() || !query.is_empty() || !(path.is_empty() || path == "/") || netloc.contains('@') {
        return Err(err());
    }
    let (host, port) = if let Some(inner) = netloc.strip_prefix('[') {
        let Some((h, after)) = inner.split_once(']') else { return Err(err()) };
        match after {
            "" => (h, None),
            a => match a.strip_prefix(':') {
                Some(p) => (h, Some(p)),
                None => return Err(err()),
            },
        }
    } else {
        match netloc.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (netloc, None),
        }
    };
    if host.is_empty() {
        return Err(err());
    }
    if let Some(p) = port.filter(|p| !p.is_empty()) {
        let ok = p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| (1..65536).contains(&n));
        if !ok {
            return Err(err());
        }
    }
    Ok(())
}

/// `{}` (false) or `{url, principal, device}` (true, shape checked; refused by the caller until SD-1e).
fn check_connector(v: &Value, what: &str, policy: Option<&Obj>) -> Res<bool> {
    if v.as_object().is_some_and(Obj::is_empty) {
        return Ok(false);
    }
    let con = keys(v, CONNECTOR_KEYS, CONNECTOR_KEYS, what)?;
    https_origin(&con["url"], &format!("{what}.url"))?;
    let (local, domain) = split_value(&con["principal"])?;
    let domains = policy.and_then(|p| p.get("domains")).and_then(Value::as_array);
    let ok = local == "storage"
        && domain.strip_prefix(APPS_PREFIX).is_some_and(|rest| domains.is_none_or(|d| d.iter().any(|x| x.as_str() == Some(rest))));
    if !ok {
        return Err(format!("{what}.principal must be storage@apps.<one of the policy's domains>"));
    }
    check_device_id(&con["device"])?;
    Ok(true)
}

fn check_site(v: &Value, what: &str) -> Res<()> {
    let site = keys(v, SITE_KEYS, &["site", "drive"], what)?;
    map_text(&site["site"], &format!("{what}.site"), MAP_TEXT_MAX, false)?;
    map_text(&site["drive"], &format!("{what}.drive"), MAP_TEXT_MAX, false)?;
    if let Some(f) = site.get("folder") {
        map_text(f, &format!("{what}.folder"), MAP_TEXT_MAX, true)?;
    }
    Ok(())
}

/// The fields one map place of `provider` may have, and those it needs besides `id` and `provider`.
fn place_keys(provider: &str) -> (&'static [&'static str], &'static [&'static str]) {
    const SHAREPOINT: &[&str] = &["id", "provider", "connector", "channels", "groups", "site"];
    const SHAREPOINT_NEEDS: &[&str] = &["id", "provider"];
    const GDRIVE: &[&str] = &["id", "provider", "connector", "drive", "folder"];
    const GDRIVE_NEEDS: &[&str] = &["id", "provider", "drive"];
    const DROPBOX: &[&str] = &["id", "provider", "connector", "folder"];
    const DROPBOX_NEEDS: &[&str] = &["id", "provider", "folder"];
    const S3: &[&str] = &["id", "provider", "connector", "endpoint", "region", "bucket", "prefix", "sse", "kms_key"];
    const S3_NEEDS: &[&str] = &["id", "provider", "endpoint", "region", "bucket", "sse"];
    const RELAY_SHARE: &[&str] = &["id", "provider", "share", "folder"];
    const RELAY_SHARE_NEEDS: &[&str] = &["id", "provider", "share"];
    match provider {
        "sharepoint" => (SHAREPOINT, SHAREPOINT_NEEDS),
        "gdrive" => (GDRIVE, GDRIVE_NEEDS),
        "dropbox" => (DROPBOX, DROPBOX_NEEDS),
        "s3" => (S3, S3_NEEDS),
        _ => (RELAY_SHARE, RELAY_SHARE_NEEDS),
    }
}

/// One map place: (id, provider, has a connector).
fn check_place(place: &Value, policy: Option<&Obj>) -> Res<(String, String, bool)> {
    let Some(po) = place.as_object() else { return Err("each place must be an object".into()) };
    let null = Value::Null;
    let pid = place_id(po.get("id").unwrap_or(&null), "a place's id")?;
    let what = format!("places.{pid}");
    if STORAGE_BUILTINS.contains(&pid) {
        return Err(format!("{what}: {pid} is a built-in place id"));
    }
    let Some(provider) = po.get("provider").and_then(Value::as_str).filter(|p| MAP_PROVIDERS.contains(p)) else {
        return Err(format!("{what}.provider must be one of {}", MAP_PROVIDERS.join(", ")));
    };
    let (allowed, required) = place_keys(provider);
    keys(place, allowed, required, &what)?;
    let connector = match po.get("connector") {
        Some(c) => check_connector(c, &format!("{what}.connector"), policy)?,
        None => false,
    };
    match provider {
        "sharepoint" => {
            if let Some(channels) = po.get("channels") {
                let Some(c) = channels.as_object().filter(|c| c.len() <= MAP_ENTRIES_MAX) else {
                    return Err(format!("{what}.channels must be an object of at most {MAP_ENTRIES_MAX} entries"));
                };
                for (cid, team) in c {
                    let ok = (1..=64).contains(&cid.len()) && cid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
                    if !ok {
                        return Err(format!("{what}.channels: {} is not a channel id", repr_str(cid)));
                    }
                    let t = keys(team, TEAM_KEYS, TEAM_KEYS, &format!("{what}.channels.{cid}"))?;
                    map_text(&t["team"], &format!("{what}.channels.{cid}.team"), MAP_TEXT_MAX, false)?;
                    map_text(&t["channel"], &format!("{what}.channels.{cid}.channel"), MAP_TEXT_MAX, false)?;
                }
            }
            if let Some(groups) = po.get("groups") {
                let Some(g) = groups.as_object().filter(|g| g.len() <= MAP_ENTRIES_MAX) else {
                    return Err(format!("{what}.groups must be an object of at most {MAP_ENTRIES_MAX} entries"));
                };
                for (gid, site) in g {
                    if !guid_ok(gid) {
                        return Err(format!("{what}.groups: {} is not a lower-case GUID", repr_str(gid)));
                    }
                    check_site(site, &format!("{what}.groups.{gid}"))?;
                }
            }
            if let Some(site) = po.get("site") {
                check_site(site, &format!("{what}.site"))?;
            }
        }
        "gdrive" => {
            map_text(&po["drive"], &format!("{what}.drive"), MAP_TEXT_MAX, false)?;
            if let Some(f) = po.get("folder") {
                map_text(f, &format!("{what}.folder"), MAP_TEXT_MAX, true)?;
            }
        }
        "dropbox" => {
            map_text(&po["folder"], &format!("{what}.folder"), MAP_TEXT_MAX, true)?;
        }
        "s3" => {
            https_origin(&po["endpoint"], &format!("{what}.endpoint"))?;
            let region_ok = po["region"].as_str().is_some_and(|r| (1..=32).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
            if !region_ok {
                return Err(format!("{what}.region must be 1 to 32 of a-z, 0-9 and -"));
            }
            let bucket_ok = po["bucket"].as_str().is_some_and(|b| {
                let x = b.as_bytes();
                let edge = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
                (3..=63).contains(&x.len()) && edge(&x[0]) && edge(&x[x.len() - 1]) && x.iter().all(|c| edge(c) || *c == b'.' || *c == b'-')
            });
            if !bucket_ok {
                return Err(format!("{what}.bucket must be an S3 bucket name"));
            }
            if let Some(p) = po.get("prefix") {
                map_text(p, &format!("{what}.prefix"), MAP_TEXT_MAX, true)?;
            }
            let sse = po["sse"].as_str().filter(|s| S3_SSE.contains(s));
            if sse.is_none() {
                return Err(format!("{what}.sse must be s3, kms or none"));
            }
            if (sse == Some("kms")) != po.contains_key("kms_key") {
                return Err(format!("{what}.kms_key is needed with sse kms, and only then"));
            }
            if let Some(k) = po.get("kms_key") {
                map_text(k, &format!("{what}.kms_key"), MAP_KEY_MAX, false)?;
            }
        }
        _ => {
            if !po["share"].as_str().is_some_and(place_ok) {
                return Err(format!("{what}.share must be 1 to 32 of a-z, 0-9 and -"));
            }
            if let Some(f) = po.get("folder") {
                map_text(f, &format!("{what}.folder"), MAP_TEXT_MAX, true)?;
            }
        }
    }
    Ok((pid.to_string(), provider.to_string(), connector))
}

/// 6.2's map rules (Bad naming the field). With the org's current `policy`: `org` must be the policy's and every
/// `connector` principal an `apps.` name of its domains. A non-empty `connector` is then refused (until SD-1e).
pub fn check_storage_map(storage_map: &Value, policy: Option<&Obj>) -> Result<(), PolicyError> {
    let m = keys(storage_map, MAP_KEYS, MAP_REQUIRED, "the storage map")?;
    canonical_json(storage_map)?; // no null, no float anywhere
    if pj::as_int(m.get("v")) != Some(1) {
        return Err(bad("the storage map must be version 1"));
    }
    let Some(org) = m["org"].as_str().filter(|o| place_ok(o)) else {
        return Err(bad("org must be 1 to 32 of a-z, 0-9 and -"));
    };
    if policy.is_some_and(|p| p.get("org").and_then(Value::as_str) != Some(org)) {
        return Err(bad("the storage map's org is not the policy's"));
    }
    int(&m["seq"], "seq", 1, MAX_INT)?;
    int(&m["issued"], "issued", 1, MAX_INT)?;
    if let Some(ms) = m.get("microsoft") {
        let ms = keys(ms, &["client_id", "tenant"], &["client_id", "tenant"], "microsoft")?;
        for k in ["client_id", "tenant"] {
            if !ms[k].as_str().is_some_and(guid_ok) {
                return Err(PolicyError::Bad(format!("microsoft.{k} must be a lower-case GUID")));
            }
        }
        if ms["tenant"].as_str() == Some(PERSONAL_TENANT) {
            return Err(bad("microsoft.tenant cannot be the personal Microsoft accounts tenant"));
        }
    }
    let mut ids: Vec<String> = Vec::new();
    let (mut connectors, mut sharepoint) = (false, false);
    for place in list(&m["places"], "places", MAP_PLACES_MAX, 0)? {
        let (pid, provider, connector) = check_place(place, policy)?;
        if ids.contains(&pid) {
            return Err(PolicyError::Bad(format!("places lists {pid} twice")));
        }
        ids.push(pid);
        connectors |= connector;
        sharepoint |= provider == "sharepoint";
    }
    if sharepoint && !m.contains_key("microsoft") {
        return Err(bad("microsoft (client_id and tenant) is required for a sharepoint place"));
    }
    if connectors {
        return Err(refused(CONNECTORS_REFUSED));
    }
    Ok(())
}

/// `lp("lucid-meet-org-storage-v1", canonical JSON of the map)` (empty JSON for a map canonical JSON refuses: every
/// caller checks the map first).
pub fn storage_map_bytes(storage_map: &Obj) -> Vec<u8> {
    let mut out = String::new();
    let json = match enc_obj(storage_map, &mut out, false) {
        Ok(()) => out.into_bytes(),
        Err(_) => Vec::new(),
    };
    lp(&[MAP_LABEL.as_bytes(), &json])
}

/// A verified signed org storage map.
#[derive(Clone, Debug)]
pub struct VerifiedMap {
    pub wire: Obj,
    pub org: String,
    pub seq: i64,
    pub hash: String,
    /// "root" or the intermediate's serial (hex).
    pub signer: String,
}

/// A relay's or device's check of a signed storage map, as `verify` checks a policy: the root-signed signer policy,
/// the signature by the root or the signer's current (or previous) intermediate valid at `issued` and not in the
/// root's CRL, `check_storage_map`, then an org the root assigned domains to.
pub fn verify_storage_map(
    wire: &Value,
    root: &Cert,
    signer_policy: &Obj,
    root_crl: Option<&Crl>,
    previous_serial: &str,
    now: f64,
) -> Result<VerifiedMap, PolicyError> {
    let w = keys(wire, MAP_WIRE_KEYS, MAP_WIRE_KEYS, "the signed storage map")?;
    if canonical_json(wire)?.len() > MAP_MAX {
        return Err(bad("the signed storage map is larger than 256 KB"));
    }
    if !verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = signer_terms(signer_policy)?;
    let m = keys(&w["map"], MAP_KEYS, MAP_REQUIRED, "the storage map")?;
    let issued = int(&m["issued"], "issued", 1, MAX_INT)?;
    if issued as f64 > now + SKEW as f64 {
        return Err(refused("the storage map is dated in the future"));
    }
    let sig = pj::b64_strict(&pj::py_str(&w["sig"])).ok_or("sig must be base64")?;
    canonical_json(&w["map"])?;
    let data = storage_map_bytes(m);
    let chain = match &w["chain"] {
        Value::Array(c) if c.len() <= 1 && c.iter().all(Value::is_string) => c,
        _ => return Err(bad("chain must be [] or [one intermediate PEM]")),
    };
    let inter = chain
        .first()
        .and_then(Value::as_str)
        .map(|pem| Some(pem).filter(|p| p.is_ascii()).and_then(Cert::from_pem).ok_or("the chain is not a certificate"))
        .transpose()?;
    let signer = match &inter {
        Some(c) => check_intermediate(c, root, &terms, previous_serial, issued, root_crl)?,
        None => "root".to_string(),
    };
    let spki = inter.as_ref().map_or(&root.spki, |c| &c.spki);
    if !ecdsa_sha256_verified(spki, &data, &sig) {
        return Err(refused("the storage map's signature does not verify"));
    }
    check_storage_map(&w["map"], None)?;
    let org = pj::text_of(m, "org");
    if !terms.org_domains.contains_key(&org) {
        return Err(refused(DOMAIN_REFUSED));
    }
    Ok(VerifiedMap {
        wire: w.clone(),
        org,
        seq: pj::as_int(m.get("seq")).unwrap_or(0),
        hash: sha256_hex(&data),
        signer,
    })
}

/// What a relay keeps (13.5, SD1-R14): per org the newest storage map and the one the org's current policy names by
/// `map_sha256` (at most 2 per org, 64 orgs), so a map uploaded before the policy is re-signed breaks nobody.
#[derive(Default)]
pub struct MapStore {
    pub newest: IndexMap<String, VerifiedMap>,
    pub kept: IndexMap<String, IndexMap<String, VerifiedMap>>,
}

impl MapStore {
    /// Verify and keep one signed map. `named`: the `map_sha256` of the org's current policy ("" when none), kept
    /// even when it is not the newest. A `seq` not above the newest is refused unless it is that named map.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_at(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
        now: f64,
        named: &str,
    ) -> Result<VerifiedMap, PolicyError> {
        let vm = verify_storage_map(wire, root, signer_policy, root_crl, previous_serial, now)?;
        if let Some(held) = self.kept.get(&vm.org).and_then(|h| h.get(&vm.hash)) {
            return Ok(held.clone());
        }
        match self.newest.get(&vm.org) {
            None if !self.kept.contains_key(&vm.org) && self.kept.len() >= MAP_ORGS_MAX => {
                return Err(refused("this relay already holds the storage maps of 64 organizations"));
            }
            Some(cur) if vm.seq <= cur.seq && vm.hash != named => {
                return Err(PolicyError::Refused(format!("that storage map's seq is not higher than {}", cur.seq)));
            }
            _ => {}
        }
        if self.newest.get(&vm.org).is_none_or(|cur| vm.seq > cur.seq) {
            self.newest.insert(vm.org.clone(), vm.clone());
        }
        self.kept.entry(vm.org.clone()).or_default().insert(vm.hash.clone(), vm.clone());
        self.prune(&vm.org, named);
        Ok(vm)
    }

    /// Keep only the org's newest map and the one its current policy names.
    pub fn prune(&mut self, org: &str, named: &str) {
        let newest = self.newest.get(org).map(|v| v.hash.clone()).unwrap_or_default();
        if let Some(held) = self.kept.get_mut(org) {
            held.retain(|h, _| *h == newest || h == named);
        }
    }

    /// `GET /v1/org/storage?org=` (the newest) or `&sha256=` (that kept map).
    pub fn get(&self, org: &str, sha256: &str) -> Option<&Obj> {
        if sha256.is_empty() {
            self.newest.get(org).map(|v| &v.wire)
        } else {
            self.kept.get(org).and_then(|h| h.get(&sha256.to_lowercase())).map(|v| &v.wire)
        }
    }

    /// Every kept map, by org and `seq` (what `ext["pc"]["maps"]` holds).
    pub fn persisted(&self) -> Vec<Value> {
        let mut orgs: Vec<&String> = self.kept.keys().collect();
        orgs.sort();
        let mut out = Vec::new();
        for org in orgs {
            let mut maps: Vec<&VerifiedMap> = self.kept[org].values().collect();
            maps.sort_by_key(|v| v.seq);
            out.extend(maps.into_iter().map(|v| Value::Object(v.wire.clone())));
        }
        out
    }
}

/// LS-1 section 2: a canonical IPv4 dotted quad (no leading zeros), as a u32.
fn ipv4(s: &str) -> Option<u32> {
    let a: std::net::Ipv4Addr = s.parse().ok()?;
    (a.to_string() == s).then(|| u32::from(a))
}

/// LS-1 section 2: a canonical private IPv4 CIDR, prefix 8 to 32, host bits zero, inside one private block.
fn lan_network(s: &str) -> Option<(u32, u32)> {
    let (addr, len) = s.split_once('/')?;
    let base = ipv4(addr)?;
    let n: u32 = len.parse().ok()?;
    if n.to_string() != len || !(8..=32).contains(&n) {
        return None;
    }
    let mask = u32::MAX << (32 - n);
    if base & !mask != 0 {
        return None;
    }
    let inside = LAN_BLOCKS.iter().any(|(b, bn)| {
        let bm = u32::MAX << (32 - bn);
        n >= *bn && base & bm == *b
    });
    inside.then_some((base, mask))
}

const LAN_BLOCKS: [(u32, u32); 4] = [(0x0A00_0000, 8), (0xAC10_0000, 12), (0xC0A8_0000, 16), (0x6440_0000, 10)];

fn lan_scope_ok(s: &Value) -> bool {
    let Some(o) = s.as_object() else { return false };
    if o.keys().any(|k| !LAN_SCOPE_KEYS.contains(&k.as_str())) {
        return false;
    }
    let Some(nets) = o.get("networks").and_then(Value::as_array) else { return false };
    if nets.is_empty() || nets.len() > 32 {
        return false;
    }
    let mut parsed = Vec::new();
    let mut seen_nets = HashSet::new();
    for n in nets {
        let Some(t) = n.as_str() else { return false };
        let Some(net) = lan_network(t) else { return false };
        if !seen_nets.insert(t) {
            return false;
        }
        parsed.push(net);
    }
    if let Some(ttl) = o.get("ttl") {
        if !ttl.as_i64().is_some_and(|t| (1..=16).contains(&t)) {
            return false;
        }
    }
    if let Some(anchors) = o.get("anchors") {
        let Some(list) = anchors.as_array() else { return false };
        if list.len() > 16 {
            return false;
        }
        let mut seen = HashSet::new();
        for a in list {
            let Some(t) = a.as_str() else { return false };
            let Some(ip) = ipv4(t) else { return false };
            if !seen.insert(t) || !parsed.iter().any(|(b, m)| ip & m == *b) {
                return false;
            }
        }
    }
    if let Some(sites) = o.get("sites") {
        let Some(list) = sites.as_array() else { return false };
        if list.len() > 32 {
            return false;
        }
        let mut names = HashSet::new();
        let mut used = HashSet::new();
        for site in list {
            let Some(so) = site.as_object() else { return false };
            if so.len() != 2 {
                return false;
            }
            let Some(name) = so.get("name").and_then(Value::as_str) else { return false };
            let count = name.chars().count();
            if !(1..=40).contains(&count) || name.chars().any(char::is_control) || !names.insert(name) {
                return false;
            }
            let Some(members) = so.get("networks").and_then(Value::as_array) else { return false };
            if members.is_empty() || members.len() > 32 {
                return false;
            }
            for m in members {
                let Some(t) = m.as_str() else { return false };
                if !seen_nets.contains(t) || !used.insert(t) {
                    return false;
                }
            }
        }
    }
    true
}

/// NT-1 section 3.9: the policy turns message previews off for the people it covers.
pub fn previews_off(policy: &Obj) -> bool {
    policy.get("notify").and_then(|n| n.get("previews")).and_then(Value::as_str) == Some("off")
}

pub const NOTIFY_TOO_SOON: &str = "Message previews can be turned off by policy once every Hub and iPhone runs 0.97.0 or later";
pub const VIDEO_TOO_SOON: &str = "A team background can be set by policy once every Hub and iPhone runs 0.98.0 or later";
pub const LAN_SCOPE_TOO_SOON: &str = "Own-network reach across networks can be set by policy once every Hub and iPhone runs 0.98.0 or later";
pub const WATCH_TOO_SOON: &str = "Apple Watch can be set by policy once every Hub and iPhone runs 0.98.1 or later";
pub const WA_TOO_SOON: &str = "Guest and web rules can be set by policy once every Hub and iPhone runs 0.98.3 or later";
/// The WA-1 release of the Hub and the iPhone (reads `guests` and `web_devices`).
const WA_CLIENTS: &[(&str, &str)] = &[("hub", "0.98.3"), ("ios", "0.98.3")];
pub const GIFS_TOO_SOON: &str = "GIPHY can be set by policy once every Hub and iPhone runs 0.99.7.1 or later";
/// AP-1 section 2.2: the AP-1 release of each app (older apps refuse a policy with `protect`).
pub const PROTECT_CLIENTS: &[(&str, &str)] = &[("hub", "0.99.7.5"), ("ios", "0.99.7.5"), ("android", "0.99.7.5")];
pub const PROTECT_NEEDS: &str =
    "Mobile app protection can be set by policy once every Meeting Hub, iPhone and Android app runs 0.99.7.5 or later. Raise the relay's minimum app versions first.";
/// MV-2d section 4: the release of each app that first reads `backup`.
pub const BACKUP_CLIENTS: &[(&str, &str)] = &[("hub", "0.99.8"), ("ios", "0.99.8"), ("android", "0.99.8")];
pub const BACKUP_NEEDS: &str =
    "Message backup can be set by policy once every Meeting Hub, iPhone and Android app runs 0.99.8 or later. Raise the relay's minimum app versions first.";
/// NT-1 section 3.9, BG-1 section 2.2, LS-1 section 2, AW-1 section 2.2, WA-1 sections 3.5 and 7.1, GF-1 section 3,
/// FE-1p 3.4, AP-1 section 2.2, MV-2d section 4, MV-2 contract 10, IN-1 3 and PE-1 3: each gated key, the app
/// releases that first read it (older devices refuse unknown keys), and the refusal. Each row names its own apps.
const CLIENT_GATES: [(&str, &[(&str, &str)], &str); 13] = [
    ("notify", &[("hub", "0.97.0"), ("ios", "0.97.0")], NOTIFY_TOO_SOON),
    ("video", &[("hub", "0.98.0"), ("ios", "0.98.0")], VIDEO_TOO_SOON),
    ("lan_scope", &[("hub", "0.98.0"), ("ios", "0.98.0")], LAN_SCOPE_TOO_SOON),
    ("watch", &[("hub", "0.98.1"), ("ios", "0.98.1")], WATCH_TOO_SOON),
    ("guests", WA_CLIENTS, WA_TOO_SOON),
    ("web_devices", WA_CLIENTS, WA_TOO_SOON),
    ("gifs", &[("hub", "0.99.7.1"), ("ios", "0.99.7.1")], GIFS_TOO_SOON),
    ("sharing", &ORG_SIGNED_CLIENTS, SHARING_NEEDS),
    ("protect", PROTECT_CLIENTS, PROTECT_NEEDS),
    ("backup", BACKUP_CLIENTS, BACKUP_NEEDS),
    ("backup_passkey", BACKUP_CLIENTS, BACKUP_NEEDS),
    ("intune", BACKUP_CLIENTS, INTUNE_NEEDS),
    ("people", PEOPLE_CLIENTS, PEOPLE_NEEDS),
];

/// client_gate: a policy with a key in CLIENT_GATES is signed only once the relay's minimums (`min_client` and the
/// release's) reach that key's release of every app its row names.
pub fn client_gate(policy: Option<&Value>, minimums: &Obj) -> Result<(), String> {
    let Some(p) = policy.and_then(Value::as_object) else { return Ok(()) };
    for (key, clients, needs) in CLIENT_GATES {
        let ready = clients.iter().all(|(app, least)| minimums.get(*app).map(|v| crate::meet_common::version_key(&pj::py_str(v)) >= crate::meet_common::version_key(least)).unwrap_or(false));
        if p.contains_key(key) && !ready {
            return Err(needs.into());
        }
    }
    Ok(())
}

// ---- FE-1p: signed organizations and `sharing` (docs/fe/contract-fe1p.md 2.1, 3.1, 3.4, 4 and 5) ----------------

/// 3.1: mail domains many unrelated people share; such a domain cannot belong to one organization.
pub const SHARED_MAIL_DOMAINS: &[&str] = &[
    "aol.com", "gmail.com", "gmx.com", "gmx.net", "googlemail.com", "hotmail.com", "icloud.com", "live.com", "mac.com", "mail.com", "me.com",
    "msn.com", "outlook.com", "proton.me", "protonmail.com", "yahoo.com", "yandex.com", "zoho.com",
];
/// 4.3: the `sharing` fields the signer accepts in FE-1p (later slices add theirs).
pub const SHARING_ENABLED: &[&str] = &["external_orgs", "external_conversations", "relay_labels"];
/// 4.5 (`{field}` is the field's name).
pub const SHARING_LATER: &str = "sharing.{field} is not available on this relay yet";
/// 4.2, in the table's order (the order fields are checked in).
const SHARING_KEYS: &[&str] = &[
    "external_orgs", "external_conversations", "relay_labels", "external_create", "external_days", "external_review_days", "link_scopes",
    "link_default", "link_days_max", "anyone_password", "downloads", "external_files", "accept_plain_recordings", "lobby_floor", "record",
    "transcribe", "external_chat",
];
/// 3.4: the FE-1p release of each app (apps older than it refuse any policy with `sharing`).
pub const ORG_SIGNED_CLIENTS: [(&str, &str); 3] = [("hub", "0.99.8"), ("ios", "0.99.8"), ("android", "0.99.8")];
pub const SHARING_NEEDS: &str =
    "Sharing rules need every Meeting Hub, iPhone and Android app at 0.99.8 or later. Raise the relay's minimum app versions first.";
const CONVERSATION_KINDS: &[&str] = &["channel_private", "channel_public", "dm", "group"];
const LINK_SCOPES: &[&str] = &["anyone", "existing", "org", "people"];
const EXTERNAL_ORGS_MAX: usize = 200;

// 4.5 words (`{org}`, `{other}` and `{kind}` are filled in by `sharing_words`).
pub const EXTERNAL_ORG_REFUSED: &str = "{org}'s policy does not allow conversations with {other}.";
pub const EXTERNAL_KIND_REFUSED: &str = "{org}'s people cannot be added to {kind}.";
pub const EXTERNAL_KIND_NO_ORG: &str = "People outside {org} cannot be added to {kind}.";
pub const EXTERNAL_READ_ONLY: &str = "{org}'s policy no longer allows conversations with {other}, so this conversation is read-only.";
pub const EXTERNAL_MEETING_REFUSED: &str = "{org}'s policy does not allow meetings with {other}.";
pub const RELAY_LABEL: &str = "Organization label set by a relay admin";
pub const NOT_IN_ORG: &str = "Not in your organization";

// 3.2, 3.6 and 5: the migration routes' words.
pub const ORG_PREVIEW_CHANGED: &str = "Organization migration changed; review the preview again.";
pub const ORG_PREVIEW_REQUIRED: &str = "preview is required; review the preview first.";
pub const ORG_LABELS_RETIRED: &str = "Organization labels are retired on this relay. Organizations come from the signer policy.";
pub const ORG_ALREADY_RETIRED: &str = "Organization labels are already retired on this relay.";
pub const ORGANIZATIONS_RETIRED_SETTING: &str = "relay settings: organizations is retired on this relay; remove the key from relay.json";
/// 5: the preview digest's label (not a signature).
pub const PREVIEW_LABEL: &str = "lucid-meet-org-preview-v1";

/// `{what} must list 1 to 4 of ...` (a wrong entry or count) and sorted, each once.
fn sharing_choices(v: &Value, what: &str, allowed: &[&str], words: &str) -> Result<Vec<String>, PolicyError> {
    let Some(a) = v.as_array().filter(|a| (1..=allowed.len()).contains(&a.len())) else { return Err(bad(words)) };
    let mut out: Vec<String> = Vec::with_capacity(a.len());
    for x in a {
        let Some(s) = x.as_str().filter(|s| allowed.contains(s)) else { return Err(bad(words)) };
        if out.last().is_some_and(|prev| prev.as_bytes() >= s.as_bytes()) {
            return Err(PolicyError::Bad(format!("{what} must be sorted, each entry once")));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

fn sharing_one_of(s: &Obj, key: &str, allowed: &[&str], words: &str) -> Result<(), PolicyError> {
    match s.get(key) {
        Some(v) if !v.as_str().is_some_and(|x| allowed.contains(&x)) => Err(bad(words)),
        _ => Ok(()),
    }
}

fn sharing_bool(s: &Obj, key: &str) -> Result<(), PolicyError> {
    match s.get(key) {
        Some(v) if !v.is_boolean() => Err(PolicyError::Bad(format!("sharing.{key} must be true or false"))),
        _ => Ok(()),
    }
}

/// `check_sharing` (4.2): the `sharing` object of the policy of `org` with `domains`. `enabled`: the fields the
/// signer accepts (`SHARING_ENABLED`); None (relays and apps verifying a signed policy) accepts every field. Bad
/// naming the field; Refused `SHARING_LATER` for the first field outside `enabled`, once every field rule passed.
pub fn check_sharing(sharing: &Value, org: &str, domains: &[&str], enabled: Option<&[&str]>) -> Result<(), PolicyError> {
    let s = keys(sharing, SHARING_KEYS, &[], "sharing")?;
    if s.is_empty() {
        return Err(bad("sharing needs at least one rule"));
    }
    if let Some(e) = s.get("external_orgs") {
        let o = keys(e, &["mode", "list"], &["mode", "list"], "sharing.external_orgs")?;
        let mode = o["mode"].as_str().filter(|m| ["all", "allow", "block"].contains(m)).ok_or_else(|| bad("sharing.external_orgs.mode must be all, allow or block"))?;
        let Some(names) = o["list"].as_array().filter(|a| a.len() <= EXTERNAL_ORGS_MAX) else {
            return Err(bad("sharing.external_orgs.list must be a list of 0 to 200 entries"));
        };
        let mut seen: Vec<&str> = Vec::with_capacity(names.len());
        for x in names {
            let Some(name) = x.as_str().filter(|n| !n.ends_with('\n') && (slug_ok(n) || is_domain(n))) else {
                return Err(bad("sharing.external_orgs.list must list org ids and lower-case DNS names"));
            };
            if name.starts_with(APPS_PREFIX) {
                return Err(bad("sharing.external_orgs.list must not name an apps. domain"));
            }
            if name == org {
                return Err(bad("sharing.external_orgs.list must not name this organization"));
            }
            if domains.contains(&name) {
                return Err(bad("sharing.external_orgs.list must not name this organization's domains"));
            }
            seen.push(name);
        }
        if seen.windows(2).any(|w| w[0].as_bytes() >= w[1].as_bytes()) {
            return Err(bad("sharing.external_orgs.list must be sorted, each entry once"));
        }
        if mode == "all" && !names.is_empty() {
            return Err(bad("sharing.external_orgs.list must be empty when mode is all"));
        }
    }
    if let Some(v) = s.get("external_conversations") {
        let words = "sharing.external_conversations must list 1 to 4 of channel_private, channel_public, dm and group";
        sharing_choices(v, "sharing.external_conversations", CONVERSATION_KINDS, words)?;
    }
    sharing_one_of(s, "relay_labels", &["marked", "ignore"], "sharing.relay_labels must be marked or ignore")?;
    sharing_bool(s, "external_create")?;
    let days = s.get("external_days").map(|v| int(v, "sharing.external_days", 30, 400)).transpose()?;
    let review = s.get("external_review_days").map(|v| int(v, "sharing.external_review_days", 30, 400)).transpose()?;
    if let (Some(d), Some(r)) = (days, review) {
        if r > d {
            return Err(bad("sharing.external_review_days must be at most sharing.external_days"));
        }
    }
    let scopes = match s.get("link_scopes") {
        Some(v) => Some(sharing_choices(v, "sharing.link_scopes", LINK_SCOPES, "sharing.link_scopes must list 1 to 4 of anyone, existing, org and people")?),
        None => None,
    };
    if let Some(v) = s.get("link_default") {
        let Some(d) = v.as_str().filter(|d| LINK_SCOPES.contains(d)) else {
            return Err(bad("sharing.link_default must be anyone, existing, org or people"));
        };
        if scopes.as_ref().is_some_and(|sc| !sc.iter().any(|x| x == d)) {
            return Err(bad("sharing.link_default must be one of sharing.link_scopes"));
        }
    }
    if let Some(v) = s.get("link_days_max") {
        int(v, "sharing.link_days_max", 1, 365)?;
    }
    sharing_bool(s, "anyone_password")?;
    sharing_one_of(s, "downloads", &["everyone", "organizers", "off"], "sharing.downloads must be everyone, organizers or off")?;
    sharing_one_of(s, "external_files", &["off", "people", "any"], "sharing.external_files must be off, people or any")?;
    sharing_bool(s, "accept_plain_recordings")?;
    sharing_one_of(s, "lobby_floor", &["off", "external", "everyone"], "sharing.lobby_floor must be off, external or everyone")?;
    sharing_one_of(s, "record", &["organizers", "members", "everyone"], "sharing.record must be organizers, members or everyone")?;
    sharing_one_of(s, "transcribe", &["organizers", "members", "everyone"], "sharing.transcribe must be organizers, members or everyone")?;
    sharing_one_of(s, "external_chat", &["on", "meeting", "off"], "sharing.external_chat must be on, meeting or off")?;
    if let Some(enabled) = enabled {
        if let Some(field) = SHARING_KEYS.iter().find(|k| s.contains_key(**k) && !enabled.contains(k)) {
            return Err(refused(&SHARING_LATER.replace("{field}", field)));
        }
    }
    Ok(())
}

/// Which rule of a `sharing` object refused (4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharingRefusal {
    /// `external_orgs`
    Org,
    /// `external_conversations`
    Kind,
}

/// `sharing_allows` (4.4): whether an org's `sharing` allows a person of `other_org` ("" none) at `other_domain` in a
/// conversation of `kind` (None: a meeting, `external_orgs` only). `external_orgs` is checked first.
pub fn sharing_allows(sharing: &Obj, kind: Option<&str>, other_org: &str, other_domain: &str) -> Result<(), SharingRefusal> {
    if let Some(e) = sharing.get("external_orgs").and_then(Value::as_object) {
        let listed = e.get("list").and_then(Value::as_array).is_some_and(|l| {
            l.iter().filter_map(Value::as_str).any(|x| (!other_org.is_empty() && x == other_org) || (!other_domain.is_empty() && x == other_domain))
        });
        let ok = match e.get("mode").and_then(Value::as_str) {
            Some("allow") => listed,
            Some("block") => !listed,
            _ => true,
        };
        if !ok {
            return Err(SharingRefusal::Org);
        }
    }
    if let (Some(k), Some(kinds)) = (kind, sharing.get("external_conversations").and_then(Value::as_array)) {
        if !kinds.iter().any(|x| x.as_str() == Some(k)) {
            return Err(SharingRefusal::Kind);
        }
    }
    Ok(())
}

/// The 4.5 kind words of a conversation kind.
pub fn kind_words(kind: &str) -> &'static str {
    match kind {
        "channel_private" => "private channels",
        "channel_public" => "public channels",
        "group" => "group chats",
        _ => "direct messages",
    }
}

/// The lower-case part of a principal after its last `@` ("" without one).
pub fn principal_domain(principal: &str) -> String {
    principal.rsplit_once('@').map(|(_, d)| d.to_lowercase()).unwrap_or_default()
}

/// The signed org of a principal (2.1): `{id, label, seq}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedOrg {
    pub id: String,
    pub label: String,
    pub seq: i64,
}

/// The newest policy an org has on this relay (expired ones included): its label, seq and `sharing`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldOrg {
    pub label: String,
    pub seq: i64,
    pub sharing: Option<Obj>,
    /// `policy_hash` (the preview's `policies`, 5).
    pub hash: String,
}

/// `signed_org` (2.1, shared interface I-FE1P): split at the last `@`; an `apps.` domain belongs to its base domain's
/// org; an org with no held policy is labeled with its id and seq 0.
pub fn signed_org(principal: &str, terms: &SignerTerms, held: &IndexMap<String, HeldOrg>) -> Option<SignedOrg> {
    let (_, domain) = principal.rsplit_once('@')?;
    let domain = domain.to_lowercase();
    let base = domain.strip_prefix(APPS_PREFIX).unwrap_or(&domain);
    let org = terms.org_of(base);
    if org.is_empty() {
        return None;
    }
    Some(match held.get(&org) {
        Some(h) => SignedOrg { label: h.label.clone(), seq: h.seq, id: org },
        None => SignedOrg { label: org.clone(), id: org, seq: 0 },
    })
}

/// What `signed_org` and the 4.4 checks read: the verified signer policy terms and the newest policy of each org.
#[derive(Clone, Debug, Default)]
pub struct OrgBook {
    pub terms: SignerTerms,
    pub held: IndexMap<String, HeldOrg>,
    /// Hex SHA-256 of `preview_canonical_json` of the signer policy held ("" when none; the preview's
    /// `signer_policy_sha256`, 5).
    pub signer_policy_sha256: String,
}

/// One side's refusal: the refusing org's label, the rule, and the other person's signed label (None: no org) and
/// domain.
type SideRefusal = (String, SharingRefusal, Option<String>, String);

impl OrgBook {
    /// Holds a policy of an org unless one with the same or a higher `seq` is held.
    pub fn hold(&mut self, policy: &Obj) {
        let org = pj::text_of(policy, "org");
        let seq = int_of(policy.get("seq"));
        if org.is_empty() || self.held.get(&org).is_some_and(|h| h.seq >= seq) {
            return;
        }
        let sharing = policy.get("sharing").and_then(Value::as_object).cloned();
        self.held.insert(org, HeldOrg { label: pj::text_of(policy, "label"), seq, sharing, hash: sha256_hex(&signed_bytes(policy)) });
    }

    /// The same signed orgs, labels and rules (what `effective_org` and the 4.4 checks read).
    pub fn same_as(&self, other: &OrgBook) -> bool {
        self.terms.org_domains == other.terms.org_domains && self.held == other.held && self.signer_policy_sha256 == other.signer_policy_sha256
    }

    pub fn signed_org(&self, principal: &str) -> Option<SignedOrg> {
        signed_org(principal, &self.terms, &self.held)
    }

    /// `checker`'s org (with a held `sharing`) checks `other`, unless both have the same signed org.
    fn side(&self, checker: &str, other: &str, kind: Option<&str>) -> Option<SideRefusal> {
        let x = self.signed_org(checker)?;
        let sharing = self.held.get(&x.id)?.sharing.as_ref()?;
        let y = self.signed_org(other);
        if y.as_ref().is_some_and(|y| y.id == x.id) {
            return None;
        }
        let domain = principal_domain(other);
        let id = y.as_ref().map(|y| y.id.as_str()).unwrap_or_default();
        sharing_allows(sharing, kind, id, &domain).err().map(|r| (x.label, r, y.map(|y| y.label), domain))
    }

    /// 4.4 join points: `joiner` joining a conversation of `kind` with `members`. Every member's org checks the joiner
    /// (members lower-cased, sorted by UTF-8 bytes, each once), then the joiner's org checks every member. `kind` None (a room) checks `external_orgs` only.
    /// None: allowed; Some: the 403 words.
    pub fn conversation_refusal(&self, kind: Option<&str>, members: &[String], joiner: &str) -> Option<String> {
        let joiner = joiner.to_lowercase();
        let joiner = joiner.as_str();
        let others = distinct_others(members, joiner);
        let words_kind = kind.unwrap_or_default();
        if let Some(r) = others.iter().find_map(|p| self.side(p, joiner, kind)) {
            return Some(conversation_words(&r, words_kind, r.2.as_deref()));
        }
        // the joiner's own org refused: the kind words still name the joiner's org (the checker)
        let r = others.iter().find_map(|p| self.side(joiner, p, kind))?;
        Some(conversation_words(&r, words_kind, Some(r.0.as_str())))
    }

    /// 4.4 read-only: the first forbidden pair (every member's org checks every other member, members lower-cased,
    /// sorted by UTF-8 bytes and each once) gives
    /// `EXTERNAL_READ_ONLY`; `kind` None (a room) checks `external_orgs` only. None: writable.
    pub fn read_only(&self, kind: Option<&str>, members: &[String]) -> Option<String> {
        let all = distinct_others(members, "");
        for a in &all {
            for b in &all {
                if a == b {
                    continue;
                }
                if let Some(r) = self.side(a, b, kind) {
                    return Some(sharing_words(EXTERNAL_READ_ONLY, &r));
                }
            }
        }
        None
    }

    /// 4.4 meetings: the organizer's (or stage host's) org checks the joiner first, then the joiner's org checks the
    /// host (`external_orgs` only). None: allowed; Some: `EXTERNAL_MEETING_REFUSED` naming the refusing org.
    pub fn meeting_refusal(&self, host: &str, joiner: &str) -> Option<String> {
        let (host, joiner) = (host.to_lowercase(), joiner.to_lowercase());
        if host.is_empty() || host == joiner {
            return None;
        }
        let r = self.side(&host, &joiner, None).or_else(|| self.side(&joiner, &host, None))?;
        Some(sharing_words(EXTERNAL_MEETING_REFUSED, &r))
    }
}

/// Members other than `skip`, lower-cased, sorted by UTF-8 bytes and each once (4.4: the caller's order never decides
/// which refusal is named).
fn distinct_others(members: &[String], skip: &str) -> Vec<String> {
    let skip = skip.to_lowercase();
    let mut out: Vec<String> = members.iter().map(|m| m.to_lowercase()).filter(|m| *m != skip).collect();
    out.sort();
    out.dedup();
    out
}

/// `<other>` of 4.4: "people from <org>" or "people at <domain>".
fn other_words(other_label: Option<&String>, domain: &str) -> String {
    match other_label {
        Some(l) => format!("people from {l}"),
        None => format!("people at {domain}"),
    }
}

/// `{org}` and `{other}` of a 4.5 template filled from a side's refusal.
fn sharing_words(template: &str, r: &SideRefusal) -> String {
    template.replace("{org}", &r.0).replace("{other}", &other_words(r.2.as_ref(), &r.3))
}

/// 4.5 words of a conversation refusal; `joiner_label` is the joining person's signed org label (None: no org).
fn conversation_words(r: &SideRefusal, kind: &str, joiner_label: Option<&str>) -> String {
    match (r.1, joiner_label) {
        (SharingRefusal::Org, _) => sharing_words(EXTERNAL_ORG_REFUSED, r),
        (SharingRefusal::Kind, Some(label)) => EXTERNAL_KIND_REFUSED.replace("{org}", label).replace("{kind}", kind_words(kind)),
        (SharingRefusal::Kind, None) => EXTERNAL_KIND_NO_ORG.replace("{org}", &r.0).replace("{kind}", kind_words(kind)),
    }
}

/// The bytes of the preview digest (5): `lp("lucid-meet-org-preview-v1", route, preview_canonical_json(request),
/// preview_canonical_json(inputs))`.
pub fn preview_bytes(route: &str, request: &Value, inputs: &Value) -> Result<Vec<u8>, String> {
    let req = preview_canonical_json(request)?;
    let inp = preview_canonical_json(inputs)?;
    Ok(lp(&[PREVIEW_LABEL.as_bytes(), route.as_bytes(), &req, &inp]))
}

/// The preview digest (5): lower-case hex SHA-256 of `preview_bytes`.
pub fn preview_digest(route: &str, request: &Value, inputs: &Value) -> Result<String, String> {
    preview_bytes(route, request, inputs).map(|b| sha256_hex(&b))
}

/// True when the principal's domain is one of the policy's (never an `apps.` one).
pub fn covers(policy: &Obj, principal: &str) -> bool {
    let Ok((_, domain)) = split_principal(principal) else { return false };
    policy.get("domains").and_then(Value::as_array).is_some_and(|a| a.iter().any(|d| d.as_str() == Some(domain)))
}

/// One service a policy names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub kind: String,
    pub principal: String,
    pub device: String,
}

/// The services the policy names (archive first).
pub fn services(policy: &Obj) -> Vec<Service> {
    let mut out = Vec::new();
    if let Some(a) = policy.get("archive").and_then(Value::as_object).filter(|a| !a.is_empty()) {
        out.push(Service { kind: "archive".into(), principal: pj::text_of(a, "principal"), device: pj::text_of(a, "device") });
    }
    for app in policy.get("apps").and_then(Value::as_array).into_iter().flatten() {
        if let Some(a) = app.as_object() {
            out.push(Service { kind: "app".into(), principal: pj::text_of(a, "principal"), device: pj::text_of(a, "device") });
        }
    }
    out
}

pub fn names_service(policy: &Obj, kind: &str, principal: &str, device: &str) -> bool {
    services(policy).iter().any(|s| s.kind == kind && s.principal == principal && s.device == device)
}

pub fn expired(policy: &Obj, now: f64) -> bool {
    int_of(policy.get("expires")) as f64 <= now
}

/// True when another org's current (unexpired) policy lists one of this policy's domains (`domain_claims`).
fn domain_claimed<'a>(policy: &Obj, others: impl Iterator<Item = &'a Obj>, now: f64) -> bool {
    let Some(mine) = policy.get("domains").and_then(Value::as_array) else { return false };
    others
        .filter(|o| o.get("org") != policy.get("org") && !expired(o, now))
        .any(|o| o.get("domains").and_then(Value::as_array).is_some_and(|d| d.iter().any(|x| mine.contains(x))))
}

// ---- verifying ------------------------------------------------------------------------------------------------

/// Python json.dumps(v, sort_keys=True, separators=(",", ":")) (ensure_ascii).
fn dumps_sorted(v: &Value, out: &mut String) {
    match v {
        Value::Object(o) => dumps_sorted_obj(o, "", out),
        Value::Array(a) => {
            out.push('[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                dumps_sorted(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&pj::dumps_compact(other)),
    }
}

fn dumps_sorted_obj(o: &Obj, skip: &str, out: &mut String) {
    let mut pairs: Vec<(&String, &Value)> = o.iter().filter(|(k, _)| skip.is_empty() || k.as_str() != skip).collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    out.push('{');
    for (i, (k, item)) in pairs.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        pj::string_text(k, true, out);
        out.push(':');
        dumps_sorted(item, out);
    }
    out.push('}');
}

/// meet_pki.verify_policy: `policy_sig` is the root's ECDSA signature (base64 DER; P-256 SHA-256, P-384 SHA-384) over the
/// policy's compact sorted JSON without `policy_sig`.
pub fn verify_signer_policy(root: &Cert, policy: &Obj) -> bool {
    let Some(sig) = pj::b64_strict(&pj::s(policy, "policy_sig")) else { return false };
    ecdsa_sha256_verified(&root.spki, signer_policy_body(policy).as_bytes(), &sig)
}

/// The terms of a signer policy one of `roots` signed, or None (unsigned, signed by another key, or malformed).
pub fn verified_terms(policy: &Obj, roots: &[Cert]) -> Option<SignerTerms> {
    roots.iter().any(|r| verify_signer_policy(r, policy)).then(|| signer_terms(policy).ok()).flatten()
}

/// The bytes the root signs for a signer policy: its compact sorted JSON without `policy_sig`.
pub fn signer_policy_body(policy: &Obj) -> String {
    let mut body = String::new();
    dumps_sorted_obj(policy, "policy_sig", &mut body);
    body
}

/// A verified signed policy.
#[derive(Clone, Debug)]
pub struct Verified {
    pub wire: Obj,
    pub policy: Obj,
    pub org: String,
    pub label: String,
    pub seq: i64,
    pub hash: String,
    /// "root" or the intermediate's serial (hex).
    pub signer: String,
}

pub fn check_intermediate(
    inter: &Cert,
    root: &Cert,
    terms: &SignerTerms,
    previous_serial: &str,
    issued: i64,
    root_crl: Option<&Crl>,
) -> Result<String, PolicyError> {
    if !inter.ca {
        return Err(refused("an end-entity certificate never signs a policy"));
    }
    if !inter.issued_directly_by_root(root) {
        return Err(refused("the policy's signing certificate was not issued by the root"));
    }
    let previous = previous_serial.to_lowercase();
    if ![terms.intermediate_serial.as_str(), previous.as_str()].iter().any(|s| !s.is_empty() && *s == inter.serial) {
        return Err(refused("the policy was not signed by the signer's current signing certificate"));
    }
    if !(inter.not_before..=inter.not_after).contains(&issued) {
        return Err(refused("the policy's signing certificate was not valid when it was issued"));
    }
    let Some(crl) = root_crl else {
        return Err(refused("the root's revocation list is needed to check the signing certificate"));
    };
    if crl.issuer != root.subject || !crl.signature_valid(&root.spki) {
        return Err(refused("that revocation list is not the root's"));
    }
    if crl.serials.contains(&inter.serial) {
        return Err(refused("the policy's signing certificate was revoked"));
    }
    Ok(inter.serial.clone())
}

/// A device's (and the relay's) check of a signed policy: the root-signed signer policy, the signature by the root
/// or by the signer's current (or previous) intermediate valid at `issued` and not in the root's CRL, then every
/// field rule and the domains against `org_domains`.
pub fn verify(
    wire: &Value,
    root: &Cert,
    signer_policy: &Obj,
    root_crl: Option<&Crl>,
    previous_serial: &str,
    now: f64,
) -> Result<Verified, PolicyError> {
    let w = keys(wire, WIRE_KEYS, WIRE_KEYS, "the signed policy")?;
    if canonical_json(wire)?.len() > SIGNED_MAX {
        return Err(bad("the signed policy is larger than 64 KB"));
    }
    let chain = match &w["chain"] {
        Value::Array(c) if c.len() <= 1 && c.iter().all(Value::is_string) => c,
        _ => return Err(bad("chain must be [] or [one intermediate PEM]")),
    };
    if !verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = signer_terms(signer_policy)?;
    let p = keys(&w["policy"], TOP_KEYS, REQUIRED, "the policy")?;
    let issued = int(&p["issued"], "issued", 1, MAX_INT)?;
    if issued as f64 > now + SKEW as f64 {
        return Err(refused("the policy is dated in the future"));
    }
    let sig = pj::b64_strict(&pj::py_str(&w["sig"])).ok_or("sig must be base64")?;
    let data = signed_bytes(p);
    let inter = chain
        .first()
        .and_then(Value::as_str)
        .map(|pem| Some(pem).filter(|p| p.is_ascii()).and_then(Cert::from_pem).ok_or("the chain is not a certificate"))
        .transpose()?;
    let signer = match &inter {
        Some(c) => check_intermediate(c, root, &terms, previous_serial, issued, root_crl)?,
        None => "root".to_string(),
    };
    let spki = inter.as_ref().map_or(&root.spki, |c| &c.spki);
    if !ecdsa_sha256_verified(spki, &data, &sig) {
        return Err(refused("the policy's signature does not verify"));
    }
    check_policy(&w["policy"], &terms)?;
    Ok(Verified {
        wire: w.clone(),
        policy: p.clone(),
        org: pj::text_of(p, "org"),
        label: pj::text_of(p, "label"),
        seq: pj::as_int(p.get("seq")).unwrap_or(0),
        hash: sha256_hex(&data),
        signer,
    })
}

// ---- the relay's store ----------------------------------------------------------------------------------------

/// What a relay keeps: the newest policy per org (at most 64 orgs) and older ones by `policy_hash` while a
/// member-log entry or DM wrap still names them (the wires, in Python dict insertion order).
#[derive(Default)]
pub struct Store {
    pub newest: IndexMap<String, Verified>,
    pub by_hash: IndexMap<String, Obj>,
    /// 3.8: the lowerings kept next to each org's newest policy.
    pub book: Book,
}

/// A verified `lucid-identity-lowering-v1` wire.
#[derive(Clone, Debug)]
pub struct Lowering {
    pub wire: Obj,
    pub org: String,
    pub base_seq: i64,
    pub base_hash: String,
    pub next_seq: i64,
    pub effective_at: i64,
    pub policy: Obj,
    pub label: String,
    /// SHA-256 of the signed lowering bytes (what a cancel names).
    pub hash: String,
}

/// A verified `lucid-identity-lowering-cancel-v1` wire.
#[derive(Clone, Debug)]
pub struct Cancel {
    pub wire: Obj,
    pub org: String,
    pub base_seq: i64,
    pub next_seq: i64,
    pub lowering_sha256: String,
}

/// Python's `_LoweringBook`: held lowerings per org in `next_seq` order, canceled hashes, cancel wires and
/// conflicts.
#[derive(Default)]
pub struct Book {
    pub held: IndexMap<String, Vec<Lowering>>,
    pub canceled: IndexMap<String, HashSet<String>>,
    /// lowering hash -> cancel wire
    pub cancels: IndexMap<String, Obj>,
    pub conflicts: IndexMap<String, String>,
}

impl Book {
    fn latest(&self, org: &str, seq: i64, digest: &str) -> (i64, String) {
        let mut best = (seq, digest.to_string());
        for vl in self.held.get(org).into_iter().flatten() {
            if vl.next_seq > best.0 {
                best = (vl.next_seq, sha256_hex(&signed_bytes(&vl.policy)));
            }
        }
        best
    }

    fn add(&mut self, vl: Lowering, seq: i64, digest: &str) -> Result<bool, PolicyError> {
        let label = vl.label.clone();
        if self.canceled.get(&vl.org).is_some_and(|c| c.contains(&vl.hash)) {
            return Err(PolicyError::Refused(format!("that lowering of {label}'s rules was canceled")));
        }
        if vl.next_seq <= seq {
            return Ok(false);
        }
        let held = self.held.get(&vl.org).cloned().unwrap_or_default();
        if held.iter().any(|h| h.hash == vl.hash) {
            return Ok(false);
        }
        if held.iter().any(|h| h.base_seq == vl.base_seq) {
            let words = format!("Two different signed versions of {label}'s rules exist. Enforcement of new rules stopped; tell an administrator.");
            self.conflicts.insert(vl.org.clone(), words.clone());
            return Err(PolicyError::Refused(words));
        }
        if (vl.base_seq, vl.base_hash.clone()) != self.latest(&vl.org, seq, digest) {
            return Err(PolicyError::Refused(lowering_base(&label)));
        }
        let list = self.held.entry(vl.org.clone()).or_default();
        list.push(vl);
        list.sort_by_key(|h| h.next_seq);
        Ok(true)
    }

    fn cancel(&mut self, vc: &Cancel) -> bool {
        self.canceled.entry(vc.org.clone()).or_default().insert(vc.lowering_sha256.clone());
        self.cancels.insert(vc.lowering_sha256.clone(), vc.wire.clone());
        let held = self.held.entry(vc.org.clone()).or_default();
        let before = held.len();
        held.retain(|h| h.hash != vc.lowering_sha256);
        let changed = held.len() != before;
        if changed {
            self.conflicts.shift_remove(&vc.org);
        }
        changed
    }

    fn supersede(&mut self, org: &str, seq: i64) {
        if let Some(held) = self.held.get_mut(org).filter(|h| !h.is_empty()) {
            held.retain(|h| h.next_seq > seq);
            self.conflicts.shift_remove(org);
        }
    }

    /// The lowering in force at `now` above ordinary `seq` (None during a conflict).
    pub fn effective(&self, org: &str, seq: i64, now: f64) -> Option<&Lowering> {
        if self.conflicts.contains_key(org) {
            return None;
        }
        self.held.get(org)?.iter().filter(|vl| vl.effective_at as f64 <= now && vl.next_seq > seq).max_by_key(|vl| vl.next_seq)
    }

    pub fn newest(&self, org: &str) -> Option<&Lowering> {
        self.held.get(org)?.last()
    }
}

fn lowering_base(label: &str) -> String {
    format!("that lowering is not based on {label}'s current policy; nothing was signed")
}

/// The signer's signature (root, or its current or previous intermediate valid at `at` and not in the root's CRL)
/// over `data`; `words` when it does not verify.
#[allow(clippy::too_many_arguments)]
fn check_signature(
    chain: &Value,
    sig: &Value,
    data: &[u8],
    root: &Cert,
    terms: &SignerTerms,
    previous_serial: &str,
    at: i64,
    root_crl: Option<&Crl>,
    words: &str,
) -> Result<(), PolicyError> {
    let chain = match chain {
        Value::Array(c) if c.len() <= 1 && c.iter().all(Value::is_string) => c,
        _ => return Err(bad("chain must be [] or [one intermediate PEM]")),
    };
    let inter = chain
        .first()
        .and_then(Value::as_str)
        .map(|pem| Some(pem).filter(|p| p.is_ascii()).and_then(Cert::from_pem).ok_or("the chain is not a certificate"))
        .transpose()?;
    if let Some(c) = &inter {
        check_intermediate(c, root, terms, previous_serial, at, root_crl)?;
    }
    let spki = inter.as_ref().map_or(&root.spki, |c| &c.spki);
    match pj::b64_strict(&pj::py_str(sig)) {
        Some(raw) if ecdsa_sha256_verified(spki, data, &raw) => Ok(()),
        _ => Err(refused(words)),
    }
}

const LOWERING_BAD_SIG: &str = "the lowering's signature does not verify";
pub const CANCEL_LABEL: &str = "lucid-identity-lowering-cancel-v1";
const CANCEL_KEYS: &[&str] = &["typ", "org", "base_seq", "next_seq", "lowering_sha256"];
const CANCEL_WIRE_KEYS: &[&str] = &["typ", "org", "base_seq", "next_seq", "lowering_sha256", "sig", "chain"];
/// A signed lowering: the 64 KB policy and 16 KB more.
const LOWERING_MAX: usize = SIGNED_MAX + 16 * 1024;

/// True for a signed identity lowering `{lowering, sig, chain}` or its cancel.
pub fn is_lowering_wire(wire: &Value) -> bool {
    wire.as_object().is_some_and(|w| w.contains_key("lowering") || w.get("typ").and_then(Value::as_str) == Some(CANCEL_LABEL))
}

/// `lp("lucid-identity-lowering-cancel-v1", canonical_json(the cancel fields))`.
fn cancel_bytes(w: &Obj) -> Res<Vec<u8>> {
    let body: Obj = CANCEL_KEYS.iter().filter_map(|k| w.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
    Ok(lp(&[CANCEL_LABEL.as_bytes(), &canonical_json(&Value::Object(body))?]))
}

/// `lp("lucid-identity-lowering-v1", canonical_json(lowering))`.
pub fn lowering_bytes(lowering: &Obj) -> Vec<u8> {
    let mut out = String::new();
    let json = match enc_obj(lowering, &mut out, false) {
        Ok(()) => out.into_bytes(),
        Err(_) => Vec::new(),
    };
    lp(&[LOWERING_LABEL.as_bytes(), &json])
}

/// `check_lowering` (3.8), in the Python order: exact keys, `next_seq == base_seq + 1 == policy.seq`, `reason`,
/// 24 hours' notice, exactly two distinct `org_admins` signers sorted by principal with distinct certificates, then
/// the policy under every rule except 3.3. The signer checks the proofs (it holds the certificates).
fn check_lowering(l: &Obj, terms: &SignerTerms) -> Result<(), PolicyError> {
    keys(&Value::Object(l.clone()), LOWERING_KEYS, LOWERING_KEYS, "the lowering")?;
    if !(py_eq(l.get("v"), 1) && l.get("typ").and_then(Value::as_str) == Some(LOWERING_LABEL)) {
        return Err(bad("the lowering must be version 1 of lucid-identity-lowering-v1"));
    }
    let org = l["org"].as_str().filter(|o| slug_ok(o)).ok_or("org must be 1 to 32 of a-z, 0-9 and -")?;
    let base = int(&l["base_seq"], "base_seq", 1, MAX_INT)?;
    if !l["base_hash"].as_str().is_some_and(|h| hex_ok(h, 64, 64)) {
        return Err(bad("base_hash must be 64 lower-case hex digits"));
    }
    let next = int(&l["next_seq"], "next_seq", 1, MAX_INT)?;
    let policy = l["policy"].as_object();
    if next != base + 1 || policy.is_none_or(|p| !py_eq(p.get("seq"), next) || !p.get("seq").is_some_and(Value::is_number)) {
        return Err(bad("a lowering's next_seq and policy seq must be base_seq + 1"));
    }
    if policy.and_then(|p| p.get("org")).and_then(Value::as_str) != Some(org) {
        return Err(bad("the lowered policy is for another organization"));
    }
    let reason = l["reason"].as_str().unwrap_or_default();
    if reason.is_empty() || reason.chars().count() > REASON_MAX || !pj::printable(reason) {
        return Err(bad("reason must be 1 to 500 characters without control characters"));
    }
    let signed_at = int(&l["signed_at"], "signed_at", 1, MAX_INT)?;
    let effective_at = int(&l["effective_at"], "effective_at", 1, MAX_INT)?;
    if effective_at < signed_at + LOWERING_NOTICE {
        return Err(refused(LOWERING_REFUSED));
    }
    let signers = l["signers"].as_array().filter(|s| s.len() == 2).ok_or_else(|| refused(LOWERING_REFUSED))?;
    let admins = terms.org_admins.get(org).cloned().unwrap_or_default();
    for s in signers {
        let o = keys(s, LOWERING_SIGNER_KEYS, LOWERING_SIGNER_KEYS, "a lowering signer")?;
        if !o["principal"].as_str().is_some_and(|p| admins.iter().any(|a| a == p)) {
            return Err(refused(LOWERING_REFUSED));
        }
        if !o["cert_sha256"].as_str().is_some_and(|h| hex_ok(h, 64, 64)) {
            return Err(bad("cert_sha256 must be 64 lower-case hex digits"));
        }
        if !o["proof"].as_str().is_some_and(|p| !p.is_empty()) {
            return Err(bad("each signer needs a proof"));
        }
    }
    let (a, b) = (&signers[0], &signers[1]);
    let principal = |s: &Value| s["principal"].as_str().unwrap_or_default().as_bytes().to_vec();
    if principal(a) >= principal(b) || a["cert_sha256"] == b["cert_sha256"] {
        return Err(refused(LOWERING_REFUSED));
    }
    check_policy(&l["policy"], terms)
}

/// `verify_lowering`: exact wire keys and size, the root-signed signer policy, the signature by the root or the
/// signer's current (or previous) intermediate valid at `signed_at` (before the object's fields, so a stripped or
/// changed field fails as a signature), then `check_lowering`. Whether it applies is the store's.
pub fn verify_lowering(wire: &Value, root: &Cert, signer_policy: &Obj, root_crl: Option<&Crl>, previous_serial: &str, now: f64) -> Result<Lowering, PolicyError> {
    let w = keys(wire, LOWERING_WIRE_KEYS, LOWERING_WIRE_KEYS, "the signed lowering")?;
    if canonical_json(wire)?.len() > LOWERING_MAX {
        return Err(bad("the signed lowering is larger than 80 KB"));
    }
    let l = w["lowering"].as_object().ok_or("lowering must be an object")?;
    if !verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = signer_terms(signer_policy)?;
    let at = pj::as_int(l.get("signed_at")).unwrap_or(0);
    check_signature(&w["chain"], &w["sig"], &lowering_bytes(l), root, &terms, previous_serial, at, root_crl, LOWERING_BAD_SIG)?;
    check_lowering(l, &terms)?;
    if at as f64 > now + SKEW as f64 {
        return Err(refused("the lowering is dated in the future"));
    }
    let policy = l["policy"].as_object().cloned().unwrap_or_default();
    Ok(Lowering {
        wire: w.clone(),
        org: pj::text_of(l, "org"),
        base_seq: pj::as_int(l.get("base_seq")).unwrap_or(0),
        base_hash: pj::text_of(l, "base_hash"),
        next_seq: pj::as_int(l.get("next_seq")).unwrap_or(0),
        effective_at: pj::as_int(l.get("effective_at")).unwrap_or(0),
        label: pj::text_of(&policy, "label"),
        policy,
        hash: sha256_hex(&lowering_bytes(l)),
    })
}

/// `verify_cancel`: a signed cancel of a lowering (3.8); its signing certificate must be valid now.
pub fn verify_cancel(wire: &Value, root: &Cert, signer_policy: &Obj, root_crl: Option<&Crl>, previous_serial: &str, now: f64) -> Result<Cancel, PolicyError> {
    let w = keys(wire, CANCEL_WIRE_KEYS, CANCEL_WIRE_KEYS, "the cancel")?;
    if w["typ"].as_str() != Some(CANCEL_LABEL) {
        return Err(bad("the cancel must be a lucid-identity-lowering-cancel-v1"));
    }
    if !verify_signer_policy(root, signer_policy) {
        return Err(refused("the signer policy is not signed by the root"));
    }
    let terms = signer_terms(signer_policy)?;
    check_signature(&w["chain"], &w["sig"], &cancel_bytes(w)?, root, &terms, previous_serial, now as i64, root_crl, "the cancel's signature does not verify")?;
    let org = w["org"].as_str().filter(|o| slug_ok(o)).ok_or("org must be 1 to 32 of a-z, 0-9 and -")?;
    let base_seq = int(&w["base_seq"], "base_seq", 1, MAX_INT)?;
    if int(&w["next_seq"], "next_seq", 1, MAX_INT)? != base_seq + 1 {
        return Err(bad("a cancel's next_seq must be base_seq + 1"));
    }
    let digest = w["lowering_sha256"].as_str().filter(|h| hex_ok(h, 64, 64)).ok_or("lowering_sha256 must be 64 lower-case hex digits")?;
    Ok(Cancel { wire: w.clone(), org: org.to_string(), base_seq, next_seq: base_seq + 1, lowering_sha256: digest.to_string() })
}

/// 6.9 `policy_lowering_refused`.
pub const LOWERING_REFUSED: &str = "This lowering needs two different administrators and at least 24 hours' notice. Nothing was signed.";

impl Store {
    pub fn accept(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
    ) -> Result<Verified, PolicyError> {
        self.accept_at(wire, root, signer_policy, root_crl, previous_serial, pj::now())
    }

    pub fn accept_at(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
        now: f64,
    ) -> Result<Verified, PolicyError> {
        let v = verify(wire, root, signer_policy, root_crl, previous_serial, now)?;
        match self.newest.get(&v.org) {
            Some(cur) if v.hash == cur.hash => return Ok(cur.clone()),
            Some(cur) if v.seq <= cur.seq => {
                return Err(PolicyError::Refused(format!("that policy's seq is not higher than {}", cur.seq)));
            }
            Some(_) => {}
            None if self.newest.len() >= RELAY_MAX => {
                return Err(refused("this relay already holds 64 organization policies"));
            }
            None => {}
        }
        let others = self.newest.iter().filter(|(o, _)| **o != v.org).map(|(_, n)| &n.policy);
        if domain_claimed(&v.policy, others, now) {
            return Err(refused(DOMAIN_REFUSED));
        }
        // PE-1 2: a principal another org's current policy already lists in `people.emails`
        let others = self.newest.iter().filter(|(o, _)| **o != v.org).map(|(_, n)| &n.policy);
        if let Some(words) = people_claimed(&v.policy, others, now) {
            return Err(PolicyError::Refused(words));
        }
        self.newest.insert(v.org.clone(), v.clone());
        self.by_hash.insert(v.hash.clone(), v.wire.clone());
        self.book.supersede(&v.org, v.seq);
        Ok(v)
    }

    /// The `lucid-identity-lowering-v1` branch (3.8): the signer's signature over the lowering's bytes (checked before
    /// anything else), every rule of 3.8, and its base equal to the org's newest policy. Kept next to it; the same wire
    /// again is a no-op, a different one for that org is the two-versions conflict.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_lowering_at(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
        now: f64,
    ) -> Result<Lowering, PolicyError> {
        let vl = verify_lowering(wire, root, signer_policy, root_crl, previous_serial, now)?;
        let Some(cur) = self.newest.get(&vl.org) else { return Err(PolicyError::Refused(lowering_base(&vl.label))) };
        let (seq, digest) = (cur.seq, cur.hash.clone());
        self.book.add(vl.clone(), seq, &digest)?;
        Ok(vl)
    }

    /// The signed cancel branch: the lowering it names goes (and is refused if it comes back).
    pub fn cancel_lowering_at(
        &mut self,
        wire: &Value,
        root: &Cert,
        signer_policy: &Obj,
        root_crl: Option<&Crl>,
        previous_serial: &str,
        now: f64,
    ) -> Result<Cancel, PolicyError> {
        let vc = verify_cancel(wire, root, signer_policy, root_crl, previous_serial, now)?;
        self.book.cancel(&vc);
        Ok(vc)
    }

    /// Per org the newest lowering held (before or after its `effective_at`).
    pub fn pending(&self) -> impl Iterator<Item = (&String, &Lowering)> {
        self.book.held.iter().filter_map(|(o, h)| h.last().map(|l| (o, l)))
    }

    /// `pending_lowering` of `GET /v1/org/policy?org=` (None when none is held).
    pub fn pending_lowering(&self, org: &str) -> Option<&Obj> {
        self.book.newest(org).map(|l| &l.wire)
    }

    /// The policy the relay enforces for `org`: the newest ordinary one, or a held lowering's policy from its
    /// `effective_at` on (never during a conflict).
    pub fn in_force(&self, org: &str, now: f64) -> Option<&Obj> {
        let cur = self.newest.get(org)?;
        Some(self.book.effective(org, cur.seq, now).map_or(&cur.policy, |l| &l.policy))
    }

    /// `{lowerings, canceled}` for `ext["pc"]["lowerings"]` (`restore_lowerings` reads it).
    pub fn persisted_lowerings(&self) -> Value {
        let mut orgs: Vec<&String> = self.book.held.keys().collect();
        orgs.sort();
        let lowerings: Vec<Value> = orgs.into_iter().flat_map(|o| self.book.held[o].iter().map(|h| Value::Object(h.wire.clone()))).collect();
        let mut hashes: Vec<&String> = self.book.cancels.keys().collect();
        hashes.sort();
        let canceled: Vec<Value> = hashes.into_iter().map(|h| Value::Object(self.book.cancels[h].clone())).collect();
        Value::Object(Obj::from_iter([("lowerings".to_string(), Value::Array(lowerings)), ("canceled".to_string(), Value::Array(canceled))]))
    }

    /// Re-verify `persisted_lowerings()` output after the policies: cancels, then lowerings by `next_seq`. A bad
    /// wire is skipped (the reasons come back); a kept cancel that no longer verifies still cancels.
    pub fn restore_lowerings(&mut self, doc: &Value, root: &Cert, signer_policy: &Obj, root_crl: Option<&Crl>, previous_serial: &str, now: f64) -> Vec<String> {
        let mut skipped = Vec::new();
        let list = |k: &str| doc.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        for wire in list("canceled") {
            if let Err(e) = self.cancel_lowering_at(&wire, root, signer_policy, root_crl, previous_serial, now) {
                skipped.push(format!("canceled: {e}"));
                if let (Some(org), Some(h)) = (wire.get("org").and_then(Value::as_str), wire.get("lowering_sha256").and_then(Value::as_str)) {
                    self.book.canceled.entry(org.to_string()).or_default().insert(h.to_string());
                    if let Some(w) = wire.as_object() {
                        self.book.cancels.insert(h.to_string(), w.clone());
                    }
                }
            }
        }
        let mut lowerings: Vec<Value> = list("lowerings").into_iter().filter(Value::is_object).collect();
        lowerings.sort_by_key(|w| w.get("lowering").and_then(|l| pj::as_int(l.get("next_seq"))).unwrap_or(0));
        for wire in lowerings {
            if let Err(e) = self.accept_lowering_at(&wire, root, signer_policy, root_crl, previous_serial, now) {
                skipped.push(format!("lowerings: {e}"));
            }
        }
        skipped
    }

    /// `GET /v1/org/policy?org=`: the newest.
    pub fn get_org(&self, org: &str) -> Option<&Obj> {
        self.newest.get(org).map(|v| &v.wire)
    }

    /// `GET /v1/org/policy?sha256=`: any kept.
    pub fn get_sha256(&self, digest: &str) -> Option<&Obj> {
        self.by_hash.get(&digest.to_lowercase())
    }

    /// `org_policies` for `/v1/hello`: every org's newest, by org id.
    pub fn current(&self) -> Vec<Value> {
        let mut all: Vec<&Verified> = self.newest.values().collect();
        all.sort_by(|a, b| a.org.cmp(&b.org));
        all.into_iter().map(|v| Value::Object(v.wire.clone())).collect()
    }

    /// Drop older policies no log entry or wrap names any more (newest ones stay).
    pub fn prune(&mut self, named: &HashSet<String>) {
        let keep: HashSet<String> =
            named.iter().map(|h| h.to_lowercase()).chain(self.newest.values().map(|v| v.hash.clone())).collect();
        self.by_hash.retain(|h, _| keep.contains(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const VECTORS: &str = include_str!("../../lucid-relay/tests/org_policy_v1.json");
    // ID-1 shared vectors (copied byte for byte from the Meeting Hub's tests/vectors/)
    const IDENTITY_RULES: &str = include_str!("../../lucid-relay/tests/identity_rules_v2.json");
    const METHOD_MATCH: &str = include_str!("../../lucid-relay/tests/method_match_v1.json");
    const LOWERING: &str = include_str!("../../lucid-relay/tests/identity_lowering_v1.json");

    const ORG: &str = "acme";

    fn strs(v: &Value) -> Vec<String> {
        v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    }

    fn ir(v: &Value) -> Option<Vec<IrProvider>> {
        v.as_array().map(|a| a.iter().map(|p| (p["id"].as_str().unwrap().to_string(), p["iss"].as_str().unwrap().to_string(), strs(&p["phr_values"]))).collect())
    }

    fn registry_terms(registry: &Value) -> SignerTerms {
        let identity_providers = registry
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| IdentityProvider {
                org: ORG.into(),
                id: r["id"].as_str().unwrap().into(),
                kind: r["kind"].as_str().unwrap().into(),
                iss: r["iss"].as_str().unwrap().into(),
                sso_serial: "1a".into(),
                cloud: r["cloud"].as_str().unwrap_or_default().into(),
            })
            .collect();
        SignerTerms { version: 3, identity_providers, ..SignerTerms::default() }
    }

    #[test]
    fn the_identity_rules_vectors_give_the_expected_words() {
        let doc: Value = serde_json::from_str(IDENTITY_RULES).unwrap();
        assert_eq!(doc["baseline"].as_i64(), Some(PASSWORD_BASELINE));
        let cases = doc["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let ctx = &case["context"];
            let terms = registry_terms(&ctx["registry"]);
            let gates = strs(&ctx["gates"]);
            let gates: Vec<&str> = gates.iter().map(String::as_str).collect();
            let stored = ir(&ctx["effective"]);
            let verdict = match check_identity(&case["identity"], &terms, ORG, ctx["label"].as_str().unwrap(), ctx["issued"].as_i64().unwrap(), Some(gates.as_slice()), stored.as_deref()) {
                Ok(()) => "ok".to_string(),
                Err(e) => e.to_string(),
            };
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn the_stronger_or_equal_vectors_name_the_first_lowering() {
        let doc: Value = serde_json::from_str(IDENTITY_RULES).unwrap();
        let cases = doc["stronger"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let ctx = &case["context"];
            let stored = ir(&ctx["effective"]).unwrap_or_default();
            let r = identity_stronger_or_equal(case["old"].as_object(), case["new"].as_object(), &stored, &strs(&ctx["used_devices"]), &strs(&ctx["used_ids"]));
            assert_eq!(r.is_ok(), case["expect"].as_bool().unwrap(), "{}", case["name"]);
            assert_eq!(r.err().unwrap_or(""), case["reason"].as_str().unwrap_or(""), "{}", case["name"]);
        }
    }

    // IC-1 shared vectors (copied byte for byte from the Meeting Hub's tests/vectors/)
    const CUTOVER: &str = include_str!("../../lucid-relay/tests/identity_cutover_v1.json");
    const DIRECTORY: &str = include_str!("../../lucid-relay/tests/merge_directory_v1.json");
    const MERGE_HOLD: &str = include_str!("../../lucid-relay/tests/merge_hold_v1.json");

    fn rust_case(case: &Value) -> bool {
        case.get("rust").and_then(Value::as_bool) != Some(false)
    }

    #[test]
    fn the_cutover_vectors_give_the_expected_words() {
        let doc: Value = serde_json::from_str(CUTOVER).unwrap();
        let mut ran = 0;
        for case in doc["cases"].as_array().unwrap().iter().filter(|c| rust_case(c)) {
            let p = case["policy"].as_object().unwrap();
            let terms = registry_terms(&case["context"]["registry"]);
            let domains: Vec<&str> = p["domains"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let verdict = match check_cutover(&p["identity_cutover"], p, &terms, &domains, p["issued"].as_i64().unwrap()) {
                Ok(()) => "ok".to_string(),
                Err(e) => e.to_string(),
            };
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
            ran += 1;
        }
        for case in doc["stronger"].as_array().unwrap().iter().filter(|c| rust_case(c)) {
            let r = cutover_stronger_or_equal(case["old"].as_object(), case["new"].as_object(), case["now"].as_f64().unwrap().floor() as i64, case["issued"].as_i64().unwrap(), case["label"].as_str().unwrap_or(""));
            assert_eq!(r.err().unwrap_or_else(|| "ok".into()), case["expect"].as_str().unwrap(), "{}", case["name"]);
            ran += 1;
        }
        assert!(ran > 0);
    }

    #[test]
    fn the_directory_and_result_vectors_hold() {
        let doc: Value = serde_json::from_str(DIRECTORY).unwrap();
        for case in doc["pages"].as_array().unwrap() {
            if let Some(h) = case["bytes_hex"].as_str() {
                assert_eq!(crate::codec::hex(&merge_directory_bytes(&case["page"]).unwrap()), h, "{}", case["name"]);
            }
            let verdict = check_directory_page(&case["page"]).err().unwrap_or_else(|| "ok".into());
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
        for case in doc["results"].as_array().unwrap() {
            assert_eq!(crate::codec::hex(&merge_result_bytes(&case["result"]).unwrap()), case["bytes_hex"].as_str().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn the_hold_bytes_vectors_hold() {
        let doc: Value = serde_json::from_str(MERGE_HOLD).unwrap();
        let cases = doc["bytes"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let f = &case["fields"];
            let s = |k: &str| f[k].as_str().unwrap();
            let got = merge_hold_bytes(s("id"), s("org"), s("provider"), s("stop_principal"), s("subject"), s("idp_email"), f["until"].as_u64().unwrap(), f["held_seq"].as_u64().unwrap());
            assert_eq!(crate::codec::hex(&got), case["bytes_hex"].as_str().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn a_cutover_day_reads_in_words() {
        assert_eq!(day_words(0), "January 1, 1970");
        assert_eq!(day_words(1_767_225_600), "January 1, 2026");
        assert_eq!(day_words(1_764_633_600 - 1), "December 1, 2025");
    }

    #[test]
    fn an_ended_cutover_takes_only_a_console_key_change() {
        let old = json!({"v": 1, "providers": ["authentik"], "start": 1000, "end": 1000 + 7 * 86400,
            "password_console": {"principal": "c@acme.com", "device": "urn:lucid-meet:device:a", "spki_sha256": "00"}});
        let o = old.as_object().unwrap();
        let after = 1000 + 8 * 86400;
        let mut rotated = old.clone();
        rotated["password_console"]["spki_sha256"] = json!("11");
        assert_eq!(cutover_stronger_or_equal(Some(o), Some(o), after, after, "Acme"), Ok(()));
        assert_eq!(cutover_stronger_or_equal(Some(o), rotated.as_object(), after, after, "Acme"), Ok(()));
        let ended = cutover_ended_words("Acme", 1000 + 7 * 86400);
        assert_eq!(cutover_stronger_or_equal(Some(o), None, after, after, "Acme"), Err(ended.clone()));
        let mut longer = old.clone();
        longer["end"] = json!(1000 + 30 * 86400);
        assert_eq!(cutover_stronger_or_equal(Some(o), longer.as_object(), after, after, "Acme"), Err(ended));
        // open: a cancel and an end inside the bounds are fine, a moved start is not
        assert_eq!(cutover_stronger_or_equal(Some(o), None, 2000, 2000, "Acme"), Ok(()));
        assert_eq!(cutover_stronger_or_equal(Some(o), longer.as_object(), 2000, 2000, "Acme"), Ok(()));
        let mut far = old.clone();
        far["end"] = json!(1000 + 91 * 86400);
        assert_eq!(cutover_stronger_or_equal(Some(o), far.as_object(), 2000, 2000, "Acme"), Err(CUTOVER_END_MOVED.into()));
        let mut moved = old.clone();
        moved["start"] = json!(1001);
        assert_eq!(cutover_stronger_or_equal(Some(o), moved.as_object(), 2000, 2000, "Acme"), Err(CUTOVER_START.into()));
        // none before: the new cutover starts at this policy's issued
        assert_eq!(cutover_stronger_or_equal(None, Some(o), 1000, 1000, "Acme"), Ok(()));
        assert_eq!(cutover_stronger_or_equal(None, Some(o), 1500, 1500, "Acme"), Err(CUTOVER_START.into()));
    }

    #[test]
    fn the_method_match_vectors_hold() {
        let doc: Value = serde_json::from_str(METHOD_MATCH).unwrap();
        for case in doc["cases"].as_array().unwrap() {
            let got = method_matches(case["requirement"].as_str().unwrap(), &strs(&case["evidence"]));
            assert_eq!(got, case["expect"].as_bool().unwrap(), "{}", case["name"]);
        }
        for case in doc["evidence"].as_array().unwrap() {
            assert_eq!(evidence_ok(&case["methods"]), case["expect"].as_bool().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn the_lowering_vectors_keep_apply_and_cancel() {
        let doc: Value = serde_json::from_str(LOWERING).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        // the root signs every wire here: no CRL is needed
        let crl: Option<&Crl> = None;
        let sp = doc["signer_policy"].as_object().unwrap();
        let org = doc["base"]["policy"]["org"].as_str().unwrap();
        for case in doc["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap_or_default();
            let steps = case["steps"].as_array().unwrap();
            let first = steps.first().and_then(|s| s["now"].as_f64()).unwrap();
            let mut store = Store::default();
            store.accept_at(&doc["base"], &root, sp, crl, "", first).unwrap();
            for step in steps {
                let now = step["now"].as_f64().unwrap();
                if step["restart"].as_bool() == Some(true) {
                    // a restart: the policies, then the kept cancels and lowerings, verified again
                    let policies: Vec<Value> = store.newest.values().map(|v| Value::Object(v.wire.clone())).collect();
                    let kept = store.persisted_lowerings();
                    store = Store::default();
                    for w in &policies {
                        store.accept_at(w, &root, sp, crl, "", now).unwrap();
                    }
                    assert!(store.restore_lowerings(&kept, &root, sp, crl, "", now).is_empty(), "{name}");
                    continue;
                }
                let wire = &step["wire"];
                let r = if wire.get("lowering").is_some() {
                    store.accept_lowering_at(wire, &root, sp, crl, "", now).map(|_| ())
                } else if wire.get("typ").and_then(Value::as_str) == Some(CANCEL_LABEL) {
                    store.cancel_lowering_at(wire, &root, sp, crl, "", now).map(|_| ())
                } else {
                    store.accept_at(wire, &root, sp, crl, "", now).map(|_| ())
                };
                let verdict = r.err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into());
                assert_eq!(verdict, step["expect"].as_str().unwrap(), "{name}");
            }
            for f in case["in_force"].as_array().into_iter().flatten() {
                let seq = store.in_force(org, f["now"].as_f64().unwrap()).and_then(|p| pj::as_int(p.get("seq")));
                assert_eq!(seq, f["seq"].as_i64(), "{name}");
            }
        }
    }

    fn okta_terms() -> SignerTerms {
        registry_terms(&json!([{"id": "okta", "kind": "okta", "iss": "https://acme.okta.com"}, {"id": "lg", "kind": "logingov", "iss": "https://secure.login.gov/"}]))
    }

    fn check(identity: Value, gates: &[&str]) -> String {
        check_identity(&identity, &okta_terms(), ORG, "Acme", 1_763_164_800, Some(gates), None).err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into())
    }

    #[test]
    fn identity_rules_refuse_with_paths_and_the_3_7_words() {
        let okta = |phr: Value| json!({"v": 2, "signin_max_days": 30, "providers": [{"id": "okta", "iss": "https://acme.okta.com", "phr_values": phr}]});
        assert_eq!(check(json!({"v": 2, "signin_max_days": 30}), &[]), "ok");
        assert_eq!(check(json!({"v": 2, "zz": 1}), &[]), "unknown identity rule: zz");
        assert_eq!(check(json!({"v": 2, "signin_max_days": 30, "passwordless_unlock": {"foo": 1}}), &[]), "unknown identity rule: passwordless_unlock.foo");
        assert_eq!(check(json!({"v": 1}), &[]), "the identity rules are not valid: v");
        assert_eq!(check(json!({"v": 2, "session_max_minutes": 4}), &[]), "the identity rules are not valid: session_max_minutes");
        assert_eq!(check(json!({"v": 2, "min_password_length": 7}), &[]), "the password minimum cannot be below Lucid's minimum of 8");
        assert_eq!(check(json!({"v": 2}), &[]), "the identity rules are not valid: signin_max_days");
        // revision 5: at most 4 phr_values
        assert_eq!(check(okta(json!(["acr:a", "acr:b", "acr:c", "acr:d"])), &["G-OKTA-PHR"]), "ok");
        assert_eq!(check(okta(json!(["acr:a", "acr:b", "acr:c", "acr:d", "acr:e"])), &["G-OKTA-PHR"]), "the identity rules are not valid: providers[0].phr_values");
        assert_eq!(check(okta(json!(["acr:b", "acr:a"])), &["G-OKTA-PHR"]), "the identity rules are not valid: providers[0].phr_values");
        assert_eq!(check(okta(json!(["acr:phr"])), &[]), "Okta cannot prove a phishing-resistant sign-in yet; nothing was signed");
        assert_eq!(check(okta(json!(["amr:hwk"])), &["G-OKTA-PHR"]), "Okta cannot prove a phishing-resistant sign-in yet; nothing was signed");
        let other = json!({"v": 2, "providers": [{"id": "okta", "iss": "https://other.okta.com"}]});
        assert_eq!(check(other, &[]), "that identity provider is not registered for Acme by the root; nothing was signed");
        let kinds = json!({"v": 2, "signin_max_days": 30, "passwordless_unlock": {"required": true, "enforce_at": 1_763_164_800, "kinds": ["fido2"]}});
        assert_eq!(check(kinds, &[]), "Acme cannot require a particular kind of authenticator yet; nothing was signed");
        let long = json!({"v": 2, "signin_max_days": 30, "passwordless_unlock": {"exceptions": [{"id": "9f2c4e1a7b3d5f60", "device": "urn:lucid-meet:device:4b1e4b1e4b1e4b1e", "until": 1_763_164_800 + 14 * 86400 + 1}]}});
        assert_eq!(check(long, &[]), EXCEPTION_REFUSED);
    }

    #[test]
    fn methods_match_by_prefix_and_raw_values_never_carry_a_colon() {
        let ev = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(method_matches("phr", &ev(&["acr:phr"])));
        assert!(method_matches("c1", &ev(&["acrs:c1"])));
        assert!(method_matches("amr:hwk", &ev(&["hwk"])));
        assert!(!method_matches("acr:hwk", &ev(&["hwk"])));
        assert!(!method_matches("a,b", &ev(&["a", "b"])));
        assert!(!method_matches("x", &ev(&["saml:x"])));
        assert!(evidence_ok(&json!(["acr:phr", "hwk"])));
        assert!(!evidence_ok(&json!(["hwk", "acr:phr"])));
        assert!(!evidence_ok(&json!(["urn:x"])));
    }

    #[test]
    fn stronger_or_equal_names_the_first_lowering() {
        let old = json!({"v": 2, "min_password_length": 15, "session_max_minutes": 720});
        let o = old.as_object();
        assert_eq!(identity_stronger_or_equal(o, o, &[], &[], &[]), Ok(()));
        assert_eq!(identity_stronger_or_equal(o, None, &[], &[], &[]), Err("min_password_length"));
        let longer = json!({"v": 2, "min_password_length": 15, "session_max_minutes": 721});
        assert_eq!(identity_stronger_or_equal(o, longer.as_object(), &[], &[], &[]), Err("session_max_minutes"));
        let stored = vec![("okta".to_string(), "https://acme.okta.com".to_string(), vec!["acr:phr".to_string()])];
        let added = json!({"v": 2, "min_password_length": 15, "session_max_minutes": 720, "providers": [{"id": "okta", "iss": "https://acme.okta.com", "phr_values": ["acr:phr"]}, {"id": "z", "iss": "https://z"}]});
        assert_eq!(identity_stronger_or_equal(o, added.as_object(), &stored, &[], &[]), Err("providers"));
    }

    struct Doc {
        doc: Value,
        root: Cert,
        crl: Crl,
        now: f64,
    }

    fn doc() -> Doc {
        let doc: Value = serde_json::from_str(VECTORS).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        let crl = Crl::from_pem(doc["root_crl_pem"].as_str().unwrap().as_bytes()).unwrap();
        let now = doc["now"].as_f64().unwrap();
        Doc { doc, root, crl, now }
    }

    #[test]
    fn the_org_policy_vectors_give_the_expected_verdicts() {
        let d = doc();
        let cases = d.doc["cases"].as_array().unwrap();
        let names: HashSet<&str> = cases.iter().filter_map(|c| c["name"].as_str()).collect();
        for n in ["root_signed", "intermediate_signed", "person_certificate_signed", "expired_intermediate", "domain_outside_org_domains", "watch_allow", "watch_refuse", "watch_on", "watch_true", "watch_object"] {
            assert!(names.contains(n), "{n}");
        }
        for case in cases {
            let sp = case["signer_policy"].as_object().unwrap();
            assert!(verify_signer_policy(&d.root, sp), "{}", case["name"]);
            let (verdict, digest) = match verify(&case["signed"], &d.root, sp, Some(&d.crl), "", d.now) {
                Ok(v) => ("ok".to_string(), v.hash),
                Err(e) => (e.to_string(), String::new()),
            };
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
            if !digest.is_empty() {
                assert_eq!(digest, case["policy_hash"].as_str().unwrap());
                assert_eq!(policy_hash(case["signed"]["policy"].as_object().unwrap()), digest);
            }
        }
    }

    #[test]
    fn the_root_and_the_intermediate_sign_and_the_crl_is_needed() {
        let d = doc();
        let cases = d.doc["cases"].as_array().unwrap();
        let root = &cases[0];
        let v = verify(&root["signed"], &d.root, root["signer_policy"].as_object().unwrap(), None, "", d.now).unwrap();
        assert_eq!((v.signer.as_str(), v.org.as_str(), v.label.as_str(), v.seq), ("root", "acme", "Acme", 7));
        let inter = &cases[1];
        let sp = inter["signer_policy"].as_object().unwrap();
        let v = verify(&inter["signed"], &d.root, sp, Some(&d.crl), "", d.now).unwrap();
        assert_eq!(v.signer, "2001");
        let e = verify(&inter["signed"], &d.root, sp, None, "", d.now).unwrap_err();
        assert_eq!(e, PolicyError::Refused("the root's revocation list is needed to check the signing certificate".into()));
        // Signed before it was issued: dated in the future.
        let e = verify(&root["signed"], &d.root, root["signer_policy"].as_object().unwrap(), None, "", 1_700_000_000.0).unwrap_err();
        assert_eq!(e, PolicyError::Refused("the policy is dated in the future".into()));
    }

    #[test]
    fn the_store_keeps_the_newest_and_old_ones_by_hash() {
        let d = doc();
        let case = &d.doc["cases"][0];
        let sp = case["signer_policy"].as_object().unwrap();
        let mut store = Store::default();
        let v = store.accept_at(&case["signed"], &d.root, sp, Some(&d.crl), "", d.now).unwrap();
        let again = store.accept_at(&case["signed"], &d.root, sp, Some(&d.crl), "", d.now).unwrap();
        assert_eq!(again.hash, v.hash);
        assert_eq!(store.current().len(), 1);
        assert!(store.get_org("acme").is_some());
        assert!(store.get_sha256(&v.hash.to_uppercase()).is_some());
        store.prune(&HashSet::new());
        assert_eq!(store.by_hash.len(), 1);
        let p = v.policy;
        assert!(covers(&p, "ann@acme.com") && !covers(&p, "ann@apps.acme.com") && !covers(&p, "nobody"));
        assert!(names_service(&p, "archive", "archive@apps.acme.com", "e5e5e5e5e5e5e5e5"));
        assert!(!expired(&p, d.now) && expired(&p, 1_796_592_000.0));
    }

    #[test]
    fn canonical_json_sorts_escapes_and_refuses() {
        let v = json!({"b": 1, "a": [true, "\u{1}\n\"\\\u{7f}é"], "": -5});
        assert_eq!(String::from_utf8(canonical_json(&v).unwrap()).unwrap(), "{\"\":-5,\"a\":[true,\"\\u0001\\n\\\"\\\\\u{7f}é\"],\"b\":1}");
        assert_eq!(canonical_json(&json!({"a": null})).unwrap_err(), ONLY_JSON);
        assert_eq!(canonical_json(&json!(1.5)).unwrap_err(), ONLY_JSON);
        assert_eq!(canonical_json(&json!(9_007_199_254_740_992_i64)).unwrap_err(), "an integer is out of range");
        assert_eq!(canonical_json(&json!(u64::MAX)).unwrap_err(), "an integer is out of range");
        assert_eq!(lp(&[b"ab", b""]), vec![0, 0, 0, 2, b'a', b'b', 0, 0, 0, 0]);
    }

    #[test]
    fn field_rules_give_the_python_words() {
        let d = doc();
        let case = &d.doc["cases"][0];
        let terms = signer_terms(case["signer_policy"].as_object().unwrap()).unwrap();
        assert_eq!(terms.org_of("beta.com"), "beta");
        let base = case["signed"]["policy"].as_object().unwrap().clone();
        let check = |extra: Value| {
            let mut p = base.clone();
            for (k, v) in extra.as_object().unwrap() {
                p.insert(k.clone(), v.clone());
            }
            check_policy(&Value::Object(p), &terms).err().map(|e| e.to_string()).unwrap_or_default()
        };
        assert_eq!(check(json!({})), "");
        assert_eq!(check(json!({"zz": 1, "aa": 2})), "the policy has unknown fields: aa, zz");
        assert_eq!(check(json!({"seq": 0})), "seq must be a whole number from 1 to 9007199254740991");
        assert_eq!(check(json!({"admins": ["Bob@acme.com"]})), "'Bob@acme.com' is not a lower-case email");
        assert_eq!(check(json!({"admins": ["bob@beta.com"]})), "admins: bob@beta.com is not covered by this policy's domains");
        assert_eq!(check(json!({"admins": ["a@acme.com", "a@acme.com"]})), "admins lists an entry twice");
        assert_eq!(check(json!({"domains": ["beta.com"]})), DOMAIN_REFUSED);
        assert_eq!(check(json!({"label": ""})), "label must be printable text of at most 64 characters");
        assert_eq!(check(json!({"expires": 1794000000})), "expires must be after issued, at most 90 days later");
        assert_eq!(check(json!({"retention": {"canvas": -1}})), "retention.canvas must be a whole number from 0 to 3650");
        // NT-1 section 3.9: notify is {"previews": "off"} and nothing else
        assert_eq!(check(json!({"notify": {"previews": "off"}})), "");
        for refused in [json!({"previews": "on"}), json!({}), json!({"previews": "off", "x": 1}), json!("off"), json!({"previews": true})] {
            assert_eq!(check(json!({ "notify": refused })), "notify must be {\"previews\": \"off\"}");
        }
        let mut off = base.clone();
        assert!(!previews_off(&off));
        off.insert("notify".into(), json!({"previews": "off"}));
        assert!(previews_off(&off));
        // signing one waits for the NT-1 Hub and iPhone releases in the relay's minimums
        let mins = |v: Value| v.as_object().unwrap().clone();
        let with_notify = Value::Object(off.clone());
        assert_eq!(client_gate(Some(&with_notify), &mins(json!({"hub": "0.97.0", "ios": "0.97.1"}))), Ok(()));
        for early in [json!({}), json!({"hub": "0.97.0"}), json!({"hub": "0.96.9", "ios": "0.97.0"}), json!({"hub": "0.97", "ios": "0.9.70"})] {
            assert_eq!(client_gate(Some(&with_notify), &mins(early)).unwrap_err(), NOTIFY_TOO_SOON);
        }
        assert_eq!(client_gate(Some(&Value::Object(base.clone())), &Obj::new()), Ok(()));
        assert_eq!(client_gate(None, &Obj::new()), Ok(()));

        // BG-1 section 2.1: video
        let img = "ab".repeat(32);
        for ok in [json!({"background": "none"}), json!({"background": "blur", "change": "refuse"}), json!({"background": "team", "team_image": img, "change": "allow"}), json!({"background": "blur", "team_image": img})] {
            assert_eq!(check(json!({ "video": ok })), "");
        }
        assert_eq!(check(json!({"video": {"background": "none", "zz": 1}})), "video has unknown fields: zz");
        assert_eq!(check(json!({"video": {"background": "photo"}})), "video.background must be none, blur or team");
        assert_eq!(check(json!({"video": {"background": 1}})), "video.background must be none, blur or team");
        assert_eq!(check(json!({"video": {"background": "blur", "team_image": "AB".repeat(32)}})), "video.team_image must be 64 lower-case hex digits");
        assert_eq!(check(json!({"video": {"background": "blur", "team_image": "ab"}})), "video.team_image must be 64 lower-case hex digits");
        assert_eq!(check(json!({"video": {"background": "team"}})), "a team background needs video.team_image");
        assert_eq!(check(json!({"video": {"background": "none", "change": "deny"}})), "video.change must be allow or refuse");
        let mut v = base.clone();
        assert_eq!(video(Some(&v)), None);
        assert_eq!(video_default(Some(&v)), "");
        assert_eq!(video_default(None), "");
        v.insert("video".into(), json!({"background": "team", "team_image": img}));
        assert_eq!(video(Some(&v)), Some(("team".into(), img.clone(), "allow".into())));
        assert_eq!(video_default(Some(&v)), format!("team:{img}"));
        v.insert("video".into(), json!({"background": "blur", "change": "refuse"}));
        assert_eq!(video_default(Some(&v)), "blur");
        // BG-1 section 2.2: signing one waits for 0.98.0, and notify still waits for 0.97.0
        let with_video = Value::Object(v.clone());
        assert_eq!(client_gate(Some(&with_video), &mins(json!({"hub": "0.98.0", "ios": "0.98.1"}))), Ok(()));
        for early in [json!({}), json!({"hub": "0.98.0"}), json!({"hub": "0.97.9", "ios": "0.98.0"})] {
            assert_eq!(client_gate(Some(&with_video), &mins(early)).unwrap_err(), VIDEO_TOO_SOON);
        }
        v.insert("notify".into(), json!({"previews": "off"}));
        assert_eq!(client_gate(Some(&Value::Object(v)), &mins(json!({"hub": "0.96.0", "ios": "0.96.0"}))).unwrap_err(), NOTIFY_TOO_SOON);
        // AW-1 sections 2.1 and 2.2: watch
        for ok in ["allow", "refuse"] {
            assert_eq!(check(json!({ "watch": ok })), "");
        }
        for wrong in [json!("on"), json!("Allow"), json!(""), json!(true), json!(1), json!({"allow": true}), json!(["allow"])] {
            assert_eq!(check(json!({ "watch": wrong })), WATCH_SHAPE);
        }
        let mut w = base.clone();
        assert_eq!(watch(Some(&w)), "refuse");
        assert_eq!(watch(None), "refuse");
        for value in ["allow", "refuse"] {
            w.insert("watch".into(), json!(value));
            assert_eq!(watch(Some(&w)), value);
            let gated = Value::Object(w.clone());
            for good in [json!({"hub": "0.98.1", "ios": "0.98.1"}), json!({"hub": "0.99.0", "ios": "1.0.0"})] {
                assert_eq!(client_gate(Some(&gated), &mins(good)), Ok(()));
            }
            for early in [json!({}), json!({"hub": "0.98.1"}), json!({"ios": "0.98.1"}), json!({"hub": "0.98.0", "ios": "0.98.1"}), json!({"hub": "0.98.1", "ios": "0.98.0"})] {
                assert_eq!(client_gate(Some(&gated), &mins(early)).unwrap_err(), WATCH_TOO_SOON);
            }
        }
        // MV-2d section 4: backup
        for ok in ["person", "off"] {
            assert_eq!(check(json!({ "backup": ok })), "");
        }
        for wrong in [json!("on"), json!("Person"), json!(""), json!(true), json!(1), json!({"person": true}), json!(["off"])] {
            assert_eq!(check(json!({ "backup": wrong })), BACKUP_SHAPE);
        }
        let mut b = base.clone();
        assert_eq!(backup(None, false), "person", "Standard: no policy");
        assert_eq!(backup(Some(&b), false), "person", "a policy without backup");
        assert_eq!(backup(None, true), "off", "High");
        for value in ["person", "off"] {
            b.insert("backup".into(), json!(value));
            assert_eq!(backup(Some(&b), false), value);
            assert_eq!(backup(Some(&b), true), "off");
            let gated = Value::Object(b.clone());
            assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8", "android": "1.0.0"}))), Ok(()));
            for early in [json!({}), json!({"hub": "0.99.8", "ios": "0.99.8"}), json!({"hub": "0.99.7.5", "ios": "0.99.8", "android": "0.99.8"})] {
                assert_eq!(client_gate(Some(&gated), &mins(early)).unwrap_err(), BACKUP_NEEDS);
            }
        }
        // a High (government) deployment refuses a policy that lets people turn a backup on
        let mut high = terms.clone();
        high.government = true;
        let with_backup = |value: &str| {
            let mut p = base.clone();
            p.insert("backup".into(), json!(value));
            check_policy(&Value::Object(p), &high)
        };
        assert_eq!(with_backup("person").unwrap_err(), PolicyError::Refused(BACKUP_HIGH.into()));
        assert_eq!(with_backup("off"), Ok(()));
        // MV-2 contract 10: backup_passkey, any profile, gated like backup
        for ok in ["any", "own", "off"] {
            assert_eq!(check(json!({ "backup_passkey": ok })), "");
            let mut p = base.clone();
            p.insert("backup_passkey".into(), json!(ok));
            assert_eq!(check_policy(&Value::Object(p.clone()), &high), Ok(()));
            let gated = Value::Object(p);
            assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"}))), Ok(()));
            assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8"}))).unwrap_err(), BACKUP_NEEDS);
        }
        for wrong in [json!("lucid"), json!("Any"), json!(""), json!(true), json!(1), json!(["off"]), json!({"any": true})] {
            assert_eq!(check(json!({ "backup_passkey": wrong })), BACKUP_PASSKEY_SHAPE);
        }
        // IN-1 3: intune, any profile, gated at 0.99.8 on every app
        let tenant = "b8207759-64ce-40b1-9467-fa5eefa823b2";
        let app = "2d5e090e-3e33-4cc6-9da5-1f964b4898ae";
        let with = |t: &str, a: &str, c: &str| json!({"tenant": t, "client_id": a, "cloud": c});
        for cloud in ["public", "usgov"] {
            assert_eq!(check(json!({ "intune": with(tenant, app, cloud) })), "");
        }
        let mut p = base.clone();
        p.insert("intune".into(), with(tenant, app, "usgov"));
        assert_eq!(check_policy(&Value::Object(p.clone()), &high), Ok(()));
        let gated = Value::Object(p);
        assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"}))), Ok(()));
        assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8"}))).unwrap_err(), INTUNE_NEEDS);
        for wrong in [
            with(&tenant.to_uppercase(), app, "public"),
            with(&format!("{{{tenant}}}"), app, "public"),
            with(&tenant[..35], app, "public"),
            with(&tenant.replace('-', ""), app, "public"),
            with(&format!("{tenant}\n"), app, "public"),
            with("g8207759-64ce-40b1-9467-fa5eefa823b2", app, "public"),
            with(tenant, "lucid", "public"),
            with(tenant, &app.to_uppercase(), "public"),
            with(tenant, app, "gcc"),
            with(tenant, app, "USGov"),
            json!({"tenant": tenant, "client_id": app}),
            json!({"tenant": tenant, "client_id": app, "cloud": "public", "extra": 1}),
            json!({}),
            json!({"tenant": 1, "client_id": app, "cloud": "public"}),
            json!(tenant),
            json!([tenant]),
        ] {
            assert_eq!(check(json!({ "intune": wrong })), INTUNE_SHAPE);
        }
        // PE-1 2: people, rules 1 to 8 in order, gated at 0.99.8 on every app
        let ok = json!({"emails": {"enrique.mertins@gmail.com": "enrique@acme.com", "nick@acme.com": "nicholas@acme.com"}});
        assert_eq!(check(json!({ "people": ok })), "");
        assert_eq!(check(json!({"people": {"emails": {"ann@icloud.com": "ann@acme.com"}, "hide_principal": true}})), "");
        assert_eq!(check(json!({"people": {"emails": {"ann@icloud.com": "ann@acme.com"}, "hide_principal": false}})), "");
        let mut p = base.clone();
        p.insert("people".into(), ok.clone());
        assert_eq!(check_policy(&Value::Object(p.clone()), &high), Ok(()));
        let gated = Value::Object(p);
        assert_eq!(client_gate(Some(&gated), &mins(json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"}))), Ok(()));
        for early in [json!({}), json!({"hub": "0.99.8", "ios": "0.99.8"}), json!({"hub": "0.99.8", "ios": "0.99.7.5", "android": "0.99.8"})] {
            assert_eq!(client_gate(Some(&gated), &mins(early)).unwrap_err(), PEOPLE_NEEDS);
        }
        let one = |principal: &str, email: Value| json!({"emails": { principal: email }});
        let many: Obj = (0..=PEOPLE_MAX).map(|i| (format!("p{i}@gmail.com"), json!(format!("p{i}@acme.com")))).collect();
        for (people, words) in [
            (json!("x"), PEOPLE_SHAPE),
            (json!({}), PEOPLE_SHAPE),
            (json!({"emails": []}), PEOPLE_SHAPE),
            (json!({"emails": {"a@gmail.com": "a@acme.com"}, "extra": 1}), PEOPLE_SHAPE),
            (json!({"emails": {"a@gmail.com": "a@acme.com"}, "hide_principal": "yes"}), PEOPLE_HIDE),
            (json!({"emails": {}, "hide_principal": 1}), PEOPLE_HIDE),
            (json!({"emails": {}}), PEOPLE_COUNT),
            (json!({ "emails": many }), PEOPLE_COUNT),
            (one("Ann@gmail.com", json!("ann@acme.com")), PEOPLE_PRINCIPAL),
            (one("ann", json!("ann@acme.com")), PEOPLE_PRINCIPAL),
            (one("bot@apps.acme.com", json!("bot@acme.com")), PEOPLE_PRINCIPAL),
            (one("guest-0123456789abcdef@guest.invalid", json!("g@acme.com")), PEOPLE_PRINCIPAL),
            // a trailing newline (which re_core lets through, as Python's `$` does) is refused on every platform
            (one("ann@gmail.com\n", json!("ann@acme.com")), PEOPLE_PRINCIPAL),
            (one("ann\n@gmail.com", json!("ann@acme.com")), PEOPLE_PRINCIPAL),
            (one("ann@gmail.com", json!("ann@acme.com\n")), PEOPLE_EMAIL),
            (one("ann@gmail.com", json!("ann@beta.com")), PEOPLE_EMAIL),
            (one("ann@gmail.com", json!("Ann@acme.com")), PEOPLE_EMAIL),
            (one("ann@gmail.com", json!("ann@apps.acme.com")), PEOPLE_EMAIL),
            (one("ann@gmail.com", json!(format!("{}@acme.com", "a".repeat(250)))), PEOPLE_EMAIL),
            (one("ann@gmail.com", json!(1)), PEOPLE_EMAIL),
            (one("ann@acme.com", json!("ann@acme.com")), PEOPLE_SAME),
            (json!({"emails": {"a@gmail.com": "x@acme.com", "b@gmail.com": "x@acme.com"}}), PEOPLE_DUPLICATE),
        ] {
            assert_eq!(check(json!({ "people": people })), words, "{people}");
        }
        // rule 5 is a refusal naming the org that holds the principal's domain; the first failing key in sorted order
        let foreign = |people: Value| {
            let mut p = base.clone();
            p.insert("people".into(), people);
            check_policy(&Value::Object(p), &terms).unwrap_err()
        };
        assert_eq!(foreign(one("bob@beta.com", json!("bob@acme.com"))), PolicyError::Refused("bob@beta.com belongs to beta".into()));
        assert_eq!(
            foreign(json!({"emails": {"zed@beta.com": "z@acme.com", "amy@beta.com": "Bad"}})),
            PolicyError::Refused("amy@beta.com belongs to beta".into())
        );
        // PEOPLE_CLAIMED: another org's current policy already lists the principal; an expired one or the same org's does not count
        let now = 1_796_000_000.0;
        let mine = json!({"org": "acme", "people": {"emails": {"zed@gmail.com": "z@acme.com", "ann@gmail.com": "a@acme.com"}}});
        let theirs = json!({"org": "beta", "expires": 1_796_000_100, "people": {"emails": {"zed@gmail.com": "z@beta.com", "ann@gmail.com": "a@beta.com"}}});
        let old = json!({"org": "gamma", "expires": 1_795_000_000, "people": {"emails": {"ann@gmail.com": "a@gamma.com"}}});
        let same = json!({"org": "acme", "expires": 1_796_000_100, "people": {"emails": {"ann@gmail.com": "a@acme.com"}}});
        let mine = mine.as_object().unwrap();
        let claimed = |others: &[&Value]| people_claimed(mine, others.iter().map(|o| o.as_object().unwrap()), now);
        assert_eq!(claimed(&[&theirs]).as_deref(), Some("ann@gmail.com already has a work email in beta's policy"));
        assert_eq!(claimed(&[&old, &same]), None);
        assert_eq!(people_claimed(&Obj::new(), [theirs.as_object().unwrap()].into_iter(), now), None);
        // PE-1 4 work_email: exactly one policy lists the principal and rule 5 still holds under today's terms
        let acme = json!({"org": "acme", "domains": ["acme.com"], "people": {"emails": {"ann@gmail.com": "ann@acme.com", "bob@beta.com": "bob@acme.com"}, "hide_principal": true}});
        let shown = json!({"org": "gamma", "domains": ["gamma.com"], "people": {"emails": {"cy@gmail.com": "cy@gamma.com"}}});
        let twice = json!({"org": "gamma", "domains": ["gamma.com"], "people": {"emails": {"ann@gmail.com": "a@gamma.com"}}});
        let work = |principal: &str, policies: &[&Value]| work_email(principal, &terms, policies.iter().map(|p| p.as_object().unwrap()));
        assert_eq!(work("ann@gmail.com", &[&acme, &shown]), Some(("ann@acme.com".into(), true)));
        assert_eq!(work("cy@gmail.com", &[&acme, &shown]), Some(("cy@gamma.com".into(), false)));
        assert_eq!(work("ann@gmail.com", &[&acme, &twice]), None, "two orgs list the principal");
        assert_eq!(work("bob@beta.com", &[&acme]), None, "beta.com is assigned to beta: rule 5 no longer holds");
        assert_eq!(work("dee@gmail.com", &[&acme]), None);
        assert!(people_domain_holds("bob@beta.com", &["beta.com"], &terms) && !people_domain_holds("bob@Beta.com", &["acme.com"], &terms));
        // GF-1 sections 2, 3 and 6: gifs
        for ok in [
            json!({"giphy": "off"}),
            json!({"giphy": "on"}),
            json!({"giphy": "on", "rating": "pg-13"}),
            json!({"giphy": "on", "rating": "r", "key": "AbC123xyz"}),
            json!({"giphy": "on", "key": "k".repeat(64)}),
        ] {
            assert_eq!(check(json!({ "gifs": ok })), "");
        }
        for wrong in [
            json!("on"),
            json!({}),
            json!({"giphy": "yes"}),
            json!({"giphy": true}),
            json!({"rating": "g"}),
            json!({"giphy": "off", "rating": "g"}),
            json!({"giphy": "off", "key": "abc"}),
            json!({"giphy": "on", "rating": "PG"}),
            json!({"giphy": "on", "rating": "nc-17"}),
            json!({"giphy": "on", "key": ""}),
            json!({"giphy": "on", "key": "k".repeat(65)}),
            json!({"giphy": "on", "key": "abc-123"}),
            json!({"giphy": "on", "key": 7}),
            json!({"giphy": "on", "other": 1}),
        ] {
            assert_eq!(check(json!({ "gifs": wrong })), GIFS_SHAPE);
        }
        let mut g = base.clone();
        g.insert("gifs".into(), json!({"giphy": "on", "rating": "g"}));
        let gated = Value::Object(g);
        for good in [json!({"hub": "0.99.7.1", "ios": "0.99.7.1"}), json!({"hub": "1.0.0", "ios": "1.2.0"})] {
            assert_eq!(client_gate(Some(&gated), &mins(good)), Ok(()));
        }
        for early in [json!({}), json!({"hub": "0.99.7.1"}), json!({"hub": "0.99.7", "ios": "0.99.7.1"}), json!({"hub": "0.99.7.1", "ios": "0.99.7"})] {
            assert_eq!(client_gate(Some(&gated), &mins(early)).unwrap_err(), GIFS_TOO_SOON);
        }
        // AP-1 sections 2.1 and 2.2: protect
        for ok in [
            json!({"save": "refuse", "send": "refuse", "copy": "refuse", "capture": "refuse", "lock": 5, "offline": {"block_h": 24, "wipe_d": 30}, "rooted": "wipe", "min_os": {"ios": "17.4", "android": "14"}}),
            json!({"save": "refuse"}),
            json!({"save": "allow", "send": "allow", "copy": "allow", "capture": "allow", "rooted": "allow"}),
            json!({"offline": {"block_h": 24}}),
            json!({"offline": {"wipe_d": 30}}),
            json!({"offline": {"block_h": 720, "wipe_d": 31}}),
            json!({"min_os": {"ios": "17"}}),
            json!({"min_os": {"android": "14.12.1"}}),
            json!({"lock": 1}),
            json!({"lock": 240}),
            json!({"rooted": "block"}),
        ] {
            assert_eq!(check(json!({ "protect": ok })), "");
        }
        for (wrong, words) in [
            (json!("refuse"), PROTECT_SHAPE.to_string()),
            (json!({}), PROTECT_SHAPE.to_string()),
            (json!({"save": "refuse", "paste": "refuse"}), PROTECT_SHAPE.to_string()),
            (json!({"save": "block"}), "protect.save must be allow or refuse".to_string()),
            (json!({"send": "allow", "copy": "no"}), "protect.copy must be allow or refuse".to_string()),
            (json!({"capture": true}), "protect.capture must be allow or refuse".to_string()),
            (json!({"capture": "x", "lock": 0}), "protect.capture must be allow or refuse".to_string()),
            (json!({"lock": 0}), PROTECT_LOCK.to_string()),
            (json!({"lock": 241}), PROTECT_LOCK.to_string()),
            (json!({"lock": true}), PROTECT_LOCK.to_string()),
            (json!({"lock": "5"}), PROTECT_LOCK.to_string()),
            (json!({"lock": 0, "rooted": "x"}), PROTECT_LOCK.to_string()),
            (json!({"offline": {}}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": 24}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": {"block_h": 48, "wipe_d": 2}}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": {"block_h": 24, "wipe_d": 1}}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": {"hours": 1}}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": {"block_h": 721}}), PROTECT_OFFLINE.to_string()),
            (json!({"offline": {"wipe_d": 366}}), PROTECT_OFFLINE.to_string()),
            (json!({"rooted": "refuse"}), PROTECT_ROOTED.to_string()),
            (json!({"min_os": {"ios": "17.a"}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {"ios": "17.1.2.3"}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {"ios": "170"}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {"ios": "17."}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {"android": 14}}), PROTECT_MIN_OS.to_string()),
            (json!({"min_os": {"windows": "11"}}), PROTECT_MIN_OS.to_string()),
        ] {
            assert_eq!(check(json!({ "protect": wrong.clone() })), words, "{wrong}");
        }
        // a fraction never reaches the policy check (canonical JSON refuses floats first); the field check refuses it too
        assert_eq!(check_protect(&json!({"lock": 5.5})), Err(PROTECT_LOCK.to_string()));
        assert_eq!(check_protect(&json!({"offline": {"block_h": 1.5}})), Err(PROTECT_OFFLINE.to_string()));
        let mut g = base.clone();
        g.insert("protect".into(), json!({"save": "refuse"}));
        let gated = Value::Object(g);
        for good in [json!({"hub": "0.99.7.5", "ios": "0.99.7.5", "android": "0.99.7.5"}), json!({"hub": "1.0.0", "ios": "0.99.9", "android": "1.2.0"})] {
            assert_eq!(client_gate(Some(&gated), &mins(good)), Ok(()));
        }
        for early in [
            json!({}),
            json!({"hub": "0.99.8", "ios": "0.99.8"}),
            json!({"hub": "0.99.7.4", "ios": "0.99.8", "android": "0.99.8"}),
            json!({"hub": "0.99.8", "ios": "0.99.7", "android": "0.99.8"}),
            json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.7.1"}),
        ] {
            assert_eq!(client_gate(Some(&gated), &mins(early)).unwrap_err(), PROTECT_NEEDS);
        }
        // removing protect never needs the gate
        assert_eq!(client_gate(Some(&Value::Object(base.clone())), &mins(json!({}))), Ok(()));
        // LS-1 section 2: lan_scope
        let scope = json!({"networks": ["10.0.0.0/8", "192.168.1.0/24", "100.64.0.0/10"], "ttl": 4, "anchors": ["192.168.1.10"]});
        assert_eq!(check(json!({ "lan_scope": scope.clone() })), "");
        assert_eq!(check(json!({"lan_scope": {"networks": ["172.16.4.0/22"]}})), "");
        for refused in [
            json!({"networks": ["8.8.8.0/24"]}),
            json!({"networks": ["10.0.0.0/7"]}),
            json!({"networks": ["172.0.0.0/8"]}),
            json!({"networks": ["10.0.0.1/8"]}),
            json!({"networks": ["10.0.0.0/8", "10.0.0.0/8"]}),
            json!({"networks": ["010.0.0.0/8"]}),
            json!({"networks": ["10.0.0.0/08"]}),
            json!({"networks": []}),
            json!({"networks": ["192.168.1.0/24"], "anchors": ["192.168.2.1"]}),
            json!({"networks": ["192.168.1.0/24"], "anchors": ["192.168.1.1", "192.168.1.1"]}),
            json!({"networks": ["10.0.0.0/8"], "ttl": 0}),
            json!({"networks": ["10.0.0.0/8"], "ttl": 17}),
            json!({"networks": ["10.0.0.0/8"], "ttl": true}),
            json!({"networks": ["10.0.0.0/8"], "x": 1}),
            json!({"ttl": 4}),
            json!("10.0.0.0/8"),
        ] {
            assert_eq!(check(json!({ "lan_scope": refused })), LAN_SCOPE_SHAPE);
        }
        assert_eq!(LAN_SCOPE_SHAPE, "lan_scope must list 1 to 32 private IPv4 networks, a ttl of 1 to 16, anchors inside those networks and sites made of those networks");
        // SC-1c wire contract section 2: lan_scope.sites
        let nets32: Vec<String> = (0..32).map(|i| format!("10.{i}.0.0/16")).collect();
        let site = |name: &str, nets: &[String]| json!({"name": name, "networks": nets});
        let sites32: Vec<Value> = (0..32).map(|i| site(&format!("s{i}"), &nets32[i..=i])).collect();
        let name40 = "\u{e9}".repeat(40);
        for good in [
            json!({"networks": ["10.0.0.0/8"], "sites": []}),
            json!({"networks": &nets32, "sites": [site("Main", &nets32)]}),
            json!({"networks": &nets32, "sites": &sites32}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site(&name40, &["10.0.0.0/8".to_string()])]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site("a", &["10.0.0.0/8".to_string()])]}),
        ] {
            assert_eq!(check(json!({ "lan_scope": good })), "");
        }
        let mut sites33 = sites32.clone();
        sites33.push(site("s32", &nets32[0..1]));
        let ten = vec!["10.0.0.0/8".to_string()];
        let two = vec!["10.0.0.0/16".to_string(), "10.1.0.0/16".to_string()];
        for refused in [
            json!({"networks": &nets32, "sites": sites33}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site(&"\u{e9}".repeat(41), &ten)]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site("", &ten)]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site("a\nb", &ten)]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site("a", &[])]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [site("a", &["10.0.0.0/16".to_string()])]}),
            json!({"networks": &two, "sites": [site("a", &two[0..1]), site("a", &two[1..2])]}),
            json!({"networks": &two, "sites": [site("a", &two[0..1]), site("b", &two[0..1])]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [{"name": "a", "networks": ["10.0.0.0/8"], "x": 1}]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [{"name": "a"}]}),
            json!({"networks": ["10.0.0.0/8"], "sites": [{"name": 1, "networks": ["10.0.0.0/8"]}]}),
            json!({"networks": ["10.0.0.0/8"], "sites": {}}),
        ] {
            assert_eq!(check(json!({ "lan_scope": refused })), LAN_SCOPE_SHAPE);
        }
        let mut nets33 = nets32.clone();
        nets33.push("10.32.0.0/16".into());
        assert_eq!(check(json!({"lan_scope": {"networks": ["10.0.0.0/8"], "sites": [site("a", &nets33)]}})), LAN_SCOPE_SHAPE);
        // SC-1c wire contract section 2: own_network_chat
        for value in ["sync", "calls_only", "off"] {
            assert_eq!(check(json!({ "own_network_chat": value })), "");
        }
        for refused in [json!("on"), json!("Sync"), json!(""), json!(true), json!(["sync"])] {
            assert_eq!(check(json!({ "own_network_chat": refused })), "own_network_chat must be sync, calls_only or off");
        }
        // SC-1c wire contract section 2: retention.call, 1 to 3650 days, absent takes group's days
        assert_eq!(check(json!({"retention": {"call": 1}})), "");
        assert_eq!(check(json!({"retention": {"call": 3650}})), "");
        assert_eq!(check(json!({"retention": {"call": 0}})), "retention.call must be a whole number from 1 to 3650");
        assert_eq!(check(json!({"retention": {"call": 3651}})), "retention.call must be a whole number from 1 to 3650");
        let kept = |r: Value| {
            let mut p = base.clone();
            p.insert("retention".into(), r);
            retention_days(&p, "call")
        };
        assert_eq!(kept(json!({"group": 30})), Some(30));
        assert_eq!(kept(json!({"group": 30, "call": 7})), Some(7));
        assert_eq!(kept(json!({"dm": 30})), None);
        let mut bare = base.clone();
        bare.remove("retention");
        assert_eq!(retention_days(&bare, "call"), None);
        // a float cannot be in a signed policy at all (canonical JSON), as in Python
        assert_eq!(check(json!({"lan_scope": {"networks": ["10.0.0.0/8"], "ttl": 4.0}})),
                   "only objects, arrays, strings, integers and booleans (no null)");
        let mut scoped = base.clone();
        scoped.insert("lan_scope".into(), scope);
        let with_scope = Value::Object(scoped);
        assert_eq!(client_gate(Some(&with_scope), &mins(json!({"hub": "0.98.0", "ios": "0.98.0"}))), Ok(()));
        for early in [json!({}), json!({"hub": "0.98.0", "ios": "0.97.9"}), json!({"hub": "0.97.0", "ios": "0.98.0"})] {
            assert_eq!(client_gate(Some(&with_scope), &mins(early)).unwrap_err(), LAN_SCOPE_TOO_SOON);
        }
    }

    // ---- AI-1: tests/vectors/ai_policy_v1.json of Meeting Hub (copied here as tests/ai_policy_v1.json) ----

    const AI_VECTORS: &str = include_str!("../../lucid-relay/tests/ai_policy_v1.json");

    fn verdict<T, E: std::fmt::Display>(r: Result<T, E>) -> String {
        r.err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into())
    }

    #[test]
    fn the_ai_policy_vectors_give_the_expected_verdicts() {
        let doc: Value = serde_json::from_str(AI_VECTORS).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        let sp = doc["signer_policy"].as_object().unwrap();
        assert!(verify_signer_policy(&root, sp));
        let terms = signer_terms(sp).unwrap();
        let now = doc["now"].as_f64().unwrap();
        let mut seen = 0;
        for c in doc["policies"].as_array().unwrap() {
            let t = SignerTerms { enclave: c["enclave"].as_bool().unwrap(), ..terms.clone() };
            assert_eq!(verdict(check_policy(&c["policy"], &t)), c["expect"].as_str().unwrap(), "policies/{}", c["name"]);
            seen += 1;
        }
        for c in doc["gates"].as_array().unwrap() {
            let got = verdict(ai_gate(Some(&c["policy"]), c["min_client"].as_object().unwrap()));
            assert_eq!(got, c["expect"].as_str().unwrap(), "gates/{}", c["name"]);
            seen += 1;
        }
        for c in doc["editions"].as_array().unwrap() {
            let edition = c["license"].get("edition").and_then(Value::as_str);
            let got = verdict(ai_edition_gate(c["policy"].as_object().unwrap(), edition));
            assert_eq!(got, c["expect"].as_str().unwrap(), "editions/{}", c["name"]);
            seen += 1;
        }
        // API-1c 2.3 and 10.6
        for (key, gate) in [("api_gates", api_app_gate as fn(Option<&Value>, &Obj) -> Result<(), String>), ("local_mcp_gates", local_mcp_gate)] {
            for c in doc[key].as_array().unwrap() {
                let got = verdict(gate(Some(&c["policy"]), c["min_client"].as_object().unwrap()));
                assert_eq!(got, c["expect"].as_str().unwrap(), "{key}/{}", c["name"]);
                seen += 1;
            }
        }
        for c in doc["maps"].as_array().unwrap() {
            let policy = c["policy"].as_object().unwrap();
            let label = pj::s(policy, "label");
            let got = (|| -> Result<(), PolicyError> {
                let vm = verify_ai_map(&c["signed"], &root, sp, None, "", now, Some(policy))?;
                check_ai_map_named(policy, &vm.hash)?;
                // AiMapPins.apply against a pin of `pinned_seq` with another hash
                let pinned = c["pinned_seq"].as_i64().unwrap();
                if pinned > 0 && vm.seq < pinned {
                    return Err(PolicyError::Refused(format!("{label}'s AI map was rolled back, so it was not used.")));
                }
                if pinned > 0 && vm.seq == pinned {
                    return Err(PolicyError::Refused(format!("{label}'s AI map could not be verified: two different versions were seen.")));
                }
                Ok(())
            })();
            assert_eq!(verdict(got), c["expect"].as_str().unwrap(), "maps/{}", c["name"]);
            seen += 1;
        }
        for c in doc["sso_ai_groups"].as_array().unwrap() {
            let org = c["post"].get("org");
            let policy = c["policies"].as_array().unwrap().iter().filter_map(Value::as_object).find(|p| p.get("org") == org);
            let stored = c["stored"].as_object().unwrap();
            let held = |p: &str| stored.get(p).and_then(Value::as_i64).unwrap_or(0);
            let got = verdict(check_ai_groups(&c["post"], c["caller_serial"].as_str().unwrap(), &terms, policy, &held, c["now"].as_f64().unwrap()));
            assert_eq!(got, c["expect"].as_str().unwrap(), "sso_ai_groups/{}", c["name"]);
            seen += 1;
        }
        for c in doc["allowed"].as_array().unwrap() {
            let record = c["record"].as_object().map(|r| AiGroupRecord {
                principal: c["principal"].as_str().unwrap().into(),
                listed: r["listed"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect(),
                read_at: r["read_at"].as_i64().unwrap(),
            });
            let (allowed, read_at) = ai_allowed(
                c["principal"].as_str().unwrap(),
                c["policy"].as_object(),
                c["map"].as_object(),
                record.as_ref(),
                c["now"].as_f64().unwrap(),
                AI_GROUPS_FRESH_S,
            );
            assert_eq!(json!({"allowed": allowed, "read_at": read_at}), c["expect"], "allowed/{}", c["name"]);
            seen += 1;
        }
        assert!(seen > 50, "only {seen} cases");
        assert!(doc["ai_max_bytes"].as_u64().unwrap() < 32 * 1024);
    }

    /// R6.1: `order` 0 to 3, `phone_order`, `speech`, the cross rules over either order, the gateway need and the
    /// revision 6 client gate.
    #[test]
    fn where_ai_runs_follows_r6() {
        let doc: Value = serde_json::from_str(AI_VECTORS).unwrap();
        let terms = SignerTerms { enclave: false, ..signer_terms(doc["signer_policy"].as_object().unwrap()).unwrap() };
        let full = doc["policies"].as_array().unwrap().iter().find(|c| c["name"] == "full").unwrap()["policy"].clone();
        let with = |edit: &dyn Fn(&mut Value)| {
            let mut p = full.clone();
            edit(&mut p["ai"]);
            p
        };
        let no_frontier = |ai: &mut Value| {
            ai["frontier"] = json!({"access": "none"});
            ai.as_object_mut().unwrap().remove("redact_for_frontier");
        };
        let check = |p: &Value| verdict(check_policy(p, &terms));
        // the full policy (no revision 6 field) is unchanged
        assert_eq!(check(&full), "ok");
        // order: empty is transcription only; duplicates, unknown routes and more than 3 are refused
        let empty = with(&|ai| {
            no_frontier(ai);
            ai["order"] = json!([]);
        });
        assert_eq!(check(&empty), "ok");
        for order in [json!(["device", "device"]), json!(["cloud"]), json!(["device", "org", "frontier", "device"]), json!("device"), json!([1])] {
            assert_eq!(check(&with(&|ai| ai["order"] = order.clone())), AI_ORDER);
        }
        // phone_order: optional, 0 to 3 distinct routes, its own words
        for phone in [json!([]), json!(["org"]), json!(["device", "org", "frontier"])] {
            assert_eq!(check(&with(&|ai| ai["phone_order"] = phone.clone())), "ok", "{phone}");
        }
        for phone in [json!(["org", "org"]), json!(["personal"]), json!(["device", "org", "frontier", "org"]), json!({})] {
            assert_eq!(check(&with(&|ai| ai["phone_order"] = phone.clone())), AI_PHONE_ORDER, "{phone}");
        }
        // a null anywhere is refused before any field rule (canonical JSON has no null)
        assert_eq!(check(&with(&|ai| ai["phone_order"] = json!(null))),
                   "only objects, arrays, strings, integers and booleans (no null)");
        // speech: only online (boolean) and computer_model (one of six sizes), both optional
        for speech in [json!({}), json!({"online": false}), json!({"online": true, "computer_model": "large-v3-turbo"}), json!({"computer_model": "tiny"})] {
            assert_eq!(check(&with(&|ai| ai["speech"] = speech.clone())), "ok", "{speech}");
        }
        for speech in [
            json!(true),
            json!({"online": "yes"}),
            json!({"online": 1}),
            json!({"computer_model": "large"}),
            json!({"computer_model": "faster-whisper:small"}),
            json!({"online": true, "voices": false}),
        ] {
            assert_eq!(check(&with(&|ai| ai["speech"] = speech.clone())), AI_SPEECH, "{speech}");
        }
        // frontier in phone_order only agrees with frontier access; frontier in neither order disagrees with it
        let phone_frontier = with(&|ai| {
            ai["order"] = json!(["device", "org"]);
            ai["phone_order"] = json!(["org", "frontier"]);
        });
        assert_eq!(check(&phone_frontier), "ok");
        assert_eq!(check(&with(&|ai| ai["order"] = json!(["device", "org"]))), AI_FRONTIER_DISAGREE);
        assert_eq!(check(&with(&|ai| ai["phone_order"] = json!(["device"]))), "ok");
        let phone_only_no_access = with(&|ai| {
            no_frontier(ai);
            ai["order"] = json!(["device"]);
            ai["phone_order"] = json!(["frontier"]);
        });
        assert_eq!(check(&phone_only_no_access), AI_FRONTIER_DISAGREE);
        // the enclave rule applies to phone_order
        let enclave = SignerTerms { enclave: true, ..terms.clone() };
        assert_eq!(verdict(check_policy(&phone_frontier, &enclave)), AI_ENCLAVE);
        // the AI map needs a gateway when phone_order has org
        let phones_org = with(&|ai| {
            no_frontier(ai);
            ai["order"] = json!(["device"]);
            ai["phone_order"] = json!(["org"]);
        });
        assert_eq!(check(&phones_org), "ok");
        assert!(ai_needs_gateway(phones_org.as_object().unwrap()));
        let device_only = with(&|ai| {
            no_frontier(ai);
            ai["order"] = json!(["device"]);
            ai["phone_order"] = json!(["device"]);
        });
        assert!(!ai_needs_gateway(device_only.as_object().unwrap()));
        // the client gate: any revision 6 feature needs 0.99.7.1 (Android only where the minimums name it)
        let mins = |v: Value| v.as_object().unwrap().clone();
        let r6_policies = [empty.clone(), phones_org.clone(), with(&|ai| ai["speech"] = json!({"online": true}))];
        for p in &r6_policies {
            assert!(ai_uses_r6(p["ai"].as_object().unwrap()));
            assert_eq!(ai_gate(Some(p), &mins(json!({"hub": "0.99.7.1", "ios": "0.99.7.1"}))), Ok(()));
            assert_eq!(ai_gate(Some(p), &mins(json!({"hub": "0.99.7.1", "ios": "0.99.7.1", "android": "0.99.7.1"}))), Ok(()));
            for early in [
                json!({"hub": "0.99.7", "ios": "0.99.7.1"}),
                json!({"hub": "0.99.7.1", "ios": "0.99.7"}),
                json!({"hub": "0.99.7.1", "ios": "0.99.7.1", "android": "0.99.0"}),
            ] {
                assert_eq!(ai_gate(Some(p), &mins(early)).unwrap_err(), AI_R6_TOO_SOON);
            }
            // the AI-1a gate still speaks first (also when no iPhone minimum is set)
            assert_eq!(ai_gate(Some(p), &mins(json!({"hub": "0.97.0", "ios": "0.99.7.1"}))).unwrap_err(), AI_TOO_SOON);
            assert_eq!(ai_gate(Some(p), &mins(json!({"hub": "0.99.7.1"}))).unwrap_err(), AI_TOO_SOON);
        }
        // an older policy keeps the AI-1a gate only
        assert!(!ai_uses_r6(full["ai"].as_object().unwrap()));
        assert_eq!(ai_gate(Some(&full), &mins(json!({"hub": "0.98.0", "ios": "0.98.0", "android": "0.90.0"}))), Ok(()));
    }

    /// R6.2: `gateways[].seal` is optional, and when present a P-384 SubjectPublicKeyInfo in padded standard base64.
    #[test]
    fn a_gateway_seal_key_must_be_p384() {
        use aws_lc_rs::agreement::{EphemeralPrivateKey, ECDH_P256, ECDH_P384};
        let rng = aws_lc_rs::rand::SystemRandom::new();
        let point = |alg: &'static aws_lc_rs::agreement::Algorithm| EphemeralPrivateKey::generate(alg, &rng).unwrap().compute_public_key().unwrap().as_ref().to_vec();
        let mut spki = hex_bytes("3076301006072a8648ce3d020106052b81040022036200");
        spki.extend(point(&ECDH_P384));
        assert_eq!(spki.len(), 120);
        let good = crate::meet_json::b64(&spki);
        let mut p256 = hex_bytes("3059301306072a8648ce3d020106082a8648ce3d030107034200");
        p256.extend(point(&ECDH_P256));
        // a point off the curve: the right shape with y changed
        let mut off = spki.clone();
        off[119] ^= 1;
        let map = |seal: Option<Value>| {
            let mut g = json!({"url": "https://ai.acme.com:8443", "principal": "ai@apps.acme.com", "device": "a1a1a1a1a1a1a1a1", "spki": "ab".repeat(32)});
            if let Some(s) = seal {
                g["seal"] = s;
            }
            json!({"v": 1, "org": "acme", "seq": 1, "issued": 1, "gateways": [g]})
        };
        assert_eq!(verdict(check_ai_map(&map(None), None)), "ok");
        assert_eq!(verdict(check_ai_map(&map(Some(json!(&good))), None)), "ok");
        for seal in [
            json!(&good[4..]),
            json!(format!("{}=", &good[..good.len() - 1])),
            json!(good.replace('+', "-").replace('/', "_") + "!"),
            json!(crate::meet_json::b64(&p256)),
            json!(crate::meet_json::b64(&off)),
            json!(crate::meet_json::b64(&spki[..119])),
            json!(""),
            json!(7),
        ] {
            assert_eq!(verdict(check_ai_map(&map(Some(seal.clone())), None)), AI_MAP_SEAL, "{seal}");
        }
    }

    fn hex_bytes(h: &str) -> Vec<u8> {
        (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn api_apps_and_local_mcp_follow_api_1c() {
        let doc: Value = serde_json::from_str(AI_VECTORS).unwrap();
        let terms = SignerTerms { enclave: false, ..signer_terms(doc["signer_policy"].as_object().unwrap()).unwrap() };
        let full = doc["policies"].as_array().unwrap().iter().find(|c| c["name"] == "full").unwrap()["policy"].clone();
        let api_app = json!({"principal": "helpdesk-api@apps.acme.com", "device": "a3a3a3a3a3a3a3a3", "name": "Helpdesk API",
                             "type": "api", "scope": "all", "host": "connector.acme.com"});
        let with = |app: Value| {
            let mut p = full.clone();
            p["apps"].as_array_mut().unwrap().push(app);
            p
        };
        // 2.3: the type, no commands, scope all
        assert_eq!(verdict(check_policy(&with(api_app.clone()), &terms)), "ok");
        let mut cmds = api_app.clone();
        cmds["commands"] = json!([]);
        assert_eq!(verdict(check_policy(&with(cmds), &terms)), API_APP_COMMANDS);
        let mut rest = api_app.clone();
        rest["type"] = json!("rest");
        assert_eq!(verdict(check_policy(&with(rest), &terms)), APP_TYPE_WORDS);
        let mins = |v: Value| v.as_object().unwrap().clone();
        let p = with(api_app);
        assert!(has_api_app(p.as_object().unwrap()) && !has_api_app(full.as_object().unwrap()));
        assert_eq!(api_app_gate(Some(&p), &mins(json!({"hub": "0.99.0", "ios": "0.98.1"}))).unwrap_err(), API_APP_TOO_SOON);
        assert!(api_app_gate(Some(&p), &mins(json!({"hub": "0.99.0", "ios": "0.99.0"}))).is_ok());
        assert!(api_app_gate(Some(&full), &mins(json!({}))).is_ok());
        // 10.6: ai.local_mcp rows, gate and edition
        let lm = json!({"enabled": true, "classes": ["public", "internal"], "tools": ["search", "draft_reply"], "send": false});
        let with_lm = |v: Value| {
            let mut p = full.clone();
            p["ai"]["local_mcp"] = v;
            p
        };
        let good = with_lm(lm.clone());
        assert_eq!(verdict(check_policy(&good, &terms)), "ok");
        for (bad_lm, words) in [
            (json!(true), AI_LOCAL_MCP),
            (json!({"enabled": true, "tools": ["search"], "http": true}), AI_LOCAL_MCP),
            (json!({"tools": ["search"]}), AI_LOCAL_MCP_ENABLED),
            (json!({"enabled": true, "tools": ["search"], "classes": ["cui"]}), AI_LOCAL_MCP_CLASSES),
            (json!({"enabled": true, "tools": ["search"], "classes": ["secret"]}), AI_LOCAL_MCP_CLASSES),
            (json!({"enabled": true, "tools": []}), AI_LOCAL_MCP_TOOLS),
            (json!({"enabled": true, "tools": ["search", "search"]}), AI_LOCAL_MCP_TOOLS),
            (json!({"enabled": true, "tools": ["search"], "send": true}), AI_LOCAL_MCP_SEND),
            (json!({"enabled": true, "tools": ["send_message"], "send": "no"}), AI_LOCAL_MCP_SEND),
        ] {
            assert_eq!(verdict(check_policy(&with_lm(bad_lm.clone()), &terms)), words, "{bad_lm}");
        }
        assert_eq!(verdict(check_policy(&with_lm(json!({"enabled": true, "tools": ["send_message"], "send": true})), &terms)), "ok");
        assert_eq!(local_mcp_gate(Some(&good), &mins(json!({"hub": "0.98.1", "ios": "0.99.0"}))).unwrap_err(), LOCAL_MCP_TOO_SOON);
        assert!(local_mcp_gate(Some(&good), &mins(json!({"hub": "0.99.0", "ios": "0.99.0"}))).is_ok());
        assert!(local_mcp_gate(Some(&full), &mins(json!({}))).is_ok());
        assert_eq!(ai_edition_gate(good.as_object().unwrap(), Some("standard")).unwrap_err(), AI_LOCAL_MCP_STANDARD);
        assert!(ai_edition_gate(good.as_object().unwrap(), Some("enterprise")).is_ok());
        assert_eq!(ai_edition_gate(good.as_object().unwrap(), Some("nonprofit")).map_err(|e| e.to_string()), ai_edition_gate(good.as_object().unwrap(), Some("enterprise")).map_err(|e| e.to_string()));
    }

    #[test]
    fn the_ai_map_store_keeps_the_newest_and_the_named_map() {
        let doc: Value = serde_json::from_str(AI_VECTORS).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        let sp = doc["signer_policy"].as_object().unwrap();
        let now = doc["now"].as_f64().unwrap();
        let ok: Vec<&Value> = doc["maps"].as_array().unwrap().iter().filter(|c| c["expect"] == "ok").collect();
        assert!(!ok.is_empty());
        let mut store = AiMapStore::default();
        let v = store.accept_at(&ok[0]["signed"], &root, sp, None, "", now, "").unwrap();
        // the same map again is kept once
        assert_eq!(store.accept_at(&ok[0]["signed"], &root, sp, None, "", now, "").unwrap().hash, v.hash);
        assert_eq!(store.get(&v.org, "").map(|m| m.hash.clone()), Some(v.hash.clone()));
        assert_eq!(store.get(&v.org, &v.hash.to_uppercase()).map(|m| m.seq), Some(v.seq));
        assert!(store.get(&v.org, &"0".repeat(64)).is_none());
        assert_eq!(store.persisted(), vec![Value::Object(v.wire.clone())]);
        assert_eq!(ai_map_hash(v.wire["map"].as_object().unwrap()), v.hash);
    }

    // ---- SD-1b: tests/vectors/org_storage_v1.json of the add-on (copied here as tests/org_storage_v1.json) ----

    const STORAGE_VECTORS: &str = include_str!("../../lucid-relay/tests/org_storage_v1.json");

    fn storage_doc() -> Doc {
        let doc: Value = serde_json::from_str(STORAGE_VECTORS).unwrap();
        let root = Cert::from_pem(doc["root_pem"].as_str().unwrap()).unwrap();
        let crl = Crl::from_pem(doc["root_crl_pem"].as_str().unwrap().as_bytes()).unwrap();
        let now = doc["now"].as_f64().unwrap();
        Doc { doc, root, crl, now }
    }

    #[test]
    fn the_org_storage_vectors_give_the_expected_verdicts() {
        let d = storage_doc();
        // the policy's `storage` and `sharing` as a device checks them, the registry cloud check (signer policy v3)
        // included
        for case in d.doc["policy_cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let terms = signer_terms(case["signer_policy"].as_object().unwrap()).unwrap();
            let verdict = check_policy(&case["policy"], &terms).err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into());
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{name}");
        }
        for case in d.doc["gate_cases"].as_array().unwrap() {
            let verdict = storage_gate(Some(&case["policy"]), case["min_client"].as_object().unwrap()).err().unwrap_or_else(|| "ok".into());
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
        for case in d.doc["map_cases"].as_array().unwrap() {
            let sp = case["signer_policy"].as_object().unwrap();
            assert!(verify_signer_policy(&d.root, sp), "{}", case["name"]);
            let verdict = match verify_storage_map(&case["signed"], &d.root, sp, Some(&d.crl), "", d.now) {
                Ok(v) if Some(v.hash.as_str()) == case["map_sha256"].as_str() => "ok".to_string(),
                Ok(_) => "hash differs".to_string(),
                Err(e) => e.to_string(),
            };
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn the_map_store_keeps_a_map_once_and_refuses_an_org_without_domains() {
        let d = storage_doc();
        let cases = d.doc["map_cases"].as_array().unwrap();
        let case = |name: &str| cases.iter().find(|c| c["name"] == name).unwrap();
        let root_signed = case("root_signed");
        let sp = root_signed["signer_policy"].as_object().unwrap();
        let mut store = MapStore::default();
        let v = store.accept_at(&root_signed["signed"], &d.root, sp, Some(&d.crl), "", d.now, "").unwrap();
        assert_eq!((v.org.as_str(), v.seq, v.signer.as_str()), ("acme", 3, "root"));
        let inter = case("intermediate_signed");
        let again = store
            .accept_at(&inter["signed"], &d.root, inter["signer_policy"].as_object().unwrap(), Some(&d.crl), "", d.now, "")
            .unwrap();
        assert_eq!(again.hash, v.hash); // the same map: kept once
        assert_eq!(store.get("acme", ""), Some(&v.wire));
        assert_eq!(store.get("acme", &v.hash.to_uppercase()), Some(&v.wire));
        assert_eq!(store.get("acme", &"0".repeat(64)), None);
        assert_eq!(store.get("beta", ""), None);
        assert_eq!(store.persisted(), vec![Value::Object(v.wire.clone())]);
        let gamma = case("org_without_domains");
        let e = store.accept_at(&gamma["signed"], &d.root, sp, Some(&d.crl), "", d.now, "").unwrap_err();
        assert_eq!(e, PolicyError::Refused(DOMAIN_REFUSED.into()));
        store.prune("acme", "");
        assert_eq!(store.kept["acme"].len(), 1);
    }

    #[test]
    fn labels_origins_and_the_storage_gate() {
        for (text, words) in [
            ("Acme SharePoint", ""),
            ("\u{c9}quipe (Paris) & Co.'s-sites 2", ""),
            ("Acme\u{202e}NAS", "must not contain Unicode format characters"),
            ("Acme\u{200b}NAS", "must not contain Unicode format characters"),
            ("\u{2066}Acme\u{2069}", "must not contain Unicode format characters"),
            ("\u{feff}Acme", "must not contain Unicode format characters"),
            ("Acme NAS!", "may hold only letters, digits, spaces and .,()&'-"),
            ("Acme\tNAS", "may hold only letters, digits, spaces and .,()&'-"),
            ("", "must be 1 to 64 characters"),
        ] {
            let got = check_place_label(&json!(text), "x").err().unwrap_or_default();
            let want = if words.is_empty() { String::new() } else { format!("x {words}") };
            assert_eq!(got, want, "{text:?}");
        }
        assert_eq!(check_place_label(&json!("N".repeat(64)), "x"), Ok(()));
        assert!(check_place_label(&json!("N".repeat(65)), "x").is_err());
        for ok in ["https://s3.example.com", "https://s3.example.com/", "HTTPS://c.acme.internal:9443", "https://[::1]:443"] {
            assert_eq!(https_origin(&json!(ok), "u"), Ok(()), "{ok}");
        }
        for no in ["http://s3.example.com", "https://s3.example.com/a", "https://u@h", "https://h?x=1", "https://h#f", "https://h:0", "https://h:99999", "https://h:x", "https://", "https:h", "s3.example.com"] {
            assert_eq!(https_origin(&json!(no), "u"), Err("u must be an https:// origin".to_string()), "{no}");
        }
        let mins = |v: Value| v.as_object().unwrap().clone();
        let with_storage = json!({"storage": {}});
        assert_eq!(storage_gate(Some(&with_storage), &mins(json!({"hub": "0.98.0", "ios": "1.0.0"}))), Ok(()));
        for early in [json!({}), json!({"hub": "0.98.0"}), json!({"ios": "0.98.0"}), json!({"hub": "0.97.9", "ios": "0.98.0"})] {
            assert_eq!(storage_gate(Some(&with_storage), &mins(early)).unwrap_err(), STORAGE_TOO_SOON);
        }
        assert_eq!(storage_gate(Some(&json!({"seq": 1})), &Obj::new()), Ok(()));
    }

    #[test]
    fn signer_policy_version_4_carries_government() {
        let terms = |v: Value| signer_terms(v.as_object().unwrap()).map(|t| (t.version, t.government));
        assert_eq!(terms(json!({"v": 4, "government": true})), Ok((4, true)));
        assert_eq!(terms(json!({"v": 4, "government": false})), Ok((4, false)));
        assert_eq!(terms(json!({"v": 4})), Ok((4, false)));
        assert_eq!(terms(json!({"v": 3})), Ok((3, false)));
        assert_eq!(terms(json!({"v": 5})).unwrap_err(), "the signer policy is not version 1, 2, 3 or 4");
        for v in [1, 2, 3] {
            assert_eq!(terms(json!({"v": v, "government": false})).unwrap_err(), "government needs signer policy version 4");
        }
        assert_eq!(terms(json!({"v": 4, "government": null})).unwrap_err(), "government must be true or false");
        assert_eq!(terms(json!({"v": 4, "government": 1})).unwrap_err(), "government must be true or false");
        assert!(signer_policy_government(&json!({"v": 4, "government": true})));
        assert!(!signer_policy_government(&json!({"v": 4, "government": false})));
        assert!(!signer_policy_government(&json!({"v": 3, "government": true})), "a malformed policy is not government");
        assert!(!signer_policy_government(&json!("v4")));
        // DOD-1 12a: `banner`
        let banner = |v: Value| signer_terms(v.as_object().unwrap()).map(|t| t.banner);
        assert_eq!(banner(json!({"v": 4, "government": true})), Ok(String::new()));
        assert_eq!(banner(json!({"v": 4, "banner": "Notice.\nConsent."})), Ok("Notice.\nConsent.".into()));
        assert_eq!(banner(json!({"v": 4, "banner": "x".repeat(BANNER_MAX)})).map(|b| b.len()), Ok(BANNER_MAX));
        for v in [1, 3] {
            assert_eq!(banner(json!({"v": v, "banner": "Notice."})).unwrap_err(), "banner needs signer policy version 4");
        }
        for bad in [json!(""), json!("x".repeat(BANNER_MAX + 1)), json!("tab\there"), json!("cr\r\n"), json!(null), json!(7)] {
            assert_eq!(banner(json!({"v": 4, "banner": bad})).unwrap_err(), "banner must be 1 to 4000 characters of text");
        }
    }

    // DOD-1 6, a P-384 root signing a version 4 policy, needs the relay's test CA: native/lucid-relay/src/fleet_x509.rs,
    // module meet_core_tests.

    /// The shared DOD-1 signer policy vectors (`tests/dod_profile_v1.json`, copied byte for byte from the Meeting
    /// Hub's tests/vectors/): the root's signature (hash by its curve), the shape words and `government`.
    #[test]
    fn the_dod_signer_policy_vectors() {
        let path = format!("{}/../lucid-relay/tests/dod_profile_v1.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e} (copy it from the Meeting Hub repository's tests/vectors/)"));
        let doc: Value = serde_json::from_str(&text).unwrap();
        let mut seen = 0;
        for c in doc["cases"].as_array().unwrap().iter().filter(|c| c["kind"] == "signer_policy") {
            let name = c["name"].as_str().unwrap();
            let root = Cert::from_pem(c["root_pem"].as_str().unwrap()).unwrap();
            let policy = c["policy"].as_object().unwrap();
            let signed = verify_signer_policy(&root, policy);
            assert_eq!(signed, c["signature_ok"].as_bool().unwrap(), "{name}");
            let terms = signer_terms(policy);
            assert_eq!(terms.as_ref().err().map(String::as_str), c["error"].as_str(), "{name}");
            if let Some(g) = c["government"].as_bool() {
                assert_eq!(terms.as_ref().unwrap().government, g, "{name}");
            }
            assert_eq!(signed && terms.is_ok(), c["valid"].as_bool().unwrap(), "{name}");
            assert_eq!(signer_policy_government(&c["policy"]), c["error"].is_null() && c["government"] == true, "{name}");
            seen += 1;
        }
        assert!(seen >= 10);
    }

    fn piv_terms() -> SignerTerms {
        registry_terms(&json!([{"id": "cac", "kind": "piv", "iss": "piv:dod"}, {"id": "okta", "kind": "okta", "iss": "https://acme.okta.com"}]))
    }

    fn piv_check(identity: Value) -> String {
        check_identity(&identity, &piv_terms(), ORG, "Acme", 1_763_164_800, Some(&[]), None).err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into())
    }

    #[test]
    fn smart_card_providers_and_the_upn_map() {
        let anchor = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        let card = |extra: Value| {
            let mut p = json!({"id": "cac", "iss": "piv:dod", "kind": "piv", "anchors": [anchor], "policies": ["2.16.840.1.101.2.1.11.42"], "ocsp": "required", "map": "email"});
            for (k, v) in extra.as_object().unwrap() {
                if v.is_null() {
                    p.as_object_mut().unwrap().remove(k);
                } else {
                    p[k] = v.clone();
                }
            }
            p
        };
        let rules = |p: Value| json!({"v": 2, "require_phishing_resistant": true, "providers": [p]});
        assert_eq!(piv_check(rules(card(json!({})))), "ok", "a smart card is phishing-resistant without phr_values");
        assert_eq!(piv_check(rules(card(json!({"label": "Sign in with your smart card (CAC/PIV)"})))), "ok");
        let bad = |field: &str| format!("the identity rules are not valid: providers[0].{field}");
        assert_eq!(piv_check(rules(card(json!({"kind": "oidc"})))), bad("kind"));
        assert_eq!(piv_check(rules(card(json!({"anchors": null})))), bad("anchors"));
        assert_eq!(piv_check(rules(card(json!({"anchors": []})))), bad("anchors"));
        assert_eq!(piv_check(rules(card(json!({"anchors": ["not a certificate"]})))), bad("anchors"));
        assert_eq!(piv_check(rules(card(json!({"policies": ["2.16.840.01"]})))), bad("policies"));
        assert_eq!(piv_check(rules(card(json!({"policies": ["2.5", "2.16.840.1"]})))), bad("policies"), "sorted");
        assert_eq!(piv_check(rules(card(json!({"policies": []})))), bad("policies"));
        assert_eq!(piv_check(rules(card(json!({"ocsp": "never"})))), bad("ocsp"));
        assert_eq!(piv_check(rules(card(json!({"map": "cn"})))), bad("map"));
        assert_eq!(piv_check(rules(card(json!({"label": ""})))), bad("label"));
        assert_eq!(piv_check(rules(card(json!({"phr_values": ["acr:x"]})))), bad("phr_values"));
        // a non-piv entry may not carry the smart card fields
        assert_eq!(piv_check(json!({"v": 2, "providers": [{"id": "okta", "iss": "https://acme.okta.com", "ocsp": "required"}]})), bad("ocsp"));
        // the kinds must agree with the registry
        let unregistered = "that identity provider is not registered for Acme by the root; nothing was signed";
        assert_eq!(piv_check(json!({"v": 2, "providers": [{"id": "cac", "iss": "piv:dod"}]})), unregistered);
        assert_eq!(piv_check(rules(card(json!({"id": "okta", "iss": "https://acme.okta.com"})))), unregistered);
        // upn_map exactly with a map "upn" provider
        let upn = |m: Value| {
            let mut r = rules(card(json!({"map": "upn"})));
            if !m.is_null() {
                r["upn_map"] = m;
            }
            r
        };
        assert_eq!(piv_check(upn(json!({"1234567890@mil": "pat@acme.com"}))), "ok");
        assert_eq!(piv_check(upn(Value::Null)), "the identity rules are not valid: upn_map");
        assert_eq!(piv_check(upn(json!({}))), "the identity rules are not valid: upn_map");
        assert_eq!(piv_check(upn(json!({"1234567890": "pat@acme.com"}))), "the identity rules are not valid: upn_map");
        assert_eq!(piv_check(upn(json!({"1234567890@mil": "not a principal"}))), "the identity rules are not valid: upn_map");
        let mut stray = rules(card(json!({})));
        stray["upn_map"] = json!({"1234567890@mil": "pat@acme.com"});
        assert_eq!(piv_check(stray), "the identity rules are not valid: upn_map");
    }

    #[test]
    fn the_registry_accepts_a_piv_kind() {
        let policy = json!({"v": 3, "org_domains": {"acme": ["acme.com"]}, "sso_services": [{"serial": "1a", "orgs": ["acme"], "domains": ["acme.com"]}],
            "identity_providers": [{"org": "acme", "id": "cac", "kind": "piv", "iss": "piv:dod", "sso_serial": "1a", "allowed_domains": ["acme.com"]}]});
        let t = signer_terms(policy.as_object().unwrap()).unwrap();
        assert_eq!(t.provider("acme", "cac").map(|p| p.kind.as_str()), Some("piv"));
        assert_eq!(kind_name("piv"), "smart card");
    }

    // ---- FE-1p: tests/vectors/{signed_org,sharing,org_inventory}_v1.json of the add-on (copied byte for byte) ----

    const SIGNED_ORG_VECTORS: &str = include_str!("../../lucid-relay/tests/signed_org_v1.json");
    const SHARING_VECTORS: &str = include_str!("../../lucid-relay/tests/sharing_v1.json");
    const INVENTORY_VECTORS: &str = include_str!("../../lucid-relay/tests/org_inventory_v1.json");

    /// A case's org book: `org_domains`, `sso_services` and `policies` (`{org, label, seq, expires, sharing?}`, the
    /// highest `seq` of each org held; expired ones count).
    fn fe1p_book(c: &Value) -> OrgBook {
        let mut book = OrgBook::default();
        for (org, domains) in c["org_domains"].as_object().into_iter().flatten() {
            book.terms.org_domains.insert(org.clone(), strs(domains));
        }
        for s in c["sso_services"].as_array().into_iter().flatten() {
            book.terms.sso_services.push((s["serial"].as_str().unwrap().to_string(), strs(&s["orgs"]), strs(&s["domains"])));
        }
        for p in c["policies"].as_array().into_iter().flatten() {
            book.hold(p.as_object().unwrap());
        }
        book
    }

    fn signed_value(s: Option<SignedOrg>) -> Value {
        s.map(|s| json!({"id": s.id, "label": s.label, "seq": s.seq})).unwrap_or(Value::Null)
    }

    fn pcj_text(v: &Value) -> Value {
        preview_canonical_json(v).map(|b| Value::from(String::from_utf8(b).unwrap())).unwrap_or(Value::Null)
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn the_signed_org_vectors() {
        let doc: Value = serde_json::from_str(SIGNED_ORG_VECTORS).unwrap();
        let cases = doc["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for c in cases {
            let book = fe1p_book(c);
            assert_eq!(signed_value(book.signed_org(c["principal"].as_str().unwrap())), c["want"], "{}", c["name"]);
        }
    }

    #[test]
    fn the_sharing_field_and_gate_vectors() {
        let doc: Value = serde_json::from_str(SHARING_VECTORS).unwrap();
        for c in doc["fields"].as_array().unwrap() {
            let domains: Vec<&str> = c["domains"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let enabled: Option<Vec<&str>> = c["enabled"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect());
            let got = match check_sharing(&c["sharing"], c["org"].as_str().unwrap(), &domains, enabled.as_deref()) {
                Ok(()) => json!({"status": null, "error": null}),
                Err(PolicyError::Refused(m)) => json!({"status": 403, "error": m}),
                Err(PolicyError::Bad(m)) => json!({"status": 400, "error": m}),
            };
            assert_eq!(got, json!({"status": c["status"], "error": c["error"]}), "{}", c["name"]);
        }
        let policy = json!({"sharing": {"relay_labels": "ignore"}});
        for c in doc["gates"].as_array().unwrap() {
            let got = client_gate(Some(&policy), c["min_client"].as_object().unwrap()).err().map(Value::from).unwrap_or(Value::Null);
            assert_eq!(got, c["error"], "{}", c["name"]);
        }
    }

    #[test]
    fn the_sharing_conversation_meeting_and_read_only_vectors() {
        let doc: Value = serde_json::from_str(SHARING_VECTORS).unwrap();
        let words = |s: Option<String>| s.map(Value::from).unwrap_or(Value::Null);
        for c in doc["conversations"].as_array().unwrap() {
            let book = fe1p_book(c);
            let got = book.conversation_refusal(c["kind"].as_str(), &strs(&c["members"]), c["joiner"].as_str().unwrap());
            assert_eq!(words(got), c["error"], "{}", c["name"]);
        }
        for c in doc["meetings"].as_array().unwrap() {
            let book = fe1p_book(c);
            let got = book.meeting_refusal(c["host"].as_str().unwrap(), c["joiner"].as_str().unwrap());
            assert_eq!(words(got), c["error"], "{}", c["name"]);
        }
        for c in doc["read_only"].as_array().unwrap() {
            let book = fe1p_book(c);
            let got = book.read_only(c["kind"].as_str(), &strs(&c["members"]));
            assert_eq!(words(got), c["error"], "{}", c["name"]);
        }
    }

    #[test]
    fn the_preview_canonical_json_and_digest_vectors() {
        let doc: Value = serde_json::from_str(INVENTORY_VECTORS).unwrap();
        for c in doc["pcj"].as_array().unwrap() {
            assert_eq!(pcj_text(&c["value"]), c["pcj"], "{}", c["name"]);
            let cj = canonical_json(&c["value"]).map(|b| Value::from(String::from_utf8(b).unwrap())).unwrap_or(Value::Null);
            assert_eq!(cj, c["cj"], "{}", c["name"]);
        }
        let cases = doc["preview"].as_array().unwrap();
        let digest = |name: &str| cases.iter().find(|c| c["name"] == name).unwrap()["preview"].clone();
        for c in cases {
            let route = c["route"].as_str().unwrap();
            let bytes = preview_bytes(route, &c["request"], &c["inputs"]).unwrap();
            assert_eq!(hex(&bytes), c["bytes_hex"].as_str().unwrap(), "{}", c["name"]);
            let got = preview_digest(route, &c["request"], &c["inputs"]).unwrap();
            assert_eq!(got, c["preview"].as_str().unwrap(), "{}", c["name"]);
            if let Some(other) = c["same_as"].as_str() {
                assert_eq!(Value::from(got.clone()), digest(other), "{}", c["name"]);
            }
            if let Some(other) = c["differs_from"].as_str() {
                assert_ne!(Value::from(got), digest(other), "{}", c["name"]);
            }
        }
    }

    #[test]
    fn preview_canonical_json_differs_from_canonical_json_only_on_null() {
        for v in [json!(null), json!([1, null, "a"]), json!({"b": null, "a": 1}), json!({"x": {"y": {"z": null}}})] {
            assert!(canonical_json(&v).is_err(), "{v}");
            assert!(preview_canonical_json(&v).is_ok(), "{v}");
        }
        assert_eq!(preview_canonical_json(&json!({"b": null, "a": [null]})).unwrap(), b"{\"a\":[null],\"b\":null}".to_vec());
        for v in [json!({"a": [true, false, "\u{e9}\n"], "b": -7}), json!(MAX_INT), json!(-MAX_INT)] {
            assert_eq!(preview_canonical_json(&v), canonical_json(&v), "{v}");
        }
        for v in [json!(1.5), json!({"a": 2.0}), json!(MAX_INT + 1), json!(-MAX_INT - 1)] {
            assert!(preview_canonical_json(&v).is_err(), "{v}");
            assert_eq!(preview_canonical_json(&v), canonical_json(&v), "{v}");
        }
    }

    #[test]
    fn sharing_turns_on_with_the_signer_refusing_later_fields() {
        let terms = SignerTerms { org_domains: [("acme".to_string(), vec!["acme.com".to_string()])].into_iter().collect(), ..SignerTerms::default() };
        let policy = |sharing: Value| {
            json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.com"], "admins": ["it@acme.com"], "seq": 1, "issued": 1_794_000_000, "expires": 1_796_000_000, "sharing": sharing})
        };
        // devices and relays accept every 4.2 field; the signer only SHARING_ENABLED
        let later = policy(json!({"link_default": "org"}));
        assert_eq!(check_policy(&later, &terms), Ok(()));
        assert_eq!(check_policy_fields(&later, &terms, Some(SHARING_ENABLED)), Err(PolicyError::Refused("sharing.link_default is not available on this relay yet".into())));
        let now = policy(json!({"external_orgs": {"mode": "allow", "list": ["beta"]}, "relay_labels": "ignore"}));
        assert_eq!(check_policy_fields(&now, &terms, Some(SHARING_ENABLED)), Ok(()));
        assert_eq!(check_policy(&policy(json!({})), &terms), Err(PolicyError::Bad("sharing needs at least one rule".into())));
        // the gate names hub, ios and android
        let mins = |v: Value| v.as_object().unwrap().clone();
        let with = json!({"sharing": {}});
        assert_eq!(client_gate(Some(&with), &mins(json!({"hub": "0.99.8", "ios": "0.99.8"}))), Err(SHARING_NEEDS.to_string()));
        assert_eq!(client_gate(Some(&with), &mins(json!({"hub": "0.99.8", "ios": "0.99.8", "android": "0.99.8"}))), Ok(()));
    }
}
