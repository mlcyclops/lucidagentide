// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential runner for `lane_review_model`. Encoding is documented in ``diff/cases_lane_review_model.ts``:
//! absent `note` is null, "NaN" / "Infinity" / "-Infinity" strings are those f64 values, `firstLine`'s
//! Infinity is null, `findRows`' no-match is null.
use lucid_models::lane_review_model::*;
use serde_json::{Value, json};

fn kind_from(v: &Value) -> ReviewRowKind {
    match v.as_str().expect("kind") {
        "ctx" => ReviewRowKind::Ctx,
        "add" => ReviewRowKind::Add,
        "del" => ReviewRowKind::Del,
        k => panic!("unknown row kind {k}"),
    }
}

fn kind_to(k: ReviewRowKind) -> &'static str {
    match k {
        ReviewRowKind::Ctx => "ctx",
        ReviewRowKind::Add => "add",
        ReviewRowKind::Del => "del",
    }
}

fn status_from(v: &Value) -> ReviewFileStatus {
    match v.as_str().expect("status") {
        "modified" => ReviewFileStatus::Modified,
        "added" => ReviewFileStatus::Added,
        "deleted" => ReviewFileStatus::Deleted,
        "untracked" => ReviewFileStatus::Untracked,
        s => panic!("unknown status {s}"),
    }
}

fn status_to(s: ReviewFileStatus) -> &'static str {
    match s {
        ReviewFileStatus::Modified => "modified",
        ReviewFileStatus::Added => "added",
        ReviewFileStatus::Deleted => "deleted",
        ReviewFileStatus::Untracked => "untracked",
    }
}

fn line_no(v: &Value) -> Option<u64> {
    if v.is_null() {
        None
    } else {
        Some(v.as_u64().expect("line number"))
    }
}

fn str_of(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn row_from(v: &Value) -> ReviewRow {
    ReviewRow {
        kind: kind_from(&v["kind"]),
        old: line_no(&v["old"]),
        new: line_no(&v["new"]),
        text: str_of(&v["text"]),
    }
}

fn row_to(r: &ReviewRow) -> Value {
    json!({ "kind": kind_to(r.kind), "old": r.old, "new": r.new, "text": r.text })
}

fn pos_from(v: &Value) -> RowPos {
    RowPos {
        old: line_no(&v["old"]),
        new: line_no(&v["new"]),
    }
}

fn file_from(v: &Value) -> ReviewFile {
    ReviewFile {
        path: str_of(&v["path"]),
        status: status_from(&v["status"]),
        hunks: v["hunks"]
            .as_array()
            .expect("hunks")
            .iter()
            .map(|h| ReviewHunk {
                header: str_of(&h["header"]),
                rows: h["rows"]
                    .as_array()
                    .expect("rows")
                    .iter()
                    .map(row_from)
                    .collect(),
            })
            .collect(),
        note: v.get("note").and_then(Value::as_str).map(str::to_string),
    }
}

fn file_to(f: &ReviewFile) -> Value {
    let hunks: Vec<Value> = f.hunks.iter().map(|h| json!({ "header": h.header, "rows": h.rows.iter().map(row_to).collect::<Vec<_>>() })).collect();
    json!({ "path": f.path, "status": status_to(f.status), "hunks": hunks, "note": f.note })
}

fn js_num(v: &Value) -> f64 {
    match v {
        Value::String(s) if s == "NaN" => f64::NAN,
        Value::String(s) if s == "Infinity" => f64::INFINITY,
        Value::String(s) if s == "-Infinity" => f64::NEG_INFINITY,
        _ => v.as_f64().expect("number"),
    }
}

fn usize_of(v: &Value) -> usize {
    usize::try_from(v.as_u64().expect("non-negative integer")).expect("usize")
}

fn cases<'a>(fx: &'a Value, name: &str) -> &'a [Value] {
    let c = fx[name]
        .as_array()
        .unwrap_or_else(|| panic!("fixture has no cases for {name}"));
    assert!(c.len() >= 10, "{name}: fewer than 10 cases");
    c
}

fn check(name: &str, i: usize, got: &Value, want: &Value) {
    assert_eq!(got, want, "{name} case {i}");
}

#[expect(
    clippy::too_many_lines,
    reason = "flat list of differential cases, one block per function"
)]
pub(crate) fn run(fx: &Value) {
    for (i, c) in cases(fx, "unquote_git_path").iter().enumerate() {
        check(
            "unquote_git_path",
            i,
            &json!(unquote_git_path(c["in"].as_str().expect("string field"))),
            &c["out"],
        );
    }
    for (i, c) in cases(fx, "parse_unified_diff").iter().enumerate() {
        let got = parse_unified_diff(
            c["in"]["text"].as_str().expect("string field"),
            usize_of(&c["in"]["maxRows"]),
        );
        check(
            "parse_unified_diff",
            i,
            &Value::Array(got.iter().map(file_to).collect()),
            &c["out"],
        );
    }
    for (i, c) in cases(fx, "added_file_diff").iter().enumerate() {
        let x = &c["in"];
        let got = added_file_diff(
            x["path"].as_str().expect("string field"),
            x["text"].as_str().expect("string field"),
            usize_of(&x["maxRows"]),
        );
        check("added_file_diff", i, &file_to(&got), &c["out"]);
    }
    for (i, c) in cases(fx, "select_in_hunk").iter().enumerate() {
        let x = &c["in"];
        let beyond = i8::try_from(x["beyond"].as_i64().expect("beyond")).expect("beyond fits i8");
        let s = select_in_hunk(
            usize_of(&x["len"]),
            js_num(&x["anchor"]),
            js_num(&x["focus"]),
            beyond,
            js_num(&x["maxRows"]),
        );
        check(
            "select_in_hunk",
            i,
            &json!({ "from": s.from, "to": s.to }),
            &c["out"],
        );
    }
    let positions =
        |v: &Value| -> Vec<RowPos> { v.as_array().expect("rows").iter().map(pos_from).collect() };
    for (i, c) in cases(fx, "range_label").iter().enumerate() {
        check(
            "range_label",
            i,
            &json!(range_label(&positions(&c["in"]))),
            &c["out"],
        );
    }
    for (i, c) in cases(fx, "note_location").iter().enumerate() {
        let got = note_location(
            c["in"]["path"].as_str().expect("string field"),
            &positions(&c["in"]["rows"]),
        );
        check("note_location", i, &json!(got), &c["out"]);
    }
    for (i, c) in cases(fx, "first_line").iter().enumerate() {
        let n = first_line(&positions(&c["in"]));
        // Line numbers are whole and non-negative; TS JSON prints them as integers.
        let got = if n.is_infinite() {
            Value::Null
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::as_conversions,
                reason = "line numbers are whole and non-negative"
            )]
            let n = n as u64;
            json!(n)
        };
        check("first_line", i, &got, &c["out"]);
    }
    for (i, c) in cases(fx, "find_rows").iter().enumerate() {
        let x = &c["in"];
        let files: Vec<ReviewFile> = x["files"]
            .as_array()
            .expect("files")
            .iter()
            .map(file_from)
            .collect();
        let rows: Vec<ReviewRow> = x["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(row_from)
            .collect();
        let got = match find_rows(&files, x["path"].as_str().expect("string field"), &rows) {
            Some(l) => json!({ "file": l.file, "hunk": l.hunk, "from": l.from, "to": l.to }),
            None => Value::Null,
        };
        check("find_rows", i, &got, &c["out"]);
    }
    for (i, c) in cases(fx, "quote_row").iter().enumerate() {
        check(
            "quote_row",
            i,
            &json!(quote_row(&row_from(&c["in"]))),
            &c["out"],
        );
    }
}
