// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use crate::js;
use regex::Regex;
use std::sync::LazyLock;

/// The kind of one diff row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "mirrors the closed TS union; tests match it exhaustively"
)]
pub enum ReviewRowKind {
    /// Unchanged context line.
    Ctx,
    /// Added line.
    Add,
    /// Removed line.
    Del,
}

/// One line of a hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRow {
    /// Context, added or removed.
    pub kind: ReviewRowKind,
    /// Line number on the old side, if the row exists there.
    pub old: Option<u64>,
    /// Line number on the new side, if the row exists there.
    pub new: Option<u64>,
    /// The line text without its diff marker.
    pub text: String,
}

/// What `Pick<ReviewRow, "old" | "new">` is in TS.
#[expect(
    clippy::wrong_self_convention,
    clippy::new_ret_no_self,
    reason = "`new` and `old` are the TS field names, not constructors or conversions"
)]
pub trait RowPosition {
    /// Line number on the old side.
    fn old(&self) -> Option<u64>;
    /// Line number on the new side.
    fn new(&self) -> Option<u64>;
}

/// A bare row position (old and new line numbers only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPos {
    /// Line number on the old side.
    pub old: Option<u64>,
    /// Line number on the new side.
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

/// One `@@` hunk of a file diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewHunk {
    /// The `@@ ... @@` header line.
    pub header: String,
    /// The hunk's rows in order.
    pub rows: Vec<ReviewRow>,
}

/// How a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "mirrors the closed TS union; tests match it exhaustively"
)]
pub enum ReviewFileStatus {
    /// Changed in place.
    Modified,
    /// New file tracked by git.
    Added,
    /// Removed file.
    Deleted,
    /// New file git does not track yet.
    Untracked,
}

/// One file of a review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFile {
    /// Repo-relative path.
    pub path: String,
    /// How the file changed.
    pub status: ReviewFileStatus,
    /// Hunks with at least one row.
    pub hunks: Vec<ReviewHunk>,
    /// Shown instead of or after the hunks (binary, empty, truncated).
    pub note: Option<String>,
}

/// A lane's changes against its base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneReviewView {
    /// Base commit the diff is taken against.
    pub base: String,
    /// Human label for the base.
    pub base_label: String,
    /// Changed files.
    pub files: Vec<ReviewFile>,
    /// True when files were left out.
    pub truncated: bool,
}

/// Outcome of loading a lane review.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaneReviewResult {
    /// The review loaded.
    Ok {
        /// The loaded review.
        review: LaneReviewView,
    },
    /// The review could not load.
    Err {
        /// Why it failed.
        reason: String,
    },
}

/// A reviewer note on a run of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewNote {
    /// File the note is on.
    pub path: String,
    /// The rows the note covers.
    pub rows: Vec<ReviewRow>,
    /// The note text.
    pub text: String,
}

/// Most rows one note may cover.
pub const NOTE_MAX_ROWS: usize = 60;
/// Longest quoted line, in UTF-16 units, before it is clipped.
pub const QUOTE_LINE_MAX: usize = 400;
/// Most diff rows shown per file.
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
    let units: Vec<u16> = s.encode_utf16().collect();
    let body = &units[1..units.len() - 1];
    let mut bytes: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let unit = body[i];
        if unit != u16::from(b'\\') {
            let (cp, width) = match (unit, body.get(i + 1)) {
                (0xD800..=0xDBFF, Some(&lo @ 0xDC00..=0xDFFF)) => (
                    Some(0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(lo) - 0xDC00)),
                    2,
                ),
                (0xD800..=0xDFFF, _) => (None, 1),
                _ => (Some(u32::from(unit)), 1),
            };
            match cp.and_then(char::from_u32) {
                Some(c) => bytes.extend_from_slice(c.to_string().as_bytes()),
                None => bytes.extend_from_slice("\u{fffd}".as_bytes()),
            }
            i += width;
            continue;
        }
        i += 1;
        let next = body.get(i).copied();
        if let Some(digit @ 0x30..=0x37) = next {
            let oct = &body[i..(i + 3).min(body.len())];
            let mut val = u32::from(digit - 0x30);
            for &unit in &oct[1..] {
                if !(0x30..=0x37).contains(&unit) {
                    break;
                }
                val = val * 8 + u32::from(unit - 0x30);
            }
            // Low byte, as the TS `& 0xff` (a 3-digit octal can exceed 255).
            bytes.push(val.to_le_bytes()[0]);
            i += oct.len();
            continue;
        }
        bytes.push(match next {
            Some(0x61) => 7,
            Some(0x62) => 8,
            Some(0x74) => 9,
            Some(0x6e) => 10,
            Some(0x76) => 11,
            Some(0x66) => 12,
            Some(0x72) => 13,
            Some(0x22) => 34,
            Some(0x5c) => 92,
            // Low byte, as the TS `& 0xff`.
            Some(unit) => unit.to_le_bytes()[0],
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
            Some(e) => &rest[..=e],
            None => rest,
        })
        .unwrap_or_else(|| rest.to_string());
    }
    let u: Vec<u16> = rest.encode_utf16().collect();
    // TS `u.length - 5 > 0`: a negative difference fails the test, so checked_sub keeps that.
    if let Some(l2) = u.len().checked_sub(5).filter(|&l| l > 0 && l % 2 == 0) {
        let len = l2 / 2;
        return String::from_utf16_lossy(&u[2.min(u.len())..(2 + len).min(u.len())]);
    }
    rest.strip_prefix("a/").unwrap_or(rest).to_string()
}

/// `git diff` output (renames off, no color) to files of hunks.
/// `max_rows`: pass `FILE_MAX_ROWS` for the TS default.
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
        let row = diff_row(mark, text, &mut old_no, &mut new_no);
        file.hunks[hi].rows.push(row);
        rows += 1;
    }
    for f in &mut files {
        f.hunks.retain(|h| !h.rows.is_empty());
    }
    files
}

/// One hunk row for diff marker `mark` (` `, `+`, anything else is `-`), advancing the line counters it uses.
fn diff_row(mark: Option<u8>, text: String, old_no: &mut u64, new_no: &mut u64) -> ReviewRow {
    match mark {
        Some(b' ') => {
            let r = ReviewRow {
                kind: ReviewRowKind::Ctx,
                old: Some(*old_no),
                new: Some(*new_no),
                text,
            };
            *old_no = old_no.saturating_add(1); // num() saturates; never overflow
            *new_no = new_no.saturating_add(1);
            r
        }
        Some(b'+') => {
            let r = ReviewRow {
                kind: ReviewRowKind::Add,
                old: None,
                new: Some(*new_no),
                text,
            };
            *new_no = new_no.saturating_add(1);
            r
        }
        _ => {
            let r = ReviewRow {
                kind: ReviewRowKind::Del,
                old: Some(*old_no),
                new: None,
                text,
            };
            *old_no = old_no.saturating_add(1); // num() saturates; never overflow
            r
        }
    }
}

/// An untracked file as one all-added hunk (git has no diff for it).
/// `max_rows`: pass `FILE_MAX_ROWS` for the TS default.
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
                .zip(1u64..)
                .map(|(t, n)| ReviewRow {
                    kind: ReviewRowKind::Add,
                    old: None,
                    new: Some(n),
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
    /// First selected row index.
    pub from: i64,
    /// Last selected row index (inclusive).
    pub to: i64,
}

/// `beyond`: -1, 0 or 1. `anchor`, `focus` and `max_rows` are JS numbers (NaN and +-Infinity allowed). Pass
/// `NOTE_MAX_ROWS` as f64 for the TS default.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "JS number semantics: i64 to f64 rounds and f64 to i64 truncates and saturates, as the TS does"
)]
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
    // Saturates; a hunk never nears i64::MAX rows.
    let last = i64::try_from(len).unwrap_or(i64::MAX) - 1;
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

/// `line N`, `lines A-B`, the removed-line forms, or `no lines`.
pub fn range_label<R: RowPosition>(rows: &[R]) -> String {
    let fresh: Vec<u64> = rows.iter().filter_map(RowPosition::new).collect();
    if !fresh.is_empty() {
        return span(&fresh, "line", "lines");
    }
    let gone: Vec<u64> = rows.iter().filter_map(RowPosition::old).collect();
    if gone.is_empty() {
        "no lines".into()
    } else {
        span(&gone, "removed line", "removed lines")
    }
}

/// `path:N`, `path:A-B`, `path (removed N)`, or bare `path` when no row has a number.
pub fn note_location<R: RowPosition>(path: &str, rows: &[R]) -> String {
    let fresh: Vec<u64> = rows.iter().filter_map(RowPosition::new).collect();
    let nums: Vec<u64> = if fresh.is_empty() {
        rows.iter().filter_map(RowPosition::old).collect()
    } else {
        fresh.clone()
    };
    let (Some(&lo), Some(&hi)) = (nums.iter().min(), nums.iter().max()) else {
        return path.to_string();
    };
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

/// The smallest line number (new side first); `f64::INFINITY` when no row has one.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "TS returns a JS number; line numbers far below 2^53 convert exactly"
)]
pub fn first_line<R: RowPosition>(rows: &[R]) -> f64 {
    rows.iter()
        .filter_map(|r| r.new().or(r.old()))
        .fold(f64::INFINITY, |best, n| best.min(n as f64))
}

/// Where a run of rows sits in a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowsLocation {
    /// File index.
    pub file: usize,
    /// Hunk index in that file.
    pub hunk: usize,
    /// First matching row index.
    pub from: usize,
    /// Last matching row index (inclusive).
    pub to: usize,
}

/// Where `rows` sit as one contiguous run in `path`'s hunks; the first match wins.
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

/// One row as `<mark> <line> | <text>`, clipping long text.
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
