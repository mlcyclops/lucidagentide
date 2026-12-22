// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/renderer/review_notes_store.ts` (P-PERSIST.1, ADR-0796): the unsent notes kept across
//! a restart in the engine's preference store under [`KEY`]. Parsing is lenient and never fails;
//! serializing stays within the preference size limit, the oldest lanes and notes giving way.

use std::fmt::Write as _;

use serde_json::Value as Json;

use super::model::{Anchor, NOTE_MAX_ROWS, ReviewView, Row, find_rows, row_json, row_of};

/// `REVIEW_NOTES_KEY`.
pub(crate) const KEY: &str = "lucid.reviewNotes.v1";
/// `NOTES_MAX_LANES`.
pub(crate) const MAX_LANES: usize = 30;
/// `NOTES_MAX_PER_LANE`.
pub(crate) const MAX_PER_LANE: usize = 50;
/// `UI_PREF_MAX`.
pub(crate) const PREF_MAX: usize = 64 * 1024;
const NOTE_TEXT_MAX: usize = 4000;
const PATH_MAX: usize = 1024;
const LANE_ID_MAX: usize = 200;

/// A note as the panel holds it (`HeldNote` plus the panel's id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    /// This window's id for the note.
    pub(crate) id: u64,
    /// File path.
    pub(crate) path: String,
    /// The rows as the user saw them.
    pub(crate) rows: Vec<Row>,
    /// What the user wrote.
    pub(crate) text: String,
    /// Where its rows sit in the loaded diff, if they still do.
    pub(crate) at: Option<Anchor>,
    /// Read back after a restart and not yet matched by a full diff.
    pub(crate) restored: bool,
}

/// Each lane's notes, the least recently changed lane first.
pub(crate) type Lanes = Vec<(String, Vec<Note>)>;

fn u16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn note_of(v: &Json) -> Option<(String, Vec<Row>, String)> {
    let path = v.get("path")?.as_str()?;
    let text = v.get("text")?.as_str()?;
    let rows = v.get("rows")?.as_array()?;
    if path.is_empty() || u16_len(path) > PATH_MAX {
        return None;
    }
    if text.trim().is_empty() || u16_len(text) > NOTE_TEXT_MAX {
        return None;
    }
    if rows.is_empty() || rows.len() > NOTE_MAX_ROWS {
        return None;
    }
    let rows = rows.iter().map(row_of).collect::<Option<Vec<_>>>()?;
    Some((path.to_owned(), rows, text.to_owned()))
}

fn tail<T>(v: &[T], n: usize) -> &[T] {
    &v[v.len().saturating_sub(n)..]
}

/// `parseReviewNotes`: every note comes back unanchored and restored; ids from `next_id`.
pub(crate) fn parse(raw: Option<&str>, next_id: &mut u64) -> Lanes {
    let mut out: Lanes = Vec::new();
    let Some(v) = raw.and_then(|r| serde_json::from_str::<Json>(r).ok()) else {
        return out;
    };
    if v.get("v").and_then(Json::as_u64) != Some(1) {
        return out;
    }
    let Some(lanes) = v.get("lanes").and_then(Json::as_array) else {
        return out;
    };
    for l in tail(lanes, MAX_LANES) {
        let (Some(lane), Some(notes)) = (
            l.get("lane").and_then(Json::as_str),
            l.get("notes").and_then(Json::as_array),
        ) else {
            continue;
        };
        if lane.is_empty() || u16_len(lane) > LANE_ID_MAX {
            continue;
        }
        let kept: Vec<Note> = tail(notes, MAX_PER_LANE)
            .iter()
            .filter_map(note_of)
            .map(|(path, rows, text)| {
                *next_id += 1;
                Note {
                    id: *next_id,
                    path,
                    rows,
                    text,
                    at: None,
                    restored: true,
                }
            })
            .collect();
        if !kept.is_empty() {
            out.retain(|(id, _)| id != lane);
            out.push((lane.to_owned(), kept));
        }
    }
    out
}

/// `serializeReviewNotes`: the text to store, or `None` when nothing is kept (the key goes).
pub(crate) fn serialize(lanes: &Lanes, max: usize) -> Option<String> {
    let live: Vec<_> = lanes.iter().filter(|(_, n)| !n.is_empty()).collect();
    let mut lanes: Vec<(&str, &[Note])> = tail(&live, MAX_LANES)
        .iter()
        .map(|(id, n)| (id.as_str(), tail(n, MAX_PER_LANE)))
        .collect();
    while let Some((_, first)) = lanes.first() {
        let mut out = String::from(r#"{"v":1,"lanes":["#);
        for (i, (lane, notes)) in lanes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, r#"{{"lane":{},"notes":["#, Json::from(*lane));
            for (k, n) in notes.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                let _ = write!(out, r#"{{"path":{},"rows":["#, Json::from(n.path.as_str()));
                for (j, r) in n.rows.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    row_json(r, &mut out);
                }
                let _ = write!(out, r#"],"text":{}}}"#, Json::from(n.text.as_str()));
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        // Deliberate: UTF-8 bytes, never fewer than the TS UTF-16 units, so the bound holds.
        if out.len() <= max {
            return Some(out);
        }
        if lanes.len() > 1 {
            lanes.remove(0);
        } else if first.len() > 1 {
            lanes[0].1 = &first[1..];
        } else {
            return None;
        }
    }
    None
}

/// `keepLiveLanes`: drops the notes of lanes `is_live` refuses; whether any went.
pub(crate) fn keep_live(lanes: &mut Lanes, is_live: impl Fn(&str) -> bool) -> bool {
    let before = lanes.len();
    lanes.retain(|(id, _)| is_live(id));
    lanes.len() != before
}

/// `rematchNotes`: re-finds each note's rows; a restored note whose rows are gone is removed
/// unless the diff was cut short (`truncated`). Returns how many went.
pub(crate) fn rematch(view: &ReviewView, notes: &mut Vec<Note>) -> usize {
    let before = notes.len();
    notes.retain_mut(|n| {
        n.at = find_rows(&view.files, &n.path, &n.rows);
        if n.at.is_some() {
            n.restored = false;
        }
        n.at.is_some() || !n.restored || view.truncated
    });
    before - notes.len()
}

#[cfg(test)]
mod tests {
    use super::super::model::{File, Hunk, RowKind};
    use super::*;

    fn row(n: u64, text: &str) -> Row {
        Row {
            kind: RowKind::Add,
            old: None,
            new: Some(n),
            text: text.to_owned(),
        }
    }

    fn note(path: &str, n: u64, text: &str) -> Note {
        Note {
            id: 0,
            path: path.into(),
            rows: vec![
                row(n, &format!("line {n}")),
                row(n + 1, &format!("line {}", n + 1)),
            ],
            text: text.into(),
            at: None,
            restored: true,
        }
    }

    type Plain = Vec<(String, Vec<(String, Vec<Row>, String)>)>;

    fn strip(l: &Lanes) -> Plain {
        l.iter()
            .map(|(id, n)| {
                let n = n
                    .iter()
                    .map(|n| (n.path.clone(), n.rows.clone(), n.text.clone()));
                (id.clone(), n.collect())
            })
            .collect()
    }

    #[test]
    fn round_trips_in_order() {
        let m: Lanes = vec![
            (
                "lane-a".into(),
                vec![note("src/a.ts", 3, "n"), note("src/b.ts", 9, "multi\nline")],
            ),
            ("lane-b".into(), vec![note("x.md", 1, "o")]),
        ];
        let mut id = 0;
        let back = parse(serialize(&m, PREF_MAX).as_deref(), &mut id);
        assert_eq!(strip(&back), strip(&m));
        assert!(
            back.iter()
                .all(|(_, n)| n.iter().all(|n| n.restored && n.at.is_none()))
        );
    }

    #[test]
    fn nothing_to_keep_is_none() {
        assert_eq!(serialize(&vec![], PREF_MAX), None);
        assert_eq!(serialize(&vec![("a".into(), vec![])], PREF_MAX), None);
    }

    #[test]
    fn malformed_reads_as_nothing_and_bad_notes_are_skipped() {
        let mut id = 0;
        for bad in [
            None,
            Some(""),
            Some("{nope"),
            Some("null"),
            Some("[]"),
            Some(r#"{"v":2,"lanes":[]}"#),
            Some(r#"{"v":1,"lanes":"x"}"#),
        ] {
            assert_eq!(parse(bad, &mut id), Vec::new());
        }
        let ok = r#"{"path":"a.ts","rows":[{"kind":"add","old":null,"new":1,"text":"line 1"}],"text":"n"}"#;
        let raw = format!(
            r#"{{"v":1,"lanes":[{{"lane":"lane-a","notes":[{ok},{{"path":"a.ts","rows":[],"text":"n"}},{{"path":"a.ts","rows":[{{"kind":"add","old":null,"new":1,"text":"x"}}],"text":"  "}},{{"path":5,"rows":[],"text":"n"}},"junk"]}},{{"lane":"","notes":[{ok}]}},{{"lane":"lane-b","notes":"x"}},{{"lane":"lane-c","notes":[{{"path":"a.ts","rows":[{{"kind":"add","old":-1,"new":1,"text":"x"}}],"text":"n"}}]}}]}}"#
        );
        let back = parse(Some(&raw), &mut id);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].0, "lane-a");
        assert_eq!(back[0].1.len(), 1);
    }

    #[test]
    fn bounded_with_the_oldest_giving_way() {
        let many: Lanes = (0..MAX_LANES + 5)
            .map(|i| (format!("lane-{i}"), vec![note("a.ts", 1, "n")]))
            .collect();
        let mut id = 0;
        let back = parse(serialize(&many, PREF_MAX).as_deref(), &mut id);
        assert_eq!(back.len(), MAX_LANES);
        assert_eq!(back[0].0, "lane-5");
        let long: Lanes = vec![(
            "a".into(),
            (0..u64::try_from(MAX_PER_LANE).expect("small") + 7)
                .map(|i| note("a.ts", i, "n"))
                .collect(),
        )];
        assert_eq!(
            parse(serialize(&long, PREF_MAX).as_deref(), &mut id)[0]
                .1
                .len(),
            MAX_PER_LANE
        );
        let big = |lane: &str| {
            let mut n = note("big.ts", 1, lane);
            n.rows = vec![row(1, &"x".repeat(3000))];
            (lane.to_owned(), vec![n])
        };
        let text = serialize(&vec![big("old"), big("mid"), big("new")], 8000).expect("text");
        assert!(text.len() <= 8000);
        let ids: Vec<_> = parse(Some(&text), &mut id)
            .into_iter()
            .map(|l| l.0)
            .collect();
        assert_eq!(ids, ["mid", "new"]);
        assert_eq!(serialize(&vec![big("only")], 1000), None);
    }

    #[test]
    fn keep_live_drops_gone_lanes() {
        let mut m: Lanes = vec![("lane-a".into(), vec![]), ("lane-b".into(), vec![])];
        assert!(keep_live(&mut m, |l| ["lane-b", "lane-z"].contains(&l)));
        assert_eq!(m.len(), 1);
        assert!(!keep_live(&mut m, |l| l == "lane-b"));
    }

    #[test]
    fn rematch_removes_only_restored_notes_whose_lines_are_gone() {
        let mut view = ReviewView {
            base_label: String::new(),
            truncated: false,
            files: vec![File {
                path: "src/a.ts".into(),
                status: "modified".into(),
                note: None,
                hunks: vec![Hunk {
                    header: "@@ -1 +1 @@".into(),
                    rows: (1..=4).map(|n| row(n, &format!("line {n}"))).collect(),
                }],
            }],
        };
        let mut mine = note("src/a.ts", 7, "mine");
        mine.restored = false;
        let mut notes = vec![
            note("src/a.ts", 2, "note 2"),
            note("src/a.ts", 7, "n7"),
            mine,
            note("gone.ts", 1, "g"),
        ];
        assert_eq!(rematch(&view, &mut notes), 2);
        let texts: Vec<_> = notes.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts, ["note 2", "mine"]);
        assert_eq!(
            notes[0].at,
            Some(Anchor {
                file: 0,
                hunk: 0,
                from: 1,
                to: 2
            })
        );
        assert!(!notes[0].restored);
        let mut cut = vec![note("src/a.ts", 7, "n")];
        view.truncated = true;
        assert_eq!(rematch(&view, &mut cut), 0);
        assert_eq!(cut.len(), 1);
    }
}
