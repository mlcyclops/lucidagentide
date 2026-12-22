// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The five-field cron LUCID's scheduled jobs run on (`desktop/cron.ts`), evaluated in a
//! [`Zone`]'s wall-clock time, so the Jobs sheet's "next three fires" readout and its plain
//! English labels give the engine's answer.
//!
//! `minute hour day-of-month month day-of-week`, with lists, ranges and steps, plus `@hourly`,
//! `@daily` and `@weekly`. When both day fields are restricted a day matches if either does
//! (Vixie cron). `7` is Sunday like `0`.

/// One minute, ms.
const MINUTE: i64 = 60_000;
/// One hour, ms.
const HOUR: i64 = 3_600_000;
/// One day, ms.
const DAY: i64 = 86_400_000;
/// A schedule that never matches within five years is dead (`HORIZON_MS`).
const HORIZON: i64 = 5 * 366 * DAY;

/// A time zone: the offset of local wall-clock time from UTC at an instant.
pub trait Zone {
    /// Minutes to add to UTC to get the wall clock at `utc_ms` (New York in winter: `-300`).
    fn offset_min(&self, utc_ms: i64) -> i64;
}

/// A zone with one offset all year.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FixedZone(pub i64);

impl Zone for FixedZone {
    fn offset_min(&self, _utc_ms: i64) -> i64 {
        self.0
    }
}

/// A wall-clock reading (the `Date` getters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wall {
    /// Year.
    pub year: i64,
    /// Month, 1 to 12.
    pub month: i64,
    /// Day of the month, 1 to 31.
    pub day: i64,
    /// Hour, 0 to 23.
    pub hour: i64,
    /// Minute, 0 to 59.
    pub minute: i64,
    /// Second, 0 to 59.
    pub second: i64,
    /// Weekday, Sunday 0.
    pub dow: i64,
}

/// Days since 1970-01-01 of a civil date (H. Hinnant's `days_from_civil`).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count (`civil_from_days`): (year, month 1 to 12, day).
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if m <= 2 {
            yoe + era * 400 + 1
        } else {
            yoe + era * 400
        },
        m,
        d,
    )
}

/// The wall clock at `ms` in `zone`.
pub fn wall(zone: &dyn Zone, ms: i64) -> Wall {
    let local = ms + zone.offset_min(ms) * MINUTE;
    let days = local.div_euclid(DAY);
    let rem = local.rem_euclid(DAY);
    let (year, month, day) = civil_from_days(days);
    Wall {
        year,
        month,
        day,
        hour: rem / HOUR,
        minute: rem % HOUR / MINUTE,
        second: rem % MINUTE / 1000,
        dow: (days + 4).rem_euclid(7),
    }
}

/// `new Date(y, month0, day, h, mi)`: months and days past their end roll over; a wall time
/// that exists twice is the first instant; one in a spring-forward gap uses the offset before
/// the gap (02:30 reads 03:30).
pub fn instant(zone: &dyn Zone, year: i64, month0: i64, day: i64, hour: i64, minute: i64) -> i64 {
    let year = year + month0.div_euclid(12);
    let month = month0.rem_euclid(12) + 1;
    let local = (days_from_civil(year, month, 1) + day - 1) * DAY + hour * HOUR + minute * MINUTE;
    let before = zone.offset_min(local - DAY);
    let after = zone.offset_min(local + DAY);
    for off in [before, after] {
        let at = local - off * MINUTE;
        if zone.offset_min(at) == off {
            return at;
        }
    }
    local - before * MINUTE
}

/// A parsed expression (`CronFields`): one bit per allowed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CronFields {
    /// Minutes, bits 0 to 59.
    pub minute: u64,
    /// Hours, bits 0 to 23.
    pub hour: u64,
    /// Days of the month, bits 1 to 31.
    pub dom: u64,
    /// Months, bits 1 to 12.
    pub month: u64,
    /// Weekdays, bits 0 to 6 (Sunday 0).
    pub dow: u64,
    /// The day-of-month field is `*`; drives the OR rule.
    pub dom_any: bool,
    /// The day-of-week field is `*`.
    pub dow_any: bool,
}

fn has(set: u64, v: i64) -> bool {
    u32::try_from(v).is_ok_and(|v| v < 64 && set & (1 << v) != 0)
}

/// The values in a set, ascending.
fn values(set: u64) -> impl Iterator<Item = i64> {
    (0..64).filter(move |v| set & (1 << v) != 0)
}

/// A run of ASCII digits as a number (`/^\d+$/` then `Number`); huge values saturate, as a
/// float would stay over any bound.
fn digits(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(s.parse().unwrap_or(u64::MAX))
}

fn parse_field(src: &str, lo: u64, hi: u64) -> Option<(u64, bool)> {
    let mut set = 0u64;
    let mut any = false;
    for part in src.split(',') {
        if part.is_empty() {
            return None;
        }
        // PORT-QUIRK: `part.split("/")` keeps the first two pieces, so `1/2/3` reads as `1/2`.
        let mut pieces = part.split('/');
        let range = pieces.next().unwrap_or_default();
        let step_src = pieces.next();
        let step = match step_src {
            None => 1,
            Some(s) => digits(s).filter(|&n| n >= 1)?,
        };
        let (a, b) = if range == "*" {
            if step == 1 {
                any = true;
            }
            (lo, hi)
        } else if let Some(n) = digits(range) {
            (n, if step_src.is_none() { n } else { hi })
        } else {
            let (x, y) = range.split_once('-')?;
            (digits(x)?, digits(y)?)
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            set |= 1 << v;
            v = v.saturating_add(step);
        }
    }
    Some((set, any))
}

/// Parses five fields (or a macro); `None` for anything malformed: a bad schedule never arms.
pub fn parse_cron(expr: &str) -> Option<CronFields> {
    let text = match expr.trim() {
        "@hourly" => "0 * * * *",
        "@daily" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        t => t,
    };
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [minutes_src, hours_src, dates_src, months_src, weekdays_src] = parts.as_slice() else {
        return None;
    };
    let (minute, _) = parse_field(minutes_src, 0, 59)?;
    let (hour, _) = parse_field(hours_src, 0, 23)?;
    let (dates, any_date) = parse_field(dates_src, 1, 31)?;
    let (month, _) = parse_field(months_src, 1, 12)?;
    let (mut weekdays, any_weekday) = parse_field(weekdays_src, 0, 7)?;
    if weekdays & (1 << 7) != 0 {
        weekdays = (weekdays & !(1 << 7)) | 1;
    }
    Some(CronFields {
        minute,
        hour,
        dom: dates,
        month,
        dow: weekdays,
        dom_any: any_date,
        dow_any: any_weekday,
    })
}

fn day_matches(f: &CronFields, d: &Wall) -> bool {
    let by_date = has(f.dom, d.day);
    let by_weekday = has(f.dow, d.dow);
    match (f.dom_any, f.dow_any) {
        (true, true) => true,
        (true, false) => by_weekday,
        (false, true) => by_date,
        (false, false) => by_date || by_weekday,
    }
}

/// The first instant strictly after `after` (ms) matching `f`, or `None` (31 Feb).
pub fn next_fire_from(f: &CronFields, after: i64, zone: &dyn Zone) -> Option<i64> {
    let aw = wall(zone, after);
    let mut t = after.div_euclid(MINUTE) * MINUTE + MINUTE;
    let end = after + HORIZON;
    while t <= end {
        let d = wall(zone, t);
        let next_day = |z: &dyn Zone| instant(z, d.year, d.month - 1, d.day + 1, 0, 0);
        if !has(f.month, d.month) {
            t = instant(zone, d.year, d.month, 1, 0, 0);
            continue;
        }
        if !day_matches(f, &d) {
            t = next_day(zone);
            continue;
        }
        if !has(f.hour, d.hour) {
            // The next scheduled hour today; one in the spring-forward gap fires where it lands.
            let Some(later) = values(f.hour).find(|&h| h > d.hour) else {
                t = next_day(zone);
                continue;
            };
            let first_minute = values(f.minute).next().unwrap_or(0);
            let cand = instant(zone, d.year, d.month - 1, d.day, later, first_minute);
            if cand <= t {
                t += MINUTE;
                continue;
            }
            if wall(zone, cand).hour != later {
                return Some(cand);
            }
            t = instant(zone, d.year, d.month - 1, d.day, later, 0);
            continue;
        }
        if !has(f.minute, d.minute) {
            t += MINUTE;
            continue;
        }
        // The repeated hour of a fall-back night: `after`'s wall clock, at most an hour on.
        if t - after <= HOUR && (d.hour, d.minute) == (aw.hour, aw.minute) {
            t += MINUTE;
            continue;
        }
        return Some(t);
    }
    None
}

/// [`next_fire_from`] of an expression; `None` when it does not parse.
pub fn next_fire(expr: &str, after: i64, zone: &dyn Zone) -> Option<i64> {
    next_fire_from(&parse_cron(expr)?, after, zone)
}

/// Up to `limit` fires in `(from, to]`.
pub fn fires_between(expr: &str, from: i64, to: i64, limit: usize, zone: &dyn Zone) -> Vec<i64> {
    let Some(f) = parse_cron(expr) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = from;
    while out.len() < limit {
        match next_fire_from(&f, cursor, zone) {
            Some(n) if n <= to => {
                out.push(n);
                cursor = n;
            }
            _ => break,
        }
    }
    out
}

/// Weekday short names, Sunday first.
pub const DOW: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// `hh:mm`, zero padded.
pub fn hhmm(h: i64, m: i64) -> String {
    format!("{h:02}:{m:02}")
}

/// A plain-English line for the sheet (`describeCron`): the shapes the cadence builder emits,
/// else the trimmed expression, or `invalid schedule`.
pub fn describe_cron(expr: &str) -> String {
    let Some(f) = parse_cron(expr) else {
        return "invalid schedule".to_owned();
    };
    let one = u64::is_power_of_two;
    let first = |s: u64| values(s).next().unwrap_or(0);
    if one(f.minute) && one(f.hour) && f.dom_any && f.month.count_ones() == 12 {
        let at = hhmm(first(f.hour), first(f.minute));
        if f.dow_any {
            return format!("every day at {at}");
        }
        let days: Vec<i64> = values(f.dow).collect();
        let label = match days.as_slice() {
            [1, 2, 3, 4, 5] => "weekdays".to_owned(),
            [0, 6] => "weekends".to_owned(),
            _ => days
                .iter()
                .filter_map(|&d| DOW.get(usize::try_from(d).ok()?).copied())
                .collect::<Vec<_>>()
                .join(", "),
        };
        return format!("{label} at {at}");
    }
    if one(f.minute)
        && f.hour.count_ones() == 24
        && f.dom_any
        && f.dow_any
        && f.month.count_ones() == 12
    {
        let m = first(f.minute);
        return if m == 0 {
            "every hour".to_owned()
        } else {
            format!("every hour at :{m:02}")
        };
    }
    expr.trim().to_owned()
}
