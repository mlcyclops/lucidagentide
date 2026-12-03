// SC-1c wire contract 8.10 (docs/capacity/contract-sc1c-wire.md) on the relay: what the Admin Console's Own network
// page reads from the own-network stores. The last outage is the newest run of overlapping session logs (8.9; a log
// whose `left` is 0 runs until now). From it: the devices seen on the own network (each log's author, site, entered
// and left); the devices with own-network messages waiting to upload (named in another device's log `peers` or in the
// `by` of a stored receipt taken on one of the outage's networks, with no log of their own for that outage whose
// `left` is not 0); and the calls of the outage (named in its logs' `calls`, or by a `rec:` item sent on one of its
// networks) with what the relay can attribute (section 14 amendment 3): the roles its members' logs report, the side
// rooms bridges reported, the stages and floor grants bridged to the relay, the call records by status and kind, and
// merges still waiting for their records. Held items by verdict and the 8.2 collisions cover everything kept.
// A child module of meet_hub: it shares the one lock.

use super::*;
use crate::ce_device as cd;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Held items and calls the page lists at most (the counts cover all of them).
pub const ROWS_MAX: usize = 500;

fn int(v: Option<&Value>) -> i64 {
    v.and_then(cd::int_of).unwrap_or(0)
}

fn text(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

/// One kept session log (8.9).
struct Log<'a> {
    principal: &'a str,
    device: &'a str,
    net: &'a str,
    site: &'a str,
    entered: i64,
    left: i64,
    body: &'a Value,
}

/// The newest run of overlapping logs, by `entered`; a log still open (`left` 0) runs until `now`.
fn last_outage(mut logs: Vec<Log<'_>>, now: i64) -> Vec<Log<'_>> {
    logs.sort_by(|a, b| (a.entered, a.principal, a.device).cmp(&(b.entered, b.principal, b.device)));
    let (mut start, mut end) = (0, i64::MIN);
    for (i, l) in logs.iter().enumerate() {
        let until = if l.left == 0 { now } else { l.left };
        if i == 0 || l.entered > end {
            start = i;
            end = until;
        } else {
            end = end.max(until);
        }
    }
    logs.split_off(start)
}

/// A device a log or receipt of the outage names waits, last seen at `at`, unless it closed a log of its own.
fn named<'a>(waiting: &mut BTreeMap<(&'a str, &'a str), i64>, closed: &BTreeSet<(&'a str, &'a str)>, key: (&'a str, &'a str), at: i64) {
    if !key.0.is_empty() && !key.1.is_empty() && !closed.contains(&key) {
        let last = waiting.entry(key).or_insert(0);
        *last = (*last).max(at);
    }
}

/// What the relay holds of one call's `rec:` items.
#[derive(Default)]
struct Records<'a> {
    status: BTreeMap<&'a str, usize>,
    kinds: BTreeMap<&'a str, usize>,
    /// `log` records attributed to each side room by the anchor term that admitted them.
    logs: BTreeMap<&'a str, usize>,
}

fn counts(m: &BTreeMap<&str, usize>) -> Value {
    Value::Object(m.iter().map(|(k, n)| (k.to_string(), Value::from(*n))).collect())
}

impl State {
    fn onv_name(&self, principal: &str) -> String {
        as_obj(self.directory.get(principal)).map(|e| pj::s(e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| principal.to_string())
    }

    fn onv_label(&self, principal: &str, device: &str) -> String {
        as_obj(self.directory.get(principal)).and_then(|e| as_obj(e.get("devices"))).and_then(|d| as_obj(d.get(device))).map(|d| pj::s(d, "label")).unwrap_or_default()
    }

    /// `{principal, name, device, label}` of a device as the directory knows it.
    fn onv_device(&self, principal: &str, device: &str) -> Obj {
        obj([
            ("principal", Value::from(principal)),
            ("name", Value::from(self.onv_name(principal))),
            ("device", Value::from(device)),
            ("label", Value::from(self.onv_label(principal, device))),
        ])
    }

    /// The page's relay part at `now` (ms).
    pub(super) fn onv_view(&self, now: i64) -> Obj {
        let part = |k: &str| self.ext.get("ownnet").and_then(|o| o.get(k)).and_then(Value::as_object);
        let logs: Vec<Log> = part("logs")
            .into_iter()
            .flatten()
            .filter_map(|(_, e)| {
                let body = e.get("log")?;
                let by = body.get("by");
                let (principal, device) = (text(by.and_then(|b| b.get("principal"))), text(by.and_then(|b| b.get("device"))));
                (!principal.is_empty() && !device.is_empty()).then(|| Log { principal, device, net: text(body.get("net")), site: text(body.get("site")), entered: int(body.get("entered")), left: int(body.get("left")), body })
            })
            .collect();
        let outage = last_outage(logs, now);
        let nets: BTreeSet<&str> = outage.iter().map(|l| l.net).collect();
        let window = match outage.first() {
            None => Value::Null,
            Some(first) => {
                let open = outage.iter().any(|l| l.left == 0);
                let to = if open { 0 } else { outage.iter().map(|l| l.left).max().unwrap_or(0) };
                Value::Object(obj([("from", Value::from(first.entered)), ("to", Value::from(to)), ("open", Value::Bool(open))]))
            }
        };
        let seen: Vec<Value> = outage
            .iter()
            .map(|l| {
                let mut d = self.onv_device(l.principal, l.device);
                d.insert("site".into(), Value::from(l.site));
                d.insert("entered".into(), Value::from(l.entered));
                d.insert("left".into(), Value::from(l.left));
                Value::Object(d)
            })
            .collect();

        // waiting to upload: named by a peer's log or a receipt of the outage, without a closed log of their own
        let closed: BTreeSet<(&str, &str)> = outage.iter().filter(|l| l.left != 0).map(|l| (l.principal, l.device)).collect();
        let mut waiting: BTreeMap<(&str, &str), i64> = BTreeMap::new();
        for l in &outage {
            for peer in l.body.get("peers").and_then(Value::as_array).into_iter().flatten() {
                named(&mut waiting, &closed, (text(peer.get("principal")), text(peer.get("device"))), int(peer.get("last")));
            }
        }
        for r in part("receipts").into_iter().flatten().filter_map(|(_, r)| r.get("receipt")) {
            if nets.contains(&text(r.get("net"))) {
                let by = r.get("by");
                named(&mut waiting, &closed, (text(by.and_then(|b| b.get("principal"))), text(by.and_then(|b| b.get("device")))), int(r.get("seen")));
            }
        }
        let mut rows: Vec<((&str, &str), i64)> = waiting.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let last_seen = rows.first().map_or(0, |r| r.1);
        let waiting_devices: Vec<Value> = rows
            .iter()
            .map(|((p, d), at)| {
                let mut o = self.onv_device(p, d);
                o.insert("last_seen".into(), Value::from(*at));
                Value::Object(o)
            })
            .collect();

        // held items by verdict, the 8.2 collisions, and the call records of each call
        let mut by_verdict: BTreeMap<&str, usize> = BTreeMap::new();
        let mut held: Vec<(i64, Value)> = Vec::new();
        let mut collided: BTreeMap<(&str, &str), (usize, i64)> = BTreeMap::new();
        let mut records: BTreeMap<&str, Records> = BTreeMap::new();
        let mut item_calls: BTreeSet<&str> = BTreeSet::new();
        for (h, r) in part("items").into_iter().flatten() {
            let Some(r) = r.as_object() else { continue };
            let (principal, device) = (text(r.get("from").and_then(|f| f.get("principal"))), text(r.get("d")));
            let (cid, status) = (text(r.get("cid")), text(r.get("status")));
            if r.get("collision") == Some(&Value::Bool(true)) {
                let c = collided.entry((principal, device)).or_insert((0, 0));
                c.0 += 1;
                c.1 = c.1.max(int(r.get("received_at")));
            }
            if let Some(call) = cid.strip_prefix("rec:") {
                if nets.contains(&text(r.get("net"))) {
                    item_calls.insert(call);
                }
                let rec = records.entry(call).or_default();
                *rec.status.entry(status).or_insert(0) += 1;
                *rec.kinds.entry(text(r.get("k"))).or_insert(0) += 1;
                let room = text(r.get("room"));
                if text(r.get("k")) == "log" && !room.is_empty() && matches!(status, "committed" | "held") {
                    *rec.logs.entry(room).or_insert(0) += 1;
                }
            }
            if status != "held" {
                continue;
            }
            let verdict = text(r.get("verdict"));
            *by_verdict.entry(verdict).or_insert(0) += 1;
            let at = int(r.get("done_at"));
            let mut o = self.onv_device(principal, device);
            o.insert("h".into(), Value::from(h.clone()));
            o.insert("cid".into(), Value::from(cid));
            o.insert("verdict".into(), Value::from(verdict));
            o.insert("received_at".into(), Value::from(int(r.get("received_at"))));
            o.insert("at".into(), Value::from(at));
            held.push((at, Value::Object(o)));
        }
        let held_total = held.len();
        held.sort_by(|a, b| b.0.cmp(&a.0));
        held.truncate(ROWS_MAX);
        let mut collisions: Vec<(i64, Value)> = collided
            .iter()
            .map(|((p, d), (n, at))| {
                let mut o = self.onv_device(p, d);
                o.insert("items".into(), Value::from(*n));
                o.insert("at".into(), Value::from(*at));
                (*at, Value::Object(o))
            })
            .collect();
        collisions.sort_by(|a, b| b.0.cmp(&a.0));

        // the calls of the outage
        let mut roles: BTreeMap<&str, Vec<(i64, Obj)>> = item_calls.into_iter().map(|c| (c, Vec::new())).collect();
        for l in &outage {
            for c in l.body.get("calls").and_then(Value::as_array).into_iter().flatten() {
                let id = text(c.get("call"));
                if id.is_empty() {
                    continue;
                }
                let mut o = self.onv_device(l.principal, l.device);
                for k in ["room", "role"] {
                    o.insert(k.into(), Value::from(text(c.get(k))));
                }
                o.insert("site".into(), Value::from(l.site));
                o.insert("joined".into(), Value::from(int(c.get("joined"))));
                o.insert("left".into(), Value::from(int(c.get("left"))));
                roles.entry(id).or_default().push((int(c.get("joined")), o));
            }
        }
        let empty = Records::default();
        let mut calls: Vec<(i64, Value)> = roles.into_iter().map(|(id, mut members)| {
            members.sort_by(|a, b| a.0.cmp(&b.0));
            let kept = self.ext.get("ownnet_calls").and_then(|c| c.get("calls")).and_then(|c| c.get(id)).and_then(Value::as_object);
            let kept_list = |k: &str| kept.and_then(|c| c.get(k)).and_then(Value::as_array).cloned().unwrap_or_default();
            let sides = kept.and_then(|c| c.get("side")).and_then(Value::as_object);
            let rec = records.get(id).unwrap_or(&empty);
            let mut room_ids: BTreeSet<&str> = members.iter().filter_map(|(_, m)| m.get("room").and_then(Value::as_str)).filter(|r| !r.is_empty()).collect();
            room_ids.extend(sides.into_iter().flatten().map(|(r, _)| r.as_str()));
            room_ids.extend(rec.logs.keys().copied());
            let rooms: Vec<Value> = room_ids
                .into_iter()
                .map(|room| {
                    let side = sides.and_then(|s| s.get(room)).and_then(Value::as_object);
                    let site = side.map(|s| pj::s(s, "site")).filter(|s| !s.is_empty()).or_else(|| members.iter().find(|(_, m)| m.get("room").and_then(Value::as_str) == Some(room)).map(|(_, m)| pj::s(m, "site"))).unwrap_or_default();
                    let field = |k: &str| side.and_then(|s| s.get(k)).cloned().unwrap_or(Value::Null);
                    Value::Object(obj([
                        ("room", Value::from(room)),
                        ("site", Value::from(site)),
                        ("anchor", field("anchor")),
                        ("standby", field("standby")),
                        ("bridge", field("bridge")),
                        ("acting_host", field("acting_host")),
                        ("logs", Value::from(rec.logs.get(room).copied().unwrap_or(0))),
                    ]))
                })
                .collect();
            let mut decisions: Vec<(i64, Value)> = kept_list("grants")
                .into_iter()
                .map(|g| {
                    let at = int(g.get("at"));
                    let mut o = g.as_object().cloned().unwrap_or_default();
                    o.insert("kind".into(), Value::from("floor"));
                    (at, Value::Object(o))
                })
                .collect();
            for (joined, m) in members.iter().filter(|(_, m)| m.get("role").and_then(Value::as_str) == Some("acting_host")) {
                decisions.push((*joined, Value::Object(obj([("kind", Value::from("acting_host")), ("principal", m.get("principal").cloned().unwrap_or(Value::Null)), ("room", m.get("room").cloned().unwrap_or(Value::Null)), ("at", Value::from(*joined))]))));
            }
            decisions.sort_by(|a, b| a.0.cmp(&b.0));
            let pending: Vec<Value> = kept.and_then(|c| c.get("pending")).and_then(Value::as_object).into_iter().flatten().map(|(room, p)| json!({"room": room, "site": p.get("site").cloned().unwrap_or(Value::from(""))})).collect();
            let host = kept.map(|c| pj::s(c, "host")).unwrap_or_default();
            let first = members.first().map_or(0, |m| m.0);
            let row = obj([
                ("call", Value::from(id)),
                ("room", Value::from(kept.map(|c| pj::s(c, "room")).unwrap_or_default())),
                ("hostName", Value::from(if host.is_empty() { String::new() } else { self.onv_name(&host) })),
                ("host", Value::from(host)),
                ("rooms", Value::Array(rooms)),
                ("roles", Value::Array(members.into_iter().map(|(_, m)| Value::Object(m)).collect())),
                ("stages", Value::Array(kept_list("stages"))),
                ("decisions", Value::Array(decisions.into_iter().map(|(_, d)| d).collect())),
                ("records", json!({"status": counts(&rec.status), "kinds": counts(&rec.kinds)})),
                ("pending", Value::Array(pending)),
            ]);
            (first, Value::Object(row))
        }).collect();
        calls.sort_by(|a, b| a.0.cmp(&b.0));
        calls.truncate(ROWS_MAX);

        obj([
            ("outage", window),
            ("seen", Value::Array(seen)),
            ("waiting", json!({"count": waiting_devices.len(), "last_seen": last_seen, "devices": waiting_devices})),
            ("held", json!({"total": held_total, "byVerdict": counts(&by_verdict), "items": held.into_iter().map(|(_, v)| v).collect::<Vec<_>>()})),
            ("collisions", Value::Array(collisions.into_iter().map(|(_, v)| v).collect())),
            ("calls", Value::Array(calls.into_iter().map(|(_, v)| v).collect())),
        ])
    }
}

impl Hub {
    /// The relay part of the Admin Console's Own network page (8.10) at `now` (ms).
    pub fn ownnet_console(&self, now: i64) -> Obj {
        self.st.lock().onv_view(now)
    }

    /// Tests: the stores as an outage's uploads and commit passes leave them (the Own network page's fixture).
    #[cfg(test)]
    pub(crate) fn ownnet_console_seed(&self) {
        tests::seed(&mut self.st.lock());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NET_A: &str = "3b9d2e0f71c84a65b0e1d7c2a9f34e18";
    const NET_B: &str = "77777777777777777777777777777777";
    const CALL: &str = "c0ffee00c0ffee00c0ffee00c0ffee00";

    fn log(principal: &str, device: &str, net: &str, entered: i64, left: i64, peers: Value, calls: Value) -> Value {
        json!({"log": {"v": 1, "typ": "lucid-meet-ownnet-log", "by": {"principal": principal, "device": device, "serial": "9c02"}, "net": net,
            "entered": entered, "left": left, "site": "Tampa office", "peers": peers, "calls": calls, "failed_joins": [], "cuts": []}, "h": "x", "size": 1, "kept_at": 1})
    }

    /// Seeds the stores directly, as the upload and commit passes leave them.
    pub(crate) fn seed(st: &mut State) {
        st.directory.insert("sam@acme.test".into(), json!({"name": "Sam", "devices": {"0b3f6e21a9c84d57": {"label": "Sam's laptop"}}}));
        st.directory.insert("dana@acme.test".into(), json!({"name": "Dana", "devices": {"7c1e5a90d2b44f3a": {"label": "Pixel 8"}}}));
        let older = log("old@acme.test", "1111111111111111", NET_B, 1_000, 2_000, json!([{"principal": "gone@acme.test", "device": "2222222222222222", "first": 1_000, "last": 1_900}]), json!([]));
        let sam = log("sam@acme.test", "0b3f6e21a9c84d57", NET_A, 10_000, 20_000,
            json!([{"principal": "dana@acme.test", "device": "7c1e5a90d2b44f3a", "first": 10_500, "last": 19_000}, {"principal": "lee@acme.test", "device": "aaaaaaaaaaaaaaaa", "first": 10_600, "last": 12_000}]),
            json!([{"call": CALL, "room": "s-9a41c07e33d2b815", "joined": 11_000, "left": 18_000, "role": "anchor", "terms": [1]},
                {"call": CALL, "room": "s-9a41c07e33d2b815", "joined": 12_000, "left": 18_000, "role": "acting_host", "terms": []}]));
        // lee's own log is still open (left 0): lee still waits
        let lee = log("lee@acme.test", "aaaaaaaaaaaaaaaa", NET_A, 15_000, 0, json!([]), json!([]));
        st.ext.insert("ownnet".into(), json!({"v": 1,
            "logs": {"old|b": older, "sam|a": sam, "lee|a": lee},
            "receipts": {
                "r1": {"receipt": {"by": {"principal": "kim@acme.test", "device": "bbbbbbbbbbbbbbbb"}, "net": NET_A, "seen": 19_500, "items": []}, "kept_at": 1},
                "r2": {"receipt": {"by": {"principal": "sam@acme.test", "device": "0b3f6e21a9c84d57"}, "net": NET_A, "seen": 19_800, "items": []}, "kept_at": 1},
                "r3": {"receipt": {"by": {"principal": "far@acme.test", "device": "cccccccccccccccc"}, "net": NET_B, "seen": 1_500, "items": []}, "kept_at": 1}},
            "items": {
                "h1": {"cid": "dm:5e0c", "from": {"principal": "dana@acme.test", "device": "7c1e5a90d2b44f3a"}, "d": "7c1e5a90d2b44f3a", "status": "held", "verdict": "collision", "collision": true, "received_at": 30_000, "done_at": 30_001},
                "h2": {"cid": "dm:5e0c", "from": {"principal": "dana@acme.test", "device": "7c1e5a90d2b44f3a"}, "d": "7c1e5a90d2b44f3a", "status": "committed", "verdict": "accepted", "collision": true, "received_at": 29_000, "done_at": 29_001},
                "h3": {"cid": "ch:ops", "from": {"principal": "sam@acme.test", "device": "0b3f6e21a9c84d57"}, "d": "0b3f6e21a9c84d57", "status": "held", "verdict": "signature", "collision": false, "received_at": 31_000, "done_at": 31_001},
                "h4": {"cid": format!("rec:{CALL}"), "from": {"principal": "sam@acme.test", "device": "0b3f6e21a9c84d57"}, "d": "0b3f6e21a9c84d57", "k": "log", "room": "s-9a41c07e33d2b815", "net": NET_A, "status": "committed", "verdict": "accepted", "collision": false, "received_at": 32_000, "done_at": 32_001},
                "h5": {"cid": format!("rec:{CALL}"), "from": {"principal": "dana@acme.test", "device": "7c1e5a90d2b44f3a"}, "d": "7c1e5a90d2b44f3a", "k": "caption", "net": NET_A, "status": "staged", "verdict": "", "collision": false, "received_at": 33_000}}}));
        st.ext.insert("ownnet_calls".into(), json!({"rooms": {}, "calls": {CALL: {"room": "ops", "host": "dana@acme.test", "roster": ["dana@acme.test"], "at": 1.0, "bridged": [],
            "side": {"s-9a41c07e33d2b815": {"room": "s-9a41c07e33d2b815", "site": "Tampa office", "anchor": {"principal": "sam@acme.test", "name": "Sam"}, "standby": null, "acting_host": "sam@acme.test", "bridge": null}},
            "pending": {"s-9a41c07e33d2b815": {"site": "Tampa office", "seq": 4}},
            "stages": [{"stage": "audio", "reason": "limit", "room": "s-9a41c07e33d2b815", "at": 13_000}],
            "grants": [{"grant": "dana@acme.test", "by": "sam@acme.test", "room": "s-9a41c07e33d2b815", "at": 14_000}]}}}));
    }

    fn hub() -> Hub {
        Hub::new(None, &["ops@acme.test".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    #[test]
    fn the_last_outage_lists_who_was_seen_who_waits_and_its_calls() {
        let h = hub();
        h.ownnet_console_seed();
        let v = Value::Object(h.ownnet_console(40_000));
        // the newest run of overlapping logs: sam's and lee's (lee's still open), not the older outage
        assert_eq!(v["outage"], json!({"from": 10_000, "to": 0, "open": true}));
        let seen: Vec<(&str, &str, i64)> = v["seen"].as_array().unwrap().iter().map(|s| (s["principal"].as_str().unwrap(), s["label"].as_str().unwrap(), s["left"].as_i64().unwrap())).collect();
        assert_eq!(seen, vec![("sam@acme.test", "Sam's laptop", 20_000), ("lee@acme.test", "", 0)]);
        assert_eq!(v["seen"][0]["site"], "Tampa office");
        // dana (a peer) and kim (a receipt on the outage's net) wait; lee's log is open, so lee waits too; sam closed
        // his log; far's receipt is from another outage's network
        let waiting: Vec<(&str, i64)> = v["waiting"]["devices"].as_array().unwrap().iter().map(|d| (d["principal"].as_str().unwrap(), d["last_seen"].as_i64().unwrap())).collect();
        assert_eq!(waiting, vec![("kim@acme.test", 19_500), ("dana@acme.test", 19_000), ("lee@acme.test", 12_000)]);
        assert_eq!((v["waiting"]["count"].as_u64(), v["waiting"]["last_seen"].as_i64()), (Some(3), Some(19_500)));
        assert_eq!(v["waiting"]["devices"][1]["label"], "Pixel 8");
        // held items by verdict, newest first; the collision names the sender device once with both items
        assert_eq!(v["held"]["byVerdict"], json!({"collision": 1, "signature": 1}));
        assert_eq!(v["held"]["items"][0]["verdict"], "signature");
        assert_eq!(v["collisions"], json!([{"principal": "dana@acme.test", "name": "Dana", "device": "7c1e5a90d2b44f3a", "label": "Pixel 8", "items": 2, "at": 30_000}]));
        // the call: roles from the logs, the side room, the stage reached, the host's decisions, the records
        let call = &v["calls"][0];
        assert_eq!((call["call"].as_str(), call["host"].as_str(), call["hostName"].as_str()), (Some(CALL), Some("dana@acme.test"), Some("Dana")));
        assert_eq!(call["rooms"][0]["logs"], 1);
        assert_eq!(call["rooms"][0]["anchor"]["principal"], "sam@acme.test");
        assert_eq!(call["stages"][0]["stage"], "audio");
        let kinds: Vec<&str> = call["decisions"].as_array().unwrap().iter().map(|d| d["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, vec!["acting_host", "floor"]);
        assert_eq!(call["records"], json!({"status": {"committed": 1, "staged": 1}, "kinds": {"caption": 1, "log": 1}}));
        assert_eq!(call["pending"], json!([{"room": "s-9a41c07e33d2b815", "site": "Tampa office"}]));
    }

    #[test]
    fn an_empty_relay_has_no_outage() {
        let v = Value::Object(hub().ownnet_console(1));
        assert_eq!(v["outage"], Value::Null);
        assert_eq!(v["waiting"], json!({"count": 0, "last_seen": 0, "devices": []}));
        assert_eq!(v["calls"], json!([]));
    }

    #[test]
    fn a_bridged_stage_and_floor_grant_are_kept_for_the_page() {
        let ev = |kind: &str, body: Value| json!({"type": "bridged", "kind": kind, "origin": {"room": "s-9a41c07e33d2b815"}, "body": body});
        let (list, fact) = super::super::ownnet_calls::kept_fact(&ev("stage", json!({"stage": "text", "reason": "limit"})), 5).unwrap();
        assert_eq!((list, Value::Object(fact)), ("stages", json!({"stage": "text", "reason": "limit", "room": "s-9a41c07e33d2b815", "at": 5})));
        let (list, fact) = super::super::ownnet_calls::kept_fact(&ev("floor", json!({"grant": "dana@acme.test", "by": "sam@acme.test"})), 6).unwrap();
        assert_eq!((list, fact["by"].as_str()), ("grants", Some("sam@acme.test")));
        assert!(super::super::ownnet_calls::kept_fact(&ev("floor", json!({"holder": null, "queue": []})), 7).is_none());
        assert!(super::super::ownnet_calls::kept_fact(&ev("caption", json!({"t": "hi"})), 8).is_none());
    }
}
