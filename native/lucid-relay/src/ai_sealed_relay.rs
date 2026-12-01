// AI-1 revision 6 R6.5 (docs/ai/contract.md): the relay's part of the sealed path. A person's device (a phone always, a
// Hub whose direct connection to the gateway fails to connect) posts a request sealed to its org's AI gateway
// (`POST /v1/ai/sealed`); the relay holds that HTTP request open with the item queued in memory, the gateway takes
// items with a long poll over its app certificate (`GET /v1/ai/sealed/next`) and answers each sealed
// (`POST /v1/ai/sealed/answer`), and the relay hands the answer back on the held request. The relay sees who and how
// big, never content: `eph`, `nonce` and `ct` are never logged, nothing here is persisted, a taken item keeps no
// `ct`, and an item leaves memory when its request ends (answered, timed out, or its caller went away).

use crate::meet::{self as m, Ctx, Identity, E, R};
use crate::meet_hub::{ai, pc, State};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_org_policy as op;
use parking_lot::{Condvar, Mutex, MutexGuard};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// `POST /v1/ai/sealed` and `POST /v1/ai/sealed/answer`: the whole body, at most 1.5 MiB.
pub const BODY_MAX: usize = 1536 * 1024;
/// Requests one gateway may have open (queued or taken, not yet answered).
const WAITING_MAX: usize = 256;
/// Requests one person may have in flight.
const IN_FLIGHT_MAX: usize = 4;
/// How long a held request waits for the gateway's answer.
const ANSWER_WAIT: Duration = Duration::from_secs(300);
/// A gateway that has not polled for this long is not connected.
const POLLED_WITHIN: Duration = Duration::from_secs(60);
/// Items one `next` answers.
const NEXT_MAX: usize = 8;
/// `next`'s `wait`, in seconds.
const NEXT_WAIT: std::ops::RangeInclusive<u64> = 1..=25;
/// How often a held request looks whether its caller went away.
const GONE_CHECK: Duration = Duration::from_secs(1);
/// `eph`: a P-384 SubjectPublicKeyInfo DER.
const EPH_LEN: usize = 120;
const NONCE_LEN: usize = 12;
/// AES-256-GCM's tag: the least a sealed `ct` can be.
const TAG_LEN: usize = 16;
/// The 429 answer's `retry_after_ms`.
const RETRY_AFTER_MS: i64 = 2000;

const TOO_MANY: &str = "too many AI requests in flight";
const NOT_CONNECTED: &str = "the organization's AI server is not connected";
const NO_ANSWER: &str = "the organization's AI server did not answer in time";
const ASK_SHAPE: &str = "a sealed AI request is {v: 1, gateway, eph, nonce, ct}: eph a P-384 public key, nonce 12 bytes and ct the sealed request, each base64";
const ANSWER_SHAPE: &str = "a sealed AI answer is {id, nonce, ct}: nonce 12 bytes and ct the sealed answer, each base64";
const WAIT_RANGE: &str = "wait must be a whole number of seconds from 1 to 25";

/// The relay's one queue (in memory only).
static SEALED: LazyLock<Sealed> = LazyLock::new(|| Sealed::new(ANSWER_WAIT, POLLED_WITHIN));

fn not_found() -> E {
    E::NotFound(ai::AI_NOT_FOUND.into())
}

fn too_many() -> E {
    E::Body(429, obj([("error", Value::from(TOO_MANY)), ("code", Value::from("deadline")), ("retry_after_ms", Value::from(RETRY_AFTER_MS))]))
}

fn health(status: u16, words: &str) -> E {
    E::Body(status, obj([("error", Value::from(words)), ("code", Value::from("health"))]))
}

// ── routes ───────────────────────────────────────────────────────────────────────────────────────────────────

/// `POST /v1/ai/sealed {v, gateway, eph, nonce, ct}` (a person's own device; an optional `session` is ignored) ->
/// `{v, nonce, ct}`, held until the gateway answers.
pub fn ask(c: &mut Ctx) -> R<Obj> {
    ask_on(&SEALED, c)
}

/// `GET /v1/ai/sealed/next?wait=` (the gateway's app certificate) -> `{items}`.
pub fn next(c: &mut Ctx) -> R<Obj> {
    next_on(&SEALED, c)
}

/// `POST /v1/ai/sealed/answer {id, nonce, ct}` (the gateway's app certificate) -> `{ok: true}`.
pub fn answer(c: &mut Ctx) -> R<Obj> {
    answer_on(&SEALED, c)
}

fn ask_on(s: &Sealed, c: &mut Ctx) -> R<Obj> {
    let (who, b) = (c.who(false)?, c.body_max(BODY_MAX)?);
    // 404 before the shape, so someone outside the org learns nothing
    let gateway = b.get("gateway").and_then(Value::as_str).unwrap_or_default();
    let policies = c.relay.hub.st.lock().pc_current();
    if !asker_may(&policies, &who, gateway) {
        return Err(not_found());
    }
    let ask = parse_ask(&b)?;
    s.ask(&who, ask, || c.caller_gone())
}

fn next_on(s: &Sealed, c: &mut Ctx) -> R<Obj> {
    let who = c.who(false)?;
    let policies = c.relay.hub.st.lock().pc_current();
    if !gateway_may(&policies, &who) {
        return Err(not_found());
    }
    let wait = c.q("wait", "").parse::<u64>().ok().filter(|w| NEXT_WAIT.contains(w)).ok_or_else(|| E::Bad(WAIT_RANGE.into()))?;
    Ok(s.next(&who.principal, Duration::from_secs(wait)))
}

fn answer_on(s: &Sealed, c: &mut Ctx) -> R<Obj> {
    let (who, b) = (c.who(false)?, c.body_max(BODY_MAX)?);
    let policies = c.relay.hub.st.lock().pc_current();
    if !gateway_may(&policies, &who) {
        return Err(not_found());
    }
    let (id, nonce, ct) = parse_answer(&b)?;
    s.answer(&who.principal, &id, nonce, ct)
}

/// A person's own device, covered by a current org policy whose `apps` has `gateway` as type `ai`.
fn asker_may(policies: &[Obj], who: &Identity, gateway: &str) -> bool {
    let named = |p: &Obj| {
        p.get("apps").and_then(Value::as_array).into_iter().flatten().any(|a| {
            a.get("type").and_then(Value::as_str) == Some("ai") && a.get("principal").and_then(Value::as_str) == Some(gateway)
        })
    };
    ai::ai_person(who) && who.own_device() && pc::service_kind(gateway) == "app" && policies.iter().any(|p| op::covers(p, &who.principal) && named(p))
}

/// An `ai` app (principal and device) of its org's current policy: the gateway its principal names.
fn gateway_may(policies: &[Obj], who: &Identity) -> bool {
    policies.iter().any(|p| State::ai_app_of(who, Some(p)))
}

// ── shapes ───────────────────────────────────────────────────────────────────────────────────────────────────

/// One sealed request as the device sent it (base64 kept as sent; the relay never opens it).
struct Ask {
    gateway: String,
    eph: String,
    nonce: String,
    ct: String,
}

/// Exactly `keys`, plus an optional string `session` (the devices send their usual one; it is not needed here).
fn keys_ok(b: &Obj, keys: &[&str]) -> bool {
    keys.iter().all(|k| b.contains_key(*k)) && b.iter().all(|(k, v)| keys.contains(&k.as_str()) || (k == "session" && v.is_string()))
}

/// The decoded length of strict standard base64 (padded, as pj::b64_strict takes it), without decoding it.
fn b64_len(v: Option<&Value>) -> Option<usize> {
    let t = v.and_then(Value::as_str)?.as_bytes();
    if t.len() % 4 != 0 {
        return None;
    }
    let pads = t.iter().rev().take_while(|&&c| c == b'=').count();
    if pads > 2 || !t[..t.len() - pads].iter().all(|&c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/') {
        return None;
    }
    Some(t.len() / 4 * 3 - pads)
}

fn parse_ask(b: &Obj) -> R<Ask> {
    let ok = keys_ok(b, &["v", "gateway", "eph", "nonce", "ct"])
        && pj::as_int(b.get("v")) == Some(1)
        && b64_len(b.get("eph")) == Some(EPH_LEN)
        && b64_len(b.get("nonce")) == Some(NONCE_LEN)
        && b64_len(b.get("ct")).is_some_and(|n| n >= TAG_LEN);
    if !ok {
        return m::bad(ASK_SHAPE);
    }
    Ok(Ask { gateway: pj::s(b, "gateway"), eph: pj::s(b, "eph"), nonce: pj::s(b, "nonce"), ct: pj::s(b, "ct") })
}

/// `(id, nonce, ct)`; an `id` that is not 32 lower-case hex is no item's (404).
fn parse_answer(b: &Obj) -> R<(String, String, String)> {
    let ok = keys_ok(b, &["id", "nonce", "ct"]) && b.get("id").is_some_and(Value::is_string) && b64_len(b.get("nonce")) == Some(NONCE_LEN) && b64_len(b.get("ct")).is_some_and(|n| n >= TAG_LEN);
    if !ok {
        return m::bad(ANSWER_SHAPE);
    }
    let id = pj::s(b, "id");
    if !crate::codec::lower_hex_ok(&id, 32) {
        return Err(not_found());
    }
    Ok((id, pj::s(b, "nonce"), pj::s(b, "ct")))
}

// ── the queue ────────────────────────────────────────────────────────────────────────────────────────────────

/// One held request.
struct Item {
    gateway: String,
    /// The caller's principal and device id.
    from: String,
    device: String,
    /// Emptied once the gateway took them.
    eph: String,
    ct: String,
    nonce: String,
    taken: bool,
    /// The gateway's sealed answer: `(nonce, ct)`.
    answer: Option<(String, String)>,
    /// Rung when the answer lands.
    bell: Arc<Condvar>,
}

/// One gateway that polled.
struct Gateway {
    polled: Instant,
    /// Item ids not yet taken, oldest first.
    waiting: VecDeque<String>,
    /// Its items not yet ended (waiting or taken).
    open: usize,
    /// Rung when an item is queued for it.
    bell: Arc<Condvar>,
}

impl Gateway {
    fn new(now: Instant) -> Gateway {
        Gateway { polled: now, waiting: VecDeque::new(), open: 0, bell: Arc::new(Condvar::new()) }
    }
}

#[derive(Default)]
struct Queues {
    gateways: HashMap<String, Gateway>,
    items: HashMap<String, Item>,
    /// Requests in flight per caller principal.
    callers: HashMap<String, usize>,
}

impl Queues {
    /// The item leaves: its caller's and gateway's counts drop, and an untaken one leaves its gateway's queue.
    fn end(&mut self, id: &str) {
        let Some(item) = self.items.remove(id) else { return };
        if let Some(n) = self.callers.get_mut(&item.from) {
            *n -= 1;
            if *n == 0 {
                self.callers.remove(&item.from);
            }
        }
        if let Some(g) = self.gateways.get_mut(&item.gateway) {
            g.open = g.open.saturating_sub(1);
            if !item.taken {
                g.waiting.retain(|w| w != id);
            }
        }
    }
}

/// The sealed path's queue. Memory is bounded: a gateway entry exists only for an `ai` app that polled (and is
/// forgotten once it stops polling with nothing open), each gateway has at most WAITING_MAX items, each caller at most
/// IN_FLIGHT_MAX, and every item ends with its held request.
pub struct Sealed {
    q: Mutex<Queues>,
    answer_wait: Duration,
    polled_within: Duration,
}

impl Sealed {
    fn new(answer_wait: Duration, polled_within: Duration) -> Sealed {
        Sealed { q: Mutex::new(Queues::default()), answer_wait, polled_within }
    }

    /// Queue `ask` from `who` and hold until the gateway answers (`{v, nonce, ct}`), the wait ends (504) or `gone`
    /// says the caller went away (checked every GONE_CHECK; the item is dropped and nothing is answered). 503 at once
    /// when the gateway has not polled within `polled_within`; 429 past either limit.
    fn ask(&self, who: &Identity, ask: Ask, mut gone: impl FnMut() -> bool) -> R<Obj> {
        let bytes = ask.ct.len();
        let start = Instant::now();
        let mut q = self.q.lock();
        let connected = q.gateways.get(&ask.gateway).map(|g| (start.saturating_duration_since(g.polled) <= self.polled_within, g.open));
        match connected {
            Some((true, _)) => {}
            quiet => {
                // a gateway that stopped polling with nothing open is forgotten
                if quiet.is_some_and(|(_, open)| open == 0) {
                    q.gateways.remove(&ask.gateway);
                }
                drop(q);
                m::log_info(&format!("ai_sealed_refused from={} device={} gateway={} why=not_connected", m::kv(&who.principal), m::kv(&who.device), m::kv(&ask.gateway)));
                return Err(health(503, NOT_CONNECTED));
            }
        }
        let busy = connected.is_some_and(|(_, open)| open >= WAITING_MAX) || q.callers.get(&who.principal).is_some_and(|n| *n >= IN_FLIGHT_MAX);
        if busy {
            drop(q);
            m::log_info(&format!("ai_sealed_refused from={} device={} gateway={} why=busy", m::kv(&who.principal), m::kv(&who.device), m::kv(&ask.gateway)));
            return Err(too_many());
        }
        let id = pj::token_hex(16);
        let bell = Arc::new(Condvar::new());
        let Ask { gateway, eph, nonce, ct } = ask;
        q.items.insert(id.clone(), Item { gateway: gateway.clone(), from: who.principal.clone(), device: who.device.clone(), eph, ct, nonce, taken: false, answer: None, bell: bell.clone() });
        *q.callers.entry(who.principal.clone()).or_insert(0) += 1;
        if let Some(g) = q.gateways.get_mut(&gateway) {
            g.open += 1;
            g.waiting.push_back(id.clone());
            g.bell.notify_all();
        }
        m::log_info(&format!("ai_sealed id={id} from={} device={} gateway={} bytes={bytes}", m::kv(&who.principal), m::kv(&who.device), m::kv(&gateway)));
        let deadline = start + self.answer_wait;
        let outcome = loop {
            if let Some(answer) = q.items.get_mut(&id).and_then(|i| i.answer.take()) {
                break Ok(answer);
            }
            let now = Instant::now();
            if now >= deadline {
                break Err(("timeout", health(504, NO_ANSWER)));
            }
            bell.wait_for(&mut q, (deadline - now).min(GONE_CHECK));
            let unanswered = q.items.get(&id).is_some_and(|i| i.answer.is_none());
            if unanswered && MutexGuard::unlocked(&mut q, &mut gone) {
                break Err(("gone", E::ClientGone));
            }
        };
        q.end(&id);
        drop(q);
        let ms = start.elapsed().as_millis();
        match outcome {
            Ok((nonce, ct)) => {
                m::log_info(&format!("ai_sealed_done id={id} outcome=answered bytes={} ms={ms}", ct.len()));
                Ok(obj([("v", Value::from(1)), ("nonce", Value::from(nonce)), ("ct", Value::from(ct))]))
            }
            Err((outcome, e)) => {
                m::log_info(&format!("ai_sealed_done id={id} outcome={outcome} ms={ms}"));
                Err(e)
            }
        }
    }

    /// The gateway's long poll: up to NEXT_MAX items queued for `gateway`, waiting up to `wait` for the first one.
    fn next(&self, gateway: &str, wait: Duration) -> Obj {
        let deadline = Instant::now() + wait;
        let mut q = self.q.lock();
        let out = loop {
            let now = Instant::now();
            let Queues { gateways, items, .. } = &mut *q;
            let g = gateways.entry(gateway.to_string()).or_insert_with(|| Gateway::new(now));
            g.polled = now;
            let bell = g.bell.clone();
            let mut out = Vec::new();
            while out.len() < NEXT_MAX {
                let Some(id) = g.waiting.pop_front() else { break };
                if let Some(item) = items.get_mut(&id) {
                    item.taken = true;
                    out.push(Value::Object(obj([
                        ("id", Value::from(id)),
                        ("from", Value::from(item.from.clone())),
                        ("device", Value::from(item.device.clone())),
                        ("eph", Value::from(std::mem::take(&mut item.eph))),
                        ("nonce", Value::from(item.nonce.clone())),
                        ("ct", Value::from(std::mem::take(&mut item.ct))),
                    ])));
                }
            }
            if !out.is_empty() || now >= deadline {
                break out;
            }
            bell.wait_for(&mut q, deadline - now);
        };
        if let Some(g) = q.gateways.get_mut(gateway) {
            g.polled = Instant::now();
        }
        drop(q);
        if !out.is_empty() {
            m::log_info(&format!("ai_sealed_next gateway={} items={}", m::kv(gateway), out.len()));
        }
        obj([("items", Value::Array(out))])
    }

    /// The gateway's sealed answer to item `id`: only the gateway it was queued for, once, while its caller waits.
    fn answer(&self, gateway: &str, id: &str, nonce: String, ct: String) -> R<Obj> {
        let bytes = ct.len();
        let mut q = self.q.lock();
        let Some(item) = q.items.get_mut(id).filter(|i| i.gateway == gateway && i.taken && i.answer.is_none()) else {
            drop(q);
            m::log_info(&format!("ai_sealed_answer id={} gateway={} outcome=unknown", m::kv(id), m::kv(gateway)));
            return Err(not_found());
        };
        item.answer = Some((nonce, ct));
        item.bell.notify_all();
        drop(q);
        m::log_info(&format!("ai_sealed_answer id={id} gateway={} bytes={bytes}", m::kv(gateway)));
        Ok(obj([("ok", Value::Bool(true))]))
    }

    #[cfg(test)]
    fn open(&self, gateway: &str) -> usize {
        self.q.lock().gateways.get(gateway).map_or(0, |g| g.open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};

    const GW: &str = "ai@apps.acme.example";

    fn person(principal: &str) -> Identity {
        Identity { principal: principal.into(), device: "0123456789abcdef".into(), kind: "person".into(), ..Default::default() }
    }

    fn gateway_app(principal: &str, device: &str) -> Identity {
        Identity { principal: principal.into(), device: device.into(), kind: "app".into(), orgs: vec!["acme".into()], ..Default::default() }
    }

    fn policy(app_type: &str) -> Obj {
        json!({"org": "acme", "domains": ["acme.example"], "apps": [{"principal": GW, "device": "gw01", "type": app_type}]}).as_object().cloned().unwrap()
    }

    fn sealed_ask(gateway: &str) -> Ask {
        Ask { gateway: gateway.into(), eph: pj::b64(&[4u8; EPH_LEN]), nonce: pj::b64(&[1u8; NONCE_LEN]), ct: pj::b64(&[9u8; 40]) }
    }

    fn body(v: Value) -> Obj {
        v.as_object().cloned().unwrap()
    }

    fn exact(e: E) -> (u16, Value) {
        match e {
            E::Body(status, b) => (status, Value::Object(b)),
            other => panic!("not an exact body: {other:?}"),
        }
    }

    /// The gateway polls until it holds `n` items (each poll at most 1 s).
    fn take(s: &Sealed, n: usize) -> Vec<Value> {
        let mut got = Vec::new();
        let until = Instant::now() + Duration::from_secs(10);
        while got.len() < n && Instant::now() < until {
            got.extend(s.next(GW, Duration::from_secs(1))["items"].as_array().cloned().unwrap_or_default());
        }
        got
    }

    /// Only a person's own device covered by a policy naming the gateway as an `ai` app may ask; only that `ai` app
    /// (principal, device and org) takes and answers.
    #[test]
    fn only_covered_people_ask_and_only_the_ai_app_polls() {
        let ai = [policy("ai")];
        let ann = person("ann@acme.example");
        assert!(asker_may(&ai, &ann, GW));
        assert!(!asker_may(&[policy("api")], &ann, GW), "an app of another type");
        assert!(!asker_may(&ai, &ann, "other@apps.acme.example"), "a gateway the policy does not name");
        assert!(!asker_may(&ai, &person("zed@elsewhere.example"), GW), "a domain the policy does not cover");
        assert!(!asker_may(&[], &ann, GW), "no current policy");
        assert!(!asker_may(&ai, &Identity { device: String::new(), ..ann.clone() }, GW), "no device of its own");
        assert!(!asker_may(&ai, &Identity { guest: true, ..ann.clone() }, GW), "a guest");
        assert!(!asker_may(&ai, &gateway_app(GW, "gw01"), GW), "an app never asks");
        assert!(gateway_may(&ai, &gateway_app(GW, "gw01")));
        assert!(!gateway_may(&[policy("api")], &gateway_app(GW, "gw01")), "not an ai app");
        assert!(!gateway_may(&ai, &gateway_app(GW, "gw02")), "another device");
        assert!(!gateway_may(&ai, &Identity { orgs: vec!["beta".into()], ..gateway_app(GW, "gw01") }), "another org");
        assert!(!gateway_may(&ai, &ann), "a person");
    }

    /// Through the routes on a relay with no current policy: every caller is told 404 `not found`, the body read.
    #[test]
    fn the_routes_refuse_anyone_without_a_policy_with_404() {
        use std::io::BufReader;
        use std::net::{TcpListener, TcpStream};
        let relay = m::test_relay(m::Settings { state_dir: String::new(), ..m::Settings::default() });
        let s = Sealed::new(ANSWER_WAIT, POLLED_WITHIN);
        let call = |route: fn(&Sealed, &mut Ctx) -> R<Obj>, who: Identity, query: &str, b: Value| -> R<Obj> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let conn = rustls::ServerConnection::new(relay.tls.read().clone()).unwrap();
            let mut reader = BufReader::new(m::Tls::new(conn, tcp));
            let head = m::Head { requestline: "POST /v1/ai/sealed HTTP/1.1".into(), method: "POST".into(), target: "/v1/ai/sealed".into(), close: false, headers: Vec::new() };
            let mut c = Ctx::web(&relay, &mut reader, &head, "198.51.100.1", "/v1/ai/sealed".into(), query, who, Some(body(b)));
            route(&s, &mut c)
        };
        let ask = json!({"v": 1, "gateway": GW, "eph": pj::b64(&[4u8; EPH_LEN]), "nonce": pj::b64(&[1u8; NONCE_LEN]), "ct": pj::b64(&[9u8; 40])});
        let refused = |r: R<Obj>| matches!(r, Err(E::NotFound(w)) if w == "not found");
        assert!(refused(call(ask_on, person("ann@acme.example"), "", ask.clone())));
        assert!(refused(call(ask_on, gateway_app(GW, "gw01"), "", ask)));
        assert!(refused(call(next_on, gateway_app(GW, "gw01"), "wait=1", json!({}))));
        assert!(refused(call(next_on, person("ann@acme.example"), "wait=1", json!({}))));
        assert!(refused(call(answer_on, gateway_app(GW, "gw01"), "", json!({"id": "ab".repeat(16), "nonce": pj::b64(&[1u8; 12]), "ct": pj::b64(&[2u8; 16])}))));
        assert_eq!(s.open(GW), 0, "nothing queued");
    }

    #[test]
    fn requests_and_answers_have_their_exact_shapes() {
        let good = json!({"v": 1, "gateway": GW, "eph": pj::b64(&[4u8; EPH_LEN]), "nonce": pj::b64(&[1u8; NONCE_LEN]), "ct": pj::b64(&[9u8; 16])});
        assert!(parse_ask(&body(good.clone())).is_ok());
        let mut with_session = good.clone();
        with_session["session"] = json!("s1");
        assert!(parse_ask(&body(with_session)).is_ok(), "the devices' session is accepted and ignored");
        let bad = |k: &str, v: Value| {
            let mut b = good.clone();
            if v.is_null() {
                b.as_object_mut().unwrap().remove(k);
            } else {
                b[k] = v;
            }
            matches!(parse_ask(&body(b)), Err(E::Bad(w)) if w == ASK_SHAPE)
        };
        assert!(bad("v", json!(2)));
        assert!(bad("v", json!(true)));
        assert!(bad("eph", json!(pj::b64(&[4u8; 91]))), "not a P-384 SPKI");
        assert!(bad("nonce", json!(pj::b64(&[1u8; 16]))));
        assert!(bad("nonce", json!("AAAAAAAAAAAAAAA*")), "not base64");
        assert!(bad("ct", json!(pj::b64(&[9u8; 15]))), "shorter than a tag");
        assert!(bad("ct", Value::Null));
        assert!(bad("extra", json!("x")));
        assert!(bad("session", json!(7)));
        assert_eq!(b64_len(Some(&json!(pj::b64(&[0u8; 120])))), Some(120));
        assert_eq!(b64_len(Some(&json!("AA=="))), Some(1));
        assert_eq!(b64_len(Some(&json!("AA="))), None);
        let answer = json!({"id": "ab".repeat(16), "nonce": pj::b64(&[1u8; 12]), "ct": pj::b64(&[2u8; 16])});
        assert!(parse_answer(&body(answer.clone())).is_ok());
        let mut short = answer.clone();
        short["nonce"] = json!(pj::b64(&[1u8; 8]));
        assert!(matches!(parse_answer(&body(short)), Err(E::Bad(w)) if w == ANSWER_SHAPE));
        let mut odd = answer;
        odd["id"] = json!("AB".repeat(16));
        assert!(matches!(parse_answer(&body(odd)), Err(E::NotFound(_))), "no item has that id");
    }

    /// 503 at once, with its exact body, while the gateway has never polled or not within the window.
    #[test]
    fn a_gateway_that_does_not_poll_is_not_connected() {
        let s = Sealed::new(ANSWER_WAIT, Duration::from_millis(100));
        let ann = person("ann@acme.example");
        let want = (503, json!({"error": "the organization's AI server is not connected", "code": "health"}));
        assert_eq!(exact(s.ask(&ann, sealed_ask(GW), || false).unwrap_err()), want);
        s.next(GW, Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(exact(s.ask(&ann, sealed_ask(GW), || false).unwrap_err()), want);
        assert_eq!(s.open(GW), 0);
        assert!(s.q.lock().gateways.is_empty(), "a quiet gateway with nothing open is forgotten");
    }

    /// The device's request reaches the gateway as sent (with the caller's principal and device), only that gateway
    /// answers, once, and the answer goes back on the held request.
    #[test]
    fn a_request_goes_round_trip_and_only_its_gateway_answers() {
        let s = Arc::new(Sealed::new(ANSWER_WAIT, POLLED_WITHIN));
        assert_eq!(s.next(GW, Duration::from_millis(1))["items"], json!([]), "nothing waiting");
        let other = "other@apps.acme.example";
        s.next(other, Duration::from_millis(1));
        let sent = sealed_ask(GW);
        let (eph, nonce, ct) = (sent.eph.clone(), sent.nonce.clone(), sent.ct.clone());
        let asker = {
            let s = s.clone();
            std::thread::spawn(move || s.ask(&person("ann@acme.example"), sent, || false))
        };
        let items = take(&s, 1);
        assert_eq!(items.len(), 1);
        let item = items[0].as_object().unwrap();
        let id = pj::s(item, "id");
        assert!(crate::codec::lower_hex_ok(&id, 32), "{id}");
        assert_eq!((pj::s(item, "from"), pj::s(item, "device")), ("ann@acme.example".to_string(), "0123456789abcdef".to_string()));
        assert_eq!((pj::s(item, "eph"), pj::s(item, "nonce"), pj::s(item, "ct")), (eph, nonce, ct));
        assert_eq!(item.len(), 6);
        assert_eq!(s.next(other, Duration::from_millis(1))["items"], json!([]), "another gateway never sees it");
        let (a_nonce, a_ct) = (pj::b64(&[5u8; 12]), pj::b64(&[6u8; 64]));
        assert!(matches!(s.answer(other, &id, a_nonce.clone(), a_ct.clone()), Err(E::NotFound(_))), "another gateway may not answer");
        assert!(matches!(s.answer(GW, &"cd".repeat(16), a_nonce.clone(), a_ct.clone()), Err(E::NotFound(_))), "an unknown id");
        assert_eq!(s.answer(GW, &id, a_nonce.clone(), a_ct.clone()).unwrap(), body(json!({"ok": true})));
        let got = asker.join().unwrap().unwrap();
        assert_eq!(got, body(json!({"v": 1, "nonce": a_nonce, "ct": a_ct})));
        assert!(matches!(s.answer(GW, &id, pj::b64(&[5u8; 12]), pj::b64(&[6u8; 64])), Err(E::NotFound(_))), "an answered id");
        assert_eq!(s.open(GW), 0);
        assert!(s.q.lock().callers.is_empty());
    }

    /// At most IN_FLIGHT_MAX per caller and WAITING_MAX per gateway, else 429 with its exact body; callers that went
    /// away leave the queue.
    #[test]
    fn the_queue_limits_answer_429_and_callers_that_leave_are_dropped() {
        let want = (429, json!({"error": "too many AI requests in flight", "code": "deadline", "retry_after_ms": 2000}));
        let s = Arc::new(Sealed::new(ANSWER_WAIT, POLLED_WITHIN));
        s.next(GW, Duration::from_millis(1));
        let leave = Arc::new(AtomicBool::new(false));
        let hold = |principal: String| {
            let (s, leave) = (s.clone(), leave.clone());
            std::thread::spawn(move || s.ask(&person(&principal), sealed_ask(GW), || leave.load(Ordering::SeqCst)))
        };
        let wait_open = |n: usize| {
            let until = Instant::now() + Duration::from_secs(10);
            while s.open(GW) < n && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(s.open(GW), n);
        };
        // one caller: 4 in flight, the fifth refused; another caller still gets in
        let ann: Vec<_> = (0..IN_FLIGHT_MAX).map(|_| hold("ann@acme.example".into())).collect();
        wait_open(IN_FLIGHT_MAX);
        assert_eq!(exact(s.ask(&person("ann@acme.example"), sealed_ask(GW), || false).unwrap_err()), want.clone());
        // the gateway: WAITING_MAX open in all, the next refused
        let more: Vec<_> = (IN_FLIGHT_MAX..WAITING_MAX).map(|i| hold(format!("p{i}@acme.example"))).collect();
        wait_open(WAITING_MAX);
        assert_eq!(exact(s.ask(&person("zed@acme.example"), sealed_ask(GW), || false).unwrap_err()), want);
        // every caller goes away: each held request ends with nobody to answer, and its item leaves
        leave.store(true, Ordering::SeqCst);
        for h in ann.into_iter().chain(more) {
            assert!(matches!(h.join().unwrap(), Err(E::ClientGone)));
        }
        assert_eq!(s.open(GW), 0);
        assert_eq!(s.next(GW, Duration::from_millis(1))["items"], json!([]), "nothing left to take");
        let q = s.q.lock();
        assert!(q.items.is_empty() && q.callers.is_empty());
    }

    /// No answer in time: 504 with its exact body, and the item is gone (a late answer is 404).
    #[test]
    fn an_unanswered_request_times_out_with_504() {
        let s = Arc::new(Sealed::new(Duration::from_millis(300), POLLED_WITHIN));
        s.next(GW, Duration::from_millis(1));
        let asker = {
            let s = s.clone();
            std::thread::spawn(move || s.ask(&person("ann@acme.example"), sealed_ask(GW), || false))
        };
        let items = take(&s, 1);
        let id = pj::s(items[0].as_object().unwrap(), "id");
        let want = (504, json!({"error": "the organization's AI server did not answer in time", "code": "health"}));
        assert_eq!(exact(asker.join().unwrap().unwrap_err()), want);
        assert!(matches!(s.answer(GW, &id, pj::b64(&[5u8; 12]), pj::b64(&[6u8; 16])), Err(E::NotFound(_))), "an expired id");
        // an item never taken times out too, and leaves the gateway's queue
        let started = Instant::now();
        assert_eq!(exact(s.ask(&person("ann@acme.example"), sealed_ask(GW), || false).unwrap_err()).0, 504);
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert_eq!(s.open(GW), 0);
        assert_eq!(s.next(GW, Duration::from_millis(1))["items"], json!([]));
    }
}
