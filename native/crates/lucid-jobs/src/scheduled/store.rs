// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The scheduled jobs list (port of `desktop/scheduled_jobs.ts`): `~/.omp/lucid-scheduled-jobs.json`
//! (`LUCID_SCHEDULED_JOBS_FILE`), when a job is due, and the claim that lets one engine run a fire.
//!
//! The TypeScript engine reads and writes the same list and takes the same claim, so a record is kept
//! as the JSON object it is: what this code does not know stays in it. One difference: a list that is
//! there and does not parse is never written over.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::{Timestamp, Zoned, tz::TimeZone};
use lucid_base::atomic_file::write_atomic;
use lucid_base::processes::pid_alive;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::cron::{next_fire, parse_cron};
use crate::js;

/// Runs kept per job.
pub const HISTORY_MAX: usize = 50;
/// A one-time run is at most this far ahead (cron has no year).
const ONCE_MAX_AHEAD_MS: i64 = 366 * 86_400_000;
/// How late a missed `run-once` fire still runs.
pub const MISSED_GRACE_MS: i64 = 2 * 3_600_000;
/// A run's cap when the job names none.
pub const MAX_MINUTES_DEFAULT: f64 = 60.0;
const MAX_MINUTES_CAP: f64 = 12.0 * 60.0;
const WAKE_STORE_VERSION: u8 = 1;
const FIRE_CLAIM_STALE_MS: u128 = 13 * 3_600_000;

/// A number as JavaScript writes it: a whole one without a fraction.
#[must_use]
pub fn number(x: f64) -> Value {
    // Every whole number below 2^53 prints without an exponent or a fraction, and fits an i64.
    if x.fract() == 0.0
        && x.abs() < 9_007_199_254_740_992.0
        && let Ok(whole) = js::number_to_string(x).parse::<i64>()
    {
        return Value::from(whole);
    }
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// `String(v ?? "")`.
fn string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.as_f64().map_or_else(String::new, js::number_to_string),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| string(Some(i)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
    }
}

/// `Number(v)` for a value that is there.
fn to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js::string_to_number(s),
        Value::Array(_) => js::string_to_number(&string(Some(v))),
        Value::Object(_) => f64::NAN,
    }
}

/// A job of the list, as the object the file holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Job(pub Map<String, Value>);

impl Job {
    /// The text of `key`; empty when it holds no string.
    #[must_use]
    pub fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }

    /// The number of `key`.
    #[must_use]
    pub fn num(&self, key: &str) -> Option<f64> {
        self.0.get(key).and_then(Value::as_f64)
    }

    /// Whether `key` holds `true`.
    #[must_use]
    pub fn flag(&self, key: &str) -> bool {
        self.0.get(key) == Some(&Value::Bool(true))
    }

    /// The job's id.
    #[must_use]
    pub fn id(&self) -> &str {
        self.text("id")
    }

    /// Whether the user switched it on.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.flag("armed")
    }

    /// Why it does not run until it is armed again.
    #[must_use]
    pub fn suspended(&self) -> Option<&str> {
        self.0
            .get("suspended")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }

    /// The agent it runs on (`target`).
    #[must_use]
    pub fn target(&self, key: &str) -> Option<&str> {
        self.0.get("target")?.get(key)?.as_str()
    }

    /// The cap of one run, in minutes.
    #[must_use]
    pub fn max_minutes(&self) -> f64 {
        self.num("maxMinutes").unwrap_or(MAX_MINUTES_DEFAULT)
    }

    /// Puts `value` under `key`.
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.to_owned(), value.into());
    }

    /// Takes `key` out, keeping the order of the rest.
    pub fn remove(&mut self, key: &str) {
        self.0.shift_remove(key);
    }

    /// The runs, newest first.
    #[must_use]
    pub fn history(&self) -> &[Value] {
        self.0
            .get("history")
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// `withRun`: the run on top of the history (a `waiting` row gives way), the cursor at its fire,
    /// and a one-time job switched off.
    pub fn with_run(&mut self, run: Map<String, Value>, fire_at: i64) {
        let started = run.get("startedAt").cloned().unwrap_or(Value::Null);
        let outcome = run.get("outcome").cloned().unwrap_or(Value::Null);
        let mut history = vec![Value::Object(run)];
        history.extend(
            self.history()
                .iter()
                .filter(|h| h.get("outcome").and_then(Value::as_str) != Some("waiting"))
                .take(HISTORY_MAX - 1)
                .cloned(),
        );
        self.set("lastFireAt", fire_at);
        self.set("lastRunAt", started);
        self.set("lastOutcome", outcome);
        self.set("history", history);
        if self.flag("once") {
            self.set("armed", false);
        }
    }

    /// The next time after `now` its schedule names; `None` for a schedule that never fires.
    #[must_use]
    pub fn next_fire_at(&self, now: f64) -> Option<i64> {
        next_fire_ms(self.text("cron"), now)
    }
}

/// `ms` as a local time; `None` outside the range of a date.
#[must_use]
pub fn local(ms: f64) -> Option<Zoned> {
    // A date in JavaScript holds whole milliseconds.
    let whole: i64 = js::number_to_string(ms.trunc()).parse().ok()?;
    Some(
        Timestamp::from_millisecond(whole)
            .ok()?
            .to_zoned(TimeZone::system()),
    )
}

fn next_fire_ms(cron: &str, now: f64) -> Option<i64> {
    next_fire(cron, &local(now)?).map(|z| z.timestamp().as_millisecond())
}

/// What the schedule says at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a closed set")]
pub enum Due {
    /// Nothing is due.
    No,
    /// The fire at `fire_at` is due; `late` past its minute.
    Yes {
        /// When it was scheduled, in milliseconds.
        fire_at: i64,
        /// It is made up for.
        late: bool,
    },
    /// A fire passed that the job does not make up for; the cursor moves to it.
    Skipped(i64),
}

/// `dueVerdict`.
#[must_use]
pub fn due_verdict(job: &Job, now: i64) -> Due {
    if !job.armed() || job.suspended().is_some() {
        return Due::No;
    }
    let Some(mut cursor) = job
        .num("lastFireAt")
        .or_else(|| job.num("createdAt"))
        .and_then(local)
    else {
        return Due::No;
    };
    let Some(fields) = parse_cron(job.text("cron")) else {
        return Due::No;
    };
    let mut latest = None;
    // Every fire that has passed, capped so a stale cursor cannot spin.
    for _ in 0..10_000 {
        let Some(next) = crate::cron::next_fire_from(&fields, &cursor) else {
            break;
        };
        if next.timestamp().as_millisecond() > now {
            break;
        }
        latest = Some(next.timestamp().as_millisecond());
        cursor = next;
    }
    let Some(latest) = latest else { return Due::No };
    let late = now - latest > 60_000;
    if !late || (job.text("missed") == "run-once" && now - latest <= MISSED_GRACE_MS) {
        Due::Yes {
            fire_at: latest,
            late,
        }
    } else {
        Due::Skipped(latest)
    }
}

/// `normalizeJobSpec`: what the window sent as the fields of a job, or why it is none.
///
/// # Errors
/// The reason, as the user reads it.
#[expect(
    clippy::too_many_lines,
    reason = "one check after the other, as the original"
)]
pub fn normalize_spec(raw: &Value, now: i64) -> Result<Map<String, Value>, String> {
    let Some(o) = raw.as_object().map(Some).or(raw.is_array().then_some(None)) else {
        return Err("job must be an object".to_owned());
    };
    let empty = Map::new();
    let o = o.unwrap_or(&empty);
    let field = |key: &str| js::trim(&string(o.get(key))).to_owned();
    let name = js::head(&field("name"), 80).to_owned();
    if name.is_empty() {
        return Err("a job needs a name".to_owned());
    }
    let prompt = field("prompt");
    if prompt.is_empty() {
        return Err("a job needs the prompt it sends to the agent".to_owned());
    }
    if prompt.encode_utf16().count() > 8000 {
        return Err("the prompt is longer than 8000 characters".to_owned());
    }
    let t = o.get("target").and_then(Value::as_object).unwrap_or(&empty);
    let cwd = js::trim(&string(t.get("cwd"))).to_owned();
    if cwd.is_empty() {
        return Err("a job needs the agent's folder".to_owned());
    }
    let mut target = Map::new();
    let named = js::head(js::trim(&string(t.get("name"))), 80).to_owned();
    let named = if named.is_empty() {
        cwd.split(['\\', '/'])
            .rfind(|p| !p.is_empty())
            .unwrap_or("lane")
            .to_owned()
    } else {
        named
    };
    target.insert("name".to_owned(), named.into());
    target.insert("cwd".to_owned(), cwd.into());
    for key in ["laneId", "model", "repo"] {
        if let Some(v) = t.get(key).and_then(Value::as_str).map(js::trim)
            && !v.is_empty()
        {
            let v = if key == "repo" { js::head(v, 160) } else { v };
            target.insert(key.to_owned(), v.into());
        }
    }
    let cron = field("cron");
    if parse_cron(&cron).is_none() {
        let shown = if cron.is_empty() { "(empty)" } else { &cron };
        return Err(format!(
            "\"{shown}\" is not a schedule LUCID understands (minute hour day month weekday)"
        ));
    }
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "a time in ms"
    )]
    let next = next_fire_ms(&cron, now as f64);
    let Some(next) = next else {
        return Err(format!("\"{cron}\" never fires (no such date)"));
    };
    let asked = o
        .get("maxMinutes")
        .filter(|v| !v.is_null())
        .map_or(MAX_MINUTES_DEFAULT, to_number);
    let asked = if asked == 0.0 || asked.is_nan() {
        MAX_MINUTES_DEFAULT
    } else {
        asked
    };
    let max_minutes = js::min(MAX_MINUTES_CAP, js::max(1.0, js::round(asked)));
    let missed = if o.get("missed").and_then(Value::as_str) == Some("skip") {
        "skip"
    } else {
        "run-once"
    };
    let once = o.get("once") == Some(&Value::Bool(true));
    if once {
        let parts: Vec<&str> = cron.split(' ').collect();
        let short = |p: &&str| (1..=2).contains(&p.len()) && p.bytes().all(|x| x.is_ascii_digit());
        let dated =
            parts.len() == 5 && parts.last() == Some(&"*") && parts.iter().take(4).all(short);
        if !dated {
            return Err("a one-time run needs one date and one time".to_owned());
        }
        if next - now > ONCE_MAX_AHEAD_MS {
            return Err("a one-time run must be within the next year".to_owned());
        }
    }
    let model = field("model");
    if model.encode_utf16().count() > 200
        || model
            .chars()
            .any(|c| matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'))
    {
        return Err("that is not a model name".to_owned());
    }
    let mut spec = Map::new();
    spec.insert("name".to_owned(), name.into());
    spec.insert("prompt".to_owned(), prompt.into());
    spec.insert("target".to_owned(), target.into());
    spec.insert("cron".to_owned(), cron.into());
    spec.insert(
        "armed".to_owned(),
        (o.get("armed") == Some(&Value::Bool(true))).into(),
    );
    spec.insert(
        "autoApprove".to_owned(),
        (o.get("autoApprove") == Some(&Value::Bool(true))).into(),
    );
    spec.insert("maxMinutes".to_owned(), number(max_minutes));
    spec.insert("missed".to_owned(), missed.into());
    spec.insert("once".to_owned(), once.into());
    spec.insert("model".to_owned(), model.into());
    spec.insert(
        "report".to_owned(),
        (o.get("report") == Some(&Value::Bool(true))).into(),
    );
    Ok(spec)
}

/// `createJob`: the spec with its id, made at `now`.
#[must_use]
pub fn create_job(spec: Map<String, Value>, now: i64, id: String) -> Job {
    let mut job = Map::new();
    job.insert("id".to_owned(), id.into());
    job.extend(spec);
    job.insert("createdAt".to_owned(), now.into());
    job.insert("history".to_owned(), json!([]));
    Job(job)
}

/// `loadJobs` for one record: `None` for what is no job.
fn read_job(v: Value) -> Option<Job> {
    let Value::Object(mut o) = v else { return None };
    let strings = ["id", "name", "prompt", "cron"]
        .iter()
        .all(|k| o.get(*k).is_some_and(Value::is_string));
    let folder = o
        .get("target")
        .and_then(|t| t.get("cwd"))
        .is_some_and(Value::is_string);
    if !strings || !folder {
        return None;
    }
    if !o.get("history").is_some_and(Value::is_array) {
        o.insert("history".to_owned(), json!([]));
    }
    for key in ["armed", "autoApprove", "once"] {
        let on = o.get(key) == Some(&Value::Bool(true));
        o.insert(key.to_owned(), on.into());
    }
    let missed = if o.get("missed").and_then(Value::as_str) == Some("skip") {
        "skip"
    } else {
        "run-once"
    };
    o.insert("missed".to_owned(), missed.into());
    let minutes = o.get("maxMinutes").map_or(f64::NAN, to_number);
    let minutes = if minutes == 0.0 || minutes.is_nan() {
        MAX_MINUTES_DEFAULT
    } else {
        minutes
    };
    o.insert("maxMinutes".to_owned(), number(minutes));
    Some(Job(o))
}

/// `JSON.stringify` escapes half of a cut surrogate pair, which no Rust string holds: U+FFFD in
/// its place, as UTF-8 writes it.
fn whole_pairs(text: &str) -> String {
    let unit = |at: usize| {
        text.get(at..at + 6)
            .filter(|e| e.starts_with("\\u"))
            .and_then(|e| u16::from_str_radix(&e[2..], 16).ok())
    };
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    let mut at = 0;
    while let Some(found) = text[at..].find('\\') {
        at += found;
        let (len, lone) = match unit(at) {
            Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => (12, false),
            Some(0xD800..=0xDFFF) => (6, true),
            Some(_) => (6, false),
            // Any other escape is two characters, so a backslash of the text starts none.
            None => (2, false),
        };
        if lone {
            out.push_str(&text[done..at]);
            out.push_str("\\ufffd");
            done = at + len;
        }
        at = text.ceil_char_boundary((at + len).min(text.len()));
    }
    out.push_str(&text[done..]);
    out
}

fn jobs_of(text: &str) -> Option<Vec<Job>> {
    let parsed = serde_json::from_str(text).or_else(|_| serde_json::from_str(&whole_pairs(text)));
    let list = match parsed.ok()? {
        Value::Array(list) => list,
        Value::Object(mut o) => match o.remove("jobs") {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    Some(list.into_iter().filter_map(read_job).collect())
}

/// The list's file, and the claims beside it.
#[derive(Debug, Clone)]
pub struct Store {
    file: PathBuf,
}

impl Store {
    #[must_use]
    /// The list in `file`.
    pub fn new(file: PathBuf) -> Self {
        Self { file }
    }

    /// The list's file.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The jobs; none when there is no list or it does not parse.
    #[must_use]
    pub fn load(&self) -> Vec<Job> {
        self.read().unwrap_or_default()
    }

    /// The jobs; none when there is no list. For who writes the list back: a list that was not read must not be
    /// taken for an empty one.
    ///
    /// # Errors
    /// A list is there that cannot be read or does not parse.
    pub fn read(&self) -> io::Result<Vec<Job>> {
        match fs::read_to_string(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
            Ok(text) => jobs_of(&text)
                .ok_or_else(|| io::Error::other("the scheduled jobs list cannot be read")),
        }
    }

    /// Writes the list, for the user alone: it holds the wake nonce of each armed job.
    ///
    /// # Errors
    /// The write failed, or a list is there that cannot be read: it is left as it is.
    pub fn save(&self, jobs: &[Job]) -> io::Result<()> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Kept<'a> {
            wake_version: u8,
            jobs: &'a [Job],
        }
        match fs::read_to_string(&self.file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            Ok(text) if jobs_of(&text).is_none() => {
                return Err(io::Error::other(
                    "the scheduled jobs list cannot be read, so it is not written over",
                ));
            }
            _ => {}
        }
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let kept = Kept {
            wake_version: WAKE_STORE_VERSION,
            jobs,
        };
        write_atomic(&self.file, &serde_json::to_vec_pretty(&kept)?)?;
        Ok(())
    }

    /// `claimFire`: the right to run this job, until the claim is dropped. `None` when another
    /// engine has it, or when no claim can be made.
    #[must_use]
    pub fn claim_fire(&self, job_id: &str) -> Option<FireClaim> {
        let safe: String = job_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let mut name = self.file.clone().into_os_string();
        name.push(format!(".fire-{safe}.claim"));
        let file = PathBuf::from(name);
        if let Some(dir) = file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // `<pid>:<nonce>`: a release removes only this claim, never one that took over.
        let token = format!("{}:{}", std::process::id(), random_hex(8)?);
        for _ in 0..2 {
            let mut open = OpenOptions::new();
            open.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
            match open.open(&file) {
                Ok(mut made) => {
                    made.write_all(token.as_bytes()).ok()?;
                    return Some(FireClaim { file, token });
                }
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return None,
                Err(_) => {}
            }
            // Gone between the two calls: try again.
            let Some((body, age)) = read_claim(&file) else {
                continue;
            };
            let pid = body.split(':').next().and_then(|p| p.parse::<i64>().ok());
            // An empty body is a claim being written now: abandoned only when old.
            let stale = age > FIRE_CLAIM_STALE_MS
                || if body.is_empty() {
                    age > 10_000
                } else {
                    !pid.is_some_and(pid_alive)
                };
            if !stale {
                return None;
            }
            // A rename succeeds once; then it is checked that what was taken is what was judged.
            if let Some((tomb, taken)) = take_claim(&file) {
                if taken != body {
                    restore_claim(&tomb, &file);
                    return None;
                }
                let _ = fs::remove_file(tomb);
            }
        }
        None
    }
}

/// `n` random bytes in hex; `None` without a source of them.
fn random_hex(n: usize) -> Option<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    }))
}

/// The claim's text and age in milliseconds.
fn read_claim(file: &Path) -> Option<(String, u128)> {
    let mut f = File::open(file).ok()?;
    let mut body = String::new();
    f.read_to_string(&mut body).ok()?;
    let modified = f.metadata().ok()?.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .map_or(0, |d| d.as_millis());
    Some((js::trim(&body).to_owned(), age))
}

fn take_claim(file: &Path) -> Option<(PathBuf, String)> {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{}-{}.taken", std::process::id(), random_hex(6)?));
    let tomb = PathBuf::from(name);
    fs::rename(file, &tomb).ok()?;
    let body = read_claim(&tomb).map(|(body, _)| body).unwrap_or_default();
    Some((tomb, body))
}

fn restore_claim(tomb: &Path, file: &Path) {
    // A newer claim may hold the name.
    let _ = fs::hard_link(tomb, file);
    let _ = fs::remove_file(tomb);
}

/// A fire this engine holds.
#[derive(Debug)]
pub struct FireClaim {
    file: PathBuf,
    token: String,
}

impl Drop for FireClaim {
    fn drop(&mut self) {
        let Some((tomb, body)) = take_claim(&self.file) else {
            return;
        };
        if body == self.token {
            let _ = fs::remove_file(tomb);
        } else {
            restore_claim(&tomb, &self.file);
        }
    }
}
