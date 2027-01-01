// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` of the owner table, answered by this program with the answers of `desktop/dev.ts`: the Reports
//! list and its moves, the engineering brief with its exports and audio, the model evaluations and the repositories a
//! report can be about.
//!
//! Two things the TypeScript engine still does, as lent routes of the group:
//!
//! - Archiving, restoring and deleting an After-Action Report: those files are in `<workspace>/.omp/loops`, which the
//!   group `center` writes.
//! - `GET /api/compliance/report`.
//!
//! What a report needs of the engine that runs beside this program it asks over that engine's socket file: the names of
//! the saved keys, the speech of the podcast, a clone, the audit record of each reach-out and a changed setting.
//!
//! The built-in table gives the group to this program, and every front door on a data folder may own it at once: each
//! write here is a rename, a removal, an appended line or made under a report copy's own lock.

mod audio;
mod brief;
mod eval;
mod repos;

pub(crate) use repos::saved_names;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::body::Bytes;
use hyper::{Method, StatusCode};
use lucid_base::origin_guard::token_valid;
use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::report_store::{BriefStore, Shelf};
use lucid_policy::incident_store::engine_data_root;
use lucid_session::util::{js_num as number, js_string};
use lucid_settings::FileError;
use lucid_settings::change::Object;
use lucid_workspace::repo_collect::ReportCollector;
use lucid_workspace::report_copy::ReportCopies;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::internal::InternalCalls;
use crate::log::log;
use crate::owner_switch::{Guard, Guards};
use crate::owners::{Owner, OwnerTable};
use crate::proxy::Refusal;
use crate::settings_link::SettingsLink;
use crate::workspace::{Workspace, settings_file};

/// The largest body of a brief's archive, restore or delete. A larger one is refused.
pub(crate) const CHANGE_MAX: u64 = 64 * 1024;

/// What this program needs to know to answer for the group.
#[derive(Clone)]
#[non_exhaustive]
pub struct Config {
    /// The home folder: `~/.omp` and the default workspace are in it.
    pub home: PathBuf,
    /// The checkout or install folder of the TypeScript engine, its working folder, and the default workspace when it
    /// is a git repo.
    pub folder: PathBuf,
    /// The settings file, which names the current workspace.
    pub settings: PathBuf,
    /// The UI token of this start.
    pub ui_token: String,
    /// The engine's environment: git and the programs it starts get it without the keys, and the data folder and the
    /// addresses of the speech servers are read from it. `gh` inherits the whole environment of this program, keys
    /// and all, as the engine's does.
    pub env: HashMap<String, String>,
}

/// The environment and the token are never printed.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("home", &self.home)
            .field("folder", &self.folder)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// The settings file is the one [`settings_file`] gives for `env`.
    pub fn new(
        home: PathBuf,
        folder: PathBuf,
        env: HashMap<String, String>,
        ui_token: String,
    ) -> Self {
        let settings = settings_file(&home, &folder, |name| env.get(name).map(OsString::from));
        Self {
            home,
            folder,
            settings,
            ui_token,
            env,
        }
    }

    /// A variable that is set to something.
    fn var(&self, name: &str) -> Option<&str> {
        self.env
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// `engineDataRoot()`.
    fn data_root(&self) -> Option<PathBuf> {
        let root = self.var("LUCID_DATA_ROOT").unwrap_or_default();
        engine_data_root(Some(root), self.home.to_str())
    }

    /// The report copies of an engine: in its data folder, else in `personalBaseDir()`.
    fn copies(&self) -> ReportCopies {
        let personal = self
            .var("LUCID_PERSONAL_DIR")
            .map_or_else(|| self.home.join(".omp"), |named| self.folder.join(named));
        ReportCopies::new(self.data_root().as_deref(), &personal)
    }
}

/// What happens with one request of the group.
#[derive(Debug, PartialEq)]
pub(crate) enum Plan {
    /// The TypeScript engine answers.
    Pass,
    /// It does not carry the UI token.
    Refuse,
    /// `/api/compliance/report` with another method than `GET`.
    NotAllowed,
    /// This program reads the body and answers when it names a brief; else the engine gets it.
    Change(Change),
    /// This program answers.
    Answer(Job),
}

/// A request this program answers.
#[derive(Debug, PartialEq)]
pub(crate) enum Job {
    /// `/api/reports`: the workspace's reports and the briefs.
    List(Shelf),
    /// `/api/report`: one of them.
    One {
        kind: Option<String>,
        rel: String,
        shelf: Shelf,
    },
    /// `/api/brief`.
    Brief(brief::Query),
    /// `/api/brief/ckl`.
    Ckl,
    /// `/api/brief/poam`.
    Poam,
    /// `POST /api/brief/audio`.
    Audio,
    /// `POST /api/eval/report`.
    EvalReport,
    /// `POST /api/eval/rollup`.
    Rollup,
    /// `/api/report/repos`.
    Repos,
    /// `POST /api/report/repos/add`.
    AddRepo,
}

impl Job {
    /// Whether the answer is made from the request's body.
    pub(crate) fn reads_body(&self) -> bool {
        match self {
            Self::Brief(query) => query.post,
            Self::Audio | Self::EvalReport | Self::AddRepo => true,
            _ => false,
        }
    }

    /// Whether the answer depends on the current workspace or the settings.
    pub(crate) fn needs_workspace(&self) -> bool {
        match self {
            Self::One { kind, .. } => kind.as_deref() != Some("brief"),
            Self::EvalReport | Self::Rollup => false,
            _ => true,
        }
    }
}

/// A change of a brief.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Archive,
    Restore,
    Delete,
}

/// The parts of a request that decide.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: &'a str,
    pub(crate) query: Option<&'a str>,
    /// `x-lucid-token`.
    pub(crate) token: Option<&'a str>,
}

/// An answer of this program.
#[derive(Debug)]
pub(crate) enum Answer {
    /// As `json()` of the engine writes it.
    Json(Bytes),
    /// It cannot be made: what the front door answers to a request it could not pass on for this reason.
    Refused(Refusal),
}

/// How the front door asks the engine of this program: method, path and JSON body, with the UI token and the mark of
/// a request this program passes on. It gives the status and the body, or why there is no answer.
pub(crate) type AskEngine = Box<
    dyn Fn(
            Method,
            &'static str,
            Bytes,
        ) -> Pin<Box<dyn Future<Output = Result<(StatusCode, Bytes), Refusal>> + Send>>
        + Send
        + Sync,
>;

/// What this program asks the engine it started for.
struct EngineLink {
    calls: InternalCalls,
    settings: SettingsLink,
}

/// The group's state.
pub struct Reports {
    config: Config,
    briefs: BriefStore,
    workspace: Workspace,
    copies: ReportCopies,
    collector: ReportCollector,
    /// The last generated brief's update and role: the podcast and the Security exports describe that report.
    last: Mutex<Option<Arc<brief::Last>>>,
    engine: Option<EngineLink>,
    ask: OnceLock<AskEngine>,
    /// The TypeScript engine has come up once in this run.
    engine_came_up: AtomicBool,
}

impl fmt::Debug for Reports {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reports")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Reports {
    /// The group on the files that `config` names. Reads nothing yet.
    pub fn new(config: Config) -> Self {
        Self {
            briefs: BriefStore::under_home(&config.home),
            workspace: Workspace::new(
                config.home.clone(),
                config.folder.clone(),
                config.settings.clone(),
            ),
            copies: config.copies(),
            collector: ReportCollector::default(),
            last: Mutex::default(),
            engine: None,
            ask: OnceLock::new(),
            engine_came_up: AtomicBool::new(false),
            config,
        }
    }

    /// With `calls` a repository is cloned and each reach-out of a report goes into the audit, and `settings` reads the
    /// settings and stores the list of report repositories. Without them nothing is cloned or added, no reach-out is
    /// recorded, and the settings count as empty.
    #[must_use]
    pub fn with_engine(mut self, calls: InternalCalls, settings: SettingsLink) -> Self {
        self.engine = Some(EngineLink { calls, settings });
        self
    }

    /// The UI token of this start.
    pub(crate) fn ui_token(&self) -> &str {
        &self.config.ui_token
    }

    /// Sets how the engine is asked. The first one counts.
    pub(crate) fn ask_with(&self, ask: AskEngine) {
        let _ = self.ask.set(ask);
    }

    /// Notes that the TypeScript engine has come up.
    pub(crate) fn engine_is_up(&self) {
        self.engine_came_up.store(true, Ordering::Release);
    }

    /// Whether [`Reports::engine_is_up`] was ever said.
    pub(crate) fn engine_came_up(&self) -> bool {
        self.engine_came_up.load(Ordering::Acquire)
    }

    /// Makes the two clean-ups of the report copies (`cleanCopies`, `removeOldCopies`) each time `served`, the owners
    /// that count, gives this program the group, and forgets the last brief when the group goes: the next one is made
    /// by the TypeScript engine. A young copy is looked at again `busy` later ([`CLEAN_BUSY`]), if the group is still
    /// this program's. The group does not go during a look, for which it takes a guard of `guards`. Returns when the
    /// sender of `served` is gone.
    ///
    /// [`CLEAN_BUSY`]: lucid_workspace::report_copy::CLEAN_BUSY
    pub async fn clean_when_owned(
        self: Arc<Self>,
        served: watch::Receiver<OwnerTable>,
        guards: Guards,
        busy: Duration,
    ) {
        let look = move |copies: &ReportCopies| copies.clean_copies(busy);
        self.look_when_owned(served, guards, busy, look).await;
    }

    /// [`Self::clean_when_owned`] with `look` as the clean-up of the young copies, which says whether one is left.
    async fn look_when_owned(
        self: Arc<Self>,
        mut served: watch::Receiver<OwnerTable>,
        guards: Guards,
        busy: Duration,
        look: impl Fn(&ReportCopies) -> bool + Clone + Send + 'static,
    ) {
        let mut owned = false;
        // As for the incidents: the owners are sent anew at every start of the engine, once the group's lock is taken.
        while served.changed().await.is_ok() {
            let owns = owns_the_group(&served.borrow_and_update());
            if !owns {
                // No request of the group is at work here when it goes, so none sets the brief after this.
                *self.last.lock().unwrap_or_else(PoisonError::into_inner) = None;
            }
            // Waited for while a change of owner is under way.
            if owns
                && !owned
                && let Some(at_work) = guards.take(&served, "reports", Duration::MAX).await
            {
                let reports = Arc::clone(&self);
                let look = look.clone();
                tokio::spawn(reports.clean(served.clone(), guards.clone(), at_work, busy, look));
            }
            owned = owns;
        }
    }

    /// The clean-ups of one time this program got the group, the first of them under `at_work`.
    async fn clean(
        self: Arc<Self>,
        served: watch::Receiver<OwnerTable>,
        guards: Guards,
        at_work: Guard,
        busy: Duration,
        look: impl Fn(&ReportCopies) -> bool + Clone + Send + 'static,
    ) {
        let (reports, first_look) = (Arc::clone(&self), look.clone());
        let first = tokio::task::spawn_blocking(move || {
            let _at_work = at_work;
            let young = first_look(&reports.copies);
            reports.copies.remove_old_copies();
            young
        });
        let mut young = first.await.unwrap_or(false);
        while young {
            tokio::time::sleep(busy).await;
            // Waited for while a change of owner is under way; none when the group has gone.
            let Some(at_work) = guards.take(&served, "reports", Duration::MAX).await else {
                return;
            };
            let (reports, look) = (Arc::clone(&self), look.clone());
            let next = tokio::task::spawn_blocking(move || {
                let _at_work = at_work;
                look(&reports.copies)
            });
            young = next.await.unwrap_or(false);
        }
    }

    pub(crate) fn plan(&self, asked: Asked<'_>) -> Plan {
        // `url.searchParams.get(name)`: the first one.
        let get = |name: &str| {
            url::form_urlencoded::parse(asked.query.unwrap_or_default().as_bytes())
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.into_owned())
        };
        let which = || {
            if get("archived").as_deref() == Some("1") {
                Shelf::Archived
            } else {
                Shelf::Active
            }
        };
        let plan = match (asked.method, asked.path) {
            (_, "/api/reports") => Plan::Answer(Job::List(which())),
            (_, "/api/report") => Plan::Answer(Job::One {
                kind: get("kind"),
                rel: get("rel").unwrap_or_default(),
                shelf: which(),
            }),
            (method, "/api/brief") => Plan::Answer(Job::Brief(brief::Query {
                post: method == "POST",
                role: get("role"),
                since: get("since"),
                save: get("save").as_deref() == Some("1"),
            })),
            (_, "/api/brief/ckl") => Plan::Answer(Job::Ckl),
            (_, "/api/brief/poam") => Plan::Answer(Job::Poam),
            ("POST", "/api/brief/audio") => Plan::Answer(Job::Audio),
            ("POST", "/api/eval/report") => Plan::Answer(Job::EvalReport),
            ("POST", "/api/eval/rollup") => Plan::Answer(Job::Rollup),
            (_, "/api/report/repos") => Plan::Answer(Job::Repos),
            ("POST", "/api/report/repos/add") => Plan::Answer(Job::AddRepo),
            ("POST", "/api/report/archive") => Plan::Change(Change::Archive),
            ("POST", "/api/report/restore") => Plan::Change(Change::Restore),
            ("POST", "/api/report/delete") => Plan::Change(Change::Delete),
            ("GET", "/api/compliance/report") => Plan::Pass,
            (_, "/api/compliance/report") => Plan::NotAllowed,
            _ => return Plan::Pass,
        };
        if token_valid(asked.token, &self.config.ui_token) {
            plan
        } else {
            Plan::Refuse
        }
    }

    /// The answer to `job`; `body` is the request's when [`Job::reads_body`].
    ///
    /// # Errors
    /// The answer was not made: the program failed.
    pub(crate) async fn run(self: Arc<Self>, job: Job, body: Bytes) -> Result<Answer, String> {
        match job {
            Job::List(which) => self.blocking(move |reports| reports.list(which)).await,
            Job::One {
                kind,
                rel,
                shelf: which,
            } => {
                self.blocking(move |reports| reports.one(kind.as_deref(), &rel, which))
                    .await
            }
            Job::Brief(query) => self.brief(query, body).await,
            Job::Ckl => self.blocking(Self::ckl).await,
            Job::Poam => self.blocking(Self::poam).await,
            Job::Audio => self.audio(body).await,
            Job::EvalReport => self.blocking(move |r| r.eval_report(&body)).await,
            Job::Rollup => self.blocking(Self::rollup).await,
            Job::Repos => self.repos().await,
            Job::AddRepo => self.add_repo(body).await,
        }
    }

    /// `work` on a thread that may block.
    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> T + Send + 'static,
    ) -> Result<T, String> {
        let reports = Arc::clone(self);
        tokio::task::spawn_blocking(move || work(&reports))
            .await
            .map_err(|e| format!("the answer was not made: {e}"))
    }

    /// Asks the engine, see [`AskEngine`].
    async fn ask(
        &self,
        method: Method,
        path: &'static str,
        body: Bytes,
    ) -> Result<(StatusCode, Bytes), Refusal> {
        match self.ask.get() {
            Some(ask) => ask(method, path, body).await,
            None => Err(Refusal::Unreachable("there is no way to it".to_owned())),
        }
    }

    /// Saves `markdown` as a new brief of `role`, whose id is the time in ms as `id` writes it. While a brief of that
    /// name is there, saved by this program or another LUCID, the next millisecond's is taken. The id, and the file's
    /// name when it was written. Blocks.
    fn save_brief(
        &self,
        role: &str,
        markdown: &str,
        id: impl Fn(i64) -> String,
    ) -> (String, Option<String>) {
        let mut at = now_ms();
        loop {
            let name = id(at);
            match self.briefs.save(&name, role, markdown) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => at += 1,
                saved => return (name, saved.ok()),
            }
        }
    }

    /// The settings as the file has them now, none without a link to their owner.
    fn settings(&self) -> Result<Object, FileError> {
        self.engine
            .as_ref()
            .map_or_else(|| Ok(Object::new()), |engine| engine.settings.values())
    }

    /// `currentWorkspace()`, or the answer when the settings cannot be read.
    fn current_workspace(&self) -> Result<PathBuf, Answer> {
        self.workspace.current().map_err(|e| {
            log(format_args!("reports: the settings cannot be read: {e}"));
            internal_error()
        })
    }

    fn loops(&self, workspace: &Path) -> GoalStore {
        GoalStore::new(workspace).with_home(&self.config.home)
    }

    /// `/api/reports`. Blocks.
    fn list(&self, which: Shelf) -> Answer {
        let workspace = match self.current_workspace() {
            Ok(workspace) => workspace,
            Err(answer) => return answer,
        };
        let mut items: Vec<(f64, String)> = self
            .loops(&workspace)
            .list_reports(50, which)
            .into_iter()
            .map(|r| {
                (
                    r.updated_at_ms,
                    format!(
                        r#"{{"kind":"aar","id":{},"title":{},"outcome":{},"role":"","updatedAt":{},"rel":{}}}"#,
                        quote(&r.id),
                        quote(&r.goal),
                        quote(&r.outcome),
                        number(r.updated_at_ms),
                        quote(&r.rel)
                    ),
                )
            })
            .collect();
        items.extend(self.briefs.list(50, which).into_iter().map(|b| {
            (
                b.updated_at_ms,
                format!(
                    r#"{{"kind":"brief","id":{},"title":{},"outcome":"","role":{},"updatedAt":{},"rel":{}}}"#,
                    quote(&b.id),
                    quote(&b.title),
                    quote(&b.role),
                    number(b.updated_at_ms),
                    quote(&b.rel)
                ),
            )
        }));
        items.sort_by(|a, b| b.0.total_cmp(&a.0));
        let items: Vec<String> = items.into_iter().map(|(_, item)| item).collect();
        Answer::Json(format!(r#"{{"ok":true,"data":[{}]}}"#, items.join(",")).into())
    }

    /// `/api/report`. Blocks.
    fn one(&self, kind: Option<&str>, rel: &str, which: Shelf) -> Answer {
        let markdown = if kind == Some("brief") {
            self.briefs.read(rel, which)
        } else {
            match self.current_workspace() {
                Ok(workspace) => self.loops(&workspace).read_report(rel),
                Err(answer) => return answer,
            }
        };
        let Ok(markdown) = markdown else {
            return Answer::Json(Bytes::from_static(
                br#"{"ok":false,"error":"report not found"}"#,
            ));
        };
        let kind = kind.map_or_else(|| "null".to_owned(), quote);
        Answer::Json(
            format!(
                r#"{{"ok":true,"data":{{"kind":{kind},"rel":{},"markdown":{}}}}}"#,
                quote(rel),
                quote(&markdown)
            )
            .into(),
        )
    }

    /// The answer to a change when its body names a brief, `None` when the engine has to have it. Blocks.
    pub(crate) fn change(&self, change: Change, body: &[u8]) -> Option<Bytes> {
        let Some(Value::Object(b)) = posted(body) else {
            return None;
        };
        if b.get("kind").and_then(Value::as_str) != Some("brief") {
            return None;
        }
        // `String(b.rel ?? "")`.
        let rel = b
            .get("rel")
            .filter(|rel| !rel.is_null())
            .map_or_else(String::new, js_string);
        let answer = match change {
            Change::Archive => {
                format!(r#"{{"ok":true,"data":{{"archived":{}}}}}"#, self.briefs.archive(&rel).is_ok())
            }
            Change::Restore => {
                format!(r#"{{"ok":true,"data":{{"restored":{}}}}}"#, self.briefs.restore(&rel).is_ok())
            }
            Change::Delete if self.briefs.delete(&rel).is_ok() => {
                r#"{"ok":true,"data":{"deleted":true}}"#.to_owned()
            }
            Change::Delete => r#"{"ok":false,"data":{"deleted":false},"error":"only archived reports can be permanently deleted"}"#.to_owned(),
        };
        Some(answer.into())
    }
}

/// Whether `served` gives this program the group.
fn owns_the_group(served: &OwnerTable) -> bool {
    served
        .groups()
        .any(|g| g.name() == "reports" && g.owner() == Owner::Rust)
}

/// What `await req.json()` gives, `None` where the route then fails: for a text that is not JSON, and for `null`, whose
/// fields cannot be read.
fn posted(body: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    lucid_base::json::parse(text).ok().filter(|v| !v.is_null())
}

/// `value` as the body of an answer.
fn json(value: &impl Serialize) -> Answer {
    serde_json::to_vec(value).map_or_else(|_| internal_error(), |body| Answer::Json(body.into()))
}

/// What the engine answers when a route fails.
fn internal_error() -> Answer {
    Answer::Json(Bytes::from_static(
        br#"{"ok":false,"error":"internal error"}"#,
    ))
}

/// `Date.now()`.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// `JSON.stringify` of a string.
fn quote(s: &str) -> String {
    Value::from(s).to_string()
}

/// The git settings' environment, which git takes in a fixed order.
fn sorted(env: &HashMap<String, String>) -> BTreeMap<String, String> {
    env.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[cfg(test)]
mod tests {
    use tokio::runtime::Handle;
    use tokio::sync::mpsc;

    use super::*;

    fn reports() -> Reports {
        Reports::new(Config::new(
            "/nohome".into(),
            "/nofolder".into(),
            HashMap::new(),
            "t".into(),
        ))
    }

    fn plan(reports: &Reports, method: &str, path: &str, token: Option<&str>) -> Plan {
        reports.plan(Asked {
            method,
            path,
            query: None,
            token,
        })
    }

    /// Each look, the first one and a later one, keeps the group here until it is over.
    #[tokio::test]
    async fn a_look_at_the_copies_holds_the_group() {
        let guards = Guards::default();
        let table = |owners| OwnerTable::embedded().with_owners(owners).expect("a table");
        let (owners, served) = watch::channel(table(r#"{ "reports": "typescript" }"#));
        let (seen, mut looks) = mpsc::unbounded_channel();
        let (runtime, change) = (Handle::current(), guards.clone());
        let look = move |_: &ReportCopies| {
            // Whether a change of owner could be made while this look is under way.
            let free = runtime.block_on(change.hold(Duration::ZERO)).is_some();
            let _ = seen.send(free);
            // A young copy is left.
            true
        };
        let busy = Duration::from_millis(1);
        tokio::spawn(Arc::new(reports()).look_when_owned(served, guards, busy, look));
        owners.send_replace(table(r#"{ "reports": "rust" }"#));
        for nth in ["first", "later"] {
            assert_eq!(looks.recv().await, Some(false), "the {nth} look");
        }
        owners.send_replace(table(r#"{ "reports": "typescript" }"#));
    }

    #[test]
    fn head_is_answered_as_get_and_a_missing_token_is_refused() {
        let reports = reports();
        for path in ["/api/reports", "/api/report/repos", "/api/brief/ckl"] {
            let head = plan(&reports, "HEAD", path, Some("t"));
            assert_eq!(head, plan(&reports, "GET", path, Some("t")), "{path}");
            assert!(matches!(head, Plan::Answer(_)), "{path}");
            assert_eq!(plan(&reports, "HEAD", path, None), Plan::Refuse, "{path}");
        }
        assert_eq!(
            plan(&reports, "POST", "/api/report/delete", Some("t")),
            Plan::Change(Change::Delete)
        );
        assert_eq!(
            plan(&reports, "POST", "/api/report/delete", Some("no")),
            Plan::Refuse
        );
    }

    #[test]
    fn the_engine_answers_only_the_compliance_report_and_what_is_no_route() {
        let reports = reports();
        let asked = |method, path| plan(&reports, method, path, Some("t"));
        assert_eq!(asked("GET", "/api/compliance/report"), Plan::Pass);
        assert_eq!(asked("HEAD", "/api/compliance/report"), Plan::NotAllowed);
        assert_eq!(asked("GET", "/api/report/archive"), Plan::Pass);
        assert_eq!(
            plan(&reports, "GET", "/api/compliance/report", None),
            Plan::Refuse
        );
    }

    #[test]
    fn a_body_is_read_as_req_json_reads_it() {
        assert_eq!(
            posted(b"\xef\xbb\xbf{\"a\":1}"),
            Some(serde_json::json!({"a": 1}))
        );
        assert_eq!(
            posted(b"{\"a\":\"\xff\"}"),
            Some(serde_json::json!({"a": "\u{fffd}"}))
        );
        for refused in [&b"null"[..], b"", b"{", b"\xef\xbb\xbf\xef\xbb\xbf{}"] {
            assert_eq!(posted(refused), None, "{refused:?}");
        }
    }
}
