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
/// How long (seconds) one full build of hello's people lists serves (patched with every person the presence log
/// names meanwhile); a full build also catches what changes with time alone (a status `until`).
pub(super) const PEOPLE_FRESH: f64 = 30.0;
/// SC-1a: hello answers being written may take at most this many bytes of text at once; more wait for their turn.
pub const HELLO_BYTES_MAX: usize = 512 << 20;
/// SC-1a round 2: the `ext` slot that keeps hello's people versions with the state (`State::people_part`).
pub(super) const PEOPLE_EXT: &str = "people_versions";
/// How far past the loaded counter a started relay counts: more versions than a relay hands out between two saves,
/// so none it hands out is one the relay before it handed out after its last save.
const VER_GAP: u64 = 1 << 32;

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

/// SC-1a round 2: the presence log behind its own lock, so a poll takes its presence without the hub's lock. Written
/// (`publish`, `trim`) only under the hub's lock and while no mailbox is held; read while a mailbox is held.
#[derive(Default)]
pub(super) struct SharedLog(RwLock<PresenceLog>);

impl SharedLog {
    pub(super) fn end(&self) -> u64 {
        self.0.read().end()
    }

    pub(super) fn first(&self) -> u64 {
        self.0.read().first
    }

    pub(super) fn publish(&self, event: Arc<Obj>) {
        self.0.write().publish(event);
    }

    fn trim(&self, keep_from: u64) {
        self.0.write().trim(keep_from);
    }

    fn read(&self) -> parking_lot::RwLockReadGuard<'_, PresenceLog> {
        self.0.read()
    }
}

// ── the sessions' mailboxes ──────────────────────────────────────────────────────────────────────────────────

/// SC-1a round 2: a session's queue (its own events and the presence ranges it took), its presence cursor and its
/// waiting polls, behind the mailbox's own lock, so the session's poll waits and answers without the hub's lock
/// (`Hub::inbox_poll`); what changes the hub holds the hub's lock and then takes the mailbox's.
///
/// Lock order (never the other way): the hub's lock, then one session's mailbox, then the presence log
/// (`SharedLog`). A poll takes only its mailbox and then the log; the hub's lock is never taken while a mailbox or the
/// log is held.
pub struct Mailbox {
    pub(super) principal: String,
    q: Mutex<Inbox>,
    /// Rung with the mailbox's lock held when the queue grows, presence is due or the session ends: its polls wait
    /// on it, so nothing lands between a poll's look and its wait.
    pub(super) bell: Condvar,
    /// When the session was last seen (pj::mono), and when its latest poll started on the push clock (`Mailboxes`;
    /// None until it polls), as f64 bits.
    seen: AtomicU64,
    polled: AtomicU64,
}

/// What a mailbox's lock guards.
pub(super) struct Inbox {
    seq: i64,
    events: VecDeque<Queued>,
    /// The presence log's ranges taken into this session's sequence, the next log entry it takes (NEVER for a
    /// service session, which hears no presence), when its next answer may carry presence alone, and whether its
    /// waiting poll was rung for presence since it last took some.
    taken: VecDeque<Taken>,
    presence_at: u64,
    presence_due: f64,
    presence_rung: bool,
    waiters: i64,
    /// The session ended: the events its waiting polls still answer (its own and the presence it took, in seq
    /// order); a poll that comes after is refused as for a session the relay does not hold.
    ended: Option<VecDeque<Queued>>,
}

const NEVER_POLLED: u64 = u64::MAX;

impl Mailbox {
    fn new(principal: &str, presence_at: u64) -> Mailbox {
        let q = Inbox { seq: 0, events: VecDeque::new(), taken: VecDeque::new(), presence_at, presence_due: 0.0, presence_rung: false, waiters: 0, ended: None };
        Mailbox { principal: principal.to_string(), q: Mutex::new(q), bell: Condvar::new(), seen: AtomicU64::new(pj::mono().to_bits()), polled: AtomicU64::new(NEVER_POLLED) }
    }

    /// When the session was last seen (pj::mono).
    pub(super) fn seen(&self) -> f64 {
        f64::from_bits(self.seen.load(Ordering::Relaxed))
    }

    pub(super) fn touch(&self) {
        self.seen.store(pj::mono().to_bits(), Ordering::Relaxed);
    }

    /// When its latest poll started, on the push clock (None: it never polled).
    pub(super) fn polled(&self) -> Option<f64> {
        Some(self.polled.load(Ordering::Relaxed)).filter(|b| *b != NEVER_POLLED).map(f64::from_bits)
    }

    pub(super) fn interrupt(&self) {
        let _held = self.q.lock();
        self.bell.notify_all();
    }

    /// Polls waiting now.
    pub(super) fn waiters(&self) -> i64 {
        self.q.lock().waiters
    }

    pub(super) fn set_presence_at(&self, at: u64) {
        self.q.lock().presence_at = at;
    }

    /// One event for this session alone (rung at once), after the presence it has still to take, so its events keep
    /// the order one push per session gave.
    pub(super) fn put(&self, log: &SharedLog, event: &Arc<Obj>) {
        let mut q = self.q.lock();
        q.take_presence(&log.read());
        let Inbox { seq, events, .. } = &mut *q;
        push(seq, events, &self.bell, event);
    }

    /// The service's events up to `mark` were handled (PC-1 `/v1/apps/c/ack`): they go.
    pub(super) fn drop_through(&self, mark: i64) {
        let mut q = self.q.lock();
        while q.events.front().is_some_and(|e| e.seq <= mark) {
            q.events.pop_front();
        }
    }

    /// The session ended: its waiting polls answer what it holds (the presence it had still to take included).
    fn end(&self, log: &SharedLog) {
        let mut q = self.q.lock();
        let log = log.read();
        q.take_presence(&log);
        let fin = q.after(i64::MIN, &log).into();
        drop(log);
        q.taken.clear();
        q.events.clear();
        q.ended = Some(fin);
        self.bell.notify_all();
    }

    /// SC-1a round 2 (`Hub::inbox_poll`): the session's events after `after`, waiting until `deadline` (pj::mono) for
    /// one; presence alone answers once it is due. `every`: the wait between answers that carry presence alone. None
    /// when the session ended before this poll began.
    pub(super) fn poll(&self, log: &SharedLog, after: i64, wait: f64, every: f64, clock: f64, stop: &AtomicBool) -> Option<Vec<Queued>> {
        let deadline = pj::mono() + wait.max(0.0);
        let mut q = self.q.lock();
        if q.ended.is_some() {
            return None;
        }
        self.touch();
        q.waiters += 1;
        // NT-1 section 3.6: live for push while the latest poll started less than 15 s ago
        self.polled.store(clock.to_bits(), Ordering::Relaxed);
        let out = loop {
            let now = pj::mono();
            if let Some(fin) = &q.ended {
                break queued_after(fin, after);
            }
            // SC-1a: the presence it has still to take goes in once its next presence answer is due; a poll that does
            // not wait asks for everything now
            let held = log.read();
            if now >= q.presence_due || wait <= 0.0 {
                q.take_presence(&held);
            }
            let found = q.after(after, &held);
            let pending = q.presence_at < held.end();
            drop(held);
            if !found.is_empty() {
                break found;
            }
            let left = deadline - now;
            if left <= 0.0 || stop.load(Ordering::Acquire) {
                break Vec::new();
            }
            // presence waiting for its turn is looked at again when it is due
            let wait = if pending { left.min(q.presence_due - now) } else { left };
            self.bell.wait_for(&mut q, Duration::from_secs_f64(wait.max(0.001)));
        };
        q.waiters -= 1;
        if q.ended.is_none() {
            // SC-1a: alive until SESSION_TIMEOUT after this answer, not after the poll began: a poll held its full
            // wait and answered late on a busy relay must not end the session before the device can ask again
            self.touch();
            // the client holds what it asked to follow: the presence ranges up to `after` keep the log no longer
            q.acked(after);
            if !out.is_empty() {
                q.presence_due = pj::mono() + every;
            }
        }
        Some(out)
    }

    /// The ticker: ring the waiting poll when presence is due (`now`) and the log has entries it has still to take
    /// (`end`); the lowest log entry this session still needs.
    fn ring(&self, now: f64, end: u64) -> u64 {
        let mut q = self.q.lock();
        if q.waiters > 0 && !q.presence_rung && q.presence_at < end && now >= q.presence_due {
            q.presence_rung = true;
            self.bell.notify_all();
        }
        q.log_floor()
    }
}

/// SC-1a round 2: every live session's mailbox by session id, so a poll finds its own without the hub's lock; written
/// only under the hub's lock (`State::add_session`, `State::end_session`).
pub(super) struct Mailboxes {
    map: RwLock<HashMap<String, Arc<Mailbox>>>,
    /// The push clock's skew (`Push::now`; tests move it, 0 in service), shared with the push slice.
    skew: Arc<AtomicU64>,
}

impl Mailboxes {
    pub(super) fn new(skew: Arc<AtomicU64>) -> Mailboxes {
        Mailboxes { map: RwLock::new(HashMap::new()), skew }
    }

    pub(super) fn get(&self, session: &str) -> Option<Arc<Mailbox>> {
        self.map.read().get(session).cloned()
    }

    /// The push clock now (`Push::mono`).
    pub(super) fn clock(&self) -> f64 {
        pj::mono() + f64::from_bits(self.skew.load(Ordering::Relaxed))
    }

    /// How long a session waits between answers that carry presence alone (the more sessions, the longer).
    pub(super) fn presence_every(&self) -> f64 {
        (self.map.read().len() as f64 / PRESENCE_ANSWERS_PER_S).clamp(PRESENCE_EVERY_MIN, PRESENCE_EVERY_MAX)
    }
}

impl Session {
    /// A new session that hears the presence log from `log_at` (a service session hears none).
    pub(super) fn open(who: &Identity, address: &str, client: Obj, active: bool, log_at: u64) -> Session {
        Session {
            session_id: pj::token_urlsafe(12),
            who: who.clone(),
            since: pj::now(),
            mailbox: Arc::new(Mailbox::new(&who.principal, if who.is_service() { NEVER } else { log_at })),
            address: address.to_string(),
            client,
            active,
        }
    }

    /// When the session was last seen (pj::mono): its hello, its polls' starts and answers.
    pub fn seen(&self) -> f64 {
        self.mailbox.seen()
    }

    /// One event for this session alone (`Mailbox::put`).
    pub(super) fn put(&self, log: &SharedLog, event: &Arc<Obj>) {
        self.mailbox.put(log, event);
    }

    /// Tests: every event it holds now, its own and the presence it took or has to take, as a poll would answer them.
    #[cfg(test)]
    pub(super) fn heard(&self, log: &SharedLog) -> Vec<Obj> {
        let q = self.mailbox.q.lock();
        let mut copy = Inbox { seq: q.seq, events: q.events.clone(), taken: q.taken.clone(), presence_at: q.presence_at, presence_due: 0.0, presence_rung: false, waiters: 0, ended: None };
        drop(q);
        let log = log.read();
        copy.take_presence(&log);
        copy.after(i64::MIN, &log).iter().map(Queued::answer).collect()
    }

    /// Tests: its own queued events (shared with their other recipients).
    #[cfg(test)]
    pub(super) fn own_events(&self) -> VecDeque<Queued> {
        self.mailbox.q.lock().events.clone()
    }

    /// Tests: what its mailbox holds.
    #[cfg(test)]
    pub(super) fn probe(&self) -> Probe {
        let q = self.mailbox.q.lock();
        Probe { events: q.events.len(), waiters: q.waiters, taken: q.taken.len(), presence_at: q.presence_at, presence_due: q.presence_due, floor: q.log_floor() }
    }
}

/// Tests: a mailbox's counts (`Session::probe`).
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Probe {
    pub(super) events: usize,
    pub(super) waiters: i64,
    pub(super) taken: usize,
    pub(super) presence_at: u64,
    pub(super) presence_due: f64,
    pub(super) floor: u64,
}

impl Inbox {
    /// The presence log's entries after this session's cursor, into its sequence as one range.
    fn take_presence(&mut self, log: &PresenceLog) {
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

    /// Its events after `after`, its own and the presence it took, in seq order.
    fn after(&self, after: i64, log: &PresenceLog) -> Vec<Queued> {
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
    fn acked(&mut self, after: i64) {
        while self.taken.front().is_some_and(|t| t.last_seq() <= after) {
            self.taken.pop_front();
        }
    }

    /// The lowest log entry this session still needs (none once it ended: its final events are copied out).
    fn log_floor(&self) -> u64 {
        if self.ended.is_some() {
            return NEVER;
        }
        self.taken.front().map_or(self.presence_at, |t| t.from)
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
        self.mailboxes.map.write().insert(s.session_id.clone(), Arc::clone(&s.mailbox));
        self.sessions.insert(s.session_id.clone(), s);
    }

    /// SC-1a round 2: a session left the hub: its mailbox leaves the index and its waiting polls answer what it held.
    pub(super) fn close_mailbox(&mut self, s: &Session) {
        self.mailboxes.map.write().remove(&s.session_id);
        s.mailbox.end(&self.plog);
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
        let mut q = self.sessions[session].mailbox.q.lock();
        q.take_presence(&self.plog.read());
        q.seq
    }

    // ── the presence log's audience ──

    /// A `person` event (a photo set or removed) to every session that sees people, like `presence`.
    pub(super) fn tell_people(&mut self, event: Arc<Obj>) {
        self.plog.publish(event);
    }

    /// The ticker (every PRESENCE_TICK): ring each waiting poll whose session has presence to take and may answer it
    /// now; forget the log entries no session needs any more. A poll only moves its session's floor up meanwhile.
    pub(super) fn presence_ring(&mut self, now: f64) {
        let end = self.plog.end();
        let mut floor = end;
        for s in self.sessions.values() {
            floor = floor.min(s.mailbox.ring(now, end));
        }
        self.plog.trim(floor);
    }

    // ── hello's people lists ──

    /// Something hello's people lists show changed in a way no `presence` or `person` event carries: the next hello
    /// builds them again.
    pub(super) fn people_changed(&mut self) {
        self.people.gen += 1;
    }

    /// The people lists of a hello now. While no change the log does not carry happened and the last full build is
    /// younger than PEOPLE_FRESH, the last snapshot with every person the presence log named since patched in (the
    /// lists are those of this moment); else a full build. An entry keeps its version while its text stays the same,
    /// so a hello with `people_since` gets only what changed.
    pub(super) fn people_snapshot(&mut self) -> Arc<PeopleSnap> {
        let now = pj::mono();
        let end = self.plog.end();
        let prev = self.people.snap.clone();
        if let Some(s) = prev.as_ref().filter(|s| s.gen == self.people.gen && now - s.built < self.people.fresh() && s.log_at >= self.plog.first()) {
            if s.log_at == end {
                return Arc::clone(s);
            }
            let log = self.plog.read();
            let mut changed: Vec<String> = (s.log_at..end).filter_map(|n| log.get(n)).filter_map(|e| e.get("principal").and_then(Value::as_str).map(str::to_string)).collect();
            drop(log);
            changed.sort();
            changed.dedup();
            let snap = Arc::new(self.patch_people(s, &changed));
            self.people.snap = Some(Arc::clone(&snap));
            return snap;
        }
        let snap = Arc::new(self.build_people(now, prev.as_deref()));
        self.people.snap = Some(Arc::clone(&snap));
        snap
    }

    /// `p`'s row of hello's `online` (None: not online), as `online_in` makes it, from the per-person index.
    fn online_row(&self, p: &str, now_ms: i64, busy: &HashSet<String>) -> Option<Obj> {
        let mut row: Option<Obj> = None;
        let seats = self.peers_of(p).map(|x| (&x.who, x.joined, x.room.as_str())).chain(self.sessions_of(p).map(|s| (&s.who, s.since, "")));
        for (who, since, room) in seats {
            if who.is_console() || who.guest || who.connector || who.is_service() {
                continue;
            }
            match &mut row {
                None => row = Some(obj([("principal", Value::from(p)), ("name", Value::from(who.name.clone())), ("since", f(since)), ("room", Value::from(room))])),
                Some(e) => {
                    let cur = pj::num(e, "since");
                    e.insert("since".into(), f(cur.min(since)));
                }
            }
        }
        let mut e = row?;
        e.insert("devices".into(), Self::devices_value(&Self::devices_from(self.peers_of(p), self.sessions_of(p))));
        e.insert("org".into(), self.effective_org(p));
        e.insert("status".into(), self.status_of(p));
        let (presence, mobile) = self.presence_from(p, pj::now(), self.peers_of(p), self.sessions_of(p));
        e.insert("presence".into(), Value::from(presence));
        e.insert("mobile".into(), Value::Bool(mobile));
        self.pr_view_from(p, now_ms, busy.contains(p), self.peers_of(p), self.sessions_of(p)).insert_into(&mut e);
        Some(e)
    }

    /// `p`'s entry of hello's `people` (None: not in the directory), with `ver` for now.
    fn people_entry(&self, p: &str, on: Option<&Obj>, now_ms: i64, busy: &HashSet<String>, ver: u64) -> Option<Entry> {
        let e = self.directory.get(p)?.as_object();
        let name = e.map(|e| pj::s(e, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| p.to_string());
        let mut head = String::from("{\"principal\": ");
        pj::string_text(p, true, &mut head);
        head.push_str(", \"name\": ");
        pj::string_text(&name, true, &mut head);
        head.push_str(", \"last_seen\": ");
        let seen = on.is_none().then(|| pj::dumps(e.and_then(|e| e.get("last_seen")).unwrap_or(&Value::from(0))));
        let (presence, mobile) = self.presence_from(p, pj::now(), self.peers_of(p), self.sessions_of(p));
        let mut rest = obj([
            ("online", Value::Bool(on.is_some())),
            ("devices", on.and_then(|o| o.get("devices").cloned()).unwrap_or(Value::Array(Vec::new()))),
            ("org", self.effective_org(p)),
            ("status", self.status_of(p)),
            ("presence", Value::from(presence)),
            ("mobile", Value::Bool(mobile)),
        ]);
        self.pr_view_from(p, now_ms, busy.contains(p), self.peers_of(p), self.sessions_of(p)).insert_into(&mut rest);
        let text = pj::dumps(&Value::Object(rest));
        let body = format!(", {}", &text[1..text.len() - 1]);
        // meet_contact.rs: a card shows to viewers of the person's own organization, when it turned cards on
        let (card_org, card) = match self.contact_card(p, p) {
            Some(card) => {
                let mut t = String::from(", \"card\": ");
                pj::dumps_into(&card, &mut t);
                (self.effective_org_id(p), t)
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
        Some(Entry { ver, head, seen, body, card_org, card, tail })
    }

    /// The next version (entries that changed take it); SC-1a round 2: the counter is kept in
    /// `ext["people_versions"]`.
    fn next_ver(&mut self) -> u64 {
        self.people.ver += 1;
        let (ver, floor) = (self.people.ver, self.people.floor);
        let part = self.people_part();
        part.insert("ver".into(), Value::from(ver));
        part.insert("floor".into(), Value::from(floor));
        ver
    }

    /// `p`'s `entry` with the version of `old` when its text is the same, else a new one. Without `old` (the first
    /// build after a start, or a new person), the version `ext["people_versions"]` kept for `p` when its text is the
    /// one kept. SC-1a round 2: a new version is kept there with the hash of the text, so it outlives the process.
    fn keep_ver(&mut self, p: &str, mut entry: Entry, old: Option<&Arc<Entry>>) -> Arc<Entry> {
        entry.ver = match old {
            Some(o) if o.same(&entry) => o.ver,
            Some(_) => self.new_entry_ver(p, &entry.hash()),
            None => {
                let hash = entry.hash();
                match self.kept_entry_ver(p, &hash) {
                    Some(ver) => ver,
                    None => self.new_entry_ver(p, &hash),
                }
            }
        };
        Arc::new(entry)
    }

    fn new_entry_ver(&mut self, p: &str, hash: &str) -> u64 {
        let ver = self.next_ver();
        obj_mut(self.people_part(), "entries").insert(p.to_string(), Value::Array(vec![Value::from(ver), Value::from(hash)]));
        ver
    }

    /// The version `ext["people_versions"]` keeps for `p`, when it was kept with this text's hash.
    fn kept_entry_ver(&self, p: &str, hash: &str) -> Option<u64> {
        let row = self.ext.get(PEOPLE_EXT)?.get("entries")?.get(p)?.as_array()?;
        let ver = row.first()?.as_u64()?;
        (row.get(1)?.as_str()? == hash && ver <= self.people.ver).then_some(ver)
    }

    /// `p` left the people lists: its kept version goes too.
    fn forget_entry_ver(&mut self, p: &str) {
        if let Some(Value::Object(entries)) = self.ext.get_mut(PEOPLE_EXT).and_then(|x| x.get_mut("entries")) {
            entries.shift_remove(p);
        }
    }

    /// SC-1a round 2: `ext["people_versions"]`, made sound: `{boot, ver, floor, entries: {principal: [version,
    /// hash]}}` (see PeopleCache).
    pub(super) fn people_part(&mut self) -> &mut Obj {
        let sound = matches!(self.ext.get(PEOPLE_EXT), Some(Value::Object(o)) if o.get("entries").is_some_and(Value::is_object) && o.get("boot").and_then(Value::as_str) == Some(self.people.boot.as_str()));
        if !sound {
            let part = obj([("boot", Value::from(self.people.boot.clone())), ("ver", Value::from(self.people.ver)), ("floor", Value::from(self.people.floor)), ("entries", Value::Object(Obj::new()))]);
            self.ext.insert(PEOPLE_EXT.into(), Value::Object(part));
        }
        self.ext.get_mut(PEOPLE_EXT).and_then(Value::as_object_mut).expect("ext people")
    }

    /// After a load: the id, the counter and the first version of the relay that saved `ext["people_versions"]`. This
    /// relay keeps the id, answers `people_since` of the versions that relay saved (they are in the state loaded),
    /// and counts on from VER_GAP past them, so no version it hands out is one that relay handed out after its last
    /// save (those are refused: the whole lists).
    pub(super) fn people_load(&mut self) {
        let kept = self.ext.get(PEOPLE_EXT).and_then(Value::as_object).and_then(|p| {
            let boot = p.get("boot")?.as_str().filter(|b| !b.is_empty() && !b.contains('.'))?.to_string();
            let (ver, floor) = (p.get("ver")?.as_u64()?, p.get("floor")?.as_u64()?);
            p.get("entries")?.as_object()?;
            (floor <= ver && ver < u64::MAX / 2).then_some((boot, ver, floor))
        });
        let Some((boot, ver, floor)) = kept else {
            self.ext.shift_remove(PEOPLE_EXT);
            return;
        };
        // `ext` stays as loaded until this relay hands out a version of its own (`next_ver` writes its counter and
        // floor): a relay restarted before that answers the same versions this one does
        self.people.boot = boot;
        self.people.old = Some((floor, ver));
        self.people.ver = ver + VER_GAP;
        self.people.floor = self.people.ver;
    }

    fn keep_row_ver(&mut self, text: String, old: Option<&Arc<Row>>) -> Arc<Row> {
        let ver = match old {
            Some(o) if o.text == text => o.ver,
            _ => self.next_ver(),
        };
        Arc::new(Row { ver, text })
    }

    fn build_people(&mut self, built: f64, prev: Option<&PeopleSnap>) -> PeopleSnap {
        let now_ms = wall_ms();
        let busy = self.pr_meeting_people(now_ms);
        // `online` in the hub's order: each person where their first seat or session is
        let mut order: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for p in self.peers.values().map(|x| &x.who.principal).chain(self.sessions.values().map(|s| &s.who.principal)) {
            if seen.insert(p.as_str()) {
                order.push(p.clone());
            }
        }
        let rows: Vec<(String, Obj)> = order.into_iter().filter_map(|p| self.online_row(&p, now_ms, &busy).map(|r| (p, r))).collect();
        let mut online = IndexMap::new();
        for (p, row) in &rows {
            let r = self.keep_row_ver(pj::dumps(&Value::Object(row.clone())), prev.and_then(|s| s.online.get(p.as_str())));
            online.insert(Arc::from(p.as_str()), r);
        }
        let rows: HashMap<String, Obj> = rows.into_iter().collect();
        let keys: Vec<String> = self.directory.keys().cloned().collect();
        let mut people = std::collections::BTreeMap::new();
        for p in keys {
            if let Some(entry) = self.people_entry(&p, rows.get(&p), now_ms, &busy, 0) {
                let kept = self.keep_ver(&p, entry, prev.and_then(|s| s.people.get(p.as_str())));
                people.insert(Arc::from(p), kept);
            }
        }
        // the kept versions of people no longer in the lists go
        if let Some(Value::Object(entries)) = self.ext.get_mut(PEOPLE_EXT).and_then(|x| x.get_mut("entries")) {
            if entries.len() > people.len() {
                entries.retain(|p, _| people.contains_key(p.as_str()));
            }
        }
        PeopleSnap { built, gen: self.people.gen, log_at: self.plog.end(), people, online, ver: self.people.ver }
    }

    /// `prev` with the entries and online rows of `changed` made again.
    fn patch_people(&mut self, prev: &PeopleSnap, changed: &[String]) -> PeopleSnap {
        let now_ms = wall_ms();
        let busy = self.pr_meeting_people(now_ms);
        let (mut people, mut online) = (prev.people.clone(), prev.online.clone());
        for p in changed {
            let row = self.online_row(p, now_ms, &busy);
            match &row {
                Some(r) => {
                    let kept = self.keep_row_ver(pj::dumps(&Value::Object(r.clone())), online.get(p.as_str()));
                    // a row already there keeps its place, a new one goes last
                    match online.get_mut(p.as_str()) {
                        Some(slot) => *slot = kept,
                        None => {
                            online.insert(Arc::from(p.as_str()), kept);
                        }
                    }
                }
                None => {
                    online.shift_remove(p.as_str());
                }
            }
            match self.people_entry(p, row.as_ref(), now_ms, &busy, 0) {
                Some(entry) => {
                    let kept = self.keep_ver(p, entry, people.get(p.as_str()));
                    match people.get_mut(p.as_str()) {
                        Some(slot) => *slot = kept,
                        None => {
                            people.insert(Arc::from(p.as_str()), kept);
                        }
                    }
                }
                None => {
                    if people.remove(p.as_str()).is_some() {
                        self.forget_entry_ver(p);
                    }
                }
            }
        }
        PeopleSnap { built: prev.built, gen: prev.gen, log_at: self.plog.end(), people, online, ver: self.people.ver }
    }
}

/// hello's people lists: the last snapshot, the version counter and this process's id in `people_version`.
/// SC-1a round 2: the id, counter and versions are kept in `ext["people_versions"]` (State::people_part), so a relay
/// started from the saved state answers `people_since` of the relay before it.
pub(super) struct PeopleCache {
    snap: Option<Arc<PeopleSnap>>,
    gen: u64,
    ver: u64,
    boot: String,
    /// The first version this process hands out (0, or VER_GAP past the counter of the state it loaded).
    floor: u64,
    /// The versions of the relay whose state was loaded that this one answers: from that relay's own floor to its
    /// counter at its last save (None: none loaded).
    old: Option<(u64, u64)>,
    /// How long a full build serves (None: PEOPLE_FRESH; unit tests build per hello unless they set it).
    pub(super) fresh: Option<f64>,
}

impl Default for PeopleCache {
    fn default() -> PeopleCache {
        PeopleCache { snap: None, gen: 0, ver: 0, boot: pj::token_hex(4), floor: 0, old: None, fresh: None }
    }
}

impl PeopleCache {
    fn fresh(&self) -> f64 {
        self.fresh.unwrap_or(if cfg!(test) { 0.0 } else { PEOPLE_FRESH })
    }

    /// `people_version` for a viewer of organization `org`: this process, the version, the organization.
    pub(super) fn version_for(&self, snap: &PeopleSnap, org: &str) -> String {
        format!("{}.{}.{}", self.boot, snap.ver, &crate::codec::sha256_hex(org.as_bytes())[..8])
    }

    /// The version a `people_since` names, when it is this relay's and organization's, not ahead, and one this
    /// process handed out or the relay whose state it loaded saved (SC-1a round 2).
    pub(super) fn since(&self, snap: &PeopleSnap, org: &str, people_since: &str) -> Option<u64> {
        let mine = self.version_for(snap, org);
        let (boot, rest) = people_since.split_once('.')?;
        let (n, tag) = rest.split_once('.')?;
        let n: u64 = n.parse().ok()?;
        let known = n >= self.floor || self.old.is_some_and(|(lo, hi)| (lo..=hi).contains(&n));
        (boot == self.boot && mine.ends_with(&format!(".{tag}")) && n <= snap.ver && known).then_some(n)
    }
}

/// One person of hello's `people` as text: `head` then the `last_seen` (None: online, the hello's time), `body`,
/// the contact card for viewers of `card_org`, and `tail` (the photo and the closing brace); `ver`: when it last
/// changed.
struct Entry {
    ver: u64,
    head: String,
    seen: Option<String>,
    body: String,
    card_org: String,
    card: String,
    tail: String,
}

impl Entry {
    fn same(&self, o: &Entry) -> bool {
        (&self.head, &self.seen, &self.body, &self.card_org, &self.card, &self.tail) == (&o.head, &o.seen, &o.body, &o.card_org, &o.card, &o.tail)
    }

    /// SC-1a round 2: what `same` compares, as the first 16 hex of its sha256 (kept in `ext["people_versions"]`).
    fn hash(&self) -> String {
        let seen = self.seen.as_deref().map_or_else(|| "\u{0}".to_string(), |s| format!("\u{1}{s}"));
        let text = [self.head.as_str(), seen.as_str(), &self.body, &self.card_org, &self.card, &self.tail].join("\u{0}");
        crate::codec::sha256_hex(text.as_bytes())[..16].to_string()
    }
}

/// One row of hello's `online` as text and when it last changed.
struct Row {
    ver: u64,
    text: String,
}

pub struct PeopleSnap {
    built: f64,
    gen: u64,
    /// The presence log's end when it was made: a session opened with it hears every change after.
    log_at: u64,
    /// SC-1a round 2: keyed by shared names, so a hello that patches the lists copies pointers, not every name (a
    /// sign-in burst patched them once per hello, under the hub's lock).
    people: std::collections::BTreeMap<Arc<str>, Arc<Entry>>,
    /// principal -> its row, in the hub's order.
    online: IndexMap<Arc<str>, Arc<Row>>,
    ver: u64,
}

impl PeopleSnap {
    pub(super) fn log_at(&self) -> u64 {
        self.log_at
    }

    /// `people` as `viewer` (of organization `org`, "" for none) sees it at `now` (wall seconds): everyone but them,
    /// or only who changed after `since`.
    fn people_text(&self, viewer: &str, org: &str, now: f64, since: Option<u64>) -> String {
        let now_text = pj::dumps(&f(now));
        let mut out = String::with_capacity(if since.is_some() { 1024 } else { self.people.len() * 400 });
        out.push('[');
        for (_, e) in self.people.iter().filter(|(p, e)| &***p != viewer && since.is_none_or(|s| e.ver > s)) {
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

    /// `online`, or only the rows that changed after `since`.
    fn online_text(&self, since: Option<u64>) -> String {
        let mut out = String::from("[");
        for r in self.online.values().filter(|r| since.is_none_or(|s| r.ver > s)) {
            if out.len() > 1 {
                out.push_str(", ");
            }
            out.push_str(&r.text);
        }
        out.push(']');
        out
    }
}

static HELLO_INFLIGHT: Mutex<usize> = Mutex::new(0);
static HELLO_FREED: Condvar = Condvar::new();

/// Room for one hello answer of `bytes` among those being written (HELLO_BYTES_MAX in all, one at least); freed when
/// dropped, once the answer is on its way. A full answer at 10,000 people is about 6 MB, and the relay holds it twice
/// while TLS writes it, so a sign-in burst would otherwise hold gigabytes.
pub struct HelloPermit(usize);

pub fn hello_permit(bytes: usize) -> HelloPermit {
    let mut n = HELLO_INFLIGHT.lock();
    while *n > 0 && *n + bytes > HELLO_BYTES_MAX {
        HELLO_FREED.wait_for(&mut n, Duration::from_secs(1));
    }
    *n += bytes;
    HelloPermit(bytes)
}

impl Drop for HelloPermit {
    fn drop(&mut self) {
        *HELLO_INFLIGHT.lock() -= self.0;
        HELLO_FREED.notify_all();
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
    since: Option<u64>,
}

impl Hello {
    pub(super) fn new(reply: Obj, snap: Option<(Arc<PeopleSnap>, String, String, f64, Option<u64>)>) -> Hello {
        Hello { reply, lists: snap.map(|(snap, viewer, org, now, since)| HelloLists { snap, viewer, org, now, since }) }
    }

    /// The bytes the answer's text will take, about (for the relay's bound on answers being written).
    pub fn size_hint(&self) -> usize {
        self.lists.as_ref().map_or(4096, |l| match l.since {
            Some(s) => 4096 + 400 * l.snap.people.values().filter(|e| e.ver > s).count(),
            None => 4096 + 400 * (l.snap.people.len() + l.snap.online.len()),
        })
    }

    /// The answer's JSON text (json.dumps form).
    pub fn text(&self) -> String {
        let mut out = String::new();
        match &self.lists {
            Some(l) => {
                let people = l.snap.people_text(&l.viewer, &l.org, l.now, l.since);
                let online = l.snap.online_text(l.since);
                out.reserve(people.len() + online.len() + 4096);
                pj::dumps_with_raw(&self.reply, &[("online", &online), ("people", &people)], &mut out);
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
        while h.st.lock().sessions[session].probe().waiters != 1 {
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
        // Far longer than the burst takes on a busy machine: a poll that gives up by itself answers with no ring.
        const WAIT: f64 = 600.0;
        let began = pj::mono();
        let poll = {
            let (h, ann, sa) = (h.clone(), ann.clone(), sa.clone());
            std::thread::spawn(move || h.inbox(&sa, &ann, after, WAIT).unwrap())
        };
        parked(&h, &sa);
        let start = h.st.lock().plog.end();
        for i in 0..200 {
            h.hello(&person(i), "", &Obj::new()).unwrap();
        }
        {
            let st = h.st.lock();
            assert_eq!(st.plog.end() - start, 200, "one log entry per sign-in");
            assert_eq!(st.sessions[&sa].probe().events, 0, "nothing copied into another session's queue");
            assert_eq!(st.sessions[&sa].probe().waiters, 1);
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(!poll.is_finished(), "no sign-in woke the poll");
        let rung = pj::mono();
        h.st.lock().presence_ring(rung);
        let got = poll.join().unwrap();
        assert!(pj::mono() - began < WAIT, "the ring woke it, not the end of its wait");
        let events = got["events"].as_array().unwrap();
        assert_eq!(events.len(), 200);
        for (i, e) in events.iter().enumerate() {
            assert_eq!((&e["type"], &e["principal"], &e["seq"]), (&json!("presence"), &json!(format!("p{i:04}@x")), &json!(after + 1 + i as i64)));
        }
        // its next presence answer is due a whole wait after this one, not at once: until then a ring leaves the next
        // poll waiting (compared with the ring, as a busy machine can be past that moment by now)
        let st = h.st.lock();
        assert!(st.sessions[&sa].probe().presence_due >= rung + PRESENCE_EVERY_MIN);
        assert!(st.mailboxes.presence_every() >= PRESENCE_EVERY_MIN);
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
        assert_eq!(st.sessions[&sa].probe().taken, 0);
        assert_eq!(st.plog.first(), st.sessions.values().map(|s| s.probe().floor).min().unwrap());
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
        assert_eq!(entry(&hello, "cy@x")["status"]["state"], json!("busy"), "the shared lists are patched with the status");
        let sb = sid(&hello);
        let heard = {
            let st = h.st.lock();
            st.sessions[&sb].heard(&st.plog)
        };
        assert!(heard.iter().all(|e| e["principal"] != json!("cy@x")), "the lists already hold cy's change: no event repeats it");
        // a rename: no event carries it, so the next hello's lists are made again
        h.hello(&Identity { name: "Cy Renamed".into(), ..cy.clone() }, "", &Obj::new()).unwrap();
        let again = h.hello(&who("dee@x", "dddddddddddddddd"), "", &Obj::new()).unwrap();
        assert_eq!(entry(&again, "cy@x")["name"], json!("Cy Renamed"));
        assert_eq!(entry(&again, "cy@x")["status"]["state"], json!("busy"));
        // the answer's text is what dumps writes for its value
        let text = h.hello_open(&who("eve@x", "eeeeeeeeeeeeeeee"), "", &Obj::new(), true, "", "").unwrap().text();
        assert_eq!(text, pj::dumps(&serde_json::from_str::<Value>(&text).unwrap()));
    }

    /// The shared lists are those of this moment (patched with every person the log named), and `people_since`
    /// answers only who changed since that version; a version of another process or organization gets everything.
    #[test]
    fn people_since_answers_only_what_changed() {
        let h = hub();
        h.st.lock().people.fresh = Some(60.0);
        let (ann, ben, cy) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"));
        h.hello(&ann, "", &Obj::new()).unwrap();
        let sb = sid(&h.hello(&ben, "", &Obj::new()).unwrap());
        h.set_status(&sb, &ben, Some(&json!("busy")), Some(&json!("In a review")), None).unwrap();
        // the conformance case: a hello right after sees ben online with his status (no stale shared list)
        let first = h.hello(&ann, "", &Obj::new()).unwrap();
        let row = |hello: &Obj, list: &str, p: &str| hello[list].as_array().unwrap().iter().find(|e| e["principal"] == json!(p)).cloned();
        assert_eq!(row(&first, "online", "ben@x").unwrap()["status"]["state"], json!("busy"));
        assert_eq!(row(&first, "people", "ben@x").unwrap()["status"]["state"], json!("busy"));
        assert!(first.get("people_delta").is_none());
        let version = first["people_version"].as_str().unwrap().to_string();
        // cy signs in: a delta from that version names cy only
        h.hello(&cy, "", &Obj::new()).unwrap();
        let delta = h.hello_open(&ann, "", &Obj::new(), true, "", &version).unwrap().value();
        assert_eq!(delta["people_delta"], json!(true));
        let names = |hello: &Obj, list: &str| hello[list].as_array().unwrap().iter().map(|e| e["principal"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&delta, "people"), ["cy@x"]);
        assert!(names(&delta, "online").contains(&"cy@x".to_string()) && !names(&delta, "online").contains(&"ben@x".to_string()));
        assert_ne!(delta["people_version"], json!(version));
        // ben goes: his entry changes (offline) and his online row is no longer there
        h.bye(&sb, &ben).unwrap();
        let gone = h.hello_open(&ann, "", &Obj::new(), true, "", delta["people_version"].as_str().unwrap()).unwrap().value();
        assert_eq!(names(&gone, "people"), ["ben@x"]);
        assert_eq!(row(&gone, "people", "ben@x").unwrap()["online"], json!(false));
        assert!(!names(&gone, "online").contains(&"ben@x".to_string()));
        // another process's or organization's version, or one ahead: the whole lists
        for other in ["ffffffff.1.00000000", "junk", &format!("{}.999999.{}", version.split('.').next().unwrap(), version.rsplit('.').next().unwrap())] {
            let full = h.hello_open(&ann, "", &Obj::new(), true, "", other).unwrap().value();
            assert!(full.get("people_delta").is_none(), "{other}");
            assert_eq!(names(&full, "people"), ["ben@x", "cy@x"], "{other}");
        }
    }

    /// SC-1a round 2: a relay started from the saved state answers `people_since` of the relay before it with a
    /// delta (who changed: the people that were online are not now); a version that relay handed out after its last
    /// save is refused (the whole lists).
    #[test]
    fn people_since_outlives_a_restart() {
        let dir = std::env::temp_dir().join(format!("meet-people-ver-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let start = || Hub::new(Some(dir.clone()), &[], 1e9, 1e9, 1e9, None, Arc::new(LinkStats::new()));
        let (ann, ben, cy, dee) = (who("ann@x", "aaaaaaaaaaaaaaaa"), who("ben@x", "bbbbbbbbbbbbbbbb"), who("cy@x", "cccccccccccccccc"), who("dee@x", "dddddddddddddddd"));
        let names = |hello: &Obj, list: &str| hello[list].as_array().unwrap().iter().map(|e| e["principal"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let h = start();
        let sd = sid(&h.hello(&dee, "", &Obj::new()).unwrap());
        h.bye(&sd, &dee).unwrap();
        h.hello(&ben, "", &Obj::new()).unwrap();
        h.hello(&cy, "", &Obj::new()).unwrap();
        let held = h.hello(&ann, "", &Obj::new()).unwrap();
        let version = held["people_version"].as_str().unwrap().to_string();
        h.quiesce();
        h.close().unwrap();
        // a version handed out after the last save
        let (boot, rest) = version.split_once('.').unwrap();
        let (n, tag) = rest.split_once('.').unwrap();
        let unsaved = format!("{boot}.{}.{tag}", n.parse::<u64>().unwrap() + 1);
        drop(h);
        let h = start();
        let delta = h.hello_open(&ann, "", &Obj::new(), true, "", &version).unwrap().value();
        assert_eq!(delta["people_delta"], json!(true), "{delta:?}");
        assert_eq!(names(&delta, "people"), ["ben@x", "cy@x"], "dee was offline and still is");
        assert!(delta["people"].as_array().unwrap().iter().all(|e| e["online"] == json!(false)));
        assert!(delta["people_version"].as_str().unwrap().starts_with(&format!("{boot}.")), "the same relay id");
        let full = h.hello_open(&ann, "", &Obj::new(), true, "", &unsaved).unwrap().value();
        assert!(full.get("people_delta").is_none());
        assert_eq!(names(&full, "people"), ["ben@x", "cy@x", "dee@x"]);
        // the new relay's own versions answer as before
        let now = h.hello(&ann, "", &Obj::new()).unwrap()["people_version"].as_str().unwrap().to_string();
        h.hello(&ben, "", &Obj::new()).unwrap();
        let next = h.hello_open(&ann, "", &Obj::new(), true, "", &now).unwrap().value();
        assert_eq!(names(&next, "people"), ["ben@x"]);
        drop(h);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The bytes of hello answers being written are bounded: a permit waits while others hold the room.
    #[test]
    fn hello_answers_being_written_share_a_bounded_room() {
        let big = hello_permit(HELLO_BYTES_MAX - 10);
        let waiter = std::thread::spawn(|| {
            let t = pj::mono();
            drop(hello_permit(100));
            pj::mono() - t
        });
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waiter.is_finished(), "no room while the first holds it");
        drop(big);
        assert!(waiter.join().unwrap() >= 0.25);
        // one answer larger than the whole room still goes, alone
        drop(hello_permit(HELLO_BYTES_MAX * 2));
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
        assert_eq!(st.sessions[&sc].probe().presence_at, NEVER);
        assert!(st.sessions[&sc].heard(&st.plog).is_empty());
        // everyone else took and acknowledged everything: the log empties
        for s in st.sessions.values().filter(|s| s.session_id != sc) {
            let mut q = s.mailbox.q.lock();
            q.take_presence(&st.plog.read());
            q.acked(i64::MAX);
        }
        st.presence_ring(pj::mono());
        assert_eq!(st.plog.first(), st.plog.end(), "nobody needs the log any more");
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
