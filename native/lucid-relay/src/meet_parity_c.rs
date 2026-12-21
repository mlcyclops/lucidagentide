// Parity wave C (contract PC-1), the relay's part (meet_relay._ParityC): the org policy store (`/v1/org/policy`, hello
// `org_policies` and `signer_policy`), app and archive sessions (`/v1/apps/c/*`), the apps directory and its icons,
// the member-log ops `archive`, `unarchive`, `link_app` and `unlink_app`, the DM device set with archives, retention
// from the signed policies, legal holds (`/v1/admin/holds`, the hold store and its hash-chained audit), the SSO
// service's asks and pending adds, and the enclave. A child module of meet_hub: it shares the hub's one lock. Persisted
// in state.json as the Python keeps it: `ext["pc"]` = {v, policies: [signed], holds, kept, sso, adds, docs,
// signer_policy, audit, maps: [signed storage maps] (SD-1 13.5, `/v1/org/storage`)}; the hold store is
// state_dir/holds (a temporary folder without a state folder), app icons state_dir/app-icons/<sha256>.png (in
// memory without a state folder).

use super::*;
use crate::meet_org_policy as op;
use crate::meet_tls::{crl_parts, crl_path, read_bytes, write_atomic};
use crate::meet_x509::Crl;
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::AtomicU8;

// ── words and limits (contract PC-1, exact) ──────────────────────────────────────────────────────────────────

/// The PC-1 releases: service entries wait until the relay's minimums reach them.
const PC1_CLIENTS: [(&str, &str); 2] = [("hub", "0.95.0"), ("ios", "0.95.0")];
pub(crate) const APP_ROUTES_ONLY: &str = "apps use the app routes only";
pub(crate) const SSO_ROUTES_ONLY: &str = "the SSO service uses the SSO routes only";
pub(crate) const APPS_ONLY: &str = "only an app or archive certificate can use the app routes";
pub(crate) const SSO_ONLY: &str = "only the SSO service's certificate can use the SSO routes";
pub(crate) const APPS_EMAIL: &str = "app and archive certificates, and only they, have an email under apps.";
const ONE_KIND: &str = "a certificate has one kind";
const ONE_ORG: &str = "an app or archive certificate names exactly one organization";
const SSO_ORGS: &str = "the SSO service's certificate names the organizations it serves";
pub(crate) const ENCLAVE_BRIDGES: &str = "bridges to outside services are off in an enclave";
pub(crate) const ENCLAVE_BRIDGEABLE: &str = "conversations that can be linked to outside services are off in an enclave";
pub(crate) const ENCLAVE_NETS: &str = "this relay takes service connections only from its enclave networks";
const ENCLAVE_ON: &str = "this relay's signer policy says enclave; set enclave in relay.json";
const ENCLAVE_OFF: &str = "this relay's signer policy does not say enclave; remove enclave from relay.json";
const UPDATE_APPS: &str = "update every app before adding apps";
pub(crate) const SHARE_PEOPLE: &str = "history share is for people only";
const NO_ARCHIVE_DM: &str = "an archive never takes part in a direct message";
const APP_DMS: &str = "an app takes part only in its direct messages with people";
const NO_SERVICE_JOIN: &str = "apps and archives never join a conversation; add them";
pub(crate) const NO_SERVICE_ADMIN: &str = "apps and archives are never admins of a conversation";
pub(crate) const ARCHIVE_STAYS: &str = "nobody can remove an archive; it leaves when its organization turns it off";
const ADD_NAMES: &str = "an add or link_app entry must name an app or a person";
const NOT_ARCHIVE: &str = "an archive or unarchive entry must name an archive";
const LINK_MENTIONS: &str = "an app that reads only mentions is linked (link_app), not added";
const ADD_ALL: &str = "an app that reads every message is added, not linked";
/// API-1c 2.3: an `api` app is never linked.
pub(crate) const API_NO_LINK: &str = "an API app reads every message; add it";
const NO_ROOM_SERVICES: &str = "call chat never includes apps or archives";
const LEAVE_ROUTE: &str = "people leave with /v1/channels/leave";
const LEAVE_SELF: &str = "a service leaves only by itself";
const NO_POLICY: &str = "no such policy";
const ARCHIVE_POLICY: &str = "that policy does not name this archive";
const ARCHIVE_THERE: &str = "that archive is already in this conversation";
const ARCHIVE_NOT_THERE: &str = "that archive is not in this conversation";
const APP_THERE: &str = "that app is already in this conversation";
const APP_NOT_LINKED: &str = "that app is not linked to this conversation";
pub(crate) const POLS_UNKNOWN: &str = "pols names a policy this relay does not hold";
const NO_SIGNER_POLICY: &str = "this relay has no signer policy yet";
const SIGNER_POLICY_FROM_SIGNER: &str = "this relay takes its signer policy from its certificate server";
const SIGNER_POLICY_BAD: &str = "that signer policy is not signed by this relay's root";
const NO_POLICIES: &str = "this relay cannot check organization policies (python3-cryptography or meet_org_policy.py is missing)";
const HOLDS_OFF: &str = "legal holds are off on this relay";
const HOLD_WHO: &str = "only an organization admin or a relay admin can do that";
const HOLD_ORG_ONLY: &str = "an organization admin holds only people that organization's policy covers";
const HOLD_RELAY_ONLY: &str = "a relay admin holds conversations only";
const NO_HOLD: &str = "there is no such hold";
const HOLD_REASON_MAX: usize = 500;
/// Principals or cids one hold names.
const HOLD_ITEMS_MAX: usize = 200;
pub(crate) const SIGNER_CRL_OLD: &str = "The certificate server has not issued a revocation list for 6 hours. Sending stops in conversations that need new keys after 24 hours.";
/// The signer re-signs its CRL at least this often (seconds).
pub(crate) const SIGNER_CRL_AGE: f64 = 6.0 * 3600.0;
pub(crate) const CRL_CHECK_EVERY: f64 = 3600.0;
/// A 64 KB signed policy and its request.
pub(crate) const POLICY_BODY_MAX: usize = 128 * 1024;
/// AI-1 2: a 256 KB signed AI map and its request (`/v1/org/ai`, `/v1/org/ai/sign`).
pub(crate) const AI_MAP_BODY_MAX: usize = 320 * 1024;
/// Every refused or missing `GET /v1/org/ai` and `GET /v1/ai/allowed?principal=`.
pub(crate) const AI_NOT_FOUND: &str = "not found";
/// SD-1 13.5: a 256 KB signed storage map and its request (`/v1/org/storage`, `/v1/org/storage/sign`).
pub(crate) const MAP_BODY_MAX: usize = 320 * 1024;
/// Every refused or missing `GET /v1/org/storage`.
const SD_NOT_FOUND: &str = "not found";
/// SC-1d (6): a capacity policy is checked against the license's relays.
pub const CP_NO_LICENSE: &str = "this relay has no Meeting Hub license, so it takes no capacity policy";
/// API-1 2.4: a 256 KiB map in a signed envelope and its request (`/v1/org/api`).
pub(crate) const API_MAP_BODY_MAX: usize = 384 * 1024;

/// An api map refusal with its contract code: 400 for the map's shape, 403 for its signature or expiry, 409 for the
/// license, the issuer and the pin, 500 when the relay could not flush its store.
fn api_error(e: crate::api_map::ApiMapError) -> E {
    let status = match e.code {
        "signature" | "map-expired" => 403,
        "license" | "issuer-taken" | "seq-not-higher" | "conflict" => 409,
        "io" => 500,
        _ => 400,
    };
    E::Coded(status, e.code, e.message)
}

pub(crate) const ICON_MAX: usize = 64 * 1024;
const ICON_DIR: &str = "app-icons";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const ICON_CACHE: &str = "public, max-age=31536000, immutable";
/// BG-1 section 3: a team background is a JPEG of at most 1.5 MB, its request body at most 2.2 MB.
pub(crate) const BACKGROUND_MAX: usize = 1_572_864;
pub(crate) const BACKGROUND_BODY_MAX: usize = 2_200_000;
const BACKGROUND_DIR: &str = "org-backgrounds";
const JPEG: &[u8] = b"\xff\xd8\xff";
const BACKGROUND_BAD: &str = "a team background is a JPEG of at most 1.5 MB";
/// `GET /v1/apps/c/events` holds at most this long.
pub(crate) const EVENTS_WAIT: f64 = 30.0;
const POLS_MAX: usize = 64;
/// IC-1 R4-6: `merge_notice` is the SSO service's `held-<seq>-not-applied` notice to admins.
const SSO_ASK_KINDS: [&str; 4] = ["sso", "sso_bind", "sso_revoke", "merge_notice"];
const SSO_ASKS_MAX: usize = 100;
/// IC-1 5.7: `merge_stop` carries a person's or an admin's stop of a held merge to the signer.
pub(crate) const SSO_OPS: [&str; 4] = ["sign_sso_enrollment", "sso_bind", "sso_log", "merge_stop"];
/// An approval proof's window.
const SSO_APPROVAL_TTL: f64 = 300.0;
const SSO_ADDS_MAX: usize = 1000;
pub(crate) const NOT_YOURS: &str = "cert_pem must be your own certificate";
const NO_ASK: &str = "there is no such request";
const NOT_SERVED: &str = "that organization is not one this SSO service serves";
const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// Member-log entries that name a policy_hash (CE-1 revision 6).
pub(crate) const POLICY_OPS: [&str; 2] = ["archive", "unarchive"];

// ── certificate kinds and the route allow-list (PC-1 section 1) ─────────────────────────────────────────────

pub(crate) const APP_URI: &str = "urn:lucid-meet:app";
pub(crate) const ARCHIVE_URI: &str = "urn:lucid-meet:archive";
pub(crate) const SSO_URI: &str = "urn:lucid-meet:sso";
/// + org id: the org a service belongs to.
pub(crate) const ORG_URI_PREFIX: &str = "urn:lucid-meet:org:";
/// WA-1: an org's captioner service (section 5.3) and a person's browser (7.2, never on mutual TLS).
pub(crate) const CAPTIONER_URI: &str = "urn:lucid-meet:captioner";
pub(crate) const WEB_URI: &str = "urn:lucid-meet:device-kind:web";
const KIND_URIS: [(&str, &str); 7] = [("connector", m::CONNECTOR_URI), ("app", APP_URI), ("archive", ARCHIVE_URI), ("sso", SSO_URI), ("console", m::CONSOLE_URI), ("captioner", CAPTIONER_URI), ("web", WEB_URI)];
/// WA-1 section 5.3: what a captioner certificate may use (anything else: 403 the words).
const CAPTIONER_GET: [&str; 4] = ["/v1/inbox", "/v1/events", "/v1/crl", "/v1/ca/intermediates"];
const CAPTIONER_POST: [&str; 9] = ["/v1/hello", "/v1/join", "/v1/leave", "/v1/signal", "/v1/sfu/token", "/v1/e2ee", "/v1/e2ee/keys", "/v1/e2ee/roster", "/v1/captions"];
pub(crate) const CAPTIONER_ONLY: &str = "captioner certificates may only caption calls";
const WEB_CERT: &str = "this certificate is for Lucid Meet on the web";
/// Service principals are `<name>@apps.<domain>`.
const APPS_PREFIX: &str = "apps.";
/// AI-1 revision 6 R6.5: an `ai` app also takes sealed requests (`/v1/ai/sealed/next`) and answers them.
/// SC-1c 9.5: `/v1/calls/record` for org archives (the route answers only archives whose policy covers a participant).
const APP_GET: [&str; 17] = [
    "/v1/whoami", "/v1/crl", "/v1/ca/intermediates", "/v1/org/policy", "/v1/chat/devices", "/v1/chat/keys", "/v1/chat/log", "/v1/channels/history", "/v1/dm/history", "/v1/files/get", "/v1/files/list", "/v1/apps/c/events", "/v1/org/ai",
    "/v1/ai/allowed", "/v1/ai/history", "/v1/ai/sealed/next", "/v1/calls/record",
];
const APP_POST: [&str; 16] = [
    "/v1/chat/devices", "/v1/chat/keys", "/v1/chat/log", "/v1/dm", "/v1/channels/post", "/v1/chat/edit", "/v1/chat/delete", "/v1/chat/event", "/v1/files/start", "/v1/files/chunk", "/v1/files/finish", "/v1/files/delete", "/v1/apps/c/hello",
    "/v1/apps/c/ack", "/v1/apps/c/renew", "/v1/ai/sealed/answer",
];
const ARCHIVE_POST: [&str; 5] = ["/v1/chat/devices", "/v1/chat/log", "/v1/apps/c/hello", "/v1/apps/c/ack", "/v1/apps/c/renew"];
const SSO_GET: [&str; 2] = ["/v1/crl", "/v1/ca/intermediates"];
const SSO_POST: [&str; 16] = [
    "/v1/sso/c/hello", "/v1/sso/c/sign", "/v1/sso/c/revoke", "/v1/sso/c/org-member", "/v1/sso/c/pending-add", "/v1/sso/c/propose", "/v1/sso/c/suspend", "/v1/sso/c/unsuspend",
    "/v1/sso/c/status", "/v1/sso/c/ai-groups", "/v1/sso/c/api-check", "/v1/sso/c/persons", "/v1/sso/c/directory-status", "/v1/sso/c/profiles",
    "/v1/sso/c/merge-directory", "/v1/sso/c/merge-result",
];

// ── ID-1 (docs/identity/contract.md sections 1.5, 2.11, 3.5, 3.6, 3.8 and 8) ────────────────────────────────

/// `POST /v1/sso/c/propose`: the whole body.
pub(crate) const PROPOSAL_BODY_MAX: usize = 64 * 1024;
/// `POST /v1/sso/c/status`: 500 principals and stale times, with the attestation.
pub(crate) const STATUS_BODY_MAX: usize = 128 * 1024;
const PROPOSE_REFUSED: &str = "the sign-in service may only propose rules for providers registered to it";
pub(crate) const SUSPEND_REFUSED: &str = "the sign-in service may only suspend people of providers registered to it";
const STATUS_REFUSED: &str = "the sign-in service may only report the status of providers registered to it";
pub(crate) const LOG_REFUSED: &str = "the sign-in service may only log events of providers registered to it";
const ATTESTATION_BAD: &str = "that attestation does not verify with this sign-in service's key";
const PROPOSAL_SIG_BAD: &str = "that proposal's signature does not verify with this sign-in service's key";
const PROPOSAL_OLDER: &str = "a newer proposal from this identity provider is already here";
const PROPOSAL_EXPIRED: &str = "that proposal has expired";
const NO_PROPOSAL: &str = "there is no such proposal";
const NOT_REGISTERED: &str = "that identity provider is not registered for this organization";
const ORG_ADMINS_ONLY: &str = "only an administrator of this organization can do that";
const STALE_LATE: &str = "stale_at must be at most 90 days ahead";
const LIFT_NEEDS: &str = "lifting a suspension needs the service's attestation or an administrator's approval";
const LOWER_ROUTE: &str = "an identity lowering or its cancel goes through /v1/org/policy/lower";
pub(crate) const LOWER_TWO: &str = "certs_pem must be the two administrators' device certificates";
const LOWERING_GONE: &str = "the certificate server did not return the signed lowering";
const PROPOSAL_LABEL: &str = "lucid-meet-idp-proposal-v2";
const SUSPEND_LABEL: &str = "lucid-meet-sso-suspend-v1";
const UNSUSPEND_LABEL: &str = "lucid-meet-sso-unsuspend-v1";
const STATUS_LABEL: &str = "lucid-meet-sso-status-v1";
/// One status batch (2.11).
const STATUS_MAX: usize = 500;
/// signin_max_days is at most 90 (3.1), clock skew on top.
const STALE_AHEAD: i64 = 90 * 86400 + 300;
/// One audit line per refused principal and event.
const AUDIT_EVERY: f64 = 600.0;
const MAX_TIME: i64 = (1 << 53) - 1;
/// 6.9 `sso_suspended`.
pub(crate) const SUSPENDED: &str = "Your organization turned off your Lucid account.";

/// The name the stale words give a provider, by its registry `kind` (never a hostname or a caller value).
fn idp_name(kind: &str) -> &'static str {
    match kind {
        "entra" => "Microsoft",
        "logingov" => "Login.gov",
        "okta" => "Okta",
        "google" => "Google",
        "keycloak" => "Keycloak",
        "authentik" => "Authentik",
        "jumpcloud" => "JumpCloud",
        "ping" => "Ping Identity",
        _ => "your identity provider",
    }
}

/// `_id_when`: `November 15, 2026 at 9:40 AM UTC`.
fn id_when(ts: i64) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let iso = pj::iso_utc(ts); // 2026-11-15T09:40:00+00:00
    let num = |a: usize, b: usize| iso.get(a..b).and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let (year, month, day, hour, minute) = (num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16));
    let h12 = if hour % 12 == 0 { 12 } else { hour % 12 };
    let half = if hour < 12 { "AM" } else { "PM" };
    format!("{} {day}, {year} at {h12}:{minute:02} {half} UTC", MONTHS.get(month.wrapping_sub(1)).copied().unwrap_or(""))
}

/// `_id_time`: whole seconds, 0 to 2^53 - 1.
fn id_time(v: Option<&Value>, what: &str) -> R<i64> {
    match pj::as_int(v).filter(|n| (0..=MAX_TIME).contains(n)) {
        Some(n) => Ok(n),
        None => bad(format!("{what} must be a whole number of seconds")),
    }
}

/// `_id_email`: a principal exactly as attested, a lower-case email.
fn id_email(v: Option<&Value>) -> R<String> {
    let s = v.and_then(Value::as_str).unwrap_or_default();
    let ok = !s.is_empty() && m::principal(v) == s && s.matches('@').count() == 1 && s.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty());
    if ok {
        Ok(s.to_string())
    } else {
        bad("principal must be a lower-case email")
    }
}

/// `meet_org_policy.check_fresh`: `{principal, stale_at}` ordered by principal in UTF-8 bytes, each once, at most
/// 500; any break refuses the whole batch.
fn check_fresh(fresh: Option<&Value>) -> R<&Vec<Value>> {
    let Some(list) = fresh.and_then(Value::as_array) else { return bad("fresh must be a list") };
    if list.len() > STATUS_MAX {
        return bad("a status batch holds at most 500 people");
    }
    for item in list {
        let Some(o) = item.as_object() else { return bad("a fresh entry must be an object") };
        let mut extra: Vec<&String> = o.keys().filter(|k| *k != "principal" && *k != "stale_at").collect();
        extra.sort();
        if !extra.is_empty() {
            return bad(format!("a fresh entry has unknown fields: {}", extra.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", ")));
        }
        let missing: Vec<&str> = ["principal", "stale_at"].into_iter().filter(|k| !o.contains_key(*k)).collect();
        if !missing.is_empty() {
            return bad(format!("a fresh entry needs {}", missing.join(", ")));
        }
        match o["principal"].as_str() {
            Some(p) => {
                op::split_principal(p).map_err(E::Bad)?;
            }
            None => return bad(format!("{} is not a lower-case email", pj::py_str(&o["principal"]))),
        }
        if !pj::as_int(o.get("stale_at")).is_some_and(|n| (0..=MAX_TIME).contains(&n)) {
            return bad(format!("stale_at must be a whole number from 0 to {MAX_TIME}"));
        }
    }
    let names: Vec<&[u8]> = list.iter().map(|x| x["principal"].as_str().unwrap_or_default().as_bytes()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    if sorted.len() != names.len() {
        return bad("a principal is listed twice; the whole batch is refused");
    }
    if names.windows(2).any(|w| w[0] > w[1]) {
        return bad("the batch is not ordered by principal; the whole batch is refused");
    }
    Ok(list)
}
/// The relay's capabilities (2.12): `identity-v1` only once G-RUST is verified in this build.
fn capabilities() -> Value {
    let on = op::RELAY_GATES.contains(&"G-RUST");
    Value::Array(if on { vec![Value::from("identity-v1")] } else { Vec::new() })
}
/// Person routes that make bridges, refused in an enclave like every /v1/bridge/c/* route.
pub(crate) const ENCLAVE_BRIDGE_ROUTES: [&str; 2] = ["/v1/bridge/code", "/v1/bridge/dm-code"];

/// PC_ROUTES_ONLY: what a service certificate of `kind` hears outside its routes.
pub(crate) fn routes_only(kind: &str) -> &'static str {
    match kind {
        "sso" => SSO_ROUTES_ONLY,
        "connector" => bridge::ROUTES_ONLY,
        _ => APP_ROUTES_ONLY,
    }
}

/// _service_confined: "" when a certificate of `kind` may use `method path`, else the 403 words. People and the
/// console (confined by its own routes) are not confined here.
pub(crate) fn service_confined(kind: &str, method: &str, path: &str) -> &'static str {
    let ok = |allowed: &[&str]| (method == "GET" || method == "POST") && allowed.contains(&path);
    match kind {
        "connector" => {
            if path.starts_with(bridge::C_PREFIX) {
                ""
            } else {
                bridge::ROUTES_ONLY
            }
        }
        "app" | "archive" => {
            let allowed: &[&str] = if method == "GET" {
                &APP_GET
            } else if kind == "app" {
                &APP_POST
            } else {
                &ARCHIVE_POST
            };
            if ok(allowed) {
                ""
            } else {
                APP_ROUTES_ONLY
            }
        }
        "sso" => {
            let allowed: &[&str] = if method == "GET" { &SSO_GET } else { &SSO_POST };
            if ok(allowed) {
                ""
            } else {
                SSO_ROUTES_ONLY
            }
        }
        "captioner" => {
            let allowed: &[&str] = if method == "GET" { &CAPTIONER_GET } else { &CAPTIONER_POST };
            if ok(allowed) {
                ""
            } else {
                CAPTIONER_ONLY
            }
        }
        // WA-1 section 7.2: only through a web port session
        "web" => WEB_CERT,
        _ => "",
    }
}

/// _pc_cert_kind: `(kind, orgs)` of a certificate from its SAN URIs only: "person" without a kind URI; 403 for two
/// kinds, an app or archive without exactly one org URI, or an SSO service without one.
pub(crate) fn cert_kind(uris: &[String]) -> R<(String, Vec<String>)> {
    let kinds: Vec<&str> = KIND_URIS.iter().filter(|(_, u)| uris.iter().any(|x| x == u)).map(|(k, _)| *k).collect();
    if kinds.len() > 1 {
        return forbidden(ONE_KIND);
    }
    let kind = kinds.first().copied().unwrap_or("person");
    let mut orgs: Vec<String> = uris.iter().filter_map(|u| u.strip_prefix(ORG_URI_PREFIX)).filter(|o| !o.is_empty()).map(str::to_string).collect();
    orgs.sort();
    orgs.dedup();
    if matches!(kind, "app" | "archive" | "captioner") && orgs.len() != 1 {
        return forbidden(ONE_ORG);
    }
    if kind == "sso" && orgs.is_empty() {
        return forbidden(SSO_ORGS);
    }
    Ok((kind.to_string(), orgs))
}

/// _pc_service_kind: "app" or "archive" for a service principal (`<name>@apps.<domain>`; the archive's name is always
/// `archive`), "" for anyone else.
pub(crate) fn service_kind(principal: &str) -> &'static str {
    let Some((local, domain)) = principal.split_once('@') else { return "" };
    if local.is_empty() || !domain.starts_with(APPS_PREFIX) {
        return "";
    }
    if local == "archive" {
        "archive"
    } else {
        "app"
    }
}

/// One network (CIDR): its address with the host bits cleared and its prefix length.
fn network_of(text: &str) -> Option<(IpAddr, u8)> {
    let (addr, prefix) = match text.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (text, None),
    };
    let ip: IpAddr = addr.parse().ok()?;
    let most: u8 = if ip.is_ipv4() { 32 } else { 128 };
    let bits = match prefix {
        None => most,
        Some(p) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) && p.len() <= 3 => p.parse::<u8>().ok().filter(|b| *b <= most)?,
        Some(_) => return None,
    };
    Some((masked(ip, bits), bits))
}

fn masked(ip: IpAddr, bits: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => {
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - u32::from(bits)) };
            IpAddr::V4((u32::from(v4) & mask).into())
        }
        IpAddr::V6(v6) => {
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - u32::from(bits)) };
            IpAddr::V6((u128::from(v6) & mask).into())
        }
    }
}

/// _pc_networks: relay.json `enclave_networks`, CIDR networks only with `enclave` true ([] when absent).
pub(crate) fn networks(v: Option<&Value>, enclave: bool) -> Result<Vec<String>, String> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.is_empty() => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a,
        Some(_) => return Err("enclave_networks must be a list of networks (CIDR)".into()),
    };
    if !enclave {
        return Err("enclave_networks needs enclave true".into());
    }
    let mut out = Vec::new();
    for v in list {
        let text = v.as_str().unwrap_or_default();
        let Some((ip, bits)) = network_of(text.trim()) else { return Err(format!("enclave_networks: {text} is not a network (CIDR)")) };
        out.push(format!("{ip}/{bits}"));
    }
    Ok(out)
}

/// _pc_inside: `address` (an IPv4-mapped address as IPv4) is inside one of `nets`.
pub(crate) fn inside(address: &str, nets: &[String]) -> bool {
    let Ok(ip) = address.parse::<IpAddr>() else { return false };
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    nets.iter().filter_map(|n| network_of(n.as_str())).any(|(net, bits)| net.is_ipv4() == ip.is_ipv4() && masked(ip, bits) == net)
}

/// _pc_int: an int that is not a bool, else 0.
pub(crate) fn pc_int(v: Option<&Value>) -> i64 {
    pj::as_int(v).unwrap_or(0)
}

/// _pc_covering with the policies given: the first one whose domains cover `principal`.
pub(crate) fn covering<'a>(policies: &'a [Obj], principal: &str) -> Option<&'a Obj> {
    policies.iter().find(|p| op::covers(p, principal))
}

/// _ai_app: the policy names `who` (principal and device) as an app of one of `types` (AI-1 `ai`; API-1c 2.5 also
/// `api`).
pub(crate) fn app_of_types(policy: &Obj, who: &Identity, types: &[&str]) -> bool {
    who.kind == "app"
        && policy.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| {
            a.get("type").and_then(Value::as_str).is_some_and(|t| types.contains(&t))
                && a.get("principal").and_then(Value::as_str) == Some(who.principal.as_str())
                && a.get("device").and_then(Value::as_str) == Some(who.device.as_str())
        })
}

/// CE_HASH_RE: 64 lower-case hex.
fn hex64(s: &str) -> bool {
    crate::codec::lower_hex_ok(s, 64)
}

/// FILES_ID_RE: 32 lower-case hex.
fn hex32(s: &str) -> bool {
    crate::codec::lower_hex_ok(s, 32)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn string_list(list: &[String]) -> Value {
    Value::Array(list.iter().cloned().map(Value::from).collect())
}

/// _pc_pols: a DM wrap's `pols`: the sorted policy hashes its sender used (each once).
pub(crate) fn pols(v: Option<&Value>) -> R<Vec<String>> {
    let Some(Value::Array(list)) = v.filter(|v| v.as_array().map(|a| a.len() <= POLS_MAX).unwrap_or(false)) else {
        return bad(format!("pols must be a list of at most {POLS_MAX} policy hashes"));
    };
    let mut out = Vec::new();
    for h in list {
        match h.as_str() {
            Some(s) if hex64(s) => out.push(s.to_string()),
            _ => return bad("pols must be a hash (64 hex)"),
        }
    }
    let mut sorted = out.clone();
    sorted.sort();
    sorted.dedup();
    if out != sorted {
        return bad("pols must be sorted, each hash once");
    }
    Ok(out)
}

/// _pc_reason: a hold's reason, 1 to HOLD_REASON_MAX printable characters.
fn reason_of(v: Option<&Value>) -> R<String> {
    let text = match v {
        Some(Value::String(s)) => pj::squash(s),
        _ => String::new(),
    };
    if !(1..=HOLD_REASON_MAX).contains(&pj::char_len(&text)) || !pj::printable(&text) {
        return bad(format!("reason must be 1 to {HOLD_REASON_MAX} characters"));
    }
    Ok(text)
}

/// _pc_short: an optional short printable text field of an SSO ask.
fn short(v: Option<&Value>, what: &str, most: usize, empty: bool) -> R<String> {
    let text = match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return bad(format!("{what} must be a text of at most {most} characters")),
    };
    if pj::char_len(&text) > most || !pj::printable(&text) || (!empty && text.is_empty()) {
        return bad(format!("{what} must be a text of at most {most} characters"));
    }
    Ok(text)
}

/// _pc_asks: the SSO service's waiting requests (`/v1/sso/c/hello {asks}`), checked.
fn asks_of(v: Option<&Value>) -> R<Vec<Obj>> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= SSO_ASKS_MAX => a,
        Some(_) => return bad(format!("asks must be a list of at most {SSO_ASKS_MAX}")),
    };
    let mut out = Vec::new();
    for ask in list {
        let Some(ask) = ask.as_object() else { return bad("each ask must be an object") };
        let kind = match ask.get("kind") {
            Some(Value::String(k)) if SSO_ASK_KINDS.contains(&k.as_str()) => k.clone(),
            _ => return bad("ask kind must be sso, sso_bind, sso_revoke or merge_notice"),
        };
        let principals = match ask.get("principals") {
            v if !pj::truthy(v) => Vec::new(),
            Some(Value::Array(a)) if a.len() <= HOLD_ITEMS_MAX => a.clone(),
            _ => return bad("ask principals must be a list"),
        };
        let buttons = match ask.get("buttons") {
            v if !pj::truthy(v) => vec![Value::from("Approve"), Value::from("Stop")],
            Some(Value::Array(a)) if a.len() <= 4 => a.clone(),
            _ => return bad("ask buttons must be a list"),
        };
        let lower = |s: String| s.trim().to_lowercase();
        let id = short(ask.get("id"), "ask id", 128, false)?;
        let subject = short(ask.get("subject"), "ask subject", 512, true)?;
        let principal = lower(short(ask.get("principal"), "ask principal", 254, true)?);
        let mut named = Vec::new();
        for p in &principals {
            named.push(Value::from(lower(short(Some(p), "ask principals", 254, true)?)));
        }
        let label = short(ask.get("label"), "ask label", m::LABEL_MAX, true)?;
        let check_code = short(ask.get("check_code"), "ask check_code", 16, true)?;
        let idp = short(ask.get("idp"), "ask idp", 64, true)?;
        let prompt = short(ask.get("prompt"), "ask prompt", m::REASON_MAX, true)?;
        let mut shown = Vec::new();
        for b in &buttons {
            shown.push(Value::from(short(Some(b), "ask buttons", 40, true)?));
        }
        let source = short(ask.get("source"), "ask source", 16, true)?;
        let provider = short(ask.get("provider"), "ask provider", 64, true)?;
        let mut row = obj([("source", Value::from(source)), ("provider", Value::from(provider))]);
        // IC-1 5.7: a held merge ask's hold, kept as sent (`held_sig` is verified in hello before it grants anything)
        if let Some(h) = ask.get("held").filter(|h| !h.is_null()) {
            row.insert("held".into(), Value::Object(held_of(h)?));
        }
        out.push(with(&row, obj([
            ("id", Value::from(id)),
            ("kind", Value::from(kind)),
            ("subject", Value::from(subject)),
            ("principal", Value::from(principal)),
            ("principals", Value::Array(named)),
            ("label", Value::from(label)),
            ("check_code", Value::from(check_code)),
            ("idp", Value::from(idp)),
            ("prompt", Value::from(prompt)),
            ("buttons", Value::Array(shown)),
        ])));
    }
    Ok(out)
}

/// IC-1 5.7: a held merge ask's `held {until, idp_email, stop_principal, held_seq, held_sig}`, checked for shape.
fn held_of(v: &Value) -> R<Obj> {
    let Some(h) = v.as_object() else { return bad("ask held must be an object") };
    let time = |k: &str| match h.get(k) {
        Some(Value::Number(n)) if n.as_i64().is_some_and(|t| (0..=MAX_TIME).contains(&t)) => Ok(n.as_i64().unwrap_or(0)),
        _ => bad(format!("ask held.{k} must be a whole number")),
    };
    let until = time("until")?;
    let held_seq = time("held_seq")?;
    let idp_email = short(h.get("idp_email"), "ask held.idp_email", 254, false)?;
    let stop_principal = short(h.get("stop_principal"), "ask held.stop_principal", 254, false)?;
    let held_sig = short(h.get("held_sig"), "ask held.held_sig", 256, false)?;
    Ok(obj([
        ("until", Value::from(until)),
        ("idp_email", Value::from(idp_email)),
        ("stop_principal", Value::from(stop_principal)),
        ("held_seq", Value::from(held_seq)),
        ("held_sig", Value::from(held_sig)),
    ]))
}

/// IC-1 5.7 (revision 3): the principal a held merge ask may be stopped by, when the ask is a held `sso_bind` merge
/// ask of a provider registered for its org whose registry `sso_serial` is `serial` (the posting connection's) and
/// whose `held_sig` verifies with `cert_pem` (that connection's certificate) over `merge_hold_bytes`. None keeps
/// the ask admin-only.
pub(crate) fn held_stop_principal(ask: &Obj, cert_pem: &str, serial: &str, terms: &op::SignerTerms) -> Option<String> {
    if pj::text_of(ask, "kind") != "sso_bind" || pj::text_of(ask, "source") != "merge" {
        return None;
    }
    let h = ask.get("held")?.as_object()?;
    let (org, provider, subject, id) = (pj::text_of(ask, "org"), pj::text_of(ask, "provider"), pj::text_of(ask, "subject"), pj::text_of(ask, "id"));
    let entry = terms.provider(&org, &provider)?;
    if org.is_empty() || serial.is_empty() || m::serial(&entry.sso_serial) != m::serial(serial) || !hex64(&subject) {
        return None;
    }
    let stop = h.get("stop_principal")?.as_str()?;
    let (idp_email, sig) = (h.get("idp_email")?.as_str()?, h.get("held_sig")?);
    let (until, seq) = (h.get("until")?.as_u64()?, h.get("held_seq")?.as_u64()?);
    let data = op::merge_hold_bytes(&id, &org, &provider, stop, &subject, idp_email, until, seq);
    let person = stop.trim().to_lowercase();
    if person.is_empty() || person != pj::text_of(ask, "principal") || !id_signed(cert_pem, Some(sig), &data) {
        return None;
    }
    Some(person)
}

/// What a person who sees a held ask only as its `stop_principal` receives: no approving admin, no prompt (5.7).
fn stop_view(ask: &Obj, serial: &str) -> Obj {
    let held = ask.get("held").and_then(Value::as_object);
    let pick = |k: &str| held.and_then(|h| h.get(k)).cloned().unwrap_or(Value::Null);
    let mut out: Obj = ["id", "kind", "source", "org", "provider", "principal", "subject", "idp", "label"].iter().map(|k| (k.to_string(), ask.get(*k).cloned().unwrap_or(Value::Null))).collect();
    out.insert("held".into(), Value::Object(obj([("until", pick("until")), ("idp_email", pick("idp_email")), ("stop_principal", pick("stop_principal")), ("held_seq", pick("held_seq"))])));
    out.insert("buttons".into(), Value::Array(vec![Value::from("This wasn't me")]));
    out.insert("service".into(), Value::from(serial));
    out
}

/// 5.7: the words for a person who may only stop a held ask.
pub(crate) const STOP_ONLY: &str = "You can only stop this connection.";

/// A value with every object's keys sorted, for `json.dumps(..., sort_keys=True)`.
fn sorted_keys(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted_keys(&o[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted_keys).collect()),
        other => other.clone(),
    }
}

/// `lp(label, canonical_json(value))` (I3).
fn lp_json(label: &str, value: &Value) -> R<Vec<u8>> {
    let json = op::canonical_json(value).map_err(E::Bad)?;
    Ok(op::lp(&[label.as_bytes(), &json]))
}

/// `_id_signed`: `sig` (base64 DER ECDSA P-256 SHA-256) is the signature of the caller's own certificate key over
/// `data`.
fn id_signed(cert_pem: &str, sig: Option<&Value>, data: &[u8]) -> bool {
    let cert = Cert::from_pem(cert_pem);
    let raw = pj::b64_strict(&sig.map(pj::py_str).filter(|s| s != "None").unwrap_or_default());
    match (cert, raw) {
        (Some(c), Some(s)) => crate::meet_x509::ecdsa_sha256_verified(&c.spki, data, &s),
        _ => false,
    }
}

pub(crate) fn policy_error(e: op::PolicyError) -> E {
    match e {
        op::PolicyError::Refused(m) => E::Forbidden(m),
        op::PolicyError::Bad(m) => E::Bad(m),
    }
}

fn policy_words(e: &op::PolicyError) -> &str {
    match e {
        op::PolicyError::Refused(m) | op::PolicyError::Bad(m) => m,
    }
}

// ── in memory ────────────────────────────────────────────────────────────────────────────────────────────────

/// RelayServer.minimums: per app the version the relay requires now (relay.json and the release).
pub type Minimums = Arc<dyn Fn() -> Obj + Send + Sync>;

/// A signed lowering or cancel the store took (ID-1 3.8).
pub struct IdAccepted {
    pub org: String,
    pub base_seq: i64,
    pub next_seq: i64,
    pub effective_at: i64,
    /// The lowering's hash (a cancel: the lowering it names).
    pub hash: String,
    pub wire: Obj,
}

/// The relay hold of an API hold, checked by `Hub::pc_holds_prepare_api` and not yet acknowledged.
#[derive(Clone, Debug, PartialEq)]
pub enum ApiHold {
    /// Kept before: its relay hold id.
    Kept(String),
    /// New: the record `Hub::pc_holds_commit_api` keeps.
    New(Obj),
}

impl ApiHold {
    /// The relay hold id.
    pub fn id(&self) -> String {
        match self {
            ApiHold::Kept(id) => id.clone(),
            ApiHold::New(record) => pj::s(record, "id"),
        }
    }
}

/// An admin's answer waiting for the SSO service's next hello.
#[derive(Default)]
struct SsoOut {
    /// ask id -> ({cert_pem, kind, id, proof, ts}, when).
    approvals: IndexMap<String, (Obj, f64)>,
    /// A bare ask id, or `{id, cert_pem, proof, ts}` for a held merge ask (IC-1 5.7).
    stops: Vec<Value>,
}

/// In memory: this wave's relay.json settings, the verified org policy store (rebuilt from `ext["pc"]` after a start
/// or a new root or signer policy), the SSO service's pending answers and app icons without a state folder.
pub struct Pc {
    enclave: bool,
    holds: bool,
    /// AI-1 1.5: relay.json `license_edition`, the organization size while no license is installed ("": none).
    license_edition: String,
    /// The root org policies are checked against (relay.json client_ca).
    ca_file: String,
    /// Where the root's CRL is.
    pub(crate) crl_files: Vec<PathBuf>,
    /// DOD-1 1: relay.json `government`.
    pub(crate) government: bool,
    /// DOD-1 8: the CRL file new connections check when it exists (`crl_path`), for `revocation`.
    crl_in_force: Option<PathBuf>,
    /// DOD-1 1: shared with all protected listeners, never serialized.
    profile: Arc<ProfileGate>,
    profile_status: ProfileStatus,
    /// The release minimums per app (FE-1p 3.4 reads them for the client gate).
    pub(crate) minimums: Option<Minimums>,
    store: Option<op::Store>,
    /// AI-1 2: the org AI maps (rebuilt from `ext["ai"]["maps"]` like the policy store).
    ai_maps: Option<op::AiMapStore>,
    /// API-1 2.4: the org api maps and journals (loaded from `state_dir/api-maps` and `state_dir/api-journal` the
    /// first time; in memory without a state folder).
    api_maps: Option<crate::api_map::ApiMapStore>,
    /// SD-1 13.5: the org storage maps (rebuilt from `ext["pc"]["maps"]` like the policy store).
    maps: Option<op::MapStore>,
    /// SC-1d (2.4): the capacity policy (rebuilt from `ext["pc"]["capacity"]`, a list of one wire written once a policy
    /// is taken, like the policy store).
    capacity: Option<crate::capacity_policy::Store>,
    pub(crate) signer: Option<Arc<SignerClient>>,
    sso_out: IndexMap<String, SsoOut>,
    sso_answered: HashMap<(String, String), f64>,
    icons_mem: HashMap<String, Vec<u8>>,
    backgrounds_mem: HashMap<String, Vec<u8>>,
    /// ID-1: SSO service serial -> read-again asks `[{org, provider}]` for its next hello.
    id_imports: HashMap<String, Vec<(String, String)>>,
    /// ID-1: lowering hashes already told as in effect (each once per start).
    id_applied: HashSet<String>,
    /// ID-1: (principal, audit event) -> monotonic time it was last logged.
    id_refused: HashMap<(String, String), f64>,
    state_dir: Option<PathBuf>,
    /// Without a state folder: the hold store's temporary folder.
    tmp: Option<PathBuf>,
}

/// One decision per hub, published under the policy lock. Listeners can recheck after blocking I/O
/// without reparsing the policy, taking the hub lock or holding that lock across a socket write.
#[derive(Default)]
pub(crate) struct ProfileGate(AtomicU8);

impl ProfileGate {
    // The zero-initialized gate is issuer bootstrap, not permission to serve the API.
    const BOOTSTRAP: u8 = 0;
    const VERIFIED: u8 = 1;
    const BLOCKED: u8 = 2;

    pub(crate) fn blocked(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::BLOCKED
    }

    pub(crate) fn verified(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::VERIFIED
    }

    pub(crate) fn check(&self) -> R<()> {
        if self.blocked() {
            return Err(E::Status(503, crate::meet_tls::GOV_MISMATCH_WORDS.into(), true));
        }
        Ok(())
    }
}

/// Kept under the hub lock, never put in the public health response or the replicated state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileStatus {
    IssuerPc,
    Verified,
    Missing,
    Unsupported,
    Unavailable,
    Invalid,
    Mismatch,
    Enclave,
}

impl ProfileStatus {
    fn signed(policy: &Obj, government: bool, enclave: bool) -> Self {
        match op::signer_terms(policy) {
            Err(_) => Self::Invalid,
            Ok(terms) if terms.government != government => Self::Mismatch,
            Ok(terms) if terms.version >= 2 && terms.enclave != enclave => Self::Enclave,
            Ok(_) => Self::Verified,
        }
    }

    pub(crate) fn issue(self) -> Option<&'static str> {
        Some(match self {
            Self::IssuerPc | Self::Verified => return None,
            Self::Missing => "policy-missing",
            Self::Unsupported => "policy-unsupported",
            Self::Unavailable => "policy-unavailable",
            Self::Invalid => "policy-invalid",
            Self::Mismatch => "policy-mismatch",
            Self::Enclave => "policy-enclave",
        })
    }
}

impl Pc {
    fn set_profile(&mut self, status: ProfileStatus) {
        self.profile_status = status;
        let decision = match status {
            ProfileStatus::IssuerPc => ProfileGate::BOOTSTRAP,
            ProfileStatus::Verified => ProfileGate::VERIFIED,
            _ => ProfileGate::BLOCKED,
        };
        let blocked = decision == ProfileGate::BLOCKED;
        let was_blocked = self.profile.0.swap(decision, Ordering::AcqRel) == ProfileGate::BLOCKED;
        if was_blocked == blocked {
            return;
        }
        if blocked {
            log_warn(&format!("{}: no verified signer policy matching relay.json government={}; refusing to serve until fixed", crate::meet_tls::GOV_MISMATCH, self.government));
        } else {
            log_warn(&format!("{}: fixed, serving again", crate::meet_tls::GOV_MISMATCH));
        }
    }

    pub fn new(state_dir: Option<&Path>) -> Pc {
        Pc {
            enclave: false,
            holds: false,
            license_edition: String::new(),
            ca_file: String::new(),
            crl_files: Vec::new(),
            government: false,
            crl_in_force: None,
            profile: Arc::default(),
            profile_status: ProfileStatus::IssuerPc,
            minimums: None,
            store: None,
            ai_maps: None,
            api_maps: None,
            maps: None,
            capacity: None,
            signer: None,
            sso_out: IndexMap::new(),
            sso_answered: HashMap::new(),
            icons_mem: HashMap::new(),
            backgrounds_mem: HashMap::new(),
            id_imports: HashMap::new(),
            id_applied: HashSet::new(),
            id_refused: HashMap::new(),
            state_dir: state_dir.map(Path::to_path_buf),
            tmp: None,
        }
    }
}

impl Hub {
    /// _pc_configure: relay.json `enclave`, `legal_holds`, the root and its CRL's places, once at start (before the
    /// slices: the bridge reads the enclave).
    pub fn pc_configure(&self, s: &m::Settings) {
        let mut st = self.st.lock();
        st.pc.enclave = s.enclave;
        st.pc.holds = s.legal_holds;
        st.pc.license_edition = s.license_edition.clone();
        st.pc.ca_file = s.client_ca.clone();
        let root_part = crl_parts(s).map(|(root, _)| root);
        st.pc.crl_files = [(!s.crl.is_empty()).then(|| PathBuf::from(&s.crl)), root_part, crl_path(s)].into_iter().flatten().collect();
        st.pc.government = s.government;
        st.pc.crl_in_force = crl_path(s);
        st.pc.store = None;
        st.pc.ai_maps = None;
        st.pc.maps = None;
        st.pc.capacity = None;
        st.pc.signer = self.signer.clone();
        // State has already been replayed. A saved match must still be signed by this deployment's root.
        let status = match st.ext.get("pc").and_then(|p| p.get("signer_policy")) {
            None | Some(Value::Null) if !s.government && s.signer_url.is_empty() && self.signer.is_none() => ProfileStatus::IssuerPc,
            None | Some(Value::Null) => ProfileStatus::Missing,
            Some(Value::Object(policy)) if st.pc_root().is_some_and(|root| op::verify_signer_policy(&root, policy)) => {
                ProfileStatus::signed(policy, s.government, s.enclave)
            }
            Some(_) => ProfileStatus::Invalid,
        };
        st.pc.set_profile(status);
    }

    pub fn pc_government_mismatch(&self) -> bool {
        self.st.lock().pc_government_mismatch()
    }

    pub(crate) fn pc_profile_gate(&self) -> Arc<ProfileGate> {
        self.st.lock().pc.profile.clone()
    }

    pub(crate) fn pc_profile_status(&self) -> ProfileStatus {
        self.st.lock().pc.profile_status
    }

    /// A refusal or timeout is not a profile. Keep a verified decision, including a mismatch.
    pub(crate) fn pc_policy_unavailable(&self, legacy: bool) {
        let mut st = self.st.lock();
        if st.ext.get("pc").and_then(|p| p.get("signer_policy")).is_none_or(Value::is_null) {
            st.pc.set_profile(if legacy { ProfileStatus::Unsupported } else { ProfileStatus::Unavailable });
        }
    }

    /// DOD-1 12a: the root-signed signer policy this relay holds (null without one), for the console's banner.
    pub fn pc_signer_policy_value(&self) -> Value {
        self.st.lock().pc_part().get("signer_policy").cloned().unwrap_or(Value::Null)
    }

    /// DOD-1 8, 10: the `/healthz` (and console) `revocation` (`fresh`, `stale`, `none`) and `fips` (runtime).
    pub fn pc_health_fields(&self) -> [(&'static str, Value); 3] {
        let (path, government) = {
            let st = self.st.lock();
            (st.pc.crl_in_force.clone(), st.pc.government)
        };
        [
            ("government", Value::Bool(government)),
            ("revocation", Value::from(crate::meet_tls::revocation_state(path.as_deref(), pj::now() as i64))),
            ("fips", Value::Bool(crate::server::fips_mode())),
        ]
    }

    /// AI-1 1.5: the organization size: the installed license's `edition`, else relay.json `license_edition`; None
    /// (a big organization) with neither. A dev-license (test) build lets relay.json `license_edition` override the
    /// license, as the test-only Python relay reads it.
    pub fn ai_edition(&self) -> Option<String> {
        let configured = Some(self.st.lock().pc.license_edition.clone()).filter(|e| !e.is_empty());
        if cfg!(feature = "dev-license") && configured.is_some() {
            return configured;
        }
        if let Some((l, _)) = self.gate().and_then(|g| g.license()) {
            return Some(l.edition);
        }
        configured
    }

    /// The relay server's version minimums, for the service gate.
    pub fn pc_set_minimums(&self, minimums: Minimums) {
        self.st.lock().pc.minimums = Some(minimums);
    }
}

impl State {
    // ── setup ──

    /// _pc_enclave: an enclave relay (bridges, bridgeable conversations and push are off).
    pub(crate) fn pc_enclave(&self) -> bool {
        self.pc.enclave
    }

    /// _pc_refuse_enclave: 403 with the enclave words for anything that makes a bridge.
    pub(crate) fn pc_refuse_enclave(&self) -> R<()> {
        if self.pc.enclave {
            return forbidden(ENCLAVE_BRIDGES);
        }
        Ok(())
    }

    /// _pc_part: `ext["pc"]`, made sound.
    pub(crate) fn pc_part(&mut self) -> &mut Obj {
        let sound = matches!(self.ext.get("pc"), Some(Value::Object(o)) if pj::as_int(o.get("v")) == Some(1));
        if !sound {
            // Pruning also visits this slice while loading state, before pc_configure. Never erase
            // a held profile (including a malformed one) and mistake it for a policy-free first boot.
            let mut repaired = obj([("v", Value::from(1))]);
            if let Some(held) = self.ext.get_mut("pc").and_then(|p| p.get_mut("signer_policy")) {
                repaired.insert("signer_policy".into(), held.take());
            }
            self.ext.insert("pc".into(), Value::Object(repaired));
        }
        let part = self.ext.get_mut("pc").and_then(Value::as_object_mut).expect("ext pc");
        for (key, list) in [("policies", true), ("holds", true), ("kept", false), ("sso", false), ("adds", true), ("docs", false), ("proposals", false), ("suspended", false), ("stale", false), ("lowerings", false), ("maps", true), ("held_stops", false)] {
            let ok = match part.get(key) {
                Some(Value::Array(_)) => list,
                Some(Value::Object(_)) => !list,
                _ => false,
            };
            if !ok {
                part.insert(key.into(), if list { Value::Array(Vec::new()) } else { Value::Object(Obj::new()) });
            }
        }
        if !part.contains_key("signer_policy") {
            part.insert("signer_policy".into(), Value::Null);
        }
        part
    }

    fn pc_list(&mut self, key: &str) -> &mut Vec<Value> {
        self.pc_part().get_mut(key).and_then(Value::as_array_mut).expect("a pc list")
    }

    fn pc_map(&mut self, key: &str) -> &mut Obj {
        self.pc_part().get_mut(key).and_then(Value::as_object_mut).expect("a pc map")
    }

    /// relay.json `legal_holds` (API-1 revision 4 5.1 `retention`).
    pub(crate) fn pc_holds_on(&self) -> bool {
        self.pc.holds
    }

    fn pc_signer_policy(&mut self) -> Option<Obj> {
        self.pc_part().get("signer_policy").and_then(Value::as_object).cloned()
    }

    /// The device precheck reads the same decision as all other listeners.
    pub(crate) fn pc_government_mismatch(&self) -> bool {
        self.pc.profile.blocked()
    }

    /// Any suspension or status time is held (the route gate reads the caller's name only then).
    pub(crate) fn pc_pausing(&mut self) -> bool {
        !self.pc_map("suspended").is_empty() || !self.pc_map("stale").is_empty()
    }

    /// Every principal with a live session.
    fn pc_everyone(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in self.sessions.values() {
            if !out.contains(&s.who.principal) {
                out.push(s.who.principal.clone());
            }
        }
        out
    }

    // ── org policies ──

    pub(crate) fn pc_root(&self) -> Option<Cert> {
        if self.pc.ca_file.is_empty() {
            return None;
        }
        Cert::from_pem(&String::from_utf8_lossy(&read_bytes(Path::new(&self.pc.ca_file))))
    }

    /// The Meet CA as PEM ("" without relay.json `client_ca`): SC-1c's upload route judges signers against it.
    pub(crate) fn pc_ca_pem(&self) -> String {
        if self.pc.ca_file.is_empty() {
            return String::new();
        }
        String::from_utf8_lossy(&read_bytes(Path::new(&self.pc.ca_file))).into_owned()
    }

    /// Every revocation list the relay keeps (relay.json `crl`, the root part and the pushed bundle), as back-to-back
    /// DER: SC-1c's upload route reads revocation from them.
    pub(crate) fn pc_crl_ders(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for path in &self.pc.crl_files {
            for (_, der) in pem_blocks(&read_bytes(path), "X509 CRL") {
                out.extend_from_slice(&der);
            }
        }
        out
    }

    fn pc_root_crl(&self, root: &Cert) -> Option<Crl> {
        for path in &self.pc.crl_files {
            for (_, der) in pem_blocks(&read_bytes(path), "X509 CRL") {
                let Some(crl) = Crl::from_der(&der) else { continue };
                if crl.issuer == root.subject && crl.signature_valid(&root.spki) {
                    return Some(crl);
                }
            }
        }
        None
    }

    /// The root's CRL as PEM ("" when the relay holds none): the SSO hello's `root_crl_pem` (ID-1 section 8).
    fn pc_root_crl_pem(&self) -> String {
        let Some(root) = self.pc_root() else { return String::new() };
        for path in &self.pc.crl_files {
            for (block, der) in pem_blocks(&read_bytes(path), "X509 CRL") {
                let Some(crl) = Crl::from_der(&der) else { continue };
                if crl.issuer == root.subject && crl.signature_valid(&root.spki) {
                    return String::from_utf8_lossy(&block).trim().to_string() + "\n";
                }
            }
        }
        String::new()
    }

    /// _pc_verify_args: (root, signer policy, root CRL, previous intermediate serial) for the policy checks.
    fn pc_verify_args(&mut self) -> R<(Cert, Obj, Option<Crl>, String)> {
        let Some(root) = self.pc_root() else { return Err(E::Unavailable(NO_POLICIES.into())) };
        let Some(signer_policy) = self.pc_signer_policy() else { return forbidden(NO_SIGNER_POLICY) };
        let previous = self.pc.signer.as_ref().and_then(|s| s.snapshot()).map(|s| pj::s(&s, "previous_serial")).unwrap_or_default();
        let crl = self.pc_root_crl(&root);
        Ok((root, signer_policy, crl, previous))
    }

    /// _pc_store: the org policy store; the first time after a start or a new root or signer policy it is rebuilt from
    /// `ext["pc"]` and every policy is verified again. None before the relay knows its root (nothing yet).
    pub(crate) fn pc_store(&mut self) -> Option<&mut op::Store> {
        if self.pc.store.is_none() && !self.pc.ca_file.is_empty() {
            self.pc.store = Some(op::Store::default());
            let wires: Vec<Obj> = self.pc_list("policies").iter().filter_map(Value::as_object).filter(|w| w.get("policy").map(Value::is_object).unwrap_or(false)).cloned().collect();
            if !wires.is_empty() {
                match self.pc_verify_args() {
                    // kept in ext["pc"]; loaded again with the next root or signer policy
                    Err(e) => log_warn(&format!("org policies not loaded: {}", e.message())),
                    Ok((root, signer_policy, crl, previous)) => {
                        let key = |w: &Obj| {
                            let p = w.get("policy").and_then(Value::as_object);
                            let org = p.and_then(|p| p.get("org")).map(pj::py_str).unwrap_or_else(|| "None".into());
                            (org, pc_int(p.and_then(|p| p.get("seq"))))
                        };
                        let mut sorted = wires;
                        sorted.sort_by_key(key);
                        let store = self.pc.store.as_mut().expect("the store");
                        for w in sorted {
                            if let Err(e) = store.accept(&Value::Object(w.clone()), &root, &signer_policy, crl.as_ref(), &previous) {
                                let p = w.get("policy").and_then(Value::as_object);
                                log_warn(&format!("org policy org={} seq={} dropped: {}", kv_of(p.and_then(|p| p.get("org"))), pc_int(p.and_then(|p| p.get("seq"))), policy_words(&e)));
                            }
                        }
                        let kept: Vec<Value> = store.by_hash.values().cloned().map(Value::Object).collect();
                        // ID-1 3.8: then the kept cancels and lowerings, verified again
                        let doc = self.pc_part().get("lowerings").cloned().unwrap_or(Value::Null);
                        let store = self.pc.store.as_mut().expect("the store");
                        for why in store.restore_lowerings(&doc, &root, &signer_policy, crl.as_ref(), &previous, pj::now()) {
                            log_warn(&format!("identity lowering not restored: {why}"));
                        }
                        let lowerings = store.persisted_lowerings();
                        self.pc_part().insert("policies".into(), Value::Array(kept));
                        self.pc_part().insert("lowerings".into(), lowerings);
                    }
                }
            }
        }
        self.pc.store.as_mut()
    }

    /// _pc_terms: the PC-1 terms of the signer policy (empty without one).
    pub(crate) fn pc_terms(&mut self) -> op::SignerTerms {
        self.pc_signer_policy().map(|sp| op::signer_terms(&sp).unwrap_or_default()).unwrap_or_default()
    }

    /// FE-1p 2.1: the org book from the signer policy held and each org's newest policy in the store (expired ones
    /// included).
    pub(crate) fn orgs_book_build(&mut self) -> op::OrgBook {
        let mut book = op::OrgBook { terms: self.pc_terms(), ..Default::default() };
        if let Some(sp) = self.pc_signer_policy() {
            book.signer_policy_sha256 = op::preview_canonical_json(&Value::Object(sp)).map(|b| crate::codec::sha256_hex(&b)).unwrap_or_default();
        }
        let policies: Vec<Obj> = self.pc_store().map(|s| s.newest.values().map(|v| v.policy.clone()).collect()).unwrap_or_default();
        for p in &policies {
            book.hold(p);
        }
        book
    }

    /// API-1 revision 5 4.3: `ext["sso_persons"]` = {org: {provider: {principal: {record, sig, cert_pem}}}}, the
    /// newest SSO-signed person records (`api_subject`), made sound.
    pub(crate) fn sso_persons(&mut self) -> &mut Obj {
        if !matches!(self.ext.get("sso_persons"), Some(Value::Object(_))) {
            self.ext.insert("sso_persons".into(), Value::Object(Obj::new()));
        }
        self.ext.get_mut("sso_persons").and_then(Value::as_object_mut).expect("ext sso_persons")
    }

    /// _pc_current: every org's newest policy that has not expired.
    pub(crate) fn pc_current(&mut self) -> Vec<Obj> {
        let now = pj::now();
        match self.pc_store() {
            None => Vec::new(),
            // ID-1 3.8: a held lowering's policy from its effective_at on
            Some(store) => store.newest.keys().filter_map(|org| store.in_force(org, now)).filter(|p| !op::expired(p, now)).cloned().collect(),
        }
    }

    /// _pc_policy_app: the app entry (plus `org` and `label`) a current policy gives `principal`.
    pub(crate) fn pc_policy_app(&mut self, principal: &str) -> Option<Obj> {
        for policy in self.pc_current() {
            for app in policy.get("apps").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
                if app.get("principal").and_then(Value::as_str) == Some(principal) {
                    return Some(with(app, obj([("org", policy.get("org").cloned().unwrap_or(Value::Null)), ("label", policy.get("label").cloned().unwrap_or(Value::Null))])));
                }
            }
        }
        None
    }

    /// _pc_policy_service: a current policy names `principal` as its app or archive.
    pub(crate) fn pc_policy_service(&mut self, principal: &str) -> bool {
        self.pc_current().iter().any(|p| op::services(p).iter().any(|s| s.principal == principal))
    }

    fn pc_policy_by_hash(&mut self, digest: &str) -> Option<Obj> {
        self.pc_store()?.get_sha256(digest)?.get("policy").and_then(Value::as_object).cloned()
    }

    /// Take a root-signed signer policy (the signer's, or an issuer-PC upload).
    fn pc_set_signer_policy(&mut self, policy: Option<&Value>) -> R<()> {
        let Some(Value::Object(policy)) = policy else { return bad("signer_policy must be the root-signed signer policy") };
        let same = self.pc_part().get("signer_policy").and_then(Value::as_object) == Some(policy);
        if same && self.pc.profile_status == ProfileStatus::Verified {
            return Ok(());
        }
        let Some(root) = self.pc_root() else { return Err(E::Unavailable(NO_POLICIES.into())) };
        if !op::verify_signer_policy(&root, policy) {
            return forbidden(SIGNER_POLICY_BAD);
        }
        // Close before changing any state. Only a verified matching replacement can reopen it.
        let status = ProfileStatus::signed(policy, self.pc.government, self.pc.enclave);
        if status.issue().is_some() {
            self.pc.set_profile(status);
        }
        if !same {
            // Keep even a signed mismatch so restart cannot restore a superseded match.
            log_info(&format!("signer policy taken v={} issued={}", kv_of(policy.get("v")), kv_of(policy.get("issued"))));
            self.pc_part().insert("signer_policy".into(), Value::Object(policy.clone()));
            self.pc.store = None;
            self.pc.ai_maps = None; // and every AI map
            self.pc.maps = None; // and every storage map
            self.pc.capacity = None; // and the capacity policy
            self.dirty = true;
            self.orgs_book_changed(); // FE-1p 2.1: signed orgs follow the new signer policy
        }
        match status {
            ProfileStatus::Enclave => forbidden(if self.pc.enclave { ENCLAVE_OFF } else { ENCLAVE_ON }),
            ProfileStatus::Invalid => forbidden("the signer policy is malformed"),
            ProfileStatus::Mismatch => forbidden(crate::meet_tls::GOV_MISMATCH_WORDS),
            _ => {
                self.pc.set_profile(status);
                Ok(())
            }
        }
    }

    /// _pc_accept: check and store one signed policy: (verified, new). 403 for a refusal (its words), 400 for its
    /// shape. Everyone hears `org_policy` about a new one.
    fn pc_accept(&mut self, wire: Option<&Value>) -> R<(op::Verified, bool)> {
        if self.pc_store().is_none() {
            return Err(E::Unavailable(NO_POLICIES.into()));
        }
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let wire = wire.cloned().unwrap_or(Value::Null);
        let store = self.pc.store.as_mut().expect("the store");
        let known: HashSet<String> = store.by_hash.keys().cloned().collect();
        let v = store.accept(&wire, &root, &signer_policy, crl.as_ref(), &previous).map_err(policy_error)?;
        if known.contains(&v.hash) {
            return Ok((v, false));
        }
        let kept: Vec<Value> = store.by_hash.values().cloned().map(Value::Object).collect();
        self.pc_part().insert("policies".into(), Value::Array(kept));
        // AI-1 2: the org's AI maps are its newest and the one this policy names
        if self.pc.ai_maps.as_ref().is_some_and(|m| m.kept.contains_key(&v.org)) {
            let named = self.ai_named(&v.org);
            if let Some(maps) = self.pc.ai_maps.as_mut() {
                maps.prune(&v.org, &named);
            }
            self.ai_keep_maps();
        }
        // SD-1 13.5: the org's maps are its newest and the one this policy names
        if self.pc.maps.as_ref().is_some_and(|m| m.kept.contains_key(&v.org)) {
            let named = self.sd_named(&v.org);
            if let Some(maps) = self.pc.maps.as_mut() {
                maps.prune(&v.org, &named);
            }
            self.sd_keep();
        }
        self.pc_sync_lowerings();
        self.dirty = true;
        self.orgs_book_changed(); // FE-1p 2.1: labels and sharing rules follow the new policy
        let everyone = self.pc_everyone();
        self.tell(&everyone, &obj([("type", Value::from("org_policy")), ("org", Value::from(v.org.clone())), ("seq", Value::from(v.seq)), ("hash", Value::from(v.hash.clone()))]), None);
        log_info(&format!("org_policy org={} seq={} hash={} signer={}", v.org, v.seq, v.hash, v.signer));
        Ok((v, true))
    }

    // ── AI-1: org AI maps (docs/ai/contract.md 2) ──

    /// _ai_named: `ai.map_sha256` of the org's newest policy ("" when none).
    pub(crate) fn ai_named(&mut self, org: &str) -> String {
        let policy = self.pc_store().and_then(|s| s.newest.get(org)).map(|v| v.policy.clone());
        policy.and_then(|p| p.get("ai").and_then(Value::as_object).map(|a| pj::s(a, "map_sha256"))).unwrap_or_default()
    }

    /// _ai_maps: the AI map store; rebuilt from `ext["ai"]["maps"]` (by org and seq) the first time after a start
    /// or a new root or signer policy. None before the relay knows its root.
    pub(crate) fn ai_maps(&mut self) -> Option<&mut op::AiMapStore> {
        if self.pc.ai_maps.is_none() && !self.pc.ca_file.is_empty() {
            self.pc.ai_maps = Some(op::AiMapStore::default());
            let wires: Vec<Obj> = self.ext.get("ai").and_then(|a| a.get("maps")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).cloned().collect();
            if !wires.is_empty() {
                match self.pc_verify_args() {
                    Err(e) => log_warn(&format!("AI maps not loaded: {}", e.message())),
                    Ok((root, signer_policy, crl, previous)) => {
                        let key = |w: &Obj| {
                            let m = w.get("map").and_then(Value::as_object);
                            (m.map(|m| pj::text_of(m, "org")).unwrap_or_default(), pc_int(m.and_then(|m| m.get("seq"))))
                        };
                        let mut sorted = wires;
                        sorted.sort_by_key(key);
                        let mut named: HashMap<String, String> = HashMap::new();
                        for w in &sorted {
                            let org = key(w).0;
                            if !named.contains_key(&org) {
                                let digest = self.ai_named(&org);
                                named.insert(org, digest);
                            }
                        }
                        let now = pj::now();
                        let maps = self.pc.ai_maps.as_mut().expect("the AI maps");
                        for w in sorted {
                            let digest = named.get(&key(&w).0).cloned().unwrap_or_default();
                            if let Err(e) = maps.accept_at(&Value::Object(w), &root, &signer_policy, crl.as_ref(), &previous, now, &digest) {
                                log_warn(&format!("org AI map dropped: {}", policy_words(&e)));
                            }
                        }
                    }
                }
            }
        }
        self.pc.ai_maps.as_mut()
    }

    /// The AI maps were loaded since the last start or new root or signer policy.
    pub(crate) fn pc_ai_maps_loaded(&self) -> bool {
        self.pc.ai_maps.is_some()
    }

    /// _ai_policy_gates (AI-1 1.3 and 1.5) before a policy is stored: 409 with the contract's words while the relay's
    /// minimum apps are older than AI-1a, or when the organization's size (the license `edition`; None: no license,
    /// a big organization) needs an archive or reviewers the policy lacks.
    pub(crate) fn ai_policy_gates(&self, policy: Option<&Value>, edition: Option<&str>) -> R<()> {
        let mins = self.pc.minimums.as_ref().map(|f| f()).unwrap_or_default();
        op::ai_gate(policy, &mins).map_err(E::Conflict)?;
        if let Some(p) = policy.and_then(Value::as_object) {
            op::ai_edition_gate(p, edition).map_err(E::Conflict)?;
        }
        op::api_app_gate(policy, &mins).map_err(E::Conflict)?; // API-1c 2.3
        op::local_mcp_gate(policy, &mins).map_err(E::Conflict)?; // API-1c 10.6
        Ok(())
    }

    /// `ext["ai"]["maps"]` = the kept maps.
    fn ai_keep_maps(&mut self) {
        let kept = self.pc.ai_maps.as_ref().map(op::AiMapStore::persisted).unwrap_or_default();
        self.ai_part().insert("maps".into(), Value::Array(kept));
        self.dirty = true;
    }

    /// _ai_accept: check and keep one signed AI map (403 for a refusal, 400 for its shape).
    pub(crate) fn ai_accept(&mut self, wire: Option<&Value>) -> R<op::VerifiedAiMap> {
        if self.ai_maps().is_none() {
            return Err(E::Unavailable(NO_POLICIES.into()));
        }
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let wire = wire.cloned().unwrap_or(Value::Null);
        let org = wire.get("map").and_then(|m| m.get("org")).and_then(Value::as_str).unwrap_or_default().to_string();
        let named = self.ai_named(&org);
        let maps = self.pc.ai_maps.as_mut().expect("the AI maps");
        let vm = maps.accept_at(&wire, &root, &signer_policy, crl.as_ref(), &previous, pj::now(), &named).map_err(policy_error)?;
        self.ai_keep_maps();
        log_info(&format!("org_ai org={} seq={} hash={} signer={}", vm.org, vm.seq, vm.hash, vm.signer));
        Ok(vm)
    }

    // ── API-1: org api maps (docs/api/contract.md 2.4) ──

    /// The api map store, loaded from the state folder the first time.
    pub(crate) fn api_maps(&mut self) -> &mut crate::api_map::ApiMapStore {
        let dir = self.pc.state_dir.clone();
        self.pc.api_maps.get_or_insert_with(|| crate::api_map::ApiMapStore::load(dir.as_deref()))
    }

    /// _api_accept: verify, check against the org's newest policy and the edition, fold and pin one signed api map.
    pub(crate) fn api_accept(&mut self, wire: Option<&Value>, edition: Option<crate::api_map::Edition>) -> R<crate::api_map::AcceptOutcome> {
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let wire = wire.cloned().unwrap_or(Value::Null);
        let org = wire.get("map").and_then(|m| m.get("org")).and_then(Value::as_str).unwrap_or_default().to_string();
        let policy = self.pc_store().and_then(|s| s.newest.get(&org)).map(|v| v.policy.clone());
        let trust = crate::api_map::ApiTrust { root: &root, signer_policy: &signer_policy, root_crl: crl.as_ref(), previous_serial: &previous };
        self.api_maps().accept(&wire, &trust, pj::now() as i64, policy.as_ref(), edition).map_err(api_error)
    }

    /// API-1 3.3: the effective end of a Meet certificate of `kind` (from `cert_kind`) for `principal` with SAN org
    /// URIs `orgs`: `not_after` plus the smallest grace among the orgs that bind it (app, archive and SSO: its org
    /// URIs; a connector: the org the bridge configuration gives its principal; a person: every org whose newest
    /// policy's `domains` hold its email domain, plus its `organizations` org). No org, or another kind: `not_after`.
    pub(crate) fn api_cert_end(&mut self, kind: &str, principal: &str, orgs: &[String], not_after: i64, now: i64) -> i64 {
        let Some((grace_kind, bound)) = self.api_cert_orgs(kind, principal, orgs) else { return not_after };
        let maps = self.api_maps();
        let hours: Vec<Option<u32>> = bound.iter().map(|o| maps.grace_hours(o, grace_kind, now)).collect();
        crate::api_map::effective_end(not_after, &hours)
    }

    /// API-1 3.3: the grace kind and the sorted orgs that bind a Meet certificate (see `api_cert_end`); None for a
    /// kind no grace applies to.
    pub(crate) fn api_cert_orgs(&mut self, kind: &str, principal: &str, orgs: &[String]) -> Option<(&'static str, Vec<String>)> {
        // FE-1p 2.3: the effective org (a typed label until it is resolved)
        let relay_org = || Some(self.effective_org_id(principal)).filter(|s| !s.is_empty());
        let (grace_kind, mut bound): (&'static str, Vec<String>) = match kind {
            "app" | "archive" | "sso" => ("app", orgs.to_vec()),
            "connector" => ("connector", relay_org().into_iter().collect()),
            "person" => {
                let mut bound: Vec<String> = relay_org().into_iter().collect();
                let domain = principal.rsplit_once('@').map(|(_, d)| d.to_lowercase()).unwrap_or_default();
                if !domain.is_empty() {
                    if let Some(store) = self.pc_store() {
                        let covers = |p: &Obj| p.get("domains").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).any(|d| d.eq_ignore_ascii_case(&domain));
                        bound.extend(store.newest.iter().filter(|(_, v)| covers(&v.policy)).map(|(o, _)| o.clone()));
                    }
                }
                ("person", bound)
            }
            _ => return None,
        };
        bound.sort();
        bound.dedup();
        Some((grace_kind, bound))
    }

    /// The AI map the org's current policy names (the one devices and the gateway use), if the relay holds it.
    pub(crate) fn ai_current_map(&mut self, org: &str) -> Option<Obj> {
        let named = self.ai_named(org);
        if named.is_empty() {
            return None;
        }
        self.ai_maps()?.get(org, &named).and_then(|v| v.wire.get("map")).and_then(Value::as_object).cloned()
    }

    /// _pc_hello: what `/v1/hello` adds: the signer policy, every org's newest policy, whether legal holds are on,
    /// whether this relay is an enclave, and (AI-1 7.6) that it keeps AI history.
    // ── SD-1: org storage maps (docs/storage/contract.md 13.5) ──

    /// _sd_named: `storage.map_sha256` of the org's newest policy ("" when none).
    fn sd_named(&mut self, org: &str) -> String {
        let policy = self.pc_store().and_then(|s| s.newest.get(org)).map(|v| v.policy.clone());
        policy.and_then(|p| p.get("storage").and_then(Value::as_object).map(|s| pj::s(s, "map_sha256"))).unwrap_or_default()
    }

    /// _sd_maps: the storage map store; the first time after a start or a new root or signer policy it is rebuilt from
    /// `ext["pc"]["maps"]` (by org and seq) and every map is verified again. None before the relay knows its root.
    fn sd_maps(&mut self) -> Option<&mut op::MapStore> {
        if self.pc.maps.is_none() && !self.pc.ca_file.is_empty() {
            self.pc.maps = Some(op::MapStore::default());
            let wires: Vec<Obj> = self.pc_list("maps").iter().filter_map(Value::as_object).cloned().collect();
            if !wires.is_empty() {
                match self.pc_verify_args() {
                    // kept in ext["pc"]; loaded again with the next root or signer policy
                    Err(e) => log_warn(&format!("storage maps not loaded: {}", e.message())),
                    Ok((root, signer_policy, crl, previous)) => {
                        let key = |w: &Obj| {
                            let m = w.get("map").and_then(Value::as_object);
                            (m.map(|m| pj::text_of(m, "org")).unwrap_or_default(), pc_int(m.and_then(|m| m.get("seq"))))
                        };
                        let mut sorted = wires;
                        sorted.sort_by_key(key);
                        let mut named: HashMap<String, String> = HashMap::new();
                        for w in &sorted {
                            let org = key(w).0;
                            if !named.contains_key(&org) {
                                let digest = self.sd_named(&org);
                                named.insert(org, digest);
                            }
                        }
                        let now = pj::now();
                        let maps = self.pc.maps.as_mut().expect("the maps");
                        for w in sorted {
                            let org = key(&w).0;
                            let digest = named.get(&org).cloned().unwrap_or_default();
                            if let Err(e) = maps.accept_at(&Value::Object(w), &root, &signer_policy, crl.as_ref(), &previous, now, &digest) {
                                log_warn(&format!("org storage map dropped: {}", policy_words(&e)));
                            }
                        }
                    }
                }
            }
        }
        self.pc.maps.as_mut()
    }

    /// _sd_keep: `ext["pc"]["maps"]` = the kept maps.
    fn sd_keep(&mut self) {
        let kept = self.pc.maps.as_ref().map(op::MapStore::persisted).unwrap_or_default();
        self.pc_part().insert("maps".into(), Value::Array(kept));
        self.dirty = true;
    }

    /// _sd_accept: check and keep one signed storage map: 403 for a refusal (its words: the signature, the org, a seq
    /// not above the newest unless the org's policy names that map), 400 for its shape.
    fn sd_accept(&mut self, wire: Option<&Value>) -> R<op::VerifiedMap> {
        if self.sd_maps().is_none() {
            return Err(E::Unavailable(NO_POLICIES.into()));
        }
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let wire = wire.cloned().unwrap_or(Value::Null);
        let org = wire.get("map").and_then(|m| m.get("org")).and_then(Value::as_str).unwrap_or_default().to_string();
        let named = self.sd_named(&org);
        let maps = self.pc.maps.as_mut().expect("the maps");
        let vm = maps.accept_at(&wire, &root, &signer_policy, crl.as_ref(), &previous, pj::now(), &named).map_err(policy_error)?;
        self.sd_keep();
        log_info(&format!("org_storage org={} seq={} hash={} signer={}", vm.org, vm.seq, vm.hash, vm.signer));
        Ok(vm)
    }

    // ── SC-1d: the capacity policy (contract SC-1 2.4) ──

    /// The capacity policy store; the first time after a start or a new root or signer policy it is rebuilt from
    /// `ext["pc"]["capacity"]` and the policy verified again (not against the license: the console shows a license that
    /// no longer fits). None before the relay knows its root.
    fn cp_store(&mut self) -> Option<&mut crate::capacity_policy::Store> {
        if self.pc.capacity.is_none() && !self.pc.ca_file.is_empty() {
            self.pc.capacity = Some(crate::capacity_policy::Store::default());
            // present only once a policy was taken (state.json stays the Python relay's until then)
            let held = self.pc_part().get("capacity").and_then(Value::as_array).and_then(|a| a.last()).cloned();
            if let Some(wire) = held {
                match self.pc_verify_args() {
                    Err(e) => log_warn(&format!("capacity policy not loaded: {}", e.message())),
                    Ok((root, signer_policy, crl, previous)) => {
                        let store = self.pc.capacity.as_mut().expect("the store");
                        if let Err(e) = store.accept(&wire, &root, &signer_policy, crl.as_ref(), &previous, pj::now(), None) {
                            log_warn(&format!("capacity policy dropped: {}", policy_words(&e)));
                        }
                    }
                }
            }
        }
        self.pc.capacity.as_mut()
    }

    /// Check and keep a signed capacity policy (6: within the license's `relays` and edition): 403 for a refusal (its
    /// words), 400 for its shape.
    pub(crate) fn cp_accept(&mut self, wire: Option<&Value>, relays: i64, edition: Option<&str>) -> R<crate::capacity_policy::Verified> {
        if self.cp_store().is_none() {
            return Err(E::Unavailable(NO_POLICIES.into()));
        }
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let wire = wire.cloned().unwrap_or(Value::Null);
        let store = self.pc.capacity.as_mut().expect("the store");
        let (v, new) = store.accept(&wire, &root, &signer_policy, crl.as_ref(), &previous, pj::now(), Some((relays, edition))).map_err(policy_error)?;
        if new {
            self.pc_part().insert("capacity".into(), Value::Array(vec![Value::Object(v.wire.clone())]));
            self.dirty = true;
            log_info(&format!("capacity_policy org={} issued={} hash={} signer={}", v.policy.org, v.policy.issued, v.hash, v.signer));
        }
        Ok(v)
    }

    /// The capacity policy in force (none once it expired).
    pub(crate) fn cp_current(&mut self, now: f64) -> Option<crate::capacity_policy::Policy> {
        self.cp_store().and_then(|s| s.current(now)).map(|v| v.policy.clone())
    }

    /// The held capacity policy, expired or not (the console shows it).
    pub(crate) fn cp_held(&mut self) -> Option<crate::capacity_policy::Verified> {
        self.cp_store().and_then(|s| s.held.clone())
    }

    /// Unit tests: hold this verified capacity policy.
    #[cfg(test)]
    pub(crate) fn cp_test_hold(&mut self, v: crate::capacity_policy::Verified) {
        self.pc.capacity = Some(crate::capacity_policy::Store { held: Some(v) });
    }

    /// _pc_hello: what `/v1/hello` adds: the signer policy, every org's newest policy, whether legal holds are on, and
    /// whether this relay is an enclave.
    pub(crate) fn pc_hello(&mut self) -> Obj {
        let policies = self.pc_store().map(|s| s.current()).unwrap_or_default();
        let signer_policy = self.pc_part().get("signer_policy").cloned().unwrap_or(Value::Null);
        obj([
            ("signer_policy", signer_policy),
            ("org_policies", Value::Array(policies)),
            ("holds", Value::Bool(self.pc.holds)),
            ("enclave", Value::Bool(self.pc.enclave)),
            ("capabilities", capabilities()),
            ("ai_history", Value::Bool(true)),
        ])
    }

    // ── ID-1: pending lowerings, suspensions and stale status ──

    /// `_id_keep`: `ext["pc"]` follows the store (its policies, and its held lowerings and cancels).
    fn pc_sync_lowerings(&mut self) {
        let Some(store) = self.pc.store.as_ref() else { return };
        let kept: Vec<Value> = store.by_hash.values().cloned().map(Value::Object).collect();
        let lowerings = store.persisted_lowerings();
        self.pc_part().insert("policies".into(), Value::Array(kept));
        self.pc_part().insert("lowerings".into(), lowerings);
        self.dirty = true;
    }

    /// `_id_refusal`: the 6.9 words that refuse `principal` now (None when nothing does). An unreadable `stale_at`
    /// counts as 0, so the person stays paused.
    pub(crate) fn pc_paused(&mut self, principal: &str, now: f64) -> Option<String> {
        if self.pc_map("suspended").contains_key(principal) {
            return Some(SUSPENDED.into());
        }
        let row = self.pc_map("stale").get(principal).cloned()?;
        let row = row.as_object().cloned().unwrap_or_default();
        let at = pc_int(row.get("stale_at"));
        if now <= at as f64 {
            return None;
        }
        let terms = self.pc_terms();
        let kind = terms.provider(&pj::text_of(&row, "org"), &pj::text_of(&row, "provider")).map(|p| p.kind.clone()).unwrap_or_default();
        let name = idp_name(&kind);
        Some(format!("Lucid could not confirm your account with {name} since {}. Access paused; it resumes when {name} answers.", id_when(at)))
    }

    /// `_id_audit`: the 6.9 audit event of a refusal, at most once per principal every 10 minutes.
    fn pc_id_audit(&mut self, principal: &str, words: &str) {
        let event = if words == SUSPENDED { "sso_suspended" } else { "sso_status_stale" };
        let mono = pj::mono();
        let key = (principal.to_string(), event.to_string());
        if self.pc.id_refused.get(&key).is_some_and(|t| mono - t < AUDIT_EVERY) {
            return;
        }
        self.pc.id_refused.insert(key, mono);
        log_info(&format!("audit event={event} principal={principal}"));
    }

    /// `_id_close`: ends every room seat, presence session and web port session of the person `principal` (its
    /// app and web certificates alike); how many.
    fn pc_close_principal(&mut self, principal: &str, why: &str) -> usize {
        let theirs = |w: &Identity| w.principal == principal && matches!(w.kind.as_str(), "person" | "web");
        let peers: Vec<String> = self.peers.values().filter(|p| theirs(&p.who)).map(|p| p.peer_id.clone()).collect();
        let sessions: Vec<String> = self.sessions.values().filter(|s| theirs(&s.who)).map(|s| s.session_id.clone()).collect();
        let count = peers.len() + sessions.len() + self.wa_drop_where(theirs);
        for id in peers {
            self.drop_peer(&id, why, true, true, "");
        }
        for id in sessions {
            self.end_session(&id, why, true);
        }
        count
    }

    /// `_id_sweep`: a person whose suspension or stale status refuses them loses their open sessions, with no SSO
    /// service involved (2.11); a held lowering reaching `effective_at` is told once.
    pub(crate) fn pc_id_sweep(&mut self, now: f64) {
        if !self.pc_map("suspended").is_empty() || !self.pc_map("stale").is_empty() {
            let mut live: Vec<String> = self.peers.values().map(|p| p.who.principal.clone()).chain(self.sessions.values().map(|s| s.who.principal.clone())).chain(self.wa_principals()).collect();
            live.sort();
            live.dedup();
            for principal in live {
                if !self.pc_map("suspended").contains_key(&principal) && !self.pc_map("stale").contains_key(&principal) {
                    continue;
                }
                let Some(words) = self.pc_paused(&principal, now) else { continue };
                let why = if words == SUSPENDED { "suspended" } else { "stale" };
                let dropped = self.pc_close_principal(&principal, why);
                if dropped > 0 {
                    log_info(&format!("identity_paused principal={principal} why={why} dropped={dropped}"));
                    self.pc_id_audit(&principal, &words);
                }
            }
        }
        let due: Vec<(String, i64, i64, String)> = match self.pc.store.as_ref() {
            None => Vec::new(),
            Some(store) => store.pending().filter(|(_, v)| now >= v.effective_at as f64 && !self.pc.id_applied.contains(&v.hash)).map(|(o, v)| (o.clone(), v.next_seq, v.effective_at, v.hash.clone())).collect(),
        };
        for (org, next_seq, effective_at, hash) in due {
            self.pc.id_applied.insert(hash);
            log_info(&format!("identity_lowering org={org} next_seq={next_seq} state=applied"));
            let everyone = self.pc_everyone();
            self.tell(&everyone, &obj([("type", Value::from("org_lowering")), ("org", Value::from(org)), ("state", Value::from("applied")), ("next_seq", Value::from(next_seq)), ("effective_at", Value::from(effective_at))]), None);
        }
    }

    /// `_id_registered`: the registry entry naming the calling SSO service's certificate for `(org, provider)`; 403
    /// with `words` otherwise.
    fn pc_registered(&mut self, who: &Identity, org: &str, provider: &str, words: &str) -> R<op::IdentityProvider> {
        if who.kind != "sso" {
            return forbidden(SSO_ONLY);
        }
        let terms = self.pc_terms();
        match terms.provider(org, provider) {
            Some(p) if who.orgs.iter().any(|o| o == org) && !who.serial.is_empty() && m::serial(&p.sso_serial) == m::serial(&who.serial) => Ok(p.clone()),
            _ => forbidden(words),
        }
    }

    /// `_id_org_admin`: the caller is in `org`'s root-signed `org_admins`.
    fn pc_org_admin(&mut self, who: &Identity, org: &str) -> R<()> {
        let terms = self.pc_terms();
        if !org.is_empty() && terms.org_admins.get(org).is_some_and(|l| l.contains(&who.principal)) {
            Ok(())
        } else {
            forbidden(ORG_ADMINS_ONLY)
        }
    }

    /// `_id_accept`: a signed lowering or its cancel through the store's own branch; everyone hears `org_lowering`
    /// when the held lowering of an org changes. 403 with the store's words for a refusal.
    fn pc_id_accept(&mut self, wire: Option<&Value>) -> R<IdAccepted> {
        let wire = wire.cloned().unwrap_or(Value::Null);
        if !op::is_lowering_wire(&wire) {
            return bad(LOWERING_GONE);
        }
        if self.pc_store().is_none() {
            return Err(E::Unavailable(NO_POLICIES.into()));
        }
        let (root, signer_policy, crl, previous) = self.pc_verify_args()?;
        let store = self.pc.store.as_mut().expect("the store");
        let before: Vec<(String, String)> = store.pending().map(|(o, v)| (o.clone(), v.hash.clone())).collect();
        let now = pj::now();
        let canceled = wire.get("lowering").is_none();
        let accepted = if canceled {
            let c = store.cancel_lowering_at(&wire, &root, &signer_policy, crl.as_ref(), &previous, now).map_err(policy_error)?;
            IdAccepted { org: c.org, base_seq: c.base_seq, next_seq: c.next_seq, effective_at: 0, hash: c.lowering_sha256, wire: c.wire }
        } else {
            let l = store.accept_lowering_at(&wire, &root, &signer_policy, crl.as_ref(), &previous, now).map_err(policy_error)?;
            IdAccepted { org: l.org, base_seq: l.base_seq, next_seq: l.next_seq, effective_at: l.effective_at, hash: l.hash, wire: l.wire }
        };
        let after: Vec<(String, String)> = store.pending().map(|(o, v)| (o.clone(), v.hash.clone())).collect();
        if after != before {
            let held_at = store.pending().find(|(o, _)| **o == accepted.org).map(|(_, v)| v.effective_at);
            self.pc_sync_lowerings();
            let state = if canceled { "canceled" } else { "pending" };
            let effective_at = if canceled { 0 } else { held_at.unwrap_or(0) };
            let everyone = self.pc_everyone();
            self.tell(&everyone, &obj([("type", Value::from("org_lowering")), ("org", Value::from(accepted.org.clone())), ("state", Value::from(state)), ("next_seq", Value::from(accepted.next_seq)), ("effective_at", Value::from(effective_at))]), None);
            log_info(&format!("identity_lowering org={} next_seq={} state={state}", accepted.org, accepted.next_seq));
        }
        Ok(accepted)
    }

    // ── app and archive sessions ──

    /// _pc_linked: the mentions apps linked to a conversation, replayed from its log.
    fn pc_linked(&mut self, cid: &str) -> Vec<String> {
        let mut linked: Vec<String> = Vec::new();
        for e in self.ce_log(cid).iter().filter_map(Value::as_object) {
            let named = strings(e.get("who"));
            match pj::text_of(e, "op").as_str() {
                "link_app" => {
                    for p in named {
                        if !linked.contains(&p) {
                            linked.push(p);
                        }
                    }
                }
                "unlink_app" | "remove" => linked.retain(|p| !named.contains(p)),
                _ => {}
            }
        }
        linked
    }

    /// _pc_linked_reader: a linked (mentions) app may read only the member log of a conversation that links it.
    pub(crate) fn pc_linked_reader(&mut self, cid: &str, who: &Identity) -> bool {
        who.kind == "app" && self.pc_linked(cid).contains(&who.principal)
    }

    /// _pc_service_member: a service reads only its member conversations, and a linked app only the log (404
    /// otherwise, as for a stranger).
    pub(crate) fn pc_service_member(&mut self, cid: &str, who: &Identity, log_only: bool) -> R<()> {
        if !who.is_service() || channels::members_of(self.channel(cid)).contains(&who.principal) {
            return Ok(());
        }
        if log_only && self.pc_linked_reader(cid, who) {
            return Ok(());
        }
        Err(E::NotFound(channels::NO_CHANNEL.into()))
    }

    // ── member-log ops (CE-1 revision 6) ──

    /// _pc_clients_ready: the relay's minimums are at the PC-1 releases of the Hub and iPhone.
    fn pc_clients_ready(&self) -> bool {
        let mins = self.pc.minimums.as_ref().map(|f| f()).unwrap_or_default();
        PC1_CLIENTS.iter().all(|(app, least)| mins.get(*app).and_then(Value::as_str).map(|v| m::version_key(v) >= m::version_key(least)).unwrap_or(false))
    }

    fn pc_gate(&self, services: &[String]) -> R<()> {
        if !services.is_empty() && !self.pc_clients_ready() {
            return Err(E::Conflict(UPDATE_APPS.into()));
        }
        Ok(())
    }

    /// _pc_check_add: an `add` (or a create) names people, or apps an org's current policy lists to read every
    /// message; never an archive; no service ever `join`s. Service entries wait for the PC-1 minimums (409).
    pub(crate) fn pc_check_add(&mut self, people: &[String], op_name: &str) -> R<()> {
        let services: Vec<String> = people.iter().filter(|p| !service_kind(p).is_empty()).cloned().collect();
        if services.is_empty() {
            return Ok(());
        }
        if op_name == "join" {
            return forbidden(NO_SERVICE_JOIN);
        }
        for p in &services {
            if service_kind(p) == "archive" {
                return bad(ADD_NAMES);
            }
            let Some(app) = self.pc_policy_app(p) else { return forbidden(format!("{p} is not an app in a current organization policy")) };
            if pj::text_of(&app, "type") == "ai" {
                return forbidden(super::ai::AI_APP_NEVER); // AI-1 6.1
            }
            if pj::text_of(&app, "scope") != "all" && pj::text_of(&app, "type") == "bot" {
                return bad(LINK_MENTIONS);
            }
        }
        self.pc_gate(&services)
    }

    fn pc_members_people(&self, cid: &str) -> Vec<String> {
        channels::members_of(self.channel(cid)).into_iter().filter(|p| service_kind(p).is_empty()).collect()
    }

    /// _pc_log_op: check and apply `archive`, `unarchive`, `link_app`, `unlink_app` (any member) or a service's own
    /// `leave`. The archive is a member from its `archive` entry to its `unarchive`; linked apps are replayed from the
    /// log.
    pub(crate) fn pc_log_op(&mut self, cid: &str, who: &Identity, e: Obj) -> R<()> {
        let op_name = pj::text_of(&e, "op");
        let people = strings(e.get("who"));
        let what = if POLICY_OPS.contains(&op_name.as_str()) {
            "archive"
        } else if op_name == "leave" {
            "service"
        } else {
            "app"
        };
        if people.len() != 1 {
            return bad(format!("a {op_name} entry names one {what}"));
        }
        let target = people[0].clone();
        let kind = service_kind(&target);
        if op_name == "leave" {
            if !who.is_service() {
                return bad(LEAVE_ROUTE);
            }
            if target != who.principal {
                return forbidden(LEAVE_SELF);
            }
            self.pc_member_change(cid, who, e, &target, false, "left");
            return Ok(());
        }
        if POLICY_OPS.contains(&op_name.as_str()) {
            if kind != "archive" {
                return bad(NOT_ARCHIVE);
            }
            let digest = pj::text_of(&e, "policy");
            let Some(policy) = self.pc_policy_by_hash(&digest) else { return Err(E::NotFound(NO_POLICY.into())) };
            if op_name == "archive" {
                self.pc_archive_ok(cid, who, &digest, &target, &policy)?;
                self.pc_gate(std::slice::from_ref(&target))?;
                self.pc_member_change(cid, who, e, &target, true, "invited");
            } else {
                self.pc_unarchive_ok(cid, &digest, &target, &policy)?;
                self.pc_member_change(cid, who, e, &target, false, "removed");
            }
            return Ok(());
        }
        if kind != "app" {
            return bad(ADD_NAMES);
        }
        let linked = self.pc_linked(cid);
        if op_name == "link_app" {
            let Some(app) = self.pc_policy_app(&target) else { return forbidden(format!("{target} is not an app in a current organization policy")) };
            if pj::text_of(&app, "type") == "ai" {
                return forbidden(super::ai::AI_APP_NEVER); // AI-1 6.1
            }
            if pj::text_of(&app, "type") == op::API_APP_TYPE {
                return bad(API_NO_LINK); // API-1c 2.3
            }
            if pj::text_of(&app, "scope") != "mentions" {
                return bad(ADD_ALL);
            }
            if channels::members_of(self.channel(cid)).contains(&target) || linked.contains(&target) {
                return Err(E::Conflict(APP_THERE.into()));
            }
            self.pc_gate(std::slice::from_ref(&target))?;
        } else if !linked.contains(&target) {
            return bad(APP_NOT_LINKED);
        }
        self.ce_keep(cid, e);
        let log_seq = self.ce_log(cid).len();
        self.tell(std::slice::from_ref(&target), &obj([("type", Value::from("chat_log")), ("channel", Value::from(cid)), ("log_seq", Value::from(log_seq))]), None);
        Ok(())
    }

    fn pc_archive_ok(&mut self, cid: &str, who: &Identity, digest: &str, target: &str, policy: &Obj) -> R<()> {
        let archive = policy.get("archive").and_then(Value::as_object);
        if archive.and_then(|a| a.get("principal")).and_then(Value::as_str) != Some(target) {
            return bad(ARCHIVE_POLICY);
        }
        let label = pj::s(policy, "label");
        let org = pj::text_of(policy, "org");
        let newest = self.pc_store().and_then(|s| s.newest.get(&org)).map(|v| v.hash.clone());
        if newest.as_deref() != Some(digest) || op::expired(policy, pj::now()) {
            return Err(E::Conflict(format!("that is not {label}'s newest policy; fetch it and sign again")));
        }
        if !op::covers(policy, &who.principal) {
            return forbidden(format!("only a member covered by {label}'s policy adds its archive"));
        }
        if channels::members_of(self.channel(cid)).iter().any(|p| p == target) {
            return Err(E::Conflict(ARCHIVE_THERE.into()));
        }
        Ok(())
    }

    /// _pc_unarchive_ok: allowed when no covered member remains (`policy` = the one the archive was added under), or
    /// with a higher-`seq` policy of that org without an archive.
    fn pc_unarchive_ok(&mut self, cid: &str, digest: &str, target: &str, policy: &Obj) -> R<()> {
        if !channels::members_of(self.channel(cid)).iter().any(|p| p == target) {
            return bad(ARCHIVE_NOT_THERE);
        }
        let mut added = String::new();
        for entry in self.ce_log(cid).iter().filter_map(Value::as_object) {
            if pj::text_of(entry, "op") == "archive" && strings(entry.get("who")) == [target] {
                added = pj::s(entry, "policy");
            }
        }
        let label = pj::s(policy, "label");
        if digest == added {
            if self.pc_members_people(cid).iter().any(|p| op::covers(policy, p)) {
                return forbidden(format!("a member covered by {label}'s policy is still here"));
            }
            return Ok(());
        }
        let before = if added.is_empty() { None } else { self.pc_policy_by_hash(&added) };
        let refused = match &before {
            None => true,
            Some(b) => policy.get("org") != b.get("org") || pc_int(policy.get("seq")) <= pc_int(b.get("seq")) || pj::truthy(policy.get("archive")),
        };
        if refused {
            return forbidden(format!("that policy does not turn {label}'s archive off"));
        }
        Ok(())
    }

    /// _pc_member_change: a service comes into (`archive`) or leaves (`unarchive`, its `leave`) the relay's member list
    /// of the conversation, with its entry; everyone in it hears `channel`.
    fn pc_member_change(&mut self, cid: &str, who: &Identity, e: Obj, target: &str, joining: bool, why: &str) {
        let mut members = channels::members_of(self.channel(cid));
        let mut told = members.clone();
        if joining {
            members.push(target.to_string());
            self.channel_mut(cid).insert("members".into(), string_list(&members));
            let last = self.last_ts(cid);
            self.mark_read(&[target.to_string()], cid, last);
            told = members;
        } else {
            members.retain(|p| p != target);
            if let Some(marks) = self.channel_read.get_mut(target).and_then(Value::as_object_mut) {
                marks.shift_remove(cid);
            }
            let ch = self.channel_mut(cid);
            ch.insert("members".into(), string_list(&members));
            if members.is_empty() && pj::text_of(ch, "kind") != "public" && !pj::truthy(ch.get("archived")) {
                ch.insert("archived".into(), f(pj::now()));
            }
        }
        self.ce_keep(cid, e);
        self.dirty = true;
        let view = self.channel(cid).cloned().unwrap_or_default();
        self.tell(&told, &obj([("type", Value::from("channel")), ("why", Value::from(why)), ("channel", Value::Object(view)), ("by", Value::from(who.principal.clone()))]), None);
        self.bridge_recheck("relay", Some(cid), None);
    }

    // ── the DM device set and call chat ──

    /// _pc_wrap_in_conv: both ends of a wrap are in `cid`: call chat never has a service; a DM's device set also has
    /// the archive of every policy in `pols` that covers one of the two.
    pub(crate) fn pc_wrap_in_conv(&mut self, cid: &str, sender: &str, to: &Obj, pols: &[String]) -> R<()> {
        let target = pj::text_of(to, "principal");
        let kind = service_kind(&target);
        let scope = cid.split_once(':').map(|(s, _)| s).unwrap_or(cid);
        if self.ai_is_ai_app(&target) || self.ai_is_ai_app(sender) {
            return forbidden(super::ai::AI_APP_NEVER); // AI-1 6.1
        }
        if scope == "ai" {
            return self.ai_wrap_ok(cid, sender, to, pols); // AI-1 7.1
        }
        if scope == "room" && (!kind.is_empty() || !service_kind(sender).is_empty()) {
            return forbidden(NO_ROOM_SERVICES);
        }
        if scope == "dm" {
            if !pols.is_empty() {
                let unknown = match self.pc_store() {
                    None => true,
                    Some(store) => pols.iter().any(|h| store.get_sha256(h).is_none()),
                };
                if unknown {
                    return bad(POLS_UNKNOWN);
                }
            }
            if kind == "archive" {
                if !self.pc_dm_archive(cid, sender, to, pols) {
                    return forbidden(ce::NOT_IN);
                }
                return Ok(());
            }
        }
        self.ce_in_conv(cid, sender, &target)
    }

    fn pc_dm_archive(&mut self, cid: &str, sender: &str, to: &Obj, pols: &[String]) -> bool {
        let mut candidates: Vec<String> = self.directory.keys().cloned().collect();
        candidates.push(sender.to_string());
        for policy in self.pc_current() {
            candidates.extend(op::services(&policy).into_iter().map(|s| s.principal));
        }
        candidates.sort();
        candidates.dedup();
        for digest in pols {
            let Some(policy) = self.pc_policy_by_hash(digest) else { continue };
            let archive = policy.get("archive").and_then(Value::as_object).cloned().unwrap_or_default();
            if archive.get("principal") != to.get("principal") || archive.get("device") != to.get("device") {
                continue;
            }
            for other in &candidates {
                if cid == ce::dm_cid(sender, other) && (op::covers(&policy, sender) || op::covers(&policy, other)) {
                    return true;
                }
            }
        }
        false
    }

    /// _pc_dm_peer: the directory entry of a DM's other side that is not a person: an app of a current policy (a
    /// person's own DM with an app). Never an archive; an app takes part only in DMs with people.
    pub(crate) fn pc_dm_peer(&mut self, who: &Identity, other: &str) -> R<Option<Obj>> {
        let kind = service_kind(other);
        if kind == "archive" {
            return forbidden(NO_ARCHIVE_DM);
        }
        if self.ai_is_ai_app(other) || self.ai_is_ai_app(&who.principal) {
            return forbidden(super::ai::AI_APP_NEVER); // AI-1 6.1
        }
        match kind {
            "app" => {
                if who.is_service() {
                    return forbidden(APP_DMS);
                }
                Ok(self.pc_policy_app(other).map(|app| obj([("name", app.get("name").cloned().unwrap_or(Value::Null))])))
            }
            _ => Ok(None),
        }
    }

    /// _pc_archive_reads: an archive reads a DM when its org's newest policy names it (principal and device) and covers
    /// one of the two people.
    pub(crate) fn pc_archive_reads(&mut self, who: &Identity, pair: &[String]) -> bool {
        if who.kind != "archive" || who.orgs.is_empty() {
            return false;
        }
        let org = who.orgs[0].clone();
        let Some(newest) = self.pc_store().and_then(|s| s.newest.get(&org)).map(|v| v.policy.clone()) else { return false };
        if !op::names_service(&newest, "archive", &who.principal, &who.device) {
            return false;
        }
        pair.iter().any(|p| op::covers(&newest, p))
    }

    /// _pc_tell_archives: a DM event to the archives that read that DM (with `pair`). Callers wake the polls.
    pub(crate) fn pc_tell_archives(&mut self, a: &str, b: &str, event: &Obj) {
        let archives: Vec<(String, Identity)> = self.sessions.values().filter(|s| s.who.kind == "archive").map(|s| (s.session_id.clone(), s.who.clone())).collect();
        if archives.is_empty() {
            return;
        }
        let mut pair = vec![a.to_string(), b.to_string()];
        pair.sort();
        let told = Arc::new(with(event, obj([("pair", string_list(&pair))])));
        for (id, who) in archives {
            if !pair.contains(&who.principal) && self.pc_archive_reads(&who, &pair) {
                if let Some(s) = self.sessions.get_mut(&id) {
                    s.put(&self.plog, &told);
                }
            }
        }
    }

    // ── retention (PC-1 section 3) ──

    /// _pc_retention_s: how long a conversation's `kind` (dm, group, channel, files) is kept: the longest of its
    /// people's signed org retention (a person no current policy covers, or a policy without that kind: the relay's
    /// setting), never longer than the relay's `cap`.
    pub(crate) fn pc_retention_s(&mut self, kind: &str, people: &[String], cap: f64) -> f64 {
        let policies = self.pc_current();
        if policies.is_empty() {
            return cap;
        }
        let (mut best, mut anyone) = (0.0f64, false);
        for p in people {
            if !service_kind(p).is_empty() {
                continue;
            }
            anyone = true;
            // SC-1c 2.3: `call` absent takes the days of `group`
            let days = covering(&policies, p).and_then(|policy| crate::meet_org_policy::retention_days(policy, kind)).filter(|d| *d != 0);
            best = best.max(match days {
                Some(d) => cap.min(d as f64 * 86400.0),
                None => cap,
            });
            if best >= cap {
                return cap;
            }
        }
        if anyone {
            best
        } else {
            cap
        }
    }

    /// _pc_conv_retention of a DM (`key`: "a b"): (hold cid, people, seconds kept).
    fn pc_dm_retention(&mut self, key: &str, kind: &str) -> (String, Vec<String>, f64) {
        let people: Vec<String> = key.split(' ').map(str::to_string).collect();
        let cid = if people.len() == 2 { ce::dm_cid(&people[0], &people[1]) } else { String::new() };
        let cap = self.mail_s;
        let keep = self.pc_retention_s(if kind.is_empty() { "dm" } else { kind }, &people, cap);
        (cid, people, keep)
    }

    /// _pc_conv_retention of a channel or group chat.
    fn pc_channel_retention(&mut self, channel: &str, kind: &str) -> (String, Vec<String>, f64) {
        let ch = self.channel(channel);
        let people = channels::members_of(ch);
        let what = if !kind.is_empty() {
            kind.to_string()
        } else if ch.map(|c| pj::text_of(c, "kind") == "group").unwrap_or(false) {
            "group".into()
        } else {
            "channel".into()
        };
        let cap = self.channel_s;
        let keep = self.pc_retention_s(&what, &people, cap);
        (format!("ch:{channel}"), people, keep)
    }

    /// _pc_prune_rows: the rows of a DM (`dm_key`) or channel still within its retention; the rest go to the hold store
    /// when the conversation is held.
    pub(crate) fn pc_prune_rows(&mut self, rows: Vec<Obj>, now: f64, dm_key: Option<&str>, channel: Option<&str>) -> Vec<Obj> {
        let (cid, people, keep) = match dm_key {
            Some(key) => self.pc_dm_retention(key, ""),
            None => self.pc_channel_retention(channel.unwrap_or_default(), ""),
        };
        let cut = now - keep;
        let (kept, gone): (Vec<Obj>, Vec<Obj>) = rows.into_iter().partition(|m| pj::num(m, "ts") >= cut);
        if !gone.is_empty() {
            self.pc_hold_items(&cid, "row", &gone, None, Some(&people));
        }
        kept
    }

    /// _pc_file_keep_s: how long a kept file lives by its conversation's signed `files` retention.
    pub(crate) fn pc_file_keep_s(&mut self, meta: &Obj) -> f64 {
        match pj::text_of(meta, "scope").as_str() {
            "dm" => {
                let pair = strings(meta.get("pair"));
                let cap = self.mail_s;
                self.pc_retention_s("files", &pair, cap)
            }
            "channel" => {
                let members = channels::members_of(self.channel(&pj::s(meta, "channel")));
                let cap = self.channel_s;
                self.pc_retention_s("files", &members, cap)
            }
            _ => self.history_s,
        }
    }

    /// _pc_dm_pairs: {dm cid: [a, b]} of the DMs with kept messages (only when policies or holds are in play).
    pub(crate) fn pc_dm_pairs(&mut self) -> IndexMap<String, Vec<String>> {
        let mut out = IndexMap::new();
        if self.pc_current().is_empty() && self.pc_active().is_empty() {
            return out;
        }
        for key in self.dms.keys() {
            let pair: Vec<String> = key.split(' ').map(str::to_string).collect();
            if pair.len() == 2 {
                out.insert(ce::dm_cid(&pair[0], &pair[1]), pair);
            }
        }
        out
    }

    /// _pc_wrap_cut: the signed retention's cut (ms) of a wrap's conversation (0: none known).
    pub(crate) fn pc_wrap_cut(&mut self, r: &Obj, pairs: &IndexMap<String, Vec<String>>, now: f64) -> f64 {
        let cid = pj::text_of(r, "cid");
        let (scope, rest) = cid.split_once(':').unwrap_or((cid.as_str(), ""));
        if scope == "ch" && self.channels.contains_key(rest) {
            return (now - self.pc_channel_retention(rest, "").2) * 1000.0;
        }
        if scope == "dm" {
            if let Some(pair) = pairs.get(&cid) {
                let cap = self.mail_s;
                return (now - self.pc_retention_s("dm", pair, cap)) * 1000.0;
            }
        }
        if scope == "ai" {
            // AI-1 7.4: retention.ai
            let mut owner = self.ai_owner(&cid);
            if owner.is_empty() {
                owner = r.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or_default().to_string();
            }
            if !owner.is_empty() {
                return (now - self.ai_keep_s(&owner)) * 1000.0;
            }
        }
        0.0
    }

    // ── legal holds (PC-1 section 3) ──

    fn pc_active(&mut self) -> Vec<Obj> {
        self.pc_list("holds").iter().filter_map(Value::as_object).filter(|h| !pj::truthy(h.get("released"))).cloned().collect()
    }

    fn pc_held(&mut self, cid: &str, people: &[String]) -> bool {
        for h in self.pc_active() {
            let on = pj::text_of(&h, "on");
            if on == "conversations" && strings(h.get("cids")).iter().any(|c| c == cid) {
                return true;
            }
            if on == "people" && strings(h.get("principals")).iter().any(|p| people.contains(p)) {
                return true;
            }
        }
        false
    }

    /// _pc_hold_dir: state_dir/holds (a temporary folder without a state folder), with its `files` folder.
    fn pc_hold_dir(&mut self) -> PathBuf {
        let folder = if let Some(dir) = &self.pc.state_dir {
            dir.join("holds")
        } else if let Some(tmp) = &self.pc.tmp {
            tmp.clone()
        } else {
            let tmp = std::env::temp_dir().join(format!("lucid-relay-holds-{}", pj::token_hex(8)));
            self.pc.tmp = Some(tmp.clone());
            tmp
        };
        let files = folder.join("files");
        let _ = std::fs::create_dir_all(&files);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(&files, std::fs::Permissions::from_mode(0o700));
        }
        folder
    }

    /// _pc_people_of: who a held item's conversation has (or had): its members, the DM's two people, and whoever the
    /// items name.
    fn pc_people_of(&mut self, cid: &str, items: &[Obj], pairs: Option<&IndexMap<String, Vec<String>>>) -> Vec<String> {
        let (scope, rest) = cid.split_once(':').unwrap_or((cid, ""));
        let mut people: Vec<String> = Vec::new();
        if scope == "ch" && self.channels.contains_key(rest) {
            people.extend(channels::members_of(self.channel(rest)));
        } else if scope == "dm" {
            let pair = match pairs.and_then(|p| p.get(cid)) {
                Some(p) => Some(p.clone()),
                None => self.pc_dm_pairs().get(cid).cloned(),
            };
            people.extend(pair.unwrap_or_default());
        } else if scope == "ai" {
            // AI-1 7.6: people holds cover ai:
            let owner = self.ai_owner(cid);
            if !owner.is_empty() {
                people.push(owner);
            }
        }
        for item in items {
            for key in ["by", "from", "to"] {
                match item.get(key) {
                    Some(Value::String(s)) => people.push(s.clone()),
                    Some(Value::Object(o)) => {
                        if let Some(Value::String(p)) = o.get("principal") {
                            people.push(p.clone());
                        }
                    }
                    _ => {}
                }
            }
            if let Some(Value::Array(who)) = item.get("who") {
                people.extend(who.iter().filter_map(Value::as_str).map(str::to_string));
            }
        }
        people.sort();
        people.dedup();
        people
    }

    /// _pc_hold_items: keep what the relay is about to prune or remove (rows, deletes, logs, wraps, documents) in the
    /// hold store, as the ciphertext it is, when `cid` is held. Call chat is never held. True when kept.
    pub(crate) fn pc_hold_items(&mut self, cid: &str, kind: &str, items: &[Obj], pairs: Option<&IndexMap<String, Vec<String>>>, people: Option<&[String]>) -> bool {
        if items.is_empty() || cid.is_empty() || cid.starts_with("room:") || self.pc_active().is_empty() {
            return false;
        }
        let people = match people {
            Some(p) => p.to_vec(),
            None => self.pc_people_of(cid, items, pairs),
        };
        if !self.pc_held(cid, &people) {
            return false;
        }
        // SC-1c 8.8: a row of an own-network message carries its export fields beside it
        let records: Vec<Obj> = items
            .iter()
            .map(|item| {
                let mut record = obj([("kind", Value::from(kind)), ("item", Value::Object(item.clone()))]);
                if let Some(Value::Object(own)) = item.get("ownnet") {
                    record.extend(super::ownnet_rec::export_fields(own));
                }
                record
            })
            .collect();
        self.pc_keep(cid, &people, records);
        true
    }

    fn pc_keep(&mut self, cid: &str, people: &[String], records: Vec<Obj>) {
        let name = format!("{}.jsonl", pj::clip(&crate::codec::sha256_hex(cid.as_bytes()), 32));
        let ts = (pj::now() * 1000.0) as i64;
        let path = self.pc_hold_dir().join(&name);
        let mut text = String::new();
        for record in &records {
            text.push_str(&pj::dumps(&Value::Object(with(record, obj([("cid", Value::from(cid)), ("ts", Value::from(ts))])))));
            text.push('\n');
        }
        let written = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut fh| fh.write_all(text.as_bytes()));
        if let Err(e) = written {
            m::log_error(&format!("hold store write failed cid={cid}: {e}"));
            return;
        }
        let kept = self.pc_map("kept");
        let row = kept.entry(cid.to_string()).or_insert_with(|| Value::Object(obj([("file", Value::from(name.clone())), ("people", Value::Array(Vec::new())), ("count", Value::from(0))])));
        if !row.is_object() {
            *row = Value::Object(obj([("file", Value::from(name)), ("people", Value::Array(Vec::new())), ("count", Value::from(0))]));
        }
        let row = row.as_object_mut().expect("a kept row");
        let mut all = strings(row.get("people"));
        all.extend(people.iter().cloned());
        all.sort();
        all.dedup();
        row.insert("people".into(), string_list(&all));
        let count = pc_int(row.get("count")) + records.len() as i64;
        row.insert("count".into(), Value::from(count));
        self.dirty = true;
    }

    /// _pc_hold_deleted: a message about to be deleted, kept as it is when its conversation is held (the delete still
    /// hides it from members). `channel`: the channel's id, else the DM with `other`.
    pub(crate) fn pc_hold_deleted(&mut self, principal: &str, other: &str, channel: Option<&str>, target: &Obj) {
        let (cid, people) = match channel {
            Some(c) => (format!("ch:{c}"), channels::members_of(self.channel(c))),
            None if !other.is_empty() => (ce::dm_cid(principal, other), vec![principal.to_string(), other.to_string()]),
            None => return,
        };
        self.pc_hold_items(&cid, "deleted", std::slice::from_ref(target), None, Some(&people));
    }

    /// _pc_hold_file: a file about to be removed: its bytes move to the hold store when its conversation is held.
    pub(crate) fn pc_hold_file(&mut self, fid: &str, meta: &Obj) {
        let pair = strings(meta.get("pair"));
        let (cid, people) = match pj::text_of(meta, "scope").as_str() {
            "dm" if pair.len() == 2 => (ce::dm_cid(&pair[0], &pair[1]), pair),
            "channel" => {
                let channel = pj::py_str(meta.get("channel").unwrap_or(&Value::Null));
                let people = match self.channel(&channel) {
                    Some(ch) => channels::members_of(Some(ch)),
                    None => vec![pj::s(meta, "from")],
                };
                (format!("ch:{channel}"), people)
            }
            _ => return,
        };
        if self.pc_active().is_empty() || !self.pc_held(&cid, &people) {
            return;
        }
        let dst = self.pc_hold_dir().join("files").join(fid);
        let Ok(src) = self.files.path(fid, false) else { return };
        if std::fs::rename(&src, &dst).is_err() {
            if let Err(e) = std::fs::read(&src).and_then(|data| std::fs::write(&dst, data)) {
                m::log_error(&format!("hold store could not keep file id={fid}: {e}"));
                return;
            }
        }
        let item = with(meta, obj([("id", Value::from(fid))]));
        self.pc_keep(&cid, &people, vec![obj([("kind", Value::from("file")), ("item", Value::Object(item))])]);
    }

    /// _pc_unkeep: after a release, what no active hold covers any more leaves the hold store.
    fn pc_unkeep(&mut self) {
        let folder = self.pc_hold_dir();
        let kept: Vec<(String, Value)> = self.pc_map("kept").iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (cid, row) in kept {
            let Some(row) = row.as_object() else { continue };
            if self.pc_held(&cid, &strings(row.get("people"))) {
                continue;
            }
            let name = pj::s(row, "file");
            if name.len() == 38 && name.ends_with(".jsonl") && name.get(..32).map(hex32).unwrap_or(false) {
                let path = folder.join(&name);
                for line in read_bytes(&path).split(|b| *b == b'\n') {
                    let Ok(Value::Object(record)) = serde_json::from_slice::<Value>(line) else { continue };
                    if pj::text_of(&record, "kind") != "file" {
                        continue;
                    }
                    let fid = record.get("item").and_then(Value::as_object).map(|i| pj::text_of(i, "id")).unwrap_or_default();
                    if hex32(&fid) {
                        let _ = std::fs::remove_file(folder.join("files").join(&fid));
                    }
                }
                let _ = std::fs::remove_file(&path);
            }
            self.pc_map("kept").shift_remove(&cid);
        }
        self.dirty = true;
    }

    /// _pc_audit: one line of the hold audit log (holds/audit.jsonl, hash-chained) and the relay log.
    fn pc_audit(&mut self, who: &str, action: &str, detail: Obj) {
        let head = self.pc_part().get("audit").and_then(Value::as_object).cloned().unwrap_or_default();
        let seq = pc_int(head.get("seq")) + 1;
        let prev = match pj::s(&head, "hash") {
            h if h.is_empty() => ZERO.to_string(),
            h => h,
        };
        let line = obj([
            ("seq", Value::from(seq)),
            ("ts", Value::from(pj::now() as i64)),
            ("who", Value::from(who)),
            ("action", Value::from(action)),
            ("detail", Value::Object(detail.clone())),
            ("prev", Value::from(prev)),
        ]);
        let data = pj::dumps_compact(&sorted_keys(&Value::Object(line)));
        let path = self.pc_hold_dir().join("audit.jsonl");
        let written = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut fh| fh.write_all(format!("{data}\n").as_bytes()));
        if let Err(e) = written {
            m::log_error(&format!("hold audit write failed: {e}"));
        }
        self.pc_part().insert("audit".into(), Value::Object(obj([("seq", Value::from(seq)), ("hash", Value::from(crate::codec::sha256_hex(data.as_bytes())))])));
        self.dirty = true;
        log_info(&format!("legal_hold action={action} by={who} detail={}", kv(&pj::dumps(&sorted_keys(&Value::Object(detail))))));
    }

    fn pc_org_admin_of(&mut self, principal: &str) -> Vec<Obj> {
        self.pc_current().into_iter().filter(|p| strings(p.get("admins")).iter().any(|a| a == principal)).collect()
    }

    fn pc_hold_visible(&self, who: &Identity, hold: &Obj, mine: &[Obj]) -> bool {
        self.admins.contains(&who.principal) || (pj::text_of(hold, "on") == "people" && mine.iter().any(|p| p.get("org") == hold.get("org")))
    }

    // ── the SSO service (identity.md section 5) ──

    fn pc_ask_org(&mut self, ask: &Obj, orgs: &[String]) -> String {
        let terms = self.pc_terms();
        let mut principal = pj::text_of(ask, "principal");
        if principal.is_empty() {
            principal = strings(ask.get("principals")).into_iter().next().unwrap_or_default();
        }
        let domain = principal.split_once('@').map(|(_, d)| d).unwrap_or("");
        let org = terms.org_of(domain);
        if orgs.contains(&org) {
            org
        } else {
            String::new()
        }
    }

    /// _pc_ask_visible: signer policy admins and the ask's org's `org_admins` see it; IC-1 5.7: so does the held
    /// principal of a held merge ask whose `held_sig` hello verified (`stop_principal`).
    fn pc_ask_visible(&mut self, principal: &str, ask: &Obj) -> bool {
        self.pc_ask_admin(principal, ask) || (!principal.is_empty() && pj::text_of(ask, "stop_principal") == principal)
    }

    /// Whether `principal` sees the ask as an administrator (not only as its `stop_principal`).
    fn pc_ask_admin(&mut self, principal: &str, ask: &Obj) -> bool {
        let admins = self.pc_signer_policy().map(|sp| strings(sp.get("admins"))).unwrap_or_default();
        let terms = self.pc_terms();
        admins.iter().any(|a| a == principal) || terms.org_admins.get(&pj::text_of(ask, "org")).map(|l| l.iter().any(|a| a == principal)).unwrap_or(false)
    }

    fn pc_add_visible(&mut self, principal: &str, add: &Obj) -> bool {
        let cid = pj::py_str(add.get("cid").unwrap_or(&Value::Null));
        let Some(ch) = self.channel(&cid) else { return false };
        let members = channels::members_of(Some(ch));
        let created_by = pj::text_of(ch, "created_by");
        let mut admins = self.ce_admins(&cid);
        if admins.is_empty() {
            admins.insert(created_by);
        }
        admins.contains(principal) && members.iter().any(|p| p == principal)
    }

    /// _pc_sso_domain: the org (one the service serves) whose root-assigned domains hold `principal`.
    fn pc_sso_domain(&mut self, who: &Identity, principal: &str) -> R<String> {
        let terms = self.pc_terms();
        let domain = principal.split_once('@').map(|(_, d)| d).unwrap_or("");
        let org = if domain.is_empty() { String::new() } else { terms.org_of(domain) };
        if org.is_empty() || !who.orgs.contains(&org) {
            return forbidden(op::DOMAIN_REFUSED);
        }
        Ok(org)
    }

    // ── upkeep ──

    /// _pc_prune: older policies no log entry or DM wrap names, documents past their retention, SSO answers and
    /// pending adds that are done, and idle rate counters.
    pub(crate) fn pc_prune(&mut self, now: f64) {
        if !self.pc.ca_file.is_empty() && self.pc_store().map(|s| !s.by_hash.is_empty()).unwrap_or(false) {
            let mut named: HashSet<String> = HashSet::new();
            for log in self.ce_part("logs").values() {
                for e in log.as_array().into_iter().flatten().filter_map(Value::as_object) {
                    if POLICY_OPS.contains(&pj::text_of(e, "op").as_str()) {
                        if let Some(Value::String(h)) = e.get("policy") {
                            named.insert(h.to_lowercase());
                        }
                    }
                }
            }
            for rows in self.ce_part("wraps").values() {
                for r in rows.as_array().into_iter().flatten() {
                    named.extend(strings(r.get("pols")).into_iter().map(|h| h.to_lowercase()));
                }
            }
            let store = self.pc.store.as_mut().expect("the store");
            store.prune(&named);
            let kept: Vec<Value> = store.by_hash.values().cloned().map(Value::Object).collect();
            if self.pc_list("policies").len() != kept.len() {
                self.pc_part().insert("policies".into(), Value::Array(kept));
                self.dirty = true;
            }
        }
        self.pc_docs_prune(now);
        // ID-1: proposals past expires_at go (dismissed ones too), and old audit marks
        let mono = pj::mono();
        self.pc.id_refused.retain(|_, t| mono - *t < AUDIT_EVERY);
        let before = self.pc_map("proposals").clone();
        let mut after = Obj::new();
        for (org, rows) in &before {
            let kept: Obj = rows
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, r)| r.get("proposal").is_some_and(Value::is_object) && now <= pc_int(r.get("proposal").and_then(|p| p.get("expires_at"))) as f64)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !kept.is_empty() {
                after.insert(org.clone(), Value::Object(kept));
            }
        }
        if after != before {
            self.pc_part().insert("proposals".into(), Value::Object(after));
            self.dirty = true;
        }
        let channel_s = self.channel_s;
        let adds: Vec<Value> = std::mem::take(self.pc_list("adds"));
        let kept: Vec<Value> = adds
            .into_iter()
            .filter(|a| {
                let Some(a) = a.as_object() else { return false };
                let cid = pj::py_str(a.get("cid").unwrap_or(&Value::Null));
                let Some(ch) = self.channel(&cid) else { return false };
                let principal = a.get("principal").and_then(Value::as_str).unwrap_or_default();
                !channels::members_of(Some(ch)).iter().any(|p| p == principal) && now - (pc_int(a.get("ts")) as f64) < channel_s
            })
            .collect();
        *self.pc_list("adds") = kept;
        for out in self.pc.sso_out.values_mut() {
            out.approvals.retain(|_, (_, at)| now - *at < SSO_APPROVAL_TTL);
        }
        self.pc.sso_out.retain(|_, out| !out.approvals.is_empty() || !out.stops.is_empty());
    }
}

impl Hub {
    // ── org policies ──

    /// The signer's `org_policies` answer (pulled at every upkeep and after a signing): its root-signed signer policy
    /// and every org's current policy. Answers how many policies were new.
    pub fn pc_take_policies(&self, wires: Option<&Value>, signer_policy: Option<&Value>, cancels: Option<&Value>, lowerings: Option<&Value>) -> usize {
        let mut st = self.st.lock();
        if let Err(e) = st.pc_set_signer_policy(signer_policy) {
            if st.pc_part().get("signer_policy").is_none_or(Value::is_null) {
                st.pc.set_profile(if signer_policy.is_none_or(Value::is_null) { ProfileStatus::Missing } else { ProfileStatus::Invalid });
            }
            log_warn(&format!("signer policy not taken: {}", e.message()));
            return 0;
        }
        let mut new = 0;
        for wire in wires.and_then(Value::as_array).into_iter().flatten() {
            match st.pc_accept(Some(wire)) {
                Ok((_, true)) => new += 1,
                Ok(_) => {}
                Err(e) => log_warn(&format!("org policy from the signer not taken: {}", e.message())),
            }
        }
        // ID-1 3.8: the signer's cancels, then its lowerings
        for wire in cancels.and_then(Value::as_array).into_iter().flatten().chain(lowerings.and_then(Value::as_array).into_iter().flatten()) {
            if let Err(e) = st.pc_id_accept(Some(wire)) {
                log_warn(&format!("identity lowering from the signer not taken: {}", e.message()));
            }
        }
        drop(st);
        self.wake();
        new
    }

    /// A policy the signer just signed: `{org, seq, hash, signed}`.
    pub fn pc_take_signed(&self, wire: Option<&Value>) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.pc_accept(wire);
        drop(st);
        self.wake();
        let (v, _) = r?;
        Ok(obj([("org", Value::from(v.org)), ("seq", Value::from(v.seq)), ("hash", Value::from(v.hash)), ("signed", Value::Object(v.wire))]))
    }

    /// `POST /v1/org/policy {signed, signer_policy?}`: the issuer PC's upload (a relay admin). `signer_policy` (the
    /// root-signed v2 policy of the issuer-PC path) is taken only by a relay without a signer.
    pub fn pc_policy_upload(&self, session: &str, who: &Identity, signed: Body, signer_policy: Body) -> R<Obj> {
        let edition = self.ai_edition();
        let mut st = self.st.lock();
        let r = (|| -> R<op::Verified> {
            st.check_admin(session, who)?;
            if signed.is_some_and(op::is_lowering_wire) {
                return bad(LOWER_ROUTE);
            }
            if let Some(sp) = signer_policy.filter(|v| !v.is_null()) {
                if self.signer.is_some() {
                    return bad(SIGNER_POLICY_FROM_SIGNER);
                }
                st.pc_set_signer_policy(Some(sp))?;
            }
            st.ai_policy_gates(signed.and_then(|s| s.get("policy")), edition.as_deref())?; // AI-1 1.3 and 1.5
            Ok(st.pc_accept(signed)?.0)
        })();
        drop(st);
        self.wake();
        let v = r?;
        log_info(&format!("org_policy_upload org={} seq={} by={}", v.org, v.seq, who.principal));
        Ok(obj([("org", Value::from(v.org)), ("seq", Value::from(v.seq)), ("hash", Value::from(v.hash))]))
    }

    /// `GET /v1/org/policy?org=|sha256=` -> `{signed, signer_policy}`: an org's newest, or any kept policy a log entry
    /// or DM wrap names.
    pub fn pc_policy_get(&self, org: &str, sha256: &str) -> R<Obj> {
        if org.is_empty() && sha256.is_empty() {
            return bad("say which policy (org or sha256)");
        }
        let mut st = self.st.lock();
        let wire = st.pc_store().and_then(|s| if !org.is_empty() { s.get_org(org) } else { s.get_sha256(sha256) }).cloned();
        let Some(wire) = wire else { return Err(E::NotFound(NO_POLICY.into())) };
        let signer_policy = st.pc_part().get("signer_policy").cloned().unwrap_or(Value::Null);
        let mut out = obj([("signed", Value::Object(wire)), ("signer_policy", signer_policy)]);
        // ID-1 3.8: while the relay holds a lowering (by org only)
        if let Some(low) = (!org.is_empty()).then(|| st.pc_store().and_then(|s| s.pending_lowering(org)).cloned()).flatten() {
            out.insert("pending_lowering".into(), Value::Object(low));
        }
        Ok(out)
    }

    // ── ID-1 (section 8) ──

    /// Whether `principal` is paused (suspended or stale): the 6.9 words for the route gate.
    pub fn pc_paused(&self, principal: &str) -> Option<String> {
        let mut st = self.st.lock();
        let words = st.pc_paused(principal, pj::now())?;
        st.pc_id_audit(principal, &words);
        Some(words)
    }

    /// Any suspension or status time is held (the route gate reads the caller's name only then).
    pub fn pc_pausing(&self) -> bool {
        self.st.lock().pc_pausing()
    }

    /// `id_take_lowering`: a signed lowering or its cancel (from the signer) through the store's own branch.
    pub fn pc_take_lowering(&self, wire: Option<&Value>) -> R<IdAccepted> {
        let mut st = self.st.lock();
        let r = st.pc_id_accept(wire);
        drop(st);
        self.wake();
        r
    }

    /// `id_check_org_admin`: the caller's live session, and `org` among its root-signed `org_admins`.
    pub fn pc_check_org_admin(&self, session: &str, who: &Identity, org: &str) -> R<()> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        st.pc_org_admin(who, org)
    }

    /// IC-1c 7.3 (`console-log`): the caller's live session, and the caller a signer-policy admin or in `org`'s
    /// root-signed `org_admins` (6.1 allows either for the `password_console`).
    pub fn pc_check_org_or_signer_admin(&self, session: &str, who: &Identity, org: &str) -> R<()> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        let signer_admin = st.pc_signer_policy().map(|sp| strings(sp.get("admins"))).unwrap_or_default().iter().any(|a| *a == who.principal);
        if signer_admin && !org.is_empty() {
            return Ok(());
        }
        st.pc_org_admin(who, org)
    }

    /// `id_check_registered`: the registry names the calling SSO service for `(org, provider)` (403 `words`).
    pub fn pc_check_registered(&self, who: &Identity, org: &str, provider: &str, words: &str) -> R<()> {
        self.st.lock().pc_registered(who, org, provider, words).map(|_| ())
    }

    /// `id_suspend_check`: `(principal, org, provider, at)` of a suspend or unsuspend: the registry names the calling
    /// service for `(org, provider)`, the principal's root-assigned domain is that org's, and the attestation verifies
    /// with the caller's key (a lift may carry an admin's `approval` instead, which the signer checks).
    pub fn pc_suspend_check(&self, who: &Identity, body: &Obj, lift: bool) -> R<(String, String, String, i64)> {
        let org = pj::text_of(body, "org");
        let provider = pj::text_of(body, "provider");
        let principal = {
            let mut st = self.st.lock();
            st.pc_registered(who, &org, &provider, SUSPEND_REFUSED)?;
            let principal = id_email(body.get("principal"))?;
            if st.pc_sso_domain(who, &principal)? != org {
                return forbidden(op::DOMAIN_REFUSED);
            }
            principal
        };
        let at = id_time(body.get("at"), "at")?;
        let attestation = body.get("sso_attestation").filter(|v| !v.is_null());
        if attestation.is_none() && lift {
            if body.get("approval").is_none_or(Value::is_null) {
                return bad(LIFT_NEEDS);
            }
            return Ok((principal, org, provider, at));
        }
        let signed = Value::Object(obj([("principal", Value::from(principal.clone())), ("org", Value::from(org.clone())), ("provider", Value::from(provider.clone())), ("at", Value::from(at))]));
        let data = lp_json(if lift { UNSUSPEND_LABEL } else { SUSPEND_LABEL }, &signed)?;
        if !id_signed(&who.cert_pem, attestation, &data) {
            return forbidden(ATTESTATION_BAD);
        }
        Ok((principal, org, provider, at))
    }

    pub fn pc_is_suspended(&self, principal: &str) -> bool {
        self.st.lock().pc_map("suspended").contains_key(principal)
    }

    /// `id_suspend`: persist the suspension and close the principal's sessions; how many closed.
    pub fn pc_suspend(&self, who: &Identity, principal: &str, org: &str, provider: &str, at: i64) -> usize {
        let mut st = self.st.lock();
        let row = obj([
            ("org", Value::from(org)),
            ("provider", Value::from(provider)),
            ("at", Value::from(at)),
            ("ts", Value::from(pj::now() as i64)),
            ("service", Value::from(m::serial(&who.serial))),
        ]);
        st.pc_map("suspended").insert(principal.to_string(), Value::Object(row));
        st.dirty = true;
        let dropped = st.pc_close_principal(principal, "suspended");
        drop(st);
        self.wake();
        log_info(&format!("identity_suspended principal={principal} org={org} provider={provider} dropped={dropped}"));
        dropped
    }

    /// `id_unsuspend`: lift a suspension (never a stale status); true when one was held.
    pub fn pc_unsuspend(&self, principal: &str, why: &str) -> bool {
        let mut st = self.st.lock();
        let lifted = st.pc_map("suspended").remove(principal).is_some();
        if lifted {
            st.dirty = true;
        }
        drop(st);
        if lifted {
            log_info(&format!("identity_lifted principal={principal} why={why}"));
        }
        lifted
    }

    /// `POST /v1/sso/c/status {org, provider, fresh, sso_attestation}` (2.11): a signed batch of `{principal,
    /// stale_at}`, sorted by principal, each once, at most 500, refused whole otherwise. Each principal's
    /// `status_stale_at` is kept; a fresh active status lifts only a stale pause, never a suspension.
    pub fn pc_sso_status(&self, who: &Identity, body: &Obj) -> R<Obj> {
        let org = pj::text_of(body, "org");
        let provider = pj::text_of(body, "provider");
        self.st.lock().pc_registered(who, &org, &provider, STATUS_REFUSED)?;
        let fresh = check_fresh(body.get("fresh"))?;
        let now = pj::now();
        let mut rows: Vec<(String, i64)> = Vec::with_capacity(fresh.len());
        for item in fresh {
            let principal = id_email(item.get("principal"))?;
            let stale_at = id_time(item.get("stale_at"), "stale_at")?;
            if stale_at as f64 > now + STALE_AHEAD as f64 {
                return bad(STALE_LATE);
            }
            rows.push((principal, stale_at));
        }
        let signed = Value::Object(obj([("org", Value::from(org.clone())), ("provider", Value::from(provider.clone())), ("fresh", Value::Array(fresh.clone()))]));
        if !id_signed(&who.cert_pem, body.get("sso_attestation"), &lp_json(STATUS_LABEL, &signed)?) {
            return forbidden(ATTESTATION_BAD);
        }
        let mut st = self.st.lock();
        for (p, _) in &rows {
            if st.pc_sso_domain(who, p)? != org {
                return forbidden(op::DOMAIN_REFUSED);
            }
        }
        for (p, at) in &rows {
            let row = obj([("org", Value::from(org.clone())), ("provider", Value::from(provider.clone())), ("stale_at", Value::from(*at))]);
            st.pc_map("stale").insert(p.clone(), Value::Object(row));
        }
        if !rows.is_empty() {
            st.dirty = true;
        }
        drop(st);
        log_info(&format!("identity_status org={org} provider={provider} principals={}", rows.len()));
        Ok(obj([("ok", Value::Bool(true)), ("count", Value::from(rows.len()))]))
    }

    /// `POST /v1/sso/c/propose {proposal, sig}` (3.5): the service registered for `(org, provider)` posts a signed
    /// proposal; the newest per `(org, provider)` is kept until `expires_at`.
    /// `chain_pem`: the signer's intermediate that issued the caller's certificate ("" when the root did).
    pub fn pc_sso_propose(&self, who: &Identity, proposal: Body, sig: Body, chain_pem: &str) -> R<Obj> {
        if who.kind != "sso" {
            return forbidden(SSO_ONLY);
        }
        let Some(p) = proposal.and_then(Value::as_object) else { return bad("proposal must be the signed proposal object") };
        let org = pj::text_of(p, "org");
        let provider = pj::text_of(p, "provider");
        self.st.lock().pc_registered(who, &org, &provider, PROPOSE_REFUSED)?;
        let issued_at = id_time(p.get("issued_at"), "issued_at")?;
        let expires_at = id_time(p.get("expires_at"), "expires_at")?;
        id_time(p.get("read_at"), "read_at")?;
        let data = lp_json(PROPOSAL_LABEL, &Value::Object(p.clone()))?;
        if !id_signed(&who.cert_pem, sig, &data) {
            return forbidden(PROPOSAL_SIG_BAD);
        }
        let digest = crate::codec::sha256_hex(&data);
        if pj::now() > expires_at as f64 {
            return bad(PROPOSAL_EXPIRED);
        }
        let mut st = self.st.lock();
        let rows = st.pc_map("proposals").get(&org).and_then(Value::as_object).cloned().unwrap_or_default();
        if let Some(cur) = rows.get(&provider).and_then(Value::as_object) {
            if cur.get("id").and_then(Value::as_str) == Some(digest.as_str()) {
                return Ok(obj([("ok", Value::Bool(true)), ("id", Value::from(digest)), ("new", Value::Bool(false))]));
            }
            if let Some(old) = cur.get("proposal").and_then(Value::as_object) {
                if pc_int(old.get("issued_at")) > issued_at {
                    return Err(E::Conflict(PROPOSAL_OLDER.into()));
                }
            }
        }
        let row = obj([
            ("id", Value::from(digest.clone())),
            ("proposal", Value::Object(p.clone())),
            ("sig", Value::from(sig.map(pj::py_str).unwrap_or_else(|| "None".into()))),
            ("cert_pem", Value::from(who.cert_pem.clone())),
            ("chain_pem", Value::from(chain_pem)),
            ("ts", Value::from(pj::now() as i64)),
        ]);
        let mut rows = rows;
        rows.insert(provider.clone(), Value::Object(row));
        st.pc_map("proposals").insert(org.clone(), Value::Object(rows));
        st.dirty = true;
        let admins: Vec<String> = st.pc_terms().org_admins.get(&org).cloned().unwrap_or_default();
        st.tell(&admins, &obj([("type", Value::from("org_proposal")), ("org", Value::from(org.clone())), ("provider", Value::from(provider.clone())), ("id", Value::from(digest.clone()))]), None);
        drop(st);
        self.wake();
        log_info(&format!("identity_proposal org={org} provider={provider} id={digest}"));
        Ok(obj([("ok", Value::Bool(true)), ("id", Value::from(digest)), ("new", Value::Bool(true))]))
    }

    /// `GET /v1/org/proposals?org=` (that org's `org_admins`): the raw signed proposals and a display view model
    /// (never signed or trusted; the dashboard verifies the raw objects, 3.6).
    pub fn pc_proposals_get(&self, session: &str, who: &Identity, org: &str) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        st.pc_org_admin(who, org)?;
        let now = pj::now();
        let mut rows: Vec<(String, Obj)> = st.pc_map("proposals").get(org).and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| v.as_object().map(|o| (k.clone(), o.clone()))).collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = Vec::new();
        for (provider, r) in rows {
            let Some(p) = r.get("proposal").and_then(Value::as_object) else { continue };
            if pj::truthy(r.get("dismissed")) || now > pc_int(p.get("expires_at")) as f64 {
                continue;
            }
            let field = |k: &str| p.get(k).cloned().unwrap_or(Value::Null);
            let view = obj([
                ("provider", Value::from(provider.clone())),
                ("read_at", field("read_at")),
                ("expires_at", field("expires_at")),
                ("base_policy_seq", field("base_policy_seq")),
                ("proposed", field("proposed")),
                ("not_imported", field("not_imported")),
            ]);
            out.push(Value::Object(obj([
                ("id", r.get("id").cloned().unwrap_or(Value::Null)),
                ("provider", Value::from(provider)),
                ("proposal", Value::Object(p.clone())),
                ("sig", r.get("sig").cloned().unwrap_or(Value::Null)),
                ("cert_pem", r.get("cert_pem").cloned().unwrap_or(Value::Null)),
                ("chain_pem", Value::from(pj::text_of(&r, "chain_pem"))),
                ("view", Value::Object(view)),
            ])));
        }
        Ok(obj([("org", Value::from(org)), ("proposals", Value::Array(out))]))
    }

    /// `POST /v1/org/proposals/dismiss {session, org, id}`: "Not now". The same proposal posted again stays
    /// dismissed; a newer one shows.
    pub fn pc_proposal_dismiss(&self, session: &str, who: &Identity, org: Body, id: Body) -> R<Obj> {
        let org = org.and_then(Value::as_str).unwrap_or_default().to_string();
        let mut st = self.st.lock();
        st.session(session, who)?;
        st.pc_org_admin(who, &org)?;
        let mut rows = st.pc_map("proposals").get(&org).and_then(Value::as_object).cloned().unwrap_or_default();
        let found = rows.iter().find(|(_, r)| r.as_object().is_some_and(|r| r.get("id").is_some() && r.get("id") == id && !pj::truthy(r.get("dismissed")))).map(|(k, _)| k.clone());
        let Some(provider) = found else { return Err(E::NotFound(NO_PROPOSAL.into())) };
        if let Some(Value::Object(r)) = rows.get_mut(&provider) {
            r.insert("dismissed".into(), Value::Bool(true));
        }
        st.pc_map("proposals").insert(org.clone(), Value::Object(rows));
        st.dirty = true;
        drop(st);
        log_info(&format!("identity_proposal_dismissed org={org} provider={provider} by={}", who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// `POST /v1/org/proposals/read-again {session, org, provider}`: asks the registered service (`imports` in its
    /// next `/v1/sso/c/hello`) to read again.
    pub fn pc_proposal_read_again(&self, session: &str, who: &Identity, org: Body, provider: Body) -> R<Obj> {
        let org = org.and_then(Value::as_str).unwrap_or_default().to_string();
        let provider = provider.and_then(Value::as_str).unwrap_or_default().to_string();
        let mut st = self.st.lock();
        st.session(session, who)?;
        st.pc_org_admin(who, &org)?;
        let Some(entry) = st.pc_terms().provider(&org, &provider).cloned() else { return Err(E::NotFound(NOT_REGISTERED.into())) };
        let queue = st.pc.id_imports.entry(m::serial(&entry.sso_serial)).or_default();
        let ask = (org.clone(), provider.clone());
        if !queue.contains(&ask) {
            queue.push(ask);
        }
        drop(st);
        log_info(&format!("identity_read_again org={org} provider={provider} by={}", who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    // ── AI-1: org AI maps (docs/ai/contract.md 2) ──

    /// `POST /v1/org/ai {session, signed}`: the issuer PC's upload (a relay admin, as `POST /v1/org/policy`) ->
    /// `{org, seq, hash}`.
    pub fn pc_ai_upload(&self, session: &str, who: &Identity, signed: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<op::VerifiedAiMap> {
            st.check_admin(session, who)?;
            st.ai_accept(signed)
        })();
        drop(st);
        self.wake();
        let vm = r?;
        log_info(&format!("org_ai_upload org={} seq={} by={}", vm.org, vm.seq, who.principal));
        Ok(obj([("org", Value::from(vm.org)), ("seq", Value::from(vm.seq)), ("hash", Value::from(vm.hash))]))
    }

    /// A map the signer just signed (`POST /v1/org/ai/sign`): `{org, seq, hash, signed}`.
    pub fn pc_ai_take_signed(&self, wire: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.ai_accept(wire);
        drop(st);
        self.wake();
        let vm = r?;
        Ok(obj([("org", Value::from(vm.org)), ("seq", Value::from(vm.seq)), ("hash", Value::from(vm.hash)), ("signed", Value::Object(vm.wire))]))
    }

    /// The org's newest AI map, or that exact kept map, with the signer policy: `{signed, signer_policy}` (no
    /// membership check: the console's in-process read). 404 `not found` when the relay does not hold it.
    pub fn pc_ai_get(&self, org: &str, sha256: &str) -> R<Obj> {
        let mut st = self.st.lock();
        let wire = st.ai_maps().and_then(|m| m.get(org, sha256)).map(|v| v.wire.clone());
        let Some(wire) = wire else { return Err(E::NotFound(AI_NOT_FOUND.into())) };
        let signer_policy = st.pc_part().get("signer_policy").cloned().unwrap_or(Value::Null);
        Ok(obj([("signed", Value::Object(wire)), ("signer_policy", signer_policy)]))
    }

    /// `GET /v1/org/ai?org=<id>[&sha256=<hex>]`: only to a person the org's current policy covers, or that org's `ai`
    /// or `api` app (API-1c 2.5); anyone else, and a map the relay does not hold, get the same 404
    /// `{"error": "not found"}`.
    pub fn pc_ai_get_for(&self, who: &Identity, org: &str, sha256: &str) -> R<Obj> {
        let allowed = {
            let mut st = self.st.lock();
            let policy = st.ai_newest(org);
            policy.as_ref().is_some_and(|p| (super::ai::ai_person(who) && op::covers(p, &who.principal)) || State::app_of(who, Some(p), &["ai", op::API_APP_TYPE]))
        };
        if !allowed {
            return Err(E::NotFound(AI_NOT_FOUND.into()));
        }
        self.pc_ai_get(org, sha256)
    }

    // ── API-1: org api maps (docs/api/contract.md 2.4) ──

    /// `POST /v1/org/api {session, signed}`: the issuer PC's upload (a relay admin, as `POST /v1/org/policy`) ->
    /// `{org, seq, hash}`, answered after the map is flushed to disk. The pinned seq with another hash raises
    /// `api.map.conflict` and answers 409 `conflict`. A map for an org this relay does not serve is refused before
    /// it is verified (403 `org-not-served`).
    pub fn pc_api_upload(&self, session: &str, who: &Identity, signed: Body) -> R<Obj> {
        let edition = crate::api_map::Edition::of(self.ai_edition().as_deref());
        let mut st = self.st.lock();
        let r = (|| -> R<crate::api_map::AcceptOutcome> {
            st.check_admin(session, who)?;
            let org = signed.and_then(|s| s.get("map")).and_then(|m| m.get("org")).and_then(Value::as_str).unwrap_or_default();
            if !Self::api_served(&st).contains(org) {
                return Err(E::Coded(403, "org-not-served", "This relay does not serve that organization.".into()));
            }
            st.api_accept(signed, edition)
        })();
        let dir = st.pc.state_dir.clone();
        drop(st);
        // API-1 9.2: a new pin and a conflict go into the org's audit chain
        let vm = match r? {
            crate::api_map::AcceptOutcome::Pinned(vm) => {
                let (org, mut e) = crate::fleet_agent::api_note_pinned(&vm);
                e["principal"] = Value::from(who.principal.clone());
                self.api_record(dir.as_deref(), vec![(org, e)]);
                vm
            }
            crate::api_map::AcceptOutcome::Unchanged(vm) => vm,
            crate::api_map::AcceptOutcome::Conflict { org, seq, pinned_hash, offered_hash } => {
                log_warn(&format!("api.map.conflict org={org} seq={seq} pinned={pinned_hash} offered={offered_hash} by={}", who.principal));
                let (o, mut e) = crate::fleet_agent::api_note_conflict(&org, seq, None);
                e["principal"] = Value::from(who.principal.clone());
                self.api_record(dir.as_deref(), vec![(o, e)]);
                return Err(E::Coded(409, "conflict", format!("{org}'s api map {seq} was seen with two different hashes")));
            }
        };
        log_info(&format!("org_api_upload org={} seq={} hash={} by={}", vm.org, vm.seq, vm.hash, who.principal));
        Ok(obj([("org", Value::from(vm.org)), ("seq", Value::from(vm.seq)), ("hash", Value::from(vm.hash))]))
    }

    /// API-1 2.3, slice 1a6: check a signed api map a device reports for a `meet.api.sign` request as `POST
    /// /v1/org/api` would (signature and chain to this relay's org CA, the org's newest policy, the license edition,
    /// the issuers held for other orgs), without pinning it. Ok is the verified map and the root-signed signer
    /// policy it was checked under (the console checks both again against its own CA); Err is the refusal sentence.
    pub fn api_verify_signed(&self, signed: &Value) -> Result<(crate::api_map::VerifiedApiMap, Obj), String> {
        let edition = crate::api_map::Edition::of(self.ai_edition().as_deref()).ok_or("The license edition is not known, so no api map is accepted.")?;
        let mut st = self.st.lock();
        let (root, signer_policy, crl, previous) = st.pc_verify_args().map_err(|e| e.message())?;
        let org = signed.get("map").and_then(|m| m.get("org")).and_then(Value::as_str).unwrap_or_default().to_string();
        let policy = st.pc_store().and_then(|s| s.newest.get(&org)).map(|v| v.policy.clone());
        let held = st.api_maps().issuers();
        let vm = crate::api_map::verify_api_map(signed, &root, &signer_policy, crl.as_ref(), &previous, pj::now() as i64, policy.as_ref(), edition, &held).map_err(|e| e.message)?;
        Ok((vm, signer_policy))
    }

    /// API-1 3.3: the Meet verifier's view of the live api map store (`State::api_cert_end`), holding the hub weakly.
    pub fn api_grace_source(self: &std::sync::Arc<Self>) -> crate::meet_tls::GraceSource {
        let weak = std::sync::Arc::downgrade(self);
        std::sync::Arc::new(move |g: &crate::meet_tls::GraceSubject, now: i64| match weak.upgrade() {
            Some(hub) => hub.st.lock().api_cert_end(&g.kind, &g.principal, &g.orgs, g.not_after, now),
            None => g.not_after,
        })
    }

    /// API-1 3.3, 9.2: the orgs whose grace admits a Meet certificate past its `notAfter` (each binding org whose
    /// pinned map gives a grace for its kind), where its `cert.grace-used` entry goes.
    pub fn api_grace_orgs(&self, kind: &str, principal: &str, orgs: &[String], now: i64) -> Vec<String> {
        let mut st = self.st.lock();
        let Some((grace_kind, bound)) = st.api_cert_orgs(kind, principal, orgs) else { return Vec::new() };
        let maps = st.api_maps();
        bound.into_iter().filter(|o| maps.grace_hours(o, grace_kind, now).is_some_and(|h| h > 0)).collect()
    }

    // ── API-1: the fleet channel's api ops (docs/api/contract.md 2.4 to 2.6) ──

    /// The org ids this relay serves (relay.json `organizations`).
    fn api_served(st: &State) -> std::collections::BTreeSet<String> {
        st.organizations.values().filter_map(|v| v.get("id").and_then(Value::as_str)).map(str::to_string).collect()
    }

    /// The `api-heads` answer (2.5): `{org: {seq, tseq}}` for every org this relay serves, 0 and 0 when it holds nothing.
    pub fn api_hello_heads(&self) -> Value {
        let mut st = self.st.lock();
        let orgs = Self::api_served(&st);
        let store = st.api_maps();
        let heads: Obj = orgs.into_iter().map(|o| {
            let (seq, tseq) = store.head(&o);
            (o, serde_json::json!({"seq": seq, "tseq": tseq}))
        }).collect();
        Value::Object(heads)
    }

    /// The fleet requests `api-map` and `api-tighten` (2.6), answered only after the store is flushed to disk; a new
    /// pin, a conflict, a rebase and an applied tightening go into the org's audit chain (9.2) with the lock released.
    pub fn api_fleet_request(&self, op: &str, body: &Value) -> Result<Value, crate::fleet_wire::Refusal> {
        let org = body.get("org").and_then(Value::as_str).unwrap_or_default();
        let edition = crate::api_map::Edition::of(self.ai_edition().as_deref());
        let mut notes = Vec::new();
        let mut st = self.st.lock();
        if !Self::api_served(&st).contains(org) {
            return Err(crate::fleet_wire::Refusal::new(403, "org-not-served", "This relay does not serve that organization."));
        }
        let answer = match op {
            "api-map" => {
                if body.get("map").and_then(|m| m.get("map")).and_then(|m| m.get("org")).and_then(Value::as_str) != Some(org) {
                    return Err(crate::fleet_wire::Refusal::new(400, "bad-map", "The api map is for another organization."));
                }
                let r = st.api_accept(body.get("map"), edition).map_err(|e| match e {
                    E::Coded(_, code, msg) => crate::api_map::ApiMapError::new(code, msg),
                    other => crate::api_map::ApiMapError::new("bad-map", format!("{other:?}")),
                });
                crate::fleet_agent::api_map_pinned(r, st.api_maps(), body, &crate::console_meet::logger(), &mut notes)
            }
            "api-tighten" => crate::fleet_agent::api_tighten_answer(st.api_maps(), body, &mut notes),
            // API-1 revision 5 4.3: read-only
            "api-subject" => crate::api_subject::fleet_answer(st.sso_persons(), body),
            // API-1 revision 5 6.1: read-only, as `GET /v1/org/policy?org=` (the console verifies it under its root)
            "api-org-policy" => {
                let wire = st.pc_store().and_then(|s| s.get_org(org)).cloned();
                let signer_policy = st.pc_part().get("signer_policy").cloned().unwrap_or(Value::Null);
                Ok(crate::api_delegated::org_policy_answer(wire, signer_policy))
            }
            _ => Err(crate::fleet_wire::Refusal::of("fleet-op")),
        };
        let dir = st.pc.state_dir.clone();
        drop(st);
        self.api_record(dir.as_deref(), notes);
        answer
    }

    /// API-1 revision 4 2.3 item 6: the console's reconnect catch-up completed for these orgs; an org held closed by
    /// an unknown journal action (`journal-unknown`) serves again, logged `api.journal.unknown-cleared`.
    pub fn api_synced_clear(&self, orgs: &[String]) {
        let mut st = self.st.lock();
        match st.api_maps().clear_unknown(orgs.iter().map(String::as_str)) {
            Ok(cleared) => {
                for org in cleared {
                    crate::console_meet::logger().security("api.journal.unknown-cleared", &crate::log::Fields::new().with("org", org.as_str()), crate::log::Level::Info);
                }
            }
            Err(e) => crate::console_meet::logger().security("api.journal.unknown-unsaved", &crate::log::Fields::new().with("why", e.message), crate::log::Level::Error),
        }
    }

    /// Record api notes in this relay's own chains (`fleet_agent::api_audit_of` its state folder).
    fn api_record(&self, dir: Option<&std::path::Path>, notes: Vec<crate::fleet_agent::ApiNote>) {
        if notes.is_empty() {
            return;
        }
        let audit = dir.and_then(crate::fleet_agent::api_audit_of);
        crate::fleet_agent::api_record(audit.as_deref(), notes, &crate::console_meet::logger(), pj::now() as i64);
    }

    /// The API listener's view of one org (5.6): a read-only copy of its api state taken under the lock, None when
    /// this relay does not serve the org. The caller verifies a token against the copy with the lock released.
    /// The license edition is read here each time (an installed or replaced license changes it), and the pinned maps
    /// are checked against it again before the copy is taken.
    pub fn api_org_snapshot(&self, org: &str) -> Option<crate::api_map::ApiMapStore> {
        let edition = crate::api_map::Edition::of(self.ai_edition().as_deref());
        let mut st = self.st.lock();
        if !Self::api_served(&st).contains(org) {
            return None;
        }
        let maps = st.api_maps();
        let changed = maps.revalidate(edition);
        for o in &changed {
            let state = if maps.is_set_aside(o) { "set-aside" } else { "restored" };
            let f = crate::log::Fields::new().with("org", o.as_str()).with("state", state).with("edition", edition.map_or_else(|| "none".to_string(), |e| format!("{e:?}").to_lowercase()));
            crate::console_meet::logger().security("api.map.edition-refused", &f, crate::log::Level::Warn);
        }
        Some(maps.org_snapshot(org))
    }

    /// The 1a2 owner rule on a relay: a principal is inactive only when this relay knows it and holds every device
    /// certificate it knows for it revoked (the denied set); a principal it does not know counts as active.
    pub fn api_owner_active(&self, principal: &str) -> bool {
        let st = self.st.lock();
        let Some(devices) = st.directory.get(&principal.to_lowercase()).and_then(|e| e.get("devices")).and_then(Value::as_object) else { return true };
        let serials: Vec<String> = devices.values().map(|d| crate::meet::serial_of(d.get("serial"))).filter(|s| !s.is_empty()).collect();
        serials.is_empty() || !serials.iter().all(|s| st.denied.contains_key(s))
    }

    // ── SD-1: org storage maps (docs/storage/contract.md 13.5) ──

    /// `POST /v1/org/storage {session, signed}`: the issuer PC's upload (a relay admin, as `POST /v1/org/policy`) ->
    /// `{org, seq, hash}`.
    pub fn sd_storage_upload(&self, session: &str, who: &Identity, signed: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<op::VerifiedMap> {
            st.check_admin(session, who)?;
            st.sd_accept(signed)
        })();
        drop(st);
        self.wake();
        let vm = r?;
        log_info(&format!("org_storage_upload org={} seq={} by={}", vm.org, vm.seq, who.principal));
        Ok(obj([("org", Value::from(vm.org)), ("seq", Value::from(vm.seq)), ("hash", Value::from(vm.hash))]))
    }

    // ── SC-1d: the capacity policy (contract SC-1 2.4, 6) ──

    /// The license's `relays` and edition a capacity policy must fit (6); 409 without a Meeting Hub license.
    pub fn cp_license(&self) -> R<(i64, String)> {
        match self.gate().and_then(|g| g.license()) {
            Some((l, _)) => Ok((l.relays, l.edition)),
            None => Err(E::Conflict(CP_NO_LICENSE.into())),
        }
    }

    /// Keep a signed capacity policy (the console after a step-up, `POST /v1/org/capacity`, or the signer's answer):
    /// `{org, issued, hash, signed}`.
    pub fn cp_take(&self, wire: Body) -> R<Obj> {
        let (relays, edition) = self.cp_license()?;
        let mut st = self.st.lock();
        let r = st.cp_accept(wire, relays, Some(&edition));
        drop(st);
        self.wake();
        let v = r?;
        Ok(obj([("org", Value::from(v.policy.org.clone())), ("issued", Value::from(v.policy.issued)), ("hash", Value::from(v.hash.clone())), ("signed", Value::Object(v.wire))]))
    }

    /// `POST /v1/org/capacity {session, signed}`: the issuer PC's upload (a relay admin, as `POST /v1/org/storage`).
    pub fn cp_upload(&self, session: &str, who: &Identity, signed: Body) -> R<Obj> {
        self.st.lock().check_admin(session, who)?;
        let out = self.cp_take(signed)?;
        log_info(&format!("capacity_policy_upload org={} by={}", pj::s(&out, "org"), who.principal));
        Ok(out)
    }

    /// The held capacity policy (expired or not) and the one in force now.
    pub fn cp_policy(&self) -> (Option<crate::capacity_policy::Verified>, Option<crate::capacity_policy::Policy>) {
        let mut st = self.st.lock();
        (st.cp_held(), st.cp_current(pj::now()))
    }

    /// A map the signer just signed (`POST /v1/org/storage/sign`): `{org, seq, hash, signed}`.
    pub fn sd_storage_take_signed(&self, wire: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.sd_accept(wire);
        drop(st);
        self.wake();
        let vm = r?;
        Ok(obj([("org", Value::from(vm.org)), ("seq", Value::from(vm.seq)), ("hash", Value::from(vm.hash)), ("signed", Value::Object(vm.wire))]))
    }

    /// `GET /v1/org/storage?org=<id>[&sha256=<hex>]` -> `{signed}`: the org's newest map, or that exact kept map,
    /// only to a person whose domain is in the org's current policy `domains`. Anyone else, and a map the relay does
    /// not hold, get the same 404 `{"error": "not found"}`.
    pub fn sd_storage_get(&self, who: &Identity, org: &str, sha256: &str) -> R<Obj> {
        let mut st = self.st.lock();
        let covered = st.pc_current().iter().any(|p| pj::text_of(p, "org") == org && op::covers(p, &who.principal));
        let wire = if covered { st.sd_maps().and_then(|m| m.get(org, sha256)).cloned() } else { None };
        match wire {
            Some(w) => Ok(obj([("signed", Value::Object(w))])),
            None => Err(E::NotFound(SD_NOT_FOUND.into())),
        }
    }

    // ── apps directory ──

    /// `GET /v1/apps` -> `{apps}`: every app of every current signed policy (display only; devices check the policies
    /// themselves).
    pub fn pc_apps(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        let mut policies = st.pc_current();
        policies.sort_by_key(|p| pj::s(p, "org"));
        let mut apps = Vec::new();
        for policy in &policies {
            for app in policy.get("apps").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
                apps.push(Value::Object(with(app, obj([("org", policy.get("org").cloned().unwrap_or(Value::Null)), ("label", policy.get("label").cloned().unwrap_or(Value::Null))]))));
            }
        }
        Ok(obj([("apps", Value::Array(apps))]))
    }

    fn pc_icon_path(st: &State, digest: &str) -> Option<PathBuf> {
        st.pc.state_dir.as_ref().map(|d| d.join(ICON_DIR).join(format!("{digest}.png")))
    }

    /// `GET /v1/apps/icon?sha256=`: the PNG named `icon_sha256` by a current policy's app (404 otherwise), with the
    /// answer's headers.
    pub fn pc_icon_get(&self, digest: &str) -> R<parity::EmojiFile> {
        let digest = digest.to_lowercase();
        let gone = || E::NotFound("no such icon".into());
        let data = {
            let mut st = self.st.lock();
            let named = st.pc_current().iter().any(|p| p.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| a.get("icon_sha256").and_then(Value::as_str) == Some(digest.as_str())));
            if !hex64(&digest) || !named {
                return Err(gone());
            }
            match Self::pc_icon_path(&st, &digest) {
                Some(path) => read_bytes(&path),
                None => st.pc.icons_mem.get(&digest).cloned().unwrap_or_default(),
            }
        };
        if data.is_empty() || crate::codec::sha256_hex(&data) != digest {
            return Err(gone());
        }
        let headers = vec![
            ("Content-Type", "image/png".to_string()),
            ("Content-Length", data.len().to_string()),
            ("X-Content-Type-Options", "nosniff".to_string()),
            ("Content-Security-Policy", "default-src 'none'".to_string()),
            ("Cache-Control", ICON_CACHE.to_string()),
        ];
        Ok((headers, data))
    }

    /// `POST /v1/apps/icon {png}` (base64, at most 64 KB): a relay admin, or an admin of an org whose policy names that
    /// icon.
    pub fn pc_icon_put(&self, session: &str, who: &Identity, png: Body) -> R<Obj> {
        let Some(data) = pj::b64_strict(&pj::str_or(png)) else { return bad("png must be base64") };
        if data.is_empty() || data.len() > ICON_MAX || !data.starts_with(PNG) {
            return bad("an app icon is a PNG of at most 64 KB");
        }
        let digest = crate::codec::sha256_hex(&data);
        {
            let mut st = self.st.lock();
            st.session(session, who)?;
            let mine = st.pc_current().iter().any(|p| strings(p.get("admins")).contains(&who.principal) && p.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| a.get("icon_sha256").and_then(Value::as_str) == Some(digest.as_str())));
            if !st.admins.contains(&who.principal) && !mine {
                return forbidden(HOLD_WHO);
            }
            match Self::pc_icon_path(&st, &digest) {
                Some(path) => write_atomic(&path, &data).map_err(|e| E::Internal(e.to_string()))?,
                None => {
                    st.pc.icons_mem.insert(digest.clone(), data.clone());
                }
            }
        }
        log_info(&format!("app_icon sha256={digest} by={} bytes={}", who.principal, data.len()));
        Ok(obj([("sha256", Value::from(digest))]))
    }

    fn pc_background_path(st: &State, digest: &str) -> Option<PathBuf> {
        st.pc.state_dir.as_ref().map(|d| d.join(BACKGROUND_DIR).join(format!("{digest}.jpg")))
    }

    fn pc_team_image(policy: &Obj) -> Option<&str> {
        policy.get("video").and_then(|v| v.get("team_image")).and_then(Value::as_str)
    }

    /// BG-1 section 3, `GET /v1/org/background?sha256=`: the JPEG a current policy's `video.team_image` names (404
    /// otherwise), with the answer's headers.
    pub fn pc_background_get(&self, digest: &str) -> R<parity::EmojiFile> {
        let digest = digest.to_lowercase();
        let gone = || E::NotFound("no such background".into());
        let data = {
            let mut st = self.st.lock();
            let named = st.pc_current().iter().any(|p| Self::pc_team_image(p) == Some(digest.as_str()));
            if !hex64(&digest) || !named {
                return Err(gone());
            }
            match Self::pc_background_path(&st, &digest) {
                Some(path) => read_bytes(&path),
                None => st.pc.backgrounds_mem.get(&digest).cloned().unwrap_or_default(),
            }
        };
        if data.is_empty() || crate::codec::sha256_hex(&data) != digest {
            return Err(gone());
        }
        let headers = vec![
            ("Content-Type", "image/jpeg".to_string()),
            ("Content-Length", data.len().to_string()),
            ("X-Content-Type-Options", "nosniff".to_string()),
            ("Content-Security-Policy", "default-src 'none'".to_string()),
            ("Cache-Control", ICON_CACHE.to_string()),
        ];
        Ok((headers, data))
    }

    /// BG-1 section 3, `POST /v1/org/background {jpeg}` (base64, a JPEG of at most 1.5 MB): a relay admin, or an
    /// admin (policy `admins` or signer `org_admins`) of an org whose current policy names that digest.
    pub fn pc_background_put(&self, session: &str, who: &Identity, jpeg: Body) -> R<Obj> {
        let Some(data) = pj::b64_strict(&pj::str_or(jpeg)) else { return bad(BACKGROUND_BAD) };
        if data.is_empty() || data.len() > BACKGROUND_MAX || !data.starts_with(JPEG) {
            return bad(BACKGROUND_BAD);
        }
        let digest = crate::codec::sha256_hex(&data);
        {
            let mut st = self.st.lock();
            st.session(session, who)?;
            let terms = st.pc_terms();
            let mine = st.pc_current().iter().any(|p| {
                Self::pc_team_image(p) == Some(digest.as_str())
                    && (strings(p.get("admins")).contains(&who.principal)
                        || terms.org_admins.get(&pj::text_of(p, "org")).is_some_and(|l| l.contains(&who.principal)))
            });
            if !st.admins.contains(&who.principal) && !mine {
                return forbidden(HOLD_WHO);
            }
            match Self::pc_background_path(&st, &digest) {
                Some(path) => write_atomic(&path, &data).map_err(|e| E::Internal(e.to_string()))?,
                None => {
                    st.pc.backgrounds_mem.insert(digest.clone(), data.clone());
                }
            }
        }
        log_info(&format!("org_background sha256={digest} by={} bytes={}", who.principal, data.len()));
        Ok(obj([("sha256", Value::from(digest))]))
    }

    // ── app and archive sessions ──

    /// `POST /v1/apps/c/hello {}`: an app's or archive's session (its person routes take it as `session`; it is never
    /// in the directory or presence) and `{principal, kind, org, enclave, min_client, session, signer_policy,
    /// org_policies}`.
    pub fn pc_apps_hello(&self, who: &Identity, address: &str, min_client: Obj) -> R<Obj> {
        if who.kind != "app" && who.kind != "archive" {
            return forbidden(APPS_ONLY);
        }
        if !who.own_device() {
            return forbidden(ce::DEVICE_ONLY);
        }
        let org = who.orgs.first().cloned().unwrap_or_default();
        let mut st = self.st.lock();
        let old: Vec<String> = st.sessions_of(&who.principal).filter(|s| s.who.device == who.device).map(|s| s.session_id.clone()).collect();
        for id in old {
            st.end_session(&id, "replaced", false);
        }
        // a service hears no presence (SC-1a, meet_fanout.rs)
        let session = Session::open(who, address, obj([("app", Value::from("service"))]), true, 0);
        let sid = session.session_id.clone();
        st.add_session(session);
        let hello = st.pc_hello();
        let reply = obj([
            ("principal", Value::from(who.principal.clone())),
            ("kind", Value::from(who.kind.clone())),
            ("org", Value::from(org.clone())),
            ("enclave", Value::Bool(st.pc.enclave)),
            ("min_client", Value::Object(min_client)),
            ("session", Value::from(sid.clone())),
            ("signer_policy", hello.get("signer_policy").cloned().unwrap_or(Value::Null)),
            ("org_policies", hello.get("org_policies").cloned().unwrap_or(Value::Array(Vec::new()))),
        ]);
        drop(st);
        // a replaced session's waiting poll ends now
        self.wake();
        log_info(&format!("apps_hello principal={} kind={} org={org} session={sid} device={}", who.principal, who.kind, who.device));
        Ok(reply)
    }

    /// `GET /v1/apps/c/events?session=&after=&wait=`: the inbox of the service's session, held at most 30 s.
    pub fn pc_apps_events(&self, session: &str, who: &Identity, after: &str, wait: &str) -> R<Obj> {
        if who.kind != "app" && who.kind != "archive" {
            return forbidden(APPS_ONLY);
        }
        let after = m::number(Some(&Value::from(after)), "after")?.trunc() as i64;
        let wait = m::number(Some(&Value::from(wait)), "wait")?.clamp(0.0, EVENTS_WAIT);
        self.inbox(session, who, after, wait)
    }

    /// `POST /v1/apps/c/ack {seq}`: events up to `seq` were handled (they go).
    pub fn pc_apps_ack(&self, session: &str, who: &Identity, seq: Body) -> R<Obj> {
        if who.kind != "app" && who.kind != "archive" {
            return forbidden(APPS_ONLY);
        }
        let mark = m::number(seq, "seq")?.trunc() as i64;
        let st = self.st.lock();
        st.session(session, who)?;
        let s = &st.sessions[session];
        s.mailbox.touch();
        s.mailbox.drop_through(mark);
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// `GET /v1/dm/history?a=&b=` for an archive: a DM of a person its org covers.
    pub fn pc_archive_dm_history(&self, session: &str, who: &Identity, a: &str, b: &str, after: &str, limit: &str) -> R<Obj> {
        let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
        let after = m::number(Some(&Value::from(after)), "after")?;
        let most = (m::number(Some(&Value::from(limit)), "limit")?.trunc() as i64).clamp(1, DM_LIMIT_MAX) as usize;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let pair = vec![a.clone(), b.clone()];
        if a.is_empty() || b.is_empty() || !st.pc_archive_reads(who, &pair) {
            return Err(E::NotFound("nothing of that conversation is yours to read".into()));
        }
        let msgs: Vec<&Obj> = st.dms.get(&conv(&a, &b)).into_iter().flatten().filter(|m| pj::num(m, "ts") > after).collect();
        let from = msgs.len().saturating_sub(most);
        let messages: Vec<Value> = msgs[from..].iter().map(|m| Value::Object((*m).clone())).collect();
        let mut sorted = pair;
        sorted.sort();
        let mut out = obj([("messages", Value::Array(messages)), ("pair", string_list(&sorted))]);
        out.extend(st.ce_dm_view());
        Ok(out)
    }

    // ── legal holds ──

    fn pc_holds_check(&self) -> R<()> {
        if !self.st.lock().pc.holds {
            return Err(E::Conflict(HOLDS_OFF.into()));
        }
        Ok(())
    }

    /// `POST /v1/admin/holds {on, principals|cids, reason}` -> `{id}`: an org admin holds people its policy covers; a
    /// relay admin holds conversations.
    pub fn pc_holds_place(&self, session: &str, who: &Identity, on: Body, principals: Body, cids: Body, reason: Body) -> R<Obj> {
        self.pc_holds_check()?;
        let reason = reason_of(reason)?;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let mine = st.pc_org_admin_of(&who.principal);
        let admin = st.admins.contains(&who.principal);
        let mut hold = obj([
            ("id", Value::from(pj::token_hex(8))),
            ("on", on.cloned().unwrap_or(Value::Null)),
            ("reason", Value::from(reason.clone())),
            ("by", Value::from(who.principal.clone())),
            ("placed", Value::from(pj::now() as i64)),
            ("released", Value::Null),
        ]);
        let items = match on.and_then(Value::as_str) {
            Some("people") => {
                let people = channels::people(principals, "principals", HOLD_ITEMS_MAX)?;
                if people.is_empty() {
                    return bad(format!("principals must name 1 to {HOLD_ITEMS_MAX} people"));
                }
                if mine.is_empty() {
                    return forbidden(if admin { HOLD_ORG_ONLY } else { HOLD_WHO });
                }
                let Some(policy) = mine.iter().find(|p| people.iter().all(|x| op::covers(p, x))) else { return forbidden(HOLD_ORG_ONLY) };
                hold.insert("principals".into(), string_list(&people));
                hold.insert("org".into(), policy.get("org").cloned().unwrap_or(Value::Null));
                string_list(&people)
            }
            Some("conversations") => {
                if !admin {
                    return forbidden(if mine.is_empty() { HOLD_WHO } else { HOLD_RELAY_ONLY });
                }
                let Some(list) = cids.and_then(Value::as_array).filter(|l| (1..=HOLD_ITEMS_MAX).contains(&l.len())) else {
                    return bad(format!("cids must name 1 to {HOLD_ITEMS_MAX} conversations"));
                };
                let mut named: Vec<String> = Vec::new();
                for cid in list {
                    let ok = match cid.as_str() {
                        // SC-1c 9.5: a call record's cid too
                        Some(c) => c.strip_prefix("dm:").map(hex64).unwrap_or(false) || c.strip_prefix("ch:").map(|id| st.channels.contains_key(id)).unwrap_or(false) || c.strip_prefix("rec:").map(hex32).unwrap_or(false),
                        None => false,
                    };
                    if !ok {
                        return bad("each cid must be ch:<channel id>, dm:<64 hex> or rec:<32 hex>");
                    }
                    named.push(cid.as_str().unwrap_or_default().to_string());
                }
                named.sort();
                named.dedup();
                hold.insert("cids".into(), string_list(&named));
                hold.insert("org".into(), Value::from(""));
                string_list(&named)
            }
            _ => return bad("on must be people or conversations"),
        };
        let id = pj::s(&hold, "id");
        st.pc_list("holds").push(Value::Object(hold.clone()));
        st.pc_audit(&who.principal, "hold", obj([("id", Value::from(id.clone())), ("on", hold.get("on").cloned().unwrap_or(Value::Null)), ("items", items), ("reason", Value::from(reason))]));
        Ok(obj([("id", Value::from(id))]))
    }

    /// API-1 revision 4 5.2.3 step 2, the API entry beside `pc_holds_place`, first half: checks a people hold for API
    /// hold `hold` of `org`, `by` the API client's principal, and changes nothing. The org of the path must cover every
    /// principal (its newest current policy; 403 `not-covered`, naming none); 409 `holds-off` while `legal_holds` is
    /// off. Idempotent by `hold` (the record keeps it as `api`): a hold already kept is `ApiHold::Kept`. The caller
    /// audits a new hold (its relay hold id is `ApiHold::id`), then commits it with `pc_holds_commit_api`.
    pub fn pc_holds_prepare_api(&self, org: &str, hold: &str, principals: &[String], reason: &str, by: &str) -> R<ApiHold> {
        self.pc_holds_check().map_err(|_| E::Coded(409, "holds-off", HOLDS_OFF.into()))?;
        let reason = reason_of(Some(&Value::from(reason)))?;
        let record = {
            let mut st = self.st.lock();
            let found = st.pc_list("holds").iter().filter_map(Value::as_object).find(|h| h.get("api").and_then(Value::as_str) == Some(hold)).map(|h| pj::s(h, "id"));
            if let Some(id) = found {
                return Ok(ApiHold::Kept(id));
            }
            let mut people: Vec<String> = principals.iter().map(|p| p.trim().to_lowercase()).collect();
            people.sort();
            people.dedup();
            if people.is_empty() || people.len() > HOLD_ITEMS_MAX {
                return bad(format!("principals must name 1 to {HOLD_ITEMS_MAX} people"));
            }
            let covered = st.pc_current().into_iter().find(|p| p.get("org").and_then(Value::as_str) == Some(org)).is_some_and(|p| people.iter().all(|x| service_kind(x).is_empty() && op::covers(&p, x)));
            if !covered {
                return Err(E::Coded(403, "not-covered", "A principal is not covered by the organization's policy.".into()));
            }
            obj([
                ("id", Value::from(pj::token_hex(8))),
                ("on", Value::from("people")),
                ("reason", Value::from(reason)),
                ("by", Value::from(by)),
                ("placed", Value::from(pj::now() as i64)),
                ("released", Value::Null),
                ("principals", string_list(&people)),
                ("org", Value::from(org)),
                ("api", Value::from(hold)),
            ])
        };
        Ok(ApiHold::New(record))
    }

    /// The second half of `pc_holds_prepare_api`: a new hold is kept (or the one a concurrent request kept first is
    /// found) and state.json is written and synced before Ok, also for a hold kept before, so no hold is acknowledged
    /// that a restart would lose. Ok is (the relay hold id, whether it was placed now); 503 `unavailable` when the
    /// state cannot be written (the hold stays in memory and the upkeep writes it again; the console's retry finds it).
    pub fn pc_holds_commit_api(&self, plan: ApiHold) -> R<(String, bool)> {
        let placed = match plan {
            ApiHold::Kept(id) => (id, false),
            ApiHold::New(record) => {
                let mut st = self.st.lock();
                let hold = pj::s(&record, "api");
                let found = st.pc_list("holds").iter().filter_map(Value::as_object).find(|h| h.get("api").and_then(Value::as_str) == Some(hold.as_str())).map(|h| pj::s(h, "id"));
                match found {
                    Some(id) => (id, false),
                    None => {
                        let id = pj::s(&record, "id");
                        let by = pj::s(&record, "by");
                        let detail = obj([
                            ("id", Value::from(id.clone())),
                            ("on", Value::from("people")),
                            ("items", record.get("principals").cloned().unwrap_or(Value::Null)),
                            ("reason", record.get("reason").cloned().unwrap_or(Value::Null)),
                            ("api", Value::from(hold)),
                        ]);
                        st.pc_list("holds").push(Value::Object(record));
                        st.pc_audit(&by, "hold", detail);
                        st.dirty = true;
                        (id, true)
                    }
                }
            }
        };
        self.save_synced().map_err(|e| {
            log_warn(&format!("api hold {} not acknowledged: {e}", placed.0));
            E::Coded(503, "unavailable", "The relay could not keep the hold; try again.".into())
        })?;
        Ok(placed)
    }

    /// Tests: legal holds on, and a current policy of `org` covering `domain`.
    #[cfg(test)]
    pub(crate) fn pc_test_holds(&self, org: &str, domain: &str) {
        self.st.lock().pc.holds = true;
        self.pc_test_policy(org, domain, &Obj::new());
    }

    /// Tests: a current policy of `org` covering `domain`, with the fields of `extra` (replacing the org's).
    #[cfg(test)]
    pub(crate) fn pc_test_policy(&self, org: &str, domain: &str, extra: &Obj) {
        let mut policy = serde_json::json!({"org": org, "domains": [domain], "expires": pj::now() as i64 + 86_400}).as_object().cloned().unwrap_or_default();
        policy.extend(extra.clone());
        let verified = op::Verified { wire: Obj::new(), policy, org: org.into(), label: org.into(), seq: 1, hash: String::new(), signer: "root".into() };
        self.st.lock().pc.store.get_or_insert_with(op::Store::default).newest.insert(org.into(), verified);
    }

    /// API-1 revision 4 2.5 `api-hold-status`: whether the relay hold of API hold `hold` is released, None when this
    /// relay holds none for it.
    pub fn pc_api_hold_released(&self, hold: &str) -> Option<bool> {
        let mut st = self.st.lock();
        st.pc_list("holds").iter().filter_map(Value::as_object).find(|h| h.get("api").and_then(Value::as_str) == Some(hold)).map(|h| pj::truthy(h.get("released")))
    }

    /// AC-1 3.7 (M10): whether `principal` may hold these people (an org admin whose policy covers all of them), the
    /// rule an approver of a people hold must meet as its requester did.
    pub fn pc_may_hold_people(&self, principal: &str, people: &[String]) -> bool {
        let mut st = self.st.lock();
        let mine = st.pc_org_admin_of(principal);
        !people.is_empty() && mine.iter().any(|p| people.iter().all(|x| op::covers(p, x)))
    }

    /// AC-1 4.9: how many `org_admins` the signer's policy names for an organization.
    pub fn pc_org_admin_count(&self, org: &str) -> usize {
        let mut st = self.st.lock();
        st.pc_terms().org_admins.get(org).map(Vec::len).unwrap_or(0)
    }

    /// `GET /v1/admin/holds` -> `{holds, on}` (relay admins: all; org admins: their org's).
    pub fn pc_holds_list(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        let mine = st.pc_org_admin_of(&who.principal);
        if !st.admins.contains(&who.principal) && mine.is_empty() {
            return forbidden(HOLD_WHO);
        }
        let all: Vec<Obj> = st.pc_list("holds").iter().filter_map(Value::as_object).cloned().collect();
        let holds: Vec<Value> = all.into_iter().filter(|h| st.pc_hold_visible(who, h, &mine)).map(Value::Object).collect();
        Ok(obj([("holds", Value::Array(holds)), ("on", Value::Bool(st.pc.holds))]))
    }

    /// `POST /v1/admin/holds/release {id, reason}`: whoever may place that kind of hold releases it; what no hold covers
    /// any more leaves the hold store.
    pub fn pc_holds_release(&self, session: &str, who: &Identity, hold_id: Body, reason: Body) -> R<Obj> {
        self.pc_holds_check()?;
        let reason = reason_of(reason)?;
        let mut st = self.st.lock();
        st.session(session, who)?;
        let mine = st.pc_org_admin_of(&who.principal);
        let wanted = hold_id.cloned().unwrap_or(Value::Null);
        let found = st.pc_list("holds").iter().position(|h| h.as_object().map(|h| h.get("id") == Some(&wanted)).unwrap_or(false));
        let Some(i) = found else { return Err(E::NotFound(NO_HOLD.into())) };
        let hold = st.pc_list("holds")[i].as_object().cloned().unwrap_or_default();
        if !st.pc_hold_visible(who, &hold, &mine) {
            return Err(E::NotFound(NO_HOLD.into()));
        }
        let on = pj::text_of(&hold, "on");
        if on == "conversations" && !st.admins.contains(&who.principal) {
            return forbidden(HOLD_RELAY_ONLY);
        }
        if on == "people" && !mine.iter().any(|p| p.get("org") == hold.get("org")) {
            return forbidden(HOLD_ORG_ONLY);
        }
        let id = hold.get("id").cloned().unwrap_or(Value::Null);
        if !pj::truthy(hold.get("released")) {
            let released = Value::from(pj::now() as i64);
            if let Some(h) = st.pc_list("holds")[i].as_object_mut() {
                h.insert("released".into(), released);
                h.insert("release_reason".into(), Value::from(reason.clone()));
                h.insert("released_by".into(), Value::from(who.principal.clone()));
            }
            st.pc_audit(&who.principal, "release", obj([("id", id.clone()), ("reason", Value::from(reason))]));
            st.pc_unkeep();
        }
        let released = st.pc_list("holds")[i].get("released").cloned().unwrap_or(Value::Null);
        Ok(obj([("id", id), ("released", released)]))
    }

    // ── the SSO service and its admins ──

    /// `POST /v1/sso/c/hello {asks}` -> `{enclave, signer_policy, min_client, approvals, stops}`: the service's waiting
    /// requests are kept for the admins; the admins' answers since its last hello go back (each once). FE-1p 3.7: the
    /// answer says `signed_orgs: true` and `org_labels` (`migrating` or `retired`); while migrating the relay records,
    /// for a serial of the signer policy's `sso_services`, the hello's time and whether it said `signed_orgs: true`.
    pub fn pc_sso_hello(&self, who: &Identity, asks: Body, signed_orgs: Body, min_client: Obj) -> R<Obj> {
        if who.kind != "sso" {
            return forbidden(SSO_ONLY);
        }
        let mut checked = asks_of(asks)?;
        let mut st = self.st.lock();
        st.orgs_sso_hello(&who.serial, signed_orgs == Some(&Value::Bool(true)), pj::now() as i64);
        let org_labels = if st.orgs_retired() { "retired" } else { "migrating" };
        for ask in checked.iter_mut() {
            let org = st.pc_ask_org(ask, &who.orgs);
            ask.insert("org".into(), Value::from(org));
        }
        // IC-1 5.7: a held merge ask the posting service signed for a provider the registry names it for
        let terms = st.pc_terms();
        for ask in checked.iter_mut() {
            if let Some(person) = held_stop_principal(ask, &who.cert_pem, &who.serial, &terms) {
                ask.insert("stop_principal".into(), Value::from(person));
            }
        }
        let before = st.pc_map("sso").get(&who.serial).and_then(Value::as_object).cloned().unwrap_or_default();
        let old: Vec<Value> = before.get("asks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).map(|a| a.get("id").cloned().unwrap_or(Value::Null)).collect();
        let row = obj([("orgs", string_list(&who.orgs)), ("asks", Value::Array(checked.iter().cloned().map(Value::Object).collect())), ("ts", Value::from(pj::now() as i64))]);
        st.pc_map("sso").insert(who.serial.clone(), Value::Object(row));
        let ids: Vec<String> = checked.iter().map(|a| pj::text_of(a, "id")).collect();
        st.pc.sso_answered.retain(|(serial, id), _| *serial != who.serial || ids.contains(id));
        let fresh: Vec<Obj> = checked.iter().filter(|a| !old.contains(a.get("id").unwrap_or(&Value::Null))).cloned().collect();
        if !fresh.is_empty() {
            st.dirty = true;
            let mut admins: Vec<String> = Vec::new();
            for p in st.pc_everyone() {
                if fresh.iter().any(|a| st.pc_ask_visible(&p, a)) {
                    admins.push(p);
                }
            }
            st.tell(&admins, &obj([("type", Value::from("sso_ask")), ("count", Value::from(fresh.len()))]), None);
        }
        let mut out = st.pc.sso_out.shift_remove(&who.serial).unwrap_or_default();
        // IC-1 5.7: a proved stop of a held ask goes again in every hello while the service still advertises the ask
        // (its signer call may have failed); it is dropped once the ask is gone (stopped or settled)
        let held: Vec<Value> = st.pc_map("held_stops").get(&who.serial).and_then(Value::as_array).cloned().unwrap_or_default();
        let live: Vec<Value> = held.iter().filter(|s| s.get("id").and_then(Value::as_str).is_some_and(|id| ids.iter().any(|x| x == id))).cloned().collect();
        if live.len() != held.len() {
            if live.is_empty() {
                st.pc_map("held_stops").remove(&who.serial);
            } else {
                st.pc_map("held_stops").insert(who.serial.clone(), Value::Array(live.clone()));
            }
            st.dirty = true;
        }
        out.stops.extend(live);
        let now = pj::now();
        let approvals: Obj = out.approvals.into_iter().filter(|(_, (_, at))| now - at < SSO_APPROVAL_TTL).map(|(k, (row, _))| (k, Value::Object(row))).collect();
        let signer_policy = st.pc_part().get("signer_policy").cloned().unwrap_or(Value::Null);
        // ID-1: the served orgs' newest policies (the importer's base) and the admins' read-again asks for providers
        // registered to this service (each once)
        let org_policies: Vec<Value> = st.pc_store().map(|s| s.current()).unwrap_or_default().into_iter().filter(|w| w.get("policy").and_then(|p| p.get("org")).and_then(Value::as_str).is_some_and(|o| who.orgs.iter().any(|x| x == o))).collect();
        let imports: Vec<Value> = st
            .pc
            .id_imports
            .remove(&m::serial(&who.serial))
            .unwrap_or_default()
            .into_iter()
            .map(|(org, provider)| Value::Object(obj([("org", Value::from(org)), ("provider", Value::from(provider))])))
            .collect();
        let root_crl_pem = st.pc_root_crl_pem();
        let reply = obj([
            ("enclave", Value::Bool(st.pc.enclave)),
            ("signer_policy", signer_policy),
            ("min_client", Value::Object(min_client)),
            ("approvals", Value::Object(approvals)),
            ("stops", Value::Array(out.stops)),
            ("org_policies", Value::Array(org_policies)),
            ("root_crl_pem", Value::from(root_crl_pem)),
            ("imports", Value::Array(imports)),
            ("capabilities", capabilities()),
            ("signed_orgs", Value::Bool(true)),
            ("org_labels", Value::from(org_labels)),
        ]);
        drop(st);
        self.wake();
        Ok(reply)
    }

    /// `GET /v1/sso/asks` -> `{asks, adds}`: the SSO requests this admin may answer and the pending adds of channels it
    /// is an admin of.
    pub fn pc_sso_asks(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        st.session(session, who)?;
        let mut rows: Vec<(String, Obj)> = st.pc_map("sso").iter().filter_map(|(k, v)| v.as_object().map(|o| (k.clone(), o.clone()))).collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let mut asks = Vec::new();
        for (serial, row) in rows {
            for a in row.get("asks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
                let answered = st.pc.sso_answered.contains_key(&(serial.clone(), pj::text_of(a, "id")));
                if answered {
                    continue;
                }
                if st.pc_ask_admin(&who.principal, a) {
                    let mut shown = a.clone();
                    shown.remove("stop_principal");
                    asks.push(Value::Object(with(&shown, obj([("service", Value::from(serial.clone()))]))));
                } else if st.pc_ask_visible(&who.principal, a) {
                    let id = pj::text_of(a, "id");
                    let sent = st.pc_map("held_stops").get(&serial).and_then(Value::as_array).is_some_and(|l| l.iter().any(|s| s.get("id").and_then(Value::as_str) == Some(id.as_str())));
                    let mut view = stop_view(a, &serial);
                    // the card says the stop has not reached the signer yet while this is true (5.7)
                    view.insert("stop_sent".into(), Value::Bool(sent));
                    asks.push(Value::Object(view));
                }
            }
        }
        let all: Vec<Obj> = st.pc_list("adds").iter().filter_map(Value::as_object).cloned().collect();
        let adds: Vec<Value> = all.into_iter().filter(|a| st.pc_add_visible(&who.principal, a)).map(Value::Object).collect();
        Ok(obj([("asks", Value::Array(asks)), ("adds", Value::Array(adds))]))
    }

    /// `POST /v1/sso/answer {id, answer, proof?, ts?, service?}`: `approve` (the admin's device proof over
    /// `approve_subject(kind, id, subject, "approve")`) or `stop` an SSO request, or `done` with a pending add.
    #[allow(clippy::too_many_arguments)]
    pub fn pc_sso_answer(&self, session: &str, who: &Identity, ask_id: Body, answer: Body, proof: Body, ts: Body, service: Body) -> R<Obj> {
        let ask_id = pj::str_or(ask_id);
        let answer = pj::str_or(answer);
        let service = pj::str_or(service);
        let mut st = self.st.lock();
        st.session(session, who)?;
        if answer == "done" {
            let all: Vec<Obj> = st.pc_list("adds").iter().filter_map(Value::as_object).cloned().collect();
            let Some(add) = all.into_iter().find(|a| pj::text_of(a, "id") == ask_id) else {
                // IC-1 5.7: `done` on a held ask the caller sees only as its stop_principal
                let rows: Vec<Value> = st.pc_map("sso").values().cloned().collect();
                let held = rows.iter().flat_map(|r| r.get("asks").and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|a| a.as_object().cloned()).any(|a| pj::text_of(&a, "id") == ask_id && pj::text_of(&a, "stop_principal") == who.principal);
                if held {
                    return forbidden(STOP_ONLY);
                }
                return Err(E::NotFound(NO_ASK.into()));
            };
            if !st.pc_add_visible(&who.principal, &add) {
                return Err(E::NotFound(NO_ASK.into()));
            }
            st.pc_list("adds").retain(|a| a.as_object() != Some(&add));
            st.dirty = true;
            return Ok(obj([("ok", Value::Bool(true))]));
        }
        let rows: Vec<(String, Value)> = st.pc_map("sso").iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut found: Option<(String, Obj)> = None;
        for (serial, row) in rows {
            if !service.is_empty() && serial != service {
                continue;
            }
            for ask in row.get("asks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
                if pj::text_of(ask, "id") == ask_id && st.pc_ask_visible(&who.principal, ask) {
                    found = Some((serial.clone(), ask.clone()));
                }
            }
        }
        let Some((serial, ask)) = found.filter(|(serial, _)| !st.pc.sso_answered.contains_key(&(serial.clone(), ask_id.clone()))) else {
            return Err(E::NotFound(NO_ASK.into()));
        };
        let admin = st.pc_ask_admin(&who.principal, &ask);
        if !admin && answer != "stop" {
            return forbidden(STOP_ONLY);
        }
        // IC-1 5.7: the stop of a held merge ask carries the device proof of the session's own certificate. It is kept
        // (state.json) and sent in every hello while the service still advertises the ask, never marked answered here:
        // a signer outage on the service's side must not lose it.
        if answer == "stop" && !pj::text_of(&ask, "stop_principal").is_empty() {
            if !pj::truthy(proof) || !pj::truthy(ts) {
                return bad("stop needs your device's proof");
            }
            if who.cert_pem.is_empty() || who.kind != "person" {
                return forbidden("stop from one of your devices");
            }
            let stop = Value::Object(obj([
                ("id", Value::from(ask_id.clone())),
                ("cert_pem", Value::from(who.cert_pem.clone())),
                ("proof", Value::from(pj::py_str(proof.unwrap_or(&Value::Null)))),
                ("ts", proof_ts(ts)),
            ]));
            let mut kept: Vec<Value> = st.pc_map("held_stops").get(&serial).and_then(Value::as_array).cloned().unwrap_or_default();
            kept.retain(|s| s.get("id").and_then(Value::as_str) != Some(ask_id.as_str()));
            kept.push(stop);
            st.pc_map("held_stops").insert(serial.clone(), Value::Array(kept));
            st.dirty = true;
            drop(st);
            log_info(&format!("sso_answer id={} kind={} answer=stop held=True by={}", kv(&ask_id), pj::s(&ask, "kind"), who.principal));
            return Ok(obj([("ok", Value::Bool(true))]));
        }
        let out = st.pc.sso_out.entry(serial.clone()).or_default();
        match answer.as_str() {
            "approve" => {
                if !pj::truthy(proof) {
                    return bad("approve needs your device's proof");
                }
                if who.cert_pem.is_empty() {
                    return forbidden("approve from one of your devices");
                }
                let row = obj([
                    ("cert_pem", Value::from(who.cert_pem.clone())),
                    ("kind", ask.get("kind").cloned().unwrap_or(Value::Null)),
                    ("id", Value::from(ask_id.clone())),
                    ("proof", Value::from(pj::py_str(proof.unwrap_or(&Value::Null)))),
                    ("ts", proof_ts(ts)),
                ]);
                out.approvals.insert(ask_id.clone(), (row, pj::now()));
            }
            "stop" => {
                let bare = Value::from(ask_id.clone());
                if !out.stops.contains(&bare) {
                    out.stops.push(bare);
                }
            }
            _ => return bad("answer must be approve, stop or done"),
        }
        st.pc.sso_answered.insert((serial, ask_id.clone()), pj::now());
        drop(st);
        log_info(&format!("sso_answer id={} kind={} answer={answer} by={}", kv(&ask_id), pj::s(&ask, "kind"), who.principal));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// `POST /v1/sso/c/org-member {principal, org, on}`: the relay's directory only (coverage never comes from it).
    /// FE-1p 2.3: kept while migrating (a write for a resolved principal changes only the kept typed entry); presence
    /// and one bridge re-check when the effective org changed; 403 once organization labels are retired (3.6).
    pub fn pc_sso_org_member(&self, who: &Identity, principal: Body, org: Body, on: Body) -> R<Obj> {
        if who.kind != "sso" {
            return forbidden(SSO_ONLY);
        }
        let principal = m::principal(principal);
        let org = pj::str_or(org);
        let Some(Value::Bool(on)) = on else { return bad("on must be true or false") };
        if !who.orgs.contains(&org) {
            return forbidden(NOT_SERVED);
        }
        {
            let mut st = self.st.lock();
            if st.pc_sso_domain(who, &principal)? != org {
                return forbidden(NOT_SERVED);
            }
            let label = st.pc_store().and_then(|s| s.newest.get(&org)).map(|v| v.label.clone()).unwrap_or_else(|| org.clone());
            st.orgs_sso_write(&principal, &org, &label, *on)?;
        }
        self.wake();
        log_info(&format!("sso_org_member principal={principal} org={org} on={}", if *on { "True" } else { "False" }));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// `POST /v1/sso/c/pending-add {principal, cid, idp, group}`: a bridgeable channel takes the person at once; an
    /// encrypted one queues an add its admins' devices sign (the relay never writes membership of an encrypted
    /// conversation).
    pub fn pc_sso_pending_add(&self, who: &Identity, principal: Body, cid: Body, idp: Body, group: Body) -> R<Obj> {
        if who.kind != "sso" {
            return forbidden(SSO_ONLY);
        }
        let principal = m::principal(principal);
        let cid = pj::str_or(cid);
        let cid = cid.strip_prefix("ch:").map(str::to_string).unwrap_or(cid);
        let idp = short(idp, "idp", 64, true)?;
        let group = short(group, "group", 200, true)?;
        let mut st = self.st.lock();
        let r = (|| -> R<Obj> {
            st.pc_sso_domain(who, &principal)?;
            let Some(ch) = st.channel(&cid).cloned() else { return Err(E::NotFound(channels::NO_CHANNEL.into())) };
            let mut members = channels::members_of(Some(&ch));
            if members.contains(&principal) {
                return Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("member"))]));
            }
            // FE-1p 4.4: an SSO pending add is a join point
            st.sharing_join(State::sharing_kind(&ch), &members, std::slice::from_ref(&principal))?;
            if pj::truthy(ch.get("bridgeable")) {
                if pj::truthy(ch.get("archived")) {
                    return bad("this channel is archived");
                }
                let cap = st.ce_cap(&cid);
                if members.len() >= cap {
                    return bad(format!("this channel is full ({cap} people)"));
                }
                members.push(principal.clone());
                st.channel_mut(&cid).insert("members".into(), string_list(&members));
                let last = st.last_ts(&cid);
                st.mark_read(std::slice::from_ref(&principal), &cid, last);
                st.dirty = true;
                let view = st.channel(&cid).cloned().unwrap_or_default();
                st.tell(&members, &obj([("type", Value::from("channel")), ("why", Value::from("invited")), ("channel", Value::Object(view)), ("by", Value::from(who.principal.clone()))]), None);
                st.bridge_recheck("relay", Some(&cid), None);
                log_info(&format!("sso_pending_add channel={cid} principal={principal} state=added"));
                return Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("added"))]));
            }
            let queued = st.pc_list("adds").iter().filter_map(Value::as_object).find(|a| a.get("principal").and_then(Value::as_str) == Some(principal.as_str()) && a.get("cid").and_then(Value::as_str) == Some(cid.as_str())).map(|a| a.get("id").cloned().unwrap_or(Value::Null));
            if let Some(id) = queued {
                return Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("queued")), ("id", id)]));
            }
            let name = st.directory.get(&principal).and_then(Value::as_object).map(|e| pj::s(e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| principal.clone());
            let conv_name = match pj::s(&ch, "name") {
                n if n.is_empty() => "this group chat".to_string(),
                n => format!("#{n}"),
            };
            let shown = if idp.is_empty() { "Your sign-in service" } else { idp.as_str() };
            let id = pj::token_hex(8);
            let add = obj([
                ("id", Value::from(id.clone())),
                ("principal", Value::from(principal.clone())),
                ("cid", Value::from(cid.clone())),
                ("idp", Value::from(idp.clone())),
                ("group", Value::from(group.clone())),
                ("ts", Value::from(pj::now() as i64)),
                ("prompt", Value::from(format!("{shown} asks to add {name} to {conv_name}. Add?"))),
            ]);
            let adds = st.pc_list("adds");
            adds.push(Value::Object(add.clone()));
            if adds.len() > SSO_ADDS_MAX {
                let cut = adds.len() - SSO_ADDS_MAX;
                adds.drain(..cut);
            }
            st.dirty = true;
            let mut admins = Vec::new();
            for p in &members {
                if st.pc_add_visible(p, &add) {
                    admins.push(p.clone());
                }
            }
            st.tell(&admins, &obj([("type", Value::from("sso_add")), ("id", Value::from(id.clone())), ("channel", Value::from(cid.clone()))]), None);
            log_info(&format!("sso_pending_add channel={cid} principal={principal} state=queued"));
            Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("queued")), ("id", Value::from(id))]))
        })();
        drop(st);
        self.wake();
        r
    }

    /// Every session hears `crl`: fetch the revocation list now. NT-1 section 3.4: each registered iPhone that is
    /// not live for push gets one background push about it (`this_update`: the new CRL's thisUpdate, seconds).
    pub fn pc_tell_crl(&self, this_update: i64) {
        let mut st = self.st.lock();
        let everyone = st.pc_everyone();
        st.tell(&everyone, &obj([("type", Value::from("crl"))]), None);
        st.nt_crl(this_update);
        drop(st);
        self.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// IC-1 R4-6: the SSO service's `held-<seq>-not-applied` notice is an ask of kind `merge_notice`; refusing the
    /// kind dropped every notice.
    #[test]
    fn asks_take_the_merge_notice_kind() {
        let notice = json!([{"id": "held-7-not-applied", "kind": "merge_notice", "principal": "carol@acme.com",
                             "idp": "authentik", "prompt": "The held connection was not applied.", "buttons": ["OK"]}]);
        let got = asks_of(Some(&notice)).expect("a merge_notice ask is taken");
        assert_eq!(got[0]["kind"], json!("merge_notice"));
        let other = json!([{"id": "x", "kind": "something_else"}]);
        assert!(asks_of(Some(&other)).is_err());
    }

    /// RR-1: a suspended principal's web port identity is refused like its app's, and the ID-1 sweep ends its web
    /// port sessions.
    #[test]
    fn a_suspended_principal_loses_web_access() {
        let hub = Hub::new(None, &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        let ann = Identity { principal: "ann@x".into(), name: "ANN".into(), device: "aaaaaaaaaaaaaaaa".into(), kind: "web".into(), ..Default::default() };
        let auth = hub.wa_test_session(ann.clone());
        assert!(hub.wa_session(&auth).is_ok() && hub.wa_refused(&ann).is_none());
        hub.st.lock().pc_map("suspended").insert("ann@x".into(), json!({}));
        assert_eq!(hub.wa_refused(&ann).map(|e| e.message()), Some(SUSPENDED.to_string()));
        hub.st.lock().pc_id_sweep(pj::now());
        assert_eq!(hub.wa_session(&auth).unwrap_err(), crate::meet_hub::wa::SIGN_IN);
    }

    #[test]
    fn the_route_allow_list_confines_each_service_kind() {
        assert_eq!(service_confined("app", "GET", "/v1/whoami"), "");
        assert_eq!(service_confined("app", "POST", "/v1/hello"), APP_ROUTES_ONLY);
        assert_eq!(service_confined("archive", "POST", "/v1/dm"), APP_ROUTES_ONLY);
        assert_eq!(service_confined("archive", "POST", "/v1/chat/log"), "");
        assert_eq!(service_confined("sso", "GET", "/v1/crl"), "");
        assert_eq!(service_confined("sso", "GET", "/v1/whoami"), SSO_ROUTES_ONLY);
        assert_eq!(service_confined("connector", "GET", "/healthz"), bridge::ROUTES_ONLY);
        assert_eq!(service_confined("connector", "POST", "/v1/bridge/c/hello"), "");
        assert_eq!(service_confined("person", "POST", "/v1/anything"), "");
        assert_eq!(service_confined("app", "PUT", "/v1/whoami"), APP_ROUTES_ONLY);
        // AI-1 revision 6 R6.5: the gateway takes and answers sealed requests; only a person's device asks
        assert_eq!(service_confined("app", "GET", "/v1/ai/sealed/next"), "");
        assert_eq!(service_confined("app", "POST", "/v1/ai/sealed/answer"), "");
        assert_eq!(service_confined("app", "POST", "/v1/ai/sealed"), APP_ROUTES_ONLY);
        assert_eq!(service_confined("archive", "POST", "/v1/ai/sealed/answer"), APP_ROUTES_ONLY);
    }

    #[test]
    fn the_sso_service_reaches_the_id1_routes_only_by_post() {
        for path in ["/v1/sso/c/propose", "/v1/sso/c/suspend", "/v1/sso/c/unsuspend", "/v1/sso/c/status"] {
            assert_eq!(service_confined("sso", "POST", path), "");
            assert_eq!(service_confined("sso", "GET", path), SSO_ROUTES_ONLY);
            assert_eq!(service_confined("app", "POST", path), APP_ROUTES_ONLY);
        }
        assert_eq!(service_confined("sso", "GET", "/v1/org/proposals"), SSO_ROUTES_ONLY);
        assert_eq!(service_confined("sso", "POST", "/v1/org/policy/lower"), SSO_ROUTES_ONLY);
        assert_eq!(capabilities(), json!([]));
    }

    #[test]
    fn the_sso_status_vectors_give_the_expected_words() {
        let doc: Value = serde_json::from_str(include_str!("../tests/sso_status_v1.json")).unwrap();
        let cases = doc["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let verdict = check_fresh(Some(&case["fresh"])).err().map(|e| e.message()).unwrap_or_else(|| "ok".into());
            assert_eq!(verdict, case["expect"].as_str().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn the_stale_words_show_utc_and_a_status_batch_is_refused_whole() {
        // 2026-11-15 09:40:00 UTC and 21:05 UTC
        assert_eq!(id_when(1_794_735_600), "November 15, 2026 at 9:40 AM UTC");
        assert_eq!(id_when(1_794_776_700), "November 15, 2026 at 9:05 PM UTC");
        assert_eq!(id_when(1_794_700_800), "November 15, 2026 at 12:00 AM UTC");
        assert_eq!((idp_name("okta"), idp_name("saml")), ("Okta", "your identity provider"));
        let words = |v: Value| check_fresh(Some(&v)).err().map(|e| e.message()).unwrap_or_default();
        assert_eq!(words(json!([{"principal": "a@acme.gov", "stale_at": 1}, {"principal": "b@acme.gov", "stale_at": 2}])), "");
        assert_eq!(words(json!([{"principal": "b@acme.gov", "stale_at": 1}, {"principal": "a@acme.gov", "stale_at": 2}])), "the batch is not ordered by principal; the whole batch is refused");
        assert_eq!(words(json!([{"principal": "a@acme.gov", "stale_at": 1}, {"principal": "a@acme.gov", "stale_at": 2}])), "a principal is listed twice; the whole batch is refused");
        let many: Vec<Value> = (0..501).map(|i| json!({"principal": format!("p{i:04}@acme.gov"), "stale_at": 1})).collect();
        assert_eq!(words(Value::Array(many)), "a status batch holds at most 500 people");
        assert_eq!(words(json!({})), "fresh must be a list");
    }

    #[test]
    fn certificate_kinds_come_from_the_uris() {
        let uris = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(cert_kind(&uris(&[])).unwrap(), ("person".to_string(), Vec::new()));
        assert_eq!(cert_kind(&uris(&[APP_URI, "urn:lucid-meet:org:meet"])).unwrap(), ("app".to_string(), vec!["meet".to_string()]));
        assert!(matches!(cert_kind(&uris(&[APP_URI])), Err(E::Forbidden(m)) if m == ONE_ORG));
        assert!(matches!(cert_kind(&uris(&[APP_URI, SSO_URI, "urn:lucid-meet:org:a"])), Err(E::Forbidden(m)) if m == ONE_KIND));
        assert!(matches!(cert_kind(&uris(&[SSO_URI])), Err(E::Forbidden(m)) if m == SSO_ORGS));
        assert_eq!(service_kind("helpdesk@apps.meet.test"), "app");
        assert_eq!(service_kind("archive@apps.meet.test"), "archive");
        assert_eq!(service_kind("ann@meet.test"), "");
    }

    #[test]
    fn enclave_networks_are_cidrs_and_hold_their_addresses() {
        let nets = networks(Some(&json!(["10.99.1.2/16", " 192.168.1.7 "])), true).unwrap();
        assert_eq!(nets, vec!["10.99.0.0/16".to_string(), "192.168.1.7/32".to_string()]);
        assert!(inside("10.99.200.1", &nets) && inside("::ffff:10.99.0.9", &nets) && !inside("127.0.0.1", &nets));
        assert_eq!(networks(Some(&json!(["10.0.0.0/8"])), false).unwrap_err(), "enclave_networks needs enclave true");
        assert_eq!(networks(Some(&json!(["nope"])), true).unwrap_err(), "enclave_networks: nope is not a network (CIDR)");
        assert_eq!(networks(Some(&json!("10.0.0.0/8")), true).unwrap_err(), "enclave_networks must be a list of networks (CIDR)");
        assert!(networks(Some(&json!([])), false).unwrap().is_empty());
    }

    #[test]
    fn pols_are_sorted_hashes_each_once() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert_eq!(pols(Some(&json!([a, b]))).unwrap().len(), 2);
        assert!(pols(Some(&json!([b, a]))).is_err());
        assert!(pols(Some(&json!(["x"]))).is_err());
    }

    /// API-1 2.4: `POST /v1/org/api` refuses a map for an org this relay does not serve before verifying it.
    #[test]
    fn api1_an_upload_for_an_org_the_relay_does_not_serve_is_refused() {
        let hub = Hub::new(None, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        hub.st.lock().organizations = json!({"ben@acme.example": {"id": "acme", "label": "Acme"}}).as_object().unwrap().clone();
        // an edition, so the served org's map reaches verification rather than `map-edition`
        hub.st.lock().pc.license_edition = "enterprise".into();
        let ann = Identity { principal: "ann@x".into(), name: "ANN".into(), device: "aaaaaaaaaaaaaaaa".into(), ..Default::default() };
        let session = hub.hello(&ann, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        let signed = |org: &str| json!({"map": {"org": org, "seq": 1}, "sig": "", "chain": []});
        let other = signed("beta");
        match hub.pc_api_upload(&session, &ann, Some(&other)) {
            Err(E::Coded(403, "org-not-served", _)) => {}
            r => panic!("expected org-not-served, got {r:?}"),
        }
        assert!(hub.st.lock().api_maps().get("beta", "").is_none(), "nothing pinned");
        // the org it serves goes on to verification (refused here for another reason)
        let mine = signed("acme");
        assert!(!matches!(hub.pc_api_upload(&session, &ann, Some(&mine)), Err(E::Coded(_, "org-not-served" | "map-edition", _)) | Ok(_)));
    }

    /// API-1 13: a relay with no license edition sets every pinned map aside (the listener's snapshot holds none);
    /// an edition restores it.
    #[test]
    fn api1_a_relay_with_no_edition_sets_its_maps_aside() {
        let dir = crate::meet_tls::testpki::dir("api-edition");
        let maps = dir.join("api-maps");
        std::fs::create_dir_all(&maps).unwrap();
        // a map fully valid under check_api_map (restoring checks it again), for org acme
        let vectors: Value = serde_json::from_str(include_str!("../tests/api_map_v1.json")).unwrap();
        let map = vectors["maps"].as_array().unwrap().iter().find(|c| c["name"] == "good-full-enterprise").unwrap()["map"].clone();
        assert_eq!(map["org"], "acme");
        let held = json!({"pinned": {"signed": {"map": map.clone(), "sig": "", "chain": []}, "signer": "root"}});
        std::fs::write(maps.join("acme.json"), serde_json::to_vec(&held).unwrap()).unwrap();
        let hub = Hub::new(None, &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        {
            let mut st = hub.st.lock();
            st.pc.api_maps = Some(crate::api_map::ApiMapStore::load(Some(&dir)));
            st.organizations = json!({"ann@acme.example": {"id": "acme", "label": "Acme"}}).as_object().unwrap().clone();
        }
        assert_eq!(hub.ai_edition(), None);
        let aside = hub.api_org_snapshot("acme").unwrap();
        assert!(aside.is_set_aside("acme"));
        assert!(aside.get("acme", "").is_none());
        hub.st.lock().pc.license_edition = "enterprise".into();
        let back = hub.api_org_snapshot("acme").unwrap();
        assert!(!back.is_set_aside("acme"));
        assert_eq!(back.get("acme", "").map(|m| m.seq), map["seq"].as_i64());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// API-1 3.3: the applicable grace is the smallest among the orgs that bind a certificate; an org without a pinned
    /// map counts 0, no org gives none.
    #[test]
    fn api1_a_person_in_two_orgs_gets_the_smallest_grace() {
        let now = pj::now() as i64;
        let dir = crate::meet_tls::testpki::dir("api-grace");
        let maps = dir.join("api-maps");
        std::fs::create_dir_all(&maps).unwrap();
        for (org, person, app) in [("acme", 24, 24), ("beta", 0, 6)] {
            let map = json!({"org": org, "seq": 1, "expires": now + 86_400, "grace": {"person": person, "app": app, "connector": 12, "relay": 0}});
            let held = json!({"pinned": {"signed": {"map": map, "sig": "", "chain": []}, "signer": "root"}});
            std::fs::write(maps.join(format!("{org}.json")), serde_json::to_vec(&held).unwrap()).unwrap();
        }
        let hub = Hub::new(None, &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        let mut st = hub.st.lock();
        st.pc.api_maps = Some(crate::api_map::ApiMapStore::load(Some(&dir)));
        st.organizations = json!({"ann@acme.example": {"id": "acme", "label": "Acme"}, "con@apps.acme.example": {"id": "acme", "label": "Acme"}}).as_object().unwrap().clone();
        let na = now - 3600;
        // the organizations map alone: acme's 24 hours
        assert_eq!(st.api_cert_end("person", "ann@acme.example", &[], na, now), na + 24 * 3600);
        // beta's newest policy covers the domain too: beta's 0 wins
        let policy = json!({"org": "beta", "domains": ["ACME.example"]}).as_object().unwrap().clone();
        let beta = op::Verified { wire: Obj::new(), policy, org: "beta".into(), label: "Beta".into(), seq: 1, hash: String::new(), signer: "root".into() };
        let mut store = op::Store::default();
        store.newest.insert("beta".into(), beta);
        st.pc.store = Some(store);
        assert_eq!(st.api_cert_end("person", "ann@acme.example", &[], na, now), na);
        // services: their org URIs; a connector: its bridge org; nobody bound: no grace
        assert_eq!(st.api_cert_end("app", "x@apps.acme.example", &["acme".into()], na, now), na + 24 * 3600);
        assert_eq!(st.api_cert_end("sso", "sso:01", &["acme".into(), "beta".into()], na, now), na + 6 * 3600);
        assert_eq!(st.api_cert_end("connector", "con@apps.acme.example", &[], na, now), na + 12 * 3600);
        assert_eq!(st.api_cert_end("connector", "lost@apps.acme.example", &[], na, now), na);
        assert_eq!(st.api_cert_end("person", "zed@elsewhere.example", &[], na, now), na);
        // an org whose map is not pinned counts 0
        assert_eq!(st.api_cert_end("app", "x@apps.acme.example", &["acme".into(), "gamma".into()], na, now), na);
    }

    /// API-1 revision 4 5.2.3: an API hold, new or repeated, is acknowledged only once state.json is synced.
    #[test]
    fn api1_api_holds_are_acknowledged_only_once_the_state_is_synced() {
        let dir = std::env::temp_dir().join(format!("lucid-pc-api-holds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hub = Hub::new(Some(dir.clone()), &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        hub.pc_test_holds("acme", "acme.example");
        let people = ["ann@acme.example".to_string()];
        let prepare = |hold: &str| hub.pc_holds_prepare_api("acme", hold, &people, "Matter 7", "app@apps.acme.example").unwrap();
        // the seam: state.json's temporary file is a folder, so the write fails
        let tmp = dir.join(format!("{STATE_FILE}.tmp"));
        std::fs::create_dir_all(&tmp).unwrap();
        let first = prepare("h_9f8e7d6c5b4a3921");
        assert!(matches!(first, ApiHold::New(_)));
        match hub.pc_holds_commit_api(first) {
            Err(E::Coded(503, "unavailable", _)) => {}
            r => panic!("expected unavailable, got {r:?}"),
        }
        // kept in memory, so the retry finds it, and still unacknowledged while the state cannot be written
        let again = prepare("h_9f8e7d6c5b4a3921");
        assert!(matches!(again, ApiHold::Kept(_)));
        assert!(matches!(hub.pc_holds_commit_api(again.clone()), Err(E::Coded(503, "unavailable", _))));
        std::fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(hub.pc_holds_commit_api(again.clone()).unwrap(), (again.id(), false));
        assert!(std::fs::read_to_string(dir.join(STATE_FILE)).unwrap().contains("h_9f8e7d6c5b4a3921"));
        // a new hold is placed now and on disk before Ok
        assert!(hub.pc_holds_commit_api(prepare("h_0000000000000001")).unwrap().1);
        assert!(std::fs::read_to_string(dir.join(STATE_FILE)).unwrap().contains("h_0000000000000001"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// IC-1 5.7 (R1-H5): the held principal sees its own held ask (without the admin's prompt), may only stop it,
    /// and its stop reaches the service as `{id, cert_pem, proof, ts}`; another person never sees it.
    #[test]
    fn ic1_a_victim_sees_and_only_stops_its_held_ask() {
        let hub = Hub::new(None, &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        let person = |p: &str, d: &str| Identity { principal: p.into(), name: p.into(), device: d.into(), kind: "person".into(), cert_pem: format!("PEM {p}"), ..Default::default() };
        let (carol, dan) = (person("carol@acme.example", "cccccccccccccccc"), person("dan@acme.example", "dddddddddddddddd"));
        let carol_s = hub.hello(&carol, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        let dan_s = hub.hello(&dan, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        // as hello keeps a held ask whose held_sig verified
        let ask = json!({"id": "held-7", "kind": "sso_bind", "source": "merge", "org": "acme", "provider": "authentik", "principal": "carol@acme.example",
            "subject": "a".repeat(64), "prompt": "ann@acme.example asked", "held": {"until": 99, "idp_email": "carol.d@acme.example", "stop_principal": "carol@acme.example", "held_seq": 7, "held_sig": "c2ln"},
            "stop_principal": "carol@acme.example"});
        hub.st.lock().pc_map("sso").insert("01".into(), json!({"orgs": ["acme"], "asks": [ask], "ts": 1}));
        let seen = hub.pc_sso_asks(&carol_s, &carol).unwrap();
        let mine = seen["asks"].as_array().unwrap();
        assert_eq!(mine.len(), 1);
        assert!(mine[0].get("prompt").is_none() && mine[0]["held"].get("held_sig").is_none() && mine[0].get("stop_principal").is_none());
        assert_eq!(mine[0]["buttons"], json!(["This wasn't me"]));
        assert!(hub.pc_sso_asks(&dan_s, &dan).unwrap()["asks"].as_array().unwrap().is_empty(), "another person never sees it");
        let (id, proof, ts) = (json!("held-7"), json!("cHJvb2Y="), json!(1000));
        for answer in ["approve", "done"] {
            let a = json!(answer);
            assert!(matches!(hub.pc_sso_answer(&carol_s, &carol, Some(&id), Some(&a), Some(&proof), Some(&ts), None), Err(E::Forbidden(m)) if m == STOP_ONLY), "{answer}");
        }
        let stop = json!("stop");
        assert!(matches!(hub.pc_sso_answer(&dan_s, &dan, Some(&id), Some(&stop), Some(&proof), Some(&ts), None), Err(E::NotFound(_))));
        assert!(matches!(hub.pc_sso_answer(&carol_s, &carol, Some(&id), Some(&stop), None, None, None), Err(E::Bad(_))), "a stop needs the device proof");
        hub.pc_sso_answer(&carol_s, &carol, Some(&id), Some(&stop), Some(&proof), Some(&ts), None).unwrap();
        // not marked answered: the person still sees the ask, with the stop on its way
        let again = hub.pc_sso_asks(&carol_s, &carol).unwrap();
        assert_eq!(again["asks"][0]["stop_sent"], json!(true));
        let want = json!([{"id": "held-7", "cert_pem": "PEM carol@acme.example", "proof": "cHJvb2Y=", "ts": 1000}]);
        // the service's signer call fails and it advertises the ask again: the stop goes in every hello
        let sso = Identity { principal: "sso".into(), kind: "sso".into(), serial: "01".into(), orgs: vec!["acme".into()], cert_pem: "PEM sso".into(), ..Default::default() };
        let posted = json!([{"id": "held-7", "kind": "sso_bind", "source": "merge", "provider": "authentik", "principal": "carol@acme.example", "subject": "a".repeat(64),
            "held": {"until": 99, "idp_email": "carol.d@acme.example", "stop_principal": "carol@acme.example", "held_seq": 7, "held_sig": "c2ln"}}]);
        for _ in 0..2 {
            let reply = hub.pc_sso_hello(&sso, Some(&posted), None, Obj::new()).unwrap();
            assert_eq!(reply["stops"], want);
        }
        // the ask is gone (stopped or settled): the stop is dropped
        let reply = hub.pc_sso_hello(&sso, Some(&json!([])), None, Obj::new()).unwrap();
        assert_eq!(reply["stops"], json!([]));
        assert!(hub.st.lock().pc_map("held_stops").is_empty());
    }

    fn dod1_hub(government: bool, crl: &str) -> Hub {
        let hub = Hub::new(None, &[], 168.0, 30.0, 365.0, None, std::sync::Arc::new(crate::meet_console::LinkStats::new()));
        let dir = crate::meet_tls::testpki::dir("dod1-hub");
        hub.pc_configure(&m::Settings { government, crl: crl.into(), state_dir: dir.to_string_lossy().into(), ..m::Settings::default() });
        hub
    }

    /// DOD-1 1: a relay whose `government` differs from the signer policy it holds refuses to serve until fixed.
    #[test]
    fn dod1_a_government_mismatch_refuses_to_serve_until_fixed() {
        use crate::meet::profile_tests::signed;
        let root = crate::meet_tls::testpki::Ca::new("Lucid Meet CA");
        let ca = crate::meet_console_port::tests::temp("root.pem", &root.pem());
        let standard = signed(&root, json!({"v": 3}));
        let government = signed(&root, json!({"v": 4, "government": true}));
        for on in [false, true] {
            let hub = dod1_hub(on, "");
            hub.pc_configure(&m::Settings { client_ca: ca.clone(), government: on, ..Default::default() });
            let gate = hub.pc_profile_gate();
            assert_eq!(gate.blocked(), on, "only the standard profile allows issuer-PC bootstrap");
            let settings = m::Settings { client_ca: ca.clone(), government: on, signer_url: "https://signer.example".into(), ..Default::default() };
            hub.pc_configure(&settings);
            assert!(gate.blocked(), "configured signers cannot bootstrap as issuer PCs");
            for legacy in [true, false, true] {
                hub.pc_policy_unavailable(legacy);
                assert!(gate.blocked());
                assert_eq!(hub.pc_profile_status(), if legacy { ProfileStatus::Unsupported } else { ProfileStatus::Unavailable });
            }
            hub.pc_take_policies(None, None, None, None);
            assert_eq!(hub.pc_profile_status(), ProfileStatus::Missing);
            hub.pc_take_policies(None, Some(&json!({"v": 3})), None, None);
            assert!(hub.pc_government_mismatch(), "an unsigned answer cannot establish a match");
            assert_eq!(hub.pc_profile_status(), ProfileStatus::Invalid);
            let (good, wrong) = if on { (&government, &standard) } else { (&standard, &government) };
            hub.pc_take_policies(None, Some(good), None, None);
            hub.pc_configure(&settings);
            hub.pc_policy_unavailable(false);
            assert_eq!(hub.pc_profile_status(), ProfileStatus::Verified, "a transport error cannot replace a verified match");
            assert!(!gate.blocked());
            hub.pc_take_policies(None, Some(wrong), None, None);
            assert!(hub.precheck(None).gov_mismatch);
            hub.pc_policy_unavailable(true);
            let mut forged = wrong.clone();
            forged["v"] = json!(4);
            forged["government"] = json!(on);
            hub.pc_take_policies(None, Some(&forged), None, None);
            assert!(gate.blocked(), "losing the signer or forging a correction cannot clear a mismatch");
            hub.pc_take_policies(None, Some(good), None, None);
            assert!(!gate.blocked());
            assert!(!hub.precheck(None).gov_mismatch);
            let enclave = signed(&root, json!({"v":4, "government":on, "enclave":true}));
            hub.pc_take_policies(None, Some(&enclave), None, None);
            hub.pc_configure(&settings);
            hub.pc_policy_unavailable(false);
            assert_eq!(hub.pc_profile_status(), ProfileStatus::Enclave);
            assert!(gate.blocked());
            hub.pc_take_policies(None, Some(good), None, None);
            assert!(!gate.blocked());
        }
    }

    #[test]
    fn dod1_a_parked_inbox_and_a_fresh_request_both_refuse_a_mismatch() {
        let site = m::profile_tests::Site::new();
        site.set_government(false);
        let relay = &site.relay;
        let who = Identity { principal: "ann@x.org".into(), name: "Ann".into(), device: "aaaaaaaaaaaaaaaa".into(), ..Default::default() };
        let session = pj::s(&relay.hub.hello(&who, "", &Obj::new()).unwrap(), "session");
        let poll = || {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let tcp = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let conn = rustls::ServerConnection::new(relay.tls.read().clone()).unwrap();
            let mut reader = std::io::BufReader::new(m::Tls::new(conn, tcp));
            let head = m::Head { requestline: "GET /w/v1/inbox HTTP/1.1".into(), method: "GET".into(), target: "/w/v1/inbox".into(), close: false, headers: Vec::new() };
            let query = format!("session={session}&after=1000000&wait=5");
            let mut ctx = m::Ctx::web(relay, &mut reader, &head, "127.0.0.1", "/v1/inbox".into(), &query, who.clone(), None);
            crate::meet_routes::dispatch(&mut ctx, "GET").unwrap()
        };
        std::thread::scope(|scope| {
            let parked = scope.spawn(&poll);
            let until = pj::mono() + 3.0;
            while relay.hub.mailboxes.get(&session).unwrap().waiters() == 0 {
                assert!(pj::mono() < until, "poll never parked");
                std::thread::yield_now();
            }
            site.set_government(true);
            relay.hub.bye(&session, &who).unwrap();
            assert_eq!(parked.join().unwrap(), m::profile_refusal());
            assert_eq!(poll(), m::profile_refusal());
        });
    }

    /// DOD-1 8, 10: `/healthz` reports `government`, `revocation` and `fips`.
    #[test]
    fn dod1_healthz_reports_revocation_and_fips() {
        let none = dod1_hub(false, "").health();
        assert_eq!(Value::Object(none), json!({"ok": true, "government": false, "revocation": "none", "fips": cfg!(feature = "fips"), "sfu": "none"}));
        let ca = crate::meet_tls::testpki::Ca::new("Lucid Meet CA");
        let t = pj::now() as i64;
        let d = crate::meet_tls::testpki::dir("dod1-healthz");
        let (fresh, stale) = (d.join("fresh.pem"), d.join("stale.pem"));
        std::fs::write(&fresh, ca.crl_pem(t - 300, t + 86_400, &[], None)).unwrap();
        std::fs::write(&stale, ca.crl_pem(t - 864_000, t - 86_400, &[], None)).unwrap();
        assert_eq!(dod1_hub(true, &fresh.to_string_lossy()).health()["revocation"], "fresh");
        assert_eq!(dod1_hub(true, &stale.to_string_lossy()).health()["government"], true);
        assert_eq!(dod1_hub(true, &stale.to_string_lossy()).health()["revocation"], "stale");
    }
}
