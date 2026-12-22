// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Five-field cron in local wall-clock time (port of desktop/cron.ts). See PORTING.md.

use crate::js;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, Zoned};
use std::collections::BTreeSet;
use std::ops::Bound;

/// Default cap on the number of fires `fires_between` returns.
pub const DEFAULT_FIRES_LIMIT: usize = 500;

/// A parsed five-field expression: the allowed values of each field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronFields {
    /// Allowed minutes, 0..=59.
    pub minute: BTreeSet<u32>,
    /// Allowed hours, 0..=23.
    pub hour: BTreeSet<u32>,
    /// Allowed days of the month, 1..=31.
    pub dom: BTreeSet<u32>,
    /// Allowed months, 1..=12.
    pub month: BTreeSet<u32>,
    /// Allowed weekdays, 0..=6 with Sunday as 0.
    pub dow: BTreeSet<u32>,
    /// The day-of-month field was an unstepped `*`.
    pub dom_any: bool,
    /// The day-of-week field was an unstepped `*`.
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
    s.parse::<f64>()
        .expect("a digit-only string is a valid f64")
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "callers pass an integer already checked to lie inside the field range (at most 59)"
)]
fn field_value(v: f64) -> u32 {
    v as u32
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
        let range_part = pieces.next().expect("split yields at least one piece");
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
            // A step is always a whole number >= 1 here, so `<= 1.0` means exactly 1.
            if step <= 1.0 {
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
            set.insert(field_value(v));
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

/// A jiff civil field (always in range, so non-negative) as the `u32` the field sets hold.
fn u(v: i8) -> u32 {
    u32::from(v.unsigned_abs())
}

fn day_matches(f: &CronFields, d: &Zoned) -> bool {
    let on_day = f.dom.contains(&u(d.day()));
    let on_weekday = f.dow.contains(&u(d.weekday().to_sunday_zero_offset()));
    if f.dom_any && f.dow_any {
        return true;
    }
    if f.dom_any {
        return on_weekday;
    }
    if f.dow_any {
        return on_day;
    }
    on_day || on_weekday
}

const MINUTE: i64 = 60_000;
const HORIZON_MS: i64 = 5 * 366 * 24 * 3600 * 1000;

/// JS `new Date(y, m, d, h, min)` for a local wall clock: a repeated time takes the first
/// occurrence, a time in a spring-forward gap shifts forward by the gap (jiff's `compatible`
/// disambiguation, the same rule as the TS original; pinned by the differential test).
fn at(tz: &TimeZone, date: Date, h: u32, m: u32) -> Option<Zoned> {
    date.at(i8::try_from(h).ok()?, i8::try_from(m).ok()?, 0, 0)
        .to_zoned(tz.clone())
        .ok()
}

/// The first instant strictly after `after` matching `fields`, or `None` (impossible schedule).
pub fn next_fire_from(fields: &CronFields, after: &Zoned) -> Option<Zoned> {
    let tz = after.time_zone();
    let after_ms = after.timestamp().as_millisecond();
    let after_wall = (after.hour(), after.minute());
    let mut cursor = after_ms.div_euclid(MINUTE) * MINUTE + MINUTE;
    let end = after_ms + HORIZON_MS;
    while cursor <= end {
        let dt = Timestamp::from_millisecond(cursor)
            .ok()?
            .to_zoned(tz.clone());
        let date = dt.date();
        if !fields.month.contains(&u(dt.month())) {
            let next_month = date.first_of_month().checked_add(1.month()).ok()?;
            cursor = at(tz, next_month, 0, 0)?.timestamp().as_millisecond();
            continue;
        }
        if !day_matches(fields, &dt) {
            cursor = at(tz, date.tomorrow().ok()?, 0, 0)?
                .timestamp()
                .as_millisecond();
            continue;
        }
        if !fields.hour.contains(&u(dt.hour())) {
            // Next scheduled hour today; fire inside a DST gap rather than skipping the day.
            let Some(&later) = fields
                .hour
                .range((Bound::Excluded(u(dt.hour())), Bound::Unbounded))
                .next()
            else {
                cursor = at(tz, date.tomorrow().ok()?, 0, 0)?
                    .timestamp()
                    .as_millisecond();
                continue;
            };
            let first_minute = *fields.minute.first()?;
            let cand = at(tz, date, later, first_minute)?;
            if cand.timestamp().as_millisecond() <= cursor {
                cursor += MINUTE;
                continue;
            }
            if u(cand.hour()) != later {
                return Some(cand);
            }
            cursor = at(tz, date, later, 0)?.timestamp().as_millisecond();
            continue;
        }
        if !fields.minute.contains(&u(dt.minute())) {
            cursor += MINUTE;
            continue;
        }
        // The repeated hour of a fall-back night: same wall clock as `after`, at most one hour later.
        if cursor - after_ms <= 3_600_000 && (dt.hour(), dt.minute()) == after_wall {
            cursor += MINUTE;
            continue;
        }
        return Some(dt);
    }
    None
}

/// First fire strictly after `after` for the expression `expr`; `None` when malformed or impossible.
pub fn next_fire(expr: &str, after: &Zoned) -> Option<Zoned> {
    let f = parse_cron(expr)?;
    next_fire_from(&f, after)
}

/// Up to `limit` fires in (from, to].
pub fn fires_between(expr: &str, from: &Zoned, to: &Zoned, limit: usize) -> Vec<Zoned> {
    let Some(f) = parse_cron(expr) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = from.clone();
    while out.len() < limit {
        let Some(n) = next_fire_from(&f, &cursor) else {
            break;
        };
        if n.timestamp() > to.timestamp() {
            break;
        }
        out.push(n.clone());
        cursor = n;
    }
    out
}

/// A plain-English line for the sheet and the hover; anything unusual is the raw expression.
pub fn describe_cron(expr: &str) -> String {
    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let Some(f) = parse_cron(expr) else {
        return "invalid schedule".into();
    };
    let hhmm = |hour: u32, minute: u32| format!("{hour:02}:{minute:02}");
    if let (Some(&minute), Some(&hour)) = (f.minute.first(), f.hour.first())
        && f.minute.len() == 1
        && f.hour.len() == 1
        && f.dom_any
        && f.month.len() == 12
    {
        if f.dow_any {
            return format!("every day at {}", hhmm(hour, minute));
        }
        let days: Vec<u32> = f.dow.iter().copied().collect();
        let label = if days == [1, 2, 3, 4, 5] {
            "weekdays".to_string()
        } else if days == [0, 6] {
            "weekends".to_string()
        } else {
            days.iter()
                .filter_map(|day| NAMES.get(usize::try_from(*day).ok()?).copied())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return format!("{label} at {}", hhmm(hour, minute));
    }
    if let Some(&minute) = f.minute.first()
        && f.minute.len() == 1
        && f.hour.len() == 24
        && f.dom_any
        && f.dow_any
        && f.month.len() == 12
    {
        return if minute == 0 {
            "every hour".into()
        } else {
            format!("every hour at :{minute:02}")
        };
    }
    js::trim(expr).to_string()
}
