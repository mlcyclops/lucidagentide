// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Jobs sheet's data and pure builders (`desktop/renderer/jobs_view.ts`): the wire shapes of
//! `GET /api/jobs` and `GET /api/jobs/targets`, the labels a row shows, the cadence builder and
//! the create and edit payloads.

use std::fmt::Write as _;

use serde_json::{Map, Value as Json, json};

use super::cron::{DOW, Zone, describe_cron, fires_between, hhmm, parse_cron, wall};

/// One day, ms.
const DAY: i64 = 86_400_000;

/// One run in a job's history (`JobRunView`).
#[derive(Debug, Clone, PartialEq)]
pub struct JobRun {
    /// Start, epoch ms.
    pub started_at: i64,
    /// End, epoch ms.
    pub ended_at: Option<i64>,
    /// `ok`, `error`, `timeout`, `waiting`, `suspended` or `cancelled`.
    pub outcome: String,
    /// The engine's note.
    pub note: Option<String>,
}

/// The lane a job wakes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobTarget {
    /// The lane id.
    pub lane_id: Option<String>,
    /// The lane's name.
    pub name: String,
    /// The lane's folder.
    pub cwd: String,
    /// The lane's model.
    pub model: Option<String>,
    /// The lane's repo (web URL or `owner/repo`).
    pub repo: Option<String>,
}

/// A job's OS task (P-WAKE.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsTask {
    /// The engine's OS (`win32`, `darwin`, `linux`).
    pub platform: String,
    /// The OS starts LUCID for each fire.
    pub registered: bool,
    /// Why not, when not.
    pub reason: Option<String>,
}

/// One scheduled job (`JobView`).
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// What it sends the agent.
    pub prompt: String,
    /// Five-field cron.
    pub cron: String,
    /// Armed.
    pub armed: bool,
    /// Full auto-mode for the run.
    pub auto_approve: bool,
    /// Run time cap, minutes.
    pub max_minutes: f64,
    /// `run-once` or `skip`.
    pub missed: String,
    /// The last run's outcome.
    pub last_outcome: Option<String>,
    /// Why the engine suspended it.
    pub suspended: Option<String>,
    /// The next fire, epoch ms.
    pub next_fire_at: Option<i64>,
    /// Runs, newest first.
    pub history: Vec<JobRun>,
    /// The lane.
    pub target: JobTarget,
    /// Its OS task, from an engine with P-WAKE.1.
    pub os_task: Option<OsTask>,
}

/// The "Run armed jobs while LUCID is closed" switch (`ExternalWakeView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalWake {
    /// The user's choice.
    pub user_on: bool,
    /// Whether wake works now.
    pub on: bool,
    /// Why it is off.
    pub off_reason: Option<String>,
    /// A managed pin: `on` or `off`.
    pub managed: Option<String>,
    /// The engine's OS.
    pub platform: Option<String>,
}

/// `GET /api/jobs` (`JobsData`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobsData {
    /// Jobs, store order.
    pub jobs: Vec<Job>,
    /// Ids running now.
    pub running: Vec<String>,
    /// The switch, from an engine with P-WAKE.1.
    pub external_wake: Option<ExternalWake>,
}

/// A lane a job can target (`JobTargetView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetView {
    /// Lane id.
    pub lane_id: String,
    /// Name.
    pub name: String,
    /// Folder.
    pub cwd: String,
    /// Model.
    pub model: Option<String>,
    /// Running now; else remembered from the ledger.
    pub live: bool,
    /// Repo.
    pub repo: Option<String>,
}

fn s(v: &Json, k: &str) -> String {
    v.get(k)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}
fn opt_s(v: &Json, k: &str) -> Option<String> {
    v.get(k).and_then(Json::as_str).map(str::to_owned)
}
fn b(v: &Json, k: &str) -> bool {
    v.get(k).and_then(Json::as_bool).unwrap_or(false)
}
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "epoch ms fit i64"
)]
fn ms(v: &Json, k: &str) -> Option<i64> {
    v.get(k).and_then(Json::as_f64).map(|f| f as i64)
}

/// The `data` of an `{ ok: true, data }` reply.
pub fn reply_data(body: &str) -> Option<Json> {
    let mut v: Json = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    v.get_mut("data").map(Json::take).filter(|d| !d.is_null())
}

fn target(v: &Json) -> JobTarget {
    JobTarget {
        lane_id: opt_s(v, "laneId"),
        name: s(v, "name"),
        cwd: s(v, "cwd"),
        model: opt_s(v, "model"),
        repo: opt_s(v, "repo"),
    }
}

/// Reads one job (`JobView`).
pub fn parse_job(v: &Json) -> Job {
    let history = v
        .get("history")
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .map(|r| JobRun {
                    started_at: ms(r, "startedAt").unwrap_or(0),
                    ended_at: ms(r, "endedAt"),
                    outcome: s(r, "outcome"),
                    note: opt_s(r, "note").filter(|n| !n.is_empty()),
                })
                .collect()
        })
        .unwrap_or_default();
    Job {
        id: s(v, "id"),
        name: s(v, "name"),
        prompt: s(v, "prompt"),
        cron: s(v, "cron"),
        armed: b(v, "armed"),
        auto_approve: b(v, "autoApprove"),
        max_minutes: v.get("maxMinutes").and_then(Json::as_f64).unwrap_or(60.0),
        missed: s(v, "missed"),
        last_outcome: opt_s(v, "lastOutcome"),
        suspended: opt_s(v, "suspended").filter(|x| !x.is_empty()),
        next_fire_at: ms(v, "nextFireAt"),
        history,
        target: v.get("target").map(target).unwrap_or_default(),
        os_task: v.get("osTask").filter(|o| o.is_object()).map(|o| OsTask {
            platform: s(o, "platform"),
            registered: b(o, "registered"),
            reason: opt_s(o, "reason"),
        }),
    }
}

/// Reads a `GET /api/jobs` reply; `None` when the engine did not answer `ok`.
pub fn parse_jobs(body: &str) -> Option<JobsData> {
    let d = reply_data(body)?;
    let jobs = d.get("jobs")?.as_array()?.iter().map(parse_job).collect();
    let running = d
        .get("running")
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Json::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let external_wake = d
        .get("externalWake")
        .filter(|w| w.is_object())
        .map(|w| ExternalWake {
            user_on: b(w, "userOn"),
            on: b(w, "on"),
            off_reason: opt_s(w, "offReason"),
            managed: opt_s(w, "managed"),
            platform: opt_s(w, "platform"),
        });
    Some(JobsData {
        jobs,
        running,
        external_wake,
    })
}

/// Reads a `GET /api/jobs/targets` reply.
pub fn parse_targets(body: &str) -> Option<Vec<TargetView>> {
    let d = reply_data(body)?;
    Some(
        d.get("targets")?
            .as_array()?
            .iter()
            .map(|t| TargetView {
                lane_id: s(t, "laneId"),
                name: s(t, "name"),
                cwd: s(t, "cwd"),
                model: opt_s(t, "model"),
                live: b(t, "live"),
                repo: opt_s(t, "repo"),
            })
            .collect(),
    )
}

/// `hh:mm` of an instant (`fmtClock`).
pub fn fmt_clock(at: i64, zone: &dyn Zone) -> String {
    let w = wall(zone, at);
    hhmm(w.hour, w.minute)
}

fn dow(d: i64) -> &'static str {
    usize::try_from(d)
        .ok()
        .and_then(|d| DOW.get(d))
        .copied()
        .unwrap_or_default()
}

/// `now`, `in 25m`, `in 3h`, `Fri 02:00`, `none` (`fmtNext`).
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "Math.round of a small ratio"
)]
pub fn fmt_next(at: Option<i64>, now: i64, zone: &dyn Zone) -> String {
    let Some(at) = at else {
        return "none".to_owned();
    };
    let diff = at - now;
    let round = |unit: f64| (diff as f64 / unit + 0.5).floor() as i64;
    if diff <= 60_000 {
        "now".to_owned()
    } else if diff < 3_600_000 {
        format!("in {}m", round(60_000.0))
    } else if diff < DAY {
        format!("in {}h", round(3_600_000.0))
    } else {
        format!("{} {}", dow(wall(zone, at).dow), fmt_clock(at, zone))
    }
}

/// `owner/repo` of a web URL, else the folder's last name (`repoLabel`).
pub fn repo_label(repo: Option<&str>, cwd: &str) -> String {
    let r = repo.unwrap_or_default();
    if !r.is_empty() {
        let bare = r
            .strip_prefix("https://")
            .or_else(|| r.strip_prefix("http://"))
            .unwrap_or(r);
        let bare = bare.strip_suffix(".git").unwrap_or(bare);
        let parts: Vec<&str> = bare.split('/').collect();
        let tail = parts[parts.len().saturating_sub(2)..].join("/");
        return if tail.is_empty() { r.to_owned() } else { tail };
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

fn live_armed(j: &Job) -> bool {
    j.armed && j.suspended.is_none()
}

/// Whether LUCID must stay open for the armed jobs, as one sentence (`stayOpenNote`).
pub fn stay_open_note(jobs: &[Job]) -> String {
    let armed: Vec<&Job> = jobs.iter().filter(|j| live_armed(j)).collect();
    let tasks: Vec<&&Job> = armed
        .iter()
        .filter(|j| j.os_task.as_ref().is_some_and(|t| t.registered))
        .collect();
    let woken = tasks.len();
    let platform = tasks
        .first()
        .and_then(|j| j.os_task.as_ref())
        .map(|t| t.platform.as_str());
    let wakes = wakes_machine(platform);
    let mw = machine_word(platform);
    if !armed.is_empty() && woken == armed.len() {
        return if wakes {
            "Each armed job wakes this machine and starts LUCID, so LUCID can be closed.".to_owned()
        } else {
            format!(
                "Each armed job starts LUCID through an OS task, so LUCID can be closed while {mw} is awake; it does not wake {mw} from sleep."
            )
        };
    }
    if woken > 0 {
        let need = armed.len() - woken;
        let rest = match (wakes, woken) {
            (true, 1) => "the other wakes this machine".to_owned(),
            (true, n) => format!("the other {n} wake this machine"),
            (false, 1) => format!("the other starts LUCID while {mw} is awake"),
            (false, n) => format!("the other {n} start LUCID while {mw} is awake"),
        };
        let verb = if need == 1 { "needs" } else { "need" };
        return format!(
            "{need} of {} armed jobs {verb} LUCID open; {rest}.",
            armed.len()
        );
    }
    "LUCID must stay open for a job to run.".to_owned()
}

/// The "Job armed" toast's second sentence (`osTaskToast`).
pub fn os_task_toast(os: Option<&OsTask>) -> String {
    if let Some(t) = os.filter(|t| t.registered) {
        let p = Some(t.platform.as_str());
        if wakes_machine(p) {
            return "It wakes this machine, so LUCID can be closed.".to_owned();
        }
        let mw = machine_word(p);
        return format!(
            "An OS task starts LUCID for it, so LUCID can be closed while {mw} is awake (it does not wake {mw} from sleep)."
        );
    }
    match os
        .and_then(|t| t.reason.as_deref())
        .filter(|r| !r.is_empty())
    {
        Some(r) => format!(
            "LUCID must stay open ({}).",
            r.strip_suffix("; LUCID must stay open for this job")
                .unwrap_or(r)
        ),
        None => "LUCID must stay open.".to_owned(),
    }
}

/// The sheet's subtitle (`jobsSubText`).
pub fn jobs_sub_text(jobs: &[Job]) -> String {
    format!(
        "Wake a Fleet agent while you are away. {} A job runs with the agent's model and folder.",
        stay_open_note(jobs)
    )
}

/// The Jobs tile's count text and tip (`jobsTile`); `None` with no jobs.
pub fn jobs_tile(d: &JobsData, now: i64, zone: &dyn Zone) -> Option<(String, String)> {
    if d.jobs.is_empty() {
        return None;
    }
    let armed: Vec<&Job> = d.jobs.iter().filter(|j| live_armed(j)).collect();
    let next = armed.iter().filter_map(|j| j.next_fire_at).min();
    let running = d.running.len();
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    if running > 0 {
        return Some((
            format!("{running} live"),
            format!(
                "{running} scheduled job{} running now. Hover for the week, click to manage.",
                plural(running)
            ),
        ));
    }
    if armed.is_empty() {
        let n = d.jobs.len();
        return Some((
            "off".to_owned(),
            format!("{n} job{}, none armed. Click to manage.", plural(n)),
        ));
    }
    let when = fmt_next(next, now, zone);
    Some((
        when.clone(),
        format!(
            "{} armed job{}; the next fires {when}. {} Hover for the week, click to manage.",
            armed.len(),
            plural(armed.len()),
            stay_open_note(&d.jobs)
        ),
    ))
}

/// The cadence builder's kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cadence {
    /// Every day at a time.
    Daily,
    /// Some weekdays at a time.
    Weekly,
    /// A raw cron expression.
    Cron,
}

/// The builder's pickers to a cron expression (`cadenceToCron`).
pub fn cadence_to_cron(kind: Cadence, at: &str, days: &[u8], expr: &str) -> Option<String> {
    if kind == Cadence::Cron {
        return parse_cron(expr).map(|_| expr.trim().to_owned());
    }
    let t = at.trim().as_bytes();
    let ok = t.len() == 5
        && t[2] == b':'
        && matches!(
            (t[0], t[1]),
            (b'0' | b'1', b'0'..=b'9') | (b'2', b'0'..=b'3')
        )
        && matches!((t[3], t[4]), (b'0'..=b'5', b'0'..=b'9'));
    if !ok {
        return None;
    }
    let num = |a: u8, b: u8| u32::from(a - b'0') * 10 + u32::from(b - b'0');
    let (hour, minute) = (num(t[0], t[1]), num(t[3], t[4]));
    if kind == Cadence::Daily {
        return Some(format!("{minute} {hour} * * *"));
    }
    let mut d: Vec<u8> = days.iter().copied().filter(|&x| x <= 6).collect();
    d.sort_unstable();
    d.dedup();
    if d.is_empty() {
        return None;
    }
    let list: Vec<String> = d.iter().map(u8::to_string).collect();
    Some(format!("{minute} {hour} * * {}", list.join(",")))
}

/// The next three fires, for the readout under the builder (`nextThree`). Dates read as the
/// en-US `toLocaleDateString` does.
pub fn next_three(cron: &str, now: i64, zone: &dyn Zone) -> Vec<String> {
    fires_between(cron, now, now + 400 * DAY, 3, zone)
        .into_iter()
        .map(|t| {
            let w = wall(zone, t);
            format!(
                "{} {}/{}/{} {}",
                dow(w.dow),
                w.month,
                w.day,
                w.year,
                hhmm(w.hour, w.minute)
            )
        })
        .collect()
}

/// A pill's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tone {
    /// `.pill`.
    Plain,
    /// `.pill.quarantined`.
    Bad,
    /// `.pill.dismissed`.
    Muted,
}

/// A row's state pill (`outcomePill`); `running` is the ids running now.
pub fn outcome_pill(j: &Job, running: &[String]) -> (String, Tone) {
    if running.contains(&j.id) {
        return ("running".to_owned(), Tone::Plain);
    }
    if j.suspended.is_some() {
        return ("suspended".to_owned(), Tone::Bad);
    }
    if !j.armed {
        return ("disarmed".to_owned(), Tone::Muted);
    }
    match j.last_outcome.as_deref() {
        Some("waiting") => ("waiting on the agent".to_owned(), Tone::Muted),
        Some(o @ ("error" | "timeout")) => (o.to_owned(), Tone::Bad),
        _ => ("armed".to_owned(), Tone::Plain),
    }
}

/// The en-US `toLocaleString` of an instant: `10/9/2026, 2:00:00 AM`.
fn locale_string(at: i64, zone: &dyn Zone) -> String {
    let w = wall(zone, at);
    let (h12, ap) = match w.hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!(
        "{}/{}/{}, {h12}:{:02}:{:02} {ap}",
        w.month, w.day, w.year, w.minute, w.second
    )
}

/// A history line: `<when>: <outcome> (N min) - <note>` (`runLine`).
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "Math.round of minutes"
)]
pub fn run_line(r: &JobRun, zone: &dyn Zone) -> String {
    let mut out = format!("{}: {}", locale_string(r.started_at, zone), r.outcome);
    if let Some(end) = r.ended_at.filter(|&e| e > r.started_at) {
        let mins = ((end - r.started_at) as f64 / 60_000.0 + 0.5).floor() as i64;
        let _ = write!(out, " ({} min)", mins.max(1));
    }
    if let Some(n) = &r.note {
        let _ = write!(out, " - {n}");
    }
    out
}

/// The armed job's OS task line and whether it is registered (`osTaskLine`); `None` when the
/// job is disarmed, suspended, or the engine predates P-WAKE.1.
pub fn os_task_line(j: &Job) -> Option<(String, bool)> {
    let t = j.os_task.as_ref().filter(|_| live_armed(j))?;
    let p = Some(t.platform.as_str());
    let mw = machine_word(p);
    let text = if !t.registered {
        format!(
            "No OS task: {}",
            t.reason
                .as_deref()
                .unwrap_or("LUCID must stay open for this job")
        )
    } else if wakes_machine(p) {
        "OS task registered: wakes this machine for each run, so LUCID can be closed".to_owned()
    } else {
        format!(
            "OS task registered: starts LUCID for each run while {mw} is awake, so LUCID can be closed (it does not wake {mw} from sleep)"
        )
    };
    Some((text, t.registered))
}

/// A row's meta line: the schedule in words and the next fire.
pub fn row_meta(j: &Job, now: i64, zone: &dyn Zone) -> String {
    let next = match &j.suspended {
        _ if live_armed(j) => format!("next {}", fmt_next(j.next_fire_at, now, zone)),
        Some(why) => why.clone(),
        None => "not scheduled".to_owned(),
    };
    format!("{} \u{b7} {next}", describe_cron(&j.cron))
}

/// A row's target line.
pub fn row_target(j: &Job) -> String {
    let t = &j.target;
    let mut out = format!(
        "{} \u{b7} {}",
        t.name,
        repo_label(t.repo.as_deref(), &t.cwd)
    );
    if let Some(m) = t.model.as_deref().filter(|m| !m.is_empty()) {
        let _ = write!(out, " \u{b7} {m}");
    }
    out.push_str(if j.auto_approve {
        " \u{b7} auto-mode"
    } else {
        " \u{b7} asks park"
    });
    let _ = write!(
        out,
        " \u{b7} {} min cap \u{b7} missed: {}",
        j.max_minutes, j.missed
    );
    out
}

/// The external wake switch: (checked, disabled, note) (`externalWakeHtml`).
pub fn external_wake(w: &ExternalWake) -> (bool, bool, String) {
    let managed = w.managed.as_deref();
    let checked = managed == Some("on") || (managed != Some("off") && w.user_on);
    let p = w.platform.as_deref();
    let mw = machine_word(p);
    let what = if wakes_machine(p) {
        "Each armed job registers an OS task that wakes this machine and starts LUCID.".to_owned()
    } else {
        format!(
            "Each armed job registers an OS task that starts LUCID while {mw} is awake; it does not wake {mw} from sleep."
        )
    };
    let note = match managed {
        Some("off") => "Your organization keeps scheduled jobs in-app.".to_owned(),
        Some("on") if w.on => format!("Your organization turned this on. {what}"),
        Some("on") => format!(
            "Your organization turned this on, but it is off: {}.",
            w.off_reason.as_deref().unwrap_or("unavailable")
        ),
        _ if w.on => what,
        _ => match w
            .off_reason
            .as_deref()
            .filter(|r| w.user_on && !r.is_empty())
        {
            Some(r) => format!("Off: {r}."),
            None => "Off by default: armed jobs run only while LUCID is open.".to_owned(),
        },
    };
    (checked, managed.is_some(), note)
}

/// The New job / Edit job form's values (`JobFormValues`).
#[derive(Debug, Clone, PartialEq)]
pub struct FormValues {
    /// Name.
    pub name: String,
    /// The picked lane id.
    pub target_lane_id: String,
    /// Prompt.
    pub prompt: String,
    /// Cadence kind.
    pub kind: Cadence,
    /// `hh:mm`.
    pub at: String,
    /// Weekdays, Sunday 0.
    pub days: Vec<u8>,
    /// Raw cron.
    pub cron: String,
    /// Full auto-mode.
    pub auto_approve: bool,
    /// Armed.
    pub armed: bool,
    /// Cap, minutes.
    pub max_minutes: f64,
    /// `run-once` or `skip`.
    pub missed: String,
}

impl Default for FormValues {
    /// `NEW_JOB_VALUES`: disarmed, daily at 02:00.
    fn default() -> Self {
        Self {
            name: String::new(),
            target_lane_id: String::new(),
            prompt: String::new(),
            kind: Cadence::Daily,
            at: "02:00".to_owned(),
            days: vec![1, 2, 3, 4, 5],
            cron: String::new(),
            auto_approve: false,
            armed: false,
            max_minutes: 60.0,
            missed: "run-once".to_owned(),
        }
    }
}

/// The inverse of [`cadence_to_cron`] (`cronToCadence`): `m h * * *` is daily, `m h * * d,d`
/// weekly, anything else stays an expression. Returns (kind, hh:mm, days, cron).
pub fn cron_to_cadence(cron: &str) -> (Cadence, String, Vec<u8>, String) {
    let c = cron.trim();
    let base = FormValues::default();
    let num = |x: &str| {
        ((1..=2).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit()))
            .then(|| x.parse::<u8>().ok())
            .flatten()
    };
    // `^(\d{1,2}) (\d{1,2}) \* \* (\*|[0-6](?:,[0-6])*)$`, single spaces.
    let parts: Vec<&str> = c.split(' ').collect();
    if let [mi, h, "*", "*", dow] = parts.as_slice()
        && let (Some(m), Some(hr)) = (num(mi), num(h))
        && m <= 59
        && hr <= 23
    {
        let at = hhmm(i64::from(hr), i64::from(m));
        if *dow == "*" {
            return (Cadence::Daily, at, base.days, String::new());
        }
        let list: Option<Vec<u8>> = dow
            .split(',')
            .map(|d| match d.as_bytes() {
                [x @ b'0'..=b'6'] => Some(x - b'0'),
                _ => None,
            })
            .collect();
        if let Some(mut days) = list {
            days.sort_unstable();
            days.dedup();
            return (Cadence::Weekly, at, days, String::new());
        }
    }
    (Cadence::Cron, base.at, base.days, c.to_owned())
}

/// A saved job to the form's prefill (`jobFormValues`).
pub fn job_form_values(j: &Job) -> FormValues {
    let (kind, at, days, cron) = cron_to_cadence(&j.cron);
    FormValues {
        name: j.name.clone(),
        target_lane_id: j.target.lane_id.clone().unwrap_or_default(),
        prompt: j.prompt.clone(),
        kind,
        at,
        days,
        cron,
        auto_approve: j.auto_approve,
        armed: j.armed,
        max_minutes: j.max_minutes,
        missed: j.missed.clone(),
    }
}

/// What create and edit send (`JobSpecOut`).
#[derive(Debug, Clone, PartialEq)]
pub struct JobSpec {
    /// Name.
    pub name: String,
    /// Prompt.
    pub prompt: String,
    /// Cron.
    pub cron: String,
    /// Lane.
    pub target: JobTarget,
    /// Full auto-mode.
    pub auto_approve: bool,
    /// Armed.
    pub armed: bool,
    /// Cap, minutes.
    pub max_minutes: f64,
    /// Missed-fire policy.
    pub missed: String,
}

/// The client-side checks shared by create and edit (`jobSpecFrom`). Editing keeps the saved
/// target when its agent left the list and the pick is unchanged.
///
/// # Errors
/// The sentence the form shows: a bad schedule or no agent.
pub fn job_spec_from(
    v: &FormValues,
    targets: &[TargetView],
    editing: Option<&Job>,
) -> Result<JobSpec, &'static str> {
    let cron = cadence_to_cron(v.kind, &v.at, &v.days, &v.cron)
        .ok_or("Pick a valid time, day set, or cron expression.")?;
    let target = match targets.iter().find(|t| t.lane_id == v.target_lane_id) {
        Some(t) => JobTarget {
            lane_id: Some(t.lane_id.clone()),
            name: t.name.clone(),
            cwd: t.cwd.clone(),
            model: t.model.clone(),
            repo: t.repo.clone(),
        },
        None => editing
            .filter(|e| e.target.lane_id.as_deref().unwrap_or_default() == v.target_lane_id)
            .map(|e| e.target.clone())
            .ok_or("Pick an agent (start one in Fleet first).")?,
    };
    Ok(JobSpec {
        name: v.name.clone(),
        prompt: v.prompt.clone(),
        cron,
        target,
        auto_approve: v.auto_approve,
        armed: v.armed,
        max_minutes: v.max_minutes,
        missed: v.missed.clone(),
    })
}

fn target_json(t: &JobTarget) -> Json {
    let mut m = Map::new();
    if let Some(id) = &t.lane_id {
        m.insert("laneId".into(), json!(id));
    }
    m.insert("name".into(), json!(t.name));
    m.insert("cwd".into(), json!(t.cwd));
    if let Some(x) = &t.model {
        m.insert("model".into(), json!(x));
    }
    if let Some(x) = &t.repo {
        m.insert("repo".into(), json!(x));
    }
    Json::Object(m)
}

/// The `POST /api/jobs` body.
pub fn spec_json(s: &JobSpec) -> Json {
    json!({
        "name": s.name, "prompt": s.prompt, "cron": s.cron, "target": target_json(&s.target),
        "autoApprove": s.auto_approve, "armed": s.armed, "maxMinutes": s.max_minutes, "missed": s.missed,
    })
}

/// Only the fields an edit changed, for `/api/jobs/update`'s `patch` (`jobPatch`).
pub fn job_patch(j: &Job, s: &JobSpec) -> Map<String, Json> {
    let mut out = Map::new();
    let full = spec_json(s);
    #[expect(clippy::float_cmp, reason = "the TS compares with ===")]
    let cap_changed = j.max_minutes != s.max_minutes;
    let changed = [
        ("name", j.name != s.name),
        ("prompt", j.prompt != s.prompt),
        ("cron", j.cron != s.cron),
        (
            "target",
            j.target.lane_id.as_deref().unwrap_or_default()
                != s.target.lane_id.as_deref().unwrap_or_default()
                || j.target.cwd != s.target.cwd,
        ),
        ("autoApprove", j.auto_approve != s.auto_approve),
        ("armed", j.armed != s.armed),
        ("maxMinutes", cap_changed),
        ("missed", j.missed != s.missed),
    ];
    for (k, diff) in changed {
        if diff && let Some(v) = full.get(k) {
            out.insert(k.to_owned(), v.clone());
        }
    }
    out
}

/// Caps a job name at the 80 UTF-16 units the engine keeps (`normalizeJobSpec` slices a JS
/// string), dropping whole chars so an emoji is never split into a lone surrogate.
pub fn cap_name(name: &mut String) {
    while name.encode_utf16().count() > 80 {
        name.pop();
    }
}
