// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Schedule this Agent" as pure rules (`desktop/renderer/agent_schedule.ts`) and the slice of
//! `desktop/cron.ts` they need (`parseCron`, `nextFireFrom`).
//!
//! Every instant here is *wall* milliseconds: epoch ms on the local clock face. The crate has no
//! time zone source, so the area feeds UTC (see `PORTING` notes in the report); the cron the form
//! writes is clock-face text either way, and the engine reads it in its own zone.

use serde_json::Value;

/// One of the five repeats (`Repeat`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeat {
    /// One date and time; the engine disarms it after it fires.
    Once,
    /// Every day.
    Daily,
    /// Monday to Friday.
    Weekdays,
    /// Chosen days of the week.
    Weekly,
    /// One day of the month, 1 to 28.
    Monthly,
}

/// `REPEATS`: the segmented choice, in order.
pub(crate) const REPEATS: [(Repeat, &str); 5] = [
    (Repeat::Once, "Once"),
    (Repeat::Daily, "Daily"),
    (Repeat::Weekdays, "Weekdays"),
    (Repeat::Weekly, "Weekly"),
    (Repeat::Monthly, "Monthly"),
];
/// `DAY_NAMES`, Sunday first.
pub(crate) const DAY_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DAY: i64 = 86_400_000;
/// `ONCE_MAX_DAYS`: the engine's one-time limit, kept a day inside it.
pub(crate) const ONCE_MAX_DAYS: i64 = 365;
/// `PROMPT_MAX`: the instructions box limit.
pub(crate) const PROMPT_MAX: usize = 8000;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The schedule form (`ScheduleForm`).
#[derive(Debug, Clone)]
pub(crate) struct ScheduleForm {
    /// The repeat.
    pub repeat: Repeat,
    /// `HH:MM`, 24-hour.
    pub time: String,
    /// `YYYY-MM-DD` (once).
    pub date: String,
    /// 0 = Sunday (weekly).
    pub days: Vec<u8>,
    /// 1..28 (monthly).
    pub dom: u8,
}

/// A form that can be saved: its cron and whether it fires once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cron {
    /// Five-field cron.
    pub cron: String,
    /// `once: true` on the job.
    pub once: bool,
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day number: (year, month 1..12, day 1..31).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// A wall instant split into its clock face.
#[derive(Debug, Clone, Copy)]
struct Wall {
    day: i64,
    month: i64,
    dom: i64,
    dow: i64,
    hour: i64,
    minute: i64,
}

fn wall(ms: i64) -> Wall {
    let day = ms.div_euclid(DAY);
    let (_, month, dom) = civil_from_days(day);
    let rest = ms.rem_euclid(DAY) / 60_000;
    Wall {
        day,
        month,
        dom,
        dow: (day + 4).rem_euclid(7),
        hour: rest / 60,
        minute: rest % 60,
    }
}

/// Two ASCII digits.
fn two(s: &str) -> Option<i64> {
    (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `scheduleCron`: the form as a cron, or the reason it cannot be saved.
pub(crate) fn schedule_cron(form: &ScheduleForm, now: i64) -> Result<Cron, &'static str> {
    let (hour, minute) = form
        .time
        .trim()
        .split_once(':')
        .and_then(|(h, m)| Some((two(h)?, two(m)?)))
        .filter(|&(h, m)| h <= 23 && m <= 59)
        .ok_or("Pick a time of day.")?;
    let rep = |once, tail: String| {
        Ok(Cron {
            cron: format!("{minute} {hour} {tail}"),
            once,
        })
    };
    match form.repeat {
        Repeat::Once => {
            let mut p = form.date.split('-');
            let (y, m, d) = match (p.next(), p.next(), p.next(), p.next()) {
                (Some(y), Some(m), Some(d), None)
                    if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    (y.parse::<i64>().ok(), two(m), two(d))
                }
                _ => (None, None, None),
            };
            let (Some(y), Some(m), Some(d)) = (y, m, d) else {
                return Err("Pick the date it should run.");
            };
            // PORT-QUIRK: `new Date(y, m - 1, d)` rolls an out-of-range day into the next month and
            // the check only compares the day of the month, so month 13 is accepted as January.
            let mon = (m - 1).rem_euclid(12) + 1;
            let year = y + (m - 1).div_euclid(12);
            let day = days_from_civil(year, mon, 1) + d - 1;
            if civil_from_days(day).2 != d {
                return Err("That date does not exist.");
            }
            let at = day * DAY + (hour * 60 + minute) * 60_000;
            if at <= now + 60_000 {
                return Err("That time has already passed. Pick a later one.");
            }
            if at - now > ONCE_MAX_DAYS * DAY {
                return Err("A one-time run can be at most a year ahead.");
            }
            rep(true, format!("{d} {m} *"))
        }
        Repeat::Daily => rep(false, "* * *".into()),
        Repeat::Weekdays => rep(false, "* * 1-5".into()),
        Repeat::Weekly => {
            let mut days: Vec<u8> = form.days.iter().copied().filter(|&d| d <= 6).collect();
            days.sort_unstable();
            days.dedup();
            if days.is_empty() {
                return Err("Pick at least one day of the week.");
            }
            let list: Vec<String> = days.iter().map(u8::to_string).collect();
            rep(false, format!("* * {}", list.join(",")))
        }
        Repeat::Monthly => {
            if !(1..=28).contains(&form.dom) {
                return Err("Pick a day of the month from 1 to 28.");
            }
            rep(false, format!("{} * *", form.dom))
        }
    }
}

/// `fmtTime`: "9:05 AM" (en-US, the renderer's default locale).
pub(crate) fn fmt_time(hour: i64, minute: i64) -> String {
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{minute:02} {}", if hour < 12 { "AM" } else { "PM" })
}

/// `fmtWhen`: "Tue, Dec 2, 9:00 AM".
pub(crate) fn fmt_when(ms: i64) -> String {
    let w = wall(ms);
    let mon = MONTHS[usize::try_from(w.month - 1).unwrap_or(0)];
    let dow = DAY_NAMES[usize::try_from(w.dow).unwrap_or(0)];
    format!("{dow}, {mon} {}, {}", w.dom, fmt_time(w.hour, w.minute))
}

fn ordinal(n: u32) -> String {
    let suf = match (n % 10, n) {
        (1, n) if n != 11 => "st",
        (2, n) if n != 12 => "nd",
        (3, n) if n != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suf}")
}

/// A parsed five-field cron (`CronFields`); sets are bit masks.
#[derive(Debug, Clone, Copy)]
struct Fields {
    minute: u64,
    hour: u64,
    dom: u64,
    month: u64,
    dow: u64,
    dom_any: bool,
    dow_any: bool,
}

fn parse_field(src: &str, lo: u32, hi: u32) -> Option<(u64, bool)> {
    let num = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
    };
    let (mut set, mut any) = (0u64, false);
    for part in src.split(',') {
        let mut it = part.split('/');
        let range = it.next().filter(|s| !s.is_empty())?;
        let step_src = it.next();
        let step = match step_src {
            None => 1,
            Some(s) => num(s).filter(|&n| n >= 1)?,
        };
        let (a, b) = if range == "*" {
            any |= step == 1;
            (lo, hi)
        } else if let Some(a) = num(range) {
            (a, if step_src.is_none() { a } else { hi })
        } else {
            let (x, y) = range.split_once('-')?;
            (num(x)?, num(y)?)
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            set |= 1 << v;
            v += step;
        }
    }
    Some((set, any))
}

/// Each cron field's bounds (`RANGES` in `cron.ts`).
const CRON_RANGES: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];

/// `parseCron`, macros included.
fn parse_cron(expr: &str) -> Option<Fields> {
    let text = match expr.trim() {
        "@hourly" => "0 * * * *",
        "@daily" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        t => t,
    };
    let p: Vec<&str> = text.split_whitespace().collect();
    if p.len() != 5 {
        return None;
    }
    let parsed: Vec<(u64, bool)> = p
        .iter()
        .zip(CRON_RANGES)
        .map(|(src, (lo, hi))| parse_field(src, lo, hi))
        .collect::<Option<_>>()?;
    let (minute, hour, month) = (parsed[0].0, parsed[1].0, parsed[3].0);
    let (dates, dates_any) = parsed[2];
    let (mut weekdays, weekdays_any) = parsed[4];
    if weekdays & (1 << 7) != 0 {
        weekdays = (weekdays | 1) & !(1 << 7);
    }
    Some(Fields {
        minute,
        hour,
        dom: dates,
        month,
        dow: weekdays,
        dom_any: dates_any,
        dow_any: weekdays_any,
    })
}

fn has(set: u64, v: i64) -> bool {
    u32::try_from(v).is_ok_and(|v| v < 64 && set & (1 << v) != 0)
}

/// `nextFireFrom`: the first instant strictly after `after`, within five years.
// PORT-QUIRK-free deliberate difference: no DST rule (one wall clock, no gaps or repeats).
fn next_fire(f: &Fields, after: i64) -> Option<i64> {
    let start = after.div_euclid(60_000) * 60_000 + 60_000;
    let first = wall(start).day;
    for day in first..first + 5 * 366 {
        let w = wall(day * DAY);
        let (by_date, by_weekday) = (has(f.dom, w.dom), has(f.dow, w.dow));
        let day_ok = match (f.dom_any, f.dow_any) {
            (true, true) => true,
            (true, false) => by_weekday,
            (false, true) => by_date,
            (false, false) => by_date || by_weekday,
        };
        if !has(f.month, w.month) || !day_ok {
            continue;
        }
        for h in (0..24).filter(|&h| has(f.hour, h)) {
            for m in (0..60).filter(|&m| has(f.minute, m)) {
                let t = day * DAY + (h * 60 + m) * 60_000;
                if t >= start {
                    return Some(t);
                }
            }
        }
    }
    None
}

/// `firesBetween(expr, from, to, 1)[0]`.
fn first_fire(cron: &str, from: i64, to: i64) -> Option<i64> {
    next_fire(&parse_cron(cron)?, from).filter(|&t| t <= to)
}

/// `nextRun`: the next fire after `now`, within 400 days.
pub(crate) fn next_run(cron: &str, now: i64) -> Option<i64> {
    first_fire(cron, now, now + 400 * DAY)
}

/// `describeSchedule`: one line, "Every weekday at 9:00 AM"; the raw cron when it is not one of
/// the shapes the form writes.
pub(crate) fn describe_schedule(job: &Cron, now: i64) -> String {
    let (cron, once) = (job.cron.as_str(), job.once);
    let Some(f) =
        parse_cron(cron).filter(|f| f.minute.is_power_of_two() && f.hour.is_power_of_two())
    else {
        return cron.to_owned();
    };
    let at = fmt_time(
        i64::from(f.hour.trailing_zeros()),
        i64::from(f.minute.trailing_zeros()),
    );
    if once {
        return match first_fire(cron, now - 60_000, now + 400 * DAY) {
            Some(t) => format!("Once on {}", fmt_when(t)),
            None => format!("Once at {at}"),
        };
    }
    if !f.dom_any && f.dow_any && f.dom.is_power_of_two() {
        return format!("Monthly on the {} at {at}", ordinal(f.dom.trailing_zeros()));
    }
    if f.dom_any && f.dow_any {
        return format!("Every day at {at}");
    }
    if f.dow == 0b11_1110 {
        return format!("Every weekday at {at}");
    }
    // PORT-QUIRK: a dom-and-dow cron (both restricted) is read as its days of the week only.
    let days: Vec<&str> = (0..7)
        .filter(|&d| has(f.dow, d))
        .map(|d| DAY_NAMES[usize::try_from(d).unwrap_or(0)])
        .collect();
    format!("Every {} at {at}", days.join(", "))
}

/// One engine scheduled job as the form reads it (`JobView`, the fields used).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Job {
    /// Job id.
    pub id: String,
    /// Instructions.
    pub prompt: String,
    /// Its cron and whether it fires once.
    pub cron: Cron,
    /// Armed.
    pub armed: bool,
    /// Why the engine suspended it, when it did.
    pub suspended: Option<String>,
    /// Next fire, epoch ms.
    pub next_fire_at: Option<i64>,
    /// Last run, epoch ms.
    pub last_run_at: Option<i64>,
    /// `"cancelled"` when it was missed.
    pub last_outcome: Option<String>,
    /// Created, epoch ms.
    pub created_at: i64,
    /// Target folder.
    pub cwd: String,
}

impl Job {
    /// Reads one job object; `None` when it lacks an id or a target folder.
    pub(crate) fn from_value(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let n = |k: &str| v.get(k).and_then(Value::as_i64);
        Some(Self {
            id: s("id")?,
            prompt: s("prompt").unwrap_or_default(),
            cron: Cron {
                cron: s("cron").unwrap_or_default(),
                once: v.get("once").and_then(Value::as_bool) == Some(true),
            },
            armed: v.get("armed").and_then(Value::as_bool).unwrap_or(false),
            suspended: s("suspended").filter(|x| !x.is_empty()),
            next_fire_at: n("nextFireAt"),
            last_run_at: n("lastRunAt"),
            last_outcome: s("lastOutcome"),
            created_at: n("createdAt").unwrap_or(0),
            cwd: v.pointer("/target/cwd").and_then(Value::as_str)?.to_owned(),
        })
    }

    /// The status line the list shows (`paintSchedList` `when`).
    pub(crate) fn when(&self) -> String {
        let live = self.armed && self.suspended.is_none();
        if let Some(s) = &self.suspended {
            return s.clone();
        }
        match (live, self.next_fire_at, self.ran_once()) {
            (true, Some(t), _) => format!("Next {}", fmt_when(t)),
            (_, _, Some(t)) => format!(
                "{} {}",
                if self.last_outcome.as_deref() == Some("cancelled") {
                    "Missed (LUCID was closed)"
                } else {
                    "Ran"
                },
                fmt_when(t)
            ),
            _ => "Paused".into(),
        }
    }

    /// A one-time job that already ran: no pause or resume button.
    pub(crate) fn ran_once(&self) -> Option<i64> {
        (self.cron.once && !self.armed)
            .then_some(self.last_run_at)
            .flatten()
    }
}

/// The rail's folder identity (`fold`).
fn fold(p: &str) -> String {
    let mut s = String::new();
    for ch in p.trim().chars() {
        let ch = if ch == '\\' { '/' } else { ch };
        if !(ch == '/' && s.ends_with('/')) {
            s.push(ch);
        }
    }
    if s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s.to_lowercase()
}

/// `agentJobs`: this Agent's schedules, newest first.
pub(crate) fn agent_jobs<'a>(jobs: &'a [Job], folder: &str) -> Vec<&'a Job> {
    let want = fold(folder);
    let mut out: Vec<&Job> = jobs.iter().filter(|j| fold(&j.cwd) == want).collect();
    out.sort_by_key(|j| std::cmp::Reverse(j.created_at));
    out
}

/// `scheduleSummary`: the rail item's second line.
pub(crate) fn schedule_summary(jobs: &[&Job], now: i64) -> String {
    let armed: Vec<i64> = jobs
        .iter()
        .filter(|j| j.armed && j.suspended.is_none())
        .filter_map(|j| j.next_fire_at)
        .collect();
    match armed.iter().min() {
        None if jobs.is_empty() => "Run it later, or on a repeat".into(),
        None => format!("{} paused", jobs.len()),
        // PORT-QUIRK: the TS joins with a middle dot, kept as written.
        Some(&next) => format!(
            "{} scheduled · next {}",
            armed.len(),
            fmt_when(next.max(now))
        ),
    }
}

/// `jobName`: the Agent and the first words of the instructions, at most 80 chars.
pub(crate) fn job_name(agent: &str, prompt: &str) -> String {
    let words: String = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    // PORT-QUIRK: the TS collapses inner whitespace but measures the trimmed raw prompt for "...".
    let cut: String = words.chars().take(48).collect();
    let more = if prompt.trim().chars().count() > 48 {
        "..."
    } else {
        ""
    };
    format!("{agent}: {cut}{more}").chars().take(80).collect()
}

/// `defaultTime`: the next whole hour.
pub(crate) fn default_time(now: i64) -> String {
    format!("{:02}:00", wall(now + 3_600_000).hour)
}

/// `isoDay`: `YYYY-MM-DD`, `days` from `now`.
pub(crate) fn iso_day(now: i64, days: i64) -> String {
    let (y, m, d) = civil_from_days(wall(now + days * DAY).day);
    format!("{y}-{m:02}-{d:02}")
}

/// The day of the month of `now` (the monthly default, capped at 28 by the caller).
pub(crate) fn day_of_month(now: i64) -> u8 {
    u8::try_from(wall(now).dom).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mon 2026-11-23 10:00.
    fn at(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + (h * 60 + mi) * 60_000
    }
    fn now() -> i64 {
        at(2026, 11, 23, 10, 0)
    }
    fn form(repeat: Repeat, time: &str) -> ScheduleForm {
        ScheduleForm {
            repeat,
            time: time.into(),
            date: String::new(),
            days: vec![],
            dom: 0,
        }
    }
    fn cron(cron: &str, once: Option<()>) -> Cron {
        Cron {
            cron: cron.into(),
            once: once.is_some(),
        }
    }

    #[test]
    fn schedule_cron_builds_each_repeat() {
        let n = now();
        assert_eq!(
            schedule_cron(&form(Repeat::Daily, "09:05"), n),
            Ok(cron("5 9 * * *", None))
        );
        assert_eq!(
            schedule_cron(&form(Repeat::Weekdays, "18:30"), n),
            Ok(cron("30 18 * * 1-5", None))
        );
        let w = ScheduleForm {
            days: vec![5, 1, 1],
            ..form(Repeat::Weekly, "07:00")
        };
        assert_eq!(schedule_cron(&w, n), Ok(cron("0 7 * * 1,5", None)));
        let m = ScheduleForm {
            dom: 28,
            ..form(Repeat::Monthly, "00:15")
        };
        assert_eq!(schedule_cron(&m, n), Ok(cron("15 0 28 * *", None)));
        let o = ScheduleForm {
            date: "2026-12-02".into(),
            ..form(Repeat::Once, "14:00")
        };
        assert_eq!(schedule_cron(&o, n), Ok(cron("0 14 2 12 *", Some(()))));
    }

    #[test]
    fn schedule_cron_refuses_and_says_why() {
        let why = |f: ScheduleForm| schedule_cron(&f, now()).err().unwrap_or("");
        assert!(why(form(Repeat::Daily, "25:00")).contains("time"));
        assert!(why(form(Repeat::Weekly, "09:00")).contains("day of the week"));
        assert!(
            why(ScheduleForm {
                dom: 31,
                ..form(Repeat::Monthly, "09:00")
            })
            .contains("1 to 28")
        );
        let once = |d: &str, t: &str| ScheduleForm {
            date: d.into(),
            ..form(Repeat::Once, t)
        };
        assert!(why(once("", "09:00")).contains("date"));
        assert!(why(once("2026-02-30", "09:00")).contains("does not exist"));
        assert!(why(once("2026-11-23", "09:59")).contains("already passed"));
        assert!(why(once("2027-12-01", "09:00")).contains("year"));
    }

    #[test]
    fn describe_reads_like_a_sentence() {
        let n = now();
        assert!(
            describe_schedule(
                &Cron {
                    cron: "0 9 * * 1-5".into(),
                    once: false
                },
                n
            )
            .starts_with("Every weekday at 9:00")
        );
        assert!(
            describe_schedule(
                &Cron {
                    cron: "0 9 * * *".into(),
                    once: false
                },
                n
            )
            .starts_with("Every day at 9:00")
        );
        assert!(
            describe_schedule(
                &Cron {
                    cron: "0 9 * * 1,3".into(),
                    once: false
                },
                n
            )
            .starts_with("Every Mon, Wed at 9:00")
        );
        assert!(
            describe_schedule(
                &Cron {
                    cron: "0 9 1 * *".into(),
                    once: false
                },
                n
            )
            .starts_with("Monthly on the 1st at 9:00")
        );
        assert_eq!(
            describe_schedule(
                &Cron {
                    cron: "0 14 2 12 *".into(),
                    once: true
                },
                n
            ),
            "Once on Wed, Dec 2, 2:00 PM"
        );
        assert_eq!(
            describe_schedule(
                &Cron {
                    cron: "bad".into(),
                    once: false
                },
                n
            ),
            "bad"
        );
    }

    #[test]
    fn next_run_after_now() {
        assert_eq!(next_run("0 9 * * 1-5", now()), Some(at(2026, 11, 24, 9, 0)));
        assert_eq!(
            next_run("30 10 * * *", now()),
            Some(at(2026, 11, 23, 10, 30))
        );
    }

    fn job(id: &str, created: i64, cwd: &str) -> Job {
        Job {
            id: id.into(),
            prompt: "p".into(),
            cron: Cron {
                cron: "0 9 * * *".into(),
                once: false,
            },
            armed: true,
            suspended: None,
            next_fire_at: Some(now() + 3_600_000),
            last_run_at: None,
            last_outcome: None,
            created_at: created,
            cwd: cwd.into(),
        }
    }

    #[test]
    fn agent_jobs_match_folder_newest_first() {
        let jobs = [
            job("a", 1, "C:\\Work\\Alpha"),
            job("b", 2, "c:/work/alpha/"),
            job("c", 1, "C:\\Work\\Beta"),
        ];
        let ids: Vec<&str> = agent_jobs(&jobs, "C:\\Work\\Alpha")
            .iter()
            .map(|j| j.id.as_str())
            .collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn summary_counts_or_invites() {
        assert_eq!(schedule_summary(&[], now()), "Run it later, or on a repeat");
        let paused = Job {
            armed: false,
            next_fire_at: None,
            ..job("a", 1, "x")
        };
        assert_eq!(schedule_summary(&[&paused], now()), "1 paused");
        let a = Job {
            next_fire_at: Some(now() + 7_200_000),
            ..job("a", 1, "x")
        };
        let b = job("b", 1, "x");
        assert!(schedule_summary(&[&a, &b], now()).starts_with("2 scheduled · next "));
    }

    #[test]
    fn job_name_is_one_line() {
        assert_eq!(job_name("Alpha", "Run the tests"), "Alpha: Run the tests");
        assert_eq!(job_name("Alpha", &"x".repeat(100)).chars().count(), 58);
    }

    #[test]
    fn defaults() {
        assert_eq!(default_time(now()), "11:00");
        assert_eq!(iso_day(now(), 1), "2026-11-24");
        assert_eq!(fmt_time(0, 5), "12:05 AM");
    }
}
