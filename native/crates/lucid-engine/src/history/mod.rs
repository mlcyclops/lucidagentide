// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `history` of the owner table: the routes that read, search, restore and tidy the saved sessions, as
//! `desktop/dev.ts` answers them. What only a running chat knows (which sessions are held, the activity it records)
//! is asked of the TypeScript engine; archive and delete stay with that engine, which holds the chats.
//!
//! Every route takes the UI token in its header only.

mod index;
mod list;
mod restore;
mod text;
mod timeline;

#[cfg(test)]
mod differential;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_session::util::{js_number, js_string, slice_utf16};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use self::index::Index;
use self::list::{Folder, SpokeFilter};
use self::restore::Restored;
use crate::internal::{CallError, InternalCalls, Live};
use crate::log::log;
use crate::skills::Answer;
use crate::usage::js;
use crate::workspace::Workspace;

/// What the group is given at the start.
#[derive(Clone)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by the program and its tests"
)]
pub struct Config {
    /// The user's home folder.
    pub home: PathBuf,
    /// The checkout or install folder of the TypeScript engine, its working folder.
    pub folder: PathBuf,
    /// The settings file ([`crate::workspace::settings_file`]).
    pub settings: PathBuf,
    /// The UI token of this start.
    pub ui_token: String,
}

/// Without the token, which is a secret.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("home", &self.home)
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

/// The group's state.
pub struct History {
    home: PathBuf,
    /// Where omp keeps every session.
    sessions: PathBuf,
    /// The lane-session ledger.
    ledger: PathBuf,
    index: Index,
    workspace: Workspace,
    calls: InternalCalls,
    ui_token: String,
    /// The TypeScript engine has come up once in this run.
    engine_came_up: AtomicBool,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").finish_non_exhaustive()
    }
}

/// What a request of the group asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
    List,
    Search,
    ClearIngest,
    /// `/api/session` with an id.
    Session,
    Restore,
    Archived,
    Timeline,
    TimelineSession,
    /// A method or a query the engine has no route for.
    Missing,
}

impl Plan {
    /// Whether the answer depends on the current workspace.
    pub(crate) fn needs_workspace(self) -> bool {
        matches!(
            self,
            Self::List | Self::Search | Self::ClearIngest | Self::Archived
        )
    }
}

/// The first value of `name` in a query, as `URLSearchParams.get` gives it.
fn param(query: Option<&str>, name: &str) -> Option<String> {
    url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// `Number(x)` of a parameter, `other` when there is none.
fn number(value: Option<Value>, other: f64) -> f64 {
    value.map_or(other, |v| js_number(&v))
}

/// A whole number of messages, not below 0 (`Math.max(0, Math.trunc(x || 0))`).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "not negative, and past the end of any transcript is its end"
)]
fn count_of(x: f64) -> usize {
    x.max(0.0) as usize
}

/// `json({ ok: true, data })`.
fn data(data: Value) -> Answer {
    let mut envelope = Map::new();
    envelope.insert("ok".to_owned(), Value::Bool(true));
    envelope.insert("data".to_owned(), data);
    let body = js::stringify(&Value::Object(envelope));
    Answer::Json(String::from_utf8_lossy(&body).into_owned())
}

/// The object a `POST` sent. `None`: the engine's handler throws on it.
fn object(body: &[u8]) -> Option<Map<String, Value>> {
    match lucid_base::json::from_slice(body).ok()? {
        Value::Object(o) => Some(o),
        Value::Null => None,
        _ => Some(Map::new()),
    }
}

/// `String(body.id ?? "")`.
fn id_of(body: &Map<String, Value>) -> String {
    body.get("id")
        .filter(|v| !v.is_null())
        .map(js_string)
        .unwrap_or_default()
}

/// Says where each row is live (`withLiveState`).
fn with_live(rows: Vec<Map<String, Value>>, live: &Live) -> Vec<Value> {
    rows.into_iter()
        .map(|mut row| {
            let id = row["id"].as_str().unwrap_or_default();
            // A lane whose agent is gone holds nothing.
            let lane = live.lanes.iter().find(|l| {
                l.session_id.as_deref() == Some(id) && l.status != "stopped" && l.status != "error"
            });
            let at = match lane {
                Some(l) => Some(
                    json!({ "where": "spoke", "laneId": l.id, "name": l.name, "status": l.status }),
                ),
                None => (live.session_id.as_deref() == Some(id))
                    .then(|| json!({ "where": "main", "busy": live.busy })),
            };
            if let Some(at) = at {
                row.insert("live".to_owned(), at);
            }
            Value::Object(row)
        })
        .collect()
}

impl History {
    /// The group on the files that `config` names, with `calls` as the way to the engine. Reads nothing yet.
    pub fn new(config: Config, calls: InternalCalls) -> Self {
        let Config {
            home,
            folder,
            settings,
            ui_token,
        } = config;
        let omp = home.join(".omp");
        Self {
            sessions: omp.join("agent").join("sessions"),
            ledger: omp.join("lucid-fleet-lanes.jsonl"),
            index: Index::default(),
            workspace: Workspace::new(home.clone(), folder, settings),
            home,
            calls,
            ui_token,
            engine_came_up: AtomicBool::new(false),
        }
    }

    /// What a request of the group asks; `None` for a path the group does not have.
    pub(crate) fn plan(method: &str, path: &str, query: Option<&str>) -> Option<Plan> {
        let post = method == "POST";
        let posted = |plan| if post { plan } else { Plan::Missing };
        Some(match path {
            "/api/sessions" => Plan::List,
            "/api/sessions/search" => Plan::Search,
            "/api/sessions/ingest/clear" => posted(Plan::ClearIngest),
            "/api/session" if param(query, "id").is_some_and(|id| !id.is_empty()) => Plan::Session,
            "/api/session" => Plan::Missing,
            "/api/session/restore" => posted(Plan::Restore),
            "/api/sessions/archived" => Plan::Archived,
            "/api/timeline" => Plan::Timeline,
            "/api/timeline/session" => posted(Plan::TimelineSession),
            _ => return None,
        })
    }

    /// Whether `token`, the request's `x-lucid-token`, opens the group's routes.
    pub(crate) fn opens(&self, token: Option<&str>) -> bool {
        token_valid(token, &self.ui_token)
    }

    /// Notes that the TypeScript engine has come up.
    pub(crate) fn engine_is_up(&self) {
        self.engine_came_up.store(true, Ordering::Release);
    }

    /// Whether [`History::engine_is_up`] was ever said.
    pub(crate) fn engine_came_up(&self) -> bool {
        self.engine_came_up.load(Ordering::Acquire)
    }

    /// The answer to `plan`, with the request's query and body. Blocks: call it on a thread of the runtime that may.
    pub(crate) fn answer(&self, plan: Plan, query: Option<&str>, body: &[u8]) -> Answer {
        let folder = if plan.needs_workspace() {
            match self.workspace.current() {
                Ok(now) => Some(Folder::new(&now, &self.home)),
                Err(e) => {
                    log(format_args!("history: the settings cannot be read: {e}"));
                    return Answer::internal_error();
                }
            }
        } else {
            None
        };
        match (plan, folder) {
            (Plan::List | Plan::Search, Some(folder)) => {
                match Handle::current().block_on(self.calls.live_sessions()) {
                    Ok(live) => self.listed(plan, query, &folder, &live),
                    Err(e) => Answer::Unasked(e.to_string()),
                }
            }
            (Plan::ClearIngest, Some(folder)) => {
                let cleared = restore::clear_ingest(&self.index, &self.sessions, &folder);
                data(json!({ "ok": true, "cleared": cleared }))
            }
            (Plan::Archived, Some(folder)) => {
                data(json!({ "sessions": list::archived(&self.index, &self.sessions, &folder) }))
            }
            (Plan::Session, _) => self.session(query, |id, users| {
                Handle::current().block_on(self.calls.session_steps(id, users))
            }),
            (Plan::Restore, _) => {
                object(body).map_or_else(Answer::internal_error, |b| self.restore(&id_of(&b)))
            }
            (Plan::Timeline, _) => self.timeline(query),
            (Plan::TimelineSession, _) => object(body).map_or_else(Answer::internal_error, |b| {
                let limit = number(b.get("limit").filter(|v| !v.is_null()).cloned(), 40.0);
                let limit = if limit.is_finite() && limit > 0.0 {
                    limit
                } else {
                    40.0
                };
                // A limit below one message is none.
                let (page, _) =
                    list::transcript(&self.index, &self.sessions, &id_of(&b), count_of(limit));
                data(Value::Object(page))
            }),
            _ => Answer::NotFound,
        }
    }

    /// `/api/sessions` and `/api/sessions/search`.
    fn listed(&self, plan: Plan, query: Option<&str>, folder: &Folder, live: &Live) -> Answer {
        // The session Main holds and the lane the composer drives stay listed, lane or not.
        let keep = live
            .session_id
            .iter()
            .chain(&live.driven)
            .cloned()
            .collect();
        let filter = SpokeFilter {
            spokes: timeline::lane_names(&self.ledger),
            show: param(query, "spokes").as_deref() == Some("1"),
            keep,
        };
        if plan == Plan::Search {
            let asked = param(query, "q").unwrap_or_default();
            let found = list::search(
                &self.index,
                &self.sessions,
                folder,
                slice_utf16(&asked, 200),
                &filter,
            );
            return data(json!({
                "hits": with_live(found.hits, live),
                "total": found.total,
                "hiddenSpokes": found.hidden_spokes,
            }));
        }
        let listed = list::list(&self.index, &self.sessions, folder, &filter);
        data(json!({
            "sessions": with_live(listed.sessions, live),
            "ingest": listed.ingest,
            "hiddenSpokes": listed.hidden_spokes,
            "archived": listed.archived,
        }))
    }

    /// A page of a transcript with the activity recorded beside it.
    fn session(
        &self,
        query: Option<&str>,
        steps: impl FnOnce(&str, u64) -> Result<Vec<Value>, CallError>,
    ) -> Answer {
        let id = param(query, "id").unwrap_or_default();
        let limit = number(param(query, "limit").map(Value::String), 0.0);
        let limit = count_of(if limit.is_nan() { 0.0 } else { limit });
        let (mut page, users) = list::transcript(&self.index, &self.sessions, &id, limit);
        // The recorder of the chat counts on from the transcript's user messages, and holds what is not yet written.
        match steps(&id, users) {
            Ok(steps) => {
                page.insert("steps".to_owned(), Value::Array(steps));
                data(Value::Object(page))
            }
            Err(e) => Answer::Unasked(e.to_string()),
        }
    }

    fn restore(&self, id: &str) -> Answer {
        data(match restore::restore(&self.index, &self.sessions, id) {
            Some(Restored::NotArchived) => json!({ "ok": true, "restored": false }),
            Some(Restored::Done) => json!({ "ok": true, "restored": true }),
            Some(Restored::Failed(error)) => {
                json!({ "ok": false, "error": error, "restored": false })
            }
            None => json!({ "ok": false, "restored": false, "error": "session not found" }),
        })
    }

    fn timeline(&self, query: Option<&str>) -> Answer {
        let kind = param(query, "kind");
        if kind
            .as_deref()
            .is_some_and(|k| !["chat", "lane", "ingest"].contains(&k))
        {
            let body = r#"{"ok":false,"error":"kind must be chat, lane, or ingest"}"#;
            return Answer::Status(StatusCode::BAD_REQUEST, body.to_owned());
        }
        let finite = |name, other: f64| {
            let x = number(param(query, name).map(Value::String), other);
            if x.is_finite() { x } else { other }
        };
        let asked = timeline::Query {
            limit: finite("limit", 100.0),
            offset: finite("offset", 0.0),
            self_test: param(query, "selfTest").as_deref() == Some("1"),
            kind,
        };
        data(timeline::page(
            &self.index,
            &self.sessions,
            &self.ledger,
            &asked,
        ))
    }
}
