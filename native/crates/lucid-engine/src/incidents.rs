// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `incidents` of the owner table, answered by this program: the four routes of `desktop/dev.ts` over the
//! incident reports in `<LUCID_DATA_ROOT>/incidents` (`lucid_policy::incident_store`), with the checks of
//! `desktop/engine_recovery.ts`.
//!
//! Every route needs the UI token. Without a data root outside `~/.omp` there is no incident folder: the list is
//! empty and no report is found, as in the TypeScript engine.
//!
//! The front door records no incident, and a TypeScript engine without the group deletes none, so this program deletes
//! what lies beyond the newest `INCIDENT_KEEP`: each time it gets the group, and before the list is answered.
//!
//! Several front doors can own the group at once, so whatever is changed or deleted here is changed or deleted under
//! the lock `incidents-write` in the incident folder (`locks/incidents-write.lock`, which no reader of the folder takes
//! for a record).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_base::common_lock::group_lock;
use lucid_base::origin_guard::token_valid;
use lucid_policy::incident_report::{IncidentEvent, IncidentOutcome, issue_url};
use lucid_policy::incident_store::{
    INCIDENT_KEEP, IncidentMeta, IncidentPatch, incident_dir, incident_report, list_incidents,
    mark_incident_seen, prune_incidents, update_incident,
};
use lucid_policy::json::Value as Body;
use lucid_session::util::{js_trim, len_utf16};
use serde::Serialize;
use serde_json::json;
use tokio::sync::watch;

use crate::log::log;
use crate::owner_switch::Guards;
use crate::owners::{Owner, OwnerTable};

/// The longest note of an update (`INCIDENT_NOTE_MAX`).
const NOTE_MAX: usize = 300;

const BAD_ID: &str = "id must be an incident id string";

/// The lock under which an incident folder is changed, and how long a change waits for it before it is given up.
const WRITE_LOCK: &str = "incidents-write";
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The group's state: where the incidents lie and the token that opens the routes.
#[derive(Debug)]
pub struct Incidents {
    dir: Option<PathBuf>,
    home: String,
    ui_token: String,
    /// Held, together with the folder's write lock, by each change to an incident, which reads the record and writes it
    /// back, and while old incidents are deleted: one change is not lost to another, and none writes a deleted record
    /// back.
    changing: Mutex<()>,
}

/// What a request of the group asks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// `GET /api/incidents`.
    List,
    /// `GET /api/incidents/report`, with the `id` of the query.
    Report(Option<String>),
    /// `POST /api/incidents/seen`.
    Seen,
    /// `POST /api/incidents/update`.
    Update,
}

/// An answer: its status and JSON body.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) status: StatusCode,
    pub(crate) body: String,
}

impl Answer {
    fn data(data: &impl Serialize) -> Self {
        Self {
            status: StatusCode::OK,
            body: json!({ "ok": true, "data": data }).to_string(),
        }
    }

    fn error(status: StatusCode, error: &str) -> Self {
        Self {
            status,
            body: json!({ "ok": false, "error": error }).to_string(),
        }
    }
}

/// What the window gets of an incident (`IncidentView`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View<'a> {
    id: &'a str,
    kind: &'static str,
    outcome: &'static str,
    created_at: i64,
    issue_title: &'a str,
    issue_body: &'a str,
    issue_url: String,
    report_path: String,
    seen: bool,
}

fn view(m: &IncidentMeta) -> View<'_> {
    View {
        id: &m.id,
        kind: m.kind.as_str(),
        outcome: m.outcome.as_str(),
        created_at: m.created_at,
        issue_title: &m.issue_title,
        issue_body: &m.issue_body,
        issue_url: issue_url(&m.issue_title, &m.issue_body, None),
        report_path: m.report_path.to_string_lossy().into_owned(),
        seen: m.seen,
    }
}

/// `isIncidentId` of a value of the body.
fn is_incident_id(v: &Body) -> Option<&str> {
    match v {
        Body::String(id) if incident_id_shaped(id) => Some(id),
        _ => None,
    }
}

/// At most 64 characters of the shape `[0-9TZ]+-[0-9a-z]{4}`.
fn incident_id_shaped(id: &str) -> bool {
    let Some((stamp, suffix)) = id.split_once('-') else {
        return false;
    };
    id.len() <= 64
        && !stamp.is_empty()
        && stamp
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'T' || b == b'Z')
        && suffix.len() == 4
        && suffix
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// The body as `readBody` gives it (`JSON.parse` of its text) when it is an object.
fn body_object(body: &[u8]) -> Option<Body> {
    Body::parse(&String::from_utf8_lossy(body))
        .ok()
        .filter(|b| matches!(b, Body::Object(_)))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

impl Incidents {
    /// The group for the home folder `home` and the engine's `LUCID_DATA_ROOT`, if it has one.
    pub fn new(home: &Path, data_root: Option<&str>, ui_token: String) -> Self {
        let home = home.to_string_lossy().into_owned();
        Self {
            // An absent root is "", so the store does not look at this program's own environment.
            dir: incident_dir(Some(data_root.unwrap_or_default()), &home),
            home,
            ui_token,
            changing: Mutex::default(),
        }
    }

    /// Deletes the old incidents each time `served`, the owners that count, gives this program the group: at the start,
    /// if it has the group, and at each change of owner that gives it. The group does not go while they are being
    /// deleted, for which it takes a guard of `guards`. Returns when the sender of `served` is gone.
    pub async fn prune_when_owned(
        self: Arc<Self>,
        mut served: watch::Receiver<OwnerTable>,
        guards: Guards,
    ) {
        let mut owned = false;
        // The owners are sent anew at every start of the engine, once the group's lock is taken, so the first change
        // is the start of this program. They are sent once more when the engine is back from a change of owner.
        while served.changed().await.is_ok() {
            let owns = served
                .borrow_and_update()
                .groups()
                .any(|g| g.name() == "incidents" && g.owner() == Owner::Rust);
            if !owns {
                owned = false;
            } else if !owned
                // No guard while a change of owner is under way: the next send of the owners asks again.
                && let Some(at_work) = guards.take(&served, "incidents")
            {
                owned = true;
                let incidents = Arc::clone(&self);
                tokio::task::spawn_blocking(move || {
                    let _at_work = at_work;
                    drop(incidents.pruned());
                });
            }
        }
    }

    /// The incidents, newest first, after those beyond the newest `INCIDENT_KEEP` are deleted. When the folder cannot
    /// be locked they stay on disk for the next time, and are not listed all the same.
    fn pruned(&self) -> Vec<IncidentMeta> {
        let mut listed = list_incidents(self.dir.as_deref());
        if let Some(dir) = self.dir.as_deref().filter(|_| listed.len() > INCIDENT_KEEP) {
            self.locked(dir, || prune_incidents(dir, &mut listed));
            listed.truncate(INCIDENT_KEEP);
        }
        listed
    }

    /// Runs `change` on the incident folder `dir` while no other thread or program changes it. `None`, and `change`
    /// does not run, without the folder or when its lock cannot be had within `LOCK_WAIT`.
    fn locked<T>(&self, dir: &Path, change: impl FnOnce() -> T) -> Option<T> {
        // A lock would make the folder, and without one there is nothing to change.
        if !dir.is_dir() {
            return None;
        }
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let _lock = match group_lock(dir, WRITE_LOCK, LOCK_WAIT) {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                log(format_args!(
                    "the incidents stay as they are: another program writes them"
                ));
                return None;
            }
            Err(e) => {
                log(format_args!(
                    "the incidents stay as they are: their lock cannot be used: {e}"
                ));
                return None;
            }
        };
        Some(change())
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the group's routes.
    pub(crate) fn opens(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.ui_token)
    }

    /// What a request of the group asks; `None` for one the group does not have.
    pub(crate) fn plan(method: &str, path: &str, query: Option<&str>) -> Option<Plan> {
        Some(match (method, path) {
            ("GET", "/api/incidents") => Plan::List,
            ("GET", "/api/incidents/report") => Plan::Report(
                url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
                    .find(|(name, _)| name == "id")
                    .map(|(_, v)| v.into_owned()),
            ),
            ("POST", "/api/incidents/seen") => Plan::Seen,
            ("POST", "/api/incidents/update") => Plan::Update,
            _ => return None,
        })
    }

    /// The answer to `plan`, with the request's `body`. Reads and writes files.
    pub(crate) fn answer(&self, plan: Plan, body: &[u8]) -> Answer {
        let dir = self.dir.as_deref();
        match plan {
            Plan::List => Answer::data(&self.pruned().iter().map(view).collect::<Vec<_>>()),
            Plan::Report(id) => {
                let Some(id) = id.filter(|id| incident_id_shaped(id)) else {
                    return Answer::error(StatusCode::BAD_REQUEST, BAD_ID);
                };
                match incident_report(&id, dir) {
                    Some(markdown) => Answer::data(&json!({ "markdown": markdown })),
                    None => Answer::error(StatusCode::NOT_FOUND, "no such incident"),
                }
            }
            Plan::Seen => {
                let body = body_object(body);
                let Some(id) = body.as_ref().and_then(|b| is_incident_id(b.get("id")?)) else {
                    return Answer::error(StatusCode::BAD_REQUEST, BAD_ID);
                };
                let seen = dir.and_then(|d| self.locked(d, || mark_incident_seen(id, dir)));
                Answer::data(&json!({ "ok": seen.unwrap_or(false) }))
            }
            Plan::Update => match parse_update(body) {
                Err(error) => Answer::error(StatusCode::BAD_REQUEST, error),
                Ok((id, outcome, note)) => {
                    let events = note.map(|what| vec![IncidentEvent { at: now_ms(), what }]);
                    let patch = IncidentPatch {
                        outcome,
                        events,
                        summary: None,
                    };
                    let meta = dir.and_then(|d| {
                        self.locked(d, || update_incident(&id, &patch, dir, &self.home))?
                    });
                    Answer::data(&meta.as_ref().map(view))
                }
            },
        }
    }
}

/// `parseIncidentUpdate`: the id, the outcome and the trimmed note when it has text.
fn parse_update(body: &[u8]) -> Result<(String, IncidentOutcome, Option<String>), &'static str> {
    let body = body_object(body).ok_or(BAD_ID)?;
    let id = body.get("id").and_then(is_incident_id).ok_or(BAD_ID)?;
    let outcome = body
        .get("outcome")
        .and_then(Body::as_str)
        .and_then(|o| o.parse().ok())
        .ok_or("outcome must be recovered, not-recovered or pending")?;
    let note = match body.get("note") {
        None => "",
        Some(Body::String(note)) => js_trim(note),
        Some(_) => return Err("note must be a string"),
    };
    if len_utf16(note) > NOTE_MAX {
        return Err("note must be at most 300 characters");
    }
    Ok((
        id.to_owned(),
        outcome,
        (!note.is_empty()).then(|| note.to_owned()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn incident_ids_must_have_the_store_shape() {
        let shaped =
            |v: &Value| is_incident_id(&Body::parse(&v.to_string()).expect("JSON")).is_some();
        assert!(shaped(&json!("20260923T101500Z-a1b2")));
        for id in [
            json!("../20260923T101500Z-a1b2"),
            json!("20260923T101500Z-A1B2"),
            json!(5),
            Value::Null,
            json!("-a1b2"),
            json!("1-a1b2-c3d4"),
            json!(format!("{}-a1b2", "1".repeat(60))),
        ] {
            assert!(!shaped(&id), "{id}");
        }
    }

    #[test]
    fn an_update_needs_a_known_outcome_and_a_note_within_the_limit() {
        let id = "20260923T101500Z-a1b2";
        let parse = |v: Value| parse_update(v.to_string().as_bytes());
        assert_eq!(
            parse(json!({ "id": id, "outcome": "recovered" })),
            Ok((id.to_owned(), IncidentOutcome::Recovered, None))
        );
        assert!(parse(json!({ "id": id, "outcome": "fixed" })).is_err());
        assert_eq!(
            parse(json!({ "id": id, "outcome": "pending", "note": 3 })),
            Err("note must be a string")
        );
        let note = "x".repeat(NOTE_MAX);
        assert!(parse(json!({ "id": id, "outcome": "not-recovered", "note": note })).is_ok());
        assert_eq!(
            parse(json!({ "id": id, "outcome": "not-recovered", "note": format!("{note}x") })),
            Err("note must be at most 300 characters")
        );
        assert_eq!(
            parse(json!({ "id": id, "outcome": "pending", "note": "  \n" })),
            Ok((id.to_owned(), IncidentOutcome::Pending, None))
        );
        assert_eq!(parse_update(b"{not json"), Err(BAD_ID));
    }

    #[test]
    fn a_seen_and_an_update_at_once_both_hold() {
        use lucid_policy::incident_report::{IncidentInput, IncidentKind};
        use lucid_policy::incident_store::record_incident;
        let root = std::env::temp_dir().join(format!("lucid-incidents-{}", std::process::id()));
        let incidents = Incidents::new(Path::new("/nohome"), root.to_str(), String::new());
        let dir = incidents.dir.clone().expect("a folder");
        let input = IncidentInput {
            kind: IncidentKind::UncleanShutdown,
            outcome: IncidentOutcome::Pending,
            product: "p".into(),
            version: "v".into(),
            platform: "linux".into(),
            arch: "x64".into(),
            summary: "s".into(),
            events: Vec::new(),
            processes: None,
            logs: None,
            home: None,
        };
        let mut lost = 0;
        for round in 0..25 {
            let _ = std::fs::remove_dir_all(&dir);
            let ids: Vec<String> = (0..20)
                .map(|n| {
                    record_incident(&input, Some(&dir), 1_790_000_000_000 + round * 100 + n)
                        .expect("recorded")
                        .id
                })
                .collect();
            std::thread::scope(|s| {
                for id in &ids {
                    let seen = json!({ "id": id }).to_string();
                    let update = json!({ "id": id, "outcome": "recovered" }).to_string();
                    let incidents = &incidents;
                    s.spawn(move || incidents.answer(Plan::Seen, seen.as_bytes()));
                    s.spawn(move || incidents.answer(Plan::Update, update.as_bytes()));
                }
            });
            lost += list_incidents(Some(&dir))
                .iter()
                .filter(|m| !m.seen || m.outcome != IncidentOutcome::Recovered)
                .count();
        }
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(lost, 0);
    }
}
