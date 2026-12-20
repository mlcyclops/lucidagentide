// MV-2d (docs/mv-2/contract-d.md sections 3 and 4): a person's sealed backup of their message keys. The relay keeps
// the backup header (the backup public key, the private key wrapped under a recovery code and under passkey PRF
// secrets, signed by the device that wrote it) and the sealed entries, and checks only shapes, sizes and the header's
// signature: it holds no secret that opens either. Persisted in ext["backup"] as `{v, seq, people}` (people: principal
// -> {header, entries: [{cid, epoch, key_id, eph, blob, seq, rts}]}), so state.json and its journal carry it and an
// MR-1 standby copies it with them. Entries follow their conversation's retention (CE-1 11, as the chat wraps do).
// A child module of meet_hub: it shares the one lock.

use super::sfu::e2ee_b64;
use super::*;
use crate::ce_device as cd;

const SLICE: &str = "backup";
/// `POST /v1/backup/entries`: 500 items of at most about 2000 bytes of JSON each.
pub const ENTRIES_BODY_MAX: usize = 2 * 1024 * 1024;
/// Items one `POST /v1/backup/entries` carries.
const ITEMS_MAX: usize = 500;
/// Items one `GET /v1/backup/entries` answers.
const PAGE_MAX: i64 = 1000;
const PRF_MAX: usize = 10;
/// An uncompressed P-384 point.
const POINT: usize = 97;
/// nonce, the 48-byte private scalar, tag.
const WRAP: usize = 12 + 48 + 16;
/// A sealed entry: nonce, tag and the sealed `key (32) || lp(from_p) || lp(from_d)` (contract-d 2), at least 40
/// bytes, the whole at most BLOB_MAX.
const BLOB_MIN: usize = 12 + 16 + 40;
const BLOB_MAX: usize = 1024;
const SALT: usize = 32;
const CRED_MAX: usize = 1024;
/// DER ECDSA (P-256 or P-384).
const SIG_MIN: usize = 8;
const SIG_MAX: usize = 139;
/// Every counter, epoch and time (CE-1 2).
const MAX: i64 = (1 << 53) - 1;
const CID_MAX: usize = 200;
const CID_SCOPES: [&str; 4] = ["dm:", "ch:", "room:", "ai:"];
const HEADER: [&str; 6] = ["bpub", "created", "by_device", "wrap_code", "prf", "sig"];
const PRF: [&str; 3] = ["cred_id", "prf_salt", "wrap_prf"];
const ITEM: [&str; 5] = ["cid", "epoch", "key_id", "eph", "blob"];
const HEADER_LABEL: &[u8] = b"lucid-mv2d-header";
/// Contract-d 6 `backup.notAllowed` (403 `backup-not-allowed`).
pub const NOT_ALLOWED: &str = "Your organization does not allow message backups.";
/// 409 `backup-off`.
pub const OFF: &str = "message backup is off; turn it on first";
const DEVICE_ONLY: &str = "a message backup belongs to a person's device certificate";
const NOT_YOUR_DEVICE: &str = "by_device must be your own device";
const BAD_SIG: &str = "sig is not your device certificate's signature of this header";

// ── shapes (pure) ────────────────────────────────────────────────────────────────────────────────────────────

/// Bytes of base64url without padding (contract-d 2), canonical, `least` to `most` bytes; 400 `message` otherwise.
fn b64u(v: Option<&Value>, least: usize, most: usize, message: &str) -> R<Vec<u8>> {
    let Some(Value::String(s)) = v else { return bad(message) };
    if s.is_empty() || s.len() > (most * 4).div_ceil(3) {
        return bad(message);
    }
    match crate::codec::unb64u(s) {
        Some(raw) if (least..=most).contains(&raw.len()) && crate::codec::b64u(&raw) == *s => Ok(raw),
        _ => bad(message),
    }
}

/// An uncompressed P-384 point (base64url).
fn point(v: Option<&Value>, what: &str) -> R<Vec<u8>> {
    let words = format!("{what} must be an uncompressed P-384 point (base64url)");
    let raw = b64u(v, POINT, POINT, &words)?;
    if raw[0] != 4 {
        return bad(words);
    }
    Ok(raw)
}

/// A whole number (not a bool, not a float) from 1 to 2^53 - 1.
fn whole(v: Option<&Value>, what: &str) -> R<i64> {
    match v {
        Some(Value::Number(n)) if n.as_i64().is_some_and(|n| (1..=MAX).contains(&n)) => Ok(n.as_i64().unwrap_or(0)),
        _ => bad(format!("{what} must be a whole number from 1 to {MAX}")),
    }
}

fn exactly(v: Option<&Value>, keys: &[&str]) -> Option<Obj> {
    v.and_then(Value::as_object).filter(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k))).cloned()
}

/// A conversation id of CE-1 2 (`dm:`, `ch:`, `room:` or `ai:`).
fn cid_ok(s: &str) -> bool {
    (1..=CID_MAX).contains(&pj::char_len(s)) && pj::printable(s) && CID_SCOPES.iter().any(|p| s.starts_with(p))
}

/// `key_id`: the first 16 hex characters of SHA-256 of the key, lower case.
fn key_id_ok(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The bytes the header's `sig` signs (contract-d 3): lp(label), lp(principal), lp(bpub), u64(created), lp(wrap_code),
/// then for each prf entry in order lp(cred_id), lp(prf_salt), lp(wrap_prf).
fn header_bytes(principal: &str, bpub: &[u8], created: i64, wrap_code: &[u8], prf: &[[Vec<u8>; 3]]) -> Vec<u8> {
    let mut out = cd::lp(&[HEADER_LABEL, principal.as_bytes(), bpub]);
    out.extend_from_slice(&cd::u64b(created));
    out.extend(cd::lp(&[wrap_code]));
    for [cred, salt, wrap] in prf {
        out.extend(cd::lp(&[cred.as_slice(), salt.as_slice(), wrap.as_slice()]));
    }
    out
}

/// A checked header of the caller's own device, its `sig` verified with the caller's device certificate.
fn header_of(v: Option<&Value>, who: &Identity) -> R<Obj> {
    let Some(h) = exactly(v, &HEADER) else { return bad(format!("header must be {{{}}}", HEADER.join(", "))) };
    let bpub = point(h.get("bpub"), "bpub")?;
    let created = whole(h.get("created"), "created")?;
    if h.get("by_device").and_then(Value::as_str) != Some(who.device.as_str()) {
        return forbidden(NOT_YOUR_DEVICE);
    }
    let wrap_code = b64u(h.get("wrap_code"), WRAP, WRAP, &format!("wrap_code must be {WRAP} bytes (base64url)"))?;
    let Some(list) = h.get("prf").and_then(Value::as_array).filter(|a| a.len() <= PRF_MAX) else {
        return bad(format!("prf must be a list of at most {PRF_MAX} passkeys"));
    };
    let mut prf: Vec<[Vec<u8>; 3]> = Vec::with_capacity(list.len());
    for entry in list {
        let Some(e) = exactly(Some(entry), &PRF) else { return bad(format!("a prf entry is {{{}}}", PRF.join(", "))) };
        let cred = b64u(e.get("cred_id"), 1, CRED_MAX, &format!("cred_id must be 1 to {CRED_MAX} bytes (base64url)"))?;
        if prf.iter().any(|[c, _, _]| *c == cred) {
            return bad("prf names a passkey twice");
        }
        let salt = b64u(e.get("prf_salt"), SALT, SALT, &format!("prf_salt must be {SALT} bytes (base64url)"))?;
        let wrap = b64u(e.get("wrap_prf"), WRAP, WRAP, &format!("wrap_prf must be {WRAP} bytes (base64url)"))?;
        prf.push([cred, salt, wrap]);
    }
    // CE-1 2: the signature is standard base64 (with padding) of DER ECDSA by the device certificate's key
    let sig = h.get("sig");
    e2ee_b64(sig, SIG_MIN, SIG_MAX, "sig must be a signature (base64)")?;
    let Some(sig) = sig else { return bad("sig must be a signature (base64)") };
    let signed = header_bytes(&who.principal, &bpub, created, &wrap_code, &prf);
    let verified = cd::CeCert::from_pem(&who.cert_pem).is_ok_and(|cert| cd::verify_sig(&cert, &signed, sig));
    if !verified {
        return forbidden(BAD_SIG);
    }
    Ok(h)
}

/// A checked item of `POST /v1/backup/entries`.
fn item_of(v: &Value) -> R<Obj> {
    let Some(i) = exactly(Some(v), &ITEM) else { return bad(format!("an item is {{{}}}", ITEM.join(", "))) };
    let cid = match i.get("cid") {
        Some(Value::String(c)) if cid_ok(c) => c.clone(),
        _ => return bad("cid must be a conversation id (dm:, ch:, room: or ai:)"),
    };
    let epoch = whole(i.get("epoch"), "epoch")?;
    let key_id = match i.get("key_id") {
        Some(Value::String(k)) if key_id_ok(k) => k.clone(),
        _ => return bad("key_id must be 16 lower-case hex"),
    };
    point(i.get("eph"), "eph")?;
    b64u(i.get("blob"), BLOB_MIN, BLOB_MAX, &format!("blob must be {BLOB_MIN} to {BLOB_MAX} bytes (base64url)"))?;
    Ok(obj([
        ("cid", Value::from(cid)),
        ("epoch", Value::from(epoch)),
        ("key_id", Value::from(key_id)),
        ("eph", i.get("eph").cloned().unwrap_or(Value::Null)),
        ("blob", i.get("blob").cloned().unwrap_or(Value::Null)),
    ]))
}

/// The dedupe key of an entry: (cid, epoch, key_id).
fn key_of(e: &Value) -> Option<(String, i64, String)> {
    let e = e.as_object()?;
    Some((pj::text_of(e, "cid"), pj::as_int(e.get("epoch"))?, pj::text_of(e, "key_id")))
}

/// A kept entry as `GET /v1/backup/entries` answers it.
fn entry_view(e: &Obj) -> Value {
    let field = |k: &str| e.get(k).cloned().unwrap_or(Value::Null);
    Value::Object(obj([("seq", field("seq")), ("cid", field("cid")), ("epoch", field("epoch")), ("key_id", field("key_id")), ("eph", field("eph")), ("blob", field("blob"))]))
}

fn now_ms() -> i64 {
    (pj::now() * 1000.0) as i64
}

fn entries_of(rec: &Obj) -> &[Value] {
    rec.get("entries").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

// ── state ───────────────────────────────────────────────────────────────────────────────────────────────────

impl State {
    /// ext["backup"], made sound.
    fn backup_store(&mut self) -> &mut Obj {
        let sound = matches!(self.ext.get(SLICE), Some(Value::Object(o)) if pj::as_int(o.get("v")) == Some(1) && pj::as_int(o.get("seq")).is_some() && o.get("people").is_some_and(Value::is_object));
        if !sound {
            self.ext.insert(SLICE.into(), Value::Object(obj([("v", Value::from(1)), ("seq", Value::from(0)), ("people", Value::Object(Obj::new()))])));
        }
        self.ext.get_mut(SLICE).and_then(Value::as_object_mut).expect("the backup store")
    }

    /// The person's record `{header, entries}`, None when they keep nothing.
    fn backup_person(&self, principal: &str) -> Option<&Obj> {
        as_obj(self.ext.get(SLICE)).and_then(|b| as_obj(b.get("people"))).and_then(|people| as_obj(people.get(principal)))
    }

    fn backup_on(&self, principal: &str) -> bool {
        self.backup_person(principal).is_some_and(|r| r.get("header").is_some_and(Value::is_object))
    }

    /// Contract-d 4: `person` or `off` for this person (a government deployment, else the covering org policy).
    pub(super) fn backup_policy(&mut self, principal: &str) -> &'static str {
        let government = self.pc.government || self.org_book.terms.government;
        let policies = self.pc_current();
        op::backup(pc::covering(&policies, principal), government)
    }

    /// The retention cut (ms) of an entry of conversation `cid` kept by `principal`: the relay's retention of its
    /// scope or the signed one, whichever is later (CE-1 11, as the chat wraps); None when the conversation is gone.
    fn backup_cut(&mut self, cid: &str, principal: &str, pairs: &IndexMap<String, Vec<String>>, now: f64) -> Option<f64> {
        let (scope, rest) = cid.split_once(':').unwrap_or((cid, ""));
        let base = match scope {
            "dm" => (now - self.mail_s) * 1000.0,
            "ch" if self.channels.contains_key(rest) => (now - self.channel_s) * 1000.0,
            "room" => (now - self.history_s) * 1000.0,
            // AI-1 7.4: AI history is kept unless the org's signed `retention.ai` says otherwise
            "ai" => 0.0,
            _ => return None,
        };
        let row = obj([("cid", Value::from(cid)), ("from", Value::Object(obj([("principal", Value::from(principal))])))]);
        Some(base.max(self.pc_wrap_cut(&row, pairs, now)))
    }

    /// The periodic prune: entries of a conversation that was erased or whose retention passed go with it.
    pub(super) fn backup_prune(&mut self, now: f64) {
        let Some(principals) = as_obj(self.ext.get(SLICE)).and_then(|b| as_obj(b.get("people"))).map(|p| p.keys().cloned().collect::<Vec<_>>()) else { return };
        if principals.is_empty() {
            return;
        }
        let pairs = self.pc_dm_pairs();
        let mut cuts: HashMap<String, Option<f64>> = HashMap::new();
        let mut dropped = 0usize;
        for principal in principals {
            let rows = match self.backup_store().get_mut("people").and_then(Value::as_object_mut).and_then(|p| p.get_mut(&principal)).and_then(Value::as_object_mut).and_then(|r| r.get_mut("entries")) {
                Some(Value::Array(rows)) => std::mem::take(rows),
                _ => continue,
            };
            let before = rows.len();
            let mut kept = Vec::with_capacity(before);
            for row in rows {
                let cid = row.get("cid").and_then(Value::as_str).unwrap_or_default().to_string();
                let cut = match cuts.get(&cid) {
                    Some(c) => *c,
                    None => {
                        let c = self.backup_cut(&cid, &principal, &pairs, now);
                        cuts.insert(cid, c);
                        c
                    }
                };
                if cut.is_some_and(|c| pj::as_num(row.get("rts")).unwrap_or(0.0) >= c) {
                    kept.push(row);
                }
            }
            dropped += before - kept.len();
            if let Some(rec) = self.backup_store().get_mut("people").and_then(Value::as_object_mut).and_then(|p| p.get_mut(&principal)).and_then(Value::as_object_mut) {
                rec.insert("entries".into(), Value::Array(kept));
            }
        }
        if dropped > 0 {
            self.dirty = true;
            log_info(&format!("backup pruned entries={dropped}"));
        }
    }
}

/// The caller's live session from a person's own device.
fn caller(st: &State, session: &str, who: &Identity) -> R<()> {
    st.session(session, who)?;
    if !who.own_device() || who.is_service() || who.guest {
        return forbidden(DEVICE_ONLY);
    }
    Ok(())
}

impl Hub {
    /// `GET /v1/backup` -> `{state: "off"}` or `{state: "on", header}`.
    pub fn backup_get(&self, session: &str, who: &Identity) -> R<Obj> {
        let st = self.st.lock();
        caller(&st, session, who)?;
        Ok(match st.backup_person(&who.principal).and_then(|r| r.get("header")).filter(|h| h.is_object()) {
            Some(h) => obj([("state", Value::from("on")), ("header", h.clone())]),
            None => obj([("state", Value::from("off"))]),
        })
    }

    /// `POST /v1/backup {header}`: turns the backup on, or replaces its header (rotation, a passkey added or
    /// removed). 403 `backup-not-allowed` when the person's org policy says `off`.
    pub fn backup_put(&self, session: &str, who: &Identity, header: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(&'static str, usize)> {
            caller(&st, session, who)?;
            if st.backup_policy(&who.principal) == "off" {
                return Err(E::Coded(403, "backup-not-allowed", NOT_ALLOWED.into()));
            }
            let h = header_of(header, who)?;
            let rec = obj_mut(obj_mut(st.backup_store(), "people"), &who.principal);
            let rotated = rec.get("header").is_some_and(Value::is_object);
            rec.insert("header".into(), Value::Object(h));
            if !rec.get("entries").is_some_and(Value::is_array) {
                rec.insert("entries".into(), Value::Array(Vec::new()));
            }
            let n = entries_of(rec).len();
            st.dirty = true;
            Ok((if rotated { "rotated" } else { "on" }, n))
        })();
        drop(st);
        self.wake();
        let (what, n) = r?;
        log_info(&format!("backup {what} principal={} device={} entries={n}", who.principal, who.device));
        Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("on"))]))
    }

    /// `POST /v1/backup/delete`: turns the backup off; the header and every entry of the person go.
    pub fn backup_delete(&self, session: &str, who: &Identity) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<Option<usize>> {
            caller(&st, session, who)?;
            if st.backup_person(&who.principal).is_none() {
                return Ok(None);
            }
            let gone = obj_mut(st.backup_store(), "people").shift_remove(&who.principal);
            let n = gone.as_ref().and_then(Value::as_object).map(|r| entries_of(r).len()).unwrap_or(0);
            st.dirty = true;
            Ok(Some(n))
        })();
        drop(st);
        self.wake();
        if let Some(n) = r? {
            log_info(&format!("backup off principal={} device={} entries={n}", who.principal, who.device));
        }
        Ok(obj([("ok", Value::Bool(true)), ("state", Value::from("off"))]))
    }

    /// `POST /v1/backup/entries {items}`: up to ITEMS_MAX sealed entries; one whose (cid, epoch, key_id) is kept
    /// already is skipped. 409 `backup-off` while off.
    pub fn backup_entries_post(&self, session: &str, who: &Identity, items: Body) -> R<Obj> {
        let Some(Value::Array(items)) = items.filter(|v| v.as_array().is_some_and(|a| (1..=ITEMS_MAX).contains(&a.len()))) else {
            return bad(format!("items must be a list of 1 to {ITEMS_MAX}"));
        };
        let rows = items.iter().map(item_of).collect::<R<Vec<Obj>>>()?;
        let mut st = self.st.lock();
        let r = (|| -> R<(usize, usize)> {
            caller(&st, session, who)?;
            if !st.backup_on(&who.principal) {
                return Err(E::Coded(409, "backup-off", OFF.into()));
            }
            let rts = now_ms();
            let store = st.backup_store();
            let mut seq = pj::as_int(store.get("seq")).unwrap_or(0);
            let (mut stored, mut skipped) = (0, 0);
            {
                let rec = obj_mut(obj_mut(store, "people"), &who.principal);
                let entries = rec.entry("entries").or_insert_with(|| Value::Array(Vec::new()));
                if !entries.is_array() {
                    *entries = Value::Array(Vec::new());
                }
                let entries = entries.as_array_mut().expect("backup entries");
                let mut have: HashSet<(String, i64, String)> = entries.iter().filter_map(key_of).collect();
                for row in rows {
                    let key = (pj::text_of(&row, "cid"), pj::as_int(row.get("epoch")).unwrap_or(0), pj::text_of(&row, "key_id"));
                    if !have.insert(key) {
                        skipped += 1;
                        continue;
                    }
                    seq += 1;
                    entries.push(Value::Object(with(&row, obj([("seq", Value::from(seq)), ("rts", Value::from(rts))]))));
                    stored += 1;
                }
            }
            store.insert("seq".into(), Value::from(seq));
            if stored > 0 {
                st.dirty = true;
            }
            Ok((stored, skipped))
        })();
        drop(st);
        self.wake();
        let (stored, skipped) = r?;
        log_info(&format!("backup entries principal={} device={} stored={stored} skipped={skipped}", who.principal, who.device));
        Ok(obj([("stored", Value::from(stored)), ("skipped", Value::from(skipped))]))
    }

    /// `GET /v1/backup/entries?after=&limit=` -> `{items, next}`: the person's entries after `seq` `after`, oldest
    /// first, at most PAGE_MAX.
    pub fn backup_entries_get(&self, session: &str, who: &Identity, after: &str, limit: &str) -> R<Obj> {
        let after = m::number(Some(&Value::from(after)), "after")?.trunc() as i64;
        let limit = (m::number(Some(&Value::from(limit)), "limit")?.trunc() as i64).clamp(1, PAGE_MAX) as usize;
        let st = self.st.lock();
        caller(&st, session, who)?;
        let rows = st.backup_person(&who.principal).map(entries_of).unwrap_or(&[]);
        let out: Vec<Value> = rows.iter().filter_map(Value::as_object).filter(|e| pj::as_int(e.get("seq")).unwrap_or(0) > after).take(limit).map(entry_view).collect();
        let next = out.last().and_then(|e| pj::as_int(e.get("seq"))).unwrap_or(after);
        Ok(obj([("items", Value::Array(out)), ("next", Value::from(next))]))
    }

    /// `GET /v1/backup/have?cid=` -> `{have: [[epoch, key_id], ...]}`: what the person's backup holds of `cid`.
    pub fn backup_have(&self, session: &str, who: &Identity, cid: &str) -> R<Obj> {
        if !cid_ok(cid) {
            return bad("cid must be a conversation id (dm:, ch:, room: or ai:)");
        }
        let st = self.st.lock();
        caller(&st, session, who)?;
        let rows = st.backup_person(&who.principal).map(entries_of).unwrap_or(&[]);
        let have: Vec<Value> = rows
            .iter()
            .filter_map(Value::as_object)
            .filter(|e| e.get("cid").and_then(Value::as_str) == Some(cid))
            .map(|e| Value::Array(vec![e.get("epoch").cloned().unwrap_or(Value::Null), e.get("key_id").cloned().unwrap_or(Value::Null)]))
            .collect();
        Ok(obj([("have", Value::Array(have))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ANN_D: &str = "aaaaaaaaaaaaaaaa";

    fn hub_in(dir: Option<PathBuf>) -> Hub {
        Hub::new(dir, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    /// ann's device: its identity (with a real P-256 certificate) and key.
    fn ann() -> (Identity, cd::DeviceKey) {
        let (cert, key) = crate::meet_console_port::tests::self_signed("ann");
        let who = Identity { principal: "ann@acme.test".into(), name: "ANN@X".into(), device: ANN_D.into(), cert_pem: cert, ..Default::default() };
        (who, cd::DeviceKey::from_pem(&key).unwrap())
    }

    fn session(h: &Hub, who: &Identity) -> String {
        h.hello(who, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string()
    }

    fn refusal<T>(r: R<T>) -> String {
        match r {
            Err(E::Forbidden(m)) => format!("403 {m}"),
            Err(E::Bad(m)) => format!("400 {m}"),
            Err(E::Conflict(m)) => format!("409 {m}"),
            Err(E::Coded(s, code, m)) => format!("{s} {code} {m}"),
            Err(e) => format!("other {}", e.message()),
            Ok(_) => "ok".into(),
        }
    }

    fn u(bytes: &[u8]) -> String {
        crate::codec::b64u(bytes)
    }

    fn bpub(fill: u8) -> Vec<u8> {
        let mut p = vec![fill; POINT];
        p[0] = 4;
        p
    }

    /// A header signed by `key` for `who` with `passkeys` prf entries.
    fn header(who: &Identity, key: &cd::DeviceKey, created: i64, passkeys: usize) -> Value {
        let prf: Vec<[Vec<u8>; 3]> = (0..passkeys).map(|i| [vec![i as u8 + 1; 16], vec![7; SALT], vec![8; WRAP]]).collect();
        let (b, wrap) = (bpub(2), vec![9u8; WRAP]);
        let sig = key.sign(&header_bytes(&who.principal, &b, created, &wrap, &prf)).unwrap();
        let prf: Vec<Value> = prf.iter().map(|[c, s, w]| json!({"cred_id": u(c), "prf_salt": u(s), "wrap_prf": u(w)})).collect();
        json!({"bpub": u(&b), "created": created, "by_device": who.device, "wrap_code": u(&wrap), "prf": prf, "sig": sig})
    }

    fn item(cid: &str, epoch: i64, key_id: &str) -> Value {
        json!({"cid": cid, "epoch": epoch, "key_id": key_id, "eph": u(&bpub(3)), "blob": u(&[5; 100])})
    }

    #[test]
    fn backup_header_round_trip_and_signature_refusal() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        assert_eq!(h.backup_get(&sid, &who).unwrap(), obj([("state", Value::from("off"))]));
        let good = header(&who, &key, 1_796_000_000, 2);
        assert_eq!(h.backup_put(&sid, &who, Some(&good)).unwrap()["state"], json!("on"));
        let got = h.backup_get(&sid, &who).unwrap();
        assert_eq!((got["state"].clone(), got["header"].clone()), (json!("on"), good.clone()));
        // rotation: a new header replaces the old one
        let rotated = header(&who, &key, 1_796_000_100, 0);
        h.backup_put(&sid, &who, Some(&rotated)).unwrap();
        assert_eq!(h.backup_get(&sid, &who).unwrap()["header"], rotated);
        // a signature over other bytes, another key's signature, another device and bad shapes are refused
        let mut tampered = good.clone();
        tampered["created"] = json!(1_796_000_001);
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&tampered))), format!("403 {BAD_SIG}"));
        let (_, other_key) = ann();
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&header(&who, &other_key, 1_796_000_000, 1)))), format!("403 {BAD_SIG}"));
        let mut elsewhere = good.clone();
        elsewhere["by_device"] = json!("bbbbbbbbbbbbbbbb");
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&elsewhere))), format!("403 {NOT_YOUR_DEVICE}"));
        let shape = |k: &str, v: Value| {
            let mut x = good.clone();
            x[k] = v;
            refusal(h.backup_put(&sid, &who, Some(&x)))
        };
        assert_eq!(shape("bpub", json!(u(&[4; 96]))), "400 bpub must be an uncompressed P-384 point (base64url)");
        assert_eq!(shape("bpub", json!(u(&bpub(2)) + "=")), "400 bpub must be an uncompressed P-384 point (base64url)");
        assert_eq!(shape("bpub", json!(pj::b64(&bpub(2)))), "400 bpub must be an uncompressed P-384 point (base64url)", "standard base64 with padding");
        assert_eq!(shape("wrap_code", json!(u(&[1; WRAP - 1]))), format!("400 wrap_code must be {WRAP} bytes (base64url)"));
        assert_eq!(shape("created", json!(0)), format!("400 created must be a whole number from 1 to {MAX}"));
        assert_eq!(shape("sig", json!("not base64")), "400 sig must be a signature (base64)");
        let too_many: Vec<Value> = (0..=PRF_MAX).map(|i| json!({"cred_id": u(&[i as u8 + 1]), "prf_salt": u(&[0; SALT]), "wrap_prf": u(&[0; WRAP])})).collect();
        assert_eq!(shape("prf", json!(too_many)), format!("400 prf must be a list of at most {PRF_MAX} passkeys"));
        assert_eq!(shape("prf", json!([{"cred_id": u(&[1; CRED_MAX + 1]), "prf_salt": u(&[0; SALT]), "wrap_prf": u(&[0; WRAP])}])), format!("400 cred_id must be 1 to {CRED_MAX} bytes (base64url)"));
        assert_eq!(shape("prf", json!([{"cred_id": u(&[1]), "prf_salt": u(&[0; 31]), "wrap_prf": u(&[0; WRAP])}])), format!("400 prf_salt must be {SALT} bytes (base64url)"));
        let mut extra = good.as_object().unwrap().clone();
        extra.insert("zz".into(), json!(1));
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&Value::Object(extra)))), format!("400 header must be {{{}}}", HEADER.join(", ")));
        // the refused ones changed nothing
        assert_eq!(h.backup_get(&sid, &who).unwrap()["header"], rotated);
        // a session of someone else, and a device without its own id
        let ben = Identity { principal: "ben@x".into(), device: "bbbbbbbbbbbbbbbb".into(), ..Default::default() };
        assert_eq!(refusal(h.backup_get(&sid, &ben)), "403 that session belongs to someone else");
        let legacy = Identity { device: String::new(), ..who.clone() };
        assert_eq!(refusal(h.backup_get(&sid, &legacy)), format!("403 {DEVICE_ONLY}"));
    }

    #[test]
    fn backup_entries_dedupe_page_and_refuse_while_off() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        let first = json!([item("dm:aa", 1, "0123456789abcdef")]);
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&first))), format!("409 backup-off {OFF}"));
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 1))).unwrap();
        let answer = h.backup_entries_post(&sid, &who, Some(&first)).unwrap();
        assert_eq!((answer["stored"].clone(), answer["skipped"].clone()), (json!(1), json!(0)));
        // the same (cid, epoch, key_id) again, also twice in one call, is skipped; another epoch or key is not
        let again = json!([item("dm:aa", 1, "0123456789abcdef"), item("dm:aa", 2, "0123456789abcdef"), item("dm:aa", 1, "fedcba9876543210"), item("dm:aa", 2, "0123456789abcdef")]);
        let answer = h.backup_entries_post(&sid, &who, Some(&again)).unwrap();
        assert_eq!((answer["stored"].clone(), answer["skipped"].clone()), (json!(2), json!(2)));
        assert_eq!(h.backup_have(&sid, &who, "dm:aa").unwrap()["have"], json!([[1, "0123456789abcdef"], [2, "0123456789abcdef"], [1, "fedcba9876543210"]]));
        assert_eq!(h.backup_have(&sid, &who, "ch:c-1").unwrap()["have"], json!([]));
        // bad items refuse the whole call
        for (bad_item, words) in [
            (json!({"cid": "dm:aa", "epoch": 1, "key_id": "0123456789ABCDEF", "eph": u(&bpub(3)), "blob": u(&[5; 100])}), "400 key_id must be 16 lower-case hex".to_string()),
            (json!({"cid": "dm:aa", "epoch": 1, "key_id": "0123456789abcdef", "eph": u(&[4; 65]), "blob": u(&[5; 100])}), "400 eph must be an uncompressed P-384 point (base64url)".to_string()),
            (json!({"cid": "dm:aa", "epoch": 1, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; BLOB_MIN - 1])}), format!("400 blob must be {BLOB_MIN} to {BLOB_MAX} bytes (base64url)")),
            (json!({"cid": "dm:aa", "epoch": 1, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; BLOB_MAX + 1])}), format!("400 blob must be {BLOB_MIN} to {BLOB_MAX} bytes (base64url)")),
            (json!({"cid": "xx:aa", "epoch": 1, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; 100])}), "400 cid must be a conversation id (dm:, ch:, room: or ai:)".to_string()),
            (json!({"cid": "dm:aa", "epoch": 0, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; 100])}), format!("400 epoch must be a whole number from 1 to {MAX}")),
        ] {
            assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!([item("dm:bb", 1, "0123456789abcdef"), bad_item])))), words);
        }
        let over: Vec<Value> = (0..=ITEMS_MAX).map(|i| item("dm:cc", i as i64 + 1, "0123456789abcdef")).collect();
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!(over)))), format!("400 items must be a list of 1 to {ITEMS_MAX}"));
        // paging: seq rises by one per stored entry, `next` is the last seq given, limit at most PAGE_MAX
        let many: Vec<Value> = (0..ITEMS_MAX).map(|i| item("ch:c-9", i as i64 + 1, "0123456789abcdef")).collect();
        let many2: Vec<Value> = (0..ITEMS_MAX).map(|i| item("ch:c-9", i as i64 + 1, "1111111111111111")).collect();
        h.backup_entries_post(&sid, &who, Some(&json!(many))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!(many2))).unwrap();
        let page = h.backup_entries_get(&sid, &who, "0", "2").unwrap();
        assert_eq!(page["items"], json!([
            {"seq": 1, "cid": "dm:aa", "epoch": 1, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; 100])},
            {"seq": 2, "cid": "dm:aa", "epoch": 2, "key_id": "0123456789abcdef", "eph": u(&bpub(3)), "blob": u(&[5; 100])},
        ]));
        assert_eq!(page["next"], json!(2));
        let big = h.backup_entries_get(&sid, &who, "2", "5000").unwrap();
        assert_eq!(big["items"].as_array().unwrap().len(), PAGE_MAX as usize);
        assert_eq!(big["next"], json!(2 + PAGE_MAX));
        let rest = h.backup_entries_get(&sid, &who, &big["next"].to_string(), "1000").unwrap();
        assert_eq!(rest["items"].as_array().unwrap().len(), 3 + 2 * ITEMS_MAX - 2 - PAGE_MAX as usize);
        let end = h.backup_entries_get(&sid, &who, &rest["next"].to_string(), "1000").unwrap();
        assert_eq!((end["items"].clone(), end["next"].clone()), (json!([]), rest["next"].clone()));
        // delete: off, header and entries gone; posting is refused again; seq keeps rising after a new start
        h.backup_delete(&sid, &who).unwrap();
        assert_eq!(h.backup_get(&sid, &who).unwrap()["state"], json!("off"));
        assert_eq!(h.backup_entries_get(&sid, &who, "0", "1000").unwrap()["items"], json!([]));
        assert_eq!(h.backup_have(&sid, &who, "dm:aa").unwrap()["have"], json!([]));
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&first))), format!("409 backup-off {OFF}"));
        assert!(h.st.lock().backup_person("ann@acme.test").is_none());
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&first)).unwrap();
        let seq = h.backup_entries_get(&sid, &who, "0", "1").unwrap()["items"][0]["seq"].as_i64().unwrap();
        assert!(seq > 3 + 2 * ITEMS_MAX as i64, "{seq}");
        // a second delete answers off too
        assert_eq!(h.backup_delete(&sid, &who).unwrap()["state"], json!("off"));
        assert_eq!(h.backup_delete(&sid, &who).unwrap()["state"], json!("off"));
    }

    /// A current org policy of `org` covering `domain` with these extra fields.
    fn policy(h: &Hub, org: &str, domain: &str, extra: Value) {
        h.pc_test_policy(org, domain, extra.as_object().unwrap());
    }

    #[test]
    fn backup_policy_off_refuses_turning_it_on_but_keeps_what_is_there() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        // Standard: no policy, or a policy without `backup`, allows it
        assert_eq!(h.st.lock().backup_policy("ann@acme.test"), "person");
        policy(&h, "acme", "acme.test", json!({}));
        assert_eq!(h.st.lock().backup_policy("ann@acme.test"), "person");
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!([item("dm:aa", 1, "0123456789abcdef")]))).unwrap();
        // the org turns it off: no new header, but the backup stays readable and can still be deleted
        policy(&h, "acme", "acme.test", json!({"backup": "off"}));
        let not_allowed = format!("403 backup-not-allowed {NOT_ALLOWED}");
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_100, 0)))), not_allowed);
        assert_eq!(h.backup_get(&sid, &who).unwrap()["state"], json!("on"));
        assert_eq!(h.backup_entries_get(&sid, &who, "0", "10").unwrap()["items"].as_array().unwrap().len(), 1);
        h.backup_delete(&sid, &who).unwrap();
        assert_eq!(h.backup_get(&sid, &who).unwrap()["state"], json!("off"));
        // `person` allows it again; a government (High) relay never does, whatever the policy says
        policy(&h, "acme", "acme.test", json!({"backup": "person"}));
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_200, 0))).unwrap();
        h.st.lock().pc.government = true;
        assert_eq!(refusal(h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_300, 0)))), not_allowed);
        h.st.lock().pc.government = false;
        h.st.lock().org_book.terms.government = true;
        assert_eq!(h.st.lock().backup_policy("ann@acme.test"), "off");
    }

    #[test]
    fn backup_entries_go_with_their_conversation() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.st.lock().channels.insert("c-1".into(), json!({"id": "c-1", "kind": "private", "name": "ops", "members": ["ann@acme.test"]}));
        let items = json!([item("ch:c-1", 1, "0123456789abcdef"), item("ch:c-2", 1, "0123456789abcdef"), item("dm:aa", 1, "0123456789abcdef"), item("room:r:s", 1, "0123456789abcdef"), item("ai:ff", 1, "0123456789abcdef")]);
        h.backup_entries_post(&sid, &who, Some(&items)).unwrap();
        let cids = |h: &Hub| -> Vec<String> {
            h.backup_entries_get(&sid, &who, "0", "1000").unwrap()["items"].as_array().unwrap().iter().map(|e| e["cid"].as_str().unwrap().to_string()).collect()
        };
        let now = pj::now();
        // a channel that no longer exists (erased): its entries go; the rest are inside their retention
        h.st.lock().backup_prune(now);
        assert_eq!(cids(&h), ["ch:c-1", "dm:aa", "room:r:s", "ai:ff"]);
        // the channel is erased
        h.st.lock().channels.shift_remove("c-1");
        h.st.lock().backup_prune(now);
        assert_eq!(cids(&h), ["dm:aa", "room:r:s", "ai:ff"]);
        // call history passes (168 hours), then direct messages (30 days), then AI history (its retention, capped by
        // the 365 days of channel_days)
        h.st.lock().backup_prune(now + 169.0 * 3600.0);
        assert_eq!(cids(&h), ["dm:aa", "ai:ff"]);
        h.st.lock().backup_prune(now + 31.0 * 86400.0);
        assert_eq!(cids(&h), ["ai:ff"]);
        h.st.lock().backup_prune(now + 366.0 * 86400.0);
        assert!(cids(&h).is_empty());
        // the header stays
        assert_eq!(h.backup_get(&sid, &who).unwrap()["state"], json!("on"));
    }

    /// state.json and its journal carry the backup (an MR-1 standby copies those files, and a reader outside the
    /// relay sees the same).
    #[test]
    fn backup_is_kept_in_state_and_its_journal() {
        let dir = std::env::temp_dir().join(format!("lucid-backup-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let (who, key) = ann();
        let h = hub_in(Some(dir.clone()));
        let sid = session(&h, &who);
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 1))).unwrap();
        h.save_synced().unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!([item("dm:aa", 1, "0123456789abcdef")]))).unwrap();
        h.save_synced().unwrap();
        let kept = journal::read_state(&dir).unwrap();
        assert_eq!(kept["ext"]["backup"]["people"]["ann@acme.test"]["entries"][0]["key_id"], json!("0123456789abcdef"));
        drop(h);
        let again = hub_in(Some(dir.clone()));
        let sid = session(&again, &who);
        assert_eq!(again.backup_get(&sid, &who).unwrap()["header"], header_value_of(&kept));
        assert_eq!(again.backup_have(&sid, &who, "dm:aa").unwrap()["have"], json!([[1, "0123456789abcdef"]]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn header_value_of(state: &Obj) -> Value {
        state["ext"]["backup"]["people"]["ann@acme.test"]["header"].clone()
    }
}
