// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `history` of the owner table: the routes that read, search, restore, tidy, export and import the saved
//! sessions, as `desktop/dev.ts` answers them. What only a running chat knows (which sessions are held, the activity
//! it records, that a chat lets go of a session to be deleted) is asked of the TypeScript engine, which holds the chats.
//!
//! Every route takes the UI token in its header only.

mod archive;
mod index;
mod list;
mod portable;
mod restore;
mod text;
mod timeline;
mod transfer;

#[cfg(test)]
mod differential;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transfer_differential;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::Notify;
use tokio::time::sleep;

use hyper::StatusCode;
use lucid_base::origin_guard::token_valid;
use lucid_base::scanner_sidecar::{
    GatePolicy, Limits, Scanner, scan_and_decide, scan_and_decide_large,
};
use lucid_session::util::{js_number, js_string, slice_utf16};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use self::archive::Policy;
use self::index::Index;
use self::list::{Folder, SpokeFilter};
use self::portable::{MAX_HISTORY_BYTES, Sanitizer};
use self::restore::Restored;
use self::transfer::{Blocked, Chats, Export, Gate, Import, Verdict};
use crate::internal::{self, CallError, InternalCalls, Live};
use crate::log::log;
use crate::settings_link::SettingsLink;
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
    /// The environment of the TypeScript engine, which decides which scanner is started.
    pub env: HashMap<String, String>,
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
    /// Started at the first export or import.
    scanner: Scanner,
    /// Held over one import.
    importing: Mutex<()>,
    /// Where the archive rule is stored.
    rule: Option<SettingsLink>,
    /// The activity files beside the sessions.
    steps: PathBuf,
    /// The last archive pass, for the policy panel.
    last_run: Mutex<Option<Value>>,
    /// The rule was saved, so the next pass is due soon.
    rearm: Notify,
}

/// The first archive pass after a start or a saved rule.
const ARCHIVE_FIRST: Duration = Duration::from_mins(2);
const ARCHIVE_EVERY: Duration = Duration::from_hours(6);

/// How long the Security panel may take to have a block.
const RECORD_WAIT: Duration = Duration::from_secs(30);
/// The longest `reason` of a block, in UTF-16 units.
const BLOCK_TEXT_MAX: usize = 4000;
/// The file travels JSON-escaped inside the request body: at most twice its size, plus the envelope.
const MAX_BODY: usize = 2 * MAX_HISTORY_BYTES + 4096;
/// The most ids one export takes.
const MAX_IDS: usize = 5000;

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
    Archive,
    Delete,
    /// `/api/sessions/archive-policy`, which a `POST` saves.
    Policy(bool),
    ArchiveNow,
    Timeline,
    TimelineSession,
    /// What an export could take.
    Transfer,
    Export,
    Import,
    /// A transfer route with the wrong method.
    NotAllowed,
    /// A method or a query the engine has no route for.
    Missing,
}

impl Plan {
    /// Whether the answer depends on the current workspace.
    pub(crate) fn needs_workspace(self) -> bool {
        matches!(
            self,
            Self::List
                | Self::Search
                | Self::ClearIngest
                | Self::Archived
                | Self::Archive
                | Self::Delete
                | Self::Transfer
                | Self::Export
                | Self::Import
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

/// The scopes of an export: the ids it takes and how the manifest records it.
struct Scope {
    ids: Vec<String>,
    kind: &'static str,
    lane: Option<String>,
}

/// A refusal of a transfer route.
fn fail(status: StatusCode, error: &str) -> Answer {
    Answer::Status(status, json!({ "ok": false, "error": error }).to_string())
}

/// The name of the project folder.
fn project_of(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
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
            env,
        } = config;
        let omp = home.join(".omp");
        let steps = env
            .get("LUCID_STEPS_DIR")
            .filter(|dir| !dir.is_empty())
            .map_or_else(|| omp.join("lucid-steps"), PathBuf::from);
        let scanner = Scanner::new(env, folder.to_string_lossy(), Limits::default());
        Self {
            scanner,
            importing: Mutex::new(()),
            rule: None,
            steps,
            last_run: Mutex::new(None),
            rearm: Notify::new(),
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

    /// Reads and saves the archive rule through `settings`.
    #[must_use]
    pub fn with_settings(mut self, settings: SettingsLink) -> Self {
        self.rule = Some(settings);
        self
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
            "/api/session/archive" => posted(Plan::Archive),
            "/api/session/delete" => posted(Plan::Delete),
            "/api/sessions/archive-policy" => Plan::Policy(post),
            "/api/sessions/archive-now" => posted(Plan::ArchiveNow),
            "/api/timeline" => Plan::Timeline,
            "/api/timeline/session" => posted(Plan::TimelineSession),
            "/api/sessions/transfer" if method == "GET" => Plan::Transfer,
            "/api/sessions/export" if post => Plan::Export,
            "/api/sessions/import" if post => Plan::Import,
            "/api/sessions/transfer" | "/api/sessions/export" | "/api/sessions/import" => {
                Plan::NotAllowed
            }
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
        if plan == Plan::NotAllowed {
            return fail(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        }
        let cwd = if plan.needs_workspace() {
            match self.workspace.current() {
                Ok(now) => Some(now),
                Err(e) => {
                    log(format_args!("history: the settings cannot be read: {e}"));
                    return Answer::internal_error();
                }
            }
        } else {
            None
        };
        let folder = cwd.as_deref().map(|cwd| Folder::new(cwd, &self.home));
        if let (Plan::Transfer | Plan::Export | Plan::Import, Some(cwd), Some(folder)) =
            (plan, &cwd, &folder)
        {
            return self.transfer(plan, body, cwd, folder);
        }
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
            (Plan::Archive, _) => {
                let (Some(cwd), Some(body)) = (cwd.as_deref(), object(body)) else {
                    return Answer::internal_error();
                };
                self.archive(&id_of(&body), cwd)
            }
            (Plan::Delete, _) => {
                let (Some(cwd), Some(body)) = (cwd.as_deref(), object(body)) else {
                    return Answer::internal_error();
                };
                self.delete(&id_of(&body), cwd)
            }
            (Plan::Policy(save), _) => self.policy(save.then_some(body)),
            (Plan::ArchiveNow, _) => self.archive_now().map_or_else(|refusal| refusal, data),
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

    /// Which sessions are held.
    fn held(&self, id: &str, release: internal::Release) -> Result<internal::Held, Answer> {
        Handle::current()
            .block_on(self.calls.held_sessions(id, release))
            .map_err(|e| Answer::Unasked(e.to_string()))
    }

    /// `/api/session/archive`. A session a chat holds stays where it is.
    fn archive(&self, id: &str, cwd: &Path) -> Answer {
        let held = match self.held(id, internal::Release::Nothing) {
            Ok(held) => held,
            Err(refusal) => return refusal,
        };
        let refused = |error| data(json!({ "ok": false, "error": error }));
        if held.own.iter().any(|s| s == id) {
            return refused(
                "This session is open in Main or an agent. Switch away from it (or stop the agent) first.",
            );
        }
        if held.elsewhere.iter().any(|s| s == id) {
            return refused(
                "This session is open in another LUCID window. Switch away from it there first.",
            );
        }
        let cwd = cwd.to_string_lossy();
        data(archive::archive(&self.index, &self.sessions, id, &cwd))
    }

    /// `/api/session/delete`. An agent's session is not taken from it; the main chat's is let go of first.
    fn delete(&self, id: &str, cwd: &Path) -> Answer {
        let release = if id.is_empty() {
            internal::Release::Nothing
        } else {
            internal::Release::Main
        };
        let held = match self.held(id, release) {
            Ok(held) => held,
            Err(refusal) => return refusal,
        };
        if let Some(agent) = held.holder {
            let error = format!(
                "This session is running in agent \"{agent}\". Stop that agent first, then delete it."
            );
            return data(json!({ "ok": false, "error": error }));
        }
        let cwd = cwd.to_string_lossy();
        let done = archive::delete(&self.index, &self.sessions, id, &cwd);
        if done["ok"] == true {
            archive::delete_steps(&self.steps, id);
        }
        data(done)
    }

    /// The stored archive rule.
    fn stored_policy(&self) -> Result<Policy, Answer> {
        let values = self
            .rule
            .as_ref()
            .and_then(|rule| rule.values().ok())
            .ok_or_else(Answer::internal_error)?;
        Ok(Policy::of(values.get("sessionArchive")))
    }

    /// One pass of `policy` over every folder's sessions.
    fn pass(&self, policy: Policy, how: archive::Pass) -> Result<archive::Run, Answer> {
        let held = self.held("", internal::Release::Nothing)?;
        let keep = held.own.into_iter().chain(held.elsewhere).collect();
        let spokes = held.spokes.into_iter().collect();
        Ok(archive::pass(
            &self.index,
            &self.sessions,
            policy,
            &keep,
            &spokes,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
                * 1000.0,
            how,
        ))
    }

    /// A pass by the stored rule, remembered for the panel.
    fn archive_now(&self) -> Result<Value, Answer> {
        let run = self.pass(self.stored_policy()?, archive::Pass::Move)?;
        let at = js::now_ms();
        let value = run.value(u64::try_from(at).ok());
        *self.last_run.lock().unwrap_or_else(PoisonError::into_inner) = Some(value.clone());
        Ok(value)
    }

    /// `/api/sessions/archive-policy`: the rule, what it would put away, and the last pass. A `body` is saved first.
    fn policy(&self, body: Option<&[u8]>) -> Answer {
        if let Some(body) = body {
            let Ok(posted) = lucid_base::json::from_slice::<Value>(body) else {
                return Answer::internal_error();
            };
            let rule = Policy::of(Some(&posted)).value();
            let Some(link) = &self.rule else {
                return Answer::internal_error();
            };
            let saved = Handle::current().block_on(link.change(move |values| {
                values.insert("sessionArchive".to_owned(), rule);
            }));
            if let Err(e) = saved {
                let body = json!({ "ok": false, "error": e.to_string() });
                return Answer::Json(body.to_string());
            }
            self.rearm.notify_one();
        }
        let policy = match self.stored_policy() {
            Ok(policy) => policy,
            Err(refusal) => return refusal,
        };
        match self.pass(policy, archive::Pass::DryRun) {
            Ok(would) => {
                let last = self.last_run.lock().unwrap_or_else(PoisonError::into_inner);
                data(json!({
                    "policy": policy.value(),
                    "wouldArchive": would.candidates,
                    "lastRun": *last,
                }))
            }
            Err(refusal) => refusal,
        }
    }

    /// The rule run on its own (`scheduleAutoArchive`): two minutes after the start or a saved rule, then every six
    /// hours, while `ours` says that the group is this program's. Never returns.
    pub(crate) async fn keep_archiving(self: Arc<Self>, ours: impl Fn() -> bool + Send) {
        let mut wait = ARCHIVE_FIRST;
        loop {
            tokio::select! {
                () = sleep(wait) => {}
                () = self.rearm.notified() => {
                    wait = ARCHIVE_FIRST;
                    continue;
                }
            }
            wait = ARCHIVE_EVERY;
            if !ours() {
                continue;
            }
            let history = Arc::clone(&self);
            let done = tokio::task::spawn_blocking(move || {
                if history.stored_policy().is_ok_and(|p| p.auto)
                    && let Err(Answer::Unasked(why)) = history.archive_now()
                {
                    log(format_args!("history: the archive pass failed: {why}"));
                }
            });
            let _ = done.await;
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

    /// Which sessions the running chats hold, and the engine's version.
    fn live(&self) -> Result<Live, Answer> {
        Handle::current()
            .block_on(self.calls.live_sessions())
            .map_err(|e| Answer::Unasked(e.to_string()))
    }

    /// Every session a lane ran: the ledger's, plus the one it holds now.
    fn lane_sessions(&self, lane: &str, live: &Live) -> Vec<String> {
        let held = live
            .lanes
            .iter()
            .find(|l| l.id == lane)
            .and_then(|l| l.session_id.clone())
            .filter(|id| !id.is_empty());
        let mut seen = HashSet::new();
        timeline::ledger(&self.ledger)
            .into_iter()
            .filter(|r| r.lane_id == lane)
            .map(|r| r.session_id)
            .chain(held)
            .filter(|id| seen.insert(id.clone()))
            .collect()
    }

    /// The ids `scope` names. `None`: it names none of the three kinds.
    fn scope(&self, scope: &Value, folder: &Folder, live: &Live) -> Option<Scope> {
        let of = |ids, kind, lane| Some(Scope { ids, kind, lane });
        match scope["kind"].as_str()? {
            "project" => of(
                transfer::chat_ids(&self.index, &self.sessions, folder, Chats::All),
                "project",
                None,
            ),
            "lane" => {
                let lane = scope["laneId"].as_str().filter(|id| !id.is_empty())?;
                let name = live.lanes.iter().find(|l| l.id == lane);
                let name = name.map_or(lane, |l| &l.name).to_owned();
                of(self.lane_sessions(lane, live), "lane", Some(name))
            }
            "sessions" => {
                let ids = scope["ids"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|id| portable::is_session_id(id))
                    .take(MAX_IDS)
                    .map(str::to_owned)
                    .collect();
                of(ids, "sessions", None)
            }
            _ => None,
        }
    }

    /// A recorded session as a lane takes it up: its last `max` messages (whether the user's, and the text) and its
    /// turns (`sessionMessages`). An archived one comes back first.
    ///
    /// # Errors
    /// An archived session that cannot be restored.
    pub(crate) fn resume(
        &self,
        id: &str,
        max: usize,
    ) -> Result<(Vec<(bool, String)>, u64), String> {
        if let Some(restore::Restored::Failed(error)) =
            restore::restore(&self.index, &self.sessions, id)
        {
            return Err(error);
        }
        let archive = index::archive_root(&self.sessions);
        let found = (self.index.find(id, &self.sessions)).or_else(|| self.index.find(id, &archive));
        let content = found
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let (shown, turns) = text::messages(&String::from_utf8_lossy(&content));
        let skip = shown.len().saturating_sub(max);
        let shown = shown.into_iter().skip(skip).map(|m| (m.user, m.text));
        Ok((shown.collect(), turns))
    }

    /// Why review notes may not go to a lane, when the scan blocks them or cannot run. A block is recorded.
    pub(crate) fn blocks_notes(&self, text: &str) -> Option<String> {
        let decision = scan_and_decide_large(&self.scanner, text, &GatePolicy::default());
        if !decision.block() {
            return None;
        }
        let reason = decision.reason().to_owned();
        self.record(&Blocked {
            tool: "lane-review",
            severity: "high",
            findings: slice_utf16(&reason, 200).to_owned(),
            reason: reason.clone(),
            session_id: None,
        });
        Some(reason)
    }

    fn scan(&self, text: &str) -> Verdict {
        let decision = scan_and_decide(&self.scanner, text, &GatePolicy::default());
        let reason = decision.reason().to_owned();
        if decision.fail_closed() {
            Verdict::Unavailable { reason }
        } else if decision.block() || !decision.findings().is_empty() {
            let count = decision.findings().len();
            Verdict::Findings { reason, count }
        } else {
            Verdict::Clean
        }
    }

    /// Records a block; the request goes on if the panel cannot be told.
    fn record(&self, block: &Blocked) {
        let told = internal::Block {
            tool: block.tool,
            severity: block.severity,
            findings: &block.findings,
            reason: slice_utf16(&block.reason, BLOCK_TEXT_MAX),
            session_id: block.session_id.as_deref(),
        };
        let sent = Handle::current().block_on(async {
            tokio::time::timeout(RECORD_WAIT, self.calls.record_block(&told)).await
        });
        if !matches!(sent, Ok(Ok(()))) {
            log(format_args!(
                "history: a block of {} may not be recorded",
                block.tool
            ));
        }
    }

    /// `/api/sessions/transfer`, `/export` and `/import`.
    fn transfer(&self, plan: Plan, body: &[u8], cwd: &Path, folder: &Folder) -> Answer {
        if plan == Plan::Transfer {
            let live = match self.live() {
                Ok(live) => live,
                Err(refusal) => return refusal,
            };
            let lanes: Vec<Value> = live
                .lanes
                .iter()
                .map(|l| {
                    let sessions = self.lane_sessions(&l.id, &live).len();
                    json!({ "id": l.id, "name": l.name, "sessions": sessions })
                })
                .collect();
            let sessions =
                transfer::chat_ids(&self.index, &self.sessions, folder, Chats::Readable).len();
            return data(
                json!({ "project": project_of(cwd), "sessions": sessions, "lanes": lanes }),
            );
        }
        let asked = (body.len() <= MAX_BODY)
            .then(|| lucid_base::json::from_slice::<Value>(body).ok())
            .flatten()
            .filter(Value::is_object);
        let Some(asked) = asked else {
            return fail(StatusCode::BAD_REQUEST, "a JSON body is required");
        };
        let sanitizer = Sanitizer {
            home: self.home.to_string_lossy().into_owned(),
        };
        let gate = Gate {
            scan: &|text| self.scan(text),
            record: &|block| self.record(block),
        };
        let now = js::iso(js::now_ms());
        if plan == Plan::Import {
            let Some(file) = asked["file"].as_str().filter(|f| !f.is_empty()) else {
                return fail(StatusCode::BAD_REQUEST, "a history file is required");
            };
            let dir_name = list::omp_session_dir_name(cwd, &self.home, &std::env::temp_dir());
            let cwd = cwd.to_string_lossy();
            let to = Import {
                cwd: &cwd,
                dir_name: &dir_name,
                imported_at: &now,
            };
            // One at a time: the same file sent twice finds what the first one wrote.
            let _turn = self
                .importing
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let done = transfer::import(&self.index, &self.sessions, file, &to, &sanitizer, &gate);
            return data(done);
        }
        let live = match self.live() {
            Ok(live) => live,
            Err(refusal) => return refusal,
        };
        let Some(scope) = self.scope(&asked["scope"], folder, &live) else {
            return fail(
                StatusCode::BAD_REQUEST,
                r#"scope must be { kind: "project" }, { kind: "lane", laneId } or { kind: "sessions", ids }"#,
            );
        };
        let project = project_of(cwd);
        let ask = Export {
            ids: &scope.ids,
            kind: scope.kind,
            lane: scope.lane.as_deref(),
            marking: asked["marking"].as_str().unwrap_or_default(),
            include_images: asked["includeImages"] == true,
            skip_throwaways: scope.kind == "project",
            created_at: &now,
            app_version: &live.app_version,
            project: &project,
        };
        data(transfer::export(
            &self.index,
            &self.sessions,
            &ask,
            &sanitizer,
            &gate,
        ))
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
