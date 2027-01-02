// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `app` route family of `bridge.ts`: scheduled jobs, the explain and trivia helpers, code activity, UI prefs,
//! bundled guide and game paths, intel news, system status and build identity.
//!
//! Failure semantics follow `bridge.ts`, not the typed client: the methods that `bridge.ts` wraps in `getData` or
//! `post` return `None` on any failure, and the fail-open reads (`systemStatus`, `buildInfo`) return `None` on a
//! malformed payload too. See `PORTING.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{ApiError, Client};

/// How a finished job run ended. A value from a newer engine reads as [`JobOutcome::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum JobOutcome {
    /// The run completed.
    Ok,
    /// The run failed.
    Error,
    /// The run hit its time limit.
    Timeout,
    /// LUCID closed, or the job changed hands, while it ran.
    Interrupted,
    /// The run waits on the user.
    Waiting,
    /// The job is suspended.
    Suspended,
    /// The run was cancelled.
    Cancelled,
    /// An outcome this client does not know.
    #[serde(other)]
    Unknown,
}

/// What a job does with fires missed while LUCID was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum MissedPolicy {
    /// Run once for the missed fires.
    RunOnce,
    /// Skip the missed fires.
    Skip,
    /// A policy this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// One past run of a job (`JobRunView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobRun {
    /// Epoch milliseconds the run started.
    pub started_at: f64,
    /// Epoch milliseconds the run ended, `None` while it runs.
    pub ended_at: Option<f64>,
    /// How it ended.
    pub outcome: JobOutcome,
    /// The lane it ran in.
    pub lane_id: Option<String>,
    /// A note the engine kept.
    pub note: Option<String>,
}

/// The lane a job targets (`JobView.target`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobTarget {
    /// The lane id, when the job pins one.
    pub lane_id: Option<String>,
    /// The lane's name.
    pub name: String,
    /// The working directory.
    pub cwd: String,
    /// The model, when pinned.
    pub model: Option<String>,
    /// The repository, when known.
    pub repo: Option<String>,
}

/// The OS task that runs a job while LUCID is closed (`JobView.osTask`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct OsTask {
    /// The engine's `process.platform`.
    pub platform: String,
    /// The OS task is registered.
    pub registered: bool,
    /// Why it is not, when the engine says.
    pub reason: Option<String>,
}

/// One scheduled job (`JobView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Job {
    /// Stable job id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The prompt the lane runs.
    pub prompt: String,
    /// The cron schedule.
    pub cron: String,
    /// Armed jobs fire on schedule.
    pub armed: bool,
    /// Whether the run may approve its own tool calls.
    pub auto_approve: bool,
    /// Time limit per run, in minutes.
    pub max_minutes: f64,
    /// What happens to missed fires.
    pub missed: MissedPolicy,
    /// Epoch milliseconds the job was created.
    pub created_at: f64,
    /// Epoch milliseconds of the last run.
    pub last_run_at: Option<f64>,
    /// Outcome of the last run.
    pub last_outcome: Option<JobOutcome>,
    /// The suspension reason, when suspended.
    pub suspended: Option<String>,
    /// Epoch milliseconds of the next fire, `None` when disarmed or suspended.
    pub next_fire_at: Option<f64>,
    /// Past runs.
    pub history: Vec<JobRun>,
    /// A one-time run, disarmed by the engine after its date.
    #[serde(default)]
    pub once: bool,
    /// The lane the job targets.
    pub target: JobTarget,
    /// The OS task, when the engine reports one.
    pub os_task: Option<OsTask>,
}

/// One upcoming fire across all armed jobs (`UpcomingFire`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct UpcomingFire {
    /// Epoch milliseconds of the fire.
    pub at: i64,
    /// The job that fires.
    pub job_id: String,
    /// The job's name.
    pub name: String,
    /// The lane it runs in.
    pub lane: String,
    /// The repository it works on.
    pub repo: String,
}

/// The "Run armed jobs while LUCID is closed" switch (`ExternalWakeView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ExternalWake {
    /// The user turned it on.
    pub user_on: bool,
    /// It is in effect.
    pub on: bool,
    /// Why it is off, when the engine says.
    pub off_reason: Option<String>,
    /// Managed policy pin: `on`, `off`, or unmanaged.
    pub managed: Option<ManagedPin>,
    /// The engine's `process.platform`.
    pub platform: Option<String>,
}

/// A managed-policy pin on the external wake switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ManagedPin {
    /// Pinned on.
    On,
    /// Pinned off.
    Off,
}

/// The `GET /api/jobs` data (`JobsData`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobsData {
    /// Every job.
    pub jobs: Vec<Job>,
    /// Ids of the jobs running now.
    pub running: Vec<String>,
    /// The next fires, earliest first.
    pub upcoming: Vec<UpcomingFire>,
    /// The external wake switch, absent from an older engine.
    pub external_wake: Option<ExternalWake>,
}

/// A lane a job can target (`JobTargetView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobTargetRow {
    /// The lane id.
    pub lane_id: String,
    /// The lane's name.
    pub name: String,
    /// The working directory.
    pub cwd: String,
    /// The model, when set.
    pub model: Option<String>,
    /// The lane is running now.
    pub live: bool,
    /// The repository, when known.
    pub repo: Option<String>,
}

/// `GET /api/jobs/targets`'s data.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct JobTargets {
    /// Live lanes first, then remembered ones.
    pub targets: Vec<JobTargetRow>,
}

/// The `POST /api/jobs/delete` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct JobDeleted {
    /// The job was removed.
    pub deleted: bool,
}

/// The `POST /api/jobs/run` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct JobStarted {
    /// The run started.
    pub started: bool,
}

/// The `POST /api/explain` answer (`explainCommand`). A refusal carries `error`, not a thrown failure.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct ExplainReply {
    /// The explanation was produced.
    pub ok: bool,
    /// The explanation text.
    pub text: Option<String>,
    /// The model that answered.
    pub model: Option<String>,
    /// Why it was refused or failed.
    pub error: Option<String>,
}

/// The opt-in context sources of a trivia re-seed (`TriviaSeedSources`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TriviaSeedSources {
    /// Session titles.
    pub sessions: bool,
    /// Knowledge-graph facts and names.
    pub kg: bool,
    /// Code-graph node names.
    pub codegraph: bool,
}

/// The body of `POST /api/trivia/reseed` (`triviaReseed`'s `opts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TriviaReseed {
    /// The model to generate with, empty for the engine default.
    pub model: String,
    /// The onboarding role the questions target.
    pub role: String,
    /// The opt-in context sources.
    pub sources: TriviaSeedSources,
}

/// One multiple-choice question (`TriviaQuestion`). `a` indexes the correct choice.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct TriviaQuestion {
    /// The topic label.
    pub topic: String,
    /// The question.
    pub q: String,
    /// The four choices.
    pub c: [String; 4],
    /// Index of the correct choice, 0 to 3.
    pub a: u8,
    /// The one-line explanation.
    pub x: String,
}

/// The `POST /api/trivia/reseed` answer (`TriviaSeedView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TriviaSeed {
    /// Generation succeeded.
    pub ok: bool,
    /// The generated questions.
    pub questions: Vec<TriviaQuestion>,
    /// How many questions.
    pub count: u32,
    /// The sources that contributed.
    pub used_sources: Vec<String>,
    /// The model that generated them.
    pub model: String,
    /// A policy refused the generation.
    pub blocked: Option<bool>,
    /// Why, when it failed or was blocked.
    pub reason: Option<String>,
}

/// One git workspace in the code-activity count (`CodeActivity.workspaces`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CodeWorkspace {
    /// Workspace name.
    pub name: String,
    /// Workspace path.
    pub path: String,
    /// Lines added this month.
    pub added: u64,
    /// Lines deleted this month.
    pub deleted: u64,
    /// Files changed this month.
    pub files: u64,
    /// Spend attributed to the workspace.
    pub spend: f64,
}

/// Month totals of the code-activity count (`CodeActivity.totals`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct CodeTotals {
    /// Lines added.
    pub added: u64,
    /// Lines deleted.
    pub deleted: u64,
    /// Files changed.
    pub files: u64,
}

/// The git diffstat for the current month (`CodeActivity`). Repo activity, not AI authorship (ADR-0030).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CodeActivity {
    /// Per-workspace counts.
    pub workspaces: Vec<CodeWorkspace>,
    /// Month totals.
    pub totals: CodeTotals,
    /// The month counted, `YYYY-MM`.
    pub month: String,
    /// Days in that month.
    pub days_in_month: u32,
    /// When git last counted (ISO 8601), `None` before the first count.
    pub counted_at: Option<String>,
}

/// One intel news item (`IntelNewsItemView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct IntelNewsItem {
    /// Headline.
    pub title: String,
    /// Feed name.
    pub source: String,
    /// Host of the article.
    pub host: String,
    /// Age in minutes, `None` when unknown.
    pub age_min: Option<f64>,
}

/// The intel news feed (`IntelNewsView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct IntelNews {
    /// The items.
    pub items: Vec<IntelNewsItem>,
    /// Epoch milliseconds the feed was fetched.
    pub fetched_at: i64,
    /// Served from a stale cache.
    pub stale: bool,
}

/// The engine's CPU and memory snapshot (`SystemStatusView.snap`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemSnapshot {
    /// CPU model string.
    pub cpu_model: String,
    /// Logical cores.
    pub cores: f64,
    /// Clock speed in MHz.
    #[serde(rename = "speedMHz")]
    pub speed_mhz: f64,
    /// CPU busy percentage, `None` before the first sample.
    pub cpu_busy_pct: Option<f64>,
    /// Total memory in MB.
    #[serde(rename = "memTotalMB")]
    pub mem_total_mb: f64,
    /// Free memory in MB.
    #[serde(rename = "memFreeMB")]
    pub mem_free_mb: f64,
}

/// The level of a system verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SystemLevel {
    /// Enough headroom.
    Ok,
    /// Under strain.
    Strained,
    /// Too constrained to run work.
    Blocked,
}

/// The engine's verdict on the machine (`SystemStatusView.verdict`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemVerdict {
    /// The level.
    pub level: SystemLevel,
    /// The CPU is weak for the work.
    pub weak_cpu: bool,
    /// Why, in the engine's words.
    pub reasons: Vec<String>,
}

/// One process group in the system status (`SystemStatusView.procs`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemProc {
    /// Process name.
    pub name: String,
    /// Instances.
    pub count: u32,
    /// Memory in MB.
    #[serde(rename = "memMB")]
    pub mem_mb: f64,
    /// CPU seconds, `None` when unknown.
    pub cpu_sec: Option<f64>,
}

/// `GET /api/system`'s data (`SystemStatusView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemStatus {
    /// The snapshot.
    pub snap: SystemSnapshot,
    /// The verdict.
    pub verdict: SystemVerdict,
    /// Process groups.
    pub procs: Vec<SystemProc>,
}

/// Which build flavor the engine runs (`BuildInfoView.flavor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BuildFlavor {
    /// The standard agent build.
    Agent,
    /// The Creator build.
    Creator,
}

/// Which Creator surfaces exist in this build (`BuildInfoView.features`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's features wire shape field for field"
)]
pub struct BuildFeatures {
    /// Creator mode.
    pub creator_mode: bool,
    /// The integration registry.
    pub integration_registry: bool,
    /// Local monitoring.
    pub local_monitoring: bool,
    /// The CPU and GPU odometer.
    pub cpu_gpu_odometer: bool,
    /// The creator library.
    pub creator_library: bool,
}

/// `GET /api/build-info`'s data (`BuildInfoView`). Names local paths; carries no credential.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BuildInfo {
    /// The build flavor.
    pub flavor: BuildFlavor,
    /// The only thing that may reveal a Creator surface (ADR-0279).
    pub creator_build: bool,
    /// The app id.
    pub app_id: String,
    /// The product name.
    pub product_name: String,
    /// The display name.
    pub display_name: String,
    /// The app version.
    pub version: String,
    /// The default engine port.
    pub default_port: u16,
    /// The port this engine runs on.
    pub port: u16,
    /// The auth protocol name.
    pub auth_protocol: String,
    /// The data root.
    pub data_root: String,
    /// The crash dump folder, absent from an older engine.
    pub crash_dump_dir: Option<String>,
    /// The settings file.
    pub settings_file: String,
    /// The personal data folder.
    pub personal_dir: String,
    /// The vault scope.
    pub vault_scope: String,
    /// The Creator features.
    pub features: BuildFeatures,
    /// The engine's `process.platform`.
    pub platform: Option<String>,
    /// The busy port this launch moved off, when it did.
    pub port_rolled_from: Option<u16>,
    /// What held the busy port.
    pub port_roll_holder: Option<String>,
    /// The build capabilities this build carries.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// The new state of the "run while LUCID is closed" switch (`jobsExternalWake`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Switch {
    /// Turn it off.
    Off,
    /// Turn it on.
    On,
}

/// Whether `codeActivity` asks the engine to recount now or answers from its cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodeActivityRead {
    /// Answer from the engine's cache (`/api/code-activity`).
    Cached,
    /// Recount now (`/api/code-activity?count=1`).
    Recount,
}

/// Whether `systemStatus` bypasses the engine's cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SystemRead {
    /// Use the engine's cache (`/api/system`).
    Cached,
    /// Bypass the cache (`/api/system?fresh=1`).
    Fresh,
}

/// The `prefs` of a UI-prefs answer, string values only. `None` when the answer has no `prefs` object.
fn prefs_of(data: Option<Value>) -> Option<BTreeMap<String, String>> {
    let Value::Object(mut data) = data? else {
        return None;
    };
    let Value::Object(prefs) = data.remove("prefs")? else {
        return None;
    };
    Some(
        prefs
            .into_iter()
            .filter_map(|(k, v)| match v {
                Value::String(s) => Some((k, s)),
                _ => None,
            })
            .collect(),
    )
}

impl Client {
    /// The scheduled jobs and the next fires (`jobsList`).
    ///
    /// `Ok(None)` when the engine sends no data. A failure is an error, so an
    /// unreadable list never reads as empty.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn jobs_list(&self) -> Result<Option<JobsData>, ApiError> {
        self.get_data("/api/jobs").await
    }

    /// The lanes a job can target (`jobsTargets`). `None` on any failure.
    pub async fn jobs_targets(&self) -> Option<JobTargets> {
        self.get_data("/api/jobs/targets").await.unwrap_or_default()
    }

    /// Create a job from `spec`, sent as-is (`jobsCreate`). `None` on a refusal or failure.
    pub async fn jobs_create(&self, spec: &Value) -> Option<Job> {
        self.post_data("/api/jobs", spec).await.unwrap_or_default()
    }

    /// Patch a job by id (`jobsUpdate`). `None` on a refusal or failure.
    pub async fn jobs_update(&self, id: &str, patch: &Map<String, Value>) -> Option<Job> {
        self.post_data("/api/jobs/update", &json!({ "id": id, "patch": patch }))
            .await
            .unwrap_or_default()
    }

    /// Delete a job by id (`jobsDelete`). `None` on a refusal or failure.
    pub async fn jobs_delete(&self, id: &str) -> Option<JobDeleted> {
        self.post_data("/api/jobs/delete", &json!({ "id": id }))
            .await
            .unwrap_or_default()
    }

    /// Start a job now (`jobsRun`). `None` on a refusal or failure.
    pub async fn jobs_run(&self, id: &str) -> Option<JobStarted> {
        self.post_data("/api/jobs/run", &json!({ "id": id }))
            .await
            .unwrap_or_default()
    }

    /// Turn the "run while LUCID is closed" switch on or off (`jobsExternalWake`). `None` on failure.
    pub async fn jobs_external_wake(&self, switch: Switch) -> Option<ExternalWake> {
        self.post_data(
            "/api/jobs/external-wake",
            &json!({ "enabled": switch == Switch::On }),
        )
        .await
        .unwrap_or_default()
    }

    /// Explain a shell command (`explainCommand`). A refusal comes back as `ok: false` with `error`. `None` when
    /// the engine gives no answer.
    pub async fn explain_command(&self, command: &str) -> Option<ExplainReply> {
        self.post_data("/api/explain", &json!({ "command": command }))
            .await
            .unwrap_or_default()
    }

    /// Re-seed the trivia bank from the chosen sources (`triviaReseed`). `None` on failure.
    pub async fn trivia_reseed(&self, opts: &TriviaReseed) -> Option<TriviaSeed> {
        self.post_data("/api/trivia/reseed", opts)
            .await
            .unwrap_or_default()
    }

    /// This month's git diffstat (`codeActivity`). With `count`, the engine recounts now (`?count=1`), else it
    /// answers from its cache. `None` on failure.
    pub async fn code_activity(&self, read: CodeActivityRead) -> Option<CodeActivity> {
        let path = match read {
            CodeActivityRead::Recount => "/api/code-activity?count=1",
            CodeActivityRead::Cached => "/api/code-activity",
        };
        self.get_data(path).await.unwrap_or_default()
    }

    /// The UI preferences (`uiPrefs`). `None` when the answer has no `prefs` object; non-string values are dropped.
    pub async fn ui_prefs(&self) -> Option<BTreeMap<String, String>> {
        prefs_of(self.get_data("/api/ui/prefs").await.unwrap_or_default())
    }

    /// Set one UI preference; `None` clears it (`setUiPref`). Returns the prefs after the change, or `None` when
    /// the engine refuses the key or value.
    pub async fn set_ui_pref(
        &self,
        key: &str,
        value: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        prefs_of(
            self.post_data("/api/ui/prefs", &json!({ "key": key, "value": value }))
                .await
                .unwrap_or_default(),
        )
    }

    /// Absolute paths of the bundled advisor guides, keyed by guide id (`guides`). `None` on failure.
    pub async fn guides(&self) -> Option<BTreeMap<String, String>> {
        self.get_data("/api/guides").await.unwrap_or_default()
    }

    /// Absolute paths of the bundled arcade games, keyed by game id (`arcadeGames`). `None` on failure.
    pub async fn arcade_games(&self) -> Option<BTreeMap<String, String>> {
        self.get_data("/api/arcade/games").await.unwrap_or_default()
    }

    /// The curated intel news feed (`intelNews`). `None` on failure.
    pub async fn intel_news(&self) -> Option<IntelNews> {
        self.get_data("/api/intel-news").await.unwrap_or_default()
    }

    /// The machine's CPU, memory and process status (`systemStatus`). Fail-open: a transport failure or a
    /// malformed payload reads as `None`, and the caller must not block on it. `fresh` bypasses the engine's cache.
    pub async fn system_status(&self, read: SystemRead) -> Option<SystemStatus> {
        let path = match read {
            SystemRead::Fresh => "/api/system?fresh=1",
            SystemRead::Cached => "/api/system",
        };
        self.get_data(path).await.unwrap_or_default()
    }

    /// This build's identity and Creator features (`buildInfo`). Fail-open: `None` on failure or when
    /// `creatorBuild` or `features` is missing, so no Creator surface renders.
    pub async fn build_info(&self) -> Option<BuildInfo> {
        self.get_data("/api/build-info").await.unwrap_or_default()
    }
}
