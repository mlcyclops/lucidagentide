// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `incidents` of the owner table, answered by this program: the four routes of `desktop/dev.ts` over the
//! incident reports in `<LUCID_DATA_ROOT>/incidents` (`lucid_policy::incident_store`), with the checks of
//! `desktop/engine_recovery.ts`.
//!
//! Every route needs the UI token. Without a data root outside `~/.omp` there is no incident folder: the list is
//! empty and no report is found, as in the TypeScript engine.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_policy::incident_report::{IncidentEvent, IncidentOutcome, issue_url};
use lucid_policy::incident_store::{
    IncidentMeta, IncidentPatch, incident_dir, incident_report, list_incidents, mark_incident_seen,
    update_incident,
};
use lucid_session::util::{js_trim, len_utf16};
use serde::Serialize;
use serde_json::{Value, json};

/// The longest note of an update (`INCIDENT_NOTE_MAX`).
const NOTE_MAX: usize = 300;

const BAD_ID: &str = "id must be an incident id string";

/// The group's state: where the incidents lie and the token that opens the routes.
#[derive(Debug)]
pub struct Incidents {
    dir: Option<PathBuf>,
    home: String,
    ui_token: String,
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

/// `isIncidentId` of a JSON value.
fn is_incident_id(v: &Value) -> Option<&str> {
    v.as_str().filter(|id| incident_id_shaped(id))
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

/// The body as `readBody` gives it, `null` when it is not JSON.
fn body_object(body: &[u8]) -> Option<serde_json::Map<String, Value>> {
    match lucid_base::json::from_slice::<Value>(body) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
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
        }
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
            Plan::List => Answer::data(&list_incidents(dir).iter().map(view).collect::<Vec<_>>()),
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
                Answer::data(&json!({ "ok": mark_incident_seen(id, dir) }))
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
                    let meta = update_incident(&id, &patch, dir, &self.home);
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
        .and_then(Value::as_str)
        .and_then(|o| o.parse().ok())
        .ok_or("outcome must be recovered, not-recovered or pending")?;
    let note = match body.get("note") {
        None => "",
        Some(Value::String(note)) => js_trim(note),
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

    #[test]
    fn incident_ids_must_have_the_store_shape() {
        assert!(is_incident_id(&json!("20260923T101500Z-a1b2")).is_some());
        for id in [
            json!("../20260923T101500Z-a1b2"),
            json!("20260923T101500Z-A1B2"),
            json!(5),
            Value::Null,
            json!("-a1b2"),
            json!("1-a1b2-c3d4"),
            json!(format!("{}-a1b2", "1".repeat(60))),
        ] {
            assert!(is_incident_id(&id).is_none(), "{id}");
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
}
