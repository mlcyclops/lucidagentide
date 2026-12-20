// MV-2d (docs/mv-2/contract-d.md sections 3, 4 and 8): a person's sealed backup of their message keys. The relay
// keeps the backup header (the backup public key, the private key wrapped under a recovery code and under passkey PRF
// secrets, signed by the device that wrote it) and the sealed entries, each signed by the device that sealed it and
// naming the pair it is sealed to (`bk`). It checks shapes, sizes, both signatures, that an entry's pair is the
// current one and that the person is party to its conversation: it holds no secret that opens either. Persisted in
// ext["backup"] as `{v, seq, people}` (people: principal -> {header, bk, entries: {"<epoch> <key_id> <cid>": {cid,
// epoch, key_id, eph, blob, bk, by_device, sig, seq, rts}}}); the entries object is the dedupe index and keeps `seq`
// order. state.json and its journal carry it, so an MR-1 standby copies it with them. Entries follow their
// conversation's retention (CE-1 11, as the chat wraps do). A child module of meet_hub: it shares the one lock.

use super::channels::members_of;
use super::sfu::e2ee_b64;
use super::*;
use crate::ce_device as cd;

const SLICE: &str = "backup";
/// `POST /v1/backup/entries`: 500 items of at most about 2600 bytes of JSON each.
pub const ENTRIES_BODY_MAX: usize = 2 * 1024 * 1024;
/// Items one `POST /v1/backup/entries` carries.
const ITEMS_MAX: usize = 500;
/// Items one `GET /v1/backup/entries` answers.
const PAGE_MAX: i64 = 1000;
/// Contract-d 8.3: entries one person keeps.
const ENTRIES_MAX: usize = 100_000;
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
const ITEM: [&str; 8] = ["cid", "epoch", "key_id", "eph", "blob", "bk", "by_device", "sig"];
const HEADER_LABEL: &[u8] = b"lucid-mv2d-header";
const ENTRY_LABEL: &[u8] = b"lucid-mv2d-entry";
const ENTRY_SIG_LABEL: &[u8] = b"lucid-mv2d-entrysig";
/// Contract-d 6 `backup.notAllowed` (403 `backup-not-allowed`).
pub const NOT_ALLOWED: &str = "Your organization does not allow message backups.";
/// 409 `backup-off`.
pub const OFF: &str = "message backup is off; turn it on first";
/// 409 `backup-rotated` (8.2): an entry sealed to a pair that is not the current header's.
pub const ROTATED: &str = "the backup was turned on again with a new key; seal to the current header";
/// 409 `backup-full` (8.3).
pub const FULL: &str = "the backup holds as many keys as it can";
/// 403 `backup-cid` (8.3).
pub const NOT_PARTY: &str = "you are not in that conversation";
const DEVICE_ONLY: &str = "a message backup belongs to a person's device certificate";
const NOT_YOUR_DEVICE: &str = "by_device must be your own device";
const BAD_SIG: &str = "sig is not your device certificate's signature of this header";
const BAD_ENTRY_SIG: &str = "sig is not your device certificate's signature of this entry";
const CID_WORDS: &str = "cid must be a conversation id (dm:, ch:, room: or ai:)";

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
    match v.and_then(Value::as_i64) {
        Some(n) if (1..=MAX).contains(&n) => Ok(n),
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

/// 16 lower-case hex: a `key_id` (of the key) or a `bk` (of the backup public key).
fn hex16(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// `bk` (8.2): the first 16 lower-case hex of SHA-256 of `bpub`.
fn bk_of(bpub: &[u8]) -> String {
    crate::codec::sha256_hex(bpub)[..16].to_string()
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

/// The bytes an entry's `sig` signs (8.2): lp("lucid-mv2d-entrysig"), the entry's section 2 `info` (lp(label),
/// lp(principal), lp(cid), u64(epoch), lp(key_id)), lp(eph), lp(blob), lp(bk); `eph` and `blob` raw, `key_id` and
/// `bk` as their hex text.
fn entry_bytes(principal: &str, cid: &str, epoch: i64, key_id: &str, eph: &[u8], blob: &[u8], bk: &str) -> Vec<u8> {
    let mut out = cd::lp(&[ENTRY_SIG_LABEL, ENTRY_LABEL, principal.as_bytes(), cid.as_bytes()]);
    out.extend_from_slice(&cd::u64b(epoch));
    out.extend(cd::lp(&[key_id.as_bytes(), eph, blob, bk.as_bytes()]));
    out
}

/// The caller's certificate signed `data` with `sig` (CE-1 `verify_sig`: standard base64 DER ECDSA).
fn signed_by(cert: Option<&cd::CeCert>, data: &[u8], sig: &Value) -> bool {
    cert.is_some_and(|c| cd::verify_sig(c, data, sig))
}

/// A checked header of the caller's own device, its `sig` verified with the caller's device certificate, and its
/// `bpub`.
fn header_of(v: Option<&Value>, who: &Identity) -> R<(Obj, Vec<u8>)> {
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
    let cert = cd::CeCert::from_pem(&who.cert_pem).ok();
    if !signed_by(cert.as_ref(), &header_bytes(&who.principal, &bpub, created, &wrap_code, &prf), sig) {
        return forbidden(BAD_SIG);
    }
    Ok((h, bpub))
}

/// A checked item of `POST /v1/backup/entries`, sealed and signed by the caller's own device (8.2).
fn item_of(v: &Value, who: &Identity, cert: Option<&cd::CeCert>) -> R<Obj> {
    let Some(i) = exactly(Some(v), &ITEM) else { return bad(format!("an item is {{{}}}", ITEM.join(", "))) };
    let cid = match i.get("cid") {
        Some(Value::String(c)) if cid_ok(c) => c.clone(),
        _ => return bad(CID_WORDS),
    };
    let epoch = whole(i.get("epoch"), "epoch")?;
    let key_id = match i.get("key_id") {
        Some(Value::String(k)) if hex16(k) => k.clone(),
        _ => return bad("key_id must be 16 lower-case hex"),
    };
    let eph = point(i.get("eph"), "eph")?;
    let blob = b64u(i.get("blob"), BLOB_MIN, BLOB_MAX, &format!("blob must be {BLOB_MIN} to {BLOB_MAX} bytes (base64url)"))?;
    let bk = match i.get("bk") {
        Some(Value::String(k)) if hex16(k) => k.clone(),
        _ => return bad("bk must be 16 lower-case hex"),
    };
    if i.get("by_device").and_then(Value::as_str) != Some(who.device.as_str()) {
        return forbidden(NOT_YOUR_DEVICE);
    }
    let sig = i.get("sig");
    e2ee_b64(sig, SIG_MIN, SIG_MAX, "sig must be a signature (base64)")?;
    let Some(sig) = sig else { return bad("sig must be a signature (base64)") };
    if !signed_by(cert, &entry_bytes(&who.principal, &cid, epoch, &key_id, &eph, &blob, &bk), sig) {
        return forbidden(BAD_ENTRY_SIG);
    }
    Ok(obj([
        ("cid", Value::from(cid)),
        ("epoch", Value::from(epoch)),
        ("key_id", Value::from(key_id)),
        ("eph", i.get("eph").cloned().unwrap_or(Value::Null)),
        ("blob", i.get("blob").cloned().unwrap_or(Value::Null)),
        ("bk", Value::from(bk)),
        ("by_device", Value::from(who.device.clone())),
        ("sig", sig.clone()),
    ]))
}

/// The dedupe key of an entry: (epoch, key_id, cid) as one string (`epoch` and `key_id` hold no space).
fn entry_key(e: &Obj) -> String {
    format!("{} {} {}", pj::as_int(e.get("epoch")).unwrap_or(0), pj::text_of(e, "key_id"), pj::text_of(e, "cid"))
}

/// A kept entry as `GET /v1/backup/entries` answers it.
fn entry_view(e: &Obj) -> Value {
    let field = |k: &str| e.get(k).cloned().unwrap_or(Value::Null);
    Value::Object(["seq", "cid", "epoch", "key_id", "eph", "blob", "bk", "by_device", "sig"].iter().map(|k| (k.to_string(), field(k))).collect())
}

fn now_ms() -> i64 {
    (pj::now() * 1000.0) as i64
}

/// A record's entries (the dedupe index, in `seq` order).
fn entries_of(rec: &Obj) -> Option<&Obj> {
    rec.get("entries").and_then(Value::as_object)
}

fn count_of(rec: Option<&Obj>) -> usize {
    rec.and_then(entries_of).map_or(0, Obj::len)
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

    /// The person's record `{header, bk, entries}`, None when they keep nothing.
    fn backup_person(&self, principal: &str) -> Option<&Obj> {
        as_obj(self.ext.get(SLICE)).and_then(|b| as_obj(b.get("people"))).and_then(|people| as_obj(people.get(principal)))
    }

    /// The person's record, made (an object, with an entries object) when missing.
    fn backup_person_mut(&mut self, principal: &str) -> &mut Obj {
        let rec = obj_mut(obj_mut(self.backup_store(), "people"), principal);
        obj_mut(rec, "entries");
        rec
    }

    /// The current header's `bk`, None while off.
    fn backup_bk(&self, principal: &str) -> Option<String> {
        self.backup_person(principal).filter(|r| r.get("header").is_some_and(Value::is_object)).map(|r| pj::text_of(r, "bk"))
    }

    /// Contract-d 4: `person` or `off` for this person (a government deployment, else the covering org policy).
    pub(super) fn backup_policy(&mut self, principal: &str) -> &'static str {
        let government = self.pc.government || self.org_book.terms.government;
        let policies = self.pc_current();
        op::backup(pc::covering(&policies, principal), government)
    }

    /// The cids of the wraps addressed to the person's devices (the person as recipient), made once per request.
    fn backup_received<'a>(&mut self, principal: &str, cache: &'a mut Option<HashSet<String>>) -> &'a HashSet<String> {
        cache.get_or_insert_with(|| {
            let prefix = format!("{principal}|");
            self.ce_part("wraps")
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .flat_map(|(_, rows)| rows.as_array().into_iter().flatten())
                .filter_map(|r| r.get("cid").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
    }

    /// The person is a member of channel `id`, or its member log names them.
    fn backup_in_channel(&mut self, principal: &str, id: &str) -> bool {
        if self.channel(id).is_none() {
            return false;
        }
        if members_of(self.channel(id)).iter().any(|m| m == principal) {
            return true;
        }
        let named = |e: &Value| e.get("by").and_then(Value::as_str) == Some(principal) || e.get("who").and_then(Value::as_array).is_some_and(|w| w.iter().any(|p| p.as_str() == Some(principal)));
        self.ce_log(id).iter().any(named)
    }

    /// The person sent a wrap of direct-message conversation `cid` to its other person (found among the directory's
    /// people once per request).
    fn backup_sent_dm(&mut self, principal: &str, cid: &str, others: &mut Option<HashMap<String, String>>) -> bool {
        let directory = &self.directory;
        let others = others.get_or_insert_with(|| directory.keys().map(|x| (ce::dm_cid(principal, x), x.clone())).collect());
        let Some(other) = others.get(cid) else { return false };
        let prefix = format!("{other}|");
        self.ce_part("wraps")
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .flat_map(|(_, rows)| rows.as_array().into_iter().flatten())
            .any(|r| r.get("cid").and_then(Value::as_str) == Some(cid) && r.get("from").and_then(|f| f.get("principal")).and_then(Value::as_str) == Some(principal))
    }

    /// Contract-d 8.3: the first of `cids` the person is not party to: `dm:` and `ch:` need CE-1 wraps to or from them
    /// or (a channel) their membership or its member log naming them; `ai:` only their own; `room:` never.
    fn backup_not_party(&mut self, principal: &str, cids: &[String]) -> Option<String> {
        let own_ai = super::ai::ai_cid(principal);
        let (mut received, mut others) = (None, None);
        let mut checked: HashSet<&str> = HashSet::new();
        for cid in cids {
            if !checked.insert(cid.as_str()) {
                continue;
            }
            let (scope, rest) = cid.split_once(':').unwrap_or((cid.as_str(), ""));
            let ok = match scope {
                "ai" => *cid == own_ai,
                "ch" => self.backup_in_channel(principal, rest) || self.backup_received(principal, &mut received).contains(cid),
                "dm" => self.backup_received(principal, &mut received).contains(cid) || self.backup_sent_dm(principal, cid, &mut others),
                _ => false,
            };
            if !ok {
                return Some(cid.clone());
            }
        }
        None
    }

    /// The retention cut (ms) of an entry of conversation `cid` kept by `principal`: the relay's retention of its
    /// scope or the signed one, whichever is later (CE-1 11, as the chat wraps); None when the conversation is gone.
    fn backup_cut(&mut self, cid: &str, principal: &str, pairs: &IndexMap<String, Vec<String>>, now: f64) -> Option<f64> {
        let (scope, rest) = cid.split_once(':').unwrap_or((cid, ""));
        let base = match scope {
            "dm" => (now - self.mail_s) * 1000.0,
            "ch" if self.channels.contains_key(rest) => (now - self.channel_s) * 1000.0,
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
            let rows = std::mem::take(obj_mut(self.backup_person_mut(&principal), "entries"));
            let before = rows.len();
            let mut kept = Obj::new();
            for (key, row) in rows {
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
                    kept.insert(key, row);
                }
            }
            dropped += before - kept.len();
            self.backup_person_mut(&principal).insert("entries".into(), Value::Object(kept));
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

    /// `POST /v1/backup {header}`: turns the backup on, or replaces its header (a passkey added or removed; a new
    /// pair deletes every entry, 8.3). 403 `backup-not-allowed` when the person's org policy says `off`.
    pub fn backup_put(&self, session: &str, who: &Identity, header: Body) -> R<Obj> {
        let mut st = self.st.lock();
        let r = (|| -> R<(&'static str, usize, usize)> {
            caller(&st, session, who)?;
            if st.backup_policy(&who.principal) == "off" {
                return Err(E::Coded(403, "backup-not-allowed", NOT_ALLOWED.into()));
            }
            let (h, bpub) = header_of(header, who)?;
            let bk = bk_of(&bpub);
            let before = st.backup_bk(&who.principal);
            let rec = st.backup_person_mut(&who.principal);
            // a new pair: the old pair's entries can no longer be opened with the new code
            let dropped = if before.as_deref() == Some(bk.as_str()) { 0 } else { std::mem::take(obj_mut(rec, "entries")).len() };
            rec.insert("header".into(), Value::Object(h));
            rec.insert("bk".into(), Value::from(bk));
            let n = count_of(Some(&*rec));
            st.dirty = true;
            Ok((if before.is_some() { "rotated" } else { "on" }, n, dropped))
        })();
        drop(st);
        self.wake();
        let (what, n, dropped) = r?;
        log_info(&format!("backup {what} principal={} device={} entries={n} dropped={dropped}", who.principal, who.device));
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
            let n = count_of(gone.as_ref().and_then(Value::as_object));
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

    /// `POST /v1/backup/entries {items}`: up to ITEMS_MAX sealed entries signed by the caller's device. One whose
    /// (cid, epoch, key_id) is kept already is skipped and its retention time refreshed. 409 `backup-off` while off,
    /// `backup-rotated` for a stale pair, `backup-full` over ENTRIES_MAX; 403 `backup-cid` for a conversation the
    /// person is not party to.
    pub fn backup_entries_post(&self, session: &str, who: &Identity, items: Body) -> R<Obj> {
        let Some(Value::Array(items)) = items.filter(|v| v.as_array().is_some_and(|a| (1..=ITEMS_MAX).contains(&a.len()))) else {
            return bad(format!("items must be a list of 1 to {ITEMS_MAX}"));
        };
        // the signatures are checked before the lock is taken
        let cert = cd::CeCert::from_pem(&who.cert_pem).ok();
        let rows = items.iter().map(|i| item_of(i, who, cert.as_ref())).collect::<R<Vec<Obj>>>()?;
        let mut st = self.st.lock();
        let r = (|| -> R<(usize, usize)> {
            caller(&st, session, who)?;
            let Some(bk) = st.backup_bk(&who.principal) else { return Err(E::Coded(409, "backup-off", OFF.into())) };
            if rows.iter().any(|r| pj::text_of(r, "bk") != bk) {
                return Err(E::Coded(409, "backup-rotated", ROTATED.into()));
            }
            let cids: Vec<String> = rows.iter().map(|r| pj::text_of(r, "cid")).collect();
            if st.backup_not_party(&who.principal, &cids).is_some() {
                return Err(E::Coded(403, "backup-cid", NOT_PARTY.into()));
            }
            let rts = now_ms();
            let mut seq = pj::as_int(st.backup_store().get("seq")).unwrap_or(0);
            let entries = obj_mut(st.backup_person_mut(&who.principal), "entries");
            let keys: Vec<String> = rows.iter().map(entry_key).collect();
            let new = {
                let mut fresh: HashSet<&str> = HashSet::new();
                keys.iter().filter(|k| !entries.contains_key(k.as_str()) && fresh.insert(k.as_str())).count()
            };
            if entries.len() + new > ENTRIES_MAX {
                return Err(E::Coded(409, "backup-full", FULL.into()));
            }
            let (mut stored, mut skipped) = (0, 0);
            for (row, key) in rows.into_iter().zip(keys) {
                match entries.get_mut(&key).and_then(Value::as_object_mut) {
                    // 8.3: a key still in use is not pruned before its messages
                    Some(kept) => {
                        kept.insert("rts".into(), Value::from(rts));
                        skipped += 1;
                    }
                    None => {
                        seq += 1;
                        entries.insert(key, Value::Object(with(&row, obj([("seq", Value::from(seq)), ("rts", Value::from(rts))]))));
                        stored += 1;
                    }
                }
            }
            st.backup_store().insert("seq".into(), Value::from(seq));
            st.dirty = true;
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
        let rows = st.backup_person(&who.principal).and_then(entries_of);
        let out: Vec<Value> = rows.into_iter().flat_map(|e| e.values()).filter_map(Value::as_object).filter(|e| pj::as_int(e.get("seq")).unwrap_or(0) > after).take(limit).map(entry_view).collect();
        let next = out.last().and_then(|e| pj::as_int(e.get("seq"))).unwrap_or(after);
        Ok(obj([("items", Value::Array(out)), ("next", Value::from(next))]))
    }

    /// `GET /v1/backup/have?cid=` -> `{have: [[epoch, key_id], ...]}`: what the person's backup holds of `cid`.
    pub fn backup_have(&self, session: &str, who: &Identity, cid: &str) -> R<Obj> {
        if !cid_ok(cid) {
            return bad(CID_WORDS);
        }
        let st = self.st.lock();
        caller(&st, session, who)?;
        let rows = st.backup_person(&who.principal).and_then(entries_of);
        let have: Vec<Value> = rows
            .into_iter()
            .flat_map(|e| e.values())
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

    const ANN: &str = "ann@acme.test";
    const ANN_D: &str = "aaaaaaaaaaaaaaaa";
    const KEY_A: &str = "0123456789abcdef";
    const KEY_B: &str = "fedcba9876543210";

    fn hub_in(dir: Option<PathBuf>) -> Hub {
        Hub::new(dir, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    /// ann's device: its identity (with a real P-256 certificate) and key.
    fn ann() -> (Identity, cd::DeviceKey) {
        let (cert, key) = crate::meet_console_port::tests::self_signed("ann");
        let who = Identity { principal: ANN.into(), name: "ANN".into(), device: ANN_D.into(), cert_pem: cert, ..Default::default() };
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

    /// A header for the pair `bpub(pair)` signed by `key` for `who` with `passkeys` prf entries.
    fn header_for(who: &Identity, key: &cd::DeviceKey, pair: u8, created: i64, passkeys: usize) -> Value {
        let prf: Vec<[Vec<u8>; 3]> = (0..passkeys).map(|i| [vec![i as u8 + 1; 16], vec![7; SALT], vec![8; WRAP]]).collect();
        let (b, wrap) = (bpub(pair), vec![9u8; WRAP]);
        let sig = key.sign(&header_bytes(&who.principal, &b, created, &wrap, &prf)).unwrap();
        let prf: Vec<Value> = prf.iter().map(|[c, s, w]| json!({"cred_id": u(c), "prf_salt": u(s), "wrap_prf": u(w)})).collect();
        json!({"bpub": u(&b), "created": created, "by_device": who.device, "wrap_code": u(&wrap), "prf": prf, "sig": sig})
    }

    fn header(who: &Identity, key: &cd::DeviceKey, created: i64, passkeys: usize) -> Value {
        header_for(who, key, 2, created, passkeys)
    }

    /// An entry sealed to the pair `bpub(pair)` and signed by `key`.
    fn item_for(who: &Identity, key: &cd::DeviceKey, pair: u8, cid: &str, epoch: i64, key_id: &str) -> Value {
        let (eph, blob, bk) = (bpub(3), vec![5u8; 100], bk_of(&bpub(pair)));
        let sig = key.sign(&entry_bytes(&who.principal, cid, epoch, key_id, &eph, &blob, &bk)).unwrap();
        json!({"cid": cid, "epoch": epoch, "key_id": key_id, "eph": u(&eph), "blob": u(&blob), "bk": bk, "by_device": who.device, "sig": sig})
    }

    fn item(who: &Identity, key: &cd::DeviceKey, cid: &str, epoch: i64, key_id: &str) -> Value {
        item_for(who, key, 2, cid, epoch, key_id)
    }

    fn mine() -> String {
        super::super::ai::ai_cid(ANN)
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
        // a new header of the same pair (a passkey removed) replaces the old one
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
        let point_words = "400 bpub must be an uncompressed P-384 point (base64url)";
        assert_eq!(shape("bpub", json!(u(&[4; 96]))), point_words);
        assert_eq!(shape("bpub", json!(u(&bpub(2)) + "=")), point_words);
        assert_eq!(shape("bpub", json!(pj::b64(&bpub(2)))), point_words, "standard base64 with padding");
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
        let ben = Identity { principal: "ben@acme.test".into(), device: "bbbbbbbbbbbbbbbb".into(), ..Default::default() };
        assert_eq!(refusal(h.backup_get(&sid, &ben)), "403 that session belongs to someone else");
        let legacy = Identity { device: String::new(), ..who.clone() };
        assert_eq!(refusal(h.backup_get(&sid, &legacy)), format!("403 {DEVICE_ONLY}"));
    }

    #[test]
    fn backup_entries_dedupe_refresh_page_and_refuse_while_off() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        let cid = mine();
        let first = json!([item(&who, &key, &cid, 1, KEY_A)]);
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&first))), format!("409 backup-off {OFF}"));
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 1))).unwrap();
        let answer = h.backup_entries_post(&sid, &who, Some(&first)).unwrap();
        assert_eq!((answer["stored"].clone(), answer["skipped"].clone()), (json!(1), json!(0)));
        // the same (cid, epoch, key_id) again, also twice in one call, is skipped; another epoch or key is not
        let again = json!([item(&who, &key, &cid, 1, KEY_A), item(&who, &key, &cid, 2, KEY_A), item(&who, &key, &cid, 1, KEY_B), item(&who, &key, &cid, 2, KEY_A)]);
        let answer = h.backup_entries_post(&sid, &who, Some(&again)).unwrap();
        assert_eq!((answer["stored"].clone(), answer["skipped"].clone()), (json!(2), json!(2)));
        assert_eq!(h.backup_have(&sid, &who, &cid).unwrap()["have"], json!([[1, KEY_A], [2, KEY_A], [1, KEY_B]]));
        assert_eq!(h.backup_have(&sid, &who, "ch:c-1").unwrap()["have"], json!([]));
        // a duplicate refreshes the kept entry's retention time (8.3), nothing else of it
        let rts = |h: &Hub| h.st.lock().backup_person(ANN).and_then(entries_of).unwrap()[&format!("1 {KEY_A} {cid}")]["rts"].as_i64().unwrap();
        let kept_sig = h.backup_entries_get(&sid, &who, "0", "1").unwrap()["items"][0]["sig"].clone();
        obj_mut(h.st.lock().backup_person_mut(ANN), "entries").get_mut(&format!("1 {KEY_A} {cid}")).unwrap()["rts"] = json!(5);
        assert_eq!(rts(&h), 5);
        h.backup_entries_post(&sid, &who, Some(&first)).unwrap();
        assert!(rts(&h) > 5);
        assert_eq!(h.backup_entries_get(&sid, &who, "0", "1").unwrap()["items"][0]["sig"], kept_sig);
        // bad items refuse the whole call
        let with_field = |k: &str, v: Value| {
            let mut x = item(&who, &key, &cid, 3, KEY_A);
            x[k] = v;
            refusal(h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &cid, 4, KEY_A), x]))))
        };
        assert_eq!(with_field("key_id", json!("0123456789ABCDEF")), "400 key_id must be 16 lower-case hex");
        assert_eq!(with_field("eph", json!(u(&[4; 65]))), "400 eph must be an uncompressed P-384 point (base64url)");
        let blob_words = format!("400 blob must be {BLOB_MIN} to {BLOB_MAX} bytes (base64url)");
        assert_eq!(with_field("blob", json!(u(&[5u8; BLOB_MIN - 1]))), blob_words);
        assert_eq!(with_field("blob", json!(u(&[5u8; BLOB_MAX + 1]))), blob_words);
        assert_eq!(with_field("cid", json!("xx:aa")), format!("400 {CID_WORDS}"));
        assert_eq!(with_field("epoch", json!(0)), format!("400 epoch must be a whole number from 1 to {MAX}"));
        assert_eq!(with_field("bk", json!("ABC")), "400 bk must be 16 lower-case hex");
        // 8.2: the sealing device's own id and signature
        assert_eq!(with_field("by_device", json!("bbbbbbbbbbbbbbbb")), format!("403 {NOT_YOUR_DEVICE}"));
        assert_eq!(with_field("blob", json!(u(&[6; 100]))), format!("403 {BAD_ENTRY_SIG}"), "the blob it signed changed");
        let (_, other_key) = ann();
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &other_key, &cid, 3, KEY_A)])))), format!("403 {BAD_ENTRY_SIG}"));
        let over: Vec<Value> = (0..=ITEMS_MAX).map(|i| item(&who, &key, &cid, i as i64 + 1, KEY_A)).collect();
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!(over)))), format!("400 items must be a list of 1 to {ITEMS_MAX}"));
        assert_eq!(h.backup_entries_get(&sid, &who, "0", "1000").unwrap()["items"].as_array().unwrap().len(), 3, "the refused calls kept nothing");
        // paging: seq rises by one per stored entry, `next` is the last seq given, limit at most PAGE_MAX
        let many: Vec<Value> = (0..ITEMS_MAX).map(|i| item(&who, &key, &cid, i as i64 + 10, KEY_A)).collect();
        let many2: Vec<Value> = (0..ITEMS_MAX).map(|i| item(&who, &key, &cid, i as i64 + 10, KEY_B)).collect();
        h.backup_entries_post(&sid, &who, Some(&json!(many))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!(many2))).unwrap();
        let page = h.backup_entries_get(&sid, &who, "0", "2").unwrap();
        let sent = again.as_array().unwrap();
        let view = |seq: i64, sent: &Value| {
            let mut v = sent.clone();
            v["seq"] = json!(seq);
            v
        };
        assert_eq!(page["items"], json!([view(1, &first[0]), view(2, &sent[1])]));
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
        assert_eq!(h.backup_have(&sid, &who, &cid).unwrap()["have"], json!([]));
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&first))), format!("409 backup-off {OFF}"));
        assert!(h.st.lock().backup_person(ANN).is_none());
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&first)).unwrap();
        let seq = h.backup_entries_get(&sid, &who, "0", "1").unwrap()["items"][0]["seq"].as_i64().unwrap();
        assert!(seq > 3 + 2 * ITEMS_MAX as i64, "{seq}");
        // a second delete answers off too
        assert_eq!(h.backup_delete(&sid, &who).unwrap()["state"], json!("off"));
        assert_eq!(h.backup_delete(&sid, &who).unwrap()["state"], json!("off"));
    }

    /// 8.2 and 8.3: entries name the current pair; a header with a new pair deletes the old pair's entries.
    #[test]
    fn backup_entries_follow_the_current_pair() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        let cid = mine();
        h.backup_put(&sid, &who, Some(&header_for(&who, &key, 2, 1_796_000_000, 1))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!([item_for(&who, &key, 2, &cid, 1, KEY_A)]))).unwrap();
        let stale = json!([item_for(&who, &key, 2, &cid, 2, KEY_A), item_for(&who, &key, 7, &cid, 3, KEY_A)]);
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&stale))), format!("409 backup-rotated {ROTATED}"));
        // the same pair (a passkey added) keeps the entries
        h.backup_put(&sid, &who, Some(&header_for(&who, &key, 2, 1_796_000_100, 2))).unwrap();
        assert_eq!(h.backup_have(&sid, &who, &cid).unwrap()["have"], json!([[1, KEY_A]]));
        // a new pair deletes them; entries of the old pair are refused, of the new one taken
        h.backup_put(&sid, &who, Some(&header_for(&who, &key, 7, 1_796_000_200, 0))).unwrap();
        assert_eq!(h.backup_have(&sid, &who, &cid).unwrap()["have"], json!([]));
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!([item_for(&who, &key, 2, &cid, 1, KEY_A)])))), format!("409 backup-rotated {ROTATED}"));
        let answer = h.backup_entries_post(&sid, &who, Some(&json!([item_for(&who, &key, 7, &cid, 1, KEY_A)]))).unwrap();
        assert_eq!(answer["stored"], json!(1));
        assert_eq!(h.backup_entries_get(&sid, &who, "0", "10").unwrap()["items"][0]["bk"], json!(bk_of(&bpub(7))));
    }

    /// 8.3: at most ENTRIES_MAX entries per person; duplicates still pass at the cap.
    #[test]
    fn backup_entries_stop_at_the_cap() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        let cid = mine();
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &cid, 1, KEY_A)]))).unwrap();
        {
            let mut st = h.st.lock();
            let entries = obj_mut(st.backup_person_mut(ANN), "entries");
            for n in 0..ENTRIES_MAX - 2 {
                entries.insert(format!("{} {KEY_B} {cid}", n + 100), json!({"cid": cid, "epoch": n + 100, "key_id": KEY_B, "seq": n + 2, "rts": 1}));
            }
        }
        let two = json!([item(&who, &key, &cid, 2, KEY_A), item(&who, &key, &cid, 3, KEY_A)]);
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&two))), format!("409 backup-full {FULL}"));
        let one = json!([item(&who, &key, &cid, 2, KEY_A), item(&who, &key, &cid, 1, KEY_A), item(&who, &key, &cid, 2, KEY_A)]);
        let answer = h.backup_entries_post(&sid, &who, Some(&one)).unwrap();
        assert_eq!((answer["stored"].clone(), answer["skipped"].clone()), (json!(1), json!(2)));
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &cid, 3, KEY_A)])))), format!("409 backup-full {FULL}"));
        let answer = h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &cid, 1, KEY_A)]))).unwrap();
        assert_eq!(answer["skipped"], json!(1), "a duplicate at the cap refreshes its entry");
    }

    /// 8.3: only conversations the person is party to.
    #[test]
    fn backup_entries_only_of_the_persons_conversations() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        for p in ["ben@acme.test", "cy@acme.test", "dee@acme.test"] {
            let other = Identity { principal: p.into(), name: p.into(), device: "bbbbbbbbbbbbbbbb".into(), ..Default::default() };
            h.hello(&other, "", &Obj::new()).unwrap();
        }
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        let (with_ben, with_cy, with_dee) = (ce::dm_cid(ANN, "ben@acme.test"), ce::dm_cid(ANN, "cy@acme.test"), ce::dm_cid(ANN, "dee@acme.test"));
        {
            let mut st = h.st.lock();
            // a channel ann is in, one whose member log names her (she left), one she was never in
            st.channels.insert("c-1".into(), json!({"id": "c-1", "kind": "private", "name": "ops", "members": [ANN]}));
            st.channels.insert("c-2".into(), json!({"id": "c-2", "kind": "private", "name": "old", "members": ["ben@acme.test"]}));
            st.channels.insert("c-3".into(), json!({"id": "c-3", "kind": "private", "name": "other", "members": ["ben@acme.test"]}));
            st.ce_part("logs").insert("c-2".into(), json!([{"seq": 1, "op": "baseline", "by": "ben@acme.test", "who": ["ben@acme.test", ANN]}]));
            // ben wrapped a key of their DM to ann; ann wrapped a key of her DM with cy to cy; dee and ben's DM is not hers
            st.ce_part("wraps").insert(format!("{ANN}|{ANN_D}"), json!([{"cid": with_ben, "from": {"principal": "ben@acme.test"}, "seq": 1}]));
            st.ce_part("wraps").insert("cy@acme.test|bbbbbbbbbbbbbbbb".into(), json!([{"cid": with_cy, "from": {"principal": ANN}, "seq": 2}]));
            st.ce_part("wraps").insert("dee@acme.test|bbbbbbbbbbbbbbbb".into(), json!([{"cid": with_dee, "from": {"principal": "ben@acme.test"}, "seq": 3}]));
        }
        let post = |cid: &str| refusal(h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, cid, 1, KEY_A)]))));
        for ok in [mine(), "ch:c-1".to_string(), "ch:c-2".to_string(), with_ben.clone(), with_cy.clone()] {
            assert_eq!(post(&ok), "ok", "{ok}");
        }
        let refused = format!("403 backup-cid {NOT_PARTY}");
        for not_hers in [super::super::ai::ai_cid("ben@acme.test"), "ch:c-3".to_string(), "ch:c-9".to_string(), with_dee, ce::dm_cid("ben@acme.test", "cy@acme.test"), "room:r:s".to_string()] {
            assert_eq!(post(&not_hers), refused, "{not_hers}");
        }
        // one conversation that is not hers refuses the whole call
        let mixed = json!([item(&who, &key, &mine(), 9, KEY_A), item(&who, &key, "ch:c-3", 9, KEY_A)]);
        assert_eq!(refusal(h.backup_entries_post(&sid, &who, Some(&mixed))), refused);
        assert_eq!(h.backup_have(&sid, &who, &mine()).unwrap()["have"], json!([[1, KEY_A]]));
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
        assert_eq!(h.st.lock().backup_policy(ANN), "person");
        policy(&h, "acme", "acme.test", json!({}));
        assert_eq!(h.st.lock().backup_policy(ANN), "person");
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &mine(), 1, KEY_A)]))).unwrap();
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
        assert_eq!(h.st.lock().backup_policy(ANN), "off");
    }

    #[test]
    fn backup_entries_go_with_their_conversation() {
        let h = hub_in(None);
        let (who, key) = ann();
        let sid = session(&h, &who);
        h.hello(&Identity { principal: "ben@acme.test".into(), name: "BEN".into(), device: "bbbbbbbbbbbbbbbb".into(), ..Default::default() }, "", &Obj::new()).unwrap();
        h.backup_put(&sid, &who, Some(&header(&who, &key, 1_796_000_000, 0))).unwrap();
        let dm = ce::dm_cid(ANN, "ben@acme.test");
        {
            let mut st = h.st.lock();
            for id in ["c-1", "c-2"] {
                st.channels.insert(id.into(), json!({"id": id, "kind": "private", "name": id, "members": [ANN]}));
            }
            st.ce_part("wraps").insert(format!("{ANN}|{ANN_D}"), json!([{"cid": dm, "from": {"principal": "ben@acme.test"}, "seq": 1}]));
        }
        let items = json!([item(&who, &key, "ch:c-1", 1, KEY_A), item(&who, &key, "ch:c-2", 1, KEY_A), item(&who, &key, &dm, 1, KEY_A), item(&who, &key, &mine(), 1, KEY_A)]);
        h.backup_entries_post(&sid, &who, Some(&items)).unwrap();
        let cids = |h: &Hub| -> Vec<String> {
            h.backup_entries_get(&sid, &who, "0", "1000").unwrap()["items"].as_array().unwrap().iter().map(|e| e["cid"].as_str().unwrap().to_string()).collect()
        };
        let now = pj::now();
        h.st.lock().backup_prune(now);
        assert_eq!(cids(&h), ["ch:c-1", "ch:c-2", dm.as_str(), mine().as_str()]);
        // a channel is erased: its entries go
        h.st.lock().channels.shift_remove("c-2");
        h.st.lock().backup_prune(now);
        assert_eq!(cids(&h), ["ch:c-1", dm.as_str(), mine().as_str()]);
        // direct messages pass (30 days), then channels and AI history (365 days of channel_days)
        h.st.lock().backup_prune(now + 31.0 * 86400.0);
        assert_eq!(cids(&h), ["ch:c-1", mine().as_str()]);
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
        h.backup_entries_post(&sid, &who, Some(&json!([item(&who, &key, &mine(), 1, KEY_A)]))).unwrap();
        h.save_synced().unwrap();
        let kept = journal::read_state(&dir).unwrap();
        let rec = &kept["ext"]["backup"]["people"][ANN];
        assert_eq!(rec["entries"][format!("1 {KEY_A} {}", mine())]["key_id"], json!(KEY_A));
        let header_kept = rec["header"].clone();
        drop(h);
        let again = hub_in(Some(dir.clone()));
        let sid = session(&again, &who);
        assert_eq!(again.backup_get(&sid, &who).unwrap()["header"], header_kept);
        assert_eq!(again.backup_have(&sid, &who, &mine()).unwrap()["have"], json!([[1, KEY_A]]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
