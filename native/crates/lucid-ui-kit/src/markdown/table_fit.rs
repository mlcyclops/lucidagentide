// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/md_table_fit.ts`: which table columns hold compact data and so never wrap.
//!
//! The TS regexes are hand-written matchers here (no regex dependency); each one names the regex it ports.

use super::{js_trim, js_ws};

/// A compact value longer than this (UTF-16 units, as JS `length`) is not "short enough to always fit".
const MAX_COMPACT: usize = 24;

/// Is this cell's text a compact data value (number, clock time, date, duration, size, version)?
#[must_use]
pub fn is_compact_value(text: &str) -> bool {
    let s = js_trim(text);
    let len = s.encode_utf16().count();
    if len == 0 || len > MAX_COMPACT {
        return false;
    }
    let c: Vec<char> = s.chars().collect();
    number(&c) || clock(&c) || duration(&c, 0) || iso_date(&c) || slash_date(&c) || version(&c)
}

/// For each column of `rows` (body cells' text, row by row), whether every real value in it is compact.
/// A column of placeholders only is text. Ragged rows count the cells they have.
#[must_use]
pub fn compact_columns<R: AsRef<[S]>, S: AsRef<str>>(rows: &[R]) -> Vec<bool> {
    let width = rows.iter().map(|r| r.as_ref().len()).max().unwrap_or(0);
    (0..width)
        .map(|c| {
            let mut seen = false;
            for r in rows {
                let v = js_trim(r.as_ref().get(c).map_or("", AsRef::as_ref));
                if is_placeholder(v) {
                    continue;
                }
                seen = true;
                if !is_compact_value(v) {
                    return false;
                }
            }
            seen
        })
        .collect()
}

/// `/^(|-|--|n\/a|na|none|tbd|\?)$/i`
fn is_placeholder(v: &str) -> bool {
    ["", "-", "--", "n/a", "na", "none", "tbd", "?"]
        .iter()
        .any(|p| v.eq_ignore_ascii_case(p))
}

/// Count of leading ASCII digits from `i`.
fn digits(c: &[char], i: usize) -> usize {
    c.get(i..)
        .map_or(0, |t| t.iter().take_while(|ch| ch.is_ascii_digit()).count())
}

/// Optional `(\.\d+)`: returns the index after it.
fn opt_fraction(c: &[char], i: usize) -> usize {
    if c.get(i) == Some(&'.') {
        let n = digits(c, i + 1);
        if n > 0 {
            return i + 1 + n;
        }
    }
    i
}

/// Optional `\s?`.
fn opt_ws(c: &[char], i: usize) -> usize {
    if c.get(i).is_some_and(|&ch| js_ws(ch)) {
        i + 1
    } else {
        i
    }
}

/// Suffixes of the number regex, `""` included.
const UNITS: [&str; 24] = [
    "", "%", "x", "k", "K", "M", "G", "T", "B", "ms", "s", "m", "h", "d", "px", "kB", "KB", "MB",
    "GB", "TB", "tok", "°", "°C", "°F",
];

/// `/^[-+~]?[$€£¥]?\d[\d,]*(\.\d+)?\s?(%|x|[kKMGTB]|ms|s|m|h|d|px|[kKMGT]?B|tok|°[CF]?)?$/`
fn number(c: &[char]) -> bool {
    let mut i = 0;
    if matches!(c.first(), Some('-' | '+' | '~')) {
        i += 1;
    }
    if matches!(c.get(i), Some('$' | '€' | '£' | '¥')) {
        i += 1;
    }
    if !c.get(i).is_some_and(char::is_ascii_digit) {
        return false;
    }
    i += 1;
    while c.get(i).is_some_and(|ch| ch.is_ascii_digit() || *ch == ',') {
        i += 1;
    }
    i = opt_ws(c, opt_fraction(c, i));
    let rest: String = c.get(i..).unwrap_or_default().iter().collect();
    UNITS.contains(&rest.as_str())
}

/// `/^\d{1,2}:\d{2}(:\d{2})?(\.\d+)?(\s?[AaPp]\.?[Mm]\.?)?$/`
fn clock(c: &[char]) -> bool {
    let h = digits(c, 0);
    if !(1..=2).contains(&h) || c.get(h) != Some(&':') || digits(c, h + 1) != 2 {
        return false;
    }
    let mut i = h + 3;
    if c.get(i) == Some(&':') {
        if digits(c, i + 1) != 2 {
            return false;
        }
        i += 3;
    }
    i = opt_fraction(c, i);
    if i == c.len() {
        return true;
    }
    i = opt_ws(c, i);
    if !matches!(c.get(i), Some('A' | 'a' | 'P' | 'p')) {
        return false;
    }
    i += 1;
    if c.get(i) == Some(&'.') {
        i += 1;
    }
    if !matches!(c.get(i), Some('M' | 'm')) {
        return false;
    }
    i += 1;
    if c.get(i) == Some(&'.') {
        i += 1;
    }
    i == c.len()
}

/// `/^(\d+(\.\d+)?\s?(ms|s|sec|m|min|h|hr|d)\s?){1,3}$/`, with the regex's backtracking over the units.
fn duration(c: &[char], groups: usize) -> bool {
    if groups == 3 {
        return false;
    }
    let n = digits(c, 0);
    if n == 0 {
        return false;
    }
    let i = opt_ws(c, opt_fraction(c, n));
    let rest = c.get(i..).unwrap_or_default();
    ["ms", "s", "sec", "m", "min", "h", "hr", "d"]
        .iter()
        .any(|u| {
            let u: Vec<char> = u.chars().collect();
            rest.starts_with(&u) && {
                let after = opt_ws(rest, u.len());
                after == rest.len() || duration(rest.get(after..).unwrap_or_default(), groups + 1)
            }
        })
}

/// `/^\d{4}-\d{2}-\d{2}([ T]\d{2}:\d{2}(:\d{2})?)?$/`
fn iso_date(c: &[char]) -> bool {
    if digits(c, 0) != 4
        || c.get(4) != Some(&'-')
        || digits(c, 5) != 2
        || c.get(7) != Some(&'-')
        || digits(c, 8) != 2
    {
        return false;
    }
    match c.len() {
        10 => true,
        16 | 19 => {
            matches!(c.get(10), Some(' ' | 'T'))
                && digits(c, 11) == 2
                && c.get(13) == Some(&':')
                && digits(c, 14) == 2
                && (c.len() == 16 || (c.get(16) == Some(&':') && digits(c, 17) == 2))
        }
        _ => false,
    }
}

/// `/^\d{1,2}\/\d{1,2}\/\d{2,4}$/`
fn slash_date(c: &[char]) -> bool {
    let a = digits(c, 0);
    if !(1..=2).contains(&a) || c.get(a) != Some(&'/') {
        return false;
    }
    let b = digits(c, a + 1);
    if !(1..=2).contains(&b) || c.get(a + 1 + b) != Some(&'/') {
        return false;
    }
    let y = digits(c, a + b + 2);
    (2..=4).contains(&y) && a + b + 2 + y == c.len()
}

/// `/^v?\d+(\.\d+){1,3}([-+][\w.]+)?$/`
fn version(c: &[char]) -> bool {
    let mut i = usize::from(c.first() == Some(&'v'));
    let n = digits(c, i);
    if n == 0 {
        return false;
    }
    i += n;
    let mut parts = 0;
    while parts < 3 {
        let next = opt_fraction(c, i);
        if next == i {
            break;
        }
        i = next;
        parts += 1;
    }
    if parts == 0 {
        return false;
    }
    if i == c.len() {
        return true;
    }
    matches!(c.get(i), Some('-' | '+'))
        && i + 1 < c.len()
        && c.get(i + 1..)
            .unwrap_or_default()
            .iter()
            .all(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '.')
}
