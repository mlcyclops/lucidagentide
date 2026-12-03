// SC-1c vectors (docs/capacity/contract-sc1c-wire.md revision 2 section 11): every case of tests/ownnet_v1.json in
// the groups the relay owns, asserted exactly as the `check_*` functions of tests/vectors/make_ownnet_v1.py assert
// them (one test per group, each case's name in the message, an empty group fails). The world (CA, devices, keys,
// revocation list, relay certificates) is the file's, as the generator's `World.load`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use serde_json::{json, Value};

use crate::ce_device::*;
use crate::ce_device_log::replay_log;
use crate::meet_ownnet::*;

static DATA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../tests/ownnet_v1.json")).expect("the SC-1c vectors parse"));

fn data() -> &'static Value {
    &DATA
}

fn cases(group: &str) -> &'static [Value] {
    let list = data()[group].as_array().unwrap_or_else(|| panic!("no group {group}"));
    assert!(!list.is_empty(), "group {group} is empty");
    list
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_else(|| panic!("{k} is not text in {v}"))
}

fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or_else(|| panic!("{k} is not an integer in {v}"))
}

fn flag(v: &Value, k: &str, default: bool) -> bool {
    v.get(k).map_or(default, |b| b.as_bool().unwrap_or_else(|| panic!("{k} is not true or false in {v}")))
}

fn name(c: &Value) -> String {
    c["name"].as_str().map_or_else(|| c.to_string(), str::to_string)
}

fn unhex(h: &str) -> Vec<u8> {
    assert!(h.len() % 2 == 0, "odd hex");
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).expect("hex")).collect()
}

fn hx(b: &[u8]) -> String {
    crate::codec::hex(b)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| x.as_str().expect("text").to_string()).collect()
}

fn outcome<T>(r: &CeResult<T>) -> (bool, &'static str) {
    match r {
        Ok(_) => (true, ""),
        Err(e) => (false, e.code),
    }
}

fn expected(c: &Value) -> (bool, &str) {
    (c["ok"].as_bool().expect("ok"), c.get("error").and_then(Value::as_str).unwrap_or(""))
}

fn now_ms() -> i64 {
    n(data(), "now_ms")
}

// -- the world (World.load) --------------------------------------------------------------------------------------

fn dev(name: &str) -> &'static Value {
    let d = &data()["devices"][name];
    assert!(d.is_object(), "no device {name}");
    d
}

fn certs_for(principal: &str, device: &str) -> Vec<(String, String)> {
    data()["devices"]
        .as_object()
        .expect("devices")
        .values()
        .filter(|d| d["principal"] == json!(principal) && d["device"] == json!(device))
        .map(|d| (s(d, "cert").to_string(), s(d, "chain").to_string()))
        .collect()
}

fn revocation() -> Revocation {
    let crl = crate::meet_json::b64_strict(s(data(), "crl_b64")).expect("base64");
    Revocation::parse(&crl, s(data(), "ca"), "").expect("the revocation list")
}

fn verifier(use_crl: bool) -> Verifier {
    Verifier::new(s(data(), "ca"), use_crl.then(revocation), false).at(now_ms())
}

fn terms_known(held: &Value) -> HashMap<String, Value> {
    let mut known = HashMap::new();
    for t in held.as_array().expect("held terms") {
        let th = verify_term(t, &known, false, &certs_for, &verifier(false)).expect("a held term verifies");
        known.insert(th, t.clone());
    }
    known
}

// -- 6 checkpoint ------------------------------------------------------------------------------------------------

#[test]
fn checkpoints() {
    for c in cases("checkpoint") {
        let cp = &c["checkpoint"];
        assert_eq!(hx(&signed_bytes(CHECKPOINT, cp).expect("signed bytes")), s(c, "signed_hex"), "{}", name(c));
        assert_eq!(cp_hash(cp).expect("cp_hash"), s(c, "cp_hash"), "{}", name(c));
        let rev = flag(c, "use_crl", false).then(revocation);
        let got = verify_checkpoint(cp, s(data(), "ca"), &strings(&c["servers_held"]), n(c, "now_ms"), rev.as_ref(), false);
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        if let Ok(h) = got {
            assert_eq!(h, s(c, "cp_hash"), "{}", name(c));
        }
    }
}

// -- 7.2 envelope v2 ---------------------------------------------------------------------------------------------

/// The header of an envelope as `msg_aad2` takes it (`cid`, `mid`, `from_p` from the case).
fn header_of(c: &Value) -> OpenedMessage {
    let env = &c["envelope"];
    OpenedMessage {
        cid: s(c, "cid").to_string(),
        mid: s(c, "mid").to_string(),
        from_p: s(c, "from_p").to_string(),
        from_d: s(env, "d").to_string(),
        serial: s(env, "sr").to_string(),
        epoch: n(env, "e"),
        counter: n(env, "c"),
        pe: n(env, "pe"),
        pc: n(env, "pc"),
        kind: s(env, "k").to_string(),
        ref_: s(env, "r").to_string(),
        payload: Value::Null,
        s: n(env, "s"),
        t: s(env, "t").to_string(),
        q: s(env, "q").to_string(),
        a: env["a"].as_bool().expect("a"),
        head: Head { seq: n(env, "ls"), hash: unhex(s(env, "lh")).try_into().expect("32 bytes") },
    }
}

#[test]
fn envelopes_v2() {
    let ann1 = CeCert::from_pem(s(dev("ann1"), "cert")).expect("ann1's certificate");
    for c in cases("envelope_v2") {
        let key = unhex(s(c, "key_hex"));
        let slot = c["key_slot"].as_array().expect("key_slot");
        let key_for = |cid: &str, p: &str, d: &str, e: i64| -> Option<Vec<u8>> {
            (slot[0] == json!(cid) && slot[1] == json!(p) && slot[2] == json!(d) && slot[3] == json!(e)).then(|| key.clone())
        };
        let log = c.get("log_entries").map(|entries| {
            replay_log(s(c, "cid"), entries.as_array().expect("entries"), &certs_for, &verifier(false), n(c, "observed_ms"), None, None).expect("the member log replays")
        });
        let got = open_envelope(&c["envelope"], s(c, "cid"), s(c, "mid"), s(c, "from_p"), Some(&c["row"]), &key_for, &certs_for, &verifier(false), n(c, "observed_ms"), log.as_ref());
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        let Ok(opened) = got else { continue };
        let env = &c["envelope"];
        assert_eq!(opened.payload, c["payload"], "{}", name(c));
        assert_eq!(own_mid(s(c, "from_p"), s(env, "d"), n(c, "oc"), &unhex(s(c, "nn_hex"))).expect("own_mid"), s(c, "mid"), "{}", name(c));
        let on = OwnNet::parse(&env["on"]).expect("on");
        assert_eq!(hx(&msg_aad2(&header_of(c), &on)), s(c, "aad2_hex"), "{}", name(c));
        assert_eq!(hx(&pad(&canonical_json(&c["payload"]).expect("canonical")).expect("pads")), s(c, "padded_hex"), "{}", name(c));
        assert_eq!(envelope_sig_ok(env, s(c, "cid"), s(c, "mid"), s(c, "from_p"), &ann1), Ok(true), "{}", name(c));
        if let Some(call) = s(c, "cid").strip_prefix("rec:") {
            assert_eq!(rec_cid(call).expect("rec_cid"), s(c, "cid"), "{}", name(c));
        }
        // sealing again with the case's key, nonce and `on` gives the same envelope (the signature aside), and it opens
        let mut m = header_of(c);
        m.payload = c["payload"].clone();
        let nonce: [u8; 12] = unb64_str(s(env, "n"), "nonce", Some(12), 0).expect("nonce").try_into().expect("12 bytes");
        let (mid, sealed) = seal2(&ann1_key(), &key, &m, &on, Some(nonce)).expect("seal2");
        assert_eq!(mid, s(c, "mid"), "{}", name(c));
        let strip = |e: &Value| {
            let mut e = e.clone();
            e.as_object_mut().expect("an envelope").remove("g");
            e
        };
        assert_eq!(strip(&sealed), strip(env), "{}", name(c));
        let again = open_envelope(&sealed, s(c, "cid"), &mid, s(c, "from_p"), Some(&c["row"]), &key_for, &certs_for, &verifier(false), n(c, "observed_ms"), log.as_ref());
        assert_eq!(again.map(|o| o.payload), Ok(c["payload"].clone()), "{}", name(c));
    }
}

fn ann1_key() -> DeviceKey {
    let key = s(dev("ann1"), "key");
    DeviceKey::from_pem(s(&data()["keys"][key], "pem")).expect("ann1's key")
}

// -- 7.4 item hashes and items -----------------------------------------------------------------------------------

#[test]
fn item_hashes() {
    for c in cases("item_hash") {
        assert_eq!(item_hash(&c["envelope"]).expect("item_hash"), s(c, "h"), "{}", name(c));
        if c.get("canonical_hex").is_some() {
            assert_eq!(hx(&canonical_json(&c["envelope"]).expect("canonical")), s(c, "canonical_hex"), "{}", name(c));
        }
    }
}

#[test]
fn items() {
    for c in cases("item") {
        let caller = c["caller"].as_object().filter(|o| !o.is_empty()).map(|_| Party {
            principal: s(&c["caller"], "principal").to_string(),
            device: s(&c["caller"], "device").to_string(),
            serial: s(&c["caller"], "serial").to_string(),
        });
        let certs: Vec<HeldCert> = c["certs"]
            .as_array()
            .expect("certs")
            .iter()
            .map(|h| HeldCert { device: s(h, "device").to_string(), serial: s(h, "serial").to_string(), cert: s(h, "cert").to_string() })
            .collect();
        let wrapset = (!c["wrapset"].is_null()).then_some(&c["wrapset"]);
        let got = check_item(s(c, "path"), caller.as_ref(), &c["item"], wrapset, &certs);
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        if let Ok(got) = got {
            assert_eq!((got.status, got.verdict), (s(c, "status"), s(c, "verdict")), "{}", name(c));
        }
    }
}

// -- 7.5 receipts and 8.9 session logs ---------------------------------------------------------------------------

#[test]
fn receipts() {
    for c in cases("receipt") {
        let r = &c["receipt"];
        assert_eq!(hx(&signed_bytes(RECEIPT, r).expect("signed bytes")), s(c, "signed_hex"), "{}", name(c));
        let got = verify_receipt(r, &certs_for, &verifier(flag(c, "use_crl", false)));
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        if let Ok(h) = got {
            assert_eq!(h, s(c, "hash"), "{}", name(c));
        }
    }
}

#[test]
fn session_logs() {
    for c in cases("session_log") {
        let log = &c["log"];
        assert_eq!(hx(&signed_bytes(NETLOG, log).expect("signed bytes")), s(c, "signed_hex"), "{}", name(c));
        let got = verify_session_log(log, &certs_for, &verifier(false));
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        if let Ok(h) = got {
            assert_eq!(h, s(c, "hash"), "{}", name(c));
        }
    }
}

// -- 8.6 interval verdicts ---------------------------------------------------------------------------------------

fn interval_facts(c: &Value) -> IntervalFacts {
    let receipts = c["receipts"]
        .as_array()
        .expect("receipts")
        .iter()
        .map(|r| ReceiptFact {
            by_principal: s(r, "by_principal").to_string(),
            seen: n(r, "seen"),
            cp_t: r.get("cp_t").and_then(Value::as_i64),
            kept_at: n(r, "kept_at"),
            sig_ok: flag(r, "sig_ok", true),
            revoked_at: n(r, "revoked_at"),
        })
        .collect();
    let snd = &c["sender"];
    let sender = SenderFact {
        principal: s(snd, "principal").to_string(),
        cert_not_before: n(snd, "cert_not_before"),
        cert_not_after: n(snd, "cert_not_after"),
        kind: s(snd, "kind").to_string(),
        revoked_at: n(snd, "revoked_at"),
    };
    let member_intervals = c["member_intervals"]
        .as_object()
        .expect("member_intervals")
        .iter()
        .map(|(p, list)| {
            let spans = list.as_array().expect("intervals").iter().map(|iv| (iv[0].as_i64().expect("from"), iv[1].as_i64().expect("to"))).collect();
            (p.clone(), spans)
        })
        .collect();
    IntervalFacts {
        s: n(c, "s"),
        checkpoint_t: c.get("checkpoint_t").and_then(Value::as_i64),
        received_at: n(c, "received_at"),
        receipts,
        sender,
        member_intervals,
        sig_ok: flag(c, "sig_ok", true),
        require_crl: flag(c, "require_crl", false),
        crl_fresh: flag(c, "crl_fresh", true),
        wraps_ok: flag(c, "wraps_ok", true),
        archive_ok: flag(c, "archive_ok", true),
        anchor_ok: flag(c, "anchor_ok", true),
        orphan: flag(c, "orphan", false),
        collision: flag(c, "collision", false),
        retention_ms: c.get("retention_ms").and_then(Value::as_i64).unwrap_or(0),
        now_ms: n(c, "now_ms"),
    }
}

#[test]
fn intervals() {
    for c in cases("interval") {
        let got = interval_verdict(&interval_facts(c));
        let want = &c["expect"];
        assert_eq!((got.lo, got.hi, got.verdict), (n(want, "lo"), n(want, "hi"), s(want, "verdict")), "{}", name(c));
    }
}

// -- 8.5 commit order --------------------------------------------------------------------------------------------

#[test]
fn commit_order() {
    for c in cases("commit_order") {
        let existing: HashSet<(String, i64, i64)> = c["existing"]
            .as_array()
            .expect("existing")
            .iter()
            .map(|r| (r[0].as_str().expect("device").to_string(), r[1].as_i64().expect("e"), r[2].as_i64().expect("c")))
            .collect();
        let existing_ids: HashSet<String> = strings(&c["existing_ids"]).into_iter().collect();
        let staged: Vec<Staged> = c["staged"]
            .as_array()
            .expect("staged")
            .iter()
            .map(|i| Staged {
                id: s(i, "id").to_string(),
                device: s(i, "device").to_string(),
                e: n(i, "e"),
                c: n(i, "c"),
                pe: n(i, "pe"),
                pc: n(i, "pc"),
                k: s(i, "k").to_string(),
                r: s(i, "r").to_string(),
                q: i.get("q").and_then(Value::as_str).unwrap_or("").to_string(),
                t: i.get("t").and_then(Value::as_str).unwrap_or("").to_string(),
                staged_at: n(i, "staged_at"),
                lo: n(i, "lo"),
                s: n(i, "s"),
                receipts: n(i, "receipts") as usize,
                files_ok: flag(i, "files_ok", false),
                wrapset: flag(i, "wrapset", false),
            })
            .collect();
        let got = commit_pass(&existing, &existing_ids, &staged, n(c, "now_ms"));
        let want = &c["expect"];
        let held: Vec<(String, String)> = want["held"].as_array().expect("held").iter().map(|h| (s(h, "id").to_string(), s(h, "verdict").to_string())).collect();
        let got_held: Vec<(String, String)> = got.held.iter().map(|(id, v)| (id.clone(), v.to_string())).collect();
        assert_eq!(got.committed, strings(&want["committed"]), "{}", name(c));
        assert_eq!(got_held, held, "{}", name(c));
        assert_eq!(got.staged, strings(&want["staged"]), "{}", name(c));
    }
}

// -- 8.2 collisions ----------------------------------------------------------------------------------------------

#[test]
fn collision_cases() {
    for c in cases("collision") {
        let mut arrivals = c["stored"].as_array().expect("stored").clone();
        arrivals.extend(c["incoming"].as_array().expect("incoming").iter().cloned());
        assert_eq!(collisions(&arrivals), c["expect"], "{}", name(c));
    }
}

// -- 10.6 terms and W9 -------------------------------------------------------------------------------------------

#[test]
fn terms() {
    for c in cases("term") {
        let term = &c["term"];
        assert_eq!(hx(&signed_bytes(TERM, term).expect("signed bytes")), s(c, "signed_hex"), "{}", name(c));
        let known = terms_known(&c["held"]);
        let got = verify_term(term, &known, flag(c, "seen_on_relay", false), &certs_for, &verifier(false));
        assert_eq!(outcome(&got), expected(c), "{}: {got:?}", name(c));
        if let Ok(th) = got {
            assert_eq!(th, s(c, "th"), "{}", name(c));
        }
    }
}

#[test]
fn w9() {
    for c in cases("w9") {
        let known: HashMap<String, Value> = c["known"].as_array().expect("known").iter().map(|t| (term_hash(t).expect("term_hash"), t.clone())).collect();
        let observers = c["observers"].as_array().expect("observers");
        assert!(!observers.is_empty(), "{}: no observers", name(c));
        // scores never change the outcome
        for _ in observers {
            assert_eq!(keep_term(&c["held"], &c["incoming"], &known), s(c, "expect_keep"), "{}", name(c));
        }
    }
}

// -- 9.3 privileged records and 9.5 participation ----------------------------------------------------------------

#[test]
fn privileged() {
    for c in cases("privileged") {
        let rec = &c["record"];
        let from = (s(&rec["from"], "principal"), s(&rec["from"], "device"));
        let th = s(&rec["payload"], "th");
        let terms = c["terms"].as_array().expect("terms");
        let got = privileged_ok(from, th, terms, n(c, "lo"), n(c, "hi"), &certs_for, &verifier(false), false);
        let want = &c["expect"];
        assert_eq!(got, want["ok"].as_bool().expect("ok"), "{}", name(c));
        if !got {
            assert_eq!(s(want, "verdict"), "anchor", "{}", name(c));
        }
    }
}

#[test]
fn participation() {
    for c in cases("participation") {
        let terms: Vec<TermFact> = c["terms"]
            .as_array()
            .expect("terms")
            .iter()
            .map(|t| TermFact { by_principal: s(t, "by_principal").to_string(), members: strings(&t["members"]) })
            .collect();
        let logs: Vec<(String, String)> =
            c["log_records"].as_array().expect("log_records").iter().map(|r| (s(r, "anchor_principal").to_string(), s(r, "principal").to_string())).collect();
        let receipts: Vec<(String, String)> =
            c["receipts"].as_array().expect("receipts").iter().map(|r| (s(r, "by_principal").to_string(), s(r, "sender").to_string())).collect();
        let got = is_participant(s(c, "principal"), &strings(&c["relay_roster"]), &terms, &logs, &receipts);
        assert_eq!(got, c["expect"].as_bool().expect("expect"), "{}", name(c));
    }
}

// -- 10.8 merge --------------------------------------------------------------------------------------------------

#[test]
fn merge() {
    let mut shapes = [0usize; 3];
    for c in cases("merge") {
        if let Some(rooms) = c.get("rooms") {
            shapes[0] += 1;
            assert_eq!(merge_winner(rooms.as_array().expect("rooms")), s(&c["expect"], "winner"), "{}", name(c));
        } else if let Some(known) = c.get("known") {
            shapes[1] += 1;
            assert_eq!(merge_notices(known), c["expect"], "{}", name(c));
        } else {
            shapes[2] += 1;
            assert_eq!(merge_into(&c["main"], c["merging"].as_array().expect("merging")), c["expect"], "{}", name(c));
        }
    }
    assert!(shapes.iter().all(|&k| k > 0), "every merge shape has cases: {shapes:?}");
}

// -- 10.10 bridge ------------------------------------------------------------------------------------------------

#[test]
fn bridge() {
    for c in cases("bridge") {
        let (accepted, dropped) = bridge_run(c["events"].as_array().expect("events"), s(c, "host_principal"));
        assert_eq!(accepted, strings(&c["expect_accepted"]), "{}", name(c));
        let want: Vec<(String, String)> = c["expect_dropped"].as_array().expect("expect_dropped").iter().map(|d| (s(d, "id").to_string(), s(d, "why").to_string())).collect();
        let got: Vec<(String, String)> = dropped.into_iter().map(|(id, why)| (id, why.to_string())).collect();
        assert_eq!(got, want, "{}", name(c));
        // the generator's filler events: origin `{type: hand, n: i, room}`, the last one a replay of the first
        if name(c) == "no_eviction_replay_after_20000" {
            let events = c["events"].as_array().expect("events");
            for (i, ev) in events.iter().enumerate() {
                let n = if i + 1 == events.len() { 0 } else { i };
                let origin = json!({"type": "hand", "n": n, "room": ev["origin"]["room"]});
                assert_eq!(bridged_id(&origin).expect("bridged_id"), s(ev, "id"), "event {i}");
            }
        }
    }
}

// -- 0.2 lengths -------------------------------------------------------------------------------------------------

#[test]
fn lengths() {
    for c in cases("lengths") {
        let got = within_json(s(c, "value"), n(c, "limit") as usize, s(c, "unit"));
        assert_eq!(got, c["ok"].as_bool().expect("ok"), "{}", name(c));
    }
}
