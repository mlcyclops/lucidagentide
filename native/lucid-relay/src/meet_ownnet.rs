// Own-network continuity (SC-1c, docs/capacity/contract-sc1c-wire.md revision 2), the relay's pure part: a port of
// `src/meet_ownnet.py` limited to what the relay judges (0.2 signed objects and length units, 6 time checkpoints,
// 7.4 items, 7.5 receipts, 8.2 collisions, 8.5 commit order, 8.6 interval verdicts, 8.9 session logs, 9.3
// privileged records, 9.5 call participation, 10.6 votes and terms, 10.8 merge, 10.10 bridged events). Envelope v2
// sealing and opening live in `ce_device.rs` (`seal2`, `open_envelope`, `envelope_parts`).
//
// No clock, no storage and no network: every input is an argument. Every refusal is a `CeError` whose `code` names
// what failed.

// The relay routes call part of this module; the SC-1c vectors pin all of it.
#![cfg_attr(not(test), allow(dead_code))]

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::ce_device::{canonical_json, check_principal, check_serial, cid_kind, dm_cid, encoding_error, envelope_parts, fail, int_of, int_or0, lp, u64b, verify_chain, verify_sig, CeCert, CeResult, CertSource, DeviceKey, Pd, RevList, Revocation, Verifier, MAX_INT};
use crate::ce_device_log::in_intervals;
use crate::codec::{hex, sha256};
use crate::meet_json::{b64_strict, printable};

// -- 0.3 labels and 0.4 constants -----------------------------------------------------------------------------

pub const CHECKPOINT: &str = "lucid-meet-time-checkpoint-v1";
pub const RECEIPT: &str = "lucid-meet-ownnet-receipt-v1";
pub const NETLOG: &str = "lucid-meet-ownnet-log-v1";
pub const VOTE: &str = "lucid-meet-anchor-vote-v1";
pub const TERM: &str = "lucid-meet-anchor-term-v1";
pub const SIDE: &str = "lucid-meet-side-room-v1";

pub const CP_EVERY_MS: i64 = 60000;
pub const STAGE_MIN_MS: i64 = 30000;
pub const STAGE_MAX_MS: i64 = 86400000;
pub const SKEW_MS: i64 = 600000;

// -- small checks ---------------------------------------------------------------------------------------------

fn enc<T>(message: impl Into<String>) -> CeResult<T> {
    fail("encoding", message)
}

fn int(v: &Value, what: &str, low: i64) -> CeResult<i64> {
    match int_of(v) {
        Some(n) if (low..=MAX_INT).contains(&n) => Ok(n),
        _ => enc(format!("{what} must be {low} to {MAX_INT}")),
    }
}

/// `n` lower-case hex digits.
fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn hex_field<'a>(v: &'a Value, what: &str, n: usize) -> CeResult<&'a str> {
    match v.as_str() {
        Some(s) if is_hex(s, n) => Ok(s),
        _ => enc(format!("{what} is not lower-case hex of the right length")),
    }
}

/// A string of `low` to `high` Unicode scalar values without control characters.
fn text_field<'a>(v: &'a Value, what: &str, low: usize, high: usize) -> CeResult<&'a str> {
    match v.as_str() {
        Some(s) if (low..=high).contains(&s.chars().count()) && printable(s) => Ok(s),
        _ => enc(format!("{what} must be {low} to {high} characters")),
    }
}

fn exact<'a>(obj: &'a Value, required: &[&str], optional: &[&str], what: &str) -> CeResult<&'a Map<String, Value>> {
    let Some(o) = obj.as_object() else { return enc(format!("{what} is not an object")) };
    if !required.iter().all(|k| o.contains_key(*k)) || !o.keys().all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str())) {
        return enc(format!("{what} has missing or unknown keys"));
    }
    Ok(o)
}

fn principal(v: &Value) -> CeResult<String> {
    match v.as_str() {
        Some(p) if check_principal(p).is_ok() => Ok(p.to_string()),
        _ => enc("not a principal"),
    }
}

fn device(v: &Value) -> CeResult<String> {
    hex_field(v, "device", 16).map(str::to_string)
}

fn sorted_distinct<K: Ord>(keys: &[K], what: &str) -> CeResult<()> {
    if !keys.windows(2).all(|w| w[0] < w[1]) {
        return enc(format!("{what} must be sorted and distinct"));
    }
    Ok(())
}

/// Python truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// `(principal, device)` of a verified `{principal, device, ...}` object.
fn who(v: &Value) -> Pd {
    (text(&v["principal"]), text(&v["device"]))
}

/// `(principal, device)` of a verified `[principal, device]` pair.
fn pair_of(v: &Value) -> Pd {
    (text(&v[0]), text(&v[1]))
}

// -- 0.2 signed JSON objects ----------------------------------------------------------------------------------

/// `lp(label, canonical_json(obj without "sig"))`.
pub fn signed_bytes(label: &str, obj: &Value) -> CeResult<Vec<u8>> {
    let Some(o) = obj.as_object() else { return enc("a signed object is a JSON object") };
    let mut rest = o.clone();
    rest.remove("sig");
    Ok(lp(&[label.as_bytes(), &canonical_json(&Value::Object(rest))?]))
}

pub fn object_hash(label: &str, obj: &Value) -> CeResult<String> {
    Ok(hex(&sha256(&signed_bytes(label, obj)?)))
}

/// `obj` with `sig` (SHA-256 for a P-256 key, SHA-384 for P-384).
pub fn sign_object(key: &DeviceKey, label: &str, obj: &Value) -> CeResult<Value> {
    let Some(o) = obj.as_object() else { return enc("a signed object is a JSON object") };
    let mut out = o.clone();
    out.remove("sig");
    let mut out = Value::Object(out);
    let sig = key.sign(&signed_bytes(label, &out)?)?;
    out["sig"] = Value::String(sig);
    Ok(out)
}

/// `(principal, device, serial)` of a `{principal, device, serial}` party (serial "" when not asked).
fn party(v: &Value, what: &str, with_serial: bool) -> CeResult<(String, String, String)> {
    let keys: &[&str] = if with_serial { &["principal", "device", "serial"] } else { &["principal", "device"] };
    let o = exact(v, keys, &[], what)?;
    let mut sr = String::new();
    if with_serial {
        match o["serial"].as_str() {
            Some(s) if check_serial(s).is_ok() => sr = s.to_string(),
            _ => return enc(format!("{what}.serial is not a serial")),
        }
    }
    Ok((principal(&o["principal"])?, device(&o["device"])?, sr))
}

/// The signer `by` at `at_ms` by the CE-1 `Verifier` (codes `certificate`, `revoked`, `revocation_unknown`,
/// `signature`).
fn judge(verifier: &Verifier, certs_for: CertSource, by: &(String, String, String), at_ms: i64, label: &str, obj: &Value) -> CeResult<()> {
    let (p, d, sr) = (by.0.as_str(), by.1.as_str(), by.2.as_str());
    let serial = (!sr.is_empty()).then_some(sr);
    verifier.judge(&certs_for(p, d), p, d, serial, at_ms, &signed_bytes(label, obj)?, obj.get("sig").unwrap_or(&Value::Null))?;
    Ok(())
}

// -- 0.2 length units -----------------------------------------------------------------------------------------

/// Unicode scalar values of `s`, or its UTF-8 bytes when `bytes`.
pub fn text_length(s: &str, bytes: bool) -> usize {
    if bytes {
        s.len()
    } else {
        s.chars().count()
    }
}

/// The JSON string text `json_text` decodes and is at most `limit` long in `unit` (`characters` or `bytes`). A
/// text that does not decode to a string (a lone surrogate escape among them) is false.
pub fn within_json(json_text: &str, limit: usize, unit: &str) -> bool {
    match serde_json::from_str::<Value>(json_text) {
        Ok(Value::String(s)) => text_length(&s, unit == "bytes") <= limit,
        _ => false,
    }
}

// -- 6 relay time checkpoint ----------------------------------------------------------------------------------

pub const CHECKPOINT_TYP: &str = "lucid-meet-time-checkpoint";
const CHECKPOINT_KEYS: [&str; 10] = ["v", "typ", "cluster", "relay", "server", "seq", "t", "cert", "chain", "sig"];

pub fn cp_hash(cp: &Value) -> CeResult<String> {
    object_hash(CHECKPOINT, cp)
}

fn der_cert(v: &Value) -> CeResult<CeCert> {
    let der = v.as_str().and_then(b64_strict).ok_or_else(|| encoding_error("unreadable certificate"))?;
    CeCert::from_der(&der).map_err(|_| encoding_error("unreadable certificate"))
}

/// The validated path of `cert` to `ca` at `at_ms` as `(item, issuer)` links (the leaf by its issuer, an
/// intermediate by the root), None when no candidate of `chain` makes a valid path.
fn path_links<'a>(cert: &'a CeCert, chain: &'a [CeCert], ca: &'a CeCert, at_ms: i64) -> Option<Vec<(&'a CeCert, &'a CeCert)>> {
    if cert.signed_by(ca) {
        return verify_chain(cert, &[], ca, at_ms).then(|| vec![(cert, ca)]);
    }
    chain.iter().find(|inter| cert.signed_by(inter) && verify_chain(cert, std::slice::from_ref(*inter), ca, at_ms)).map(|inter| vec![(cert, inter), (inter, ca)])
}

/// 6.3: `cp_hash` of a checkpoint this verifier accepts. Codes: `encoding`, `server` (no held directory names the
/// server), `certificate` (path, validity at `t`, serverAuth, DNS SAN), `revoked`, `revocation_unknown`,
/// `signature`, `time` (`t` after `now + SKEW_MS`).
pub fn verify_checkpoint(cp: &Value, ca_pem: &str, servers_held: &[String], now_ms: i64, revocation: Option<&Revocation>, require_crl: bool) -> CeResult<String> {
    let o = exact(cp, &CHECKPOINT_KEYS, &[], "checkpoint")?;
    if int_of(&o["v"]) != Some(1) || o["typ"] != json!(CHECKPOINT_TYP) {
        return enc("not a time checkpoint v1");
    }
    for k in ["cluster", "relay"] {
        if !o[k].as_str().is_some_and(|s| s.chars().count() <= 64) {
            return enc(format!("{k} is a string"));
        }
    }
    let server = text_field(&o["server"], "server", 1, 253)?;
    int(&o["seq"], "seq", 1)?;
    let t = int(&o["t"], "t", 0)?;
    let Some(chain) = o["chain"].as_array().filter(|c| c.len() <= 2) else { return enc("chain is 0 to 2 certificates") };
    let cert = der_cert(&o["cert"])?;
    let chain = chain.iter().map(der_cert).collect::<CeResult<Vec<CeCert>>>()?;
    if !servers_held.iter().any(|s| s == server) {
        return fail("server", "no held directory names this server");
    }
    let ca = CeCert::from_pem(ca_pem)?;
    let Some(links) = path_links(&cert, &chain, &ca, t) else { return fail("certificate", "not issued by the Meet CA or not valid at t") };
    if cert.server_auth != Some(true) {
        return fail("certificate", "the certificate is not for a server");
    }
    if !cert.dns_names().iter().any(|d| d == server) {
        return fail("certificate", "the certificate does not name the server");
    }
    let mut fresh_all = true;
    for (item, issuer) in &links {
        let lists: Vec<&RevList> = revocation
            .map(|r| r.crls.iter().filter(|(who, _)| who.x.subject == issuer.x.subject && who.x.spki == issuer.x.spki).map(|(_, list)| list).collect())
            .unwrap_or_default();
        if lists.iter().any(|list| list.revoked_from(item.serial_hex()).is_some_and(|from| from * 1000 <= t)) {
            return fail("revoked", "the relay certificate was revoked at t");
        }
        fresh_all = fresh_all && lists.iter().any(|list| list.fresh(now_ms));
    }
    if require_crl && !fresh_all {
        return fail("revocation_unknown", "no fresh revocation list");
    }
    if !verify_sig(&cert, &signed_bytes(CHECKPOINT, cp)?, &o["sig"]) {
        return fail("signature", "the checkpoint signature does not verify");
    }
    if t > now_ms + SKEW_MS {
        return fail("time", "the checkpoint is from the future");
    }
    cp_hash(cp)
}

// -- 7.5 receipts and 8.9 session logs ------------------------------------------------------------------------

pub const RECEIPT_TYP: &str = "lucid-meet-ownnet-receipt";
const RECEIPT_KEYS: [&str; 8] = ["v", "typ", "by", "net", "cp", "seen", "items", "sig"];

/// 7.5: `object_hash(RECEIPT, r)` of a receipt whose `by` signed it at `seen`.
pub fn verify_receipt(r: &Value, certs_for: CertSource, verifier: &Verifier) -> CeResult<String> {
    let o = exact(r, &RECEIPT_KEYS, &[], "receipt")?;
    if int_of(&o["v"]) != Some(1) || o["typ"] != json!(RECEIPT_TYP) {
        return enc("not a receipt v1");
    }
    let by = party(&o["by"], "by", true)?;
    hex_field(&o["net"], "net", 32)?;
    hex_field(&o["cp"], "cp", 64)?;
    let seen = int(&o["seen"], "seen", 0)?;
    let Some(items) = o["items"].as_array().filter(|i| (1..=500).contains(&i.len())) else { return enc("items is 1 to 500 hashes") };
    let mut hashes = Vec::with_capacity(items.len());
    for h in items {
        hashes.push(hex_field(h, "an item hash", 64)?);
    }
    sorted_distinct(&hashes, "items")?;
    judge(verifier, certs_for, &by, seen, RECEIPT, r)?;
    object_hash(RECEIPT, r)
}

pub const NETLOG_TYP: &str = "lucid-meet-ownnet-log";
const NETLOG_KEYS: [&str; 13] = ["v", "typ", "by", "net", "entered", "left", "site", "peers", "calls", "failed_joins", "cuts", "cp", "sig"];
pub const LOG_ROLES: [&str; 5] = ["member", "anchor", "standby", "bridge", "acting_host"];
pub const LOG_WHY: [&str; 4] = ["no_path", "scope", "revocation", "full"];

fn list<'a>(o: &'a Map<String, Value>, name: &str, high: usize) -> CeResult<&'a [Value]> {
    match o[name].as_array() {
        Some(a) if a.len() <= high => Ok(a.as_slice()),
        _ => enc(format!("{name} is 0 to {high} entries")),
    }
}

/// 8.9: `object_hash(NETLOG, log)` of a session log signed by `by`, judged at `left` (`entered` while `left` is 0).
pub fn verify_session_log(log: &Value, certs_for: CertSource, verifier: &Verifier) -> CeResult<String> {
    let o = exact(log, &NETLOG_KEYS, &[], "log")?;
    if int_of(&o["v"]) != Some(1) || o["typ"] != json!(NETLOG_TYP) {
        return enc("not a session log v1");
    }
    let by = party(&o["by"], "by", true)?;
    hex_field(&o["net"], "net", 32)?;
    let entered = int(&o["entered"], "entered", 0)?;
    let left = int(&o["left"], "left", 0)?;
    if left != 0 && left < entered {
        return enc("left before entered");
    }
    if truthy(&o["site"]) {
        text_field(&o["site"], "site", 0, 40)?;
    }
    hex_field(&o["cp"], "cp", 64)?;
    for p in list(o, "peers", 2000)? {
        let p = exact(p, &["principal", "device", "first", "last"], &[], "peer")?;
        principal(&p["principal"])?;
        device(&p["device"])?;
        int(&p["first"], "first", 0)?;
        int(&p["last"], "last", 0)?;
    }
    for c in list(o, "calls", 64)? {
        let c = exact(c, &["call", "room", "joined", "left", "role", "terms"], &[], "call")?;
        hex_field(&c["call"], "call", 32)?;
        text_field(&c["room"], "room", 1, 64)?;
        int(&c["joined"], "joined", 0)?;
        int(&c["left"], "left", 0)?;
        if !c["role"].as_str().is_some_and(|r| LOG_ROLES.contains(&r)) {
            return enc("role is member, anchor, standby, bridge or acting_host");
        }
        let Some(terms) = c["terms"].as_array().filter(|t| t.len() <= 64) else { return enc("terms is 0 to 64") };
        for n in terms {
            int(n, "term", 1)?;
        }
    }
    for f in list(o, "failed_joins", 64)? {
        let f = exact(f, &["call", "at", "why"], &[], "failed join")?;
        hex_field(&f["call"], "call", 32)?;
        int(&f["at"], "at", 0)?;
        if !f["why"].as_str().is_some_and(|w| LOG_WHY.contains(&w)) {
            return enc("why is no_path, scope, revocation or full");
        }
    }
    for c in list(o, "cuts", 256)? {
        let c = exact(c, &["call", "at", "path"], &[], "cut")?;
        hex_field(&c["call"], "call", 32)?;
        int(&c["at"], "at", 0)?;
        if !c["path"].as_str().is_some_and(|p| p == "none" || p == "lan") {
            return enc("path is none or lan");
        }
    }
    judge(verifier, certs_for, &by, if left != 0 { left } else { entered }, NETLOG, log)?;
    object_hash(NETLOG, log)
}

// -- 7.4 items ------------------------------------------------------------------------------------------------

const ITEM_KEYS: [&str; 6] = ["v", "cid", "id", "from", "enc", "files"];

/// A certificate the judge holds (PEM).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldCert {
    pub device: String,
    pub serial: String,
    pub cert: String,
}

/// A TLS client or an item's sender.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Party {
    pub principal: String,
    pub device: String,
    pub serial: String,
}

/// What `check_item` makes of an item it does not refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemCheck {
    pub status: &'static str,
    pub verdict: &'static str,
}

/// 7.4 and 8.2 for one item on `deliver` (an own-network server; `caller` the TLS client) or `upload` (the relay;
/// the uploader is never the sender). `certs`: the certificates the judge holds.
///
/// Refusals: `encoding` (shape, `mid`, `to`), `forbidden` (deliver by another device than `from`), `from` (`from`
/// does not match the signer), `signature` on deliver. Otherwise deliver `delivered` (or `kept` when the
/// certificate is not held: the relay judges it); upload `staged` (verdict ""), `staged` unreserved while the
/// certificate is not held (verdict `pending`) or `held` with verdict `signature`.
pub fn check_item(path: &str, caller: Option<&Party>, item: &Value, wrapset: Option<&Value>, certs: &[HeldCert]) -> CeResult<ItemCheck> {
    let o = exact(item, &ITEM_KEYS, &["to"], "item")?;
    if int_of(&o["v"]) != Some(1) {
        return enc("item v must be 1");
    }
    let (fp, fd, fsr) = party(&o["from"], "from", true)?;
    let env = &o["enc"];
    let cid = o["cid"].as_str().unwrap_or("");
    let mid = o["id"].as_str().unwrap_or("");
    let parts = envelope_parts(env, cid, mid, &fp)?;
    if parts.on.is_none() {
        return enc("an item carries an envelope v2");
    }
    if cid_kind(cid)? == "dm" {
        let Some(to) = o.get("to") else { return enc("to does not fit cid") };
        if dm_cid(&fp, &principal(to)?)? != cid {
            return enc("to does not fit cid");
        }
    } else if o.contains_key("to") {
        return enc("to only on dm: items");
    }
    if !o["files"].as_array().is_some_and(|f| f.len() <= 10) {
        return enc("files is 0 to 10");
    }
    if path == "deliver" && !caller.is_some_and(|c| c.principal == fp && c.device == fd && c.serial == fsr) {
        return fail("forbidden", "only the sender delivers on the own network");
    }
    let m = &parts.msg;
    let held = match certs.iter().find(|c| c.device == m.from_d && c.serial == m.serial) {
        Some(h) => Some(CeCert::from_pem(&h.cert)?),
        None => None,
    };
    if let Some(cert) = &held {
        if !verify_sig(cert, &parts.sig_bytes(), &env["g"]) {
            if path == "deliver" {
                return fail("signature", "the envelope signature does not verify");
            }
            return Ok(ItemCheck { status: "held", verdict: "signature" });
        }
    }
    if fd != m.from_d || fsr != m.serial {
        return fail("from", "items.from: does not match the envelope's signer");
    }
    if held.as_ref().is_some_and(|cert| cert.principal() != fp || cert.device_id() != fd) {
        return fail("from", "items.from: does not match the envelope's signer");
    }
    if wrapset.is_some_and(|ws| ws.get("from") != Some(&o["from"])) {
        return fail("from", "items.from: does not match the wrap set's sender");
    }
    if path == "deliver" {
        return Ok(ItemCheck { status: if held.is_some() { "delivered" } else { "kept" }, verdict: "" });
    }
    Ok(ItemCheck { status: "staged", verdict: if held.is_some() { "" } else { "pending" } })
}

// -- 8.2 collisions -------------------------------------------------------------------------------------------

#[derive(Default)]
struct Collide {
    statuses: Map<String, Value>,
    verdicts: Map<String, Value>,
    by_key: HashMap<String, String>,
    by_mid: HashMap<String, String>,
}

impl Collide {
    fn set(&mut self, h: &str, status: &str, verdict: &str) {
        self.statuses.insert(h.to_string(), json!(status));
        self.verdicts.insert(h.to_string(), json!(verdict));
    }

    fn judge(&mut self, a: &Value) {
        let env = &a["envelope"];
        let h = text(&env["h"]);
        let key = env["key"].to_string();
        let mid = text(&env["mid"]);
        if !truthy(&a["sig_ok"]) {
            self.set(&h, "held", "signature");
            return;
        }
        let other = self.by_key.get(&key).or_else(|| self.by_mid.get(&mid)).cloned();
        if let Some(other) = other.filter(|o| *o != h) {
            self.set(&h, "held", "collision");
            if self.statuses.get(&other) != Some(&json!("committed")) {
                self.statuses.insert(other.clone(), json!("held"));
            }
            self.verdicts.insert(other, json!("collision"));
            return;
        }
        self.by_key.insert(key, h.clone());
        self.by_mid.insert(mid, h.clone());
        if truthy(&a["committed"]) {
            self.set(&h, "committed", "accepted");
        } else {
            self.set(&h, "staged", "");
        }
    }
}

/// 8.2 over arrivals in order. An item arrival is `{envelope {h, key [p, d, oc], mid}, sig_ok, cert_held?,
/// committed?}`; `{cert: device}` brings a certificate (pending items of that device are judged in order); `{wrap
/// {to, blob}, sig_ok}` is a wrap. `{statuses {h or "wrap:<blob>": status}, verdicts {h: verdict}, reserved [h]}`.
pub fn collisions(arrivals: &[Value]) -> Value {
    let mut c = Collide::default();
    let mut pending: Vec<&Value> = Vec::new();
    let mut slots: HashMap<String, String> = HashMap::new();
    for a in arrivals {
        if let Some(cert) = a.get("cert") {
            let (now, still): (Vec<&Value>, Vec<&Value>) = pending.into_iter().partition(|p| p["envelope"]["key"][1] == *cert);
            for p in now {
                c.judge(p);
            }
            pending = still;
            continue;
        }
        if let Some(w) = a.get("wrap") {
            let (to, blob) = (text(&w["to"]), text(&w["blob"]));
            let k = format!("wrap:{blob}");
            let status = if !truthy(&a["sig_ok"]) {
                "refused"
            } else if let Some(held) = slots.get(&to) {
                if *held == blob {
                    "duplicate"
                } else {
                    "refused"
                }
            } else {
                slots.insert(to, blob);
                "kept"
            };
            c.statuses.insert(k, json!(status));
            continue;
        }
        let h = text(&a["envelope"]["h"]);
        if c.statuses.contains_key(&h) {
            // a duplicate: the stored status and verdict repeat
            continue;
        }
        if !a.get("cert_held").is_none_or(truthy) {
            c.set(&h, "staged", "pending");
            pending.push(a);
            continue;
        }
        c.judge(a);
    }
    let reserved: BTreeSet<&String> = c.by_key.values().chain(c.by_mid.values()).collect();
    json!({"statuses": c.statuses, "verdicts": c.verdicts, "reserved": reserved})
}

// -- 8.6 interval verdicts ------------------------------------------------------------------------------------

/// A receipt of the item as the relay judged it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptFact {
    pub by_principal: String,
    pub seen: i64,
    /// The time of the receipt's checkpoint when the relay stores it.
    pub cp_t: Option<i64>,
    pub kept_at: i64,
    pub sig_ok: bool,
    /// 0: never revoked.
    pub revoked_at: i64,
}

/// The item's sender.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SenderFact {
    pub principal: String,
    pub cert_not_before: i64,
    pub cert_not_after: i64,
    pub kind: String,
    /// 0: never revoked.
    pub revoked_at: i64,
}

/// The facts of one item (the `interval` vector case fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntervalFacts {
    pub s: i64,
    /// None: no verified checkpoint.
    pub checkpoint_t: Option<i64>,
    pub received_at: i64,
    pub receipts: Vec<ReceiptFact>,
    pub sender: SenderFact,
    pub member_intervals: HashMap<String, Vec<(i64, i64)>>,
    pub sig_ok: bool,
    pub require_crl: bool,
    pub crl_fresh: bool,
    pub wraps_ok: bool,
    pub archive_ok: bool,
    pub anchor_ok: bool,
    pub orphan: bool,
    pub collision: bool,
    /// 0: kept forever.
    pub retention_ms: i64,
    pub now_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub lo: i64,
    pub hi: i64,
    pub verdict: &'static str,
}

fn member_whole(intervals: &[(i64, i64)], lo: i64, hi: i64) -> bool {
    intervals.iter().any(|&(a, b)| a <= lo && (b == 0 || hi < b))
}

/// 8.6. A receipt is honest when `sig_ok`, its signer is not revoked at or before `seen`, `by_principal` is not the
/// sender and is a member at `seen`, `seen >= lo`, `cp_t` is present and `seen >= cp_t`, and `seen <= kept_at`.
/// `hi = min(received_at, earliest honest seen + SKEW_MS)`.
pub fn interval_verdict(c: &IntervalFacts) -> Interval {
    let snd = &c.sender;
    let none: Vec<(i64, i64)> = Vec::new();
    let members = |p: &str| c.member_intervals.get(p).unwrap_or(&none);
    let received = c.received_at;
    let lo = match c.checkpoint_t {
        Some(lo) if lo <= received => lo,
        other => return Interval { lo: other.unwrap_or(0), hi: received, verdict: "unbounded" },
    };
    let honest = c
        .receipts
        .iter()
        .filter(|r| {
            r.sig_ok
                && !(r.revoked_at != 0 && r.revoked_at <= r.seen)
                && r.by_principal != snd.principal
                && in_intervals(members(&r.by_principal), r.seen)
                && r.seen >= lo
                && r.cp_t.is_some_and(|t| r.seen >= t)
                && r.seen <= r.kept_at
        })
        .map(|r| r.seen)
        .min();
    let hi = honest.map_or(received, |seen| received.min(seen + SKEW_MS));
    let s = c.s;
    let checks = [
        ("signature", c.sig_ok),
        ("time", lo - SKEW_MS <= s && s <= hi + SKEW_MS),
        ("certificate", snd.cert_not_before <= lo && hi < snd.cert_not_after && snd.kind == "person"),
        ("revocation_unknown", !c.require_crl || c.crl_fresh),
        ("revoked", !(snd.revoked_at != 0 && snd.revoked_at <= hi)),
        ("member", member_whole(members(&snd.principal), lo, hi)),
        ("wraps", c.wraps_ok),
        ("archive", c.archive_ok),
        ("anchor", c.anchor_ok),
        ("orphan", !c.orphan),
        ("collision", !c.collision),
    ];
    if let Some(&(verdict, _)) = checks.iter().find(|(_, ok)| !ok) {
        return Interval { lo, hi, verdict };
    }
    let expired = c.retention_ms != 0 && hi + c.retention_ms < c.now_ms;
    Interval { lo, hi, verdict: if expired { "expired" } else { "accepted" } }
}

// -- 8.5 commit order -----------------------------------------------------------------------------------------

pub const EVENT_KINDS: [&str; 6] = ["edit", "delete", "react", "vote", "close", "pin"];

/// A staged item of one conversation. `receipts`: its honest receipt count; `wrapset`: a wrap set is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub id: String,
    pub device: String,
    pub e: i64,
    pub c: i64,
    pub pe: i64,
    pub pc: i64,
    pub k: String,
    pub r: String,
    pub q: String,
    pub t: String,
    pub staged_at: i64,
    pub lo: i64,
    pub s: i64,
    pub receipts: usize,
    pub files_ok: bool,
    pub wrapset: bool,
}

/// One commit pass: the ids committed in order, those held (`wraps` or `orphan`) and those still staged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitPass {
    pub committed: Vec<String>,
    pub held: Vec<(String, &'static str)>,
    pub staged: Vec<String>,
}

/// One 8.5 commit pass over one conversation. `existing`: committed rows `(device, e, c)`; `existing_ids`: their
/// mids. Commits repeatedly the eligible item with the lowest `(lo, s, device, id)` among each sender's lowest
/// eligible `(e, c)`; then the remaining items past `STAGE_MAX_MS` without a wrap set are held `wraps`, events
/// without their target `orphan`.
pub fn commit_pass(existing: &HashSet<(String, i64, i64)>, existing_ids: &HashSet<String>, staged: &[Staged], now_ms: i64) -> CommitPass {
    let mut rows = existing.clone();
    let mut ids = existing_ids.clone();
    let mut left: Vec<&Staged> = staged.iter().collect();
    let mut out = CommitPass::default();
    let aged = |i: &Staged| now_ms - i.staged_at >= STAGE_MAX_MS;
    let ready = |i: &Staged, rows: &HashSet<(String, i64, i64)>, ids: &HashSet<String>| {
        let pred = if i.c > 1 {
            Some((i.e, i.c - 1))
        } else if i.pe > 0 {
            Some((i.pe, i.pc))
        } else {
            None
        };
        if pred.is_some_and(|(e, c)| !rows.contains(&(i.device.clone(), e, c))) && !aged(i) {
            return false;
        }
        if EVENT_KINDS.contains(&i.k.as_str()) && !ids.contains(&i.r) {
            return false;
        }
        if [&i.q, &i.t].iter().any(|r| !r.is_empty() && !ids.contains(*r)) && !aged(i) {
            return false;
        }
        if i.receipts < 1 && now_ms - i.staged_at < STAGE_MIN_MS {
            return false;
        }
        i.wrapset && (i.files_ok || aged(i))
    };
    loop {
        let mut heads: Vec<usize> = Vec::new();
        for (n, &i) in left.iter().enumerate() {
            if !ready(i, &rows, &ids) {
                continue;
            }
            match heads.iter_mut().find(|h| left[**h].device == i.device) {
                Some(h) => {
                    if (i.e, i.c) < (left[*h].e, left[*h].c) {
                        *h = n;
                    }
                }
                None => heads.push(n),
            }
        }
        let Some(pick) = heads.into_iter().min_by(|a, b| {
            let (a, b) = (left[*a], left[*b]);
            (a.lo, a.s, a.device.as_bytes(), a.id.as_bytes()).cmp(&(b.lo, b.s, b.device.as_bytes(), b.id.as_bytes()))
        }) else {
            break;
        };
        let pick = left.remove(pick);
        out.committed.push(pick.id.clone());
        rows.insert((pick.device.clone(), pick.e, pick.c));
        ids.insert(pick.id.clone());
    }
    for i in left {
        if aged(i) && !i.wrapset {
            out.held.push((i.id.clone(), "wraps"));
        } else if aged(i) && EVENT_KINDS.contains(&i.k.as_str()) && !ids.contains(&i.r) {
            out.held.push((i.id.clone(), "orphan"));
        } else {
            out.staged.push(i.id.clone());
        }
    }
    out
}

// -- 10.6 votes and terms -------------------------------------------------------------------------------------

pub const VOTE_TYP: &str = "lucid-meet-anchor-vote";
pub const TERM_TYP: &str = "lucid-meet-anchor-term";
const VOTE_KEYS: [&str; 11] = ["v", "typ", "call", "room", "term", "for", "group", "prev", "ts", "by", "sig"];
const TERM_KEYS: [&str; 13] = ["v", "typ", "call", "room", "term", "basis", "anchor", "members", "prev", "votes", "ts", "by", "sig"];
pub const BASES: [&str; 4] = ["genesis", "handoff", "votes", "membership"];

/// `s-` and 16 hex.
fn side_ok(s: &str) -> bool {
    s.strip_prefix("s-").is_some_and(|h| is_hex(h, 16))
}

pub fn term_hash(term: &Value) -> CeResult<String> {
    object_hash(TERM, term)
}

pub fn side_room_id(call: &str, anchor_p: &str, anchor_d: &str, ts: i64) -> String {
    let mut h = hex(&sha256(&lp(&[SIDE.as_bytes(), call.as_bytes(), anchor_p.as_bytes(), anchor_d.as_bytes(), &u64b(ts)])));
    h.truncate(16);
    format!("s-{h}")
}

/// `low` to `high` `[principal, device]` pairs, sorted and distinct by `principal + "\n" + device` bytes.
fn pairs(v: &Value, low: usize, high: usize, what: &str) -> CeResult<Vec<Pd>> {
    let Some(items) = v.as_array().filter(|a| (low..=high).contains(&a.len())) else { return enc(format!("{what} is {low} to {high} pairs")) };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item.as_array().map(Vec::as_slice) {
            Some([p, d]) => out.push((principal(p)?, device(d)?)),
            _ => return enc(format!("{what} holds [principal, device] pairs")),
        }
    }
    let keys: Vec<String> = out.iter().map(|(p, d)| format!("{p}\n{d}")).collect();
    sorted_distinct(&keys, what)?;
    Ok(out)
}

fn endpoint(v: &Value, what: &str) -> CeResult<Pd> {
    let o = exact(v, &["principal", "device", "addr", "port"], &[], what)?;
    if !o["addr"].is_string() || !int_of(&o["port"]).is_some_and(|p| (0..=65535).contains(&p)) {
        return enc(format!("{what} addr and port"));
    }
    Ok((principal(&o["principal"])?, device(&o["device"])?))
}

pub fn verify_vote(vote: &Value, certs_for: CertSource, verifier: &Verifier) -> CeResult<()> {
    let o = exact(vote, &VOTE_KEYS, &[], "vote")?;
    if int_of(&o["v"]) != Some(1) || o["typ"] != json!(VOTE_TYP) {
        return enc("not a vote v1");
    }
    hex_field(&o["call"], "call", 32)?;
    if o["room"] != json!("") && !o["room"].as_str().is_some_and(side_ok) {
        return enc("room is a side room id or empty");
    }
    let n = int(&o["term"], "term", 1)?;
    party(&o["for"], "for", false)?;
    let by = party(&o["by"], "by", true)?;
    let group = pairs(&o["group"], 1, 128, "group")?;
    if !group.iter().any(|(p, d)| *p == by.0 && *d == by.1) {
        return enc("the voter is in its group");
    }
    let no_prev = o["prev"] == json!("");
    if !no_prev {
        hex_field(&o["prev"], "prev", 64)?;
    }
    if no_prev != (n == 1) {
        return enc("term 1 exactly when prev is empty");
    }
    let ts = int(&o["ts"], "ts", 0)?;
    judge(verifier, certs_for, &by, ts, VOTE, vote)
}

/// 10.6 validity rules 1 to 5; `known`: verified terms by `th` (for `prev`). The acceptance rule 6 is `keep_term`.
/// Codes: `encoding`, the signer's codes, and the basis that failed (`genesis`, `handoff`, `votes`, `membership`).
pub fn verify_term(term: &Value, known: &HashMap<String, Value>, seen_on_relay: bool, certs_for: CertSource, verifier: &Verifier) -> CeResult<String> {
    let o = exact(term, &TERM_KEYS, &["standby"], "term")?;
    if int_of(&o["v"]) != Some(1) || o["typ"] != json!(TERM_TYP) {
        return enc("not a term v1");
    }
    let call = hex_field(&o["call"], "call", 32)?;
    let Some(room) = o["room"].as_str().filter(|r| side_ok(r)) else { return enc("room is a side room id") };
    let n = int(&o["term"], "term", 1)?;
    let Some(basis) = o["basis"].as_str().filter(|b| BASES.contains(b)) else { return enc("basis is genesis, handoff, votes or membership") };
    let anchor = endpoint(&o["anchor"], "anchor")?;
    if let Some(standby) = o.get("standby") {
        endpoint(standby, "standby")?;
    }
    let members = pairs(&o["members"], 1, 256, "members")?;
    let prev_th = match o["prev"].as_str() {
        Some("") => "",
        _ => hex_field(&o["prev"], "prev", 64)?,
    };
    let Some(votes) = o["votes"].as_array().filter(|v| v.len() <= 256) else { return enc("votes is a list") };
    let ts = int(&o["ts"], "ts", 0)?;
    let by = party(&o["by"], "by", true)?;
    judge(verifier, certs_for, &by, ts, TERM, term)?;
    let me: Pd = (by.0, by.1);
    let prev = (if prev_th.is_empty() { None } else { known.get(prev_th) }).filter(|p| p["call"].as_str() == Some(call) && p["room"].as_str() == Some(room));
    let next_of = |p: &Value| n == int_or0(p.get("term")) + 1;
    let ep = |p: &Value, k: &str| p.get(k).map(who);
    match basis {
        "genesis" => {
            if !(n == 1 && prev_th.is_empty() && me == anchor && members.len() == 1 && members[0] == me && votes.is_empty() && !seen_on_relay) {
                return fail("genesis", "not a valid genesis term");
            }
        }
        "handoff" => {
            let ok = prev.is_some_and(|p| next_of(p) && votes.is_empty() && (ep(p, "anchor").as_ref() == Some(&me) || ep(p, "standby").as_ref() == Some(&me)));
            if !ok {
                return fail("handoff", "not a valid hand-off");
            }
        }
        "membership" => {
            let ok = prev.is_some_and(|p| next_of(p) && votes.is_empty() && me == anchor && ep(p, "anchor").as_ref() == Some(&anchor));
            if !ok {
                return fail("membership", "not a valid membership term");
            }
        }
        _ => {
            let mut voters: Vec<Pd> = Vec::new();
            let mut electorate: HashSet<Pd> = HashSet::new();
            for v in votes {
                if verify_vote(v, certs_for, verifier).is_err() {
                    return fail("votes", "a vote does not verify");
                }
                let fits = v["call"].as_str() == Some(call)
                    && int_of(&v["term"]) == Some(n)
                    && who(&v["for"]) == anchor
                    && (v["room"].as_str() == Some(room) || v["room"] == json!(""));
                if !fits {
                    return fail("votes", "a vote names another call, room, term or anchor");
                }
                let voter = who(&v["by"]);
                if voters.iter().any(|(_, d)| *d == voter.1) || !members.contains(&voter) {
                    return fail("votes", "a duplicate or foreign voter");
                }
                voters.push(voter);
                electorate.extend(v["group"].as_array().into_iter().flatten().map(pair_of));
            }
            if voters.is_empty() {
                return fail("votes", "no votes");
            }
            if !prev_th.is_empty() {
                let Some(p) = prev.filter(|&p| next_of(p)) else { return fail("votes", "prev is not a verified term of this room") };
                let old: HashSet<Pd> = p["members"].as_array().into_iter().flatten().map(pair_of).collect();
                let voted = old.iter().filter(|m| voters.contains(m)).count();
                if 2 * voted <= old.len() {
                    return fail("votes", "not more than half of the electorate voted");
                }
            } else {
                let voted = electorate.iter().filter(|m| voters.contains(m)).count();
                if !electorate.contains(&anchor) || 2 * voted <= electorate.len() || n != 1 || room != side_room_id(call, &anchor.0, &anchor.1, ts) {
                    return fail("votes", "not a valid forming vote");
                }
            }
        }
    }
    term_hash(term)
}

/// 10.6 rule 6 for two verified terms of one `(call, room)`: `held` or `incoming`. A higher term counts only when
/// its chain through `prev` (in `known`, by `th`) reaches the held term; an equal term keeps the lower `th`.
pub fn keep_term(held: &Value, incoming: &Value, known: &HashMap<String, Value>) -> &'static str {
    let (Ok(h_th), Ok(i_th)) = (term_hash(held), term_hash(incoming)) else { return "held" };
    let held_n = int_or0(held.get("term"));
    let incoming_n = int_or0(incoming.get("term"));
    if incoming_n > held_n {
        let mut cur = Some(incoming);
        while let Some(t) = cur.filter(|t| int_or0(t.get("term")) > held_n) {
            cur = t["prev"].as_str().filter(|p| !p.is_empty()).and_then(|p| known.get(p));
        }
        let reaches = cur.is_some_and(|t| term_hash(t).is_ok_and(|th| th == h_th));
        return if reaches { "incoming" } else { "held" };
    }
    if incoming_n == held_n && i_th.as_bytes() < h_th.as_bytes() {
        return "incoming";
    }
    "held"
}

// -- 9.3 privileged records -----------------------------------------------------------------------------------

fn anchor_of(t: &Value) -> (&str, &str) {
    (t["anchor"]["principal"].as_str().unwrap_or_default(), t["anchor"]["device"].as_str().unwrap_or_default())
}

/// 9.3 on the relay: a `log` or `side` record from `from` (principal, device) written under the term hash `th`
/// and bounded by `lo`, `hi`, against the room's term chain `terms` (oldest first; each verified by 10.6 against
/// the ones before it). False is the verdict `anchor`.
#[allow(clippy::too_many_arguments)]
pub fn privileged_ok(from: (&str, &str), th: &str, terms: &[Value], lo: i64, hi: i64, certs_for: CertSource, verifier: &Verifier, seen_on_relay: bool) -> bool {
    let mut known: HashMap<String, Value> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for t in terms {
        if let Ok(h) = verify_term(t, &known, seen_on_relay, certs_for, verifier) {
            if !known.contains_key(&h) {
                order.push(h.clone());
            }
            known.insert(h, t.clone());
        }
    }
    let Some(term) = known.get(th) else { return false };
    if anchor_of(term) != from || int_or0(term.get("ts")) - SKEW_MS > hi {
        return false;
    }
    let mut cur = th.to_string();
    loop {
        let Some(h) = order.iter().find(|h| known[*h]["prev"].as_str() == Some(cur.as_str())) else { break };
        let next = &known[h];
        if anchor_of(next) != from {
            return lo <= int_or0(next.get("ts")) + SKEW_MS;
        }
        cur = h.clone();
    }
    true
}

// -- 9.5 call participation -----------------------------------------------------------------------------------

/// A verified term of the call: its signer and its members' principals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermFact {
    pub by_principal: String,
    pub members: Vec<String>,
}

/// 9.5 with decoded, already verified facts: `log_records` accepted `join` records `(anchor_principal,
/// principal)`, `receipts` honest `(by_principal, sender)` (an item of `sender` in this call). Session logs never
/// corroborate.
pub fn is_participant(principal: &str, relay_roster: &[String], terms: &[TermFact], log_records: &[(String, String)], receipts: &[(String, String)]) -> bool {
    let direct = |p: &str| {
        relay_roster.iter().any(|r| r == p)
            || terms.iter().any(|t| t.members.iter().any(|m| m == p) && t.by_principal != p)
            || log_records.iter().any(|(anchor, q)| q == p && anchor != p)
    };
    direct(principal) || receipts.iter().any(|(by, sender)| sender == principal && by != principal && direct(by.as_str()))
}

// -- 10.8 merge -----------------------------------------------------------------------------------------------

/// Rules 1 to 4: the main stage is kept; floor holders first in `hands`, then every hand by `ts` (hands already
/// there first on ties); the host principal gets `host` back and `acting_host` clears. `main`: `{stage, hands
/// [{principal, ts}], host, acting_host, host_principal}`; `merging`: `[{principal, peer, merge {hand, floor}}]`.
pub fn merge_into(main: &Value, merging: &[Value]) -> Value {
    let present: HashSet<&str> = main["hands"].as_array().into_iter().flatten().filter_map(|h| h["principal"].as_str()).collect();
    let fresh = |m: &&Value| !present.contains(m["principal"].as_str().unwrap_or_default());
    let hand = |m: &Value| json!({"principal": m["principal"], "ts": m["merge"]["hand"]});
    let mut hands: Vec<Value> = merging.iter().filter(|m| truthy(&m["merge"]["floor"])).filter(fresh).map(hand).collect();
    let mut rest: Vec<Value> = main["hands"].as_array().cloned().unwrap_or_default();
    rest.extend(merging.iter().filter(|m| !truthy(&m["merge"]["floor"]) && int_or0(m["merge"].get("hand")) > 0).filter(fresh).map(hand));
    rest.sort_by_key(|h| int_or0(h.get("ts")));
    hands.extend(rest);
    let (mut host, mut acting) = (main["host"].clone(), main["acting_host"].clone());
    for m in merging {
        if m["principal"] == main["host_principal"] {
            host = m["peer"].clone();
            acting = json!("");
        }
    }
    json!({"stage": main["stage"], "hands": hands, "host": host, "acting_host": acting})
}

fn winner_key(r: &Value) -> (u8, Reverse<usize>, &[u8]) {
    (if truthy(&r["has_host"]) { 0 } else { 1 }, Reverse(r["members"].as_array().map_or(0, Vec::len)), r["room"].as_str().unwrap_or_default().as_bytes())
}

/// Two own-network rooms of one call (`{room, members, has_host}`): the one with the host principal, else more
/// members, else the lower room id bytes.
pub fn merge_winner(rooms: &[Value]) -> String {
    rooms.iter().min_by(|a, b| winner_key(a).cmp(&winner_key(b))).map(|r| text(&r["room"])).unwrap_or_default()
}

/// Rule 5: the host's notice for a merge. `known`: `{max_seq, log {seq: status}, receipt_items [h], items {h:
/// status}, later [{seq or h, status}]}`; a record is done when `committed` or `held`. `{first, after [code or
/// ""]}`.
pub fn merge_notices(known: &Value) -> Value {
    let mut log: HashMap<i64, String> = known["log"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.parse().ok()?, text(v)))).collect();
    let mut items: HashMap<String, String> = known["items"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), text(v))).collect();
    let max_seq = int_or0(known.get("max_seq"));
    let receipt_items: Vec<&str> = known["receipt_items"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let finished = |s: Option<&String>| s.is_some_and(|s| s == "committed" || s == "held");
    let done = |log: &HashMap<i64, String>, items: &HashMap<String, String>| (1..=max_seq).all(|s| finished(log.get(&s))) && receipt_items.iter().all(|h| finished(items.get(*h)));
    let first = if done(&log, &items) { "N_MERGED" } else { "N_MERGED_PENDING" };
    let mut complete = first == "N_MERGED";
    let mut after: Vec<&str> = Vec::new();
    for ev in known["later"].as_array().into_iter().flatten() {
        match ev.get("seq") {
            Some(seq) => log.insert(int_of(seq).unwrap_or(0), text(&ev["status"])),
            None => items.insert(text(&ev["h"]), text(&ev["status"])),
        };
        if !complete && done(&log, &items) {
            complete = true;
            after.push("N_RECORD_COMPLETE");
        } else {
            after.push("");
        }
    }
    json!({"first": first, "after": after})
}

// -- 10.10 bridged events -------------------------------------------------------------------------------------

/// The id of a bridged event: the first 32 hex of SHA-256 over the canonical origin event.
pub fn bridged_id(origin_event: &Value) -> CeResult<String> {
    let mut h = hex(&sha256(&canonical_json(origin_event)?));
    h.truncate(32);
    Ok(h)
}

/// The receiving side of 10.10: the seen `(origin.room, id)` set lives for the call (never evicted); a new anchor
/// takes over the old one's `bridged_ids`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeFilter {
    pub host: String,
    pub seen: HashSet<(String, String)>,
}

impl BridgeFilter {
    pub fn new(host: String, seen: HashSet<(String, String)>) -> BridgeFilter {
        BridgeFilter { host, seen }
    }

    /// `""` when accepted, else why it is dropped: `hop`, `duplicate`, `not_host` (a floor grant whose `by` is not
    /// the call's host; its id is seen all the same).
    pub fn take(&mut self, ev: &Value) -> &'static str {
        if int_of(ev.get("hop").unwrap_or(&Value::Null)) != Some(1) {
            return "hop";
        }
        if !self.seen.insert((text(&ev["origin"]["room"]), text(&ev["id"]))) {
            return "duplicate";
        }
        let body = &ev["body"];
        if ev["kind"] == json!("floor") && body.get("grant").is_some() && body.get("by").and_then(Value::as_str) != Some(self.host.as_str()) {
            return "not_host";
        }
        ""
    }

    /// The seen set, sorted.
    pub fn bridged_ids(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self.seen.iter().cloned().collect();
        out.sort();
        out
    }
}

/// Events in order; `{"type": "takeover"}` hands the seen set to a new anchor. `(accepted ids, dropped (id, why))`.
pub fn bridge_run(events: &[Value], host: &str) -> (Vec<String>, Vec<(String, &'static str)>) {
    let mut f = BridgeFilter::new(host.to_string(), HashSet::new());
    let mut accepted = Vec::new();
    let mut dropped = Vec::new();
    for ev in events {
        if ev["type"] == json!("takeover") {
            f = BridgeFilter::new(host.to_string(), f.bridged_ids().into_iter().collect());
            continue;
        }
        match f.take(ev) {
            "" => accepted.push(text(&ev["id"])),
            why => dropped.push((text(&ev["id"]), why)),
        }
    }
    (accepted, dropped)
}
