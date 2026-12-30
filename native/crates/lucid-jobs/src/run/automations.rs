// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Scheduled goal loops (port of `desktop/automations.ts`): the list in
//! `<workspace>/.omp/automations.json`, when one is due, and its turn on the [`Timer`](super::timer::Timer).
//!
//! Stricter than the original:
//!
//! - A schedule needs a budget (`budgetUsd`), like every run.
//! - A schedule runs only as it was when it was switched on in this app. What was switched on is
//!   kept in the engine's data folder; a record of the list that differs from it is not due.
//!   Beside it lies when it ran last: the time in the list can put a run off, never bring it
//!   forward.
//! - An id that is in the list twice is not due and cannot be switched on.
//! - The list is written whole or not at all, and changed under a lock that every engine on this
//!   data folder takes.
//!
//! Schedules of built agents (`kind: "agent"`) are listed and never due here.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Zoned;
use lucid_base::atomic_file::write_atomic;
use lucid_base::common_lock::{FileLock, group_lock};
use lucid_base::path_guard::path_within;
use serde_json::{Map, Value, json};

use super::goal::GoalSpec;
use super::owner::{self, Claim, ClaimError, Interrupted};
use super::timer::{Due, Ran, Source};
use crate::js;
use crate::loop_budget::normalize_budget;

/// A list larger than this is not read.
const LIST_MAX: u64 = 4 * 1024 * 1024;
const MINUTE: f64 = 60_000.0;
/// How long a change waits for another engine's change of the same list.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// How often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cadence {
    /// Every so many minutes since the last run, or since it was made.
    Interval(u32),
    /// Once a day at this hour and minute, local time.
    Daily(i8, i8),
}

/// `Number(v)` for what JSON can hold.
fn number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js::string_to_number(s),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

/// A number as `JSON.stringify` writes it: a whole one without a fraction.
fn json_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        format!("{n:.0}")
            .parse::<i64>()
            .map_or_else(|_| json!(n), Value::from)
    } else {
        json!(n)
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// A cadence that is well formed, or None: a malformed one never runs.
pub fn normalize_cadence(c: &Value) -> Option<Cadence> {
    match c.get("kind")?.as_str()? {
        "interval" => {
            let every = number(c.get("everyMin").unwrap_or(&Value::Null)).floor();
            (1.0..=10_080.0)
                .contains(&every)
                .then(|| format!("{every}").parse().ok())
                .flatten()
                .map(Cadence::Interval)
        }
        "daily" => {
            let hhmm = c.get("hhmm").and_then(Value::as_str)?.as_bytes();
            let [h1, h2, b':', m1, m2] = *hhmm else {
                return None;
            };
            let digit = |b: u8| {
                b.is_ascii_digit()
                    .then(|| i8::try_from(b - b'0').ok())
                    .flatten()
            };
            let (hour, minute) = (digit(h1)? * 10 + digit(h2)?, digit(m1)? * 10 + digit(m2)?);
            (hour <= 23 && minute <= 59).then_some(Cadence::Daily(hour, minute))
        }
        _ => None,
    }
}

/// The cadence in words.
pub fn cadence_label(c: Cadence) -> String {
    match c {
        Cadence::Interval(every) if every % 1440 == 0 => {
            format!(
                "every {} day{}",
                every / 1440,
                if every == 1440 { "" } else { "s" }
            )
        }
        Cadence::Interval(every) if every % 60 == 0 => {
            format!(
                "every {} hour{}",
                every / 60,
                if every == 60 { "" } else { "s" }
            )
        }
        Cadence::Interval(every) => format!("every {every} min"),
        Cadence::Daily(hour, minute) => format!("daily at {hour:02}:{minute:02}"),
    }
}

/// One record of the list. Fields this code does not know stay in it.
#[derive(Clone, PartialEq)]
pub struct Automation(Map<String, Value>);

impl std::fmt::Debug for Automation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Automation")
            .field("id", &self.id())
            .finish_non_exhaustive()
    }
}

impl Automation {
    fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    /// Its id.
    pub fn id(&self) -> &str {
        self.text("id")
    }

    /// The record as the list holds it.
    pub fn json(&self) -> &Map<String, Value> {
        &self.0
    }

    /// Its cadence.
    pub fn cadence(&self) -> Option<Cadence> {
        normalize_cadence(self.0.get("cadence")?)
    }

    /// Switched on in the list.
    pub fn enabled(&self) -> bool {
        self.0.get("enabled").is_some_and(truthy)
    }

    /// Runs a built agent, not a goal loop.
    pub fn is_agent(&self) -> bool {
        self.text("kind") == "agent"
    }

    /// `lastRunAt ?? createdAt`; NaN when neither is a number.
    fn last(&self) -> f64 {
        let at = |key: &str| self.0.get(key).filter(|v| !v.is_null());
        at("lastRunAt")
            .or_else(|| at("createdAt"))
            .and_then(Value::as_f64)
            .unwrap_or(f64::NAN)
    }

    /// The moment it is next due: now or earlier when it is due already. None when it never is.
    pub fn due_at(&self, now: &Zoned) -> Option<f64> {
        self.due_after(self.last(), now)
    }

    /// [`due_at`](Self::due_at) for a last run at `last`.
    fn due_after(&self, last: f64, now: &Zoned) -> Option<f64> {
        if !self.enabled() || last.is_nan() {
            return None;
        }
        match self.cadence()? {
            Cadence::Interval(every) => Some(last + f64::from(every) * MINUTE),
            Cadence::Daily(hour, minute) => {
                let at = |day: jiff::civil::Date| {
                    let moment = day
                        .at(hour, minute, 0, 0)
                        .to_zoned(now.time_zone().clone())
                        .ok()?;
                    Some(ms(&moment))
                };
                let today = at(now.date())?;
                if last < today {
                    Some(today)
                } else {
                    at(now.date().tomorrow().ok()?)
                }
            }
        }
    }

    /// Due at `now` (`isDue`).
    pub fn is_due(&self, now: &Zoned) -> bool {
        self.due_at(now).is_some_and(|at| ms(now) >= at)
    }

    /// What switching it on fixes: everything a run is made of.
    fn armed_as(&self) -> String {
        let part = |key: &str| self.0.get(key).cloned().unwrap_or(Value::Null);
        json!(
            [
                "goal",
                "condition",
                "command",
                "maxIters",
                "cadence",
                "budgetUsd",
                "kind"
            ]
            .map(part)
        )
        .to_string()
    }

    /// The run it asks for.
    pub fn goal_spec(&self) -> GoalSpec {
        let command = Some(self.text("command").to_owned()).filter(|c| !c.is_empty());
        GoalSpec {
            goal: self.text("goal").to_owned(),
            condition: self.text("condition").to_owned(),
            command,
            max_iters: number(self.0.get("maxIters").unwrap_or(&Value::Null)),
            resume: None,
            budget_usd: number(self.0.get("budgetUsd").unwrap_or(&Value::Null)),
            criteria: String::new(),
            dial: None,
        }
    }
}

/// What the data folder keeps of a schedule that is switched on.
struct Armed {
    /// [`Automation::armed_as`] at that moment.
    run: String,
    /// When it ran last, or what the list said when it was switched on.
    last: Option<f64>,
}

impl Armed {
    fn of(armed: &Map<String, Value>, id: &str) -> Option<Self> {
        let entry = armed.get(id)?;
        Some(Self {
            run: entry.get("run")?.as_str()?.to_owned(),
            last: entry.get("last").and_then(Value::as_f64),
        })
    }

    fn json(&self) -> Value {
        json!({ "run": self.run, "last": self.last.map(json_number) })
    }
}

/// The text of a plain file of at most [`LIST_MAX`] bytes. A pipe under that name would keep the
/// reader waiting, so it is not opened.
fn read_list(path: &Path) -> Option<Value> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LIST_MAX {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The change that switches a record on or off.
fn enabled(on: Value) -> Map<String, Value> {
    Map::from_iter([("enabled".to_owned(), on)])
}

/// Whether `id` names more than one record: nobody can say then which of them is meant.
fn is_twice(list: &[Automation], id: &str) -> bool {
    list.iter().filter(|a| a.id() == id).nth(1).is_some()
}

fn ms(at: &Zoned) -> f64 {
    // Milliseconds since 1970 are far inside what a double holds exactly.
    format!("{}", at.timestamp().as_millisecond())
        .parse()
        .unwrap_or(f64::NAN)
}

/// The schedules of one workspace.
#[derive(Debug, Clone)]
pub struct Automations {
    workspace: PathBuf,
    data_root: PathBuf,
}

impl Automations {
    /// The schedules of `workspace`; what was switched on is kept under `data_root`.
    pub fn new(workspace: &Path, data_root: &Path) -> Self {
        Self {
            workspace: workspace.to_owned(),
            data_root: data_root.to_owned(),
        }
    }

    fn path(&self) -> Option<PathBuf> {
        let root = self.workspace.join(".omp");
        let file = root.join("automations.json");
        path_within(&root.to_string_lossy(), &file.to_string_lossy()).map(PathBuf::from)
    }

    fn key(&self) -> Option<String> {
        Some(owner::key(&fs::canonicalize(&self.workspace).ok()?))
    }

    fn runs(&self) -> PathBuf {
        self.data_root.join("runs")
    }

    /// Held over every read and write that belong together.
    fn lock(&self) -> Option<FileLock> {
        let group = format!("list-{}", self.key()?);
        group_lock(&self.runs(), &group, LOCK_WAIT).ok()?
    }

    fn armed_path(&self) -> Option<PathBuf> {
        Some(self.runs().join(format!("{}.armed.json", self.key()?)))
    }

    fn armed(&self) -> Map<String, Value> {
        match self.armed_path().and_then(|path| read_list(&path)) {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }

    /// Changes the entry of `id` in what is switched on; None removes it. Under the lock.
    fn arm(&self, id: &str, entry: Option<&Armed>) -> Option<()> {
        let mut armed = self.armed();
        match entry {
            Some(entry) => {
                armed.insert(id.to_owned(), entry.json());
            }
            None if armed.remove(id).is_none() => return Some(()),
            None => {}
        }
        let file = self.armed_path()?;
        fs::create_dir_all(file.parent()?).ok()?;
        write_atomic(&file, Value::Object(armed).to_string().as_bytes()).ok()?;
        Some(())
    }

    /// Whether `a` is as it was when it was switched on here.
    pub fn is_armed(&self, a: &Automation) -> bool {
        Armed::of(&self.armed(), a.id()).is_some_and(|armed| armed.run == a.armed_as())
    }

    /// The list, newest first. Anything wrong with it: empty.
    pub fn list(&self) -> Vec<Automation> {
        let read = match self.path().and_then(|path| read_list(&path)) {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        let keep = |v: Value| match v {
            Value::Object(a)
                if a.get("id").is_some_and(Value::is_string)
                    && a.get("goal").is_some_and(Value::is_string)
                    && a.get("cadence").and_then(normalize_cadence).is_some() =>
            {
                Some(Automation(a))
            }
            _ => None,
        };
        read.into_iter().filter_map(keep).collect()
    }

    fn write(&self, list: &[Automation]) -> bool {
        let Some(path) = self.path() else {
            return false;
        };
        let list: Vec<&Map<String, Value>> = list.iter().map(|a| &a.0).collect();
        let Ok(text) = serde_json::to_string_pretty(&list) else {
            return false;
        };
        path.parent()
            .is_some_and(|dir| fs::create_dir_all(dir).is_ok())
            && write_atomic(&path, text.as_bytes()).is_ok()
    }

    /// Make a schedule, switched off. None when the goal or the cadence is missing.
    pub fn create(&self, spec: &Value, id: &str, created_at: f64) -> Option<Automation> {
        let text = |key: &str| spec.get(key).and_then(Value::as_str).map_or("", js::trim);
        let goal = text("goal");
        let cadence = spec
            .get("cadence")
            .filter(|c| normalize_cadence(c).is_some())?;
        let budget = normalize_budget(number(spec.get("budgetUsd").unwrap_or(&Value::Null)));
        if goal.is_empty() {
            return None;
        }
        let command = text("command");
        let condition = [text("condition"), command, goal]
            .into_iter()
            .find(|c| !c.is_empty())?;
        let iters = number(spec.get("maxIters").unwrap_or(&Value::Null)).floor();
        let iters = if iters.is_nan() || iters == 0.0 {
            6.0
        } else {
            iters
        };
        let mut a = Map::new();
        a.insert("id".into(), id.into());
        a.insert("goal".into(), goal.into());
        a.insert("condition".into(), condition.into());
        if !command.is_empty() {
            a.insert("command".into(), command.into());
        }
        a.insert("maxIters".into(), json_number(iters.clamp(1.0, 20.0)));
        a.insert("cadence".into(), cadence.clone());
        a.insert("enabled".into(), false.into());
        a.insert("createdAt".into(), json_number(created_at));
        if budget > 0.0 {
            a.insert("budgetUsd".into(), json_number(budget));
        }
        if text("kind") == "agent" {
            let (spec_id, prompt) = (text("agentSpecId"), text("agentPrompt"));
            if spec_id.is_empty() || prompt.is_empty() {
                return None;
            }
            a.insert("kind".into(), "agent".into());
            a.insert("agentSpecId".into(), spec_id.into());
            a.insert("agentPrompt".into(), prompt.into());
            if !text("agentModel").is_empty() {
                a.insert("agentModel".into(), text("agentModel").into());
            }
        }
        let _lock = self.lock()?;
        let mut list = self.list();
        list.insert(0, Automation(a));
        self.write(&list).then(|| list.swap_remove(0))
    }

    /// Change fields of one record; its id and the time it was made stay. None when it is not
    /// there, the new cadence is malformed, or the list cannot be written.
    pub fn update(&self, id: &str, patch: &Map<String, Value>) -> Option<Automation> {
        let _lock = self.lock()?;
        self.change(id, patch)
    }

    /// [`update`](Self::update), under the lock.
    fn change(&self, id: &str, patch: &Map<String, Value>) -> Option<Automation> {
        let mut list = self.list();
        let at = list.iter().position(|a| a.id() == id)?;
        if patch
            .get("cadence")
            .is_some_and(|c| truthy(c) && normalize_cadence(c).is_none())
        {
            return None;
        }
        for (key, value) in patch {
            if key != "id" && key != "createdAt" {
                list[at].0.insert(key.clone(), value.clone());
            }
        }
        self.write(&list).then(|| list.swap_remove(at))
    }

    /// Switch a schedule on, as it is now. A person does this, through the app. None, and nothing
    /// changes, for one without a budget and for an id that is in the list twice.
    pub fn switch_on(&self, id: &str) -> Option<Automation> {
        let _lock = self.lock()?;
        let list = self.list();
        let a = list.iter().find(|a| a.id() == id)?;
        if normalize_budget(a.goal_spec().budget_usd) <= 0.0 || is_twice(&list, id) {
            return None;
        }
        let a = self.change(id, &enabled(true.into()))?;
        let before = Armed::of(&self.armed(), id).and_then(|armed| armed.last);
        let ran = before.unwrap_or(f64::NAN).max(a.last());
        let entry = Armed {
            run: a.armed_as(),
            last: Some(ran).filter(|at| at.is_finite()),
        };
        self.arm(id, Some(&entry))?;
        Some(a)
    }

    /// Switch a schedule off.
    pub fn switch_off(&self, id: &str) -> Option<Automation> {
        let _lock = self.lock()?;
        // First what lets it run, so that a list that cannot be written does not keep it on.
        self.arm(id, None)?;
        self.change(id, &enabled(false.into()))
    }

    /// Take a record off the list. Written back into it by hand, it is switched off.
    pub fn delete(&self, id: &str) -> bool {
        let Some(_lock) = self.lock() else {
            return false;
        };
        let list = self.list();
        let rest: Vec<Automation> = list.iter().filter(|a| a.id() != id).cloned().collect();
        rest.len() != list.len() && self.arm(id, None).is_some() && self.write(&rest)
    }

    /// `id` ran at `at`: in the data folder, which is what counts, and in the list, which shows
    /// it. None when the first cannot be written or `id` is switched off by now. Under the lock.
    fn stamp(&self, id: &str, at: f64, result: Option<&str>) -> Option<()> {
        let armed = Armed::of(&self.armed(), id).and_then(|entry| {
            let last = Some(at);
            self.arm(id, Some(&Armed { last, ..entry }))
        });
        let mut patch = Map::new();
        patch.insert("lastRunAt".into(), json_number(at));
        if let Some(result) = result {
            patch.insert("lastResult".into(), js::head(result, 200).into());
        }
        let _ = self.change(id, &patch); // the list only shows it
        armed
    }

    /// The goal schedules that may run, each with the moment it is due.
    fn runnable(&self, now: &Zoned) -> Vec<(f64, Automation)> {
        let list = self.list();
        let armed = self.armed();
        list.iter()
            .filter(|a| !a.is_agent() && !is_twice(&list, a.id()))
            .filter_map(|a| {
                let armed = Armed::of(&armed, a.id()).filter(|armed| armed.run == a.armed_as())?;
                // The later of the two; `max` passes over one that is no number.
                let ran = armed.last.unwrap_or(f64::NAN).max(a.last());
                Some((a.due_after(ran, now)?, a.clone()))
            })
            .collect()
    }
}

/// How a due schedule runs: the engine starts what it needs and runs the loop on `claim`. What it
/// returns is the result line of the list.
pub type Runner = dyn Fn(&Automation, &mut Claim, Option<Interrupted>) -> String + Send + Sync;

/// The schedules of a workspace as a source of the timer.
pub struct AutomationJobs {
    list: Automations,
    run: Box<Runner>,
}

impl std::fmt::Debug for AutomationJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationJobs")
            .field("list", &self.list)
            .finish_non_exhaustive()
    }
}

impl AutomationJobs {
    /// `run` is called on the timer's thread, one schedule at a time.
    pub fn new(list: Automations, run: Box<Runner>) -> Self {
        Self { list, run }
    }
}

impl Source for AutomationJobs {
    fn next(&self, now: &Zoned) -> Option<Due> {
        // The one that waited longest first.
        let first = self
            .list
            .runnable(now)
            .into_iter()
            .min_by(|(x, a), (y, b)| x.total_cmp(y).then(a.last().total_cmp(&b.last())))?;
        Some(Due {
            at_ms: first.0,
            id: first.1.id().to_owned(),
        })
    }

    fn run(&self, id: &str, now: &Zoned) -> Ran {
        let list = &self.list;
        let (mut claim, left) = match owner::claim(&list.data_root, &list.workspace) {
            Ok(claimed) => claimed,
            Err(ClaimError::Held | ClaimError::Io(_)) => return Ran::Busy,
        };
        let a = {
            let Some(_lock) = list.lock() else {
                return Ran::Busy;
            };
            // Read again under the claim: another engine may have run it since it was found due,
            // or a person switched it off.
            let due = list.runnable(now).into_iter().find(|(_, a)| a.id() == id);
            let Some((_, a)) = due.filter(|(at, _)| ms(now) >= *at) else {
                return Ran::Done;
            };
            // Before it runs: a run that takes long, or never returns, is not due again.
            if list.stamp(id, ms(now), None).is_none() {
                return Ran::Busy;
            }
            a
        };
        let result = if normalize_budget(a.goal_spec().budget_usd) > 0.0 {
            (self.run)(&a, &mut claim, left)
        } else {
            "refused: this schedule has no budget".to_owned()
        };
        if let Some(_lock) = list.lock() {
            let _ = list.stamp(id, ms(&Zoned::now()).max(ms(now)), Some(&result));
        }
        Ran::Done
    }
}
