// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The renderer half of `desktop/lane_review_model.ts` (P-DIFFNOTE.1, ADR-0782): the diff shape
//! the engine sends, the selection rule, how a note names its lines and where a note's rows sit
//! after a reload. The engine parses `git diff` itself (`parseUnifiedDiff`, `addedFileDiff`), so
//! those are not ported here.

use std::fmt::Write as _;

use serde_json::Value as Json;

/// `NOTE_MAX_ROWS`: the longest range one note may cover.
pub(crate) const NOTE_MAX_ROWS: usize = 60;

/// A diff row's kind (`ReviewRowKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// Context, in both sides.
    Ctx,
    /// Added in the worktree.
    Add,
    /// Removed from the base.
    Del,
}

impl RowKind {
    /// The wire word.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ctx => "ctx",
            Self::Add => "add",
            Self::Del => "del",
        }
    }

    /// Reads the wire word.
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "ctx" => Some(Self::Ctx),
            "add" => Some(Self::Add),
            "del" => Some(Self::Del),
            _ => None,
        }
    }
}

/// One line of a hunk (`ReviewRow`): its base (`old`) and worktree (`new`) line numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Kind.
    pub(crate) kind: RowKind,
    /// Line number in the base; none for an added row.
    pub(crate) old: Option<u64>,
    /// Line number in the worktree; none for a removed row.
    pub(crate) new: Option<u64>,
    /// The line, without its marker.
    pub(crate) text: String,
}

/// One hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hunk {
    /// The `@@ ... @@` line.
    pub(crate) header: String,
    /// Rows.
    pub(crate) rows: Vec<Row>,
}

/// One changed file (`ReviewFile`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    /// Path in the worktree.
    pub(crate) path: String,
    /// `modified`, `added`, `deleted` or `untracked`, as the engine says it.
    pub(crate) status: String,
    /// Hunks.
    pub(crate) hunks: Vec<Hunk>,
    /// Why the file shows no hunks, or that they were cut short.
    pub(crate) note: Option<String>,
}

/// A lane's changes (`LaneReviewView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewView {
    /// The base in words.
    pub(crate) base_label: String,
    /// Files.
    pub(crate) files: Vec<File>,
    /// The engine showed only the first part.
    pub(crate) truncated: bool,
}

/// Where a note sits in a loaded diff (`NoteAnchor`): file, hunk and an inclusive row range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Anchor {
    /// File index.
    pub(crate) file: usize,
    /// Hunk index.
    pub(crate) hunk: usize,
    /// First row.
    pub(crate) from: usize,
    /// Last row.
    pub(crate) to: usize,
}

/// A line number or null; `Err` when anything else (`lineNo`).
fn line_no(v: Option<&Json>) -> Result<Option<u64>, ()> {
    match v.ok_or(())? {
        Json::Null => Ok(None),
        n => n.as_u64().filter(|n| *n < (1 << 53)).map(Some).ok_or(()),
    }
}

/// Reads one row; `None` when malformed (`readRow`).
pub(crate) fn row_of(v: &Json) -> Option<Row> {
    Some(Row {
        kind: RowKind::parse(v.get("kind")?.as_str()?)?,
        old: line_no(v.get("old")).ok()?,
        new: line_no(v.get("new")).ok()?,
        text: v.get("text")?.as_str()?.to_owned(),
    })
}

/// The row as JSON, keys in the TS order.
pub(crate) fn row_json(r: &Row, out: &mut String) {
    let n = |v: Option<u64>| v.map_or_else(|| "null".to_owned(), |n| n.to_string());
    let _ = write!(
        out,
        r#"{{"kind":"{}","old":{},"new":{},"text":{}}}"#,
        r.kind.as_str(),
        n(r.old),
        n(r.new),
        Json::from(r.text.as_str())
    );
}

/// The `data` of an `{ ok: true, data }` reply, as `getData` reads it.
pub(crate) fn data(body: &str) -> Option<Json> {
    let mut v: Json = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    v.get_mut("data").map(Json::take)
}

/// What `GET /api/fleet/review` answered (`LaneReviewResult`, or null).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Loaded {
    /// No answer, or one this side cannot read.
    NoAnswer,
    /// The engine's reason.
    Refused(String),
    /// The changes.
    View(ReviewView),
}

/// Reads a review reply body.
pub(crate) fn parse_review(body: &str) -> Loaded {
    let Some(d) = data(body) else {
        return Loaded::NoAnswer;
    };
    if d.get("ok").and_then(Json::as_bool) != Some(true) {
        let reason = d.get("reason").and_then(Json::as_str).unwrap_or_default();
        return Loaded::Refused(reason.to_owned());
    }
    let Some(r) = d.get("review") else {
        return Loaded::NoAnswer;
    };
    let s = |v: &Json, k: &str| {
        v.get(k)
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let arr = |v: &Json, k: &str| {
        v.get(k)
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let files = arr(r, "files")
        .iter()
        .map(|f| File {
            path: s(f, "path"),
            status: s(f, "status"),
            note: f.get("note").and_then(Json::as_str).map(str::to_owned),
            hunks: arr(f, "hunks")
                .iter()
                .map(|h| Hunk {
                    header: s(h, "header"),
                    rows: arr(h, "rows").iter().filter_map(row_of).collect(),
                })
                .collect(),
        })
        .collect();
    Loaded::View(ReviewView {
        base_label: s(r, "baseLabel"),
        files,
        truncated: r.get("truncated").and_then(Json::as_bool) == Some(true),
    })
}

/// `selectInHunk`: the rows a drag from `anchor` to `focus` selects in one hunk of `len` rows.
/// `beyond` 1 or -1 pins the focus to the hunk's end or start; the range is capped at `max` rows,
/// keeping the anchor. `None` for an empty hunk (the TS `{ from: 0, to: -1 }`).
pub(crate) fn select_in_hunk(
    len: usize,
    anchor: usize,
    focus: usize,
    beyond: i8,
    max: usize,
) -> Option<(usize, usize)> {
    let last = len.checked_sub(1)?;
    let a = anchor.min(last);
    let mut f = match beyond {
        1.. => last,
        ..0 => 0,
        0 => focus.min(last),
    };
    let cap = max.max(1);
    if f >= a && f - a >= cap {
        f = a + cap - 1;
    }
    if a > f && a - f >= cap {
        f = a + 1 - cap;
    }
    Some((a.min(f), a.max(f)))
}

fn numbers(rows: &[Row]) -> (Vec<u64>, bool) {
    let fresh: Vec<u64> = rows.iter().filter_map(|r| r.new).collect();
    if fresh.is_empty() {
        (rows.iter().filter_map(|r| r.old).collect(), false)
    } else {
        (fresh, true)
    }
}

fn span(nums: &[u64]) -> Option<String> {
    let lo = nums.iter().min()?;
    let hi = nums.iter().max()?;
    Some(if lo == hi {
        lo.to_string()
    } else {
        format!("{lo}-{hi}")
    })
}

/// `rangeLabel`: "lines 12-14", or "removed lines 7-8" for a removed-only range.
pub(crate) fn range_label(rows: &[Row]) -> String {
    let (nums, fresh) = numbers(rows);
    let Some(at) = span(&nums) else {
        return "no lines".to_owned();
    };
    let many = nums.iter().min() != nums.iter().max();
    match (fresh, many) {
        (true, false) => format!("line {at}"),
        (true, true) => format!("lines {at}"),
        (false, false) => format!("removed line {at}"),
        (false, true) => format!("removed lines {at}"),
    }
}

/// `noteLocation`: "path:12-14", or "path (removed 7-8)".
pub(crate) fn note_location(path: &str, rows: &[Row]) -> String {
    let (nums, fresh) = numbers(rows);
    match span(&nums) {
        None => path.to_owned(),
        Some(at) if fresh => format!("{path}:{at}"),
        Some(at) => format!("{path} (removed {at})"),
    }
}

/// `findRows`: where a note's rows sit in a (re)loaded diff, or `None` when the lane changed them.
pub(crate) fn find_rows(files: &[File], path: &str, rows: &[Row]) -> Option<Anchor> {
    if rows.is_empty() {
        return None;
    }
    for (fi, f) in files.iter().enumerate().filter(|(_, f)| f.path == path) {
        for (hi, h) in f.hunks.iter().enumerate() {
            if let Some(s) = h.rows.windows(rows.len()).position(|w| w == rows) {
                return Some(Anchor {
                    file: fi,
                    hunk: hi,
                    from: s,
                    to: s + rows.len() - 1,
                });
            }
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn r(kind: RowKind, old: Option<u64>, new: Option<u64>, text: &str) -> Row {
        Row {
            kind,
            old,
            new,
            text: text.to_owned(),
        }
    }

    /// The first file of `DIFF` in `lane_review_model.test.ts`, as the engine parses it.
    pub(crate) fn app_ts() -> File {
        use RowKind::{Add, Ctx, Del};
        File {
            path: "src/app.ts".into(),
            status: "modified".into(),
            note: None,
            hunks: vec![
                Hunk {
                    header: "@@ -1,4 +1,5 @@".into(),
                    rows: vec![
                        r(Ctx, Some(1), Some(1), "import x from 'x';"),
                        r(Del, Some(2), None, "const a = 1;"),
                        r(Add, None, Some(2), "const a = 2;"),
                        r(Add, None, Some(3), "const b = 3;"),
                        r(Ctx, Some(3), Some(4), "export { a };"),
                        r(Ctx, Some(4), Some(5), "// end"),
                    ],
                },
                Hunk {
                    header: "@@ -20,2 +21,2 @@ function tail() {".into(),
                    rows: vec![
                        r(Del, Some(20), None, "  return 1;"),
                        r(Add, None, Some(21), "  return 2;"),
                        r(Ctx, Some(21), Some(22), "  }"),
                    ],
                },
            ],
        }
    }

    #[test]
    fn select_in_hunk_like_ts() {
        let s = |len, a, f, b| select_in_hunk(len, a, f, b, NOTE_MAX_ROWS);
        assert_eq!(s(10, 2, 5, 0), Some((2, 5)));
        assert_eq!(s(10, 5, 2, 0), Some((2, 5)));
        assert_eq!(s(10, 4, 4, 0), Some((4, 4)));
        assert_eq!(s(6, 2, 0, 1), Some((2, 5)));
        assert_eq!(s(6, 3, 5, -1), Some((0, 3)));
        assert_eq!(s(4, 0, 99, 0), Some((0, 3)));
        assert_eq!(s(0, 0, 0, 0), None);
        let len = NOTE_MAX_ROWS * 3;
        assert_eq!(s(len, 10, len - 1, 0), Some((10, 10 + NOTE_MAX_ROWS - 1)));
        assert_eq!(s(len, len - 1, 0, 0), Some((len - NOTE_MAX_ROWS, len - 1)));
        assert_eq!(select_in_hunk(len, 5, 0, 1, 4), Some((5, 8)));
    }

    #[test]
    fn labels_like_ts() {
        let rows = &app_ts().hunks[0].rows;
        assert_eq!(range_label(&rows[1..4]), "lines 2-3");
        assert_eq!(range_label(&rows[2..3]), "line 2");
        assert_eq!(range_label(&rows[1..2]), "removed line 2");
        assert_eq!(note_location("src/app.ts", &rows[1..5]), "src/app.ts:2-4");
        assert_eq!(note_location("src/app.ts", &rows[4..5]), "src/app.ts:4");
        assert_eq!(
            note_location("src/app.ts", &rows[1..2]),
            "src/app.ts (removed 2)"
        );
    }

    #[test]
    fn find_rows_like_ts() {
        let files = [app_ts()];
        let rows = &files[0].hunks[1].rows[0..2];
        assert_eq!(
            find_rows(&files, "src/app.ts", rows),
            Some(Anchor {
                file: 0,
                hunk: 1,
                from: 0,
                to: 1
            })
        );
        let changed: Vec<Row> = rows
            .iter()
            .map(|x| Row {
                text: format!("{}!", x.text),
                ..x.clone()
            })
            .collect();
        assert_eq!(find_rows(&files, "src/app.ts", &changed), None);
        assert_eq!(find_rows(&files, "other.ts", &rows[0..1]), None);
        assert_eq!(find_rows(&files, "src/app.ts", &[]), None);
    }

    #[test]
    fn review_reply_shapes() {
        assert_eq!(parse_review("nope"), Loaded::NoAnswer);
        assert_eq!(
            parse_review(r#"{"ok":true,"data":{"ok":false,"reason":"unknown agent \"x\""}}"#),
            Loaded::Refused("unknown agent \"x\"".into())
        );
        let Loaded::View(v) = parse_review(
            r#"{"ok":true,"data":{"ok":true,"review":{"base":"","baseLabel":"uncommitted changes","truncated":true,"files":[{"path":"a","status":"untracked","hunks":[],"note":"Empty file."}]}}}"#,
        ) else {
            panic!("view")
        };
        assert!(v.truncated);
        assert_eq!(v.files[0].note.as_deref(), Some("Empty file."));
    }
}
