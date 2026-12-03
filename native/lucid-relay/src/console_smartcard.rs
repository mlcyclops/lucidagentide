// DOD-1 section 12a item 6: smart card (CAC/PIV) sign-in for the Admin Console. The console setting `smartcard`
// ({anchors, policies, ocsp, map, upn_map}, checked as the DOD-1 section 5 `piv` rule is), the optional TLS client
// certificate the console's browser port asks for while it is set, and the checks of a presented card in the order
// `relay/meet_sso.py` `check_card` makes them: the path to one of `anchors` (every certificate valid now), key usage
// (digitalSignature) and extended key usage (clientAuth, smart card logon or any), the policy OIDs (never a card
// authentication policy; each CA between the card and the anchor asserts an accepted OID, one mapped to it or
// anyPolicy), revocation (OCSP to the card's AIA responders, then the CRL of its distribution points, both over plain
// http as signed objects; `required` refuses a card whose status nobody answered), then the person: the one rfc822
// SAN (`map: "email"`) or the one UPN otherName through `upn_map` (`map: "upn"`), which must be a person of the
// console. A card sign-in starts a session as a passkey does; it counts as an attested, phishing-resistant method
// (High and government rights, step-up by the same card). The handshake only proves the private key; the checks run
// at sign-in and at each card step-up, so a wrong certificate never closes the console to passkey sign-in.

use crate::codec::{exact_keys, sha256_hex, str_of};
use crate::console::{ApiError, Console, Done, Out};
use crate::console_auth::{email_of, reason_of, StepOk, Who, SIGNIN_REFUSED};
use crate::der::tlv;
use crate::log::{Fields, Level};
use crate::meet_x509::{int_hex, Cert, Crl};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{CertificateError, DigitallySignedStruct, DistinguishedName, SignatureScheme};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

/// The session method and audit method of a card sign-in.
pub const METHOD: &str = "smartcard";

// The setting's limits (the `piv` rule of `shared/meet_org_policy.py`).
const KEYS: [&str; 5] = ["anchors", "policies", "ocsp", "map", "upn_map"];
const REQUIRED: [&str; 4] = ["anchors", "policies", "ocsp", "map"];
pub const ANCHORS_MAX: usize = 8;
pub const ANCHOR_LEN: usize = 16384;
pub const POLICIES_MAX: usize = 16;
const POLICY_LEN: (usize, usize) = (3, 128);
pub const UPN_MAP_MAX: usize = 1000;
const UPN_LEN: (usize, usize) = (3, 256);
const PEM_CERT_HEAD: &str = "-----BEGIN CERTIFICATE-----";
/// The PIV card authentication policies (a card authentication certificate never signs a person in).
pub const CARD_AUTH_OIDS: [&str; 2] = ["2.16.840.1.101.3.2.1.3.17", "2.16.840.1.101.3.2.1.3.19"];
const ANY_POLICY: &str = "2.5.29.32.0";
/// `thisUpdate` may be this far ahead of the console's clock (seconds).
const SKEW: i64 = 300;
/// An OCSP answer or CRL without `nextUpdate` is taken for this long after `thisUpdate` (seconds).
const NO_NEXT: i64 = 86_400;
/// Presented certificates read (the card first) and the longest path tried.
pub const CHAIN_MAX: usize = 8;
/// A revocation answer is at most this large (`meet_sso.FETCH_MAX`).
const FETCH_MAX: usize = 1024 * 1024;
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

const OID_KU: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];
const OID_CDP: &[u8] = &[0x55, 0x1d, 0x1f];
const OID_POLICY_MAPPINGS: &[u8] = &[0x55, 0x1d, 0x21];
const OID_EKU: &[u8] = &[0x55, 0x1d, 0x25];
const OID_ANY_EKU: &[u8] = &[0x55, 0x1d, 0x25, 0x00];
const OID_AIA: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x01];
const OID_CLIENT_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];
const OID_OCSP_SIGNING: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];
const OID_OCSP: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01];
const OID_OCSP_BASIC: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01];
const OID_OCSP_NONCE: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x02];
const OID_SMARTCARD_LOGON: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x14, 0x02, 0x02];
const OID_UPN: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x14, 0x02, 0x03];
const OID_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
const OID_EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_RSA_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];

/// The answer to a card that does not sign in when no certificate was presented at all.
pub const NO_CARD: &str = "No card certificate was offered. Insert your PIV or CAC card and try again.";
pub const NOT_SET_UP: &str = "Smart card sign-in is not set up on this console.";

// ── The setting ─────────────────────────────────────────────────────────────────────────────────────────────

/// A dotted OID as the `piv` rule's `policies` name it: `^[0-2](\.(0|[1-9][0-9]*))+$`.
fn dotted_oid_ok(s: &str) -> bool {
    let mut parts = s.split('.');
    matches!(parts.next(), Some("0" | "1" | "2")) && s.contains('.') && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0')))
}

fn bad(words: &str) -> ApiError {
    ApiError::with("invalid", words)
}

/// The `smartcard` setting checked: `anchors` (1 to 8 PEM CA certificates, each one certificate), `policies` (1 to 16
/// dotted OIDs, never a card authentication policy), `ocsp` (`required` or `best_effort`), `map` (`email` or `upn`)
/// and `upn_map` (present exactly with `map: "upn"`: 1 to 1000 printable UPNs with "@" to people's emails). The
/// value kept, the emails in lower case.
pub fn check_setting(v: &Value) -> Result<Value, ApiError> {
    let o = v.as_object().filter(|o| exact_keys(o, &KEYS, &REQUIRED)).ok_or_else(|| bad("smartcard takes anchors, policies, ocsp and map, and upn_map with map \"upn\"."))?;
    let anchors = o["anchors"].as_array().filter(|a| (1..=ANCHORS_MAX).contains(&a.len())).ok_or_else(|| bad("smartcard.anchors lists 1 to 8 trusted card roots (PEM)."))?;
    for a in anchors {
        let ok = a.as_str().is_some_and(|s| {
            (1..=ANCHOR_LEN).contains(&s.chars().count())
                && s.starts_with(PEM_CERT_HEAD)
                && crate::meet_x509::pem_blocks(s.as_bytes(), "CERTIFICATE").len() == 1
                && Cert::from_pem(s).is_some_and(|c| c.ca && c.key_cert_sign != Some(false))
        });
        if !ok {
            return Err(bad("Each of smartcard.anchors is one CA certificate in PEM."));
        }
    }
    let policies = o["policies"].as_array().filter(|a| (1..=POLICIES_MAX).contains(&a.len())).ok_or_else(|| bad("smartcard.policies lists 1 to 16 certificate policy OIDs."))?;
    for p in policies {
        let ok = p.as_str().is_some_and(|s| (POLICY_LEN.0..=POLICY_LEN.1).contains(&s.len()) && dotted_oid_ok(s) && !CARD_AUTH_OIDS.contains(&s));
        if !ok {
            return Err(bad("Each of smartcard.policies is a dotted policy OID, and never a card authentication policy."));
        }
    }
    let ocsp = str_of(o.get("ocsp")).filter(|m| matches!(*m, "required" | "best_effort")).ok_or_else(|| bad("smartcard.ocsp is required or best_effort."))?;
    let map = str_of(o.get("map")).filter(|m| matches!(*m, "email" | "upn")).ok_or_else(|| bad("smartcard.map is email or upn."))?;
    let mut out = Map::new();
    out.insert("anchors".into(), Value::Array(anchors.clone()));
    out.insert("policies".into(), Value::Array(policies.clone()));
    out.insert("ocsp".into(), Value::from(ocsp));
    out.insert("map".into(), Value::from(map));
    match (map, o.get("upn_map")) {
        ("email", None) => {}
        ("upn", Some(Value::Object(m))) if (1..=UPN_MAP_MAX).contains(&m.len()) => {
            let mut kept = Map::new();
            for (upn, email) in m {
                let n = upn.chars().count();
                let upn_ok = (UPN_LEN.0..=UPN_LEN.1).contains(&n) && crate::meet_json::printable(upn) && upn.contains('@');
                let Some(email) = email_of(email.as_str()).filter(|_| upn_ok) else {
                    return Err(bad("smartcard.upn_map maps card UPNs (with @) to the emails of people of this console."));
                };
                kept.insert(upn.clone(), Value::from(email));
            }
            out.insert("upn_map".into(), Value::Object(kept));
        }
        _ => return Err(bad("smartcard.upn_map is given exactly with map \"upn\": 1 to 1000 UPNs to emails.")),
    }
    Ok(Value::Object(out))
}

/// What an audit entry keeps of a setting: the anchors by the SHA-256 of their DER, the rest as set, the UPN count.
pub fn summary(v: &Value) -> Value {
    if v.is_null() {
        return Value::Null;
    }
    let anchors: Vec<String> = v["anchors"].as_array().into_iter().flatten().filter_map(Value::as_str).flat_map(|p| crate::meet_x509::pem_blocks(p.as_bytes(), "CERTIFICATE")).map(|(_, d)| sha256_hex(&d)).collect();
    json!({ "anchors_sha256": anchors, "policies": v["policies"], "ocsp": v["ocsp"], "map": v["map"], "upns": v["upn_map"].as_object().map_or(0, Map::len) })
}

/// A checked setting, read for the checks.
pub struct Rule {
    pub anchors: Vec<Cert>,
    pub policies: Vec<String>,
    pub ocsp_required: bool,
    pub map_upn: bool,
    /// (UPN as set, email).
    pub upn_map: Vec<(String, String)>,
}

impl Rule {
    pub fn from_setting(v: &Value) -> Option<Rule> {
        let anchors: Vec<Cert> = v["anchors"].as_array()?.iter().filter_map(Value::as_str).filter_map(Cert::from_pem).collect();
        let policies: Vec<String> = v["policies"].as_array()?.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        let upn_map = v["upn_map"].as_object().map(|m| m.iter().filter_map(|(k, e)| Some((k.clone(), e.as_str()?.to_owned()))).collect()).unwrap_or_default();
        (!anchors.is_empty() && !policies.is_empty()).then_some(Rule { anchors, policies, ocsp_required: v["ocsp"] == "required", map_upn: v["map"] == "upn", upn_map })
    }
}

// ── Revocation fetching (injectable) ────────────────────────────────────────────────────────────────────────

/// How the console asks a revocation source: an OCSP request (`body`, POST) or a CRL (GET). None when there is no
/// usable answer (unreachable, not 200, too large).
pub trait Fetch {
    fn fetch(&self, url: &str, body: Option<&[u8]>, content_type: &str) -> Option<Vec<u8>>;
}

/// Plain http to the URL's host (OCSP answers and CRLs are signed objects): HTTP/1.0 so the answer is the bytes to
/// the end, no redirects, a 200 answer of at most 1 MB, 5 seconds to connect and per read, 10 in all.
pub struct HttpFetch;

impl Fetch for HttpFetch {
    fn fetch(&self, url: &str, body: Option<&[u8]>, content_type: &str) -> Option<Vec<u8>> {
        use std::io::{Read, Write};
        use std::net::ToSocketAddrs;
        let rest = url.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &url[7..])?;
        let rest = rest.split('#').next().unwrap_or("");
        let (authority, path) = match rest.find(['/', '?']) {
            Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], rest[i..].to_owned()),
            Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
            None => (rest, "/".to_owned()),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if !p.contains(']') => (h, p.parse::<u16>().ok()?),
            _ => (authority, 80),
        };
        let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        if host.is_empty() || authority.contains('@') || authority.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) || path.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
            return None;
        }
        let mut head = format!("{} {path} HTTP/1.0\r\nHost: {authority}\r\nAccept: */*\r\nConnection: close\r\n", if body.is_some() { "POST" } else { "GET" });
        if let Some(b) = body {
            head.push_str(&format!("Content-Type: {content_type}\r\nContent-Length: {}\r\n", b.len()));
        }
        head.push_str("\r\n");
        let started = std::time::Instant::now();
        for addr in (host, port).to_socket_addrs().ok()? {
            let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, FETCH_TIMEOUT) else { continue };
            let _ = s.set_read_timeout(Some(FETCH_TIMEOUT));
            let _ = s.set_write_timeout(Some(FETCH_TIMEOUT));
            if s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.unwrap_or(&[]))).is_err() {
                continue;
            }
            let mut got = Vec::new();
            let mut buf = [0u8; 16 * 1024];
            let complete = loop {
                if started.elapsed() > FETCH_TIMEOUT * 2 || got.len() > FETCH_MAX + HEAD_MAX {
                    break false;
                }
                match s.read(&mut buf) {
                    Ok(0) => break true,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                    Err(_) => break false,
                }
            };
            if !complete {
                continue;
            }
            let end = got.windows(4).position(|w| w == b"\r\n\r\n")?;
            let status = std::str::from_utf8(&got[..end]).ok()?.lines().next()?.split(' ').nth(1)?.to_owned();
            let data = got.split_off(end + 4);
            return (status == "200" && data.len() <= FETCH_MAX).then_some(data);
        }
        None
    }
}

const HEAD_MAX: usize = 64 * 1024;

#[cfg(test)]
thread_local! {
    /// Tests: the revocation sources this thread's card checks ask instead of the network.
    static TEST_FETCH: RefCell<Option<std::rc::Rc<dyn Fetch>>> = const { RefCell::new(None) };
}

/// Tests: answer this thread's revocation fetches with `f` (None: the network again).
#[cfg(test)]
pub(crate) fn test_fetch(f: Option<std::rc::Rc<dyn Fetch>>) {
    TEST_FETCH.with(|x| *x.borrow_mut() = f);
}

fn with_fetch<R>(run: impl FnOnce(&dyn Fetch) -> R) -> R {
    #[cfg(test)]
    if let Some(f) = TEST_FETCH.with(|x| x.borrow().clone()) {
        return run(&*f);
    }
    run(&HttpFetch)
}

// ── DER reading ─────────────────────────────────────────────────────────────────────────────────────────────

struct Node<'a> {
    tag: u8,
    value: &'a [u8],
    raw: &'a [u8],
}

fn node(d: &[u8]) -> Option<(Node<'_>, &[u8])> {
    let t = tlv(d)?;
    let used = d.len() - t.rest.len();
    Some((Node { tag: t.tag, value: t.value, raw: &d[..used] }, t.rest))
}

/// The one TLV `d` holds (nothing after it).
fn one(d: &[u8]) -> Option<Node<'_>> {
    let (n, rest) = node(d)?;
    rest.is_empty().then_some(n)
}

/// Every TLV inside a constructed value.
fn nodes(mut d: &[u8]) -> Option<Vec<Node<'_>>> {
    let mut out = Vec::new();
    while !d.is_empty() {
        let (n, rest) = node(d)?;
        out.push(n);
        d = rest;
    }
    Some(out)
}

/// The extensions of a TBSCertificate (`Cert::signed.tbs`) as (OID contents, extnValue contents).
fn extensions(tbs: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let tbs = one(tbs)?;
    let Some(x) = nodes(tbs.value)?.into_iter().find(|n| n.tag == 0xa3) else { return Some(Vec::new()) };
    nodes(one(x.value)?.value)?
        .into_iter()
        .map(|e| {
            let f = nodes(e.value)?;
            Some((f.first().filter(|n| n.tag == 0x06)?.value, f.last().filter(|n| n.tag == 0x04)?.value))
        })
        .collect()
}

fn ext<'a>(exts: &[(&[u8], &'a [u8])], oid: &[u8]) -> Option<&'a [u8]> {
    exts.iter().find(|(o, _)| *o == oid).map(|(_, v)| *v)
}

/// The OIDs (contents) of an extendedKeyUsage value.
fn eku_ids(value: &[u8]) -> Vec<&[u8]> {
    one(value).and_then(|s| nodes(s.value)).map(|l| l.into_iter().filter(|n| n.tag == 0x06).map(|n| n.value).collect()).unwrap_or_default()
}

fn has_eku(cert: &Cert, oid: &[u8]) -> bool {
    extensions(&cert.signed.tbs).and_then(|e| ext(&e, OID_EKU).map(|v| eku_ids(v).contains(&oid))).unwrap_or(false)
}

/// The URI GeneralNames (tag [6]) of a GeneralNames contents.
fn uris(names: &[u8]) -> Vec<String> {
    nodes(names).unwrap_or_default().into_iter().filter(|n| n.tag == 0x86).filter_map(|n| std::str::from_utf8(n.value).ok().map(str::to_owned)).collect()
}

/// The OCSP responder URLs of an authorityInfoAccess value.
fn ocsp_urls(aia: Option<&[u8]>) -> Vec<String> {
    let Some(list) = aia.and_then(one).and_then(|s| nodes(s.value)) else { return Vec::new() };
    list.into_iter()
        .filter_map(|ad| {
            let f = nodes(ad.value)?;
            (f.first()?.value == OID_OCSP && f.get(1)?.tag == 0x86).then(|| std::str::from_utf8(f[1].value).ok().map(str::to_owned))?
        })
        .collect()
}

/// The full-name URIs of a cRLDistributionPoints value.
fn crl_urls(cdp: Option<&[u8]>) -> Vec<String> {
    let Some(list) = cdp.and_then(one).and_then(|s| nodes(s.value)) else { return Vec::new() };
    let mut out = Vec::new();
    for dp in list {
        let Some(fields) = nodes(dp.value) else { continue };
        for name in fields.into_iter().filter(|n| n.tag == 0xa0) {
            for full in nodes(name.value).unwrap_or_default().into_iter().filter(|n| n.tag == 0xa0) {
                out.extend(uris(full.value));
            }
        }
    }
    out
}

/// `(issuerDomainPolicy, subjectDomainPolicy)` pairs of a CA certificate, dotted.
fn policy_mappings(ca: &Cert) -> Vec<(String, String)> {
    let Some(exts) = extensions(&ca.signed.tbs) else { return Vec::new() };
    let Some(list) = ext(&exts, OID_POLICY_MAPPINGS).and_then(one).and_then(|s| nodes(s.value)) else { return Vec::new() };
    list.into_iter()
        .filter_map(|m| {
            let f = nodes(m.value)?;
            Some((crate::meet_x509::oid_text(f.first()?.value)?, crate::meet_x509::oid_text(f.get(1)?.value)?))
        })
        .collect()
}

/// The serialNumber INTEGER contents of a TBSCertificate.
fn serial_raw(tbs: &[u8]) -> Option<&[u8]> {
    let f = nodes(one(tbs)?.value)?;
    let i = usize::from(f.first()?.tag == 0xa0);
    f.get(i).filter(|n| n.tag == 0x02).map(|n| n.value)
}

/// The subjectPublicKey BIT STRING contents (without the unused-bits byte) of a SubjectPublicKeyInfo.
fn key_bits(spki: &[u8]) -> Option<&[u8]> {
    let f = nodes(one(spki)?.value)?;
    f.get(1).filter(|n| n.tag == 0x03)?.value.get(1..)
}

fn sha1(data: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, data).as_ref().to_vec()
}

/// A UTCTime or GeneralizedTime (`Z`, fractions of a second ignored) as unix seconds.
fn when(n: &Node) -> Option<i64> {
    let s = std::str::from_utf8(n.value).ok()?.strip_suffix('Z')?;
    let (year, rest) = match n.tag {
        0x18 => (s.get(..4)?.parse::<i64>().ok()?, s.get(4..)?),
        0x17 => {
            let yy: i64 = s.get(..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, s.get(2..)?)
        }
        _ => return None,
    };
    let two = |i: usize| -> Option<i64> { rest.get(i..i + 2)?.parse().ok() };
    let (mo, d, h, mi, se) = (two(0)?, two(2)?, two(4)?, two(6)?, two(8)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(crate::meet_json::days_from_civil(year, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + se)
}

/// `thisUpdate <= now < nextUpdate`, or `thisUpdate` within a day without `nextUpdate` (`thisUpdate` may be up to 5
/// minutes ahead of this clock).
fn fresh(this: i64, next: Option<i64>, now: i64) -> bool {
    if this > now + SKEW {
        return false;
    }
    match next {
        None => now - this <= NO_NEXT,
        Some(n) => now < n,
    }
}

/// A signature by the key in `spki` with the signature algorithm `alg` (OID contents) over `data`.
fn signed_by(spki: &[u8], alg: &[u8], data: &[u8], sig: &[u8]) -> bool {
    use aws_lc_rs::signature::{self as s, UnparsedPublicKey};
    let Some(f) = one(spki).and_then(|k| nodes(k.value)) else { return false };
    let Some(ai) = f.first().and_then(|a| nodes(a.value)) else { return false };
    let (Some(kind), Some(key)) = (ai.first(), key_bits(spki)) else { return false };
    let param = ai.get(1).map_or(&[][..], |p| p.value);
    let alg: &'static dyn s::VerificationAlgorithm = match (kind.value, param, alg) {
        (OID_EC_KEY, OID_P256, OID_ECDSA_SHA256) => &s::ECDSA_P256_SHA256_ASN1,
        (OID_EC_KEY, OID_P256, OID_ECDSA_SHA384) => &s::ECDSA_P256_SHA384_ASN1,
        (OID_EC_KEY, OID_P384, OID_ECDSA_SHA384) => &s::ECDSA_P384_SHA384_ASN1,
        (OID_EC_KEY, OID_P384, OID_ECDSA_SHA256) => &s::ECDSA_P384_SHA256_ASN1,
        (OID_RSA_KEY, _, OID_RSA_SHA256) => &s::RSA_PKCS1_2048_8192_SHA256,
        (OID_RSA_KEY, _, OID_RSA_SHA384) => &s::RSA_PKCS1_2048_8192_SHA384,
        (OID_RSA_KEY, _, OID_RSA_SHA512) => &s::RSA_PKCS1_2048_8192_SHA512,
        _ => return false,
    };
    UnparsedPublicKey::new(alg, key).verify(data, sig).is_ok()
}

// ── The checks ──────────────────────────────────────────────────────────────────────────────────────────────

/// Why a card does not sign in (the words follow "Your card could not be accepted: ").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoCard,
    Path,
    NotSigning,
    NotClient,
    CardAuth,
    Policy,
    IssuerPolicy,
    Revoked,
    Unknown,
    ManyEmails,
    NoIdentity,
    UpnUnknown,
}

impl Refusal {
    /// The short reason an audit entry and the log carry.
    pub fn code(self) -> &'static str {
        match self {
            Refusal::NoCard => "no-card",
            Refusal::Path => "path",
            Refusal::NotSigning => "not-signing",
            Refusal::NotClient => "not-client",
            Refusal::CardAuth => "card-auth",
            Refusal::Policy => "policy",
            Refusal::IssuerPolicy => "issuer-policy",
            Refusal::Revoked => "revoked",
            Refusal::Unknown => "unknown",
            Refusal::ManyEmails => "many-emails",
            Refusal::NoIdentity => "no-identity",
            Refusal::UpnUnknown => "upn-unknown",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Refusal::NoCard => NO_CARD,
            Refusal::Path => "it does not chain to a trusted card issuer, or it is not valid now",
            Refusal::NotSigning => "the card certificate is not for signing",
            Refusal::NotClient => "the card certificate is not for signing in",
            Refusal::CardAuth => "it is the card authentication certificate; use the PIV authentication one",
            Refusal::Policy => "the card certificate does not have an accepted policy",
            Refusal::IssuerPolicy => "the card's issuer does not have an accepted policy",
            Refusal::Revoked => "the card certificate is revoked",
            Refusal::Unknown => "its revocation status could not be checked",
            Refusal::ManyEmails => "the card has more than one email address",
            Refusal::NoIdentity => "the card has no email or UPN this console can use",
            Refusal::UpnUnknown => "the card's UPN is not in this console's list",
        }
    }

    /// The refusal a person reads.
    pub fn error(self) -> ApiError {
        match self {
            Refusal::NoCard => ApiError::with("smartcard-refused", NO_CARD),
            r => ApiError::with("smartcard-refused", format!("Your card could not be accepted: {}.", r.words())),
        }
    }
}

/// A card that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// The person it maps to (lower case).
    pub email: String,
    /// `good` or `unknown` (best effort only).
    pub revocation: &'static str,
    pub card_sha256: String,
}

/// The revocation state a source answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Good,
    Revoked,
    Unanswered,
}

/// The path from the card through the presented CA certificates to one of `anchors`, every certificate valid at
/// `now` (seconds), each CA a CA with keyCertSign whose pathLenConstraint allows the CAs below it. Card first,
/// anchor last.
fn card_path(leaf: &Cert, presented: &[Cert], anchors: &[Cert], now: i64) -> Option<Vec<Cert>> {
    if leaf.ca || !leaf.valid_at(now) {
        return None;
    }
    fn ca_ok(c: &Cert, below: usize, now: i64) -> bool {
        c.ca && c.key_cert_sign != Some(false) && c.valid_at(now) && c.path_len.is_none_or(|n| n >= below as i64)
    }
    fn extend(path: &mut Vec<Cert>, presented: &[Cert], anchors: &[Cert], now: i64) -> bool {
        let below = path.len() - 1;
        let cur = path[path.len() - 1].clone();
        if let Some(a) = anchors.iter().find(|a| ca_ok(a, below, now) && cur.issued_by(a)) {
            path.push(a.clone());
            return true;
        }
        if path.len() >= CHAIN_MAX {
            return false;
        }
        for c in presented {
            if ca_ok(c, below, now) && !path.iter().any(|p| p.spki == c.spki && p.subject == c.subject) && cur.issued_by(c) {
                path.push(c.clone());
                if extend(path, presented, anchors, now) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut path = vec![leaf.clone()];
    extend(&mut path, presented, anchors, now).then_some(path)
}

/// The card asserts one of `accepted` and no card authentication policy; each CA between the card and the anchor
/// asserts an accepted OID (or one mapped to it with policyMappings) or anyPolicy. Full RFC 5280 policy-tree
/// processing is not claimed (as `meet_sso.card_policies`).
fn card_policies(path: &[Cert], accepted: &[String]) -> Result<(), Refusal> {
    let leaf = &path[0];
    if leaf.policies.iter().any(|p| CARD_AUTH_OIDS.contains(&p.as_str())) {
        return Err(Refusal::CardAuth);
    }
    let mut want: Vec<String> = leaf.policies.iter().filter(|p| accepted.contains(p)).cloned().collect();
    if want.is_empty() {
        return Err(Refusal::Policy);
    }
    for ca in &path[1..path.len() - 1] {
        let mapped: Vec<(String, String)> = policy_mappings(ca).into_iter().filter(|(_, s)| want.contains(s)).collect();
        if !ca.has_policy(ANY_POLICY) && !ca.policies.iter().any(|p| want.contains(p)) && mapped.is_empty() {
            return Err(Refusal::IssuerPolicy);
        }
        want.extend(mapped.into_iter().map(|(i, _)| i));
    }
    Ok(())
}

/// The OCSP CertID of a card under its issuer (SHA-1, as RFC 5019 responders require: an identifier, not a
/// signature): (DER, issuerNameHash, issuerKeyHash, serial contents).
struct CertId {
    der: Vec<u8>,
    name_hash: Vec<u8>,
    key_hash: Vec<u8>,
}

fn cert_id(leaf: &Cert, issuer: &Cert) -> Option<CertId> {
    use crate::fleet_x509::der;
    let serial = serial_raw(&leaf.signed.tbs)?;
    let (name_hash, key_hash) = (sha1(&issuer.subject), sha1(key_bits(&issuer.spki)?));
    let alg = der(0x30, &[der(0x06, OID_SHA1), der(0x05, &[])].concat());
    let body = [alg, der(0x04, &name_hash), der(0x04, &key_hash), der(0x02, serial)].concat();
    Some(CertId { der: der(0x30, &body), name_hash, key_hash })
}

/// An OCSPRequest for one CertID with a nonce extension (RFC 8954).
fn ocsp_request(id: &CertId, nonce: &[u8]) -> Vec<u8> {
    use crate::fleet_x509::der;
    let request = der(0x30, &id.der);
    let nonce_ext = der(0x30, &[der(0x06, OID_OCSP_NONCE), der(0x04, &der(0x04, nonce))].concat());
    let tbs = der(0x30, &[der(0x30, &request), der(0xa2, &der(0x30, &nonce_ext))].concat());
    der(0x30, &tbs)
}

/// The state a BasicOCSPResponse gives the card, signed by the issuer or by a responder the issuer certified for
/// OCSPSigning (valid now); None for no usable answer. A nonce is sent, not required back.
fn ocsp_status(data: &[u8], id: &CertId, leaf: &Cert, issuer: &Cert, now: i64) -> Option<Status> {
    let f = nodes(one(data)?.value)?;
    if f.first()?.tag != 0x0a || f[0].value != [0] {
        return None;
    }
    let rb = nodes(one(f.get(1).filter(|n| n.tag == 0xa0)?.value)?.value)?;
    if rb.first()?.value != OID_OCSP_BASIC {
        return None;
    }
    let basic = nodes(one(rb.get(1).filter(|n| n.tag == 0x04)?.value)?.value)?;
    let (tbs, alg, sig) = (basic.first()?, basic.get(1)?, basic.get(2)?);
    let alg = nodes(alg.value)?.first()?.value;
    let sig = sig.value.get(1..)?;
    let certs: Vec<Cert> = basic.get(3).filter(|n| n.tag == 0xa0).and_then(|n| one(n.value)).and_then(|s| nodes(s.value)).map(|l| l.iter().filter_map(|c| Cert::from_der(c.raw)).collect()).unwrap_or_default();
    let mut rd = nodes(tbs.value)?.into_iter().peekable();
    if rd.peek()?.tag == 0xa0 {
        rd.next();
    }
    let responder = rd.next()?;
    let _produced = rd.next()?;
    let responses = rd.next().filter(|n| n.tag == 0x30)?;
    let names = |c: &Cert| match responder.tag {
        0xa1 => one(responder.value).is_some_and(|n| n.raw == c.subject.as_slice()),
        0xa2 => one(responder.value).is_some_and(|k| key_bits(&c.spki).is_some_and(|b| sha1(b) == k.value)),
        _ => false,
    };
    let key = if names(issuer) {
        issuer.spki.clone()
    } else {
        certs.iter().find(|c| names(c) && has_eku(c, OID_OCSP_SIGNING) && c.issuer == issuer.subject && c.valid_at(now) && c.issued_by(issuer))?.spki.clone()
    };
    if !signed_by(&key, alg, tbs.raw, sig) {
        return None;
    }
    for single in nodes(responses.value)? {
        let s = nodes(single.value)?;
        let (cid, status, this) = (nodes(s.first()?.value)?, s.get(1)?, when(s.get(2)?)?);
        let next = s.get(3).filter(|n| n.tag == 0xa0).and_then(|n| one(n.value)).and_then(|n| when(&n));
        let same = cid.len() == 4
            && nodes(cid[0].value).and_then(|a| a.first().map(|o| o.value == OID_SHA1)).unwrap_or(false)
            && cid[1].value == id.name_hash.as_slice()
            && cid[2].value == id.key_hash.as_slice()
            && int_hex(cid[3].value) == leaf.serial;
        if !same || !fresh(this, next, now) {
            continue;
        }
        match status.tag {
            0x80 => return Some(Status::Good),
            0xa1 => return Some(Status::Revoked),
            _ => {}
        }
    }
    None
}

/// OCSP to the card's AIA responders (http only), in order, until one answers good or revoked.
fn card_ocsp(leaf: &Cert, exts: &[(&[u8], &[u8])], issuer: &Cert, now: i64, fetch: &dyn Fetch) -> Status {
    let Some(id) = cert_id(leaf, issuer) else { return Status::Unanswered };
    for url in ocsp_urls(ext(exts, OID_AIA)).iter().filter(|u| u.to_ascii_lowercase().starts_with("http://")) {
        let nonce = crate::console_auth::random(16).unwrap_or_default();
        let Some(data) = fetch.fetch(url, Some(&ocsp_request(&id, &nonce)), "application/ocsp-request") else { continue };
        if let Some(s) = ocsp_status(&data, &id, leaf, issuer, now) {
            return s;
        }
    }
    Status::Unanswered
}

/// The card's CRL distribution points (http only): the first CRL of the issuer, signed by it and current.
fn card_crl(leaf: &Cert, exts: &[(&[u8], &[u8])], issuer: &Cert, now: i64, fetch: &dyn Fetch) -> Status {
    for url in crl_urls(ext(exts, OID_CDP)).iter().filter(|u| u.to_ascii_lowercase().starts_with("http://")) {
        let Some(data) = fetch.fetch(url, None, "") else { continue };
        let crl = if data.trim_ascii_start().starts_with(b"-----") { Crl::from_pem(&data) } else { Crl::from_der(&data) };
        let Some(crl) = crl.filter(|c| c.issuer == issuer.subject && c.signature_valid(&issuer.spki) && fresh(c.this_update, c.next_update, now)) else { continue };
        return if crl.serials.contains(&leaf.serial) { Status::Revoked } else { Status::Good };
    }
    Status::Unanswered
}

/// A UPN otherName value: a UTF8String or IA5String, inside the [0] EXPLICIT the otherName carries.
fn upn_text(value: &[u8]) -> Option<String> {
    let mut n = one(value)?;
    if n.tag == 0xa0 {
        n = one(n.value)?;
    }
    matches!(n.tag, 0x0c | 0x16).then(|| String::from_utf8(n.value.to_vec()).ok())?
}

/// The person a card names: `email`, its one rfc822Name; `upn`, its one UPN otherName through `upn_map` (UPNs
/// compared without case).
fn card_email(exts: &[(&[u8], &[u8])], rule: &Rule) -> Result<String, Refusal> {
    let names = ext(exts, OID_SAN).and_then(one).and_then(|s| nodes(s.value)).unwrap_or_default();
    let raw = if rule.map_upn {
        let upns: Vec<Option<String>> = names
            .iter()
            .filter(|g| g.tag == 0xa0)
            .filter_map(|g| {
                let f = nodes(g.value)?;
                (f.first()?.tag == 0x06 && f[0].value == OID_UPN).then(|| f.get(1).filter(|n| n.tag == 0xa0).and_then(|n| upn_text(n.value)))
            })
            .collect();
        let [Some(upn)] = upns.as_slice() else { return Err(Refusal::NoIdentity) };
        let upn = upn.to_lowercase();
        let found: Vec<&String> = rule.upn_map.iter().filter(|(k, _)| k.to_lowercase() == upn).map(|(_, e)| e).collect();
        let [email] = found.as_slice() else { return Err(Refusal::UpnUnknown) };
        (*email).clone()
    } else {
        let emails: Vec<&[u8]> = names.iter().filter(|g| g.tag == 0x81).map(|g| g.value).collect();
        if emails.len() > 1 {
            return Err(Refusal::ManyEmails);
        }
        emails.first().and_then(|e| std::str::from_utf8(e).ok()).unwrap_or("").to_owned()
    };
    email_of(Some(raw.as_str())).ok_or(Refusal::NoIdentity)
}

/// Every check of a presented card (`chain`: DER, the card first), in order: path, key usage, policy, revocation
/// (OCSP, then the CRL; unanswered refused under `required`) and the person it maps to. `now` in seconds.
pub fn check_card(chain: &[Vec<u8>], rule: &Rule, now: i64, fetch: &dyn Fetch) -> Result<Checked, Refusal> {
    let (leaf_der, rest) = chain.split_first().ok_or(Refusal::NoCard)?;
    let leaf = Cert::from_der(leaf_der).ok_or(Refusal::Path)?;
    let presented: Vec<Cert> = rest.iter().take(CHAIN_MAX).filter_map(|d| Cert::from_der(d)).collect();
    let path = card_path(&leaf, &presented, &rule.anchors, now).ok_or(Refusal::Path)?;
    let exts = extensions(&leaf.signed.tbs).ok_or(Refusal::Path)?;
    let signing = ext(&exts, OID_KU).and_then(one).is_some_and(|b| b.tag == 0x03 && b.value.get(1).is_some_and(|x| x & 0x80 != 0));
    if !signing {
        return Err(Refusal::NotSigning);
    }
    if let Some(eku) = ext(&exts, OID_EKU) {
        if !eku_ids(eku).iter().any(|o| [OID_CLIENT_AUTH, OID_SMARTCARD_LOGON, OID_ANY_EKU].contains(o)) {
            return Err(Refusal::NotClient);
        }
    }
    card_policies(&path, &rule.policies)?;
    let issuer = &path[1];
    let state = match card_ocsp(&leaf, &exts, issuer, now, fetch) {
        Status::Unanswered => card_crl(&leaf, &exts, issuer, now, fetch),
        s => s,
    };
    let revocation = match state {
        Status::Revoked => return Err(Refusal::Revoked),
        Status::Good => "good",
        Status::Unanswered if rule.ocsp_required => return Err(Refusal::Unknown),
        Status::Unanswered => "unknown",
    };
    Ok(Checked { email: card_email(&exts, rule)?, revocation, card_sha256: sha256_hex(leaf_der) })
}

// ── The card of the request being served ────────────────────────────────────────────────────────────────────

thread_local! {
    /// The TLS client certificate chain of the request `Console::http` is serving on this thread (a card step-up
    /// reads it).
    static REQUEST_CARD: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

/// While alive, the request's card is the one `card_stepup` checks.
pub(crate) struct CardScope;

impl CardScope {
    pub(crate) fn enter(card: &[Vec<u8>]) -> CardScope {
        REQUEST_CARD.with(|c| {
            let mut c = c.borrow_mut();
            c.clear();
            c.extend_from_slice(card);
        });
        CardScope
    }
}

impl Drop for CardScope {
    fn drop(&mut self) {
        REQUEST_CARD.with(|c| c.borrow_mut().clear());
    }
}

// ── The console ─────────────────────────────────────────────────────────────────────────────────────────────

impl Console {
    fn card_rule(&self) -> Option<Rule> {
        let v = self.inner.lock().book.settings.smartcard.clone()?;
        Rule::from_setting(&v)
    }

    /// Whether the browser port asks for a client certificate (the setting is on).
    pub(crate) fn card_offered(&self) -> bool {
        self.inner.lock().book.settings.smartcard.is_some()
    }

    /// A refused card sign-in: logged, audited `signin.fail` with method `smartcard`.
    fn card_refused(&self, email: Option<&str>, ip: &str, why: &str, t: i64) {
        self.logger.security("console.signin-refused", &Fields::new().with("method", METHOD).with("email", email).with("ip", ip).with("why", why), Level::Warn);
        self.audit_signin_failed(METHOD, email, ip, why, t);
    }

    /// POST login/smartcard {banner}: the request's TLS client certificate (`card`, the card first) checked against
    /// the `smartcard` setting, mapped to a person of the console, then the session as a passkey sign-in starts it
    /// (`signin.ok` with methods ["smartcard"]). The notice is accepted first (12a item 1).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn login_smartcard(&self, card: &[Vec<u8>], source: &str, ip: &str, agent: &str, body: &Value, origin: &str, t: i64) -> Result<Out, ApiError> {
        let banner = body.get("banner").and_then(Value::as_bool).unwrap_or(false);
        {
            let mut inner = self.inner.lock();
            self.signin_limit(&mut inner, source, t)?;
        }
        let Some(rule) = self.card_rule() else {
            self.card_refused(None, ip, "not-set-up", t);
            return Err(ApiError::with("smartcard-refused", NOT_SET_UP));
        };
        self.consent_check(banner, ip, t)?;
        let checked = match with_fetch(|f| check_card(card, &rule, t.div_euclid(1000), f)) {
            Ok(c) => c,
            Err(r) => {
                self.card_refused(None, ip, r.code(), t);
                return Err(r.error());
            }
        };
        if !self.inner.lock().book.people.contains_key(&checked.email) {
            self.card_refused(Some(&checked.email), ip, "no-account", t);
            return Err(ApiError::with("signin-refused", SIGNIN_REFUSED));
        }
        self.logger.security("console.signin-card", &Fields::new().with("email", checked.email.as_str()).with("card_sha256", checked.card_sha256.as_str()).with("revocation", checked.revocation), Level::Info);
        self.finish_signin(&checked.email, METHOD, vec![METHOD.to_owned()], banner, origin, (ip, agent), t).inspect_err(|e| self.card_refused(Some(&checked.email), ip, e.code, t))
    }

    /// `stepup/begin` answers `card: true` for a session a card started, when this request presents a card.
    pub(crate) fn card_stepup_offered(&self, sid: &str) -> bool {
        let presented = REQUEST_CARD.with(|c| !c.borrow().is_empty());
        let inner = self.inner.lock();
        presented && inner.book.settings.smartcard.is_some() && inner.sessions.get(sid).is_some_and(|s| s.method == METHOD)
    }

    /// A step-up `{ceremony, card: true}` (its binding already checked): this request's card passes every check
    /// now and maps to the caller. Err is the logged reason.
    pub(crate) fn card_stepup(&self, who: &Who, t: i64) -> Result<StepOk, String> {
        let rule = self.card_rule().ok_or("smart card sign-in is not set up")?;
        let card = REQUEST_CARD.with(|c| c.borrow().clone());
        let checked = with_fetch(|f| check_card(&card, &rule, t.div_euclid(1000), f)).map_err(|r| r.words().to_owned())?;
        if checked.email != who.email {
            return Err("the card is another person's".into());
        }
        let anchor = self.inner.lock().book.people.get(&who.email).map(|p| p.anchor.clone()).ok_or("the account is gone")?;
        Ok(StepOk { method: METHOD.into(), anchor, invited_by: None, enrollment: false })
    }

    /// POST settings/smartcard {smartcard, reason, stepup}: the setting (null turns it off), a second-admin action
    /// when two-person control is on.
    pub(crate) fn settings_smartcard(&self, who: &Who, params: &Value, t: i64) -> Result<Done, ApiError> {
        let reason = reason_of(params.get("reason"))?;
        let v = match params.get("smartcard") {
            Some(Value::Null) => Value::Null,
            Some(v) => check_setting(v)?,
            None => return Err(bad("smartcard is the setting, or null to turn smart card sign-in off.")),
        };
        let p = json!({ "smartcard": v, "reason": reason });
        let mut d = self.second_or_run(who, "settings.smartcard", "-", &p, t, || self.run_smartcard(&p))?;
        d.detail = json!({ "smartcard": summary(&v), "reason": reason });
        Ok(d)
    }

    /// Put a `settings.smartcard` change in force; turning it off ends the sessions cards started.
    pub(crate) fn run_smartcard(&self, params: &Value) -> Result<Value, ApiError> {
        let v = match params.get("smartcard") {
            None | Some(Value::Null) => None,
            Some(v) => Some(check_setting(v)?),
        };
        let mut inner = self.inner.lock();
        if v.is_none() {
            inner.sessions.retain(|_, s| s.method != METHOD);
        }
        inner.book.settings.smartcard = v;
        self.save_book(&mut inner)?;
        Ok(json!({ "ok": true }))
    }
}

// ── The browser port's client certificate request ──────────────────────────────────────────────────────────

/// The console's browser port asks for a client certificate while `smartcard` is set and never requires one, so
/// passkey sign-in keeps working. The handshake proves the private key; the card is judged at sign-in. No CA names
/// are sent (the anchors change with the setting), so the browser offers any certificate it holds.
pub struct CardVerifier {
    console: Weak<Console>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl std::fmt::Debug for CardVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CardVerifier")
    }
}

/// The verifier for `console`'s browser port.
pub fn verifier(console: &Arc<Console>) -> Arc<dyn ClientCertVerifier> {
    Arc::new(CardVerifier { console: Arc::downgrade(console), provider: Arc::new(crate::server::provider()) })
}

impl ClientCertVerifier for CardVerifier {
    fn offer_client_auth(&self) -> bool {
        self.console.upgrade().is_some_and(|c| c.card_offered())
    }

    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(&self, end_entity: &CertificateDer<'_>, _intermediates: &[CertificateDer<'_>], _now: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        if Cert::from_der(end_entity).is_none() {
            return Err(rustls::Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────────────────────────────────────

/// A test CA, cards, revocation lists and OCSP answers (P-256, signed on AWS-LC).
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::fleet_x509::{alg_for, der, integer, name, policies_extension, signed_by as sign_wrap, time, Curve, Key, OID_CN};

    pub const T0: i64 = 1_800_000_000_000;
    pub const DAY: i64 = 86_400_000;
    pub const OCSP_URL: &str = "http://ocsp.card.test/";
    pub const CRL_URL: &str = "http://crl.card.test/ca.crl";
    pub const POLICY: &str = "2.16.840.1.101.3.2.1.3.13";
    pub const OTHER_POLICY: &str = "2.16.840.1.101.3.2.1.3.7";

    fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        der(0x30, &parts.concat())
    }

    fn extension(oid: &[u8], critical: bool, value: Vec<u8>) -> Vec<u8> {
        let mut parts = vec![der(0x06, oid)];
        if critical {
            parts.push(der(0x01, &[0xff]));
        }
        parts.push(der(0x04, &value));
        seq(&parts)
    }

    pub struct Ca {
        pub key: Key,
        pub der: Vec<u8>,
    }

    impl Ca {
        pub fn new() -> Ca {
            let key = Key::generate(Curve::P256).unwrap();
            let der = crate::fleet_x509::meet_test_ca(&key, "Test Card Root", None, T0 - 365 * DAY, T0 + 5 * 365 * DAY);
            Ca { key, der }
        }

        pub fn pem(&self) -> String {
            crate::meet_x509::der_to_pem(&self.der)
        }

        pub fn cert(&self) -> Cert {
            Cert::from_der(&self.der).unwrap()
        }
    }

    /// What a card certificate says.
    pub struct Card<'a> {
        pub serial: u8,
        pub email: Option<&'a str>,
        pub upn: Option<&'a str>,
        pub policies: &'a [&'a str],
        pub not_before: i64,
        pub not_after: i64,
        pub client_auth: bool,
    }

    impl Default for Card<'_> {
        fn default() -> Self {
            Card { serial: 0x21, email: Some("alice@acme.example"), upn: None, policies: &[POLICY], not_before: T0 - 30 * DAY, not_after: T0 + 365 * DAY, client_auth: true }
        }
    }

    /// A card certificate the CA issued: digitalSignature, the extended key usage, the SAN, the policies, the AIA
    /// OCSP responder and the CRL distribution point.
    pub fn card(ca: &Ca, c: &Card) -> Vec<u8> {
        let key = Key::generate(Curve::P256).unwrap();
        let mut san = Vec::new();
        if let Some(e) = c.email {
            san.push(der(0x81, e.as_bytes()));
        }
        if let Some(u) = c.upn {
            san.push(der(0xa0, &[der(0x06, OID_UPN), der(0xa0, &der(0x0c, u.as_bytes()))].concat()));
        }
        let eku = if c.client_auth { OID_CLIENT_AUTH } else { &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04][..] };
        let mut exts = vec![
            extension(OID_KU, true, der(0x03, &[0x07, 0x80])),
            extension(OID_EKU, false, seq(&[der(0x06, eku)])),
            extension(OID_SAN, false, seq(&san)),
            extension(OID_AIA, false, seq(&[seq(&[der(0x06, OID_OCSP), der(0x86, OCSP_URL.as_bytes())])])),
            extension(OID_CDP, false, seq(&[seq(&[der(0xa0, &der(0xa0, &der(0x86, CRL_URL.as_bytes())))])])),
        ];
        if !c.policies.is_empty() {
            exts.push(policies_extension(c.policies).unwrap());
        }
        let issuer = ca.cert().subject;
        let tbs = seq(&[der(0xa0, &der(0x02, &[2])), integer(&[c.serial]), alg_for(Curve::P256), issuer, seq(&[time(c.not_before), time(c.not_after)]), name(&[(OID_CN, "CARD.HOLDER.1234567890")]), key.spki(), der(0xa3, &seq(&exts))]);
        sign_wrap(Curve::P256, &tbs, &ca.key.sign(&tbs).unwrap())
    }

    /// The CA's CRL at `t` revoking `serials`.
    pub fn crl(ca: &Ca, t: i64, serials: &[u8]) -> Vec<u8> {
        let entries: Vec<(Vec<u8>, i64)> = serials.iter().map(|s| (vec![*s], t - DAY)).collect();
        crate::fleet_x509::sign_crl(&ca.der, &ca.key, t - DAY, t + 7 * DAY, &[1], &entries).unwrap()
    }

    /// The CA's own OCSP answer for `card_der` at `t`: `status` 0 good, 1 revoked, 2 unknown.
    pub fn ocsp(ca: &Ca, card_der: &[u8], status: u8, t: i64) -> Vec<u8> {
        let (leaf, issuer) = (Cert::from_der(card_der).unwrap(), ca.cert());
        let id = cert_id(&leaf, &issuer).unwrap();
        let state = match status {
            0 => der(0x80, &[]),
            1 => der(0xa1, &time(t - DAY)),
            _ => der(0x82, &[]),
        };
        let single = seq(&[id.der.clone(), state, time(t - 60_000), der(0xa0, &time(t + DAY))]);
        let rd = seq(&[der(0xa2, &der(0x04, &id.key_hash)), time(t), seq(&[single])]);
        let sig = ca.key.sign(&rd).unwrap();
        let basic = seq(&[rd, alg_for(Curve::P256), der(0x03, &[&[0u8][..], &sig].concat())]);
        seq(&[der(0x0a, &[0]), der(0xa0, &seq(&[der(0x06, OID_OCSP_BASIC), der(0x04, &basic)]))])
    }

    /// Revocation sources by URL; every request asked is kept.
    #[derive(Default)]
    pub struct Served {
        pub answers: Vec<(String, Vec<u8>)>,
        pub asked: RefCell<Vec<String>>,
    }

    impl Served {
        pub fn with(answers: Vec<(&str, Vec<u8>)>) -> Served {
            Served { answers: answers.into_iter().map(|(u, a)| (u.to_owned(), a)).collect(), asked: RefCell::new(Vec::new()) }
        }
    }

    impl Fetch for Served {
        fn fetch(&self, url: &str, body: Option<&[u8]>, _content_type: &str) -> Option<Vec<u8>> {
            self.asked.borrow_mut().push(format!("{} {url}", if body.is_some() { "POST" } else { "GET" }));
            self.answers.iter().find(|(u, _)| u == url).map(|(_, a)| a.clone())
        }
    }

    /// A setting for `ca`: `map` email or upn (then `upn_map`), `ocsp` required or best_effort.
    pub fn setting(ca: &Ca, map: &str, ocsp: &str, upn_map: Option<Value>) -> Value {
        let mut v = json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": ocsp, "map": map });
        if let Some(m) = upn_map {
            v["upn_map"] = m;
        }
        check_setting(&v).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;

    fn rule(v: &Value) -> Rule {
        Rule::from_setting(v).unwrap()
    }

    fn now() -> i64 {
        T0 / 1000
    }

    #[test]
    fn the_setting_is_checked_like_the_piv_rule() {
        let ca = Ca::new();
        let good = json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "email" });
        assert!(check_setting(&good).is_ok());
        let upn = json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "best_effort", "map": "upn", "upn_map": { "1234567890@mil": "Alice@Acme.example" } });
        assert_eq!(check_setting(&upn).unwrap()["upn_map"]["1234567890@mil"], "alice@acme.example");
        let leaf_pem = crate::meet_x509::der_to_pem(&card(&ca, &Card::default()));
        let mut bad_ones = vec![
            json!({ "anchors": [], "policies": [POLICY], "ocsp": "required", "map": "email" }),
            json!({ "anchors": ["not a pem"], "policies": [POLICY], "ocsp": "required", "map": "email" }),
            json!({ "anchors": [leaf_pem], "policies": [POLICY], "ocsp": "required", "map": "email" }),
            json!({ "anchors": [ca.pem()], "policies": ["3.1"], "ocsp": "required", "map": "email" }),
            json!({ "anchors": [ca.pem()], "policies": ["01.2.3"], "ocsp": "required", "map": "email" }),
            json!({ "anchors": [ca.pem()], "policies": [CARD_AUTH_OIDS[0]], "ocsp": "required", "map": "email" }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "sometimes", "map": "email" }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "dn" }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "upn" }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "email", "upn_map": { "a@mil": "a@acme.example" } }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "upn", "upn_map": { "nohere": "a@acme.example" } }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "upn", "upn_map": { "a@mil": "not an email" } }),
            json!({ "anchors": [ca.pem()], "policies": [POLICY], "ocsp": "required", "map": "email", "label": "x" }),
        ];
        bad_ones.push(json!({ "anchors": vec![ca.pem(); 9], "policies": [POLICY], "ocsp": "required", "map": "email" }));
        for (i, b) in bad_ones.iter().enumerate() {
            assert_eq!(check_setting(b).err().map(|e| e.code), Some("invalid"), "case {i}");
        }
    }

    #[test]
    fn a_card_maps_by_email_with_a_good_crl() {
        let ca = Ca::new();
        let leaf = card(&ca, &Card::default());
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[0x99]))]);
        let got = check_card(&[leaf.clone()], &rule(&setting(&ca, "email", "required", None)), now(), &served).unwrap();
        assert_eq!((got.email.as_str(), got.revocation), ("alice@acme.example", "good"));
        assert_eq!(got.card_sha256, sha256_hex(&leaf));
        // OCSP first (no answer), then the CRL.
        assert_eq!(*served.asked.borrow(), vec![format!("POST {OCSP_URL}"), format!("GET {CRL_URL}")]);
    }

    #[test]
    fn a_card_maps_by_upn_through_the_upn_map() {
        let ca = Ca::new();
        let leaf = card(&ca, &Card { email: None, upn: Some("1234567890@MIL"), ..Card::default() });
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[]))]);
        let r = rule(&setting(&ca, "upn", "required", Some(json!({ "1234567890@mil": "bob@acme.example" }))));
        assert_eq!(check_card(&[leaf.clone()], &r, now(), &served).unwrap().email, "bob@acme.example");
        // An unknown UPN, and a card with no UPN at all.
        let other = rule(&setting(&ca, "upn", "required", Some(json!({ "999@mil": "bob@acme.example" }))));
        assert_eq!(check_card(&[leaf], &other, now(), &served), Err(Refusal::UpnUnknown));
        let email_only = card(&ca, &Card::default());
        assert_eq!(check_card(&[email_only], &r, now(), &served), Err(Refusal::NoIdentity));
    }

    #[test]
    fn a_card_without_an_accepted_policy_or_for_card_authentication_is_refused() {
        let ca = Ca::new();
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[]))]);
        let r = rule(&setting(&ca, "email", "required", None));
        let wrong = card(&ca, &Card { policies: &[OTHER_POLICY], ..Card::default() });
        assert_eq!(check_card(&[wrong], &r, now(), &served), Err(Refusal::Policy));
        let none = card(&ca, &Card { policies: &[], ..Card::default() });
        assert_eq!(check_card(&[none], &r, now(), &served), Err(Refusal::Policy));
        let auth = card(&ca, &Card { policies: &[POLICY, CARD_AUTH_OIDS[1]], ..Card::default() });
        assert_eq!(check_card(&[auth], &r, now(), &served), Err(Refusal::CardAuth));
    }

    #[test]
    fn an_expired_card_or_one_of_another_issuer_is_refused() {
        let (ca, other) = (Ca::new(), Ca::new());
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[]))]);
        let r = rule(&setting(&ca, "email", "required", None));
        let expired = card(&ca, &Card { not_before: T0 - 400 * DAY, not_after: T0 - DAY, ..Card::default() });
        assert_eq!(check_card(&[expired], &r, now(), &served), Err(Refusal::Path));
        let early = card(&ca, &Card { not_before: T0 + DAY, ..Card::default() });
        assert_eq!(check_card(&[early], &r, now(), &served), Err(Refusal::Path));
        let foreign = card(&other, &Card::default());
        assert_eq!(check_card(&[foreign.clone()], &r, now(), &served), Err(Refusal::Path));
        // Presenting the other CA does not make it an anchor.
        assert_eq!(check_card(&[foreign, other.der.clone()], &r, now(), &served), Err(Refusal::Path));
        // No certificate at all.
        assert_eq!(check_card(&[], &r, now(), &served), Err(Refusal::NoCard));
    }

    #[test]
    fn a_card_not_for_signing_in_is_refused() {
        let ca = Ca::new();
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[]))]);
        let mail_only = card(&ca, &Card { client_auth: false, ..Card::default() });
        assert_eq!(check_card(&[mail_only], &rule(&setting(&ca, "email", "required", None)), now(), &served), Err(Refusal::NotClient));
    }

    #[test]
    fn a_card_revoked_by_the_crl_is_refused() {
        let ca = Ca::new();
        let leaf = card(&ca, &Card::default());
        let r = rule(&setting(&ca, "email", "best_effort", None));
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[0x21]))]);
        assert_eq!(check_card(&[leaf.clone()], &r, now(), &served), Err(Refusal::Revoked));
        // A CRL past its nextUpdate, or signed by another CA, is no answer.
        let stale = Served::with(vec![(CRL_URL, crl(&ca, T0 - 30 * DAY, &[]))]);
        assert_eq!(check_card(&[leaf.clone()], &r, now(), &stale).unwrap().revocation, "unknown");
        let forged = Served::with(vec![(CRL_URL, crl(&Ca::new(), T0, &[]))]);
        assert_eq!(check_card(&[leaf], &r, now(), &forged).unwrap().revocation, "unknown");
    }

    #[test]
    fn ocsp_answers_first_and_required_refuses_an_unknown_status() {
        let ca = Ca::new();
        let leaf = card(&ca, &Card::default());
        let required = rule(&setting(&ca, "email", "required", None));
        let best = rule(&setting(&ca, "email", "best_effort", None));
        // Good by OCSP: the CRL is not asked.
        let good = Served::with(vec![(OCSP_URL, ocsp(&ca, &leaf, 0, T0)), (CRL_URL, crl(&ca, T0, &[0x21]))]);
        assert_eq!(check_card(&[leaf.clone()], &required, now(), &good).unwrap().revocation, "good");
        assert_eq!(good.asked.borrow().len(), 1);
        let revoked = Served::with(vec![(OCSP_URL, ocsp(&ca, &leaf, 1, T0))]);
        assert_eq!(check_card(&[leaf.clone()], &required, now(), &revoked), Err(Refusal::Revoked));
        // OCSP says unknown and no CRL answers: required refuses, best effort lets the card in.
        let unknown = Served::with(vec![(OCSP_URL, ocsp(&ca, &leaf, 2, T0))]);
        assert_eq!(check_card(&[leaf.clone()], &required, now(), &unknown), Err(Refusal::Unknown));
        assert_eq!(check_card(&[leaf.clone()], &best, now(), &unknown).unwrap().revocation, "unknown");
        let nothing = Served::default();
        assert_eq!(check_card(&[leaf.clone()], &required, now(), &nothing), Err(Refusal::Unknown));
        // An answer signed by another key is no answer.
        let forged = Served::with(vec![(OCSP_URL, ocsp(&Ca::new(), &leaf, 0, T0))]);
        assert_eq!(check_card(&[leaf], &required, now(), &forged), Err(Refusal::Unknown));
    }

    #[test]
    fn a_card_without_an_email_is_refused_under_the_email_map() {
        let ca = Ca::new();
        let served = Served::with(vec![(CRL_URL, crl(&ca, T0, &[]))]);
        let r = rule(&setting(&ca, "email", "required", None));
        let no_email = card(&ca, &Card { email: None, ..Card::default() });
        assert_eq!(check_card(&[no_email], &r, now(), &served), Err(Refusal::NoIdentity));
    }

    #[test]
    fn the_request_card_is_seen_only_inside_its_scope() {
        {
            let _s = CardScope::enter(&[vec![1, 2, 3]]);
            assert_eq!(REQUEST_CARD.with(|c| c.borrow().len()), 1);
        }
        assert!(REQUEST_CARD.with(|c| c.borrow().is_empty()));
    }
}
