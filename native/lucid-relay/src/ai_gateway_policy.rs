// Contract AI-1 sections 1 (read side), 2 and 6.2 for the AI gateway: the `ai` key of the pinned org policy and the
// AI map it names, verified exactly as a device does (meet_org_policy::verify and verify_ai_map: chain to the org
// CA, signer policy, `seq` not lower than pinned, `expires`), kept as (policy, map) pairs on disk with the
// 10-minute window after a new pin (both pairs kept, so a restart inside the window keeps it), and the `who` answers
// of the relay cached 5 minutes (6.4).

use crate::meet_org_policy as op;
use crate::meet_x509::{Cert, Crl};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub type Obj = Map<String, Value>;

/// 6.2: requests made under the previous policy hash are taken this long after a new pin.
pub const WINDOW_MS: i64 = 10 * 60 * 1000;
/// 6.4: the gateway caches an `allowed` answer at most this long.
pub const WHO_TTL_MS: i64 = 5 * 60 * 1000;

/// What the gateway reads from `ai` (the shape was checked by `check_policy`).
#[derive(Clone, Debug, Default)]
pub struct Ai {
    pub enabled: bool,
    /// Computers' route order (R6.1: may be empty, transcription only).
    pub order: Vec<String>,
    /// R6.1: the iPhone and Android route order; None means `order`.
    pub phone_order: Option<Vec<String>>,
    pub classes: Vec<String>,
    pub cui_classes: Vec<String>,
    pub default_class: String,
    pub frontier_classes: Vec<String>,
    pub redact_for_frontier: Vec<String>,
    pub access: String,
    pub asksage_only: bool,
    pub models_allowed: Vec<String>,
    pub models_denied: Vec<String>,
    pub deadline_search: u64,
    pub deadline_catch_up: u64,
    pub usd_month: u64,
    pub usd_user_day: u64,
    pub map_sha256: String,
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

impl Ai {
    pub fn read(policy: &Obj) -> Result<Ai, String> {
        let ai = policy.get("ai").and_then(Value::as_object).ok_or("this organization's policy has no ai key, so org AI is off")?;
        let models = ai.get("models");
        Ok(Ai {
            enabled: ai.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            order: strings(ai.get("order")),
            phone_order: ai.get("phone_order").map(|v| strings(Some(v))),
            classes: strings(ai.get("classes")),
            cui_classes: strings(ai.get("cui_classes")),
            default_class: ai.get("default_class").and_then(Value::as_str).unwrap_or_default().to_string(),
            frontier_classes: strings(ai.get("frontier_classes")),
            redact_for_frontier: strings(ai.get("redact_for_frontier")),
            access: ai.get("frontier").and_then(|f| f.get("access")).and_then(Value::as_str).unwrap_or("none").to_string(),
            asksage_only: models.and_then(|m| m.get("asksageOnly")).and_then(Value::as_bool).unwrap_or(false),
            models_allowed: strings(models.and_then(|m| m.get("allowed"))),
            models_denied: strings(models.and_then(|m| m.get("denied"))),
            deadline_search: ai.get("deadlines_ms").and_then(|d| d.get("search")).and_then(Value::as_u64).unwrap_or(0),
            deadline_catch_up: ai.get("deadlines_ms").and_then(|d| d.get("catch_up")).and_then(Value::as_u64).unwrap_or(0),
            usd_month: ai.get("budgets").and_then(|b| b.get("frontier_usd_month")).and_then(Value::as_u64).unwrap_or(0),
            usd_user_day: ai.get("budgets").and_then(|b| b.get("frontier_usd_user_day")).and_then(Value::as_u64).unwrap_or(0),
            map_sha256: ai.get("map_sha256").and_then(Value::as_str).unwrap_or_default().to_string(),
        })
    }

    /// The position of a class in `classes` (its sensitivity), None for a label outside them.
    pub fn rank(&self, class: &str) -> Option<usize> {
        self.classes.iter().position(|c| c == class)
    }

    /// R6.3: the route order for a kind of device: `phone_order` (else `order`) for a phone, `order` for a computer.
    pub fn order_for(&self, device: &str) -> &[String] {
        match (device, &self.phone_order) {
            ("phone", Some(p)) => p,
            _ => &self.order,
        }
    }

    pub fn deadline(&self, key: &str) -> u64 {
        if key == "search" {
            self.deadline_search
        } else {
            self.deadline_catch_up
        }
    }
}

/// One gateway entry of the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayEntry {
    pub url: String,
    pub principal: String,
    pub device: String,
    pub spki: String,
    /// R6.2: base64 SubjectPublicKeyInfo DER of the gateway's seal key ("" when the map gives none).
    pub seal: String,
}

/// What the gateway reads from the AI map (checked by `check_ai_map` against its policy).
#[derive(Clone, Debug, Default)]
pub struct AiMap {
    pub org: String,
    pub seq: i64,
    pub gateways: Vec<GatewayEntry>,
    pub channel_classes: HashMap<String, String>,
    pub excluded: HashSet<String>,
}

impl AiMap {
    pub fn read(map: &Value) -> AiMap {
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        AiMap {
            org: s(map, "org"),
            seq: map.get("seq").and_then(Value::as_i64).unwrap_or(0),
            gateways: map.get("gateways").and_then(Value::as_array).into_iter().flatten().map(|g| GatewayEntry { url: s(g, "url"), principal: s(g, "principal"), device: s(g, "device"), spki: s(g, "spki"), seal: s(g, "seal") }).collect(),
            channel_classes: map.get("channel_classes").and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|c| (k.clone(), c.to_string()))).collect()).unwrap_or_default(),
            excluded: strings(map.get("excluded_channels")).into_iter().collect(),
        }
    }
}

/// One verified (policy, map) pair.
#[derive(Clone, Debug)]
pub struct Pair {
    pub policy_hash: String,
    map_hash: String,
    pub policy: Obj,
    pub policy_seq: i64,
    pub expires: i64,
    pub ai: Ai,
    pub map: AiMap,
    /// The wires as fetched (kept on disk and re-verified at start): `{"policy": {signed}, "map": {signed},
    /// "signer_policy": {...}}`.
    pub wires: Value,
}

impl Pair {
    /// A pair from objects that were already verified (tests build pairs from unsigned objects this way).
    pub fn from_parts(policy_hash: &str, policy: Obj, map: &Value, wires: Value) -> Result<Pair, String> {
        let ai = Ai::read(&policy)?;
        Ok(Pair {
            policy_hash: policy_hash.to_string(),
            map_hash: op::ai_map_hash(map.as_object().ok_or("the AI map must be an object")?),
            policy_seq: policy.get("seq").and_then(Value::as_i64).unwrap_or(0),
            expires: policy.get("expires").and_then(Value::as_i64).unwrap_or(0),
            ai,
            map: AiMap::read(map),
            policy,
            wires,
        })
    }

    /// True when the principal's domain is one of the policy's (`covered`).
    pub fn covers(&self, principal: &str) -> bool {
        op::covers(&self.policy, principal)
    }

    /// Whether this gateway (principal and device) is one of the map's gateways.
    pub fn lists_gateway(&self, principal: &str, device: &str) -> bool {
        self.gateway(principal, device).is_some()
    }

    /// This gateway's entry in the map.
    pub fn gateway(&self, principal: &str, device: &str) -> Option<&GatewayEntry> {
        self.map.gateways.iter().find(|g| g.principal == principal && g.device == device)
    }
}

/// What the gateway trusts: the org CA root, the signer's previous intermediate serial, and the root's CRL.
pub struct Trust<'a> {
    pub roots: &'a [Cert],
    pub crls: &'a [Crl],
    pub previous_serial: &'a str,
}

impl Trust<'_> {
    /// The root that signed this signer policy, and that root's current CRL.
    fn root_for(&self, signer_policy: &Obj, now: i64) -> Result<(&Cert, &Crl), String> {
        let root = self.roots.iter().find(|r| op::verify_signer_policy(r, signer_policy)).ok_or("the signer policy is not signed by this organization's root")?;
        let crl = self.crls.iter()
            .filter(|c| c.issuer == root.subject && c.this_update <= now && c.signature_valid(&root.spki))
            .reduce(|a, b| if crate::meet_tls::crl_later(b, a) { b } else { a })
            .filter(|c| c.next_update.is_some_and(|until| until > now))
            .ok_or("the organization's current root revocation list is required")?;
        Ok((root, crl))
    }
}

/// 6.2: verify a policy and the map it names as a device does: the policy (`verify`), not expired, of `org`, with an
/// `ai` key; the map (`verify_ai_map`) whose signed-bytes hash is the policy's `map_sha256`, its fields against the
/// policy (`check_ai_map`); and this gateway listed in the map.
pub fn verify_pair(wires: &Value, trust: &Trust, org: &str, me: (&str, &str), now: f64) -> Result<Pair, String> {
    let signer_policy = wires.get("signer_policy").and_then(Value::as_object).ok_or("the relay sent no signer policy")?;
    let (root, crl) = trust.root_for(signer_policy, now as i64)?;
    let root_crl = Some(crl);
    let pol = op::verify(&wires["policy"], root, signer_policy, root_crl, trust.previous_serial, now).map_err(|e| format!("the org policy does not verify: {e}"))?;
    if pol.org != org {
        return Err(format!("the relay sent the policy of {}, not {org}", pol.org));
    }
    if op::expired(&pol.policy, now) {
        return Err("the org policy has expired".into());
    }
    let m = op::verify_ai_map(&wires["map"], root, signer_policy, root_crl, trust.previous_serial, now, Some(&pol.policy)).map_err(|e| format!("the AI map does not verify: {e}"))?;
    op::check_ai_map_named(&pol.policy, &m.hash).map_err(|e| format!("the AI map is not the one the policy names: {e}"))?;
    let mut pair = Pair::from_parts(&pol.hash, pol.policy, &m.wire["map"], wires.clone())?;
    // An otherwise valid cached pair is unusable once its revocation evidence expires.
    pair.expires = pair.expires.min(crl.next_update.ok_or("the root revocation list has no expiry")?);
    if !pair.lists_gateway(me.0, me.1) {
        return Err("this gateway is not in the organization's AI map".into());
    }
    Ok(pair)
}

/// Deny-only state. It never makes a pair eligible to serve.
#[derive(PartialEq, Eq)]
struct Floor {
    policy: i64,
    map: i64,
    policy_hash: String,
    map_hash: String,
}

impl Floor {
    fn of(pair: &Pair) -> Self {
        Self { policy: pair.policy_seq, map: pair.map.seq, policy_hash: pair.policy_hash.clone(), map_hash: pair.map_hash.clone() }
    }

    fn read(doc: &Value) -> Result<Self, String> {
        let bad = "the pinned sequence floors cannot be recovered; restore a verified copy of pins.json";
        let seq = |v: &Value| v.as_i64().filter(|n| *n > 0).ok_or(bad);
        if let Some(f) = doc.get("floor") {
            let hash = |v: &Value| v.as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_owned).ok_or(bad);
            return Ok(Self { policy: seq(&f["policy"])?, map: seq(&f["map"])?, policy_hash: hash(&f["policy_hash"])?, map_hash: hash(&f["map_hash"])? });
        }
        // Legacy pins have no separate high-water mark. Even if now expired or revoked, the
        // stored signed bodies may restrict a subsequent pin. Never use these bytes to serve.
        let w = &doc["current"]["wires"];
        let policy = &w["policy"]["policy"];
        let map = &w["map"]["map"];
        op::canonical_json(policy)?;
        op::canonical_json(map)?;
        let map_hash = op::ai_map_hash(map.as_object().ok_or(bad)?);
        if policy["ai"]["map_sha256"] != map_hash {
            return Err(bad.into());
        }
        Ok(Self {
            policy: seq(&policy["seq"])?, map: seq(&map["seq"])?,
            policy_hash: crate::codec::sha256_hex(&op::signed_bytes(policy.as_object().ok_or(bad)?)), map_hash,
        })
    }
}

#[derive(Default)]
struct PinState {
    floor: Option<Floor>,
    pinned_ms: i64,
    current: Option<Pair>,
    previous: Option<Pair>,
}

/// The pinned pairs: the current one (and when it was pinned) and the one before it.
pub struct Pins {
    path: Option<PathBuf>,
    st: Mutex<PinState>,
}

/// Why a request's policy hash is not taken (409 `unverified`).
pub const UNVERIFIED: &str = "the AI gateway does not hold that policy; refresh the organization's policy and ask again";
pub const NO_POLICY: &str = "the AI gateway has no verified policy for its organization";

impl Pins {
    /// Only a missing file denotes first use. Invalid or expired wires never authorize requests,
    /// but the last accepted sequences still constrain every refresh, including after restart.
    pub fn open(path: Option<PathBuf>, verify: &dyn Fn(&Value) -> Result<Pair, String>) -> Result<Pins, String> {
        let pins = Pins { path, st: Mutex::new(PinState::default()) };
        pins.reverify(verify)?;
        Ok(pins)
    }

    pub fn reverify(&self, verify: &dyn Fn(&Value) -> Result<Pair, String>) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let mut st = self.st.lock();
        st.current = None;
        st.previous = None;
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && st.floor.is_none() && !path.is_symlink() => return Ok(()),
            Err(e) => return Err(format!("cannot read pins.json: {e}")),
        };
        let v: Value = serde_json::from_slice(&data).map_err(|_| "pins.json is not JSON; restore a verified copy")?;
        let floor = Floor::read(&v)?;
        if st.floor.as_ref().is_some_and(|f| f != &floor) {
            return Err("the stored sequence floors changed outside the gateway".into());
        }
        st.pinned_ms = v["current"]["pinned_ms"].as_i64().ok_or("missing pin time in pins.json")?;
        let current = verify(&v["current"]["wires"]).ok();
        if current.as_ref().is_some_and(|p| Floor::of(p) != floor) {
            return Err("the stored sequence floors do not match the verified pair".into());
        }
        st.previous = v["previous"].get("wires").and_then(|w| verify(w).ok());
        st.floor = Some(floor);
        st.current = current;
        Ok(())
    }

    fn save(&self, current: &Pair, pinned_ms: i64, previous: Option<&Pair>) -> std::io::Result<()> {
        let Some(p) = &self.path else { return Ok(()) };
        let v = json!({
            "floor": {"policy": current.policy_seq, "map": current.map.seq, "policy_hash": current.policy_hash, "map_hash": current.map_hash},
            "current": {"wires": current.wires, "pinned_ms": pinned_ms},
            "previous": previous.map(|p| json!({"wires": p.wires})).unwrap_or(Value::Null),
        });
        crate::meet_tls::write_atomic(p, v.to_string().as_bytes())
    }

    /// Pin a newly verified pair: the same policy changes nothing; a lower policy or map `seq` (or the same policy
    /// `seq` with other bytes) is refused; otherwise the current pair becomes the previous one and the window starts.
    /// The new pins are written to `pins.json` before they are taken: when they cannot be, Err and nothing changes
    /// (a restart must never return to an older policy than the one in force).
    pub fn pin(&self, pair: Pair, now_ms: i64) -> Result<bool, String> {
        let mut st = self.st.lock();
        if pair.expires <= now_ms.div_euclid(1000) {
            return Err("the verified pair has expired".into());
        }
        let next = Floor::of(&pair);
        if let Some(f) = &st.floor {
            if next.policy < f.policy || (next.policy == f.policy && next != *f) {
                return Err(format!("the relay's policy conflicts with pinned seq {}", f.policy));
            }
            if next.map < f.map || (next.map == f.map && next.map_hash != f.map_hash) {
                return Err(format!("the relay's AI map conflicts with pinned seq {}", f.map));
            }
            if next == *f && st.current.is_some() {
                return Ok(false);
            }
        }
        let restoring = st.floor.as_ref() == Some(&next);
        let pinned_ms = if restoring { st.pinned_ms } else { now_ms };
        let previous = if restoring { st.previous.as_ref() } else { st.current.as_ref() };
        self.save(&pair, pinned_ms, previous).map_err(|e| format!("cannot keep the pinned policy: {e}"))?;
        if let Some(dir) = self.path.as_deref().and_then(|p| p.parent()).filter(|p| !p.as_os_str().is_empty()) {
            if let Err(e) = crate::connector_seal::sync_dir(dir) {
                // Rename succeeded but persistence is uncertain. Do not serve or let the next
                // refresh move below the highest sequence that could be on disk.
                *st = PinState { floor: Some(next), pinned_ms, ..PinState::default() };
                return Err(format!("cannot sync the pinned policy directory: {e}"));
            }
        }
        if !restoring {
            st.previous = st.current.take();
        }
        st.floor = Some(next);
        st.pinned_ms = pinned_ms;
        st.current = Some(pair);
        Ok(true)
    }

    /// 6.2: the pairs a request under `hash` must pass. Outside the window only the current pair, and only for its
    /// own hash. Inside the window (the previous pair still unexpired) a request under either hash must pass both.
    /// Err is the refusal: no current pair or an expired one (`unverified` for everyone), or an unknown hash.
    pub fn pairs_for(&self, hash: &str, now_ms: i64) -> Result<Vec<Pair>, &'static str> {
        let st = self.st.lock();
        let cur = st.current.as_ref().ok_or(NO_POLICY)?;
        let now = now_ms.div_euclid(1000);
        if cur.expires <= now {
            return Err(NO_POLICY);
        }
        let prev = st.previous.as_ref().filter(|p| now_ms < st.pinned_ms.saturating_add(WINDOW_MS) && p.expires > now);
        match prev {
            Some(p) if hash == cur.policy_hash || hash == p.policy_hash => Ok(vec![p.clone(), cur.clone()]),
            None if hash == cur.policy_hash => Ok(vec![cur.clone()]),
            _ => Err(UNVERIFIED),
        }
    }

    /// The current pair (usage, budgets, estimate).
    pub fn current(&self) -> Option<Pair> {
        self.st.lock().current.as_ref().filter(|p| p.expires > crate::codec::now_ms().div_euclid(1000)).cloned()
    }
}

/// 6.4: `allowed` answers of the relay, kept at most 5 minutes.
#[derive(Default)]
pub struct WhoCache {
    m: Mutex<HashMap<String, (bool, i64)>>,
}

impl WhoCache {
    pub fn get(&self, principal: &str, now_ms: i64) -> Option<bool> {
        self.m.lock().get(principal).filter(|(_, at)| now_ms - at < WHO_TTL_MS).map(|(a, _)| *a)
    }

    pub fn put(&self, principal: &str, allowed: bool, now_ms: i64) {
        let mut m = self.m.lock();
        m.retain(|_, (_, at)| now_ms - *at < WHO_TTL_MS);
        m.insert(principal.to_string(), (allowed, now_ms));
    }

    /// A new pin can remove people (6.4): every cached answer is asked again.
    pub fn clear(&self) {
        self.m.lock().clear();
    }
}

#[cfg(test)]
pub(crate) mod testpairs {
    use super::*;

    /// An unsigned policy with an `ai` key: classes public < internal < confidential < cui, `order`, frontier access.
    pub fn policy(seq: i64, order: &[&str], access: &str, frontier_classes: &[&str], redact: &[&str]) -> Obj {
        let mut ai = json!({
            "v": 1, "enabled": true, "who": {"groups": []}, "order": order,
            "classes": ["public", "internal", "confidential", "cui"], "cui_classes": ["cui"],
            "default_class": "internal", "frontier_classes": frontier_classes, "redact_for_frontier": redact,
            "frontier": {"access": access}, "models": {"asksageOnly": false, "allowed": [], "denied": [], "lock": false},
            "deadlines_ms": {"search": 20000, "catch_up": 60000},
            "budgets": {"frontier_usd_month": 2000, "frontier_usd_user_day": 5},
            "map_sha256": "cd".repeat(32),
        });
        if access == "either" || access == "personal" {
            ai["frontier"]["personal"] = json!({"api_keys": true, "oauth": false, "providers": ["anthropic"], "classes": ["public"], "plans": "business"});
        }
        let p = json!({"v": 1, "org": "acme", "label": "Acme", "domains": ["acme.example"], "seq": seq, "issued": 1795000000, "expires": 1895000000, "ai": ai});
        p.as_object().unwrap().clone()
    }

    pub fn map(seq: i64, classes: &[(&str, &str)], excluded: &[&str]) -> Value {
        let cc: Obj = classes.iter().map(|(k, v)| (k.to_string(), Value::from(*v))).collect();
        json!({"v": 1, "org": "acme", "seq": seq, "issued": 1795000000,
               "gateways": [{"url": "https://ai.acme.example:8443", "principal": "ai@apps.acme.example", "device": "00112233445566ff", "spki": "ef".repeat(32)}],
               "channel_classes": cc, "excluded_channels": excluded})
    }

    pub fn pair(hash: &str, policy: Obj, map: Value) -> Pair {
        let wires = json!({"policy": policy.clone(), "map": map.clone()});
        Pair::from_parts(hash, policy, &map, wires).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testpairs::*;
    use super::*;

    #[test]
    fn the_ai_key_reads() {
        let p = pair(&"01".repeat(32), policy(3, &["org", "device", "frontier"], "org", &["public", "internal"], &["internal"]), map(1, &[("ch:a", "confidential")], &["ch:x"]));
        assert_eq!((p.ai.rank("confidential"), p.ai.deadline("search"), p.ai.access.as_str()), (Some(2), 20000, "org"));
        assert_eq!(p.map.channel_classes.get("ch:a").map(String::as_str), Some("confidential"));
        assert!(p.map.excluded.contains("ch:x"));
        assert!(p.covers("ann@acme.example") && !p.covers("eve@other.example"));
        assert!(p.lists_gateway("ai@apps.acme.example", "00112233445566ff"));
        assert_eq!((p.ai.phone_order.as_ref(), p.ai.order_for("phone"), p.ai.order_for("computer")), (None, &p.ai.order[..], &p.ai.order[..]));
    }

    /// R6.1 and R6.3: phones use `phone_order` when the policy has one (empty is a real choice), computers `order`.
    #[test]
    fn phones_use_phone_order_and_computers_order() {
        let mut pol = policy(3, &["device", "org"], "none", &[], &[]);
        pol["ai"]["phone_order"] = json!(["org"]);
        let p = pair(&"01".repeat(32), pol.clone(), map(1, &[], &[]));
        assert_eq!(p.ai.order_for("phone"), ["org"]);
        assert_eq!(p.ai.order_for("computer"), ["device", "org"]);
        pol["ai"]["phone_order"] = json!([]);
        pol["ai"]["order"] = json!([]);
        let empty = pair(&"01".repeat(32), pol, map(1, &[], &[]));
        assert!(empty.ai.order_for("phone").is_empty() && empty.ai.order_for("computer").is_empty());
        assert_eq!(empty.ai.phone_order, Some(Vec::new()));
    }

    /// 6.2: inside the window both hashes are taken and every request is checked under both pairs; after it only the
    /// new hash; a lower seq is refused; a restart inside the window keeps both pairs.
    #[test]
    fn the_window_keeps_both_pairs_for_ten_minutes_and_across_a_restart() {
        let dir = crate::meet_tls::testpki::dir("ai-pins");
        let path = dir.join("pins.json");
        let (old_hash, new_hash) = ("01".repeat(32), "02".repeat(32));
        let old = pair(&old_hash, policy(3, &["org"], "none", &[], &[]), map(1, &[], &[]));
        let new = pair(&new_hash, policy(4, &["org"], "none", &[], &[]), map(2, &[], &[]));
        let reread = |v: &Value| -> Result<Pair, String> {
            let p = v["policy"].as_object().ok_or("none")?.clone();
            let hash = if p["seq"] == 3 { "01".repeat(32) } else { "02".repeat(32) };
            Ok(pair(&hash, p, v["map"].clone()))
        };
        let pins = Pins::open(Some(path.clone()), &reread).unwrap();
        let t = 1_795_000_000_000;
        assert_eq!(pins.pairs_for(&old_hash, t).unwrap_err(), NO_POLICY);
        assert!(pins.pin(old, t).unwrap());
        assert_eq!(pins.pairs_for(&old_hash, t).unwrap().len(), 1);
        assert!(pins.pin(new.clone(), t + 1000).unwrap());
        assert!(!pins.pin(new, t + 2000).unwrap());
        let both = pins.pairs_for(&old_hash, t + 1000 + WINDOW_MS - 1).unwrap();
        assert_eq!(both.iter().map(|p| p.policy_seq).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(pins.pairs_for(&new_hash, t + 5000).unwrap().len(), 2);
        // restart inside the window
        let again = Pins::open(Some(path), &reread).unwrap();
        assert_eq!(again.pairs_for(&old_hash, t + 60_000).unwrap().len(), 2);
        // after the window
        assert_eq!(again.pairs_for(&old_hash, t + 1000 + WINDOW_MS).unwrap_err(), UNVERIFIED);
        assert_eq!(again.pairs_for(&new_hash, t + 1000 + WINDOW_MS).unwrap().len(), 1);
        assert_eq!(again.pairs_for(&"03".repeat(32), t).unwrap_err(), UNVERIFIED);
        // rollback
        let lower = pair(&"04".repeat(32), policy(4, &["org"], "none", &[], &[]), map(3, &[], &[]));
        assert!(again.pin(lower, t + 3000).is_err());
    }

    /// A pin that cannot be written to `pins.json` is refused and changes nothing, so the gateway never serves a policy
    /// a restart would forget.
    #[test]
    fn a_pin_that_cannot_be_kept_is_refused_and_changes_nothing() {
        let dir = crate::meet_tls::testpki::dir("ai-pins-unsaved");
        let blocked = dir.join("blocked");
        let path = blocked.join("pins.json");
        let (old_hash, new_hash) = ("01".repeat(32), "02".repeat(32));
        let old = pair(&old_hash, policy(3, &["org"], "none", &[], &[]), map(1, &[], &[]));
        let new = pair(&new_hash, policy(4, &["org"], "none", &[], &[]), map(2, &[], &[]));
        let reread = |v: &Value| -> Result<Pair, String> {
            let p = v["policy"].as_object().ok_or("none")?.clone();
            let hash = if p["seq"] == 3 { "01".repeat(32) } else { "02".repeat(32) };
            Ok(pair(&hash, p, v["map"].clone()))
        };
        let pins = Pins::open(Some(path.clone()), &reread).unwrap();
        let t = 1_795_000_000_000;
        assert!(pins.pin(old, t).unwrap());
        // a file where the folder was: the next pin cannot be written
        std::fs::remove_dir_all(&blocked).unwrap();
        std::fs::write(&blocked, b"not a folder").unwrap();
        assert!(pins.pin(new.clone(), t + 1000).is_err());
        assert_eq!(pins.pairs_for(&old_hash, t + 2000).unwrap().len(), 1);
        assert_eq!(pins.pairs_for(&new_hash, t + 2000).unwrap_err(), UNVERIFIED);
        // writable again: the same pin is taken and survives a restart
        std::fs::remove_file(&blocked).unwrap();
        assert!(pins.pin(new, t + 3000).unwrap());
        assert_eq!(Pins::open(Some(path), &reread).unwrap().pairs_for(&new_hash, t + 4000).unwrap().len(), 2);
    }

    #[test]
    fn expired_or_invalid_pair_keeps_both_floors_across_restart() {
        let path = crate::meet_tls::testpki::dir("ai-floors").join("pins.json");
        let unavailable = |_: &Value| Err("verification unavailable".to_string());
        let make = |seq, map_seq, hash: &str| pair(&hash.repeat(32), policy(seq, &["org"], "none", &[], &[]), map(map_seq, &[], &[]));
        let t = 1_795_000_000_000;
        let pins = Pins::open(Some(path.clone()), &unavailable).unwrap();
        let mut held = make(7, 5, "07");
        held.expires = t / 1000 + 1;
        pins.pin(held.clone(), t).unwrap();
        assert_eq!(pins.pairs_for(&held.policy_hash, t + 1000).unwrap_err(), NO_POLICY);
        let original = std::fs::read(&path).unwrap();
        let pins = Pins::open(Some(path.clone()), &unavailable).unwrap();
        assert_eq!(pins.pairs_for(&held.policy_hash, t).unwrap_err(), NO_POLICY);
        for candidate in [make(6, 6, "06"), make(7, 5, "ff"), make(8, 4, "08"), held] {
            assert!(pins.pin(candidate, t + 1000).is_err());
        }
        let changed_map = pair(&"08".repeat(32), policy(8, &["org"], "none", &[], &[]), map(5, &[], &["ch:a"]));
        assert!(pins.pin(changed_map, t + 1000).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(pins.pin(make(8, 5, "08"), t + 1000).unwrap());
        let restarted = Pins::open(Some(path.clone()), &unavailable).unwrap();
        assert!(restarted.pin(make(7, 6, "07"), t + 2000).is_err());
        std::fs::write(&path, b"{broken").unwrap();
        assert!(Pins::open(Some(path.clone()), &unavailable).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{broken");
    }

    #[test]
    fn signed_legacy_pin_requires_current_root_revocation_evidence_even_after_restart() {
        use crate::meet_json::b64;
        use crate::meet_tls::testpki::Ca;
        let ca = Ca::new("Gateway policy test");
        let roots = [Cert::from_der(&ca.der).unwrap()];
        let doc: Value = serde_json::from_str(include_str!("../tests/ai_policy_v1.json")).unwrap();
        let now = doc["now"].as_i64().unwrap();
        let entry = doc["maps"].as_array().unwrap().iter().find(|m| m["expect"] == "ok").unwrap();
        let pol = &entry["policy"];
        let m = &entry["signed"]["map"];
        let me = (&m["gateways"][0]["principal"], &m["gateways"][0]["device"]);
        let mut signer = doc["signer_policy"].clone();
        signer["policy_sig"] = json!(b64(&ca.key.sign(op::signer_policy_body(signer.as_object().unwrap()).as_bytes())));
        let wires = json!({
            "signer_policy": signer,
            "policy": {"policy": pol, "chain": [], "sig": b64(&ca.key.sign(&op::signed_bytes(pol.as_object().unwrap())))},
            "map": {"map": m, "chain": [], "sig": b64(&ca.key.sign(&op::ai_map_bytes(m.as_object().unwrap())))},
        });
        let check = |w: &Value, crls: &[Crl], at: i64| {
            let trust = Trust { roots: &roots, crls, previous_serial: "" };
            verify_pair(w, &trust, pol["org"].as_str().unwrap(), (me.0.as_str().unwrap(), me.1.as_str().unwrap()), at as f64)
        };
        let crl = |from, to| Crl::from_der(&ca.crl(from, to, &[], None)).unwrap();
        let current = [crl(now - 10, now + 60)];
        let verified = check(&wires, &current, now).unwrap();
        assert!(check(&wires, &[], now).is_err());
        assert!(check(&wires, &[crl(now - 60, now)], now).is_err());
        assert!(check(&wires, &[crl(now + 1, now + 60)], now).is_err());
        let path = crate::meet_tls::testpki::dir("ai-legacy-floor").join("pins.json");
        let legacy = json!({"current": {"wires": wires, "pinned_ms": now * 1000}, "previous": null});
        std::fs::write(&path, legacy.to_string()).unwrap();
        let pins = Pins::open(Some(path.clone()), &|w| check(w, &[], now)).unwrap();
        assert_eq!(pins.pairs_for(&verified.policy_hash, now * 1000).unwrap_err(), NO_POLICY);
        let lower = pair(&"01".repeat(32), policy(1, &["org"], "none", &[], &[]), map(1, &[], &[]));
        assert!(pins.pin(lower, now * 1000).is_err());
        pins.reverify(&|w| check(w, &current, now)).unwrap();
        assert_eq!(pins.pairs_for(&verified.policy_hash, now * 1000).unwrap().len(), 1);
        assert_eq!(pins.pairs_for(&verified.policy_hash, (now + 60) * 1000).unwrap_err(), NO_POLICY);
        pins.reverify(&|w| check(w, &[], now)).unwrap();
        assert_eq!(pins.pairs_for(&verified.policy_hash, now * 1000).unwrap_err(), NO_POLICY);
        let mut damaged = legacy;
        damaged["current"]["wires"]["policy"]["sig"] = json!("");
        std::fs::write(&path, damaged.to_string()).unwrap();
        let pins = Pins::open(Some(path), &|w| check(w, &current, now)).unwrap();
        assert_eq!(pins.pairs_for(&verified.policy_hash, now * 1000).unwrap_err(), NO_POLICY);
        assert!(pins.pin(verified.clone(), now * 1000).unwrap());
        assert_eq!(pins.pairs_for(&verified.policy_hash, now * 1000).unwrap().len(), 1);
    }

    #[test]
    fn who_answers_last_five_minutes() {
        let w = WhoCache::default();
        w.put("ann@acme.example", true, 0);
        assert_eq!(w.get("ann@acme.example", WHO_TTL_MS - 1), Some(true));
        assert_eq!(w.get("ann@acme.example", WHO_TTL_MS), None);
    }
}
