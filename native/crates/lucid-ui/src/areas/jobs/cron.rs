// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The five-field cron of scheduled jobs (`desktop/cron.ts`), evaluated in local wall-clock time.
//!
//! Local time is a fixed offset (`tz_offset_min`, minutes east of UTC), never the machine clock,
//! so there is no DST: the TS's spring-forward gap and fall-back repeat branches cannot happen
//! and are not ported (see PORTING.md).

use std::collections::BTreeSet;

/// Milliseconds in a minute.
const MINUTE: i64 = 60_000;
/// Milliseconds in a day.
pub(super) const DAY: i64 = 86_400_000;
/// A schedule that never matches within five years is dead.
const HORIZON_MS: i64 = 5 * 366 * DAY;

/// Weekday names, Sunday first (`DOW` in the TS).
pub const DOW: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// A local wall-clock reading of an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wall {
    pub(super) year: i64,
    /// 1 to 12.
    pub(super) month: u32,
    /// 1 to 31.
    pub(super) day: u32,
    pub(super) hour: u32,
    pub(super) minute: u32,
    pub(super) second: u32,
    /// 0 is Sunday.
    pub(super) dow: usize,
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm); `month` may be any value.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y0 = year + (month - 1).div_euclid(12);
    let m = (month - 1).rem_euclid(12) + 1;
    let y = if m <= 2 { y0 - 1 } else { y0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + 1 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + day - 1
}

fn u32_of(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(0)
}

/// The wall clock of `ms` at `tz` (minutes east of UTC).
pub(super) fn wall(ms: i64, tz: i32) -> Wall {
    let local = ms + i64::from(tz) * MINUTE;
    let days = local.div_euclid(DAY);
    let rem = local.rem_euclid(DAY);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Wall {
        year: y,
        month: u32_of(m),
        day: u32_of(d),
        hour: u32_of(rem / 3_600_000),
        minute: u32_of(rem / MINUTE % 60),
        second: u32_of(rem / 1000 % 60),
        dow: usize::try_from((days + 4).rem_euclid(7)).unwrap_or(0),
    }
}

/// The instant of a local date and time (`new Date(y, m - 1, d, h, min)`); fields may overflow.
pub(super) fn instant(year: i64, month: i64, day: i64, hour: i64, minute: i64, tz: i32) -> i64 {
    (days_from_civil(year, month, day) * DAY + hour * 3_600_000 + minute * MINUTE)
        - i64::from(tz) * MINUTE
}

/// Parsed cron fields (`CronFields`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronFields {
    /// Minutes 0 to 59.
    pub minute: BTreeSet<u32>,
    /// Hours 0 to 23.
    pub hour: BTreeSet<u32>,
    /// Days of month 1 to 31.
    pub dom: BTreeSet<u32>,
    /// Months 1 to 12.
    pub month: BTreeSet<u32>,
    /// Days of week, 0 is Sunday (7 is folded into 0).
    pub dow: BTreeSet<u32>,
    /// The day-of-month field was `*`.
    pub dom_any: bool,
    /// The day-of-week field was `*`.
    pub dow_any: bool,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A digit string as a number; huge values saturate (they fail the range check like the TS's).
fn num(s: &str) -> u64 {
    s.parse().unwrap_or(u64::MAX)
}

fn parse_field(src: &str, lo: u64, hi: u64) -> Option<(BTreeSet<u32>, bool)> {
    let mut set = BTreeSet::new();
    let mut any = false;
    for part in src.split(',') {
        if part.is_empty() {
            return None;
        }
        let mut it = part.split('/');
        let range = it.next().unwrap_or("");
        let step_part = it.next();
        if let Some(s) = step_part
            && (!digits(s) || num(s) < 1)
        {
            return None;
        }
        let step = step_part.map_or(1, num);
        let (a, b) = if range == "*" {
            if step == 1 {
                any = true;
            }
            (lo, hi)
        } else if digits(range) {
            let a = num(range);
            (a, if step_part.is_none() { a } else { hi })
        } else if let Some((x, y)) = range.split_once('-')
            && digits(x)
            && digits(y)
        {
            (num(x), num(y))
        } else {
            return None;
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            set.insert(u32::try_from(v).ok()?);
            v = v.saturating_add(step);
        }
    }
    Some((set, any))
}

/// JavaScript's `\s` (what `trim` and `split(/\s+/)` use): unlike `char::is_whitespace` it
/// includes U+FEFF and excludes U+0085, so the form accepts exactly what the engine accepts.
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

/// Parses a five-field expression or a macro (`parseCron`); `None` for anything malformed.
pub fn parse_cron(expr: &str) -> Option<CronFields> {
    let text = match expr.trim_matches(js_space) {
        "@hourly" => "0 * * * *",
        "@daily" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        t => t,
    };
    let parts: Vec<&str> = text.split(js_space).filter(|p| !p.is_empty()).collect();
    // `"".split(/\s+/)` is `[""]` in JS: one part, rejected like any count but five.
    if parts.len() != 5 {
        return None;
    }
    let (minute, _) = parse_field(parts[0], 0, 59)?;
    let (hour, _) = parse_field(parts[1], 0, 23)?;
    let (month_days, month_any) = parse_field(parts[2], 1, 31)?;
    let (month, _) = parse_field(parts[3], 1, 12)?;
    let (mut week_days, week_any) = parse_field(parts[4], 0, 7)?;
    if week_days.remove(&7) {
        week_days.insert(0);
    }
    Some(CronFields {
        minute,
        hour,
        dom: month_days,
        month,
        dow: week_days,
        dom_any: month_any,
        dow_any: week_any,
    })
}

fn day_matches(f: &CronFields, w: &Wall) -> bool {
    let by_date = f.dom.contains(&w.day);
    let by_weekday = f
        .dow
        .iter()
        .any(|&d| usize::try_from(d).ok() == Some(w.dow));
    match (f.dom_any, f.dow_any) {
        (true, true) => true,
        (true, false) => by_weekday,
        (false, true) => by_date,
        (false, false) => by_date || by_weekday,
    }
}

/// The first instant strictly after `after` matching `f` (`nextFireFrom`), or `None`.
pub fn next_fire_from(f: &CronFields, after: i64, tz: i32) -> Option<i64> {
    let mut t = after.div_euclid(MINUTE) * MINUTE + MINUTE;
    let end = after + HORIZON_MS;
    while t <= end {
        let w = wall(t, tz);
        let (year, month, day) = (w.year, i64::from(w.month), i64::from(w.day));
        if !f.month.contains(&w.month) {
            t = instant(year, month + 1, 1, 0, 0, tz);
            continue;
        }
        if !day_matches(f, &w) {
            t = instant(year, month, day + 1, 0, 0, tz);
            continue;
        }
        if !f.hour.contains(&w.hour) {
            t = match f.hour.range(w.hour + 1..).next() {
                Some(&hour) => instant(year, month, day, i64::from(hour), 0, tz),
                None => instant(year, month, day + 1, 0, 0, tz),
            };
            continue;
        }
        if !f.minute.contains(&w.minute) {
            t += MINUTE;
            continue;
        }
        return Some(t);
    }
    None
}

/// Up to `limit` fires in `(from, to]` (`firesBetween`).
pub fn fires_between(expr: &str, from: i64, to: i64, limit: usize, tz: i32) -> Vec<i64> {
    let Some(f) = parse_cron(expr) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = from;
    while out.len() < limit {
        match next_fire_from(&f, cursor, tz) {
            Some(n) if n <= to => {
                out.push(n);
                cursor = n;
            }
            _ => break,
        }
    }
    out
}

fn two(n: u32) -> String {
    format!("{n:02}")
}

/// A plain-English line for a schedule (`describeCron`); unknown shapes show the raw expression.
pub fn describe_cron(expr: &str) -> String {
    let Some(f) = parse_cron(expr) else {
        return "invalid schedule".into();
    };
    let first = |s: &BTreeSet<u32>| s.iter().next().copied().unwrap_or(0);
    if f.minute.len() == 1 && f.hour.len() == 1 && f.dom_any && f.month.len() == 12 {
        let at = format!("{}:{}", two(first(&f.hour)), two(first(&f.minute)));
        if f.dow_any {
            return format!("every day at {at}");
        }
        let days: Vec<u32> = f.dow.iter().copied().collect();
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
    if f.minute.len() == 1 && f.hour.len() == 24 && f.dom_any && f.dow_any && f.month.len() == 12 {
        let m = first(&f.minute);
        return if m == 0 {
            "every hour".into()
        } else {
            format!("every hour at :{}", two(m))
        };
    }
    expr.trim_matches(js_space).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_and_instant_agree() {
        // 2026-10-08 14:00 UTC is a Thursday.
        let t = 1_791_468_000_000;
        let w = wall(t, 0);
        assert_eq!(
            (w.year, w.month, w.day, w.hour, w.dow),
            (2026, 10, 8, 14, 4)
        );
        assert_eq!(instant(2026, 10, 8, 14, 0, 0), t);
        assert_eq!(
            instant(2026, 13, 1, 0, 0, 330),
            instant(2027, 1, 1, 0, 0, 330)
        );
        assert_eq!(wall(instant(2024, 2, 29, 23, 59, -300), -300).day, 29);
    }

    #[test]
    fn parse_rejects_and_folds_sunday() {
        assert!(parse_cron("").is_none());
        assert!(parse_cron("60 * * * *").is_none());
        assert!(parse_cron("1,,2 * * * *").is_none());
        assert!(parse_cron("*/0 * * * *").is_none());
        let f = parse_cron("0 2 * * 7").expect("valid");
        assert_eq!(f.dow.iter().copied().collect::<Vec<_>>(), vec![0]);
        assert!(next_fire_from(&parse_cron("0 0 31 2 *").expect("valid"), 0, 0).is_none());
    }
}
