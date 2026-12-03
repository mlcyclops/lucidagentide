// SC-1c wire contract section 10 (docs/capacity/contract-sc1c-wire.md), the relay side of own-network calls:
// - 9.1: every stay gets a call id (32 hex) when the call first opens; a join's `call_id` is adopted by a room without a
//   stay. Per call the relay keeps its room, its host principal, the stay roster (every admitted joiner), the bridged
//   ids seen, the newest `rooms` body per side room and the merges whose records are not complete yet, for
//   the `call` retention of its roster's orgs after the call's last activity (ext["ownnet_calls"]).
// - 10.2: the join answer's `call {id, owner, fallback, lease_until, sfu}`; a large-call join while the media server is
//   down answers 503 `sfu_down`, and members of its large calls hear `call_move`.
// - 10.2, 10.9: a host whose connection drops without `leave` is kept by principal and an acting host stands in
//   (first present co-host in `cohosts` order, else the longest present, ties by principal bytes); the room hears `cut`
//   for every member that drops without `leave`, and `notice` N_HOST_CUT when it is the host.
// - 10.8: a join's `merge` applies rules 1 to 4 through meet_ownnet::merge_into and rule 5 (`rooms`, N_MERGED,
//   N_MERGED_PENDING, later N_RECORD_COMPLETE).
// - 10.10: `POST /v1/ownnet/bridge`; 10.11: the link report's own-network fields; 10.13: the own-network stage
//   actions are refused on the relay.
// A child module of meet_hub: it shares the one lock.

use super::*;
use crate::meet_ownnet::{self as on, BridgeFilter};
use serde_json::json;

/// 10.11: the link report fields the route copies from the body into `data` (validated by `link_fields`).
pub const LINK_FIELDS: [&str; 8] = ["up_kbps", "cpu_pct", "kind", "wired", "video_peers_max", "site", "relay", "bridge_ok"];
/// 10.13: `/v1/stage` actions only own-network servers carry out.
pub(super) const OWN_ACTIONS: [&str; 6] = ["floor_done", "floor_pass", "floor_take", "floor_auto", "typed", "admit"];
pub(super) const OWN_ONLY: &str = "only in a call on your own network";
const SFU_DOWN: &str = "This relay's media server is not answering.";
const NOT_PARTICIPANT: &str = "only a participant of this call can bridge events to it";
const EXT: &str = "ownnet_calls";
const BRIDGE_MAX: usize = 50;
const BRIDGE_KINDS: [&str; 6] = ["caption", "chat", "hand", "floor", "rooms", "stage"];
const SITE_MAX: usize = 40;
/// 8.10: bridged stages and floor grants kept per call (the oldest go first).
const FACTS_MAX: usize = 64;
/// Section 14 item 23: the cuts of one site that make N_SITE_CUT fall within this window.
const SITE_CUT_MS: i64 = 15_000;

/// In memory: kept hosts, the calls' bridge filters (rebuilt from the persisted ids) and the last link fields.
#[derive(Default)]
pub struct Onc {
    /// room -> the principal of its host, cut off the relay and kept (10.2).
    pub(super) kept: HashMap<String, String>,
    /// call -> (the host principal the filter judges grants by, the filter).
    filters: HashMap<String, (String, BridgeFilter)>,
    /// room -> principal -> the own-network fields of its last link report.
    links: HashMap<String, HashMap<String, Obj>>,
    /// (room, site) -> the people of that site cut in the last 15 s (principal, name, ms), for N_SITE_CUT.
    cuts: HashMap<(String, String), Vec<(String, String, i64)>>,
}

/// 10.2: a drop without `leave`: the connection was lost (the reaper's timeout).
pub(super) fn cut_why(why: &str) -> bool {
    why == "timeout"
}

fn hex_of(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// 10.1: a side room id, `s-<16 hex>`.
fn side_room(s: &str) -> bool {
    s.strip_prefix("s-").is_some_and(|h| hex_of(h, 16))
}

/// 10.11: the own-network fields of a link report; absent or null is fine, anything else is 400 naming the field.
pub(super) fn link_fields(data: &Obj) -> R<()> {
    let int = |k: &str, hi: i64| -> R<()> {
        match data.get(k) {
            None | Some(Value::Null) => Ok(()),
            Some(Value::Number(_)) if pj::as_int(data.get(k)).is_some_and(|n| (0..=hi).contains(&n)) => Ok(()),
            _ => bad(format!("{k} must be a whole number from 0 to {hi}")),
        }
    };
    int("up_kbps", 1_000_000)?;
    int("cpu_pct", 100)?;
    int("video_peers_max", 16)?;
    for k in ["wired", "relay", "bridge_ok"] {
        if !matches!(data.get(k), None | Some(Value::Null) | Some(Value::Bool(_))) {
            return bad(format!("{k} must be true or false"));
        }
    }
    if !matches!(data.get("kind"), None | Some(Value::Null)) && !matches!(data.get("kind").and_then(Value::as_str), Some("hub" | "phone")) {
        return bad("kind must be hub or phone");
    }
    match data.get("site") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if pj::char_len(s) <= SITE_MAX => Ok(()),
        _ => bad(format!("site must be a text of at most {SITE_MAX} characters")),
    }
}

/// 10.8: a join's `merge` object, checked.
fn merge_shape(v: &Value) -> R<Obj> {
    const WORDS: &str = "merge must be {room, term, hand, floor, acting_host, log_seq}";
    let Some(o) = v.as_object() else { return bad(WORDS) };
    let whole = |k: &str| matches!(o.get(k), Some(Value::Number(_))) && pj::as_int(o.get(k)).is_some_and(|n| n >= 0);
    let ok = o.get("room").and_then(Value::as_str).is_some_and(side_room)
        && whole("term")
        && whole("hand")
        && whole("log_seq")
        && matches!(o.get("floor"), Some(Value::Bool(_)))
        && matches!(o.get("acting_host"), Some(Value::Bool(_)));
    if ok { Ok(o.clone()) } else { bad(WORDS) }
}

/// 10.10: one bridged event's shape for the call `call`.
fn bridged_shape(ev: &Value, call: &str) -> Result<(), &'static str> {
    let o = ev.as_object().ok_or("each event must be an object")?;
    if o.get("type").and_then(Value::as_str) != Some("bridged") {
        return Err("type must be bridged");
    }
    if o.get("call").and_then(Value::as_str) != Some(call) {
        return Err("call must be this room's call");
    }
    let origin = o.get("origin").and_then(|x| x.get("room")).and_then(Value::as_str).ok_or("origin.room must be main or a side room")?;
    if origin != "main" && !side_room(origin) {
        return Err("origin.room must be main or a side room");
    }
    if !o.get("id").and_then(Value::as_str).is_some_and(|i| hex_of(i, 32)) {
        return Err("id must be 32 hex");
    }
    if pj::as_int(o.get("hop")).is_none() {
        return Err("hop must be a whole number");
    }
    let by = o.get("by").and_then(Value::as_object).ok_or("by must be {principal, device}")?;
    if !(by.get("principal").is_some_and(Value::is_string) && by.get("device").is_some_and(Value::is_string)) {
        return Err("by must be {principal, device}");
    }
    if !o.get("kind").and_then(Value::as_str).is_some_and(|k| BRIDGE_KINDS.contains(&k)) {
        return Err("kind must be caption, chat, hand, floor, rooms or stage");
    }
    let body = o.get("body").and_then(Value::as_object).ok_or("body must be an object")?;
    if o.get("kind").and_then(Value::as_str) == Some("rooms") && !body.get("room").and_then(Value::as_str).is_some_and(side_room) {
        return Err("a rooms body must name its side room");
    }
    Ok(())
}

/// 8.10, section 14 amendment 3: what the relay can read of a call held on the own network, from bridged events it
/// accepted: a `stage` body (`stages`: `{stage, reason, room, at}`) and a floor grant (`grants`: `{grant, by, room,
/// at}`, the host's decision). The relay cannot read the anchor's `log` records, so these are its only plaintext.
pub(super) fn kept_fact(ev: &Value, at: i64) -> Option<(&'static str, Obj)> {
    let body = ev.get("body")?.as_object()?;
    let origin = ev.get("origin").and_then(|o| o.get("room")).cloned().unwrap_or(Value::Null);
    let text = |k: &str| Value::from(body.get(k).and_then(Value::as_str).unwrap_or(""));
    match ev.get("kind").and_then(Value::as_str)? {
        "stage" if body.get("stage").is_some_and(Value::is_string) => Some(("stages", obj([("stage", text("stage")), ("reason", text("reason")), ("room", origin.clone()), ("at", Value::from(at))]))),
        "floor" if body.get("grant").is_some_and(Value::is_string) => Some(("grants", obj([("grant", text("grant")), ("by", text("by")), ("room", origin.clone()), ("at", Value::from(at))]))),
        _ => None,
    }
}

fn notice(call: &str, code: &str, for_: &str, args: Obj) -> Obj {
    obj([
        ("type", Value::from("notice")),
        ("call", Value::from(call)),
        ("code", Value::from(code)),
        ("class", Value::from("here")),
        ("at", Value::from(wall_ms())),
        ("for", Value::from(for_)),
        ("args", Value::Object(args)),
    ])
}

impl State {
    // ── the persisted calls ──

    fn onc_store(&mut self) -> &mut Obj {
        if !matches!(self.ext.get(EXT), Some(Value::Object(_))) {
            self.ext.insert(EXT.into(), json!({"rooms": {}, "calls": {}}));
        }
        self.ext.get_mut(EXT).and_then(Value::as_object_mut).expect("the ownnet_calls store")
    }

    fn onc_part(&self, key: &str) -> Option<&Obj> {
        self.ext.get(EXT).and_then(|s| s.get(key)).and_then(Value::as_object)
    }

    fn onc_part_mut(&mut self, key: &str) -> &mut Obj {
        let store = self.onc_store();
        let slot = store.entry(key.to_string()).or_insert_with(|| Value::Object(Obj::new()));
        if !slot.is_object() {
            *slot = Value::Object(Obj::new());
        }
        slot.as_object_mut().expect("an object")
    }

    fn onc_call(&self, call: &str) -> Option<&Obj> {
        self.onc_part("calls").and_then(|c| c.get(call)).and_then(Value::as_object)
    }

    fn onc_call_mut(&mut self, call: &str) -> Option<&mut Obj> {
        self.onc_part_mut("calls").get_mut(call).and_then(Value::as_object_mut)
    }

    /// The call id of the room's stay, None without one.
    pub(super) fn onc_call_of(&self, room: &str) -> Option<String> {
        self.onc_part("rooms").and_then(|r| r.get(room)).and_then(Value::as_str).map(str::to_string)
    }

    /// 9.1: the stay starting now gets its call id (the join's `call_id`, checked in `onc_may_join`, else a new one).
    pub(super) fn onc_stay_created(&mut self, room: &str, ext: &Obj) {
        let id = ext.get("call_id").and_then(Value::as_str).filter(|c| hex_of(c, 32)).map(str::to_string).unwrap_or_else(|| pj::token_hex(16));
        let now = pj::now();
        self.onc_part_mut("rooms").insert(room.to_string(), Value::from(id.clone()));
        let calls = self.onc_part_mut("calls");
        let rec = calls.entry(id.clone()).or_insert_with(|| json!({"room": room, "host": "", "roster": [], "at": now, "bridged": [], "side": {}, "pending": {}}));
        if let Some(r) = rec.as_object_mut() {
            r.insert("room".into(), Value::from(room));
            r.insert("at".into(), f(now));
        }
        self.dirty = true;
        self.info(format!("call room={room} call={id} adopted={}", ext.get("call_id").is_some()));
    }

    /// 9.5: an admitted joiner is on the call's stay roster.
    pub(super) fn onc_admitted(&mut self, peer_id: &str) {
        let Some(p) = self.peers.get(peer_id) else { return };
        let (room, principal) = (p.room.clone(), p.who.principal.clone());
        let Some(call) = self.onc_call_of(&room) else { return };
        let now = pj::now();
        let Some(rec) = self.onc_call_mut(&call) else { return };
        rec.insert("at".into(), f(now));
        let roster = list_mut(rec, "roster");
        let p = Value::from(principal);
        if !roster.contains(&p) {
            roster.push(p);
        }
        self.dirty = true;
    }

    /// 9.5: the principals the relay saw in the call (its stay rosters).
    pub(super) fn onc_roster(&self, call: &str) -> Vec<String> {
        self.onc_call(call).and_then(|c| c.get("roster")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    }

    /// 10.6 rule 2: the relay knows this call id.
    pub(super) fn onc_seen_call(&self, call: &str) -> bool {
        self.onc_call(call).is_some()
    }

    /// 10.9: the call's host principal ("" when unknown): live while its room has a stay, else as last kept.
    pub(super) fn onc_host(&self, call: &str) -> String {
        let Some(rec) = self.onc_call(call) else { return String::new() };
        let room = pj::s(rec, "room");
        if self.onc_call_of(&room).as_deref() == Some(call) {
            if let Some(stage) = self.stages.get(&room) {
                let live = self.onc_host_principal(&room, stage);
                if !live.is_empty() {
                    return live;
                }
            }
        }
        pj::s(rec, "host")
    }

    /// 8.9: the relay carried an invitation to this call for `principal` (an invitation or ring to its room, or the
    /// scheduled meeting in that room names them).
    pub(super) fn onc_invited(&self, call: &str, principal: &str) -> bool {
        let Some(room) = self.onc_call(call).map(|c| pj::s(c, "room")) else { return false };
        if self.invites.get(principal).into_iter().flatten().any(|inv| pj::text_of(inv, "room") == room) {
            return true;
        }
        let Some(meeting) = as_obj(self.meetings.get(&room)) else { return false };
        as_obj(meeting.get("organizer")).is_some_and(|o| pj::text_of(o, "principal") == principal)
            || meeting.get("attendees").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).any(|a| pj::text_of(a, "principal") == principal)
    }

    // ── host and acting host ──

    /// The host's principal for the stage view: the host seat's, else the kept one, else "".
    pub(super) fn onc_host_principal(&self, room: &str, stage: &Obj) -> String {
        match stage.get("host").and_then(Value::as_str).and_then(|h| self.peers.get(h)) {
            Some(p) => p.who.principal.clone(),
            None => self.onc.kept.get(room).cloned().unwrap_or_default(),
        }
    }

    /// 10.9: who acts for a missing host: the first present co-host in `cohosts` order, else the member present
    /// longest (earliest joined, ties by principal bytes); null when nobody is present.
    pub(super) fn onc_acting(&self, room: &str) -> Value {
        let present = || self.peers.values().filter(|p| p.room == room && !p.admission_pending);
        let earliest = |a: &&Peer, b: &&Peer| a.joined.partial_cmp(&b.joined).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.who.principal.as_bytes().cmp(b.who.principal.as_bytes()));
        let cohosts = self.stages.get(room).and_then(|s| s.get("cohosts")).and_then(Value::as_array);
        for c in cohosts.into_iter().flatten().filter_map(Value::as_str) {
            if let Some(p) = present().filter(|p| p.who.principal == c).min_by(earliest) {
                return Value::from(p.peer_id.clone());
            }
        }
        present().min_by(earliest).map(|p| Value::from(p.peer_id.clone())).unwrap_or(Value::Null)
    }

    /// 10.2: a seat joined (or was admitted) while the room's host is kept: the host principal gets `host` back and the
    /// acting host clears; anyone else may change who acts. True when the stage changed.
    pub(super) fn onc_rejoined(&mut self, room: &str, peer_id: &str) -> bool {
        let Some(kept) = self.onc.kept.get(room).cloned() else { return false };
        let principal = self.peers.get(peer_id).map(|p| p.who.principal.clone()).unwrap_or_default();
        if principal == kept {
            self.onc.kept.remove(room);
            let s = self.stage_mut(room);
            s.insert("host".into(), Value::from(peer_id));
            s.insert("acting_host".into(), Value::Null);
            return true;
        }
        let acting = self.onc_acting(room);
        let s = self.stage_mut(room);
        if s.get("acting_host") == Some(&acting) {
            return false;
        }
        s.insert("acting_host".into(), acting);
        self.onc_host_cut(room);
        true
    }

    /// Before every stage event: a present host ends any kept host and acting host; the call keeps its host principal.
    pub(super) fn onc_note_host(&mut self, room: &str) {
        let Some(stage) = self.stages.get(room) else { return };
        let here = stage.get("host").and_then(Value::as_str).and_then(|h| self.peers.get(h)).map(|p| p.who.principal.clone());
        let principal = match here {
            Some(p) => {
                self.onc.kept.remove(room);
                if let Some(s) = self.stages.get_mut(room) {
                    if !s.get("acting_host").is_none_or(Value::is_null) {
                        s.insert("acting_host".into(), Value::Null);
                    }
                }
                p
            }
            None => match self.onc.kept.get(room) {
                Some(k) => k.clone(),
                None => return,
            },
        };
        let Some(call) = self.onc_call_of(room) else { return };
        if let Some(rec) = self.onc_call_mut(&call) {
            if pj::s(rec, "host") != principal {
                rec.insert("host".into(), Value::from(principal));
                self.dirty = true;
            }
        }
    }

    /// 10.2, 10.11: a member dropped without `leave`: the room hears `cut`; a host cut off also brings N_HOST_CUT
    /// (`onc_host_cut`); a site losing everyone it had in the room brings N_SITE_CUT (`onc_site_cut`).
    pub(super) fn onc_left(&mut self, peer: &Peer, why: &str) {
        if !cut_why(why) {
            return;
        }
        let Some(call) = self.onc_call_of(&peer.room) else { return };
        let now = wall_ms();
        let who = obj([("principal", Value::from(peer.who.principal.clone())), ("name", Value::from(peer.who.name.clone()))]);
        let cut = obj([("type", Value::from("cut")), ("call", Value::from(call.clone())), ("who", Value::Object(who)), ("path", Value::from("none")), ("at", Value::from(now)), ("class", Value::from("here"))]);
        self.broadcast(&peer.room, &cut, None);
        if self.onc.kept.get(&peer.room) == Some(&peer.who.principal) {
            self.onc_host_cut(&peer.room);
        }
        self.onc_site_cut(&peer.room, &call, peer, now);
    }

    /// 10.9, 10.14: N_HOST_CUT while the room's host is kept, sent when the host is cut and again on each acting-host
    /// change: the cut host (`affected`, through its presence sessions), the acting host (`host`) and everyone else in
    /// the room (`others`), each naming who acts. Nothing while nobody is present to act.
    pub(super) fn onc_host_cut(&mut self, room: &str) {
        let Some(kept) = self.onc.kept.get(room).cloned() else { return };
        let Some(call) = self.onc_call_of(room) else { return };
        let Some(acting) = self.stages.get(room).and_then(|s| s.get("acting_host")).and_then(Value::as_str).map(str::to_string) else { return };
        let name = self.peers.get(&acting).map(|p| p.who.name.clone()).unwrap_or_default();
        let args = obj([("acting", Value::from(name))]);
        self.tell(std::slice::from_ref(&kept), &notice(&call, "N_HOST_CUT", "affected", args.clone()), None);
        self.push_peer(&acting, notice(&call, "N_HOST_CUT", "host", args.clone()));
        self.broadcast(room, &notice(&call, "N_HOST_CUT", "others", args), Some(&acting));
    }

    /// 10.14, section 14 item 23: N_SITE_CUT once two or more people of one site (their link report's `site`) are cut
    /// within 15 s, nobody of that site is left in the room and no bridge carries that site (a side room of the call
    /// with that site and a bridge): the host or acting host hears `{names, time, site}`, everyone else `{n, site}`.
    /// The cuts it named are then forgotten.
    pub(super) fn onc_site_cut(&mut self, room: &str, call: &str, peer: &Peer, now: i64) {
        let links = self.onc.links.get(room);
        let site_of = |principal: &str| links.and_then(|l| l.get(principal)).map(|f| pj::s(f, "site")).unwrap_or_default();
        let site = site_of(&peer.who.principal);
        if site.is_empty() {
            return;
        }
        let left = self.peers.values().any(|p| p.room == room && p.peer_id != peer.peer_id && !p.admission_pending && site_of(&p.who.principal) == site);
        let key = (room.to_string(), site.clone());
        let cuts = self.onc.cuts.entry(key.clone()).or_default();
        cuts.retain(|(p, _, at)| now - at <= SITE_CUT_MS && *p != peer.who.principal);
        cuts.push((peer.who.principal.clone(), peer.who.name.clone(), now));
        if cuts.len() < 2 || left {
            return;
        }
        let bridged = self.onc_call(call).and_then(|c| c.get("side")).and_then(Value::as_object).is_some_and(|s| {
            s.values().any(|e| e.get("site").and_then(Value::as_str) == Some(site.as_str()) && e.get("bridge").is_some_and(|b| !b.is_null()))
        });
        if bridged {
            return;
        }
        let cuts = self.onc.cuts.remove(&key).unwrap_or_default();
        let time = cuts.iter().map(|c| c.2).min().unwrap_or(now);
        let names: Vec<Value> = cuts.iter().map(|c| Value::from(c.1.clone())).collect();
        let stage = self.stages.get(room);
        let host = stage.and_then(|s| s.get("host")).and_then(Value::as_str).filter(|h| self.peers.contains_key(*h)).or_else(|| stage.and_then(|s| s.get("acting_host")).and_then(Value::as_str)).map(str::to_string);
        if let Some(h) = &host {
            self.push_peer(h, notice(call, "N_SITE_CUT", "host", obj([("names", Value::Array(names)), ("time", Value::from(time)), ("site", Value::from(site.clone()))])));
        }
        self.broadcast(room, &notice(call, "N_SITE_CUT", "others", obj([("n", Value::from(cuts.len())), ("site", Value::from(site))])), host.as_deref());
        self.info(format!("site_cut call={call} room={room} n={}", cuts.len()));
    }

    pub(super) fn onc_room_empty(&mut self, room: &str) {
        self.onc.kept.remove(room);
        self.onc.links.remove(room);
        self.onc.cuts.retain(|(r, _), _| r != room);
        if let Some(call) = self.onc_call_of(room) {
            self.onc.filters.remove(&call);
            self.onc_part_mut("rooms").remove(room);
            let now = pj::now();
            if let Some(rec) = self.onc_call_mut(&call) {
                rec.insert("at".into(), f(now));
            }
            self.dirty = true;
        }
    }

    /// A call's kept facts (9.5: kept with the call for the `call` retention of its roster's orgs) go that long after
    /// its last activity, unless the room is live or a merge still waits for its records.
    pub(super) fn onc_prune(&mut self, now: f64) {
        let Some(calls) = self.onc_part("calls") else { return };
        let live: HashSet<String> = self.onc_part("rooms").map(|r| r.values().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        let candidates: Vec<(String, f64, Vec<String>)> = calls
            .iter()
            .filter(|(id, c)| !live.contains(*id) && !c.get("pending").and_then(Value::as_object).is_some_and(|p| !p.is_empty()))
            .map(|(id, c)| {
                let roster = c.get("roster").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                (id.clone(), pj::as_num(c.get("at")).unwrap_or(0.0), roster)
            })
            .collect();
        let cap = self.channel_s;
        let gone: Vec<String> = candidates.into_iter().filter(|(_, at, roster)| *at <= now - self.pc_retention_s("call", roster, cap)).map(|(id, _, _)| id).collect();
        if gone.is_empty() {
            return;
        }
        let calls = self.onc_part_mut("calls");
        for id in gone {
            calls.remove(&id);
        }
        self.dirty = true;
    }

    /// 10.11: the own-network fields of a link report, kept as the call's link state.
    pub(super) fn onc_link(&mut self, room: &str, principal: &str, data: &Obj) {
        let fields: Obj = LINK_FIELDS.iter().filter_map(|k| data.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect();
        if !fields.is_empty() {
            self.onc.links.entry(room.to_string()).or_default().insert(principal.to_string(), fields);
        }
    }

    // ── merge and rooms ──

    /// 10.11: `rooms` to the room: the main room as the relay sees it and every side room a bridge reported.
    fn onc_rooms_event(&mut self, room: &str, call: &str) {
        let stage = self.stages.get(room).cloned().unwrap_or_else(empty_stage);
        let acting = stage.get("acting_host").and_then(Value::as_str).and_then(|a| self.peers.get(a)).map(|p| p.who.principal.clone()).unwrap_or_default();
        let members: Vec<Value> = self.peers.values().filter(|p| p.room == room && !p.admission_pending).map(|p| json!({"principal": p.who.principal, "name": p.who.name})).collect();
        let main = json!({"reach": "here", "at": wall_ms(), "members": members, "host": self.onc_host_principal(room, &stage), "acting_host": acting});
        let side: Vec<Value> = self.onc_call(call).and_then(|c| c.get("side")).and_then(Value::as_object).map(|s| s.values().cloned().collect()).unwrap_or_default();
        let event = obj([("type", Value::from("rooms")), ("call", Value::from(call)), ("main", main), ("side", Value::Array(side))]);
        self.broadcast(room, &event, None);
    }

    /// 10.8: a seat joined with `merge`: rules 1 to 4 on the main room's stage, then rule 5.
    fn onc_merge(&mut self, room: &str, peer_id: &str, merge: &Obj, call: &str) {
        let principal = self.peers[peer_id].who.principal.clone();
        let Value::Object(stage) = self.stage_view(room) else { return };
        let old: Vec<Value> = stage.get("hands").and_then(Value::as_array).cloned().unwrap_or_default();
        let hands: Vec<Value> = old.iter().map(|h| json!({"principal": h.get("principal").cloned().unwrap_or(Value::from("")), "ts": (pj::as_num(h.get("ts")).unwrap_or(0.0) * 1000.0) as i64})).collect();
        let text = |k: &str| stage.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let main = json!({"stage": "", "hands": hands, "host": text("host"), "acting_host": text("acting_host"), "host_principal": text("host_principal")});
        let merged = on::merge_into(&main, &[json!({"principal": principal, "peer": peer_id, "merge": merge})]);
        let now = pj::now();
        let mut next: Vec<Value> = Vec::new();
        for h in merged.get("hands").and_then(Value::as_array).into_iter().flatten() {
            let p = h.get("principal").and_then(Value::as_str).unwrap_or("");
            if let Some(e) = old.iter().find(|e| e.get("principal").and_then(Value::as_str) == Some(p)) {
                next.push(e.clone());
            } else if p == principal {
                let ts = pj::as_int(h.get("ts")).unwrap_or(0);
                next.push(self.stage_entry(peer_id, "ts", if ts > 0 { ts as f64 / 1000.0 } else { now }));
            }
        }
        let host_back = merged.get("host").and_then(Value::as_str) == Some(peer_id) && stage.get("host").and_then(Value::as_str) != Some(peer_id);
        let changed = next != old || host_back;
        let s = self.stage_mut(room);
        s.insert("hands".into(), Value::Array(next));
        if host_back {
            s.insert("host".into(), Value::from(peer_id));
            s.insert("acting_host".into(), Value::Null);
            self.onc.kept.remove(room);
        }
        if changed {
            self.stage_event(room, "merge", &principal, None);
        }
        // rule 5: the side room without them, and who hears what
        let side = pj::s(merge, "room");
        let seq = pj::as_int(merge.get("log_seq")).unwrap_or(0);
        let mut site = String::new();
        if let Some(entry) = self.onc_call_mut(call).and_then(|c| c.get_mut("side")).and_then(Value::as_object_mut).and_then(|s| s.get_mut(&side)).and_then(Value::as_object_mut) {
            site = pj::s(entry, "site");
            if let Some(Value::Array(members)) = entry.get_mut("members") {
                members.retain(|m| m.get("principal").and_then(Value::as_str) != Some(principal.as_str()));
            }
            self.dirty = true;
        }
        self.onc_rooms_event(room, call);
        let args = obj([("site", Value::from(site.clone()))]);
        self.push_peer(peer_id, notice(call, "N_MERGED", "affected", args.clone()));
        let stage = self.stages.get(room);
        let host = stage.and_then(|s| s.get("host")).and_then(Value::as_str).filter(|h| self.peers.contains_key(*h)).or_else(|| stage.and_then(|s| s.get("acting_host")).and_then(Value::as_str)).map(str::to_string);
        let done = self.onr_side_done(call, &side, seq);
        if let Some(h) = host.as_deref().filter(|h| *h != peer_id) {
            self.push_peer(h, notice(call, if done { "N_MERGED" } else { "N_MERGED_PENDING" }, "host", args.clone()));
        }
        let others: Vec<String> = self.peers.values().filter(|p| p.room == room && p.peer_id != peer_id && Some(p.peer_id.as_str()) != host.as_deref() && !p.admission_pending).map(|p| p.peer_id.clone()).collect();
        let shared = Arc::new(notice(call, "N_MERGED", "others", args));
        for id in others {
            self.push_peer(&id, Arc::clone(&shared));
        }
        if !done {
            if let Some(rec) = self.onc_call_mut(call) {
                let pending = rec.entry("pending").or_insert_with(|| Value::Object(Obj::new()));
                if let Some(p) = pending.as_object_mut() {
                    let had = p.get(&side).and_then(|e| pj::as_int(e.get("seq"))).unwrap_or(0);
                    p.insert(side, json!({"site": site, "seq": had.max(seq)}));
                }
                self.dirty = true;
            }
        }
        self.info(format!("merge call={call} room={room} principal={principal} done={done}"));
    }

    /// 10.8 rule 5: the call's records changed: every merge whose side room's known records are now committed or held
    /// brings N_RECORD_COMPLETE to the host's presence sessions (also after the call ended).
    pub(super) fn onc_records_changed(&mut self, call: &str) {
        let pending: Vec<(String, String, i64)> = self
            .onc_call(call)
            .and_then(|c| c.get("pending"))
            .and_then(Value::as_object)
            .map(|p| p.iter().map(|(side, e)| (side.clone(), e.get("site").and_then(Value::as_str).unwrap_or("").to_string(), pj::as_int(e.get("seq")).unwrap_or(0))).collect())
            .unwrap_or_default();
        let done: Vec<(String, String)> = pending.into_iter().filter(|(side, _, seq)| self.onr_side_done(call, side, *seq)).map(|(side, site, _)| (side, site)).collect();
        if done.is_empty() {
            return;
        }
        let host = self.onc_host(call);
        for (side, site) in done {
            if let Some(p) = self.onc_call_mut(call).and_then(|c| c.get_mut("pending")).and_then(Value::as_object_mut) {
                p.remove(&side);
            }
            if !host.is_empty() {
                self.tell(std::slice::from_ref(&host), &notice(call, "N_RECORD_COMPLETE", "host", obj([("site", Value::from(site))])), None);
            }
            self.info(format!("merge.complete call={call} room={side}"));
        }
        self.dirty = true;
    }
}

impl Hub {
    /// 10.2: (owner, fallback, lease_until) of this relay's calls: the cluster node's directory id, its fallback and the
    /// witness lease; ("", "", 0) without a cluster, and no owner without a held directory.
    fn onc_place(&self) -> (String, String, i64) {
        let Some(c) = self.cluster() else { return (String::new(), String::new(), 0) };
        let directory = self.state_dir.as_deref().and_then(crate::meet_relays::version).is_some();
        let owner = if directory { c.cfg.node.clone() } else { String::new() };
        (owner, c.fallback(), c.lease_until_ms())
    }

    /// Before a join changes anything: `call_id` (32 hex) and `merge` are checked, and a large-call join while the media
    /// server is down answers 503 `sfu_down`. The checked `merge`, if any.
    pub(super) fn onc_may_join(&self, st: &mut State, room: &str, ext: &Obj) -> R<Option<Obj>> {
        match ext.get("call_id") {
            None | Some(Value::Null) => {}
            Some(Value::String(c)) if hex_of(c, 32) => {}
            _ => return bad("call_id must be 32 hex"),
        }
        let merge = match ext.get("merge") {
            None | Some(Value::Null) => None,
            Some(v) => Some(merge_shape(v)?),
        };
        if st.sfu_health() == "down" && st.sfu_large_join(room, ext) {
            let (_, fallback, _) = self.onc_place();
            return Err(E::CodedInfo(503, "sfu_down", SFU_DOWN.into(), obj([("fallback", Value::from(fallback))])));
        }
        Ok(merge)
    }

    /// After the seat is in: the join answer's `call`, then a `merge` (10.8).
    pub(super) fn onc_joined(&self, st: &mut State, room: &str, peer_id: &str, merge: Option<&Obj>, out: &mut Obj) {
        let call = st.onc_call_of(room).unwrap_or_default();
        let (owner, fallback, lease_until) = self.onc_place();
        out.insert("call".into(), json!({"id": call, "owner": owner, "fallback": fallback, "lease_until": lease_until, "sfu": st.sfu_health()}));
        if let Some(m) = merge {
            if !call.is_empty() && st.peers.get(peer_id).is_some_and(|p| !p.admission_pending) {
                st.onc_merge(room, peer_id, m, &call);
                // the answer shows the stage the merge made (rules 1 to 4)
                if out.get("stage").is_some_and(|s| !s.is_null()) {
                    out.insert("stage".into(), st.stage_view_ext(room));
                }
            }
        }
    }

    /// 10.2: the media server just went down: the members of its large calls move to the fallback.
    pub(super) fn onc_sfu_down(&self) {
        let (_, fallback, _) = self.onc_place();
        let mut st = self.st.lock();
        for room in st.sfu_large_rooms() {
            let Some(call) = st.onc_call_of(&room) else { continue };
            let event = obj([("type", Value::from("call_move")), ("call", Value::from(call)), ("to", Value::from(fallback.clone())), ("why", Value::from("sfu_down"))]);
            st.broadcast(&room, &event, None);
        }
        drop(st);
        self.wake();
    }

    /// `POST /v1/ownnet/bridge {peer, events}` (10.10): a call participant with a seat in the room hands over 1 to 50
    /// bridged events; each is shape-checked, filtered (hop, duplicate, not_host; the seen ids live as long as the
    /// call) and broadcast as it is. `rooms` bodies are kept per side room and announced. Answers `{ok, accepted,
    /// dropped: [{id, why}]}`.
    pub fn onc_bridge(&self, who: &Identity, body: &Obj) -> R<Obj> {
        let events = match body.get("events") {
            Some(Value::Array(a)) if (1..=BRIDGE_MAX).contains(&a.len()) => a,
            _ => return bad(format!("events must be a list of 1 to {BRIDGE_MAX} bridged events")),
        };
        let peer = pj::s(body, "peer");
        let mut guard = self.st.lock();
        let st = &mut *guard;
        st.owned(&peer, who)?;
        if st.peers[&peer].admission_pending {
            return forbidden(ADMISSION_FIRST);
        }
        let room = st.peers[&peer].room.clone();
        let Some(call) = st.onc_call_of(&room) else { return forbidden(NOT_PARTICIPANT) };
        if !st.onc_roster(&call).contains(&who.principal) {
            return forbidden(NOT_PARTICIPANT);
        }
        for (i, ev) in events.iter().enumerate() {
            bridged_shape(ev, &call).map_err(|e| E::Bad(format!("events[{i}]: {e}")))?;
        }
        let host = st.onc_host(&call);
        if st.onc.filters.get(&call).is_none_or(|(h, _)| *h != host) {
            let seen: HashSet<(String, String)> = st
                .onc_call(&call)
                .and_then(|c| c.get("bridged"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
                .collect();
            st.onc.filters.insert(call.clone(), (host.clone(), BridgeFilter::new(host, seen)));
        }
        let verdicts: Vec<&'static str> = {
            let filter = &mut st.onc.filters.get_mut(&call).expect("the call's filter").1;
            events.iter().map(|ev| filter.take(ev)).collect()
        };
        let (mut accepted, mut dropped, mut rooms_changed) = (Vec::new(), Vec::new(), false);
        for (ev, why) in events.iter().zip(verdicts) {
            let id = ev.get("id").cloned().unwrap_or(Value::Null);
            let origin = ev.get("origin").and_then(|o| o.get("room")).cloned().unwrap_or(Value::Null);
            if why.is_empty() || why == "not_host" {
                // the seen set as the filter keeps it, for the life of the call
                if let Some(rec) = st.onc_call_mut(&call) {
                    list_mut(rec, "bridged").push(Value::Array(vec![origin, id.clone()]));
                }
            }
            if !why.is_empty() {
                dropped.push(json!({"id": id, "why": why}));
                continue;
            }
            accepted.push(id);
            if let Some(event) = ev.as_object() {
                st.broadcast(&room, event, None);
            }
            // 8.10: the stages the call reached and the host's floor grants, for the Own network page
            if let Some(kept) = kept_fact(ev, wall_ms()) {
                if let Some(rec) = st.onc_call_mut(&call) {
                    let list = list_mut(rec, kept.0);
                    list.push(Value::Object(kept.1));
                    if list.len() > FACTS_MAX {
                        list.remove(0);
                    }
                }
            }
            if ev.get("kind").and_then(Value::as_str) == Some("rooms") {
                let mut entry = ev.get("body").and_then(Value::as_object).cloned().unwrap_or_default();
                entry.insert("reach".into(), Value::from("bridge"));
                let side = pj::s(&entry, "room");
                if let Some(rec) = st.onc_call_mut(&call) {
                    let sides = rec.entry("side").or_insert_with(|| Value::Object(Obj::new()));
                    if let Some(sides) = sides.as_object_mut() {
                        let entry = Value::Object(entry);
                        if sides.get(&side) != Some(&entry) {
                            sides.insert(side, entry);
                            rooms_changed = true;
                        }
                    }
                }
            }
        }
        if let Some(rec) = st.onc_call_mut(&call) {
            rec.insert("at".into(), f(pj::now()));
        }
        st.dirty = true;
        if rooms_changed {
            st.onc_rooms_event(&room, &call);
        }
        let (n_ok, n_drop) = (accepted.len(), dropped.len());
        drop(guard);
        self.wake();
        log_info(&format!("bridge call={call} principal={} accepted={n_ok} dropped={n_drop}", who.principal));
        Ok(obj([("ok", Value::Bool(true)), ("accepted", Value::Array(accepted)), ("dropped", Value::Array(dropped))]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL: &str = "5f0c2a9e8b7d4c1fa3e6b2d9c4f1a807";
    const SIDE: &str = "s-9a41c07e33d2b815";

    fn who(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), ..Default::default() }
    }

    fn hub() -> Hub {
        Hub::new(None, &["ann@x".to_string()], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    fn join(h: &Hub, room: &str, w: &Identity, body: Value) -> Obj {
        h.join(room, w, "", false, body.as_object()).unwrap()
    }

    fn peer_of(o: &Obj) -> String {
        pj::s(o, "peer")
    }

    fn status<T>(r: R<T>) -> String {
        match r {
            Err(E::Bad(m)) => format!("400 {m}"),
            Err(E::Forbidden(m)) => format!("403 {m}"),
            Err(E::CodedInfo(s, c, _, info)) => format!("{s} {c} {}", pj::s(&info, "fallback")),
            Err(e) => format!("other {}", e.message()),
            Ok(_) => "ok".into(),
        }
    }

    /// The events queued for a seat, of one type.
    fn heard(h: &Hub, peer: &str, kind: &str) -> Vec<Obj> {
        let st = h.st.lock();
        st.peers[peer].events.iter().filter(|q| pj::s(&q.event, "type") == kind).map(|q| Obj::clone(&q.event)).collect()
    }

    fn stage(h: &Hub, room: &str) -> Obj {
        h.st.lock().stage_view(room).as_object().cloned().unwrap()
    }

    #[test]
    fn the_call_id_is_minted_kept_and_adopted() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = join(&h, "r1", &ann, json!({}));
        let id = a["call"]["id"].as_str().unwrap().to_string();
        assert!(hex_of(&id, 32));
        // a rejoin into the running stay keeps it
        let again = join(&h, "r1", &ann, json!({"call_id": CALL}));
        assert_eq!(again["call"]["id"], json!(id));
        h.leave(&peer_of(&again), &ann).unwrap();
        // a room without a stay adopts the rejoining client's call id
        let moved = join(&h, "r1", &ann, json!({"call_id": CALL}));
        assert_eq!(moved["call"]["id"], json!(CALL));
        assert_eq!(h.st.lock().onc_roster(CALL), vec!["ann@x".to_string()]);
        assert!(h.st.lock().onc_seen_call(&id));
        assert_eq!(status(h.join("r2", &ann, "", false, json!({"call_id": "XYZ"}).as_object())), "400 call_id must be 32 hex");
    }

    #[test]
    fn the_join_answer_names_the_call() {
        let h = hub();
        let a = join(&h, "r1", &who("ann@x", "aaaaaaaaaaaaaaaa"), json!({}));
        let call = a["call"].as_object().unwrap();
        let mut keys: Vec<&str> = call.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["fallback", "id", "lease_until", "owner", "sfu"]);
        assert_eq!((call["owner"].clone(), call["fallback"].clone(), call["lease_until"].clone(), call["sfu"].clone()), (json!(""), json!(""), json!(0), json!("none")));
    }

    #[test]
    fn a_large_call_join_while_the_media_server_is_down_is_503() {
        let h = hub();
        {
            let mut st = h.st.lock();
            st.sfu_test_server();
            st.sfu_test_down();
        }
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        assert_eq!(status(h.join("big", &ann, "", false, json!({"large": true, "e2ee": true}).as_object())), "503 sfu_down ");
        assert_eq!(h.health()["sfu"], json!("down"));
    }

    #[test]
    fn a_cut_host_is_kept_and_a_cohost_acts_then_the_host_comes_back() {
        let h = hub();
        let (ann, bob, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        let c = peer_of(&join(&h, "r1", &cy, json!({})));
        h.stage(&a, &ann, Some(&json!("cohost")), Some(&json!(c)), Some(&json!(true)), None).unwrap();
        h.st.lock().drop_peer(&a, "timeout", true, true, "");
        let s = stage(&h, "r1");
        assert_eq!((s["host"].clone(), s["acting_host"].clone(), s["host_principal"].clone()), (Value::Null, json!(c), json!("ann@x")));
        // the room heard the cut, the acting host and the others N_HOST_CUT
        assert_eq!(heard(&h, &b, "cut")[0]["who"]["principal"], json!("ann@x"));
        assert_eq!(heard(&h, &c, "notice")[0]["for"], json!("host"));
        assert_eq!(heard(&h, &b, "notice")[0]["for"], json!("others"));
        // the acting host has host powers but not make_host or cohost
        assert_eq!(status(h.stage(&c, &cy, Some(&json!("make_host")), Some(&json!(b)), None, None)), "403 only the host can do that");
        assert_eq!(status(h.stage(&c, &cy, Some(&json!("spotlight")), Some(&json!(b)), None, None)), "ok");
        // another joiner does not take the host role
        let d = peer_of(&join(&h, "r1", &who("dan@x", "dddddddddddddddd"), json!({})));
        assert_eq!(stage(&h, "r1")["host"], Value::Null);
        let a2 = peer_of(&join(&h, "r1", &ann, json!({})));
        let s = stage(&h, "r1");
        assert_eq!((s["host"].clone(), s["acting_host"].clone()), (json!(a2), Value::Null));
        assert_ne!(a2, d);
    }

    fn session(h: &Hub, w: &Identity) -> String {
        h.hello(w, "", &Obj::new()).unwrap()["session"].as_str().unwrap().to_string()
    }

    /// The notices queued for a presence session.
    fn told(h: &Hub, session: &str) -> Vec<Obj> {
        let st = h.st.lock();
        st.sessions[session].own_events().iter().filter(|q| pj::s(&q.event, "type") == "notice").map(|q| Obj::clone(&q.event)).collect()
    }

    fn codes(list: &[Obj], code: &str) -> Vec<Obj> {
        list.iter().filter(|n| pj::s(n, "code") == code).cloned().collect()
    }

    #[test]
    fn the_cut_host_hears_n_host_cut_and_again_on_each_acting_host_change() {
        let h = hub();
        let (ann, bob, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let sa = session(&h, &ann);
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        let c = peer_of(&join(&h, "r1", &cy, json!({})));
        h.st.lock().drop_peer(&a, "timeout", true, true, "");
        let mine = codes(&told(&h, &sa), "N_HOST_CUT");
        assert_eq!(mine.len(), 1);
        assert_eq!((pj::s(&mine[0], "for"), mine[0]["args"]["acting"].clone()), ("affected".to_string(), json!("BOB@X")));
        assert_eq!(codes(&heard(&h, &b, "notice"), "N_HOST_CUT")[0]["for"], json!("host"));
        assert_eq!(codes(&heard(&h, &c, "notice"), "N_HOST_CUT")[0]["for"], json!("others"));
        // the acting host is cut too: everyone hears who acts now, the cut host again
        h.st.lock().drop_peer(&b, "timeout", true, true, "");
        let mine = codes(&told(&h, &sa), "N_HOST_CUT");
        assert_eq!((mine.len(), mine[1]["args"]["acting"].clone()), (2, json!("CY@X")));
        assert_eq!(codes(&heard(&h, &c, "notice"), "N_HOST_CUT").last().unwrap()["for"], json!("host"));
        // a joiner who does not change who acts brings nothing new
        let d = peer_of(&join(&h, "r1", &who("dan@x", "dddddddddddddddd"), json!({})));
        assert_eq!(codes(&told(&h, &sa), "N_HOST_CUT").len(), 2);
        assert!(codes(&heard(&h, &d, "notice"), "N_HOST_CUT").is_empty());
        assert_eq!(stage(&h, "r1")["acting_host"], json!(c));
    }

    #[test]
    fn n_site_cut_needs_two_cuts_of_one_site_within_15_s_nobody_left_and_no_bridge() {
        let h = hub();
        let (ann, bob, cy, dan) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"), who("dan@x", "dddddddddddddddd"));
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        let c = peer_of(&join(&h, "r1", &cy, json!({})));
        let d = peer_of(&join(&h, "r1", &dan, json!({})));
        let site = |p: &str, w: &Identity, s: &str| h.link(p, w, json!({"level": "full", "site": s}).as_object().unwrap(), None).unwrap();
        site(&b, &bob, "Tampa");
        site(&c, &cy, "Tampa");
        site(&d, &dan, "Orlando");
        h.st.lock().drop_peer(&b, "timeout", true, true, "");
        assert!(codes(&heard(&h, &a, "notice"), "N_SITE_CUT").is_empty(), "one cut is not a site cut");
        h.st.lock().drop_peer(&c, "timeout", true, true, "");
        let host = codes(&heard(&h, &a, "notice"), "N_SITE_CUT");
        assert_eq!(host.len(), 1);
        assert_eq!((pj::s(&host[0], "for"), host[0]["args"]["names"].clone(), host[0]["args"]["site"].clone()), ("host".to_string(), json!(["BOB@X", "CY@X"]), json!("Tampa")));
        let others = codes(&heard(&h, &d, "notice"), "N_SITE_CUT");
        assert_eq!((pj::s(&others[0], "for"), others[0]["args"]["n"].clone()), ("others".to_string(), json!(2)));

        // somebody of the site is still in the room: nothing
        let h = hub();
        let eve = who("eve@x", "eeeeeeeeeeeeeeee");
        let a = peer_of(&join(&h, "r2", &ann, json!({})));
        let b = peer_of(&join(&h, "r2", &bob, json!({})));
        let c = peer_of(&join(&h, "r2", &cy, json!({})));
        let e = peer_of(&join(&h, "r2", &eve, json!({})));
        let site = |p: &str, w: &Identity, s: &str| h.link(p, w, json!({"level": "full", "site": s}).as_object().unwrap(), None).unwrap();
        for (p, w) in [(&b, &bob), (&c, &cy), (&e, &eve)] {
            site(p, w, "Tampa");
        }
        h.st.lock().drop_peer(&b, "timeout", true, true, "");
        h.st.lock().drop_peer(&c, "timeout", true, true, "");
        assert!(codes(&heard(&h, &a, "notice"), "N_SITE_CUT").is_empty(), "eve is still here");

        // a bridge carries the site: nothing
        let h = hub();
        let a = peer_of(&join(&h, "r3", &ann, json!({})));
        let b = peer_of(&join(&h, "r3", &bob, json!({})));
        let c = peer_of(&join(&h, "r3", &cy, json!({})));
        let site = |p: &str, w: &Identity, s: &str| h.link(p, w, json!({"level": "full", "site": s}).as_object().unwrap(), None).unwrap();
        site(&b, &bob, "Tampa");
        site(&c, &cy, "Tampa");
        {
            let mut st = h.st.lock();
            let call = st.onc_call_of("r3").unwrap();
            st.onc_call_mut(&call).unwrap().insert("side".into(), json!({SIDE: {"room": SIDE, "site": "Tampa", "bridge": {"principal": "bob@x", "name": "Bob"}}}));
        }
        h.st.lock().drop_peer(&b, "timeout", true, true, "");
        h.st.lock().drop_peer(&c, "timeout", true, true, "");
        assert!(codes(&heard(&h, &a, "notice"), "N_SITE_CUT").is_empty(), "a bridge carries Tampa");

        // the first cut was more than 15 s ago: nothing; a leave is not a cut
        let h = hub();
        let a = peer_of(&join(&h, "r4", &ann, json!({})));
        let b = peer_of(&join(&h, "r4", &bob, json!({})));
        let c = peer_of(&join(&h, "r4", &cy, json!({})));
        let site = |p: &str, w: &Identity, s: &str| h.link(p, w, json!({"level": "full", "site": s}).as_object().unwrap(), None).unwrap();
        site(&b, &bob, "Tampa");
        site(&c, &cy, "Tampa");
        h.st.lock().onc.cuts.insert(("r4".into(), "Tampa".into()), vec![("old@x".into(), "OLD@X".into(), wall_ms() - SITE_CUT_MS - 1)]);
        h.st.lock().drop_peer(&b, "timeout", true, true, "");
        h.leave(&c, &cy).unwrap();
        assert!(codes(&heard(&h, &a, "notice"), "N_SITE_CUT").is_empty(), "outside the window, and a leave");
    }

    #[test]
    fn a_guest_or_a_service_may_be_the_acting_host() {
        // 10.9 has no guest or service exclusion: the longest present acts, whoever it is (the seat is marked a guest or
        // a service after it joined: guests come in through the lobby)
        for longest in [Identity { guest: true, ..who("guest@outside.test", "1111111111111111") }, Identity { kind: "app".into(), ..who("bot@apps.x", "2222222222222222") }] {
            let h = hub();
            let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
            let a = peer_of(&join(&h, "r1", &ann, json!({})));
            let g = peer_of(&join(&h, "r1", &who(&longest.principal, &longest.device), json!({})));
            h.st.lock().peers.get_mut(&g).unwrap().who = longest.clone();
            join(&h, "r1", &who("bob@x", "bbbbbbbbbbbbbbbb"), json!({}));
            h.st.lock().drop_peer(&a, "timeout", true, true, "");
            assert_eq!(stage(&h, "r1")["acting_host"], json!(g), "{}", longest.principal);
        }
    }

    #[test]
    fn without_a_cohost_the_longest_present_acts_and_a_leave_passes_the_host_as_before() {
        let h = hub();
        let (ann, bob, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        join(&h, "r1", &cy, json!({}));
        h.st.lock().drop_peer(&a, "timeout", true, true, "");
        assert_eq!(stage(&h, "r1")["acting_host"], json!(b));
        // a cut acting host: the next one acts
        h.st.lock().drop_peer(&b, "left", true, true, "");
        let s = stage(&h, "r1");
        assert_eq!(s["host"], Value::Null);
        assert_ne!(s["acting_host"], Value::Null);
        // a host that leaves is not kept
        let h = hub();
        let a = peer_of(&join(&h, "r2", &ann, json!({})));
        let b = peer_of(&join(&h, "r2", &bob, json!({})));
        h.leave(&a, &ann).unwrap();
        let s = stage(&h, "r2");
        assert_eq!((s["host"].clone(), s["acting_host"].clone(), s["host_principal"].clone()), (json!(b), Value::Null, json!("bob@x")));
    }

    #[test]
    fn a_merge_orders_hands_gives_the_host_back_and_notifies() {
        let h = hub();
        let (ann, bob, cy, dan) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"), who("dan@x", "dddddddddddddddd"));
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        h.stage(&b, &bob, Some(&json!("hand")), None, Some(&json!(true)), None).unwrap();
        let bob_ts = (pj::as_num(stage(&h, "r1")["hands"][0].get("ts")).unwrap() * 1000.0) as i64;
        let call = h.st.lock().onc_call_of("r1").unwrap();
        // rule 3: a hand raised before bob's goes before it
        let merge = |hand: i64, floor: bool| json!({"merge": {"room": SIDE, "term": 2, "hand": hand, "floor": floor, "acting_host": false, "log_seq": 0}});
        let c = peer_of(&join(&h, "r1", &cy, merge(bob_ts - 5000, false)));
        // rule 2: the side room's floor holder goes first
        let d = peer_of(&join(&h, "r1", &dan, merge(0, true)));
        let order: Vec<Value> = stage(&h, "r1")["hands"].as_array().unwrap().iter().map(|e| e["peer"].clone()).collect();
        assert_eq!(order, vec![json!(d), json!(c), json!(b)]);
        // rule 5: the joiner, the host and the others
        assert_eq!(heard(&h, &d, "notice").iter().map(|n| (pj::s(n, "code"), pj::s(n, "for"))).collect::<Vec<_>>(), vec![("N_MERGED".to_string(), "affected".to_string())]);
        let done = h.st.lock().onr_side_done(&call, SIDE, 0);
        let host_codes: Vec<String> = heard(&h, &a, "notice").iter().filter(|n| pj::s(n, "for") == "host").map(|n| pj::s(n, "code")).collect();
        assert_eq!(host_codes[0], if done { "N_MERGED" } else { "N_MERGED_PENDING" });
        assert!(heard(&h, &b, "notice").iter().all(|n| pj::s(n, "for") == "others" && pj::s(n, "code") == "N_MERGED"));
        assert!(!heard(&h, &b, "rooms").is_empty());
        let pending = h.st.lock().onc_call(&call).and_then(|c| c.get("pending")).and_then(Value::as_object).is_some_and(|p| p.contains_key(SIDE));
        assert_eq!(pending, !done);
        // rule 4: the kept host principal merging gets host back
        h.st.lock().drop_peer(&a, "timeout", true, true, "");
        let a2 = peer_of(&join(&h, "r1", &ann, merge(0, false)));
        let s = stage(&h, "r1");
        assert_eq!((s["host"].clone(), s["acting_host"].clone()), (json!(a2), Value::Null));
        assert_eq!(status(h.join("r1", &ann, "", false, json!({"merge": {"room": "main"}}).as_object())), "400 merge must be {room, term, hand, floor, acting_host, log_seq}");
    }

    fn bridged(id: &str, hop: i64, kind: &str, body: Value) -> Value {
        json!({"type": "bridged", "call": CALL, "origin": {"room": SIDE}, "id": id, "hop": hop, "by": {"principal": "bob@x", "device": "bbbbbbbbbbbbbbbb"}, "kind": kind, "body": body})
    }

    #[test]
    fn the_bridge_filter_drops_hops_duplicates_foreign_grants_and_replays() {
        let h = hub();
        let (ann, bob) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("bob@x", "bbbbbbbbbbbbbbbb"));
        let a = peer_of(&join(&h, "r1", &ann, json!({"call_id": CALL})));
        let b = peer_of(&join(&h, "r1", &bob, json!({})));
        let id1 = "9e0b4c1d7a2f5e8306c1b9d4a7e2f053";
        let id2 = "1e0b4c1d7a2f5e8306c1b9d4a7e2f053";
        let id3 = "2e0b4c1d7a2f5e8306c1b9d4a7e2f053";
        let id4 = "3e0b4c1d7a2f5e8306c1b9d4a7e2f053";
        let hand = json!({"principal": "sam@x", "name": "Sam", "up": true, "ts": 1});
        let events = json!([
            bridged(id1, 1, "hand", hand.clone()),
            bridged(id1, 1, "hand", hand.clone()),
            bridged(id2, 2, "hand", hand.clone()),
            bridged(id3, 1, "floor", json!({"grant": "sam@x", "by": "bob@x"})),
            bridged(id4, 1, "rooms", json!({"room": SIDE, "site": "Tampa", "members": []})),
        ]);
        let out = h.onc_bridge(&bob, json!({"peer": b, "events": events}).as_object().unwrap()).unwrap();
        assert_eq!(out["accepted"], json!([id1, id4]));
        assert_eq!(out["dropped"], json!([{"id": id1, "why": "duplicate"}, {"id": id2, "why": "hop"}, {"id": id3, "why": "not_host"}]));
        assert_eq!(heard(&h, &a, "bridged").len(), 2);
        assert_eq!(heard(&h, &a, "rooms")[0]["side"][0]["site"], json!("Tampa"));
        // a replay after the relay forgot its filter (restart): the persisted ids still drop it
        h.st.lock().onc.filters.clear();
        let out = h.onc_bridge(&bob, json!({"peer": b, "events": [bridged(id1, 1, "hand", hand)]}).as_object().unwrap()).unwrap();
        assert_eq!(out["dropped"], json!([{"id": id1, "why": "duplicate"}]));
        // shape and participation
        let bad_call = json!({"peer": b, "events": [json!({"type": "bridged", "call": "00000000000000000000000000000000"})]});
        assert_eq!(status(h.onc_bridge(&bob, bad_call.as_object().unwrap())), "400 events[0]: call must be this room's call");
        assert_eq!(status(h.onc_bridge(&bob, json!({"peer": b, "events": []}).as_object().unwrap())), "400 events must be a list of 1 to 50 bridged events");
    }

    #[test]
    fn link_fields_are_checked_by_name() {
        let check = |v: Value| status(link_fields(v.as_object().unwrap()));
        assert_eq!(check(json!({"up_kbps": 2000, "cpu_pct": 40, "kind": "hub", "wired": true, "video_peers_max": 7, "site": "Tampa office", "relay": true, "bridge_ok": false})), "ok");
        assert_eq!(check(json!({"up_kbps": 1000001})), "400 up_kbps must be a whole number from 0 to 1000000");
        assert_eq!(check(json!({"cpu_pct": 101})), "400 cpu_pct must be a whole number from 0 to 100");
        assert_eq!(check(json!({"video_peers_max": 17})), "400 video_peers_max must be a whole number from 0 to 16");
        assert_eq!(check(json!({"kind": "laptop"})), "400 kind must be hub or phone");
        assert_eq!(check(json!({"wired": "yes"})), "400 wired must be true or false");
        assert_eq!(check(json!({"bridge_ok": 1})), "400 bridge_ok must be true or false");
        assert_eq!(check(json!({"site": "x".repeat(41)})), "400 site must be a text of at most 40 characters");
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        h.link(&a, &ann, json!({"level": "full", "kind": "phone", "up_kbps": 900}).as_object().unwrap(), None).unwrap();
        assert_eq!(h.st.lock().onc.links["r1"]["ann@x"]["kind"], json!("phone"));
        assert_eq!(status(h.link(&a, &ann, json!({"relay": "no"}).as_object().unwrap(), None)), "400 relay must be true or false");
    }

    #[test]
    fn own_network_stage_actions_are_refused_on_the_relay() {
        let h = hub();
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let a = peer_of(&join(&h, "r1", &ann, json!({})));
        for action in OWN_ACTIONS {
            assert_eq!(status(h.stage(&a, &ann, Some(&json!(action)), None, Some(&json!(true)), None)), format!("400 {OWN_ONLY}"));
        }
    }
}
