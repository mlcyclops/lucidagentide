// TB-1 (docs/trust/contract.md sections 3 and 5): the trust bundle the relay serves (`GET /v1/ca/intermediates`),
// the intermediates each device says it holds (`POST /v1/ca/held`, and every hello marks the device seen), the hourly
// readiness report to the signer (`rotation_ready`, the active node only), the admins' view (`GET /v1/admin/trust`)
// and the Admin Console's attention item. Persisted under `ext.trust.devices["<principal>|<device>"] = {held, at}`.

use super::*;
use crate::meet_x509::der_to_pem;

/// 3.2: a device that has not reported for this long is forgotten (seconds).
pub const TRUST_KEEP: f64 = 30.0 * 86_400.0;
/// 3.3: devices seen within this many days count toward readiness.
pub const READY_WINDOW_DAYS: i64 = 14;
/// 3.3: the report runs this often (seconds).
pub const REPORT_EVERY: f64 = 3600.0;
/// 3.2: at most this many hashes in a report.
pub const HELD_MAX: usize = 8;
pub const HELD_WORDS: &str = "held must list 1 to 8 SHA-256 hashes";
/// 3.4: at most this many not-ready rows.
pub const NOT_READY_MAX: usize = 200;
/// 3.2: a hello rewrites `at` (and state.json) at most this often per device; the prune counts in days.
const SEEN_WRITE_EVERY: f64 = 3600.0;
/// The Python relay's TB_DEVICES_ONLY.
const NO_DEVICE: &str = "only a device certificate holds intermediates";
const TRUST_EXT: &str = "trust";

/// 3.2 (as amended; the Python relay's `_tb_device`): a person's device with an id. Seeds, services, guests,
/// connectors and web certificates (a browser loads its code from the relay each time) are not counted.
fn counted(who: &Identity) -> bool {
    !who.device.is_empty() && !(who.seed || who.guest || who.connector || who.is_service() || who.kind == "web")
}

/// One intermediate of the bundle: `{pem, state, serial, not_after}` (3.1).
fn entry(der: &[u8], state: &str) -> Option<Obj> {
    let c = Cert::from_der(der)?;
    Some(obj([
        ("pem", Value::from(der_to_pem(der))),
        ("state", Value::from(state)),
        ("serial", Value::from(c.serial.to_ascii_lowercase())),
        ("not_after", Value::from(pj::iso_utc(c.not_after))),
    ]))
}

/// 3.1: from the signer's last status, `current`, `previous` and `next` in that order (those present); without a
/// signer status, every non self-signed CA certificate of the relay's `client_ca` file as `current`.
pub fn intermediates(status: Option<&Obj>, client_ca_pem: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    match status {
        Some(s) => {
            for (key, state) in [("intermediate_pem", "current"), ("previous_pem", "previous"), ("next_pem", "next")] {
                let pem = pj::s(s, key);
                if let Some((_, der)) = pem_blocks(pem.as_bytes(), "CERTIFICATE").into_iter().next() {
                    out.extend(entry(&der, state).map(Value::Object));
                }
            }
        }
        None => {
            for (_, der) in pem_blocks(client_ca_pem, "CERTIFICATE") {
                if Cert::from_der(&der).is_some_and(|c| c.ca && c.issuer != c.subject) {
                    out.extend(entry(&der, "current").map(Value::Object));
                }
            }
        }
    }
    out
}

/// SHA-256 (lowercase hex) of the DER of the first certificate in a PEM text, or None.
pub fn pem_sha256(pem: &str) -> Option<String> {
    pem_blocks(pem.as_bytes(), "CERTIFICATE").into_iter().next().map(|(_, der)| crate::codec::sha256_hex(&der))
}

/// 3.2: `held`, 1 to 8 unique SHA-256 hashes in lowercase hex.
pub fn parse_held(v: Option<&Value>) -> R<Vec<String>> {
    let Some(Value::Array(list)) = v else { return bad(HELD_WORDS) };
    let mut out: Vec<String> = Vec::new();
    for item in list {
        match item.as_str() {
            Some(h) if h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && !out.iter().any(|x| x == h) => out.push(h.to_string()),
            _ => return bad(HELD_WORDS),
        }
    }
    if out.is_empty() || out.len() > HELD_MAX {
        return bad(HELD_WORDS);
    }
    Ok(out)
}

/// The readiness counts over the devices seen in the last 14 days: (ready, total, not ready as (key, at) oldest first).
pub struct Counts {
    pub ready: usize,
    pub total: usize,
    pub not_ready: Vec<(String, String, f64)>,
}

impl State {
    fn trust_devices(&self) -> Option<&Obj> {
        as_obj(self.ext.get(TRUST_EXT)).and_then(|t| as_obj(t.get("devices")))
    }

    fn trust_devices_mut(&mut self) -> &mut Obj {
        obj_mut(obj_mut(&mut self.ext, TRUST_EXT), "devices")
    }

    /// 3.2: record a device's report (`held` Some) or a hello (`held` None: kept as it was, `[]` for a new device).
    pub(super) fn trust_record(&mut self, principal: &str, device: &str, held: Option<Vec<String>>, now: f64) {
        let key = format!("{principal}|{device}");
        let devices = self.trust_devices_mut();
        let old = devices.get(&key).and_then(Value::as_object);
        let old_at = pj::as_num(old.and_then(|o| o.get("at")));
        if held.is_none() && old_at.is_some_and(|t| now - t < SEEN_WRITE_EVERY) {
            return;
        }
        let held = held.map(|h| Value::from(h)).unwrap_or_else(|| old.and_then(|o| o.get("held")).filter(|h| h.is_array()).cloned().unwrap_or(Value::Array(Vec::new())));
        devices.insert(key, Value::Object(obj([("held", held), ("at", f(now))])));
        self.dirty = true;
    }

    /// 3.2: forget the devices that have not reported for 30 days.
    pub(super) fn trust_prune(&mut self, now: f64) {
        if self.trust_devices().is_none() {
            return;
        }
        let devices = self.trust_devices_mut();
        let before = devices.len();
        devices.retain(|_, v| pj::as_num(v.get("at")).is_some_and(|t| now - t < TRUST_KEEP));
        if devices.len() != before {
            self.dirty = true;
        }
    }

    /// 3.3: the devices seen in the window and whether each holds `next_sha`.
    pub(super) fn trust_counts(&self, next_sha: &str, now: f64) -> Counts {
        let since = now - (READY_WINDOW_DAYS * 86_400) as f64;
        let mut c = Counts { ready: 0, total: 0, not_ready: Vec::new() };
        for (key, v) in self.trust_devices().into_iter().flatten() {
            let Some(at) = pj::as_num(v.get("at")).filter(|t| *t >= since) else { continue };
            c.total += 1;
            if v.get("held").and_then(Value::as_array).is_some_and(|h| h.iter().any(|x| x.as_str() == Some(next_sha))) {
                c.ready += 1;
            } else {
                let (p, d) = key.split_once('|').unwrap_or((key.as_str(), ""));
                c.not_ready.push((p.to_string(), d.to_string(), at));
            }
        }
        c.not_ready.sort_by(|a, b| a.2.total_cmp(&b.2));
        c
    }

    /// The label the relay knows for a device (its directory entry), else "".
    fn trust_label(&self, principal: &str, device: &str) -> String {
        as_obj(self.directory.get(principal)).and_then(|e| as_obj(e.get("devices"))).and_then(|d| as_obj(d.get(device))).map(|i| pj::s(i, "label")).unwrap_or_default()
    }
}

impl Hub {
    /// The signer's last status (refreshed when none is held), or None without a signer or when it cannot answer.
    fn trust_status(&self) -> Option<Obj> {
        let signer = self.signer.as_ref()?;
        signer.snapshot().or_else(|| signer.refresh().ok())
    }

    /// 3.1: the bundle's entries and the signer's status they came from (None without a signer).
    fn trust_entries(&self, client_ca: &str) -> (Vec<Value>, Option<Obj>) {
        match &self.signer {
            Some(_) => {
                let status = self.trust_status();
                (status.as_ref().map(|s| intermediates(Some(s), b"")).unwrap_or_default(), status)
            }
            None => (intermediates(None, &std::fs::read(client_ca).unwrap_or_default()), None),
        }
    }

    /// 3.1 `GET /v1/ca/intermediates`.
    pub fn trust_intermediates(&self, client_ca: &str) -> Obj {
        obj([("v", Value::from(1)), ("intermediates", Value::Array(self.trust_entries(client_ca).0))])
    }

    /// 3.2 `POST /v1/ca/held`.
    pub fn trust_held(&self, who: &Identity, held: Option<&Value>) -> R<Obj> {
        if !counted(who) {
            return forbidden(NO_DEVICE);
        }
        let held = parse_held(held)?;
        self.st.lock().trust_record(&who.principal, &who.device, Some(held), pj::now());
        Ok(obj([("ok", Value::Bool(true))]))
    }

    /// 3.2: an authenticated hello marks the device seen (a device certificate of a person; seeds and services are
    /// not devices in use; 3.2 as amended: neither are web-certificate devices).
    /// Tests: the hello route runs it inside `phone_hello`'s take.
    #[cfg(test)]
    pub fn trust_seen(&self, who: &Identity) {
        self.st.lock().trust_seen(who);
    }
}

impl State {
    /// `Hub::trust_seen` under a lock the caller holds (SC-1a round 3: the hello's after-steps share one take).
    pub(crate) fn trust_seen(&mut self, who: &Identity) {
        if counted(who) {
            self.trust_record(&who.principal, &who.device, None, pj::now());
        }
    }
}

impl Hub {
    /// 3.4 `GET /v1/admin/trust`.
    pub fn admin_trust(&self, session: &str, who: &Identity, client_ca: &str) -> R<Obj> {
        self.st.lock().check_admin(session, who)?;
        let (entries, status) = self.trust_entries(client_ca);
        Ok(self.trust_view(&entries, status.as_ref().and_then(|s| s.get("rotation")), pj::now()))
    }

    /// 3.4: the view from the bundle's entries (3.1, the same source as `GET /v1/ca/intermediates`) and the signer's
    /// rotation view at `now`. Several entries of one state (a client_ca file may hold several): the latest shows.
    pub fn trust_view(&self, entries: &[Value], rotation: Option<&Value>, now: f64) -> Obj {
        let mut view = obj([("current", Value::Null), ("previous", Value::Null), ("next", Value::Null)]);
        let mut next_sha = None;
        for e in entries {
            let state = e["state"].as_str().unwrap_or_default();
            let Some(slot) = view.get_mut(state) else { continue };
            if slot.is_null() || e["not_after"].as_str() > slot["not_after"].as_str() {
                *slot = serde_json::json!({"serial": e["serial"], "not_after": e["not_after"]});
                if state == "next" {
                    next_sha = pem_sha256(e["pem"].as_str().unwrap_or_default());
                }
            }
        }
        let st = self.st.lock();
        let (ready, total, rows) = match &next_sha {
            Some(sha) => {
                let c = st.trust_counts(sha, now);
                let rows: Vec<Value> = c
                    .not_ready
                    .iter()
                    .take(NOT_READY_MAX)
                    .map(|(p, d, at)| Value::Object(obj([("principal", Value::from(p.clone())), ("device", Value::from(d.clone())), ("label", Value::from(st.trust_label(p, d))), ("at", Value::from(pj::iso_utc(*at as i64)))])))
                    .collect();
                (c.ready, c.total, rows)
            }
            None => (0, 0, Vec::new()),
        };
        view.insert("rotation".into(), rotation.filter(|r| r.is_object()).cloned().unwrap_or(Value::Null));
        view.insert("ready".into(), Value::from(ready));
        view.insert("total".into(), Value::from(total));
        view.insert("not_ready".into(), Value::Array(rows));
        view
    }

    /// 3.3: the hourly readiness report, from the relay's upkeep; also prunes (3.2).
    pub fn trust_upkeep(&self, now: f64) {
        let Some(signer) = self.signer.clone() else { return };
        if !self.serving() || now - self.st.lock().trust_reported < REPORT_EVERY {
            return;
        }
        // a fresh status, so a newly staged intermediate is reported within the hour
        let Ok(status) = signer.refresh() else { return };
        let call = |body: &Obj| signer.call("rotation_ready", body);
        self.trust_report(&status, now, self.serving(), &call);
    }

    /// 3.3: when due (hourly), on the serving node only and while the signer has `next_serial`: count and call
    /// `rotation_ready`. The body sent, or None when nothing was sent. Failures are logged, never fatal.
    pub fn trust_report(&self, status: &Obj, now: f64, serving: bool, call: &dyn Fn(&Obj) -> Result<Obj, SignerErr>) -> Option<Obj> {
        if !serving {
            return None;
        }
        let body = {
            let mut st = self.st.lock();
            if now - st.trust_reported < REPORT_EVERY {
                return None;
            }
            st.trust_reported = now;
            st.trust_prune(now);
            let serial = pj::s(status, "next_serial");
            let sha = pem_sha256(&pj::s(status, "next_pem"));
            let (Some(sha), false) = (sha, serial.is_empty()) else { return None };
            let c = st.trust_counts(&sha, now);
            obj([("next_serial", Value::from(serial)), ("ready", Value::from(c.ready)), ("total", Value::from(c.total)), ("window_days", Value::from(READY_WINDOW_DAYS))])
        };
        if let Err(e) = call(&body) {
            let why = match e {
                SignerErr::Down(m) => m,
                SignerErr::Refused(e) => e.message(),
            };
            log_warn(&format!("trust.ready-report-failed next_serial={} error={}", kv(&pj::s(&body, "next_serial")), kv(&why)));
        }
        Some(body)
    }
}

/// 5: the overview item while a next intermediate is staged and not ready: (severity, args) with `warn`, or `bad`
/// (the console's alert state) within 7 days of the deadline; None otherwise. `now` in seconds.
pub fn rotation_attention(rotation: &Value, ready: usize, total: usize, now: i64) -> Option<(&'static str, Value)> {
    let r = rotation.as_object()?;
    if pj::truthy(r.get("ready_now")) {
        return None;
    }
    let deadline = pj::from_iso(&pj::s(r, "deadline"))? as i64;
    let severity = if deadline - now <= 7 * 86_400 { "bad" } else { "warn" };
    Some((severity, serde_json::json!({"ready": ready, "total": total, "deadline": pj::iso_date(deadline)})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meet_tls::testpki;
    use serde_json::json;
    use std::cell::RefCell;

    fn hub() -> Hub {
        Hub::new(None, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    fn who(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), kind: "person".into(), ..Default::default() }
    }

    const T0: f64 = 1_800_000_000.0;
    const DAY: f64 = 86_400.0;

    fn h(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    /// A root and an intermediate it issued, both PEM.
    fn pki() -> (String, String, String) {
        let root = testpki::Ca::new("Lucid Meet Root");
        let now = pj::now() as i64;
        let inter_pem = root.sub("Lucid Meet Signing CA", now - 86_400, now + 90 * 86_400).pem();
        let sha = pem_sha256(&inter_pem).unwrap();
        (root.pem(), inter_pem, sha)
    }

    fn refusal<T: std::fmt::Debug>(r: R<T>) -> String {
        match r {
            Err(E::Bad(m)) => format!("400 {m}"),
            Err(E::Forbidden(m)) => format!("403 {m}"),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn trust_intermediates_lists_current_previous_next_from_the_signer_or_the_client_ca() {
        let (root, inter, _) = pki();
        let status = obj([("intermediate_pem", Value::from(inter.clone())), ("next_pem", Value::from(inter.clone()))]);
        let got = intermediates(Some(&status), b"");
        let states: Vec<&str> = got.iter().map(|e| e["state"].as_str().unwrap()).collect();
        assert_eq!(states, ["current", "next"]);
        let c = Cert::from_pem(&inter).unwrap();
        assert_eq!(got[0]["serial"], json!(c.serial));
        assert!(!c.serial.starts_with('0') && c.serial == c.serial.to_ascii_lowercase());
        assert_eq!(got[0]["not_after"], json!(pj::iso_utc(c.not_after)));
        assert_eq!(pem_sha256(got[0]["pem"].as_str().unwrap()), pem_sha256(&inter));
        // without a signer: the client_ca file's intermediates (the self-signed root is not one)
        let file = format!("{root}{inter}");
        let got = intermediates(None, file.as_bytes());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["state"], json!("current"));
        assert!(intermediates(None, root.as_bytes()).is_empty());
        // the hub's answer without a signer
        let path = std::env::temp_dir().join(format!("tb1-ca-{}.pem", pj::token_hex(4)));
        std::fs::write(&path, &file).unwrap();
        let answer = hub().trust_intermediates(path.to_str().unwrap());
        let _ = std::fs::remove_file(&path);
        assert_eq!(answer["v"], json!(1));
        assert_eq!(answer["intermediates"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn trust_held_validates_and_records_per_device() {
        let hb = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        for bad in [json!(null), json!([]), json!("x"), json!([h(1), h(1)]), json!(["AB".repeat(32)]), json!(["ab"]), json!((1..=9).map(h).collect::<Vec<_>>())] {
            assert_eq!(refusal(hb.trust_held(&ann, Some(&bad))), format!("400 {HELD_WORDS}"), "{bad}");
        }
        assert_eq!(refusal(hb.trust_held(&who("ann@x", ""), Some(&json!([h(1)])))), format!("403 {NO_DEVICE}"));
        assert_eq!(hb.trust_held(&ann, Some(&json!((1..=8).map(h).collect::<Vec<_>>()))).unwrap(), obj([("ok", Value::Bool(true))]));
        let st = hb.st.lock();
        let rec = &st.ext["trust"]["devices"]["ann@x|aaaaaaaaaaaaaaaa"];
        assert_eq!(rec["held"].as_array().unwrap().len(), 8);
        assert!(rec["at"].as_f64().is_some());
        // it is part of state.json (replicated with the rest)
        assert!(st.snapshot().contains("\"trust\": {\"devices\": {\"ann@x|aaaaaaaaaaaaaaaa\""));
    }

    #[test]
    fn trust_hello_marks_seen_keeps_held_and_skips_seeds_and_services() {
        let hb = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        hb.trust_seen(&ann);
        assert_eq!(hb.st.lock().ext["trust"]["devices"]["ann@x|aaaaaaaaaaaaaaaa"]["held"], json!([]));
        hb.trust_held(&ann, Some(&json!([h(2)]))).unwrap();
        hb.st.lock().trust_record("ann@x", "aaaaaaaaaaaaaaaa", None, pj::now() + 2.0 * SEEN_WRITE_EVERY);
        assert_eq!(hb.st.lock().ext["trust"]["devices"]["ann@x|aaaaaaaaaaaaaaaa"]["held"], json!([h(2)]));
        hb.trust_seen(&Identity { seed: true, ..who("ben@x", "bbbbbbbbbbbbbbbb") });
        hb.trust_seen(&Identity { kind: "captioner".into(), ..who("cap@apps.x", "cccccccccccccccc") });
        // 3.2 as amended: a web-certificate device is neither seen nor recorded
        let web = Identity { kind: "web".into(), ..who("dee@x", "dddddddddddddddd") };
        hb.trust_seen(&web);
        assert_eq!(refusal(hb.trust_held(&web, Some(&json!([h(3)])))), format!("403 {NO_DEVICE}"));
        assert_eq!(hb.st.lock().ext["trust"]["devices"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn trust_prune_forgets_devices_after_30_days() {
        let hb = hub();
        let mut st = hb.st.lock();
        st.trust_record("ann@x", "a", Some(vec![h(1)]), T0 - 31.0 * DAY);
        st.trust_record("ben@x", "b", Some(vec![h(1)]), T0 - 29.0 * DAY);
        st.trust_prune(T0);
        let keys: Vec<&String> = st.ext["trust"]["devices"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["ben@x|b"]);
    }

    #[test]
    fn trust_readiness_counts_the_14_day_window_and_lists_not_ready_oldest_first() {
        let (_, inter, sha) = pki();
        let hb = hub();
        {
            let mut st = hb.st.lock();
            st.trust_record("ann@x", "a", Some(vec![sha.clone()]), T0 - DAY);
            st.trust_record("ben@x", "b", Some(vec![h(1)]), T0 - 2.0 * DAY);
            st.trust_record("cy@x", "c", None, T0 - 3.0 * DAY);
            st.trust_record("old@x", "o", Some(vec![h(1)]), T0 - 15.0 * DAY);
            st.directory.insert("ben@x".into(), json!({"devices": {"b": {"label": "Ben's iPhone"}}}));
        }
        let status = obj([("intermediate_pem", Value::from(inter.clone())), ("next_pem", Value::from(inter.clone())), ("next_serial", Value::from("ab")), ("rotation", json!({"ready_now": false}))]);
        let v = hb.trust_view(&intermediates(Some(&status), b""), status.get("rotation"), T0);
        assert_eq!((v["ready"].clone(), v["total"].clone()), (json!(1), json!(3)));
        let rows = v["not_ready"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["principal"].as_str().unwrap()).collect::<Vec<_>>(), ["cy@x", "ben@x"]);
        assert_eq!(rows[1]["label"], json!("Ben's iPhone"));
        assert_eq!(rows[0]["label"], json!(""));
        assert_eq!(rows[0]["at"], json!(pj::iso_utc((T0 - 3.0 * DAY) as i64)));
        assert!(v["current"]["serial"].is_string() && v["previous"].is_null());
        assert_eq!(v["rotation"], json!({"ready_now": false}));
        // without a staged intermediate
        let v = hb.trust_view(&intermediates(Some(&obj([("intermediate_pem", Value::from(inter))])), b""), None, T0);
        assert_eq!((v["next"].clone(), v["rotation"].clone(), v["total"].clone(), v["not_ready"].clone()), (Value::Null, Value::Null, json!(0), json!([])));
    }

    #[test]
    fn admin_trust_is_for_admins_only() {
        let hb = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let ben = who("ben@x", "bbbbbbbbbbbbbbbb");
        let sa = hb.hello(&ann, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        let sb = hb.hello(&ben, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        assert!(refusal(hb.admin_trust(&sb, &ben, "")).starts_with("403"));
        let v = hb.admin_trust(&sa, &ann, "").unwrap();
        assert_eq!((v["current"].clone(), v["total"].clone()), (Value::Null, json!(0)));
    }

    #[test]
    fn admin_trust_without_a_signer_shows_the_client_ca_intermediate_as_current() {
        let (root, inter, _) = pki();
        let hb = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let sa = hb.hello(&ann, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string();
        let path = std::env::temp_dir().join(format!("tb1-admin-ca-{}.pem", pj::token_hex(4)));
        std::fs::write(&path, format!("{root}{inter}")).unwrap();
        let v = hb.admin_trust(&sa, &ann, path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        let c = Cert::from_pem(&inter).unwrap();
        assert_eq!(v["current"], json!({"serial": c.serial, "not_after": pj::iso_utc(c.not_after)}));
        assert_eq!((v["previous"].clone(), v["next"].clone(), v["rotation"].clone()), (Value::Null, Value::Null, Value::Null));
        assert_eq!((v["ready"].clone(), v["total"].clone(), v["not_ready"].clone()), (json!(0), json!(0), json!([])));
    }

    #[test]
    fn trust_report_calls_rotation_ready_hourly_on_the_serving_node_only() {
        let (_, inter, sha) = pki();
        let hb = hub();
        {
            let mut st = hb.st.lock();
            st.trust_record("ann@x", "a", Some(vec![sha]), T0 - DAY);
            st.trust_record("ben@x", "b", None, T0 - DAY);
        }
        let status = obj([("next_pem", Value::from(inter.clone())), ("next_serial", Value::from("1f"))]);
        let sent: RefCell<Vec<Obj>> = RefCell::new(Vec::new());
        let fake = |b: &Obj| -> Result<Obj, SignerErr> {
            sent.borrow_mut().push(b.clone());
            Ok(obj([("ok", Value::Bool(true))]))
        };
        // a standby node never reports
        assert!(hb.trust_report(&status, T0, false, &fake).is_none());
        assert!(sent.borrow().is_empty());
        hb.trust_report(&status, T0, true, &fake).unwrap();
        assert_eq!(Value::Object(sent.borrow()[0].clone()), json!({"next_serial": "1f", "ready": 1, "total": 2, "window_days": 14}));
        // not again within the hour; again after it
        assert!(hb.trust_report(&status, T0 + 60.0, true, &fake).is_none());
        assert!(hb.trust_report(&status, T0 + REPORT_EVERY, true, &fake).is_some());
        assert_eq!(sent.borrow().len(), 2);
        // nothing staged: no call; a refusal is logged, never fatal
        assert!(hb.trust_report(&obj([("next_pem", Value::from(inter))]), T0 + 3.0 * REPORT_EVERY, true, &fake).is_none());
        let refuse = |_: &Obj| -> Result<Obj, SignerErr> { Err(SignerErr::Refused(E::Conflict("no rotation is staged".into()))) };
        assert!(hb.trust_report(&status, T0 + 5.0 * REPORT_EVERY, true, &refuse).is_some());
        assert_eq!(sent.borrow().len(), 2);
    }

    #[test]
    fn rotation_attention_warns_then_alerts_within_7_days() {
        let now = 1_800_000_000;
        let rot = |days: i64, ready_now: bool| json!({"deadline": pj::iso_utc(now + days * 86_400), "ready_now": ready_now});
        let (sev, args) = rotation_attention(&rot(20, false), 3, 10, now).unwrap();
        assert_eq!(sev, "warn");
        assert_eq!(args, json!({"ready": 3, "total": 10, "deadline": pj::iso_date(now + 20 * 86_400)}));
        assert_eq!(rotation_attention(&rot(7, false), 3, 10, now).unwrap().0, "bad");
        assert_eq!(rotation_attention(&rot(2, false), 3, 10, now).unwrap().0, "bad");
        assert!(rotation_attention(&rot(20, true), 10, 10, now).is_none());
        assert!(rotation_attention(&Value::Null, 0, 0, now).is_none());
    }
}
