// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Five-field cron in local wall-clock time (port of desktop/cron.ts). See PORTING.md.

use crate::js;
use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike,
};
use std::collections::BTreeSet;
use std::ops::Bound;

pub const DEFAULT_FIRES_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronFields {
    pub minute: BTreeSet<u32>,
    pub hour: BTreeSet<u32>,
    pub dom: BTreeSet<u32>,
    pub month: BTreeSet<u32>,
    pub dow: BTreeSet<u32>,
    pub dom_any: bool,
    pub dow_any: bool,
}

const RANGES: [(f64, f64); 5] = [
    (0.0, 59.0),
    (0.0, 23.0),
    (1.0, 31.0),
    (1.0, 12.0),
    (0.0, 7.0),
];

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// JS `Number()` of a digit-only string.
fn num(s: &str) -> f64 {
    s.parse::<f64>().unwrap()
}

fn parse_field(src: &str, lo: f64, hi: f64) -> Option<(BTreeSet<u32>, bool)> {
    let mut set = BTreeSet::new();
    let mut any = false;
    for part in src.split(',') {
        if part.is_empty() {
            return None;
        }
        // JS destructuring takes the first two pieces of split("/"); later pieces are ignored.
        let mut pieces = part.split('/');
        let range_part = pieces.next().unwrap();
        let step_part = pieces.next();
        if let Some(sp) = step_part
            && (!all_digits(sp) || num(sp) < 1.0)
        {
            return None;
        }
        let step = step_part.map_or(1.0, num);
        let (a, b);
        if range_part == "*" {
            a = lo;
            b = hi;
            if step == 1.0 {
                any = true;
            }
        } else if all_digits(range_part) {
            a = num(range_part);
            b = if step_part.is_none() { a } else { hi };
        } else if let Some((x, y)) = range_part.split_once('-')
            && all_digits(x)
            && all_digits(y)
        {
            a = num(x);
            b = num(y);
        } else {
            return None;
        }
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            set.insert(v as u32);
            v += step;
        }
    }
    Some((set, any))
}

/// Parse a five-field expression (or a macro). `None` for anything malformed.
pub fn parse_cron(expr: &str) -> Option<CronFields> {
    let e = js::trim(expr);
    let text = match e {
        "@hourly" => "0 * * * *",
        "@daily" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        _ => e,
    };
    let parts: Vec<&str> = text.split(js::is_ws).filter(|p| !p.is_empty()).collect();
    if parts.len() != 5 {
        return None;
    }
    let mut parsed = Vec::with_capacity(5);
    for (p, (lo, hi)) in parts.iter().zip(RANGES) {
        parsed.push(parse_field(p, lo, hi)?);
    }
    let [minute, hour, dom, month, mut dow]: [(BTreeSet<u32>, bool); 5] = parsed.try_into().ok()?;
    // Sunday is 0 and 7.
    if dow.0.remove(&7) {
        dow.0.insert(0);
    }
    Some(CronFields {
        minute: minute.0,
        hour: hour.0,
        dom: dom.0,
        month: month.0,
        dow: dow.0,
        dom_any: dom.1,
        dow_any: dow.1,
    })
}

fn day_matches(f: &CronFields, d: &NaiveDateTime) -> bool {
    let dom_ok = f.dom.contains(&d.day());
    let dow_ok = f.dow.contains(&d.weekday().num_days_from_sunday());
    if f.dom_any && f.dow_any {
        return true;
    }
    if f.dom_any {
        return dow_ok;
    }
    if f.dow_any {
        return dom_ok;
    }
    dom_ok || dow_ok
}

const MINUTE: i64 = 60_000;
const HORIZON_MS: i64 = 5 * 366 * 24 * 3600 * 1000;

/// JS `new Date(y, m, d, h, min)` for an already-normalised local wall clock: a repeated time takes
/// the first occurrence, a time in a spring-forward gap shifts forward by the gap.
fn resolve<Tz: TimeZone>(tz: &Tz, n: NaiveDateTime) -> Option<DateTime<Tz>> {
    match tz.from_local_datetime(&n) {
        LocalResult::Single(d) => Some(d),
        LocalResult::Ambiguous(first, _) => Some(first),
        LocalResult::None => {
            let probe = n.checked_sub_signed(Duration::days(1))?;
            let off = tz.offset_from_utc_datetime(&probe).fix();
            let utc = n.checked_sub_signed(Duration::seconds(off.local_minus_utc() as i64))?;
            Some(tz.from_utc_datetime(&utc))
        }
    }
}

fn at<Tz: TimeZone>(tz: &Tz, date: NaiveDate, h: u32, m: u32) -> Option<DateTime<Tz>> {
    resolve(tz, date.and_hms_opt(h, m, 0)?)
}

/// The first instant strictly after `after` matching `fields`, or `None` (impossible schedule).
pub fn next_fire_from<Tz: TimeZone>(
    fields: &CronFields,
    after: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    let tz = after.timezone();
    let after_ms = after.timestamp_millis();
    let after_wall = (after.hour(), after.minute());
    let mut t = after_ms.div_euclid(MINUTE) * MINUTE + MINUTE;
    let end = after_ms + HORIZON_MS;
    while t <= end {
        let d = tz.timestamp_millis_opt(t).single()?;
        let n = d.naive_local();
        let date = n.date();
        if !fields.month.contains(&n.month()) {
            let (y, m) = if n.month() == 12 {
                (n.year() + 1, 1)
            } else {
                (n.year(), n.month() + 1)
            };
            t = at(&tz, NaiveDate::from_ymd_opt(y, m, 1)?, 0, 0)?.timestamp_millis();
            continue;
        }
        if !day_matches(fields, &n) {
            t = at(&tz, date.succ_opt()?, 0, 0)?.timestamp_millis();
            continue;
        }
        if !fields.hour.contains(&n.hour()) {
            // Next scheduled hour today; fire inside a DST gap rather than skipping the day.
            let Some(&later) = fields
                .hour
                .range((Bound::Excluded(n.hour()), Bound::Unbounded))
                .next()
            else {
                t = at(&tz, date.succ_opt()?, 0, 0)?.timestamp_millis();
                continue;
            };
            let first_minute = *fields.minute.first()?;
            let cand = at(&tz, date, later, first_minute)?;
            if cand.timestamp_millis() <= d.timestamp_millis() {
                t = d.timestamp_millis() + MINUTE;
                continue;
            }
            if cand.hour() != later {
                return Some(cand);
            }
            t = at(&tz, date, later, 0)?.timestamp_millis();
            continue;
        }
        if !fields.minute.contains(&n.minute()) {
            t += MINUTE;
            continue;
        }
        // The repeated hour of a fall-back night: same wall clock as `after`, at most one hour later.
        if t - after_ms <= 3_600_000 && (n.hour(), n.minute()) == after_wall {
            t += MINUTE;
            continue;
        }
        return Some(d);
    }
    None
}

pub fn next_fire<Tz: TimeZone>(expr: &str, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    let f = parse_cron(expr)?;
    next_fire_from(&f, after)
}

/// Up to `limit` fires in (from, to].
pub fn fires_between<Tz: TimeZone>(
    expr: &str,
    from: &DateTime<Tz>,
    to: &DateTime<Tz>,
    limit: usize,
) -> Vec<DateTime<Tz>> {
    let Some(f) = parse_cron(expr) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = from.clone();
    while out.len() < limit {
        let Some(n) = next_fire_from(&f, &cursor) else {
            break;
        };
        if n.timestamp_millis() > to.timestamp_millis() {
            break;
        }
        out.push(n.clone());
        cursor = n;
    }
    out
}

/// A plain-English line for the sheet and the hover; anything unusual is the raw expression.
pub fn describe_cron(expr: &str) -> String {
    let Some(f) = parse_cron(expr) else {
        return "invalid schedule".into();
    };
    let hhmm = |h: u32, m: u32| format!("{h:02}:{m:02}");
    if f.minute.len() == 1 && f.hour.len() == 1 && f.dom_any && f.month.len() == 12 {
        let m = *f.minute.first().unwrap();
        let h = *f.hour.first().unwrap();
        if f.dow_any {
            return format!("every day at {}", hhmm(h, m));
        }
        const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let days: Vec<u32> = f.dow.iter().copied().collect();
        let label = if days == [1, 2, 3, 4, 5] {
            "weekdays".to_string()
        } else if days == [0, 6] {
            "weekends".to_string()
        } else {
            days.iter()
                .map(|d| NAMES[*d as usize])
                .collect::<Vec<_>>()
                .join(", ")
        };
        return format!("{label} at {}", hhmm(h, m));
    }
    if f.minute.len() == 1 && f.hour.len() == 24 && f.dom_any && f.dow_any && f.month.len() == 12 {
        let m = *f.minute.first().unwrap();
        return if m == 0 {
            "every hour".into()
        } else {
            format!("every hour at :{m:02}")
        };
    }
    js::trim(expr).to_string()
}
