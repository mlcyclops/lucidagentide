// SE-1 (MeetingHubaddon docs/support/contract.md 7; workspace ADR-0345): Meeting Hub support tickets kept by the
// org's relay for its Lucid Meet Admin Console. The Hub's built-in support engineer helps the person first; when the
// case needs a person, the Hub files it here with its device certificate (`POST /v1/support/tickets`), and reads the
// admins' answers on its own tickets (`GET /v1/support/tickets`). The console's Support page (`meet/support`, Admin;
// through the fleet proxy as every `meet/*` route) lists the tickets, answers and closes them.
//
// The record is API-1e 2.1 in small (docs/api/contract-r7-1e.md): plain text only, the person's own words, which the
// Hub's engineer redacted and the person read before sending; never chat or meeting content. One file per relay state
// folder, `support-tickets.json`, owner-only. Limits: 20 open tickets per person, 30 filings an hour per person,
// 200 messages and 20,000 characters per message, 1000 tickets kept (closed ones first out, and every closed ticket
// after 90 days). A full queue with no closed tickets accepts replies but not new cases. Open and answered
// cases stay on this node until closed. Tickets are not in the cluster replication set.

use crate::console::{ApiError, SectionAnswer, SectionCall};
use crate::meet::{self as m, Identity, Relay, E, R};
use crate::meet_json::{self as pj, obj, Obj};
use crate::store::write_private;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SUPPORT_FILE: &str = "support-tickets.json";
const TITLE_MAX: usize = 200;
const TEXT_MAX: usize = 20_000;
const VERSION_MAX: usize = 40;
const OPEN_PER_PERSON: usize = 20;
const FILED_PER_HOUR: usize = 30;
const MESSAGES_MAX: usize = 200;
const KEPT_MAX: usize = 1000;
const LIST_MAX: usize = 200;
const HOUR_MS: i64 = 3_600_000;
const KEEP_CLOSED_MS: i64 = 90 * 24 * HOUR_MS;
pub const STATES: [&str; 3] = ["open", "answered", "closed"];

const NO_TICKET: &str = "There is no such ticket.";
const NOT_A_PERSON: &str = "Only a person's own device files support tickets.";

type TicketResult<T> = Result<T, (u16, String)>;

fn unreadable() -> (u16, String) {
    (503, "Support tickets are unavailable. The relay cannot read the ticket store.".into())
}

fn write_failed() -> (u16, String) {
    (500, "The relay could not save the support ticket store.".into())
}

/// The tickets of one relay state folder. Never treat a lost or unreadable store as a first run.
#[derive(Default)]
pub struct Store {
    path: Option<PathBuf>,
    seen_file: bool,
    loaded: Option<[u8; 32]>,
    tickets: Vec<Obj>,
}

static STORES: std::sync::LazyLock<Mutex<HashMap<Option<PathBuf>, Arc<Mutex<Store>>>>> = std::sync::LazyLock::new(Default::default);

fn store_at(path: Option<PathBuf>) -> Arc<Mutex<Store>> {
    STORES.lock().entry(path).or_insert_with_key(|p| Arc::new(Mutex::new(Store::at(p.clone())))).clone()
}

/// The store of this relay's state folder (shared by the main port's device routes and its console section).
pub fn store(relay: &Relay) -> Arc<Mutex<Store>> {
    store_at(m::state_file(&relay.settings, SUPPORT_FILE))
}

fn now_ms() -> i64 {
    (pj::now() * 1000.0) as i64
}

fn s<'a>(o: &'a Obj, k: &str) -> &'a str {
    o.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn i(o: &Obj, k: &str) -> i64 {
    o.get(k).and_then(Value::as_i64).unwrap_or_default()
}

fn case_ok(c: &str) -> bool {
    c.len() == 14 && c.starts_with("c_") && c[2..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ticket_id_ok(c: &str) -> bool {
    c.len() == 18 && c.starts_with("q_") && c[2..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Plain text of 1 to `max` characters (counted as chars), trimmed; `one_line` refuses line breaks.
fn text<'a>(v: Option<&'a Value>, what: &str, max: usize, one_line: bool) -> Result<&'a str, String> {
    let t = v.and_then(Value::as_str).map(str::trim).unwrap_or_default();
    if t.is_empty() {
        return Err(format!("{what} is required."));
    }
    if t.chars().count() > max {
        return Err(format!("{what} is at most {max} characters."));
    }
    if t.chars().any(|c| c.is_control() && c != '\n' && c != '\t') || (one_line && t.contains('\n')) {
        return Err(format!("{what} is plain text{}.", if one_line { " on one line" } else { "" }));
    }
    Ok(t)
}

fn message(seq: usize, by: &str, who: &str, txt: &str, t: i64) -> Value {
    json!({"seq": seq, "ts": t, "by": by, "who": who, "text": txt})
}

/// A principal may be reassigned. The existing v1 device field is the filing certificate's serial, not a label
/// or the device id supplied in a CSR. A different certificate does not inherit access by sharing the address.
fn owned_by(x: &Obj, principal: &str, serial: &str) -> bool {
    !serial.is_empty() && s(x, "principal") == principal && s(x, "device") == serial
}

fn valid_ticket(x: &Obj) -> bool {
    let Some(messages) = x.get("messages").and_then(Value::as_array) else { return false };
    let stamp = |o: &Obj, k: &str| o.get(k).and_then(Value::as_i64).is_some_and(|n| n >= 0);
    ticket_id_ok(s(x, "id"))
        && s(x, "product") == "meeting-hub"
        && case_ok(s(x, "case"))
        && !s(x, "principal").is_empty()
        && !s(x, "device").is_empty()
        && x.get("name").is_some_and(Value::is_string)
        && text(x.get("title"), "title", TITLE_MAX, true).is_ok()
        && (x.get("version").and_then(Value::as_str) == Some("") || text(x.get("version"), "version", VERSION_MAX, true).is_ok())
        && STATES.contains(&s(x, "state"))
        && stamp(x, "created") && stamp(x, "updated")
        && (1..=MESSAGES_MAX).contains(&messages.len())
        && messages.iter().enumerate().all(|(n, msg)| {
            let Some(msg) = msg.as_object() else { return false };
            i(msg, "seq") == (n + 1) as i64 && stamp(msg, "ts") && text(msg.get("text"), "text", TEXT_MAX, false).is_ok()
                && match s(msg, "by") {
                    "member" => s(msg, "who") == s(x, "principal"),
                    "admin" => n > 0 && !s(msg, "who").is_empty(),
                    _ => false,
                }
        })
}

/// Reject the whole file rather than silently dropping malformed rows on the next save.
fn decode(raw: &[u8]) -> Option<Vec<Obj>> {
    let mut doc: Obj = serde_json::from_slice(raw).ok()?;
    if doc.len() != 2 || doc.get("v")?.as_u64()? != 1 {
        return None;
    }
    let Value::Array(rows) = doc.remove("tickets")? else { return None };
    if rows.len() > KEPT_MAX {
        return None;
    }
    let mut tickets = Vec::with_capacity(rows.len());
    for row in rows {
        let Value::Object(x) = row else { return None };
        if !valid_ticket(&x) {
            return None;
        }
        tickets.push(x);
    }
    let mut ids = HashSet::with_capacity(tickets.len());
    if tickets.iter().any(|x| !ids.insert(s(x, "id"))) {
        return None;
    }
    Some(tickets)
}

impl Store {
    pub fn at(path: Option<PathBuf>) -> Store {
        Store { path, ..Self::default() }
    }

    /// A content-free, node-local witness distinguishes a missing store after restart from a first filing.
    /// Keep the ticket file itself compatible with v1 readers. Never repair an unreadable store in place.
    fn remember(path: &Path) -> TicketResult<()> {
        let marker = path.with_extension("initialized");
        match std::fs::symlink_metadata(&marker) {
            Ok(meta) if meta.is_file() => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => write_private(&marker, b"1\n").map_err(|_| write_failed()),
            _ => Err(unreadable()),
        }
    }

    /// Check even a warm cache against the file. An operator can restore it without restarting the relay.
    fn load(&mut self, t: i64) -> TicketResult<()> {
        if let Some(path) = self.path.as_deref() {
            match std::fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.seen_file => {
                    if path.parent().is_some_and(Path::is_dir)
                        && std::fs::symlink_metadata(path.with_extension("initialized")).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    {
                        return Ok(());
                    }
                    return Err(unreadable());
                }
                Ok(meta) if meta.is_file() => {
                    if !self.seen_file {
                        Self::remember(path)?;
                        self.seen_file = true;
                    }
                }
                _ => return Err(unreadable()),
            }
            let raw = std::fs::read(path).map_err(|_| unreadable())?;
            let digest = crate::codec::sha256(&raw);
            if self.loaded != Some(digest) {
                self.tickets = decode(&raw).ok_or_else(unreadable)?;
                self.loaded = Some(digest);
            }
        }
        let before = self.tickets.len();
        self.tickets.retain(|x| s(x, "state") != "closed" || t.saturating_sub(i(x, "updated")) < KEEP_CLOSED_MS);
        if self.tickets.len() != before {
            self.save()?;
        }
        Ok(())
    }

    fn save(&mut self) -> TicketResult<()> {
        let Some(path) = self.path.as_deref() else { return Ok(()) };
        // Serialize directly from the borrowed rows. Never publish a failed update from the parsed cache.
        self.loaded = None;
        let mut raw = b"{\"v\":1,\"tickets\":".to_vec();
        serde_json::to_writer(&mut raw, &self.tickets).map_err(|_| write_failed())?;
        raw.extend_from_slice(b"}\n");
        // Establish an empty, recoverable store and its witness before committing the first ticket.
        // A failed witness write must never leave an unacknowledged ticket behind.
        let result = (|| {
            if !self.seen_file {
                write_private(path, b"{\"v\":1,\"tickets\":[]}\n").map_err(|_| write_failed())?;
                Self::remember(path)?;
                self.seen_file = true;
            }
            write_private(path, &raw).map_err(|_| write_failed())
        })();
        if let Err(e) = result {
            self.tickets.clear();
            return Err(e);
        }
        self.loaded = Some(crate::codec::sha256(&raw));
        Ok(())
    }

    /// A person's filing: a new ticket, or, for a case they filed before and did not see closed, its text added to
    /// that ticket (which reopens it). `{ok, id, appended}`.
    pub fn file(&mut self, principal: &str, name: &str, device: &str, b: &Obj, t: i64) -> Result<Obj, (u16, String)> {
        let bad = |w: String| (400u16, w);
        let case = b.get("case").and_then(Value::as_str).filter(|c| case_ok(c)).ok_or_else(|| bad("case is a support case id (c_ and 12 hex digits).".into()))?;
        let title = text(b.get("title"), "title", TITLE_MAX, true).map_err(bad)?;
        let body = text(b.get("body"), "body", TEXT_MAX, false).map_err(bad)?;
        let version = match b.get("version") {
            None | Some(Value::Null) => "",
            v => text(v, "version", VERSION_MAX, true).map_err(bad)?,
        };
        self.load(t)?;
        // Quotas remain per principal across all devices; access to the contents does not.
        let mine = |x: &&Obj| s(x, "principal") == principal;
        let recent = self
            .tickets
            .iter()
            .filter(mine)
            .flat_map(|x| x.get("messages").and_then(Value::as_array).into_iter().flatten())
            .filter(|msg| msg.get("by").and_then(Value::as_str) == Some("member") && t.saturating_sub(msg.get("ts").and_then(Value::as_i64).unwrap_or_default()) < HOUR_MS)
            .take(FILED_PER_HOUR)
            .count();
        if recent >= FILED_PER_HOUR {
            return Err((429, "Too many support filings in the last hour. Try again later.".into()));
        }
        if let Some(x) = self.tickets.iter_mut().find(|x| owned_by(x, principal, device) && s(x, "case") == case && s(x, "state") != "closed") {
            let msgs = x.get_mut("messages").and_then(Value::as_array_mut).ok_or_else(unreadable)?;
            if msgs.len() >= MESSAGES_MAX {
                return Err((409, "This ticket is full. Close it and open a new case.".into()));
            }
            let seq = msgs.len() + 1;
            msgs.push(message(seq, "member", principal, body, t));
            x.insert("state".into(), Value::from("open"));
            x.insert("updated".into(), Value::from(t));
            let id = s(x, "id").to_string();
            self.save()?;
            return Ok(obj([("ok", Value::Bool(true)), ("id", Value::from(id)), ("appended", Value::Bool(true))]));
        }
        if self.tickets.iter().filter(mine).filter(|x| s(x, "state") != "closed").count() >= OPEN_PER_PERSON {
            return Err((409, format!("You already have {OPEN_PER_PERSON} open support tickets. Wait for answers, or close some.")));
        }
        // Appends above need no new slot. Never displace an unresolved case for another filing.
        if self.tickets.len() == KEPT_MAX {
            let oldest = self.tickets.iter().enumerate()
                .filter(|(_, x)| s(x, "state") == "closed")
                .min_by_key(|(_, x)| i(x, "updated"));
            let Some((index, _)) = oldest else {
                return Err((409, "The support queue is full. Ask an administrator to close resolved tickets, then try again.".into()));
            };
            self.tickets.remove(index);
        }
        let id = format!("q_{}", pj::token_hex(8));
        let mut x = Obj::new();
        for (k, v) in [
            ("id", Value::from(id.as_str())),
            ("product", Value::from("meeting-hub")),
            ("principal", Value::from(principal)),
            ("name", Value::from(name)),
            ("device", Value::from(device)),
            ("case", Value::from(case)),
            ("title", Value::from(title)),
            ("version", Value::from(version)),
            ("state", Value::from("open")),
            ("created", Value::from(t)),
            ("updated", Value::from(t)),
            ("messages", Value::Array(vec![message(1, "member", principal, body, t)])),
        ] {
            x.insert(k.into(), v);
        }
        self.tickets.push(x);
        self.save()?;
        Ok(obj([("ok", Value::Bool(true)), ("id", Value::from(id)), ("appended", Value::Bool(false))]))
    }

    /// The filing certificate's tickets (one case's when `case` is set), newest first, with every message.
    pub fn mine(&mut self, principal: &str, serial: &str, case: &str, t: i64) -> TicketResult<Obj> {
        self.load(t)?;
        let mut list: Vec<Value> = self
            .tickets
            .iter()
            .filter(|x| owned_by(x, principal, serial) && (case.is_empty() || s(x, "case") == case))
            .map(|x| Value::Object(x.clone()))
            .collect();
        list.sort_by_key(|x| -x.get("updated").and_then(Value::as_i64).unwrap_or_default());
        Ok(obj([("ok", Value::Bool(true)), ("tickets", Value::Array(list))]))
    }

    /// The console's list: `state` one of STATES or "all" (default: open and answered), newest first, at most 200.
    #[cfg(test)]
    fn list(&mut self, state: &str, t: i64) -> TicketResult<Value> {
        self.page(state, 0, t)
    }

    fn page(&mut self, state: &str, offset: usize, t: i64) -> TicketResult<Value> {
        if !state.is_empty() && state != "all" && !STATES.contains(&state) {
            return Err((400, "state is open, answered, closed or all.".into()));
        }
        self.load(t)?;
        let mut list: Vec<&Obj> = self
            .tickets
            .iter()
            .filter(|x| match state {
                "" => s(x, "state") != "closed",
                "all" => true,
                st => s(x, "state") == st,
            })
            .collect();
        list.sort_by_key(|x| -i(x, "updated"));
        let (open, answered) = self.outstanding();
        let total = list.len();
        // Closing the last item on a page can move the end of the list back one page.
        let start = offset.min(total.saturating_sub(1) / LIST_MAX * LIST_MAX);
        let end = (start + LIST_MAX).min(total);
        Ok(json!({"ok": true, "open": open, "answered": answered, "total": total, "offset": start, "limit": LIST_MAX, "tickets": &list[start..end]}))
    }

    fn outstanding(&self) -> (usize, usize) {
        let mut open = 0;
        let mut answered = 0;
        for ticket in &self.tickets {
            match s(ticket, "state") {
                "open" => open += 1,
                "answered" => answered += 1,
                _ => {}
            }
        }
        (open, answered)
    }

    /// Tickets waiting for an admin (state open).
    pub fn waiting(&mut self, t: i64) -> TicketResult<usize> {
        self.load(t)?;
        Ok(self.tickets.iter().filter(|x| s(x, "state") == "open").count())
    }

    /// An admin's answer: the ticket turns `answered` (the person's next filing on the case reopens it).
    pub fn answer(&mut self, id: &str, admin: &str, body: Option<&Value>, t: i64) -> Result<(), (u16, String)> {
        self.load(t)?;
        let txt = text(body, "text", TEXT_MAX, false).map_err(|w| (400u16, w))?;
        let x = self.tickets.iter_mut().find(|x| s(x, "id") == id).ok_or_else(|| (404u16, NO_TICKET.to_string()))?;
        if s(x, "state") == "closed" {
            return Err((409, "This ticket is closed.".into()));
        }
        let msgs = x.get_mut("messages").and_then(Value::as_array_mut).ok_or_else(unreadable)?;
        if msgs.len() >= MESSAGES_MAX {
            return Err((409, "This ticket is full.".into()));
        }
        let seq = msgs.len() + 1;
        msgs.push(message(seq, "admin", admin, txt, t));
        x.insert("state".into(), Value::from("answered"));
        x.insert("updated".into(), Value::from(t));
        self.save()
    }

    /// An admin closes the ticket (the person sees it closed; a new filing on the case starts a new ticket).
    pub fn close(&mut self, id: &str, admin: &str, t: i64) -> Result<(), (u16, String)> {
        self.load(t)?;
        let x = self.tickets.iter_mut().find(|x| s(x, "id") == id).ok_or_else(|| (404u16, NO_TICKET.to_string()))?;
        if s(x, "state") == "closed" {
            return Err((409, "This ticket is already closed.".into()));
        }
        x.insert("state".into(), Value::from("closed"));
        x.insert("updated".into(), Value::from(t));
        x.insert("closed_by".into(), Value::from(admin));
        self.save()
    }
}

fn meet_e((code, words): (u16, String)) -> E {
    match code {
        400 => E::Bad(words),
        404 => E::NotFound(words),
        409 => E::Conflict(words),
        429 => E::Busy(words, 3600),
        503 => E::Status(503, words, false),
        _ => E::Internal(words),
    }
}

fn console_e((code, words): (u16, String)) -> ApiError {
    match code {
        400 => ApiError::with("invalid", words),
        404 => ApiError::with("not-found", words),
        409 => ApiError::with("conflict", words),
        503 => ApiError::with("state-unreadable", words),
        _ => ApiError::with("write-failed", words),
    }
}

/// A person's own device: never a guest, a seed, a connector, an app, an archive or a sign-in service.
fn person(who: &Identity) -> R<()> {
    if who.guest || who.seed || who.connector || who.principal.is_empty() || who.serial.is_empty() || !(who.kind.is_empty() || who.kind == "person") {
        return Err(E::Forbidden(NOT_A_PERSON.into()));
    }
    Ok(())
}

// ── the main port (device certificate) ─────────────────────────────────────────────────────────────────────────

/// `POST /v1/support/tickets {case, title, body, version?}`: file, or add to the same case's open ticket.
pub fn device_file(relay: &Relay, who: &Identity, b: &Obj) -> R<Obj> {
    person(who)?;
    let st = store(relay);
    let mut st = st.lock();
    st.file(&who.principal, &who.name, &who.serial, b, now_ms()).map_err(meet_e)
}

/// `GET /v1/support/tickets?case=`: the caller's own tickets.
pub fn device_mine(relay: &Relay, who: &Identity, case: &str) -> R<Obj> {
    person(who)?;
    if !case.is_empty() && !case_ok(case) {
        return Err(E::Bad("case is a support case id (c_ and 12 hex digits).".into()));
    }
    let st = store(relay);
    let mut st = st.lock();
    st.mine(&who.principal, &who.serial, case, now_ms()).map_err(meet_e)
}

// ── the console section (Admin) ────────────────────────────────────────────────────────────────────────────────

/// `GET meet/support?state=&offset=` (the section checked the filters).
pub fn console_list(relay: &Relay, state: &str, offset: &str) -> Result<Value, ApiError> {
    let offset = offset.parse::<usize>().ok().filter(|n| *n < KEPT_MAX && *n % LIST_MAX == 0)
        .ok_or_else(|| ApiError::with("invalid", "Use a valid support page offset."))?;
    let st = store(relay);
    let mut st = st.lock();
    st.page(state, offset, now_ms()).map_err(console_e)
}

fn console_id(call: &SectionCall) -> Result<String, ApiError> {
    call.body.get("id").and_then(Value::as_str).filter(|x| ticket_id_ok(x)).map(str::to_string).ok_or_else(|| ApiError::with("invalid", "id is a ticket id (q_ and 16 hex digits)."))
}

/// `POST meet/support/answer {id, text}`.
pub fn console_answer(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
    let id = console_id(call)?;
    let st = store(relay);
    let mut st = st.lock();
    st.answer(&id, &call.caller.email, call.body.get("text"), call.t).map_err(console_e)?;
    let chars = call.body.get("text").and_then(Value::as_str).map(|x| x.trim().chars().count()).unwrap_or_default();
    Ok(SectionAnswer::Done { answer: json!({"ok": true}), target: id, detail: json!({"chars": chars}) })
}

/// `POST meet/support/close {id}`.
pub fn console_close(relay: &Relay, call: &SectionCall) -> Result<SectionAnswer, ApiError> {
    let id = console_id(call)?;
    let st = store(relay);
    let mut st = st.lock();
    st.close(&id, &call.caller.email, call.t).map_err(console_e)?;
    Ok(SectionAnswer::Done { answer: json!({"ok": true}), target: id, detail: json!({}) })
}

pub(crate) const STORE_RECOVERY: &str = "Support tickets are unavailable. Check storage, preserve the original in encrypted storage and restore a verified backup on this node if needed before handing over.";

/// Called after draining writers, before a planned move. A reply is not proof of delivery.
pub(crate) fn check_handover(dir: &Path) -> Result<(), String> {
    let store = store_at(Some(dir.join(SUPPORT_FILE)));
    let mut store = store.try_lock().ok_or("Support tickets are busy. Retry the handover when the store is idle.")?;
    store.load(now_ms()).map_err(|_| STORE_RECOVERY)?;
    let (open, answered) = store.outstanding();
    if open + answered != 0 {
        return Err(format!("Support tickets stay on this node: {open} open, {answered} answered. Confirm replies and close these tickets in Support before handing over."));
    }
    Ok(())
}

/// Tickets waiting for an admin, for the attention list.
pub fn waiting(relay: &Relay, t: i64) -> TicketResult<usize> {
    store(relay).lock().waiting(t)
}

/// The store of a test folder (tests only).
#[cfg(test)]
pub fn test_store(dir: &std::path::Path) -> Store {
    Store::at(Some(dir.join(SUPPORT_FILE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_795_000_000_000;

    fn filing(case: &str, body: &str) -> Obj {
        obj([("case", Value::from(case)), ("title", Value::from("Calls drop")), ("body", Value::from(body)), ("version", Value::from("0.98.7"))])
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucid-support-test-{}", pj::token_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_filing_opens_a_ticket_and_the_same_case_adds_to_it_until_closed() {
        let dir = tmp();
        let mut st = test_store(&dir);
        let first = st.file("ann@acme.example", "Ann", "0a1b", &filing("c_0123456789ab", "nobody is online"), T).unwrap();
        assert_eq!(first["appended"], false);
        let id = first["id"].as_str().unwrap().to_string();
        assert!(ticket_id_ok(&id));
        let again = st.file("ann@acme.example", "Ann", "0a1b", &filing("c_0123456789ab", "still offline"), T + 1).unwrap();
        assert_eq!((again["id"].as_str().unwrap(), again["appended"].as_bool().unwrap()), (id.as_str(), true));
        st.answer(&id, "admin@acme.example", Some(&Value::from("Import the invite again.")), T + 2).unwrap();
        let mine = st.mine("ann@acme.example", "0a1b", "c_0123456789ab", T + 2).unwrap();
        let t0 = &mine["tickets"][0];
        assert_eq!(t0["state"], "answered");
        assert_eq!(t0["messages"].as_array().unwrap().len(), 3);
        assert_eq!(t0["messages"][2]["by"], "admin");
        // another person never sees it, even with a matching serial
        assert_eq!(st.mine("bob@acme.example", "0a1b", "", T + 2).unwrap()["tickets"], json!([]));
        // kept on disk, owner-only
        let mut back = test_store(&dir);
        assert_eq!(back.list("all", T + 2).unwrap()["tickets"].as_array().unwrap().len(), 1);
        st.close(&id, "admin@acme.example", T + 3).unwrap();
        let fresh = st.file("ann@acme.example", "Ann", "0a1b", &filing("c_0123456789ab", "it is back"), T + 4).unwrap();
        assert_ne!(fresh["id"].as_str().unwrap(), id);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn filings_are_checked_and_limited() {
        let dir = tmp();
        let mut st = test_store(&dir);
        let bad = |b: Obj, st: &mut Store| st.file("ann@acme.example", "Ann", "0a1b", &b, T).unwrap_err().0;
        assert_eq!(bad(filing("../x", "a"), &mut st), 400);
        assert_eq!(bad(filing("c_0123456789ab", ""), &mut st), 400);
        let mut long_title = filing("c_0123456789ab", "a");
        long_title.insert("title".into(), Value::from("x".repeat(201)));
        assert_eq!(bad(long_title, &mut st), 400);
        let mut two_lines = filing("c_0123456789ab", "a");
        two_lines.insert("title".into(), Value::from("one\ntwo"));
        assert_eq!(bad(two_lines, &mut st), 400);
        for n in 0..OPEN_PER_PERSON {
            st.file("ann@acme.example", "Ann", "0a1b", &filing(&format!("c_{n:012x}"), "a"), T + n as i64).unwrap();
        }
        assert_eq!(st.file("ann@acme.example", "Ann", "0a1b", &filing("c_ffffffffffff", "a"), T + 100).unwrap_err().0, 409);
        // 30 filings an hour: 20 above, then 10 more on the same open case, then refused
        for n in 0..(FILED_PER_HOUR - OPEN_PER_PERSON) {
            st.file("ann@acme.example", "Ann", "0a1b", &filing("c_000000000000", "more"), T + 200 + n as i64).unwrap();
        }
        assert_eq!(st.file("ann@acme.example", "Ann", "0a1b", &filing("c_000000000000", "more"), T + 300).unwrap_err().0, 429);
        assert_eq!(st.waiting(T + 300).unwrap(), OPEN_PER_PERSON);
        assert_eq!(st.list("bogus", T + 300).unwrap_err(), (400, "state is open, answered, closed or all.".into()));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_full_queue_keeps_active_cases_and_accepts_replies_before_new_filings() {
        let mut st = Store::default();
        let case = filing("c_0123456789ab", "help");
        for n in 0..KEPT_MAX {
            st.file(&format!("user{n}@x.org"), "Member", "01", &case, T + n as i64).unwrap();
        }
        let now = T + KEPT_MAX as i64;
        let id = |n: usize| s(&st.tickets[n], "id").to_owned();
        let (answered, recent, older) = (id(0), id(2), id(3));
        st.answer(&answered, "admin@x.org", Some(&json!("reply")), now).unwrap();
        let refused = st.file("new@x.org", "New", "02", &case, now).unwrap_err();
        assert_eq!(refused.0, 409);
        assert_eq!(st.outstanding(), (KEPT_MAX - 1, 1));
        let update = st.file("user0@x.org", "Member", "01", &case, now + 1).unwrap();
        assert_eq!(update["id"], answered);
        assert_eq!(update["appended"], true);
        st.close(&older, "admin@x.org", now + 2).unwrap();
        st.close(&recent, "admin@x.org", now + 3).unwrap();
        let new = st.file("new@x.org", "New", "02", &case, now + 4).unwrap();
        assert_eq!(new["appended"], false);
        assert_eq!(st.mine("user1@x.org", "01", "", now + 4).unwrap()["tickets"][0]["state"], "open");
        assert_eq!(st.mine("user2@x.org", "01", "", now + 4).unwrap()["tickets"][0]["id"], recent);
        assert_eq!(st.mine("user3@x.org", "01", "", now + 4).unwrap()["tickets"], json!([]));
        assert_eq!(st.list("all", now + 4).unwrap()["total"], KEPT_MAX);
    }

    #[test]
    fn closed_tickets_leave_after_90_days() {
        let dir = tmp();
        let mut st = test_store(&dir);
        let id = st.file("ann@acme.example", "Ann", "0a1b", &filing("c_0123456789ab", "a"), T).unwrap()["id"].as_str().unwrap().to_string();
        st.close(&id, "admin@acme.example", T + 1).unwrap();
        st.file("bob@acme.example", "Bob", "0c1d", &filing("c_0123456789ab", "b"), T + KEEP_CLOSED_MS + 2).unwrap();
        let all = st.list("all", T + KEEP_CLOSED_MS + 2).unwrap();
        assert_eq!(all["tickets"].as_array().unwrap().len(), 1);
        assert_eq!(all["tickets"][0]["principal"], "bob@acme.example");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reads_expire_closed_tickets_on_disk_without_a_later_filing() {
        let dir = tmp();
        let mut st = test_store(&dir);
        let who = "ann@acme.example";
        let admin = "admin@acme.example";
        let closed = st.file(who, "Ann", "0a1b", &filing("c_111111111111", "first"), T).unwrap();
        st.file(who, "Ann", "0a1b", &filing("c_222222222222", "open"), T).unwrap();
        let answered = st.file(who, "Ann", "0a1b", &filing("c_333333333333", "third"), T).unwrap();
        st.answer(answered["id"].as_str().unwrap(), admin, Some(&json!("reply")), T + 1).unwrap();
        st.close(closed["id"].as_str().unwrap(), admin, T + 2).unwrap();
        let expiry = T + 2 + KEEP_CLOSED_MS;
        let path = dir.join(SUPPORT_FILE);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(st.list("closed", expiry - 1).unwrap()["tickets"][0]["id"], closed["id"]);
        assert_eq!(st.mine(who, "0a1b", "c_111111111111", expiry).unwrap()["tickets"], json!([]));
        // Even a restart with an earlier clock cannot expose an expired ticket. Neither open state ages out.
        for read in ["member", "console", "attention"] {
            if read != "member" {
                write_private(&path, &before).unwrap();
                let mut fresh = test_store(&dir);
                if read == "console" {
                    assert_eq!(fresh.list("closed", expiry).unwrap()["tickets"], json!([]));
                } else {
                    assert_eq!(fresh.waiting(expiry).unwrap(), 1);
                }
            }
            let all = test_store(&dir).list("all", T).unwrap();
            assert_eq!(all["tickets"].as_array().unwrap().len(), 2);
            assert_eq!(all["tickets"][0]["state"], "answered");
            assert_eq!(all["tickets"][1]["state"], "open");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_reassigned_email_cannot_read_or_append_to_another_certificates_ticket() {
        let dir = tmp();
        let restored = tmp();
        let who = "ann@acme.example";
        let case = "c_0123456789ab";
        let mut st = test_store(&dir);
        let original = st.file(who, "Ann", "0a1b", &filing(case, "first"), T).unwrap();
        st.answer(original["id"].as_str().unwrap(), "admin@acme.example", Some(&json!("private answer")), T + 1).unwrap();
        // A protected local handover preserves the original binding; there is no cluster forwarding.
        let path = restored.join(SUPPORT_FILE);
        write_private(&path, &std::fs::read(dir.join(SUPPORT_FILE)).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let mut st = test_store(&restored);
        for query in [case, ""] {
            assert_eq!(st.mine(who, "0c1d", query, T + 2).unwrap()["tickets"], json!([]));
        }
        let other = st.file(who, "Ann", "0c1d", &filing(case, "new request"), T + 3).unwrap();
        assert_eq!(other["appended"], false);
        assert_ne!(other["id"], original["id"]);
        let old_view = st.mine(who, "0a1b", case, T + 4).unwrap();
        assert_eq!(old_view["tickets"].as_array().unwrap().len(), 1);
        assert_eq!(old_view["tickets"][0]["messages"][1]["text"], "private answer");
        let new_view = st.mine(who, "0c1d", "", T + 4).unwrap();
        assert_eq!(new_view["tickets"].as_array().unwrap().len(), 1);
        assert_eq!(new_view["tickets"][0]["id"], other["id"]);
        assert_eq!(st.list("all", T + 4).unwrap()["tickets"].as_array().unwrap().len(), 2);
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(restored).ok();
    }

    #[test]
    fn unreadable_store_blocks_reads_and_writes_without_overwrite_and_recovers() {
        let dir = tmp();
        let path = dir.join(SUPPORT_FILE);
        let mut st = test_store(&dir);
        let who = "ann@acme.example";
        let request = filing("c_0123456789ab", "private ticket");
        let first = st.file(who, "Ann", "0a1b", &request, T).unwrap();
        let id = first["id"].as_str().unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut mixed: Value = serde_json::from_slice(&original).unwrap();
        mixed["tickets"].as_array_mut().unwrap().push(Value::Null);
        let mut broken: Value = serde_json::from_slice(&original).unwrap();
        broken["tickets"][0]["messages"] = json!([{}]);
        for bad in [vec![0xff], b"{".to_vec(), b"{}".to_vec(), br#"{"v":2,"tickets":[]}"#.to_vec(), br#"{"v":1,"tickets":{}}"#.to_vec(), mixed.to_string().into_bytes(), broken.to_string().into_bytes()] {
            write_private(&path, &bad).unwrap();
            let err = console_e(test_store(&dir).list("all", T + 1).unwrap_err());
            assert_eq!((err.status, err.code), (503, "state-unreadable"));
            assert!(!err.message.contains("private ticket"));
            // A warm cache also refuses a file damaged since the previous request.
            assert!(matches!(meet_e(st.mine(who, "0a1b", "", T + 1).unwrap_err()), E::Status(503, _, false)));
            assert_eq!(st.waiting(T + 1).unwrap_err().0, 503);
            assert_eq!(st.file(who, "Ann", "0a1b", &request, T + 1).unwrap_err().0, 503);
            assert_eq!(st.answer(id, "admin@acme.example", Some(&json!("reply")), T + 1).unwrap_err().0, 503);
            assert_eq!(st.close(id, "admin@acme.example", T + 1).unwrap_err().0, 503);
            assert_eq!(std::fs::read(&path).unwrap(), bad);
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!(st.file(who, "Ann", "0a1b", &request, T + 1).unwrap_err().0, 503);
        std::fs::create_dir(&path).unwrap();
        assert_eq!(test_store(&dir).waiting(T + 1).unwrap_err().0, 503);
        std::fs::remove_dir(&path).unwrap();
        write_private(&path, &original).unwrap();
        assert_eq!(st.file(who, "Ann", "0a1b", &request, T + 2).unwrap()["id"], id);
        assert_eq!(st.mine(who, "0a1b", "", T + 2).unwrap()["tickets"][0]["messages"].as_array().unwrap().len(), 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn inventory_covers_cases_beyond_the_first_page_and_across_filters() {
        let mut st = Store::default();
        let mut oldest = String::new();
        for n in 0..=LIST_MAX + 1 {
            let b = filing(&format!("c_{n:012x}"), "help");
            let ticket = st.file(&format!("person{n}@x.org"), "Member", "01", &b, T + n as i64).unwrap();
            if n == 0 {
                oldest = s(&ticket, "id").to_string();
            } else if n == 1 {
                st.answer(s(&ticket, "id"), "admin@x.org", Some(&json!("reply")), T + 1).unwrap();
            }
        }
        let second = st.page("open", LIST_MAX, T + 500).unwrap();
        assert_eq!(second["total"], LIST_MAX + 1);
        assert_eq!(second["answered"], 1);
        assert_eq!(second["tickets"][0]["id"], oldest);
        st.close(&oldest, "admin@x.org", T + 501).unwrap();
        let last = st.page("open", LIST_MAX, T + 501).unwrap();
        assert_eq!(last["offset"], 0);
        assert_eq!(last["open"], LIST_MAX);
        assert_eq!(st.list("answered", T + 501).unwrap()["tickets"][0]["principal"], "person1@x.org");
    }

    #[test]
    fn missing_store_after_restart_is_not_a_clean_queue_or_a_new_store() {
        let dir = tmp();
        let path = dir.join(SUPPORT_FILE);
        let b = filing("c_0123456789ab", "private");
        let mut st = test_store(&dir);
        assert_eq!(st.waiting(T).unwrap(), 0);
        let first = st.file("ann@x.org", "Ann", "01", &b, T).unwrap();
        let backup = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut cold = test_store(&dir);
        assert_eq!(cold.waiting(T).unwrap_err().0, 503);
        assert_eq!(cold.file("ann@x.org", "Ann", "02", &b, T).unwrap_err().0, 503);
        assert_eq!(check_handover(&dir).unwrap_err(), STORE_RECOVERY);
        assert!(!path.exists());
        write_private(&path, &backup).unwrap();
        assert_eq!(cold.list("all", T).unwrap()["open"], 1);
        assert_eq!(cold.mine("ann@x.org", "01", "", T).unwrap()["tickets"][0]["id"], first["id"]);
        assert_eq!(cold.mine("ann@x.org", "02", "", T).unwrap()["tickets"], json!([]));
        assert!(check_handover(&dir).unwrap_err().contains("1 open"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn support_handover_never_assumes_a_busy_or_missing_directory_is_empty() {
        let dir = tmp();
        let store = store_at(Some(dir.join(SUPPORT_FILE)));
        let held = store.lock();
        assert!(check_handover(&dir).unwrap_err().contains("busy"));
        drop(held);
        assert!(check_handover(&dir).is_ok());
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(check_handover(&dir).unwrap_err(), STORE_RECOVERY);
    }

    #[test]
    fn support_failback_does_not_merge_new_filings_or_transfer_answers() {
        let first = tmp();
        let other = tmp();
        let mut active = test_store(&first);
        let who = "ann@x.org";
        let case = "c_0123456789ab";
        let ticket = active.file(who, "Ann", "01", &filing(case, "original"), T).unwrap();
        active.answer(ticket["id"].as_str().unwrap(), "admin@x.org", Some(&json!("private reply")), T + 1).unwrap();
        let mut failover = test_store(&other);
        assert_eq!(failover.mine(who, "01", case, T + 2).unwrap()["tickets"], json!([]));
        let new = failover.file(who, "Ann", "02", &filing(case, "reviewed again"), T + 3).unwrap();
        assert_ne!(new["id"], ticket["id"]);
        assert_eq!(new["appended"], false);
        let mut failback = test_store(&first);
        assert_eq!(failback.mine(who, "02", case, T + 4).unwrap()["tickets"], json!([]));
        assert_eq!(failback.mine(who, "01", case, T + 4).unwrap()["tickets"][0]["messages"][1]["text"], "private reply");
        assert_eq!(failback.list("open", T + 4).unwrap()["answered"], 1);
        assert_eq!(failover.list("all", T + 4).unwrap()["answered"], 0);
        std::fs::remove_dir_all(first).ok();
        std::fs::remove_dir_all(other).ok();
    }

    #[test]
    fn failed_writes_do_not_publish_unsaved_changes_or_expired_tickets() {
        let dir = tmp();
        let mut st = test_store(&dir);
        let who = "ann@acme.example";
        let first = st.file(who, "Ann", "0a1b", &filing("c_0123456789ab", "a"), T).unwrap();
        let id = first["id"].as_str().unwrap();
        let blocked = dir.join(format!("{SUPPORT_FILE}.tmp-{}", std::process::id()));
        std::fs::create_dir(&blocked).unwrap();
        assert_eq!(st.close(id, "admin@acme.example", T + 1).unwrap_err().0, 500);
        assert_eq!(st.waiting(T + 1).unwrap(), 1);
        std::fs::remove_dir(&blocked).unwrap();
        st.close(id, "admin@acme.example", T + 2).unwrap();
        std::fs::create_dir(&blocked).unwrap();
        let expiry = T + 2 + KEEP_CLOSED_MS;
        assert_eq!(st.mine(who, "0a1b", "", expiry).unwrap_err().0, 500);
        std::fs::remove_dir(&blocked).unwrap();
        assert_eq!(st.list("all", expiry).unwrap()["tickets"], json!([]));
        std::fs::remove_dir_all(dir).ok();
    }
}
