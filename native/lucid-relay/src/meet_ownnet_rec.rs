// SC-1c (docs/capacity/contract-sc1c-wire.md revision 2) sections 8 and 9.5 on the relay: what devices held while the
// relay was unreachable. `POST /v1/chat/ownnet/upload` takes items (envelopes v2 with their sender), wrap sets,
// first-seen receipts, time checkpoints, anchor terms, session logs and file streams; signatures are judged on
// arrival (signature first: only a valid envelope reserves its item key and mid), items wait staged and a commit pass
// (after every upload and every 10 s) appends them in chain order to the conversation's existing rows (direct
// messages, group chats) or to the call record store (`rec:`), each with its `ownnet` interval and verdict; a refused
// item is held as evidence and its sender and the conversation hear `ownnet_verdict`. Legal holds keep committed and
// held items with their evidence (8.7); export rows carry the 8.8 fields (`export_fields`).
//
// Persisted in ext["ownnet"]: `{v, items, keys, mids, wrapsets, receipts, checkpoints, terms, logs, files, rec, rate,
// pass_at}` (items: envelope hash -> record; keys and mids: the reservations; rec: call id -> rows). A child module of
// meet_hub: it shares the one lock.

use super::channels::members_of;
use super::*;
use crate::ce_device::{self as cd, CeCert, CeError, CertSource, Revocation, Verifier};
use crate::ce_device_log::{in_intervals, LogState};
use crate::meet_org_policy as op;
use crate::meet_ownnet::{self as on, HeldCert, Interval, IntervalFacts, ReceiptFact, SenderFact, Staged, TermFact, SKEW_MS, STAGE_MAX_MS};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const NOT_PERSON: &str = "only a person's device uploads own-network messages";
const TOO_MANY: &str = "too many uploads; wait a minute";
const EMPTY: &str = "an upload names at least one item, wrap set, receipt, checkpoint, term, log or file";
const RECORD_DENIED: &str = "only the call's participants and their organizations' archives read its record";
/// SC-1c 7.9 `TXT_EXPORT_LABEL`.
pub(crate) const TXT_EXPORT_LABEL: &str = "sent over own network: device-reported time";
const UPLOADS_PER_MINUTE: usize = 30;
/// FE-1p 4.4: the verdict of an item the sharing rules refuse (at upload, or at commit after a policy change).
const SHARING_VERDICT: &str = "sharing";
/// 8.1: each list of an upload and its most entries.
const LISTS: [(&str, usize); 7] = [("items", 200), ("wrapsets", 200), ("receipts", 1000), ("checkpoints", 64), ("terms", 256), ("logs", 8), ("files", 100)];
const WRAPS_PER_SET: usize = 2500;
const WRAPS_PER_UPLOAD: usize = 20000;
/// 8.5: a commit pass this often; 8.6 #5: `revocation_unknown` judged again this often.
const PASS_EVERY_MS: i64 = 10_000;
const REJUDGE_MS: i64 = 600_000;
const DAY_MS: i64 = 86_400_000;
/// 8.9: session logs; receipts, checkpoints, terms and stream names are kept as long.
const KEEP_MS: i64 = 400 * DAY_MS;
const RECORD_LIMIT: i64 = 500;
const PARTS: [&str; 11] = ["items", "keys", "mids", "wrapsets", "receipts", "checkpoints", "terms", "logs", "files", "rec", "rate"];
const WRAP_KEYS: [&str; 12] = ["cid", "from", "epoch", "to", "eph", "dck_sha256", "blob", "members", "log_seq", "log_hash", "ts", "sig"];
const MAX: i64 = (1 << 53) - 1;
const LOG_KINDS: [&str; 2] = ["log", "side"];

fn now_ms() -> i64 {
    (pj::now() * 1000.0) as i64
}

fn hex_ok(s: &str, n: usize) -> bool {
    crate::codec::lower_hex_ok(s, n)
}

fn sv<'a>(o: &'a Obj, k: &str) -> &'a str {
    o.get(k).and_then(Value::as_str).unwrap_or("")
}

fn iv(o: &Obj, k: &str) -> i64 {
    o.get(k).and_then(cd::int_of).unwrap_or(0)
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// `dm:` or `ch:`: the conversations whose messages carry file streams (8.4).
pub(super) fn stream_cid(cid: &str) -> bool {
    matches!(cd::cid_kind(cid), Ok("dm" | "ch"))
}

/// SC-1c 8.8: what every eDiscovery, hold-store and archive export row of an own-network message gains, from its
/// row's `ownnet`.
pub(crate) fn export_fields(own: &Obj) -> Obj {
    let field = |k: &str| own.get(k).cloned().unwrap_or(Value::Null);
    let by = own.get("uploaded_by").and_then(Value::as_object).map(|u| format!("{}/{}", sv(u, "principal"), sv(u, "device"))).unwrap_or_default();
    obj([
        ("ownnet_session", field("net")),
        ("device_ts", field("device_ts")),
        ("received_at", field("received_at")),
        ("uploaded_by", Value::from(by)),
        ("time_interval", Value::Array(vec![field("lo"), field("hi")])),
        ("verdict", field("verdict")),
        ("label", Value::from(TXT_EXPORT_LABEL)),
    ])
}

/// A refusal of the whole upload naming its element (`items[3].from: ...`).
fn element(path: &str, e: &CeError) -> E {
    match e.message.split_once('.') {
        Some((head, rest)) if path.starts_with(head) && !head.contains(' ') => E::Bad(format!("{path}.{rest}")),
        _ => E::Bad(format!("{path}: {}", e.message)),
    }
}

fn list<'a>(body: &'a Obj, key: &str, most: usize) -> R<&'a [Value]> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= most => Ok(a),
        _ => bad(format!("{key}: must be a list of 0 to {most}")),
    }
}

fn b64_len(v: Option<&Value>, least: usize, most: usize) -> Option<Vec<u8>> {
    let raw = pj::b64_strict(v?.as_str()?)?;
    (least..=most).contains(&raw.len()).then_some(raw)
}

/// `{principal, device}` (and `serial`) of a wrap set or wrap, checked.
fn party_ok(v: Option<&Value>, serial: bool) -> bool {
    let n = if serial { 3 } else { 2 };
    let Some(o) = v.and_then(Value::as_object).filter(|o| o.len() == n) else { return false };
    cd::check_principal(sv(o, "principal")).is_ok() && cd::check_device(sv(o, "device")).is_ok() && (!serial || cd::check_serial(sv(o, "serial")).is_ok())
}

/// 8.2: the signed bytes of a CE-1 wrap from its wire (`wrap_signed_bytes` with the recipient key's hash as sent).
fn wrap_signed(w: &Obj) -> Option<Vec<u8>> {
    let from = w.get("from")?.as_object()?;
    let to = w.get("to")?.as_object()?;
    let mut fields: Vec<Vec<u8>> = vec![cd::WRAPSIG.as_bytes().to_vec(), sv(w, "cid").as_bytes().to_vec(), sv(from, "principal").as_bytes().to_vec(), sv(from, "device").as_bytes().to_vec()];
    fields.push(cd::u64b(cd::int_of(w.get("epoch")?)?).to_vec());
    fields.push(sv(to, "principal").as_bytes().to_vec());
    fields.push(sv(to, "device").as_bytes().to_vec());
    fields.push(pj::b64_strict(w.get("eph")?.as_str()?)?);
    fields.push(unhex(sv(w, "dck_sha256"))?);
    fields.push(pj::b64_strict(w.get("blob")?.as_str()?)?);
    fields.push(unhex(sv(w, "members"))?);
    fields.push(cd::u64b(cd::int_of(w.get("log_seq")?)?).to_vec());
    fields.push(unhex(sv(w, "log_hash"))?);
    if let Some(pols) = w.get("pols").and_then(Value::as_array) {
        fields.push(cd::u64b(pols.len() as i64).to_vec());
        for h in pols {
            fields.push(unhex(h.as_str()?)?);
        }
    }
    fields.push(cd::u64b(cd::int_of(w.get("ts")?)?).to_vec());
    fields.push(sv(from, "serial").as_bytes().to_vec());
    let refs: Vec<&[u8]> = fields.iter().map(Vec::as_slice).collect();
    Some(cd::lp(&refs))
}

fn wrap_sig_ok(cert: &CeCert, w: &Obj) -> bool {
    wrap_signed(w).is_some_and(|data| cd::verify_sig(cert, &data, w.get("sig").unwrap_or(&Value::Null)))
}

/// A wrap of a wrap set, shape-checked: its recipient device.
fn wrap_shape(w: &Value, path: &str, set: &Obj) -> R<String> {
    let Some(o) = w.as_object().filter(|o| WRAP_KEYS.iter().all(|k| o.contains_key(*k)) && o.keys().all(|k| WRAP_KEYS.contains(&k.as_str()) || k == "pols")) else {
        return bad(format!("{path}: must be a chat key wrap {{{}, pols?}}", WRAP_KEYS.join(", ")));
    };
    if o.get("cid") != set.get("cid") || o.get("from") != set.get("from") || o.get("epoch") != set.get("epoch") {
        return bad(format!("{path}: must name the wrap set's cid, from and epoch"));
    }
    if !party_ok(o.get("to"), false) {
        return bad(format!("{path}.to: must be {{principal, device}}"));
    }
    if !b64_len(o.get("eph"), 97, 97).is_some_and(|p| p[0] == 4) {
        return bad(format!("{path}.eph: must be an uncompressed P-384 point (base64)"));
    }
    if b64_len(o.get("blob"), 28, 512).is_none() {
        return bad(format!("{path}.blob: must be 28 to 512 bytes (base64)"));
    }
    for k in ["dck_sha256", "members", "log_hash"] {
        if !hex_ok(sv(o, k), 64) {
            return bad(format!("{path}.{k}: must be 64 hex"));
        }
    }
    for k in ["log_seq", "ts"] {
        if !o.get(k).and_then(cd::int_of).is_some_and(|n| (0..=MAX).contains(&n)) {
            return bad(format!("{path}.{k}: must be 0 to 2^53-1"));
        }
    }
    if b64_len(o.get("sig"), 8, 139).is_none() {
        return bad(format!("{path}.sig: must be a signature (base64)"));
    }
    cd::check_pols(sv(o, "cid"), o.get("pols")).map_err(|e| element(&format!("{path}.pols"), &e))?;
    Ok(o.get("to").and_then(|t| t.get("device")).and_then(Value::as_str).unwrap_or_default().to_string())
}

/// 8.1: a wrap set, shape-checked: its key `cid|device|epoch`.
fn wrapset_shape(v: &Value, path: &str, total: &mut usize) -> R<String> {
    let Some(o) = v.as_object().filter(|o| o.len() == 5 && ["v", "cid", "from", "epoch", "wraps"].iter().all(|k| o.contains_key(*k))) else {
        return bad(format!("{path}: must be {{v, cid, from, epoch, wraps}}"));
    };
    if o.get("v").and_then(cd::int_of) != Some(1) {
        return bad(format!("{path}.v: must be 1"));
    }
    if !matches!(cd::cid_kind(sv(o, "cid")), Ok("dm" | "ch" | "rec")) {
        return bad(format!("{path}.cid: must be a direct message (dm:), a group chat (ch:) or a call record (rec:)"));
    }
    if !party_ok(o.get("from"), true) {
        return bad(format!("{path}.from: must be {{principal, device, serial}}"));
    }
    let epoch = o.get("epoch").and_then(cd::int_of).filter(|n| (1..=MAX).contains(n));
    let Some(epoch) = epoch else { return bad(format!("{path}.epoch: must be 1 to 2^53-1")) };
    let Some(wraps) = o.get("wraps").and_then(Value::as_array).filter(|w| (1..=WRAPS_PER_SET).contains(&w.len())) else {
        return bad(format!("{path}.wraps: must be a list of 1 to {WRAPS_PER_SET}"));
    };
    *total += wraps.len();
    if *total > WRAPS_PER_UPLOAD {
        return bad(format!("wrapsets: at most {WRAPS_PER_UPLOAD} wraps in one upload"));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for (k, w) in wraps.iter().enumerate() {
        let wpath = format!("{path}.wraps[{k}]");
        if !seen.insert(wrap_shape(w, &wpath, o)?) {
            return bad(format!("{wpath}.to: names a device twice"));
        }
    }
    let device = o.get("from").and_then(|f| f.get("device")).and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{}|{device}|{epoch}", sv(o, "cid")))
}

/// 8.1: the `on` of an item's envelope, checked with the element named exactly.
fn on_shape(item: &Value, path: &str) -> R<()> {
    let Some(enc) = item.get("enc").and_then(Value::as_object) else { return bad(format!("{path}.enc: must be an envelope v2")) };
    if enc.get("v").and_then(cd::int_of) != Some(2) {
        return bad(format!("{path}.enc.v: must be 2"));
    }
    let Some(on) = enc.get("on").and_then(Value::as_object).filter(|o| o.len() == 4 && ["net", "cp", "oc", "nn"].iter().all(|k| o.contains_key(*k))) else {
        return bad(format!("{path}.enc.on: must be {{net, cp, oc, nn}}"));
    };
    for (k, n) in [("net", 32), ("cp", 64), ("nn", 32)] {
        if !hex_ok(sv(on, k), n) {
            return bad(format!("{path}.enc.on.{k}: must be {n} hex"));
        }
    }
    if !on.get("oc").and_then(cd::int_of).is_some_and(|n| (1..=MAX).contains(&n)) {
        return bad(format!("{path}.enc.on.oc: must be 1 to 2^53-1"));
    }
    Ok(())
}

/// 10.6: verify every candidate term whose chain is complete against `known` (verified terms by hash), adding the
/// valid ones to it, until nothing more can be judged. `(key, result)` of each judged one; the rest wait for their
/// chain.
fn settle_terms<K: Clone>(known: &mut HashMap<String, Value>, mut waiting: Vec<(K, String, Value)>, seen_on_relay: &dyn Fn(&str) -> bool, certs_for: CertSource, verifier: &Verifier) -> (Vec<(K, Result<(), CeError>)>, Vec<K>) {
    let mut judged = Vec::new();
    loop {
        let (ready, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(_, _, t)| {
            let prev = t.get("prev").and_then(Value::as_str).unwrap_or("");
            prev.is_empty() || known.contains_key(prev)
        });
        waiting = rest;
        if ready.is_empty() {
            break;
        }
        for (k, th, t) in ready {
            let call = t.get("call").and_then(Value::as_str).unwrap_or("");
            match on::verify_term(&t, known, seen_on_relay(call), certs_for, verifier) {
                Ok(_) => {
                    known.insert(th, t);
                    judged.push((k, Ok(())));
                }
                Err(e) => judged.push((k, Err(e))),
            }
        }
    }
    (judged, waiting.into_iter().map(|(k, _, _)| k).collect())
}

/// 8.6: a receipt is honest (the same rule `interval_verdict` applies), for the commit's receipt count.
fn honest(r: &ReceiptFact, sender: &str, members: &HashMap<String, Vec<(i64, i64)>>, lo: i64) -> bool {
    r.sig_ok
        && !(r.revoked_at != 0 && r.revoked_at <= r.seen)
        && r.by_principal != sender
        && members.get(&r.by_principal).is_some_and(|m| in_intervals(m, r.seen))
        && r.seen >= lo
        && r.cp_t.is_some_and(|t| r.seen >= t)
        && r.seen <= r.kept_at
}

/// A certificate the relay holds for a device: from a published chat key bundle or a live session.
#[derive(Clone)]
struct HeldPem {
    principal: String,
    serial: String,
    cert: String,
    chain: String,
}

/// Every certificate the relay holds, by device.
#[derive(Default)]
struct Certs {
    by_device: HashMap<String, Vec<HeldPem>>,
}

impl Certs {
    fn add(&mut self, device: &str, h: HeldPem) {
        let list = self.by_device.entry(device.to_string()).or_default();
        if !list.iter().any(|x| x.cert == h.cert) {
            list.push(h);
        }
    }

    fn held(&self, device: &str) -> Vec<HeldCert> {
        self.by_device.get(device).into_iter().flatten().map(|h| HeldCert { device: device.to_string(), serial: h.serial.clone(), cert: h.cert.clone() }).collect()
    }

    fn pems(&self, principal: &str, device: &str) -> Vec<(String, String)> {
        self.by_device.get(device).into_iter().flatten().filter(|h| h.principal == principal).map(|h| (h.cert.clone(), h.chain.clone())).collect()
    }

    fn find(&self, device: &str, serial: &str) -> Option<&HeldPem> {
        self.by_device.get(device)?.iter().find(|h| h.serial == serial)
    }

    /// Every chain held, for the revocation lists intermediates sign.
    fn chains(&self) -> String {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for h in self.by_device.values().flatten() {
            if !h.chain.trim().is_empty() {
                seen.insert(h.chain.as_str());
            }
        }
        seen.into_iter().collect::<Vec<_>>().join("\n")
    }
}

/// The CA, the kept revocation lists and the CE-1 verifier of one upload or pass.
struct Judge {
    ca_pem: String,
    ca: Option<CeCert>,
    rev: Option<Revocation>,
    require_crl: bool,
    verifier: Verifier,
    now: i64,
}

impl Judge {
    /// 8.6 #4 to #6: the sender's certificate over the interval (valid at `lo`, issued by the CA, a client
    /// certificate naming `principal`), when its revocation counts from, and whether every link of its path has a
    /// fresh list.
    fn sender(&self, principal: &str, held: Option<&HeldPem>, lo: i64) -> (SenderFact, bool) {
        let none = SenderFact { principal: principal.to_string(), cert_not_before: 0, cert_not_after: 0, kind: String::new(), revoked_at: 0 };
        let (Some(h), Some(ca)) = (held, self.ca.as_ref()) else { return (none, false) };
        let Ok(cert) = cd::check_cert(&h.cert, ca, &h.chain, principal, lo) else { return (none, false) };
        let kind = cd::cert_kind(&cert).map(|k| k.0).unwrap_or("");
        let chain = CeCert::chain(&h.chain);
        let links: Vec<(&CeCert, &CeCert)> = if cert.signed_by(ca) {
            vec![(&cert, ca)]
        } else {
            match chain.iter().find(|c| cert.signed_by(c)) {
                Some(inter) => vec![(&cert, inter), (inter, ca)],
                None => return (none, false),
            }
        };
        let (mut revoked_at, mut fresh) = (0i64, true);
        for (item, issuer) in links {
            let mut link_fresh = false;
            for (who, l) in self.rev.iter().flat_map(|r| r.crls.iter()) {
                if who.x.subject != issuer.x.subject || who.x.spki != issuer.x.spki {
                    continue;
                }
                if let Some(from) = l.revoked_from(item.serial_hex()) {
                    let at = from * 1000;
                    revoked_at = if revoked_at == 0 { at } else { revoked_at.min(at) };
                }
                link_fresh = link_fresh || l.fresh(self.now);
            }
            fresh = fresh && link_fresh;
        }
        let fact = SenderFact { principal: principal.to_string(), cert_not_before: cert.x.not_before * 1000, cert_not_after: cert.x.not_after * 1000, kind: kind.to_string(), revoked_at };
        (fact, fresh)
    }
}

/// One upload, checked before anything is stored (8.1: the whole call or nothing).
#[derive(Default)]
struct Plan {
    checkpoints: Vec<(String, Value, Result<i64, String>)>,
    wrapsets: Vec<(String, Value)>,
    items: Vec<(String, Value, &'static str, &'static str)>,
    receipts: Vec<(String, Value, Option<String>)>,
    terms: Vec<(String, Value, Option<String>)>,
    /// Terms of this upload valid now (the rest wait for their chain).
    valid_terms: HashSet<String>,
    logs: Vec<(String, Value, Option<String>)>,
    files: Vec<(String, String)>,
}

/// What one staged item's judgment came to in a pass.
enum Decision {
    Wait,
    Hold(&'static str),
    Candidate(Staged, Interval),
}

impl State {
    // ── storage ──

    /// ext["ownnet"], made sound.
    fn onr_store(&mut self) -> &mut Obj {
        let sound = matches!(self.ext.get("ownnet"), Some(Value::Object(o)) if pj::as_int(o.get("v")) == Some(1));
        if !sound {
            self.ext.insert("ownnet".into(), Value::Object(obj([("v", Value::from(1))])));
        }
        let part = self.ext.get_mut("ownnet").and_then(Value::as_object_mut).expect("ext ownnet");
        for key in PARTS {
            if !part.get(key).is_some_and(Value::is_object) {
                part.insert(key.into(), Value::Object(Obj::new()));
            }
        }
        part
    }

    fn onr_part(&mut self, key: &str) -> &mut Obj {
        self.onr_store().get_mut(key).and_then(Value::as_object_mut).expect("an ownnet part")
    }

    /// A part read without changing anything (None before the first upload).
    fn onr_view(&self, key: &str) -> Option<&Obj> {
        self.ext.get("ownnet").and_then(|o| o.get(key)).and_then(Value::as_object)
    }

    fn onr_item(&self, h: &str) -> Option<&Obj> {
        self.onr_view("items")?.get(h)?.as_object()
    }

    fn onr_item_mut(&mut self, h: &str) -> Option<&mut Obj> {
        self.onr_part("items").get_mut(h)?.as_object_mut()
    }

    /// _onr_configure: nothing in relay.json; a start forgets the upload rate book.
    pub(super) fn onr_configure(&mut self, _s: &m::Settings) -> Result<(), String> {
        if let Some(Value::Object(o)) = self.ext.get_mut("ownnet") {
            o.shift_remove("rate");
        }
        Ok(())
    }

    /// 8.1: a person's device (not an app, archive, guest or web device).
    pub(super) fn onr_caller(&self, who: &Identity) -> R<()> {
        let person = (who.kind.is_empty() || who.kind == "person") && !who.guest && !who.connector && !who.seed && !who.is_console() && who.own_device();
        let web = as_obj(self.directory.get(&who.principal)).and_then(|e| as_obj(e.get("devices"))).and_then(|d| as_obj(d.get(&who.device))).is_some_and(|d| pj::truthy(d.get("web")));
        if !person || web {
            return forbidden(NOT_PERSON);
        }
        Ok(())
    }

    /// 8.1: at most UPLOADS_PER_MINUTE calls a minute per device.
    fn onr_rate(&mut self, device: &str, now: i64) -> R<()> {
        let rate = self.onr_part("rate");
        let hits = rate.entry(device.to_string()).or_insert_with(|| Value::Array(Vec::new()));
        if !hits.is_array() {
            *hits = Value::Array(Vec::new());
        }
        let hits = hits.as_array_mut().expect("rate hits");
        hits.retain(|t| cd::int_of(t).is_some_and(|t| now - t < 60_000));
        if hits.len() >= UPLOADS_PER_MINUTE {
            return Err(E::Status(429, TOO_MANY.into(), false));
        }
        hits.push(Value::from(now));
        Ok(())
    }

    /// Every certificate held: chat key bundles and live sessions.
    fn onr_certs(&mut self) -> Certs {
        let mut out = Certs::default();
        for (principal, devices) in self.ce_part("bundles").iter() {
            for (device, rows) in devices.as_object().into_iter().flatten() {
                for b in rows.as_array().into_iter().flatten().filter_map(Value::as_object) {
                    out.add(device, HeldPem { principal: principal.clone(), serial: sv(b, "serial").to_string(), cert: sv(b, "cert").to_string(), chain: sv(b, "chain").to_string() });
                }
            }
        }
        for s in self.sessions.values().filter(|s| !s.who.cert_pem.is_empty() && s.who.own_device()) {
            out.add(&s.who.device, HeldPem { principal: s.who.principal.clone(), serial: s.who.serial.clone(), cert: s.who.cert_pem.clone(), chain: s.who.chain_pem.clone() });
        }
        out
    }

    fn onr_judge(&self, certs: &Certs, now: i64) -> Judge {
        let ca_pem = self.pc_ca_pem();
        let ders = self.pc_crl_ders();
        let rev = if ders.is_empty() || ca_pem.is_empty() { None } else { Revocation::parse(&ders, &ca_pem, &certs.chains()).ok().filter(Revocation::usable) };
        let require_crl = self.pc.government;
        let verifier = Verifier::new(&ca_pem, rev.clone(), require_crl).at(now);
        Judge { ca: CeCert::from_pem(&ca_pem).ok(), ca_pem, rev, require_crl, verifier, now }
    }

    /// Every checkpoint kept, by `cp_hash`: its `t` when verified (uploaded ones by 6.3, the relay's own as minted).
    fn onr_checkpoints(&self) -> HashMap<String, Option<i64>> {
        let mut out: HashMap<String, Option<i64>> = HashMap::new();
        for (h, c) in self.onr_view("checkpoints").into_iter().flatten() {
            let c = c.as_object();
            out.insert(h.clone(), c.filter(|c| c.get("ok") == Some(&Value::Bool(true))).map(|c| iv(c, "t")));
        }
        for cp in self.ont_held() {
            if let Ok(h) = on::cp_hash(&cp) {
                out.insert(h, cp.get("t").and_then(cd::int_of));
            }
        }
        out
    }

    /// The checkpoint object of a `cp_hash` (uploaded or minted here).
    fn onr_checkpoint_object(&self, h: &str) -> Value {
        if let Some(c) = self.onr_view("checkpoints").and_then(|c| c.get(h)) {
            return c.get("checkpoint").cloned().unwrap_or(Value::Null);
        }
        self.ont_held().into_iter().find(|cp| on::cp_hash(cp).is_ok_and(|x| x == h)).unwrap_or(Value::Null)
    }

    /// The verified anchor terms of a call, oldest first.
    fn onr_terms_of(&self, call: &str) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .onr_view("terms")
            .into_iter()
            .flatten()
            .filter_map(|(_, t)| t.as_object())
            .filter(|t| sv(t, "state") == "valid")
            .filter_map(|t| t.get("term"))
            .filter(|t| t.get("call").and_then(Value::as_str) == Some(call))
            .cloned()
            .collect();
        out.sort_by_key(|t| (t.get("term").and_then(cd::int_of).unwrap_or(0), t.get("ts").and_then(cd::int_of).unwrap_or(0)));
        out
    }

    /// Every verified term, by hash.
    fn onr_known_terms(&self) -> HashMap<String, Value> {
        self.onr_view("terms").into_iter().flatten().filter_map(|(th, t)| t.as_object().filter(|t| sv(t, "state") == "valid").and_then(|t| t.get("term")).map(|t| (th.clone(), t.clone()))).collect()
    }

    /// 9.5: the principals a call's record belongs to: the relay's roster, members of a valid term signed by another
    /// principal, and the senders of its committed records.
    fn onr_participants(&self, call: &str) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self.onc_roster(call).into_iter().collect();
        for t in self.onr_terms_of(call) {
            let by = t.get("by").and_then(|b| b.get("principal")).and_then(Value::as_str).unwrap_or("");
            for m in t.get("members").and_then(Value::as_array).into_iter().flatten() {
                if let Some(p) = m.get(0).and_then(Value::as_str).filter(|p| *p != by) {
                    out.insert(p.to_string());
                }
            }
        }
        for row in self.onr_view("rec").and_then(|r| r.get(call)).and_then(Value::as_array).into_iter().flatten() {
            if let Some(p) = row.get("from").and_then(Value::as_str) {
                out.insert(p.to_string());
            }
        }
        out
    }

    /// 10.8 rule 5: every known record of side room `room` is committed or held: at least `max_seq` of its `log`
    /// records (the relay cannot read a record's `seq` inside the ciphertext, so it counts the records it attributed
    /// to the room by the anchor term that admitted them), and every item hash of a stored receipt that lists an item
    /// of this call record (a hash not received yet keeps it waiting).
    pub(super) fn onr_side_done(&self, call: &str, room: &str, max_seq: i64) -> bool {
        let Some(items) = self.onr_view("items") else { return max_seq <= 0 };
        let cid = format!("rec:{call}");
        let settled = |r: &Obj| matches!(sv(r, "status"), "committed" | "held");
        let ours = |h: &str| items.get(h).and_then(Value::as_object).is_some_and(|r| sv(r, "cid") == cid);
        let logs = items.values().filter_map(Value::as_object).filter(|r| sv(r, "cid") == cid && sv(r, "k") == "log" && sv(r, "room") == room && settled(*r)).count() as i64;
        if logs < max_seq {
            return false;
        }
        for r in self.onr_view("receipts").into_iter().flatten().map(|(_, r)| r) {
            let listed: Vec<&str> = r.get("receipt").and_then(|x| x.get("items")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            if !listed.iter().any(|h| ours(*h)) {
                continue;
            }
            let all = listed.iter().all(|h| match items.get(*h).and_then(Value::as_object) {
                Some(rec) => sv(rec, "cid") != cid || settled(rec),
                None => false,
            });
            if !all {
                return false;
            }
        }
        true
    }

    /// A person's name as the directory has it (else the address).
    fn onr_name(&self, principal: &str) -> String {
        as_obj(self.directory.get(principal)).map(|e| pj::s(e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| principal.to_string())
    }

    /// The principals of an item's conversation, its sender included.
    fn onr_people(&self, rec: &Obj) -> Vec<String> {
        let cid = sv(rec, "cid");
        let from = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
        let mut out: Vec<String> = match cd::cid_kind(cid) {
            Ok("dm") => vec![sv(rec, "to").to_string()],
            Ok("ch") => members_of(self.channel(&cid[3..])),
            Ok("rec") => self.onr_participants(&cid[4..]).into_iter().collect(),
            _ => Vec::new(),
        };
        out.push(from);
        out.retain(|p| !p.is_empty());
        out.sort();
        out.dedup();
        out
    }

    /// How long a conversation's rows are kept (ms), by retention kind (dm, group, call).
    fn onr_keep_ms(&mut self, rec: &Obj) -> i64 {
        let cid = sv(rec, "cid").to_string();
        let (kind, people, cap) = match cd::cid_kind(&cid) {
            Ok("dm") => ("dm", vec![rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string(), sv(rec, "to").to_string()], self.mail_s),
            Ok("ch") => ("group", members_of(self.channel(&cid[3..])), self.channel_s),
            _ => ("call", self.onr_participants(cid.get(4..).unwrap_or("")).into_iter().collect(), self.channel_s),
        };
        (self.pc_retention_s(kind, &people, cap) * 1000.0) as i64
    }

    // ── the upload ──

    /// 8.1 to 8.3 at `now` (ms): the answer.
    pub(super) fn onr_upload_at(&mut self, who: &Identity, session: &str, body: &Obj, now: i64) -> R<Obj> {
        self.session(session, who)?;
        self.onr_caller(who)?;
        self.onr_rate(&who.device, now)?;
        self.dirty = true;
        if let Some(k) = body.keys().find(|k| k.as_str() != "session" && !LISTS.iter().any(|(l, _)| l == k)) {
            return bad(format!("{k}: not part of an upload"));
        }
        let mut lists: HashMap<&str, &[Value]> = HashMap::new();
        for (key, most) in LISTS {
            lists.insert(key, list(body, key, most)?);
        }
        if lists.values().all(|l| l.is_empty()) {
            return bad(EMPTY);
        }
        let certs = self.onr_certs();
        let judge = self.onr_judge(&certs, now);
        let certs_for = |p: &str, d: &str| certs.pems(p, d);
        let plan = self.onr_plan(&lists, &certs, &judge, &certs_for, now)?;
        let mut changed: BTreeSet<String> = BTreeSet::new();
        let mut answers: Obj = Obj::new();

        let mut out = Vec::new();
        for (h, cp, res) in &plan.checkpoints {
            let (ok, t) = match res {
                Ok(t) => (true, *t),
                Err(_) => (false, cp.get("t").and_then(cd::int_of).unwrap_or(0)),
            };
            let cps = self.onr_part("checkpoints");
            if !cps.get(h).is_some_and(|c| c.get("ok") == Some(&Value::Bool(true))) {
                cps.insert(h.clone(), Value::Object(obj([("checkpoint", cp.clone()), ("t", Value::from(t)), ("ok", Value::Bool(ok)), ("kept_at", Value::from(now))])));
            }
            out.push(Value::Object(match res {
                Ok(_) => obj([("h", Value::from(h.clone())), ("status", Value::from("kept"))]),
                Err(e) => obj([("h", Value::from(h.clone())), ("status", Value::from("refused")), ("error", Value::from(e.clone()))]),
            }));
        }
        answers.insert("checkpoints".into(), Value::Array(out));

        let mut out = Vec::new();
        for (key, ws) in &plan.wrapsets {
            let (status, error) = self.onr_keep_wrapset(key, ws, &certs, now);
            let o = ws.as_object().expect("a checked wrap set");
            let mut a = obj([
                ("cid", o.get("cid").cloned().unwrap_or(Value::Null)),
                ("device", o.get("from").and_then(|f| f.get("device")).cloned().unwrap_or(Value::Null)),
                ("epoch", o.get("epoch").cloned().unwrap_or(Value::Null)),
                ("status", Value::from(status)),
            ]);
            if let Some(e) = error {
                a.insert("error".into(), Value::from(e));
            }
            out.push(Value::Object(a));
        }
        answers.insert("wrapsets".into(), Value::Array(out));

        let mut dup: Vec<bool> = Vec::with_capacity(plan.items.len());
        // FE-1p 4.4: an item the sharing rules refuse is not kept (no record, no reservation)
        let mut refused: HashMap<String, String> = HashMap::new();
        for (h, item, status, verdict) in &plan.items {
            if self.onr_item(h).is_some() {
                dup.push(true);
                continue;
            }
            dup.push(false);
            if let Some(words) = self.onr_item_sharing(item) {
                refused.insert(h.clone(), words);
                continue;
            }
            self.onr_keep_item(h, item, who, now);
            match (*status, *verdict) {
                ("held", v) => changed.extend(self.onr_hold(h, if v.is_empty() { "signature" } else { v }, now)),
                (_, "pending") => {
                    if let Some(r) = self.onr_item_mut(h) {
                        r.insert("sig".into(), Value::from("pending"));
                    }
                }
                _ => {
                    if let Some(r) = self.onr_item_mut(h) {
                        r.insert("sig".into(), Value::from("ok"));
                    }
                    changed.extend(self.onr_reserve(h, now));
                }
            }
        }

        let mut out = Vec::new();
        for (h, r, error) in &plan.receipts {
            if error.is_none() {
                let receipts = self.onr_part("receipts");
                if !receipts.contains_key(h) {
                    receipts.insert(h.clone(), Value::Object(obj([("receipt", r.clone()), ("kept_at", Value::from(now))])));
                }
            }
            out.push(Value::Object(kept_or_refused(h, error)));
        }
        answers.insert("receipts".into(), Value::Array(out));

        let mut out = Vec::new();
        for (th, t, error) in &plan.terms {
            if error.is_none() {
                let state = if plan.valid_terms.contains(th) { "valid" } else { "pending" };
                let terms = self.onr_part("terms");
                if !terms.get(th).is_some_and(|x| x.get("state") == Some(&Value::from("valid"))) {
                    terms.insert(th.clone(), Value::Object(obj([("term", t.clone()), ("state", Value::from(state)), ("kept_at", Value::from(now))])));
                }
            }
            out.push(Value::Object(kept_or_refused(th, error)));
        }
        answers.insert("terms".into(), Value::Array(out));

        let mut out = Vec::new();
        for (h, log, error) in &plan.logs {
            if error.is_none() {
                self.onr_keep_log(h, log, now);
            }
            out.push(Value::Object(kept_or_refused(h, error)));
        }
        answers.insert("logs".into(), Value::Array(out));

        for (sha, fid) in &plan.files {
            self.onr_part("files").insert(sha.clone(), Value::Object(obj([("file", Value::from(fid.clone())), ("kept_at", Value::from(now))])));
        }

        self.onr_pass(now, changed);

        let mut items = Vec::with_capacity(plan.items.len());
        let mut missing: Vec<String> = Vec::new();
        for ((h, item, _, _), dup) in plan.items.iter().zip(dup) {
            if let Some(words) = refused.get(h) {
                let oc = item.get("enc").and_then(|e| e.get("on")).and_then(|o| o.get("oc")).and_then(cd::int_of).unwrap_or(0);
                items.push(Value::Object(obj([
                    ("id", item.get("id").cloned().unwrap_or(Value::Null)),
                    ("device", item.get("from").and_then(|f| f.get("device")).cloned().unwrap_or(Value::Null)),
                    ("oc", Value::from(oc)),
                    ("h", Value::from(h.clone())),
                    ("status", Value::from("refused")),
                    ("verdict", Value::from(SHARING_VERDICT)),
                    ("error", Value::from(words.clone())),
                ])));
                continue;
            }
            let rec = self.onr_item(h).cloned().unwrap_or_default();
            let status = if dup { "duplicate".to_string() } else { sv(&rec, "status").to_string() };
            let verdict = if sv(&rec, "status") == "staged" { String::new() } else { sv(&rec, "verdict").to_string() };
            items.push(Value::Object(obj([
                ("id", item.get("id").cloned().unwrap_or(Value::Null)),
                ("device", item.get("from").and_then(|f| f.get("device")).cloned().unwrap_or(Value::Null)),
                ("oc", Value::from(iv(&rec, "oc"))),
                ("h", Value::from(h.clone())),
                ("status", Value::from(status)),
                ("verdict", Value::from(verdict)),
            ])));
            for f in item.get("files").and_then(Value::as_array).into_iter().flatten() {
                let sha = f.get("sha256").and_then(Value::as_str).unwrap_or("").to_string();
                if !self.onr_view("files").is_some_and(|m| m.contains_key(&sha)) && !missing.contains(&sha) {
                    missing.push(sha);
                }
            }
        }
        let mut answer = obj([("ok", Value::Bool(true)), ("received_at", Value::from(now)), ("items", Value::Array(items))]);
        for k in ["wrapsets", "receipts", "checkpoints", "terms", "logs"] {
            answer.insert(k.into(), answers.shift_remove(k).unwrap_or(Value::Array(Vec::new())));
        }
        answer.insert("missing_files".into(), Value::Array(missing.into_iter().map(Value::from).collect()));
        Ok(answer)
    }

    /// 8.1: every element checked (the first bad one refuses the whole call); signatures judged.
    fn onr_plan(&mut self, lists: &HashMap<&str, &[Value]>, certs: &Certs, judge: &Judge, certs_for: CertSource, now: i64) -> R<Plan> {
        let mut plan = Plan::default();
        let servers = self.ont_servers_held();
        let mut in_call: HashSet<String> = HashSet::new();
        for (i, cp) in lists["checkpoints"].iter().enumerate() {
            let path = format!("checkpoints[{i}]");
            let h = on::cp_hash(cp).map_err(|e| element(&path, &e))?;
            let res = match on::verify_checkpoint(cp, &judge.ca_pem, &servers, now, judge.rev.as_ref(), judge.require_crl) {
                Ok(_) => Ok(cp.get("t").and_then(cd::int_of).unwrap_or(0)),
                Err(e) if e.code == "encoding" => return Err(element(&path, &e)),
                Err(e) => Err(e.message),
            };
            in_call.insert(h.clone());
            plan.checkpoints.push((h, cp.clone(), res));
        }
        let kept = self.onr_checkpoints();
        let mut total = 0usize;
        let mut sets: HashMap<String, Value> = HashMap::new();
        for (j, ws) in lists["wrapsets"].iter().enumerate() {
            let key = wrapset_shape(ws, &format!("wrapsets[{j}]"), &mut total)?;
            sets.insert(key.clone(), ws.clone());
            plan.wrapsets.push((key, ws.clone()));
        }
        for (i, item) in lists["items"].iter().enumerate() {
            let path = format!("items[{i}]");
            if !item.is_object() {
                return bad(format!("{path}: must be an item"));
            }
            on_shape(item, &path)?;
            let cid = item.get("cid").and_then(Value::as_str).unwrap_or("");
            let kind = cd::cid_kind(cid).unwrap_or("");
            if !["dm", "ch", "rec"].contains(&kind) {
                return bad(format!("{path}.cid: must be a direct message (dm:), a group chat (ch:) or a call record (rec:)"));
            }
            if let Some(files) = item.get("files").and_then(Value::as_array) {
                if kind == "rec" && !files.is_empty() {
                    return bad(format!("{path}.files: a call record carries no files"));
                }
                for (j, f) in files.iter().enumerate() {
                    let ok = f.as_object().is_some_and(|o| o.len() == 2 && hex_ok(sv(o, "sha256"), 64) && o.get("size").and_then(cd::int_of).is_some_and(|n| (0..=MAX).contains(&n)));
                    if !ok {
                        return bad(format!("{path}.files[{j}]: must be {{sha256, size}}"));
                    }
                }
            }
            let enc = &item["enc"];
            let cp = enc.get("on").and_then(|o| o.get("cp")).and_then(Value::as_str).unwrap_or("");
            if !in_call.contains(cp) && !kept.contains_key(cp) {
                return bad(format!("{path}.enc.on.cp: names no checkpoint in this upload or kept by this relay"));
            }
            let from_d = item.get("from").and_then(|f| f.get("device")).and_then(Value::as_str).unwrap_or("");
            let key = format!("{cid}|{from_d}|{}", enc.get("e").and_then(cd::int_of).unwrap_or(0));
            let stored = self.onr_view("wrapsets").and_then(|w| w.get(&key)).cloned();
            let ws = sets.get(&key).or(stored.as_ref());
            let d = enc.get("d").and_then(Value::as_str).unwrap_or("");
            let check = on::check_item("upload", None, item, ws, &certs.held(d)).map_err(|e| element(&path, &e))?;
            let h = cd::item_hash(enc).map_err(|e| element(&format!("{path}.enc"), &e))?;
            plan.items.push((h, item.clone(), check.status, check.verdict));
        }
        for (i, r) in lists["receipts"].iter().enumerate() {
            let path = format!("receipts[{i}]");
            let h = on::object_hash(on::RECEIPT, r).map_err(|e| element(&path, &e))?;
            let error = match on::verify_receipt(r, certs_for, &judge.verifier) {
                Ok(_) => None,
                Err(e) if e.code == "encoding" => return Err(element(&path, &e)),
                Err(e) => Some(e.message),
            };
            plan.receipts.push((h, r.clone(), error));
        }
        let mut known = self.onr_known_terms();
        let mut waiting = Vec::new();
        for (i, t) in lists["terms"].iter().enumerate() {
            let th = on::term_hash(t).map_err(|e| element(&format!("terms[{i}]"), &e))?;
            plan.terms.push((th.clone(), t.clone(), None));
            if !known.contains_key(&th) {
                waiting.push((i, th, t.clone()));
            }
        }
        let seen = |call: &str| self.onc_seen_call(call);
        let (judged, _) = settle_terms(&mut known, waiting, &seen, certs_for, &judge.verifier);
        for (i, res) in judged {
            match res {
                Ok(()) => {}
                Err(e) if e.code == "encoding" => return Err(element(&format!("terms[{i}]"), &e)),
                Err(e) => plan.terms[i].2 = Some(e.message),
            }
        }
        plan.valid_terms = plan.terms.iter().filter(|(th, _, e)| e.is_none() && known.contains_key(th)).map(|(th, _, _)| th.clone()).collect();
        for (i, log) in lists["logs"].iter().enumerate() {
            let path = format!("logs[{i}]");
            let h = on::object_hash(on::NETLOG, log).map_err(|e| element(&path, &e))?;
            let error = match on::verify_session_log(log, certs_for, &judge.verifier) {
                Ok(_) => None,
                Err(e) if e.code == "encoding" => return Err(element(&path, &e)),
                Err(e) => Some(e.message),
            };
            plan.logs.push((h, log.clone(), error));
        }
        for (i, f) in lists["files"].iter().enumerate() {
            let o = f.as_object().filter(|o| o.len() == 2);
            let (sha, fid) = o.map(|o| (sv(o, "sha256").to_string(), sv(o, "file").to_string())).unwrap_or_default();
            if !hex_ok(&sha, 64) || !hex_ok(&fid, 32) || !self.files_ownnet_ok(&fid, &sha) {
                return bad(format!("files[{i}]: must name a finished own-network stream {{sha256, file}} of that SHA-256"));
            }
            plan.files.push((sha, fid));
        }
        Ok(plan)
    }

    /// 8.2: wraps deduplicated by `(to.device, blob)`, each signature judged by the sender's certificate (pending
    /// while the relay does not hold it); a forged wrap or a second blob for a taken device is refused.
    fn onr_keep_wrapset(&mut self, key: &str, ws: &Value, certs: &Certs, now: i64) -> (&'static str, Option<String>) {
        let o = ws.as_object().expect("a checked wrap set");
        let from = o.get("from").and_then(Value::as_object).cloned().unwrap_or_default();
        let cert = certs.find(sv(&from, "device"), sv(&from, "serial")).filter(|h| h.principal == sv(&from, "principal")).and_then(|h| CeCert::from_pem(&h.cert).ok());
        let sets = self.onr_part("wrapsets");
        let slot = sets.entry(key.to_string()).or_insert_with(|| {
            Value::Object(obj([("cid", o["cid"].clone()), ("from", o["from"].clone()), ("epoch", o["epoch"].clone()), ("wraps", Value::Array(Vec::new())), ("kept_at", Value::from(now))]))
        });
        let kept = slot.get_mut("wraps").and_then(Value::as_array_mut).expect("wraps");
        let incoming = o.get("wraps").and_then(Value::as_array).cloned().unwrap_or_default();
        let (mut refused, mut first) = (0usize, None);
        for (k, w) in incoming.iter().enumerate() {
            let w = w.as_object().expect("a checked wrap");
            let to = w.get("to").and_then(|t| t.get("device")).cloned();
            let ok = cert.as_ref().map(|c| wrap_sig_ok(c, w));
            if ok == Some(false) {
                refused += 1;
                first.get_or_insert(format!("wraps[{k}]: its signature does not verify against the sender's certificate"));
                continue;
            }
            let same_slot: Vec<&Value> = kept.iter().filter(|x| x.get("to").and_then(|t| t.get("device")).cloned() == to).collect();
            if same_slot.iter().any(|x| x.get("blob") == w.get("blob")) {
                continue;
            }
            if same_slot.iter().any(|x| x.get("ok") == Some(&Value::Bool(true))) {
                refused += 1;
                first.get_or_insert(format!("wraps[{k}]: a wrap for that device is already kept"));
                continue;
            }
            kept.push(Value::Object(with(w, obj([("ok", ok.map(Value::Bool).unwrap_or(Value::Null))]))));
        }
        if refused == incoming.len() {
            ("refused", first)
        } else {
            ("kept", None)
        }
    }

    /// FE-1p 4.4 on own-network items, so an upload takes no way around the sharing rules the live routes keep: an
    /// item of a direct message or a group chat other than a delete is refused with the words a live route gives (a
    /// direct message with no kept row: the join words, the other person joining; otherwise the read-only words over
    /// the sorted people). Call records are never checked. None: allowed.
    fn onr_sharing(&self, cid: &str, from: &str, to: &str, k: &str) -> Option<String> {
        if k == "delete" {
            return None;
        }
        match cd::cid_kind(cid) {
            Ok("dm") => {
                if self.dms.get(&conv(from, to)).is_none_or(Vec::is_empty) {
                    return self.sharing_join_refusal("dm", &[from.to_string()], to);
                }
                let mut pair = vec![from.to_string(), to.to_string()];
                pair.sort();
                self.read_only_words("dm", &pair)
            }
            Ok("ch") => {
                let ch = self.channel(&cid[3..])?;
                let mut members = members_of(Some(ch));
                members.sort();
                self.read_only_words(Self::sharing_kind(ch), &members)
            }
            _ => None,
        }
    }

    /// `onr_sharing` of an uploaded item (its kind read from its checked envelope).
    fn onr_item_sharing(&self, item: &Value) -> Option<String> {
        let o = item.as_object()?;
        let (cid, mid) = (sv(o, "cid"), sv(o, "id"));
        let from = o.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("");
        let k = cd::envelope_parts(&o["enc"], cid, mid, from).map(|p| p.msg.kind.clone()).unwrap_or_default();
        self.onr_sharing(cid, from, sv(o, "to"), &k)
    }

    /// A new item record (staged; its signature state set by the caller).
    fn onr_keep_item(&mut self, h: &str, item: &Value, who: &Identity, now: i64) {
        let o = item.as_object().expect("a checked item");
        let (cid, mid) = (sv(o, "cid"), sv(o, "id"));
        let from = o.get("from").cloned().unwrap_or(Value::Null);
        let from_p = from.get("principal").and_then(Value::as_str).unwrap_or("");
        let enc = &o["enc"];
        let parts = cd::envelope_parts(enc, cid, mid, from_p).expect("a checked envelope");
        let m = &parts.msg;
        let on = parts.on.as_ref().expect("an envelope v2");
        let files: Vec<Value> = o.get("files").and_then(Value::as_array).into_iter().flatten().filter_map(|f| f.get("sha256").cloned()).collect();
        let mut rec = obj([
            ("cid", Value::from(cid)),
            ("id", Value::from(mid)),
            ("h", Value::from(h)),
            ("from", from.clone()),
            ("key", Value::from(format!("{from_p}|{}|{}", m.from_d, on.oc))),
            ("d", Value::from(m.from_d.clone())),
            ("sr", Value::from(m.serial.clone())),
            ("e", Value::from(m.epoch)),
            ("c", Value::from(m.counter)),
            ("pe", Value::from(m.pe)),
            ("pc", Value::from(m.pc)),
            ("k", Value::from(m.kind.clone())),
            ("r", Value::from(m.ref_.clone())),
            ("s", Value::from(m.s)),
            ("t", Value::from(m.t.clone())),
            ("q", Value::from(m.q.clone())),
            ("a", Value::Bool(m.a)),
            ("net", Value::from(crate::codec::hex(&on.net))),
            ("cp", Value::from(crate::codec::hex(&on.cp))),
            ("oc", Value::from(on.oc)),
            ("files", Value::Array(files)),
            ("item", item.clone()),
            ("status", Value::from("staged")),
            ("verdict", Value::from("")),
            ("sig", Value::from("pending")),
            ("reserved", Value::Bool(false)),
            ("collision", Value::Bool(false)),
            ("received_at", Value::from(now)),
            ("uploaded_by", Value::Object(obj([("principal", Value::from(who.principal.clone())), ("device", Value::from(who.device.clone()))]))),
        ]);
        if let Some(to) = o.get("to") {
            rec.insert("to".into(), to.clone());
        }
        self.onr_part("items").insert(h.to_string(), Value::Object(rec));
    }

    /// 8.2: a signature-valid envelope reserves its item key and mid; a second one under either with another hash is
    /// a collision (both held, one already committed stays). The calls whose records changed.
    fn onr_reserve(&mut self, h: &str, now: i64) -> Vec<String> {
        let Some(rec) = self.onr_item(h) else { return Vec::new() };
        let (key, mid) = (sv(rec, "key").to_string(), sv(rec, "id").to_string());
        let other = {
            let by = |part: &str, k: &str| self.onr_view(part).and_then(|p| p.get(k)).and_then(Value::as_str).map(str::to_string);
            by("keys", key.as_str()).or_else(|| by("mids", mid.as_str())).filter(|o| o != h)
        };
        let Some(other) = other else {
            self.onr_part("keys").insert(key, Value::from(h));
            self.onr_part("mids").insert(mid, Value::from(h));
            if let Some(r) = self.onr_item_mut(h) {
                r.insert("reserved".into(), Value::Bool(true));
            }
            return Vec::new();
        };
        let mut changed = Vec::new();
        for x in [h, other.as_str()] {
            if let Some(r) = self.onr_item_mut(x) {
                r.insert("collision".into(), Value::Bool(true));
            }
        }
        changed.extend(self.onr_hold(h, "collision", now));
        if self.onr_item(&other).is_some_and(|r| sv(r, "status") != "committed") {
            changed.extend(self.onr_hold(&other, "collision", now));
        }
        changed
    }

    /// 8.7: the hold store's record of an item, with its evidence alongside.
    fn onr_hold_record(&self, rec: &Obj) -> Obj {
        let h = sv(rec, "h");
        let cid = sv(rec, "cid");
        let wkey = format!("{cid}|{}|{}", sv(rec, "d"), iv(rec, "e"));
        let mut hashes = Vec::new();
        let mut objects = Vec::new();
        for (rh, r) in self.onr_view("receipts").into_iter().flatten() {
            let listed = r.get("receipt").and_then(|x| x.get("items")).and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x.as_str() == Some(h)));
            if listed {
                hashes.push(Value::from(rh.clone()));
                objects.push(r.get("receipt").cloned().unwrap_or(Value::Null));
            }
        }
        let wrapset = self.onr_view("wrapsets").and_then(|w| w.get(&wkey)).cloned().unwrap_or(Value::Null);
        obj([
            ("cid", Value::from(cid)),
            ("id", rec.get("id").cloned().unwrap_or(Value::Null)),
            ("enc", rec.get("item").and_then(|i| i.get("enc")).cloned().unwrap_or(Value::Null)),
            ("wrapset_key", Value::from(wkey)),
            ("files", rec.get("files").cloned().unwrap_or(Value::Array(Vec::new()))),
            ("ownnet", Value::Object(ownnet_of(rec))),
            ("receipts", Value::Array(hashes)),
            ("checkpoint", self.onr_checkpoint_object(sv(rec, "cp"))),
            ("wrapset", wrapset),
            ("receipt_objects", Value::Array(objects)),
        ])
    }

    /// 8.6: an item held with `verdict`: the hold store when a hold covers it, `ownnet_verdict` to its sender and the
    /// conversation. Its call when it is a call record.
    fn onr_hold(&mut self, h: &str, verdict: &str, now: i64) -> Option<String> {
        let rec = self.onr_item_mut(h)?;
        if sv(rec, "status") != "staged" {
            return None;
        }
        rec.insert("status".into(), Value::from("held"));
        rec.insert("verdict".into(), Value::from(verdict));
        rec.insert("done_at".into(), Value::from(now));
        let rec = rec.clone();
        let cid = sv(&rec, "cid").to_string();
        let people = self.onr_people(&rec);
        let record = self.onr_hold_record(&rec);
        self.pc_hold_items(&cid, "ownnet", &[record], None, Some(&people));
        let event = obj([("type", Value::from("ownnet_verdict")), ("cid", Value::from(cid.clone())), ("id", rec.get("id").cloned().unwrap_or(Value::Null)), ("verdict", Value::from(verdict)), ("at", Value::from(now))]);
        self.tell(&people, &event, None);
        self.dirty = true;
        log_info(&format!("ownnet_held cid={cid} h={h} verdict={verdict}"));
        cid.strip_prefix("rec:").map(str::to_string)
    }

    /// 8.9: the newest session log per `(by.device, net)` (by `left`, then size), every version under a hold;
    /// `N_TRIED_LATE` for failed joins the relay's records back.
    fn onr_keep_log(&mut self, h: &str, log: &Value, now: i64) {
        let by = log.get("by").and_then(Value::as_object).cloned().unwrap_or_default();
        let net = log.get("net").and_then(Value::as_str).unwrap_or("").to_string();
        let key = format!("{}|{net}", sv(&by, "device"));
        let size = pj::dumps(log).len() as i64;
        let left = log.get("left").and_then(cd::int_of).unwrap_or(0);
        let author = sv(&by, "principal").to_string();
        let old = self.onr_view("logs").and_then(|l| l.get(&key)).and_then(Value::as_object).cloned();
        let people = [author.clone()];
        let hold_cid = format!("ownnet-log:{net}");
        if let Some(old) = &old {
            if sv(old, "h") == h {
                return;
            }
            let old_left = old.get("log").and_then(|l| l.get("left")).and_then(cd::int_of).unwrap_or(0);
            if (old_left, iv(old, "size")) >= (left, size) {
                let kept = obj([("log", log.clone()), ("h", Value::from(h))]);
                self.pc_hold_items(&hold_cid, "log", &[kept], None, Some(&people));
                return;
            }
            self.pc_hold_items(&hold_cid, "log", std::slice::from_ref(old), None, Some(&people));
        }
        let told: HashSet<(String, i64)> = old
            .as_ref()
            .and_then(|o| o.get("log"))
            .and_then(|l| l.get("failed_joins"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|f| (f.get("call").and_then(Value::as_str).unwrap_or("").to_string(), f.get("at").and_then(cd::int_of).unwrap_or(0)))
            .collect();
        self.onr_part("logs").insert(key, Value::Object(obj([("log", log.clone()), ("h", Value::from(h)), ("size", Value::from(size)), ("kept_at", Value::from(now))])));
        for f in log.get("failed_joins").and_then(Value::as_array).into_iter().flatten() {
            let fact = (f.get("call").and_then(Value::as_str).unwrap_or("").to_string(), f.get("at").and_then(cd::int_of).unwrap_or(0));
            if !told.contains(&fact) {
                self.onr_tried_late(&author, &fact.0, fact.1, now);
            }
        }
    }

    /// 8.9, 10.14 `N_TRIED_LATE` to the call's host, only when the relay's own records show the author was invited
    /// to the call or took part in it.
    fn onr_tried_late(&mut self, author: &str, call: &str, at: i64, now: i64) {
        if !(self.onc_invited(call, author) || self.onr_participants(call).contains(author)) {
            return;
        }
        let host = self.onc_host(call);
        if host.is_empty() {
            return;
        }
        let name = self.onr_name(author);
        let event = obj([
            ("type", Value::from("notice")),
            ("call", Value::from(call)),
            ("code", Value::from("N_TRIED_LATE")),
            ("class", Value::from("log")),
            ("at", Value::from(now)),
            ("for", Value::from("host")),
            ("args", Value::Object(obj([("name", Value::from(name)), ("time", Value::from(at))]))),
        ]);
        self.tell(&[host], &event, None);
    }

    // ── the commit pass (8.5, 8.6) ──

    /// _onr_tick: a commit pass every PASS_EVERY_MS while serving.
    pub(super) fn onr_tick(&mut self, now_ms: i64) {
        let Some(Value::Object(o)) = self.ext.get("ownnet") else { return };
        if now_ms - o.get("pass_at").and_then(cd::int_of).unwrap_or(0) < PASS_EVERY_MS {
            return;
        }
        self.onr_store().insert("pass_at".into(), Value::from(now_ms));
        self.onr_pass(now_ms, BTreeSet::new());
    }

    /// Wraps and terms that waited for a certificate or a chain; items that waited for their sender's certificate.
    fn onr_settle(&mut self, certs: &Certs, judge: &Judge, certs_for: CertSource, now: i64) -> Vec<String> {
        // wraps
        let pending: Vec<String> = self.onr_view("wrapsets").into_iter().flatten().filter(|(_, s)| s.get("wraps").and_then(Value::as_array).is_some_and(|w| w.iter().any(|x| x.get("ok") == Some(&Value::Null)))).map(|(k, _)| k.clone()).collect();
        for key in pending {
            let Some(set) = self.onr_part("wrapsets").get_mut(&key).and_then(Value::as_object_mut) else { continue };
            let from = set.get("from").and_then(Value::as_object).cloned().unwrap_or_default();
            let Some(cert) = certs.find(sv(&from, "device"), sv(&from, "serial")).filter(|h| h.principal == sv(&from, "principal")).and_then(|h| CeCert::from_pem(&h.cert).ok()) else { continue };
            let wraps = set.get("wraps").and_then(Value::as_array).cloned().unwrap_or_default();
            let mut kept: Vec<Value> = Vec::with_capacity(wraps.len());
            for w in wraps {
                let mut w = w.as_object().cloned().unwrap_or_default();
                if w.get("ok") == Some(&Value::Null) {
                    if !wrap_sig_ok(&cert, &w) {
                        continue;
                    }
                    let to = w.get("to").and_then(|t| t.get("device")).cloned();
                    if kept.iter().any(|x| x.get("to").and_then(|t| t.get("device")).cloned() == to) {
                        continue;
                    }
                    w.insert("ok".into(), Value::Bool(true));
                }
                kept.push(Value::Object(w));
            }
            set.insert("wraps".into(), Value::Array(kept));
            self.dirty = true;
        }
        // terms
        let mut known = self.onr_known_terms();
        let waiting: Vec<(String, String, Value)> = self
            .onr_view("terms")
            .into_iter()
            .flatten()
            .filter_map(|(th, t)| t.as_object().filter(|t| sv(t, "state") == "pending").and_then(|t| t.get("term")).map(|t| (th.clone(), th.clone(), t.clone())))
            .collect();
        if !waiting.is_empty() {
            let seen = |call: &str| self.onc_seen_call(call);
            let (judged, _) = settle_terms(&mut known, waiting, &seen, certs_for, &judge.verifier);
            for (th, res) in judged {
                if let Some(t) = self.onr_part("terms").get_mut(&th).and_then(Value::as_object_mut) {
                    t.insert("state".into(), Value::from(if res.is_ok() { "valid" } else { "refused" }));
                }
                self.dirty = true;
            }
        }
        // items whose certificate was not held
        let pending: Vec<String> = self.onr_view("items").into_iter().flatten().filter(|(_, r)| r.get("status").and_then(Value::as_str) == Some("staged") && r.get("sig").and_then(Value::as_str) == Some("pending")).map(|(h, _)| h.clone()).collect();
        let mut changed = Vec::new();
        for h in pending {
            let Some(rec) = self.onr_item(&h).cloned() else { continue };
            let from_p = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
            match certs.find(sv(&rec, "d"), sv(&rec, "sr")).and_then(|c| CeCert::from_pem(&c.cert).ok()) {
                Some(cert) => {
                    let item = rec.get("item").cloned().unwrap_or(Value::Null);
                    let ok = cert.principal() == from_p && cert.device_id() == sv(&rec, "d") && cd::envelope_sig_ok(&item["enc"], sv(&rec, "cid"), sv(&rec, "id"), &from_p, &cert).unwrap_or(false);
                    if ok {
                        if let Some(r) = self.onr_item_mut(&h) {
                            r.insert("sig".into(), Value::from("ok"));
                        }
                        changed.extend(self.onr_reserve(&h, now));
                    } else {
                        changed.extend(self.onr_hold(&h, "signature", now));
                    }
                }
                None if now - iv(&rec, "received_at") >= STAGE_MAX_MS => changed.extend(self.onr_hold(&h, "certificate", now)),
                None => {}
            }
        }
        changed
    }

    /// One commit pass over every conversation with staged items. `changed`: calls whose records already changed.
    pub(super) fn onr_pass(&mut self, now: i64, mut changed: BTreeSet<String>) {
        if !self.ext.contains_key("ownnet") {
            return;
        }
        let certs = self.onr_certs();
        let judge = self.onr_judge(&certs, now);
        let certs_for = |p: &str, d: &str| certs.pems(p, d);
        changed.extend(self.onr_settle(&certs, &judge, &certs_for, now));
        let mut by_cid: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (h, r) in self.onr_view("items").into_iter().flatten() {
            let Some(r) = r.as_object() else { continue };
            if sv(r, "status") == "staged" && sv(r, "sig") == "ok" && r.get("reserved") == Some(&Value::Bool(true)) {
                by_cid.entry(sv(r, "cid").to_string()).or_default().push(h.clone());
            }
        }
        if by_cid.is_empty() && changed.is_empty() {
            return;
        }
        let cps = self.onr_checkpoints();
        let staged: HashSet<&String> = by_cid.values().flatten().collect();
        let mut seen_by: HashMap<String, Vec<ReceiptFact>> = HashMap::new();
        for (_, r) in self.onr_view("receipts").into_iter().flatten() {
            let Some(rc) = r.get("receipt").and_then(Value::as_object) else { continue };
            for h in rc.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if staged.contains(&h.to_string()) {
                    seen_by.entry(h.to_string()).or_default().push(ReceiptFact {
                        by_principal: rc.get("by").and_then(|b| b.get("principal")).and_then(Value::as_str).unwrap_or("").to_string(),
                        seen: iv(rc, "seen"),
                        cp_t: cps.get(sv(rc, "cp")).copied().flatten(),
                        kept_at: r.get("kept_at").and_then(cd::int_of).unwrap_or(0),
                        sig_ok: true,
                        revoked_at: 0,
                    });
                }
            }
        }
        let mut records: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (cid, hs) in by_cid {
            let mut candidates: Vec<(Staged, Interval, String)> = Vec::new();
            let mut holds: Vec<(String, &'static str)> = Vec::new();
            let first = self.onr_item(&hs[0]).cloned().unwrap_or_default();
            let keep_ms = self.onr_keep_ms(&first);
            let log = self.onr_group_log(&cid);
            for h in &hs {
                let Some(rec) = self.onr_item(h).cloned() else { continue };
                match self.onr_decide(&rec, &cps, seen_by.get(h).map(Vec::as_slice).unwrap_or(&[]), &certs, &judge, &certs_for, log.as_ref(), keep_ms, now) {
                    Decision::Wait => {}
                    Decision::Hold(v) => holds.push((h.clone(), v)),
                    Decision::Candidate(s, i) => candidates.push((s, i, h.clone())),
                }
            }
            for (h, v) in holds {
                changed.extend(self.onr_hold(&h, v, now));
            }
            if candidates.is_empty() {
                continue;
            }
            let (existing, ids) = self.onr_existing(&first);
            let staged: Vec<Staged> = candidates.iter().map(|(s, _, _)| s.clone()).collect();
            let pass = on::commit_pass(&existing, &ids, &staged, now);
            let by_mid: HashMap<&str, (&Interval, &String)> = candidates.iter().map(|(s, i, h)| (s.id.as_str(), (i, h))).collect();
            for mid in &pass.committed {
                let Some((interval, h)) = by_mid.get(mid.as_str()) else { continue };
                if let Some((call, row)) = self.onr_commit(h, interval, now) {
                    changed.insert(call.clone());
                    records.entry(call).or_default().push(row);
                }
            }
            for (mid, verdict) in &pass.held {
                if let Some((_, h)) = by_mid.get(mid.as_str()) {
                    changed.extend(self.onr_hold(h, verdict, now));
                }
            }
        }
        for (call, rows) in records {
            let people: Vec<String> = self.onr_participants(&call).into_iter().collect();
            self.tell(&people, &obj([("type", Value::from("call_record")), ("call", Value::from(call.clone())), ("rows", Value::Array(rows))]), None);
        }
        for call in changed {
            self.onc_records_changed(&call);
        }
        self.dirty = true;
    }

    /// The stored member log of a group chat `ch:<id>`, replayed by its rules (None for other conversations or a log
    /// that does not replay).
    fn onr_group_log(&mut self, cid: &str) -> Option<LogState> {
        let id = cid.strip_prefix("ch:")?;
        if self.channel(id).map(|c| pj::text_of(c, "kind")) != Some("group".to_string()) {
            return None;
        }
        let entries = self.ce_log(id).to_vec();
        LogState::from_value(cid, &serde_json::json!({ "entries": entries })).ok()
    }

    /// The conversation's rows: `(device, e, c)` of every envelope (rows and their events) and the row ids.
    fn onr_existing(&self, rec: &Obj) -> (HashSet<(String, i64, i64)>, HashSet<String>) {
        let (mut keys, mut ids) = (HashSet::new(), HashSet::new());
        let mut add = |row: &Obj| {
            ids.insert(sv(row, "id").to_string());
            let envs = std::iter::once(row.get("enc")).chain(row.get("events").and_then(Value::as_array).into_iter().flatten().map(|e| e.get("enc")));
            for enc in envs.flatten().filter_map(Value::as_object) {
                keys.insert((sv(enc, "d").to_string(), iv(enc, "e"), iv(enc, "c")));
            }
        };
        let cid = sv(rec, "cid");
        match cd::cid_kind(cid) {
            Ok("dm") => {
                let from = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("");
                self.dms.get(&conv(from, sv(rec, "to"))).into_iter().flatten().for_each(&mut add);
            }
            Ok("ch") => self.channel_msgs.get(&cid[3..]).into_iter().flatten().for_each(&mut add),
            _ => self.onr_view("rec").and_then(|r| r.get(&cid[4..])).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).for_each(&mut add),
        }
        (keys, ids)
    }

    /// 8.6 for one staged, reserved item.
    #[allow(clippy::too_many_arguments)]
    fn onr_decide(&mut self, rec: &Obj, cps: &HashMap<String, Option<i64>>, receipts: &[ReceiptFact], certs: &Certs, judge: &Judge, certs_for: CertSource, log: Option<&LogState>, keep_ms: i64, now: i64) -> Decision {
        let received = iv(rec, "received_at");
        let aged = now - received >= STAGE_MAX_MS;
        if !aged && rec.get("judged_at").and_then(cd::int_of).is_some_and(|t| now - t < REJUDGE_MS) {
            return Decision::Wait;
        }
        let cid = sv(rec, "cid");
        let kind = cd::cid_kind(cid).unwrap_or("");
        let from_p = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
        let from_d = sv(rec, "d").to_string();
        let lo = cps.get(sv(rec, "cp")).copied().flatten();
        let (sender, crl_fresh) = judge.sender(&from_p, certs.find(&from_d, sv(rec, "sr")), lo.unwrap_or(received));
        let mut people: Vec<String> = receipts.iter().map(|r| r.by_principal.clone()).collect();
        people.push(from_p.clone());
        let mut members: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
        match kind {
            "dm" => {
                for p in [from_p.as_str(), sv(rec, "to")] {
                    members.insert(p.to_string(), vec![(0, 0)]);
                }
            }
            "ch" => {
                if let Some(log) = log {
                    for p in people {
                        members.insert(p.clone(), log.member_intervals(&p));
                    }
                }
            }
            _ => {
                let call = &cid[4..];
                let roster = self.onc_roster(call);
                let terms: Vec<TermFact> = self
                    .onr_terms_of(call)
                    .iter()
                    .map(|t| TermFact {
                        by_principal: t.get("by").and_then(|b| b.get("principal")).and_then(Value::as_str).unwrap_or("").to_string(),
                        members: t.get("members").and_then(Value::as_array).into_iter().flatten().filter_map(|m| m.get(0).and_then(Value::as_str)).map(str::to_string).collect(),
                    })
                    .collect();
                let corroborating = self.onr_call_receipts(cid);
                for p in people {
                    if on::is_participant(&p, &roster, &terms, &[], &corroborating) {
                        members.insert(p, vec![(0, 0)]);
                    }
                }
            }
        }
        let mut facts = IntervalFacts {
            s: iv(rec, "s"),
            checkpoint_t: lo,
            received_at: received,
            receipts: receipts.to_vec(),
            sender,
            member_intervals: members,
            sig_ok: true,
            require_crl: judge.require_crl,
            crl_fresh,
            wraps_ok: true,
            archive_ok: true,
            anchor_ok: true,
            orphan: false,
            collision: false,
            retention_ms: keep_ms,
            now_ms: now,
        };
        let first = on::interval_verdict(&facts);
        let (ilo, ihi) = (first.lo, first.hi);
        let wkey = format!("{cid}|{from_d}|{}", iv(rec, "e"));
        let wraps: Vec<Obj> = self.onr_view("wrapsets").and_then(|w| w.get(&wkey)).and_then(|s| s.get("wraps")).and_then(Value::as_array).into_iter().flatten().filter(|w| w.get("ok") == Some(&Value::Bool(true))).filter_map(Value::as_object).cloned().collect();
        let has_wrapset = !wraps.is_empty();
        if has_wrapset {
            facts.wraps_ok = wraps_ok(kind, (from_p.as_str(), from_d.as_str()), &wraps, ilo, ihi);
            facts.archive_ok = self.onr_archive_ok(rec, &wraps, ilo, log);
        }
        let mut anchor_wait = false;
        if kind == "rec" && LOG_KINDS.contains(&sv(rec, "k")) {
            match self.onr_anchor(&cid[4..], (from_p.as_str(), from_d.as_str()), ilo, ihi, certs_for, &judge.verifier) {
                Some(room) => {
                    if let Some(r) = self.onr_item_mut(sv(rec, "h")) {
                        r.insert("room".into(), Value::from(room));
                    }
                }
                None => {
                    facts.anchor_ok = false;
                    anchor_wait = !aged;
                }
            }
        }
        let interval = on::interval_verdict(&facts);
        match interval.verdict {
            "accepted" | "expired" => {}
            "revocation_unknown" if !aged => {
                if let Some(r) = self.onr_item_mut(sv(rec, "h")) {
                    r.insert("judged_at".into(), Value::from(now));
                }
                return Decision::Wait;
            }
            "member" if kind == "rec" && !aged => return Decision::Wait,
            "anchor" if anchor_wait => return Decision::Wait,
            v => return Decision::Hold(v),
        }
        let count = facts.receipts.iter().filter(|r| honest(r, &from_p, &facts.member_intervals, interval.lo)).count();
        let files_ok = rec.get("files").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).all(|s| self.onr_view("files").is_some_and(|f| f.contains_key(s)));
        let staged = Staged {
            id: sv(rec, "id").to_string(),
            device: from_d,
            e: iv(rec, "e"),
            c: iv(rec, "c"),
            pe: iv(rec, "pe"),
            pc: iv(rec, "pc"),
            k: sv(rec, "k").to_string(),
            r: sv(rec, "r").to_string(),
            q: sv(rec, "q").to_string(),
            t: sv(rec, "t").to_string(),
            staged_at: received,
            lo: interval.lo,
            s: iv(rec, "s"),
            receipts: count,
            files_ok,
            wrapset: has_wrapset,
        };
        Decision::Candidate(staged, interval)
    }

    /// 9.5 (4): `(receipt signer, item sender)` of the stored receipts listing an item of this call record.
    fn onr_call_receipts(&self, cid: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (_, r) in self.onr_view("receipts").into_iter().flatten() {
            let Some(rc) = r.get("receipt").and_then(Value::as_object) else { continue };
            let by = rc.get("by").and_then(|b| b.get("principal")).and_then(Value::as_str).unwrap_or("");
            for h in rc.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if let Some(item) = self.onr_item(h).filter(|i| sv(i, "cid") == cid) {
                    let sender = item.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("");
                    out.push((by.to_string(), sender.to_string()));
                }
            }
        }
        out
    }

    /// 9.3 on the relay: the room of a valid term of the call whose anchor is the sender and whose tenure covers
    /// `[lo, hi]`. The relay cannot read a record's `th` (it is inside the ciphertext), so every such term is tried.
    fn onr_anchor(&self, call: &str, from: (&str, &str), lo: i64, hi: i64, certs_for: CertSource, verifier: &Verifier) -> Option<String> {
        let terms = self.onr_terms_of(call);
        let seen = self.onc_seen_call(call);
        for t in &terms {
            let anchor = t.get("anchor");
            if anchor.and_then(|a| a.get("principal")).and_then(Value::as_str) != Some(from.0) || anchor.and_then(|a| a.get("device")).and_then(Value::as_str) != Some(from.1) {
                continue;
            }
            let Ok(th) = on::term_hash(t) else { continue };
            if on::privileged_ok(from, &th, &terms, lo, hi, certs_for, verifier, seen) {
                return t.get("room").and_then(Value::as_str).map(str::to_string);
            }
        }
        None
    }

    /// 8.6 #9: sealed for the organization's archive. DM: every policy in force at `lo` covering either person is in
    /// `pols` and its archive device has a wrap. Group: every archive member of the log at `lo` has a wrap, and the
    /// sender's organization's policy in force at `lo` names no archive the log lacks.
    fn onr_archive_ok(&mut self, rec: &Obj, wraps: &[Obj], lo: i64, log: Option<&LogState>) -> bool {
        let tos: HashSet<&str> = wraps.iter().filter_map(|w| w.get("to").and_then(|t| t.get("device")).and_then(Value::as_str)).collect();
        let in_force = |p: &Obj| iv(p, "issued") * 1000 - SKEW_MS <= lo && lo < iv(p, "expires") * 1000;
        let archive_of = |p: &Obj| p.get("archive").and_then(Value::as_object).map(|a| (sv(a, "principal").to_string(), sv(a, "device").to_string()));
        let policies: Vec<(String, Obj)> = match self.pc_store() {
            Some(store) => store.newest.values().map(|v| (v.hash.clone(), v.policy.clone())).collect(),
            None => Vec::new(),
        };
        let from_p = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("");
        match cd::cid_kind(sv(rec, "cid")) {
            Ok("dm") => {
                let pols: Vec<&str> = wraps.first().and_then(|w| w.get("pols")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                policies.iter().filter(|(_, p)| in_force(p) && (op::covers(p, from_p) || op::covers(p, sv(rec, "to")))).all(|(h, p)| pols.contains(&h.as_str()) && archive_of(p).map_or(true, |(_, d)| tos.contains(d.as_str())))
            }
            Ok("ch") => {
                let Some(log) = log else { return true };
                let member_at_lo = |p: &str| in_intervals(&log.member_intervals(p), lo);
                for (archive, h) in &log.archives {
                    if !member_at_lo(archive.as_str()) {
                        continue;
                    }
                    let policy = self.pc_store().and_then(|s| s.get_sha256(h)).and_then(|w| w.get("policy")).and_then(Value::as_object).cloned();
                    if !policy.and_then(|p| archive_of(&p)).is_some_and(|(_, d)| tos.contains(d.as_str())) {
                        return false;
                    }
                }
                policies.iter().filter(|(_, p)| in_force(p) && op::covers(p, from_p)).all(|(_, p)| archive_of(p).map_or(true, |(a, _)| member_at_lo(a.as_str())))
            }
            _ => true,
        }
    }

    /// 8.5, 8.8: append an accepted item to its conversation (a row, an event on its target, or the placeholder of an
    /// expired one) and tell it there. `(call, row)` of a call record.
    fn onr_commit(&mut self, h: &str, interval: &Interval, now: i64) -> Option<(String, Value)> {
        let rec = self.onr_item(h)?.clone();
        // FE-1p 4.4: checked again at commit (a policy may have changed since the upload): a refused item is closed
        // with its words and its envelope dropped; nothing is appended or told
        let to = sv(&rec, "to").to_string();
        let from = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(words) = self.onr_sharing(sv(&rec, "cid"), &from, &to, sv(&rec, "k")) {
            if let Some(r) = self.onr_item_mut(h) {
                r.insert("status".into(), Value::from("refused"));
                r.insert("verdict".into(), Value::from(SHARING_VERDICT));
                r.insert("error".into(), Value::from(words));
                r.insert("done_at".into(), Value::from(now));
                r.shift_remove("item");
            }
            self.dirty = true;
            log_info(&format!("ownnet_refused cid={} h={h} verdict={SHARING_VERDICT}", sv(&rec, "cid")));
            return None;
        }
        let mut own = rec.clone();
        own.insert("lo".into(), Value::from(interval.lo));
        own.insert("hi".into(), Value::from(interval.hi));
        own.insert("verdict".into(), Value::from(interval.verdict));
        let ownnet = Value::Object(ownnet_of(&own));
        let record = self.onr_hold_record(&own);
        let people = self.onr_people(&rec);
        let (cid, mid, k) = (sv(&rec, "cid").to_string(), sv(&rec, "id").to_string(), sv(&rec, "k").to_string());
        let from_p = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
        let to = sv(&rec, "to").to_string();
        let enc = rec.get("item").and_then(|i| i.get("enc")).cloned().unwrap_or(Value::Null);
        let expired = interval.verdict == "expired";
        let now_s = now as f64 / 1000.0;
        let kind = cd::cid_kind(&cid).unwrap_or("").to_string();
        if !expired {
            self.onr_publish_wraps(&format!("{cid}|{}|{}", sv(&rec, "d"), iv(&rec, "e")));
        }
        let event = on::EVENT_KINDS.contains(&k.as_str());
        let mut out = None;
        if event {
            if !expired {
                let ev = obj([("id", Value::from(mid.clone())), ("from", Value::from(from_p.clone())), ("ts", f(now_s)), ("rts", Value::from(now)), ("enc", enc), ("ownnet", ownnet.clone())]);
                out = self.onr_event(&rec, &kind, ev, now);
            }
        } else {
            let mut row = match kind.as_str() {
                "dm" => obj([
                    ("id", Value::from(mid.clone())),
                    ("from", Value::from(from_p.clone())),
                    ("from_name", Value::from(self.onr_name(&from_p))),
                    ("from_org", self.effective_org(&from_p)),
                    ("to", Value::from(to.clone())),
                    ("to_name", Value::from(self.onr_name(&to))),
                ]),
                "ch" => obj([
                    ("id", Value::from(mid.clone())),
                    ("from", Value::from(from_p.clone())),
                    ("from_name", Value::from(self.onr_name(&from_p))),
                    ("from_org", self.effective_org(&from_p)),
                    ("channel", Value::from(cid[3..].to_string())),
                ]),
                _ => obj([
                    ("id", Value::from(mid.clone())),
                    ("call", Value::from(cid[4..].to_string())),
                    ("from", Value::from(from_p.clone())),
                    ("from_device", Value::from(sv(&rec, "d"))),
                    ("from_name", Value::from(self.onr_name(&from_p))),
                ]),
            };
            let mut ts = now_s;
            let mut rts = now;
            if kind == "ch" {
                ts = ts.max(self.last_ts(&cid[3..]) + 1e-6);
            }
            if kind == "rec" {
                let last = self.onr_view("rec").and_then(|r| r.get(&cid[4..])).and_then(Value::as_array).and_then(|l| l.last()).and_then(|r| r.get("rts")).and_then(cd::int_of).unwrap_or(0);
                rts = rts.max(last + 1);
            }
            row.insert("ts".into(), f(ts));
            row.insert("rts".into(), Value::from(rts));
            if expired {
                row.insert("expired".into(), Value::Bool(true));
            } else {
                row.insert("enc".into(), enc);
            }
            row.insert("events".into(), Value::Array(Vec::new()));
            if !expired {
                let (t, q) = (sv(&rec, "t").to_string(), sv(&rec, "q").to_string());
                if !t.is_empty() {
                    row.insert("thread".into(), Value::from(t));
                }
                if !q.is_empty() {
                    row.insert("reply_to".into(), Value::from(q));
                }
                if rec.get("a") == Some(&Value::Bool(true)) {
                    row.insert("also_channel".into(), Value::Bool(true));
                }
                let place = match kind.as_str() {
                    "dm" => {
                        let mut pair = [from_p.clone(), to.clone()];
                        pair.sort();
                        Some(obj([("scope", Value::from("dm")), ("with", Value::from(to.clone())), ("pair", Value::Array(pair.into_iter().map(Value::from).collect()))]))
                    }
                    "ch" => Some(obj([("scope", Value::from("channel")), ("channel", Value::from(cid[3..].to_string()))])),
                    _ => None,
                };
                if let Some(place) = place {
                    let mut files = Vec::new();
                    for sha in rec.get("files").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        let fid = self.onr_view("files").and_then(|m| m.get(sha)).and_then(|x| x.get("file")).and_then(Value::as_str).map(str::to_string);
                        if let Some(file) = fid.and_then(|fid| self.files_ownnet_attach(&fid, sha, &place, &mid, now_s)) {
                            files.push(Value::Object(file));
                        }
                    }
                    if !files.is_empty() {
                        row.insert("files".into(), Value::Array(files));
                    }
                }
            }
            row.insert("ownnet".into(), ownnet);
            out = self.onr_append(&kind, &cid, &from_p, &to, row);
        }
        if let Some(r) = self.onr_item_mut(h) {
            r.insert("status".into(), Value::from("committed"));
            r.insert("verdict".into(), Value::from(interval.verdict));
            r.insert("lo".into(), Value::from(interval.lo));
            r.insert("hi".into(), Value::from(interval.hi));
            r.insert("done_at".into(), Value::from(now));
            r.shift_remove("item");
        }
        self.pc_hold_items(&cid, "ownnet", &[record], None, Some(&people));
        log_info(&format!("ownnet_committed cid={cid} h={h} verdict={}", interval.verdict));
        out
    }

    /// 8.8: the sender's wraps of a committed item's epoch kept as CE-1 wraps (each recipient hears `chat_keys`),
    /// once.
    fn onr_publish_wraps(&mut self, key: &str) {
        let Some(set) = self.onr_part("wrapsets").get_mut(key).and_then(Value::as_object_mut) else { return };
        let mut fresh: Vec<Obj> = Vec::new();
        for w in set.get_mut("wraps").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(o) = w.as_object_mut() else { continue };
            if o.get("ok") == Some(&Value::Bool(true)) && !o.contains_key("published") {
                let mut wire = o.clone();
                wire.shift_remove("ok");
                fresh.push(wire);
                o.insert("published".into(), Value::Bool(true));
            }
        }
        if !fresh.is_empty() {
            self.ce_keep_wraps(&fresh);
        }
    }

    /// A new row in its conversation, told as the live routes tell it (`dm`, `channel_message`); a call record's row
    /// goes to the call record store and is returned for the pass's `call_record` event.
    fn onr_append(&mut self, kind: &str, cid: &str, from: &str, to: &str, row: Obj) -> Option<(String, Value)> {
        match kind {
            "dm" => {
                let msgs = self.dms.entry(conv(from, to)).or_default();
                msgs.push(row.clone());
                let t = pj::text_of(&row, "thread");
                if !t.is_empty() {
                    channels::recount(msgs, &t);
                }
                if msgs.len() > DM_KEEP {
                    let cut = msgs.len() - DM_KEEP;
                    msgs.drain(..cut);
                }
                let told = with(&row, obj([("type", Value::from("dm"))]));
                self.tell(&[to.to_string(), from.to_string()], &told, None);
                self.pc_tell_archives(from, to, &told);
                None
            }
            "ch" => {
                let id = &cid[3..];
                let ts = row.get("ts").cloned().unwrap_or(Value::Null);
                let msgs = self.channel_msgs.entry(id.to_string()).or_default();
                msgs.push(row.clone());
                let t = pj::text_of(&row, "thread");
                if !t.is_empty() {
                    channels::recount(msgs, &t);
                }
                if msgs.len() > channels::CHANNEL_KEEP {
                    let cut = msgs.len() - channels::CHANNEL_KEEP;
                    msgs.drain(..cut);
                }
                if self.channels.contains_key(id) {
                    self.channel_mut(id).insert("last".into(), ts);
                }
                let members = members_of(self.channel(id));
                self.tell(&members, &obj([("type", Value::from("channel_message")), ("message", Value::Object(row))]), None);
                None
            }
            _ => {
                let call = cid[4..].to_string();
                let rec = self.onr_part("rec");
                let rows = rec.entry(call.clone()).or_insert_with(|| Value::Array(Vec::new()));
                if !rows.is_array() {
                    *rows = Value::Array(Vec::new());
                }
                rows.as_array_mut().expect("record rows").push(Value::Object(row.clone()));
                Some((call, Value::Object(row)))
            }
        }
    }

    /// An edit, delete or event kept on its target row and told as `chat_event` (a call record's target row goes out
    /// again as a `call_record` row).
    fn onr_event(&mut self, rec: &Obj, kind: &str, ev: Obj, now: i64) -> Option<(String, Value)> {
        let cid = sv(rec, "cid").to_string();
        let from = rec.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str).unwrap_or("").to_string();
        let to = sv(rec, "to").to_string();
        let (target, k) = (sv(rec, "r").to_string(), sv(rec, "k").to_string());
        let now_s = now as f64 / 1000.0;
        let list: &mut Vec<Obj> = match kind {
            "dm" => self.dms.get_mut(&conv(&from, &to))?,
            "ch" => self.channel_msgs.get_mut(&cid[3..])?,
            _ => {
                let rows = self.onr_part("rec").get_mut(&cid[4..])?.as_array_mut()?;
                let row = rows.iter_mut().filter_map(Value::as_object_mut).find(|r| sv(r, "id") == target)?;
                push_event(row, &ev);
                if k == "delete" {
                    row.shift_remove("enc");
                    row.insert("deleted".into(), f(now_s));
                    row.insert("events".into(), Value::Array(vec![Value::Object(ev)]));
                }
                return Some((cid[4..].to_string(), Value::Object(row.clone())));
            }
        };
        let i = list.iter().position(|m| sv(m, "id") == target)?;
        let held = (k == "delete").then(|| list[i].clone());
        push_event(&mut list[i], &ev);
        let mut told = obj([("type", Value::from("chat_event")), ("scope", Value::from(if kind == "dm" { "dm" } else { "channel" })), ("id", Value::from(target)), ("event", Value::Object(ev.clone()))]);
        if k == "delete" {
            tombstone(list, i, now_s);
            list[i].shift_remove("enc");
            list[i].insert("events".into(), Value::Array(vec![Value::Object(ev)]));
            told.insert("deleted".into(), f(now_s));
        } else if k == "edit" {
            list[i].insert("edited".into(), f(now_s));
        }
        let who = Identity { principal: from.clone(), ..Default::default() };
        let c = if kind == "dm" { Conv::Dm(to.clone()) } else { Conv::Channel(cid[3..].to_string()) };
        if let Some(target) = held {
            match &c {
                Conv::Channel(id) => self.pc_hold_deleted(&from, "", Some(id), &target),
                _ => self.pc_hold_deleted(&from, &to, None, &target),
            }
        }
        Hub::tell_conversation(self, &who, &c, &told);
        None
    }

    // ── retention (8.7, 8.9, 9.5) ──

    /// _onr_prune: items done (committed or held) past their conversation's retention (held ones to the hold store
    /// when a hold covers them), evidence and session logs after 400 days, call records by retention `call` (a hold
    /// on a person keeps the rows they sent), the upload rate book.
    pub(super) fn onr_prune(&mut self, now: f64) {
        if !self.ext.contains_key("ownnet") {
            return;
        }
        let now_ms = (now * 1000.0) as i64;
        let done: Vec<(String, Obj)> = self.onr_view("items").into_iter().flatten().filter_map(|(h, r)| r.as_object().filter(|r| sv(r, "status") != "staged").map(|r| (h.clone(), r.clone()))).collect();
        let mut keep: HashMap<String, i64> = HashMap::new();
        for (h, rec) in done {
            let cid = sv(&rec, "cid").to_string();
            let keep_ms = match keep.get(&cid) {
                Some(k) => *k,
                None => {
                    let k = self.onr_keep_ms(&rec);
                    keep.insert(cid.clone(), k);
                    k
                }
            };
            if iv(&rec, "done_at") + keep_ms >= now_ms {
                continue;
            }
            if sv(&rec, "status") == "held" {
                let people = self.onr_people(&rec);
                let record = self.onr_hold_record(&rec);
                self.pc_hold_items(&cid, "ownnet", &[record], None, Some(&people));
            }
            self.onr_part("items").shift_remove(&h);
            for part in ["keys", "mids"] {
                self.onr_part(part).retain(|_, v| v.as_str() != Some(h.as_str()));
            }
        }
        for part in ["receipts", "checkpoints", "terms", "logs", "files"] {
            self.onr_part(part).retain(|_, v| v.get("kept_at").and_then(cd::int_of).unwrap_or(0) + KEEP_MS >= now_ms);
        }
        let calls: Vec<String> = self.onr_part("rec").keys().cloned().collect();
        for call in calls {
            let cid = format!("rec:{call}");
            let keep_ms = self.onr_keep_ms(&obj([("cid", Value::from(cid.clone()))]));
            let rows: Vec<Value> = self.onr_part("rec").get_mut(&call).and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default();
            let (kept, gone): (Vec<Value>, Vec<Value>) = rows.into_iter().partition(|r| r.get("rts").and_then(cd::int_of).unwrap_or(0) + keep_ms >= now_ms);
            if !gone.is_empty() {
                let rows: Vec<Obj> = gone.into_iter().filter_map(|r| r.as_object().cloned()).collect();
                let mut senders: Vec<String> = rows.iter().map(|r| sv(r, "from").to_string()).collect();
                senders.sort();
                senders.dedup();
                self.pc_hold_items(&cid, "row", &rows, None, Some(&senders));
            }
            if kept.is_empty() {
                self.onr_part("rec").shift_remove(&call);
            } else {
                self.onr_part("rec").insert(call, Value::Array(kept));
            }
        }
        for hits in self.onr_part("rate").values_mut() {
            if let Some(list) = hits.as_array_mut() {
                list.retain(|t| cd::int_of(t).is_some_and(|t| now_ms - t < 60_000));
            }
        }
        self.onr_part("rate").retain(|_, v| v.as_array().is_some_and(|l| !l.is_empty()));
        self.dirty = true;
    }
}

/// 8.8: a row's `ownnet` from its item record.
fn ownnet_of(rec: &Obj) -> Obj {
    let received = iv(rec, "received_at");
    obj([
        ("net", rec.get("net").cloned().unwrap_or(Value::Null)),
        ("device_ts", Value::from(iv(rec, "s"))),
        ("lo", Value::from(iv(rec, "lo"))),
        ("hi", Value::from(rec.get("hi").and_then(cd::int_of).unwrap_or(received))),
        ("received_at", Value::from(received)),
        ("uploaded_by", rec.get("uploaded_by").cloned().unwrap_or(Value::Null)),
        ("verdict", rec.get("verdict").cloned().unwrap_or(Value::Null)),
    ])
}

fn kept_or_refused(h: &str, error: &Option<String>) -> Obj {
    match error {
        None => obj([("h", Value::from(h)), ("status", Value::from("kept"))]),
        Some(e) => obj([("h", Value::from(h)), ("status", Value::from("refused")), ("error", Value::from(e.clone()))]),
    }
}

fn push_event(target: &mut Obj, ev: &Obj) {
    let events = target.entry("events").or_insert_with(|| Value::Array(Vec::new()));
    if !events.is_array() {
        *events = Value::Array(Vec::new());
    }
    let events = events.as_array_mut().expect("events");
    if !events.iter().any(|e| e.get("id") == ev.get("id")) {
        events.push(Value::Object(ev.clone()));
    }
}

/// 8.6 #8: the sender's wraps of the epoch: timed inside `[lo - SKEW_MS, hi + SKEW_MS]`, one `members` equal to the
/// set hash of the sender device plus every recipient, and on `dm:` one `pols`.
fn wraps_ok(kind: &str, sender: (&str, &str), wraps: &[Obj], lo: i64, hi: i64) -> bool {
    let Some(first) = wraps.first() else { return false };
    let mut set: Vec<cd::Pd> = vec![(sender.0.to_string(), sender.1.to_string())];
    for w in wraps {
        let ts = iv(w, "ts");
        if ts < lo - SKEW_MS || ts > hi + SKEW_MS || w.get("members") != first.get("members") || (kind == "dm" && w.get("pols") != first.get("pols")) {
            return false;
        }
        let to = w.get("to").and_then(Value::as_object);
        set.push((to.map(|t| sv(t, "principal")).unwrap_or("").to_string(), to.map(|t| sv(t, "device")).unwrap_or("").to_string()));
    }
    cd::set_hash(&set).is_ok_and(|h| crate::codec::hex(&h) == sv(first, "members"))
}

impl Hub {
    /// `POST /v1/chat/ownnet/upload` (8.1 to 8.3): `{ok, received_at, items, wrapsets, receipts, checkpoints, terms,
    /// logs, missing_files}`.
    pub fn onr_upload(&self, who: &Identity, session: &str, body: &Obj) -> R<Obj> {
        let mut st = self.st.lock();
        let r = st.onr_upload_at(who, session, body, now_ms());
        drop(st);
        self.wake();
        let out = r?;
        let n = |k: &str| out.get(k).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        log_info(&format!("ownnet_upload principal={} device={} items={} wrapsets={} receipts={} checkpoints={} terms={} logs={}", who.principal, who.device, n("items"), n("wrapsets"), n("receipts"), n("checkpoints"), n("terms"), n("logs")));
        Ok(out)
    }

    /// `GET /v1/calls/record?call=&after=&limit=` (9.5): `{rows, next}` after `rts` `after`, for the call's
    /// participants and the archives whose org policy covers one of them; others 403.
    pub fn onr_calls_record(&self, who: &Identity, session: &str, call: &str, after: &str, limit: &str) -> R<Obj> {
        if !hex_ok(call, 32) {
            return bad("call must be a call id (32 hex)");
        }
        let after = m::number(Some(&Value::from(after)), "after")?.trunc() as i64;
        let limit = m::number(Some(&Value::from(limit)), "limit")?.trunc() as i64;
        if !(1..=RECORD_LIMIT).contains(&limit) {
            return bad(format!("limit must be 1 to {RECORD_LIMIT}"));
        }
        let mut st = self.st.lock();
        st.session(session, who)?;
        let people = st.onr_participants(call);
        let reader = (people.contains(&who.principal) && !who.is_service())
            || (who.kind == "archive" && st.pc_current().iter().any(|p| op::names_service(p, "archive", &who.principal, &who.device) && people.iter().any(|x| op::covers(p, x))));
        if !reader {
            return forbidden(RECORD_DENIED);
        }
        let rows: Vec<Value> = st.onr_view("rec").and_then(|r| r.get(call)).and_then(Value::as_array).into_iter().flatten().filter(|r| r.get("rts").and_then(cd::int_of).unwrap_or(0) > after).take(limit as usize).cloned().collect();
        let next = rows.last().and_then(|r| r.get("rts")).and_then(cd::int_of).unwrap_or(after);
        Ok(obj([("rows", Value::Array(rows)), ("next", Value::from(next))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::LazyLock;

    /// The SC-1c vectors' world: the CA, the devices, their keys and certificates, and a holder-uploaded DM item.
    static V: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../tests/ownnet_v1.json")).expect("the SC-1c vectors"));
    const ANN_D: &str = "a1a1a1a1a1a1a1a1";
    const BEN_D: &str = "b1b1b1b1b1b1b1b1";
    /// The time of the checkpoint the item names (before its signed time).
    const CP_T: i64 = 1794001740000;

    fn person(p: &str, device: &str, serial: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), serial: serial.into(), kind: "person".into(), ..Default::default() }
    }

    fn ann() -> Identity {
        person("ann@acme.test", ANN_D, "1a1")
    }

    fn ben() -> Identity {
        person("ben@acme.test", BEN_D, "1b1")
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Err(E::Forbidden(m)) => format!("403 {m}"),
            Err(E::Bad(m)) => format!("400 {m}"),
            Err(E::Status(s, m, _)) => format!("{s} {m}"),
            Err(e) => format!("other {}", e.message()),
            Ok(_) => "ok".into(),
        }
    }

    fn sid(h: &Hub, who: &Identity) -> String {
        h.hello(who, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string()
    }

    fn case() -> &'static Value {
        V["item"].as_array().unwrap().iter().find(|c| c["name"] == "holder_upload_by_recipient").expect("the holder upload case")
    }

    fn item() -> Value {
        case()["item"].clone()
    }

    fn h_of(item: &Value) -> String {
        cd::item_hash(&item["enc"]).unwrap()
    }

    /// A relay holding the vectors' CA, ann's and ben's certificates (as chat key bundles), the item's checkpoint as
    /// verified, and ann's first envelope of epoch 7 (the item's predecessor) in their DM.
    fn hub() -> Hub {
        let h = Hub::new(None, &["ops@acme.test".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()));
        let ca = std::env::temp_dir().join(format!("lucid-onr-ca-{}.pem", pj::token_hex(6)));
        std::fs::write(&ca, V["ca"].as_str().unwrap()).unwrap();
        h.pc_configure(&m::Settings { client_ca: ca.display().to_string(), ..m::Settings::default() });
        let mut st = h.st.lock();
        for c in case()["certs"].as_array().unwrap() {
            let device = c["device"].as_str().unwrap();
            let principal = if device == ANN_D { "ann@acme.test" } else { "ben@acme.test" };
            let bundle = json!({"principal": principal, "device": device, "serial": c["serial"], "cert": c["cert"], "chain": ""});
            obj_mut(st.ce_part("bundles"), principal).insert(device.into(), json!([bundle]));
        }
        let cp = item()["enc"]["on"]["cp"].as_str().unwrap().to_string();
        st.onr_part("checkpoints").insert(cp, json!({"checkpoint": {}, "t": CP_T, "ok": true, "kept_at": CP_T}));
        let first = obj([("id", json!("0123456789abcdef0123456789abcdef")), ("from", json!("ann@acme.test")), ("to", json!("ben@acme.test")), ("ts", json!(1.0)), ("enc", json!({"d": ANN_D, "e": 7, "c": 1})), ("events", json!([]))]);
        st.dms.entry(conv("ann@acme.test", "ben@acme.test")).or_default().push(first);
        drop(st);
        h
    }

    /// ann's signed wrap set of epoch 7 for ben's device.
    fn wrapset() -> Value {
        let it = item();
        let members = crate::codec::hex(&cd::set_hash(&[("ann@acme.test".to_string(), ANN_D.to_string()), ("ben@acme.test".to_string(), BEN_D.to_string())]).unwrap());
        let mut w = json!({"cid": it["cid"], "from": it["from"], "epoch": 7, "to": {"principal": "ben@acme.test", "device": BEN_D},
            "eph": pj::b64(&[4u8; 97]), "dck_sha256": "ab".repeat(32), "blob": pj::b64(&[7u8; 60]), "members": members,
            "log_seq": 0, "log_hash": "0".repeat(64), "ts": it["enc"]["s"], "pols": [], "sig": ""});
        let key = cd::DeviceKey::from_pem(V["keys"]["ann1"]["pem"].as_str().unwrap()).unwrap();
        w["sig"] = json!(key.sign(&wrap_signed(w.as_object().unwrap()).unwrap()).unwrap());
        json!({"v": 1, "cid": it["cid"], "from": it["from"], "epoch": 7, "wraps": [w]})
    }

    fn body(v: Value) -> Obj {
        v.as_object().unwrap().clone()
    }

    fn s_of(item: &Value) -> i64 {
        item["enc"]["s"].as_i64().unwrap()
    }

    /// The same signature with `s` replaced by `n - s` (P-256): another valid signature, so another envelope hash.
    fn malleate(g: &str) -> String {
        let der = pj::b64_strict(g).unwrap();
        let rl = der[3] as usize;
        let r = der[4..4 + rl].to_vec();
        let sl = der[5 + rl] as usize;
        let s: Vec<u8> = der[6 + rl..6 + rl + sl].iter().copied().skip_while(|b| *b == 0).collect();
        let n = unhex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551").unwrap();
        let mut s32 = vec![0u8; 32 - s.len()];
        s32.extend(s);
        let (mut out, mut borrow) = (vec![0u8; 32], 0i16);
        for i in (0..32).rev() {
            let d = n[i] as i16 - s32[i] as i16 - borrow;
            borrow = (d < 0) as i16;
            out[i] = (d + 256 * borrow) as u8;
        }
        let mut ns: Vec<u8> = out.into_iter().skip_while(|b| *b == 0).collect();
        if ns[0] & 0x80 != 0 {
            ns.insert(0, 0);
        }
        let mut inner = vec![0x02, r.len() as u8];
        inner.extend(r);
        inner.extend([0x02, ns.len() as u8]);
        inner.extend(ns);
        let mut seq = vec![0x30, inner.len() as u8];
        seq.extend(inner);
        pj::b64(&seq)
    }

    /// The same envelope with a signature that does not verify.
    fn forged(item: &Value) -> Value {
        let mut der = pj::b64_strict(item["enc"]["g"].as_str().unwrap()).unwrap();
        der[10] ^= 1;
        let mut out = item.clone();
        out["enc"]["g"] = json!(pj::b64(&der));
        out
    }

    fn events_of(h: &Hub, principal: &str, kind: &str) -> Vec<Obj> {
        let st = h.st.lock();
        st.sessions.values().filter(|s| s.who.principal == principal).flat_map(|s| s.own_events()).filter(|e| pj::text_of(&e.event, "type") == kind).map(|e| (*e.event).clone()).collect()
    }

    #[test]
    fn the_answer_lists_every_kind_in_request_order() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        let (good, bad_sig) = (item(), forged(&item()));
        let now = s_of(&good) + 1000;
        let b = body(json!({"session": s, "items": [bad_sig, good], "wrapsets": [wrapset()]}));
        let out = h.st.lock().onr_upload_at(&who, &s, &b, now).unwrap();
        let keys: Vec<&str> = out.keys().map(String::as_str).collect();
        assert_eq!(keys, ["ok", "received_at", "items", "wrapsets", "receipts", "checkpoints", "terms", "logs", "missing_files"]);
        assert_eq!(out["received_at"], json!(now));
        let items = out["items"].as_array().unwrap();
        let first: Vec<&str> = items[0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(first, ["id", "device", "oc", "h", "status", "verdict"]);
        assert_eq!((items[0]["h"].as_str().unwrap(), items[0]["status"].as_str().unwrap(), items[0]["verdict"].as_str().unwrap()), (h_of(&bad_sig).as_str(), "held", "signature"));
        assert_eq!((items[1]["h"].as_str().unwrap(), items[1]["status"].as_str().unwrap(), items[1]["verdict"].as_str().unwrap()), (h_of(&good).as_str(), "staged", ""));
        assert_eq!((items[1]["device"].as_str().unwrap(), items[1]["oc"].as_i64().unwrap()), (ANN_D, 40));
        assert_eq!(out["wrapsets"], json!([{"cid": good["cid"], "device": ANN_D, "epoch": 7, "status": "kept"}]));
        assert_eq!(out["missing_files"], json!([]));
        // a whole call is refused naming the first bad element
        let mut odd = item();
        odd["enc"]["on"]["oc"] = json!(0);
        let b = body(json!({"items": [item(), odd]}));
        assert_eq!(refusal(h.st.lock().onr_upload_at(&who, &s, &b, now)), "400 items[1].enc.on.oc: must be 1 to 2^53-1");
        let mut unknown = item();
        unknown["enc"]["on"]["cp"] = json!("cd".repeat(32));
        let b = body(json!({"items": [unknown]}));
        assert_eq!(refusal(h.st.lock().onr_upload_at(&who, &s, &b, now)), "400 items[0].enc.on.cp: names no checkpoint in this upload or kept by this relay");
        assert_eq!(refusal(h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": []})), now)), format!("400 {EMPTY}"));
    }

    #[test]
    fn only_a_person_device_uploads_at_most_30_times_a_minute() {
        let h = hub();
        let s = sid(&h, &ben());
        let b = body(json!({"items": [item()]}));
        let mut app = ben();
        app.kind = "app".into();
        assert_eq!(refusal(h.st.lock().onr_upload_at(&app, &s, &b, 1)), format!("403 {NOT_PERSON}"));
        let empty = body(json!({}));
        for _ in 0..UPLOADS_PER_MINUTE {
            assert_eq!(refusal(h.st.lock().onr_upload_at(&ben(), &s, &empty, 1000)), format!("400 {EMPTY}"));
        }
        assert_eq!(refusal(h.st.lock().onr_upload_at(&ben(), &s, &empty, 2000)), format!("429 {TOO_MANY}"));
        assert_eq!(refusal(h.st.lock().onr_upload_at(&ben(), &s, &empty, 61_000)), format!("400 {EMPTY}"));
    }

    #[test]
    fn the_same_upload_twice_is_a_duplicate() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        let now = s_of(&item()) + 1000;
        let b = body(json!({"items": [item()], "wrapsets": [wrapset()]}));
        let first = h.st.lock().onr_upload_at(&who, &s, &b, now).unwrap();
        assert_eq!(first["items"][0]["status"], json!("staged"));
        let again = h.st.lock().onr_upload_at(&who, &s, &b, now + 10).unwrap();
        assert_eq!((again["items"][0]["status"].as_str(), again["items"][0]["verdict"].as_str()), (Some("duplicate"), Some("")));
        assert_eq!(again["items"][0]["h"], first["items"][0]["h"]);
        assert_eq!(h.st.lock().onr_view("items").unwrap().len(), 1);
    }

    #[test]
    fn signature_first_an_invalid_variant_reserves_nothing_and_is_told() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        sid(&h, &ann());
        let (good, bad_sig) = (item(), forged(&item()));
        let now = s_of(&good) + 1000;
        let out = h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [bad_sig]})), now).unwrap();
        assert_eq!(out["items"][0]["verdict"], json!("signature"));
        let out = h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [good], "wrapsets": [wrapset()]})), now).unwrap();
        assert_eq!((out["items"][0]["status"].as_str(), out["items"][0]["verdict"].as_str()), (Some("staged"), Some("")));
        {
            let st = h.st.lock();
            let rec = st.onr_item(&h_of(&good)).unwrap();
            assert_eq!((rec["reserved"].as_bool(), rec["collision"].as_bool()), (Some(true), Some(false)));
            assert!(st.onr_view("keys").unwrap().values().all(|v| v.as_str() == Some(h_of(&good).as_str())));
        }
        // the sender and the other person of the DM hear the refusal of the forged envelope
        for p in ["ann@acme.test", "ben@acme.test"] {
            let told = events_of(&h, p, "ownnet_verdict");
            assert_eq!(told.len(), 1, "{p}");
            assert_eq!((told[0]["id"].as_str(), told[0]["verdict"].as_str(), told[0]["cid"].as_str()), (item()["id"].as_str(), Some("signature"), item()["cid"].as_str()));
        }
    }

    #[test]
    fn two_valid_envelopes_under_one_key_collide() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        let good = item();
        let mut twin = item();
        twin["enc"]["g"] = json!(malleate(good["enc"]["g"].as_str().unwrap()));
        assert_ne!(h_of(&good), h_of(&twin));
        let now = s_of(&good) + 1000;
        let out = h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [good, twin], "wrapsets": [wrapset()]})), now).unwrap();
        for i in 0..2 {
            assert_eq!((out["items"][i]["status"].as_str(), out["items"][i]["verdict"].as_str()), (Some("held"), Some("collision")), "{i}");
        }
    }

    #[test]
    fn a_staged_item_commits_after_stage_min_with_its_ownnet_row_and_wraps() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        sid(&h, &ann());
        let good = item();
        let now = s_of(&good) + 1000;
        let out = h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [good.clone()], "wrapsets": [wrapset()]})), now).unwrap();
        assert_eq!(out["items"][0]["status"], json!("staged"));
        // not before STAGE_MIN_MS without a receipt
        h.st.lock().onr_pass(now + on::STAGE_MIN_MS - 1, BTreeSet::new());
        assert_eq!(h.st.lock().onr_item(&h_of(&good)).unwrap()["status"], json!("staged"));
        let at = now + on::STAGE_MIN_MS;
        h.st.lock().onr_pass(at, BTreeSet::new());
        let mut st = h.st.lock();
        let rec = st.onr_item(&h_of(&good)).unwrap().clone();
        assert_eq!((rec["status"].as_str(), rec["verdict"].as_str()), (Some("committed"), Some("accepted")));
        assert!(rec.get("item").is_none());
        let row = st.dms[&conv("ann@acme.test", "ben@acme.test")].last().unwrap().clone();
        assert_eq!((row["id"].as_str(), row["rts"].as_i64(), row["to"].as_str()), (good["id"].as_str(), Some(at), Some("ben@acme.test")));
        assert_eq!(row["enc"], good["enc"]);
        assert_eq!(
            row["ownnet"],
            json!({"net": good["enc"]["on"]["net"], "device_ts": s_of(&good), "lo": CP_T, "hi": now, "received_at": now,
                   "uploaded_by": {"principal": "ben@acme.test", "device": BEN_D}, "verdict": "accepted"})
        );
        // the wraps are CE-1 wraps for their recipient now
        let wraps = st.ce_part("wraps").get(&format!("ben@acme.test|{BEN_D}")).and_then(Value::as_array).cloned().unwrap_or_default();
        assert_eq!(wraps.len(), 1);
        assert!(wraps[0].get("ok").is_none());
        drop(st);
        assert_eq!(events_of(&h, "ann@acme.test", "dm").len(), 1);
    }

    #[test]
    fn an_honest_receipt_commits_at_once_and_bounds_hi() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        let good = item();
        let seen = s_of(&good) + 500;
        let receipt = json!({"v": 1, "typ": "lucid-meet-ownnet-receipt", "by": {"principal": "ben@acme.test", "device": BEN_D, "serial": "1b1"},
            "net": "11".repeat(16), "cp": good["enc"]["on"]["cp"], "seen": seen, "items": [h_of(&good)]});
        let key = cd::DeviceKey::from_pem(V["keys"]["ben1"]["pem"].as_str().unwrap()).unwrap();
        let receipt = on::sign_object(&key, on::RECEIPT, &receipt).unwrap();
        let now = s_of(&good) + 1000;
        let out = h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [good.clone()], "wrapsets": [wrapset()], "receipts": [receipt]})), now).unwrap();
        assert_eq!(out["receipts"][0]["status"], json!("kept"));
        assert_eq!((out["items"][0]["status"].as_str(), out["items"][0]["verdict"].as_str()), (Some("committed"), Some("accepted")));
        let st = h.st.lock();
        let row = st.dms[&conv("ann@acme.test", "ben@acme.test")].last().unwrap();
        assert_eq!((row["ownnet"]["lo"].as_i64(), row["ownnet"]["hi"].as_i64()), (Some(CP_T), Some(now.min(seen + SKEW_MS))));
    }

    #[test]
    fn an_item_without_a_wrap_set_is_held_wraps_after_stage_max() {
        let h = hub();
        let (who, s) = (ben(), sid(&h, &ben()));
        sid(&h, &ann());
        let good = item();
        let now = s_of(&good) + 1000;
        h.st.lock().onr_upload_at(&who, &s, &body(json!({"items": [good.clone()]})), now).unwrap();
        h.st.lock().onr_pass(now + STAGE_MAX_MS, BTreeSet::new());
        assert_eq!(h.st.lock().onr_item(&h_of(&good)).unwrap()["verdict"], json!("wraps"));
        assert_eq!(events_of(&h, "ann@acme.test", "ownnet_verdict")[0]["verdict"], json!("wraps"));
    }

    #[test]
    fn the_call_record_is_read_by_participants_only() {
        let h = hub();
        let call = "5f0c2a9e8b7d4c1fa3e6b2d9c4f1a807";
        {
            let mut st = h.st.lock();
            let rows = json!([{"id": "a".repeat(32), "call": call, "from": "ann@acme.test", "rts": 5}, {"id": "b".repeat(32), "call": call, "from": "ann@acme.test", "rts": 6}]);
            st.onr_part("rec").insert(call.into(), rows);
        }
        let (a, sa) = (ann(), sid(&h, &ann()));
        let page = h.onr_calls_record(&a, &sa, call, "0", "1").unwrap();
        assert_eq!((page["rows"].as_array().unwrap().len(), page["next"].as_i64()), (1, Some(5)));
        let page = h.onr_calls_record(&a, &sa, call, "5", "500").unwrap();
        assert_eq!((page["rows"][0]["rts"].as_i64(), page["next"].as_i64()), (Some(6), Some(6)));
        let cy = person("cy@acme.test", "c1c1c1c1c1c1c1c1", "1c1");
        let sc = sid(&h, &cy);
        assert_eq!(refusal(h.onr_calls_record(&cy, &sc, call, "0", "10")), format!("403 {RECORD_DENIED}"));
        assert_eq!(refusal(h.onr_calls_record(&a, &sa, call, "0", "0")), "400 limit must be 1 to 500");
        assert_eq!(refusal(h.onr_calls_record(&a, &sa, "nope", "0", "10")), "400 call must be a call id (32 hex)");
    }

    #[test]
    fn export_rows_carry_the_own_network_fields() {
        let own = json!({"net": "3b9d2e0f71c84a65b0e1d7c2a9f34e18", "device_ts": 1796000100123i64, "lo": 1796000040000i64, "hi": 1796000101500i64,
            "received_at": 1796003600000i64, "uploaded_by": {"principal": "sam@acme.test", "device": "0b3f6e21a9c84d57"}, "verdict": "accepted"});
        let out = export_fields(own.as_object().unwrap());
        assert_eq!(
            Value::Object(out),
            json!({"ownnet_session": "3b9d2e0f71c84a65b0e1d7c2a9f34e18", "device_ts": 1796000100123i64, "received_at": 1796003600000i64,
                   "uploaded_by": "sam@acme.test/0b3f6e21a9c84d57", "time_interval": [1796000040000i64, 1796000101500i64], "verdict": "accepted",
                   "label": "sent over own network: device-reported time"})
        );
    }

    #[test]
    fn a_side_room_is_done_when_its_log_records_and_receipted_items_are_settled() {
        let h = hub();
        let call = "5f0c2a9e8b7d4c1fa3e6b2d9c4f1a807";
        let cid = format!("rec:{call}");
        let mut st = h.st.lock();
        assert!(st.onr_side_done(call, "s-9a41c07e33d2b815", 0));
        st.onr_part("items").insert("1".repeat(64), json!({"cid": cid, "k": "log", "room": "s-9a41c07e33d2b815", "status": "committed"}));
        assert!(st.onr_side_done(call, "s-9a41c07e33d2b815", 1));
        assert!(!st.onr_side_done(call, "s-9a41c07e33d2b815", 2));
        // a receipt names an item of this call the relay has not received
        st.onr_part("receipts").insert("r".into(), json!({"receipt": {"items": ["1".repeat(64), "2".repeat(64)]}, "kept_at": 1}));
        assert!(!st.onr_side_done(call, "s-9a41c07e33d2b815", 1));
        st.onr_part("items").insert("2".repeat(64), json!({"cid": cid, "k": "caption", "status": "held"}));
        assert!(st.onr_side_done(call, "s-9a41c07e33d2b815", 1));
    }

    #[test]
    fn fe1p_own_network_items_follow_the_sharing_rules_at_upload_and_at_commit() {
        use super::channels::fe1p_fixture as fx;
        use super::channels::fe1p_fixture::{ANN, BO, CID};
        let (h, _) = fx::hub();
        let dm = format!("dm:{}", "ab".repeat(32));
        let ch = format!("ch:{CID}");
        let call = format!("rec:{}", "5f0c2a9e8b7d4c1fa3e6b2d9c4f1a807");
        let read_only = |w: Option<String>| w.is_some_and(|w| w.ends_with(", so this conversation is read-only."));
        {
            let st = h.st.lock();
            assert_eq!(st.onr_sharing(&dm, ANN, BO, "post"), None);
            assert_eq!(st.onr_sharing(&ch, ANN, "", "post"), None);
        }
        fx::block(&h, true);
        let mut st = h.st.lock();
        // a direct message with no kept row: the join words (the other person joining)
        let first = st.onr_sharing(&dm, ANN, BO, "post").unwrap();
        assert!(first.contains("does not allow conversations with"), "{first}");
        // once it has a row, and in the channel: read-only for every kind but a delete
        st.dms.entry(conv(ANN, BO)).or_default().push(obj([("id", Value::from("0".repeat(32))), ("from", Value::from(BO)), ("ts", f(1.0))]));
        for k in ["post", "wf", "edit", "react", "vote", "close", "pin"] {
            assert!(read_only(st.onr_sharing(&dm, ANN, BO, k)), "{k}");
            assert!(read_only(st.onr_sharing(&ch, BO, "", k)), "{k}");
        }
        assert_eq!(st.onr_sharing(&dm, BO, ANN, "delete"), None);
        assert_eq!(st.onr_sharing(&ch, ANN, "", "delete"), None);
        // call records are never checked
        assert_eq!(st.onr_sharing(&call, ANN, "", "post"), None);
        // an uploaded item's kind comes from its envelope; one that does not read is checked as a message
        let up = json!({"cid": dm, "id": "1".repeat(32), "from": {"principal": ANN, "device": ANN_D}, "to": BO, "enc": {}});
        assert!(read_only(st.onr_item_sharing(&up)));
        // at commit: a staged item of the read-only channel is closed with its words, its envelope dropped, and
        // nothing is appended or told
        let hh = "c".repeat(64);
        st.onr_part("items").insert(
            hh.clone(),
            json!({"cid": ch, "id": "2".repeat(32), "h": hh, "from": {"principal": ANN, "device": ANN_D}, "k": "post", "d": ANN_D, "e": 1,
                   "status": "staged", "verdict": "", "sig": "ok", "reserved": true, "item": {"enc": {}}}),
        );
        let kept = st.channel_msgs.get(CID).map(Vec::len).unwrap_or(0);
        assert!(st.onr_commit(&hh, &Interval { lo: 1, hi: 2, verdict: "accepted" }, 5).is_none());
        let rec = st.onr_item(&hh).unwrap().clone();
        assert_eq!((rec["status"].as_str(), rec["verdict"].as_str(), rec["done_at"].as_i64()), (Some("refused"), Some(SHARING_VERDICT), Some(5)));
        assert!(read_only(rec["error"].as_str().map(str::to_string)));
        assert!(rec.get("item").is_none());
        assert_eq!(st.channel_msgs.get(CID).map(Vec::len).unwrap_or(0), kept);
        drop(st);
        for p in [ANN, BO] {
            assert!(events_of(&h, p, "ownnet_verdict").is_empty() && events_of(&h, p, "channel_message").is_empty(), "{p}");
        }
    }
}
