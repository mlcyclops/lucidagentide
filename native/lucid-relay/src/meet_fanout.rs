// SC-1a (docs/capacity/contract-sc1-scale-out.md sections 9 and 12 P23): a sign-in costs what the signing-in session
// needs, not the whole organization once per session.
//
// - The presence log (`PresenceLog`): a `presence` or `person` event is kept once, not pushed into every session's
//   queue. A session takes the entries after its cursor as one range (`Session::take_presence`): before any other
//   event is queued for it, so its events keep the order one push per session gave, and when it polls. A poll answers
//   presence alone at most every `presence_every` seconds (the more sessions, the longer, so the relay answers about
//   PRESENCE_ANSWERS_PER_S presence polls a second in all), and the ticker (`State::presence_ring`) rings the waiting
//   polls that are due. A burst of thousands of sign-ins wakes each poll a few times, not once per person; a message,
//   an invitation or a call still wakes its poll at once and carries the presence taken so far.
// - The per-person index (`Live`): each principal's peers and sessions in the hub's order, so a person's presence,
//   devices, copy check and the messages to them cost their own rows, not a scan of every session.
// - The people snapshot (`PeopleCache`): hello's `people` and `online` lists, made once and written as text by every
//   hello of the next PEOPLE_FRESH seconds (`Hello::text`). The new session takes the presence log from where the
//   snapshot was made, so it hears every change after the lists were made. A change the log does not carry (a rename,
//   a contact card, an organization) makes the next hello build them again (`State::people_changed`).
//
// Service sessions (captioner) see nobody and hear no presence.

use super::*;

/// The ticker's period (seconds): how late a due presence answer can be.
pub(super) const PRESENCE_TICK: f64 = 0.25;
/// The presence-only answers the relay aims at per second over all sessions (`presence_every`).
const PRESENCE_ANSWERS_PER_S: f64 = 2000.0;
const PRESENCE_EVERY_MIN: f64 = 0.25;
const PRESENCE_EVERY_MAX: f64 = 5.0;
/// The most presence events kept for sessions that have not taken them (a session older than this many changes
/// loses the oldest, as a queue over QUEUE_KEEP does).
const LOG_MAX: usize = 200_000;
/// A session's cursor when it hears no presence.
pub(super) const NEVER: u64 = u64::MAX;
/// How long (seconds) one people snapshot serves the hellos after it.
pub(super) const PEOPLE_FRESH: f64 = 2.0;

// ── the presence log ─────────────────────────────────────────────────────────────────────────────────────────

/// The `presence` and `person` events, numbered from `first`.
#[derive(Default)]
pub(super) struct PresenceLog {
    first: u64,
    events: VecDeque<Arc<Obj>>,
}

impl PresenceLog {
    /// The number the next event gets.
    pub(super) fn end(&self) -> u64 {
        self.first + self.events.len() as u64
    }

    fn get(&self, n: u64) -> Option<&Arc<Obj>> {
        n.checked_sub(self.first).and_then(|i| self.events.get(i as usize))
    }

    pub(super) fn publish(&mut self, event: Arc<Obj>) {
        self.events.push_back(event);
        while self.events.len() > LOG_MAX {
            self.events.pop_front();
            self.first += 1;
        }
    }

    /// Forget what every session took and its client acknowledged (`keep_from`: the lowest entry still needed).
    fn trim(&mut self, keep_from: u64) {
        while self.first < keep_from && self.events.pop_front().is_some() {
            self.first += 1;
        }
    }
}

/// A range of the presence log taken into a session's sequence: entries [from, to), numbered seq, seq + 1, ...
#[derive(Clone, Copy, Debug)]
pub(super) struct Taken {
    seq: i64,
    from: u64,
    to: u64,
}

impl Taken {
    fn last_seq(&self) -> i64 {
        self.seq + (self.to - self.from) as i64 - 1
    }
}

impl Session {
    /// A new session that hears the presence log from `log_at` (a service session hears none).
    pub(super) fn open(who: &Identity, address: &str, client: Obj, active: bool, log_at: u64) -> Session {
        Session {
            session_id: pj::token_urlsafe(12),
            who: who.clone(),
            since: pj::now(),
            last_seen: pj::mono(),
            seq: 0,
            events: VecDeque::new(),
            bell: Default::default(),
            address: address.to_string(),
            client,
            waiters: 0,
            active,
            taken: VecDeque::new(),
            presence_at: if who.is_service() { NEVER } else { log_at },
            presence_due: 0.0,
            presence_rung: false,
        }
    }

    /// The presence log's entries after this session's cursor, into its sequence as one range.
    pub(super) fn take_presence(&mut self, log: &PresenceLog) {
        let end = log.end();
        if self.presence_at >= end {
            return;
        }
        let from = self.presence_at.max(log.first);
        self.presence_at = end;
        self.presence_rung = false;
        if from >= end {
            return;
        }
        self.taken.push_back(Taken { seq: self.seq + 1, from, to: end });
        self.seq += (end - from) as i64;
        while self.taken.len() > QUEUE_KEEP {
            self.taken.pop_front();
        }
    }

    /// One event for this session alone (rung at once), after the presence it has still to take, so its events keep
    /// the order one push per session gave.
    pub(super) fn put(&mut self, log: &PresenceLog, event: &Arc<Obj>) {
        self.take_presence(log);
        push(&mut self.seq, &mut self.events, &self.bell, event);
    }

    /// Its events after `after`, its own and the presence it took, in seq order.
    pub(super) fn after(&self, after: i64, log: &PresenceLog) -> Vec<Queued> {
        let own = queued_after(&self.events, after);
        if self.taken.is_empty() {
            return own;
        }
        let mut logged = Vec::new();
        for t in self.taken.iter().filter(|t| t.last_seq() > after) {
            let skip = after.saturating_add(1).saturating_sub(t.seq).max(0) as u64;
            for n in t.from + skip..t.to {
                if let Some(e) = log.get(n) {
                    logged.push(Queued { seq: t.seq + (n - t.from) as i64, event: Arc::clone(e) });
                }
            }
        }
        if own.is_empty() {
            return logged;
        }
        let mut out = Vec::with_capacity(own.len() + logged.len());
        let (mut a, mut b) = (own.into_iter().peekable(), logged.into_iter().peekable());
        loop {
            let take_own = match (a.peek(), b.peek()) {
                (Some(x), Some(y)) => x.seq < y.seq,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            out.extend(if take_own { a.next() } else { b.next() });
        }
        out
    }

    /// The client asked for what follows `after`: the presence ranges it holds whole go (they kept the log).
    pub(super) fn acked(&mut self, after: i64) {
        while self.taken.front().is_some_and(|t| t.last_seq() <= after) {
            self.taken.pop_front();
        }
    }

    /// The lowest log entry this session still needs.
    fn log_floor(&self) -> u64 {
        self.taken.front().map_or(self.presence_at, |t| t.from)
    }

    /// Tests: every event it holds now, its own and the presence it took or has to take, as a poll would answer them.
    #[cfg(test)]
    pub(super) fn heard(&self, log: &PresenceLog) -> Vec<Obj> {
        let mut s = Session { taken: self.taken.clone(), events: self.events.clone(), ..Session::open(&self.who, "", Obj::new(), true, self.presence_at) };
        s.seq = self.seq;
        s.take_presence(log);
        s.after(i64::MIN, log).iter().map(Queued::answer).collect()
    }
}

// ── the per-person index ─────────────────────────────────────────────────────────────────────────────────────

/// A principal's live peers and sessions (ids), in the order the hub holds them.
#[derive(Default)]
pub(super) struct Live {
    peers: Vec<String>,
    sessions: Vec<String>,
}

impl State {
    pub(super) fn add_session(&mut self, s: Session) {
        let list = &mut self.live.entry(s.who.principal.clone()).or_default().sessions;
        if !list.contains(&s.session_id) {
            list.push(s.session_id.clone());
        }
        self.sessions.insert(s.session_id.clone(), s);
    }

    pub(super) fn add_peer(&mut self, p: Peer) {
        let list = &mut self.live.entry(p.who.principal.clone()).or_default().peers;
        if !list.contains(&p.peer_id) {
            list.push(p.peer_id.clone());
        }
        self.peers.insert(p.peer_id.clone(), p);
    }

    /// A peer (`session` false) or session of `principal` left the hub.
    pub(super) fn unindex(&mut self, principal: &str, id: &str, session: bool) {
        let Some(l) = self.live.get_mut(principal) else { return };
        if session {
            l.sessions.retain(|x| x != id);
        } else {
            l.peers.retain(|x| x != id);
        }
        if l.peers.is_empty() && l.sessions.is_empty() {
            self.live.remove(principal);
        }
    }

    pub(super) fn sessions_of<'a>(&'a self, principal: &str) -> impl Iterator<Item = &'a Session> + Clone + 'a {
        self.live.get(principal).map_or(&[][..], |l| l.sessions.as_slice()).iter().filter_map(move |id| self.sessions.get(id))
    }

    pub(super) fn peers_of<'a>(&'a self, principal: &str) -> impl Iterator<Item = &'a Peer> + Clone + 'a {
        self.live.get(principal).map_or(&[][..], |l| l.peers.as_slice()).iter().filter_map(move |id| self.peers.get(id))
    }

    pub(super) fn session_ids_of(&self, principal: &str) -> Vec<String> {
        self.live.get(principal).map(|l| l.sessions.clone()).unwrap_or_default()
    }

    /// The sessions of these people, each once.
    pub(super) fn session_ids_of_all(&self, principals: &[String]) -> Vec<String> {
        let mut seen = HashSet::new();
        principals.iter().filter(|p| seen.insert(p.as_str())).flat_map(|p| self.live.get(p.as_str())).flat_map(|l| l.sessions.iter().cloned()).collect()
    }

    /// Tests: the session's seq once it took the presence it has to take.
    #[cfg(test)]
    pub(super) fn seq_now(&mut self, session: &str) -> i64 {
        let State { sessions, plog, .. } = self;
        let s = sessions.get_mut(session).expect("the session");
        s.take_presence(plog);
        s.seq
    }

    // ── the presence log's audience ──

    /// A `person` event (a photo set or removed) to every session that sees people, like `presence`.
    pub(super) fn tell_people(&mut self, event: Arc<Obj>) {
        self.plog.publish(event);
    }

    /// How long a session waits between answers that carry presence alone.
    pub(super) fn presence_every(&self) -> f64 {
        (self.sessions.len() as f64 / PRESENCE_ANSWERS_PER_S).clamp(PRESENCE_EVERY_MIN, PRESENCE_EVERY_MAX)
    }

    /// The ticker (every PRESENCE_TICK): ring each waiting poll whose session has presence to take and may answer it
    /// now; forget the log entries no session needs any more.
    pub(super) fn presence_ring(&mut self, now: f64) {
        let end = self.plog.end();
        let mut floor = end;
        for s in self.sessions.values_mut() {
            if s.waiters > 0 && !s.presence_rung && s.presence_at < end && now >= s.presence_due {
                s.presence_rung = true;
                s.bell.notify_all();
            }
            floor = floor.min(s.log_floor());
        }
        self.plog.trim(floor);
    }

    // ── hello's people lists ──

    /// Something hello's people lists show changed in a way no `presence` or `person` event carries: the next hello
    /// builds them again.
    pub(super) fn people_changed(&mut self) {
        self.people.gen += 1;
    }

    /// The people lists of a hello now: the snapshot while it is fresh, else a new one.
    pub(super) fn people_snapshot(&mut self) -> Arc<PeopleSnap> {
        let now = pj::mono();
        if let Some(s) = self.people.snap.as_ref().filter(|s| s.gen == self.people.gen && now - s.built < self.people.fresh()) {
            return Arc::clone(s);
        }
        let snap = Arc::new(self.build_people(now));
        self.people.snap = Some(Arc::clone(&snap));
        snap
    }

    fn build_people(&self, built: f64) -> PeopleSnap {
        let ix = PeopleIndex::new(self);
        let online = self.online_in(&ix);
        let now_ms = wall_ms();
        let busy = self.pr_meeting_people(now_ms);
        let mut keys: Vec<&String> = self.directory.keys().collect();
        keys.sort();
        let mut people = Vec::with_capacity(keys.len());
        let mut bytes = 2;
        for p in keys {
            let e = self.directory.get(p).and_then(Value::as_object);
            let name = e.map(|e| pj::s(e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| p.clone());
            let on = online.get(p);
            let mut head = String::from("{\"principal\": ");
            pj::string_text(p, true, &mut head);
            head.push_str(", \"name\": ");
            pj::string_text(&name, true, &mut head);
            head.push_str(", \"last_seen\": ");
            let seen = on.is_none().then(|| pj::dumps(e.and_then(|e| e.get("last_seen")).unwrap_or(&Value::from(0))));
            let (presence, mobile) = self.presence_from(p, pj::now(), ix.peers(p), ix.sessions(p));
            let mut rest = obj([
                ("online", Value::Bool(on.is_some())),
                ("devices", on.and_then(|o| o.get("devices").cloned()).unwrap_or(Value::Array(Vec::new()))),
                ("org", self.org(p)),
                ("status", self.status_of(p)),
                ("presence", Value::from(presence)),
                ("mobile", Value::Bool(mobile)),
            ]);
            self.pr_view_from(p, now_ms, busy.contains(p.as_str()), ix.peers(p), ix.sessions(p)).insert_into(&mut rest);
            let text = pj::dumps(&Value::Object(rest));
            let body = format!(", {}", &text[1..text.len() - 1]);
            // meet_contact.rs: a card shows to viewers of the person's own organization, when it turned cards on
            let (card_org, card) = match self.contact_card(p, p) {
                Some(card) => {
                    let mut t = String::from(", \"card\": ");
                    pj::dumps_into(&card, &mut t);
                    (self.org(p).get("id").and_then(Value::as_str).unwrap_or_default().to_string(), t)
                }
                None => (String::new(), String::new()),
            };
            // meet_photos.rs: only when the person has a photo
            let tail = match self.photo_of(p) {
                Some(sha) => {
                    let mut t = String::from(", \"photo\": ");
                    pj::string_text(sha, true, &mut t);
                    t.push('}');
                    t
                }
                None => "}".to_string(),
            };
            bytes += head.len() + seen.as_ref().map_or(24, String::len) + body.len() + card.len() + tail.len() + 2;
            people.push(Entry { principal: p.clone(), head, seen, body, card_org, card, tail });
        }
        let online = pj::dumps(&Value::Array(online.into_values().map(Value::Object).collect()));
        PeopleSnap { built, gen: self.people.gen, log_at: self.plog.end(), people, online, bytes }
    }
}

/// hello's people lists, shared by the hellos of PEOPLE_FRESH seconds.
#[derive(Default)]
pub(super) struct PeopleCache {
    snap: Option<Arc<PeopleSnap>>,
    gen: u64,
    /// How long a snapshot serves (None: PEOPLE_FRESH; unit tests make one per hello unless they set it).
    pub(super) fresh: Option<f64>,
}

impl PeopleCache {
    fn fresh(&self) -> f64 {
        self.fresh.unwrap_or(if cfg!(test) { 0.0 } else { PEOPLE_FRESH })
    }
}

/// One person of hello's `people` as text: `head` then the `last_seen` (None: online, the hello's time), `body`,
/// the contact card for viewers of `card_org`, and `tail` (the photo and the closing brace).
struct Entry {
    principal: String,
    head: String,
    seen: Option<String>,
    body: String,
    card_org: String,
    card: String,
    tail: String,
}

pub struct PeopleSnap {
    built: f64,
    gen: u64,
    /// The presence log's end when it was made: a session opened with it hears every change after.
    log_at: u64,
    people: Vec<Entry>,
    online: String,
    bytes: usize,
}

impl PeopleSnap {
    pub(super) fn log_at(&self) -> u64 {
        self.log_at
    }

    /// `people` as `viewer` (of organization `org`, "" for none) sees it at `now` (wall seconds): everyone but them.
    fn people_text(&self, viewer: &str, org: &str, now: f64) -> String {
        let now_text = pj::dumps(&f(now));
        let mut out = String::with_capacity(self.bytes);
        out.push('[');
        for e in self.people.iter().filter(|e| e.principal != viewer) {
            if out.len() > 1 {
                out.push_str(", ");
            }
            out.push_str(&e.head);
            out.push_str(e.seen.as_deref().unwrap_or(&now_text));
            out.push_str(&e.body);
            if !org.is_empty() && e.card_org == org {
                out.push_str(&e.card);
            }
            out.push_str(&e.tail);
        }
        out.push(']');
        out
    }
}

/// A hello's answer: its fields, with `online` and `people` written from the shared snapshot when it is sent.
pub struct Hello {
    pub reply: Obj,
    lists: Option<HelloLists>,
}

struct HelloLists {
    snap: Arc<PeopleSnap>,
    viewer: String,
    org: String,
    now: f64,
}

impl Hello {
    pub(super) fn new(reply: Obj, snap: Option<(Arc<PeopleSnap>, String, String, f64)>) -> Hello {
        Hello { reply, lists: snap.map(|(snap, viewer, org, now)| HelloLists { snap, viewer, org, now }) }
    }

    /// The answer's JSON text (json.dumps form).
    pub fn text(&self) -> String {
        let mut out = String::new();
        match &self.lists {
            Some(l) => {
                let people = l.snap.people_text(&l.viewer, &l.org, l.now);
                out.reserve(people.len() + l.snap.online.len() + 4096);
                pj::dumps_with_raw(&self.reply, &[("online", &l.snap.online), ("people", &people)], &mut out);
            }
            None => pj::dumps_with_raw(&self.reply, &[], &mut out),
        }
        out
    }

    /// The answer as a value (the web port's answer, tests).
    pub fn value(&self) -> Obj {
        match serde_json::from_str::<Value>(&self.text()) {
            Ok(Value::Object(o)) => o,
            _ => self.reply.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hub() -> Hub {
        Hub::new(None, &[], 168.0, 30.0, 365.0, None, Arc::new(LinkStats::new()))
    }

    fn who(p: &str, device: &str) -> Identity {
        Identity { principal: p.into(), name: p.to_uppercase(), device: device.into(), kind: "person".into(), ..Default::default() }
    }

    fn person(i: usize) -> Identity {
        who(&format!("p{i:04}@x"), &format!("{i:016}"))
    }

    fn sid(o: &Obj) -> String {
        o["session"].as_str().unwrap().to_string()
    }

    /// Until the session's poll waits (at most 10 s).
    fn parked(h: &Hub, session: &str) {
        let until = pj::mono() + 10.0;
        while h.st.lock().sessions[session].waiters != 1 {
            assert!(pj::mono() < until, "the poll never waited");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A burst of sign-ins puts one entry per person in the presence log and nothing in the other sessions' queues;
    /// a waiting poll is not woken per person but rung once by the ticker, and answers the whole burst in order.
    #[test]
    fn a_sign_in_burst_rings_a_waiting_poll_once_with_every_person_in_order() {
        let h = Arc::new(hub());
        let ann = who("ann@x", "aaaaaaaaaaaaaaaa");
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let after = h.st.lock().seq_now(&sa);
        let poll = {
            let (h, ann, sa) = (h.clone(), ann.clone(), sa.clone());
            std::thread::spawn(move || h.inbox(&sa, &ann, after, 20.0).unwrap())
        };
        parked(&h, &sa);
        let start = h.st.lock().plog.end();
        for i in 0..200 {
            h.hello(&person(i), "", &Obj::new()).unwrap();
        }
        {
            let st = h.st.lock();
            assert_eq!(st.plog.end() - start, 200, "one log entry per sign-in");
            assert!(st.sessions[&sa].events.is_empty(), "nothing copied into another session's queue");
            assert_eq!(st.sessions[&sa].waiters, 1);
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(!poll.is_finished(), "no sign-in woke the poll");
        h.st.lock().presence_ring(pj::mono());
        let got = poll.join().unwrap();
        let events = got["events"].as_array().unwrap();
        assert_eq!(events.len(), 200);
        for (i, e) in events.iter().enumerate() {
            assert_eq!((&e["type"], &e["principal"], &e["seq"]), (&json!("presence"), &json!(format!("p{i:04}@x")), &json!(after + 1 + i as i64)));
        }
        // its next presence answer is not due yet: a ring now leaves the next poll waiting
        let st = h.st.lock();
        assert!(st.sessions[&sa].presence_due > pj::mono());
        assert!(st.presence_every() >= PRESENCE_EVERY_MIN);
    }

    /// Presence keeps its place among a session's own events: taken before each event queued for it alone.
    #[test]
    fn presence_and_direct_events_keep_the_order_one_push_per_session_gave() {
        let h = hub();
        let (ann, ben, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let sa = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let after = h.st.lock().seq_now(&sa);
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        h.typing(&ben, "dm", None, Some(sb.clone()), Some("ann@x".into()), None).unwrap();
        h.hello(&cy, "", &Obj::new()).unwrap();
        let got = h.inbox(&sa, &ann, after, 0.0).unwrap();
        let events = got["events"].as_array().unwrap();
        let kinds: Vec<&str> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["presence", "typing", "presence"]);
        assert_eq!((&events[0]["principal"], &events[1]["with"], &events[2]["principal"]), (&json!("ben@x"), &json!("ben@x"), &json!("cy@x")));
        let seqs: Vec<i64> = got["events"].as_array().unwrap().iter().map(|e| e["seq"].as_i64().unwrap()).collect();
        assert_eq!(seqs, [after + 1, after + 2, after + 3]);
        // the client asked past them: the ranges it holds go, and the ticker forgets the log entries nobody needs
        h.inbox(&sa, &ann, after + 3, 0.0).unwrap();
        h.st.lock().presence_ring(pj::mono());
        let st = h.st.lock();
        assert!(st.sessions[&sa].taken.is_empty());
        assert_eq!(st.plog.first, st.sessions.values().map(Session::log_floor).min().unwrap());
    }

    /// hello's people lists are shared while fresh: a later hello reads the snapshot and hears every change after it as
    /// events; a change no event carries (a rename) makes the next hello build them again.
    #[test]
    fn a_shared_people_snapshot_plus_the_log_is_the_state_now() {
        let h = hub();
        h.st.lock().people.fresh = Some(60.0);
        let (ann, ben, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        let sc = sid(&h.hello(&cy, "", &Obj::new()).unwrap());
        h.hello(&ann, "", &Obj::new()).unwrap();
        // cy sets a status after the snapshot ann's hello made
        h.set_status(&sc, &cy, Some(&json!("busy")), Some(&json!("Focus")), None).unwrap();
        let hello = h.hello(&ben, "", &Obj::new()).unwrap();
        let entry = |hello: &Obj, p: &str| hello["people"].as_array().unwrap().iter().find(|e| e["principal"] == json!(p)).cloned().unwrap();
        assert_eq!(entry(&hello, "cy@x")["status"], Value::Null, "the shared snapshot is from before the status");
        let sb = sid(&hello);
        let heard = {
            let st = h.st.lock();
            st.sessions[&sb].heard(&st.plog)
        };
        let last_cy = heard.iter().filter(|e| e["type"] == json!("presence") && e["principal"] == json!("cy@x")).last().unwrap();
        assert_eq!(last_cy["status"]["state"], json!("busy"), "the session hears the change after the snapshot");
        // a rename: no event carries it, so the next hello's lists are made again
        h.hello(&Identity { name: "Cy Renamed".into(), ..cy.clone() }, "", &Obj::new()).unwrap();
        let again = h.hello(&who("dee@x", "dddddddddddddddd"), "", &Obj::new()).unwrap();
        assert_eq!(entry(&again, "cy@x")["name"], json!("Cy Renamed"));
        assert_eq!(entry(&again, "cy@x")["status"]["state"], json!("busy"));
        // the answer's text is what dumps writes for its value
        let text = h.hello_open(&who("eve@x", "eeeeeeeeeeeeeeee"), "", &Obj::new(), true, "").unwrap().text();
        assert_eq!(text, pj::dumps(&serde_json::from_str::<Value>(&text).unwrap()));
    }

    /// A service session sees nobody: it hears no presence and keeps no log entry alive.
    #[test]
    fn a_captioner_hears_no_presence() {
        let h = hub();
        let cap = Identity { kind: "captioner".into(), ..who("captions@x", "9999999999999999") };
        let sc = sid(&h.hello(&cap, "", &Obj::new()).unwrap());
        for i in 0..5 {
            h.hello(&person(i), "", &Obj::new()).unwrap();
        }
        let mut st = h.st.lock();
        assert_eq!(st.sessions[&sc].presence_at, NEVER);
        assert!(st.sessions[&sc].heard(&st.plog).is_empty());
        // everyone else took and acknowledged everything: the log empties
        {
            let State { sessions, plog, .. } = &mut *st;
            for s in sessions.values_mut().filter(|s| s.session_id != sc) {
                s.take_presence(plog);
                s.acked(i64::MAX);
            }
        }
        st.presence_ring(pj::mono());
        assert_eq!(st.plog.events.len(), 0, "nobody needs the log any more");
    }

    /// The per-person index follows every way a session or seat comes and goes.
    #[test]
    fn the_person_index_follows_sessions_and_seats() {
        let h = hub();
        let (ann, ann2) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ann@x", "a2a2a2a2a2a2a2a2"));
        let s1 = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        let s2 = sid(&h.hello(&ann2, "", &Obj::new()).unwrap());
        let p = h.join("ops", &ann, "", false, None).unwrap()["peer"].as_str().unwrap().to_string();
        let ids = |h: &Hub| {
            let st = h.st.lock();
            (st.session_ids_of("ann@x"), st.peers_of("ann@x").map(|p| p.peer_id.clone()).collect::<Vec<_>>())
        };
        assert_eq!(ids(&h), (vec![s1.clone(), s2.clone()], vec![p.clone()]));
        // the same device again replaces its session
        let s3 = sid(&h.hello(&ann, "", &Obj::new()).unwrap());
        assert_eq!(ids(&h), (vec![s2.clone(), s3.clone()], vec![p.clone()]));
        h.leave(&p, &ann).unwrap();
        h.bye(&s2, &ann2).unwrap();
        h.bye(&s3, &ann).unwrap();
        assert!(!h.st.lock().live.contains_key("ann@x"), "nothing left: no entry");
    }
}
