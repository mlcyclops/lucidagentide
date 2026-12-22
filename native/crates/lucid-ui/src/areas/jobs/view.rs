// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of `desktop/renderer/jobs_view.ts`: data in, text and view models out.
//!
//! Each TS export has a `snake_case` twin with the same inputs. Time is explicit: an epoch
//! millisecond `now` and `tz` (minutes east of UTC); nothing here reads the wall clock. The TS
//! builders that return markup (`jobsTile`, `jobsHoverHtml`, `jobRowHtml`, `externalWakeHtml`,
//! `jobFormHtml`) return view models here ([`Tile`], [`Hover`], [`JobRow`], [`Wake`],
//! [`form_options`]) holding the same strings; `mod.rs` draws them.

use super::cron::{DAY, DOW, describe_cron, fires_between, parse_cron, wall};
use serde_json::{Map, Value as Json};
use std::fmt::Write as _;

// ---------------------------------------------------------------------------------------------
// Wire data (`JobView`, `JobsData`, ...), read from the engine's JSON.

fn s(j: &Json, k: &str) -> String {
    j.get(k)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}
fn opt_s(j: &Json, k: &str) -> Option<String> {
    j.get(k).and_then(Json::as_str).map(str::to_owned)
}
fn b(j: &Json, k: &str) -> bool {
    j.get(k).and_then(Json::as_bool).unwrap_or(false)
}
/// Wire integers are clamped to +-1e15 (year 33658): time arithmetic on them never overflows.
const WIRE_MAX: i64 = 1_000_000_000_000_000;
fn n(j: &Json, k: &str) -> Option<i64> {
    j.get(k)
        .and_then(Json::as_i64)
        .map(|v| v.clamp(-WIRE_MAX, WIRE_MAX))
}
fn list<T>(j: &Json, k: &str, f: impl Fn(&Json) -> T) -> Vec<T> {
    j.get(k)
        .and_then(Json::as_array)
        .map(|a| a.iter().map(f).collect())
        .unwrap_or_default()
}
fn push_opt(out: &mut Map<String, Json>, k: &str, v: Option<&String>) {
    if let Some(v) = v {
        out.insert(k.into(), Json::from(v.as_str()));
    }
}

/// What a missed fire does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Missed {
    /// `run-once`: run once within two hours.
    #[default]
    RunOnce,
    /// `skip`.
    Skip,
}

impl Missed {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RunOnce => "run-once",
            Self::Skip => "skip",
        }
    }
    /// `skip` is [`Missed::Skip`]; anything else runs once (as `jobFormRead` reads it).
    pub fn parse(s: &str) -> Self {
        if s == "skip" {
            Self::Skip
        } else {
            Self::RunOnce
        }
    }
}

/// One past run (`JobRunView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JobRun {
    /// Start, epoch ms.
    pub started_at: i64,
    /// End, epoch ms.
    pub ended_at: Option<i64>,
    /// `ok`, `error`, `timeout`, `waiting`, `suspended` or `cancelled`.
    pub outcome: String,
    /// Optional note.
    pub note: Option<String>,
}

/// The agent a job wakes (`JobView.target`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Target {
    /// Lane id.
    pub lane_id: Option<String>,
    /// Agent name.
    pub name: String,
    /// Working folder.
    pub cwd: String,
    /// Model.
    pub model: Option<String>,
    /// Repository URL or slug.
    pub repo: Option<String>,
}

impl Target {
    /// Reads a target object.
    pub fn from_json(j: &Json) -> Self {
        Self {
            lane_id: opt_s(j, "laneId"),
            name: s(j, "name"),
            cwd: s(j, "cwd"),
            model: opt_s(j, "model"),
            repo: opt_s(j, "repo"),
        }
    }
    /// The object `JSON.stringify` writes (absent fields omitted).
    pub fn to_json(&self) -> Json {
        let mut o = Map::new();
        push_opt(&mut o, "laneId", self.lane_id.as_ref());
        o.insert("name".into(), Json::from(self.name.as_str()));
        o.insert("cwd".into(), Json::from(self.cwd.as_str()));
        push_opt(&mut o, "model", self.model.as_ref());
        push_opt(&mut o, "repo", self.repo.as_ref());
        Json::Object(o)
    }
}

/// A job's OS task (`JobView.osTask`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OsTask {
    /// The engine's platform (`win32`, `darwin`, `linux`).
    pub platform: String,
    /// The task is registered.
    pub registered: bool,
    /// Why not.
    pub reason: Option<String>,
}

impl OsTask {
    fn from_json(j: &Json) -> Self {
        Self {
            platform: s(j, "platform"),
            registered: b(j, "registered"),
            reason: opt_s(j, "reason"),
        }
    }
}

/// One scheduled job (`JobView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Job {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Prompt sent at each fire.
    pub prompt: String,
    /// Cron expression.
    pub cron: String,
    /// Armed.
    pub armed: bool,
    /// Full auto-mode for the run.
    pub auto_approve: bool,
    /// Cap in minutes.
    pub max_minutes: i64,
    /// Missed-fire policy.
    pub missed: Missed,
    /// Last outcome.
    pub last_outcome: Option<String>,
    /// Why the engine suspended it.
    pub suspended: Option<String>,
    /// Next fire, epoch ms.
    pub next_fire_at: Option<i64>,
    /// Runs, newest first.
    pub history: Vec<JobRun>,
    /// The agent.
    pub target: Target,
    /// The OS task, from engines with P-WAKE.1.
    pub os_task: Option<OsTask>,
}

impl Job {
    /// Reads a job object.
    pub fn from_json(j: &Json) -> Self {
        Self {
            id: s(j, "id"),
            name: s(j, "name"),
            prompt: s(j, "prompt"),
            cron: s(j, "cron"),
            armed: b(j, "armed"),
            auto_approve: b(j, "autoApprove"),
            max_minutes: n(j, "maxMinutes").unwrap_or(0),
            missed: Missed::parse(&s(j, "missed")),
            last_outcome: opt_s(j, "lastOutcome"),
            suspended: opt_s(j, "suspended").filter(|x| !x.is_empty()),
            next_fire_at: n(j, "nextFireAt"),
            history: list(j, "history", |r| JobRun {
                started_at: n(r, "startedAt").unwrap_or(0),
                ended_at: n(r, "endedAt"),
                outcome: s(r, "outcome"),
                note: opt_s(r, "note"),
            }),
            target: j.get("target").map(Target::from_json).unwrap_or_default(),
            os_task: j
                .get("osTask")
                .filter(|o| o.is_object())
                .map(OsTask::from_json),
        }
    }
    /// Armed and not suspended: it will fire.
    pub fn live(&self) -> bool {
        self.armed && self.suspended.is_none()
    }
}

/// One coming fire (`UpcomingFire`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Upcoming {
    /// When, epoch ms.
    pub at: i64,
    /// Job name.
    pub name: String,
    /// Agent name.
    pub lane: String,
    /// Repository label.
    pub repo: String,
}

/// The external wake switch (`ExternalWakeView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExternalWake {
    /// The user's choice.
    pub user_on: bool,
    /// Wake is in effect.
    pub on: bool,
    /// Why it is off.
    pub off_reason: Option<String>,
    /// `on` or `off` when policy pins it.
    pub managed: Option<String>,
    /// The engine's platform.
    pub platform: Option<String>,
}

impl ExternalWake {
    /// Reads the wake object.
    pub fn from_json(j: &Json) -> Self {
        Self {
            user_on: b(j, "userOn"),
            on: b(j, "on"),
            off_reason: opt_s(j, "offReason"),
            managed: opt_s(j, "managed"),
            platform: opt_s(j, "platform"),
        }
    }
}

/// `GET /api/jobs` data (`JobsData`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JobsData {
    /// Jobs.
    pub jobs: Vec<Job>,
    /// Ids of running jobs.
    pub running: Vec<String>,
    /// Fires of the next seven days, soonest first.
    pub upcoming: Vec<Upcoming>,
    /// The wake switch, from engines with P-WAKE.1.
    pub external_wake: Option<ExternalWake>,
}

impl JobsData {
    /// Reads the `data` object.
    pub fn from_json(j: &Json) -> Self {
        Self {
            jobs: list(j, "jobs", Job::from_json),
            running: list(j, "running", |r| r.as_str().unwrap_or_default().to_owned()),
            upcoming: list(j, "upcoming", |u| Upcoming {
                at: n(u, "at").unwrap_or(0),
                name: s(u, "name"),
                lane: s(u, "lane"),
                repo: s(u, "repo"),
            }),
            external_wake: j
                .get("externalWake")
                .filter(|w| w.is_object())
                .map(ExternalWake::from_json),
        }
    }
    /// The job `id` is running.
    pub fn is_running(&self, id: &str) -> bool {
        self.running.iter().any(|r| r == id)
    }
}

/// A lane a job can target (`JobTargetView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JobTarget {
    /// Lane id.
    pub lane_id: String,
    /// Agent name.
    pub name: String,
    /// Folder.
    pub cwd: String,
    /// Model.
    pub model: Option<String>,
    /// Running now (else remembered from the ledger).
    pub live: bool,
    /// Repository.
    pub repo: Option<String>,
}

impl JobTarget {
    /// Reads a target entry.
    pub fn from_json(j: &Json) -> Self {
        Self {
            lane_id: s(j, "laneId"),
            name: s(j, "name"),
            cwd: s(j, "cwd"),
            model: opt_s(j, "model"),
            live: b(j, "live"),
            repo: opt_s(j, "repo"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Text helpers.

/// `HH:MM` local (`fmtClock`).
pub fn fmt_clock(ms: i64, tz: i32) -> String {
    let w = wall(ms, tz);
    format!("{:02}:{:02}", w.hour, w.minute)
}

/// "in 3h", "in 25m", "Fri 02:00", "now", "none" (`fmtNext`).
pub fn fmt_next(at: Option<i64>, now: i64, tz: i32) -> String {
    let Some(at) = at else {
        return "none".into();
    };
    let diff = at - now;
    if diff <= 60_000 {
        "now".into()
    } else if diff < 3_600_000 {
        format!("in {}m", (diff + 30_000).div_euclid(60_000))
    } else if diff < DAY {
        format!("in {}h", (diff + 1_800_000).div_euclid(3_600_000))
    } else {
        format!("{} {}", DOW[wall(at, tz).dow], fmt_clock(at, tz))
    }
}

/// `owner/repo` of a URL, else the folder's last segment (`repoLabel`).
pub fn repo_label(repo: Option<&str>, cwd: &str) -> String {
    let r = repo.unwrap_or("");
    if !r.is_empty() {
        let t = r
            .strip_prefix("https://")
            .or_else(|| r.strip_prefix("http://"))
            .unwrap_or(r);
        let t = t.strip_suffix(".git").unwrap_or(t);
        let parts: Vec<&str> = t.split('/').collect();
        let out = parts[parts.len().saturating_sub(2)..].join("/");
        return if out.is_empty() { r.to_owned() } else { out };
    }
    cwd.split(['\\', '/'])
        .rfind(|p| !p.is_empty())
        .unwrap_or(cwd)
        .to_owned()
}

fn machine_word(platform: Option<&str>) -> &'static str {
    if platform == Some("darwin") {
        "the Mac"
    } else {
        "this machine"
    }
}

/// Only Task Scheduler wakes the machine (`wakesMachine`).
pub fn wakes_machine(platform: Option<&str>) -> bool {
    platform == Some("win32")
}

/// Whether LUCID must stay open for the armed jobs (`stayOpenNote`).
pub fn stay_open_note(jobs: &[Job]) -> String {
    let armed: Vec<&Job> = jobs.iter().filter(|j| j.live()).collect();
    let tasks: Vec<&Job> = armed
        .iter()
        .copied()
        .filter(|j| j.os_task.as_ref().is_some_and(|o| o.registered))
        .collect();
    let woken = tasks.len();
    let platform = tasks
        .first()
        .and_then(|j| j.os_task.as_ref())
        .map(|o| o.platform.as_str());
    let wakes = wakes_machine(platform);
    let mw = machine_word(platform);
    if !armed.is_empty() && woken == armed.len() {
        return if wakes {
            "Each armed job wakes this machine and starts LUCID, so LUCID can be closed.".into()
        } else {
            format!(
                "Each armed job starts LUCID through an OS task, so LUCID can be closed while {mw} is awake; it does not wake {mw} from sleep."
            )
        };
    }
    if woken > 0 {
        let need = armed.len() - woken;
        let rest = match (wakes, woken == 1) {
            (true, true) => "the other wakes this machine".to_owned(),
            (true, false) => format!("the other {woken} wake this machine"),
            (false, true) => format!("the other starts LUCID while {mw} is awake"),
            (false, false) => format!("the other {woken} start LUCID while {mw} is awake"),
        };
        return format!(
            "{need} of {} armed jobs {} LUCID open; {rest}.",
            armed.len(),
            if need == 1 { "needs" } else { "need" }
        );
    }
    "LUCID must stay open for a job to run.".into()
}

/// The "Job armed" toast's second sentence (`osTaskToast`).
pub fn os_task_toast(os: Option<&OsTask>) -> String {
    if let Some(o) = os.filter(|o| o.registered) {
        let p = Some(o.platform.as_str());
        if wakes_machine(p) {
            return "It wakes this machine, so LUCID can be closed.".into();
        }
        let mw = machine_word(p);
        return format!(
            "An OS task starts LUCID for it, so LUCID can be closed while {mw} is awake (it does not wake {mw} from sleep)."
        );
    }
    match os
        .and_then(|o| o.reason.as_deref())
        .filter(|r| !r.is_empty())
    {
        Some(r) => format!(
            "LUCID must stay open ({}).",
            r.strip_suffix("; LUCID must stay open for this job")
                .unwrap_or(r)
        ),
        None => "LUCID must stay open.".into(),
    }
}

/// The sheet's subtitle (`jobsSubText`).
pub fn jobs_sub_text(jobs: &[Job]) -> String {
    format!(
        "Wake a Fleet agent while you are away. {} A job runs with the agent's model and folder.",
        stay_open_note(jobs)
    )
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// The rail tile (`jobsTile`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    /// The big value ("2 live", "in 3h", "off").
    pub n: String,
    /// Always `jobs`.
    pub label: String,
    /// Something wants a look: running, waiting, failed or suspended.
    pub attn: bool,
    /// The one-line tip.
    pub tip: String,
}

/// The tile, or `None` while no job exists (`jobsTile`).
pub fn jobs_tile(data: Option<&JobsData>, now: i64, tz: i32) -> Option<Tile> {
    let data = data.filter(|d| !d.jobs.is_empty())?;
    let armed: Vec<&Job> = data.jobs.iter().filter(|j| j.live()).collect();
    let next = armed.iter().filter_map(|j| j.next_fire_at).min();
    let running = data.running.len();
    let waiting = data
        .jobs
        .iter()
        .any(|j| j.last_outcome.as_deref() == Some("waiting") || j.suspended.is_some());
    let failed = data
        .jobs
        .iter()
        .any(|j| matches!(j.last_outcome.as_deref(), Some("error" | "timeout")));
    let n = if running > 0 {
        format!("{running} live")
    } else if armed.is_empty() {
        "off".into()
    } else {
        fmt_next(next, now, tz)
    };
    let tip = if running > 0 {
        format!(
            "{running} scheduled job{} running now. Hover for the week, click to manage.",
            plural(running)
        )
    } else if !armed.is_empty() {
        format!(
            "{} armed job{}; the next fires {}. {} Hover for the week, click to manage.",
            armed.len(),
            plural(armed.len()),
            fmt_next(next, now, tz),
            stay_open_note(&data.jobs)
        )
    } else {
        format!(
            "{} job{}, none armed. Click to manage.",
            data.jobs.len(),
            plural(data.jobs.len())
        )
    };
    Some(Tile {
        n,
        label: "jobs".into(),
        attn: waiting || failed || running > 0,
        tip,
    })
}

/// How full one hour of the hover grid is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Fill {
    /// No fire.
    #[default]
    Empty,
    /// One fire.
    One,
    /// Two or more.
    Many,
}

/// One cell of the hover grid.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    /// Fill.
    pub fill: Fill,
    /// "Fri 02:00 name, name", empty for an empty cell.
    pub tip: String,
}

/// One of the next five runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextRow {
    /// "today 02:00" or "Fri 02:00".
    pub when: String,
    /// Repository.
    pub repo: String,
    /// Job name.
    pub name: String,
    /// Agent.
    pub lane: String,
}

/// The tile's hover card (`jobsHoverHtml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    /// Column heads, "today" first.
    pub head: [String; 7],
    /// `cells[day][hour]`.
    pub cells: Vec<[Cell; 24]>,
    /// Next five runs.
    pub next: Vec<NextRow>,
    /// The line shown instead of `next` when it is empty.
    pub empty: String,
    /// The summary line.
    pub foot: String,
}

/// The hover card (`jobsHoverHtml`).
pub fn jobs_hover(data: &JobsData, now: i64, tz: i32) -> Hover {
    let w = wall(now, tz);
    let day_start = super::cron::instant(w.year, w.month.into(), w.day.into(), 0, 0, tz);
    let mut cells: Vec<[Cell; 24]> = (0..7)
        .map(|_| std::array::from_fn(|_| Cell::default()))
        .collect();
    let mut names: Vec<[String; 24]> = (0..7)
        .map(|_| std::array::from_fn(|_| String::new()))
        .collect();
    for f in &data.upcoming {
        let Ok(day) = usize::try_from((f.at - day_start).div_euclid(DAY)) else {
            continue;
        };
        if day > 6 {
            continue;
        }
        let hour = usize::try_from(wall(f.at, tz).hour).unwrap_or(0);
        let c = &mut cells[day][hour];
        c.fill = if c.fill == Fill::Empty {
            Fill::One
        } else {
            Fill::Many
        };
        let nm = &mut names[day][hour];
        if nm.is_empty() {
            nm.clone_from(&f.name);
        } else {
            nm.push_str(", ");
            nm.push_str(&f.name);
        }
    }
    let dow_at = |d: i64| DOW[wall(day_start + d * DAY, tz).dow];
    for (d, (col, ncol)) in cells.iter_mut().zip(&names).enumerate() {
        let day_name = dow_at(i64::try_from(d).unwrap_or(0));
        for (h, (c, nm)) in col.iter_mut().zip(ncol).enumerate() {
            if !nm.is_empty() {
                c.tip = format!("{day_name} {h:02}:00 {nm}");
            }
        }
    }
    let head = std::array::from_fn(|i| {
        if i == 0 {
            "today".to_owned()
        } else {
            dow_at(i64::try_from(i).unwrap_or(0)).to_owned()
        }
    });
    let next: Vec<NextRow> = data
        .upcoming
        .iter()
        .filter(|f| f.at >= now - 60_000 && f.at < day_start + 7 * DAY)
        .take(5)
        .map(|f| NextRow {
            when: format!(
                "{} {}",
                if f.at - day_start < DAY {
                    "today"
                } else {
                    DOW[wall(f.at, tz).dow]
                },
                fmt_clock(f.at, tz)
            ),
            repo: f.repo.clone(),
            name: f.name.clone(),
            lane: f.lane.clone(),
        })
        .collect();
    let armed = data.jobs.iter().filter(|j| j.live()).count();
    let empty = if armed > 0 {
        "No fires in the next seven days."
    } else {
        "No armed jobs. Click the tile to add or arm one."
    };
    Hover {
        head,
        cells,
        next,
        empty: empty.into(),
        foot: format!(
            "{} job{}, {armed} armed. {} Click the tile to manage.",
            data.jobs.len(),
            plural(data.jobs.len()),
            stay_open_note(&data.jobs)
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// The When picker.

/// The When picker's mode (`CadenceKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum CadenceKind {
    /// Every day at a time.
    #[default]
    Daily,
    /// Chosen weekdays at a time.
    Weekly,
    /// A raw cron expression.
    Cron,
}

impl CadenceKind {
    /// The `<select>` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Cron => "cron",
        }
    }
    /// The option's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => "Every day at",
            Self::Weekly => "Weekly at",
            Self::Cron => "Cron expression",
        }
    }
    /// The `<select>` value back; an unknown value is daily (the TS casts it unchecked; the
    /// only way to reach here with one is a hand-built form).
    pub fn parse(s: &str) -> Self {
        match s {
            "weekly" => Self::Weekly,
            "cron" => Self::Cron,
            _ => Self::Daily,
        }
    }
}

/// `HH:MM` 00:00 to 23:59, as hour and minute.
fn hhmm_parts(hhmm: &str) -> Option<(u32, u32)> {
    let t = hhmm.trim();
    let (h, m) = t.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !(h.bytes().chain(m.bytes())).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 23 && m <= 59).then_some((h, m))
}

/// The picker to a cron expression (`cadenceToCron`).
pub fn cadence_to_cron(kind: CadenceKind, hhmm: &str, days: &[i64], expr: &str) -> Option<String> {
    if kind == CadenceKind::Cron {
        return parse_cron(expr).map(|_| expr.trim().to_owned());
    }
    let (hour, minute) = hhmm_parts(hhmm)?;
    if kind == CadenceKind::Daily {
        return Some(format!("{minute} {hour} * * *"));
    }
    let mut d: Vec<i64> = days
        .iter()
        .copied()
        .filter(|x| (0..=6).contains(x))
        .collect();
    d.sort_unstable();
    d.dedup();
    if d.is_empty() {
        return None;
    }
    let list: Vec<String> = d.iter().map(ToString::to_string).collect();
    Some(format!("{minute} {hour} * * {}", list.join(",")))
}

/// `M/D/YYYY`, `toLocaleDateString` in en-US.
fn locale_date(ms: i64, tz: i32) -> String {
    let w = wall(ms, tz);
    format!("{}/{}/{}", w.month, w.day, w.year)
}

/// The next three fires for the live readout (`nextThree`).
pub fn next_three(cron: &str, now: i64, tz: i32) -> Vec<String> {
    fires_between(cron, now, now + 400 * DAY, 3, tz)
        .into_iter()
        .map(|t| {
            format!(
                "{} {} {}",
                DOW[wall(t, tz).dow],
                locale_date(t, tz),
                fmt_clock(t, tz)
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// A row of the sheet.

/// A status pill: its text and its CSS modifier after `pill` (empty, `quarantined`, `dismissed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pill {
    /// Text.
    pub text: String,
    /// The class in the original: drives the tone.
    pub class: &'static str,
}

/// Whether a job is running now (`data.running.includes(j.id)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Running {
    /// Not running.
    No,
    /// Running.
    Yes,
}

impl From<bool> for Running {
    fn from(b: bool) -> Self {
        if b { Self::Yes } else { Self::No }
    }
}

/// The row's status pill (`outcomePill`).
pub fn outcome_pill(j: &Job, running: Running) -> Pill {
    let (text, class) = if running == Running::Yes {
        ("running".to_owned(), "")
    } else if j.suspended.is_some() {
        ("suspended".to_owned(), "quarantined")
    } else if !j.armed {
        ("disarmed".to_owned(), "dismissed")
    } else {
        match j.last_outcome.as_deref() {
            Some("waiting") => ("waiting on the agent".to_owned(), "dismissed"),
            Some(o @ ("error" | "timeout")) => (o.to_owned(), "quarantined"),
            _ => ("armed".to_owned(), ""),
        }
    };
    Pill { text, class }
}

/// `M/D/YYYY, h:mm:ss AM`, `toLocaleString` in en-US.
fn locale_string(ms: i64, tz: i32) -> String {
    let w = wall(ms, tz);
    let h12 = if w.hour.is_multiple_of(12) {
        12
    } else {
        w.hour % 12
    };
    let ampm = if w.hour < 12 { "AM" } else { "PM" };
    format!(
        "{}/{}/{}, {h12}:{:02}:{:02} {ampm}",
        w.month, w.day, w.year, w.minute, w.second
    )
}

/// One history line (`runLine`).
pub fn run_line(r: &JobRun, tz: i32) -> String {
    let dur = match r.ended_at {
        Some(e) if e != 0 && e > r.started_at => {
            format!(
                " ({} min)",
                ((e - r.started_at + 30_000).div_euclid(60_000)).max(1)
            )
        }
        _ => String::new(),
    };
    let note = match r.note.as_deref() {
        Some(n) if !n.is_empty() => format!(" - {n}"),
        _ => String::new(),
    };
    format!(
        "{}: {}{dur}{note}",
        locale_string(r.started_at, tz),
        r.outcome
    )
}

/// The OS task line of an armed job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsLine {
    /// The task is registered.
    pub registered: bool,
    /// The line.
    pub text: String,
}

/// The armed job's OS task line, `None` when disarmed, suspended or unknown (`osTaskLine`).
pub fn os_task_line(j: &Job) -> Option<OsLine> {
    let o = j.os_task.as_ref().filter(|_| j.live())?;
    let p = Some(o.platform.as_str());
    let text = if !o.registered {
        format!(
            "No OS task: {}",
            o.reason
                .as_deref()
                .unwrap_or("LUCID must stay open for this job")
        )
    } else if wakes_machine(p) {
        "OS task registered: wakes this machine for each run, so LUCID can be closed".into()
    } else {
        let mw = machine_word(p);
        format!(
            "OS task registered: starts LUCID for each run while {mw} is awake, so LUCID can be closed (it does not wake {mw} from sleep)"
        )
    };
    Some(OsLine {
        registered: o.registered,
        text,
    })
}

/// One row of the sheet (`jobRowHtml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRow {
    /// Status pill.
    pub pill: Pill,
    /// "every day at 02:00 · next in 12h".
    pub meta: String,
    /// "Agent · repo · model · auto-mode · 60 min cap · missed: run-once".
    pub target: String,
    /// The OS task line.
    pub os: Option<OsLine>,
    /// The prompt, cut at 180 characters.
    pub prompt: String,
    /// The arm button disarms (the job is live).
    pub disarm: bool,
    /// Run now is off (already running).
    pub run_disabled: bool,
    /// The last five runs, or "No runs yet.".
    pub history: Vec<String>,
}

/// One row of the sheet (`jobRowHtml`).
pub fn job_row(j: &Job, now: i64, running: Running, tz: i32) -> JobRow {
    let next = match &j.suspended {
        _ if j.live() => format!("next {}", fmt_next(j.next_fire_at, now, tz)),
        Some(why) => why.clone(),
        None => "not scheduled".into(),
    };
    let t = &j.target;
    let mut target = format!("{} · {}", t.name, repo_label(t.repo.as_deref(), &t.cwd));
    if let Some(m) = t.model.as_deref().filter(|m| !m.is_empty()) {
        target.push_str(" · ");
        target.push_str(m);
    }
    target.push_str(if j.auto_approve {
        " · auto-mode"
    } else {
        " · asks park"
    });
    let _ = write!(
        target,
        " · {} min cap · missed: {}",
        j.max_minutes,
        j.missed.as_str()
    );
    let prompt = if j.prompt.chars().count() > 180 {
        format!("{}\u{2026}", j.prompt.chars().take(180).collect::<String>())
    } else {
        j.prompt.clone()
    };
    let mut history: Vec<String> = j.history.iter().take(5).map(|r| run_line(r, tz)).collect();
    if history.is_empty() {
        history.push("No runs yet.".into());
    }
    JobRow {
        pill: outcome_pill(j, running),
        meta: format!("{} · {next}", describe_cron(&j.cron)),
        target,
        os: os_task_line(j),
        prompt,
        disarm: j.live(),
        run_disabled: running == Running::Yes,
        history,
    }
}

/// The external wake switch (`externalWakeHtml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wake {
    /// The box is checked.
    pub checked: bool,
    /// Policy pins it: the box is disabled.
    pub disabled: bool,
    /// Wake is in effect.
    pub on: bool,
    /// The note under the switch.
    pub note: String,
}

/// The wake switch, `None` for an engine without one (`externalWakeHtml`).
pub fn external_wake(w: Option<&ExternalWake>) -> Option<Wake> {
    let w = w?;
    let managed = w.managed.as_deref();
    let p = w.platform.as_deref();
    let mw = machine_word(p);
    let what = if wakes_machine(p) {
        "Each armed job registers an OS task that wakes this machine and starts LUCID.".to_owned()
    } else {
        format!(
            "Each armed job registers an OS task that starts LUCID while {mw} is awake; it does not wake {mw} from sleep."
        )
    };
    let reason = w.off_reason.as_deref().filter(|r| !r.is_empty());
    let note = match managed {
        Some("off") => "Your organization keeps scheduled jobs in-app.".to_owned(),
        Some("on") if w.on => format!("Your organization turned this on. {what}"),
        Some("on") => format!(
            "Your organization turned this on, but it is off: {}.",
            w.off_reason.as_deref().unwrap_or("unavailable")
        ),
        _ if w.on => what,
        _ => match reason {
            Some(r) if w.user_on => format!("Off: {r}."),
            _ => "Off by default: armed jobs run only while LUCID is open.".into(),
        },
    };
    Some(Wake {
        checked: managed == Some("on") || (managed != Some("off") && w.user_on),
        disabled: managed.is_some_and(|m| !m.is_empty()),
        on: w.on,
        note,
    })
}

/// The empty list line (FLEET-690).
pub const EMPTY_LIST: &str = "No jobs yet. Add one below; it starts disarmed.";

// ---------------------------------------------------------------------------------------------
// The New job / Edit job form.

/// The form's fields (`JobFormValues`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFormValues {
    /// Name.
    pub name: String,
    /// Chosen lane id.
    pub target_lane_id: String,
    /// Prompt.
    pub prompt: String,
    /// When mode.
    pub kind: CadenceKind,
    /// `HH:MM`.
    pub hhmm: String,
    /// Weekdays, 0 is Sunday.
    pub days: Vec<i64>,
    /// Raw cron.
    pub cron: String,
    /// Full auto-mode.
    pub auto_approve: bool,
    /// Arm now / Armed.
    pub armed: bool,
    /// Cap minutes.
    pub max_minutes: i64,
    /// If missed.
    pub missed: Missed,
}

impl Default for JobFormValues {
    /// `NEW_JOB_VALUES`.
    fn default() -> Self {
        Self {
            name: String::new(),
            target_lane_id: String::new(),
            prompt: String::new(),
            kind: CadenceKind::Daily,
            hhmm: "02:00".into(),
            days: vec![1, 2, 3, 4, 5],
            cron: String::new(),
            auto_approve: false,
            armed: false,
            max_minutes: 60,
            missed: Missed::RunOnce,
        }
    }
}

/// A cron's picker state (`cronToCadence`'s result).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cadence {
    /// Mode.
    pub kind: CadenceKind,
    /// `HH:MM`.
    pub hhmm: String,
    /// Weekdays.
    pub days: Vec<i64>,
    /// Raw cron (cron mode only).
    pub cron: String,
}

/// The inverse of [`cadence_to_cron`] (`cronToCadence`).
pub fn cron_to_cadence(cron: &str) -> Cadence {
    let d = JobFormValues::default();
    let c = cron.trim();
    let num = |s: &str| (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let p: Vec<&str> = c.split(' ').collect();
    if let [min, hour, "*", "*", dow] = p.as_slice()
        && num(min)
        && num(hour)
        && (*dow == "*"
            || dow
                .split(',')
                .all(|x| x.len() == 1 && (b'0'..=b'6').contains(&x.as_bytes()[0])))
        && min.parse::<u32>().is_ok_and(|m| m <= 59)
        && hour.parse::<u32>().is_ok_and(|h| h <= 23)
    {
        let hhmm = format!("{hour:0>2}:{min:0>2}");
        if *dow == "*" {
            return Cadence {
                kind: CadenceKind::Daily,
                hhmm,
                days: d.days,
                cron: String::new(),
            };
        }
        let mut days: Vec<i64> = dow.split(',').filter_map(|x| x.parse().ok()).collect();
        days.sort_unstable();
        days.dedup();
        return Cadence {
            kind: CadenceKind::Weekly,
            hhmm,
            days,
            cron: String::new(),
        };
    }
    Cadence {
        kind: CadenceKind::Cron,
        hhmm: d.hhmm,
        days: d.days,
        cron: c.to_owned(),
    }
}

/// A saved job to the form's prefill (`jobFormValues`).
pub fn job_form_values(j: &Job) -> JobFormValues {
    let c = cron_to_cadence(&j.cron);
    JobFormValues {
        name: j.name.clone(),
        target_lane_id: j.target.lane_id.clone().unwrap_or_default(),
        prompt: j.prompt.clone(),
        kind: c.kind,
        hhmm: c.hhmm,
        days: c.days,
        cron: c.cron,
        auto_approve: j.auto_approve,
        armed: j.armed,
        max_minutes: j.max_minutes,
        missed: j.missed,
    }
}

/// Form fields (`FormData`-shaped: name to every value, in order) to values (`jobFormRead`).
/// A number field that is not a number keeps its default (the TS gives `NaN`; see PORTING.md).
pub fn job_form_read(fd: &[(&str, &str)]) -> JobFormValues {
    let get = |k: &str| fd.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let st = |k: &str, d: &str| get(k).unwrap_or(d).to_owned();
    JobFormValues {
        name: st("name", ""),
        target_lane_id: st("target", ""),
        prompt: st("prompt", ""),
        kind: CadenceKind::parse(&st("kind", "daily")),
        hhmm: st("hhmm", ""),
        days: fd
            .iter()
            .filter(|(n, _)| *n == "day")
            .filter_map(|(_, v)| v.trim().parse().ok())
            .collect(),
        cron: st("cron", ""),
        auto_approve: get("autoApprove") == Some("on"),
        armed: get("armed") == Some("on"),
        max_minutes: get("maxMinutes")
            .filter(|v| !v.is_empty())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(60),
        missed: Missed::parse(&st("missed", "run-once")),
    }
}

/// A job as create and update send it (`JobSpecOut`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobSpec {
    /// Name.
    pub name: String,
    /// Prompt.
    pub prompt: String,
    /// Cron.
    pub cron: String,
    /// Agent.
    pub target: Target,
    /// Full auto-mode.
    pub auto_approve: bool,
    /// Armed.
    pub armed: bool,
    /// Cap minutes.
    pub max_minutes: i64,
    /// If missed.
    pub missed: Missed,
}

impl JobSpec {
    /// The `POST /api/jobs` body. Keys are sorted (`serde_json` without `preserve_order`), not
    /// in the TS's order; the engine reads them by name.
    pub fn to_json(&self) -> Json {
        serde_json::json!({
            "name": self.name,
            "prompt": self.prompt,
            "cron": self.cron,
            "target": self.target.to_json(),
            "autoApprove": self.auto_approve,
            "armed": self.armed,
            "maxMinutes": self.max_minutes,
            "missed": self.missed.as_str(),
        })
    }
}

/// The invalid-schedule error.
pub const ERR_WHEN: &str = "Pick a valid time, day set, or cron expression.";
/// The no-agent error.
pub const ERR_AGENT: &str = "Pick an agent (start one in Fleet first).";

/// The client-side checks shared by create and edit (`jobSpecFrom`). Editing keeps the saved
/// target when its agent left the list and the pick is unchanged.
///
/// # Errors
///
/// [`ERR_WHEN`] for a bad schedule, [`ERR_AGENT`] for no usable agent.
pub fn job_spec_from(
    v: &JobFormValues,
    targets: &[JobTarget],
    editing: Option<&Job>,
) -> Result<JobSpec, &'static str> {
    let cron = cadence_to_cron(v.kind, &v.hhmm, &v.days, &v.cron).ok_or(ERR_WHEN)?;
    let target = match targets.iter().find(|t| t.lane_id == v.target_lane_id) {
        Some(t) => Target {
            lane_id: Some(t.lane_id.clone()),
            name: t.name.clone(),
            cwd: t.cwd.clone(),
            model: t.model.clone(),
            repo: t.repo.clone(),
        },
        None => editing
            .filter(|e| e.target.lane_id.as_deref().unwrap_or("") == v.target_lane_id)
            .map(|e| e.target.clone())
            .ok_or(ERR_AGENT)?,
    };
    Ok(JobSpec {
        name: v.name.clone(),
        prompt: v.prompt.clone(),
        cron,
        target,
        auto_approve: v.auto_approve,
        armed: v.armed,
        max_minutes: v.max_minutes,
        missed: v.missed,
    })
}

/// Only the fields an edit changed, for `/api/jobs/update`'s `patch` (`jobPatch`). The target
/// counts as changed only when its lane id or folder did.
pub fn job_patch(j: &Job, spec: &JobSpec) -> Json {
    let before = JobSpec {
        name: j.name.clone(),
        prompt: j.prompt.clone(),
        cron: j.cron.clone(),
        target: j.target.clone(),
        auto_approve: j.auto_approve,
        armed: j.armed,
        max_minutes: j.max_minutes,
        missed: j.missed,
    };
    let (Json::Object(after), Json::Object(was)) = (spec.to_json(), before.to_json()) else {
        return Json::Object(Map::new());
    };
    let out = after
        .into_iter()
        .filter(|(k, a)| {
            if k == "target" {
                let (x, y) = (&spec.target, &j.target);
                x.lane_id.as_deref().unwrap_or("") != y.lane_id.as_deref().unwrap_or("")
                    || x.cwd != y.cwd
            } else {
                was.get(k) != Some(a)
            }
        })
        .collect();
    Json::Object(out)
}

/// The Agent select's options as `(value, label)` (`jobFormHtml`'s `opts`): the saved target
/// first when editing a job whose agent left the list, then every target.
pub fn form_options(
    targets: &[JobTarget],
    v: &JobFormValues,
    editing: Option<&Job>,
) -> Vec<(String, String)> {
    let known = targets.iter().any(|t| t.lane_id == v.target_lane_id);
    let mut out = Vec::new();
    if let Some(e) = editing.filter(|_| !known) {
        out.push((
            v.target_lane_id.clone(),
            format!(
                "{} · {} (saved)",
                e.target.name,
                repo_label(e.target.repo.as_deref(), &e.target.cwd)
            ),
        ));
    }
    out.extend(targets.iter().map(|t| {
        (
            t.lane_id.clone(),
            format!(
                "{} · {}{}",
                t.name,
                repo_label(t.repo.as_deref(), &t.cwd),
                if t.live { "" } else { " (remembered)" }
            ),
        )
    }));
    if out.is_empty() {
        out.push((String::new(), "no agents yet (spawn one in Fleet)".into()));
    }
    out
}
