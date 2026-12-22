// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use crate::js;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewRowKind {
    Ctx,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRow {
    pub kind: ReviewRowKind,
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub text: String,
}

/// What `Pick<ReviewRow, "old" | "new">` is in TS.
#[allow(clippy::wrong_self_convention, clippy::new_ret_no_self)]
pub trait RowPosition {
    fn old(&self) -> Option<u64>;
    fn new(&self) -> Option<u64>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPos {
    pub old: Option<u64>,
    pub new: Option<u64>,
}

impl RowPosition for ReviewRow {
    fn old(&self) -> Option<u64> {
        self.old
    }
    fn new(&self) -> Option<u64> {
        self.new
    }
}

impl RowPosition for RowPos {
    fn old(&self) -> Option<u64> {
        self.old
    }
    fn new(&self) -> Option<u64> {
        self.new
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewHunk {
    pub header: String,
    pub rows: Vec<ReviewRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFileStatus {
    Modified,
    Added,
    Deleted,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFile {
    pub path: String,
    pub status: ReviewFileStatus,
    pub hunks: Vec<ReviewHunk>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneReviewView {
    pub base: String,
    pub base_label: String,
    pub files: Vec<ReviewFile>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneReviewResult {
    Ok { review: LaneReviewView },
    Err { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewNote {
    pub path: String,
    pub rows: Vec<ReviewRow>,
    pub text: String,
}

pub const NOTE_MAX_ROWS: usize = 60;
pub const QUOTE_LINE_MAX: usize = 400;
pub const FILE_MAX_ROWS: usize = 4000;

static HUNK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^@@ -([0-9]+)(?:,[0-9]+)? \+([0-9]+)(?:,[0-9]+)? @@").expect("static pattern")
});

/// `Number(digits)`; saturates where JS would lose precision (far beyond any real diff).
fn num(s: &str) -> u64 {
    s.parse().unwrap_or(u64::MAX)
}

/// Undo git's C-style quoting of a path. Works on UTF-16 units like the TS, so its quirks carry over (a run of
/// up to three units after `\` is skipped even when fewer are octal digits; `\` at the end is a NUL byte).
pub fn unquote_git_path(s: &str) -> String {
    if !s.starts_with('"') || !s.ends_with('"') || s.len() < 2 {
        return s.to_string();
    }
    let u: Vec<u16> = s.encode_utf16().collect();
    let body = &u[1..u.len() - 1];
    let mut bytes: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let unit = body[i];
        if unit != b'\\' as u16 {
            let (cp, w) = match (unit, body.get(i + 1)) {
                (0xD800..=0xDBFF, Some(&lo @ 0xDC00..=0xDFFF)) => (
                    Some(0x10000 + (((unit as u32) - 0xD800) << 10) + (lo as u32 - 0xDC00)),
                    2,
                ),
                (0xD800..=0xDFFF, _) => (None, 1),
                _ => (Some(unit as u32), 1),
            };
            match cp.and_then(char::from_u32) {
                Some(c) => bytes.extend_from_slice(c.to_string().as_bytes()),
                None => bytes.extend_from_slice("\u{fffd}".as_bytes()),
            }
            i += w;
            continue;
        }
        i += 1;
        let n = body.get(i).copied();
        if let Some(d @ 0x30..=0x37) = n {
            let oct = &body[i..(i + 3).min(body.len())];
            let mut v: u32 = (d - 0x30) as u32;
            for &c in &oct[1..] {
                if !(0x30..=0x37).contains(&c) {
                    break;
                }
                v = v * 8 + (c - 0x30) as u32;
            }
            bytes.push((v & 0xff) as u8);
            i += oct.len();
            continue;
        }
        bytes.push(match n {
            Some(0x61) => 7,
            Some(0x62) => 8,
            Some(0x74) => 9,
            Some(0x6e) => 10,
            Some(0x76) => 11,
            Some(0x66) => 12,
            Some(0x72) => 13,
            Some(0x22) => 34,
            Some(0x5c) => 92,
            Some(c) => (c & 0xff) as u8,
            None => 0,
        });
        i += 1;
    }
    // TextDecoder drops one leading BOM.
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    String::from_utf8_lossy(b).into_owned()
}

/// `a/<p>` or `b/<p>` (maybe quoted) to `<p>`; `/dev/null` to None.
fn side_path(raw: &str) -> Option<String> {
    // raw.replace(/\t.*$/, ""): the first tab after which no line terminator follows.
    let mut cut = raw.len();
    for (i, c) in raw.char_indices() {
        if c == '\t' && !raw[i + 1..].contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            cut = i;
            break;
        }
    }
    let s = unquote_git_path(js::trim(&raw[..cut]));
    if s == "/dev/null" {
        return None;
    }
    let b = s.as_bytes();
    Some(
        if b.len() >= 2 && (b[0] == b'a' || b[0] == b'b') && b[1] == b'/' {
            s[2..].to_string()
        } else {
            s
        },
    )
}

/// The path in a `diff --git a/<p> b/<p>` header (lengths in UTF-16 units, as the TS).
fn header_path(rest: &str) -> String {
    if let Some(inner) = rest.strip_prefix('"') {
        let end = inner.find("\" ").map(|e| e + 1);
        return side_path(match end {
            Some(e) => &rest[..e + 1],
            None => rest,
        })
        .unwrap_or_else(|| rest.to_string());
    }
    let u: Vec<u16> = rest.encode_utf16().collect();
    let l2 = u.len() as i64 - 5;
    if l2 > 0 && l2 % 2 == 0 {
        let len = (l2 / 2) as usize;
        return String::from_utf16_lossy(&u[2.min(u.len())..(2 + len).min(u.len())]);
    }
    rest.strip_prefix("a/").unwrap_or(rest).to_string()
}

/// `git diff` output (renames off, no color) to files of hunks.
/// `max_rows`: pass FILE_MAX_ROWS for the TS default.
pub fn parse_unified_diff(text: &str, max_rows: usize) -> Vec<ReviewFile> {
    let mut files: Vec<ReviewFile> = Vec::new();
    // Some(hunk index in the last file) while rows are collected; None == TS `hunk = null`.
    let mut hunk: Option<usize> = None;
    let (mut old_no, mut new_no, mut rows) = (0u64, 0u64, 0usize);
    let mut in_hunks = false;
    // TS undefined / null / string
    let mut minus: Option<Option<String>> = None;
    for line in text.split('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            files.push(ReviewFile {
                path: header_path(rest),
                status: ReviewFileStatus::Modified,
                hunks: vec![],
                note: None,
            });
            hunk = None;
            rows = 0;
            in_hunks = false;
            minus = None;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if !in_hunks {
            if line.starts_with("new file mode") {
                file.status = ReviewFileStatus::Added;
                continue;
            }
            if line.starts_with("deleted file mode") {
                file.status = ReviewFileStatus::Deleted;
                continue;
            }
            if let Some(r) = line.strip_prefix("--- ") {
                minus = Some(side_path(r));
                continue;
            }
            if let Some(r) = line.strip_prefix("+++ ") {
                let plus = side_path(r);
                let p = plus.as_deref().filter(|p| !p.is_empty());
                let m = minus
                    .as_ref()
                    .and_then(|m| m.as_deref())
                    .filter(|m| !m.is_empty());
                if let (Some(None), Some(p)) = (&minus, p) {
                    file.status = ReviewFileStatus::Added;
                    file.path = p.to_string();
                } else if let (None, Some(m)) = (&plus, m) {
                    file.status = ReviewFileStatus::Deleted;
                    file.path = m.to_string();
                } else if let Some(p) = p {
                    file.path = p.to_string();
                }
                continue;
            }
            if line.starts_with("Binary files ") {
                file.note = Some("Binary file, not shown.".into());
                continue;
            }
        }
        if let Some(h) = HUNK_RE.captures(line) {
            in_hunks = true;
            if rows >= max_rows {
                hunk = None;
                continue;
            }
            old_no = num(&h[1]);
            new_no = num(&h[2]);
            file.hunks.push(ReviewHunk {
                header: line.to_string(),
                rows: vec![],
            });
            hunk = Some(file.hunks.len() - 1);
            continue;
        }
        let Some(hi) = hunk else { continue };
        let mark = line.as_bytes().first().copied();
        if !matches!(mark, Some(b' ' | b'+' | b'-')) {
            continue;
        }
        if rows >= max_rows {
            file.note = Some(format!(
                "Only the first {max_rows} lines of this file's changes are shown."
            ));
            hunk = None;
            continue;
        }
        let body = &line[1..];
        let text = body.strip_suffix('\r').unwrap_or(body).to_string();
        let row = match mark {
            Some(b' ') => {
                let r = ReviewRow {
                    kind: ReviewRowKind::Ctx,
                    old: Some(old_no),
                    new: Some(new_no),
                    text,
                };
                old_no += 1;
                new_no += 1;
                r
            }
            Some(b'+') => {
                let r = ReviewRow {
                    kind: ReviewRowKind::Add,
                    old: None,
                    new: Some(new_no),
                    text,
                };
                new_no += 1;
                r
            }
            _ => {
                let r = ReviewRow {
                    kind: ReviewRowKind::Del,
                    old: Some(old_no),
                    new: None,
                    text,
                };
                old_no += 1;
                r
            }
        };
        file.hunks[hi].rows.push(row);
        rows += 1;
    }
    for f in &mut files {
        f.hunks.retain(|h| !h.rows.is_empty());
    }
    files
}

/// An untracked file as one all-added hunk (git has no diff for it).
/// `max_rows`: pass FILE_MAX_ROWS for the TS default.
pub fn added_file_diff(path: &str, text: &str, max_rows: usize) -> ReviewFile {
    let normalized = text.replace("\r\n", "\n");
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let shown = &lines[..lines.len().min(max_rows)];
    let mut file = ReviewFile {
        path: path.to_string(),
        status: ReviewFileStatus::Untracked,
        hunks: vec![],
        note: None,
    };
    if shown.is_empty() {
        file.note = Some("Empty file.".into());
    } else {
        file.hunks.push(ReviewHunk {
            header: format!("@@ -0,0 +1,{} @@", shown.len()),
            rows: shown
                .iter()
                .enumerate()
                .map(|(i, t)| ReviewRow {
                    kind: ReviewRowKind::Add,
                    old: None,
                    new: Some(i as u64 + 1),
                    text: t.to_string(),
                })
                .collect(),
        });
    }
    if lines.len() > max_rows {
        file.note = Some(format!(
            "Only the first {max_rows} lines of this file are shown."
        ));
    }
    file
}

/// Inclusive row range; `to` is -1 (with from 0) for an empty hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HunkSelection {
    pub from: i64,
    pub to: i64,
}

/// `beyond`: -1, 0 or 1. anchor/focus/max_rows are JS numbers (NaN and +-Infinity allowed). Pass NOTE_MAX_ROWS as f64 for the TS default.
pub fn select_in_hunk(
    len: usize,
    anchor: f64,
    focus: f64,
    beyond: i8,
    max_rows: f64,
) -> HunkSelection {
    if len == 0 {
        return HunkSelection { from: 0, to: -1 };
    }
    let last = len as i64 - 1;
    let clamp = |n: f64| -> i64 {
        let t = if n.is_finite() { n.trunc() } else { 0.0 };
        t.max(0.0).min(last as f64) as i64
    };
    let a = clamp(anchor);
    let mut f = match beyond {
        b if b > 0 => last,
        b if b < 0 => 0,
        _ => clamp(focus),
    };
    // Math.max(1, Math.trunc(NaN)) is NaN in JS: no cap is applied then.
    let cap = if max_rows.is_nan() {
        f64::NAN
    } else {
        max_rows.trunc().max(1.0)
    };
    if ((f - a) as f64) >= cap {
        f = a + cap as i64 - 1;
    }
    if ((a - f) as f64) >= cap {
        f = a - cap as i64 + 1;
    }
    HunkSelection {
        from: a.min(f),
        to: a.max(f),
    }
}

fn span(nums: &[u64], one: &str, many: &str) -> String {
    let lo = *nums.iter().min().expect("non-empty");
    let hi = *nums.iter().max().expect("non-empty");
    if lo == hi {
        format!("{one} {lo}")
    } else {
        format!("{many} {lo}-{hi}")
    }
}

pub fn range_label<R: RowPosition>(rows: &[R]) -> String {
    let fresh: Vec<u64> = rows.iter().filter_map(|r| r.new()).collect();
    if !fresh.is_empty() {
        return span(&fresh, "line", "lines");
    }
    let gone: Vec<u64> = rows.iter().filter_map(|r| r.old()).collect();
    if gone.is_empty() {
        "no lines".into()
    } else {
        span(&gone, "removed line", "removed lines")
    }
}

pub fn note_location<R: RowPosition>(path: &str, rows: &[R]) -> String {
    let fresh: Vec<u64> = rows.iter().filter_map(|r| r.new()).collect();
    let nums = if fresh.is_empty() {
        rows.iter().filter_map(|r| r.old()).collect()
    } else {
        fresh.clone()
    };
    if nums.is_empty() {
        return path.to_string();
    }
    let lo = *nums.iter().min().expect("non-empty");
    let hi = *nums.iter().max().expect("non-empty");
    let at = if lo == hi {
        lo.to_string()
    } else {
        format!("{lo}-{hi}")
    };
    if fresh.is_empty() {
        format!("{path} (removed {at})")
    } else {
        format!("{path}:{at}")
    }
}

/// f64::INFINITY when no row has a line number.
pub fn first_line<R: RowPosition>(rows: &[R]) -> f64 {
    rows.iter()
        .filter_map(|r| r.new().or(r.old()))
        .fold(f64::INFINITY, |best, n| best.min(n as f64))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowsLocation {
    pub file: usize,
    pub hunk: usize,
    pub from: usize,
    pub to: usize,
}

pub fn find_rows(files: &[ReviewFile], path: &str, rows: &[ReviewRow]) -> Option<RowsLocation> {
    if rows.is_empty() {
        return None;
    }
    for (f, file) in files.iter().enumerate() {
        if file.path != path {
            continue;
        }
        for (h, hunk) in file.hunks.iter().enumerate() {
            let hr = &hunk.rows;
            if hr.len() < rows.len() {
                continue;
            }
            for s in 0..=hr.len() - rows.len() {
                if hr[s..s + rows.len()] == *rows {
                    return Some(RowsLocation {
                        file: f,
                        hunk: h,
                        from: s,
                        to: s + rows.len() - 1,
                    });
                }
            }
        }
    }
    None
}

pub fn quote_row(r: &ReviewRow) -> String {
    let mark = match r.kind {
        ReviewRowKind::Add => "+",
        ReviewRowKind::Del => "-",
        ReviewRowKind::Ctx => " ",
    };
    let n = if r.kind == ReviewRowKind::Del {
        r.old
    } else {
        r.new
    };
    let n = n.map_or("?".to_string(), |n| n.to_string());
    let text = if js::len16(&r.text) > QUOTE_LINE_MAX {
        format!(
            "{} [line clipped at {QUOTE_LINE_MAX} characters]",
            js::head16(&r.text, QUOTE_LINE_MAX)
        )
    } else {
        r.text.clone()
    };
    format!("{mark} {n} | {text}")
}
